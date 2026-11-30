//! The Prepare canvas draws what the knife will really cut: the document's
//! cut geometry (merged and visible outlines, outlined strokes, no
//! dropped slivers), built off the UI thread. Clicks still hit the
//! objects as drawn in their source.

mod common;

use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use common::{
    AppHarness, app, app_mut, click_at, harness, harness_with, import_square, session, to_prepare,
    wait_for_workers,
};
use flatcraft::ui::Workspace;
use flatcraft_engine::session::Origin;
use flatcraft_mcp::SharedSession;
use serde_json::{Value, json};

fn exec(s: &SharedSession, id: &str, params: Value) -> Value {
    s.lock().unwrap().execute(id, params, Origin::User).unwrap()
}

fn import(s: &SharedSession, body: &str, name: &str) -> u64 {
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="200mm" height="200mm" viewBox="0 0 200 200">{body}</svg>"#
    );
    exec(s, "object.import_svg", json!({ "svg": svg, "name": name }))["id"]
        .as_u64()
        .unwrap()
}

/// Three overlapping 50 mm squares (20-70, 45-95 and 70-120 across) in
/// `mode`, nothing selected.
fn overlapping(s: &SharedSession, mode: &str) -> [u64; 3] {
    let ids = [import_square(s), import_square(s), import_square(s)];
    exec(
        s,
        "object.move",
        json!({ "ids": [ids[1]], "dx_mm": 25.0, "dy_mm": 25.0 }),
    );
    exec(s, "object.move", json!({ "ids": [ids[2]], "dx_mm": 50.0 }));
    exec(
        s,
        "object.set_cut_options",
        json!({ "ids": ids, "mode": mode }),
    );
    exec(s, "object.select", json!({ "ids": [] }));
    ids
}

/// The pieces the document's cut geometry holds for its shown, cut
/// objects.
fn cached_pieces(s: &SharedSession) -> usize {
    let g = s.lock().unwrap();
    let geometry = g.cut_geometry().unwrap();
    g.doc()
        .document
        .objects
        .iter()
        .filter(|o| o.visible && o.cut_enabled)
        .map(|o| geometry.pieces(o.id).len())
        .sum()
}

fn ready(dir: &tempfile::TempDir, s: SharedSession) -> AppHarness {
    let mut h = harness(dir, s, false);
    to_prepare(&mut h);
    wait_for_workers(&mut h);
    h
}

#[test]
fn canvas_draws_cut_geometry_from_cache() {
    for mode in ["merged_outline", "visible_outline"] {
        let dir = tempfile::tempdir().unwrap();
        let s = session(&dir);
        overlapping(&s, mode);
        let h = ready(&dir, s.clone());
        // The window built the geometry on its worker and gave it to the
        // document's cache: the canvas draws that one copy.
        let cached = s.lock().unwrap().current_cut_geometry();
        let cached = cached.expect("the window filled the cache");
        let drawn = app(&h).ui.prepare.canvas_drawn;
        assert_eq!(drawn.pieces, cached_pieces(&s), "{mode}: {drawn:?}");
        assert_eq!(drawn.plain, 0, "{mode}: {drawn:?}");
        let shown = app(&h).ui.prepare.cut_view.shown().unwrap();
        assert!(Arc::ptr_eq(&shown.geometry, &cached), "{mode}");
    }
    // Merged outline welds the three into one ring.
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    overlapping(&s, "merged_outline");
    let h = ready(&dir, s.clone());
    assert_eq!(app(&h).ui.prepare.canvas_drawn.pieces, 1);
}

/// The canvas's polylines in the cut colour, in mat mm.
fn cut_lines(h: &AppHarness) -> Vec<Vec<kurbo::Point>> {
    let a = app(h);
    let colour = a.ui.prepare.canvas_drawn.cut_colour;
    let view = a.ui.prepare.view;
    // output: the painted shapes are drawn again on every frame
    common::painted(h)
        .into_iter()
        .filter_map(|s| match s {
            egui::Shape::Path(p) if p.stroke.color == egui::epaint::ColorMode::Solid(colour) => {
                Some(
                    p.points
                        .iter()
                        .map(|q| view.screen_to_mm(*q))
                        .collect::<Vec<_>>(),
                )
            }
            _ => None,
        })
        .collect()
}

#[test]
fn a_stroke_cut_as_outline_is_drawn_around_its_centre_line() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    // 3 mm wide, so the default Auto cuts it as an outline.
    let id = import(
        &s,
        r#"<path d="M20 50 H120" fill="none" stroke="black" stroke-width="3"/>"#,
        "bar",
    );
    exec(&s, "object.select", json!({ "ids": [] }));
    let h = ready(&dir, s.clone());
    let b = {
        let g = s.lock().unwrap();
        g.cut_geometry()
            .unwrap()
            .bounds(flatcraft_core::document::ObjectId(id))
            .unwrap()
    };
    let mid = (b.y0 + b.y1) / 2.0;
    assert!((b.height() - 3.0).abs() < 0.05, "{b:?}");
    let lines = cut_lines(&h);
    assert_eq!(lines.len(), 1, "one outline");
    let px = 1.0 / f64::from(app(&h).ui.prepare.view.px_per_mm);
    let pts = &lines[0];
    assert!(
        pts.iter().any(|p| (p.y - mid - 1.5).abs() < px),
        "a point 1.5 mm off the centre line"
    );
    assert!(
        !pts.iter()
            .any(|p| (p.y - mid).abs() < 0.5 && p.x > b.x0 + 5.0 && p.x < b.x1 - 5.0),
        "nothing on the centre line"
    );
}

#[test]
fn a_dropped_sliver_is_not_drawn_and_an_object_with_nothing_cut_is_faint() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    // A square and a 0.1 mm strip: the strip is thinner than half the
    // blade offset and is not cut.
    import(
        &s,
        r#"<rect x="20" y="20" width="30" height="30"/><rect x="60" y="30" width="50" height="0.1"/>"#,
        "square and sliver",
    );
    let only = import(
        &s,
        r#"<rect x="60" y="80" width="50" height="0.1"/>"#,
        "sliver",
    );
    exec(&s, "object.select", json!({ "ids": [] }));
    let h = ready(&dir, s.clone());
    let drawn = app(&h).ui.prepare.canvas_drawn;
    assert_eq!(drawn.pieces, 1, "only the square: {drawn:?}");
    assert_eq!(drawn.faint, 1, "the sliver object stays seen: {drawn:?}");
    assert_eq!(drawn.plain, 0, "{drawn:?}");
    assert!(
        s.lock()
            .unwrap()
            .cut_geometry()
            .unwrap()
            .pieces(flatcraft_core::document::ObjectId(only))
            .is_empty()
    );
}

#[test]
fn a_click_selects_a_member_of_a_merged_outline() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let ids = overlapping(&s, "merged_outline");
    let mut h = ready(&dir, s.clone());
    // The weld's pieces all belong to the backmost square; the click
    // still hits the middle one by its own shape.
    let at = app(&h)
        .ui
        .prepare
        .view
        .mm_to_screen(kurbo::Point::new(85.0, 85.0));
    click_at(&mut h, at);
    let sel: Vec<u64> = s
        .lock()
        .unwrap()
        .doc()
        .selection
        .iter()
        .map(|i| i.0)
        .collect();
    assert_eq!(sel, [ids[1]]);
}

/// A builder that waits until the test opens its gate, and notes the
/// threads it ran on.
#[derive(Clone, Default)]
struct Gate {
    open: Arc<(Mutex<bool>, Condvar)>,
    threads: Arc<Mutex<Vec<std::thread::ThreadId>>>,
    timed_out: Arc<Mutex<bool>>,
}

impl Gate {
    fn wait(&self) {
        self.threads
            .lock()
            .unwrap()
            .push(std::thread::current().id());
        let (lock, cv) = &*self.open;
        let (open, timeout) = cv
            .wait_timeout_while(lock.lock().unwrap(), Duration::from_secs(30), |o| !*o)
            .unwrap();
        if timeout.timed_out() && !*open {
            *self.timed_out.lock().unwrap() = true;
        }
    }

    fn set(&self, open: bool) {
        *self.open.0.lock().unwrap() = open;
        self.open.1.notify_all();
    }
}

#[test]
fn no_frame_waits_on_the_cut_geometry_of_400_merged_objects() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let first = exec(
        &s,
        "object.import_svg",
        json!({ "svg": r#"<svg xmlns="http://www.w3.org/2000/svg" width="200mm" height="200mm" viewBox="0 0 200 200"><circle cx="10" cy="10" r="4"/></svg>"#, "name": "dot" }),
    )["id"]
        .as_u64()
        .unwrap();
    exec(
        &s,
        "object.copies",
        json!({ "id": first, "count": 399, "gap_mm": 2.0, "layout": { "grid": { "columns": 20 } } }),
    );
    exec(
        &s,
        "object.set_cut_options",
        json!({ "ids": [], "mode": "merged_outline" }),
    );
    exec(&s, "object.select", json!({ "ids": [] }));
    assert_eq!(s.lock().unwrap().doc().document.objects.len(), 400);

    let gate = Gate::default();
    let g = gate.clone();
    let mut h = harness_with(&dir, s.clone(), move |mut a| {
        a.ui.prepare.cut_view.set_builder(move |input| {
            g.wait();
            input.cut_geometry()
        });
        a
    });
    let ui_thread = std::thread::current().id();
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    // Frames go on while the geometry is built: none of them waits for it.
    let mut longest = Duration::ZERO;
    for _ in 0..10 {
        let t = Instant::now();
        h.step();
        longest = longest.max(t.elapsed());
    }
    assert!(app(&h).ui.prepare.cut_view.busy(), "still building");
    assert!(!*gate.timed_out.lock().unwrap());
    assert!(longest < Duration::from_secs(5), "{longest:?}");
    // Meanwhile the plain shapes show, all of them.
    let drawn = app(&h).ui.prepare.canvas_drawn;
    assert_eq!((drawn.plain, drawn.pieces), (400, 0), "{drawn:?}");

    gate.set(true);
    wait_for_workers(&mut h);
    let drawn = app(&h).ui.prepare.canvas_drawn;
    assert_eq!(drawn.pieces, cached_pieces(&s), "{drawn:?}");
    assert_eq!(drawn.plain, 0);

    // A move builds again; the frames meanwhile keep the pieces of every
    // object, the moved one shifted with it, and never fall back to
    // centre lines.
    gate.set(false);
    exec(
        &s,
        "object.move",
        json!({ "ids": [first], "dx_mm": 1.0, "dy_mm": 0.0 }),
    );
    for _ in 0..5 {
        let t = Instant::now();
        h.step();
        longest = longest.max(t.elapsed());
        let drawn = app(&h).ui.prepare.canvas_drawn;
        assert_eq!(drawn.plain, 0, "{drawn:?}");
        assert!(drawn.pieces > 0);
    }
    assert!(app(&h).ui.prepare.cut_view.busy());
    assert!(longest < Duration::from_secs(5), "{longest:?}");
    gate.set(true);
    wait_for_workers(&mut h);
    // A scale and a turn too: the old pieces follow, no centre lines.
    gate.set(false);
    exec(&s, "object.scale", json!({ "ids": [first], "factor": 1.5 }));
    exec(
        &s,
        "object.rotate",
        json!({ "ids": [first], "angle_deg": 30.0 }),
    );
    for _ in 0..3 {
        h.step();
        let drawn = app(&h).ui.prepare.canvas_drawn;
        assert_eq!(drawn.plain, 0, "{drawn:?}");
    }
    gate.set(true);
    wait_for_workers(&mut h);
    assert!(!*gate.timed_out.lock().unwrap());
    let threads = gate.threads.lock().unwrap().clone();
    assert!(threads.len() >= 2, "{threads:?}");
    assert!(
        threads.iter().all(|t| *t != ui_thread),
        "the geometry was built on the UI thread"
    );
}

#[test]
fn a_weld_whose_member_moved_alone_shows_its_shapes_until_built_again() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let ids = overlapping(&s, "merged_outline");
    let gate = Gate::default();
    gate.set(true);
    let g = gate.clone();
    let mut h = harness_with(&dir, s.clone(), move |mut a| {
        a.ui.prepare.cut_view.set_builder(move |input| {
            g.wait();
            input.cut_geometry()
        });
        a
    });
    to_prepare(&mut h);
    wait_for_workers(&mut h);
    assert_eq!(app(&h).ui.prepare.canvas_drawn.pieces, 1);
    gate.set(false);
    exec(&s, "object.move", json!({ "ids": [ids[1]], "dx_mm": 3.0 }));
    for _ in 0..3 {
        h.step();
    }
    let drawn = app(&h).ui.prepare.canvas_drawn;
    assert_eq!((drawn.pieces, drawn.plain), (0, 3), "{drawn:?}");
    // The whole weld moved as one: its old outline moves along.
    gate.set(true);
    wait_for_workers(&mut h);
    gate.set(false);
    exec(&s, "object.move", json!({ "ids": ids, "dy_mm": 3.0 }));
    for _ in 0..3 {
        h.step();
    }
    let drawn = app(&h).ui.prepare.canvas_drawn;
    assert_eq!((drawn.pieces, drawn.plain), (1, 0), "{drawn:?}");
    // Scaled as one group about one anchor: the weld still moves as one.
    gate.set(true);
    wait_for_workers(&mut h);
    gate.set(false);
    exec(
        &s,
        "object.scale",
        json!({ "ids": ids, "factor": 1.2, "group": true }),
    );
    for _ in 0..3 {
        h.step();
    }
    let drawn = app(&h).ui.prepare.canvas_drawn;
    assert_eq!((drawn.pieces, drawn.plain), (1, 0), "{drawn:?}");
    gate.set(true);
    wait_for_workers(&mut h);
    assert!(!*gate.timed_out.lock().unwrap());
}
