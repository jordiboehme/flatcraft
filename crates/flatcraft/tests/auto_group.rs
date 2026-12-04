//! Auto-arrange groups in the window: the action that makes one with a
//! frame drawn on the mat, the frame's handles with the live preview, the
//! look of objects that do not fit, and the actions a group refuses,
//! dimmed with the engine's reasons.

mod common;
use common::RunPlan;

use std::sync::Arc;

use common::prepare::{drag, known_view, open_panel, press, select};
use common::{
    AppHarness, app, app_mut, click_at, harness, import_square, session, to_prepare, undo_len,
};
use egui::accesskit::Role;
use egui::{Key, Modifiers, Pos2};
use egui_kittest::kittest::Queryable as _;
use flatcraft::ui::auto_group;
use flatcraft::ui::canvas::{self, CanvasView, Grips};
use flatcraft::ui::context_menu::{self, Item};
use flatcraft::ui::menu_model::{Cmd, Entry, MenuInput, MenuModel};
use flatcraft::ui::prepare::{Drag, SizeField, Snapshot};
use flatcraft::ui::ribbon;
use flatcraft::ui::tools::{self, Act, AlignMode, AlignTo, GroupId, Section, Style};
use flatcraft_core::document::ObjectId;
use flatcraft_engine::auto_group::pass::{self, GroupArranged};
use flatcraft_engine::auto_group::{
    HOLDS_AUTO_SCALE, MEMBER_PLACED, NEEDS_OBJECTS, NO_NESTING, NO_TURN,
};
use flatcraft_engine::session::Origin;
use flatcraft_mcp::SharedSession;
use kurbo::Rect;
use serde_json::{Value, json};

fn exec(s: &SharedSession, id: &str, params: Value) -> Value {
    s.lock().unwrap().execute(id, params, Origin::User).unwrap()
}

/// Three 50 mm squares at y 20: a at x 20, b at x 80, c at x 200.
fn squares(s: &SharedSession) -> [u64; 3] {
    let mut out = [0; 3];
    for (i, dx) in [0.0, 60.0, 180.0].into_iter().enumerate() {
        let id = import_square(s);
        exec(s, "object.move", json!({ "ids": [id], "dx_mm": dx }));
        out[i] = id;
    }
    exec(s, "object.select", json!({ "ids": [] }));
    out
}

/// Makes an Auto-arrange group of `ids` with `frame`.
fn make_group(s: &SharedSession, ids: &[u64], frame: Rect) -> u64 {
    let r = exec(
        s,
        "group.auto_arrange",
        json!({
            "ids": ids,
            "frame": { "x": frame.x0, "y": frame.y0, "w": frame.width(), "h": frame.height() },
        }),
    );
    exec(s, "object.select", json!({ "ids": [] }));
    r["group_id"].as_u64().unwrap()
}

/// The Auto-arrange groups of the document and their frames.
fn auto_groups(s: &SharedSession) -> Vec<(u64, Rect)> {
    let g = s.lock().unwrap();
    g.doc()
        .document
        .groups
        .iter()
        .filter_map(|n| Some((n.id.0, n.auto_arrange.as_ref()?.frame)))
        .collect()
}

/// Prepare on the Layout tab, 1 mm = 2 pt, 120,60 mm at the canvas centre.
fn rig(dir: &tempfile::TempDir, s: SharedSession) -> (AppHarness, CanvasView) {
    let mut h = harness(dir, s, false);
    to_prepare(&mut h);
    h.get_by_role_and_label(Role::Tab, "Layout").click();
    h.run_plan();
    let v = known_view(&mut h, kurbo::Point::new(120.0, 60.0));
    (h, v)
}

fn at(v: &CanvasView, x: f64, y: f64) -> Pos2 {
    v.mm_to_screen(kurbo::Point::new(x, y))
}

fn snap(h: &mut AppHarness) -> Snapshot {
    let ctx = h.ctx.clone();
    flatcraft::ui::prepare::snapshot(app_mut(h), &ctx)
}

fn near_rect(a: Rect, b: Rect, tol: f64) -> bool {
    (a.x0 - b.x0).abs() <= tol
        && (a.y0 - b.y0).abs() <= tol
        && (a.x1 - b.x1).abs() <= tol
        && (a.y1 - b.y1).abs() <= tol
}

/// The places of group `g` with `frame`, as the engine plans them now.
fn plan(s: &SharedSession, g: u64, frame: Rect) -> GroupArranged {
    let guard = s.lock().unwrap();
    let knife = flatcraft_engine::commands::knife_of(&guard);
    pass::plan_for(&guard.doc().document, ObjectId(g), frame, knife)
}

/// The box of the objects of unit `key` as placed now (the engine's
/// Arrange once box).
fn unit_box(s: &SharedSession, key: u64) -> Rect {
    let guard = s.lock().unwrap();
    let knife = flatcraft_engine::commands::knife_of(&guard);
    let doc = &guard.doc().document;
    let tree = doc.tree();
    tree.leaves_of(ObjectId(key))
        .into_iter()
        .filter_map(|l| flatcraft_engine::commands::arrange_bounds(doc.get(l)?, knife))
        .reduce(|a, b| a.union(b))
        .unwrap()
}

fn transforms(s: &SharedSession) -> Vec<flatcraft_core::transform::Transform> {
    s.lock()
        .unwrap()
        .doc()
        .document
        .objects
        .iter()
        .map(|o| o.transform)
        .collect()
}

/// Every entry of `entries`, submenus walked, with the id of the submenu
/// it is in.
fn leaves_in<'a>(entries: &'a [Entry], sub: &'a str, out: &mut Vec<(&'a str, &'a Cmd)>) {
    for e in entries {
        match e {
            Entry::Item(l) => out.push((sub, &l.cmd)),
            Entry::Sub(s) => leaves_in(&s.entries, &s.id, out),
            _ => {}
        }
    }
}

#[test]
fn the_action_is_in_the_ribbon_the_menu_and_the_right_click_menu() {
    let t = tools::by_id("auto_arrange_group").unwrap();
    assert_eq!(t.act, Act::AutoArrangeGroup);
    assert_eq!(t.title, "Auto-arrange group");
    assert_eq!(t.group, GroupId::Arrange);
    assert_eq!(t.style, Style::Small);
    assert_eq!(t.section, Some(Section::Group));
    assert_eq!(t.description, auto_group::CARD);
    // After Ungroup in the table.
    let at = |id: &str| tools::TOOLS.iter().position(|t| t.id == id).unwrap();
    assert_eq!(at("auto_arrange_group"), at("ungroup") + 1);

    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let [a, b, _] = squares(&s);
    select(&s, &[a, b]);
    let (mut h, _) = rig(&dir, s.clone());
    // The ribbon: a row of the Arrange group's list.
    h.get_by_role_and_label(Role::Button, GroupId::Arrange.def().title)
        .click();
    h.run_plan();
    assert!(h.query_by_label(&t.row_name()).is_some());
    h.key_press(Key::Escape);
    h.run_plan();
    // The menu bar: Object > Arrange.
    let sn = snap(&mut h);
    let a_ = app(&h);
    let m = MenuModel::build(&MenuInput {
        workspace: a_.ui.workspace,
        snap: Some(&sn),
        prepare: &a_.ui.prepare,
        show_debug: false,
        can_undo: true,
        can_redo: false,
        text_focused: false,
        send_ready: false,
        selected_ready: false,
        recent: &[],
        modal: false,
    });
    let mut all = Vec::new();
    for menu in &m.menus {
        leaves_in(&menu.entries, &menu.id, &mut all);
    }
    assert!(
        all.iter()
            .any(|(sub, cmd)| *sub == "arrange" && **cmd == Cmd::Tool("auto_arrange_group")),
        "not in Object > Arrange"
    );
    // The right-click menu, after Ungroup.
    let items: Vec<Item> = context_menu::items(&sn, &app(&h).ui.prepare, &[a, b])
        .into_iter()
        .flatten()
        .collect();
    let ungroup = items.iter().position(|i| *i == Item::Ungroup).unwrap();
    assert_eq!(items.get(ungroup + 1), Some(&Item::AutoArrangeGroup));
    assert_eq!(
        Item::AutoArrangeGroup.why(&sn, &app(&h).ui.prepare, &[a, b]),
        None
    );
}

#[test]
fn the_action_is_dimmed_with_its_reason() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let [a, b, c] = squares(&s);
    make_group(&s, &[a, b], Rect::new(10.0, 10.0, 150.0, 90.0));
    let (mut h, _) = rig(&dir, s.clone());
    let t = tools::by_act(Act::AutoArrangeGroup);
    let sn = snap(&mut h);
    assert_eq!(t.blocked(&sn), Some(NEEDS_OBJECTS));
    select(&s, &[a, b]);
    let sn = snap(&mut h);
    assert_eq!(t.blocked(&sn), Some(NO_NESTING));
    // A member picked inside, with another object: it lies in one.
    select(&s, &[a, c]);
    let sn = snap(&mut h);
    assert_eq!(t.blocked(&sn), Some(NO_NESTING));
    select(&s, &[c]);
    let sn = snap(&mut h);
    assert_eq!(t.blocked(&sn), None);
    // The row in the ribbon's list is dimmed with the reason.
    select(&s, &[a, b]);
    h.run_plan();
    h.get_by_role_and_label(Role::Button, GroupId::Arrange.def().title)
        .click();
    h.run_plan();
    assert!(common::prepare::disabled(&h, &t.row_name()));
}

#[test]
fn dragging_a_frame_makes_the_group_in_one_step() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let [a, b, _] = squares(&s);
    select(&s, &[a, b]);
    let (mut h, _) = rig(&dir, s.clone());
    open_panel(&mut h, "Auto-arrange group");
    assert!(app(&h).ui.prepare.frame_tool.is_some());
    // The canvas says what to do.
    assert!(
        common::painted_texts(&h)
            .iter()
            .any(|t| t == auto_group::FRAME_PROMPT)
    );
    let v = known_view(&mut h, kurbo::Point::new(120.0, 60.0));
    let steps = undo_len(&s);
    drag(&mut h, at(&v, 10.0, 10.0), at(&v, 160.0, 100.0));
    common::wait_for_workers(&mut h);
    assert!(app(&h).ui.prepare.frame_tool.is_none());
    assert_eq!(undo_len(&s), steps + 1);
    let groups = auto_groups(&s);
    assert_eq!(groups.len(), 1);
    assert!(
        near_rect(groups[0].1, Rect::new(10.0, 10.0, 160.0, 100.0), 0.5),
        "{:?}",
        groups[0].1
    );
    let tree = s.lock().unwrap().doc().document.tree();
    let mut members: Vec<u64> = tree
        .leaves_of(ObjectId(groups[0].0))
        .iter()
        .map(|i| i.0)
        .collect();
    members.sort_unstable();
    assert_eq!(members, vec![a, b]);
}

#[test]
fn a_click_takes_the_suggested_frame_and_esc_cancels() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let [a, b, _] = squares(&s);
    select(&s, &[a, b]);
    let (mut h, _) = rig(&dir, s.clone());
    // Esc cancels: nothing is made.
    open_panel(&mut h, "Auto-arrange group");
    let v = known_view(&mut h, kurbo::Point::new(120.0, 60.0));
    let steps = undo_len(&s);
    press(&mut h, Modifiers::NONE, Key::Escape);
    assert!(app(&h).ui.prepare.frame_tool.is_none());
    click_at(&mut h, at(&v, 180.0, 150.0));
    assert_eq!(undo_len(&s), steps);
    assert!(auto_groups(&s).is_empty());
    // A click takes the box of the objects.
    select(&s, &[a, b]);
    h.run_plan();
    open_panel(&mut h, "Auto-arrange group");
    let suggestion = app(&h).ui.prepare.frame_tool.as_ref().unwrap().suggestion;
    let v = known_view(&mut h, kurbo::Point::new(120.0, 60.0));
    click_at(&mut h, at(&v, 180.0, 150.0));
    common::wait_for_workers(&mut h);
    assert_eq!(undo_len(&s), steps + 1);
    let groups = auto_groups(&s);
    assert_eq!(groups.len(), 1);
    assert!(
        near_rect(groups[0].1, suggestion, 1e-9),
        "{:?}",
        groups[0].1
    );
    assert!(near_rect(
        suggestion,
        Rect::new(20.0, 20.0, 130.0, 70.0),
        0.5
    ));
}

/// Presses on `from` and moves to `to` in steps, the button held.
fn hold_drag(h: &mut AppHarness, from: Pos2, to: Pos2) {
    h.hover_at(from);
    h.run_plan();
    h.drag_at(from);
    h.run_plan();
    for t in [0.25, 0.5, 0.75, 1.0] {
        h.hover_at(from + (to - from) * t);
        h.run_plan();
    }
}

fn preview(h: &mut AppHarness) -> (u64, Rect, GroupArranged) {
    snap(h).frame_preview.expect("a frame resize previews")
}

#[test]
fn resizing_the_frame_previews_live_and_is_one_step_on_release() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let [a, b, _] = squares(&s);
    let frame = Rect::new(10.0, 10.0, 150.0, 90.0);
    let g = make_group(&s, &[a, b], frame);
    select(&s, &[a, b]);
    let (mut h, v) = rig(&dir, s.clone());
    let steps = undo_len(&s);
    // The right side's handle, dragged left: the frame gets narrower.
    let from = at(&v, 150.0, 50.0);
    let to = at(&v, 120.0, 50.0);
    hold_drag(&mut h, from, to);
    assert!(matches!(
        app(&h).ui.prepare.drag,
        Some(Drag::FrameSize { .. })
    ));
    let (pg, live, arranged) = preview(&mut h);
    assert_eq!(pg, g);
    assert!(
        near_rect(live, Rect::new(10.0, 10.0, 120.0, 90.0), 0.5),
        "{live:?}"
    );
    assert_eq!(arranged, plan(&s, g, live));
    // Nothing changed yet.
    assert_eq!(undo_len(&s), steps);
    h.drop_at(to);
    h.run_plan();
    common::wait_for_workers(&mut h);
    assert_eq!(undo_len(&s), steps + 1);
    assert_eq!(auto_groups(&s), vec![(g, live)]);
    for p in &arranged.places {
        assert!(
            near_rect(unit_box(&s, p.key.0), p.at, 1e-6),
            "{:?} {:?}",
            unit_box(&s, p.key.0),
            p.at
        );
    }
}

#[test]
fn the_preview_prepares_once_per_drag() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let [a, b, c] = squares(&s);
    let g = make_group(&s, &[a, b], Rect::new(10.0, 10.0, 150.0, 90.0));
    let _ = c;
    select(&s, &[a, b]);
    let (mut h, v) = rig(&dir, s.clone());
    let from = at(&v, 150.0, 90.0);
    h.hover_at(from);
    h.run_plan();
    h.drag_at(from);
    h.run_plan();
    let mut first: Option<(u64, Arc<pass::Prepared>)> = None;
    for (i, x) in [160.0, 175.0, 190.0, 210.0].into_iter().enumerate() {
        h.hover_at(at(&v, x, 100.0 + i as f64));
        h.run_plan();
        let (pg, live, arranged) = preview(&mut h);
        assert_eq!(pg, g);
        assert_eq!(arranged, plan(&s, g, live));
        let (_, _, rev, p) = app(&h).ui.prepare.frame_prepared.clone().unwrap();
        match &first {
            None => first = Some((rev, p.0.clone())),
            Some((r, q)) => {
                assert_eq!(*r, rev);
                assert!(Arc::ptr_eq(q, &p.0), "prepared again");
            }
        }
    }
    h.drop_at(at(&v, 210.0, 103.0));
    h.run_plan();
    assert!(app(&h).ui.prepare.frame_prepared.is_none());
}

#[test]
fn the_selection_box_and_position_fields_show_the_frame() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let [a, b, _] = squares(&s);
    let frame = Rect::new(10.0, 10.0, 150.0, 90.0);
    make_group(&s, &[a, b], frame);
    select(&s, &[a, b]);
    let (mut h, _) = rig(&dir, s.clone());
    let sn = snap(&mut h);
    assert_eq!(canvas::selection_box(&sn), Some(frame));
    assert_eq!(canvas::grips(&sn), Grips::Frame);
    let f = app(&h).ui.prepare.fields.clone();
    let num = |t: &str| t.parse::<f64>().unwrap();
    assert!((num(&f.x) - 10.0).abs() < 1e-6, "{}", f.x);
    assert!((num(&f.y) - 10.0).abs() < 1e-6, "{}", f.y);
    assert!((num(&f.width) - 140.0).abs() < 1e-6, "{}", f.width);
    assert!((num(&f.height) - 80.0).abs() < 1e-6, "{}", f.height);
    // A member picked inside shows its own box.
    select(&s, &[a]);
    h.run_plan();
    let sn = snap(&mut h);
    assert_ne!(canvas::selection_box(&sn), Some(frame));
}

#[test]
fn overflow_members_get_the_does_not_fit_look() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let [a, b, _] = squares(&s);
    // Room for one square only.
    make_group(&s, &[a, b], Rect::new(10.0, 10.0, 75.0, 75.0));
    let (mut h, v) = rig(&dir, s.clone());
    h.run_plan();
    let sn = snap(&mut h);
    let over: Vec<u64> = sn
        .objects
        .iter()
        .filter(|o| o.overflow)
        .map(|o| o.id)
        .collect();
    assert_eq!(over.len(), 1);
    let b_box = sn.object(over[0]).unwrap().arrange_bounds().unwrap();
    let screen = v.rect_to_screen(b_box);
    let warn = app(&h).tokens.warn;
    let marked = common::painted(&h).into_iter().any(|sh| match sh {
        egui::Shape::Rect(r) => {
            r.stroke.color == warn
                && (r.rect.min - screen.min).length() < 2.0
                && (r.rect.max - screen.max).length() < 2.0
        }
        _ => false,
    });
    assert!(marked, "no warning box around the object that does not fit");
}

#[test]
fn turning_an_auto_arrange_group_is_dimmed_with_the_reason() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let [a, b, c] = squares(&s);
    make_group(&s, &[a, b], Rect::new(10.0, 10.0, 150.0, 90.0));
    select(&s, &[a, b]);
    let (mut h, _) = rig(&dir, s.clone());
    let turns = [
        Act::Rotate,
        Act::RotateLeft,
        Act::RotateRight,
        Act::MirrorHorizontal,
        Act::MirrorVertical,
        Act::CircularPattern,
    ];
    let check = |h: &mut AppHarness| {
        let sn = snap(h);
        for act in turns {
            assert_eq!(tools::by_act(act).blocked(&sn), Some(NO_TURN), "{act:?}");
        }
        assert_eq!(ribbon::field_why(SizeField::Angle, &sn), Some(NO_TURN));
        let ids: Vec<u64> = sn.selection.iter().copied().collect();
        assert_eq!(
            Item::RotateLeft.why(&sn, &app(h).ui.prepare, &ids),
            Some(NO_TURN)
        );
        // The pinned buttons are dimmed.
        assert!(common::prepare::disabled(
            h,
            &tools::by_act(Act::RotateLeft).button_name()
        ));
    };
    h.run_plan();
    check(&mut h);
    // A plain group that holds one: the same.
    exec(&s, "object.group", json!({ "ids": [a, b, c] }));
    select(&s, &[a, b, c]);
    h.run_plan();
    check(&mut h);
    // A member picked alone still turns.
    select(&s, &[a]);
    h.run_plan();
    let sn = snap(&mut h);
    assert_eq!(tools::by_act(Act::RotateLeft).blocked(&sn), None);
}

#[test]
fn moving_a_member_is_dimmed_with_the_reason() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let [a, b, c] = squares(&s);
    let g = make_group(&s, &[a, b], Rect::new(10.0, 10.0, 150.0, 90.0));
    select(&s, &[a]);
    let (mut h, _) = rig(&dir, s.clone());
    let doc = s.lock().unwrap().doc().id();
    app_mut(&mut h).ui.prepare.entered = Some((doc, g));
    h.run_plan();
    let sn = snap(&mut h);
    assert_eq!(sn.entered, Some(g));
    for act in [
        Act::Align(AlignMode::Left, AlignTo::Selection),
        Act::Align(AlignMode::Top, AlignTo::Area),
        Act::DistributeHorizontal,
        Act::ArrangeOnce,
        Act::ArrangeOncePanel,
    ] {
        assert_eq!(
            tools::by_act(act).blocked(&sn),
            Some(MEMBER_PLACED),
            "{act:?}"
        );
    }
    assert_eq!(
        auto_group::auto_refusal(&sn, Act::MoveCopy),
        Some(MEMBER_PLACED)
    );
    // Move / Copy still opens: it copies a member.
    assert_eq!(tools::by_act(Act::MoveCopy).blocked(&sn), None);
    for f in [SizeField::X, SizeField::Y] {
        assert_eq!(ribbon::field_why(f, &sn), Some(MEMBER_PLACED));
    }
    assert!(common::prepare::disabled(
        &h,
        &tools::by_act(Act::ArrangeOnce).button_name()
    ));
    // An arrow key sends nothing.
    let steps = undo_len(&s);
    let before = transforms(&s);
    press(&mut h, Modifiers::NONE, Key::ArrowRight);
    assert_eq!(undo_len(&s), steps);
    assert_eq!(transforms(&s), before);
    // An object outside the group still nudges.
    select(&s, &[c]);
    h.run_plan();
    press(&mut h, Modifiers::NONE, Key::ArrowRight);
    assert_eq!(undo_len(&s), steps + 1);
}

#[test]
fn scaling_a_mixed_selection_is_dimmed_with_the_reason() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let [a, b, c] = squares(&s);
    make_group(&s, &[a, b], Rect::new(10.0, 10.0, 150.0, 90.0));
    select(&s, &[a, b, c]);
    let (mut h, _) = rig(&dir, s.clone());
    let sn = snap(&mut h);
    for f in [SizeField::Width, SizeField::Height, SizeField::Percent] {
        assert_eq!(ribbon::field_why(f, &sn), Some(HOLDS_AUTO_SCALE), "{f:?}");
    }
    assert_eq!(canvas::grips(&sn), Grips::Refused);
    // The group alone scales: its frame.
    select(&s, &[a, b]);
    h.run_plan();
    let sn = snap(&mut h);
    for f in [SizeField::Width, SizeField::Height, SizeField::Percent] {
        assert_eq!(ribbon::field_why(f, &sn), None, "{f:?}");
    }
}
