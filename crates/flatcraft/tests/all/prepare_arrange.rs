//! The Prepare workspace: distribute, the arrange panels, copies and linked
//! copies, driven through egui_kittest.

use crate::common;
use common::RunPlan;

use common::{
    AppHarness, app, app_mut, harness, import_square, painted, painted_texts, session, to_layout,
    undo_len, wait_for_workers,
};
use egui::accesskit::Role;
use egui::{Event, Modifiers, Shape};
use egui_kittest::kittest::Queryable as _;
use flatcraft_core::document::ObjectId;
use flatcraft_engine::session::Origin;
use flatcraft_mcp::SharedSession;
use serde_json::{Value, json};

use common::prepare::*;

// ---------------------------------------------------------------- distribute and copies

#[test]
fn distribute_buttons_need_three_objects_and_are_one_step() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = square_at(&s, 0.0);
    let b = square_at(&s, 60.0);
    let c = square_at(&s, 200.0);
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    h.get_by_role_and_label(Role::Tab, "Layout").click();
    h.run_plan();
    select(&s, &[a, b]);
    h.run_plan();
    open_arrange(&mut h);
    assert!(disabled(&h, "Distribute horizontally (Arrange)"));
    assert!(disabled(&h, "Distribute vertically (Arrange)"));
    select(&s, &[a, b, c]);
    h.run_plan();
    assert!(!disabled(&h, "Distribute vertically (Arrange)"));
    let before = undo_len(&s);
    h.get_by_label("Distribute horizontally (Arrange)").click();
    h.run_plan();
    wait_for_workers(&mut h);
    assert_eq!(undo_len(&s), before + 1);
    let x = |id| bounds(&s, id)["x0"].as_f64().unwrap();
    let x1 = |id| bounds(&s, id)["x1"].as_f64().unwrap();
    assert!(((x(b) - x1(a)) - (x(c) - x1(b))).abs() < 1e-9);
}

/// Opens the Arrange drop-down of the Layout tab.
fn doc_order(s: &SharedSession) -> Vec<u64> {
    s.lock()
        .unwrap()
        .doc()
        .document
        .objects
        .iter()
        .map(|o| o.id.0)
        .collect()
}

/// The Objects panel rows of the objects, top to bottom.
fn panel_rows(h: &AppHarness, names: &[&str]) -> Vec<String> {
    let mut rows: Vec<(f32, String)> = names
        .iter()
        .map(|n| {
            // The Objects row (a button); the inspector's heading repeats
            // the name.
            let y = h
                .query_all_by_role_and_label(Role::Button, n)
                .map(|node| node.rect().min.y)
                .fold(f32::INFINITY, f32::min);
            (y, n.to_string())
        })
        .collect();
    rows.sort_by(|a, b| a.0.total_cmp(&b.0));
    rows.into_iter().map(|(_, n)| n).collect()
}

#[test]
fn the_order_actions_are_in_the_arrange_list_dimmed_with_reasons() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = square_at(&s, 0.0);
    let b = square_at(&s, 60.0);
    for (id, name) in [(a, "first"), (b, "second")] {
        s.lock()
            .unwrap()
            .execute(
                "object.rename",
                json!({ "id": id, "name": name }),
                Origin::User,
            )
            .unwrap();
    }
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    h.get_by_role_and_label(Role::Tab, "Layout").click();
    h.run_plan();
    select(&s, &[a]);
    h.run_plan();
    open_arrange(&mut h);
    // The back object: it can only come forward.
    assert!(disabled(&h, "Send to back (Arrange)"));
    assert!(disabled(&h, "Send backward (Arrange)"));
    assert!(!disabled(&h, "Bring to front (Arrange)"));
    assert!(!disabled(&h, "Bring forward (Arrange)"));
    let ctx = h.ctx.clone();
    let snap = flatcraft::ui::prepare::snapshot(app_mut(&mut h), &ctx);
    assert_eq!(
        flatcraft::ui::tools::by_id("order.back")
            .unwrap()
            .blocked(&snap),
        Some(
            "Already at the back: nothing lies behind the selection (in its group, when it is in one)."
        )
    );
    assert_eq!(panel_rows(&h, &["first", "second"]), ["first", "second"]);
    let before = undo_len(&s);
    h.get_by_label("Bring to front (Arrange)").click();
    h.run_plan();
    wait_for_workers(&mut h);
    assert_eq!(undo_len(&s), before + 1);
    assert_eq!(doc_order(&s), [b, a]);
    // The Objects panel follows the document order: the front is last.
    assert_eq!(panel_rows(&h, &["first", "second"]), ["second", "first"]);
    if h.query_by_label("Bring to front (Arrange)").is_none() {
        open_arrange(&mut h);
    }
    assert!(disabled(&h, "Bring to front (Arrange)"));
    // Nothing selected: every order action says to select first.
    select(&s, &[]);
    h.run_plan();
    assert!(disabled(&h, "Send to back (Arrange)"));
}

#[test]
fn the_order_keys_move_the_selection() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = square_at(&s, 0.0);
    let b = square_at(&s, 60.0);
    let c = square_at(&s, 120.0);
    select(&s, &[a]);
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    let cmd = egui::Modifiers::COMMAND;
    let cmd_shift = egui::Modifiers::COMMAND | egui::Modifiers::SHIFT;
    h.key_press_modifiers(cmd, egui::Key::CloseBracket);
    h.run_plan();
    assert_eq!(doc_order(&s), [b, a, c]);
    h.key_press_modifiers(cmd_shift, egui::Key::CloseBracket);
    h.run_plan();
    assert_eq!(doc_order(&s), [b, c, a]);
    h.key_press_modifiers(cmd, egui::Key::OpenBracket);
    h.run_plan();
    assert_eq!(doc_order(&s), [b, a, c]);
    // Some keyboards report Shift+[ as "{".
    h.key_press_modifiers(cmd_shift, egui::Key::OpenCurlyBracket);
    h.run_plan();
    assert_eq!(doc_order(&s), [a, b, c]);
}

fn open_arrange(h: &mut AppHarness) {
    h.get_by_role_and_label(Role::Button, "Arrange").click();
    h.run_plan();
}

fn panel_kind(h: &AppHarness) -> Option<flatcraft::ui::arrange::PanelKind> {
    app(h).ui.prepare.panel.as_ref().map(|p| p.kind)
}

const COPIES: &str = "object.copies";
const COLUMNS: &str = "layout.grid.columns";
const ROWS: (&str, &str) = ("pattern.rectangular", "rows");

fn revision(s: &SharedSession) -> u64 {
    s.lock().unwrap().doc().revision()
}

fn object_count(s: &SharedSession) -> usize {
    s.lock().unwrap().doc().document.objects.len()
}

#[test]
fn copies_opens_the_rectangular_pattern_panel_and_ok_is_one_step() {
    use flatcraft::ui::arrange::PanelKind;
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = import_square(&s);
    let b = import_square(&s);
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    select(&s, &[a, b]);
    h.run_plan();
    assert!(disabled(&h, "Copies"), "one object at a time");
    select(&s, &[a]);
    h.run_plan();
    h.get_by_role_and_label(Role::Button, "Copies").click();
    h.run_plan();
    assert_eq!(panel_kind(&h), Some(PanelKind::RectangularPattern));
    assert!(
        !flatcraft::ui::modal_open(app(&h)),
        "a tool card is no dialog"
    );
    h.get_by_label("Linked copies");
    h.get_by_label("Columns").click();
    h.run_plan();
    h.key_press_modifiers(Modifiers::COMMAND, egui::Key::A);
    h.run_plan();
    h.event(Event::Text("4".into()));
    h.run_plan();
    h.key_press(egui::Key::Enter);
    h.run_plan();
    assert_eq!(values(&mut h).u64(COPIES, COLUMNS), Some(4));
    let before = undo_len(&s);
    click_ok(&mut h);
    assert_eq!(undo_len(&s), before + 1);
    // 4 columns, 2 rows: the original and 7 copies.
    assert_eq!(object_count(&s), 2 + 7);
    assert!(app(&h).ui.prepare.panel.is_none(), "OK closes the panel");
    // The original is cell 0, so copy 4 starts row 2.
    let copies = selection(&s);
    let (o, c4) = (bounds(&s, a), bounds(&s, copies[3]));
    let f = |v: &Value, k: &str| v[k].as_f64().unwrap();
    assert!((f(&c4, "x0") - f(&o, "x0")).abs() < 1e-9, "{o} {c4}");
    assert!(
        (f(&c4, "y0") - (f(&o, "y1") + 5.0)).abs() < 1e-9,
        "{o} {c4}"
    );
}

#[test]
fn panels_remember_the_last_values_that_ran() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = import_square(&s);
    select(&s, &[a]);
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    h.get_by_role_and_label(Role::Button, "Copies").click();
    h.run_plan();
    {
        let r = values(&mut h);
        r.set(COPIES, COLUMNS, 2);
        r.set(ROWS.0, ROWS.1, 5);
        r.set(COPIES, "gap_x_mm", 1.5);
        r.set(COPIES, "gap_y_mm", 2.5);
    }
    click_ok(&mut h);
    select(&s, &[a]);
    h.run_plan();
    h.get_by_role_and_label(Role::Button, "Copies").click();
    h.run_plan();
    let r = values(&mut h).clone();
    assert_eq!(
        (
            r.u64(COPIES, COLUMNS),
            r.u64(ROWS.0, ROWS.1),
            r.f64(COPIES, "gap_x_mm"),
            r.f64(COPIES, "gap_y_mm")
        ),
        (Some(2), Some(5), Some(1.5), Some(2.5))
    );
    // Cancel keeps the last values that ran, not the edits.
    values(&mut h).set(COPIES, COLUMNS, 7);
    h.get_by_role_and_label(Role::Button, &cancel_name())
        .click();
    h.run_plan();
    h.get_by_role_and_label(Role::Button, "Copies").click();
    h.run_plan();
    assert_eq!(values(&mut h).u64(COPIES, COLUMNS), Some(2));
}

#[test]
fn cancel_close_and_escape_change_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = import_square(&s);
    let b = square_at(&s, 60.0);
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    for (label, ids) in [
        ("Move / Copy...", vec![a, b]),
        ("Rotate...", vec![a, b]),
        ("Rectangular pattern...", vec![a]),
        ("Circular pattern...", vec![a, b]),
        ("Arrange once...", vec![a, b]),
    ] {
        select(&s, &ids);
        h.run_plan();
        let (before, rev, undo) = (document_bytes(&s), revision(&s), undo_len(&s));
        for how in [cancel_name().as_str(), "Close card", "escape"] {
            open_panel(&mut h, label);
            assert!(app(&h).ui.prepare.panel.is_some(), "{label}");
            // Edits that OK would use: Cancel drops them.
            {
                let v = values(&mut h);
                v.set("move_copy", "copy", true);
                v.set("object.duplicate", "count", 4);
                v.set("object.rotate", "degrees", 33.0);
                v.set("object.rotate", "about", "each");
                v.set(COPIES, COLUMNS, 5);
                v.set("object.circular_copies", "count", 7);
                v.set("arrange.auto", "spacing_mm", 12.0);
            }
            h.run_plan();
            if how == "escape" {
                h.key_press(egui::Key::Escape);
            } else {
                h.get_by_label(how).click();
            }
            h.run_plan();
            wait_for_workers(&mut h);
            assert!(app(&h).ui.prepare.panel.is_none(), "{label} {how}");
            assert_eq!(document_bytes(&s), before, "{label} {how}");
            assert_eq!(revision(&s), rev, "{label} {how}");
            assert_eq!(undo_len(&s), undo, "{label} {how}");
            assert!(!app(&h).ui.prepare.fields.each, "{label} {how}");
            let stored = flatcraft_engine::prefs::Preferences::load(&app(&h).config_dir);
            assert!(stored.tool_cards.is_empty(), "{label} {how}");
        }
    }
}

#[test]
fn escape_in_a_panel_field_closes_the_panel_at_once() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = import_square(&s);
    select(&s, &[a]);
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    open_panel(&mut h, "Move / Copy...");
    h.get_by_label("X offset").click();
    h.run_plan();
    assert!(h.ctx.egui_wants_keyboard_input(), "the field has the keys");
    let before = document_bytes(&s);
    h.key_press(egui::Key::Escape);
    h.run_plan();
    assert!(app(&h).ui.prepare.panel.is_none(), "one press closes it");
    assert_eq!(document_bytes(&s), before, "and keeps the selection");
    // Delete afterwards works on the canvas again: the field let go.
    assert!(!h.ctx.egui_wants_keyboard_input());
}

#[test]
fn search_reaches_arrange_commands_that_are_not_on_the_tab() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = import_square(&s);
    let b = square_at(&s, 60.0);
    let c = square_at(&s, 200.0);
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    let search = |h: &mut AppHarness, query: &str, hit: &str| {
        h.get_by_label("Search commands").click();
        h.run_plan();
        h.get_by_label("Search commands").type_text(query);
        h.run_plan();
        h.get_by_role_and_label(Role::Button, hit).click();
        h.run_plan();
        h.run_plan();
    };
    // Rotate opens its panel.
    select(&s, &[a]);
    h.run_plan();
    search(&mut h, "rotate", "Rotate... (search)");
    assert_eq!(
        panel_kind(&h),
        Some(flatcraft::ui::arrange::PanelKind::Rotate)
    );
    h.get_by_role_and_label(Role::Button, &cancel_name())
        .click();
    h.run_plan();
    // Mirror: unpinned, search runs it from the table all the same.
    let pins = |h: &mut AppHarness, keep: &[&str]| {
        let keep: Vec<String> = keep.iter().map(|k| k.to_string()).collect();
        s.lock()
            .unwrap()
            .update_prefs(|p| p.ribbon_pins = keep)
            .unwrap();
        h.run_plan();
    };
    pins(&mut h, &[]);
    assert!(
        h.query_by_role_and_label(Role::Button, "Mirror horizontally")
            .is_none()
    );
    let undo = undo_len(&s);
    search(&mut h, "mirror", "Mirror horizontally (search)");
    wait_for_workers(&mut h);
    assert_eq!(undo_len(&s), undo + 1, "mirrored");
    // Align: each option is its own hit.
    let undo = undo_len(&s);
    search(
        &mut h,
        "align right cutting",
        "Align right · cutting area (search)",
    );
    wait_for_workers(&mut h);
    assert_eq!(undo_len(&s), undo + 1, "aligned");
    // Distribute with one object cannot run: its list opens, with the
    // row dimmed.
    search(&mut h, "distrib", "Distribute horizontally (search)");
    assert_eq!(
        app(&h).ui.prepare.tab,
        flatcraft::ui::prepare::RibbonTab::Layout
    );
    assert!(disabled(&h, "Distribute horizontally (Arrange)"));
    h.key_press(egui::Key::Escape);
    h.run_plan();
    // With three objects it runs.
    s.lock()
        .unwrap()
        .execute(
            "object.move",
            json!({ "ids": [b], "dx_mm": 30.0 }),
            Origin::User,
        )
        .unwrap();
    select(&s, &[a, b, c]);
    h.run_plan();
    let undo = undo_len(&s);
    search(&mut h, "distrib", "Distribute horizontally (search)");
    wait_for_workers(&mut h);
    assert_eq!(undo_len(&s), undo + 1, "distributed");
}

#[test]
fn keys_typed_into_a_panel_field_leave_the_document_alone() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = import_square(&s);
    select(&s, &[a]);
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    open_panel(&mut h, "Move / Copy...");
    h.get_by_label("X offset").click();
    h.run_plan();
    assert!(h.ctx.egui_wants_keyboard_input(), "the field has the keys");
    let (rev, centre) = (revision(&s), object_centre(&s, a));
    for key in [
        egui::Key::Delete,
        egui::Key::Backspace,
        egui::Key::ArrowLeft,
        egui::Key::ArrowDown,
    ] {
        h.key_press(key);
        h.run_plan();
    }
    wait_for_workers(&mut h);
    assert_eq!(revision(&s), rev);
    assert_eq!(object_count(&s), 1);
    assert_eq!(object_centre(&s, a), centre);
    assert!(app(&h).ui.prepare.panel.is_some());
}

#[test]
fn move_copy_moves_or_copies_in_one_step() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = import_square(&s);
    select(&s, &[a]);
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    // Pinned by default.
    h.get_by_role_and_label(Role::Tab, "Layout").click();
    h.run_plan();
    h.get_by_role_and_label(Role::Button, "Move / Copy").click();
    h.run_plan();
    let c = object_centre(&s, a);
    {
        let m = values(&mut h);
        m.set("object.move", "dx_mm", 12.5);
        m.set("object.move", "dy_mm", -4.0);
    }
    let before = undo_len(&s);
    click_ok(&mut h);
    assert_eq!(undo_len(&s), before + 1);
    assert_eq!(object_centre(&s, a), c + kurbo::Vec2::new(12.5, -4.0));
    // Copy: the original stays, copy k is k offsets away.
    h.get_by_role_and_label(Role::Button, "Move / Copy").click();
    h.run_plan();
    h.get_by_label("Copy").click();
    h.run_plan();
    {
        let m = values(&mut h);
        m.set("object.duplicate", "offset_mm[0]", 0.0);
        m.set("object.duplicate", "offset_mm[1]", 30.0);
        m.set("object.duplicate", "count", 3);
    }
    let c = object_centre(&s, a);
    let before = undo_len(&s);
    click_ok(&mut h);
    assert_eq!(undo_len(&s), before + 1);
    assert_eq!(object_centre(&s, a), c);
    let copies = selection(&s);
    assert_eq!(copies.len(), 3);
    assert!((object_centre(&s, copies[2]) - (c + kurbo::Vec2::new(0.0, 90.0))).hypot() < 1e-9);
}

/// Picks "Each about its own centre" in the Rotate card's Turn about
/// combo.
fn pick_each(h: &mut AppHarness) {
    h.get_by_label("Turn about").click();
    h.run_plan();
    h.get_by_label("Each about its own centre").click();
    h.run_plan();
    assert_eq!(values(h).str("object.rotate", "about"), Some("each"));
}

#[test]
fn rotate_panel_turns_in_one_step() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = import_square(&s);
    let b = square_at(&s, 60.0);
    select(&s, &[a, b]);
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    let cb = object_centre(&s, b);
    open_panel(&mut h, "Rotate...");
    values(&mut h).set("object.rotate", "degrees", 180.0);
    let before = undo_len(&s);
    click_ok(&mut h);
    assert_eq!(undo_len(&s), before + 1);
    assert!((object_centre(&s, a) - cb).hypot() < 1e-5, "group turn");
    // Each about its own centre, then Cancel: the Each object switch and
    // its preference stay as they were.
    let rev = revision(&s);
    open_panel(&mut h, "Rotate...");
    pick_each(&mut h);
    h.get_by_role_and_label(Role::Button, &cancel_name())
        .click();
    h.run_plan();
    assert!(!app(&h).ui.prepare.fields.each);
    assert!(
        !s.lock().unwrap().prefs.rotate_each,
        "Cancel stores nothing"
    );
    assert_eq!(revision(&s), rev);
    // OK turns each about its own centre and stores the switch.
    open_panel(&mut h, "Rotate...");
    pick_each(&mut h);
    let (na, nb) = (object_centre(&s, a), object_centre(&s, b));
    click_ok(&mut h);
    assert_eq!((object_centre(&s, a), object_centre(&s, b)), (na, nb));
    assert!(app(&h).ui.prepare.fields.each);
    assert!(s.lock().unwrap().prefs.rotate_each, "stored");
}

#[test]
fn circular_panel_previews_exactly_what_ok_makes() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = import_square(&s);
    select(&s, &[a]);
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    let rev = revision(&s);
    open_panel(&mut h, "Circular pattern...");
    {
        let c = values(&mut h);
        c.set("object.circular_copies", "count", 2);
        c.set("pattern.circular", "own_centre", true);
        c.set("object.circular_copies", "center_mm[0]", 120.0);
        c.set("object.circular_copies", "center_mm[1]", 120.0);
    }
    h.run_plan();
    let one = ghost_points(&h);
    values(&mut h).set("object.circular_copies", "count", 4);
    h.run_plan();
    let three = ghost_points(&h);
    assert!(!one.is_empty(), "the ghost is drawn");
    assert_eq!(three.len(), 3 * one.len(), "one ghost per copy");
    assert_eq!(revision(&s), rev, "the preview changes nothing");
    let ghosts = current_ghosts(&mut h);
    assert_eq!(ghosts.len(), 3);
    // Each ghost is drawn where its copy will be: its dashes surround the
    // copy's centre on screen.
    let view = app(&h).ui.prepare.view;
    for (_, g) in &ghosts {
        let c = view.mm_to_screen(*g * kurbo::Point::ZERO);
        let near: Vec<&egui::Pos2> = three.iter().filter(|p| p.distance(c) < 60.0).collect();
        let r = egui::Rect::from_points(&near.iter().map(|p| **p).collect::<Vec<_>>());
        assert!(r.expand(1.0).contains(c), "no ghost around {c:?}");
    }
    let before = undo_len(&s);
    click_ok(&mut h);
    assert_eq!(undo_len(&s), before + 1);
    let copies = selection(&s);
    assert_eq!(copies.len(), 3);
    for ((_, g), id) in ghosts.iter().zip(&copies) {
        let at = *g * kurbo::Point::ZERO;
        assert!((at - object_centre(&s, *id)).hypot() < 1e-9, "{at:?}");
        let turned = *g * kurbo::Point::new(1.0, 0.0) - at;
        let deg = turned.y.atan2(turned.x).to_degrees().rem_euclid(360.0);
        let rot = s
            .lock()
            .unwrap()
            .doc()
            .document
            .get(ObjectId(*id))
            .unwrap()
            .transform
            .rotation_deg;
        assert!((deg - rot).abs() < 1e-6, "{deg} vs {rot}");
    }
}

/// The end points of the ghost preview's dashes painted last frame.
fn ghost_points(h: &AppHarness) -> Vec<egui::Pos2> {
    let mat = state(&app(h).session)["mat"]["color"]
        .as_str()
        .unwrap()
        .to_owned();
    let byte = |k: usize| u8::from_str_radix(&mat[1 + 2 * k..3 + 2 * k], 16).unwrap();
    let colour = flatcraft::ui::canvas::ghost_colour([byte(0), byte(1), byte(2)]);
    painted(h)
        .into_iter()
        .filter_map(|s| match s {
            Shape::LineSegment { points, stroke } if stroke.color == colour => Some(points),
            _ => None,
        })
        .flatten()
        .collect()
}

/// The ghosts of the open panel, as the canvas draws them.
fn current_ghosts(h: &mut AppHarness) -> Vec<(u64, kurbo::Affine)> {
    let ctx = h.ctx.clone();
    let app = app_mut(h);
    let snap = flatcraft::ui::prepare::snapshot(app, &ctx);
    let p = app.ui.prepare.panel.as_ref().unwrap();
    flatcraft::ui::arrange::ghosts(&snap, p)
}

#[test]
fn rectangular_panel_previews_exactly_what_ok_makes() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = import_square(&s);
    select(&s, &[a]);
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    h.get_by_role_and_label(Role::Button, "Copies").click();
    h.run_plan();
    {
        let r = values(&mut h);
        r.set(COPIES, COLUMNS, 3);
        r.set(ROWS.0, ROWS.1, 2);
        r.set(COPIES, "gap_x_mm", 2.5);
        r.set(COPIES, "gap_y_mm", 7.0);
    }
    h.run_plan();
    assert!(!ghost_points(&h).is_empty());
    let ghosts = current_ghosts(&mut h);
    assert_eq!(ghosts.len(), 5);
    click_ok(&mut h);
    let copies = selection(&s);
    assert_eq!(copies.len(), 5);
    for ((_, g), id) in ghosts.iter().zip(&copies) {
        let at = *g * kurbo::Point::ZERO;
        assert!((at - object_centre(&s, *id)).hypot() < 1e-9, "{at:?}");
    }
}

#[test]
fn pins_round_trip_through_the_preferences() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = import_square(&s);
    select(&s, &[a]);
    // Wide enough that the two new pins show on the ribbon unfolded.
    let mut h = common::harness_sized(&dir, s.clone(), [1600.0, 900.0], 4, |app| app);
    to_layout(&mut h);
    h.get_by_role_and_label(Role::Tab, "Layout").click();
    h.run_plan();
    // The default pins: two big buttons, four directions.
    for label in [
        "Move / Copy",
        "Rectangular pattern",
        "Rotate -90",
        "Rotate +90",
        "Mirror horizontally",
        "Mirror vertically",
    ] {
        h.get_by_role_and_label(Role::Button, label);
    }
    assert!(h.query_by_label("Circular pattern").is_none());
    let open = |h: &mut AppHarness, group: &str| {
        h.get_by_role_and_label(Role::Button, group).click();
        h.run_plan();
    };
    open(&mut h, "Edit");
    h.get_by_label(flatcraft::ui::groups::FOOTER);
    let hover = |h: &mut AppHarness, row: &str| {
        let at = h.get_by_label(row).rect().center();
        h.hover_at(egui::pos2(at.x, at.y));
        h.run_plan();
        h.run_plan();
    };
    hover(&mut h, "Circular pattern... (Edit)");
    h.get_by_label("Pin Circular pattern").click();
    h.run_plan();
    let stored =
        |h: &AppHarness| flatcraft_engine::prefs::Preferences::load(&app(h).config_dir).ribbon_pins;
    assert!(
        stored(&h).contains(&"pattern.circular".to_string()),
        "{:?}",
        stored(&h)
    );
    // The list is still open and the ribbon shows the new pin at once.
    h.get_by_label(flatcraft::ui::groups::FOOTER);
    h.get_by_role_and_label(Role::Button, "Circular pattern");
    // Unpin one Mirror direction from its row in Transform, pin an Align
    // direction in Arrange; each list stays open meanwhile.
    for (group, row, toggle) in [
        (
            "Transform",
            "Mirror vertically (Transform)",
            "Unpin Mirror vertically",
        ),
        (
            "Arrange",
            "Align top (Arrange)",
            "Pin Align top · selection",
        ),
    ] {
        h.key_press(egui::Key::Escape);
        h.run_plan();
        open(&mut h, group);
        hover(&mut h, row);
        h.get_by_label(toggle).click();
        h.run_plan();
        h.get_by_label(flatcraft::ui::groups::FOOTER);
    }
    let mut want = flatcraft_engine::prefs::default_ribbon_pins();
    want.retain(|p| p != "mirror.vertical");
    want.extend(["pattern.circular".into(), "align.top.selection".into()]);
    assert_eq!(stored(&h), want);
    h.key_press(egui::Key::Escape);
    h.run_plan();
    assert!(
        h.query_by_role_and_label(Role::Button, "Mirror vertically")
            .is_none()
    );
    h.get_by_role_and_label(Role::Button, "Align top · selection");
}

#[test]
fn search_finds_copies_and_distribute() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = import_square(&s);
    select(&s, &[a]);
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    for (query, hit) in [
        ("distrib", "Distribute horizontally (search)"),
        ("copies", "Copies... (search)"),
    ] {
        h.get_by_label("Search commands").click();
        h.run_plan();
        h.get_by_label("Search commands").type_text(query);
        h.run_plan();
        h.get_by_role_and_label(Role::Button, hit).click();
        h.run_plan();
    }
    assert_eq!(
        panel_kind(&h),
        Some(flatcraft::ui::arrange::PanelKind::RectangularPattern),
        "copies opens the panel"
    );
    assert_eq!(
        app(&h).ui.prepare.tab,
        flatcraft::ui::prepare::RibbonTab::Layout
    );
}

fn link_group(s: &SharedSession, id: u64) -> Option<u64> {
    s.lock()
        .unwrap()
        .doc()
        .document
        .get(ObjectId(id))
        .unwrap()
        .link_group
        .map(|g| g.0)
}

#[test]
fn rectangular_pattern_makes_linked_copies() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = import_square(&s);
    select(&s, &[a]);
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    h.get_by_role_and_label(Role::Button, "Copies").click();
    h.run_plan();
    {
        let r = values(&mut h);
        r.set(COPIES, COLUMNS, 2);
        r.set(ROWS.0, ROWS.1, 2);
    }
    h.get_by_label("Linked copies").click();
    h.run_plan();
    assert_eq!(values(&mut h).bool(COPIES, "linked"), Some(true));
    let before = undo_len(&s);
    click_ok(&mut h);
    assert_eq!(undo_len(&s), before + 1);
    let ids: Vec<u64> = s
        .lock()
        .unwrap()
        .doc()
        .document
        .objects
        .iter()
        .map(|o| o.id.0)
        .collect();
    assert_eq!(ids.len(), 4);
    let g = link_group(&s, a);
    assert!(g.is_some());
    assert!(ids.iter().all(|i| link_group(&s, *i) == g));
    // The switch is remembered with the other values.
    select(&s, &[a]);
    h.run_plan();
    h.get_by_role_and_label(Role::Button, "Copies").click();
    h.run_plan();
    assert_eq!(values(&mut h).bool(COPIES, "linked"), Some(true));
}

#[test]
fn objects_panel_marks_linked_copies_and_unlinks_one() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = import_square(&s);
    let lone = import_square(&s);
    let all = linked_copies(&s, a, 2);
    select(&s, &[all[1]]);
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    // Three marks for four rows: the lone square has none.
    assert_eq!(h.get_all_by_label("Linked copy").count(), 3);
    assert_eq!(link_group(&s, lone), None);
    // The inspector's heading says it; Arrange unlinks it.
    assert!(painted_texts(&h).contains(&"1 of 3 linked copies".to_string()));
    h.get_by_role_and_label(Role::Button, "Arrange objects")
        .click();
    h.run_plan();
    let before = undo_len(&s);
    h.get_by_role_and_label(Role::Button, "Unlink").click();
    h.run_plan();
    wait_for_workers(&mut h);
    assert_eq!(undo_len(&s), before + 1);
    assert_eq!(link_group(&s, all[1]), None);
    assert!(link_group(&s, all[0]).is_some());
    assert_eq!(link_group(&s, all[0]), link_group(&s, all[2]));
    assert_eq!(h.get_all_by_label("Linked copy").count(), 2);
}

#[test]
fn settings_say_how_many_linked_copies_an_edit_changes() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = import_square(&s);
    let lone = import_square(&s);
    let all = linked_copies(&s, a, 2);
    select(&s, &[all[2]]);
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    // The heading's second line and the Cut card say it; no line is kept
    // free for it.
    assert!(painted_texts(&h).contains(&"1 of 3 linked copies".to_string()));
    let ctx = h.ctx.clone();
    let snap = flatcraft::ui::prepare::snapshot(app_mut(&mut h), &ctx);
    let note = flatcraft::ui::inspector::object::linked_note(&snap, "A new size").unwrap();
    assert!(note.contains("applies to all 3 linked copies"), "{note}");
    // Two copies selected: the line counts every copy they reach.
    select(&s, &[all[0], all[1]]);
    h.run_plan();
    assert!(
        painted_texts(&h).contains(&"applies to 3 linked copies".to_string()),
        "{:?}",
        painted_texts(&h)
    );
    select(&s, &[lone]);
    h.run_plan();
    assert!(
        !painted_texts(&h)
            .iter()
            .any(|t| t.contains("linked copies"))
    );
    let snap = flatcraft::ui::prepare::snapshot(app_mut(&mut h), &ctx);
    assert!(flatcraft::ui::inspector::object::linked_note(&snap, "A new size").is_none());
}

#[test]
fn canvas_marks_a_selection_with_linked_copies() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = import_square(&s);
    let lone = import_square(&s);
    linked_copies(&s, a, 1);
    select(&s, &[a]);
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    h.get_by_label("Linked copies selected");
    select(&s, &[lone]);
    h.run_plan();
    assert!(h.query_by_label("Linked copies selected").is_none());
}

#[test]
fn arrange_tab_says_scaling_reaches_linked_copies() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = import_square(&s);
    let lone = import_square(&s);
    linked_copies(&s, a, 2);
    select(&s, &[a]);
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    h.get_by_role_and_label(Role::Tab, "Layout").click();
    h.run_plan();
    h.get_by_label("Scales all 3 linked copies");
    select(&s, &[lone]);
    h.run_plan();
    assert!(h.query_by_label("Scales all 3 linked copies").is_none());
}

#[test]
fn changed_file_of_linked_copies_counts_once() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let file = dir.path().join("square.svg");
    write_square(&file, 30.0);
    let id = import_file(&s, &file);
    let all = linked_copies(&s, id, 2);
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    write_square(&file, 45.5);
    focus_window(&mut h);
    h.get_by_label("1 source file changed");
    h.get_by_role_and_label(Role::Button, "Reload changed files")
        .click();
    h.run_plan();
    for m in all {
        assert!((width(&s, m) - 45.5).abs() < 1e-6, "{}", width(&s, m));
    }
}

#[test]
fn cut_mode_on_a_linked_copy_changes_every_member_in_one_step() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = import_square(&s);
    let lone = import_square(&s);
    let all = linked_copies(&s, a, 2);
    select(&s, &[all[1]]);
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    let before = undo_len(&s);
    h.get_by_role_and_label(Role::ComboBox, "Line mode").click();
    h.run_plan();
    h.get_by_label("All lines").click();
    h.run_plan();
    wait_for_workers(&mut h);
    assert_eq!(undo_len(&s), before + 1);
    let mode = |id: u64| {
        s.lock()
            .unwrap()
            .doc()
            .document
            .get(ObjectId(id))
            .unwrap()
            .cut
            .mode
    };
    for m in all {
        assert_eq!(mode(m), flatcraft_core::document::CutMode::AllLines, "{m}");
    }
    assert_eq!(
        mode(lone),
        flatcraft_core::document::CutMode::ObjectOutlines
    );
}

#[test]
fn the_cut_mode_combo_lists_the_cross_object_modes_with_hints() {
    use flatcraft_core::document::CutMode;
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = import_square(&s);
    select(&s, &[a]);
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    let before = undo_len(&s);
    h.get_by_role_and_label(Role::ComboBox, "Line mode").click();
    h.run_plan();
    for name in [
        "Object outlines",
        "All lines",
        "Merged outline",
        "Visible outline",
    ] {
        assert!(h.query_by_label(name).is_some(), "{name}");
    }
    h.get_by_label("Visible outline").click();
    h.run_plan();
    wait_for_workers(&mut h);
    assert_eq!(undo_len(&s), before + 1);
    let mode = s
        .lock()
        .unwrap()
        .doc()
        .document
        .get(ObjectId(a))
        .unwrap()
        .cut
        .mode;
    assert_eq!(mode, CutMode::VisibleOutline);
    // Every mode says what it does and when to use it, without an em-dash.
    for m in flatcraft::ui::settings::CUT_MODES {
        let hint = flatcraft::ui::settings::mode_hint(m);
        assert!(
            hint.contains("Use it") || hint.contains("right pick"),
            "{hint}"
        );
        assert!(!hint.contains('\u{2014}'), "{hint}");
    }
    let card = flatcraft::ui::tools::Setting::CutMode.card();
    for word in ["Merged outline", "Visible outline", "Keep", "furthest back"] {
        assert!(card.contains(word), "{word}: {card}");
    }
    assert!(!card.contains('\u{2014}'));
}
