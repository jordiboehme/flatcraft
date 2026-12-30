//! Auto-arrange groups in the window: the action that makes one with a
//! frame drawn on the mat, the frame's handles with the live preview, the
//! look of objects that do not fit, and the actions a group refuses,
//! dimmed with the engine's reasons.

use crate::common;
use common::RunPlan;

use std::sync::Arc;

use common::prepare::{drag, known_view, open_panel, press, select};
use common::{
    AppHarness, app, app_mut, click_at, harness, import_square, session, to_layout, undo_len,
};
use egui::accesskit::Role;
use egui::{Key, Modifiers, Pos2};
use egui_kittest::kittest::{NodeT as _, Queryable as _};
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
    to_layout(&mut h);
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
    pass::plan_for(
        &guard.doc().document,
        ObjectId(g),
        frame,
        knife,
        &Default::default(),
        &Default::default(),
    )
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
        can_undo: true,
        can_redo: false,
        text_focused: false,
        send_ready: false,
        selected_ready: false,
        file_ready: false,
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
    // Wide enough for the buttons of Arrange.
    h.set_size(egui::vec2(1560.0, 900.0));
    h.run_plan();
    assert!(common::prepare::disabled(
        &h,
        &tools::by_act(Act::ArrangeOnce).button_name()
    ));
    // An arrow key sends nothing, and a toast says why.
    let steps = undo_len(&s);
    let before = transforms(&s);
    let shown = toasts(&h).len();
    press(&mut h, Modifiers::NONE, Key::ArrowRight);
    assert_eq!(undo_len(&s), steps);
    assert_eq!(transforms(&s), before);
    let now = toasts(&h);
    assert_eq!(now.len(), shown + 1, "{now:?}");
    assert_eq!(now.last().map(String::as_str), Some(MEMBER_PLACED));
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

/// Hovers `p` and tells whether a card that says `text` shows.
fn card_at(h: &mut AppHarness, p: Pos2, text: &str) -> bool {
    let text = &flatcraft::ui::groups::full(text);
    h.ctx
        .global_style_mut(|st| st.interaction.tooltip_delay = 0.0);
    common::wait_for_workers(h);
    h.hover_at(p);
    h.run_plan();
    h.run_plan();
    let found = h.query_all_by_label_contains(text).next().is_some();
    h.hover_at(egui::pos2(1.0, 1.0));
    h.run_plan();
    found
}

/// A point of `frame` that no object covers, on a 5 mm grid.
fn empty_spot(sn: &Snapshot, frame: Rect) -> kurbo::Point {
    let boxes: Vec<Rect> = sn
        .objects
        .iter()
        .filter_map(|o| o.arrange_bounds())
        .map(|b| b.inflate(3.0, 3.0))
        .collect();
    let mut y = frame.y0 + 3.0;
    while y < frame.y1 - 3.0 {
        let mut x = frame.x0 + 3.0;
        while x < frame.x1 - 3.0 {
            let p = kurbo::Point::new(x, y);
            if !boxes.iter().any(|b| b.contains(p)) {
                return p;
            }
            x += 5.0;
        }
        y += 5.0;
    }
    panic!("no empty spot in {frame:?}");
}

#[test]
fn the_canvas_cards_say_the_reasons_on_hover() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let [a, b, c] = squares(&s);
    // Wide and low: one square fits, the other does not.
    let frame = Rect::new(10.0, 10.0, 100.0, 70.0);
    let g = make_group(&s, &[a, b], frame);
    let (mut h, v) = rig(&dir, s.clone());
    h.run_plan();
    let sn = snap(&mut h);
    let over: Vec<u64> = sn
        .objects
        .iter()
        .filter(|o| o.overflow)
        .map(|o| o.id)
        .collect();
    assert_eq!(over.len(), 1, "one object does not fit");
    let note =
        flatcraft_engine::auto_group::overflow_note(flatcraft_engine::auto_group::Kind::Arrange, 1);
    let centre = |sn: &Snapshot, id: u64| {
        let b = sn.object(id).unwrap().arrange_bounds().unwrap();
        at(&v, b.center().x, b.center().y)
    };
    // The overflow note on a member that fits, on the one that does not,
    // and on the empty frame.
    let placed = if over[0] == a { b } else { a };
    assert!(card_at(&mut h, centre(&sn, placed), &note), "member");
    assert!(card_at(&mut h, centre(&sn, over[0]), &note), "overflow");
    let spot = empty_spot(&sn, frame);
    assert!(card_at(&mut h, at(&v, spot.x, spot.y), &note), "frame");

    // The whole group: the frame handles and the rotate zone.
    select(&s, &[a, b]);
    h.run_plan();
    assert!(card_at(
        &mut h,
        at(&v, frame.x1, frame.center().y),
        auto_group::FRAME_HANDLE_CARD
    ));
    // Just outside a corner, within the rotate reach.
    let corner = at(&v, frame.x1, frame.y0) + egui::vec2(10.0, -10.0);
    assert!(card_at(&mut h, corner, NO_TURN), "rotate zone");

    // With an object outside: the handles are dimmed and say why.
    select(&s, &[a, b, c]);
    h.run_plan();
    let sn = snap(&mut h);
    assert_eq!(canvas::grips(&sn), Grips::Refused);
    let bx = canvas::selection_box(&sn).unwrap();
    assert!(card_at(&mut h, at(&v, bx.x1, bx.y1), HOLDS_AUTO_SCALE));
    let corner = at(&v, bx.x1, bx.y0) + egui::vec2(10.0, -10.0);
    assert!(card_at(&mut h, corner, NO_TURN), "rotate zone, mixed");

    // A member picked inside the group: its card says it is placed.
    let doc = s.lock().unwrap().doc().id();
    app_mut(&mut h).ui.prepare.entered = Some((doc, g));
    select(&s, &[placed]);
    h.run_plan();
    let sn = snap(&mut h);
    assert!(
        card_at(&mut h, centre(&sn, placed), MEMBER_PLACED),
        "member picked"
    );
}

#[test]
fn a_group_of_one_object_acts_as_the_group() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let [a, _, _] = squares(&s);
    let frame = Rect::new(10.0, 10.0, 80.0, 80.0);
    let g = make_group(&s, &[a], frame);
    select(&s, &[a]);
    let (mut h, v) = rig(&dir, s.clone());
    h.run_plan();
    // Duplicate: a second group with its own frame, the first unchanged.
    let steps = undo_len(&s);
    press(&mut h, Modifiers::COMMAND, Key::D);
    common::wait_for_workers(&mut h);
    assert_eq!(undo_len(&s), steps + 1);
    let groups = auto_groups(&s);
    assert_eq!(groups.len(), 2, "{groups:?}");
    assert!(groups.contains(&(g, frame)));
    {
        let guard = s.lock().unwrap();
        let tree = guard.doc().document.tree();
        assert_eq!(tree.leaves_of(ObjectId(g)), vec![ObjectId(a)]);
    }
    // The right-click menu: Align is not refused, and Align right (to the
    // cutting area) moves the frame.
    select(&s, &[a]);
    app_mut(&mut h).ui.prepare.fields.align_to_area = true;
    h.run_plan();
    let sn = snap(&mut h);
    let ids = [a];
    assert_eq!(Item::Align.why(&sn, &app(&h).ui.prepare, &ids), None);
    let p = at(&v, 45.0, 45.0);
    common::wait_for_workers(&mut h);
    h.event(egui::Event::PointerMoved(p));
    h.run_plan();
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton {
            pos: p,
            button: egui::PointerButton::Secondary,
            pressed,
            modifiers: Modifiers::NONE,
        });
    }
    h.run_plan();
    h.run_plan();
    let menu = h.get_by_role(Role::Menu);
    assert!(!menu.get_by_label("Align").accesskit_node().is_disabled());
    menu.get_by_label("Align").click();
    h.run_plan();
    let sub = h
        .query_all_by_role(Role::Menu)
        .find(|m| m.query_by_label("Align right").is_some())
        .expect("the Align submenu");
    sub.get_by_label("Align right").click();
    h.run_plan();
    common::wait_for_workers(&mut h);
    let moved = auto_groups(&s)
        .into_iter()
        .find(|(id, _)| *id == g)
        .unwrap()
        .1;
    assert!(moved.x0 > frame.x0 + 1.0, "the frame moved: {moved:?}");
    assert!((moved.width() - frame.width()).abs() < 1e-6);
}

#[test]
fn esc_during_a_frame_resize_cancels_it() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let [a, b, _] = squares(&s);
    let frame = Rect::new(10.0, 10.0, 150.0, 90.0);
    let g = make_group(&s, &[a, b], frame);
    select(&s, &[a, b]);
    let (mut h, v) = rig(&dir, s.clone());
    let steps = undo_len(&s);
    let to = at(&v, 120.0, 50.0);
    hold_drag(&mut h, at(&v, 150.0, 50.0), to);
    assert!(snap(&mut h).frame_preview.is_some());
    h.key_press(Key::Escape);
    h.run_plan();
    assert!(app(&h).ui.prepare.drag.is_none());
    assert!(snap(&mut h).frame_preview.is_none());
    h.drop_at(to);
    h.run_plan();
    common::wait_for_workers(&mut h);
    assert_eq!(undo_len(&s), steps);
    assert_eq!(auto_groups(&s), vec![(g, frame)]);
    assert_eq!(
        common::prepare::selection(&s),
        vec![a, b],
        "the selection stays"
    );
}

#[test]
fn the_frame_tool_ends_on_another_selection_or_workspace() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let [a, b, c] = squares(&s);
    select(&s, &[a, b]);
    let (mut h, _) = rig(&dir, s.clone());
    open_panel(&mut h, "Auto-arrange group");
    assert!(app(&h).ui.prepare.frame_tool.is_some());
    // Another selection (an agent, Objects, Select all, an undo).
    select(&s, &[c]);
    h.run_plan();
    assert!(app(&h).ui.prepare.frame_tool.is_none());
    // Another workspace.
    select(&s, &[a, b]);
    h.run_plan();
    open_panel(&mut h, "Auto-arrange group");
    assert!(app(&h).ui.prepare.frame_tool.is_some());
    app_mut(&mut h).ui.workspace = flatcraft::ui::Workspace::Prepare;
    h.run_plan();
    assert!(app(&h).ui.prepare.frame_tool.is_none());
}

#[test]
fn keep_aspect_follows_the_scale_rules() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let [a, b, c] = squares(&s);
    make_group(&s, &[a, b], Rect::new(10.0, 10.0, 150.0, 90.0));
    // A member turned by 30 degrees: the frame still resizes freely.
    exec(
        &s,
        "object.rotate",
        json!({ "ids": [a], "angle_deg": 30.0 }),
    );
    select(&s, &[a, b]);
    let (mut h, _) = rig(&dir, s.clone());
    h.run_plan();
    let sn = snap(&mut h);
    assert_eq!(canvas::aspect_lock(&sn, &[a, b]), None);
    assert!(!common::prepare::disabled(&h, "Keep aspect"));
    // With an object outside: dimmed with the reason.
    select(&s, &[a, b, c]);
    h.run_plan();
    assert!(common::prepare::disabled(&h, "Keep aspect"));
    let lock = h.get_by_label("Keep aspect").rect().center();
    assert!(card_at(&mut h, lock, HOLDS_AUTO_SCALE));
}

// ---------------------------------------------------------------- the Auto-arrange section

use flatcraft::ui::inspector::auto_group as section;
use flatcraft::ui::inspector::tool_card;
use flatcraft_engine::auto_group::overflow_note;
use flatcraft_engine::commands::meta;

/// The Auto-arrange value of group `g`.
fn settings(s: &SharedSession, g: u64) -> flatcraft_core::auto_arrange::AutoArrange {
    s.lock()
        .unwrap()
        .doc()
        .document
        .group_node(ObjectId(g))
        .and_then(|n| n.auto_arrange.clone())
        .expect("an Auto-arrange group")
}

/// The group `id` is in, if any.
fn parent(s: &SharedSession, id: u64) -> Option<u64> {
    s.lock()
        .unwrap()
        .doc()
        .document
        .tree()
        .parent(ObjectId(id))
        .map(|p| p.0)
}

/// Where the pointer shows the card of the row `label` with its widget at
/// `rect`. Both ways of Fit have cards of their own: the row's is on its label.
fn card_spot(label: &str, rect: egui::Rect) -> egui::Pos2 {
    match label {
        "Fit" => rect.left_center() - egui::vec2(40.0, 0.0),
        _ => rect.center(),
    }
}

/// Whether hovering the widget labelled `label` shows a card that holds
/// `text`.
fn hover_shows(h: &mut AppHarness, label: &str, text: &str) -> bool {
    let text = &flatcraft::ui::groups::full(text);
    h.ctx
        .global_style_mut(|st| st.interaction.tooltip_delay = 0.0);
    let before = h.query_all_by_label_contains(text).count();
    // The Layout tab has the name of the Layout row.
    let rect = h
        .query_all_by_label(label)
        .find(|n| n.accesskit_node().role() != Role::Tab)
        .unwrap_or_else(|| panic!("no {label}"))
        .rect();
    h.hover_at(card_spot(label, rect));
    h.run_plan();
    h.run_plan();
    let shown = h.query_all_by_label_contains(text).count() > before;
    h.hover_at(egui::pos2(1.0, 1.0));
    h.run_plan();
    shown
}

/// The texts of the toasts shown.
fn toasts(h: &AppHarness) -> Vec<String> {
    app(h).ui.toasts.iter().map(|t| t.text.clone()).collect()
}

/// Two squares in a group with room for both, selected whole.
fn grouped(dir: &tempfile::TempDir) -> (SharedSession, [u64; 3], u64) {
    let s = session(dir);
    let [a, b, c] = squares(&s);
    let g = make_group(&s, &[a, b], Rect::new(10.0, 10.0, 250.0, 90.0));
    select(&s, &[a, b]);
    (s, [a, b, c], g)
}

#[test]
fn the_section_shows_for_a_selected_group_with_every_row_and_card() {
    let dir = tempfile::tempdir().unwrap();
    let (s, [_, _, c], _) = grouped(&dir);
    let (mut h, _) = rig(&dir, s.clone());
    common::wait_for_workers(&mut h);
    assert!(
        h.query_by_role_and_label(Role::Button, section::TITLE)
            .is_some()
    );
    let rows = section::rows();
    for (label, card) in &rows {
        assert!(!card.contains("group."), "{label}: {card}");
        assert!(!card.contains('\u{2014}'), "{label}: {card}");
        assert!(hover_shows(&mut h, label, card), "{label} shows no card");
    }
    // Every row the engine's table has for the section's commands has
    // its row and card here.
    for m in meta::PARAMS
        .iter()
        .filter(|m| meta::SECTION_COMMANDS.contains(&m.command))
    {
        // `plain` turns the group back into a plain group: Ungroup and
        // the group's own action do that in the window, not a row.
        if m.command == "group.set_auto_arrange" && m.path == "plain" {
            continue;
        }
        let (command, path) = m.same_as.unwrap_or((m.command, m.path));
        let spec = tool_card::spec(command, path).unwrap();
        assert!(spec.card.is_some(), "{command} {path}: no card text");
        assert!(
            rows.iter()
                .any(|(l, card)| *l == spec.label && *card == tool_card::card_text(&spec)),
            "{} {}: no row",
            m.command,
            m.path
        );
    }
    for text in [
        section::SECTION_CARD,
        section::PACK_ONLY,
        section::GRID_NO_TURN,
    ] {
        assert!(!text.contains("group."), "{text}");
        assert!(!text.contains('\u{2014}'), "{text}");
    }
    // Another selection: no section.
    select(&s, &[c]);
    h.run_plan();
    assert!(
        h.query_by_role_and_label(Role::Button, section::TITLE)
            .is_none()
    );
}

#[test]
fn rows_that_do_not_apply_are_dimmed_with_their_reason() {
    let dir = tempfile::tempdir().unwrap();
    let (s, _, g) = grouped(&dir);
    let (mut h, _) = rig(&dir, s.clone());
    common::wait_for_workers(&mut h);
    // Pack tight: Across and Down wait.
    for label in ["Across", "Down"] {
        assert!(common::prepare::disabled(&h, label), "{label}");
        assert!(hover_shows(&mut h, label, section::PACK_ONLY), "{label}");
    }
    assert!(!common::prepare::disabled(&h, "Allow turning"));
    // Grid: Allow turning waits.
    exec(
        &s,
        "group.set_auto_arrange",
        json!({ "group_id": g, "layout": "grid" }),
    );
    h.run_plan();
    for label in ["Across", "Down"] {
        assert!(!common::prepare::disabled(&h, label), "{label}");
    }
    assert!(common::prepare::disabled(&h, "Allow turning"));
    assert!(hover_shows(&mut h, "Allow turning", section::GRID_NO_TURN));
}

#[test]
fn a_change_in_the_section_is_one_step_and_rearranges() {
    let dir = tempfile::tempdir().unwrap();
    let (s, [a, b, _], g) = grouped(&dir);
    let (mut h, _) = rig(&dir, s.clone());
    common::wait_for_workers(&mut h);
    let pick = |h: &mut AppHarness, combo: &str, choice: &str| {
        h.get_by_role_and_label(Role::ComboBox, combo).click();
        h.run_plan();
        let item = h
            .query_all_by_label(choice)
            .rfind(|n| n.accesskit_node().role() != Role::ComboBox)
            .unwrap_or_else(|| panic!("no {choice} in {combo}"))
            .rect()
            .center();
        click_at(h, item);
        h.run_plan();
        common::wait_for_workers(h);
    };
    let steps = undo_len(&s);
    pick(&mut h, "Layout", "Grid");
    assert_eq!(undo_len(&s), steps + 1);
    assert_eq!(
        settings(&s, g).layout,
        flatcraft_core::auto_arrange::Layout::Grid
    );
    // The same value again sends nothing.
    pick(&mut h, "Layout", "Grid");
    assert_eq!(undo_len(&s), steps + 1);
    let before = (unit_box(&s, a), unit_box(&s, b));
    pick(&mut h, "Across", "Spread");
    assert_eq!(undo_len(&s), steps + 2);
    assert_eq!(
        settings(&s, g).across,
        flatcraft_core::auto_arrange::Across::Spread
    );
    let after = (unit_box(&s, a), unit_box(&s, b));
    assert_ne!(before, after, "the members found new places");
    // The spacing: the same value is no step, out of range is refused.
    common::prepare::type_into(&mut h, "Spacing", "5");
    assert_eq!(undo_len(&s), steps + 2);
    common::prepare::type_into(&mut h, "Spacing", "200");
    h.key_press(Key::Escape);
    h.run_plan();
    assert_eq!(undo_len(&s), steps + 2);
    assert_eq!(settings(&s, g).spacing_mm, 5.0);
    common::prepare::type_into(&mut h, "Spacing", "8");
    assert_eq!(undo_len(&s), steps + 3);
    assert_eq!(settings(&s, g).spacing_mm, 8.0);
    // A switch: one step.
    h.get_by_label("Arrange around others").click();
    h.run_plan();
    assert_eq!(undo_len(&s), steps + 4);
    assert!(!settings(&s, g).around_others);
}

#[test]
fn the_overflow_line_says_how_many_do_not_fit() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let [a, b, c] = squares(&s);
    // Room for one square only.
    let g = make_group(&s, &[a, b, c], Rect::new(10.0, 10.0, 75.0, 75.0));
    select(&s, &[a, b, c]);
    let (mut h, _) = rig(&dir, s.clone());
    common::wait_for_workers(&mut h);
    // The line, and the document check's card says it too.
    assert!(
        h.query_by_label(section::OVERFLOW_LABEL).is_some(),
        "no overflow line"
    );
    let line = h.get_by_label(section::OVERFLOW_LABEL).rect();
    assert!(
        h.query_all_by_label(&overflow_note(
            flatcraft_engine::auto_group::Kind::Arrange,
            2
        ))
        .any(|n| (n.rect().center().y - line.center().y).abs() < 2.0
            && n.rect().left() >= line.left()),
        "the line does not say how many"
    );
    assert!(hover_shows(
        &mut h,
        section::OVERFLOW_LABEL,
        section::OVERFLOW_CARD
    ));
    // Room for all: the line goes.
    exec(
        &s,
        "group.set_auto_arrange",
        json!({ "group_id": g, "frame": { "x": 10.0, "y": 10.0, "w": 250.0, "h": 80.0 } }),
    );
    h.run_plan();
    common::wait_for_workers(&mut h);
    assert!(h.query_by_label(section::OVERFLOW_LABEL).is_none());
}

#[test]
fn the_layers_list_marks_an_auto_arrange_group() {
    let dir = tempfile::tempdir().unwrap();
    let (s, [_, _, c], _) = grouped(&dir);
    let d = import_square(&s);
    exec(&s, "object.group", json!({ "ids": [c, d] }));
    let (mut h, _) = rig(&dir, s.clone());
    h.run_plan();
    let icons = |h: &AppHarness, name: &str| {
        h.query_all_by_role(Role::Image)
            .filter(|n| n.accesskit_node().label().as_deref() == Some(name))
            .count()
    };
    assert_eq!(icons(&h, "Auto-arrange group"), 1);
    assert_eq!(icons(&h, "Group"), 1);
}

#[test]
fn dropping_an_object_on_a_frame_joins_the_group() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let [a, b, c] = squares(&s);
    let frame = Rect::new(10.0, 10.0, 190.0, 90.0);
    let g = make_group(&s, &[a, b], frame);
    let (mut h, v) = rig(&dir, s.clone());
    common::wait_for_workers(&mut h);
    app_mut(&mut h).ui.prepare.snapping.on = false;
    let steps = undo_len(&s);
    let from = at(&v, 225.0, 45.0);
    let to = at(&v, 170.0, 45.0);
    hold_drag(&mut h, from, to);
    // Over the frame: it is drawn solid, in the accent colour.
    let accent = app(&h).tokens.accent_layout;
    let screen = v.rect_to_screen(frame);
    let solid = common::painted(&h).into_iter().any(|sh| match sh {
        egui::Shape::Rect(r) => {
            r.stroke.color == accent
                && (r.rect.min - screen.min).length() < 2.0
                && (r.rect.max - screen.max).length() < 2.0
        }
        _ => false,
    });
    assert!(solid, "the frame under the pointer is not highlighted");
    h.drop_at(to);
    h.run_plan();
    common::wait_for_workers(&mut h);
    assert_eq!(undo_len(&s), steps + 1);
    assert_eq!(parent(&s, c), Some(g));
    let placed = unit_box(&s, c);
    assert!(
        frame.contains(placed.origin()) && frame.contains(kurbo::Point::new(placed.x1, placed.y1)),
        "arranged inside the frame: {placed:?}"
    );
    assert!(settings(&s, g).overflow.is_empty());
}

#[test]
fn dragging_a_member_out_of_the_frame_takes_it_out() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let [a, b, _] = squares(&s);
    let g = make_group(&s, &[a, b], Rect::new(10.0, 10.0, 150.0, 90.0));
    select(&s, &[a]);
    let (mut h, v) = rig(&dir, s.clone());
    let doc = s.lock().unwrap().doc().id();
    app_mut(&mut h).ui.prepare.entered = Some((doc, g));
    app_mut(&mut h).ui.prepare.snapping.on = false;
    common::wait_for_workers(&mut h);
    let was = unit_box(&s, a);
    let steps = undo_len(&s);
    let from = at(&v, was.center().x, was.center().y);
    let to = at(&v, was.center().x, was.center().y + 120.0);
    app_mut(&mut h).ui.toasts.clear();
    drag(&mut h, from, to);
    h.run_plan();
    common::wait_for_workers(&mut h);
    assert!(toasts(&h).is_empty(), "{:?}", toasts(&h));
    assert_eq!(undo_len(&s), steps + 1);
    assert_eq!(parent(&s, a), None);
    let now = unit_box(&s, a);
    assert!(
        near_rect(now, was + kurbo::Vec2::new(0.0, 120.0), 0.6),
        "{now:?} {was:?}"
    );
}

#[test]
fn a_member_dropped_inside_the_frame_goes_back_to_its_place() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let [a, b, _] = squares(&s);
    let g = make_group(&s, &[a, b], Rect::new(10.0, 10.0, 150.0, 90.0));
    select(&s, &[a]);
    let (mut h, v) = rig(&dir, s.clone());
    let doc = s.lock().unwrap().doc().id();
    app_mut(&mut h).ui.prepare.entered = Some((doc, g));
    common::wait_for_workers(&mut h);
    let was = unit_box(&s, a);
    let before = transforms(&s);
    let steps = undo_len(&s);
    let from = at(&v, was.center().x, was.center().y);
    let to = at(&v, was.center().x + 20.0, was.center().y + 5.0);
    app_mut(&mut h).ui.toasts.clear();
    drag(&mut h, from, to);
    h.run_plan();
    common::wait_for_workers(&mut h);
    // No command was sent, so none was refused.
    assert!(toasts(&h).is_empty(), "{:?}", toasts(&h));
    assert_eq!(undo_len(&s), steps);
    assert_eq!(transforms(&s), before);
    assert_eq!(parent(&s, a), Some(g));
    assert!(app(&h).ui.prepare.drag.is_none());
}

#[test]
fn a_base_shape_under_a_group_never_joins_by_a_drop() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    // A 200 mm base first, so it lies behind the squares.
    let base = import_square(&s);
    exec(
        &s,
        "object.scale",
        json!({ "ids": [base], "width_mm": 200.0, "anchor": "top_left" }),
    );
    exec(
        &s,
        "object.move",
        json!({ "ids": [base], "x_mm": 0.0, "y_mm": 0.0 }),
    );
    let [a, b, _] = squares(&s);
    let frame = Rect::new(10.0, 10.0, 190.0, 150.0);
    let r = exec(
        &s,
        "group.auto_arrange",
        json!({
            "ids": [a, b],
            "around_others": false,
            "frame": { "x": frame.x0, "y": frame.y0, "w": frame.width(), "h": frame.height() },
        }),
    );
    let g = r["group_id"].as_u64().unwrap();
    exec(&s, "object.select", json!({ "ids": [] }));
    let (mut h, v) = rig(&dir, s.clone());
    app_mut(&mut h).ui.prepare.snapping.on = false;
    common::wait_for_workers(&mut h);
    // A spot of the base in the frame that no square covers.
    let squares: Vec<Rect> = [a, b].map(|id| unit_box(&s, id).inflate(3.0, 3.0)).to_vec();
    let spot = (0..30)
        .flat_map(|i| (0..30).map(move |j| (i, j)))
        .map(|(i, j)| {
            kurbo::Point::new(
                frame.x0 + 3.0 + 5.0 * f64::from(i),
                frame.y0 + 3.0 + 5.0 * f64::from(j),
            )
        })
        .find(|p| {
            frame.contains(*p + kurbo::Vec2::new(5.0, 0.0))
                && !squares.iter().any(|b| b.contains(*p))
        })
        .expect("an empty spot");
    let was = unit_box(&s, base);
    let members = (unit_box(&s, a), unit_box(&s, b));
    let steps = undo_len(&s);
    app_mut(&mut h).ui.toasts.clear();
    drag(&mut h, at(&v, spot.x, spot.y), at(&v, spot.x + 5.0, spot.y));
    h.run_plan();
    common::wait_for_workers(&mut h);
    assert!(toasts(&h).is_empty(), "{:?}", toasts(&h));
    assert_eq!(undo_len(&s), steps + 1);
    assert_eq!(parent(&s, base), None, "the base joined the group");
    assert!(
        near_rect(unit_box(&s, base), was + kurbo::Vec2::new(5.0, 0.0), 0.6),
        "the base moved by 5 mm"
    );
    assert_eq!((unit_box(&s, a), unit_box(&s, b)), members);
    assert_eq!(settings(&s, g).frame, frame);
}

#[test]
fn the_layers_list_refuses_to_nest_auto_arrange_groups() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let [a, b, c] = squares(&s);
    let g1 = make_group(&s, &[a, b], Rect::new(10.0, 10.0, 150.0, 90.0));
    let d = import_square(&s);
    exec(
        &s,
        "object.move",
        json!({ "ids": [d], "dx_mm": 180.0, "dy_mm": 100.0 }),
    );
    let g2 = make_group(&s, &[c, d], Rect::new(190.0, 10.0, 320.0, 200.0));
    let (mut h, _) = rig(&dir, s.clone());
    common::wait_for_workers(&mut h);
    let row = |h: &AppHarness, g: u64| {
        let name = s
            .lock()
            .unwrap()
            .doc()
            .document
            .group_node(ObjectId(g))
            .unwrap()
            .name
            .clone();
        h.get_by_label(&format!("{name}, group of 2 objects"))
            .rect()
            .center()
    };
    let (from, to) = (row(&h, g1), row(&h, g2));
    let steps = undo_len(&s);
    drag(&mut h, from, to);
    h.run_plan();
    assert_eq!(parent(&s, g1), None);
    assert_eq!(undo_len(&s), steps);
    assert!(
        toasts(&h).iter().any(|t| t == NO_NESTING),
        "{:?}",
        toasts(&h)
    );
}

#[test]
fn a_member_dropped_on_another_frame_joins_that_group() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let [a, b, c] = squares(&s);
    let g1 = make_group(&s, &[a, b], Rect::new(10.0, 10.0, 150.0, 90.0));
    let other = Rect::new(10.0, 120.0, 250.0, 200.0);
    let g2 = make_group(&s, &[c], other);
    select(&s, &[a]);
    let (mut h, v) = rig(&dir, s.clone());
    let doc = s.lock().unwrap().doc().id();
    app_mut(&mut h).ui.prepare.entered = Some((doc, g1));
    app_mut(&mut h).ui.prepare.snapping.on = false;
    common::wait_for_workers(&mut h);
    let was = unit_box(&s, a);
    let steps = undo_len(&s);
    drag(
        &mut h,
        at(&v, was.center().x, was.center().y),
        at(&v, 200.0, 170.0),
    );
    h.run_plan();
    common::wait_for_workers(&mut h);
    assert_eq!(undo_len(&s), steps + 1);
    assert_eq!(parent(&s, a), Some(g2));
    assert_eq!(parent(&s, b), Some(g1));
}

/// A move drag of `ids` from `from` to `to`, mm, as the canvas starts it.
fn move_drag(sn: &Snapshot, ids: &[u64], from: kurbo::Point, to: kurbo::Point) -> Drag {
    Drag::Move {
        doc_id: sn.doc_id,
        ids: ids.to_vec(),
        start: from,
        current: to,
        offset: kurbo::Vec2::ZERO,
        shapes: None,
        join: auto_group::drag_join(sn, ids),
    }
}

#[test]
fn a_drop_tries_the_next_frame_when_the_top_one_is_ruled_out() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let [a, b, c] = squares(&s);
    // c (200..250, 20..70) overlaps the top frame only.
    let low = make_group(&s, &[a], Rect::new(10.0, 100.0, 200.0, 250.0));
    let top = make_group(&s, &[b], Rect::new(150.0, 20.0, 300.0, 150.0));
    {
        let guard = s.lock().unwrap();
        let groups = &guard.doc().document.groups;
        assert_eq!(
            groups.last().map(|g| g.id.0),
            Some(top),
            "top is drawn last"
        );
    }
    let (mut h, v) = rig(&dir, s.clone());
    app_mut(&mut h).ui.prepare.snapping.on = false;
    common::wait_for_workers(&mut h);
    // Let go where both frames are: the top one is ruled out, the low one
    // takes it.
    let sn = snap(&mut h);
    let to = kurbo::Point::new(175.0, 125.0);
    let d = move_drag(&sn, &[c], kurbo::Point::new(225.0, 45.0), to);
    assert_eq!(auto_group::drag_target(&sn, &d), Some(low));
    let steps = undo_len(&s);
    drag(&mut h, at(&v, 225.0, 45.0), at(&v, to.x, to.y));
    h.run_plan();
    common::wait_for_workers(&mut h);
    assert_eq!(undo_len(&s), steps + 1);
    assert_eq!(parent(&s, c), Some(low));
}

#[test]
fn the_highlight_never_promises_a_join_that_does_not_happen() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let [a, b, c] = squares(&s);
    let own = Rect::new(10.0, 10.0, 150.0, 90.0);
    let g1 = make_group(&s, &[a, b], own);
    // Another frame over the right part of g1's frame.
    let d = import_square(&s);
    exec(
        &s,
        "object.move",
        json!({ "ids": [d], "dx_mm": 120.0, "dy_mm": 120.0 }),
    );
    let g2 = make_group(&s, &[d], Rect::new(120.0, 50.0, 300.0, 250.0));
    let (mut h, _) = rig(&dir, s.clone());
    let doc = s.lock().unwrap().doc().id();
    common::wait_for_workers(&mut h);
    let both = kurbo::Point::new(140.0, 80.0);
    let doc_id = doc;
    // A member over its own frame, under the other frame: no highlight,
    // and the release sends nothing.
    select(&s, &[a]);
    app_mut(&mut h).ui.prepare.entered = Some((doc, g1));
    h.run_plan();
    let sn = snap(&mut h);
    let from = unit_box(&s, a).center();
    let m = move_drag(&sn, &[a], from, both);
    assert_eq!(auto_group::drag_target(&sn, &m), None);
    let Drag::Move { join, .. } = &m else {
        unreachable!()
    };
    assert!(auto_group::move_release(&sn, doc_id, &[a], join, both, both - from).is_none());
    // A member with an outside object over the other frame: no highlight,
    // and the release says why instead of a command.
    exec(&s, "object.select", json!({ "ids": [a, c] }));
    h.run_plan();
    let sn = snap(&mut h);
    let over = kurbo::Point::new(250.0, 200.0);
    let m = move_drag(&sn, &[a, c], from, over);
    assert_eq!(
        auto_group::drop_target(&sn, &[a, c], &auto_group::DragJoin::default(), over),
        Some(g2)
    );
    assert_eq!(auto_group::drag_target(&sn, &m), None);
    let Drag::Move { join, .. } = &m else {
        unreachable!()
    };
    match auto_group::move_release(&sn, doc_id, &[a, c], join, over, over - from) {
        Some(flatcraft::ui::Action::Error(t)) => {
            assert_eq!(t, auto_group::MIXED_DRAG);
            assert!(!t.contains('\u{2014}'));
        }
        other => panic!("{other:?}"),
    }
}

/// Auto-arrange group on one whole plain group turns that group into the
/// Auto-arrange group: its objects are its units and re-flow, instead of
/// one block inside a new group.
#[test]
fn the_frame_tool_on_one_plain_group_makes_it_auto_arrange() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let [a, b, c] = squares(&s);
    let g = exec(&s, "object.group", json!({ "ids": [a, b, c] }))["group_id"]
        .as_u64()
        .unwrap();
    select(&s, &[a, b, c]);
    let (mut h, _) = rig(&dir, s.clone());
    open_panel(&mut h, "Auto-arrange group");
    let tool = app(&h)
        .ui
        .prepare
        .frame_tool
        .clone()
        .expect("the frame tool");
    assert_eq!(tool.group_id, Some(g));
    match auto_group::frame_tool_action(&tool, Rect::new(10.0, 10.0, 200.0, 150.0)) {
        flatcraft::ui::Action::Run { params, .. } => {
            assert_eq!(params["group_id"], json!(g));
            assert!(params.get("ids").is_none(), "{params}");
        }
        other => panic!("{other:?}"),
    }
    let v = known_view(&mut h, kurbo::Point::new(120.0, 60.0));
    drag(&mut h, at(&v, 10.0, 10.0), at(&v, 200.0, 150.0));
    common::wait_for_workers(&mut h);
    let groups = auto_groups(&s);
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0].0, g, "the plain group itself");
    let guard = s.lock().unwrap();
    let doc = &guard.doc().document;
    assert_eq!(doc.groups.len(), 1, "no group inside a group");
    let units = pass::units(doc, ObjectId(g));
    let mut units: Vec<u64> = units.iter().map(|u| u.key.0).collect();
    units.sort_unstable();
    assert_eq!(units, vec![a, b, c]);
}

/// A plain group with other objects still sends the objects' ids: the
/// nested group is one unit.
#[test]
fn the_frame_tool_on_a_plain_group_and_more_sends_ids() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let [a, b, c] = squares(&s);
    exec(&s, "object.group", json!({ "ids": [a, b] }));
    select(&s, &[a, b, c]);
    let (mut h, _) = rig(&dir, s.clone());
    open_panel(&mut h, "Auto-arrange group");
    let tool = app(&h)
        .ui
        .prepare
        .frame_tool
        .clone()
        .expect("the frame tool");
    assert_eq!(tool.group_id, None);
}

/// The frame tool's prompt and the Kept view's "no plan" text share a
/// corner of the canvas: only the prompt shows while the tool waits.
#[test]
fn the_frame_prompt_is_not_drawn_over_the_no_plan_text() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let [a, b, c] = squares(&s);
    exec(
        &s,
        "object.set_cut",
        json!({ "ids": [a, b, c], "cut": false }),
    );
    select(&s, &[a, b]);
    let (mut h, _) = rig(&dir, s.clone());
    app_mut(&mut h).ui.prepare.show_kept_waste = true;
    common::wait_for_workers(&mut h);
    h.run_plan();
    let no_plan = flatcraft::ui::kept::NO_PLAN.to_string();
    assert!(
        common::painted_texts(&h).contains(&no_plan),
        "the setup shows the no plan text"
    );
    open_panel(&mut h, "Auto-arrange group");
    h.run_plan();
    let texts = common::painted_texts(&h);
    assert!(texts.iter().any(|t| t == auto_group::FRAME_PROMPT));
    assert!(!texts.contains(&no_plan), "{texts:?}");
}

/// Big selections stay cheap: the whole groups of the selection are
/// worked out once per snapshot, and every check reads that answer.
/// Runs the checks `rounds` times and returns how long that took.
fn checks_of_a_big_selection(rounds: usize) -> std::time::Duration {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let first = import_square(&s);
    let mut ids = vec![first];
    // Built in the document directly: the checks are the subject, not
    // the arranging of 1000 objects.
    let g = {
        let mut guard = s.lock().unwrap();
        let doc = &mut guard.doc_mut().document;
        let o = doc.get(ObjectId(first)).unwrap().clone();
        for k in 1..2000u64 {
            let mut copy = o.clone();
            copy.id = doc.take_id();
            // Apart, so no check of the design compares close pairs.
            copy.transform.center_mm.x += (k % 50) as f64 * 60.0;
            copy.transform.center_mm.y += (k / 50) as f64 * 60.0;
            ids.push(copy.id.0);
            doc.objects.push(copy);
        }
        let members: Vec<ObjectId> = ids[..1000].iter().map(|i| ObjectId(*i)).collect();
        doc.group_auto(
            &members,
            "Big".into(),
            flatcraft_core::auto_arrange::AutoArrange::new(Rect::new(0.0, 0.0, 300.0, 300.0)),
        )
        .0
    };
    exec(&s, "object.select", json!({ "ids": ids }));
    let (mut h, _) = rig(&dir, s.clone());
    let sn = snap(&mut h);
    // The snapshot holds the answer for its selection.
    assert_eq!(sn.whole.as_deref(), Some(&[g][..]));
    let sel: Vec<u64> = sn.selection.iter().copied().collect();
    let t = std::time::Instant::now();
    for _ in 0..rounds {
        for act in [
            Act::RotateLeft,
            Act::MirrorHorizontal,
            Act::Align(AlignMode::Left, AlignTo::Selection),
            Act::DistributeHorizontal,
            Act::ArrangeOnce,
        ] {
            let _ = auto_group::auto_refusal(&sn, act);
        }
        let _ = auto_group::scale_refusal(&sn);
        let _ = auto_group::whole_alone(&sn, &sel);
    }
    let took = t.elapsed();
    // Other ids than the selection get their own answer, not the
    // snapshot's.
    assert_eq!(auto_group::whole_groups(&sn, &ids[..1000]), vec![g]);
    assert!(auto_group::whole_groups(&sn, &ids[..999]).is_empty());
    assert!(auto_group::whole_groups(&sn, &ids[1000..]).is_empty());
    took
}

#[test]
fn whole_groups_of_a_big_selection_are_found() {
    checks_of_a_big_selection(1);
}

#[test]
#[ignore = "speed test, run by hand: cargo test -p flatcraft --test all auto_group:: -- --ignored"]
fn whole_groups_of_a_big_selection_are_cheap() {
    // About 20 ms here; the budget only catches a check that grows with
    // groups times selection again.
    let took = checks_of_a_big_selection(50);
    assert!(
        took < std::time::Duration::from_secs(1),
        "350 checks of 2000 objects took {took:?}"
    );
}

// ---------------------------------------------------------------- Auto-copy groups

/// Makes an Auto-copy group of `id` with `frame` (and a set `count`), and
/// selects nothing.
fn copy_group(s: &SharedSession, id: u64, frame: Rect, count: Option<u32>) -> u64 {
    let r = exec(
        s,
        "group.auto_copy",
        json!({
            "id": id,
            "frame": { "x": frame.x0, "y": frame.y0, "w": frame.width(), "h": frame.height() },
            "count": count,
        }),
    );
    exec(s, "object.select", json!({ "ids": [] }));
    r["group_id"].as_u64().unwrap()
}

/// The units of group `g`, in group order.
fn units(s: &SharedSession, g: u64) -> Vec<u64> {
    let tree = s.lock().unwrap().doc().document.tree();
    tree.children(Some(ObjectId(g)))
        .into_iter()
        .map(|u| u.0)
        .collect()
}

/// The objects of unit `u`.
fn leaves(s: &SharedSession, u: u64) -> Vec<u64> {
    let tree = s.lock().unwrap().doc().document.tree();
    tree.leaves_of(ObjectId(u))
        .into_iter()
        .map(|l| l.0)
        .collect()
}

fn is_auto_copy(s: &SharedSession, g: u64) -> bool {
    s.lock()
        .unwrap()
        .doc()
        .document
        .tree()
        .is_auto_copy(ObjectId(g))
}

/// The refusal text of command `id`, which must be refused.
fn refusal(s: &SharedSession, id: &str, params: Value) -> String {
    match s.lock().unwrap().execute(id, params, Origin::User) {
        Err(flatcraft_engine::CommandError::Refused(t)) => t,
        other => panic!("{id}: {other:?}"),
    }
}

/// The Auto-copy frame of the tests: two 50 mm squares side by side.
const COPY_FRAME: Rect = Rect::new(10.0, 10.0, 125.0, 70.0);

#[test]
fn the_new_rows_follow_the_auto_arrange_row() {
    use flatcraft_engine::prefs::RIBBON_PIN_IDS;
    let pin = |id: &str| RIBBON_PIN_IDS.iter().position(|p| *p == id).unwrap();
    assert_eq!(pin("auto_copy_group"), pin("auto_arrange_group") + 1);
    assert_eq!(pin("make_plain_group"), pin("auto_arrange_group") + 2);
    let row = |id: &str| tools::TOOLS.iter().position(|t| t.id == id).unwrap();
    assert_eq!(row("auto_copy_group"), row("auto_arrange_group") + 1);
    assert_eq!(row("make_plain_group"), row("auto_arrange_group") + 2);
    let copy = tools::by_id("auto_copy_group").unwrap();
    assert_eq!(copy.act, Act::AutoCopyGroup);
    assert_eq!(copy.title, "Auto-copy group");
    assert_eq!(copy.description, auto_group::COPY_CARD);
    assert_eq!(copy.section, Some(Section::Group));
    assert_eq!(copy.command(), Some("group.auto_copy"));
    let plain = tools::by_id("make_plain_group").unwrap();
    assert_eq!(plain.act, Act::MakePlainGroup);
    assert_eq!(plain.title, auto_group::MAKE_PLAIN_LABEL);
    assert_eq!(plain.title, "Turn into a normal group");
    assert_eq!(plain.description, auto_group::MAKE_PLAIN_CARD);
    assert_eq!(plain.section, Some(Section::Group));
    assert_eq!(plain.command(), Some("group.make_plain"));
    // The engine's command names the window action by this name.
    let title = s_command_title("group.make_plain");
    assert_eq!(title, auto_group::MAKE_PLAIN_LABEL);
    for t in [
        auto_group::COPY_CARD,
        auto_group::COPY_FRAME_PROMPT,
        auto_group::COPY_FRAME_HANDLE_CARD,
        auto_group::COPY_GROUP_CARD,
        auto_group::COPY_MIXED_DRAG,
        auto_group::MAKE_PLAIN_CARD,
        auto_group::MAKE_PLAIN_COPY_CARD,
    ] {
        assert!(!t.contains('\u{2014}'), "{t}");
        assert!(!t.contains("Auto-arrange"), "{t}");
    }

    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let [a, _, _] = squares(&s);
    select(&s, &[a]);
    let (mut h, _) = rig(&dir, s.clone());
    let sn = snap(&mut h);
    let a_ = app(&h);
    let m = MenuModel::build(&MenuInput {
        workspace: a_.ui.workspace,
        snap: Some(&sn),
        prepare: &a_.ui.prepare,
        can_undo: true,
        can_redo: false,
        text_focused: false,
        send_ready: false,
        selected_ready: false,
        file_ready: false,
        recent: &[],
        modal: false,
    });
    let mut all = Vec::new();
    for menu in &m.menus {
        leaves_in(&menu.entries, &menu.id, &mut all);
    }
    let in_arrange: Vec<&Cmd> = all
        .iter()
        .filter(|(sub, _)| *sub == "arrange")
        .map(|(_, c)| *c)
        .collect();
    let at = |id: &'static str| {
        in_arrange
            .iter()
            .position(|c| **c == Cmd::Tool(id))
            .unwrap_or_else(|| panic!("{id} not in Object > Arrange"))
    };
    assert_eq!(at("auto_copy_group"), at("auto_arrange_group") + 1);
    assert_eq!(at("make_plain_group"), at("auto_arrange_group") + 2);
    // The right-click menu.
    let items: Vec<Item> = context_menu::items(&sn, &app(&h).ui.prepare, &[a])
        .into_iter()
        .flatten()
        .collect();
    let i = items
        .iter()
        .position(|i| *i == Item::AutoArrangeGroup)
        .unwrap();
    assert_eq!(items.get(i + 1), Some(&Item::AutoCopyGroup));
    assert_eq!(items.get(i + 2), Some(&Item::MakePlainGroup));
    assert_eq!(
        Item::AutoCopyGroup.why(&sn, &app(&h).ui.prepare, &[a]),
        None
    );
    // The ribbon search finds them.
    let first = |q: &str| {
        ribbon::search(q, sn.doc_id)
            .first()
            .map(|h| h.title().to_string())
    };
    assert_eq!(first("Auto-copy").as_deref(), Some("Auto-copy group"));
    assert_eq!(
        first("normal group").as_deref(),
        Some("Turn into a normal group")
    );
}

/// The title of registry command `id`.
fn s_command_title(id: &str) -> String {
    flatcraft_engine::registry::get(id)
        .unwrap()
        .title()
        .to_string()
}

#[test]
fn dragging_a_frame_makes_an_auto_copy_group_in_one_step() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = import_square(&s);
    select(&s, &[a]);
    let (mut h, _) = rig(&dir, s.clone());
    open_panel(&mut h, "Auto-copy group");
    let tool = app(&h)
        .ui
        .prepare
        .frame_tool
        .clone()
        .expect("the frame tool");
    assert!(tool.copies);
    assert_eq!(tool.group_id, None);
    assert!(
        common::painted_texts(&h)
            .iter()
            .any(|t| t == auto_group::COPY_FRAME_PROMPT)
    );
    let v = known_view(&mut h, kurbo::Point::new(120.0, 60.0));
    // The frame tool stays a copy tool while the canvas re-starts it.
    h.run_plan();
    assert!(app(&h).ui.prepare.frame_tool.as_ref().unwrap().copies);
    let steps = undo_len(&s);
    drag(&mut h, at(&v, 10.0, 10.0), at(&v, 160.0, 100.0));
    common::wait_for_workers(&mut h);
    assert!(app(&h).ui.prepare.frame_tool.is_none());
    assert_eq!(undo_len(&s), steps + 1);
    let groups = auto_groups(&s);
    assert_eq!(groups.len(), 1);
    let g = groups[0].0;
    assert!(is_auto_copy(&s, g));
    assert!(
        near_rect(groups[0].1, Rect::new(10.0, 10.0, 160.0, 100.0), 0.5),
        "{:?}",
        groups[0].1
    );
    let m = units(&s, g);
    assert!(m.len() > 1, "{m:?}");
    assert_eq!(m[0], a);
}

#[test]
fn a_selected_group_can_be_the_source() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let [a, b, _] = squares(&s);
    exec(&s, "object.group", json!({ "ids": [a, b] }));
    select(&s, &[a, b]);
    let (mut h, _) = rig(&dir, s.clone());
    let sn = snap(&mut h);
    assert_eq!(tools::by_act(Act::AutoCopyGroup).blocked(&sn), None);
    open_panel(&mut h, "Auto-copy group");
    let v = known_view(&mut h, kurbo::Point::new(125.0, 70.0));
    let steps = undo_len(&s);
    drag(&mut h, at(&v, 10.0, 10.0), at(&v, 240.0, 130.0));
    common::wait_for_workers(&mut h);
    assert_eq!(undo_len(&s), steps + 1);
    let groups = auto_groups(&s);
    assert_eq!(groups.len(), 1);
    let g = groups[0].0;
    assert!(is_auto_copy(&s, g));
    let m = units(&s, g);
    assert!(m.len() > 1, "{m:?}");
    // Every unit is a copy of the group: two objects each.
    let tree = s.lock().unwrap().doc().document.tree();
    for u in &m {
        assert!(tree.is_group(ObjectId(*u)), "{u}");
        assert_eq!(leaves(&s, *u).len(), 2);
    }
}

#[test]
fn auto_copy_is_dimmed_with_its_reasons() {
    use flatcraft_engine::auto_group::NO_NESTING_COPY;
    use flatcraft_engine::auto_group::copies::{NOT_THIS_KIND, ONE_UNIT};
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let [a, b, c] = squares(&s);
    let d = import_square(&s);
    exec(&s, "object.move", json!({ "ids": [d], "dy_mm": 100.0 }));
    make_group(&s, &[a, b], Rect::new(10.0, 10.0, 150.0, 90.0));
    let tp = exec(
        &s,
        "tools.test_patterns",
        json!({ "preset": "peel_test", "place": "free_spot" }),
    )["id"]
        .as_u64()
        .unwrap();
    exec(&s, "object.select", json!({ "ids": [] }));
    let (mut h, _) = rig(&dir, s.clone());
    let t = tools::by_act(Act::AutoCopyGroup);
    let frame = json!({ "x": 0.0, "y": 150.0, "w": 120.0, "h": 60.0 });
    // Nothing selected.
    let sn = snap(&mut h);
    assert_eq!(t.blocked(&sn), Some(ONE_UNIT));
    assert_eq!(
        refusal(&s, "group.auto_copy", json!({ "frame": frame })),
        ONE_UNIT
    );
    // Two loose squares.
    select(&s, &[c, d]);
    let sn = snap(&mut h);
    assert_eq!(t.blocked(&sn), Some(ONE_UNIT));
    assert_eq!(
        refusal(&s, "group.auto_copy", json!({ "frame": frame })),
        ONE_UNIT
    );
    // A test pattern.
    select(&s, &[tp]);
    let sn = snap(&mut h);
    assert_eq!(t.blocked(&sn), Some(NOT_THIS_KIND));
    assert_eq!(
        refusal(&s, "group.auto_copy", json!({ "frame": frame })),
        NOT_THIS_KIND
    );
    // A member of an Auto-arrange group.
    select(&s, &[a]);
    let sn = snap(&mut h);
    assert_eq!(t.blocked(&sn), Some(NO_NESTING_COPY));
    assert_eq!(
        refusal(&s, "group.auto_copy", json!({ "frame": frame })),
        NO_NESTING_COPY
    );
    // One loose square: it can.
    select(&s, &[c]);
    let sn = snap(&mut h);
    assert_eq!(t.blocked(&sn), None);
    // The row in the ribbon's list is dimmed with the reason.
    select(&s, &[c, d]);
    h.run_plan();
    h.get_by_role_and_label(Role::Button, GroupId::Arrange.def().title)
        .click();
    h.run_plan();
    assert!(common::prepare::disabled(&h, &t.row_name()));
}

#[test]
fn turn_into_a_normal_group_is_one_step() {
    use flatcraft_engine::auto_group::{Kind, NOT_AUTO, outside_frame_note};
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let [a, b, c] = squares(&s);
    let d = import_square(&s);
    exec(
        &s,
        "object.move",
        json!({ "ids": [d], "dx_mm": 180.0, "dy_mm": 100.0 }),
    );
    exec(&s, "object.move", json!({ "ids": [b, c], "dy_mm": 150.0 }));
    exec(&s, "object.group", json!({ "ids": [b, c] }));
    // A set count of 4 in a frame for 2: 2 copies wait under the frame.
    let g = copy_group(&s, a, COPY_FRAME, Some(4));
    let waiting = settings(&s, g).overflow.len();
    assert_eq!(waiting, 2);
    let (mut h, _) = rig(&dir, s.clone());
    let t = tools::by_act(Act::MakePlainGroup);
    // A plain group or a loose object: dimmed.
    select(&s, &[b, c]);
    let sn = snap(&mut h);
    assert_eq!(t.blocked(&sn), Some(NOT_AUTO));
    select(&s, &[d]);
    let sn = snap(&mut h);
    assert_eq!(t.blocked(&sn), Some(NOT_AUTO));
    // The whole Auto-copy group: it can.
    let all: Vec<u64> = units(&s, g);
    select(&s, &all);
    let sn = snap(&mut h);
    assert_eq!(t.blocked(&sn), None);
    assert_eq!(t.live_description(&sn, &all), auto_group::MAKE_PLAIN_CARD);
    app_mut(&mut h).ui.toasts.clear();
    let steps = undo_len(&s);
    open_panel(&mut h, "Turn into a normal group");
    common::wait_for_workers(&mut h);
    assert_eq!(undo_len(&s), steps + 1);
    assert!(auto_groups(&s).is_empty());
    assert_eq!(units(&s, g), all, "the same group, now a normal one");
    let note = outside_frame_note(Kind::Copy, waiting);
    assert!(toasts(&h).contains(&note), "{:?}", toasts(&h));
    assert!(note.starts_with("2 copies"), "{note}");
}

#[test]
fn copy_actions_on_a_picked_copy_are_dimmed() {
    use flatcraft_engine::auto_group::copies::{
        BREAK_IN_COPY, COPIES_SELF, LINKS_STAY, ONLY_OWN, UNIT_SHAPE,
    };
    use flatcraft_engine::auto_group::{Kind, texts};
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let [a, b, x] = squares(&s);
    // b would take room in the frame.
    exec(&s, "object.move", json!({ "ids": [b], "dy_mm": 150.0 }));
    let g = copy_group(&s, a, COPY_FRAME, None);
    let m = units(&s, g);
    assert_eq!(m.len(), 2);
    exec(&s, "object.copy", json!({ "ids": [x] }));
    select(&s, &[m[1]]);
    let (mut h, _) = rig(&dir, s.clone());
    let doc = s.lock().unwrap().doc().id();
    app_mut(&mut h).ui.prepare.entered = Some((doc, g));
    h.run_plan();
    let sn = snap(&mut h);
    let why = |act: Act| tools::by_act(act).blocked(&sn);
    for act in [Act::Delete, Act::CutToClipboard] {
        assert_eq!(why(act), Some(COPIES_SELF), "{act:?}");
    }
    assert_eq!(why(Act::BreakApart), Some(BREAK_IN_COPY));
    assert_eq!(
        refusal(&s, "object.delete", json!({ "ids": [m[1]] })),
        COPIES_SELF
    );
    for act in [
        Act::Duplicate,
        Act::Copies,
        Act::RectangularPattern,
        Act::CircularPattern,
        Act::Offset,
        Act::Group,
    ] {
        assert_eq!(why(act), Some(ONLY_OWN), "{act:?}");
    }
    assert_eq!(
        refusal(&s, "object.duplicate", json!({ "ids": [m[1]] })),
        ONLY_OWN
    );
    assert_eq!(
        refusal(&s, "object.copies", json!({ "id": m[1], "count": 1 })),
        ONLY_OWN
    );
    assert_eq!(
        refusal(
            &s,
            "object.circular_copies",
            json!({ "ids": [m[1]], "count": 3 })
        ),
        ONLY_OWN
    );
    // Paste goes into the entered group.
    assert_eq!(sn.entered, Some(g));
    assert_eq!(why(Act::Paste), Some(ONLY_OWN));
    assert_eq!(why(Act::PasteInPlace), Some(ONLY_OWN));
    assert_eq!(
        refusal(&s, "object.paste", json!({ "group_id": g })),
        ONLY_OWN
    );
    // The right-click menu: Unlink says the links stay.
    let st = &app(&h).ui.prepare;
    assert_eq!(Item::UnlinkCopies.why(&sn, st, &[m[1]]), Some(LINKS_STAY));
    assert_eq!(
        refusal(&s, "object.unlink_copies", json!({ "ids": [m[1]] })),
        LINKS_STAY
    );
    // Move and align: the group places its copies.
    let placed = texts(Kind::Copy).member_placed;
    assert_eq!(
        auto_group::auto_refusal_for(&sn, Act::MoveCopy, &[m[1]]),
        Some(placed)
    );
    assert_eq!(
        auto_group::auto_refusal_for(&sn, Act::Align(AlignMode::Left, AlignTo::Area), &[m[1]]),
        Some(placed)
    );
    assert_eq!(
        refusal(&s, "object.move", json!({ "ids": [m[1]], "dx_mm": 1.0 })),
        placed
    );
    // A lone copy turns, and every copy follows.
    assert_eq!(why(Act::RotateRight), None);
    // Move / Copy opens, and its Copy mode is dimmed with the reason.
    open_panel(&mut h, "Move / Copy...");
    h.get_by_label("Copy").click();
    h.run_plan();
    let sn = snap(&mut h);
    let p = app(&h).ui.prepare.panel.clone().unwrap();
    assert_eq!(p.params(&sn).0, "object.duplicate");
    assert!(common::prepare::disabled(&h, "OK"));
    let steps = undo_len(&s);
    h.get_by_role_and_label(Role::Button, "OK").click();
    h.run_plan();
    assert_eq!(undo_len(&s), steps);
    // Break apart would put parts in place of a copy.
    let two = exec(
        &s,
        "object.import_svg",
        json!({
            "svg": r#"<svg xmlns="http://www.w3.org/2000/svg" width="200mm" height="200mm" viewBox="0 0 200 200"><rect x="0" y="0" width="20" height="20"/><rect x="30" y="0" width="20" height="20"/></svg>"#,
            "name": "two",
        }),
    )["id"]
        .as_u64()
        .unwrap();
    exec(&s, "object.move", json!({ "ids": [two], "dy_mm": 250.0 }));
    let g2 = copy_group(&s, two, Rect::new(0.0, 240.0, 120.0, 280.0), None);
    let m2 = units(&s, g2);
    assert!(m2.len() > 1);
    assert_eq!(
        refusal(&s, "object.break_apart", json!({ "ids": [m2[1]] })),
        BREAK_IN_COPY
    );

    // A whole copy of a group source keeps its shape.
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let [a, b, _] = squares(&s);
    let p = exec(&s, "object.group", json!({ "ids": [a, b] }))["group_id"]
        .as_u64()
        .unwrap();
    let g = copy_group(&s, p, Rect::new(10.0, 10.0, 240.0, 130.0), None);
    let m = units(&s, g);
    assert!(m.len() > 1);
    let copy = leaves(&s, m[1]);
    select(&s, &copy);
    let (mut h, _) = rig(&dir, s.clone());
    let doc = s.lock().unwrap().doc().id();
    app_mut(&mut h).ui.prepare.entered = Some((doc, g));
    h.run_plan();
    let sn = snap(&mut h);
    let why = |act: Act| tools::by_act(act).blocked(&sn);
    for act in [Act::RotateRight, Act::MirrorHorizontal] {
        assert_eq!(why(act), Some(UNIT_SHAPE), "{act:?}");
    }
    assert_eq!(auto_group::scale_refusal(&sn), Some(UNIT_SHAPE));
    assert_eq!(why(Act::Ungroup), Some(ONLY_OWN));
    assert_eq!(
        refusal(
            &s,
            "object.rotate",
            json!({ "ids": [m[1]], "degrees": 90.0 })
        ),
        UNIT_SHAPE
    );
    assert_eq!(
        refusal(&s, "object.ungroup", json!({ "ids": [m[1]] })),
        ONLY_OWN
    );
}

#[test]
fn dropping_an_object_on_an_auto_copy_frame_never_joins() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let [a, b, c] = squares(&s);
    exec(&s, "object.move", json!({ "ids": [b], "dy_mm": 150.0 }));
    let g = copy_group(&s, a, COPY_FRAME, None);
    let m = units(&s, g);
    assert_eq!(m.len(), 2);
    select(&s, &[c]);
    let (mut h, _) = rig(&dir, s.clone());
    let sn = snap(&mut h);
    let from = unit_box(&s, c).center();
    let over = kurbo::Point::new(60.0, 40.0);
    assert!(COPY_FRAME.contains(over));
    let d = move_drag(&sn, &[c], from, over);
    let Drag::Move { join, .. } = &d else {
        unreachable!()
    };
    assert_eq!(auto_group::drop_target(&sn, &[c], join, over), None);
    assert_eq!(auto_group::drag_target(&sn, &d), None);
    match auto_group::move_release(&sn, sn.doc_id, &[c], join, over, over - from) {
        Some(flatcraft::ui::Action::Run {
            command, params, ..
        }) => {
            assert_eq!(command, "object.move");
            // The release runs: c moves and stays out of the group.
            exec(&s, command, params);
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(parent(&s, c), None);
    // Only copies stay in it (c now takes room, so there may be fewer).
    let now = units(&s, g);
    assert_eq!(now[0], a);
    assert!(!leaves(&s, g).contains(&c));
    // The layers list never drops a row into it either.
    assert_eq!(
        auto_group::into_refusal(&sn, &[c], g),
        Some(flatcraft_engine::auto_group::copies::ONLY_OWN)
    );
    assert_eq!(auto_group::into_refusal(&sn, &[m[1]], g), None);
    // The source taken out into another group: the canvas's answer. (c
    // goes away again, so the group holds copies besides its source.)
    exec(&s, "object.move", json!({ "ids": [c], "dy_mm": 150.0 }));
    assert_eq!(units(&s, g).len(), 2);
    let p = exec(&s, "object.group", json!({ "ids": [b, c] }))["group_id"]
        .as_u64()
        .unwrap();
    let sn = snap(&mut h);
    assert_eq!(
        auto_group::into_refusal(&sn, &[a], p),
        Some(flatcraft_engine::auto_group::copies::COPIES_SELF)
    );
    assert_eq!(
        refusal(
            &s,
            "object.move_to_group",
            json!({ "ids": [a], "group_id": p })
        ),
        flatcraft_engine::auto_group::copies::COPIES_SELF
    );
    assert_eq!(auto_group::into_refusal(&sn, &[m[1]], p), None);
}

#[test]
fn dragging_a_copy_out_takes_it_out_and_the_source_stays() {
    use flatcraft_engine::auto_group::copies::COPIES_SELF;
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = import_square(&s);
    let g = copy_group(&s, a, COPY_FRAME, None);
    let m = units(&s, g);
    assert_eq!(m.len(), 2);
    let copy = m[1];
    select(&s, &[copy]);
    let (mut h, v) = rig(&dir, s.clone());
    let doc = s.lock().unwrap().doc().id();
    app_mut(&mut h).ui.prepare.entered = Some((doc, g));
    app_mut(&mut h).ui.prepare.snapping.on = false;
    common::wait_for_workers(&mut h);
    let was = unit_box(&s, copy);
    let steps = undo_len(&s);
    app_mut(&mut h).ui.toasts.clear();
    let from = at(&v, was.center().x, was.center().y);
    let to = at(&v, was.center().x, was.center().y + 80.0);
    drag(&mut h, from, to);
    common::wait_for_workers(&mut h);
    assert!(toasts(&h).is_empty(), "{:?}", toasts(&h));
    assert_eq!(undo_len(&s), steps + 1);
    assert_eq!(parent(&s, copy), None);
    let now = units(&s, g);
    assert!(!now.contains(&copy));
    assert_eq!(now.len(), m.len(), "the group refills");
    // The source does not leave: a toast says why, nothing changes.
    select(&s, &[a]);
    app_mut(&mut h).ui.prepare.entered = Some((doc, g));
    h.run_plan();
    common::wait_for_workers(&mut h);
    let was = unit_box(&s, a);
    let steps = undo_len(&s);
    let before = units(&s, g);
    app_mut(&mut h).ui.toasts.clear();
    let from = at(&v, was.center().x, was.center().y);
    let to = at(&v, was.center().x, was.center().y + 80.0);
    drag(&mut h, from, to);
    common::wait_for_workers(&mut h);
    assert_eq!(toasts(&h), vec![COPIES_SELF.to_string()]);
    assert_eq!(undo_len(&s), steps);
    assert_eq!(units(&s, g), before);
    assert_eq!(parent(&s, a), Some(g));
}

#[test]
fn the_window_names_an_auto_copy_group_everywhere() {
    use flatcraft_engine::auto_group::{Kind, overflow_note, texts};
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = import_square(&s);
    // 3 wanted, 2 fit: 1 waits under the frame.
    let g = copy_group(&s, a, COPY_FRAME, Some(3));
    let waiting: Vec<u64> = settings(&s, g).overflow.iter().map(|i| i.0).collect();
    assert_eq!(waiting.len(), 1);
    let (mut h, v) = rig(&dir, s.clone());
    h.run_plan();
    // The layers list.
    let icons = |h: &AppHarness, name: &str| {
        h.query_all_by_role(Role::Image)
            .filter(|n| n.accesskit_node().label().as_deref() == Some(name))
            .count()
    };
    assert_eq!(icons(&h, "Auto-copy group"), 1);
    assert_eq!(icons(&h, "Auto-arrange group"), 0);
    // Nothing on the screen says Auto-arrange.
    let says = |h: &AppHarness| {
        common::painted_texts(h)
            .into_iter()
            .filter(|t| t.contains("Auto-arrange"))
            .collect::<Vec<_>>()
    };
    assert!(says(&h).is_empty(), "{:?}", says(&h));
    // The canvas hover card over a member: its title, card and overflow
    // note.
    let sn = snap(&mut h);
    let p = unit_box(&s, a).center();
    let note = overflow_note(Kind::Copy, 1);
    assert_eq!(auto_group::overflow_why(&sn, g), Some(note.clone()));
    assert_eq!(
        auto_group::group_texts(&sn, g),
        (
            "Auto-copy group",
            auto_group::COPY_GROUP_CARD,
            auto_group::COPY_FRAME_HANDLE_CARD
        )
    );
    assert!(card_at(
        &mut h,
        at(&v, p.x, p.y),
        auto_group::COPY_GROUP_CARD
    ));
    assert!(card_at(&mut h, at(&v, p.x, p.y), &note));
    // The export dialog's reason for the copy that waits.
    assert_eq!(
        flatcraft::ui::export_dialog::selected_why(&sn, &waiting),
        Some(texts(Kind::Copy).overflow_only)
    );
    // The whole group selected: Rotate is dimmed with the Copy text.
    let all = units(&s, g);
    select(&s, &all);
    let sn = snap(&mut h);
    assert_eq!(
        tools::by_act(Act::RotateRight).blocked(&sn),
        Some(texts(Kind::Copy).no_turn)
    );
    assert_eq!(
        auto_group::auto_refusal(&sn, Act::Rotate),
        Some(texts(Kind::Copy).no_turn)
    );
    // With a second whole group of a plain object, scaling names the kind.
    let b = import_square(&s);
    exec(&s, "object.move", json!({ "ids": [b], "dy_mm": 150.0 }));
    let mut both = all.clone();
    both.push(b);
    select(&s, &both);
    let sn = snap(&mut h);
    assert_eq!(
        auto_group::scale_refusal(&sn),
        Some(texts(Kind::Copy).holds_scale)
    );
    // The mixed drag of a copy with another object names Auto-copy.
    assert_eq!(
        auto_group::mixed_drag(&sn, &[all[1], b]),
        auto_group::COPY_MIXED_DRAG
    );
}

/// Types `text` into the field labelled `label` and presses Enter.
fn enter_value(h: &mut AppHarness, label: &str, text: &str) {
    h.get_by_label(label).click();
    h.run_plan();
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.run_plan();
    for c in text.chars() {
        h.event(egui::Event::Text(c.to_string()));
    }
    h.run_plan();
    h.key_press(Key::Enter);
    h.run_plan();
    h.run_plan();
}

#[test]
fn links_of_auto_copy_groups_stay_as_the_engine_keeps_them() {
    use flatcraft_engine::auto_group::copies::LINKS_STAY;
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    // The outside object is older than the copies: a lower id.
    let [a, b, x] = squares(&s);
    exec(&s, "object.move", json!({ "ids": [b], "dy_mm": 150.0 }));
    exec(&s, "object.move", json!({ "ids": [x], "dy_mm": 150.0 }));
    let g = copy_group(&s, a, COPY_FRAME, None);
    let m = units(&s, g);
    let (mut h, _) = rig(&dir, s.clone());
    // Unlink on the whole group: its copies stay linked.
    select(&s, &m);
    let sn = snap(&mut h);
    let st = &app(&h).ui.prepare;
    assert_eq!(Item::UnlinkCopies.why(&sn, st, &m), Some(LINKS_STAY));
    assert_eq!(
        refusal(&s, "object.unlink_copies", json!({ "ids": m })),
        LINKS_STAY
    );
    // Link copies of a copy with an older outside object: the copy leads,
    // and the outside object joins its set.
    assert!(x < m[1]);
    let ids = [x, m[1]];
    select(&s, &ids);
    let sn = snap(&mut h);
    let st = &app(&h).ui.prepare;
    assert_eq!(Item::LinkCopies.why(&sn, st, &ids), None);
    assert_eq!(auto_group::link_ids(&sn, &ids), vec![m[1], x]);
    // In the order of the selection the engine refuses.
    assert_eq!(
        refusal(&s, "object.link", json!({ "ids": ids })),
        LINKS_STAY
    );
    exec(
        &s,
        "object.link",
        json!({ "ids": auto_group::link_ids(&sn, &ids) }),
    );
    let set = |id: u64| {
        s.lock()
            .unwrap()
            .doc()
            .document
            .get(ObjectId(id))
            .unwrap()
            .link_group
    };
    assert_eq!(set(x), set(m[1]));
    assert_eq!(set(a), set(m[1]));
    assert_eq!(units(&s, g), m);

    // Copies of two sets (a group source): dimmed, as the engine refuses.
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let [a, b, _] = squares(&s);
    let p = exec(&s, "object.group", json!({ "ids": [a, b] }))["group_id"]
        .as_u64()
        .unwrap();
    let g = copy_group(&s, p, Rect::new(10.0, 10.0, 240.0, 130.0), None);
    let m = units(&s, g);
    let both = leaves(&s, m[1]);
    select(&s, &both);
    let (mut h, _) = rig(&dir, s.clone());
    let sn = snap(&mut h);
    let st = &app(&h).ui.prepare;
    assert_eq!(Item::LinkCopies.why(&sn, st, &both), Some(LINKS_STAY));
    assert_eq!(
        refusal(
            &s,
            "object.link",
            json!({ "ids": auto_group::link_ids(&sn, &both) })
        ),
        LINKS_STAY
    );
}

#[test]
fn one_object_of_a_group_copy_scales_about_its_centre() {
    use flatcraft::ui::prepare::SizeField;
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let [a, b, _] = squares(&s);
    let p = exec(&s, "object.group", json!({ "ids": [a, b] }))["group_id"]
        .as_u64()
        .unwrap();
    let g = copy_group(&s, p, Rect::new(10.0, 10.0, 240.0, 130.0), None);
    let m = units(&s, g);
    assert!(m.len() > 1);
    let one = leaves(&s, m[1])[0];
    select(&s, &[one]);
    let (mut h, _) = rig(&dir, s.clone());
    let doc = s.lock().unwrap().doc().id();
    app_mut(&mut h).ui.prepare.entered = Some((doc, g));
    h.run_plan();
    let sn = snap(&mut h);
    assert!(auto_group::selection_scales_about_centre(&sn));
    assert_eq!(auto_group::scale_refusal(&sn), None);
    assert_eq!(ribbon::field_why(SizeField::Width, &sn), None);
    // Its cards say so, not the top-left corner.
    for f in [SizeField::Width, SizeField::Height, SizeField::Percent] {
        let card = ribbon::inspector_card(f, &sn);
        assert!(card.contains(auto_group::COPY_CENTRE_NOTE), "{card}");
        assert!(!card.contains("top-left"), "{card}");
    }
    // Inside the object with a shape picked, the fields and handles work
    // on the shapes as everywhere: the cards do not say "own centre".
    {
        let g_ = s.lock().unwrap();
        let doc_ = &g_.doc().document;
        let at = doc_.get(ObjectId(one)).unwrap().transform.center_mm;
        flatcraft::ui::inside::enter_at(&mut app_mut(&mut h).ui.prepare, doc_, doc, one, at, 100.0);
    }
    h.run_plan();
    let inside = snap(&mut h);
    assert!(flatcraft::ui::inside::picks(&inside).is_some());
    assert!(!auto_group::selection_scales_about_centre(&inside));
    for f in [SizeField::Width, SizeField::Height, SizeField::Percent] {
        let card = ribbon::inspector_card(f, &inside);
        assert!(!card.contains(auto_group::COPY_CENTRE_NOTE), "{card}");
    }
    flatcraft::ui::inside::leave(&mut app_mut(&mut h).ui.prepare);
    h.run_plan();
    let centres = |s: &SharedSession| -> Vec<(u64, kurbo::Point, f64)> {
        let g_ = s.lock().unwrap();
        let doc = &g_.doc().document;
        doc.objects
            .iter()
            .map(|o| (o.id.0, o.transform.center_mm, o.transform.scale_x))
            .collect()
    };
    let was = centres(&s);
    let steps = undo_len(&s);
    app_mut(&mut h).ui.toasts.clear();
    enter_value(&mut h, "Width (mm)", "40");
    common::wait_for_workers(&mut h);
    assert!(toasts(&h).is_empty(), "{:?}", toasts(&h));
    assert_eq!(undo_len(&s), steps + 1);
    // The object and its counterpart in every copy: 40 mm wide, alike.
    let widths: Vec<f64> = units(&s, g)
        .iter()
        .map(|u| unit_box(&s, leaves(&s, *u)[0]).width())
        .collect();
    for w in &widths {
        assert!((w - 40.0).abs() < 0.01, "{widths:?}");
    }
    // The picked object kept its centre in its copy: its place against
    // the other object of the copy is the same (the group may place the
    // whole copy anew).
    let now = centres(&s);
    let at = |v: &[(u64, kurbo::Point, f64)], id| v.iter().find(|c| c.0 == id).unwrap().1;
    let other = leaves(&s, m[1])[1];
    let d = |v: &[(u64, kurbo::Point, f64)]| at(v, one) - at(v, other);
    assert!(
        (d(&now) - d(&was)).hypot() < 1e-6,
        "{:?} {:?}",
        d(&now),
        d(&was)
    );
}

#[test]
fn turn_into_a_normal_group_names_the_kind_and_waits_for_a_whole_group() {
    use flatcraft_engine::auto_group::{Kind, NOT_AUTO, outside_frame_note};
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let [a, b, c] = squares(&s);
    // A frame for one: one object waits under it.
    let g = make_group(&s, &[a, b], Rect::new(10.0, 10.0, 70.0, 70.0));
    let waiting = settings(&s, g).overflow.len();
    assert!(waiting >= 1);
    let x = import_square(&s);
    exec(&s, "object.move", json!({ "ids": [x], "dy_mm": 200.0 }));
    let h_ = copy_group(&s, x, Rect::new(10.0, 210.0, 125.0, 270.0), None);
    let m = units(&s, h_);
    let (mut h, _) = rig(&dir, s.clone());
    let doc = s.lock().unwrap().doc().id();
    // A member picked inside its group: dimmed.
    select(&s, &[m[1]]);
    app_mut(&mut h).ui.prepare.entered = Some((doc, h_));
    h.run_plan();
    let sn = snap(&mut h);
    assert_eq!(
        tools::by_act(Act::MakePlainGroup).blocked(&sn),
        Some(NOT_AUTO)
    );
    let _ = c;
    // The Auto-arrange group: its toast says objects.
    select(&s, &[a, b]);
    app_mut(&mut h).ui.prepare.entered = None;
    h.run_plan();
    app_mut(&mut h).ui.toasts.clear();
    open_panel(&mut h, "Turn into a normal group");
    common::wait_for_workers(&mut h);
    let note = outside_frame_note(Kind::Arrange, waiting);
    assert!(toasts(&h).contains(&note), "{:?}", toasts(&h));
    assert!(!note.contains("cop"), "{note}");
}

#[test]
fn deleting_a_lone_source_and_grouping_it_answer_as_the_engine() {
    use flatcraft_engine::auto_group::copies::COPIES_SELF;
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let [a, b, _] = squares(&s);
    exec(&s, "object.move", json!({ "ids": [b], "dy_mm": 150.0 }));
    // Three copies: grouping the source with a copy takes it out.
    let g = copy_group(&s, a, Rect::new(10.0, 10.0, 200.0, 70.0), None);
    let m = units(&s, g);
    assert_eq!(m.len(), 3);
    let (mut h, _) = rig(&dir, s.clone());
    let doc = s.lock().unwrap().doc().id();
    select(&s, &[m[0], m[1]]);
    app_mut(&mut h).ui.prepare.entered = Some((doc, g));
    h.run_plan();
    let sn = snap(&mut h);
    assert_eq!(tools::by_act(Act::Group).blocked(&sn), Some(COPIES_SELF));
    assert_eq!(
        refusal(&s, "object.group", json!({ "ids": [m[0], m[1]] })),
        COPIES_SELF
    );
    // A group of one: deleting its only object deletes the group.
    let one = copy_group(&s, b, Rect::new(75.0, 155.0, 135.0, 215.0), None);
    assert_eq!(units(&s, one), vec![b]);
    select(&s, &[b]);
    app_mut(&mut h).ui.prepare.entered = Some((doc, one));
    h.run_plan();
    let sn = snap(&mut h);
    assert_eq!(sn.entered, Some(one));
    assert_eq!(tools::by_act(Act::Delete).blocked(&sn), None);
    exec(&s, "object.delete", json!({ "ids": [b] }));
    assert!(!auto_groups(&s).iter().any(|(g, _)| *g == one));
}

// ---------------------------------------------------------------- the count badge

/// The count badge the engine gives for a new Auto-copy group of `source`
/// with `frame`: the same input as the frame tool (`prepare_source`) and
/// the same search as the pass (`plan`).
fn new_copy_badge(s: &SharedSession, source: u64, frame: Rect) -> String {
    use flatcraft_core::auto_arrange::{AutoArrange, AutoCopies};
    use flatcraft_engine::auto_group::copies;
    let guard = s.lock().unwrap();
    let knife = flatcraft_engine::commands::knife_of(&guard);
    let p = copies::prepare_source(
        &guard.doc().document,
        ObjectId(source),
        knife,
        &Default::default(),
        guard.prefs.object_distance(),
    )
    .unwrap();
    let settings = AutoArrange {
        copies: Some(AutoCopies {
            source: ObjectId(source),
            count: None,
        }),
        spacing_mm: guard.prefs.object_distance(),
        ..AutoArrange::new(frame)
    };
    copies::badge(&copies::plan(&settings, &p.members[0], &p.obstacles))
}

/// The plan of Auto-copy group `g` with `frame`, as the pass makes it:
/// the source's member and the obstacles of `pass::prepare`.
fn copy_plan(
    s: &SharedSession,
    g: u64,
    frame: Rect,
) -> flatcraft_engine::auto_group::copies::CopyPlan {
    use flatcraft_core::auto_arrange::AutoArrange;
    use flatcraft_engine::auto_group::copies;
    let guard = s.lock().unwrap();
    let knife = flatcraft_engine::commands::knife_of(&guard);
    let doc = &guard.doc().document;
    let a = doc
        .group_node(ObjectId(g))
        .unwrap()
        .auto_arrange
        .clone()
        .unwrap();
    let source = a.copies.unwrap().source;
    let p = pass::prepare(doc, ObjectId(g), knife, &Default::default());
    let member = p.members.iter().find(|m| m.key == source).unwrap();
    let settings = AutoArrange { frame, ..a };
    copies::plan(&settings, member, &p.obstacles)
}

#[test]
fn the_badge_counts_while_the_frame_is_drawn() {
    let counts = [5.0, 20.0].map(badge_while_drawn);
    assert_ne!(counts[0], counts[1], "fewer fit at 20 mm");
}

/// The badge with `mm` between objects in Settings; the group that is made
/// holds as many.
fn badge_while_drawn(mm: f64) -> String {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    s.lock().unwrap().prefs.object_distance_mm = mm;
    let a = import_square(&s);
    select(&s, &[a]);
    let (mut h, _) = rig(&dir, s.clone());
    open_panel(&mut h, "Auto-copy group");
    let v = known_view(&mut h, kurbo::Point::new(120.0, 60.0));
    let from = at(&v, 10.0, 10.0);
    let to = at(&v, 240.0, 100.0);
    hold_drag(&mut h, from, to);
    h.run_plan();
    let tool = app(&h)
        .ui
        .prepare
        .frame_tool
        .clone()
        .expect("the frame tool");
    let (p0, p1) = tool.drag.expect("a drag");
    let frame = auto_group::frame_of_drag(&tool, p0, p1);
    let want = new_copy_badge(&s, a, frame);
    assert!(want.ends_with("copies"), "{want}");
    assert_ne!(want, "1 copy");
    assert_eq!(snap(&mut h).copy_badge.as_deref(), Some(want.as_str()));
    assert!(
        common::painted_texts(&h).contains(&want),
        "{:?}",
        common::painted_texts(&h)
    );
    assert!(app(&h).ui.prepare.copy_prepared.is_some());
    h.drop_at(to);
    h.run_plan();
    common::wait_for_workers(&mut h);
    assert!(app(&h).ui.prepare.frame_tool.is_none());
    assert_eq!(snap(&mut h).copy_badge, None);
    assert!(app(&h).ui.prepare.copy_prepared.is_none());
    assert!(!common::painted_texts(&h).contains(&want));
    // The group holds what the badge said.
    let g = auto_groups(&s)[0].0;
    assert_eq!(format!("{} copies", units(&s, g).len()), want);
    want
}

#[test]
fn the_badge_is_not_shown_while_an_auto_arrange_frame_is_drawn() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let [a, b, _] = squares(&s);
    select(&s, &[a, b]);
    let (mut h, _) = rig(&dir, s.clone());
    open_panel(&mut h, "Auto-arrange group");
    let v = known_view(&mut h, kurbo::Point::new(120.0, 60.0));
    hold_drag(&mut h, at(&v, 10.0, 10.0), at(&v, 160.0, 100.0));
    assert_eq!(snap(&mut h).copy_badge, None);
    assert!(app(&h).ui.prepare.copy_prepared.is_none());
}

#[test]
fn resizing_an_auto_copy_frame_previews_the_copies_and_counts() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = import_square(&s);
    let g = copy_group(&s, a, COPY_FRAME, None);
    assert_eq!(units(&s, g).len(), 2);
    let all = leaves(&s, g);
    select(&s, &all);
    let (mut h, v) = rig(&dir, s.clone());
    let steps = undo_len(&s);
    // The right side's handle, dragged right: room for more copies.
    let from = at(&v, COPY_FRAME.x1, 40.0);
    let to = at(&v, 240.0, 40.0);
    hold_drag(&mut h, from, to);
    assert!(matches!(
        app(&h).ui.prepare.drag,
        Some(Drag::FrameSize { .. })
    ));
    let sn = snap(&mut h);
    let (pg, live, arranged) = sn.frame_preview.clone().expect("a preview");
    assert_eq!(pg, g);
    let want = copy_plan(&s, g, live);
    assert!(want.count > 2, "{}", want.count);
    assert_eq!(arranged.places.len(), want.arranged.places.len());
    assert_eq!(
        (arranged.places.len() + arranged.overflow.len()) as u32,
        want.count
    );
    let at_now: Vec<Rect> = arranged.places.iter().map(|p| p.at).collect();
    let at_plan: Vec<Rect> = want.arranged.places.iter().map(|p| p.at).collect();
    assert_eq!(at_now, at_plan);
    // The first units keep their own keys; the new ones show the source.
    let m = units(&s, g);
    for p in &arranged.places {
        assert!(m.contains(&p.key.0), "{}", p.key.0);
    }
    assert_eq!(
        auto_group::preview_ghosts(&sn).len(),
        want.arranged.places.len()
    );
    let badge = flatcraft_engine::auto_group::copies::badge(&want);
    assert_eq!(sn.copy_badge.as_deref(), Some(badge.as_str()));
    assert!(
        common::painted_texts(&h).contains(&badge),
        "{:?}",
        common::painted_texts(&h)
    );
    // Nothing changed yet; the release is one step.
    assert_eq!(undo_len(&s), steps);
    h.drop_at(to);
    h.run_plan();
    common::wait_for_workers(&mut h);
    assert_eq!(undo_len(&s), steps + 1);
    assert_eq!(auto_groups(&s), vec![(g, live)]);
    assert!(is_auto_copy(&s, g));
    assert_eq!(units(&s, g).len() as u32, want.count);
    // Every unit lands where its ghost was: unit i of the group at the
    // place of index i.
    let after = units(&s, g);
    for p in &want.arranged.places {
        let u = after[p.key as usize];
        assert!(
            near_rect(unit_box(&s, u), p.at, 1e-6),
            "{} {:?} {:?}",
            p.key,
            unit_box(&s, u),
            p.at
        );
    }
    assert_eq!(snap(&mut h).copy_badge, None);
    assert!(!common::painted_texts(&h).contains(&badge));
}

#[test]
fn the_badge_with_a_count_says_what_does_not_fit() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = import_square(&s);
    let g = copy_group(&s, a, COPY_FRAME, Some(9));
    let all = leaves(&s, g);
    select(&s, &all);
    let (mut h, v) = rig(&dir, s.clone());
    // The right side's handle, dragged left: room for one.
    hold_drag(&mut h, at(&v, COPY_FRAME.x1, 40.0), at(&v, 80.0, 40.0));
    let sn = snap(&mut h);
    let (_, live, arranged) = sn.frame_preview.clone().expect("a preview");
    let want = copy_plan(&s, g, live);
    assert_eq!(want.count, 9);
    let left = want.arranged.overflow.len();
    assert!(left > 1, "{left}");
    assert_eq!(arranged.overflow.len(), left);
    let badge = format!("9 copies, {left} don't fit");
    assert_eq!(sn.copy_badge.as_deref(), Some(badge.as_str()));
    assert!(common::painted_texts(&h).contains(&badge));
}

#[test]
fn a_hidden_source_shows_the_plain_preview_and_no_badge() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = import_square(&s);
    let g = copy_group(&s, a, COPY_FRAME, None);
    // A hide of the source hides every copy too: no handle to drag, so
    // the resize is set up by hand.
    exec(
        &s,
        "object.set_visible",
        json!({ "ids": [a], "visible": false }),
    );
    let (mut h, _) = rig(&dir, s.clone());
    let doc_id = s.lock().unwrap().doc().id();
    app_mut(&mut h).ui.prepare.drag = Some(Drag::FrameSize {
        doc_id,
        group: g,
        handle: 5,
        start: COPY_FRAME,
        current: kurbo::Point::new(240.0, 40.0),
        snapped: None,
    });
    let sn = snap(&mut h);
    let (_, live, arranged) = sn.frame_preview.clone().expect("a preview");
    assert_eq!(arranged, plan(&s, g, live));
    assert_eq!(sn.copy_badge, None);
}

/// A 60 x 20 mm bar at 20,20.
fn import_bar(s: &SharedSession) -> u64 {
    let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="200mm" height="200mm" viewBox="0 0 200 200"><rect x="20" y="20" width="60" height="20"/></svg>"#;
    exec(s, "object.import_svg", json!({ "svg": svg, "name": "bar" }))["id"]
        .as_u64()
        .unwrap()
}

/// The angle of `a`'s linear part, degrees in 0..360.
fn angle_of(a: kurbo::Affine) -> f64 {
    let c = a.as_coeffs();
    c[1].atan2(c[0]).to_degrees().rem_euclid(360.0)
}

#[test]
fn new_copies_of_a_turned_source_show_as_the_pass_makes_them() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = import_bar(&s);
    // Only turned does the bar fit: two copies, both turned.
    let frame = Rect::new(10.0, 10.0, 40.0, 140.0);
    let g = copy_group(&s, a, frame, None);
    assert_eq!(units(&s, g).len(), 2);
    assert_eq!(settings(&s, g).turned.len(), 2);
    let all = leaves(&s, g);
    select(&s, &all);
    let (mut h, v) = rig(&dir, s.clone());
    let to = at(&v, 64.0, 75.0);
    hold_drag(&mut h, at(&v, 40.0, 75.0), to);
    let sn = snap(&mut h);
    let (_, live, _) = sn.frame_preview.clone().expect("a preview");
    let want = copy_plan(&s, g, live);
    assert!(want.count > 2, "{}", want.count);
    // New copies that lie turned, as the source does.
    assert!(
        want.arranged
            .places
            .iter()
            .any(|p| p.key >= 2 && p.is_turned()),
        "{:?}",
        want.arranged.places
    );
    let ghosts = auto_group::preview_ghosts(&sn);
    assert_eq!(ghosts.len(), want.arranged.places.len());
    // A ghost is the object's shape now (its own angle drawn in) moved
    // by the ghost's map.
    let before: std::collections::HashMap<u64, f64> = sn
        .objects
        .iter()
        .map(|o| (o.id, o.transform.rotation_deg))
        .collect();
    h.drop_at(to);
    h.run_plan();
    common::wait_for_workers(&mut h);
    let after = units(&s, g);
    assert_eq!(after.len() as u32, want.count);
    let guard = s.lock().unwrap();
    let doc = &guard.doc().document;
    for (p, (leaf, ghost)) in want.arranged.places.iter().zip(&ghosts) {
        let o = doc.get(ObjectId(after[p.key as usize])).unwrap();
        let real = o.transform;
        let at = *ghost * kurbo::Point::ZERO;
        assert!(
            (at - real.center_mm).hypot() < 1e-6,
            "unit {}: ghost at {at:?}, real at {:?}",
            p.key,
            real.center_mm
        );
        let ghost_deg = (before[leaf] + angle_of(*ghost)).rem_euclid(360.0);
        let real_deg = real.rotation_deg.rem_euclid(360.0);
        let d = (ghost_deg - real_deg).rem_euclid(360.0);
        assert!(
            d < 1e-6 || d > 360.0 - 1e-6,
            "unit {}: ghost {ghost_deg}, real {real_deg}",
            p.key
        );
    }
}

#[test]
fn the_frame_tool_counts_around_the_same_obstacles_as_the_pass() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let [a, b, _] = squares(&s);
    // A linked outline of the source: it goes with the source, it is no
    // obstacle. b sits next to the frame and takes room.
    let outline = exec(
        &s,
        "object.offset",
        json!({ "ids": [a], "distance_mm": 3.0 }),
    )["created"][0]
        .as_u64()
        .unwrap();
    exec(&s, "object.move", json!({ "ids": [b], "dy_mm": 60.0 }));
    exec(&s, "object.select", json!({ "ids": [] }));
    let frame = Rect::new(10.0, 10.0, 240.0, 150.0);
    let sorted = |mut v: Vec<Rect>| {
        v.sort_by(|p, q| p.x0.total_cmp(&q.x0).then(p.y0.total_cmp(&q.y0)));
        v
    };
    let before = {
        let guard = s.lock().unwrap();
        let knife = flatcraft_engine::commands::knife_of(&guard);
        let doc = &guard.doc().document;
        let p = flatcraft_engine::auto_group::copies::prepare_source(
            doc,
            ObjectId(a),
            knife,
            &Default::default(),
            guard.prefs.object_distance(),
        )
        .unwrap();
        let outline_box =
            flatcraft_engine::commands::arrange_bounds(doc.get(ObjectId(outline)).unwrap(), knife)
                .unwrap();
        assert!(!p.obstacles.contains(&outline_box));
        sorted(p.obstacles)
    };
    let badge = new_copy_badge(&s, a, frame);
    let g = copy_group(&s, a, frame, None);
    let after = {
        let guard = s.lock().unwrap();
        let knife = flatcraft_engine::commands::knife_of(&guard);
        sorted(
            pass::prepare(
                &guard.doc().document,
                ObjectId(g),
                knife,
                &Default::default(),
            )
            .obstacles,
        )
    };
    assert_eq!(before.len(), after.len(), "{before:?} {after:?}");
    for (p, q) in before.iter().zip(&after) {
        assert!(near_rect(*p, *q, 1e-6), "{p:?} {q:?}");
    }
    assert_eq!(format!("{} copies", units(&s, g).len()), badge);
}

#[test]
fn copies_a_shrink_removes_are_drawn_faint() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = import_square(&s);
    // Three copies in a row; the drag leaves room for one.
    let g = copy_group(&s, a, Rect::new(10.0, 10.0, 190.0, 70.0), None);
    let m = units(&s, g);
    assert_eq!(m.len(), 3);
    let all = leaves(&s, g);
    select(&s, &all);
    let (mut h, v) = rig(&dir, s.clone());
    let faint_before = app(&h).ui.prepare.canvas_drawn.faint;
    hold_drag(&mut h, at(&v, 190.0, 40.0), at(&v, 80.0, 40.0));
    let sn = snap(&mut h);
    assert_eq!(sn.copy_badge.as_deref(), Some("1 copy"));
    let mut going = auto_group::copies_going(&sn);
    going.sort_unstable();
    let mut want: Vec<u64> = m[1..].iter().flat_map(|u| leaves(&s, *u)).collect();
    want.sort_unstable();
    assert_eq!(going, want);
    assert_eq!(
        app(&h).ui.prepare.canvas_drawn.faint,
        faint_before + want.len()
    );
    // After the release the copies are gone and nothing is faint.
    h.drop_at(at(&v, 80.0, 40.0));
    h.run_plan();
    common::wait_for_workers(&mut h);
    assert_eq!(units(&s, g).len(), 1);
    assert!(auto_group::copies_going(&snap(&mut h)).is_empty());
}

#[test]
fn a_shrink_draws_faint_the_copies_it_removes_with_the_source_last() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = import_square(&s);
    let g = copy_group(&s, a, Rect::new(10.0, 10.0, 190.0, 70.0), None);
    // The source drawn on top: it is the group's last unit now.
    exec(&s, "object.reorder", json!({ "ids": [a], "to": "front" }));
    let m = units(&s, g);
    assert_eq!(m.len(), 3);
    assert_eq!(m.last(), Some(&a));
    let all = leaves(&s, g);
    select(&s, &all);
    let (mut h, v) = rig(&dir, s.clone());
    hold_drag(&mut h, at(&v, 190.0, 40.0), at(&v, 80.0, 40.0));
    let sn = snap(&mut h);
    assert_eq!(sn.copy_badge.as_deref(), Some("1 copy"));
    // The copies go from the end, never the source.
    let mut going = auto_group::copies_going(&sn);
    going.sort_unstable();
    let mut want: Vec<u64> = m[..2].iter().flat_map(|u| leaves(&s, *u)).collect();
    want.sort_unstable();
    assert_eq!(going, want);
    // The source is drawn where the preview puts the one copy left.
    let (_, _, arranged) = sn.frame_preview.as_ref().unwrap();
    let place = arranged.places.iter().map(|p| p.key.0).collect::<Vec<_>>();
    assert_eq!(place, vec![a]);
    h.drop_at(at(&v, 80.0, 40.0));
    h.run_plan();
    common::wait_for_workers(&mut h);
    assert_eq!(units(&s, g), vec![a]);
}

#[test]
fn the_badge_stays_inside_the_canvas() {
    let within = egui::Rect::from_min_max(egui::pos2(20.0, 20.0), egui::pos2(400.0, 300.0));
    let size = egui::vec2(90.0, 24.0);
    // Room enough: right of and below the pointer.
    let r = auto_group::copy_badge_rect(egui::pos2(100.0, 100.0), size, within);
    assert_eq!(r.min, egui::pos2(112.0, 112.0));
    // At the right and bottom edges: moved back in.
    for p in [
        egui::pos2(395.0, 100.0),
        egui::pos2(100.0, 295.0),
        egui::pos2(399.0, 299.0),
    ] {
        let r = auto_group::copy_badge_rect(p, size, within);
        assert!(within.contains_rect(r), "{p:?} {r:?}");
        assert_eq!(r.size(), size);
    }
}

#[test]
fn esc_while_a_copy_frame_is_drawn_or_resized_changes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = import_square(&s);
    select(&s, &[a]);
    let (mut h, _) = rig(&dir, s.clone());
    let steps = undo_len(&s);
    // The frame tool.
    open_panel(&mut h, "Auto-copy group");
    let v = known_view(&mut h, kurbo::Point::new(120.0, 60.0));
    let to = at(&v, 240.0, 100.0);
    hold_drag(&mut h, at(&v, 10.0, 10.0), to);
    assert!(snap(&mut h).copy_badge.is_some());
    h.key_press(Key::Escape);
    h.run_plan();
    assert!(app(&h).ui.prepare.frame_tool.is_none());
    assert_eq!(snap(&mut h).copy_badge, None);
    assert!(app(&h).ui.prepare.copy_prepared.is_none());
    h.drop_at(to);
    h.run_plan();
    common::wait_for_workers(&mut h);
    assert_eq!(undo_len(&s), steps);
    assert!(auto_groups(&s).is_empty());
    // A resize.
    let g = copy_group(&s, a, COPY_FRAME, None);
    let all = leaves(&s, g);
    select(&s, &all);
    h.run_plan();
    let steps = undo_len(&s);
    let v = known_view(&mut h, kurbo::Point::new(120.0, 60.0));
    let to = at(&v, 240.0, 40.0);
    hold_drag(&mut h, at(&v, COPY_FRAME.x1, 40.0), to);
    assert!(snap(&mut h).copy_badge.is_some());
    h.key_press(Key::Escape);
    h.run_plan();
    assert!(app(&h).ui.prepare.drag.is_none());
    let sn = snap(&mut h);
    assert!(sn.frame_preview.is_none());
    assert_eq!(sn.copy_badge, None);
    h.drop_at(to);
    h.run_plan();
    common::wait_for_workers(&mut h);
    assert_eq!(undo_len(&s), steps);
    assert_eq!(auto_groups(&s), vec![(g, COPY_FRAME)]);
    assert_eq!(units(&s, g).len(), 2);
}

#[test]
fn a_source_with_nothing_to_count_is_prepared_once_per_drag() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = import_square(&s);
    select(&s, &[a]);
    let (mut h, _) = rig(&dir, s.clone());
    open_panel(&mut h, "Auto-copy group");
    let mut tool = app(&h).ui.prepare.frame_tool.clone().unwrap();
    // The source hidden while the tool waits: it has nothing to count.
    exec(
        &s,
        "object.set_visible",
        json!({ "ids": [a], "visible": false }),
    );
    tool.drag = Some((
        kurbo::Point::new(10.0, 10.0),
        kurbo::Point::new(200.0, 100.0),
    ));
    app_mut(&mut h).ui.prepare.frame_tool = Some(tool);
    let sn = snap(&mut h);
    assert_eq!(sn.copy_badge, None);
    let doc = s.lock().unwrap().doc().id();
    let ([d, src, ..], p) = app(&h).ui.prepare.copy_prepared.clone().unwrap();
    assert_eq!((d, src), (doc, a));
    assert!(p.is_none(), "the answer is kept");
}

// ---------------------------------------------------------------- the Auto-copy section

/// The one widget labelled `label` that is no ribbon button or tab (the
/// ribbon has a Copies action and a Layout tab).
fn field(h: &AppHarness, label: &str) -> egui::Rect {
    let found: Vec<_> = h
        .query_all_by_label(label)
        .filter(|n| !matches!(n.accesskit_node().role(), Role::Tab | Role::Button))
        .collect();
    assert_eq!(found.len(), 1, "{label}: {} widgets", found.len());
    found[0].rect()
}

/// Whether the field labelled `label` is dimmed.
fn field_disabled(h: &AppHarness, label: &str) -> bool {
    h.query_all_by_label(label)
        .find(|n| !matches!(n.accesskit_node().role(), Role::Tab | Role::Button))
        .unwrap_or_else(|| panic!("no {label}"))
        .accesskit_node()
        .is_disabled()
}

/// The value the field labelled `label` shows.
fn field_value(h: &AppHarness, label: &str) -> String {
    h.query_all_by_label(label)
        .find(|n| !matches!(n.accesskit_node().role(), Role::Tab | Role::Button))
        .unwrap_or_else(|| panic!("no {label}"))
        .accesskit_node()
        .value()
        .unwrap_or_default()
}

/// Hovers the field labelled `label` and tells whether a card with `text`
/// shows.
fn field_shows(h: &mut AppHarness, label: &str, text: &str) -> bool {
    let text = &flatcraft::ui::groups::full(text);
    h.ctx
        .global_style_mut(|st| st.interaction.tooltip_delay = 0.0);
    let before = h.query_all_by_label_contains(text).count();
    let at = card_spot(label, field(h, label));
    h.hover_at(at);
    h.run_plan();
    h.run_plan();
    let shown = h.query_all_by_label_contains(text).count() > before;
    h.hover_at(egui::pos2(1.0, 1.0));
    h.run_plan();
    shown
}

/// Types `text` into the field labelled `label` (not a ribbon button) and
/// presses Enter.
fn type_in_field(h: &mut AppHarness, label: &str, text: &str) {
    let at = field(h, label).center();
    click_at(h, at);
    h.run_plan();
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.run_plan();
    for c in text.chars() {
        h.event(egui::Event::Text(c.to_string()));
    }
    h.run_plan();
    h.key_press(Key::Enter);
    h.run_plan();
    common::wait_for_workers(h);
}

/// The count of Auto-copy group `g` (`None`: as many as fit).
fn copy_count(s: &SharedSession, g: u64) -> Option<u32> {
    settings(s, g).copies.expect("an Auto-copy group").count
}

/// Whether `text` names a command ("group.set_auto_copy"): "group."
/// followed by a lower-case letter.
fn names_a_command(text: &str) -> bool {
    text.match_indices("group.")
        .any(|(i, _)| text[i + 6..].starts_with(|c: char| c.is_ascii_lowercase()))
}

/// An Auto-copy group of one 50 mm square in [`COPY_FRAME`] (room for 2),
/// selected whole.
fn copied(dir: &tempfile::TempDir, count: Option<u32>) -> (SharedSession, u64) {
    let s = session(dir);
    let a = import_square(&s);
    let g = copy_group(&s, a, COPY_FRAME, count);
    let all = units(&s, g);
    select(&s, &all);
    (s, g)
}

/// The "Turn into a normal group" button of the section.
fn make_plain_button(h: &AppHarness) -> egui::Rect {
    h.get_by_role_and_label(Role::Button, auto_group::MAKE_PLAIN_LABEL)
        .rect()
}

#[test]
fn the_section_of_an_auto_copy_group_has_the_copies_rows() {
    let dir = tempfile::tempdir().unwrap();
    let (s, g) = copied(&dir, None);
    assert_eq!(units(&s, g).len(), 2);
    let (mut h, _) = rig(&dir, s.clone());
    common::wait_for_workers(&mut h);
    assert!(
        h.query_by_role_and_label(Role::Button, section::COPY_TITLE)
            .is_some()
    );
    assert!(
        h.query_by_role_and_label(Role::Button, section::TITLE)
            .is_none()
    );
    // Nothing on the screen says Auto-arrange, with the section open.
    let says: Vec<String> = common::painted_texts(&h)
        .into_iter()
        .filter(|t| t.contains("Auto-arrange"))
        .collect();
    assert!(says.is_empty(), "{says:?}");
    // As many as fit is on; the count is dimmed and shows the members.
    let fit = h.get_by_label(section::FIT_LABEL);
    assert_eq!(
        fit.accesskit_node().toggled(),
        Some(egui::accesskit::Toggled::True),
        "As many as fit is on"
    );
    let fit = fit.rect();
    assert!(field_disabled(&h, section::COUNT_LABEL));
    assert_eq!(field_value(&h, section::COUNT_LABEL), "2");
    assert!(field_shows(
        &mut h,
        section::COUNT_LABEL,
        section::COUNT_DIMMED
    ));
    let count = field(&h, section::COUNT_LABEL);
    let layout = field(&h, "Layout");
    assert!(fit.top() < count.top() && count.top() < layout.top());
    // Every row has its card.
    let rows = section::copy_rows();
    assert_eq!(rows[0].0, section::FIT_LABEL);
    assert_eq!(rows[1].0, section::COUNT_LABEL);
    for (label, card) in &rows {
        assert!(!names_a_command(card), "{label}: {card}");
        assert!(!card.contains('\u{2014}'), "{label}: {card}");
        assert!(!card.contains("Auto-arrange"), "{label}: {card}");
        assert!(field_shows(&mut h, label, card), "{label} shows no card");
    }
    for text in [
        section::COPY_SECTION_CARD,
        section::FIT_CARD,
        section::COUNT_CARD,
        section::COUNT_DIMMED,
        section::LIMIT_CARD,
        section::COPY_OVERFLOW_CARD,
    ] {
        assert!(!names_a_command(text), "{text}");
        assert!(!text.contains('\u{2014}'), "{text}");
        assert!(!text.contains("Auto-arrange"), "{text}");
    }
    // The summary.
    let a = settings(&s, g);
    assert_eq!(
        section::copy_summary(&a, 2),
        "As many as fit \u{b7} Pack tight \u{b7} 5 mm"
    );
}

#[test]
fn the_copy_summary_names_the_count() {
    use flatcraft_core::auto_arrange::{AutoCopies, Layout};
    let dir = tempfile::tempdir().unwrap();
    let (s, g) = copied(&dir, None);
    let mut a = settings(&s, g);
    let source = a.copies.unwrap().source;
    a.layout = Layout::Grid;
    a.across = flatcraft_core::auto_arrange::Across::Spread;
    a.copies = Some(AutoCopies {
        source,
        count: Some(9),
    });
    assert_eq!(
        section::copy_summary(&a, 9),
        "9 copies \u{b7} Grid \u{b7} Spread \u{b7} Top \u{b7} 5 mm"
    );
    a.copies = Some(AutoCopies {
        source,
        count: Some(1),
    });
    assert!(section::copy_summary(&a, 1).starts_with("1 copy \u{b7}"));
    a.copies = Some(AutoCopies {
        source,
        count: None,
    });
    assert!(section::copy_summary(&a, 500).starts_with("500 copies, the limit \u{b7}"));
}

#[test]
fn switching_as_many_as_fit_off_keeps_the_count_and_on_again_fills() {
    let dir = tempfile::tempdir().unwrap();
    let (s, g) = copied(&dir, None);
    let (mut h, _) = rig(&dir, s.clone());
    common::wait_for_workers(&mut h);
    let steps = undo_len(&s);
    h.get_by_label(section::FIT_LABEL).click();
    h.run_plan();
    common::wait_for_workers(&mut h);
    assert_eq!(undo_len(&s), steps + 1);
    assert_eq!(copy_count(&s, g), Some(2), "the count it held");
    assert_eq!(units(&s, g).len(), 2);
    assert!(!field_disabled(&h, section::COUNT_LABEL));
    assert_eq!(field_value(&h, section::COUNT_LABEL), "2");
    // A count of 3: one waits under the frame.
    type_in_field(&mut h, section::COUNT_LABEL, "3");
    assert_eq!(units(&s, g).len(), 3);
    // On again: the frame decides.
    h.get_by_label(section::FIT_LABEL).click();
    h.run_plan();
    common::wait_for_workers(&mut h);
    assert_eq!(copy_count(&s, g), None);
    assert_eq!(units(&s, g).len(), 2);
    assert!(field_disabled(&h, section::COUNT_LABEL));
}

#[test]
fn a_typed_count_is_one_step() {
    let dir = tempfile::tempdir().unwrap();
    let (s, g) = copied(&dir, Some(2));
    let (mut h, _) = rig(&dir, s.clone());
    common::wait_for_workers(&mut h);
    let steps = undo_len(&s);
    // The same value: no step.
    type_in_field(&mut h, section::COUNT_LABEL, "2");
    assert_eq!(undo_len(&s), steps);
    type_in_field(&mut h, section::COUNT_LABEL, "9");
    assert_eq!(undo_len(&s), steps + 1);
    assert_eq!(copy_count(&s, g), Some(9));
    assert_eq!(units(&s, g).len(), 9);
    // The section stays, with the new members selected.
    assert!(
        h.query_by_role_and_label(Role::Button, section::COPY_TITLE)
            .is_some()
    );
    // 600 is refused by the field: nothing is sent.
    type_in_field(&mut h, section::COUNT_LABEL, "600");
    h.key_press(Key::Escape);
    h.run_plan();
    assert_eq!(undo_len(&s), steps + 1);
    assert_eq!(copy_count(&s, g), Some(9));
    // Overflow: the line says copies, with the copy card.
    let line = h.get_by_label(section::OVERFLOW_LABEL).rect();
    let note = overflow_note(flatcraft_engine::auto_group::Kind::Copy, 7);
    assert!(
        h.query_all_by_label(&note)
            .any(|n| (n.rect().center().y - line.center().y).abs() < 2.0),
        "the line does not say how many"
    );
    assert!(hover_shows(
        &mut h,
        section::OVERFLOW_LABEL,
        section::COPY_OVERFLOW_CARD
    ));
    // Undo: back to 2 in one step.
    exec(&s, "edit.undo", json!({}));
    assert_eq!(units(&s, g).len(), 2);
    assert_eq!(copy_count(&s, g), Some(2));
}

#[test]
fn the_shared_rows_change_an_auto_copy_group() {
    let dir = tempfile::tempdir().unwrap();
    let (s, g) = copied(&dir, None);
    let (mut h, _) = rig(&dir, s.clone());
    common::wait_for_workers(&mut h);
    let steps = undo_len(&s);
    h.get_by_role_and_label(Role::ComboBox, "Layout").click();
    h.run_plan();
    let item = h
        .query_all_by_label("Grid")
        .rfind(|n| n.accesskit_node().role() != Role::ComboBox)
        .expect("no Grid")
        .rect()
        .center();
    click_at(&mut h, item);
    h.run_plan();
    common::wait_for_workers(&mut h);
    assert_eq!(undo_len(&s), steps + 1);
    let a = settings(&s, g);
    assert_eq!(a.layout, flatcraft_core::auto_arrange::Layout::Grid);
    assert!(a.copies.is_some(), "still an Auto-copy group");
    // A switch, and the spacing: one step each.
    h.get_by_label("Arrange around others").click();
    h.run_plan();
    assert_eq!(undo_len(&s), steps + 2);
    assert!(!settings(&s, g).around_others);
    type_in_field(&mut h, "Spacing", "2");
    assert_eq!(undo_len(&s), steps + 3);
    assert_eq!(settings(&s, g).spacing_mm, 2.0);
    // Grid: Allow turning is dimmed with its reason.
    assert!(common::prepare::disabled(&h, "Allow turning"));
    assert!(hover_shows(&mut h, "Allow turning", section::GRID_NO_TURN));
}

#[test]
fn the_limit_line_shows_when_filled() {
    use flatcraft_engine::auto_group::copies::LIMIT_NOTE;
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let tiny = s
        .lock()
        .unwrap()
        .execute(
            "object.import_svg",
            json!({
                "svg": r#"<svg xmlns="http://www.w3.org/2000/svg" width="200mm" height="200mm" viewBox="0 0 200 200"><rect x="20" y="20" width="2" height="2"/></svg>"#,
                "name": "dot",
            }),
            Origin::User,
        )
        .unwrap()["id"]
        .as_u64()
        .unwrap();
    let g = copy_group(&s, tiny, Rect::new(10.0, 10.0, 290.0, 290.0), None);
    assert_eq!(units(&s, g).len(), 500);
    let all = units(&s, g);
    select(&s, &all);
    let (mut h, _) = rig(&dir, s.clone());
    common::wait_for_workers(&mut h);
    let line = h.get_by_label(section::LIMIT_LABEL).rect();
    assert!(
        h.query_all_by_label(LIMIT_NOTE)
            .any(|n| (n.rect().center().y - line.center().y).abs() < 2.0),
        "the line does not say the limit"
    );
    assert!(hover_shows(
        &mut h,
        section::LIMIT_LABEL,
        section::LIMIT_CARD
    ));
    // A set count of 500 is no limit line.
    exec(
        &s,
        "group.set_auto_copy",
        json!({ "group_id": g, "count": 500 }),
    );
    h.run_plan();
    assert!(h.query_by_label(section::LIMIT_LABEL).is_none());
}

#[test]
fn the_inspector_section_stays_while_a_resize_adds_copies() {
    let dir = tempfile::tempdir().unwrap();
    let (s, g) = copied(&dir, None);
    let (mut h, v) = rig(&dir, s.clone());
    common::wait_for_workers(&mut h);
    assert!(
        h.query_by_role_and_label(Role::Button, section::COPY_TITLE)
            .is_some()
    );
    // Drag the right handle from 125 to 245 mm: room for 4.
    let f = COPY_FRAME;
    let from = at(&v, f.x1, (f.y0 + f.y1) / 2.0);
    let to = at(&v, 245.0, (f.y0 + f.y1) / 2.0);
    drag(&mut h, from, to);
    common::wait_for_workers(&mut h);
    assert_eq!(units(&s, g).len(), 4, "the resize added copies");
    assert!(
        h.query_by_role_and_label(Role::Button, section::COPY_TITLE)
            .is_some(),
        "the section is gone"
    );
    assert_eq!(field_value(&h, section::COUNT_LABEL), "4");
}

#[test]
fn both_sections_offer_turn_into_a_normal_group() {
    let dir = tempfile::tempdir().unwrap();
    // The Auto-copy section: its card, and a click makes a normal group.
    let (s, g) = copied(&dir, None);
    let (mut h, _) = rig(&dir, s.clone());
    common::wait_for_workers(&mut h);
    h.ctx
        .global_style_mut(|st| st.interaction.tooltip_delay = 0.0);
    let card_shows = |h: &mut AppHarness, card: &str| {
        let card = &flatcraft::ui::groups::full(card);
        let before = h.query_all_by_label_contains(card).count();
        let at = make_plain_button(h).center();
        h.hover_at(at);
        h.run_plan();
        h.run_plan();
        let shown = h.query_all_by_label_contains(card).count() > before;
        h.hover_at(egui::pos2(1.0, 1.0));
        h.run_plan();
        shown
    };
    assert!(card_shows(&mut h, auto_group::MAKE_PLAIN_COPY_CARD));
    let steps = undo_len(&s);
    let all = units(&s, g);
    let at = make_plain_button(&h).center();
    click_at(&mut h, at);
    h.run_plan();
    common::wait_for_workers(&mut h);
    assert_eq!(undo_len(&s), steps + 1);
    assert!(!is_auto_copy(&s, g));
    assert_eq!(units(&s, g), all, "every copy stays");
    assert!(
        h.query_by_role_and_label(Role::Button, section::COPY_TITLE)
            .is_none()
    );
    // The Auto-arrange section: its card, and the same.
    let dir = tempfile::tempdir().unwrap();
    let (s, _, g) = grouped(&dir);
    let (mut h, _) = rig(&dir, s.clone());
    common::wait_for_workers(&mut h);
    h.ctx
        .global_style_mut(|st| st.interaction.tooltip_delay = 0.0);
    assert!(
        h.query_by_role_and_label(Role::Button, section::TITLE)
            .is_some()
    );
    assert!(card_shows(&mut h, auto_group::MAKE_PLAIN_CARD));
    let steps = undo_len(&s);
    let at = make_plain_button(&h).center();
    click_at(&mut h, at);
    h.run_plan();
    common::wait_for_workers(&mut h);
    assert_eq!(undo_len(&s), steps + 1);
    assert!(auto_groups(&s).iter().all(|(id, _)| *id != g));
    assert!(
        h.query_by_role_and_label(Role::Button, section::TITLE)
            .is_none()
    );
}

#[test]
fn the_copies_field_follows_undo_and_redo() {
    let dir = tempfile::tempdir().unwrap();
    let (s, g) = copied(&dir, Some(2));
    let (mut h, _) = rig(&dir, s.clone());
    common::wait_for_workers(&mut h);
    type_in_field(&mut h, section::COUNT_LABEL, "3");
    assert_eq!(copy_count(&s, g), Some(3));
    assert_eq!(field_value(&h, section::COUNT_LABEL), "3");
    exec(&s, "edit.undo", json!({}));
    h.run_plan();
    assert_eq!(copy_count(&s, g), Some(2));
    assert_eq!(field_value(&h, section::COUNT_LABEL), "2");
    exec(&s, "edit.redo", json!({}));
    h.run_plan();
    assert_eq!(copy_count(&s, g), Some(3));
    assert_eq!(field_value(&h, section::COUNT_LABEL), "3");
}

#[test]
fn another_auto_copy_group_starts_with_a_clean_count_field() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = import_square(&s);
    let b = import_square(&s);
    exec(&s, "object.move", json!({ "ids": [b], "dy_mm": 150.0 }));
    let first = copy_group(&s, a, COPY_FRAME, Some(2));
    let second = copy_group(&s, b, Rect::new(10.0, 160.0, 125.0, 220.0), Some(1));
    select(&s, &units(&s, first));
    let (mut h, _) = rig(&dir, s.clone());
    common::wait_for_workers(&mut h);
    // An edit of the first group's count, not committed.
    let at = field(&h, section::COUNT_LABEL).center();
    click_at(&mut h, at);
    h.run_plan();
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.run_plan();
    h.event(egui::Event::Text("7".into()));
    h.run_plan();
    let steps = undo_len(&s);
    // The second group selected: its own count, nothing sent.
    select(&s, &units(&s, second));
    h.run_plan();
    h.run_plan();
    common::wait_for_workers(&mut h);
    assert_eq!(field_value(&h, section::COUNT_LABEL), "1");
    assert_eq!(undo_len(&s), steps);
    assert_eq!(copy_count(&s, first), Some(2));
    assert_eq!(copy_count(&s, second), Some(1));
    // A count typed now goes to the second group only.
    type_in_field(&mut h, section::COUNT_LABEL, "2");
    assert_eq!(undo_len(&s), steps + 1);
    assert_eq!(copy_count(&s, first), Some(2));
    assert_eq!(copy_count(&s, second), Some(2));
}

#[test]
fn break_apart_of_a_whole_auto_copy_group_is_dimmed_like_the_engine_refuses_it() {
    use flatcraft_engine::auto_group::copies::BREAK_IN_COPY;
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    // A source of two parts.
    let two = exec(
        &s,
        "object.import_svg",
        json!({
            "svg": r#"<svg xmlns="http://www.w3.org/2000/svg" width="200mm" height="200mm" viewBox="0 0 200 200"><rect x="0" y="0" width="20" height="20"/><rect x="30" y="0" width="20" height="20"/></svg>"#,
            "name": "two",
        }),
    )["id"]
        .as_u64()
        .unwrap();
    let g = copy_group(&s, two, Rect::new(0.0, 0.0, 120.0, 40.0), None);
    assert!(units(&s, g).len() > 1);
    // The whole group selected, as a click on it does.
    select(&s, &leaves(&s, g));
    let (mut h, _) = rig(&dir, s.clone());
    h.run_plan();
    let sn = snap(&mut h);
    let why = tools::by_act(Act::BreakApart).blocked(&sn);
    assert_eq!(why, Some(BREAK_IN_COPY));
    let steps = undo_len(&s);
    assert_eq!(
        refusal(&s, "object.break_apart", json!({ "ids": [g] })),
        why.unwrap()
    );
    assert_eq!(
        refusal(&s, "object.break_apart", json!({ "ids": leaves(&s, g) })),
        why.unwrap()
    );
    assert_eq!(undo_len(&s), steps);
    // The text says what to do: a normal group breaks apart.
    exec(&s, "group.make_plain", json!({ "group_id": g }));
    h.run_plan();
    assert_eq!(tools::by_act(Act::BreakApart).blocked(&snap(&mut h)), None);
}
