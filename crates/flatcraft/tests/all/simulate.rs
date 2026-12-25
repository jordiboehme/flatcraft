//! The simulation view of the Cut workspace, driven through egui_kittest.

use crate::common;
use common::RunPlan;

use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use common::{AppHarness, app, app_mut, harness, painted, painted_texts, session};
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use flatcraft::ui::Workspace;
use flatcraft::ui::simulate::{self as sim, quality_color, tip_colour};
use flatcraft::ui::theme::Tokens;
use flatcraft_engine::session::{Origin, UnlockedHook};
use flatcraft_mcp::SharedSession;
use flatcraft_sim::END_TO_END_LIMIT_MM;
use serde_json::{Value, json};

fn run(s: &SharedSession, cmd: &str, params: Value) -> Value {
    s.lock()
        .unwrap()
        .execute(cmd, params, Origin::User)
        .unwrap()
}

/// A session with a plotter preset `id` that inherits File Output with
/// the knife compensation `knife` and a blade offset of 0.3 mm, picked
/// for the job.
fn plotter_session(dir: &tempfile::TempDir, id: &str, knife: &str) -> SharedSession {
    let plotters = dir.path().join("profiles").join("plotters");
    std::fs::create_dir_all(&plotters).unwrap();
    std::fs::write(
        plotters.join(format!("{id}.toml")),
        format!(
            "id = \"{id}\"\nname = \"{id}\"\ninherits = \"file-output-gpgl-cameo2\"\nknife_compensation = {knife}\nblade_offset_mm = 0.3\n"
        ),
    )
    .unwrap();
    let s = session(dir);
    run(&s, "job.set_plotter", json!({ "id": id }));
    s
}

const HOST: &str = "{ Host = { offset_mm = 0.3, pivot_threshold_deg = 0.0 } }";
/// Host compensation that turns the blade only around corners sharper
/// than 90 degrees, so never around a square's: its corners come out
/// short, the simulation finds spots, and the plan has no warning.
const BAD_HOST: &str = "{ Host = { offset_mm = 0.3, pivot_threshold_deg = 90.0 } }";
const PEN: &str = "\"None\"";

fn import(s: &SharedSession, svg: &str) {
    run(
        s,
        "object.import_svg",
        json!({ "svg": svg, "name": "shape" }),
    );
}

/// Opens the simulation view, as the Compare strategies link does.
fn open_simulation(h: &mut AppHarness) {
    let ctx = h.ctx.clone();
    app_mut(h).apply(&ctx, vec![flatcraft::ui::Action::ShowSimulation]);
}

fn to_simulate(h: &mut AppHarness) {
    app_mut(h).ui.workspace = Workspace::Prepare;
    h.run_plan();
    open_simulation(h);
    h.run_plan();
    assert!(app(h).ui.cut.sim_view);
}

/// The simulation's status line, as its heading shows it.
fn simulate_status(h: &mut AppHarness) -> String {
    let ctx = h.ctx.clone();
    let snap = flatcraft::ui::prepare::snapshot(app_mut(h), &ctx);
    let line = flatcraft::ui::cut::sim_status_line(&app(h).ui.cut, &snap);
    assert!(
        h.query_by_label(flatcraft::ui::cut::SIMULATION_TITLE)
            .is_some()
    );
    line
}

#[test]
fn simulate_stage_runs_and_shows_grade() {
    let dir = tempfile::tempdir().unwrap();
    let s = plotter_session(&dir, "host", HOST);
    common::import_square(&s);
    let mut h = harness(&dir, s.clone(), false);
    to_simulate(&mut h);
    assert!(h.query_by_label("Good").is_some(), "no grade shown");
    assert!(h.query_by_label("100 % of the line on target").is_some());
    assert!(h.query_by_label("Time (estimate)").is_some());
    assert!(h.query_by_label(sim::COMPARE).is_some());
    assert_eq!(simulate_status(&mut h), "Good · 100 % on target");
    // The run is the document's last simulation, so an agent reads the
    // same grade.
    let stored = s.lock().unwrap().last_sim().cloned().expect("stored");
    assert_eq!(stored.grade(), Some(flatcraft_sim::Grade::Good));
    // Painted on the mat in the mat's green.
    let mat = flatcraft::ui::canvas::mat_rgb(&{
        let ctx = h.ctx.clone();
        flatcraft::ui::prepare::snapshot(app_mut(&mut h), &ctx)
    });
    let green = tip_colour(mat, 0.0).unwrap();
    let has_green = painted(&h).iter().any(|s| match s {
        egui::Shape::Path(p) => p.stroke.color == egui::epaint::ColorMode::Solid(green),
        _ => false,
    });
    assert!(has_green, "no tip drawn in green");
}

#[test]
fn firmware_mode_shows_commanded_path_note() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    // File Output steers the blade in its firmware (FC18).
    common::import_square(&s);
    let mut h = harness(&dir, s, false);
    to_simulate(&mut h);
    // Nothing is graded; the teaching card says why, in other words than
    // the canvas: no sentence shows twice.
    assert!(h.query_by_label(sim::FIRMWARE_TEACH).is_some());
    assert!(h.query_by_label(sim::SHOW_HOST).is_some());
    let texts = painted_texts(&h);
    for line in [sim::FIRMWARE_CANVAS, sim::FIRMWARE_TEACH] {
        assert_eq!(texts.iter().filter(|t| *t == line).count(), 1, "{line}");
    }
    assert!(
        h.query_by_label(sim::FIRMWARE_CANVAS).is_none(),
        "not in the panel"
    );
    assert!(h.query_by_label("Path sent to the plotter").is_some());
    assert!(painted_texts(&h).contains(&sim::FIRMWARE_CANVAS.to_string()));
    assert_eq!(simulate_status(&mut h), "Not graded");
    // The sent path plays: the timeline is enabled.
    assert!(!h.get_by_label("Time").accesskit_node().is_disabled());
    assert!(!h.get_by_label("Play").accesskit_node().is_disabled());
}

#[test]
fn firmware_mode_plays_the_sent_path() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    common::import_square(&s);
    let mut h = harness(&dir, s, false);
    to_simulate(&mut h);
    // The clock runs over the sent path: its travel and its cuts.
    let ctx = h.ctx.clone();
    let snap = flatcraft::ui::prepare::snapshot(app_mut(&mut h), &ctx);
    let cur = app(&h).ui.cut.sim.current(&snap).cloned().unwrap().unwrap();
    assert!(cur.run.result.is_none(), "firmware mode");
    let c = cur.run.commanded;
    let clock = app(&h).ui.cut.sim.clock;
    assert!((clock.total_mm - (c.travel_mm + c.cut_mm)).abs() < 1e-9);
    assert_eq!(clock.t_mm, clock.total_mm, "a new run shows all of it");
    let (all, total) = app(&h).ui.cut.sim.drawn_down;
    assert_eq!((all, total), (c.segments, c.segments));
    // Play starts from the start; frames draw more of the path.
    h.get_by_label("Play").click();
    h.step();
    h.step();
    assert!(app(&h).ui.cut.sim.clock.playing.is_some());
    let first = app(&h).ui.cut.sim.drawn_down.0;
    assert!(first < total, "{first} of {total}");
    let start = Instant::now();
    while app(&h).ui.cut.sim.drawn_down.0 <= first {
        assert!(start.elapsed() < Duration::from_secs(10), "playback stuck");
        h.step();
    }
    // Scrubbing halfway draws the first part of the path only.
    h.get_by_label("Stop playback").click();
    h.step();
    h.step();
    app_mut(&mut h).ui.cut.sim.clock.t_mm = c.travel_mm.min(clock.total_mm) / 4.0;
    h.step();
    assert!(app(&h).ui.cut.sim.drawn_down.0 < total);
    // The end of the slider is the end of the last move: 100 % drawn
    // exactly there, and not a hair before.
    let total_mm = app(&h).ui.cut.sim.clock.total_mm;
    app_mut(&mut h).ui.cut.sim.clock.t_mm = total_mm;
    h.step();
    assert_eq!(app(&h).ui.cut.sim.drawn_down, (total, total));
    app_mut(&mut h).ui.cut.sim.clock.t_mm = total_mm - 0.01;
    h.step();
    assert_eq!(app(&h).ui.cut.sim.drawn_down.0, total - 1);
    // Played to the end, it stops with all of it drawn.
    app_mut(&mut h).ui.cut.sim.clock.speed = 4.0;
    h.get_by_label("Play").click();
    let start = Instant::now();
    loop {
        h.step();
        let clock = app(&h).ui.cut.sim.clock;
        if clock.playing.is_none() && clock.t_mm >= clock.total_mm {
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(20), "playback stuck");
    }
    h.step();
    assert_eq!(app(&h).ui.cut.sim.drawn_down, (total, total));
    // No grade and no deviation colours: nothing green on the mat.
    let mat = flatcraft::ui::canvas::mat_rgb(&snap);
    let colours: Vec<_> = (0..3)
        .map(|i| tip_colour(mat, [0.0, 0.1, 1.0][i]).unwrap())
        .collect();
    let graded = painted(&h).iter().any(|s| match s {
        egui::Shape::Path(p) => colours
            .iter()
            .any(|c| p.stroke.color == egui::epaint::ColorMode::Solid(*c)),
        _ => false,
    });
    assert!(!graded, "a deviation colour is painted");
    for word in ["Good", "Fair", "Poor"] {
        assert!(h.query_by_label(word).is_none(), "{word}");
    }
    assert!(h.query_by_label(sim::FIRMWARE_TEACH).is_some());
}

#[test]
fn timeline_scrubs_simulation_time() {
    let dir = tempfile::tempdir().unwrap();
    let s = plotter_session(&dir, "host", HOST);
    common::import_square(&s);
    let mut h = harness(&dir, s, false);
    to_simulate(&mut h);
    let clock = app(&h).ui.cut.sim.clock;
    assert!(clock.total_mm > 0.0);
    assert_eq!(clock.t_mm, clock.total_mm, "a new run shows all of it");
    let (all, total) = app(&h).ui.cut.sim.drawn_down;
    assert_eq!(all, total);
    app_mut(&mut h).ui.cut.sim.clock.t_mm = clock.total_mm / 2.0;
    h.run_plan();
    let (drawn, total) = app(&h).ui.cut.sim.drawn_down;
    let share = drawn as f64 / total as f64;
    assert!((0.4..=0.6).contains(&share), "{drawn} of {total}");
    // The Path stage keeps its toolpath index.
    assert_eq!(app(&h).ui.cut.timeline.index, app(&h).ui.cut.timeline.total);
    // Play runs from the start at the chosen speed.
    h.get_by_label("Speed 4x").click();
    h.run_plan();
    assert_eq!(app(&h).ui.cut.sim.clock.speed, 4.0);
}

#[test]
fn quality_color_thresholds() {
    for t in [Tokens::light(), Tokens::dark()] {
        let l = END_TO_END_LIMIT_MM as f32;
        assert_eq!(quality_color(0.0, &t), Some(t.quality_good));
        assert_eq!(quality_color(l, &t), Some(t.quality_good));
        assert_eq!(quality_color(l * 1.01, &t), Some(t.quality_warn));
        assert_eq!(quality_color(2.0 * l, &t), Some(t.quality_warn));
        assert_eq!(quality_color(2.0 * l * 1.01, &t), Some(t.quality_bad));
        assert_eq!(quality_color(f32::NAN, &t), None);
    }
    // On the mat: the engine preview's colours, none for NaN.
    let paper = [0xFB, 0xF4, 0xE4];
    let [g, a, r] = flatcraft_core::colour::deviation_colours(paper)
        .map(|c| egui::Color32::from_rgb(c[0], c[1], c[2]));
    let l = END_TO_END_LIMIT_MM as f32;
    assert_eq!(tip_colour(paper, l), Some(g));
    assert_eq!(tip_colour(paper, l * 1.5), Some(a));
    assert_eq!(tip_colour(paper, l * 3.0), Some(r));
    assert_eq!(tip_colour(paper, f32::NAN), None);
}

/// Blocks every simulation until `release` sends; a test that waits on a
/// worker never hangs: the gate opens by itself after a while.
fn gate(s: &SharedSession) -> mpsc::Sender<()> {
    gate_with_entry(s).0
}

/// [`gate`], plus a receiver that gets a message each time a simulation
/// reaches the gate, so a test waits for that event, not for wall time.
fn gate_with_entry(s: &SharedSession) -> (mpsc::Sender<()>, mpsc::Receiver<()>) {
    let (tx, rx) = mpsc::channel::<()>();
    let (entered_tx, entered_rx) = mpsc::channel::<()>();
    let rx = Arc::new(Mutex::new(rx));
    let entered_tx = Mutex::new(entered_tx);
    s.lock().unwrap().unlocked_hook = Some(UnlockedHook(Arc::new(move |id| {
        if id == "job.simulate" {
            let _ = entered_tx.lock().unwrap().send(());
            let _ = rx.lock().unwrap().recv_timeout(Duration::from_secs(60));
        }
    })));
    (tx, entered_rx)
}

#[test]
fn simulation_runs_off_the_ui_thread() {
    let dir = tempfile::tempdir().unwrap();
    let s = plotter_session(&dir, "host", HOST);
    // One square: the gate holds the simulation, so it needs no size to be
    // slow, and after the gate it ends quickly on a loaded machine too.
    common::import_square(&s);
    let mut h = harness(&dir, s.clone(), false);
    // The gate first: in Cut a host job is simulated at once (the quiet
    // quality check), so the run would be done before the view opens.
    let (release, entered) = gate_with_entry(&s);
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    open_simulation(&mut h);
    // Step until the worker holds the simulation at the gate. The event
    // ends the wait, not a time: a loaded machine only takes more frames.
    let mut frames = 0;
    while entered.try_recv().is_err() {
        h.step();
        frames += 1;
        assert!(frames < 100_000, "the simulation never started");
        std::thread::sleep(Duration::from_millis(1));
    }
    // The worker holds the simulation and the frames come back anyway:
    // run in the frame, a step would wait for the gate.
    h.step();
    h.step();
    assert!(app(&h).ui.cut.sim.simulating());
    assert!(painted_texts(&h).contains(&sim::SIMULATING.to_string()));
    assert_eq!(simulate_status(&mut h), sim::SIMULATING);
    release.send(()).unwrap();
    h.run_plan();
    assert!(!app(&h).ui.cut.sim.simulating());
    assert!(h.query_by_label("Worst miss").is_some());
}

#[test]
fn a_change_while_simulating_never_shows_the_old_run() {
    let dir = tempfile::tempdir().unwrap();
    let s = plotter_session(&dir, "host", HOST);
    let id = common::import_square(&s);
    let mut h = harness(&dir, s.clone(), false);
    // The gate first: in Cut a host job is simulated at once.
    let (release, entered) = gate_with_entry(&s);
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    open_simulation(&mut h);
    h.step();
    entered.recv_timeout(Duration::from_secs(10)).unwrap();
    h.step();
    assert!(app(&h).ui.cut.sim.simulating());
    run(
        &s,
        "object.move",
        json!({ "ids": [id], "dx_mm": 5.0, "dy_mm": 0.0 }),
    );
    release.send(()).unwrap();
    release.send(()).unwrap();
    h.run_plan();
    // The run of the moved square is the one shown and stored.
    let rev = s.lock().unwrap().doc().revision();
    let ctx = h.ctx.clone();
    let snap = flatcraft::ui::prepare::snapshot(app_mut(&mut h), &ctx);
    let cur = app(&h).ui.cut.sim.current(&snap).cloned().unwrap().unwrap();
    assert_eq!(cur.run.key.doc_revision, rev);
    assert!(app(&h).ui.cut.sim.computed >= 2);
    assert_eq!(s.lock().unwrap().last_sim().unwrap().key.doc_revision, rev);
}

#[test]
fn worst_spots_are_ringed_and_centre_the_view() {
    let dir = tempfile::tempdir().unwrap();
    // A knife with no compensation cuts the corners short.
    let s = plotter_session(&dir, "pen", PEN);
    common::import_square(&s);
    let mut h = harness(&dir, s, false);
    to_simulate(&mut h);
    let ctx = h.ctx.clone();
    let snap = flatcraft::ui::prepare::snapshot(app_mut(&mut h), &ctx);
    let cur = app(&h).ui.cut.sim.current(&snap).cloned().unwrap().unwrap();
    assert!(
        !cur.spots.is_empty(),
        "an uncompensated square has bad spots"
    );
    // The grade comes with the reason that decided it, the score after it
    // as the share on target: never "Poor - score 98".
    let m = &cur.run.result.as_ref().unwrap().metrics;
    let line = sim::grade_line(m);
    assert!(line.contains(": "), "{line}");
    assert!(h.query_by_label(&line).is_some(), "{line} not shown");
    assert!(
        h.query_by_label(&sim::on_target_text(m.on_target_pct))
            .is_some()
    );
    let status = simulate_status(&mut h);
    assert_eq!(status, sim::grade_short(m));
    assert!(!status.contains("score"), "{status}");
    // The pen mode warning says what is simulated.
    assert!(h.query_by_label_contains("no knife compensation").is_some());
    let at = cur.spots[0].at;
    let ring = h.get_by_label(&sim::spot_name(0)).rect().center();
    h.get_by_label(&sim::spot_name(0)).click();
    h.run_plan();
    let view = app(&h).ui.cut.view;
    let rect = app(&h).ui.cut.canvas_rect;
    let now = view.mm_to_screen(at);
    assert!(
        now.distance(rect.center()) < 1.0,
        "{now:?} vs {:?}",
        rect.center()
    );
    assert!(now.distance(ring) > 1.0 || ring.distance(rect.center()) < 1.0);
    assert!(view.px_per_mm >= 8.0);
}

/// A failed comparison says why, with a card, and the button stays to try
/// again.
#[test]
fn a_failed_compare_can_be_tried_again() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let dir = tempfile::tempdir().unwrap();
    let s = plotter_session(&dir, "host", HOST);
    import(
        &s,
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="200mm" height="200mm" viewBox="0 0 200 200"><rect x="10" y="10" width="40" height="40"/></svg>"#,
    );
    let mut h = harness(&dir, s.clone(), false);
    to_simulate(&mut h);
    // Fast fails until the test lets it through.
    let broken = Arc::new(AtomicBool::new(true));
    let b = broken.clone();
    app_mut(&mut h).ui.cut.sim.set_computer(move |input| {
        if b.load(Ordering::SeqCst) && input.strategy == flatcraft_core::document::CutStrategy::Fast
        {
            return Err(flatcraft_engine::CommandError::Failed(
                "The comparison broke. Try again.".into(),
            ));
        }
        flatcraft_engine::simulate::compute(input)
    });
    h.get_by_label(sim::COMPARE).click();
    common::wait_until(&mut h, |a| a.ui.cut.sim.comparing());
    h.get_by_label_contains("The comparison broke. Try again.");
    assert!(h.query_by_label("Use Fast").is_none());
    broken.store(false, Ordering::SeqCst);
    h.get_by_label(sim::COMPARE).click();
    common::wait_until(&mut h, |a| a.ui.cut.sim.comparing());
    assert!(
        h.query_by_label("The comparison broke. Try again.")
            .is_none()
    );
    h.get_by_label("Use Fast");
    assert!(!sim::COMPARE_FAILED_CARD.contains('\u{2014}'));
}

#[test]
fn compare_strategies_lists_all_three_and_uses_one() {
    let dir = tempfile::tempdir().unwrap();
    let s = plotter_session(&dir, "host", HOST);
    import(
        &s,
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="200mm" height="200mm" viewBox="0 0 200 200"><rect x="10" y="10" width="40" height="40"/><rect x="20" y="20" width="10" height="10"/><rect x="80" y="10" width="20" height="20"/></svg>"#,
    );
    let mut h = harness(&dir, s.clone(), false);
    to_simulate(&mut h);
    h.get_by_label(sim::COMPARE).click();
    h.run_plan();
    for name in ["Quality", "Fast", "Outlines last"] {
        assert!(h.query_by_label(name).is_some(), "{name} row");
    }
    assert!(h.query_by_label("Use Fast").is_some());
    h.get_by_label("Use Fast").click();
    h.run_plan();
    assert_eq!(
        s.lock().unwrap().doc().document.job.primary().strategy,
        flatcraft_core::document::CutStrategy::Fast
    );
    // The table was for the old state: it is gone, and the new strategy
    // is simulated.
    assert!(h.query_by_label("Use Fast").is_none());
    assert_eq!(
        s.lock().unwrap().last_sim().unwrap().strategy,
        flatcraft_core::document::CutStrategy::Fast
    );
}

/// The offset of the blade is no part of the design: a compare from before it
/// changed is gone, and a new one cuts with the new offset.
#[test]
fn a_compare_follows_a_changed_offset_of_the_blade() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let (machine, blade) = common::jinka_with_blade(&s, 0.3);
    import(&s, common::SQUARES);
    let mut h = harness(&dir, s.clone(), false);
    to_simulate(&mut h);
    let offsets = |h: &mut AppHarness| {
        let ctx = h.ctx.clone();
        let snap = flatcraft::ui::prepare::snapshot(app_mut(h), &ctx);
        let rows = app(h).ui.cut.sim.compared(&snap)?.as_ref().unwrap();
        let of = |r: &Arc<flatcraft_engine::simulate::SimRun>| r.job.built_for.blade_offset_mm;
        Some(rows.iter().map(of).collect::<Vec<_>>())
    };
    h.get_by_label(sim::COMPARE).click();
    h.run_plan();
    assert_eq!(offsets(&mut h), Some(vec![0.3; 3]));
    let wide = flatcraft_engine::machine_tools::ToolChange::Offset(0.9);
    (s.lock().unwrap())
        .change_tool(&machine, &blade, wide)
        .unwrap();
    h.run_plan();
    assert_eq!(offsets(&mut h), None, "the grades of the old offset");
    h.get_by_label(sim::COMPARE).click();
    h.run_plan();
    assert_eq!(offsets(&mut h), Some(vec![0.9; 3]));
}

#[test]
fn the_simulation_view_never_shows_an_old_grade() {
    let dir = tempfile::tempdir().unwrap();
    let s = plotter_session(&dir, "host", HOST);
    let id = common::import_square(&s);
    let mut h = harness(&dir, s.clone(), false);
    to_simulate(&mut h);
    assert!(simulate_status(&mut h).starts_with("Good"));
    let release = gate(&s);
    run(
        &s,
        "object.move",
        json!({ "ids": [id], "dx_mm": 5.0, "dy_mm": 0.0 }),
    );
    h.step();
    h.step();
    assert!(app(&h).ui.cut.sim.simulating());
    // The new state may grade differently: the heading says it is working.
    assert_eq!(simulate_status(&mut h), sim::SIMULATING);
    assert!(!painted_texts(&h).iter().any(|t| t.starts_with("Good")));
    release.send(()).unwrap();
    h.run_plan();
    assert!(simulate_status(&mut h).starts_with("Good"));
}

#[test]
fn a_run_of_another_document_is_never_drawn() {
    let dir = tempfile::tempdir().unwrap();
    let s = plotter_session(&dir, "host", HOST);
    common::import_square(&s);
    let mut h = harness(&dir, s.clone(), false);
    to_simulate(&mut h);
    let release = gate(&s);
    run(&s, "document.new", json!({}));
    run(&s, "job.set_plotter", json!({ "id": "host" }));
    common::import_square(&s);
    // Another document closes the view; opened again for it, it runs.
    h.step();
    assert!(!app(&h).ui.cut.sim_view);
    open_simulation(&mut h);
    h.step();
    h.step();
    assert!(app(&h).ui.cut.sim.simulating());
    assert!(
        app(&h).ui.cut.sim.previous.is_none(),
        "the faded run belongs to the other document"
    );
    release.send(()).unwrap();
    h.run_plan();
}

#[test]
fn use_in_the_comparison_is_one_undo_step() {
    let dir = tempfile::tempdir().unwrap();
    let s = plotter_session(&dir, "host", HOST);
    common::import_square(&s);
    let mut h = harness(&dir, s.clone(), false);
    to_simulate(&mut h);
    let before = common::undo_len(&s);
    h.get_by_label(sim::COMPARE).click();
    h.run_plan();
    h.get_by_label("Use Fast").click();
    h.run_plan();
    assert_eq!(common::undo_len(&s), before + 1);
    run(&s, "edit.undo", json!({}));
    h.run_plan();
    assert_eq!(
        s.lock().unwrap().doc().document.job.primary().strategy,
        flatcraft_core::document::CutStrategy::Quality
    );
}

#[test]
fn play_draws_the_cut_as_it_goes() {
    let dir = tempfile::tempdir().unwrap();
    let s = plotter_session(&dir, "host", HOST);
    common::import_square(&s);
    let mut h = harness(&dir, s, false);
    to_simulate(&mut h);
    let total = app(&h).ui.cut.sim.drawn_down.1;
    h.get_by_label("Play").click();
    // The click lands, then playback starts from the start.
    h.step();
    h.step();
    let clock = app(&h).ui.cut.sim.clock;
    assert!(clock.playing.is_some());
    let first = app(&h).ui.cut.sim.drawn_down.0;
    assert!(first < total, "{first} of {total}");
    // Frames advance the input time: the drawn part grows.
    let start = Instant::now();
    while app(&h).ui.cut.sim.drawn_down.0 <= first {
        assert!(start.elapsed() < Duration::from_secs(10), "playback stuck");
        h.step();
    }
    assert!(app(&h).ui.cut.sim.clock.t_mm > clock.t_mm);
    // Stop keeps the place.
    h.get_by_label("Stop playback").click();
    h.step();
    h.step();
    let at = app(&h).ui.cut.sim.clock.t_mm;
    h.step();
    assert_eq!(app(&h).ui.cut.sim.clock.t_mm, at);
    assert!(app(&h).ui.cut.sim.clock.playing.is_none());
}

/// Where the Cut bar's groups (their footers), the simulation's heading
/// and the Send button are.
fn tab_rects(h: &AppHarness) -> Vec<egui::Rect> {
    let mut v: Vec<egui::Rect> = flatcraft::ui::cut_bar::GROUPS
        .iter()
        .map(|g| {
            h.get_by_label(&flatcraft::ui::cut_bar::footer_name(*g))
                .rect()
        })
        .collect();
    v.push(h.get_by_label(flatcraft::ui::cut::SIMULATION_TITLE).rect());
    v.push(h.get_by_label("Send to File Output").rect());
    v
}

#[test]
fn the_bar_keeps_its_layout_while_simulating() {
    let dir = tempfile::tempdir().unwrap();
    let s = plotter_session(&dir, "host", HOST);
    let id = common::import_square(&s);
    let mut h = harness(&dir, s.clone(), false);
    to_simulate(&mut h);
    let good = simulate_status(&mut h);
    assert!(good.starts_with("Good"), "{good}");
    let before = tab_rects(&h);
    let release = gate(&s);
    run(
        &s,
        "object.move",
        json!({ "ids": [id], "dx_mm": 5.0, "dy_mm": 0.0 }),
    );
    // Every frame of the run: "Simulating..." in the heading's one line,
    // so nothing moves.
    let mut simulating = 0;
    for _ in 0..6 {
        h.step();
        if painted_texts(&h).contains(&sim::SIMULATING.to_string()) {
            simulating += 1;
        }
        assert_eq!(tab_rects(&h), before);
    }
    assert!(simulating > 0, "the run was never shown as running");
    release.send(()).unwrap();
    h.run_plan();
    assert_eq!(simulate_status(&mut h), good);
    assert_eq!(tab_rects(&h), before);
}

/// Starts a comparison whose other strategies wait for a gate, goes Home
/// while it runs, opens the gate and waits until it ended there.
fn compare_ending_on_home(dir: &tempfile::TempDir) -> (SharedSession, u64, AppHarness) {
    let s = plotter_session(dir, "host", HOST);
    let id = common::import_square(&s);
    let mut h = harness(dir, s.clone(), false);
    to_simulate(&mut h);
    // The other strategies wait for the gate, like a slow machine. The
    // document's own strategy was simulated above and is reused.
    let others = flatcraft_engine::simulate::STRATEGIES.len() - 1;
    let (release, gate) = mpsc::channel::<()>();
    let (entered_tx, entered) = mpsc::channel::<()>();
    let gate = Mutex::new(gate);
    let entered_tx = Mutex::new(entered_tx);
    app_mut(&mut h).ui.cut.sim.set_computer(move |input| {
        let _ = entered_tx.lock().unwrap().send(());
        let _ = gate.lock().unwrap().recv_timeout(Duration::from_secs(60));
        flatcraft_engine::simulate::compute(input)
    });
    h.get_by_label(sim::COMPARE).click();
    let mut frames = 0;
    while entered.try_recv().is_err() {
        h.step();
        frames += 1;
        assert!(frames < 100_000, "the comparison never started");
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(app(&h).ui.cut.sim.busy());
    // Home while it runs; it ends there.
    h.get_by_role_and_label(Role::Button, "Home").click();
    h.step();
    assert_eq!(app(&h).ui.workspace, Workspace::Home);
    for _ in 0..others {
        release.send(()).unwrap();
    }
    common::wait_until(&mut h, |a| a.ui.cut.sim.busy());
    assert_eq!(app(&h).ui.workspace, Workspace::Home);
    (s, id, h)
}

#[test]
fn a_comparison_that_ends_on_home_frees_the_worker() {
    let dir = tempfile::tempdir().unwrap();
    let (_s, _id, mut h) = compare_ending_on_home(&dir);
    // Home closed the simulation view; opened again, the comparison of
    // the unchanged document shows.
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    h.run_plan();
    assert!(!app(&h).ui.cut.sim_view, "leaving Cut closed it");
    open_simulation(&mut h);
    h.run_plan();
    assert!(app(&h).ui.cut.sim_view);
    assert!(h.query_by_label("Use Fast").is_some());
}

#[test]
fn a_comparison_kept_on_home_is_dropped_when_the_document_changed() {
    let dir = tempfile::tempdir().unwrap();
    let (s, id, mut h) = compare_ending_on_home(&dir);
    // The square moves while Home shows: the comparison is of an old state.
    run(
        &s,
        "object.move",
        json!({ "ids": [id], "dx_mm": 5.0, "dy_mm": 0.0 }),
    );
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    h.run_plan();
    open_simulation(&mut h);
    h.run_plan();
    assert!(app(&h).ui.cut.sim_view);
    assert!(h.query_by_label("Use Fast").is_none(), "no stale rows");
    let ctx = h.ctx.clone();
    let snap = flatcraft::ui::prepare::snapshot(app_mut(&mut h), &ctx);
    assert!(app(&h).ui.cut.sim.compared(&snap).is_none());
    // The button asks again.
    h.get_by_label(sim::COMPARE);
}

/// Where the simulation's sections' headers are.
fn section_rects(h: &AppHarness) -> Vec<egui::Rect> {
    ["Numbers", "Hints", "Worst spots", "Strategies", "Legend"]
        .iter()
        .map(|t| h.get_by_role_and_label(Role::Button, t).rect())
        .collect()
}

#[test]
fn the_sections_stay_in_place_while_a_run_goes() {
    let dir = tempfile::tempdir().unwrap();
    let s = plotter_session(&dir, "host", HOST);
    let id = common::import_square(&s);
    let mut h = harness(&dir, s.clone(), false);
    to_simulate(&mut h);
    let landed = section_rects(&h);
    let (release, entered) = gate_with_entry(&s);
    // An edit: the run of the new state waits at the gate.
    run(
        &s,
        "object.move",
        json!({ "ids": [id], "dx_mm": 5.0, "dy_mm": 0.0 }),
    );
    h.step();
    assert_eq!(section_rects(&h), landed, "the edit");
    entered.recv_timeout(Duration::from_secs(10)).unwrap();
    for _ in 0..4 {
        h.step();
        assert!(app(&h).ui.cut.sim.simulating());
        // The run before, faded, under "Simulating...".
        assert!(painted_texts(&h).contains(&sim::SIMULATING.to_string()));
        assert_eq!(section_rects(&h), landed, "the run");
    }
    release.send(()).unwrap();
    h.run_plan();
    assert!(!app(&h).ui.cut.sim.simulating());
    assert_eq!(section_rects(&h), landed, "landed");
}

/// Opens Simulate with the first run of `s` held at the gate, checks
/// that the placeholder panel shows, lets the run land and checks that
/// no section header moved. Only for a clean run: a run with hints, worst
/// spots or a grade line that wraps (a pen on a square, say) has taller
/// sections than the placeholder can know of, and moves them by design.
fn first_run_keeps_the_headers(dir: &tempfile::TempDir, s: &SharedSession) {
    common::import_square(s);
    let mut h = harness(dir, s.clone(), false);
    // No run before: the gate holds the first one, so the view shows the
    // placeholder panel ("..." in every section) until it lands.
    let (release, entered) = gate_with_entry(s);
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    open_simulation(&mut h);
    let mut frames = 0;
    while entered.try_recv().is_err() {
        h.step();
        frames += 1;
        assert!(frames < 100_000, "the simulation never started");
        std::thread::sleep(Duration::from_millis(1));
    }
    h.step();
    h.step();
    assert!(app(&h).ui.cut.sim.simulating());
    assert!(app_mut(&mut h).ui.cut.sim.faded().is_none(), "a run before");
    let placeholder = section_rects(&h);
    assert!(
        h.get_by_role_and_label(Role::Button, sim::COMPARE)
            .accesskit_node()
            .is_disabled(),
        "the placeholder's Compare is dimmed"
    );
    release.send(()).unwrap();
    // A firmware run is followed by FlatCraft's correction, through the
    // same gate.
    let _ = release.send(());
    h.run_plan();
    assert!(!app(&h).ui.cut.sim.simulating());
    // Landed: the placeholder's Compare button is dimmed, the run's is not.
    assert!(
        !h.get_by_role_and_label(Role::Button, sim::COMPARE)
            .accesskit_node()
            .is_disabled(),
        "the run did not land"
    );
    assert_eq!(section_rects(&h), placeholder, "the first run landed");
}

#[test]
fn header_rect_does_not_jump_on_the_first_run() {
    let dir = tempfile::tempdir().unwrap();
    let s = plotter_session(&dir, "host", HOST);
    first_run_keeps_the_headers(&dir, &s);
}

#[test]
fn header_rect_does_not_jump_on_the_first_firmware_run() {
    let dir = tempfile::tempdir().unwrap();
    // File Output steers the blade in its firmware (FC18).
    let s = session(&dir);
    first_run_keeps_the_headers(&dir, &s);
}

// ------------------------------------------------ the simulator as a device

/// A session whose job goes to the simulator of a USB plotter preset
/// "usb-host" (it inherits the Cameo 2) with the knife compensation
/// `knife`. Its Send button reads "Send to Simulator (usb-host)".
fn simulator_session(dir: &tempfile::TempDir, knife: &str) -> SharedSession {
    let plotters = dir.path().join("profiles").join("plotters");
    std::fs::create_dir_all(&plotters).unwrap();
    std::fs::write(
        plotters.join("usb-host.toml"),
        format!(
            "id = \"usb-host\"\nname = \"usb-host\"\ninherits = \"silhouette-cameo-2\"\nknife_compensation = {knife}\nblade_offset_mm = 0.3\n"
        ),
    )
    .unwrap();
    let s = session(dir);
    run(&s, "job.set_plotter", json!({ "id": "simulator:usb-host" }));
    s
}

const SEND_TO_SIM: &str = "Send to Simulator (usb-host)";

/// Waits until the send that was clicked landed.
fn wait_for_send(h: &mut AppHarness) {
    common::wait_for_long(h);
    h.run_plan();
}

/// The Jobs preview's playback of a Simulator job.
fn jobs_sim(h: &AppHarness) -> &sim::SimState {
    &app(h).ui.jobs.sim
}

/// A send to the Simulator switches to Jobs, picks its job and plays it
/// in the preview with the playback bar under it; Prepare's simulation
/// view stays closed. A send from the menu does the same.
#[test]
fn a_simulator_send_plays_in_jobs() {
    use flatcraft::ui::jobs::tree::RowKey;
    for knife in [HOST, "{ Firmware = { fc = 18 } }"] {
        let dir = tempfile::tempdir().unwrap();
        let s = simulator_session(&dir, knife);
        common::import_square(&s);
        let mut h = harness(&dir, s.clone(), false);
        app_mut(&mut h).ui.workspace = Workspace::Prepare;
        h.run_plan();
        slow_motion(&mut h);
        h.get_by_role_and_label(Role::Button, SEND_TO_SIM).click();
        until_the_send_plays(&mut h);
        assert_eq!(app(&h).ui.workspace, Workspace::Jobs, "{knife}");
        assert!(!app(&h).ui.cut.sim_view, "{knife}");
        let (id, step) = jobs_sim(&h).playing_job().expect("it plays");
        assert_eq!(step, 0);
        let picked = app(&h).ui.jobs.picked.clone().unwrap();
        assert_eq!(picked.key, RowKey::Job(id), "{knife}");
        // The preview and its playback bar play the simulation.
        assert!(jobs_sim(&h).clock.total_mm > 0.0);
        assert!(h.query_by_label("Play").is_none(), "it plays: Stop shows");
        assert!(
            h.query_by_label(flatcraft::ui::timeline::HOLODECK)
                .is_some()
        );
        let run = jobs_sim(&h).job_current().cloned().unwrap().unwrap().run;
        assert!(Arc::ptr_eq(&run, &app(&h).ui.jobs.sent_runs[&id]));
        // A send from the File menu while Layout shows plays in Jobs too.
        fast_forward(&mut h);
        h.run_plan();
        app_mut(&mut h).ui.workspace = Workspace::Layout;
        // Send rests a second after a send; this one comes later on
        // purpose.
        app_mut(&mut h).ui.cut.sent_at = None;
        h.run_plan();
        let doc_id = s.lock().unwrap().doc().id();
        let ctx = h.ctx.clone();
        app_mut(&mut h).apply(
            &ctx,
            vec![flatcraft::ui::Action::Send {
                doc_id,
                plotter_id: "simulator:usb-host".into(),
            }],
        );
        slow_motion(&mut h);
        frames_until(&mut h, "the second send plays", |h| {
            jobs_sim(h).playing_job().is_some_and(|(j, _)| j != id)
        });
        assert_eq!(app(&h).ui.workspace, Workspace::Jobs, "{knife}: menu");
        assert!(!app(&h).ui.cut.sim_view, "{knife}: from the menu");
    }
}

/// "Show in Simulator" and Simulate in Prepare keep simulating the plan
/// before it is sent, in Prepare, and a Simulator job played in Jobs
/// never shows there.
#[test]
fn prepare_still_shows_the_plan_in_the_simulator() {
    let dir = tempfile::tempdir().unwrap();
    let s = simulator_session(&dir, HOST);
    common::import_square(&s);
    let mut h = harness(&dir, s.clone(), false);
    to_simulate(&mut h);
    common::wait_for_workers(&mut h);
    assert_eq!(app(&h).ui.workspace, Workspace::Prepare);
    assert_eq!(simulate_status(&mut h), "Good · 100 % on target");
    assert!(app(&h).ui.cut.sim.clock.total_mm > 0.0);
    assert!(!h.get_by_label("Play").accesskit_node().is_disabled());
    assert!(jobs_sim(&h).job_step().is_none());
    // After a send played in Jobs, Prepare's view shows the plan's own
    // simulation, not the job's run.
    h.get_by_role_and_label(Role::Button, SEND_TO_SIM).click();
    wait_for_send(&mut h);
    assert_eq!(app(&h).ui.workspace, Workspace::Jobs);
    assert!(jobs_sim(&h).job_step().is_some());
    to_simulate(&mut h);
    common::wait_for_workers(&mut h);
    assert!(jobs_sim(&h).job_step().is_none(), "nobody watches it");
    assert_eq!(simulate_status(&mut h), "Good · 100 % on target");
    assert!(!app(&h).ui.cut.sim.clock.sending());
    assert!(
        h.query_by_label(flatcraft::ui::timeline::HOLODECK)
            .is_none()
    );
}

/// A send to the simulator only plays the job: no "How did it go?"
/// question, nothing in the cut log, no last sent job, no file.
#[test]
fn a_simulator_send_asks_nothing_and_logs_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let s = simulator_session(&dir, HOST);
    common::import_square(&s);
    let mut h = harness(&dir, s.clone(), false);
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    h.run_plan();
    h.get_by_role_and_label(Role::Button, SEND_TO_SIM).click();
    // Played to the end: the toast says it was only the holodeck.
    wait_for_send(&mut h);
    assert_eq!(app(&h).ui.workspace, Workspace::Jobs);
    assert!(app(&h).ui.outcome.is_none(), "no outcome dialog");
    assert_eq!(simulated_toasts(&h), 1);
    let g = s.lock().unwrap();
    assert!(g.cut_log().entries.is_empty());
    assert!(g.doc().last_sent().is_none());
    let out = dir.path().join("output");
    let written: Vec<_> = std::fs::read_dir(&out)
        .map(|r| r.flatten().collect())
        .unwrap_or_default();
    assert!(written.is_empty(), "{written:?}");
}

/// How many toasts say the simulator send is done.
fn simulated_toasts(h: &AppHarness) -> usize {
    app(h)
        .ui
        .toasts
        .iter()
        .filter(|t| t.text == flatcraft::ui::SIMULATED)
        .count()
}

/// Steps frame by frame until the send that was clicked landed and its
/// playback runs (`wait_for_send` would play it to the end).
fn until_the_send_plays(h: &mut AppHarness) {
    let start = Instant::now();
    loop {
        h.step();
        if !app(h).long.busy() && app(h).ui.jobs.sim.clock.playing.is_some() {
            return;
        }
        assert!(
            start.elapsed() < Duration::from_secs(60),
            "the send did not start playing"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// A send to the simulator plays the cut like a plotter would: Jobs
/// shows it, the clock starts at 0 and plays, and the toast comes only at
/// the end, once.
#[test]
fn a_simulator_send_plays_the_cut_and_toasts_at_the_end() {
    let dir = tempfile::tempdir().unwrap();
    let s = simulator_session(&dir, HOST);
    common::import_square(&s);
    let mut h = harness(&dir, s.clone(), false);
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    h.run_plan();
    h.get_by_role_and_label(Role::Button, SEND_TO_SIM).click();
    until_the_send_plays(&mut h);
    assert_eq!(app(&h).ui.workspace, Workspace::Jobs);
    let clock = app(&h).ui.jobs.sim.clock;
    assert_eq!(clock.playing.map(|p| p.1), Some(0.0), "from the start");
    assert!(clock.t_mm < clock.total_mm);
    assert!(clock.sending());
    assert_eq!(simulated_toasts(&h), 0, "no toast at the start");
    h.step();
    assert!(
        h.query_by_label(flatcraft::ui::timeline::HOLODECK)
            .is_some()
    );
    // The note fits in the playback bar, beside the clock.
    let note = h.get_by_label(flatcraft::ui::timeline::HOLODECK).rect();
    let canvas = app(&h).ui.jobs.preview.rect.unwrap();
    assert!(note.right() <= canvas.right() + 1.0, "{note:?} {canvas:?}");
    // The clock reads in the plotter's time: the whole run is its estimate.
    let run = jobs_sim(&h).job_current().cloned().unwrap().unwrap().run;
    assert!(run.estimate_s > 0.0);
    assert!((app(&h).ui.jobs.sim.clock.total_s() - run.estimate_s).abs() < 1e-6);
    // Played to the end: one toast, and the note is gone.
    wait_for_send(&mut h);
    let clock = app(&h).ui.jobs.sim.clock;
    assert!(clock.playing.is_none());
    assert_eq!(clock.t_mm, clock.total_mm);
    assert_eq!(simulated_toasts(&h), 1);
    assert!(
        h.query_by_label(flatcraft::ui::timeline::HOLODECK)
            .is_none()
    );
    // Not a second one. The first may run out meanwhile: it goes by the real
    // clock, and on a busy computer these frames take longer than it stays.
    for _ in 0..20 {
        h.step();
        assert!(simulated_toasts(&h) <= 1, "once");
    }
}

/// Steps frames until `done` holds; fails after 60 s.
fn frames_until(h: &mut AppHarness, what: &str, done: impl Fn(&AppHarness) -> bool) {
    let start = Instant::now();
    while !done(h) {
        assert!(start.elapsed() < Duration::from_secs(60), "{what}");
        h.step();
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Plays the step that plays now to its end at once.
fn fast_forward(h: &mut AppHarness) {
    app_mut(h).ui.jobs.sim.clock.speed = 1.0e6;
}

/// Plays so slowly that a step's playback never ends by itself in a test.
fn slow_motion(h: &mut AppHarness) {
    app_mut(h).ui.jobs.sim.clock.speed = 1.0e-9;
}

/// A project of two steps sent to the simulator plays the simulation each
/// step froze at the click, one after the other in the Jobs preview,
/// with the pause card between them, like a plotter; the toast comes
/// once, at the end.
#[test]
fn a_simulator_send_of_two_steps_plays_each_step_with_the_pause_card_between() {
    use flatcraft_engine::jobs::state::{CheckReason, JobState};
    let dir = tempfile::tempdir().unwrap();
    let s = simulator_session(&dir, HOST);
    common::import_square(&s);
    run(&s, "steps.add", json!({}));
    let b = common::import_square(&s);
    run(
        &s,
        "object.move",
        json!({ "ids": [b], "dx_mm": 80.0, "dy_mm": 0.0 }),
    );
    run(&s, "object.set_step", json!({ "ids": [b], "step": 2 }));
    run(&s, "object.select", json!({ "ids": [] }));
    let mut h = harness(&dir, s.clone(), false);
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    h.run_plan();
    slow_motion(&mut h);
    h.get_by_role_and_label(Role::Button, SEND_TO_SIM).click();
    // The Simulator moves no knife: step 1 runs at once, and Jobs shows
    // the job and plays what step 1 froze at the click.
    frames_until(&mut h, "step 1 plays", |h| {
        jobs_sim(h).playing_job().is_some_and(|(_, i)| i == 0)
    });
    let (id, _) = jobs_sim(&h).playing_job().unwrap();
    let runner = s.lock().unwrap().jobs.clone();
    assert_eq!(app(&h).ui.workspace, Workspace::Jobs);
    assert!(!app(&h).ui.cut.sim_view);
    assert!(
        !app(&h).ui.toasts.iter().any(|t| t.text.starts_with("Sent")),
        "nothing was sent"
    );
    let shown = |h: &AppHarness| jobs_sim(h).job_current().cloned().unwrap().unwrap().run;
    let frozen = runner.frozen(id).unwrap();
    let first = frozen.steps[0].sim.clone().expect("step 1 simulated");
    assert!(Arc::ptr_eq(&shown(&h), &first.0));
    // The pause card waits until step 1 played.
    frames_until(&mut h, "step 2 waits at its check", |_| {
        runner
            .get(id)
            .is_some_and(|j| matches!(j.state, JobState::Waiting(_)))
    });
    for _ in 0..3 {
        h.step();
        assert!(
            app(&h)
                .ui
                .start_check
                .card(id)
                .is_some_and(|c| c.hold == Some(flatcraft::ui::start_check::SIM_HOLD)),
            "its start waits while it plays"
        );
    }
    assert_eq!(simulated_toasts(&h), 0);
    fast_forward(&mut h);
    frames_until(&mut h, "the pause card", |h| {
        app(h)
            .ui
            .start_check
            .card(id)
            .is_some_and(|c| c.check.reason == CheckReason::NextStep && c.hold.is_none())
    });
    h.run_plan();
    assert_eq!(
        app(&h).ui.start_check.card(id).unwrap().title(),
        "Step 2 of 2 - Step 2"
    );
    assert_eq!(simulated_toasts(&h), 0, "not between the steps");
    // The view keeps step 1's run while the card waits.
    assert!(Arc::ptr_eq(&shown(&h), &first.0));
    // Step 2 plays its own run.
    slow_motion(&mut h);
    runner.start(id, Origin::User, false).unwrap();
    frames_until(&mut h, "step 2 plays", |h| {
        jobs_sim(h).playing_job() == Some((id, 1))
    });
    let second = frozen.steps[1].sim.clone().expect("step 2 simulated");
    assert!(Arc::ptr_eq(&shown(&h), &second.0));
    assert_eq!(second.0.key.step, flatcraft_core::document::StepId(2));
    fast_forward(&mut h);
    frames_until(&mut h, "the job is done", |h| {
        runner.get(id).is_some_and(|j| j.state == JobState::Done) && !jobs_sim(h).clock.sending()
    });
    for _ in 0..3 {
        h.step();
    }
    assert_eq!(simulated_toasts(&h), 1, "once, at the end");
}

/// Stop during a send's playback drops its toast quietly, also when the
/// time goes on past the end and the person plays it again.
#[test]
fn stop_drops_the_simulator_sends_toast() {
    let dir = tempfile::tempdir().unwrap();
    let s = simulator_session(&dir, HOST);
    common::import_square(&s);
    let mut h = harness(&dir, s.clone(), false);
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    h.run_plan();
    h.get_by_role_and_label(Role::Button, SEND_TO_SIM).click();
    until_the_send_plays(&mut h);
    // The Jobs bar's own Stop, for the job, has another name.
    h.get_by_label("Stop playback").click();
    h.step();
    h.step();
    assert!(app(&h).ui.jobs.sim.clock.playing.is_none());
    assert!(!app(&h).ui.jobs.sim.clock.sending());
    let total_s = app(&h).ui.jobs.sim.clock.total_s();
    // Far past the end of the run (kittest steps 0.25 s).
    for _ in 0..(total_s * 4.0) as usize + 40 {
        h.step();
    }
    assert_eq!(simulated_toasts(&h), 0);
    h.get_by_label("Play").click();
    h.run_plan();
    let clock = app(&h).ui.jobs.sim.clock;
    assert_eq!(clock.t_mm, clock.total_mm);
    assert_eq!(simulated_toasts(&h), 0, "Play is no send");
}

/// Leaving Jobs during a send's playback drops its toast.
#[test]
fn leaving_the_view_drops_the_simulator_sends_toast() {
    let dir = tempfile::tempdir().unwrap();
    let s = simulator_session(&dir, HOST);
    common::import_square(&s);
    let mut h = harness(&dir, s.clone(), false);
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    h.run_plan();
    h.get_by_role_and_label(Role::Button, SEND_TO_SIM).click();
    until_the_send_plays(&mut h);
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    h.run_plan();
    assert!(!app(&h).ui.cut.sim_view);
    assert!(!app(&h).ui.jobs.sim.clock.sending());
    assert!(app(&h).ui.jobs.sim.job_step().is_none());
    assert_eq!(simulated_toasts(&h), 0);
}

#[test]
fn escape_returns_to_the_job() {
    use egui::Key;
    let dir = tempfile::tempdir().unwrap();
    let s = plotter_session(&dir, "host", HOST);
    common::import_square(&s);
    let mut h = harness(&dir, s, false);
    to_simulate(&mut h);
    // A dialog keeps Escape: it closes the dialog, not the view.
    app_mut(&mut h).ui.about.open = true;
    h.run_plan();
    h.key_press(Key::Escape);
    h.run_plan();
    assert!(app(&h).ui.cut.sim_view, "a dialog");
    app_mut(&mut h).ui.about.close();
    h.run_plan();
    // An open menu of the window's menu bar: Escape closes the menu only.
    h.get_by_label("File").click();
    h.run_plan();
    assert!(egui::Popup::is_any_open(&h.ctx), "the File menu is open");
    h.key_press(Key::Escape);
    h.run_plan();
    assert!(!egui::Popup::is_any_open(&h.ctx), "the File menu closed");
    assert!(app(&h).ui.cut.sim_view, "a menu");
    // An open footer list: Escape closes the list only.
    h.get_by_label(&flatcraft::ui::cut_bar::footer_name(
        flatcraft::ui::cut_bar::BarGroup::Material,
    ))
    .click();
    h.run_plan();
    assert!(
        h.query_by_label(flatcraft::ui::cut_bar::EDIT_MATERIAL)
            .is_some()
    );
    h.key_press(Key::Escape);
    h.run_plan();
    assert!(
        h.query_by_label(flatcraft::ui::cut_bar::EDIT_MATERIAL)
            .is_none(),
        "list closed"
    );
    assert!(app(&h).ui.cut.sim_view, "a footer list");
    // An open combo box: Escape closes it only.
    h.get_by_label("Strategy").click();
    h.run_plan();
    assert!(egui::Popup::is_any_open(&h.ctx));
    h.key_press(Key::Escape);
    h.run_plan();
    assert!(!egui::Popup::is_any_open(&h.ctx));
    assert!(app(&h).ui.cut.sim_view, "a combo box");
    // A number field with the keys: Escape leaves the field only.
    h.get_by_label("Speed").click();
    h.run_plan();
    assert!(h.ctx.egui_wants_keyboard_input());
    h.key_press(Key::Escape);
    h.run_plan();
    assert!(app(&h).ui.cut.sim_view, "a text field");
    // Now Escape goes back to the job.
    assert!(!h.ctx.egui_wants_keyboard_input());
    h.key_press(Key::Escape);
    h.run_plan();
    assert!(!app(&h).ui.cut.sim_view);
    assert!(h.query_by_label(flatcraft::ui::cut::BACK_TO_JOB).is_none());
    assert!(h.query_by_label("Details").is_some());
}

#[test]
fn use_fast_sets_the_order_in_the_bar() {
    let dir = tempfile::tempdir().unwrap();
    let s = plotter_session(&dir, "host", HOST);
    common::import_square(&s);
    let mut h = harness(&dir, s.clone(), false);
    to_simulate(&mut h);
    let strategy = |h: &AppHarness| {
        h.get_by_label("Strategy")
            .accesskit_node()
            .value()
            .map(|v| v.to_string())
    };
    assert_eq!(strategy(&h).as_deref(), Some("Quality"));
    h.get_by_label(sim::COMPARE).click();
    h.run_plan();
    h.get_by_label("Use Fast").click();
    // The next frame's bar shows the new order.
    h.step();
    h.step();
    assert_eq!(strategy(&h).as_deref(), Some("Fast"));
    assert!(app(&h).ui.cut.sim_view, "the view stays open");
    h.run_plan();
    assert_eq!(strategy(&h).as_deref(), Some("Fast"));
}

/// The colour of the state dot painted on Prepare's job line.
fn job_line_dot(h: &AppHarness) -> egui::Color32 {
    let line = h.get_by_label_contains("Job: ").rect();
    let dots: Vec<egui::Color32> = painted(h)
        .into_iter()
        .filter_map(|s| match s {
            egui::Shape::Circle(c) if line.contains(c.center) => Some(c.fill),
            _ => None,
        })
        .collect();
    assert_eq!(dots.len(), 1, "{dots:?}");
    dots[0]
}

#[test]
fn background_check_warns_for_host_jobs() {
    use flatcraft::ui::rails::Dot;
    let dir = tempfile::tempdir().unwrap();
    let s = plotter_session(&dir, "bad", BAD_HOST);
    common::import_square(&s);
    let mut h = harness(&dir, s.clone(), false);
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    h.run_plan();
    // The check ran quietly: no simulation view.
    assert!(!app(&h).ui.cut.sim_view);
    let ctx = h.ctx.clone();
    let snap = flatcraft::ui::prepare::snapshot(app_mut(&mut h), &ctx);
    let cur = app(&h).ui.cut.sim.current(&snap).cloned().unwrap().unwrap();
    let grade = cur.run.grade().unwrap();
    assert_ne!(
        grade,
        flatcraft_sim::Grade::Good,
        "the test profile must miss"
    );
    let n = cur.spots.len();
    let text = flatcraft::ui::cut::quality_text(n);
    assert!(h.query_by_label(&text).is_some(), "{text} not shown");
    // It never blocks Send.
    let send = h.get_by_role_and_label(Role::Button, "Send to File Output");
    assert!(!send.accesskit_node().is_disabled());
    // The dot on the Cut rail summary and on Prepare's job line.
    assert_eq!(
        flatcraft::ui::rails::job_dot(&snap, Some(&app(&h).ui.cut)),
        Dot::Quality
    );
    // "Show in Simulator" opens the simulation view.
    h.get_by_label(flatcraft::ui::cut::SHOW_IN_SIMULATOR)
        .click();
    h.run_plan();
    assert!(app(&h).ui.cut.sim_view);
    assert_eq!(
        simulate_status(&mut h),
        sim::grade_short(&cur.run.result.as_ref().unwrap().metrics)
    );
    // Prepare, nothing changed: the job line has the dot.
    common::select_none(&s);
    app_mut(&mut h).ui.workspace = Workspace::Layout;
    h.run_plan();
    assert_eq!(job_line_dot(&h), app(&h).tokens.warn);
    let ctx = h.ctx.clone();
    let snap = flatcraft::ui::prepare::snapshot(app_mut(&mut h), &ctx);
    assert_eq!(
        flatcraft::ui::rails::job_dot(&snap, Some(&app(&h).ui.cut)),
        Dot::Quality
    );
}

#[test]
fn background_check_stays_quiet_when_good() {
    use flatcraft::ui::rails::Dot;
    let dir = tempfile::tempdir().unwrap();
    let s = plotter_session(&dir, "host", HOST);
    common::import_square(&s);
    let mut h = harness(&dir, s.clone(), false);
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    h.run_plan();
    // The check ran and found nothing to say.
    let ctx = h.ctx.clone();
    let snap = flatcraft::ui::prepare::snapshot(app_mut(&mut h), &ctx);
    let cur = app(&h).ui.cut.sim.current(&snap).cloned().unwrap().unwrap();
    assert_eq!(cur.run.grade(), Some(flatcraft_sim::Grade::Good));
    assert!(
        h.query_by_label(flatcraft::ui::cut::SHOW_IN_SIMULATOR)
            .is_none()
    );
    assert!(h.query_by_label_contains("worth a look").is_none());
    assert_eq!(
        flatcraft::ui::rails::job_dot(&snap, Some(&app(&h).ui.cut)),
        Dot::Ready
    );
    common::select_none(&s);
    app_mut(&mut h).ui.workspace = Workspace::Layout;
    h.run_plan();
    assert_eq!(job_line_dot(&h), app(&h).tokens.ok);
}

#[test]
fn firmware_jobs_run_no_background_check() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let dir = tempfile::tempdir().unwrap();
    // File Output steers the blade in its firmware (FC18).
    let s = session(&dir);
    common::import_square(&s);
    let mut h = harness(&dir, s.clone(), false);
    let started = Arc::new(AtomicUsize::new(0));
    let count = started.clone();
    app_mut(&mut h).ui.cut.sim.set_computer(move |input| {
        count.fetch_add(1, Ordering::SeqCst);
        flatcraft_engine::simulate::compute(input)
    });
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    h.run_plan();
    for _ in 0..4 {
        h.step();
    }
    h.run_plan();
    assert_eq!(started.load(Ordering::SeqCst), 0, "no simulation started");
    assert!(!app(&h).ui.cut.sim.busy());
    assert!(s.lock().unwrap().last_sim().is_none());
    assert!(
        h.query_by_label(flatcraft::ui::cut::SHOW_IN_SIMULATOR)
            .is_none()
    );
    // The simulation view still plays the sent path when asked, and
    // compares FlatCraft's correction by itself: two runs.
    open_simulation(&mut h);
    h.run_plan();
    assert_eq!(started.load(Ordering::SeqCst), 2);
    assert_eq!(simulate_status(&mut h), "Not graded");
}

/// Where the Plan panel, the canvas, the Send button and the Cut bar's
/// footers are.
fn screen_rects(h: &AppHarness) -> Vec<egui::Rect> {
    let mut v: Vec<egui::Rect> = flatcraft::ui::cut_bar::GROUPS
        .iter()
        .map(|g| {
            h.get_by_label(&flatcraft::ui::cut_bar::footer_name(*g))
                .rect()
        })
        .collect();
    v.push(h.get_by_label("Collapse the Plan panel").rect());
    v.push(
        h.get_by_role_and_label(Role::Button, "Send to File Output")
            .rect(),
    );
    v.push(app(h).ui.cut.canvas_rect);
    v
}

#[test]
fn no_layout_jump_when_the_check_lands() {
    let dir = tempfile::tempdir().unwrap();
    let s = plotter_session(&dir, "bad", BAD_HOST);
    let id = common::import_square(&s);
    let mut h = harness(&dir, s.clone(), false);
    // The check waits at the gate.
    let (release, entered) = gate_with_entry(&s);
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    let mut frames = 0;
    while entered.try_recv().is_err() {
        h.step();
        frames += 1;
        assert!(frames < 100_000, "the check never started");
        std::thread::sleep(Duration::from_millis(1));
    }
    for _ in 0..4 {
        h.step();
    }
    assert!(app(&h).ui.cut.sim.simulating());
    assert!(h.query_by_label_contains("worth a look").is_none());
    let before = screen_rects(&h);
    release.send(()).unwrap();
    h.run_plan();
    assert!(h.query_by_label_contains("worth a look").is_some());
    assert_eq!(screen_rects(&h), before);
    // An edit runs the check again: the card stays in its place and
    // says it is checking, never the count of the run before.
    let card = h.get_by_label(flatcraft::ui::cut::SHOW_IN_SIMULATOR).rect();
    run(
        &s,
        "object.move",
        json!({ "ids": [id], "dx_mm": 5.0, "dy_mm": 0.0 }),
    );
    h.step();
    entered.recv_timeout(Duration::from_secs(10)).unwrap();
    for _ in 0..4 {
        h.step();
        assert!(app(&h).ui.cut.sim.simulating());
        assert!(h.query_by_label_contains("worth a look").is_none());
        assert!(
            h.query_by_label(flatcraft::ui::cut::QUALITY_CHECKING)
                .is_some()
        );
        assert_eq!(
            h.get_by_label(flatcraft::ui::cut::SHOW_IN_SIMULATOR)
                .rect()
                .top(),
            card.top()
        );
        assert_eq!(screen_rects(&h), before);
    }
    release.send(()).unwrap();
    h.run_plan();
    assert!(h.query_by_label_contains("worth a look").is_some());
    assert_eq!(screen_rects(&h), before);
}

/// On a firmware plotter the simulation also runs FlatCraft's own
/// correction by itself and shows both lines, "Your plotter: not graded"
/// and "With FlatCraft's correction: <grade>". Nothing changes: the job,
/// the plotter, the undo steps, the stored simulation and the canvas,
/// which keeps the sent path until the person asks for FlatCraft's.
#[test]
fn the_firmware_card_compares_with_flatcrafts_correction() {
    let dir = tempfile::tempdir().unwrap();
    let s = plotter_session(&dir, "fw", "{ Firmware = { fc = 18 } }");
    import(
        &s,
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="100mm" viewBox="0 0 100 100"><rect x="20" y="20" width="30" height="30"/></svg>"#,
    );
    let mut h = harness(&dir, s.clone(), false);
    let undo = common::undo_len(&s);
    let rev = s.lock().unwrap().doc().revision();
    let plotter = s.lock().unwrap().profiles.plotter("fw").unwrap();
    to_simulate(&mut h);
    common::wait_for_workers(&mut h);
    common::wait_until(&mut h, |a| a.ui.cut.sim.busy());
    h.run_plan();
    // Both lines, without a click.
    h.get_by_label(&sim::plotter_line(sim::NOT_GRADED_SHORT));
    let graded = ["Good", "Fair", "Poor"]
        .iter()
        .any(|g| h.query_by_label_contains(&sim::fix_line(g)).is_some());
    assert!(graded, "FlatCraft's grade shows by itself");
    for line in [sim::plotter_line("x"), sim::fix_line("x")] {
        assert!(!line.contains('\u{2014}'), "{line}");
    }
    // Nothing changed.
    assert_eq!(common::undo_len(&s), undo);
    assert_eq!(s.lock().unwrap().doc().revision(), rev);
    assert_eq!(s.lock().unwrap().profiles.plotter("fw").unwrap(), plotter);
    let stored = s.lock().unwrap().last_sim().cloned().unwrap();
    assert!(
        stored.result.is_none(),
        "the stored run is still the firmware one"
    );
    // The canvas still shows the path the plotter gets.
    let texts = painted_texts(&h);
    assert!(
        texts.contains(&sim::FIRMWARE_CANVAS.to_string()),
        "{texts:?}"
    );
    assert!(!texts.contains(&sim::HOST_CANVAS.to_string()));
    // On request it shows FlatCraft's corrected path, and says so.
    let runs = app(&h).ui.cut.sim.computed;
    h.get_by_role_and_label(Role::Button, sim::SHOW_HOST)
        .click();
    h.run_plan();
    let texts = painted_texts(&h);
    assert!(texts.contains(&sim::HOST_CANVAS.to_string()), "{texts:?}");
    assert!(!texts.contains(&sim::FIRMWARE_CANVAS.to_string()));
    assert!(app(&h).ui.cut.sim.clock.total_mm > 0.0);
    assert!(app(&h).ui.cut.sim.drawn_down.1 > 0, "the tip path is drawn");
    // Back to the plotter's path: the grade stays, nothing runs again.
    h.get_by_role_and_label(Role::Button, sim::BACK_TO_PLOTTER)
        .click();
    h.run_plan();
    let texts = painted_texts(&h);
    assert!(texts.contains(&sim::FIRMWARE_CANVAS.to_string()));
    assert!(!texts.contains(&sim::HOST_CANVAS.to_string()));
    assert!(!app(&h).ui.cut.sim.host_comparing());
    assert_eq!(app(&h).ui.cut.sim.computed, runs);
    assert!(h.query_by_label(sim::NOT_COMPARED).is_none());
    // A change of the job compares the new state by itself, and the
    // canvas is back on the sent path.
    h.get_by_role_and_label(Role::Button, sim::SHOW_HOST)
        .click();
    h.run_plan();
    run(&s, "job.set_strategy", json!({ "strategy": "fast" }));
    h.run_plan();
    common::wait_for_workers(&mut h);
    common::wait_until(&mut h, |a| a.ui.cut.sim.busy());
    h.run_plan();
    let texts = painted_texts(&h);
    assert!(texts.contains(&sim::FIRMWARE_CANVAS.to_string()));
    assert!(!texts.contains(&sim::HOST_CANVAS.to_string()));
    assert!(h.query_by_label(sim::NOT_COMPARED).is_none());
    assert!(
        s.lock().unwrap().last_sim().unwrap().result.is_none(),
        "never stored"
    );
}

/// A compare still running when the job changes is forgotten: the card of
/// the new state compares its own state, never shows the old answer.
#[test]
fn a_change_forgets_a_running_compare() {
    let dir = tempfile::tempdir().unwrap();
    let s = plotter_session(&dir, "fw", "{ Firmware = { fc = 18 } }");
    import(
        &s,
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="100mm" viewBox="0 0 100 100"><rect x="20" y="20" width="30" height="30"/></svg>"#,
    );
    let mut h = harness(&dir, s.clone(), false);
    use std::sync::atomic::{AtomicBool, Ordering};
    let (tx, rx) = mpsc::channel::<()>();
    let rx = Arc::new(Mutex::new(rx));
    let open = Arc::new(AtomicBool::new(false));
    let gate_open = open.clone();
    let strategies = Arc::new(Mutex::new(Vec::new()));
    let seen = strategies.clone();
    app_mut(&mut h).ui.cut.sim.set_computer(move |input| {
        if input.mode == flatcraft_engine::simulate::SimMode::Host {
            // Noted when the run starts, before the gate holds it.
            seen.lock().unwrap().push(input.strategy);
            if !gate_open.load(Ordering::SeqCst) {
                let _ = rx.lock().unwrap().recv();
            }
        }
        flatcraft_engine::simulate::compute(input)
    });
    // Steps, not run_plan: the gated compare keeps the window busy.
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    h.step();
    open_simulation(&mut h);
    for _ in 0..2000 {
        h.step();
        if app(&h).ui.cut.sim.host_comparing() {
            break;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(app(&h).ui.cut.sim.host_comparing(), "it compares by itself");
    run(&s, "job.set_strategy", json!({ "strategy": "fast" }));
    // The old compare is forgotten at once: a compare of the new state
    // starts while the old one is still held at the gate.
    let fast = flatcraft_core::document::CutStrategy::Fast;
    for _ in 0..2000 {
        h.step();
        if strategies.lock().unwrap().contains(&fast) {
            break;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(
        strategies.lock().unwrap().contains(&fast),
        "the new state is compared while the old run still runs"
    );
    // Let the old run and the new one through.
    open.store(true, Ordering::SeqCst);
    for _ in 0..4 {
        let _ = tx.send(());
    }
    common::wait_for_workers(&mut h);
    common::wait_until(&mut h, |a| a.ui.cut.sim.busy());
    h.run_plan();
    assert!(!app(&h).ui.cut.sim.host_comparing());
    let graded = ["Good", "Fair", "Poor"]
        .iter()
        .any(|g| h.query_by_label_contains(&sim::fix_line(g)).is_some());
    assert!(graded);
}

/// A project of two steps, one square each, on the Simulator, sent from
/// the Cut workspace in slow motion, until step 1 plays. Returns the job.
fn two_step_send(
    dir: &tempfile::TempDir,
) -> (SharedSession, AppHarness, flatcraft_engine::jobs::JobId) {
    let s = simulator_session(dir, HOST);
    common::import_square(&s);
    run(&s, "steps.add", json!({}));
    let b = common::import_square(&s);
    run(
        &s,
        "object.move",
        json!({ "ids": [b], "dx_mm": 80.0, "dy_mm": 0.0 }),
    );
    run(&s, "object.set_step", json!({ "ids": [b], "step": 2 }));
    run(&s, "object.select", json!({ "ids": [] }));
    let mut h = harness(dir, s.clone(), false);
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    h.run_plan();
    slow_motion(&mut h);
    h.get_by_role_and_label(Role::Button, SEND_TO_SIM).click();
    frames_until(&mut h, "step 1 plays", |h| {
        jobs_sim(h).playing_job().is_some_and(|(_, i)| i == 0)
    });
    let (id, _) = jobs_sim(&h).playing_job().unwrap();
    (s, h, id)
}

/// A Simulator job of two steps plays each step in the Jobs preview: the
/// pick follows the step that plays, the preview's playback bar plays its
/// run, and Prepare never shows it.
#[test]
fn a_two_step_simulator_job_plays_each_step_in_jobs() {
    use flatcraft::ui::jobs::{Pick, tree::RowKey};
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h, id) = two_step_send(&dir);
    let runner = s.lock().unwrap().jobs.clone();
    let frozen = runner.frozen(id).unwrap();
    let pick = |step| Pick::new(RowKey::Job(id), Some(step));
    assert_eq!(app(&h).ui.workspace, Workspace::Jobs);
    assert_eq!(app(&h).ui.jobs.picked, Some(pick(0)));
    let shown = |h: &AppHarness| jobs_sim(h).job_current().cloned().unwrap().unwrap().run;
    assert!(Arc::ptr_eq(
        &shown(&h),
        &frozen.steps[0].sim.as_ref().unwrap().0
    ));
    assert!(h.query_by_label("Speed 1x").is_some(), "the playback bar");
    assert!(
        h.query_by_label(flatcraft::ui::timeline::HOLODECK)
            .is_some()
    );
    to_the_pause_card(&mut h);
    // The pick is still on step 1, and the bar's Start starts step 2.
    std::thread::sleep(flatcraft::ui::start_check::QUIET);
    h.run_plan();
    assert_eq!(app(&h).ui.jobs.picked, Some(pick(0)));
    assert_eq!(flatcraft::ui::jobs::bar::start_why(app(&h)), None);
    slow_motion(&mut h);
    h.get_by_role_and_label(Role::Button, flatcraft::ui::jobs::bar::START)
        .click();
    frames_until(&mut h, "step 2 plays", |h| {
        jobs_sim(h).playing_job() == Some((id, 1))
    });
    assert_eq!(app(&h).ui.jobs.picked, Some(pick(1)));
    assert!(Arc::ptr_eq(
        &shown(&h),
        &frozen.steps[1].sim.as_ref().unwrap().0
    ));
    // Picking step 1 shows its run at its end, without a send.
    app_mut(&mut h).ui.jobs.picked = Some(pick(0));
    h.run_plan();
    assert!(Arc::ptr_eq(
        &shown(&h),
        &frozen.steps[0].sim.as_ref().unwrap().0
    ));
    assert!(!jobs_sim(&h).clock.sending(), "step 2's playback ended");
    let clock = jobs_sim(&h).clock;
    assert_eq!(clock.t_mm, clock.total_mm);
    assert!(!app(&h).ui.cut.sim_view);
    assert!(app(&h).ui.cut.sim.job_step().is_none());
}

/// An agent's Simulator job of two steps while the person stays in
/// Prepare: nobody watches, so each step counts as played at once and
/// the job ends Done with the agent starting each check. Prepare's
/// playback bar never shows a job.
#[test]
fn a_simulator_job_nobody_watches_does_not_stall() {
    use flatcraft_engine::jobs::state::JobState;
    let dir = tempfile::tempdir().unwrap();
    let s = simulator_session(&dir, HOST);
    common::import_square(&s);
    run(&s, "steps.add", json!({}));
    let b = common::import_square(&s);
    run(
        &s,
        "object.move",
        json!({ "ids": [b], "dx_mm": 80.0, "dy_mm": 0.0 }),
    );
    run(&s, "object.set_step", json!({ "ids": [b], "step": 2 }));
    s.lock()
        .unwrap()
        .update_prefs(|p| p.allow_agent_cuts = true)
        .unwrap();
    let mut h = harness(&dir, s.clone(), false);
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    h.run_plan();
    let agent = |cmd: &'static str, params: Value| {
        let s2 = s.clone();
        std::thread::spawn(move || {
            flatcraft_engine::unlocked::execute(&s2, cmd, params, Origin::Agent)
        })
        .join()
        .unwrap()
    };
    let r = agent("job.send", json!({})).unwrap();
    let id = flatcraft_engine::jobs::JobId(r["job_id"].as_u64().unwrap());
    let runner = s.lock().unwrap().jobs.clone();
    frames_until(&mut h, "the job is done", |h| {
        let state = runner.get(id).map(|j| j.state);
        if matches!(state, Some(JobState::Waiting(_))) {
            agent("jobs.start", json!({ "id": id.0 })).unwrap();
        }
        assert_eq!(app(h).ui.workspace, Workspace::Prepare);
        assert!(app(h).ui.cut.sim.job_step().is_none());
        assert!(!app(h).ui.cut.sim.clock.sending());
        assert!(jobs_sim(h).job_step().is_none());
        state == Some(JobState::Done)
    });
    for _ in 0..3 {
        h.step();
    }
    assert!(!app(&h).sim_holds(id));
    assert!(
        h.query_by_label(flatcraft::ui::timeline::HOLODECK)
            .is_none()
    );
}

/// Plays step 1 to its end and waits for the card before step 2.
fn to_the_pause_card(h: &mut AppHarness) {
    fast_forward(h);
    frames_until(h, "the pause card", |h| {
        app(h).ui.start_check.cards.iter().any(|c| c.hold.is_none())
    });
}

/// The key of the picked job.
fn picked_job(h: &AppHarness) -> Option<flatcraft_engine::jobs::JobId> {
    match app(h).ui.jobs.picked.as_ref().map(|p| &p.key) {
        Some(flatcraft::ui::jobs::tree::RowKey::Job(id)) => Some(*id),
        _ => None,
    }
}

/// `job.send` as an agent sends it, off the window's thread.
fn agent_send(s: &SharedSession) -> flatcraft_engine::jobs::JobId {
    let s = s.clone();
    let r = std::thread::spawn(move || {
        flatcraft_engine::unlocked::execute(&s, "job.send", json!({}), Origin::Agent)
    })
    .join()
    .unwrap()
    .unwrap();
    flatcraft_engine::jobs::JobId(r["job_id"].as_u64().unwrap())
}

/// A new document with one square for the simulator `plotter`; with
/// `two`, a second step with a square of its own.
fn another_document(s: &SharedSession, plotter: &str, two: bool) {
    run(s, "document.new", json!({}));
    run(s, "job.set_plotter", json!({ "id": plotter }));
    common::import_square(s);
    if two {
        run(s, "steps.add", json!({}));
        let b = common::import_square(s);
        run(
            s,
            "object.move",
            json!({ "ids": [b], "dx_mm": 80.0, "dy_mm": 0.0 }),
        );
        run(s, "object.set_step", json!({ "ids": [b], "step": 2 }));
    }
    run(s, "object.select", json!({ "ids": [] }));
}

/// The person's second send, behind a Simulator job at its pause card:
/// Jobs shows the new job at once, and it plays when its turn comes.
#[test]
fn a_simulator_send_behind_a_waiting_job_shows_and_plays_in_jobs() {
    use flatcraft_engine::jobs::state::JobState;
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h, first) = two_step_send(&dir);
    let runner = s.lock().unwrap().jobs.clone();
    to_the_pause_card(&mut h);
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    // Send rests a second after a send; this one comes later.
    app_mut(&mut h).ui.cut.sent_at = None;
    h.run_plan();
    slow_motion(&mut h);
    h.get_by_role_and_label(Role::Button, SEND_TO_SIM).click();
    wait_for_send(&mut h);
    let second = runner.jobs().iter().map(|j| j.id).max().unwrap();
    assert_ne!(second, first);
    assert_eq!(runner.get(second).unwrap().state, JobState::Queued);
    assert_eq!(app(&h).ui.workspace, Workspace::Jobs);
    assert_eq!(picked_job(&h), Some(second));
    runner.stop(first);
    frames_until(&mut h, "the second job plays", |h| {
        jobs_sim(h).playing_job() == Some((second, 0))
    });
}

/// A one-step send behind a waiting Simulator job plays while its job is
/// still in line: the toast of its end comes, once.
#[test]
fn a_one_step_send_behind_a_waiting_job_says_it_is_done_once() {
    use flatcraft_engine::jobs::state::JobState;
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h, first) = two_step_send(&dir);
    let runner = s.lock().unwrap().jobs.clone();
    to_the_pause_card(&mut h);
    another_document(&s, "simulator:usb-host", false);
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    app_mut(&mut h).ui.cut.sent_at = None;
    h.run_plan();
    slow_motion(&mut h);
    h.get_by_role_and_label(Role::Button, SEND_TO_SIM).click();
    frames_until(&mut h, "the one-step send plays", |h| {
        jobs_sim(h).playing_job().is_some_and(|(j, _)| j != first)
    });
    let (second, _) = jobs_sim(&h).playing_job().unwrap();
    assert_eq!(runner.get(second).unwrap().state, JobState::Queued);
    assert_eq!(simulated_toasts(&h), 0);
    fast_forward(&mut h);
    frames_until(&mut h, "the playback ends", |h| {
        !jobs_sim(h).clock.sending()
    });
    h.run_plan();
    assert_eq!(runner.get(second).unwrap().state, JobState::Queued);
    assert_eq!(simulated_toasts(&h), 1);
    // Its turn comes: nothing plays or says so again.
    runner.stop(first);
    frames_until(&mut h, "the second job ends", |_| {
        runner.get(second).unwrap().state == JobState::Done
    });
    for _ in 0..5 {
        h.step();
    }
    assert_eq!(simulated_toasts(&h), 1, "once");
}

/// An agent's Simulator job never takes the pick from the person's live
/// job, whether it has one step or two, and the person's playback goes
/// on. Nobody watches the agent's steps, so they do not hold its checks.
#[test]
fn an_agents_simulator_job_leaves_the_pick_on_a_live_job() {
    use flatcraft_engine::jobs::state::JobState;
    for two in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let (s, mut h, mine) = two_step_send(&dir);
        let runner = s.lock().unwrap().jobs.clone();
        another_document(&s, "simulator:silhouette-cameo-2", two);
        let theirs = agent_send(&s);
        frames_until(&mut h, "the agent's step ran", |_| {
            let state = runner.get(theirs).unwrap().state;
            state == JobState::Done || matches!(state, JobState::Waiting(_))
        });
        for _ in 0..5 {
            h.step();
        }
        assert_eq!(picked_job(&h), Some(mine), "two steps: {two}");
        assert_eq!(jobs_sim(&h).playing_job(), Some((mine, 0)), "{two}");
        assert!(!app(&h).sim_holds(theirs), "{two}");
        // Also between the steps, when nothing plays.
        to_the_pause_card(&mut h);
        let theirs = agent_send(&s);
        for _ in 0..20 {
            h.step();
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_ne!(theirs, mine);
        assert_eq!(picked_job(&h), Some(mine), "two steps: {two}");
        assert!(jobs_sim(&h).playing_job().is_none(), "{two}");
    }
}

/// An agent's one-step simulation in an empty list plays in Jobs, also
/// when the list picked the job by itself before its note was read: the
/// job may land between the two reads of one frame, and is still live in
/// the next one.
#[test]
fn an_agents_one_step_simulation_plays_when_the_list_picked_it() {
    use flatcraft_engine::jobs::state::JobState;
    let dir = tempfile::tempdir().unwrap();
    let s = simulator_session(&dir, HOST);
    common::import_square(&s);
    let mut h = harness(&dir, s.clone(), false);
    app_mut(&mut h).ui.workspace = Workspace::Jobs;
    h.run_plan();
    assert_eq!(app(&h).ui.jobs.count(), 0);
    slow_motion(&mut h);
    // The job stays in line until the test lets it go.
    let runner = s.lock().unwrap().jobs.clone();
    let (go, held) = std::sync::mpsc::channel::<()>();
    let held = std::sync::Mutex::new(held);
    runner.set_pick_hook(move |_, _| {
        let _ = held.lock().unwrap().recv();
    });
    let s2 = s.clone();
    let sending = std::thread::spawn(move || agent_send(&s2));
    let start = Instant::now();
    let id = loop {
        if let Some(j) = runner.jobs().first()
            && j.state == JobState::Queued
        {
            break j.id;
        }
        assert!(start.elapsed() < Duration::from_secs(10), "the job is sent");
        std::thread::sleep(Duration::from_millis(2));
    };
    // The list's own pick: the only job there is.
    app_mut(&mut h).ui.jobs.picked = Some(flatcraft::ui::jobs::Pick::new(
        flatcraft::ui::jobs::tree::RowKey::Job(id),
        None,
    ));
    h.step();
    h.step();
    assert_eq!(runner.get(id).unwrap().state, JobState::Queued);
    assert_eq!(jobs_sim(&h).playing_job(), Some((id, 0)));
    assert_eq!(picked_job(&h), Some(id));
    drop(go);
    assert_eq!(sending.join().unwrap(), id);
}

/// Two agent sends with an edit between them, seen in one frame: a job
/// only gets the run of the design it was sent with.
#[test]
fn an_agents_job_never_gets_the_run_of_a_later_send() {
    let dir = tempfile::tempdir().unwrap();
    let s = simulator_session(&dir, HOST);
    common::import_square(&s);
    let mut h = harness(&dir, s.clone(), false);
    app_mut(&mut h).ui.workspace = Workspace::Jobs;
    h.run_plan();
    let first = agent_send(&s);
    let b = common::import_square(&s);
    run(
        &s,
        "object.move",
        json!({ "ids": [b], "dx_mm": 80.0, "dy_mm": 0.0 }),
    );
    let second = agent_send(&s);
    h.run_plan();
    let runs = &app(&h).ui.jobs.sent_runs;
    assert!(!runs.contains_key(&first), "its own run is gone");
    let runner = s.lock().unwrap().jobs.clone();
    let click = runner.frozen(second).unwrap().at_click.unwrap();
    assert_eq!(runs[&second].key.doc_revision, click.revision);
}

/// Once a simulated job of several steps played its last step in Jobs,
/// Prepare's Simulate shows the document's own simulation, so Compare
/// works.
#[test]
fn after_a_simulated_job_compare_strategies_works() {
    use flatcraft_engine::jobs::state::JobState;
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h, id) = two_step_send(&dir);
    let runner = s.lock().unwrap().jobs.clone();
    to_the_pause_card(&mut h);
    runner.start(id, Origin::User, false).unwrap();
    frames_until(&mut h, "step 2 plays", |h| {
        jobs_sim(h).playing_job() == Some((id, 1))
    });
    fast_forward(&mut h);
    frames_until(&mut h, "the job is done", |h| {
        runner.get(id).is_some_and(|j| j.state == JobState::Done) && !jobs_sim(h).clock.sending()
    });
    h.step();
    assert_eq!(simulated_toasts(&h), 1);
    to_simulate(&mut h);
    h.get_by_label(sim::COMPARE).click();
    h.run_plan();
    assert!(h.query_by_label("Quality").is_some(), "the compare table");
}

/// A job stopped while a step plays ends the playback quietly: no
/// holodeck toast.
#[test]
fn a_simulated_job_stopped_while_a_step_plays_says_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h, id) = two_step_send(&dir);
    let runner = s.lock().unwrap().jobs.clone();
    runner.stop(id);
    frames_until(&mut h, "the playback ends", |h| {
        jobs_sim(h).playing_job().is_none()
    });
    for _ in 0..5 {
        h.step();
    }
    assert_eq!(simulated_toasts(&h), 0);
}

/// A person who left Jobs during the pause card is not pulled back for
/// the next step: it counts as played, and the job goes on.
#[test]
fn a_later_step_does_not_pull_the_person_back_into_simulate() {
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h, id) = two_step_send(&dir);
    let runner = s.lock().unwrap().jobs.clone();
    to_the_pause_card(&mut h);
    app_mut(&mut h).ui.workspace = Workspace::Layout;
    h.run_plan();
    runner.start(id, Origin::User, false).unwrap();
    frames_until(&mut h, "the job is done", |_| {
        runner
            .get(id)
            .is_some_and(|j| j.state == flatcraft_engine::jobs::state::JobState::Done)
    });
    for _ in 0..5 {
        h.step();
    }
    assert_eq!(app(&h).ui.workspace, Workspace::Layout);
    assert!(jobs_sim(&h).job_step().is_none());
    assert!(!app(&h).sim_holds(id));
}

/// A step that could not be simulated at the click still runs; the window
/// says why it has nothing to play.
#[test]
fn a_step_that_could_not_be_simulated_says_why() {
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h, id) = two_step_send(&dir);
    let runner = s.lock().unwrap().jobs.clone();
    let mut job = (*runner.frozen(id).unwrap()).clone();
    runner.cancel(id);
    job.steps[0].sim = None;
    job.steps[0].sim_error = Some("Too many samples.".into());
    let again = runner.submit(job);
    frames_until(&mut h, "the skip toast", |h| {
        app(h)
            .ui
            .toasts
            .iter()
            .any(|t| t.text == "Step 1 could not be simulated: Too many samples.")
    });
    // Nothing plays for it: the card before step 2 opens.
    frames_until(&mut h, "the pause card", |h| {
        app(h)
            .ui
            .start_check
            .card(again)
            .is_some_and(|c| c.hold.is_none())
    });
}

/// The knife simulator has a door with its name on it: "Simulate" beside
/// Play under the cut plan opens the simulation view.
#[test]
fn simulate_beside_play_opens_the_simulation() {
    use flatcraft::ui::timeline;
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    common::import_square(&s);
    let mut h = harness(&dir, s, false);
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    h.run_plan();
    common::wait_for_workers(&mut h);
    let play = h.get_by_label("Play").rect();
    let b = h.get_by_role_and_label(Role::Button, timeline::SIMULATE);
    assert!(
        (b.rect().center().y - play.center().y).abs() < 4.0,
        "on the playback bar"
    );
    assert!(!timeline::SIMULATE_CARD.contains('\u{2014}'));
    b.click();
    h.run_plan();
    assert!(app(&h).ui.cut.sim_view);
}

/// An empty document has nothing to simulate: Simulate is dimmed, and its
/// card says why and what to do.
#[test]
fn simulate_is_dimmed_on_an_empty_document() {
    use flatcraft::ui::timeline;
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = harness(&dir, s, false);
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    h.run_plan();
    common::wait_for_workers(&mut h);
    let b = h.get_by_role_and_label(Role::Button, timeline::SIMULATE);
    assert!(b.accesskit_node().is_disabled());
    assert!(!timeline::NOTHING_TO_SIMULATE.contains('\u{2014}'));
    assert!(timeline::NOTHING_TO_SIMULATE.contains("Import"));
}

#[test]
fn the_simulation_hints_group_hidden_objects_too() {
    let dir = tempfile::tempdir().unwrap();
    let s = plotter_session(&dir, "host", HOST);
    common::import_square(&s);
    let first = run(
        &s,
        "object.import_svg",
        json!({ "svg": r#"<svg xmlns="http://www.w3.org/2000/svg" width="200mm" height="200mm" viewBox="0 0 200 200"><ellipse cx="10" cy="10" rx="4" ry="3"/></svg>"#, "name": "Ellipse 1" }),
    )["id"]
        .as_u64()
        .unwrap();
    let copies = run(
        &s,
        "object.copies",
        json!({ "id": first, "count": 19, "gap_mm": 1.0 }),
    );
    let mut ids = vec![first];
    ids.extend(
        copies["ids"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_u64().unwrap()),
    );
    run(
        &s,
        "object.set_visible",
        json!({ "ids": ids, "visible": false }),
    );
    let mut h = harness(&dir, s.clone(), false);
    to_simulate(&mut h);
    common::wait_for_workers(&mut h);
    let texts = painted_texts(&h);
    let note = "20 objects are hidden and will not be cut.";
    assert_eq!(texts.iter().filter(|t| *t == note).count(), 1, "{texts:?}");
    assert!(
        !texts.iter().any(|t| t.contains("'Ellipse 1' is hidden")),
        "{texts:?}"
    );
}
