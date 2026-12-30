//! Outlines in the window: a greyed original is drawn faint with its
//! reason, every "is it cut" question goes through the engine's rule, an
//! outline moves along with its dragged sources (and they with it), and
//! an outline's box turns but has no scale handles.

use crate::common;

use common::prepare::*;
use common::*;
use egui::accesskit::Role;
use egui_kittest::kittest::Queryable as _;
use flatcraft::ui::prepare::{self, Drag};
use flatcraft::ui::{arrange, canvas, cutview, export_dialog};
use flatcraft_engine::session::Origin;
use flatcraft_mcp::SharedSession;
use serde_json::{Value, json};

fn run(s: &SharedSession, id: &str, params: Value) -> Value {
    s.lock().unwrap().execute(id, params, Origin::User).unwrap()
}

/// Runs `object.offset` on `ids` at `d` mm and returns the first outline.
fn offset(s: &SharedSession, ids: &[u64], d: f64) -> u64 {
    run(s, "object.offset", json!({ "ids": ids, "distance_mm": d }))["created"][0]
        .as_u64()
        .unwrap()
}

fn snap(h: &mut AppHarness) -> prepare::Snapshot {
    let ctx = h.ctx.clone();
    prepare::snapshot(app_mut(h), &ctx)
}

#[test]
fn a_greyed_original_is_faint_and_its_card_names_the_outline() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = import_square(&s);
    let o = offset(&s, &[a], 3.0);
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    wait_for_workers(&mut h);
    let snap = snap(&mut h);
    assert_eq!(snap.object(a).unwrap().greyed_by, Some(o));
    assert!(!snap.object(a).unwrap().is_cut() && snap.object(a).unwrap().cut_enabled);
    assert!(snap.object(o).unwrap().is_outline() && snap.object(o).unwrap().is_cut());
    assert_eq!(
        snap.nothing_cut.get(&a).unwrap(),
        &cutview::greyed_reason("square outline")
    );
    assert!(!snap.nothing_cut.contains_key(&o));
}

#[test]
fn a_greyed_original_is_drawn_faint_and_dashed() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = import_square(&s);
    offset(&s, &[a], 3.0);
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    wait_for_workers(&mut h);
    // The original's square is drawn only as dashes: no closed line along
    // its edge.
    let r = screen_bounds(&h, &s, a);
    assert!(
        object_paths(&h, r).iter().all(|p| !is_ring(p)),
        "a greyed original is dashed"
    );
    assert_eq!(app(&h).ui.prepare.canvas_drawn.faint, 1);
}

#[test]
fn a_click_inside_an_outside_outline_picks_the_original() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = import_square(&s);
    let o = offset(&s, &[a], 3.0);
    select_none(&s);
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    wait_for_workers(&mut h);
    let centre = screen_bounds(&h, &s, a).center();
    click_at(&mut h, centre);
    assert_eq!(selection(&s), vec![a]);
    // On the outline's line: the outline. A quarter down its side, away
    // from the handles of the selected original.
    let r = screen_bounds(&h, &s, o);
    let line = egui::pos2(r.left(), r.top() + r.height() / 4.0);
    click_at(&mut h, line);
    assert_eq!(selection(&s), vec![o]);
}

#[test]
fn the_outline_of_a_dragged_source_moves_along() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = import_square(&s);
    let o = offset(&s, &[a], 3.0);
    let b = square_at(&s, 80.0);
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    wait_for_workers(&mut h);
    let snap = snap(&mut h);
    let drag = Drag::Move {
        doc_id: snap.doc_id,
        ids: vec![a],
        start: kurbo::Point::new(0.0, 0.0),
        current: kurbo::Point::new(12.0, 5.0),
        offset: kurbo::Vec2::ZERO,
        shapes: None,
        join: Default::default(),
    };
    let want = kurbo::Affine::translate((12.0, 5.0));
    assert_eq!(canvas::drag_preview(Some(&drag), &snap, o), Some(want));
    assert_eq!(canvas::drag_preview(Some(&drag), &snap, b), None);
    let back = Drag::Move {
        doc_id: snap.doc_id,
        ids: vec![o],
        start: kurbo::Point::ORIGIN,
        current: kurbo::Point::new(12.0, 5.0),
        offset: kurbo::Vec2::ZERO,
        shapes: None,
        join: Default::default(),
    };
    assert_eq!(
        canvas::drag_preview(Some(&back), &snap, a),
        Some(want),
        "and the other way round"
    );
    assert_eq!(snap.followers(&[a]), vec![a, o]);
    assert_eq!(snap.followers(&[o]), vec![o, a]);
    assert_eq!(snap.followers(&[b]), vec![b]);
}

#[test]
fn an_outline_has_the_rotate_zone_but_no_scale_handles() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = import_square(&s);
    let o = offset(&s, &[a], 3.0);
    select(&s, &[o]);
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    wait_for_workers(&mut h);
    let snap = snap(&mut h);
    assert_eq!(canvas::grips(&snap), canvas::Grips::RotateOnly);
    select(&s, &[a]);
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    let snap = self::snap(&mut h);
    assert_eq!(canvas::grips(&snap), canvas::Grips::All);
}

#[test]
fn turning_an_outline_on_the_canvas_turns_its_original_about_their_box() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = import_square(&s);
    let o = offset(&s, &[a], 3.0);
    select(&s, &[o]);
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    wait_for_workers(&mut h);
    // Just outside the top-right corner of the selection box: the rotate
    // zone. A quarter turn about the box centre.
    let r = screen_bounds(&h, &s, o);
    let c = r.center();
    let from = r.right_top() + egui::vec2(8.0, -8.0);
    let to = c + egui::vec2(-(from.y - c.y), from.x - c.x);
    drag(&mut h, from, to);
    wait_for_workers(&mut h);
    let st = state(&s);
    let obj = |id: u64| {
        st["objects"]
            .as_array()
            .unwrap()
            .iter()
            .find(|x| x["id"] == id)
            .unwrap()
            .clone()
    };
    assert!(
        (obj(a)["transform"]["rotation_deg"].as_f64().unwrap() - 90.0).abs() < 0.5,
        "{}",
        obj(a)
    );
    // The original stays inside its outline.
    let (ba, bo) = (bounds(&s, a), bounds(&s, o));
    for k in ["x0", "y0"] {
        assert!(ba[k].as_f64().unwrap() > bo[k].as_f64().unwrap());
    }
    for k in ["x1", "y1"] {
        assert!(ba[k].as_f64().unwrap() < bo[k].as_f64().unwrap());
    }
}

#[test]
fn a_greyed_original_alone_is_not_offered_for_export() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = import_square(&s);
    let o = offset(&s, &[a], 3.0);
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    let snap = snap(&mut h);
    assert_eq!(
        export_dialog::selected_why(&snap, &[a]),
        Some(export_dialog::ALL_GREYED)
    );
    assert_eq!(export_dialog::selected_why(&snap, &[a, o]), None);
    assert_eq!(export_dialog::menu_why(Some(&snap)), None);
}

#[test]
fn an_outline_dims_its_cut_mode_strokes_and_link_with_a_plain_reason() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = import_square(&s);
    let o = offset(&s, &[a], 3.0);
    select(&s, &[o]);
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    wait_for_workers(&mut h);
    for label in ["Line mode", "Strokes"] {
        assert!(disabled(&h, label), "{label}");
    }
    let snap = snap(&mut h);
    let why = flatcraft::ui::context_menu::Item::LinkCopies
        .why(&snap, &app(&h).ui.prepare, &[a, o])
        .expect("Link copies is dimmed for an outline");
    assert!(!why.contains("object."), "{why}");
}

/// The new objects of the document since `before`, as (name, centre).
fn new_centres(s: &SharedSession, before: &[u64]) -> Vec<(String, kurbo::Point)> {
    state(s)["objects"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|x| !before.contains(&x["id"].as_u64().unwrap()))
        .map(|x| {
            let id = x["id"].as_u64().unwrap();
            (
                x["name"].as_str().unwrap().to_string(),
                object_centre(s, id),
            )
        })
        .collect()
}

#[test]
fn copies_of_an_inside_outline_preview_what_ok_makes() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = import_square(&s);
    let o = run(
        &s,
        "object.offset",
        json!({ "ids": [a], "distance_mm": 5.0, "side": "inside" }),
    )["created"][0]
        .as_u64()
        .unwrap();
    select(&s, &[o]);
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    wait_for_workers(&mut h);
    h.get_by_role_and_label(Role::Button, "Copies").click();
    h.run_plan();
    {
        let r = values(&mut h);
        r.set("object.copies", "layout.grid.columns", 3);
        r.set("pattern.rectangular", "rows", 1);
    }
    h.run_plan();
    let ghosts = {
        let ctx = h.ctx.clone();
        let app = app_mut(&mut h);
        let snap = prepare::snapshot(app, &ctx);
        arrange::ghosts(&snap, app.ui.prepare.panel.as_ref().unwrap())
    };
    // Two copies of the original and two of its outline.
    assert_eq!(ghosts.len(), 4, "{ghosts:?}");
    click_ok(&mut h);
    let made = new_centres(&s, &[a, o]);
    assert_eq!(made.len(), 4);
    for (id, g) in &ghosts {
        let at = *g * kurbo::Point::ZERO;
        assert!(
            made.iter().any(|(_, c)| (*c - at).hypot() < 1e-6),
            "ghost of {id} at {at:?}, made {made:?}"
        );
    }
}

#[test]
fn copies_of_an_original_with_its_outline_bring_the_outline() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = import_square(&s);
    let o = offset(&s, &[a], 3.0);
    select(&s, &[a, o]);
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    wait_for_workers(&mut h);
    assert!(
        !disabled(&h, "Copies"),
        "the original and its outline are one"
    );
    h.get_by_role_and_label(Role::Button, "Copies").click();
    h.run_plan();
    {
        let r = values(&mut h);
        r.set("object.copies", "layout.grid.columns", 2);
        r.set("pattern.rectangular", "rows", 1);
    }
    h.run_plan();
    click_ok(&mut h);
    let st = state(&s);
    let objects = st["objects"].as_array().unwrap();
    assert_eq!(objects.len(), 4);
    assert_eq!(
        objects.iter().filter(|x| x["kind"] == "offset").count(),
        2,
        "{st}"
    );
}

#[test]
fn an_outline_turns_about_the_box_of_it_and_its_original_as_the_engine_turns_it() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    // A right triangle: its box centre is not the centre of its turned
    // box.
    let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="200mm" height="200mm" viewBox="0 0 200 200"><path d="M20 20 L80 20 L20 50 Z"/></svg>"#;
    let a = run(
        &s,
        "object.import_svg",
        json!({ "svg": svg, "name": "wedge" }),
    )["id"]
        .as_u64()
        .unwrap();
    let o = offset(&s, &[a], 3.0);
    run(&s, "object.rotate", json!({ "ids": [a], "degrees": 30.0 }));
    select(&s, &[o]);
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    wait_for_workers(&mut h);
    let snap = snap(&mut h);
    let pieces = snap.pieces_of(&snap.units());
    assert_eq!(pieces, vec![vec![o]]);
    let pivot = snap.piece_centre(&pieces[0]).unwrap();
    let own = snap.object(o).unwrap().transform.center_mm;
    assert!((pivot - own).hypot() > 0.1, "the test tells them apart");
    let before = object_centre(&s, a);
    run(&s, "object.rotate", json!({ "ids": [o], "degrees": 90.0 }));
    let turned = kurbo::Affine::translate(pivot.to_vec2())
        * kurbo::Affine::rotate(90f64.to_radians())
        * kurbo::Affine::translate(-pivot.to_vec2());
    let want = turned * before;
    assert!(
        (object_centre(&s, a) - want).hypot() < 1e-6,
        "{:?} vs {want:?}",
        object_centre(&s, a)
    );
}

#[test]
fn the_move_card_previews_the_original_moving_with_its_outline() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = import_square(&s);
    let o = offset(&s, &[a], 3.0);
    select(&s, &[o]);
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    wait_for_workers(&mut h);
    open_panel(&mut h, "Move / Copy...");
    {
        let m = values(&mut h);
        m.set("object.move", "dx_mm", 10.0);
        m.set("object.move", "dy_mm", 0.0);
    }
    h.run_plan();
    let ghosts = {
        let ctx = h.ctx.clone();
        let app = app_mut(&mut h);
        let snap = prepare::snapshot(app, &ctx);
        arrange::ghosts(&snap, app.ui.prepare.panel.as_ref().unwrap())
    };
    let mut ids: Vec<u64> = ghosts.iter().map(|(id, _)| *id).collect();
    ids.sort_unstable();
    assert_eq!(ids, vec![a, o]);
    let want = object_centre(&s, a) + kurbo::Vec2::new(10.0, 0.0);
    let ga = ghosts.iter().find(|(id, _)| *id == a).unwrap().1;
    assert!(
        (ga * kurbo::Point::ZERO - want).hypot() < 1e-9,
        "{ghosts:?} want {want:?}"
    );
}

#[test]
fn an_outline_around_two_stays_put_when_only_one_of_them_is_dragged() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = import_square(&s);
    let b = square_at(&s, 80.0);
    let o = run(
        &s,
        "object.offset",
        json!({ "ids": [a, b], "distance_mm": 3.0, "one_outline": true }),
    )["created"][0]
        .as_u64()
        .unwrap();
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    wait_for_workers(&mut h);
    let snap = snap(&mut h);
    let drag = |ids: Vec<u64>| Drag::Move {
        doc_id: snap.doc_id,
        ids,
        start: kurbo::Point::ORIGIN,
        current: kurbo::Point::new(12.0, 5.0),
        offset: kurbo::Vec2::ZERO,
        shapes: None,
        join: Default::default(),
    };
    let want = Some(kurbo::Affine::translate((12.0, 5.0)));
    // One of its two sources: it is made again at the drop.
    assert_eq!(canvas::drag_preview(Some(&drag(vec![a])), &snap, o), None);
    assert_eq!(snap.followers(&[a]), vec![a]);
    // Both: it is carried along.
    assert_eq!(
        canvas::drag_preview(Some(&drag(vec![a, b])), &snap, o),
        want
    );
    assert_eq!(snap.followers(&[a, b]), vec![a, b, o]);
    // The outline itself: both its sources come.
    assert_eq!(canvas::drag_preview(Some(&drag(vec![o])), &snap, b), want);
}

#[test]
fn a_greyed_original_of_a_hidden_or_skipped_outline_says_neither_is_cut() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = import_square(&s);
    let o = offset(&s, &[a], 3.0);
    run(&s, "object.set_cut", json!({ "ids": [o], "cut": false }));
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    wait_for_workers(&mut h);
    let got = snap(&mut h);
    assert_eq!(
        got.nothing_cut.get(&a).unwrap(),
        &cutview::greyed_skipped_reason("square outline")
    );
    run(&s, "object.set_cut", json!({ "ids": [o], "cut": true }));
    run(
        &s,
        "object.set_visible",
        json!({ "ids": [o], "visible": false }),
    );
    h.run_plan();
    let got = snap(&mut h);
    assert_eq!(
        got.nothing_cut.get(&a).unwrap(),
        &cutview::greyed_hidden_reason("square outline")
    );
    for t in [
        cutview::greyed_skipped_reason("x"),
        cutview::greyed_hidden_reason("x"),
    ] {
        assert!(
            !t.contains('\u{2014}') && t.contains("neither is cut"),
            "{t}"
        );
    }
}

#[test]
fn a_greyed_original_of_an_empty_outline_says_neither_is_cut_like_the_job() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = import_square(&s);
    let o = offset(&s, &[a], 3.0);
    run(
        &s,
        "object.set_offset",
        json!({ "id": o, "side": "inside", "distance_mm": 10 }),
    );
    run(&s, "object.scale", json!({ "ids": [a], "factor": 0.2 }));
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    wait_for_workers(&mut h);
    let got = snap(&mut h);
    let want = cutview::greyed_empty_reason("square outline");
    assert_eq!(got.nothing_cut.get(&a).unwrap(), &want);
    assert!(!want.contains('\u{2014}') && want.contains("neither is cut"));
    // The job's warning says the same words.
    let job = run(&s, "job.preview", json!({}));
    assert!(job["warnings"].to_string().contains(&want), "{job}");
}

#[test]
fn copies_of_an_original_with_two_outlines_say_to_group_them() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = import_square(&s);
    let o1 = offset(&s, &[a], 3.0);
    let o2 = offset(&s, &[a], 6.0);
    select(&s, &[a, o1, o2]);
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    let snap = snap(&mut h);
    let tool = flatcraft::ui::tools::TOOLS
        .iter()
        .find(|t| t.title == "Copies...")
        .unwrap();
    assert_eq!(
        tool.blocked_for(&snap, &[a, o1, o2]),
        Some(flatcraft::ui::tools::COPIES_GROUP_FIRST)
    );
    assert!(
        flatcraft::ui::inspector::object::OUTLINE_CUT
            .ends_with("follows the line mode and strokes of the original, so change them there.")
    );
}

#[test]
fn offset_sits_in_edit_after_circular_and_opens_its_card() {
    let ids: Vec<&str> = flatcraft::ui::tools::GroupId::Edit
        .tools()
        .map(|t| t.id)
        .collect();
    assert_eq!(
        ids,
        [
            "duplicate",
            "copies",
            "pattern.rectangular",
            "pattern.circular",
            "offset",
            "edit_shapes",
            "break_apart",
            "convert_to_paths",
            "split_by_colour",
            "cut",
            "copy",
            "paste",
            "paste_in_place",
            "paste_here",
            "delete"
        ]
    );
    assert!(flatcraft_engine::prefs::default_ribbon_pins().contains(&"offset".to_string()));
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = import_square(&s);
    select_none(&s);
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    assert!(disabled(&h, "Offset"), "nothing selected");
    select(&s, &[a]);
    h.run_plan();
    h.get_by_role_and_label(Role::Button, "Offset").click();
    h.run_plan();
    assert_eq!(
        app(&h).ui.prepare.panel.as_ref().map(|p| p.kind),
        Some(arrange::PanelKind::Offset)
    );
    for label in [
        "Distance",
        "Side",
        "Corners",
        "Fill holes",
        "One outline around all",
        "Cut the original too",
    ] {
        h.get_by_label(label);
    }
    assert!(disabled(&h, "One outline around all"), "one unit");
    h.get_by_label("One outline around all").hover();
    h.run_plan();
    assert!(
        h.query_by_label_contains("Only one object is selected")
            .is_some()
    );
}

#[test]
fn offset_is_dimmed_for_outlines_alone_and_says_why() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = import_square(&s);
    let o = offset(&s, &[a], 3.0);
    select(&s, &[o]);
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    let snap = snap(&mut h);
    let t = flatcraft::ui::tools::by_act(flatcraft::ui::tools::Act::Offset);
    assert_eq!(
        t.blocked(&snap),
        Some(
            "These are outlines already. Select the original and offset it again with a bigger distance."
        )
    );
    assert_eq!(
        t.blocked_for(&snap, &[]),
        Some("Select the objects to outline first.")
    );
    assert_eq!(t.blocked_for(&snap, &[a]), None);
    assert!(disabled(&h, "Offset"));
    // An outline with its original: dimmed, and the card says what to do.
    select(&s, &[a, o]);
    h.run_plan();
    assert!(disabled(&h, "Offset"));
    assert_eq!(
        t.blocked_for(&snap, &[a, o]),
        Some(flatcraft::ui::tools::OFFSET_OUTLINE_AMONG)
    );
    h.get_by_label("Offset").hover();
    h.run_plan();
    assert!(
        h.query_by_label_contains("An outline is part of the selection")
            .is_some()
    );
    // Objects that are gone count as nothing selected.
    assert_eq!(
        t.blocked_for(&snap, &[9999]),
        Some("Select the objects to outline first.")
    );
}

#[test]
fn offset_is_dimmed_for_a_test_pattern_and_says_why() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    s.lock()
        .unwrap()
        .execute("tools.test_patterns", json!({}), Origin::User)
        .unwrap();
    let p = selection(&s)[0];
    let refused = s
        .lock()
        .unwrap()
        .execute(
            "object.offset",
            json!({ "ids": [p], "distance_mm": 3.0 }),
            Origin::User,
        )
        .is_err();
    assert!(refused, "the engine refuses a test pattern");
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    let snap = snap(&mut h);
    let t = flatcraft::ui::tools::by_act(flatcraft::ui::tools::Act::Offset);
    assert_eq!(
        t.blocked_for(&snap, &[p]),
        Some(flatcraft::ui::tools::OFFSET_PATTERN)
    );
    assert!(disabled(&h, "Offset"));
}

/// A group of two squares, selected; returns the group and its squares.
fn group_of_two(s: &SharedSession) -> (u64, [u64; 2]) {
    let a = import_square(s);
    let b = square_at(s, 80.0);
    let g = run(s, "object.group", json!({ "ids": [a, b] }))["group_id"]
        .as_u64()
        .unwrap();
    select(s, &[a, b]);
    (g, [a, b])
}

/// The outlines of the document with their sources, in document order.
fn outlines(s: &SharedSession) -> Vec<(u64, Vec<u64>)> {
    let g = s.lock().unwrap();
    let doc = &g.doc().document;
    doc.objects
        .iter()
        .filter(|o| o.offset.is_some())
        .map(|o| {
            let mut src: Vec<u64> = flatcraft_engine::offset::links::sources_of(doc, o)
                .iter()
                .map(|x| x.id.0)
                .collect();
            src.sort();
            (o.id.0, src)
        })
        .collect()
}

#[test]
fn a_selected_group_gets_one_outline_around_it() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let (_, [a, b]) = group_of_two(&s);
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    h.get_by_role_and_label(Role::Button, "Offset").click();
    h.run_plan();
    click_ok(&mut h);
    let mut want = vec![a, b];
    want.sort();
    let made = outlines(&s);
    assert_eq!(made.len(), 1, "{made:?}");
    assert_eq!(made[0].1, want);
}

#[test]
fn a_group_offset_once_stays_enabled_and_makes_a_second_outline() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let (_, [a, b]) = group_of_two(&s);
    run(
        &s,
        "object.offset",
        json!({ "ids": [a, b], "distance_mm": 3.0 }),
    );
    // The group now holds its own outline; select the whole group.
    let first = outlines(&s)[0].0;
    select(&s, &[a, b, first]);
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    assert!(!disabled(&h, "Offset"));
    h.get_by_role_and_label(Role::Button, "Offset").click();
    h.run_plan();
    values(&mut h).set("object.offset", "distance_mm", 6.0);
    click_ok(&mut h);
    let mut want = vec![a, b];
    want.sort();
    let made = outlines(&s);
    assert_eq!(made.len(), 2, "{made:?}");
    assert!(made.iter().all(|(_, src)| *src == want), "{made:?}");
}

#[test]
fn ok_is_one_undo_step_and_selects_the_outline_and_cancel_changes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = import_square(&s);
    select(&s, &[a]);
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    let before = document_bytes(&s);
    h.get_by_role_and_label(Role::Button, "Offset").click();
    h.run_plan();
    h.get_by_role_and_label(Role::Button, &cancel_name())
        .click();
    h.run_plan();
    assert_eq!(document_bytes(&s), before);
    let undo = undo_len(&s);
    h.get_by_role_and_label(Role::Button, "Offset").click();
    h.run_plan();
    click_ok(&mut h);
    assert_eq!(undo_len(&s), undo + 1);
    let sel = selection(&s);
    assert_eq!(sel.len(), 1);
    assert_ne!(sel[0], a);
}

#[test]
fn the_card_opens_with_the_values_it_last_ran_with() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = import_square(&s);
    let b = square_at(&s, 80.0);
    select(&s, &[a]);
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    h.get_by_role_and_label(Role::Button, "Offset").click();
    h.run_plan();
    values(&mut h).set("object.offset", "distance_mm", 5.0);
    values(&mut h).set("object.offset", "corners", "sharp");
    click_ok(&mut h);
    select(&s, &[b]);
    h.run_plan();
    h.get_by_role_and_label(Role::Button, "Offset").click();
    h.run_plan();
    assert_eq!(
        values(&mut h).f64("object.offset", "distance_mm"),
        Some(5.0)
    );
    assert_eq!(
        values(&mut h).str("object.offset", "corners"),
        Some("sharp")
    );
    let stored = flatcraft_engine::prefs::Preferences::load(&app(&h).config_dir);
    assert_eq!(stored.tool_cards["object.offset distance_mm"], "5.0");
}

#[test]
fn the_context_menu_opens_the_offset_card() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = import_square(&s);
    select(&s, &[a]);
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    let snap = snap(&mut h);
    let items = flatcraft::ui::context_menu::items(&snap, &app(&h).ui.prepare, &[a]);
    use flatcraft::ui::context_menu::Item;
    assert_eq!(items[0][..3], [Item::Duplicate, Item::Copies, Item::Offset]);
    assert_eq!(Item::Offset.label(), "Offset...");
    let mut actions = Vec::new();
    let st = &mut app_mut(&mut h).ui.prepare;
    flatcraft::ui::context_menu::run_item(Item::Offset, &snap, st, &[a], &mut actions);
    assert_eq!(
        st.panel.as_ref().map(|p| p.kind),
        Some(arrange::PanelKind::Offset)
    );
}

#[test]
fn the_auto_arrange_preview_packs_an_outline_with_its_original() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = import_square(&s);
    let o = offset(&s, &[a], 3.0);
    let b = square_at(&s, 80.0);
    select(&s, &[a, b]);
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    wait_for_workers(&mut h);
    let sn = snap(&mut h);
    arrange::open(
        &mut app_mut(&mut h).ui.prepare,
        &sn,
        arrange::PanelKind::ArrangeOnce,
    );
    h.run_plan();
    let sn = snap(&mut h);
    let p = app(&h).ui.prepare.panel.clone().unwrap();
    let ghosts = arrange::ghosts(&sn, &p);
    let ids: Vec<u64> = ghosts.iter().map(|g| g.0).collect();
    assert!(
        ids.contains(&a) && ids.contains(&o) && ids.contains(&b),
        "{ids:?}"
    );
    click_ok(&mut h);
    let centre = |id: u64| {
        let g = s.lock().unwrap();
        g.doc()
            .document
            .get(flatcraft_core::document::ObjectId(id))
            .unwrap()
            .transform
            .center_mm
    };
    for (id, g) in ghosts {
        let at = g * kurbo::Point::ZERO;
        let c = centre(id);
        assert!(
            (at.x - c.x).abs() < 1e-9 && (at.y - c.y).abs() < 1e-9,
            "{id}: preview {at:?}, after OK {c:?}"
        );
    }
}

#[test]
fn the_preview_appears_after_the_worker_answers() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = import_square(&s);
    select(&s, &[a]);
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    // The import is one step already: the preview must add none.
    let undo = undo_len(&s);
    h.get_by_role_and_label(Role::Button, "Offset").click();
    h.run_plan();
    wait_for_workers(&mut h);
    let accent = app(&h).tokens.accent_layout;
    let ghosts = painted(&h)
        .iter()
        .filter(|sh| matches!(sh, egui::Shape::Path(p) if is_ring(p) && p.stroke.color == egui::epaint::ColorMode::Solid(accent)))
        .count();
    assert_eq!(ghosts, 1, "one closed ring in the Prepare accent");
    assert_eq!(undo_len(&s), undo, "a preview changes nothing");
}

#[test]
fn an_empty_preview_dims_ok_with_its_reason() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = import_square(&s);
    select(&s, &[a]);
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    h.get_by_role_and_label(Role::Button, "Offset").click();
    h.run_plan();
    values(&mut h).set("object.offset", "side", "inside");
    values(&mut h).set("object.offset", "distance_mm", 30.0);
    h.run_plan();
    wait_for_workers(&mut h);
    assert!(disabled(&h, "OK"));
    assert!(
        painted_texts(&h)
            .iter()
            .any(|t| t.contains("Nothing is left at this distance."))
    );
}

/// An outliner that waits until `go` is set, then makes the real outline.
fn gated(
    go: &std::sync::Arc<std::sync::atomic::AtomicBool>,
) -> impl Fn(&flatcraft_engine::offset::Input) -> std::sync::Arc<flatcraft_engine::offset::Outline>
+ Send
+ Sync
+ 'static {
    let go = go.clone();
    move |i| {
        while !go.load(std::sync::atomic::Ordering::SeqCst) {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        flatcraft_engine::offset::outline(i)
    }
}

/// A few frames, without waiting for any worker.
fn steps(h: &mut AppHarness) {
    for _ in 0..3 {
        h.step();
    }
}

fn accent_rings(h: &AppHarness) -> usize {
    let accent = egui::epaint::ColorMode::Solid(app(h).tokens.accent_layout);
    painted(h)
        .iter()
        .filter(|sh| matches!(sh, egui::Shape::Path(p) if is_ring(p) && p.stroke.color == accent))
        .count()
}

#[test]
fn the_card_says_working_it_out_and_keeps_the_last_preview_meanwhile() {
    use flatcraft::ui::offset_preview::WORKING;
    use std::sync::atomic::Ordering;
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = import_square(&s);
    select(&s, &[a]);
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    let go = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    app_mut(&mut h)
        .ui
        .prepare
        .offset_preview
        .set_outliner(gated(&go));
    // `run_plan` waits for the preview: frames are stepped by hand here.
    h.get_by_role_and_label(Role::Button, "Offset").click();
    steps(&mut h);
    assert!(app(&h).ui.prepare.offset_preview.busy());
    assert!(painted_texts(&h).iter().any(|t| t == WORKING));
    assert_eq!(accent_rings(&h), 0, "nothing to show yet");
    assert_eq!(
        app(&h).ui.prepare.canvas_drawn.faint,
        1,
        "the original is faint from the start"
    );
    go.store(true, Ordering::SeqCst);
    wait_for_workers(&mut h);
    assert!(!painted_texts(&h).iter().any(|t| t == WORKING));
    assert_eq!(accent_rings(&h), 1);
    // A new distance works again; the last ring stays meanwhile.
    go.store(false, Ordering::SeqCst);
    values(&mut h).set("object.offset", "distance_mm", 6.0);
    steps(&mut h);
    assert!(painted_texts(&h).iter().any(|t| t == WORKING));
    assert_eq!(accent_rings(&h), 1, "the last preview stays on screen");
    go.store(true, Ordering::SeqCst);
    wait_for_workers(&mut h);
    assert!(!painted_texts(&h).iter().any(|t| t == WORKING));
    assert_eq!(accent_rings(&h), 1);
}

#[test]
fn the_newest_preview_wins_and_jobs_never_pile_up() {
    use flatcraft::ui::offset_preview::{OffsetPreview, PreviewKey};
    use flatcraft_engine::offset::{Input, Outline};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    let go = Arc::new(AtomicBool::new(false));
    let gate = go.clone();
    let mut p = OffsetPreview::default();
    // Each outline says which distance it was made for.
    p.set_outliner(move |i: &Input| {
        while !gate.load(Ordering::SeqCst) {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        Arc::new(Outline {
            rings: Vec::new(),
            parts_lost: i.params.distance_mm as usize,
        })
    });
    let input = square_request;
    let key = |d: u64| -> PreviewKey { (1, 1, vec![7], format!("{d}")) };
    let ctx = egui::Context::default();
    for d in 1..=4 {
        p.ask(&ctx, key(d), input(d as f64));
    }
    // Two left to finish, one running, the newest waiting: no more.
    assert_eq!(p.started, 3);
    assert!(p.busy());
    p.ask(&ctx, key(4), input(4.0));
    assert_eq!(p.started, 3, "the same ask starts nothing");
    go.store(true, Ordering::SeqCst);
    let start = std::time::Instant::now();
    while p.busy() {
        assert!(start.elapsed() < std::time::Duration::from_secs(10));
        p.poll();
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    let (outlines, exact) = p.shown(&key(4)).unwrap();
    assert!(exact);
    assert_eq!(outlines[0].parts_lost, 4, "only the newest answer lands");
    assert_eq!(p.started, 4);
    // An older key of the same document and selection shows it, not exact.
    assert!(!p.shown(&key(3)).unwrap().1);
    // Another selection shows nothing.
    assert!(p.shown(&(1, 1, vec![8], "4".into())).is_none());
}

#[test]
fn the_originals_are_faint_while_the_card_is_open_unless_cut_too() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = import_square(&s);
    select(&s, &[a]);
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    wait_for_workers(&mut h);
    assert_eq!(app(&h).ui.prepare.canvas_drawn.faint, 0);
    h.get_by_role_and_label(Role::Button, "Offset").click();
    h.run_plan();
    wait_for_workers(&mut h);
    assert_eq!(app(&h).ui.prepare.canvas_drawn.faint, 1, "left uncut");
    values(&mut h).set("object.offset", "cut_original", true);
    h.run_plan();
    wait_for_workers(&mut h);
    assert_eq!(app(&h).ui.prepare.canvas_drawn.faint, 0, "cut too");
    assert_eq!(accent_rings(&h), 1);
}

#[test]
fn going_back_and_forth_between_values_never_piles_up_jobs() {
    use flatcraft::ui::offset_preview::{OffsetPreview, PreviewKey};
    use flatcraft_engine::offset::{Input, Outline};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    let go = Arc::new(AtomicBool::new(true));
    let gate = go.clone();
    let mut p = OffsetPreview::default();
    p.set_outliner(move |_: &Input| {
        while !gate.load(Ordering::SeqCst) {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        Arc::new(Outline {
            rings: Vec::new(),
            parts_lost: 0,
        })
    });
    let input = square_request(1.0);
    let key = |v: &str| -> PreviewKey { (1, 1, vec![7], v.into()) };
    let ctx = egui::Context::default();
    p.ask(&ctx, key("shown"), input.clone());
    let start = std::time::Instant::now();
    while p.busy() {
        assert!(start.elapsed() < std::time::Duration::from_secs(10));
        p.poll();
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    assert_eq!(p.started, 1);
    // A slow shape: a switch flipped on and back off, again and again.
    go.store(false, Ordering::SeqCst);
    for _ in 0..5 {
        p.ask(&ctx, key("flipped"), input.clone());
        p.ask(&ctx, key("shown"), input.clone());
    }
    assert_eq!(p.started, 4, "at most three jobs run at once");
    go.store(true, Ordering::SeqCst);
}

/// A preview request of the square at `d` mm outside.
fn square_request(d: f64) -> flatcraft::ui::offset_preview::Request {
    use flatcraft::ui::offset_preview::{Request, Unit};
    use flatcraft_core::offset::{Corners, Side};
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = import_square(&s);
    let o = s
        .lock()
        .unwrap()
        .doc()
        .document
        .get(flatcraft_core::document::ObjectId(a))
        .unwrap()
        .clone();
    Request {
        units: vec![Unit {
            name: "square".into(),
            sources: vec![o],
        }],
        one_outline: false,
        params: flatcraft_engine::offset::Params {
            distance_mm: d,
            side: Side::Outside,
            corners: Corners::Round,
            ends: None,
            fill_holes: true,
        },
    }
}

/// Imports a small square (10 mm) at 120,20 mm.
fn small_square(s: &SharedSession) -> u64 {
    let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="200mm" height="200mm" viewBox="0 0 200 200"><rect x="120" y="20" width="10" height="10"/></svg>"#;
    run(
        s,
        "object.import_svg",
        json!({ "svg": svg, "name": "small" }),
    )["id"]
        .as_u64()
        .unwrap()
}

/// Imports a blank picture: it has no cut lines, as a picture that is
/// not traced yet (the engine refuses it the same way).
fn picture(s: &SharedSession, dir: &tempfile::TempDir) -> u64 {
    let path = dir.path().join("disc.png");
    let mut px = tiny_skia::Pixmap::new(100, 100).unwrap();
    px.fill(tiny_skia::Color::WHITE);
    px.save_png(&path).unwrap();
    run(s, "object.import", json!({ "path": path }))["id"]
        .as_u64()
        .unwrap()
}

/// Opens the Offset card on `ids` and waits for its preview. Also gives
/// how many objects were drawn faint before it opened.
fn open_offset(dir: &tempfile::TempDir, s: &SharedSession, ids: &[u64]) -> (AppHarness, usize) {
    select(s, ids);
    let mut h = harness(dir, s.clone(), false);
    to_layout(&mut h);
    wait_for_workers(&mut h);
    let faint = app(&h).ui.prepare.canvas_drawn.faint;
    h.get_by_role_and_label(Role::Button, "Offset").click();
    h.run_plan();
    wait_for_workers(&mut h);
    (h, faint)
}

#[test]
fn a_shape_whose_outline_vanishes_dims_ok_for_the_whole_selection() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = import_square(&s);
    let b = small_square(&s);
    let (mut h, faint) = open_offset(&dir, &s, &[a, b]);
    values(&mut h).set("object.offset", "side", "inside");
    values(&mut h).set("object.offset", "distance_mm", 5.0);
    h.run_plan();
    wait_for_workers(&mut h);
    // The big square keeps a ring, the small one has none: OK would be
    // refused for the whole selection.
    assert!(disabled(&h, "OK"));
    assert!(
        painted_texts(&h)
            .iter()
            .any(|t| t.contains("Nothing is left at this distance."))
    );
    assert_eq!(
        app(&h).ui.prepare.canvas_drawn.faint,
        faint,
        "nothing greys"
    );
}

#[test]
fn a_picture_not_traced_dims_ok_with_the_engines_reason() {
    let reason = flatcraft_engine::commands::offset::NOT_TRACED.replace("{name}", "disc");
    for with_square in [true, false] {
        let dir = tempfile::tempdir().unwrap();
        let s = session(&dir);
        let pic = picture(&s, &dir);
        let mut ids = vec![pic];
        if with_square {
            ids.push(import_square(&s));
        }
        let (h, faint) = open_offset(&dir, &s, &ids);
        let snap = {
            let app = app(&h);
            app.ui.prepare.panel.as_ref().map(|p| p.kind)
        };
        assert_eq!(snap, Some(arrange::PanelKind::Offset));
        assert!(disabled(&h, "OK"), "with square: {with_square}");
        assert!(
            painted_texts(&h).iter().any(|t| t.contains(&reason)),
            "with square: {with_square}: {:?}",
            painted_texts(&h)
        );
        assert_eq!(
            app(&h).ui.prepare.canvas_drawn.faint,
            faint,
            "nothing greys"
        );
    }
}

// ---------------------------------------------------------------- the Outline section

use flatcraft::ui::inspector::offset as section;

/// The linked outline settings of `id` in `document.state`.
fn offset_state(s: &SharedSession, id: u64) -> Value {
    state(s)["objects"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["id"] == id)
        .map(|x| x["offset"].clone())
        .unwrap()
}

/// Folds the Outline section, reads what its header says, and opens it
/// again: the summary shows only while it is folded.
fn folded_summary(h: &mut AppHarness) -> Vec<String> {
    h.get_by_role_and_label(Role::Button, section::TITLE)
        .click();
    h.run_plan();
    let texts = painted_texts(h);
    h.get_by_role_and_label(Role::Button, section::TITLE)
        .click();
    h.run_plan();
    texts
}

#[test]
fn the_outline_section_changes_one_setting_per_step_and_detaches() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = import_square(&s);
    let o = offset(&s, &[a], 3.0);
    select(&s, &[o]);
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    wait_for_workers(&mut h);
    assert!(
        folded_summary(&mut h)
            .iter()
            .any(|t| t == "3 mm · Outside · Round")
    );
    let undo = undo_len(&s);
    h.get_by_label("Cut the original too").click();
    h.run_plan();
    assert_eq!(undo_len(&s), undo + 1);
    assert_eq!(offset_state(&s, o)["cut_original"], true);
    h.get_by_role_and_label(Role::Button, "Select original")
        .click();
    h.run_plan();
    assert_eq!(selection(&s), vec![a]);
    select(&s, &[o]);
    h.run_plan();
    h.get_by_role_and_label(Role::Button, "Detach").click();
    h.run_plan();
    let st = state(&s);
    assert!(
        st["objects"]
            .as_array()
            .unwrap()
            .iter()
            .any(|x| x["id"] == o && x["kind"] != "offset")
    );
}

#[test]
fn an_outline_dims_its_size_and_cut_mode_with_the_reason() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = import_square(&s);
    let o = offset(&s, &[a], 3.0);
    select(&s, &[o]);
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    for label in [
        "Width (mm)",
        "Height (mm)",
        "Scale (%)",
        "Line mode",
        "Strokes",
        "Keep aspect",
    ] {
        assert!(disabled(&h, label), "{label}");
    }
    assert!(!disabled(&h, "X (mm)") && !disabled(&h, "Angle (degrees)"));
    let snap = snap(&mut h);
    for f in [
        prepare::SizeField::Width,
        prepare::SizeField::Height,
        prepare::SizeField::Percent,
    ] {
        assert_eq!(
            flatcraft::ui::ribbon::field_why(f, &snap),
            Some(section::OUTLINE_SIZE)
        );
    }
    // The original alone is sized as usual.
    select(&s, &[a]);
    h.run_plan();
    assert!(!disabled(&h, "Width (mm)") && !disabled(&h, "Keep aspect"));
}

#[test]
fn the_distance_rebuilds_a_same_value_is_no_step_and_out_of_range_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = import_square(&s);
    let o = offset(&s, &[a], 3.0);
    select(&s, &[o]);
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    wait_for_workers(&mut h);
    let w = width(&s, o);
    let undo = undo_len(&s);
    type_into(&mut h, "Distance", "3");
    assert_eq!(undo_len(&s), undo, "the same distance makes no step");
    type_into(&mut h, "Distance", "50");
    h.key_press(egui::Key::Escape);
    h.run_plan();
    assert_eq!(undo_len(&s), undo, "50 mm is refused");
    assert_eq!(offset_state(&s, o)["distance_mm"], 3.0);
    type_into(&mut h, "Distance", "5");
    assert_eq!(undo_len(&s), undo + 1);
    assert_eq!(offset_state(&s, o)["distance_mm"], 5.0);
    assert!((width(&s, o) - (w + 4.0)).abs() < 0.05, "made again");
    assert!(
        folded_summary(&mut h)
            .iter()
            .any(|t| t == "5 mm · Outside · Round")
    );
}

#[test]
fn every_row_of_the_outline_section_has_its_card_in_plain_words() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = import_square(&s);
    let o = offset(&s, &[a], 3.0);
    select(&s, &[o]);
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    wait_for_workers(&mut h);
    for (label, card) in section::rows() {
        assert!(!card.contains("object."), "{label}: {card}");
        assert!(!card.contains('\u{2014}'), "{label}: {card}");
        let before = h
            .query_all_by_label_contains(&flatcraft::ui::groups::full(&card))
            .count();
        h.get_by_label(label).hover();
        h.run_plan();
        h.run_plan();
        assert!(
            h.query_all_by_label_contains(&flatcraft::ui::groups::full(&card))
                .count()
                > before,
            "{label} shows no card"
        );
        h.hover_at(egui::pos2(1.0, 1.0));
        h.run_plan();
    }
    for text in [
        section::SECTION_CARD,
        section::SELECT_CARD,
        section::DETACH_CARD,
        section::OUTLINE_SIZE,
    ] {
        assert!(!text.contains("object."), "{text}");
        assert!(!text.contains('\u{2014}'), "{text}");
    }
}

/// Whether hovering the widget labelled `label` shows a card that holds
/// `text`.
fn hover_shows(h: &mut AppHarness, label: &str, text: &str) -> bool {
    let text = &flatcraft::ui::groups::full(text);
    let before = h.query_all_by_label_contains(text).count();
    h.get_by_label(label).hover();
    h.run_plan();
    h.run_plan();
    let shown = h.query_all_by_label_contains(text).count() > before;
    h.hover_at(egui::pos2(1.0, 1.0));
    h.run_plan();
    shown
}

#[test]
fn the_dimmed_rows_of_an_outline_say_why_on_hover() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = import_square(&s);
    let o = offset(&s, &[a], 3.0);
    select(&s, &[o]);
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    wait_for_workers(&mut h);
    use flatcraft::ui::inspector::object::{OUTLINE_CUT, POSITION, SECTIONS};
    for label in ["Line mode", "Strokes"] {
        assert!(hover_shows(&mut h, label, OUTLINE_CUT), "{label}");
    }
    for label in ["Width (mm)", "Height (mm)", "Scale (%)"] {
        assert!(hover_shows(&mut h, label, section::OUTLINE_SIZE), "{label}");
    }
    // The inspector's own W and H, in Position and size.
    let title = SECTIONS.iter().find(|(id, _)| *id == POSITION).unwrap().1;
    h.get_by_role_and_label(Role::Button, title).scroll_to_me();
    h.run_plan();
    h.get_by_role_and_label(Role::Button, title).click();
    h.run_plan();
    for label in ["Width", "Height"] {
        h.get_by_label(label).scroll_to_me();
        h.run_plan();
        assert!(disabled(&h, label), "{label}");
        assert!(hover_shows(&mut h, label, section::OUTLINE_SIZE), "{label}");
    }
}

#[test]
fn the_shape_of_an_outline_follows_the_strokes_of_its_original() {
    // What OUTLINE_CUT tells the person: the original's cut mode and
    // strokes shape its outline.
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="200mm" height="200mm" viewBox="0 0 200 200"><rect x="20" y="20" width="50" height="50" fill="none" stroke="black" stroke-width="4"/></svg>"#;
    let a = run(
        &s,
        "object.import_svg",
        json!({ "svg": svg, "name": "frame" }),
    )["id"]
        .as_u64()
        .unwrap();
    run(
        &s,
        "object.set_cut_options",
        json!({ "ids": [a], "strokes": "outline" }),
    );
    let o = offset(&s, &[a], 3.0);
    let wide = width(&s, o);
    run(
        &s,
        "object.set_cut_options",
        json!({ "ids": [a], "strokes": "centre_line" }),
    );
    let thin = width(&s, o);
    assert!((wide - thin - 4.0).abs() < 0.05, "{wide} {thin}");
}

#[test]
fn an_outline_of_a_group_selects_the_groups_objects_and_detaches() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let (g, members) = group_of_two(&s);
    let o = offset(&s, &[g], 3.0);
    select(&s, &[o]);
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    wait_for_workers(&mut h);
    h.get_by_role_and_label(Role::Button, section::TITLE);
    h.get_by_role_and_label(Role::Button, "Select original")
        .click();
    h.run_plan();
    let mut sel = selection(&s);
    sel.sort();
    let mut want = members.to_vec();
    want.sort();
    assert_eq!(sel, want);
    select(&s, &[o]);
    h.run_plan();
    let undo = undo_len(&s);
    h.get_by_role_and_label(Role::Button, "Detach").click();
    h.run_plan();
    assert_eq!(undo_len(&s), undo + 1);
    assert!(outlines(&s).is_empty(), "detached");
    assert!(h.query_by_label(section::TITLE).is_none(), "no section");
}

#[test]
fn the_outline_sections_rows_are_reachable_in_a_small_window() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    s.lock().unwrap().prefs.panel_settings = flatcraft_engine::prefs::PanelUser::Open;
    let a = import_square(&s);
    let o = offset(&s, &[a], 3.0);
    select(&s, &[o]);
    let mut h = harness_sized(&dir, s.clone(), [900.0, 900.0], 8, |a| a);
    to_layout(&mut h);
    wait_for_workers(&mut h);
    if let Some(rail) = h.query_by_label_contains("Open the Object and Job panel") {
        rail.click();
        h.run_plan();
    }
    let window = h.ctx.content_rect();
    let left = app(&h).ui.prepare.canvas_rect.right();
    for (label, card) in section::rows() {
        let found: Vec<_> = h
            .query_all_by_label(label)
            .filter(|n| n.rect().left() >= left)
            .collect();
        assert_eq!(found.len(), 1, "{label} in the inspector");
        found[0].scroll_to_me();
        h.run_plan();
        let r = h.get_by_label(label).rect();
        assert!(window.contains_rect(r), "{label} at {r:?} in {window:?}");
        assert!(hover_shows(&mut h, label, &card), "{label} shows no card");
    }
}

// ---------------------------------------------------------------- lines

use flatcraft::ui::offset_card;

/// Imports a line of 40 mm at 20,`y` mm.
fn line_at(s: &SharedSession, y: f64) -> u64 {
    let svg = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="200mm" height="200mm" viewBox="0 0 200 200"><path d="M20 {y} H60" fill="none" stroke="#000" stroke-width="0.1"/></svg>"##
    );
    let r = run(
        s,
        "object.import_svg",
        json!({ "svg": svg, "name": "line" }),
    );
    r["id"].as_u64().unwrap()
}

/// The Offset card, opened on `ids` in the running window.
fn open_on(h: &mut AppHarness, s: &SharedSession, ids: &[u64]) {
    select(s, ids);
    h.run_plan();
    h.get_by_role_and_label(Role::Button, "Offset").click();
    h.run_plan();
    wait_for_workers(h);
}

fn window(dir: &tempfile::TempDir, s: &SharedSession) -> AppHarness {
    let mut h = harness(dir, s.clone(), false);
    to_layout(&mut h);
    wait_for_workers(&mut h);
    h
}

/// The params OK would send.
fn sent(h: &mut AppHarness) -> Value {
    let sn = snap(h);
    app(h).ui.prepare.panel.as_ref().unwrap().params(&sn).1
}

#[test]
fn lines_get_a_thickness() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = line_at(&s, 40.0);
    let mut h = window(&dir, &s);
    open_on(&mut h, &s, &[a]);
    assert!(h.query_by_label("Distance").is_none());
    let top = |l: &str| h.get_by_label(l).rect().top();
    for below in ["Ends", "Corners", "Fill holes", "Side"] {
        assert!(top("Thickness") < top(below), "{below}");
    }
    let p = sent(&mut h);
    assert_eq!(p["distance_mm"], 0.75, "starts 1.5 mm thick");
    type_into(&mut h, "Thickness", "3");
    let p = sent(&mut h);
    assert_eq!(p["distance_mm"], 1.5);
    assert_eq!(p["side"], "outside");
    assert_eq!(p["ends"], "round");
    assert_eq!(p["fill_holes"], false);
    assert_eq!(p["cut_original"], false);
    click_ok(&mut h);
    let made = selection(&s)[0];
    assert!((width(&s, made) - 43.0).abs() < 0.05);
    assert_eq!(offset_state(&s, made)["distance_mm"], 1.5);
}

#[test]
fn side_is_dimmed_for_lines_and_ends_for_shapes() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let (a, b) = (line_at(&s, 90.0), import_square(&s));
    let mut h = window(&dir, &s);
    open_on(&mut h, &s, &[a]);
    assert!(disabled(&h, "Side") && !disabled(&h, "Ends"));
    assert!(hover_shows(&mut h, "Side", offset_card::NO_SIDE_FOR_LINES));
    open_on(&mut h, &s, &[b]);
    assert!(!disabled(&h, "Side") && disabled(&h, "Ends"));
    assert!(hover_shows(&mut h, "Ends", offset_card::NO_ENDS_FOR_SHAPES));
}

#[test]
fn lines_and_shapes_remember_apart() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let (a, b) = (line_at(&s, 90.0), import_square(&s));
    let mut h = window(&dir, &s);
    open_on(&mut h, &s, &[b]);
    values(&mut h).set("object.offset", "distance_mm", 5.0);
    values(&mut h).set("object.offset", "corners", "sharp");
    values(&mut h).set("object.offset", "side", "both");
    click_ok(&mut h);
    open_on(&mut h, &s, &[a]);
    let p = sent(&mut h);
    assert_eq!(
        (&p["distance_mm"], &p["corners"]),
        (&json!(0.75), &json!("round"))
    );
    type_into(&mut h, "Thickness", "4");
    values(&mut h).set(offset_card::LINES, "ends", "flat");
    values(&mut h).set("object.offset", "fill_holes", true);
    click_ok(&mut h);
    // Now, and after a restart.
    for again in [false, true] {
        if again {
            h = window(&dir, &s);
        }
        open_on(&mut h, &s, &[b]);
        let p = sent(&mut h);
        assert_eq!(p["distance_mm"], 5.0, "{again}");
        assert_eq!(
            (&p["corners"], &p["side"]),
            (&json!("sharp"), &json!("both"))
        );
        assert_eq!(p["fill_holes"], true);
        open_on(&mut h, &s, &[a]);
        let p = sent(&mut h);
        assert_eq!(
            (&p["distance_mm"], &p["ends"]),
            (&json!(2.0), &json!("flat"))
        );
        assert_eq!(p["fill_holes"], false, "loops always start open");
        assert_eq!(p["side"], "outside");
    }
}

#[test]
fn a_line_is_never_cut_because_of_the_last_sticker() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let (a, b) = (line_at(&s, 90.0), import_square(&s));
    let mut h = window(&dir, &s);
    open_on(&mut h, &s, &[b]);
    values(&mut h).set("object.offset", "cut_original", true);
    click_ok(&mut h);
    open_on(&mut h, &s, &[a]);
    assert_eq!(sent(&mut h)["cut_original"], false);
    let label = "Cut the original too";
    assert!(hover_shows(&mut h, label, "right through the middle"));
    // On for this one line only.
    values(&mut h).set("object.offset", "cut_original", true);
    assert_eq!(sent(&mut h)["cut_original"], true);
    click_ok(&mut h);
    open_on(&mut h, &s, &[a]);
    assert_eq!(sent(&mut h)["cut_original"], false);
    // The sticker's own switch stays as it was.
    open_on(&mut h, &s, &[b]);
    assert_eq!(sent(&mut h)["cut_original"], true);
}

#[test]
fn lines_and_shapes_together_get_the_shape_card() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let (a, b) = (line_at(&s, 90.0), import_square(&s));
    let mut h = window(&dir, &s);
    open_on(&mut h, &s, &[a, b]);
    assert!(h.query_by_label("Thickness").is_none());
    for label in ["Distance", "Side", "Ends"] {
        assert!(!disabled(&h, label), "{label}");
    }
    let p = sent(&mut h);
    assert_eq!(
        (&p["ends"], &p["fill_holes"]),
        (&json!("round"), &json!(true))
    );
}

#[test]
fn the_card_of_a_shape_is_as_before() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let b = import_square(&s);
    let mut h = window(&dir, &s);
    open_on(&mut h, &s, &[b]);
    let p = sent(&mut h);
    let want = json!({
        "distance_mm": 3, "side": "outside", "corners": "round",
        "fill_holes": true, "one_outline": false, "cut_original": false,
    });
    assert_eq!(p, want);
}

#[test]
fn the_texts_of_the_lines_card_are_plain() {
    for t in [
        offset_card::NO_SIDE_FOR_LINES,
        offset_card::NO_ENDS_FOR_SHAPES,
        offset_card::LINES_DESCRIPTION,
        offset_card::CUT_THE_LINE_CARD,
        offset_card::CUT_THE_LINES_CARD,
        offset_card::FILL_LOOPS_CARD,
    ] {
        assert!(!t.contains('\u{2014}') && !t.contains("object."), "{t}");
    }
}

/// The window with the outline `o` selected.
fn window_on(dir: &tempfile::TempDir, s: &SharedSession, o: u64) -> AppHarness {
    select(s, &[o]);
    window(dir, s)
}

#[test]
fn the_section_of_a_line_shows_its_thickness() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = line_at(&s, 40.0);
    let o = offset(&s, &[a], 1.5);
    let mut h = window_on(&dir, &s, o);
    assert!(h.query_by_label("Distance").is_none());
    let said = folded_summary(&mut h);
    assert!(said.iter().any(|t| t == "3 mm thick · Round"), "{said:?}");
    let undo = undo_len(&s);
    type_into(&mut h, "Thickness", "3");
    assert_eq!(undo_len(&s), undo, "the same thickness makes no step");
    type_into(&mut h, "Thickness", "4");
    assert_eq!(undo_len(&s), undo + 1);
    assert_eq!(offset_state(&s, o)["distance_mm"], 2.0);
    assert!(disabled(&h, "Side"));
    assert!(hover_shows(&mut h, "Side", offset_card::NO_SIDE_FOR_LINES));
    let label = "Cut the original too";
    assert!(hover_shows(&mut h, label, "right through the middle"));
}

/// Picks `choice` in the combo `label`.
fn pick(h: &mut AppHarness, label: &str, choice: &str) {
    h.get_by_label(label).click();
    h.run_plan();
    h.get_by_role_and_label(Role::Button, choice).click();
    h.run_plan();
    wait_for_workers(h);
}

#[test]
fn ends_can_be_changed_later() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = line_at(&s, 40.0);
    let o = offset(&s, &[a], 1.5);
    let mut h = window_on(&dir, &s, o);
    let undo = undo_len(&s);
    pick(&mut h, "Ends", "Flat");
    assert_eq!(undo_len(&s), undo + 1);
    assert_eq!(offset_state(&s, o)["ends"], "flat");
    assert!((width(&s, o) - 40.0).abs() < 0.05);
}

/// An outline without ends of its own (from an older file) shows them by
/// its corners. A change of the corners leaves the ends it shows alone.
#[test]
fn new_corners_leave_the_shown_ends_alone() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = line_at(&s, 40.0);
    let o = offset(&s, &[a], 1.5);
    let mut h = window_on(&dir, &s, o);
    pick(&mut h, "Corners", "Sharp");
    let st = offset_state(&s, o);
    assert_eq!(
        (&st["corners"], &st["ends"]),
        (&json!("sharp"), &json!("round"))
    );
}

/// Imports an open ring drawn with a stroke of 4 mm: a band by its outlines, a
/// line in "all lines".
fn ring(s: &SharedSession) -> u64 {
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="200mm" height="200mm" viewBox="0 0 200 200"><path d="M30 50 A20 20 0 1 1 50 70" fill="none" stroke="#000" stroke-width="4"/></svg>"##;
    let r = run(s, "object.import_svg", json!({ "svg": svg, "name": "o" }));
    r["id"].as_u64().unwrap()
}

#[test]
fn the_section_follows_its_original() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = ring(&s);
    let mode = |m: &str| {
        run(
            &s,
            "object.set_cut_options",
            json!({ "ids": [a], "mode": m }),
        )
    };
    mode("all_lines");
    let o = offset(&s, &[a], 1.5);
    let mut h = window_on(&dir, &s, o);
    assert!(h.query_by_label("Thickness").is_some() && disabled(&h, "Side"));
    mode("object_outlines");
    h.run_plan();
    wait_for_workers(&mut h);
    assert!(h.query_by_label("Thickness").is_none());
    assert!(!disabled(&h, "Distance") && !disabled(&h, "Side"));
    assert!(disabled(&h, "Ends"));
}

/// The outline inside a shape is gone once its original is a line: Side
/// stays usable then, or nothing in the section could bring it back.
#[test]
fn a_vanished_inside_outline_can_go_outside() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = ring(&s);
    let mode = |m: &str| {
        run(
            &s,
            "object.set_cut_options",
            json!({ "ids": [a], "mode": m }),
        )
    };
    mode("object_outlines");
    let p = json!({ "ids": [a], "distance_mm": 1, "side": "inside" });
    let o = run(&s, "object.offset", p)["created"][0].as_u64().unwrap();
    mode("all_lines");
    assert_eq!(offset_state(&s, o)["vanished"], true);
    let mut h = window_on(&dir, &s, o);
    assert!(h.query_by_label("Thickness").is_some() && !disabled(&h, "Side"));
    pick(&mut h, "Side", "Outside");
    assert_eq!(offset_state(&s, o)["vanished"], false);
    assert!(disabled(&h, "Side"));
}

/// Jordi's condition holds for a line beside a shape too: the switch of
/// the last sticker never cuts a line, and the sticker keeps its switch.
#[test]
fn a_line_beside_a_shape_is_not_cut_because_of_the_last_sticker() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let (a, b) = (line_at(&s, 90.0), import_square(&s));
    let mut h = window(&dir, &s);
    open_on(&mut h, &s, &[b]);
    values(&mut h).set("object.offset", "cut_original", true);
    click_ok(&mut h);
    open_on(&mut h, &s, &[a, b]);
    assert_eq!(sent(&mut h)["cut_original"], false);
    let label = "Cut the original too";
    assert!(hover_shows(&mut h, label, "right through the middle"));
    click_ok(&mut h);
    open_on(&mut h, &s, &[b]);
    assert_eq!(sent(&mut h)["cut_original"], true);
}

#[test]
fn fill_holes_speaks_of_loops_for_lines() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = line_at(&s, 40.0);
    let mut h = window(&dir, &s);
    open_on(&mut h, &s, &[a]);
    assert!(hover_shows(
        &mut h,
        "Fill holes",
        offset_card::FILL_LOOPS_CARD
    ));
    click_ok(&mut h);
    assert!(hover_shows(
        &mut h,
        "Fill holes",
        offset_card::FILL_LOOPS_CARD
    ));
}

#[test]
fn a_detached_border_gets_the_shape_card() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = import_square(&s);
    let o = offset(&s, &[a], 3.0);
    run(&s, "object.detach_offset", json!({ "ids": [o] }));
    let mut h = window(&dir, &s);
    open_on(&mut h, &s, &[o]);
    assert!(h.query_by_label("Thickness").is_none());
    assert!(!disabled(&h, "Side") && disabled(&h, "Ends"));
    assert_eq!(sent(&mut h)["fill_holes"], true);
}
