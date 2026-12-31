//! The Prepare workspace (canvas, linked sources, the settings and the
//! shape worker), driven through egui_kittest. Arrange and copies are in
//! prepare_arrange.rs, the multi-selection in prepare_selection.rs.

use crate::common;
use common::RunPlan;

use common::{
    AppHarness, FakePicker, app, app_mut, harness, harness_with, import_square, painted,
    select_none, session, show_job, to_layout, undo_len, wait_for_source_check, wait_for_workers,
    worker_delay,
};
use egui::accesskit::Role;
use egui::{Color32, Event, Modifiers, Shape, Vec2};
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use flatcraft::ui::Workspace;
use flatcraft::ui::canvas::CanvasView;
use flatcraft_core::document::ObjectId;
use flatcraft_device::MatField;
use flatcraft_engine::session::Origin;
use flatcraft_mcp::SharedSession;
use serde_json::{Value, json};

use common::prepare::*;
use common::reach::{
    MAT_AT, hatched, hatched_mm, mat_at, on_a_roll, plotter_at, rect_at, window as reach_window,
};
#[test]
fn canvas_view_roundtrip() {
    let view = CanvasView {
        offset: Vec2::new(123.5, -40.25),
        px_per_mm: 3.7,
    };
    for p in [
        kurbo::Point::new(0.0, 0.0),
        kurbo::Point::new(152.4, 330.2),
        kurbo::Point::new(-12.5, 7.125),
    ] {
        let back = view.screen_to_mm(view.mm_to_screen(p));
        assert!((back - p).hypot() < 1e-4, "{p:?} -> {back:?}");
    }
}

#[test]
fn scale_field_sets_width() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let id = import_square(&s);
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    h.get_by_role_and_label(Role::Tab, "Layout").click();
    h.run_plan();
    type_into(&mut h, "Width (mm)", "100");
    let b = bounds(&s, id);
    let w = b["x1"].as_f64().unwrap() - b["x0"].as_f64().unwrap();
    assert!((w - 100.0).abs() < 1e-6, "width {w}");
}

#[test]
fn eye_toggle_hides_object() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let id = import_square(&s);
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    h.get_by_role_and_label(Role::Button, "Hide square").click();
    h.run_plan();
    assert!(
        !s.lock()
            .unwrap()
            .doc()
            .document
            .get(ObjectId(id))
            .unwrap()
            .visible
    );
    h.get_by_role_and_label(Role::Button, "Show square");
}

#[test]
fn scissors_toggle_skips_and_restores_cutting() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let id = import_square(&s);
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    let cut = || {
        s.lock()
            .unwrap()
            .doc()
            .document
            .get(ObjectId(id))
            .unwrap()
            .cut_enabled
    };
    h.get_by_role_and_label(Role::Button, "Skip square").click();
    h.run_plan();
    assert!(!cut());
    // Still shown.
    assert!(
        s.lock()
            .unwrap()
            .doc()
            .document
            .get(ObjectId(id))
            .unwrap()
            .visible
    );
    h.get_by_role_and_label(Role::Button, "Include again square")
        .click();
    h.run_plan();
    assert!(cut());
}

#[test]
fn settings_override_marks_modified() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    select_none(&s);
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    assert!(h.query_by_label("Speed (modified)").is_none());
    type_into(&mut h, "Speed", "3");
    assert_eq!(
        s.lock().unwrap().doc().document.job.primary().speed,
        Some(3)
    );
    h.get_by_label("Speed (modified)");
    s.lock()
        .unwrap()
        .execute("job.set_overrides", json!({ "force": 9 }), Origin::User)
        .unwrap();
    h.run_plan();
    let undo = undo_len(&s);
    // The reset button puts the material value back, for speed only.
    h.get_by_role_and_label(Role::Button, "Reset speed").click();
    h.run_plan();
    let job = s.lock().unwrap().doc().document.job.clone();
    assert_eq!((job.primary().speed, job.primary().force), (None, Some(9)));
    assert_eq!(undo_len(&s), undo + 1);
    assert!(h.query_by_label("Speed (modified)").is_none());
}

#[test]
fn search_runs_arrange_once() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    let before = undo_len(&s);
    h.get_by_label("Search commands").click();
    h.run_plan();
    h.get_by_label("Search commands").type_text("Arrange once");
    h.run_plan();
    h.key_press(egui::Key::Enter);
    h.run_plan();
    assert_eq!(undo_len(&s), before + 1);
}

#[test]
fn drag_move_is_one_undo_step() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let id = import_square(&s);
    let start = s
        .lock()
        .unwrap()
        .doc()
        .document
        .get(ObjectId(id))
        .unwrap()
        .transform
        .center_mm;
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    let view = known_view(&mut h, start);
    let before = undo_len(&s);
    let from = view.mm_to_screen(start);
    drag(&mut h, from, from + Vec2::new(40.0, 20.0));
    assert_eq!(undo_len(&s), before + 1);
    let end = s
        .lock()
        .unwrap()
        .doc()
        .document
        .get(ObjectId(id))
        .unwrap()
        .transform
        .center_mm;
    let moved = end - start;
    assert!(
        (moved.x - 20.0).abs() < 1e-3 && (moved.y - 10.0).abs() < 1e-3,
        "{moved:?}"
    );
}

#[test]
fn corner_drag_scales_about_the_opposite_corner() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let id = import_square(&s);
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    let b = bounds(&s, id);
    let (x0, y0, x1, y1) = (
        b["x0"].as_f64().unwrap(),
        b["y0"].as_f64().unwrap(),
        b["x1"].as_f64().unwrap(),
        b["y1"].as_f64().unwrap(),
    );
    let view = known_view(&mut h, kurbo::Point::new((x0 + x1) / 2.0, (y0 + y1) / 2.0));
    let before = undo_len(&s);
    // Bottom-right handle out by 25 mm along the diagonal: 50 -> 75 mm.
    let from = view.mm_to_screen(kurbo::Point::new(x1, y1));
    drag(&mut h, from, from + Vec2::new(50.0, 50.0));
    assert_eq!(undo_len(&s), before + 1);
    let b = bounds(&s, id);
    let near = |v: &Value, want: f64| (v.as_f64().unwrap() - want).abs() < 1e-3;
    assert!(near(&b["x0"], x0) && near(&b["y0"], y0), "{b}");
    assert!(
        near(&b["x1"], x0 + 75.0) && near(&b["y1"], y0 + 75.0),
        "{b}"
    );
}

#[test]
fn mat_colour_fills_canvas() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    let st = state(&s);
    let mat = &st["mat"];
    let ox = mat["grid"]["origin_x_mm"].as_f64().unwrap();
    let oy = mat["grid"]["origin_y_mm"].as_f64().unwrap();
    let centre = kurbo::Point::new(
        mat["width_mm"].as_f64().unwrap() / 2.0 - ox,
        mat["height_mm"].as_f64().unwrap() / 2.0 - oy,
    );
    let at = app(&h).ui.prepare.view.mm_to_screen(centre);
    let [r, g, b] = flatcraft_device::DEFAULT_MAT_COLOR_DARK;
    let colour = Color32::from_rgb(r, g, b);
    assert_eq!(mat["color"], "#FFFFFF");
    let hit = painted(&h).iter().any(|shape| match shape {
        Shape::Rect(r) => r.fill == colour && r.rect.contains(at),
        _ => false,
    });
    assert!(hit, "no mat-coloured rect at {at:?}");
}

#[test]
fn mat_margin_is_a_darker_shade_and_the_area_is_the_mat_colour() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    // The harness runs the dark theme (kittest's system theme), so the
    // preset mat, which has no colour of its own, takes the dark default.
    let default_mat = flatcraft_device::DEFAULT_MAT_COLOR_DARK;
    let [mr, mg, mb] = flatcraft_core::colour::margin_colour(default_mat);
    let margin = Color32::from_rgb(mr, mg, mb);
    let shapes = painted(&h);
    let fills: Vec<_> = shapes
        .iter()
        .filter_map(|shape| match shape {
            Shape::Rect(r) => Some((r.fill, r.rect)),
            _ => None,
        })
        .collect();
    let mat = fills.iter().find(|(c, _)| *c == margin).expect("margin").1;
    let area = fills
        .iter()
        .find(|(c, _)| *c == Color32::from_rgb(default_mat[0], default_mat[1], default_mat[2]))
        .expect("area")
        .1;
    assert!(mat.contains_rect(area) && mat.area() > area.area());
    // The cutting area carries no tint and no dimming overlay of its own.
    assert!(
        !fills
            .iter()
            .any(|(c, r)| *c == Color32::from_black_alpha(110) && r.intersects(area.shrink(2.0)))
    );
}

/// Moves object `id` so its top-left corner sits at `x`, `y` mm.
fn move_to(s: &SharedSession, id: u64, x: f64, y: f64) {
    s.lock()
        .unwrap()
        .execute(
            "object.move",
            json!({ "ids": [id], "x_mm": x, "y_mm": y }),
            Origin::User,
        )
        .unwrap();
}

/// An uncalibrated mat is no permanent pill: its note lives in the Mat
/// card, and it warns only while an object reaches into the 5 mm band.
#[test]
fn uncalibrated_mat_warns_only_in_the_band() {
    use flatcraft::ui::prepare::{INSET_BAND_WARNING, UNCALIBRATED_NOTE, mat_card, snapshot};
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let id = import_square(&s);
    move_to(&s, id, 20.0, 20.0);
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    assert!(h.query_by_label("This mat is not calibrated yet").is_none());
    assert!(h.query_by_label(INSET_BAND_WARNING).is_none());
    let ctx = h.ctx.clone();
    let snap = snapshot(app_mut(&mut h), &ctx);
    assert!(snap.uncalibrated_mat());
    assert!(mat_card(&snap).contains(UNCALIBRATED_NOTE));
    // Into the band: a warning.
    move_to(&s, id, 1.0, 1.0);
    h.run_plan();
    h.get_by_label(INSET_BAND_WARNING);
    // Without a mat there is no band and no note.
    s.lock()
        .unwrap()
        .execute("job.set_media", json!({ "id": "no-mat" }), Origin::User)
        .unwrap();
    h.run_plan();
    assert!(h.query_by_label(INSET_BAND_WARNING).is_none());
    let snap = snapshot(app_mut(&mut h), &ctx);
    assert!(!mat_card(&snap).contains(UNCALIBRATED_NOTE));
}

#[test]
fn changed_source_shows_reload_pill_and_reload_runs() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let file = dir.path().join("square.svg");
    write_square(&file, 30.0);
    let id = import_file(&s, &file);
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    assert!(h.query_by_label("1 source file changed").is_none());
    write_square(&file, 45.5);
    focus_window(&mut h);
    h.get_by_label("1 source file changed");
    h.get_by_label("Source file changed");
    let before = undo_len(&s);
    h.get_by_role_and_label(Role::Button, "Reload changed files")
        .click();
    h.run_plan();
    assert!((width(&s, id) - 45.5).abs() < 1e-6, "{}", width(&s, id));
    assert_eq!(undo_len(&s), before + 1);
    assert!(h.query_by_label("1 source file changed").is_none());
}

#[test]
fn missing_source_shows_reconnect_and_relink_works() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let old = dir.path().join("old");
    std::fs::create_dir(&old).unwrap();
    write_square(&old.join("a.svg"), 20.0);
    write_square(&old.join("b.svg"), 25.0);
    write_square(&old.join("c.svg"), 30.0);
    let a = import_file(&s, &old.join("a.svg"));
    let b = import_file(&s, &old.join("b.svg"));
    let c = import_file(&s, &old.join("c.svg"));
    s.lock()
        .unwrap()
        .execute("object.select", json!({ "ids": [a] }), Origin::User)
        .unwrap();
    let new = dir.path().join("new");
    std::fs::rename(&old, &new).unwrap();

    let picker = FakePicker::answering([new.join("a.svg")]);
    let p = picker.clone();
    let mut h = harness_with(&dir, s.clone(), move |app| app.with_file_picker(p));
    to_layout(&mut h);
    focus_window(&mut h);
    h.get_by_label("3 source files not found");
    assert_eq!(h.query_all_by_label("Source file not found").count(), 3);
    // The inspector's Source card shows its last known path.
    let ctx = h.ctx.clone();
    let snap = flatcraft::ui::prepare::snapshot(app_mut(&mut h), &ctx);
    let (_, card) = flatcraft::ui::inspector::object::source_file(&snap);
    assert!(
        card.contains(&old.join("a.svg").display().to_string()),
        "{card}"
    );
    h.get_by_role_and_label(Role::Button, "Reconnect...")
        .click();
    h.run_plan();
    assert_eq!(picker.requests.lock().unwrap().len(), 1);
    let link = |id: u64| {
        s.lock()
            .unwrap()
            .doc()
            .document
            .get(ObjectId(id))
            .unwrap()
            .link
            .as_ref()
            .unwrap()
            .path
            .clone()
    };
    assert_eq!(link(a), new.join("a.svg"));
    // b's and c's files are in the same new folder: one click, one undo
    // step reconnects them too.
    h.get_by_label("2 more files found in that folder");
    let undo = undo_len(&s);
    h.get_by_role_and_label(Role::Button, "Reconnect them too")
        .click();
    h.run_plan();
    assert_eq!(link(b), new.join("b.svg"));
    assert_eq!(link(c), new.join("c.svg"));
    assert_eq!(undo_len(&s), undo + 1);
    assert!(h.query_by_label_contains("not found").is_none());
}

#[test]
fn unlink_forgets_the_missing_file() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let file = dir.path().join("gone.svg");
    write_square(&file, 20.0);
    let id = import_file(&s, &file);
    std::fs::remove_file(&file).unwrap();
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    focus_window(&mut h);
    h.get_by_label("1 source file not found");
    // In the inspector's Source section, which is folded at first.
    select(&s, &[id]);
    h.run_plan();
    h.get_by_role_and_label(Role::Button, "Source").click();
    h.run_plan();
    h.get_by_role_and_label(Role::Button, "Unlink file").click();
    h.run_plan();
    let st = s.lock().unwrap();
    assert!(st.doc().document.get(ObjectId(id)).unwrap().link.is_none());
    drop(st);
    assert!(h.query_by_label("1 source file not found").is_none());
}

#[test]
fn auto_reload_reloads_only_changed() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    s.lock().unwrap().prefs.auto_reload = true;
    let changed = dir.path().join("changed.svg");
    let gone = dir.path().join("gone.svg");
    write_square(&changed, 20.0);
    write_square(&gone, 20.0);
    let c = import_file(&s, &changed);
    let g = import_file(&s, &gone);
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    write_square(&changed, 33.0);
    std::fs::remove_file(&gone).unwrap();
    focus_window(&mut h);
    assert!((width(&s, c) - 33.0).abs() < 1e-6);
    assert_eq!(app(&h).ui.prepare.sources.auto_reloaded, [c]);
    assert!(h.query_by_label("1 source file changed").is_none());
    h.get_by_label("1 source file not found");
    assert_eq!(app(&h).ui.prepare.sources.missing, [g]);
}

#[test]
fn source_checks_are_debounced() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let file = dir.path().join("square.svg");
    write_square(&file, 30.0);
    import_file(&s, &file);
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    focus_window(&mut h);
    assert!(h.query_by_label("1 source file changed").is_none());
    // A second focus within 2 s does not check again.
    write_square(&file, 45.5);
    focus_window(&mut h);
    assert!(h.query_by_label("1 source file changed").is_none());
    assert!(app(&h).ui.prepare.sources.check_pending);
}

/// The Objects panel follows the list convention of Finder, Explorer and
/// Illustrator's layers: a click selects one row, Cmd+click (Ctrl+click)
/// flips one row, Shift+click selects the range from the last click.
#[test]
fn objects_panel_click_selects_cmd_click_toggles_and_shift_click_takes_a_range() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let ids: Vec<u64> = (0..4).map(|_| import_square(&s)).collect();
    let (a, b, c, d) = (ids[0], ids[1], ids[2], ids[3]);
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    let sel = |s: &SharedSession| -> Vec<u64> {
        s.lock()
            .unwrap()
            .doc()
            .selection
            .iter()
            .map(|i| i.0)
            .collect()
    };
    assert_eq!(
        h.get_all_by_role_and_label(Role::Button, "square").count(),
        4
    );
    let row = |h: &mut AppHarness, i: usize, m: Modifiers| {
        h.get_all_by_role_and_label(Role::Button, "square")
            .nth(i)
            .unwrap()
            .click_modifiers(m);
        h.run_plan();
    };
    row(&mut h, 0, Modifiers::NONE);
    assert_eq!(sel(&s), [a]);
    row(&mut h, 2, Modifiers::SHIFT);
    assert_eq!(sel(&s), [a, b, c]);
    // The range runs from the same row: a shorter one replaces it.
    row(&mut h, 1, Modifiers::SHIFT);
    assert_eq!(sel(&s), [a, b]);
    row(&mut h, 3, Modifiers::COMMAND);
    assert_eq!(sel(&s), [a, b, d]);
    row(&mut h, 0, Modifiers::COMMAND);
    assert_eq!(sel(&s), [b, d]);
    // The Cmd+click on a moved the start of the range there.
    row(&mut h, 2, Modifiers::SHIFT);
    assert_eq!(sel(&s), [a, b, c]);
    row(&mut h, 3, Modifiers::NONE);
    assert_eq!(sel(&s), [d]);
}

/// A group row in a Shift range brings all its objects; Cmd+click on it
/// flips the whole group.
#[test]
fn objects_panel_ranges_and_toggles_take_whole_groups() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let ids: Vec<u64> = (0..4).map(|_| import_square(&s)).collect();
    let (a, b, c, d) = (ids[0], ids[1], ids[2], ids[3]);
    s.lock()
        .unwrap()
        .execute("object.group", json!({ "ids": [b, c] }), Origin::User)
        .unwrap();
    select(&s, &[]);
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    // Rows: a, the group, d.
    h.get_all_by_role_and_label(Role::Button, "square")
        .next()
        .unwrap()
        .click();
    h.run_plan();
    h.get_all_by_role_and_label(Role::Button, "square")
        .last()
        .unwrap()
        .click_modifiers(Modifiers::SHIFT);
    h.run_plan();
    assert_eq!(selection(&s), [a, b, c, d]);
    h.get_by_label_contains("group of 2 objects")
        .click_modifiers(Modifiers::COMMAND);
    h.run_plan();
    assert_eq!(selection(&s), [a, d]);
    h.get_by_label_contains("group of 2 objects")
        .click_modifiers(Modifiers::COMMAND);
    h.run_plan();
    assert_eq!(selection(&s), [a, b, c, d]);
}

#[test]
fn out_of_area_pill_counts_objects() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let id = import_square(&s);
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    assert!(h.query_by_label_contains("of the cutting area").is_none());
    s.lock()
        .unwrap()
        .execute(
            "object.move",
            json!({ "ids": [id], "dx_mm": 500.0 }),
            Origin::User,
        )
        .unwrap();
    h.run_plan();
    h.get_by_label("1 object is outside or sticking out of the cutting area.");
    assert_eq!(
        flatcraft::ui::left_out::outside_text(1),
        "1 object is outside or sticking out of the cutting area."
    );
}

#[test]
fn prepare_is_accessible() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    h.check_accessibility();
}

#[test]
fn commands_skip_a_document_that_is_no_longer_active() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let id = import_square(&s);
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    let chosen = s.lock().unwrap().doc().id();
    // An agent opens a document between the drag and its command.
    s.lock()
        .unwrap()
        .execute("document.new", json!({}), Origin::Agent)
        .unwrap();
    let ctx = h.ctx.clone();
    app_mut(&mut h).apply(
        &ctx,
        vec![flatcraft::ui::Action::run(
            chosen,
            "object.move",
            json!({ "ids": [id], "dx_mm": 5.0 }),
        )],
    );
    let st = s.lock().unwrap();
    assert!(st.docs[1].document.objects.is_empty());
    assert_eq!(st.docs[0].undo.undo_len(), 1, "only the import");
    drop(st);
    assert_eq!(app(&h).ui.toasts.len(), 1);
}

#[test]
fn typed_speed_is_one_command() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    // A material that is not at the top speed already.
    s.lock()
        .unwrap()
        .execute(
            "job.set_material",
            serde_json::json!({ "id": "adhesive-vinyl-permanent" }),
            flatcraft_engine::session::Origin::User,
        )
        .unwrap();
    select_none(&s);
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    let before = undo_len(&s);
    h.get_by_label("Speed").click();
    h.run_plan();
    h.key_press_modifiers(Modifiers::COMMAND, egui::Key::A);
    h.run_plan();
    for c in ["1", "0"] {
        h.event(Event::Text(c.into()));
        h.run_plan();
    }
    h.key_press(egui::Key::Enter);
    h.run_plan();
    assert_eq!(
        s.lock().unwrap().doc().document.job.primary().speed,
        Some(10)
    );
    assert_eq!(undo_len(&s), before + 1);
}

#[test]
fn clicking_a_search_hit_runs_it() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    h.get_by_label("Search commands").click();
    h.run_plan();
    h.get_by_label("Search commands").type_text("dupl");
    h.run_plan();
    let before = s.lock().unwrap().doc().document.objects.len();
    h.get_by_role_and_label(Role::Button, "Duplicate (search)")
        .click();
    h.run_plan();
    assert_eq!(s.lock().unwrap().doc().document.objects.len(), before + 1);
}

#[test]
fn trace_button_opens_the_dialog_and_apply_retraces() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut px = tiny_skia::Pixmap::new(200, 200).unwrap();
    px.fill(tiny_skia::Color::WHITE);
    let mut paint = tiny_skia::Paint::default();
    paint.set_color(tiny_skia::Color::BLACK);
    px.fill_rect(
        tiny_skia::Rect::from_xywh(50.0, 50.0, 100.0, 100.0).unwrap(),
        &paint,
        tiny_skia::Transform::identity(),
        None,
    );
    let png = dir.path().join("block.png");
    px.save_png(&png).unwrap();
    import_file(&s, &png);
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    let before = undo_len(&s);
    // Trace opens the dialog; Apply is one retrace.
    h.get_by_role_and_label(Role::Button, "Trace").click();
    h.run_plan();
    assert!(app(&h).ui.trace.is_some());
    assert_eq!(undo_len(&s), before);
    // Settings that change the result: an Apply that changes nothing
    // records no undo step.
    h.get_by_label("Invert").click();
    h.run_plan();
    h.get_by_role_and_label(Role::Button, "Apply").click();
    h.run_plan();
    assert!(app(&h).ui.toasts.is_empty(), "{:?}", app(&h).ui.toasts);
    assert_eq!(undo_len(&s), before + 1);
}

// ---------------------------------------------------------------- review round 1

#[test]
fn drag_is_cancelled_when_the_document_changes() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let id = import_square(&s);
    let start = object_centre(&s, id);
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    let view = known_view(&mut h, start);
    let before_undo = undo_len(&s);
    let from = view.mm_to_screen(start);
    h.hover_at(from);
    h.run_plan();
    h.drag_at(from);
    h.run_plan();
    h.hover_at(from + Vec2::new(10.0, 0.0));
    h.run_plan();
    // Mid-drag an agent opens a document with an object of the same id.
    let b_id = {
        s.lock()
            .unwrap()
            .execute("document.new", json!({}), Origin::Agent)
            .unwrap();
        import_square(&s)
    };
    assert_eq!(b_id, id, "the same object id in the new document");
    let b_start = object_centre(&s, b_id);
    let b_undo = undo_len(&s);
    for t in [20.0, 40.0] {
        h.hover_at(from + Vec2::new(t, 20.0));
        // The new document starts a source check.
        wait_for_source_check(&mut h);
    }
    h.drop_at(from + Vec2::new(40.0, 20.0));
    h.run_plan();
    assert_eq!(object_centre(&s, b_id), b_start, "the new document moved");
    assert_eq!(undo_len(&s), b_undo);
    let st = s.lock().unwrap();
    let a = &st.docs[0];
    assert_eq!(
        a.document.get(ObjectId(id)).unwrap().transform.center_mm,
        start
    );
    assert_eq!(a.undo.undo_len(), before_undo);
}

#[test]
fn switching_back_restores_link_status() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let file = dir.path().join("gone.svg");
    write_square(&file, 20.0);
    import_file(&s, &file);
    std::fs::remove_file(&file).unwrap();
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    focus_window(&mut h);
    h.get_by_label("1 source file not found");
    h.get_by_role_and_label(Role::Button, "New document")
        .click();
    wait_for_source_check(&mut h);
    assert!(h.query_by_label("1 source file not found").is_none());
    h.get_by_role_and_label(Role::Button, "Untitled 1 \u{2022}")
        .click();
    wait_for_workers(&mut h);
    h.get_by_label("1 source file not found");
    h.get_by_label("Source file not found");
}

#[test]
fn agent_switching_in_a_loop_does_not_check_each_time() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let file = dir.path().join("gone.svg");
    write_square(&file, 20.0);
    import_file(&s, &file);
    std::fs::remove_file(&file).unwrap();
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    focus_window(&mut h);
    h.get_by_label("1 source file not found");
    let a = s.lock().unwrap().doc().id();
    s.lock()
        .unwrap()
        .execute("document.new", json!({}), Origin::Agent)
        .unwrap();
    // The new document is checked once.
    wait_for_workers(&mut h);
    let first = app(&h).ui.prepare.sources.last_check;
    assert!(first.is_some());
    for _ in 0..3 {
        s.lock()
            .unwrap()
            .execute("document.switch", json!({ "doc_id": a }), Origin::Agent)
            .unwrap();
        h.run_plan();
        // The status of the document comes back without a new check.
        h.get_by_label("1 source file not found");
        s.lock()
            .unwrap()
            .execute("document.switch", json!({ "index": 1 }), Origin::Agent)
            .unwrap();
        h.run_plan();
    }
    assert_eq!(
        app(&h).ui.prepare.sources.last_check,
        first,
        "switching within the check interval reuses the last result"
    );
}

#[test]
fn shapes_survive_a_document_switch() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let id = import_square(&s);
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    let doc = s.lock().unwrap().doc().id();
    let shape = app(&h).ui.prepare.cache.shape(doc, id).unwrap();
    s.lock()
        .unwrap()
        .execute("document.new", json!({}), Origin::User)
        .unwrap();
    wait_for_source_check(&mut h);
    s.lock()
        .unwrap()
        .execute("document.switch", json!({ "doc_id": doc }), Origin::User)
        .unwrap();
    wait_for_source_check(&mut h);
    let again = app(&h).ui.prepare.cache.shape(doc, id).unwrap();
    assert!(
        std::sync::Arc::ptr_eq(&shape, &again),
        "the shape was not rebuilt"
    );
}

/// An SVG path with `n` short segments.
fn zigzag_svg(n: usize) -> String {
    let mut d = String::from("M 0 0");
    for i in 0..n {
        d.push_str(&format!(" L {} {}", i as f64 * 0.01, (i % 2) as f64));
    }
    format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="10mm" viewBox="0 0 100 10"><path d="{d}" fill="none" stroke="black" stroke-width="0.1"/></svg>"#
    )
}

#[test]
fn huge_shapes_are_built_off_the_ui_thread() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let id = s
        .lock()
        .unwrap()
        .execute(
            "object.import_svg",
            json!({ "svg": zigzag_svg(9000), "name": "zigzag" }),
            Origin::User,
        )
        .unwrap()["id"]
        .as_u64()
        .unwrap();
    let mut h = harness(&dir, s.clone(), false);
    let (release, gate) = std::sync::mpsc::channel::<()>();
    let gate = std::sync::Mutex::new(gate);
    app_mut(&mut h).ui.prepare.cache.set_builder(move |input| {
        let _ = gate.lock().unwrap().recv();
        flatcraft::ui::prepare::build_shape(input)
    });
    to_layout(&mut h);
    let doc = s.lock().unwrap().doc().id();
    // The frame finished although the shape is still being built.
    assert_eq!(app(&h).ui.prepare.cache.building(), 1);
    assert!(app(&h).ui.prepare.cache.shape(doc, id).is_none());
    release.send(()).unwrap();
    wait_built(&mut h, doc, id);
    assert_eq!(app(&h).ui.prepare.cache.building(), 0);
    let shape = app(&h).ui.prepare.cache.shape(doc, id).unwrap();
    assert!(!shape.lines.is_empty());
}

#[test]
fn a_missing_mat_still_shows_a_cutting_area() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    s.lock().unwrap().doc_mut().document.job.media_id = "gone".into();
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    h.get_by_label_contains("The mat 'gone' is not available");
    let snap = flatcraft::ui::prepare::snapshot(app_mut(&mut h), &egui::Context::default());
    assert_eq!(snap.mat.as_ref().map(|m| m.id.as_str()), Some("mat-12x12"));
    assert!(snap.area.is_some());
}

#[test]
fn corner_drag_scales_a_multi_selection_as_a_group() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = import_square(&s);
    let b = import_square(&s);
    {
        let mut g = s.lock().unwrap();
        g.execute(
            "object.move",
            json!({ "ids": [b], "dx_mm": 60.0, "dy_mm": 0.0 }),
            Origin::User,
        )
        .unwrap();
        g.execute("object.select", json!({ "ids": [a, b] }), Origin::User)
            .unwrap();
    }
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    let f = |v: &Value, k: &str| v[k].as_f64().unwrap();
    let (ba, bb) = (bounds(&s, a), bounds(&s, b));
    let (x0, y0) = (f(&ba, "x0"), f(&ba, "y0"));
    let (x1, y1) = (f(&bb, "x1"), f(&bb, "y1"));
    let view = known_view(&mut h, kurbo::Point::new((x0 + x1) / 2.0, (y0 + y1) / 2.0));
    let before = undo_len(&s);
    // The bottom-right handle of the group box, out to twice its size.
    let from = view.mm_to_screen(kurbo::Point::new(x1, y1));
    let to = view.mm_to_screen(kurbo::Point::new(
        x0 + 2.0 * (x1 - x0),
        y0 + 2.0 * (y1 - y0),
    ));
    drag(&mut h, from, to);
    assert_eq!(undo_len(&s), before + 1, "one undo step");
    let near = |got: f64, want: f64| (got - want).abs() < 1e-3;
    let (na, nb) = (bounds(&s, a), bounds(&s, b));
    assert!(near(f(&na, "x0"), x0) && near(f(&na, "y0"), y0), "{na}");
    // b keeps its place in the layout: twice as far from the anchor.
    assert!(near(f(&nb, "x0"), x0 + 2.0 * (f(&bb, "x0") - x0)), "{nb}");
    assert!(near(f(&nb, "x1"), x0 + 2.0 * (x1 - x0)), "{nb}");
}

#[test]
fn settings_rows_have_one_accessible_node_each() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    // The object inspector, with the square selected.
    for label in ["Line mode", "Keep", "Strokes", "Overcut"] {
        assert_eq!(h.query_all_by_label(label).count(), 1, "{label}");
    }
    // The Job panel, over it.
    show_job(&mut h);
    for label in ["Machine", "Mat", "Material", "Speed", "Force", "Passes"] {
        assert_eq!(h.query_all_by_label(label).count(), 1, "{label}");
    }
}

#[test]
fn source_checks_hash_on_a_worker_thread() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let file = dir.path().join("square.svg");
    write_square(&file, 30.0);
    import_file(&s, &file);
    let ui_thread = std::thread::current().id();
    let threads = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let seen = threads.clone();
    let mut h = harness_with(&dir, s.clone(), move |app| {
        app.with_source_check(move |session| {
            let me = std::thread::current();
            seen.lock()
                .unwrap()
                .push((me.id(), me.name().map(str::to_string)));
            std::thread::sleep(worker_delay());
            flatcraft_engine::commands::sources::check_unlocked(session)
        })
    });
    to_layout(&mut h);
    write_square(&file, 45.5);
    focus_window(&mut h);
    h.get_by_label("1 source file changed");
    let threads = threads.lock().unwrap();
    assert!(!threads.is_empty());
    assert!(
        threads.iter().all(|(t, _)| *t != ui_thread),
        "hashing ran on the UI thread"
    );
    assert!(
        threads
            .iter()
            .all(|(_, name)| name.as_deref() == Some("source-check")),
        "hashing ran on the source-check worker: {threads:?}"
    );
}

fn zigzag(s: &SharedSession) -> u64 {
    s.lock()
        .unwrap()
        .execute(
            "object.import_svg",
            json!({ "svg": zigzag_svg(9000), "name": "zigzag" }),
            Origin::User,
        )
        .unwrap()["id"]
        .as_u64()
        .unwrap()
}

fn wait_built(h: &mut AppHarness, doc: u64, id: u64) {
    wait_for_workers(h);
    assert!(
        app(h).ui.prepare.cache.shape(doc, id).is_some(),
        "never built"
    );
}

#[test]
fn the_shape_worker_builds_only_the_newest_shape() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let id = zigzag(&s);
    let mut h = harness(&dir, s.clone(), false);
    let builds = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let (release, gate) = std::sync::mpsc::channel::<()>();
    let gate = std::sync::Mutex::new(gate);
    let count = builds.clone();
    // The builder says when it is inside the first build, so the scales
    // below cannot overtake the worker picking that build up.
    let (started_tx, started) = std::sync::mpsc::channel::<()>();
    let started_tx = std::sync::Mutex::new(started_tx);
    app_mut(&mut h).ui.prepare.cache.set_builder(move |input| {
        let _ = started_tx.lock().unwrap().send(());
        let _ = gate.lock().unwrap().recv();
        count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        flatcraft::ui::prepare::build_shape(input)
    });
    to_layout(&mut h);
    let doc = s.lock().unwrap().doc().id();
    // Two more scales while the first build waits inside the builder.
    started
        .recv_timeout(std::time::Duration::from_secs(30))
        .expect("the worker never started the first build");
    for f in [1.5, 1.2] {
        s.lock()
            .unwrap()
            .execute(
                "object.scale",
                json!({ "ids": [id], "factor": f }),
                Origin::User,
            )
            .unwrap();
        // Waits, frame by frame, until the window handed the worker the
        // shape of this scale: both jobs must wait in the worker's queue
        // before the first build ends, or the worker may take the middle
        // one alone. No clock decides it (it flaked on a Windows runner
        // when a frame came late).
        let want = s.lock().unwrap().doc().document.objects[0]
            .transform
            .scale_x;
        let start = std::time::Instant::now();
        while app(&h).ui.prepare.cache.building_scale_x(doc, id) != Some(want) {
            h.step();
            assert!(
                start.elapsed() < std::time::Duration::from_secs(30),
                "the window never asked for the shape at scale {want}"
            );
        }
    }
    for _ in 0..3 {
        let _ = release.send(());
    }
    wait_built(&mut h, doc, id);
    assert_eq!(
        builds.load(std::sync::atomic::Ordering::SeqCst),
        2,
        "the first shape and the newest one, not the one in between"
    );
}

#[test]
fn a_dead_shape_worker_falls_back_to_building_inline() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let id = zigzag(&s);
    let mut h = harness(&dir, s.clone(), false);
    app_mut(&mut h)
        .ui
        .prepare
        .cache
        .set_builder(|_| panic!("the worker dies"));
    to_layout(&mut h);
    let doc = s.lock().unwrap().doc().id();
    let start = std::time::Instant::now();
    loop {
        s.lock()
            .unwrap()
            .execute(
                "object.scale",
                json!({ "ids": [id], "factor": 1.01 }),
                Origin::User,
            )
            .unwrap();
        h.run_plan();
        if app(&h).ui.prepare.cache.shape(doc, id).is_some() {
            break;
        }
        assert!(
            start.elapsed() < std::time::Duration::from_secs(10),
            "never built"
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert_eq!(app(&h).ui.prepare.cache.building(), 0);
}

#[test]
fn the_mat_combo_shows_the_fallback_mat() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    select_none(&s);
    s.lock().unwrap().doc_mut().document.job.media_id = "gone".into();
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    h.get_by_label("Mat").click();
    h.run_plan();
    let item = h.get_by_label("Mat 12x12 (fallback)");
    let n = item.accesskit_node();
    // egui reports a selectable label's state as toggled.
    assert_eq!(n.toggled(), Some(egui::accesskit::Toggled::True));
    // Picking it makes it the document's own mat.
    h.get_by_label("Mat 12x12 (fallback)").click();
    h.run_plan();
    assert_eq!(s.lock().unwrap().doc().document.job.media_id, "mat-12x12");
    assert!(h.query_by_label_contains("is not available").is_none());
}

#[test]
fn pills_stay_clear_of_the_cutting_area_corner() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    // A square in the band of the uncalibrated mat brings up a pill.
    let id = import_square(&s);
    move_to(&s, id, 1.0, 1.0);
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    let a = &state(&s)["cutting_area_mm"];
    let (x0, y0) = (a["x0"].as_f64().unwrap(), a["y0"].as_f64().unwrap());
    let corner =
        app(&h)
            .ui
            .prepare
            .view
            .rect_to_screen(kurbo::Rect::new(x0, y0, x0 + 50.0, y0 + 50.0));
    let pill = h
        .get_by_label(flatcraft::ui::prepare::INSET_BAND_WARNING)
        .rect();
    assert!(!pill.intersects(corner), "{pill:?} covers {corner:?}");
    let canvas = app(&h).ui.prepare.canvas_rect;
    assert!(canvas.contains_rect(pill));
    // Stacked from the bottom-left.
    assert!(pill.min.y > canvas.center().y, "{pill:?} in {canvas:?}");
    assert!(pill.min.x < canvas.center().x, "{pill:?} in {canvas:?}");
}

fn wheel(unit: egui::MouseWheelUnit, source: egui::MouseWheelSource, delta: Vec2) -> Event {
    Event::MouseWheel {
        unit,
        delta,
        phase: egui::TouchPhase::Move,
        source,
        modifiers: Modifiers::NONE,
    }
}

#[test]
fn trackpad_scroll_pans_and_wheel_zooms() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    let view = known_view(&mut h, kurbo::Point::new(100.0, 100.0));
    let at = app(&h).ui.prepare.canvas_rect.center() + Vec2::new(30.0, 40.0);
    h.hover_at(at);
    h.run_plan();
    // Two fingers on a trackpad: pan, no zoom.
    h.event(wheel(
        egui::MouseWheelUnit::Point,
        egui::MouseWheelSource::Trackpad,
        Vec2::new(30.0, -12.0),
    ));
    h.run_plan();
    let v = app(&h).ui.prepare.view;
    assert_eq!(v.px_per_mm, view.px_per_mm);
    assert!((v.offset - view.offset - Vec2::new(30.0, -12.0)).length() < 1e-3);
    // A mouse wheel notch: zoom around the pointer.
    let mm = v.screen_to_mm(at);
    h.event(wheel(
        egui::MouseWheelUnit::Line,
        egui::MouseWheelSource::Wheel,
        Vec2::new(0.0, 1.0),
    ));
    h.run_plan();
    let w = app(&h).ui.prepare.view;
    assert!(w.px_per_mm > v.px_per_mm, "{w:?}");
    assert!((w.screen_to_mm(at) - mm).hypot() < 1e-3);
}

#[test]
fn pinch_and_cmd_scroll_zoom_around_the_pointer() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    let view = known_view(&mut h, kurbo::Point::new(100.0, 100.0));
    let at = app(&h).ui.prepare.canvas_rect.center() + Vec2::new(-20.0, 10.0);
    h.hover_at(at);
    h.run_plan();
    let mm = view.screen_to_mm(at);
    h.event(Event::Zoom(1.5));
    h.run_plan();
    let v = app(&h).ui.prepare.view;
    assert!((v.px_per_mm - view.px_per_mm * 1.5).abs() < 1e-4, "{v:?}");
    assert!((v.screen_to_mm(at) - mm).hypot() < 1e-3);
    h.event_modifiers(
        Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: Vec2::new(0.0, 40.0),
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Trackpad,
            modifiers: Modifiers::COMMAND,
        },
        Modifiers::COMMAND,
    );
    for _ in 0..5 {
        h.run_plan();
    }
    let w = app(&h).ui.prepare.view;
    assert!(w.px_per_mm > v.px_per_mm, "{w:?}");
    assert!((w.screen_to_mm(at) - mm).hypot() < 1e-2);
}

#[test]
fn search_reload_uses_the_selection() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let fa = dir.path().join("a.svg");
    let fb = dir.path().join("b.svg");
    write_square(&fa, 20.0);
    write_square(&fb, 20.0);
    let a = import_file(&s, &fa);
    let b = import_file(&s, &fb);
    s.lock()
        .unwrap()
        .execute("object.select", json!({ "ids": [a] }), Origin::User)
        .unwrap();
    write_square(&fa, 30.0);
    write_square(&fb, 30.0);
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    h.get_by_label("Search commands").click();
    h.run_plan();
    h.get_by_label("Search commands").type_text("Reload");
    h.run_plan();
    h.key_press(egui::Key::Enter);
    h.run_plan();
    assert!((width(&s, a) - 30.0).abs() < 1e-4);
    assert!((width(&s, b) - 20.0).abs() < 1e-4, "b was reloaded too");
}

#[test]
fn keep_aspect_is_fixed_when_a_selected_object_is_turned() {
    use egui_kittest::kittest::NodeT as _;
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = import_square(&s);
    let b = import_square(&s);
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    h.get_by_role_and_label(Role::Tab, "Layout").click();
    h.run_plan();
    app_mut(&mut h).ui.prepare.fields.keep_aspect = false;
    // Straight objects may stretch together; one turned by 30 degrees
    // locks the shape.
    s.lock()
        .unwrap()
        .execute(
            "object.rotate",
            json!({ "ids": [b], "degrees": 30.0 }),
            Origin::User,
        )
        .unwrap();
    s.lock()
        .unwrap()
        .execute("object.select", json!({ "ids": [a, b] }), Origin::User)
        .unwrap();
    h.run_plan();
    let node = h.get_by_role_and_label(Role::CheckBox, "Keep aspect");
    let n = node.accesskit_node();
    assert!(n.is_disabled());
    assert_eq!(n.toggled(), Some(egui::accesskit::Toggled::True));
}

#[test]
fn hidden_objects_are_not_drawn() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let id = import_square(&s);
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    let r = screen_bounds(&h, &s, id);
    assert_eq!(object_paths(&h, r).len(), 1);
    s.lock()
        .unwrap()
        .execute(
            "object.set_visible",
            json!({ "ids": [id], "visible": false }),
            Origin::User,
        )
        .unwrap();
    h.run_plan();
    assert!(object_paths(&h, r).is_empty());
}

/// A plotter "test" with a calibrated dark mat whose grid starts 10,20 mm
/// into the physical mat.
fn dark_mat_session(dir: &tempfile::TempDir) -> SharedSession {
    let plotters = dir.path().join("profiles").join("plotters");
    std::fs::create_dir_all(&plotters).unwrap();
    std::fs::write(
        plotters.join("test.toml"),
        r##"id = "test"
name = "Test"
inherits = "file-output-gpgl-cameo2"
media = [
  { id = "dark", name = "Dark", kind = "Mat", color = "#202020", width_mm = 320.0, height_mm = 340.0, calibrated = true, grid = { origin_x_mm = 10.0, origin_y_mm = 20.0, width_mm = 300.0, height_mm = 300.0 } },
]
"##,
    )
    .unwrap();
    let s = session(dir);
    {
        let mut st = s.lock().unwrap();
        st.execute("job.set_plotter", json!({ "id": "test" }), Origin::User)
            .unwrap();
        st.execute("job.set_media", json!({ "id": "dark" }), Origin::User)
            .unwrap();
    }
    s
}

#[test]
fn rulers_start_at_the_grid_origin() {
    let dir = tempfile::tempdir().unwrap();
    let s = dark_mat_session(&dir);
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    let view = app(&h).ui.prepare.view;
    let rect = app(&h).ui.prepare.canvas_rect;
    let zero = view.mm_to_screen(kurbo::Point::ORIGIN);
    let mat_left = view.mm_to_screen(kurbo::Point::new(-10.0, -20.0));
    assert!((zero.x - mat_left.x).abs() > 5.0);
    let texts: Vec<_> = painted(&h)
        .into_iter()
        .filter_map(|s| match s {
            Shape::Text(t) => Some(t),
            _ => None,
        })
        .collect();
    let top_zero = texts.iter().any(|t| {
        t.galley.text() == "0"
            && (t.pos.x - (zero.x + 2.0)).abs() < 0.5
            && t.pos.y < rect.min.y + 18.0
    });
    let left_zero = texts.iter().any(|t| {
        t.galley.text() == "0"
            && (t.pos.y - (zero.y + 2.0)).abs() < 0.5
            && t.pos.x < rect.min.x + 18.0
    });
    assert!(top_zero && left_zero, "no 0 label at the grid origin");
}

#[test]
fn objects_contrast_with_a_dark_mat() {
    let dir = tempfile::tempdir().unwrap();
    let s = dark_mat_session(&dir);
    let id = import_square(&s);
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    let r = screen_bounds(&h, &s, id);
    let paths = object_paths(&h, r);
    assert_eq!(paths.len(), 1);
    let egui::epaint::ColorMode::Solid(c) = paths[0].stroke.color else {
        panic!("not a solid stroke");
    };
    let mat = [0x20, 0x20, 0x20];
    assert_ne!([c.r(), c.g(), c.b()], mat);
    assert!(flatcraft::ui::canvas::contrast_ratio([c.r(), c.g(), c.b()], mat) >= 3.0);
}

#[test]
fn no_source_check_during_a_drag() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let file = dir.path().join("gone.svg");
    write_square(&file, 20.0);
    let id = import_file(&s, &file);
    std::fs::remove_file(&file).unwrap();
    let start = object_centre(&s, id);
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    let view = known_view(&mut h, start);
    let from = view.mm_to_screen(start);
    h.hover_at(from);
    h.run_plan();
    h.drag_at(from);
    h.run_plan();
    h.hover_at(from + Vec2::new(20.0, 0.0));
    h.run_plan();
    h.event(Event::WindowFocused(true));
    h.hover_at(from + Vec2::new(30.0, 0.0));
    h.run_plan();
    assert!(app(&h).ui.prepare.drag.is_some(), "the drag is still on");
    assert!(app(&h).ui.prepare.sources.missing.is_empty());
    assert!(app(&h).ui.prepare.sources.check_pending);
    h.drop_at(from + Vec2::new(30.0, 0.0));
    wait_for_workers(&mut h);
    assert_eq!(app(&h).ui.prepare.sources.missing, [id]);
}

// ------------------------------------------------ what the blade cannot reach

/// A square on the mat of a Cameo 2.
fn on_the_mat(dir: &tempfile::TempDir) -> (SharedSession, flatcraft_engine::machines::MachineId) {
    let s = session(dir);
    let m = common::reach::cameo(&s);
    rect_at(&s, 40.0, 50.0, 60.0, 60.0);
    (s, m)
}

fn cut_view(h: &mut AppHarness) -> (egui::Rect, CanvasView) {
    app_mut(h).ui.workspace = Workspace::Prepare;
    wait_for_workers(h);
    (app(h).ui.cut.canvas_rect, app(h).ui.cut.view)
}

/// The two filled rectangles of the mat: from its corner, and its area.
fn filled(h: &AppHarness, r: egui::Rect) -> bool {
    painted(h).iter().any(|s| match s {
        Shape::Rect(p) => {
            p.fill != Color32::TRANSPARENT
                && (p.rect.min - r.min).length() < 0.01
                && (p.rect.max - r.max).length() < 0.01
        }
        _ => false,
    })
}

#[test]
fn a_mat_shows_what_the_blade_cannot_reach_on_all_four_sides() {
    let dir = tempfile::tempdir().unwrap();
    let (s, m) = on_the_mat(&dir);
    mat_at(&s, MatField::Zero, MAT_AT);
    mat_at(&s, MatField::Outline, [400.0, 500.0]);
    for (at, reached) in [
        ([14.0, 14.8], kurbo::Rect::new(2.0, 0.3, 306.8, 330.5)),
        ([11.4, 14.0], kurbo::Rect::new(-0.6, -0.5, 304.2, 329.7)),
    ] {
        plotter_at(&s, &m, at);
        let mut h = reach_window(&dir, &s);
        let body = kurbo::Rect::new(-12.0, -14.5, 388.0, 485.5);
        to_layout(&mut h);
        wait_for_workers(&mut h);
        let layout = (app(&h).ui.prepare.canvas_rect, app(&h).ui.prepare.view);
        for prepare in [false, true] {
            let (canvas, view) = if prepare { cut_view(&mut h) } else { layout };
            // The whole mat is in the view.
            assert!(canvas.contains_rect(view.rect_to_screen(body)));
            assert!(filled(&h, view.rect_to_screen(body)), "{prepare} {at:?}");
            let lines = hatched_mm(&h, canvas, &view);
            let on = |f: &dyn Fn(kurbo::Point) -> bool| lines.iter().any(|l| f(l.center()));
            assert!(on(&|p| p.x < reached.x0), "left {at:?}");
            assert!(on(&|p| p.y < reached.y0), "top {at:?}");
            assert!(on(&|p| p.x > reached.x1), "right {at:?}");
            assert!(on(&|p| p.y > reached.y1), "bottom {at:?}");
            let slack = 0.1;
            for l in &lines {
                assert!(l.x0 > body.x0 - slack && l.x1 < body.x1 + slack, "{l:?}");
                let inside = l.intersect(reached.inset(-slack));
                assert!(inside.width() <= 0.0 || inside.height() <= 0.0, "{l:?}");
            }
        }
    }
}

#[test]
fn the_rulers_show_the_same_strips() {
    let dir = tempfile::tempdir().unwrap();
    let (s, m) = on_the_mat(&dir);
    mat_at(&s, MatField::Zero, MAT_AT);
    plotter_at(&s, &m, [14.0, 14.8]);
    let mut h = reach_window(&dir, &s);
    let (canvas, view) = cut_view(&mut h);
    let ruler = flatcraft::ui::canvas::RULER;
    let lines = hatched(&h);
    let top: Vec<_> = (lines.iter())
        .filter(|l| l.iter().all(|p| p.y <= canvas.top() + ruler + 0.01))
        .collect();
    let left: Vec<_> = (lines.iter())
        .filter(|l| l.iter().all(|p| p.x <= canvas.left() + ruler + 0.01))
        .collect();
    assert!(!top.is_empty() && !left.is_empty());
    let (x0, x1) = (-12.0, 2.0);
    let (y0, y1) = (-14.5, 0.3);
    for p in top.into_iter().flatten() {
        let x = view.screen_to_mm(*p).x;
        assert!((x0 - 0.1..=x1 + 0.1).contains(&x), "{x}");
    }
    for p in left.into_iter().flatten() {
        let y = view.screen_to_mm(*p).y;
        assert!((y0 - 0.1..=y1 + 0.1).contains(&y), "{y}");
    }
}

/// The card, on the mat and on the rulers, and none beside the strip.
#[test]
fn the_strip_says_why() {
    let dir = tempfile::tempdir().unwrap();
    let (s, m) = on_the_mat(&dir);
    mat_at(&s, MatField::Zero, MAT_AT);
    plotter_at(&s, &m, [14.0, 14.8]);
    mat_at(&s, MatField::Outline, [400.0, 500.0]);
    let start = "The plotter cannot get here. It starts further in than the mat.";
    let end = "The plotter does not reach this far.";
    let mut h = reach_window(&dir, &s);
    for prepare in [false, true] {
        let (canvas, view) = if prepare {
            cut_view(&mut h)
        } else {
            to_layout(&mut h);
            wait_for_workers(&mut h);
            (app(&h).ui.prepare.canvas_rect, app(&h).ui.prepare.view)
        };
        let at = |x, y| view.mm_to_screen(kurbo::Point::new(x, y));
        let on_ruler = canvas.top() + flatcraft::ui::canvas::RULER / 2.0;
        let left_ruler = canvas.left() + flatcraft::ui::canvas::RULER / 2.0;
        for (p, says) in [
            (at(-6.0, 100.0), Some(start)),
            (at(100.0, -6.0), Some(start)),
            (egui::pos2(at(-6.0, 0.0).x, on_ruler), Some(start)),
            (at(350.0, 100.0), Some(end)),
            (at(100.0, 400.0), Some(end)),
            (egui::pos2(at(350.0, 0.0).x, on_ruler), Some(end)),
            (egui::pos2(left_ruler, at(0.0, 400.0).y), Some(end)),
            (at(200.0, 200.0), None),
            (egui::pos2(at(100.0, 0.0).x, on_ruler), None),
        ] {
            h.hover_at(p);
            h.run_plan();
            for text in [start, end] {
                let shown = h.query_by_label_contains(text).is_some();
                let mm = view.screen_to_mm(p);
                assert_eq!(shown, says == Some(text), "prepare {prepare} at {mm:?}");
            }
        }
    }
}

/// Under about 1 mm on the screen a hatch is only noise. The ruler still
/// says it.
#[test]
fn a_thin_strip_draws_no_noise_and_keeps_its_words() {
    let dir = tempfile::tempdir().unwrap();
    let (s, m) = on_the_mat(&dir);
    mat_at(&s, MatField::Zero, [0.0, 0.0]);
    mat_at(&s, MatField::Outline, [305.0, 331.0]);
    plotter_at(&s, &m, [0.6, 0.0]);
    let mut h = reach_window(&dir, &s);
    let (canvas, view) = cut_view(&mut h);
    let x = view.mm_to_screen(kurbo::Point::new(0.3, 0.0)).x;
    assert!(hatched(&h).is_empty());
    let on_ruler = canvas.top() + flatcraft::ui::canvas::RULER / 2.0;
    h.hover_at(egui::pos2(x + 1.0, on_ruler));
    h.run_plan();
    assert!(
        h.query_by_label_contains("The plotter cannot get here.")
            .is_some()
    );
    // Closer, it is drawn.
    app_mut(&mut h).ui.cut.view.px_per_mm = 40.0;
    app_mut(&mut h).ui.cut.view.offset = canvas.center().to_vec2();
    h.run_plan();
    assert!(!hatched(&h).is_empty());
}

#[test]
fn without_a_value_the_picture_is_as_before() {
    for roll in [false, true] {
        for at_origin in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let (s, _) = on_the_mat(&dir);
            // What 0.6.0 drew: the mat of the preset, the typed width.
            let mut body = kurbo::Rect::new(0.0, 0.0, 304.8, 330.2);
            if roll {
                on_a_roll(&s, 300.0, at_origin);
                body = kurbo::Rect::new(0.0, 0.0, 300.0, 0.0);
            }
            let mut h = reach_window(&dir, &s);
            to_layout(&mut h);
            wait_for_workers(&mut h);
            let layout = (app(&h).ui.prepare.canvas_rect, app(&h).ui.prepare.view);
            for prepare in [false, true] {
                let (_, view) = if prepare { cut_view(&mut h) } else { layout };
                let ctx = h.ctx.clone();
                let snap = flatcraft::ui::prepare::snapshot_with(app_mut(&mut h), &ctx, prepare);
                assert_eq!(snap.unreached(), None);
                if let Some(r) = snap.roll {
                    body.y1 = r.length_mm;
                }
                assert!(hatched(&h).is_empty());
                assert!(filled(&h, view.rect_to_screen(body)), "{roll} {prepare}");
            }
        }
    }
}

/// The mat and the hatch of Prepare and of the job in Jobs are the same, on a
/// mat and on a roll.
#[test]
fn prepare_and_the_jobs_preview_show_the_same() {
    use flatcraft::ui::jobs::preview;
    for roll in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let (s, m) = on_the_mat(&dir);
        mat_at(&s, MatField::Zero, MAT_AT);
        if roll {
            on_a_roll(&s, 300.0, true);
        }
        plotter_at(&s, &m, [14.0, 14.8]);
        let mut h = reach_window(&dir, &s);
        cut_view(&mut h);
        let ctx = h.ctx.clone();
        let snap = flatcraft::ui::prepare::snapshot_with(app_mut(&mut h), &ctx, true);
        let g = s.lock().unwrap();
        let machine = g.machines.get(&m).unwrap().clone();
        let job = flatcraft_engine::jobs::freeze(&g, g.doc().id(), &machine, None, None).unwrap();
        drop(g);
        let there = snap.unreached().unwrap();
        assert_eq!(preview::unreached(&job), Some(there), "roll {roll}");
        assert!(!there.strips().is_empty());
        let mat = snap.mat.as_ref().unwrap();
        assert_eq!(preview::media_rect(&job), Some(snap.view_rect(mat)));
        // And the window of Jobs draws it.
        common::held::send(&s, &m);
        app_mut(&mut h).ui.workspace = Workspace::Jobs;
        common::held::step_until(&mut h, "the hatch in Jobs", |h| !hatched(h).is_empty());
    }
}

/// A row of the legend, only while the hatch is there.
#[test]
fn the_legend_names_the_hatch_while_it_shows() {
    let row = "Out of reach";
    for roll in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let (s, m) = on_the_mat(&dir);
        if roll {
            on_a_roll(&s, 300.0, true);
        } else {
            mat_at(&s, MatField::Zero, [0.0, 0.0]);
            mat_at(&s, MatField::Outline, [305.0, 331.0]);
        }
        let mut h = reach_window(&dir, &s);
        cut_view(&mut h);
        assert!(h.query_by_label("Waste").is_some());
        assert!(h.query_by_label(row).is_none(), "{roll}");
        // Too thin to be hatched.
        plotter_at(&s, &m, [0.6, 0.0]);
        let mut h = reach_window(&dir, &s);
        cut_view(&mut h);
        assert!(h.query_by_label(row).is_none(), "{roll}");
        plotter_at(&s, &m, [14.0, 0.0]);
        let mut h = reach_window(&dir, &s);
        cut_view(&mut h);
        h.get_by_label(row).scroll_to_me();
        h.run_plan();
        let r = h.get_by_label(row).rect();
        // With the hatch in its swatch.
        let beside = |l: &[egui::Pos2; 2]| {
            l.iter()
                .all(|p| r.y_range().contains(p.y) && p.x < r.left() && p.x > r.left() - 60.0)
        };
        assert!(hatched(&h).iter().any(beside), "{roll}");
    }
}
