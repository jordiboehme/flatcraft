//! The Prepare workspace: multi-selection, keys and the hidden selection,
//! driven through egui_kittest.

use crate::common;
use common::RunPlan;

use common::{
    AppHarness, app, app_mut, harness, harness_with, import_square, session, to_layout, undo_len,
    wait_for_workers,
};
use egui::accesskit::Role;
use egui::{Event, Modifiers, Shape, Vec2};
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use flatcraft_core::document::ObjectId;
use flatcraft_engine::session::Origin;
use flatcraft_mcp::SharedSession;
use serde_json::{Value, json};

use common::prepare::*;

// ---------------------------------------------------------------- multi-selection

/// A harness on a clock the test moves (`advance`).
fn clocked(
    dir: &tempfile::TempDir,
    s: &SharedSession,
) -> (
    AppHarness,
    std::sync::Arc<std::sync::Mutex<std::time::Instant>>,
) {
    let now = std::sync::Arc::new(std::sync::Mutex::new(std::time::Instant::now()));
    let clock = now.clone();
    let h = harness_with(dir, s.clone(), move |a| {
        a.with_clock(move || *clock.lock().unwrap())
    });
    (h, now)
}

fn advance(now: &std::sync::Mutex<std::time::Instant>, ms: u64) {
    *now.lock().unwrap() += std::time::Duration::from_millis(ms);
}

#[test]
fn arrow_keys_nudge_the_selection_by_1_10_and_0_1_mm() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = import_square(&s);
    let b = square_at(&s, 60.0);
    select(&s, &[a, b]);
    let (mut h, now) = clocked(&dir, &s);
    to_layout(&mut h);
    let (ca, cb) = (object_centre(&s, a), object_centre(&s, b));
    let before = undo_len(&s);
    press(&mut h, Modifiers::NONE, egui::Key::ArrowRight);
    advance(&now, 1000);
    press(&mut h, Modifiers::SHIFT, egui::Key::ArrowDown);
    advance(&now, 1000);
    press(&mut h, Modifiers::ALT, egui::Key::ArrowLeft);
    advance(&now, 1000);
    press(&mut h, Modifiers::NONE, egui::Key::ArrowUp);
    let want = kurbo::Vec2::new(1.0 - 0.1, 10.0 - 1.0);
    for (id, c) in [(a, ca), (b, cb)] {
        let d = object_centre(&s, id) - c;
        assert!((d - want).hypot() < 1e-9, "{id}: {d:?}");
    }
    assert_eq!(
        undo_len(&s),
        before + 4,
        "presses 1 s apart are steps of their own"
    );
}

#[test]
fn a_key_burst_is_one_undo_step() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = import_square(&s);
    select(&s, &[a]);
    let (mut h, now) = clocked(&dir, &s);
    to_layout(&mut h);
    let start = object_centre(&s, a);
    let before = undo_len(&s);
    for _ in 0..3 {
        press(&mut h, Modifiers::NONE, egui::Key::ArrowRight);
        advance(&now, 100);
    }
    assert_eq!(undo_len(&s), before + 1, "presses within 500 ms");
    assert!((object_centre(&s, a) - start - kurbo::Vec2::new(3.0, 0.0)).hypot() < 1e-9);
    // A key held down repeats: one step, however long it is held.
    advance(&now, 600);
    h.key_down(egui::Key::ArrowDown);
    h.run_plan();
    for _ in 0..3 {
        advance(&now, 700);
        h.key_down(egui::Key::ArrowDown);
        h.run_plan();
    }
    h.key_up(egui::Key::ArrowDown);
    h.run_plan();
    assert_eq!(undo_len(&s), before + 2, "a pause, then a held key");
    assert!((object_centre(&s, a) - start - kurbo::Vec2::new(3.0, 4.0)).hypot() < 1e-9);
    let doc = s.lock().unwrap().doc().id();
    let ctx = h.ctx.clone();
    app_mut(&mut h).apply(&ctx, vec![flatcraft::ui::Action::Undo(doc)]);
    h.run_plan();
    assert!((object_centre(&s, a) - start - kurbo::Vec2::new(3.0, 0.0)).hypot() < 1e-9);
}

/// What reads the plan in Layout waits while arrow keys move something, and
/// follows once they are quiet: the job dot of the collapsed panel, the check of
/// the import report and the kept and waste overlay.
#[test]
fn what_reads_the_plan_follows_after_a_key_burst() {
    for what in ["dot", "report", "overlay"] {
        let dir = tempfile::tempdir().unwrap();
        let s = session(&dir);
        let a = import_square(&s);
        // Too thin to cut, so there is something to report.
        let hair = json!({ "name": "hair", "svg": r#"<svg xmlns="http://www.w3.org/2000/svg" width="200mm" height="200mm" viewBox="0 0 200 200"><rect x="150" y="150" width="0.05" height="20"/></svg>"# });
        let found = {
            let mut s = s.lock().unwrap();
            s.execute("object.import_svg", hair, Origin::User).unwrap()
        };
        select(&s, &[a]);
        let now = std::sync::Arc::new(std::sync::Mutex::new(std::time::Instant::now()));
        let clock = now.clone();
        // Only the narrow window collapses the panel.
        let width = if what == "dot" { 1000.0 } else { 1400.0 };
        let mut h = common::harness_sized(&dir, s.clone(), [width, 900.0], 8, move |a| {
            a.with_clock(move || *clock.lock().unwrap())
        });
        to_layout(&mut h);
        let doc = s.lock().unwrap().doc().id();
        let st = &mut app_mut(&mut h).ui.prepare;
        match what {
            "report" => {
                let card = flatcraft::ui::report::ImportCard::from_result(doc, "x".into(), &found);
                st.report = Some(card.expect("a card"));
            }
            "overlay" => st.show_kept_waste = true,
            _ => {}
        }
        h.run_plan();
        let plan = |h: &AppHarness| app(h).ui.cut.job().unwrap_or_else(|| panic!("{what}"));
        let first = plan(&h);
        press(&mut h, Modifiers::NONE, egui::Key::ArrowRight);
        assert!(std::sync::Arc::ptr_eq(&first, &plan(&h)), "{what}");
        advance(&now, 600);
        h.run_plan();
        assert!(!std::sync::Arc::ptr_eq(&first, &plan(&h)), "{what}");
        assert!(app(&h).ui.prepare.nudge.is_none());
    }
}

/// A group by shape beside what the arrow keys move waits for the last press,
/// then it is packed once, in the same undo step.
#[test]
fn a_group_by_shape_waits_for_the_end_of_a_key_burst() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = import_square(&s);
    let b = square_at(&s, 65.0);
    let made = json!({
        "ids": [a],
        "fit": "shapes",
        "frame": { "x": 10.0, "y": 10.0, "w": 70.0, "h": 70.0 },
    });
    let run = |id: &str, params: Value| {
        let mut s = s.lock().unwrap();
        s.execute(id, params, Origin::User).unwrap();
    };
    run("group.auto_arrange", made);
    select(&s, &[b]);
    let (mut h, now) = clocked(&dir, &s);
    to_layout(&mut h);
    let packs = || s.lock().unwrap().shape_work().packs;
    let (was, before) = (packs(), undo_len(&s));
    for _ in 0..3 {
        press(&mut h, Modifiers::NONE, egui::Key::ArrowDown);
        advance(&now, 100);
    }
    assert_eq!(packs(), was);
    // The key is held for longer than the pause that ends a burst.
    h.key_down(egui::Key::ArrowDown);
    h.run_plan();
    advance(&now, 700);
    h.run_plan();
    assert_eq!(packs(), was);
    h.key_up(egui::Key::ArrowDown);
    h.run_plan();
    assert_eq!(packs(), was + 1);
    assert!(app(&h).ui.prepare.nudge.is_none());
    h.run_plan();
    assert_eq!((packs(), undo_len(&s)), (was + 1, before + 1));
}

#[test]
fn arrows_are_ignored_in_a_text_field() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = import_square(&s);
    select(&s, &[a]);
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    let start = object_centre(&s, a);
    h.get_by_label("Search commands").click();
    h.run_plan();
    press(&mut h, Modifiers::NONE, egui::Key::ArrowRight);
    press(&mut h, Modifiers::COMMAND, egui::Key::A);
    assert_eq!(object_centre(&s, a), start);
    assert_eq!(
        selection(&s),
        [a],
        "Cmd+A selects the text, not the objects"
    );
}

#[test]
fn arrows_move_an_object_selected_on_the_canvas() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = import_square(&s);
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    let start = object_centre(&s, a);
    let view = known_view(&mut h, start);
    let at = view.mm_to_screen(start);
    h.hover_at(at);
    h.run_plan();
    common::click_at(&mut h, at);
    assert_eq!(selection(&s), [a]);
    press(&mut h, Modifiers::NONE, egui::Key::ArrowLeft);
    assert!((object_centre(&s, a) - start + kurbo::Vec2::new(1.0, 0.0)).hypot() < 1e-9);
}

#[test]
fn cmd_a_selects_all_visible_objects() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = import_square(&s);
    let b = square_at(&s, 60.0);
    let hidden = square_at(&s, 120.0);
    s.lock()
        .unwrap()
        .execute(
            "object.set_visible",
            json!({ "ids": [hidden], "visible": false }),
            Origin::User,
        )
        .unwrap();
    select(&s, &[]);
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    press(&mut h, Modifiers::COMMAND, egui::Key::A);
    assert_eq!(selection(&s), [a, b]);
}

#[test]
fn a_frame_on_the_empty_canvas_selects_what_lies_fully_inside() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = import_square(&s);
    let b = square_at(&s, 60.0);
    let c = square_at(&s, 120.0);
    let f = |v: &Value, k: &str| v[k].as_f64().unwrap();
    let (ba, bb, bc) = (bounds(&s, a), bounds(&s, b), bounds(&s, c));
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    let view = known_view(&mut h, kurbo::Point::new(f(&bb, "x0"), f(&bb, "y0")));
    let pt = |x: f64, y: f64| view.mm_to_screen(kurbo::Point::new(x, y));
    // From above-left of a to past the middle of b: a is fully inside, b
    // only touched.
    let (top, bottom) = (f(&ba, "y0") - 5.0, f(&ba, "y1") + 5.0);
    drag(
        &mut h,
        pt(f(&ba, "x0") - 5.0, top),
        pt((f(&bb, "x0") + f(&bb, "x1")) / 2.0, bottom),
    );
    assert_eq!(selection(&s), [a]);
    assert!(app(&h).ui.prepare.drag.is_none());
    // Shift flips c in, and out again.
    let around_c = (pt(f(&bc, "x0") - 2.0, top), pt(f(&bc, "x1") + 2.0, bottom));
    for want in [vec![a, c], vec![a]] {
        h.event(Event::ModifiersChanged(Modifiers::SHIFT));
        drag(&mut h, around_c.0, around_c.1);
        h.event(Event::ModifiersChanged(Modifiers::NONE));
        h.run_plan();
        assert_eq!(selection(&s), want);
    }
    // Without Shift the frame replaces the selection.
    drag(&mut h, around_c.0, around_c.1);
    assert_eq!(selection(&s), [c]);
    // A frame with nothing inside clears it.
    drag(
        &mut h,
        pt(f(&bc, "x1") + 10.0, top),
        pt(f(&bc, "x1") + 30.0, bottom),
    );
    assert!(selection(&s).is_empty());
}

#[test]
fn drag_scale_of_a_linked_copy_previews_every_member() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = import_square(&s);
    let all = linked_copies(&s, a, 1);
    let b = all[1];
    select(&s, &[a]);
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    let f = |v: &Value, k: &str| v[k].as_f64().unwrap();
    let ba = bounds(&s, a);
    let view = known_view(&mut h, kurbo::Point::new(f(&ba, "x1"), f(&ba, "y1")));
    let cb = object_centre(&s, b);
    let bb = bounds(&s, b);
    // Bottom-right handle of a out by 25 mm along the diagonal: x1.5.
    let from = view.mm_to_screen(kurbo::Point::new(f(&ba, "x1"), f(&ba, "y1")));
    let to = from + Vec2::new(50.0, 50.0);
    h.hover_at(from);
    h.run_plan();
    h.drag_at(from);
    h.run_plan();
    for t in [0.5, 1.0] {
        h.hover_at(from + (to - from) * t);
        h.run_plan();
    }
    let grow = |x: f64, c: f64| c + (x - c) * 1.5;
    let want = view.rect_to_screen(kurbo::Rect::new(
        grow(f(&bb, "x0"), cb.x),
        grow(f(&bb, "y0"), cb.y),
        grow(f(&bb, "x1"), cb.x),
        grow(f(&bb, "y1"), cb.y),
    ));
    assert!(
        !object_paths(&h, want).is_empty(),
        "the linked copy grows about its own centre in the preview"
    );
    h.drop_at(to);
    h.run_plan();
    // The engine agrees with the preview.
    let got = screen_bounds(&h, &s, b);
    assert!((got.min - want.min).length() < 1.0 && (got.max - want.max).length() < 1.0);
}

#[test]
fn rotate_and_mirror_turn_a_multi_selection_as_a_group_or_each_object() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = import_square(&s);
    let b = square_at(&s, 60.0);
    select(&s, &[a, b]);
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    h.get_by_role_and_label(Role::Tab, "Layout").click();
    h.run_plan();
    let (ca, cb) = (object_centre(&s, a), object_centre(&s, b));
    // Group by default: half a turn swaps the two centres.
    let rotate = |h: &mut AppHarness, degrees: f64| {
        open_panel(h, "Rotate...");
        values(h).set("object.rotate", "degrees", degrees);
        click_ok(h);
    };
    rotate(&mut h, 180.0);
    assert!((object_centre(&s, a) - cb).hypot() < 1e-5, "group turn");
    // Both Mirror directions are pinned by default: one click each.
    let mirror = |h: &mut AppHarness, item: &str| {
        h.get_by_role_and_label(Role::Button, item).click();
        h.run_plan();
    };
    mirror(&mut h, "Mirror horizontally");
    assert!((object_centre(&s, a) - ca).hypot() < 1e-5, "group mirror");
    // Each object: the centres stay.
    h.get_by_label("Each object").click();
    h.run_plan();
    let (ca, cb) = (object_centre(&s, a), object_centre(&s, b));
    rotate(&mut h, 90.0);
    mirror(&mut h, "Mirror vertically");
    assert_eq!((object_centre(&s, a), object_centre(&s, b)), (ca, cb));
    let rot = |id: u64| {
        s.lock()
            .unwrap()
            .doc()
            .document
            .get(ObjectId(id))
            .unwrap()
            .transform
    };
    assert!(rot(a).mirror == rot(b).mirror);
    // One object: the switch is off, it has nothing to choose.
    select(&s, &[a]);
    h.run_plan();
    assert!(disabled(&h, "Each object"));
}

#[test]
fn typed_size_of_a_multi_selection_sizes_the_common_box() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = import_square(&s);
    let b = square_at(&s, 60.0);
    select(&s, &[a, b]);
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    h.get_by_role_and_label(Role::Tab, "Layout").click();
    h.run_plan();
    let f = |v: &Value, k: &str| v[k].as_f64().unwrap();
    // 110 mm wide (two 50 mm squares, 10 mm apart): to 220 mm.
    type_into(&mut h, "Width (mm)", "220");
    let (na, nb) = (bounds(&s, a), bounds(&s, b));
    let width = f(&nb, "x1") - f(&na, "x0");
    assert!((width - 220.0).abs() < 1e-3, "common width {width}");
    // The gap grows with the group: the layout stays.
    assert!(
        (f(&nb, "x0") - f(&na, "x1") - 20.0).abs() < 1e-3,
        "{na} {nb}"
    );
}

#[test]
fn typed_percent_of_a_multi_selection_scales_the_group() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = import_square(&s);
    let b = square_at(&s, 60.0);
    select(&s, &[a, b]);
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    h.get_by_role_and_label(Role::Tab, "Layout").click();
    h.run_plan();
    let f = |v: &Value, k: &str| v[k].as_f64().unwrap();
    let oa = bounds(&s, a);
    let before = undo_len(&s);
    // The ribbon sends group: true for several objects. 110 mm wide at
    // 50 %: 55 mm, the gap shrinks with it, one undo step.
    type_into(&mut h, "Scale (%)", "50");
    assert_eq!(undo_len(&s), before + 1);
    let (na, nb) = (bounds(&s, a), bounds(&s, b));
    let width = f(&nb, "x1") - f(&na, "x0");
    assert!((width - 55.0).abs() < 1e-3, "common width {width}");
    assert!(
        (f(&nb, "x0") - f(&na, "x1") - 5.0).abs() < 1e-3,
        "{na} {nb}"
    );
    assert!(
        (f(&na, "x0") - f(&oa, "x0")).abs() < 1e-3 && (f(&na, "y0") - f(&oa, "y0")).abs() < 1e-3,
        "the group's top-left stays"
    );
}

#[test]
fn each_object_is_remembered_across_restarts() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = import_square(&s);
    let b = square_at(&s, 60.0);
    select(&s, &[a, b]);
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    h.get_by_role_and_label(Role::Tab, "Layout").click();
    h.run_plan();
    h.get_by_label("Each object").click();
    h.run_plan();
    assert!(
        s.lock().unwrap().prefs.rotate_each,
        "stored in the preferences"
    );
    drop(h);
    // A new window on the stored preferences starts with it on.
    let prefs = flatcraft_engine::prefs::Preferences::load(dir.path());
    assert!(prefs.rotate_each, "written to the file");
    let s2 = session(&dir);
    s2.lock().unwrap().prefs = prefs;
    let a = import_square(&s2);
    let b = square_at(&s2, 60.0);
    select(&s2, &[a, b]);
    let mut h = harness(&dir, s2.clone(), false);
    to_layout(&mut h);
    assert!(app(&h).ui.prepare.fields.each);
    h.get_by_role_and_label(Role::Tab, "Layout").click();
    h.run_plan();
    assert_eq!(
        h.get_by_label("Each object").accesskit_node().toggled(),
        Some(egui::accesskit::Toggled::True)
    );
    // Off again is stored too.
    h.get_by_label("Each object").click();
    h.run_plan();
    assert!(!flatcraft_engine::prefs::Preferences::load(dir.path()).rotate_each);
}

/// Every direction pinned: one click on each runs exactly its command,
/// one undo step with the same result as the command run directly.
#[test]
fn each_pinned_direction_runs_its_command_in_one_click() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = import_square(&s);
    let b = square_at(&s, 60.0);
    let c = square_at(&s, 200.0);
    for (id, dy) in [(b, 25.0), (c, 70.0)] {
        s.lock()
            .unwrap()
            .execute(
                "object.move",
                json!({ "ids": [id], "dy_mm": dy }),
                Origin::User,
            )
            .unwrap();
    }
    select(&s, &[a, b, c]);
    s.lock()
        .unwrap()
        .update_prefs(|p| {
            p.ribbon_pins = flatcraft::ui::tools::TOOLS
                .iter()
                .filter(|t| t.style == flatcraft::ui::tools::Style::Small)
                .map(|t| t.id.to_string())
                .collect();
        })
        .unwrap();
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    h.get_by_role_and_label(Role::Tab, "Layout").click();
    h.run_plan();
    let ids = json!([a, b, c]);
    let align = |mode: &str, to: &str| {
        (
            "arrange.align",
            json!({ "ids": ids, "mode": mode, "relative_to": to }),
        )
    };
    // The list shows the other option: a pin runs with its own.
    app_mut(&mut h).ui.prepare.fields.align_to_area = true;
    let cases = [
        (
            "Rotate -90",
            (
                "object.rotate",
                json!({ "ids": ids, "degrees": -90.0, "about": "group" }),
            ),
        ),
        (
            "Rotate +90",
            (
                "object.rotate",
                json!({ "ids": ids, "degrees": 90.0, "about": "group" }),
            ),
        ),
        (
            "Mirror horizontally",
            (
                "object.mirror",
                json!({ "ids": ids, "axis": "horizontal", "about": "group" }),
            ),
        ),
        (
            "Mirror vertically",
            (
                "object.mirror",
                json!({ "ids": ids, "axis": "vertical", "about": "group" }),
            ),
        ),
        ("Align left · selection", align("left", "selection")),
        ("Align centre · selection", align("hcenter", "selection")),
        ("Align right · selection", align("right", "selection")),
        ("Align top · selection", align("top", "selection")),
        ("Align middle · selection", align("vcenter", "selection")),
        ("Align bottom · selection", align("bottom", "selection")),
        ("Align left · cutting area", align("left", "cutting_area")),
        (
            "Align centre · cutting area",
            align("hcenter", "cutting_area"),
        ),
        ("Align right · cutting area", align("right", "cutting_area")),
        ("Align top · cutting area", align("top", "cutting_area")),
        (
            "Align middle · cutting area",
            align("vcenter", "cutting_area"),
        ),
        (
            "Align bottom · cutting area",
            align("bottom", "cutting_area"),
        ),
        (
            "Distribute horizontally",
            (
                "arrange.distribute",
                json!({ "ids": ids, "axis": "horizontal" }),
            ),
        ),
        (
            "Distribute vertically",
            (
                "arrange.distribute",
                json!({ "ids": ids, "axis": "vertical" }),
            ),
        ),
    ];
    for (label, (cmd, params)) in cases {
        let before = document_bytes(&s);
        let undo = undo_len(&s);
        h.get_by_role_and_label(Role::Button, label).click();
        h.run_plan();
        wait_for_workers(&mut h);
        assert_eq!(undo_len(&s), undo + 1, "{label}: one step");
        let clicked = document_bytes(&s);
        assert_ne!(clicked, before, "{label} changed something");
        let mut g = s.lock().unwrap();
        g.execute("edit.undo", json!({}), Origin::User).unwrap();
        g.execute(cmd, params, Origin::User).unwrap();
        drop(g);
        assert_eq!(document_bytes(&s), clicked, "{label} ran {cmd}");
        // Back to the staggered layout for the next one.
        s.lock()
            .unwrap()
            .execute("edit.undo", json!({}), Origin::User)
            .unwrap();
        h.run_plan();
    }
}

#[test]
fn escape_in_the_search_box_leaves_the_panel_open() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = import_square(&s);
    select(&s, &[a]);
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    open_panel(&mut h, "Move / Copy...");
    h.get_by_label("Search commands").click();
    h.run_plan();
    assert!(h.ctx.egui_wants_keyboard_input(), "search has the keys");
    let before = document_bytes(&s);
    h.key_press(egui::Key::Escape);
    h.run_plan();
    assert!(app(&h).ui.prepare.panel.is_some(), "the panel stays");
    assert!(!h.ctx.egui_wants_keyboard_input(), "search let go");
    assert_eq!(document_bytes(&s), before, "the selection stays too");
    // With no focus, Escape closes the panel.
    h.key_press(egui::Key::Escape);
    h.run_plan();
    assert!(app(&h).ui.prepare.panel.is_none());
}

#[test]
fn a_field_message_does_not_come_back_when_the_panel_opens_again() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = import_square(&s);
    select(&s, &[a]);
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    open_panel(&mut h, "Move / Copy...");
    h.get_by_label("X offset").click();
    h.run_plan();
    h.key_press_modifiers(Modifiers::COMMAND, egui::Key::A);
    h.run_plan();
    h.event(Event::Text("5+".into()));
    h.run_plan();
    h.key_press(egui::Key::Enter);
    h.run_plan();
    let msg = "Can't read '5+': something is missing after +. Press Esc to go back.";
    h.get_by_label(msg);
    h.get_by_role_and_label(Role::Button, &cancel_name())
        .click();
    h.run_plan();
    assert!(app(&h).ui.prepare.panel.is_none());
    open_panel(&mut h, "Move / Copy...");
    h.run_plan();
    assert!(h.query_by_label(msg).is_none(), "an old message is gone");
}

/// Ctrl+click as Windows and Linux report it (Ctrl and the command flag)
/// toggles a row; Cmd+Shift adds a range; a canvas click moves the start
/// of the range.
#[test]
fn objects_panel_ctrl_click_toggles_and_cmd_shift_adds_a_range() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let ids: Vec<u64> = (0..4).map(|i| square_at(&s, 60.0 * i as f64)).collect();
    let (a, b, c, d) = (ids[0], ids[1], ids[2], ids[3]);
    select(&s, &[]);
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    let row = |h: &mut AppHarness, i: usize, m: Modifiers| {
        h.get_all_by_role_and_label(Role::Button, "square")
            .nth(i)
            .unwrap()
            .click_modifiers(m);
        h.run_plan();
    };
    let ctrl = Modifiers {
        ctrl: true,
        command: true,
        ..Modifiers::NONE
    };
    row(&mut h, 0, Modifiers::NONE);
    row(&mut h, 3, ctrl);
    assert_eq!(selection(&s), [a, d]);
    row(&mut h, 3, ctrl);
    assert_eq!(selection(&s), [a]);
    // From the anchor (d, the last Ctrl+click) up to c, added.
    row(&mut h, 2, Modifiers::COMMAND | Modifiers::SHIFT);
    assert_eq!(selection(&s), [a, c, d]);
    // A click on b on the canvas makes b the start of the next range.
    let bb = bounds(&s, b);
    let f = |k: &str| bb[k].as_f64().unwrap();
    let view = known_view(&mut h, kurbo::Point::new(f("x0"), f("y0")));
    let p = view.mm_to_screen(kurbo::Point::new(
        (f("x0") + f("x1")) / 2.0,
        (f("y0") + f("y1")) / 2.0,
    ));
    h.hover_at(p);
    h.run_plan();
    common::click_at(&mut h, p);
    assert_eq!(selection(&s), [b]);
    row(&mut h, 3, Modifiers::SHIFT);
    assert_eq!(selection(&s), [b, c, d]);
}

/// A selected hidden object shows a dashed box without handles, and a
/// drag on its handles or inside its box changes nothing.
#[test]
fn a_hidden_selection_has_no_handles_and_does_not_drag() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = import_square(&s);
    s.lock()
        .unwrap()
        .execute(
            "object.set_visible",
            json!({ "ids": [a], "visible": false }),
            Origin::User,
        )
        .unwrap();
    select(&s, &[a]);
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    let f = |v: &Value, k: &str| v[k].as_f64().unwrap();
    let b = bounds(&s, a);
    let view = known_view(&mut h, kurbo::Point::new(f(&b, "x0"), f(&b, "y0")));
    let snap = {
        let ctx = h.ctx.clone();
        flatcraft::ui::prepare::snapshot(app_mut(&mut h), &ctx)
    };
    assert_eq!(
        flatcraft::ui::canvas::selection_look(&snap),
        flatcraft::ui::canvas::SelectionLook::Hidden
    );
    let pt = |x: f64, y: f64| view.mm_to_screen(kurbo::Point::new(x, y));
    // Drawn dashed: short pieces along the box's top edge, no long line.
    let top = pt(f(&b, "x0"), f(&b, "y0")).y - 1.0;
    // output: the painted shapes are drawn again on every frame
    let edge: Vec<f32> = common::painted(&h)
        .into_iter()
        .filter_map(|s| match s {
            Shape::LineSegment { points, .. }
                if (points[0].y - top).abs() < 0.5 && (points[1].y - top).abs() < 0.5 =>
            {
                Some(points[0].distance(points[1]))
            }
            _ => None,
        })
        .collect();
    assert!(edge.len() > 3, "a dashed top edge: {edge:?}");
    assert!(edge.iter().all(|l| *l <= 5.01), "dashes only: {edge:?}");
    // Its card says why it has no handles and what to do.
    h.ctx
        .global_style_mut(|st| st.interaction.tooltip_delay = 0.0);
    let inside = pt(f(&b, "x0") + 5.0, f(&b, "y0") + 5.0);
    h.hover_at(inside);
    h.run_plan();
    h.run_plan();
    assert!(
        h.query_by_label_contains(&flatcraft::ui::groups::full(
            flatcraft::ui::canvas::HIDDEN_CARD
        ))
        .is_some(),
        "the hidden box's card"
    );
    let (before, undo) = (bounds(&s, a), common::undo_len(&s));
    // The bottom-right corner handle, outwards.
    let corner = pt(f(&b, "x1"), f(&b, "y1"));
    drag(&mut h, corner, corner + Vec2::new(40.0, 40.0));
    // Inside the box.
    let middle = pt(
        (f(&b, "x0") + f(&b, "x1")) / 2.0,
        (f(&b, "y0") + f(&b, "y1")) / 2.0,
    );
    drag(&mut h, middle, middle + Vec2::new(30.0, 0.0));
    assert_eq!(bounds(&s, a), before);
    assert_eq!(common::undo_len(&s), undo);
    // Shown again, it has its handles.
    s.lock()
        .unwrap()
        .execute(
            "object.set_visible",
            json!({ "ids": [a], "visible": true }),
            Origin::User,
        )
        .unwrap();
    select(&s, &[a]);
    h.run_plan();
    let snap = {
        let ctx = h.ctx.clone();
        flatcraft::ui::prepare::snapshot(app_mut(&mut h), &ctx)
    };
    assert_eq!(
        flatcraft::ui::canvas::selection_look(&snap),
        flatcraft::ui::canvas::SelectionLook::Handles
    );
}

/// A shown object over the box of a hidden selection is what the pointer
/// is on: its hover has no hidden card. With that object hidden too, the
/// same spot shows the card.
#[test]
fn a_shown_object_over_a_hidden_box_has_no_hidden_card() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = import_square(&s);
    let b = import_square(&s);
    let exec = |cmd: &str, params: Value| {
        s.lock()
            .unwrap()
            .execute(cmd, params, Origin::User)
            .unwrap();
    };
    let f = |v: &Value, k: &str| v[k].as_f64().unwrap();
    let centre = |id: u64| {
        let v = bounds(&s, id);
        (
            (f(&v, "x0") + f(&v, "x1")) / 2.0,
            (f(&v, "y0") + f(&v, "y1")) / 2.0,
        )
    };
    // b right over a, then a hidden and selected.
    let ((ax, ay), (bx, by)) = (centre(a), centre(b));
    exec(
        "object.move",
        json!({ "ids": [b], "dx_mm": ax - bx, "dy_mm": ay - by }),
    );
    exec(
        "object.set_visible",
        json!({ "ids": [a], "visible": false }),
    );
    select(&s, &[a]);
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    let ab = bounds(&s, a);
    let view = known_view(&mut h, kurbo::Point::new(f(&ab, "x0"), f(&ab, "y0")));
    h.ctx
        .global_style_mut(|st| st.interaction.tooltip_delay = 0.0);
    let middle = view.mm_to_screen(kurbo::Point::new(ax, ay));
    let hidden_card = |h: &mut AppHarness| {
        h.hover_at(middle);
        h.run_plan();
        h.run_plan();
        h.query_by_label_contains(&flatcraft::ui::groups::full(
            flatcraft::ui::canvas::HIDDEN_CARD,
        ))
        .is_some()
    };
    assert!(!hidden_card(&mut h), "the shown object is on top");
    exec(
        "object.set_visible",
        json!({ "ids": [b], "visible": false }),
    );
    select(&s, &[a]);
    h.run_plan();
    assert!(hidden_card(&mut h), "nothing shown over the box");
}
