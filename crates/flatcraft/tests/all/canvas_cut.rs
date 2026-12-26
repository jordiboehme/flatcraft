//! The Prepare canvas draws what the knife will really cut: the document's
//! cut geometry (merged and visible outlines, outlined strokes, no
//! dropped slivers), built off the UI thread. Clicks still hit the
//! objects as drawn in their source.

use crate::common;

use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use common::RunPlan;
use common::{
    AppHarness, app, app_mut, click_at, harness, harness_with, import_square, session, to_layout,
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
    to_layout(&mut h);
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
    /// When a frame ended last ([`Gate::beat`]).
    last_frame: Arc<Mutex<Option<Instant>>>,
}

impl Gate {
    /// Waits until the gate opens or `stop` says so; true if stopped.
    fn wait(&self, stop: &dyn Fn() -> bool) -> bool {
        self.threads
            .lock()
            .unwrap()
            .push(std::thread::current().id());
        let (lock, cv) = &*self.open;
        let start = Instant::now();
        let mut open = lock.lock().unwrap();
        while !*open {
            if stop() {
                return true;
            }
            let since = self.last_frame.lock().unwrap().unwrap_or(start);
            if since.max(start).elapsed() > Duration::from_secs(30) {
                *self.timed_out.lock().unwrap() = true;
                return false;
            }
            open = cv.wait_timeout(open, Duration::from_millis(2)).unwrap().0;
        }
        false
    }

    /// A frame ended: the gate gives up only when one frame waits for it, not
    /// when many frames take long on a busy computer.
    fn beat(&self) {
        *self.last_frame.lock().unwrap() = Some(Instant::now());
    }

    fn set(&self, open: bool) {
        *self.open.0.lock().unwrap() = open;
        self.open.1.notify_all();
    }
}

/// The longest a frame may take: a frame that built the cut geometry of
/// these documents would take longer (a cold build takes about 0.8 s on a
/// fast machine, and each test checks that it does not fit). It leaves room
/// for a busy CI runner, where an ordinary frame took 273 ms.
const FRAME_LIMIT: Duration = Duration::from_millis(500);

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
        a.ui.prepare.cut_view.set_builder(move |input, stop| {
            if g.wait(stop) {
                return None;
            }
            input.cut_geometry_until(stop)
        });
        a
    });
    let ui_thread = std::thread::current().id();
    app_mut(&mut h).ui.workspace = Workspace::Layout;
    // Frames go on while the geometry is built: none of them waits for it. The gate
    // holds the build, so a frame that waited for it (or built it) would either run
    // into the gate's deadline or leave no build running.
    for _ in 0..10 {
        h.step();
    }
    assert!(app(&h).ui.prepare.cut_view.busy(), "still building");
    assert!(!*gate.timed_out.lock().unwrap());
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
        h.step();
        let drawn = app(&h).ui.prepare.canvas_drawn;
        assert_eq!(drawn.plain, 0, "{drawn:?}");
        assert!(drawn.pieces > 0);
    }
    assert!(app(&h).ui.prepare.cut_view.busy());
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
        a.ui.prepare.cut_view.set_builder(move |input, stop| {
            if g.wait(stop) {
                return None;
            }
            input.cut_geometry_until(stop)
        });
        a
    });
    to_layout(&mut h);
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

/// 400 overlapping circles in visible outline: each is clipped by the
/// ones in front, so a cold build of their cut geometry takes longer than
/// a frame may. The material was never cut (an empty cut log), so the Job
/// card's test cut looks for room on the mat too. No frame builds any of
/// it: not the canvas, not the import report, not the Cut workspace with
/// material cut from the back (its mirror question and flip), not the
/// troubleshooter's checklist.
///
/// With a `frame_limit` the frames are also timed, and a cold build must not fit in one
/// (the speed test below); without one the gate that holds the build is the proof: a
/// frame that built the geometry itself would leave the cache warm.
fn frames_over_400_visible_outlines(frame_limit: Option<Duration>) {
    use flatcraft_engine::troubleshoot::Symptom;
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let first = import(&s, r#"<circle cx="20" cy="20" r="6"/>"#, "disc");
    exec(
        &s,
        "object.duplicate",
        json!({ "ids": [first], "count": 399, "offset_mm": [4.0, 2.4] }),
    );
    exec(
        &s,
        "object.set_cut_options",
        json!({ "ids": [], "mode": "visible_outline" }),
    );
    exec(&s, "object.select", json!({ "ids": [] }));
    {
        let g = s.lock().unwrap();
        assert_eq!(g.doc().document.objects.len(), 400);
        assert!(!g.cut_log().has_cut(
            &g.materials.data,
            &g.doc().document.job.primary().material_id
        ));
        if let Some(limit) = frame_limit {
            // A cold build does not fit in a frame: it is still at work when
            // a frame's time is up.
            let input = flatcraft_engine::job::JobInput::of(&g).unwrap();
            let input = flatcraft_engine::job::JobInput {
                cut: Default::default(),
                ..input
            };
            let t = Instant::now();
            assert!(
                input.cut_geometry_until(&|| t.elapsed() > limit).is_none(),
                "a cold build fits in a frame: the test proves nothing"
            );
        }
    }
    let gate = Gate::default();
    let g = gate.clone();
    let mut h = harness_with(&dir, s.clone(), move |mut a| {
        a.ui.prepare.cut_view.set_builder(move |input, stop| {
            if g.wait(stop) {
                return None;
            }
            input.cut_geometry_until(stop)
        });
        a
    });
    // Frames after a change; the cache stays cold (the gate keeps the worker from
    // filling it), so nothing in them built it. With a limit, none is longer.
    let frames = |h: &mut AppHarness, what: &str| {
        let mut longest = Duration::ZERO;
        for _ in 0..10 {
            let t = Instant::now();
            h.step();
            longest = longest.max(t.elapsed());
            gate.beat();
        }
        if let Some(limit) = frame_limit {
            assert!(longest < limit, "{what}: {longest:?}");
        }
        assert!(
            s.lock().unwrap().current_cut_geometry().is_none(),
            "{what}: a frame built the cut geometry"
        );
    };
    let stale = |s: &SharedSession| {
        exec(s, "object.move", json!({ "ids": [first], "dx_mm": 0.5 }));
    };
    // The canvas and the Job card's test cut.
    stale(&s);
    app_mut(&mut h).ui.workspace = Workspace::Layout;
    frames(&mut h, "Prepare");
    assert!(s.lock().unwrap().current_cut_geometry().is_none());
    assert!(app(&h).ui.prepare.cut_view.busy());
    // The import report, checked again after a change.
    let doc = s.lock().unwrap().doc().id();
    let result = exec(
        &s,
        "object.import_svg",
        json!({ "svg": r#"<svg xmlns="http://www.w3.org/2000/svg" width="200mm" height="200mm" viewBox="0 0 200 200"><rect x="150" y="150" width="0.05" height="20"/></svg>"#, "name": "hair" }),
    );
    let card =
        flatcraft::ui::report::ImportCard::from_result(doc, "Imported 'hair'".into(), &result);
    app_mut(&mut h).ui.prepare.report = Some(card.expect("an import report"));
    stale(&s);
    frames(&mut h, "import report");
    // Cut, with material cut from the back: the mirror question.
    exec(
        &s,
        "job.set_material",
        json!({ "id": "heat-transfer-vinyl" }),
    );
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    frames(&mut h, "Cut with iron-on");
    // The troubleshooter's checklist.
    stale(&s);
    let ts = &mut app_mut(&mut h).ui.troubleshoot;
    ts.open = true;
    ts.symptom = Some(Symptom::WrongPlaceOrSize);
    frames(&mut h, "troubleshooter");
    assert!(!*gate.timed_out.lock().unwrap());
}

#[test]
fn no_frame_builds_the_cut_geometry_of_400_visible_outlines() {
    frames_over_400_visible_outlines(None);
}

#[test]
#[ignore = "speed test, run by hand: cargo test -p flatcraft --test all canvas_cut:: -- --ignored"]
fn no_frame_is_long_with_400_visible_outlines() {
    frames_over_400_visible_outlines(Some(FRAME_LIMIT));
}

#[test]
fn a_newer_change_stops_the_running_build() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let ids = overlapping(&s, "visible_outline");
    let gate = Gate::default();
    let g = gate.clone();
    let mut h = harness_with(&dir, s.clone(), move |mut a| {
        a.ui.prepare.cut_view.set_builder(move |input, stop| {
            if g.wait(stop) {
                return None;
            }
            input.cut_geometry_until(stop)
        });
        a
    });
    app_mut(&mut h).ui.workspace = Workspace::Layout;
    for _ in 0..3 {
        h.step();
    }
    assert_eq!(app(&h).ui.prepare.cut_view.started, 1);
    // A change while it runs: the old build is stopped, the new one runs.
    exec(&s, "object.move", json!({ "ids": [ids[0]], "dx_mm": 2.0 }));
    for _ in 0..3 {
        h.step();
    }
    let view = &mut app_mut(&mut h).ui.prepare.cut_view;
    assert_eq!((view.started, view.stopped), (2, 1));
    // The stopped one ends without the gate.
    let start = Instant::now();
    while app_mut(&mut h).ui.prepare.cut_view.stopping() > 0 {
        assert!(start.elapsed() < Duration::from_secs(10), "it did not stop");
        h.step();
    }
    gate.set(true);
    wait_for_workers(&mut h);
    let rev = s.lock().unwrap().doc().revision();
    let shown = app(&h).ui.prepare.cut_view.shown().unwrap().key;
    assert_eq!(shown.1, rev, "the newest state is drawn");
    assert_eq!(app(&h).ui.prepare.cut_view.started, 2, "no third build");
}

/// Steps frames until a label containing `text` shows.
fn wait_for_text(h: &mut AppHarness, text: &str) {
    use egui_kittest::kittest::Queryable as _;
    let start = Instant::now();
    while h.query_by_label_contains(text).is_none() {
        assert!(start.elapsed() < Duration::from_secs(10), "no {text:?}");
        h.step();
    }
}

#[test]
fn a_faint_object_says_why_nothing_of_it_is_cut() {
    use flatcraft::ui::cutview::FAINT_TITLE;
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import(
        &s,
        r#"<rect x="60" y="80" width="50" height="0.1"/>"#,
        "sliver",
    );
    // A small square under a bigger one in visible outline: all covered.
    let back = import(
        &s,
        r#"<rect x="130" y="130" width="10" height="10"/>"#,
        "back",
    );
    let front = import(
        &s,
        r#"<rect x="120" y="120" width="30" height="30"/>"#,
        "front",
    );
    exec(
        &s,
        "object.set_cut_options",
        json!({ "ids": [back, front], "mode": "visible_outline" }),
    );
    exec(&s, "object.select", json!({ "ids": [] }));
    let mut h = ready(&dir, s.clone());
    h.ctx
        .global_style_mut(|st| st.interaction.tooltip_delay = 0.0);
    assert_eq!(app(&h).ui.prepare.canvas_drawn.faint, 2);
    let view = app(&h).ui.prepare.view;
    h.hover_at(view.mm_to_screen(kurbo::Point::new(85.0, 80.05)));
    wait_for_text(&mut h, FAINT_TITLE);
    let width = flatcraft_engine::report::mm(0.125);
    wait_for_text(&mut h, &format!("thinner than {width}, too thin"));
    // The covered square lies under the front one, so the pointer over
    // it hits the front: its reason is read from the shown geometry.
    let shown = app(&h).ui.prepare.cut_view.shown().unwrap().clone();
    assert!(shown.faint_reason(back).contains("cover all of it"));
    // So the Objects list's row card says it first...
    // The row in the Objects list, the leftmost node of that name.
    let row = {
        use egui_kittest::kittest::Queryable as _;
        h.get_all_by_label("back")
            .map(|n| n.rect().center())
            .min_by(|a, b| a.x.total_cmp(&b.x))
            .unwrap()
    };
    h.hover_at(row);
    wait_for_text(&mut h, "cover all of it");
    // ...and so does the object inspector, in its Lines section's summary.
    exec(&s, "object.select", json!({ "ids": [back] }));
    wait_for_workers(&mut h);
    let summary = flatcraft::ui::inspector::object::cut_summary(&snapshot(&mut h));
    assert!(
        summary.ends_with(flatcraft::ui::inspector::object::NOTHING_CUT_NOTE),
        "{summary}"
    );
}

fn snapshot(h: &mut AppHarness) -> flatcraft::ui::prepare::Snapshot {
    let ctx = h.ctx.clone();
    flatcraft::ui::prepare::snapshot(app_mut(h), &ctx)
}

/// With the plan wanted in Prepare (the kept and waste overlay; the
/// troubleshooter and the import report want it the same way), the canvas
/// worker and the plan worker need the same cold cut geometry: one builds
/// it, the other waits for that build or takes it, so it is built once.
#[test]
fn the_canvas_and_the_plan_build_one_cold_cut_geometry() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    overlapping(&s, "merged_outline");
    let mut h = harness(&dir, s.clone(), false);
    app_mut(&mut h).ui.prepare.show_kept_waste = true;
    to_layout(&mut h);
    wait_for_workers(&mut h);
    assert!(
        app(&h).ui.prepare.cut_view.shown().is_some(),
        "the canvas got it"
    );
    assert!(app(&h).ui.cut.job().is_some(), "the plan got it");
    // The builds of this document state's key, so no other test counts.
    let key = {
        let st = s.lock().unwrap();
        (
            st.doc().id(),
            st.doc().revision(),
            st.profiles.revision(),
            st.materials.revision,
        )
    };
    assert_eq!(flatcraft_engine::job::cut_builds(key), 1);
}

/// The boxes, in mat mm, of the canvas's lines in the cut colour.
fn cut_boxes(h: &AppHarness) -> Vec<kurbo::Rect> {
    cut_lines(h)
        .into_iter()
        .filter(|l| !l.is_empty())
        .map(|l| {
            l.iter()
                .fold(kurbo::Rect::from_points(l[0], l[0]), |r, p| r.union_pt(*p))
        })
        .collect()
}

fn near(a: kurbo::Rect, b: kurbo::Rect) -> bool {
    (a.x0 - b.x0).abs() < 0.1
        && (a.y0 - b.y0).abs() < 0.1
        && (a.x1 - b.x1).abs() < 0.1
        && (a.y1 - b.y1).abs() < 0.1
}

#[test]
fn inside_a_merged_outline_the_object_shows_its_own_lines() {
    for (k, own) in [
        (1, kurbo::Rect::new(45.0, 45.0, 95.0, 95.0)),
        (0, kurbo::Rect::new(20.0, 20.0, 70.0, 70.0)),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let s = session(&dir);
        let ids = overlapping(&s, "merged_outline");
        let mut h = ready(&dir, s.clone());
        exec(&s, "object.select", json!({ "ids": [ids[k]] }));
        h.run_plan();
        h.key_press(egui::Key::Enter);
        h.run_plan();
        wait_for_workers(&mut h);
        assert_eq!(
            app(&h).ui.prepare.inside.as_ref().map(|i| i.id),
            Some(ids[k])
        );
        // Its own square, and no line of the weld: the others wait faint.
        let boxes = cut_boxes(&h);
        assert!(boxes.iter().any(|b| near(*b, own)), "{k}: {boxes:?}");
        assert!(boxes.iter().all(|b| near(*b, own)), "{k}: {boxes:?}");
    }
}
