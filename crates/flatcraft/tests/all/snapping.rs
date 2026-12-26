//! Snapping on the canvas: a moved selection snaps to the grid, other
//! objects, the mat edges and equal gaps; the held key places freely; a
//! rotate drag and a nudge never snap.
//!
//! `a_nudge_does_not_snap`, `a_rotate_drag_does_not_snap` and
//! `snapping_off_moves_by_the_pointer` are guards: they hold without
//! snapping too, and keep it from reaching where it must not.

use crate::common;
use common::RunPlan;

#[cfg(target_os = "macos")]
use common::prepare::selection;
use common::prepare::{linked_copies, select, width};
use common::{
    AppHarness, app, app_mut, harness, harness_sized, import_square, painted, painted_texts,
    session, snapping_on, to_layout,
};
use egui::accesskit::Role;
use egui::{Modifiers, Pos2, Vec2};
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use flatcraft::ui::canvas::CanvasView;
use flatcraft_core::document::ObjectId;
use flatcraft_engine::session::Origin;
use flatcraft_engine::snapping::Targets;
use flatcraft_mcp::SharedSession;
use serde_json::{Value, json};

/// The placed box of an object, as `document.state` reports it.
fn bounds(s: &SharedSession, id: u64) -> kurbo::Rect {
    let st = s
        .lock()
        .unwrap()
        .execute("document.state", json!({}), Origin::User)
        .unwrap();
    let o: &Value = st["objects"]
        .as_array()
        .unwrap()
        .iter()
        .find(|o| o["id"] == id)
        .unwrap();
    let b = &o["bounds_mm"];
    let f = |k: &str| b[k].as_f64().unwrap();
    kurbo::Rect::new(f("x0"), f("y0"), f("x1"), f("y1"))
}

fn run(s: &SharedSession, id: &str, params: Value) {
    s.lock().unwrap().execute(id, params, Origin::User).unwrap();
}

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-3
}

/// Prepare on the Layout tab, with 1 mm = 2 pt and `mm` at the canvas
/// centre.
fn rig(dir: &tempfile::TempDir, s: SharedSession, mm: kurbo::Point) -> (AppHarness, CanvasView) {
    // Wide enough for the Snap switch.
    let mut h = harness_sized(dir, s, [1440.0, 900.0], 4, |a| a);
    to_layout(&mut h);
    h.get_by_role_and_label(Role::Tab, "Layout").click();
    h.run_plan();
    let rect = app(&h).ui.prepare.canvas_rect;
    let view = CanvasView {
        offset: rect.center().to_vec2() - Vec2::new(mm.x as f32, mm.y as f32) * 2.0,
        px_per_mm: 2.0,
    };
    let p = &mut app_mut(&mut h).ui.prepare;
    p.view = view;
    p.fit_pending = false;
    h.run_plan();
    (h, view)
}

/// One square, 50 mm at 20,20, and the rig around its centre.
fn square(dir: &tempfile::TempDir) -> (SharedSession, u64, AppHarness, CanvasView) {
    let s = session(dir);
    let id = import_square(&s);
    let (h, v) = rig(dir, s.clone(), kurbo::Point::new(45.0, 45.0));
    (s, id, h, v)
}

/// Presses at `from` and moves to `to` in steps, one frame each; the
/// button stays down.
fn drag_to(h: &mut AppHarness, from: Pos2, to: Pos2) {
    h.hover_at(from);
    h.run_plan();
    h.drag_at(from);
    h.run_plan();
    for t in [0.25, 0.5, 0.75, 1.0] {
        h.hover_at(from + (to - from) * t);
        h.run_plan();
    }
}

fn drop_at(h: &mut AppHarness, to: Pos2) {
    h.drop_at(to);
    h.run_plan();
}

/// A whole drag with `modifiers` held from start to end.
fn drag(h: &mut AppHarness, from: Pos2, to: Pos2, modifiers: Modifiers) {
    h.event(egui::Event::ModifiersChanged(modifiers));
    drag_to(h, from, to);
    drop_at(h, to);
    h.event(egui::Event::ModifiersChanged(Modifiers::NONE));
    h.run_plan();
}

fn mm(v: &CanvasView, x: f64, y: f64) -> Pos2 {
    v.mm_to_screen(kurbo::Point::new(x, y))
}

/// Only these targets, snapping on.
fn only(h: &mut AppHarness, t: Targets) {
    snapping_on(h);
    app_mut(h).ui.prepare.snapping.targets = t;
    h.run_plan();
}

const NONE: Targets = Targets {
    grid: false,
    object_centres: false,
    object_edges: false,
    mat_edges: false,
    equal_spacing: false,
    matching_sizes: false,
};

/// Another square, moved by dx, dy from 20,20.
fn square_moved(s: &SharedSession, dx: f64, dy: f64) -> u64 {
    let id = import_square(s);
    run(
        s,
        "object.move",
        json!({ "ids": [id], "dx_mm": dx, "dy_mm": dy }),
    );
    id
}

/// The rig at `px_per_mm` around `at`.
fn set_zoom(h: &mut AppHarness, px_per_mm: f32, at: kurbo::Point) -> CanvasView {
    let rect = app(h).ui.prepare.canvas_rect;
    let view = CanvasView {
        offset: rect.center().to_vec2() - Vec2::new(at.x as f32, at.y as f32) * px_per_mm,
        px_per_mm,
    };
    let p = &mut app_mut(h).ui.prepare;
    p.view = view;
    p.fit_pending = false;
    h.run_plan();
    view
}

fn set_keep(h: &mut AppHarness, on: bool) {
    app_mut(h).ui.prepare.fields.keep_aspect = on;
    h.run_plan();
}

fn cmd() -> Modifiers {
    if cfg!(target_os = "macos") {
        Modifiers::MAC_CMD | Modifiers::COMMAND
    } else {
        Modifiers::CTRL | Modifiers::COMMAND
    }
}

/// The key that places freely: Control on macOS, Ctrl elsewhere.
fn suspend() -> Modifiers {
    if cfg!(target_os = "macos") {
        Modifiers::CTRL
    } else {
        Modifiers::CTRL | Modifiers::COMMAND
    }
}

#[test]
fn a_move_snaps_the_left_edge_to_the_grid() {
    let dir = tempfile::tempdir().unwrap();
    let (s, id, mut h, v) = square(&dir);
    snapping_on(&mut h);
    // +21.5 mm: left 41.5 -> 40, right 91.5 -> 90.
    drag(
        &mut h,
        mm(&v, 45.0, 45.0),
        mm(&v, 66.5, 45.0),
        Modifiers::NONE,
    );
    let b = bounds(&s, id);
    assert!(near(b.x0, 40.0) && near(b.y0, 20.0), "{b:?}");
}

#[test]
fn snapping_off_moves_by_the_pointer() {
    let dir = tempfile::tempdir().unwrap();
    let (s, id, mut h, v) = square(&dir); // the test session has snapping off
    drag(
        &mut h,
        mm(&v, 45.0, 45.0),
        mm(&v, 66.5, 45.0),
        Modifiers::NONE,
    );
    assert!(near(bounds(&s, id).x0, 41.5));
}

#[test]
fn the_held_key_places_freely_and_letting_go_snaps_again() {
    let dir = tempfile::tempdir().unwrap();
    let (s, id, mut h, v) = square(&dir);
    snapping_on(&mut h);
    drag(&mut h, mm(&v, 45.0, 45.0), mm(&v, 66.5, 45.0), suspend());
    assert!(near(bounds(&s, id).x0, 41.5));
    // Now from 41.5: press without the key, hold it mid-drag, let go before the drop.
    drag_to(&mut h, mm(&v, 66.5, 45.0), mm(&v, 68.5, 45.0));
    h.event(egui::Event::ModifiersChanged(suspend()));
    h.hover_at(mm(&v, 86.5, 45.0));
    h.run_plan();
    assert!(
        app(&h).ui.prepare.snap_matches.is_empty(),
        "held: nothing snaps"
    );
    h.event(egui::Event::ModifiersChanged(Modifiers::NONE));
    h.run_plan();
    drop_at(&mut h, mm(&v, 86.5, 45.0));
    assert!(
        near(bounds(&s, id).x0, 60.0),
        "41.5 + 20 = 61.5 snaps to 60: {:?}",
        bounds(&s, id)
    );
}

#[test]
fn the_drop_sends_what_the_preview_shows() {
    let dir = tempfile::tempdir().unwrap();
    let (s, id, mut h, v) = square(&dir);
    snapping_on(&mut h);
    drag_to(&mut h, mm(&v, 45.0, 45.0), mm(&v, 66.5, 45.0));
    let ctx = h.ctx.clone();
    let snap = flatcraft::ui::prepare::snapshot(app_mut(&mut h), &ctx);
    let shown = flatcraft::ui::canvas::live_box(&snap, &app(&h).ui.prepare).unwrap();
    drop_at(&mut h, mm(&v, 66.5, 45.0));
    assert!(near(bounds(&s, id).x0, shown.x0) && near(shown.x0, 40.0));
}

#[test]
fn the_matches_and_the_cache_go_when_the_drag_ends() {
    let dir = tempfile::tempdir().unwrap();
    let (_s, _id, mut h, v) = square(&dir);
    snapping_on(&mut h);
    drag_to(&mut h, mm(&v, 45.0, 45.0), mm(&v, 66.5, 45.0));
    assert!(!app(&h).ui.prepare.snap_matches.is_empty(), "it snaps");
    assert!(
        app(&h).ui.prepare.snap_cache.is_some(),
        "built once per drag"
    );
    drop_at(&mut h, mm(&v, 66.5, 45.0));
    h.run_plan();
    assert!(app(&h).ui.prepare.snap_matches.is_empty());
    assert!(app(&h).ui.prepare.snap_cache.is_none());
}

#[test]
fn grid_does_not_pull_when_zoomed_far_out() {
    let dir = tempfile::tempdir().unwrap();
    let (s, id, mut h, _) = square(&dir);
    only(&mut h, Targets { grid: true, ..NONE }); // the mat edges would catch y at 16 mm reach
    let v = set_zoom(&mut h, 0.5, kurbo::Point::new(45.0, 45.0)); // 10 mm = 5 px, under 2 x 8 px
    drag(
        &mut h,
        mm(&v, 45.0, 45.0),
        mm(&v, 66.5, 45.0),
        Modifiers::NONE,
    );
    assert!(near(bounds(&s, id).x0, 41.5), "{:?}", bounds(&s, id));
}

#[test]
fn a_hidden_grid_does_not_pull() {
    let dir = tempfile::tempdir().unwrap();
    let (s, id, mut h, v) = square(&dir);
    snapping_on(&mut h);
    app_mut(&mut h).ui.prepare.show_grid = false;
    drag(
        &mut h,
        mm(&v, 45.0, 45.0),
        mm(&v, 66.5, 45.0),
        Modifiers::NONE,
    );
    assert!(near(bounds(&s, id).x0, 41.5));
}

#[test]
fn a_move_lines_up_with_another_objects_edge() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let _a = import_square(&s); // 20..70
    let b = square_moved(&s, 100.0, 0.0); // 120..170
    let (mut h, v) = rig(&dir, s.clone(), kurbo::Point::new(100.0, 45.0));
    only(
        &mut h,
        Targets {
            object_edges: true,
            ..NONE
        },
    );
    // B left to 71.5: snaps to A's right edge, 70.
    drag(
        &mut h,
        mm(&v, 145.0, 45.0),
        mm(&v, 96.5, 45.0),
        Modifiers::NONE,
    );
    assert!(near(bounds(&s, b).x0, 70.0), "{:?}", bounds(&s, b));
}

#[test]
fn a_dragged_member_snaps_to_its_sibling() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = import_square(&s);
    let b = square_moved(&s, 100.0, 0.0);
    run(&s, "object.group", json!({ "ids": [a, b] }));
    let (mut h, v) = rig(&dir, s.clone(), kurbo::Point::new(100.0, 45.0));
    only(
        &mut h,
        Targets {
            object_edges: true,
            ..NONE
        },
    );
    // Cmd at the press picks B alone; Cmd goes up after the drag starts.
    h.event(egui::Event::ModifiersChanged(cmd()));
    h.hover_at(mm(&v, 145.0, 45.0));
    h.run_plan();
    h.drag_at(mm(&v, 145.0, 45.0));
    h.run_plan();
    h.hover_at(mm(&v, 135.0, 45.0));
    h.run_plan();
    h.event(egui::Event::ModifiersChanged(Modifiers::NONE));
    h.hover_at(mm(&v, 96.5, 45.0));
    h.run_plan();
    drop_at(&mut h, mm(&v, 96.5, 45.0));
    assert!(near(bounds(&s, b).x0, 70.0), "{:?}", bounds(&s, b));
    assert!(near(bounds(&s, a).x0, 20.0), "A stays");
}

#[test]
fn a_rotated_neighbour_spaces_by_its_turned_box() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let _a = import_square(&s); // 20..70
    let mid = square_moved(&s, 100.0, 0.0); // 120..170
    let _c = square_moved(&s, 200.0, 0.0); // 220..270
    run(
        &s,
        "object.rotate",
        json!({ "ids": [mid], "degrees": 45.0 }),
    );
    let m = bounds(&s, mid); // the turned box, about 109.6..180.4
    let g = m.x0 - 70.0;
    assert!(
        (g - (220.0 - m.x1)).abs() < 1e-6,
        "equal gaps on both sides"
    );
    let d = square_moved(&s, 330.0, 0.0); // 350..400
    let (mut h, v) = rig(&dir, s.clone(), kurbo::Point::new(220.0, 45.0));
    only(
        &mut h,
        Targets {
            equal_spacing: true,
            ..NONE
        },
    );
    let want = 270.0 + g;
    // Drag D so its left edge is 1.5 mm past the equal spot.
    let dx = want + 1.5 - 350.0;
    drag(
        &mut h,
        mm(&v, 375.0, 45.0),
        mm(&v, 375.0 + dx, 45.0),
        Modifiers::NONE,
    );
    assert!(
        near(bounds(&s, d).x0, want),
        "{:?} want {want}",
        bounds(&s, d)
    );
}

#[test]
fn a_rotate_drag_does_not_snap() {
    // The same rotate-zone drag, once with snapping off and once on: the same angle.
    let angle = |on: bool| {
        let dir = tempfile::tempdir().unwrap();
        let (s, id, mut h, v) = square(&dir);
        if on {
            snapping_on(&mut h);
        }
        drag(
            &mut h,
            mm(&v, 73.0, 17.0),
            mm(&v, 90.0, 40.0),
            Modifiers::NONE,
        );
        s.lock()
            .unwrap()
            .doc()
            .document
            .get(ObjectId(id))
            .unwrap()
            .transform
            .rotation_deg
    };
    let (off, on) = (angle(false), angle(true));
    assert!(off.abs() > 1.0, "it turned: {off}");
    assert!((off - on).abs() < 1e-9, "{off} vs {on}");
}

#[test]
fn a_nudge_does_not_snap() {
    let dir = tempfile::tempdir().unwrap();
    let (s, id, mut h, _v) = square(&dir);
    run(&s, "object.move", json!({ "ids": [id], "dx_mm": 21.5 })); // x0 41.5
    select(&s, &[id]);
    snapping_on(&mut h);
    h.key_press(egui::Key::ArrowLeft);
    h.run_plan();
    assert!(near(bounds(&s, id).x0, 40.5), "{:?}", bounds(&s, id));
}

/// A test pattern and a square (20..70 across) in the window, fitted, and
/// the snapshot of it. The square sits below the pattern's page.
fn pattern_and_square(
    dir: &tempfile::TempDir,
) -> (AppHarness, flatcraft::ui::prepare::Snapshot, u64, u64) {
    let s = session(dir);
    let pattern = s
        .lock()
        .unwrap()
        .execute("tools.test_patterns", json!({}), Origin::User)
        .unwrap()["id"]
        .as_u64()
        .unwrap();
    let square = import_square(&s);
    run(
        &s,
        "object.move",
        json!({ "ids": [square], "dx_mm": 0.0, "dy_mm": 200.0 }),
    );
    let mut h = harness(dir, s, false);
    to_layout(&mut h);
    common::wait_for_workers(&mut h);
    let ctx = h.ctx.clone();
    let snap = flatcraft::ui::prepare::snapshot(app_mut(&mut h), &ctx);
    (h, snap, pattern, square)
}

/// The snap offset of a move of `ids` by `by`, snapping on with only
/// `targets` and a 2 px reach.
fn move_offset(
    h: &AppHarness,
    snap: &flatcraft::ui::prepare::Snapshot,
    ids: &[u64],
    by: kurbo::Vec2,
    targets: Targets,
) -> (kurbo::Vec2, f64) {
    use flatcraft::ui::prepare::Drag;
    let mut st = app(h).ui.prepare.clone();
    st.snapping.on = true;
    st.snapping.targets = targets;
    st.snapping.distance_px = 2.0;
    let start = kurbo::Point::new(0.0, 0.0);
    st.drag = Some(Drag::Move {
        doc_id: snap.doc_id,
        ids: ids.to_vec(),
        start,
        current: start + by,
        offset: kurbo::Vec2::ZERO,
        shapes: None,
        join: Default::default(),
    });
    flatcraft::ui::canvas_snap::snap_move_drag(snap, &mut st, Modifiers::NONE);
    let Some(Drag::Move { offset, .. }) = st.drag else {
        unreachable!()
    };
    (offset, 2.0 / f64::from(st.view.px_per_mm))
}

#[test]
fn a_lone_test_pattern_moves_by_its_page() {
    let dir = tempfile::tempdir().unwrap();
    let (h, snap, pattern, _square) = pattern_and_square(&dir);
    let o = snap.object(pattern).unwrap();
    let (page, geometry) = (o.page.unwrap(), o.bounds().unwrap());
    // The page's left edge to 0.5 mm right of the square's right edge (70).
    let by = kurbo::Vec2::new(70.5 - page.x0, 0.0);
    let edges = Targets {
        object_edges: true,
        ..NONE
    };
    let (offset, reach) = move_offset(&h, &snap, &[pattern], by, edges);
    assert!(
        (geometry.x0 + by.x - 70.0).abs() > reach + 1e-6,
        "the tests' own box would not reach: {page:?} {geometry:?} {reach}"
    );
    assert!(near(offset.x, -0.5), "{offset:?}");
}

#[test]
fn a_test_pattern_is_lined_up_with_by_its_page() {
    let dir = tempfile::tempdir().unwrap();
    let (h, snap, pattern, square) = pattern_and_square(&dir);
    let o = snap.object(pattern).unwrap();
    let (page, geometry) = (o.page.unwrap(), o.bounds().unwrap());
    // The square's left edge (20) to 0.5 mm left of the page's right edge.
    let by = kurbo::Vec2::new(page.x1 - 0.5 - 20.0, 0.0);
    let edges = Targets {
        object_edges: true,
        ..NONE
    };
    let (offset, reach) = move_offset(&h, &snap, &[square], by, edges);
    assert!(
        (page.x1 - geometry.x1).abs() > reach + 1e-6,
        "the tests' own box would not reach: {page:?} {geometry:?} {reach}"
    );
    assert!(near(offset.x, 0.5), "{offset:?}");
}

#[test]
fn a_resize_builds_its_own_targets_without_the_linked_copies() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let other = square_moved(&s, 0.0, 100.0);
    let ids = linked_copies(&s, import_square(&s), 2);
    let mut h = harness(&dir, s, false);
    to_layout(&mut h);
    common::wait_for_workers(&mut h);
    let ctx = h.ctx.clone();
    let snap = flatcraft::ui::prepare::snapshot(app_mut(&mut h), &ctx);
    let mut st = app(&h).ui.prepare.clone();
    let has = |c: &flatcraft::ui::canvas_snap::SnapCache, id: u64| {
        c.index.candidates().iter().any(|k| k.id == id)
    };
    let dragged = [ids[0]];
    use flatcraft::ui::canvas_snap::index;
    let moved = index(&snap, &mut st, &dragged, false);
    assert!(has(&moved, ids[1]) && has(&moved, ids[2]) && has(&moved, other));
    assert!(
        std::sync::Arc::ptr_eq(&moved, &index(&snap, &mut st, &dragged, false)),
        "built once"
    );
    let resized = index(&snap, &mut st, &dragged, true);
    assert!(
        !has(&resized, ids[1]) && !has(&resized, ids[2]),
        "they scale too"
    );
    assert!(has(&resized, other));
}

#[test]
fn a_drag_that_picks_keeps_the_targets_of_its_first_frame() {
    let dir = tempfile::tempdir().unwrap();
    let (s, _id, mut h, v) = square(&dir);
    common::select_none(&s);
    snapping_on(&mut h);
    // The press picks the square (`object.select`), then the drag goes on.
    // A selection is no change of the document: the revision stays.
    let from = mm(&v, 45.0, 45.0);
    h.hover_at(from);
    h.run_plan();
    h.drag_at(from);
    h.run_plan();
    let mut seen: Vec<std::sync::Arc<flatcraft::ui::canvas_snap::SnapCache>> = Vec::new();
    for t in [0.25, 0.5, 0.75, 1.0] {
        h.hover_at(from + Vec2::new(43.0, 0.0) * t);
        h.run_plan();
        seen.extend(app(&h).ui.prepare.snap_cache.clone());
    }
    assert_eq!(seen.len(), 4, "a cache on every frame of the drag");
    assert!(
        seen.iter().all(|c| std::sync::Arc::ptr_eq(c, &seen[0])),
        "built once: {:?}",
        seen.iter().map(|c| c.doc_rev).collect::<Vec<_>>()
    );
    drop_at(&mut h, from + Vec2::new(43.0, 0.0));
}

#[test]
fn what_lies_under_the_rulers_is_not_on_screen() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let dragged = import_square(&s); // 20..70
    let under = square_moved(&s, 100.0, 0.0); // 120..170
    let (mut h, _) = rig(&dir, s, kurbo::Point::new(45.0, 45.0));
    let ctx = h.ctx.clone();
    let snap = flatcraft::ui::prepare::snapshot(app_mut(&mut h), &ctx);
    let mut st = app(&h).ui.prepare.clone();
    // 1 mm = 0.1 pt, the second square's 50 mm in the ruler's 18 pt strip.
    let rect = st.canvas_rect;
    st.view = CanvasView {
        offset: rect.min.to_vec2() + Vec2::new(1.0 - 12.0, 0.0),
        px_per_mm: 0.1,
    };
    let has = |st: &mut flatcraft::ui::prepare::PrepareState| {
        st.snap_cache = None;
        flatcraft::ui::canvas_snap::index(&snap, st, &[dragged], false)
            .index
            .candidates()
            .iter()
            .any(|c| c.id == under)
    };
    assert!(!has(&mut st), "under the ruler");
    st.show_rulers = false;
    assert!(has(&mut st), "no ruler: on screen");
}

#[test]
fn a_corner_resize_snaps_its_moving_edges() {
    let dir = tempfile::tempdir().unwrap();
    let (s, id, mut h, v) = square(&dir);
    snapping_on(&mut h);
    set_keep(&mut h, false);
    // Bottom-right corner from 70,70 to 91.5,71.5: right edge -> 90, bottom -> 70.
    drag(
        &mut h,
        mm(&v, 70.0, 70.0),
        mm(&v, 91.5, 71.5),
        Modifiers::NONE,
    );
    let b = bounds(&s, id);
    assert!(near(b.x1, 90.0) && near(b.y1, 70.0), "{b:?}");
}

#[test]
fn a_kept_shape_resize_snaps_both_sides_together() {
    let dir = tempfile::tempdir().unwrap();
    let (s, id, mut h, v) = square(&dir);
    snapping_on(&mut h);
    set_keep(&mut h, true);
    // The corner's factor is 1.44 (edges at 92): both snap to 90, factor 1.4.
    drag(
        &mut h,
        mm(&v, 70.0, 70.0),
        mm(&v, 91.5, 92.5),
        Modifiers::NONE,
    );
    let b = bounds(&s, id);
    assert!(near(b.x1, 90.0) && near(b.y1, 90.0), "{b:?}");
}

#[test]
fn a_resize_matches_another_objects_width() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let id = import_square(&s); // 20..70
    let other = square_moved(&s, 200.0, 100.0);
    run(&s, "object.scale", json!({ "ids": [other], "factor": 1.6 })); // 80 mm wide
    let (mut h, v) = rig(&dir, s.clone(), kurbo::Point::new(120.0, 80.0));
    // The import selected the other square: the press must be on this one's handle.
    select(&s, &[id]);
    only(
        &mut h,
        Targets {
            matching_sizes: true,
            ..NONE
        },
    );
    set_keep(&mut h, false);
    // The right side from 70 to 98.5: it stops at 100, 80 mm wide.
    drag(
        &mut h,
        mm(&v, 70.0, 45.0),
        mm(&v, 98.5, 45.0),
        Modifiers::NONE,
    );
    assert!(near(width(&s, id), 80.0), "{}", width(&s, id));
}

#[test]
fn a_linked_copy_is_no_target_while_its_original_is_resized() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let id = import_square(&s);
    let copy = linked_copies(&s, id, 1)[1];
    let c = bounds(&s, copy);
    run(
        &s,
        "object.move",
        json!({ "ids": [copy], "dx_mm": 93.5 - c.x0, "dy_mm": 20.0 - c.y0 }),
    ); // 93.5..143.5
    let (mut h, v) = rig(&dir, s.clone(), kurbo::Point::new(80.0, 45.0));
    select(&s, &[id]);
    only(
        &mut h,
        Targets {
            object_edges: true,
            ..NONE
        },
    );
    set_keep(&mut h, false);
    // The right side to 92: the copy's left edge at 93.5 would catch it, but the copy scales along.
    drag(
        &mut h,
        mm(&v, 70.0, 45.0),
        mm(&v, 92.0, 45.0),
        Modifiers::NONE,
    );
    assert!(near(bounds(&s, id).x1, 92.0), "{:?}", bounds(&s, id));
}

/// The page of object `id` on the mat.
fn page_of(s: &SharedSession, id: u64) -> kurbo::Rect {
    let st = s.lock().unwrap();
    flatcraft_engine::commands::placed_frame(st.doc().document.get(ObjectId(id)).unwrap()).unwrap()
}

/// A test pattern selected on its own, grid snapping only, the rig around
/// its right side, and the grid line 1.5 mm left of where its right side
/// is dragged (inside the 4 mm reach, the page still wider than its
/// smallest).
fn pattern_side(
    dir: &tempfile::TempDir,
) -> (SharedSession, u64, AppHarness, CanvasView, kurbo::Rect, f64) {
    let s = session(dir);
    let id = s
        .lock()
        .unwrap()
        .execute("tools.test_patterns", json!({}), Origin::User)
        .unwrap()["id"]
        .as_u64()
        .unwrap();
    let page = page_of(&s, id);
    let line = ((page.x1 - 15.0) / 10.0).floor() * 10.0;
    let (mut h, v) = rig(dir, s.clone(), kurbo::Point::new(line, page.center().y));
    common::wait_for_workers(&mut h);
    select(&s, &[id]);
    only(&mut h, Targets { grid: true, ..NONE });
    (s, id, h, v, page, line)
}

#[test]
fn a_test_patterns_right_side_snaps_to_a_grid_line() {
    let dir = tempfile::tempdir().unwrap();
    let (s, id, mut h, v, page, line) = pattern_side(&dir);
    let from = mm(&v, page.x1, page.center().y);
    drag(
        &mut h,
        from,
        mm(&v, line + 1.5, page.center().y),
        Modifiers::NONE,
    );
    let after = page_of(&s, id);
    assert!(near(after.x0, page.x0), "{page:?} {after:?}");
    assert!(near(after.x1, line), "{line} {after:?}");
}

#[test]
fn a_test_patterns_side_with_the_key_held_does_not_snap() {
    let dir = tempfile::tempdir().unwrap();
    let (s, id, mut h, v, page, line) = pattern_side(&dir);
    let from = mm(&v, page.x1, page.center().y);
    drag(&mut h, from, mm(&v, line + 1.5, page.center().y), suspend());
    let after = page_of(&s, id);
    assert!(near(after.x1, line + 1.5), "{line} {after:?}");
}

/// A side drag of a test pattern near the most the command takes: an
/// object edge just inside the maximum snaps and shows its guide, one
/// just beyond it is refused, so no size is snapped and no guide is left
/// for the frame.
#[test]
fn a_pattern_snap_past_the_maximum_leaves_no_guide() {
    use flatcraft::ui::canvas_snap::{SnapCache, snap_pattern_drag};
    use flatcraft::ui::prepare::Drag;
    use flatcraft_engine::patterns::OPEN_HEIGHT_MM;
    use flatcraft_engine::snapping::{Candidate, TargetIndex};
    let dir = tempfile::tempdir().unwrap();
    let (_s, id, mut h, _v, page, _line) = pattern_side(&dir);
    let ctx = h.ctx.clone();
    let snap = flatcraft::ui::prepare::snapshot(app_mut(&mut h), &ctx);
    let mut st = app(&h).ui.prepare.clone();
    st.snapping.on = true;
    st.snapping.targets = Targets {
        object_edges: true,
        ..NONE
    };
    st.snapping.distance_px = 2.0;
    let reach = 2.0 / f64::from(st.view.px_per_mm);
    // An object edge at `edge` on the right, the pointer half a reach
    // before it: the snapped width and this frame's guides.
    let mut frame = |edge: f64| {
        let target = Candidate {
            id: 99_999,
            bounds: kurbo::Rect::new(edge, page.y0, edge + 10.0, page.y1),
            outermost: true,
        };
        st.snap_cache = Some(std::sync::Arc::new(SnapCache::new(
            snap.doc_id,
            snap.doc_rev,
            vec![id],
            true,
            TargetIndex::new(vec![target], None),
        )));
        st.drag = Some(Drag::PatternSize {
            doc_id: snap.doc_id,
            id,
            handle: 5,
            start: page,
            current: kurbo::Point::new(edge - reach / 2.0, page.center().y),
            snapped: None,
        });
        snap_pattern_drag(&snap, &mut st, Modifiers::NONE);
        let Some(Drag::PatternSize { snapped, .. }) = &st.drag else {
            unreachable!()
        };
        (*snapped, st.snap_matches.len())
    };
    let (snapped, guides) = frame(page.x0 + OPEN_HEIGHT_MM - reach);
    assert!(
        snapped.is_some_and(|w| near(w, OPEN_HEIGHT_MM - reach)),
        "{snapped:?}"
    );
    assert!(guides > 0);
    let (snapped, guides) = frame(page.x0 + OPEN_HEIGHT_MM + reach / 2.0);
    assert_eq!(snapped, None);
    assert_eq!(guides, 0);
}

#[test]
fn a_resize_with_the_key_held_does_not_snap() {
    let dir = tempfile::tempdir().unwrap();
    let (s, id, mut h, v) = square(&dir);
    snapping_on(&mut h);
    set_keep(&mut h, false);
    // A side handle: Cmd on a corner turns the selection instead.
    drag(&mut h, mm(&v, 70.0, 45.0), mm(&v, 91.5, 45.0), suspend());
    let b = bounds(&s, id);
    assert!(near(b.x1, 91.5) && near(b.y1, 70.0), "{b:?}");
}

/// Guard: a side drag without Keep aspect changes the width only, even
/// at the frame where its factors are equal (the pointer exactly on the
/// grip, fx == fy == 1) and a target is in reach of the bottom edge.
/// Equal factors are not the Keep rule. Driven without the window, which
/// cannot put the pointer exactly on the grip.
#[test]
fn a_side_drag_with_equal_factors_keeps_the_height() {
    use flatcraft::ui::prepare::Drag;
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let id = import_square(&s); // 20..70
    square_moved(&s, 130.0, 51.0); // 150..200 across, its top edge at 71
    let (mut h, _v) = rig(&dir, s.clone(), kurbo::Point::new(80.0, 60.0));
    select(&s, &[id]);
    h.run_plan();
    let ctx = h.ctx.clone();
    let snap = flatcraft::ui::prepare::snapshot(app_mut(&mut h), &ctx);
    let start = flatcraft::ui::canvas::selection_box(&snap).unwrap();
    let mut st = app(&h).ui.prepare.clone();
    st.snapping.on = true;
    st.snapping.targets = Targets {
        object_edges: true,
        ..NONE
    };
    st.drag = Some(Drag::Scale {
        doc_id: snap.doc_id,
        ids: vec![id],
        handle: 5,
        start,
        current: kurbo::Point::new(start.x1, start.center().y),
        keep: false,
        free: true,
        flip: false,
        centre: false,
        snapped: None,
        shapes: None,
        limits: None,
    });
    flatcraft::ui::canvas_snap::snap_scale_drag(&snap, &mut st, Modifiers::NONE);
    let b = flatcraft::ui::canvas::live_box(&snap, &st).unwrap();
    assert!(near(b.height(), start.height()), "{start:?} {b:?}");
    assert!(near(b.width(), start.width()), "{start:?} {b:?}");
}

// ------------------------------------------------------------ what snapped shows

fn teal(h: &mut AppHarness) -> egui::Color32 {
    let ctx = h.ctx.clone();
    let snap = flatcraft::ui::prepare::snapshot(app_mut(h), &ctx);
    let mat = flatcraft::ui::canvas::mat_rgb(&snap);
    flatcraft::ui::canvas::rgb(flatcraft::ui::canvas::selection_colour(mat))
}

/// Line segments painted last frame in colour `c`.
fn lines_in(h: &AppHarness, c: egui::Color32) -> Vec<[Pos2; 2]> {
    painted(h)
        .into_iter()
        .filter_map(|s| match s {
            egui::Shape::LineSegment { points, stroke } if stroke.color == c => Some(points),
            _ => None,
        })
        .collect()
}

/// Teal line segments painted this frame.
fn teal_lines(h: &mut AppHarness) -> Vec<[Pos2; 2]> {
    let c = teal(h);
    lines_in(h, c)
}

/// A segment that runs along x = `x` (screen).
fn upright_at(lines: &[[Pos2; 2]], x: f32) -> bool {
    lines
        .iter()
        .any(|p| (p[0].x - x).abs() < 0.5 && (p[1].x - x).abs() < 0.5)
}

#[test]
fn a_snap_draws_its_guide_line_until_the_drop() {
    let dir = tempfile::tempdir().unwrap();
    let (_s, _id, mut h, v) = square(&dir);
    snapping_on(&mut h);
    drag_to(&mut h, mm(&v, 45.0, 45.0), mm(&v, 66.5, 45.0));
    let x = v.mm_to_screen(kurbo::Point::new(40.0, 0.0)).x;
    assert!(
        upright_at(&teal_lines(&mut h), x),
        "a vertical guide at x = 40 mm"
    );
    drop_at(&mut h, mm(&v, 66.5, 45.0));
    assert!(app(&h).ui.prepare.snap_matches.is_empty());
    assert!(!upright_at(&teal_lines(&mut h), x));
}

#[test]
fn the_guides_go_when_the_document_changes_mid_drag() {
    let dir = tempfile::tempdir().unwrap();
    let (s, _id, mut h, v) = square(&dir);
    snapping_on(&mut h);
    drag_to(&mut h, mm(&v, 45.0, 45.0), mm(&v, 66.5, 45.0));
    let x = v.mm_to_screen(kurbo::Point::new(40.0, 0.0)).x;
    let c = teal(&mut h);
    assert!(upright_at(&lines_in(&h, c), x), "it snaps");
    // The drag belongs to the document it started in.
    run(&s, "document.new", json!({}));
    h.run_plan();
    assert!(app(&h).ui.prepare.drag.is_none());
    assert!(app(&h).ui.prepare.snap_matches.is_empty());
    assert!(!upright_at(&lines_in(&h, c), x), "no guide left behind");
}

#[test]
fn equal_gaps_show_their_width() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s); // 20..70
    square_moved(&s, 60.0, 0.0); // 80..130
    square_moved(&s, 120.0, 0.0); // 140..190
    let d = square_moved(&s, 230.0, 0.0); // 250..300
    let (mut h, v) = rig(&dir, s.clone(), kurbo::Point::new(160.0, 45.0));
    select(&s, &[d]);
    only(
        &mut h,
        Targets {
            equal_spacing: true,
            ..NONE
        },
    );
    // D's left edge to 201.5: it snaps to 200, a gap of 10 like the others.
    drag_to(&mut h, mm(&v, 275.0, 45.0), mm(&v, 226.5, 45.0));
    let tens = painted_texts(&h)
        .iter()
        .filter(|t| t.as_str() == "10 mm")
        .count();
    assert_eq!(tens, 3, "{:?}", painted_texts(&h));
    drop_at(&mut h, mm(&v, 226.5, 45.0));
    assert!(near(bounds(&s, d).x0, 200.0));
}

#[test]
fn a_new_gap_is_marked_where_the_dropped_box_is() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s); // 20..70
    square_moved(&s, 60.0, 0.0); // 80..130
    square_moved(&s, 120.0, 0.0); // 140..190
    let d = square_moved(&s, 230.0, 0.0); // 250..300
    let (mut h, v) = rig(&dir, s.clone(), kurbo::Point::new(160.0, 45.0));
    select(&s, &[d]);
    only(
        &mut h,
        Targets {
            equal_spacing: true,
            object_edges: true,
            ..NONE
        },
    );
    // x snaps to the gap of 10, y by -1.5 back onto the row: the new gap's
    // marker sits in the middle of 20..70, not of 21.5..70.
    drag_to(&mut h, mm(&v, 275.0, 45.0), mm(&v, 226.5, 46.5));
    let (a, b) = (mm(&v, 190.0, 45.0), mm(&v, 200.0, 45.0));
    let lines = teal_lines(&mut h);
    let marker = lines.iter().any(|p| {
        let (l, r) = if p[0].x < p[1].x {
            (p[0], p[1])
        } else {
            (p[1], p[0])
        };
        (l.x - a.x).abs() < 0.5
            && (r.x - b.x).abs() < 0.5
            && (l.y - a.y).abs() < 0.5
            && (r.y - a.y).abs() < 0.5
    });
    assert!(marker, "the marker from 190 to 200 at y = 45 mm: {lines:?}");
    drop_at(&mut h, mm(&v, 226.5, 46.5));
    let b = bounds(&s, d);
    assert!(near(b.x0, 200.0) && near(b.y0, 20.0), "{b:?}");
}

#[test]
fn a_matched_size_marks_both_objects() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let id = import_square(&s);
    let other = square_moved(&s, 200.0, 100.0);
    run(&s, "object.scale", json!({ "ids": [other], "factor": 1.6 }));
    let (mut h, v) = rig(&dir, s.clone(), kurbo::Point::new(120.0, 80.0));
    // The import selected the other square: the press must be on this one's handle.
    select(&s, &[id]);
    only(
        &mut h,
        Targets {
            matching_sizes: true,
            ..NONE
        },
    );
    set_keep(&mut h, false);
    drag_to(&mut h, mm(&v, 70.0, 45.0), mm(&v, 98.5, 45.0));
    // A horizontal teal line 6 pt below each box, as long as its width (80 mm = 160 pt).
    let o = bounds(&s, other);
    let below = |y_mm: f64| v.mm_to_screen(kurbo::Point::new(0.0, y_mm)).y + 6.0;
    let lines = teal_lines(&mut h);
    let marker = |y: f32| {
        lines.iter().any(|p| {
            (p[0].y - y).abs() < 0.5
                && (p[1].y - y).abs() < 0.5
                && ((p[1].x - p[0].x).abs() - 160.0).abs() < 0.5
        })
    };
    assert!(marker(below(70.0)), "under the resized box");
    assert!(marker(below(o.y1)), "under the other box");
}

/// A 50 mm line from 20,20 to 70,20: a box with no height.
const LINE_SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="200mm" height="200mm" viewBox="0 0 200 200"><line x1="20" y1="20" x2="70" y2="20" stroke="black"/></svg>"#;

#[test]
fn a_line_object_shows_one_guide_per_line() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let r = s
        .lock()
        .unwrap()
        .execute(
            "object.import_svg",
            json!({ "svg": LINE_SVG, "name": "line" }),
            Origin::User,
        )
        .unwrap();
    let id = r["id"].as_u64().unwrap();
    let (mut h, v) = rig(&dir, s.clone(), kurbo::Point::new(45.0, 30.0));
    select(&s, &[id]);
    only(&mut h, Targets { grid: true, ..NONE });
    // Down by 18.5: its top, middle and bottom (all at 38.5) snap to 40.
    // Pressed between its handles, which sit at its ends and middle.
    drag_to(&mut h, mm(&v, 32.0, 20.0), mm(&v, 32.0, 38.5));
    assert!(!app(&h).ui.prepare.snap_matches.is_empty(), "it snaps");
    let y = v.mm_to_screen(kurbo::Point::new(0.0, 40.0)).y;
    // Guides, not the short ticks across the upright guides.
    let guides = teal_lines(&mut h)
        .into_iter()
        .filter(|p| (p[0].y - y).abs() < 0.5 && (p[1].y - y).abs() < 0.5)
        .filter(|p| (p[1].x - p[0].x).abs() > 20.0)
        .count();
    assert_eq!(guides, 1);
}

#[test]
fn gap_labels_have_one_decimal() {
    assert_eq!(flatcraft::ui::canvas_snap::gap_label(12.54), "12.5 mm");
    assert_eq!(flatcraft::ui::canvas_snap::gap_label(10.0), "10 mm");
    assert_eq!(flatcraft::ui::canvas_snap::gap_label(9.96), "10 mm");
}

/// Three squares 10 mm apart (20..190) and a fourth at 250..300, selected,
/// with only equal spacing on, the canvas at `px_per_mm` around `x`,45.
fn gap_row(
    dir: &tempfile::TempDir,
    px_per_mm: f32,
    x: f64,
) -> (SharedSession, u64, AppHarness, CanvasView) {
    let s = session(dir);
    import_square(&s);
    square_moved(&s, 60.0, 0.0);
    square_moved(&s, 120.0, 0.0);
    let d = square_moved(&s, 230.0, 0.0);
    let (mut h, _) = rig(dir, s.clone(), kurbo::Point::new(160.0, 45.0));
    let v = set_zoom(&mut h, px_per_mm, kurbo::Point::new(x, 45.0));
    select(&s, &[d]);
    only(
        &mut h,
        Targets {
            equal_spacing: true,
            ..NONE
        },
    );
    (s, d, h, v)
}

/// Where each "10 mm" was painted last frame.
fn gap_label_rects(h: &AppHarness) -> Vec<egui::Rect> {
    painted(h)
        .into_iter()
        .filter_map(|s| match s {
            egui::Shape::Text(t) if t.galley.text() == "10 mm" => {
                Some(t.galley.rect.translate(t.pos.to_vec2()))
            }
            _ => None,
        })
        .collect()
}

#[test]
fn a_gap_label_sits_centred_above_its_marker() {
    let dir = tempfile::tempdir().unwrap();
    // 4 pt per mm: a gap of 10 mm is 40 pt, room for its label; centred
    // between the first gap (75 mm) and where the drag starts (260 mm, in
    // the fourth square), so both are well on the canvas.
    let (_s, _d, mut h, v) = gap_row(&dir, 4.0, 167.5);
    let canvas = app(&h).ui.prepare.canvas_rect;
    let ruler = flatcraft::ui::canvas::RULER;
    for x in [75.0, 260.0] {
        let p = mm(&v, x, 45.0);
        assert!(
            p.x > canvas.left() + ruler + 20.0 && p.x < canvas.right() - 20.0,
            "{x} mm at {p:?} on {canvas:?}"
        );
    }
    drag_to(&mut h, mm(&v, 260.0, 45.0), mm(&v, 211.5, 45.0));
    let rects = gap_label_rects(&h);
    assert_eq!(rects.len(), 3, "{rects:?}");
    for (r, gap) in rects.iter().zip([75.0, 135.0, 195.0]) {
        let c = mm(&v, gap, 45.0);
        assert!((r.center().x - c.x).abs() < 0.5, "centred on {gap}: {r:?}");
        assert!(
            r.bottom() <= c.y && r.bottom() > c.y - 10.0,
            "on the marker: {r:?}"
        );
    }
}

#[test]
fn a_gap_label_wider_than_its_gap_goes_above_the_row() {
    let dir = tempfile::tempdir().unwrap();
    // 2 pt per mm: a gap of 10 mm is 20 pt, narrower than "10 mm".
    let (_s, _d, mut h, v) = gap_row(&dir, 2.0, 160.0);
    drag_to(&mut h, mm(&v, 275.0, 45.0), mm(&v, 226.5, 45.0));
    let rects = gap_label_rects(&h);
    assert_eq!(rects.len(), 3, "{rects:?}");
    let top = mm(&v, 0.0, 20.0).y;
    for (r, gap) in rects.iter().zip([75.0, 135.0, 195.0]) {
        assert!((r.center().x - mm(&v, gap, 0.0).x).abs() < 0.5, "{r:?}");
        assert!(
            r.bottom() <= top,
            "above the row, not over the boxes: {r:?}"
        );
    }
}

#[test]
fn the_grid_and_an_object_edge_at_one_place_both_show() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let id = import_square(&s); // 20..70
    square_moved(&s, 130.0, 50.0); // 150..200 across, 70..120 down
    let (mut h, v) = rig(&dir, s.clone(), kurbo::Point::new(110.0, 80.0));
    select(&s, &[id]);
    only(
        &mut h,
        Targets {
            grid: true,
            object_edges: true,
            ..NONE
        },
    );
    // Down by 51.5: its top (71.5) goes back to 70, where the grid line
    // and the other square's top (a few millionths off) are one place.
    drag_to(&mut h, mm(&v, 32.0, 45.0), mm(&v, 32.0, 96.5));
    use flatcraft_engine::snapping::{Axis, Kind};
    let at_70 = |k: Kind| {
        app(&h)
            .ui
            .prepare
            .snap_matches
            .iter()
            .any(|m| m.axis == Axis::Y && m.line.kind == k && (m.line.at - 70.0).abs() < 1e-3)
    };
    assert!(at_70(Kind::Grid), "{:?}", app(&h).ui.prepare.snap_matches);
    assert!(
        at_70(Kind::ObjectEdge),
        "{:?}",
        app(&h).ui.prepare.snap_matches
    );
    // One guide out to the other square, and the brighter grid line.
    let ctx = h.ctx.clone();
    let snap = flatcraft::ui::prepare::snapshot(app_mut(&mut h), &ctx);
    let mat = flatcraft::ui::canvas::mat_rgb(&snap);
    let bright =
        flatcraft::ui::canvas::rgb(flatcraft::ui::canvas::contrast_colour(mat)).gamma_multiply(0.8);
    let y = mm(&v, 0.0, 70.0).y;
    let flat = |p: &[Pos2; 2]| (p[0].y - y).abs() < 0.5 && (p[1].y - y).abs() < 0.5;
    let reach = mm(&v, 200.0, 0.0).x;
    assert!(
        teal_lines(&mut h)
            .iter()
            .any(|p| flat(p) && p[0].x.max(p[1].x) >= reach),
        "a guide out to the other square"
    );
    assert!(
        lines_in(&h, bright).iter().any(flat),
        "the grid line, brighter"
    );
}

#[test]
fn a_label_past_the_row_clears_its_tallest_box() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s); // 20..70
    // 80..130 across, 5..85 down: taller than the row.
    let tall = r#"<svg xmlns="http://www.w3.org/2000/svg" width="200mm" height="200mm" viewBox="0 0 200 200"><rect x="0" y="0" width="50" height="80"/></svg>"#;
    let t = s
        .lock()
        .unwrap()
        .execute(
            "object.import_svg",
            json!({ "svg": tall, "name": "tall" }),
            Origin::User,
        )
        .unwrap()["id"]
        .clone();
    run(
        &s,
        "object.move",
        json!({ "ids": [t], "x_mm": 80.0, "y_mm": 5.0 }),
    );
    square_moved(&s, 120.0, 0.0); // 140..190
    let d = square_moved(&s, 230.0, 0.0); // 250..300
    let (mut h, v) = rig(&dir, s.clone(), kurbo::Point::new(160.0, 45.0));
    select(&s, &[d]);
    only(
        &mut h,
        Targets {
            equal_spacing: true,
            ..NONE
        },
    );
    drag_to(&mut h, mm(&v, 275.0, 45.0), mm(&v, 226.5, 45.0));
    let rects = gap_label_rects(&h);
    assert_eq!(rects.len(), 3, "{rects:?}");
    let boxes = [
        kurbo::Rect::new(20.0, 20.0, 70.0, 70.0),
        kurbo::Rect::new(80.0, 5.0, 130.0, 85.0),
        kurbo::Rect::new(140.0, 20.0, 190.0, 70.0),
        kurbo::Rect::new(200.0, 20.0, 250.0, 70.0),
    ];
    for r in &rects {
        for b in boxes {
            let b = v.rect_to_screen(b).shrink(0.5);
            assert!(!r.intersects(b), "{r:?} covers {b:?}");
        }
    }
}

#[test]
fn the_held_key_takes_the_guides_away_mid_drag() {
    let dir = tempfile::tempdir().unwrap();
    let (_s, _id, mut h, v) = square(&dir);
    snapping_on(&mut h);
    drag_to(&mut h, mm(&v, 45.0, 45.0), mm(&v, 66.5, 45.0));
    let x = v.mm_to_screen(kurbo::Point::new(40.0, 0.0)).x;
    let c = teal(&mut h);
    assert!(upright_at(&lines_in(&h, c), x), "it snaps");
    h.event(egui::Event::ModifiersChanged(suspend()));
    h.hover_at(mm(&v, 66.0, 45.0));
    h.run_plan();
    assert!(app(&h).ui.prepare.drag.is_some(), "still dragging");
    assert!(app(&h).ui.prepare.snap_matches.is_empty());
    assert!(!upright_at(&lines_in(&h, c), x), "no guide while held");
    h.event(egui::Event::ModifiersChanged(Modifiers::NONE));
    h.hover_at(mm(&v, 66.5, 45.0));
    h.run_plan();
    assert!(upright_at(&lines_in(&h, c), x), "back when let go");
    drop_at(&mut h, mm(&v, 66.5, 45.0));
}

#[test]
fn a_rotate_drag_shows_no_guides() {
    use flatcraft::ui::prepare::Drag;
    use flatcraft_engine::snapping::{Axis, Feature, Kind, Line, Match, Source};
    let dir = tempfile::tempdir().unwrap();
    let (_s, _id, mut h, v) = square(&dir);
    snapping_on(&mut h);
    drag_to(&mut h, mm(&v, 73.0, 17.0), mm(&v, 90.0, 40.0));
    assert!(matches!(app(&h).ui.prepare.drag, Some(Drag::Rotate { .. })));
    // A line left over from an earlier drag is dropped, never drawn.
    app_mut(&mut h).ui.prepare.snap_matches = vec![Match {
        axis: Axis::X,
        moving: Feature::Start,
        line: Line {
            at: 40.0,
            kind: Kind::Grid,
            source: Source::None,
        },
    }];
    h.hover_at(mm(&v, 91.0, 41.0));
    h.run_plan();
    assert!(app(&h).ui.prepare.snap_matches.is_empty());
    let x = v.mm_to_screen(kurbo::Point::new(40.0, 0.0)).x;
    assert!(!upright_at(&teal_lines(&mut h), x));
    drop_at(&mut h, mm(&v, 91.0, 41.0));
}

#[test]
#[ignore = "speed test, run by hand: cargo test -p flatcraft --test all snapping:: -- --ignored"]
fn drawing_many_matches_stays_cheap() {
    use flatcraft::ui::canvas_snap::{SnapCache, draw};
    use flatcraft::ui::prepare::Drag;
    use flatcraft_engine::snapping::{
        Axis, Candidate, Feature, Gap, Kind, Line, Match, Source, TargetIndex,
    };
    let dir = tempfile::tempdir().unwrap();
    let (_s, id, mut h, v) = square(&dir);
    let ctx = h.ctx.clone();
    let snap = flatcraft::ui::prepare::snapshot(app_mut(&mut h), &ctx);
    let mut st = app(&h).ui.prepare.clone();
    st.drag = Some(Drag::Move {
        doc_id: snap.doc_id,
        ids: vec![id],
        start: kurbo::Point::ZERO,
        current: kurbo::Point::ZERO,
        offset: kurbo::Vec2::ZERO,
        shapes: None,
        join: Default::default(),
    });
    // 5000 candidates in a 100 x 50 block of 2 mm boxes.
    let candidates: Vec<Candidate> = (0..5000u64)
        .map(|i| {
            let (x, y) = ((i % 100) as f64 * 3.0, (i / 100) as f64 * 3.0);
            Candidate {
                id: 1000 + i,
                bounds: kurbo::Rect::new(x, y, x + 2.0, y + 2.0),
                outermost: true,
            }
        })
        .collect();
    let index = TargetIndex::new(candidates, None);
    st.snap_cache = Some(std::sync::Arc::new(SnapCache::new(
        snap.doc_id,
        snap.doc_rev,
        vec![id],
        false,
        index,
    )));
    // 600 matches: edges on 300 lines and on one shared line, gaps, sizes.
    let line = |at: f64, kind: Kind, source: Source| Line { at, kind, source };
    let mut matches = Vec::new();
    for i in 0..600u64 {
        let m = match i % 4 {
            0 => Match {
                axis: Axis::X,
                moving: Feature::Start,
                line: line(
                    i as f64 * 0.5,
                    Kind::ObjectEdge,
                    Source::Object(1000 + i * 8),
                ),
            },
            1 => Match {
                axis: Axis::Y,
                moving: Feature::Centre,
                line: line(20.0, Kind::ObjectCentre, Source::Object(1000 + i * 8)),
            },
            2 => Match {
                axis: Axis::X,
                moving: Feature::End,
                line: line(
                    70.0,
                    Kind::EqualSpacing,
                    Source::Gaps(
                        (0..20)
                            .map(|k| Gap {
                                axis: Axis::X,
                                from: (i + k) as f64 * 3.0 + 2.0,
                                to: (i + k) as f64 * 3.0 + 3.0,
                                across: (20.0, 22.0),
                            })
                            .collect(),
                    ),
                ),
            },
            _ => Match {
                axis: Axis::X,
                moving: Feature::End,
                line: line(
                    70.0,
                    Kind::MatchingSize,
                    Source::Size {
                        value: 2.0,
                        ids: (0..20).map(|k| 1000 + (i * 8 + k) % 5000).collect(),
                    },
                ),
            },
        };
        matches.push(m);
    }
    st.snap_matches = matches;
    let painter = egui::Painter::new(
        ctx.clone(),
        egui::LayerId::background(),
        egui::Rect::EVERYTHING,
    );
    let t = std::time::Instant::now();
    draw(
        &painter,
        &v,
        &snap,
        &st,
        [200, 200, 200],
        egui::Color32::BLACK,
    );
    let took = t.elapsed();
    assert!(took < std::time::Duration::from_millis(500), "{took:?}");
}

// ---------------------------------------------------------------- the ribbon

const NO_MAT: &str = "This document has no mat yet, so there is no grid and no cutting area. Pick a machine with a mat on the Job card.";

const TARGET_NAMES: [&str; 6] = [
    "Grid",
    "Object centres",
    "Object edges",
    "Mat edges",
    "Equal spacing",
    "Matching sizes",
];

fn target_dimmed(h: &AppHarness, name: &str) -> bool {
    h.get_by_role_and_label(Role::CheckBox, name)
        .accesskit_node()
        .is_disabled()
}

fn open_snap_to(h: &mut AppHarness) {
    h.get_by_role_and_label(Role::Button, "Snap to").click();
    h.run_plan();
}

#[test]
fn the_snap_switch_is_stored_at_once() {
    let dir = tempfile::tempdir().unwrap();
    let (s, _id, mut h, _v) = square(&dir);
    // The test session starts with snapping off: a click switches it on
    // and stores it, a second click switches it off again.
    assert!(!s.lock().unwrap().prefs.snap.on);
    h.get_by_role_and_label(Role::CheckBox, "Snap").click();
    h.run_plan();
    assert!(app(&h).ui.prepare.snapping.on);
    assert!(s.lock().unwrap().prefs.snap.on);
    h.get_by_role_and_label(Role::CheckBox, "Snap").click();
    h.run_plan();
    assert!(!app(&h).ui.prepare.snapping.on);
    assert!(!s.lock().unwrap().prefs.snap.on);
}

#[test]
fn snap_to_lists_six_targets_and_master_off_keeps_them_dimmed() {
    let dir = tempfile::tempdir().unwrap();
    let (s, _id, mut h, _v) = square(&dir);
    snapping_on(&mut h);
    open_snap_to(&mut h);
    for name in TARGET_NAMES {
        assert!(!target_dimmed(&h, name), "{name}");
    }
    h.get_by_role_and_label(Role::CheckBox, "Equal spacing")
        .click();
    h.run_plan();
    assert!(!app(&h).ui.prepare.snapping.targets.equal_spacing);
    assert!(!s.lock().unwrap().prefs.snap.targets.equal_spacing);
    // The popup stays open after a tick.
    h.get_by_role_and_label(Role::CheckBox, "Matching sizes");
    app_mut(&mut h).ui.prepare.snapping.on = false;
    h.run_plan();
    for name in TARGET_NAMES {
        assert!(target_dimmed(&h, name), "{name}");
    }
    assert!(!app(&h).ui.prepare.snapping.targets.equal_spacing, "kept");
}

#[test]
fn grid_and_mat_edges_are_dimmed_without_a_mat() {
    use flatcraft::ui::canvas_snap::target_why;
    use flatcraft_engine::snapping::Kind;
    assert_eq!(target_why(Kind::Grid, true, false, true), Some(NO_MAT));
    assert_eq!(target_why(Kind::MatEdge, true, false, true), Some(NO_MAT));
    assert_eq!(target_why(Kind::ObjectEdge, true, false, true), None);
    // The most specific reason first: no mat, then the hidden grid, then Snap off.
    assert_eq!(target_why(Kind::Grid, false, false, false), Some(NO_MAT));
    assert_eq!(
        target_why(Kind::Grid, false, true, false),
        Some(
            "The grid is hidden, so there is nothing to snap to. Show it with Grid on the View tab."
        )
    );
    assert_eq!(
        target_why(Kind::EqualSpacing, false, true, true),
        Some("Snap is off, so this waits. Switch Snap on to use it; your choices are kept.")
    );
    // On the ribbon: a document whose plotter is gone has no mat.
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    s.lock().unwrap().doc_mut().document.job.plotter_id = "gone".into();
    let (mut h, _v) = rig(&dir, s, kurbo::Point::new(45.0, 45.0));
    snapping_on(&mut h);
    open_snap_to(&mut h);
    assert!(target_dimmed(&h, "Grid"));
    assert!(target_dimmed(&h, "Mat edges"));
    assert!(!target_dimmed(&h, "Object edges"));
    // Its card says why.
    let at = h
        .get_by_role_and_label(Role::CheckBox, "Mat edges")
        .rect()
        .center();
    h.hover_at(egui::pos2(at.x, at.y));
    h.run_plan();
    h.run_plan();
    h.get_by_label(NO_MAT);
}

#[test]
fn a_hidden_grid_dims_the_grid_target() {
    let dir = tempfile::tempdir().unwrap();
    let (_s, _id, mut h, _v) = square(&dir);
    snapping_on(&mut h);
    app_mut(&mut h).ui.prepare.show_grid = false;
    open_snap_to(&mut h);
    assert!(target_dimmed(&h, "Grid"));
    assert!(!target_dimmed(&h, "Object edges"));
}

#[test]
fn snap_texts_have_no_em_dash() {
    use flatcraft::ui::tools::Setting;
    for s in [
        Setting::Snap,
        Setting::SnapTo,
        Setting::SnapGrid,
        Setting::SnapObjectCentres,
        Setting::SnapObjectEdges,
        Setting::SnapMatEdges,
        Setting::SnapEqualSpacing,
        Setting::SnapMatchingSizes,
        Setting::SnapDistance,
    ] {
        assert!(!s.card().contains('\u{2014}'), "{s:?}");
    }
}

/// A linked outline 3 mm around `ids` (one around all of them), its id.
fn outline(s: &SharedSession, ids: &[u64]) -> u64 {
    let r = s
        .lock()
        .unwrap()
        .execute(
            "object.offset",
            json!({ "ids": ids, "distance_mm": 3, "one_outline": true }),
            Origin::User,
        )
        .unwrap();
    r["created"][0].as_u64().unwrap()
}

/// Whether a line of this frame comes from one of `ids`.
fn lines_from(h: &AppHarness, ids: &[u64]) -> bool {
    app(h)
        .ui
        .prepare
        .snap_matches
        .iter()
        .any(|m| matches!(m.line.source, flatcraft_engine::snapping::Source::Object(id) if ids.contains(&id)))
}

#[test]
fn a_sticker_snaps_by_its_outline() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = import_square(&s); // 20..70
    let o = outline(&s, &[a]); // 17..73
    let b = square_moved(&s, 155.0, 0.0); // left edge at 175
    select(&s, &[a]);
    let (mut h, v) = rig(&dir, s.clone(), kurbo::Point::new(120.0, 45.0));
    only(
        &mut h,
        Targets {
            object_edges: true,
            ..NONE
        },
    );
    // The outline's right edge to 173, 2 mm short of b: it snaps to 175.
    drag_to(&mut h, mm(&v, 45.0, 45.0), mm(&v, 145.0, 45.0));
    let ctx = h.ctx.clone();
    let snap = flatcraft::ui::prepare::snapshot(app_mut(&mut h), &ctx);
    let offset = match &app(&h).ui.prepare.drag {
        Some(flatcraft::ui::prepare::Drag::Move {
            start,
            current,
            offset,
            ..
        }) => *current - *start + *offset,
        d => panic!("{d:?}"),
    };
    let shown = snap.box_of(&[o]).unwrap() + offset;
    drop_at(&mut h, mm(&v, 145.0, 45.0));
    assert!(near(bounds(&s, o).x1, 175.0), "{:?}", bounds(&s, o));
    assert!(
        near(bounds(&s, o).x1, shown.x1),
        "the drop is what the guides showed"
    );
    assert!(near(bounds(&s, a).x0, 122.0), "{:?}", bounds(&s, a));
    // Down too: the outline's top at 17 is 3 mm from b's top at 20, and
    // it snaps there, so the square moves 3 mm down with it.
    assert!(near(offset.y, 3.0), "{offset:?}");
    assert!(near(bounds(&s, o).y0, 20.0), "{:?}", bounds(&s, o));
    assert!(near(bounds(&s, o).y0, shown.y0), "the guides showed it");
    assert!(near(bounds(&s, a).y0, 23.0), "{:?}", bounds(&s, a));
    let _ = b;
}

#[test]
fn an_outline_of_the_dragged_source_is_no_target() {
    let dir = tempfile::tempdir().unwrap();
    let (s, a, mut h, v) = square(&dir);
    let o = outline(&s, &[a]);
    select(&s, &[a]);
    only(
        &mut h,
        Targets {
            object_edges: true,
            object_centres: true,
            ..NONE
        },
    );
    // 72.5 would line up with the outline's old right edge, 73.
    drag_to(&mut h, mm(&v, 45.0, 45.0), mm(&v, 47.5, 45.0));
    assert!(
        !lines_from(&h, &[a, o]),
        "{:?}",
        app(&h).ui.prepare.snap_matches
    );
    drop_at(&mut h, mm(&v, 47.5, 45.0));
}

#[test]
fn a_dragged_outline_takes_its_source_out_of_the_targets() {
    let dir = tempfile::tempdir().unwrap();
    let (s, a, mut h, v) = square(&dir);
    let o = outline(&s, &[a]); // 17..73
    only(
        &mut h,
        Targets {
            object_edges: true,
            ..NONE
        },
    );
    // Pressed on the ring, outside the square: the outline is picked. Its
    // left edge to 19, 1 mm short of the source's old left edge.
    drag_to(&mut h, mm(&v, 18.5, 45.0), mm(&v, 20.5, 45.0));
    assert!(
        !lines_from(&h, &[a, o]),
        "{:?}",
        app(&h).ui.prepare.snap_matches
    );
    drop_at(&mut h, mm(&v, 20.5, 45.0));
    assert!(near(bounds(&s, o).x0, 19.0), "{:?}", bounds(&s, o));
    assert!(near(bounds(&s, a).x0, 22.0), "the source moves along");
}

#[test]
fn an_outline_that_stays_is_a_target() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = import_square(&s); // 20..70
    let b = square_moved(&s, 120.0, 0.0); // 140..190
    let ob = outline(&s, &[b]); // 137..193
    select(&s, &[a]);
    let (mut h, v) = rig(&dir, s.clone(), kurbo::Point::new(100.0, 45.0));
    only(
        &mut h,
        Targets {
            object_edges: true,
            ..NONE
        },
    );
    // a's right edge to 135, 2 mm short of the outline's left edge.
    drag(
        &mut h,
        mm(&v, 45.0, 45.0),
        mm(&v, 110.0, 45.0),
        Modifiers::NONE,
    );
    assert!(
        near(bounds(&s, a).x1, 137.0),
        "{:?} {:?}",
        bounds(&s, a),
        bounds(&s, ob)
    );
}

#[test]
fn an_outline_of_a_partly_dragged_pair_is_no_target() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = import_square(&s); // 20..70
    let c = square_moved(&s, 0.0, 100.0); // 120..170 down
    let o = outline(&s, &[a, c]); // 17..73 across
    select(&s, &[a]);
    let (mut h, v) = rig(&dir, s.clone(), kurbo::Point::new(45.0, 95.0));
    only(
        &mut h,
        Targets {
            object_edges: true,
            ..NONE
        },
    );
    // a's right edge to 72.5: the outline's 73 stays where it is only
    // until the drop, which makes it again around the new place.
    drag_to(&mut h, mm(&v, 45.0, 45.0), mm(&v, 47.5, 45.0));
    assert!(
        !lines_from(&h, &[o]),
        "{:?}",
        app(&h).ui.prepare.snap_matches
    );
    drop_at(&mut h, mm(&v, 47.5, 45.0));
}

#[test]
fn a_stickers_guide_marks_the_outline_corners() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = import_square(&s); // 20..70
    outline(&s, &[a]); // 17..73
    // Left edge at 175, 30..80 down: too far for y to snap.
    square_moved(&s, 155.0, 10.0);
    select(&s, &[a]);
    let (mut h, v) = rig(&dir, s.clone(), kurbo::Point::new(120.0, 45.0));
    only(
        &mut h,
        Targets {
            object_edges: true,
            ..NONE
        },
    );
    drag_to(&mut h, mm(&v, 45.0, 45.0), mm(&v, 145.0, 45.0));
    // The guide at x = 175 ticks where the snapped box meets it: the
    // outline's corners at y = 17 and 73, not the square's at 20 and 70.
    let lines = teal_lines(&mut h);
    let ticked_at = |y: f64| {
        let p = mm(&v, 175.0, y);
        lines
            .iter()
            .any(|l| (((l[0] + l[1].to_vec2()) / 2.0) - p).length() < 0.5)
    };
    assert!(ticked_at(17.0) && ticked_at(73.0), "{lines:?}");
    drop_at(&mut h, mm(&v, 145.0, 45.0));
}

#[cfg(target_os = "macos")]
#[test]
fn control_held_before_the_press_places_freely() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let id = import_square(&s);
    let other = square_moved(&s, 100.0, 0.0);
    let (mut h, v) = rig(&dir, s.clone(), kurbo::Point::new(100.0, 45.0));
    only(
        &mut h,
        Targets {
            object_edges: true,
            ..NONE
        },
    );
    // Control down before the press, held to the drop: the left square
    // lands 3.5 mm short of the other's left edge and nothing pulls it.
    drag(
        &mut h,
        mm(&v, 45.0, 45.0),
        mm(&v, 45.0 + 46.5, 45.0),
        Modifiers::CTRL,
    );
    assert!(near(bounds(&s, id).x0, 66.5), "{:?}", bounds(&s, id));
    assert!(app(&h).ui.prepare.snap_matches.is_empty());
    assert!(near(bounds(&s, other).x0, 120.0), "the other stays");
}

#[cfg(target_os = "macos")]
#[test]
fn control_click_is_a_plain_click_on_macos() {
    let dir = tempfile::tempdir().unwrap();
    let (s, id, mut h, v) = square(&dir);
    run(&s, "object.select", json!({ "ids": [] }));
    h.run_plan();
    assert!(selection(&s).is_empty());
    h.event(egui::Event::ModifiersChanged(Modifiers::CTRL));
    common::click_at(&mut h, mm(&v, 45.0, 45.0));
    h.event(egui::Event::ModifiersChanged(Modifiers::NONE));
    h.run_plan();
    assert!(
        app(&h).ui.prepare.context.is_none(),
        "no context menu opens"
    );
    assert_eq!(selection(&s), vec![id], "the object is selected");
}

#[cfg(target_os = "macos")]
#[test]
fn cmd_still_picks_inside_a_group() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = import_square(&s);
    let b = square_moved(&s, 100.0, 0.0);
    run(&s, "object.group", json!({ "ids": [a, b] }));
    run(&s, "object.select", json!({ "ids": [] }));
    let (mut h, v) = rig(&dir, s.clone(), kurbo::Point::new(100.0, 45.0));
    h.event(egui::Event::ModifiersChanged(cmd()));
    common::click_at(&mut h, mm(&v, 145.0, 45.0));
    h.event(egui::Event::ModifiersChanged(Modifiers::NONE));
    h.run_plan();
    assert_eq!(selection(&s), vec![b]);
}

// ------------------------------------------------- frames of auto groups

/// Makes an Auto-copy group of `id` (`copy`) or an Auto-arrange group of
/// `ids` with `frame`, nothing selected: its id.
fn auto_group(s: &SharedSession, ids: &[u64], frame: kurbo::Rect, copy: bool) -> u64 {
    let f = json!({ "x": frame.x0, "y": frame.y0, "w": frame.width(), "h": frame.height() });
    let (id, params) = if copy {
        ("group.auto_copy", json!({ "id": ids[0], "frame": f }))
    } else {
        ("group.auto_arrange", json!({ "ids": ids, "frame": f }))
    };
    let r = s.lock().unwrap().execute(id, params, Origin::User).unwrap();
    run(s, "object.select", json!({ "ids": [] }));
    r["group_id"].as_u64().unwrap()
}

/// The frame of auto group `g`.
fn frame_of(s: &SharedSession, g: u64) -> kurbo::Rect {
    s.lock()
        .unwrap()
        .doc()
        .document
        .groups
        .iter()
        .find(|n| n.id.0 == g)
        .and_then(|n| n.auto_arrange.as_ref())
        .map(|a| a.frame)
        .unwrap()
}

/// Selects group `g` whole.
fn select_whole(s: &SharedSession, g: u64) {
    let leaves: Vec<u64> = s
        .lock()
        .unwrap()
        .doc()
        .document
        .tree()
        .leaves_of(ObjectId(g))
        .into_iter()
        .map(|l| l.0)
        .collect();
    select(s, &leaves);
}

/// The live frame of the frame resize in progress.
fn live_frame(h: &AppHarness) -> kurbo::Rect {
    let d = app(h).ui.prepare.drag.as_ref().expect("a frame resize");
    flatcraft::ui::auto_group::live_frame(d)
        .expect("a frame resize")
        .1
}

const COPY_FRAME: kurbo::Rect = kurbo::Rect::new(10.0, 10.0, 125.0, 70.0);

/// An Auto-copy group of the square in [`COPY_FRAME`], selected whole,
/// and the rig around the frame.
fn copy_rig(
    dir: &tempfile::TempDir,
    frame: kurbo::Rect,
) -> (SharedSession, u64, AppHarness, CanvasView) {
    let s = session(dir);
    let g = auto_group(&s, &[import_square(&s)], frame, true);
    select_whole(&s, g);
    let (h, v) = rig(dir, s.clone(), kurbo::Point::new(75.0, 40.0));
    (s, g, h, v)
}

#[test]
fn one_handle_of_an_auto_copy_frame_snaps_its_width() {
    let dir = tempfile::tempdir().unwrap();
    let (s, g, mut h, v) = copy_rig(&dir, COPY_FRAME);
    only(&mut h, Targets { grid: true, ..NONE });
    // The right side to 138.5 mm: the grid line at 140 takes it.
    drag(
        &mut h,
        mm(&v, COPY_FRAME.x1, 40.0),
        mm(&v, 138.5, 40.0),
        Modifiers::NONE,
    );
    let f = frame_of(&s, g);
    assert!(
        near(f.x1, 140.0) && near(f.x0, 10.0) && near(f.y0, 10.0) && near(f.y1, 70.0),
        "{f:?}"
    );
}

#[test]
fn a_corner_of_an_auto_arrange_frame_snaps_both_edges() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let frame = kurbo::Rect::new(10.0, 10.0, 150.0, 90.0);
    let g = auto_group(&s, &[import_square(&s)], frame, false);
    select_whole(&s, g);
    let (mut h, v) = rig(&dir, s.clone(), kurbo::Point::new(80.0, 50.0));
    only(&mut h, Targets { grid: true, ..NONE });
    drag(
        &mut h,
        mm(&v, 150.0, 90.0),
        mm(&v, 158.5, 101.5),
        Modifiers::NONE,
    );
    let f = frame_of(&s, g);
    assert!(
        near(f.x1, 160.0) && near(f.y1, 100.0) && near(f.x0, 10.0) && near(f.y0, 10.0),
        "{f:?}"
    );
}

#[test]
fn a_frame_resize_shows_its_guide_and_drops_what_it_shows() {
    let dir = tempfile::tempdir().unwrap();
    let (s, g, mut h, v) = copy_rig(&dir, COPY_FRAME);
    snapping_on(&mut h);
    drag_to(&mut h, mm(&v, COPY_FRAME.x1, 40.0), mm(&v, 138.5, 40.0));
    let live = live_frame(&h);
    assert!(near(live.x1, 140.0), "the preview snaps: {live:?}");
    let x = v.mm_to_screen(kurbo::Point::new(140.0, 0.0)).x;
    assert!(
        upright_at(&teal_lines(&mut h), x),
        "a vertical guide at x = 140 mm"
    );
    drop_at(&mut h, mm(&v, 138.5, 40.0));
    common::wait_for_workers(&mut h);
    assert_eq!(frame_of(&s, g), live, "the drop is the preview");
    assert!(app(&h).ui.prepare.snap_matches.is_empty());
}

#[test]
fn a_frame_resize_with_the_key_held_does_not_snap() {
    let dir = tempfile::tempdir().unwrap();
    let (s, g, mut h, v) = copy_rig(&dir, COPY_FRAME);
    snapping_on(&mut h);
    drag(
        &mut h,
        mm(&v, COPY_FRAME.x1, 40.0),
        mm(&v, 138.5, 40.0),
        suspend(),
    );
    let f = frame_of(&s, g);
    assert!(near(f.x1, 138.5), "{f:?}");
}

#[test]
fn the_members_of_a_resized_frame_are_no_targets() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let frame = kurbo::Rect::new(10.0, 10.0, 150.0, 90.0);
    let member = import_square(&s);
    let g = auto_group(&s, &[member], frame, false);
    let m = bounds(&s, member);
    // An object below the frame, its left edge 2.5 mm right of the
    // member's right edge.
    let other = square_moved(&s, 0.0, 100.0);
    let o = bounds(&s, other);
    run(
        &s,
        "object.move",
        json!({ "ids": [other], "dx_mm": m.x1 + 2.5 - o.x0, "dy_mm": 0.0 }),
    );
    select_whole(&s, g);
    let (mut h, v) = rig(&dir, s.clone(), kurbo::Point::new(80.0, 70.0));
    only(
        &mut h,
        Targets {
            object_edges: true,
            ..NONE
        },
    );
    // The right side 1 mm from the member's edge, 1.5 mm from the
    // other's: the member moves with the frame, so the other takes it.
    drag(
        &mut h,
        mm(&v, frame.x1, 50.0),
        mm(&v, m.x1 + 1.0, 50.0),
        Modifiers::NONE,
    );
    let f = frame_of(&s, g);
    assert!(near(f.x1, m.x1 + 2.5), "{f:?} member {m:?}");
}

#[test]
fn a_frame_snap_below_the_smallest_frame_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let frame = kurbo::Rect::new(9.5, 10.0, 125.0, 70.0);
    let (_s, _g, mut h, v) = copy_rig(&dir, frame);
    only(&mut h, Targets { grid: true, ..NONE });
    // Past the left side: the frame stops 1 mm wide at 10.5, and the grid
    // line at 10 would make it 0.5 mm.
    drag_to(&mut h, mm(&v, frame.x1, 40.0), mm(&v, 5.0, 40.0));
    let live = live_frame(&h);
    assert!(near(live.x1, 10.5), "{live:?}");
    assert!(app(&h).ui.prepare.snap_matches.is_empty());
}

#[test]
fn the_frame_handle_card_says_it_snaps() {
    let dir = tempfile::tempdir().unwrap();
    let (_s, _g, mut h, v) = copy_rig(&dir, COPY_FRAME);
    h.ctx
        .global_style_mut(|st| st.interaction.tooltip_delay = 0.0);
    common::wait_for_workers(&mut h);
    h.hover_at(mm(&v, COPY_FRAME.x1, 40.0));
    h.run_plan();
    h.run_plan();
    let note = flatcraft::ui::canvas::SNAPPING_HANDLE_NOTE.as_str();
    assert!(!note.contains('\u{2014}'));
    for text in [flatcraft::ui::auto_group::COPY_FRAME_HANDLE_CARD, note] {
        assert!(
            h.query_all_by_label_contains(text).next().is_some(),
            "{text}"
        );
    }
}

#[test]
fn a_text_resize_does_not_snap_past_its_size_limit() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    s.lock()
        .unwrap()
        .set_fonts(flatcraft_import::text::testing::fixed_library());
    // A 2 mm text: a handle drag may halve it at most (1 mm).
    let text = s
        .lock()
        .unwrap()
        .execute(
            "object.text",
            json!({ "text": "Hi", "at": { "x": 50.0, "y": 40.0 }, "size_mm": 2.0 }),
            Origin::User,
        )
        .unwrap()["id"]
        .as_u64()
        .unwrap();
    let t = bounds(&s, text);
    // A square below it, its left edge where 0.4 of the text's width
    // would end: a snap there would go below the limit.
    let line = t.x0 + 0.4 * t.width();
    let other = import_square(&s);
    let o = bounds(&s, other);
    run(
        &s,
        "object.move",
        json!({ "ids": [other], "dx_mm": line - o.x0, "dy_mm": t.y1 + 1.0 - o.y0 }),
    );
    run(&s, "object.select", json!({ "ids": [text] }));
    let (mut h, _) = rig(&dir, s.clone(), t.center());
    let v = set_zoom(&mut h, 40.0, t.center());
    only(
        &mut h,
        Targets {
            object_edges: true,
            ..NONE
        },
    );
    // The right side's handle to just past the square's edge.
    drag_to(
        &mut h,
        mm(&v, t.x1, t.center().y),
        mm(&v, line + 0.05, t.center().y),
    );
    assert!(
        matches!(
            app(&h).ui.prepare.drag,
            Some(flatcraft::ui::prepare::Drag::Scale { .. })
        ),
        "a handle drag"
    );
    assert!(
        app(&h).ui.prepare.snap_matches.is_empty(),
        "no guide the text cannot reach"
    );
    drop_at(&mut h, mm(&v, line + 0.05, t.center().y));
    let b = bounds(&s, text);
    assert!(near(b.width(), t.width() * 0.5), "{b:?} from {t:?}");
}

// ------------------------------------------------- drawing the frame of an auto group

/// The window waits for the frame of a new Auto-arrange or Auto-copy
/// (`copy`) group of `ids`, which are selected.
fn start_frame(h: &mut AppHarness, s: &SharedSession, ids: &[u64], copy: bool) {
    select(s, ids);
    h.run_plan();
    let ctx = h.ctx.clone();
    let snap = flatcraft::ui::prepare::snapshot(app_mut(h), &ctx);
    let tool = flatcraft::ui::auto_group::restart(&snap, ids, copy);
    assert!(tool.is_some(), "the frame tool");
    app_mut(h).ui.prepare.frame_tool = tool;
    h.run_plan();
}

/// The frame being drawn, as the canvas shows it.
fn drawn_frame(h: &AppHarness) -> kurbo::Rect {
    let tool = app(h).ui.prepare.frame_tool.as_ref().expect("a frame tool");
    let (a, b) = tool.drag.expect("a frame being drawn");
    flatcraft::ui::auto_group::frame_of_drag(tool, a, b)
}

/// The frame of the only auto group.
fn made_frame(h: &mut AppHarness, s: &SharedSession) -> kurbo::Rect {
    common::wait_for_workers(h);
    let g = s
        .lock()
        .unwrap()
        .doc()
        .document
        .groups
        .iter()
        .find_map(|n| {
            let a = n.auto_arrange.as_ref()?;
            Some(a.frame)
        });
    g.expect("an auto group")
}

/// A square of 50 mm at 20,20 and a rig that shows 0 to 200 mm.
fn frame_rig(dir: &tempfile::TempDir) -> (SharedSession, u64, AppHarness, CanvasView) {
    let s = session(dir);
    let id = import_square(&s);
    let (h, v) = rig(dir, s.clone(), kurbo::Point::new(90.0, 70.0));
    (s, id, h, v)
}

#[test]
fn a_drawn_frame_snaps_its_free_corner_and_not_the_press() {
    for copy in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let (s, id, mut h, v) = frame_rig(&dir);
        only(&mut h, Targets { grid: true, ..NONE });
        start_frame(&mut h, &s, &[id], copy);
        let to = mm(&v, 138.5, 101.5);
        // The press 1.5 mm from grid lines stays there, as a shape's does.
        drag_to(&mut h, mm(&v, 11.5, 11.5), to);
        let live = drawn_frame(&h);
        assert!(
            near(live.x0, 11.5)
                && near(live.y0, 11.5)
                && near(live.x1, 140.0)
                && near(live.y1, 100.0),
            "{live:?}"
        );
        // The guide runs along the frame, not along the selected square.
        let lines = teal_lines(&mut h);
        let corner = v.mm_to_screen(kurbo::Point::new(140.0, 100.0));
        let guide = lines
            .iter()
            .find(|p| (p[0].x - corner.x).abs() < 0.5 && (p[1].x - corner.x).abs() < 0.5)
            .expect("a guide at x = 140 mm");
        let top = v.mm_to_screen(kurbo::Point::new(0.0, 11.5)).y;
        let (y0, y1) = (guide[0].y.min(guide[1].y), guide[0].y.max(guide[1].y));
        assert!(
            y0 <= top + 0.5 && y1 >= corner.y - 0.5,
            "the guide runs along the frame: {guide:?}"
        );
        drop_at(&mut h, to);
        assert!(app(&h).ui.prepare.snap_matches.is_empty());
        assert!(app(&h).ui.prepare.snap_cache.is_none());
        assert_eq!(made_frame(&mut h, &s), live, "the drop is the preview");
    }
}

#[test]
fn a_frame_drawn_with_the_key_held_or_snap_off_is_free() {
    for snap_on in [true, false] {
        let dir = tempfile::tempdir().unwrap();
        let (s, id, mut h, v) = frame_rig(&dir);
        only(&mut h, Targets { grid: true, ..NONE });
        app_mut(&mut h).ui.prepare.snapping.on = snap_on;
        start_frame(&mut h, &s, &[id], false);
        let to = mm(&v, 138.5, 101.5);
        drag_to(&mut h, mm(&v, 11.5, 11.5), to);
        if snap_on {
            assert!(near(drawn_frame(&h).x1, 140.0), "{:?}", drawn_frame(&h));
            // The key pressed mid-drag counts at once, pointer still.
            h.event(egui::Event::ModifiersChanged(suspend()));
            h.run_plan();
        }
        let live = drawn_frame(&h);
        assert!(near(live.x1, 138.5) && near(live.y1, 101.5), "{live:?}");
        assert!(app(&h).ui.prepare.snap_matches.is_empty());
        drop_at(&mut h, to);
        assert_eq!(made_frame(&mut h, &s), live);
    }
}

#[test]
fn a_drawn_frame_keeps_its_targets_for_the_whole_drag() {
    let dir = tempfile::tempdir().unwrap();
    let (s, id, mut h, v) = frame_rig(&dir);
    snapping_on(&mut h);
    start_frame(&mut h, &s, &[id], false);
    drag_to(&mut h, mm(&v, 11.5, 11.5), mm(&v, 138.5, 101.5));
    let first = app(&h).ui.prepare.snap_cache.clone().expect("targets");
    h.hover_at(mm(&v, 148.5, 91.5));
    h.run_plan();
    let next = app(&h).ui.prepare.snap_cache.clone().expect("targets");
    assert!(std::sync::Arc::ptr_eq(&first, &next), "built once per drag");
}

#[test]
fn the_objects_of_a_drawn_frame_are_no_targets_and_others_are() {
    for copy in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let (s, id, mut h, v) = frame_rig(&dir);
        // Its left edge at 72.5 mm, the right edge of the member at 70.
        square_moved(&s, 52.5, 0.0);
        only(
            &mut h,
            Targets {
                object_edges: true,
                ..NONE
            },
        );
        start_frame(&mut h, &s, &[id], copy);
        let to = mm(&v, 71.0, 120.0);
        drag_to(&mut h, mm(&v, 5.0, 5.0), to);
        assert!(near(drawn_frame(&h).x1, 72.5), "{:?}", drawn_frame(&h));
    }
}

#[test]
fn a_drawn_frame_takes_no_snap_that_makes_it_too_small_or_turns_it_over() {
    // The press, the pointer and the left edge of an object (x, mm).
    for (from, to, edge) in [
        // The snap would leave 0.5 mm.
        (100.0, 102.0, 100.5),
        // The snap would put the frame on the other side of the press.
        (100.0, 101.2, 98.5),
        // Smaller than the smallest frame: a click, which the snap would
        // make a frame of.
        (100.0, 100.7, 102.0),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let (s, id, mut h, v) = frame_rig(&dir);
        square_moved(&s, edge - 20.0, 0.0);
        only(
            &mut h,
            Targets {
                object_edges: true,
                ..NONE
            },
        );
        start_frame(&mut h, &s, &[id], false);
        drag_to(&mut h, mm(&v, from, 80.0), mm(&v, to, 120.0));
        let tool = app(&h).ui.prepare.frame_tool.as_ref().unwrap();
        let (_, end) = tool.drag.unwrap();
        assert!(near(end.x, to), "{end:?}");
        assert!(
            app(&h).ui.prepare.snap_matches.is_empty(),
            "no guide: {from} {to} {edge}"
        );
        if to - from < 1.0 {
            assert_eq!(drawn_frame(&h), tool.suggestion);
        }
    }
}

#[test]
fn the_copy_badge_counts_the_snapped_frame() {
    let dir = tempfile::tempdir().unwrap();
    let (s, id, mut h, v) = frame_rig(&dir);
    only(&mut h, Targets { grid: true, ..NONE });
    start_frame(&mut h, &s, &[id], true);
    // Three squares with their gaps take 160 mm: the pointer's frame is
    // 159.8 mm wide, the one snapped to the grid line at 180 is 161.5 mm.
    let to = mm(&v, 178.3, 101.5);
    drag_to(&mut h, mm(&v, 18.5, 18.5), to);
    h.run_plan();
    assert!(
        painted_texts(&h).iter().any(|t| t == "3 copies"),
        "{:?}",
        painted_texts(&h)
    );
    drop_at(&mut h, to);
    assert!(near(made_frame(&mut h, &s).x1, 180.0));
}

#[test]
fn a_cancelled_frame_leaves_no_guides_and_no_targets() {
    for how in ["escape", "tool", "selection", "document"] {
        let dir = tempfile::tempdir().unwrap();
        let (s, id, mut h, v) = frame_rig(&dir);
        snapping_on(&mut h);
        start_frame(&mut h, &s, &[id], false);
        let to = mm(&v, 138.5, 101.5);
        drag_to(&mut h, mm(&v, 11.5, 11.5), to);
        assert!(!app(&h).ui.prepare.snap_matches.is_empty(), "it snaps");
        match how {
            "escape" => h.key_press(egui::Key::Escape),
            "tool" => h.key_press(egui::Key::R),
            "selection" => run(&s, "object.select", json!({ "ids": [] })),
            _ => run(&s, "document.new", json!({})),
        }
        // One frame: nothing stale is left for it to draw.
        h.step();
        let p = &app(&h).ui.prepare;
        assert!(p.frame_tool.is_none(), "{how}");
        assert!(p.snap_matches.is_empty(), "{how}");
        assert!(p.snap_cache.is_none(), "{how}");
        drop_at(&mut h, to);
        let none = s.lock().unwrap().doc().document.groups.is_empty();
        assert!(none, "{how}: nothing is made");
    }
}

#[test]
fn the_cards_of_the_auto_groups_say_the_frame_snaps() {
    use flatcraft::ui::auto_group::{CARD, COPY_CARD};
    for card in [CARD, COPY_CARD] {
        assert!(card.contains("snaps to the grid and to other objects"));
        assert!(!card.contains('\u{2014}'));
    }
}

#[test]
fn the_end_of_a_roll_does_not_pull() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    run(&s, "job.set_media", json!({ "id": "no-mat" }));
    let id = import_square(&s);
    // The square ends at 70, so the used roll ends at 80. That end moves
    // with the design and is no edge to line up with.
    let (mut h, v) = rig(&dir, s.clone(), kurbo::Point::new(45.0, 45.0));
    only(
        &mut h,
        Targets {
            mat_edges: true,
            ..NONE
        },
    );
    drag(
        &mut h,
        mm(&v, 45.0, 45.0),
        mm(&v, 45.0, 54.0),
        Modifiers::NONE,
    );
    let b = bounds(&s, id);
    assert!(near(b.y1, 79.0), "{b:?}");
}
