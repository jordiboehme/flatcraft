//! The Cut workspace, driven through egui_kittest.

use crate::common;
use common::RunPlan;

use std::sync::Arc;
use std::time::Duration;

use common::{
    AppHarness, FakePicker, FakeRevealer, app, app_mut, harness, harness_with, import_square,
    painted_texts, session, wait_for_source_check,
};
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use flatcraft::ui::Workspace;
use flatcraft::ui::cut::mm_text;
use flatcraft_engine::session::Origin;
use flatcraft_mcp::SharedSession;
use serde_json::{Value, json};

fn run(s: &SharedSession, cmd: &str, params: Value) -> Value {
    s.lock()
        .unwrap()
        .execute(cmd, params, Origin::User)
        .unwrap()
}

fn to_cut(h: &mut AppHarness) {
    app_mut(h).ui.workspace = Workspace::Prepare;
    h.run_plan();
}

/// Opens the Plan panel's Details.
fn details(h: &mut AppHarness) {
    let d = h.get_by_role_and_label(Role::Button, "Details");
    if d.accesskit_node().data().is_expanded() != Some(true) {
        d.click();
        h.run_plan();
    }
}

fn files_in(dir: &std::path::Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir)
        .map(|r| {
            r.filter_map(|e| e.ok())
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    v.sort();
    v
}

#[test]
fn send_writes_file_from_the_cut_panel() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let revealed = FakeRevealer::default();
    let r = revealed.clone();
    let mut h = harness_with(&dir, s.clone(), move |a| a.with_revealer(r));
    to_cut(&mut h);
    h.get_by_role_and_label(Role::Button, "Send to File Output")
        .click();
    h.run_plan();
    let out = dir.path().join("output");
    let names = files_in(&out);
    assert!(
        names.iter().any(|n| n.ends_with(".gpgl")),
        "no .gpgl in {names:?}"
    );
    // The file holds exactly the job the Cut workspace previewed.
    let gpgl_name = names.iter().find(|n| n.ends_with(".gpgl")).unwrap();
    let written = std::fs::read(out.join(gpgl_name)).unwrap();
    assert_eq!(written, app(&h).ui.cut.job().unwrap().job.bytes);
    let toast = app(&h).ui.toasts.last().cloned().unwrap();
    assert!(toast.text.starts_with("Sent!"), "{}", toast.text);
    // A maker says it, word for word and credited.
    assert!(
        flatcraft::ui::about::send_quotes()
            .any(|q| toast.text.ends_with(&flatcraft::ui::about::credited(q))),
        "{}",
        toast.text
    );
    let detail = toast.detail.clone().unwrap_or_default();
    assert!(detail.contains(".gpgl.txt"), "{detail}");
    let gpgl = toast.reveal.clone().unwrap();
    assert_eq!(gpgl.extension().unwrap(), "gpgl");
    let label = flatcraft::ui::files::reveal_label();
    h.get_by_label(label).click();
    h.run_plan();
    assert_eq!(*revealed.0.lock().unwrap(), vec![gpgl]);
}

#[test]
fn sent_bytes_show_in_the_debug_byte_log() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let mut h = harness(&dir, s.clone(), false);
    to_cut(&mut h);
    h.get_by_role_and_label(Role::Button, "Debug panel").click();
    h.run_plan();
    assert!(h.query_by_label("No device (File Output)").is_some());
    assert!(h.query_by_label("home").is_none());
    h.get_by_role_and_label(Role::Button, "Send to File Output")
        .click();
    h.run_plan();
    h.run_plan();
    let rows = &app(&h).ui.debug.log_rows;
    assert!(!rows.is_empty());
    // The last bytes are the home command; the job's end line follows them.
    let last_bytes = rows
        .iter()
        .rev()
        .find(|r| r.kind == flatcraft::ui::debug::RowKind::Bytes)
        .unwrap();
    assert_eq!(last_bytes.meaning, "home");
    assert!(h.query_by_label("home").is_some());
    // The listing of the current job.
    h.get_by_role_and_label(Role::Tab, "Listing").click();
    h.run_plan();
    assert!(
        h.query_by_label("FC18\t# blade offset 18 (firmware compensation)")
            .is_some()
    );
    let job = app(&h).ui.cut.job().unwrap();
    assert!(
        job.job
            .listing
            .iter()
            .any(|l| l.note.contains("'square', path 0, pass 1"))
    );
}

/// The line under the Send button, as painted.
fn send_line(h: &mut AppHarness) -> String {
    let ctx = h.ctx.clone();
    let snap = flatcraft::ui::prepare::snapshot_with(app_mut(h), &ctx, true);
    let line = match flatcraft::ui::cut::send_gate(&app(h).ui.cut, &snap) {
        Ok(()) => flatcraft::ui::cut::send_hint(&snap),
        Err(why) => why.to_string(),
    };
    assert!(painted_texts(h).contains(&line), "{line:?} not painted");
    line
}

/// The Send line says what is ready or what is missing, and the bar
/// shows the job's values (the steps' status lines of before).
#[test]
fn send_line_says_what_is_ready_or_missing() {
    use flatcraft::ui::cut;
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = harness(&dir, s.clone(), false);
    // A fresh document: nothing to cut yet.
    to_cut(&mut h);
    assert_eq!(send_line(&mut h), cut::NOTHING_TO_SEND);
    // A planned job, on file and then on USB (no machine of it yet), with
    // two passes.
    import_square(&s);
    h.run_plan();
    assert_eq!(send_line(&mut h), cut::READY_FILE);
    run(&s, "job.set_plotter", json!({ "id": "silhouette-cameo-2" }));
    run(&s, "job.set_overrides", json!({ "passes": 2 }));
    run(&s, "job.set_weeding", json!({ "box": true }));
    h.run_plan();
    assert_eq!(send_line(&mut h), cut::NO_MACHINE);
    // Passes by hand are a change against the material's one pass.
    assert_eq!(common::field_text(&h, "Passes (modified)"), "2");
    let texts = painted_texts(&h);
    for t in ["Silhouette Cameo 2", "Copy paper", "Quality"] {
        assert!(texts.iter().any(|x| x == t), "{t} in {texts:?}");
    }
    // The plotter preset is gone.
    s.lock().unwrap().doc_mut().document.job.plotter_id = "gone".into();
    h.run_plan();
    assert_eq!(send_line(&mut h), cut::NO_PLOTTER);
    // No preset to name: a plain "Send", dimmed.
    let b = h.get_by_role_and_label(Role::Button, "Send");
    assert!(b.accesskit_node().is_disabled());
}

/// Where the Cut bar's groups are, left to right (their footers, or
/// their tiles where the bar folded them).
fn group_rects(h: &AppHarness) -> Vec<egui::Rect> {
    flatcraft::ui::cut_bar::GROUPS
        .iter()
        .map(|g| {
            h.query_by_label(&flatcraft::ui::cut_bar::footer_name(*g))
                .unwrap_or_else(|| h.get_by_role_and_label(Role::Button, g.title()))
                .rect()
        })
        .collect()
}

/// Drags the Plan panel's left edge by `dx` points (negative: wider).
fn resize_cut_panel(h: &mut AppHarness, dx: f32) {
    // The Plan panel's left edge: right of the Machines panel or its rail.
    let m = &app(h).ui.machines;
    let edge = m
        .rect
        .or(m.rail)
        .map_or(app(h).ui.cut.canvas_rect.right(), |r| r.right());
    let send = h.get_by_label("Send to File Output").rect();
    let from = egui::pos2(edge + 1.0, send.center().y - 200.0);
    let to = from + egui::vec2(dx, 0.0);
    h.hover_at(from);
    h.run_plan();
    h.drag_at(from);
    h.run_plan();
    for t in [0.25, 0.5, 0.75, 1.0] {
        h.hover_at(from + (to - from) * t);
        h.run_plan();
    }
    h.drop_at(to);
    h.run_plan();
}

/// While a plan is built ("Planning..." under Send) and when it lands
/// (the ready line), neither the bar nor the Send button moves, at the
/// panel's default width and a wider one whose text room fits the ready
/// line on one line but not the planning line.
fn no_flicker_while_planned_again(widen: f32) {
    use std::sync::atomic::{AtomicBool, Ordering};
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let id = import_square(&s);
    let mut h = harness(&dir, s.clone(), false);
    to_cut(&mut h);
    if widen > 0.0 {
        resize_cut_panel(&mut h, -widen);
    }
    // The Send block: the main part and the Send menu's chevron.
    let room = h.get_by_label("Send to File Output").rect().width()
        + flatcraft::ui::metrics::SPLIT_CHEVRON;
    if widen > 0.0 {
        assert!((360.0..=420.0).contains(&room), "widened to {room}");
    }
    let before = group_rects(&h);
    let send = h.get_by_label("Send to File Output").rect();
    // From here, plans wait for the gate.
    let open = Arc::new(AtomicBool::new(false));
    let gate = open.clone();
    app_mut(&mut h).ui.cut.set_builder(move |input| {
        while !gate.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(2));
        }
        flatcraft_engine::job::build_classified(input)
    });
    for change in [
        json!({ "ids": [id], "dx_mm": 5.0, "dy_mm": 0.0 }),
        json!({ "ids": [id], "dx_mm": -5.0, "dy_mm": 0.0 }),
    ] {
        open.store(false, Ordering::SeqCst);
        run(&s, "object.move", change);
        let mut planning = 0;
        for _ in 0..6 {
            h.step();
            if app(&h).ui.cut.planning() {
                planning += 1;
            }
            assert_eq!(group_rects(&h), before, "{room}: the bar keeps its layout");
            assert_eq!(
                h.get_by_label("Send to File Output").rect(),
                send,
                "{room}: Send while planning"
            );
        }
        assert!(planning > 0, "{room}: the plan was never pending");
        assert!(
            h.query_by_label(flatcraft::ui::cut::PLANNING_SEND)
                .is_some()
        );
        open.store(true, Ordering::SeqCst);
        common::wait_for_workers(&mut h);
        assert!(h.query_by_label(flatcraft::ui::cut::READY_FILE).is_some());
        assert_eq!(
            h.get_by_label("Send to File Output").rect(),
            send,
            "{room}: Send after the plan landed"
        );
        assert_eq!(group_rects(&h), before);
    }
    let debug = h.get_by_role_and_label(Role::Button, "Debug panel").rect();
    for r in &before {
        assert!(r.max.x <= debug.min.x, "{r:?}");
    }
}

#[test]
fn the_bar_does_not_flicker_while_the_job_is_planned_again() {
    no_flicker_while_planned_again(0.0);
}

/// About 380 pt of text room: the ready line takes one line there, the
/// planning line two.
#[test]
fn send_does_not_jump_in_a_wider_panel() {
    no_flicker_while_planned_again(100.0);
}

#[test]
fn simulation_texts_have_no_em_dash() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    use flatcraft::ui::simulate as sim;
    let mut texts: Vec<String> = [
        sim::SIMULATING,
        sim::SIMULATING_CARD,
        sim::FIRMWARE_CANVAS,
        sim::COMPARE_CARD,
        sim::GRADE_CARD,
        sim::LEGEND_HEAD.1,
        sim::LEGEND_GOOD.1,
        sim::LEGEND_WARN.1,
        sim::LEGEND_BAD.1,
        sim::LEGEND_WASTE_MOVE.1,
        sim::LEGEND_ALIGNMENT.1,
        sim::LEGEND_RING.1,
        sim::LEGEND_COMMANDED.1,
        flatcraft::ui::timeline::SIM_SLIDER_CARD,
        flatcraft::ui::timeline::SIM_SPEED_CARD,
        flatcraft::ui::timeline::SIM_PLAY_CARD,
        flatcraft::ui::timeline::SIM_NOTHING,
    ]
    .map(String::from)
    .to_vec();
    let mut h = harness(&dir, s.clone(), false);
    to_cut(&mut h);
    app_mut(&mut h).ui.cut.sim_view = true;
    h.run_plan();
    texts.extend(painted_texts(&h));
    import_square(&s);
    common::wait_for_workers(&mut h);
    texts.extend(painted_texts(&h));
    let ctx = h.ctx.clone();
    let snap = flatcraft::ui::prepare::snapshot(app_mut(&mut h), &ctx);
    texts.push(flatcraft::ui::cut::sim_status_line(&app(&h).ui.cut, &snap));
    for t in texts {
        assert!(!t.contains('\u{2014}'), "{t}");
    }
}

#[test]
fn out_of_area_disables_send() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let id = import_square(&s);
    run(
        &s,
        "object.move",
        json!({ "ids": [id], "dx_mm": 1000.0, "dy_mm": 0.0 }),
    );
    let mut h = harness(&dir, s, false);
    to_cut(&mut h);
    details(&mut h);
    assert!(
        h.query_by_label("'square' is outside the cutting area.")
            .is_some()
    );
    assert!(h.query_by_label_contains("Refused").is_none());
    let send = h.get_by_role_and_label(Role::Button, "Send to File Output");
    assert!(send.accesskit_node().is_disabled());
    send.click();
    h.run_plan();
    assert!(files_in(&dir.path().join("output")).is_empty());
}

/// Puts the document of `s` on a File Output machine whose blade FlatCraft
/// steers.
fn steer(dir: &tempfile::TempDir, s: &SharedSession) {
    let plotters = dir.path().join("profiles/plotters");
    std::fs::create_dir_all(&plotters).unwrap();
    std::fs::write(
        plotters.join("steered.toml"),
        "id = \"steered\"\nname = \"Steered\"\ninherits = \"file-output-gpgl-cameo2\"\nknife_compensation = { Host = { offset_mm = 0.45, pivot_threshold_deg = 0.0 } }\nblade_offset_mm = 0.45\n",
    )
    .unwrap();
    s.lock().unwrap().profiles.reload().unwrap();
    run(s, "job.set_plotter", json!({ "id": "steered" }));
}

/// The alignment cut is drawn and played, but it is no path of the design:
/// it has no number, and the counts leave it out.
#[test]
fn the_alignment_cut_is_no_numbered_path() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    steer(&dir, &s);
    let id = run(
        &s,
        "object.import_svg",
        json!({ "svg": THREE_SVG, "name": "three" }),
    )["id"]
        .clone();
    run(
        &s,
        "object.move",
        json!({ "ids": [id], "x_mm": 60, "y_mm": 60 }),
    );
    let mut h = harness(&dir, s.clone(), false);
    to_cut(&mut h);
    details(&mut h);
    let job = app(&h).ui.cut.job().unwrap();
    assert_eq!(
        job.plan.toolpaths[0].kind,
        flatcraft_path::ToolpathKind::Alignment
    );
    assert_eq!(job.toolpaths_cut(), 3);
    // All four lines play.
    assert_eq!(app(&h).ui.cut.timeline.total, 4);
    assert!(h.query_by_label("3 of 3").is_some());
    // The window paints numbers elsewhere too: those that stay without a
    // path do not count.
    let painted = |h: &mut AppHarness, index: usize| {
        app_mut(h).ui.cut.timeline.index = index;
        h.run_plan();
        painted_texts(h)
    };
    let without = painted(&mut h, 0);
    let numbers = |h: &mut AppHarness, index: usize| -> Vec<String> {
        let mut texts = painted(h, index);
        for t in &without {
            if let Some(i) = texts.iter().position(|x| x == t) {
                texts.remove(i);
            }
        }
        texts.retain(|t| ["1", "2", "3", "4"].contains(&&**t));
        texts.sort();
        // The rim of a number is the same text around it.
        texts.dedup();
        texts
    };
    assert_eq!(numbers(&mut h, 4), ["1", "2", "3"]);
    for (index, text, seen) in [
        (1, "0 of 3", &[][..]),
        (2, "1 of 3", &["1"]),
        (3, "2 of 3", &["1", "2"]),
    ] {
        assert_eq!(numbers(&mut h, index), seen, "{text}");
        assert_eq!(app(&h).ui.cut.visible_toolpaths(), index);
        assert!(h.query_by_label(text).is_some(), "{text}");
    }
}

/// What lies on the sheets is read once per state of the document, for all
/// steps, and not again while nothing changes.
#[test]
fn nine_steps_share_one_sheet() {
    use flatcraft_engine::sheet::built_here;
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    steer(&dir, &s);
    for i in 0..9 {
        let id = run(
            &s,
            "object.import_svg",
            json!({ "svg": THREE_SVG, "name": format!("part {i}") }),
        )["id"]
            .clone();
        run(
            &s,
            "object.move",
            json!({ "ids": [id], "x_mm": 60, "y_mm": 10 + 30 * i }),
        );
        if i > 0 {
            let step = run(&s, "steps.add", json!({ "tool": "blade" }))["id"].clone();
            run(&s, "object.set_step", json!({ "ids": [id], "step": step }));
        }
    }
    let mut h = harness(&dir, s.clone(), false);
    let before = built_here();
    to_cut(&mut h);
    h.run_plan();
    assert_eq!(built_here() - before, 1);
    for _ in 0..5 {
        h.run_plan();
    }
    assert_eq!(built_here() - before, 1);
    let ids = s.lock().unwrap().doc().document.objects[0].id.0;
    let before = built_here();
    run(&s, "object.set_cut", json!({ "ids": [ids], "cut": false }));
    let command = built_here() - before;
    h.run_plan();
    assert_eq!(built_here() - before - command, 1);
}

/// Three separate 20 mm squares.
const THREE_SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="200mm" height="200mm" viewBox="0 0 200 200"><rect x="10" y="10" width="20" height="20"/><rect x="60" y="10" width="20" height="20"/><rect x="110" y="10" width="20" height="20"/></svg>"#;

#[test]
fn timeline_limits_drawn_paths() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    run(
        &s,
        "object.import_svg",
        json!({ "svg": THREE_SVG, "name": "three" }),
    );
    let mut h = harness(&dir, s.clone(), false);
    to_cut(&mut h);
    details(&mut h);
    assert_eq!(app(&h).ui.cut.timeline.total, 3);
    assert_eq!(app(&h).ui.cut.visible_toolpaths(), 3);
    assert!(h.query_by_label("3 of 3").is_some());
    app_mut(&mut h).ui.cut.timeline.index = 1;
    h.run_plan();
    assert_eq!(app(&h).ui.cut.visible_toolpaths(), 1);
    assert!(h.query_by_label("1 of 3").is_some());
    // A changed job starts over with all toolpaths shown.
    // Two passes on closed rings are chained laps: still three toolpaths.
    run(&s, "job.set_overrides", json!({ "passes": 2 }));
    h.run_plan();
    assert_eq!(app(&h).ui.cut.timeline.total, 3);
    assert_eq!(app(&h).ui.cut.visible_toolpaths(), 3);
    assert!(h.query_by_label("3 of 3").is_some());
}

#[test]
fn details_show_the_plan_numbers() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let preview = run(&s, "job.preview", json!({}));
    let mut h = harness(&dir, s, false);
    to_cut(&mut h);
    details(&mut h);
    for label in ["Paths", "Cut length", "Travel length"] {
        assert!(h.query_by_label(label).is_some(), "{label}");
    }
    let cut = mm_text(preview["cut_mm"].as_f64().unwrap());
    let travel = mm_text(preview["travel_mm"].as_f64().unwrap());
    assert!(h.query_by_label(&cut).is_some(), "{cut}");
    assert!(h.query_by_label(&travel).is_some(), "{travel}");
    assert_eq!(preview["toolpaths"], 1);
    assert_eq!(app(&h).ui.cut.visible_toolpaths(), 1);
}

/// A path too small for one plotter step is not cut, so "Paths" leaves it
/// out, as job.preview and the warning do.
#[test]
fn paths_count_leaves_out_what_is_not_cut() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    // 0.03 mm from x = 9.98 mm: both ends round to one plotter step.
    let speck = r#"<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="100mm" viewBox="0 0 100 100"><path d="M60 60 L60.03 60" stroke="black" fill="none"/></svg>"#;
    let id = run(
        &s,
        "object.import_svg",
        json!({ "svg": speck, "name": "speck" }),
    )["id"]
        .clone();
    run(
        &s,
        "object.set_cut_options",
        json!({ "ids": [id], "mode": "all_lines", "strokes": "centre_line", "auto_threshold_mm": 1.5 }),
    );
    run(
        &s,
        "object.move",
        json!({ "ids": [id], "x_mm": 9.98, "y_mm": 20.0 }),
    );
    let preview = run(&s, "job.preview", json!({}));
    assert_eq!(preview["toolpaths"], 1);
    let planned = s
        .lock()
        .unwrap()
        .doc()
        .last_job()
        .unwrap()
        .plan
        .toolpaths
        .len();
    assert_eq!(planned, 2, "the plan still holds the speck");
    let mut h = harness(&dir, s, false);
    to_cut(&mut h);
    details(&mut h);
    let job = app(&h).ui.cut.job().expect("a built job");
    assert_eq!(job.toolpaths_cut(), 1);
    assert!(
        h.query_by_label("1 path fits inside one plotter step and is not cut.")
            .is_some()
    );
    // The stats show 1 path, not the plan's 2.
    assert!(h.query_by_label("Paths").is_some());
    assert!(h.query_by_label("1").is_some());
    assert!(h.query_by_label("2").is_none());
}

/// "Weed paths" counts like "Paths": a weed path the emitter leaves out
/// is not cut, so it is not counted.
#[test]
fn weed_count_leaves_out_what_is_not_cut() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    run(
        &s,
        "job.set_weeding",
        json!({ "box": true, "lines": "both" }),
    );
    run(&s, "job.preview", json!({}));
    let mut job = s.lock().unwrap().doc().last_job().unwrap().clone();
    let weeds = flatcraft::ui::cut::weed_count(&job);
    assert!(weeds > 0);
    let all = job.toolpaths_cut();
    // Firmware compensation: one run per toolpath, so the run index is the
    // toolpath index.
    let first_weed = job
        .plan
        .toolpaths
        .iter()
        .position(|t| t.kind == flatcraft_path::ToolpathKind::Weed)
        .unwrap();
    job.job.collapsed = vec![first_weed];
    assert_eq!(flatcraft::ui::cut::weed_count(&job), weeds - 1);
    assert_eq!(job.toolpaths_cut(), all - 1);
}

#[test]
fn the_machine_list_shows_the_transport() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = harness(&dir, s.clone(), false);
    to_cut(&mut h);
    h.get_by_label("Machine list").click();
    h.run_plan();
    let out = dir.path().join("output");
    let text = format!("File Output → {}", out.display());
    assert!(h.query_by_label(&text).is_some(), "{text}");
    run(&s, "job.set_plotter", json!({ "id": "silhouette-cameo-2" }));
    h.run_plan();
    assert!(h.query_by_label("USB 0b4d:112b").is_some());
    assert!(
        h.query_by_role_and_label(Role::Button, "Send to Cameo 2")
            .is_some()
    );
}

#[test]
fn capture_viewer_shows_decoded_records() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let fixture = dir.path().join("cameo.jsonl");
    std::fs::write(
        &fixture,
        concat!(
            r#"{"t":0.0,"dir":"out","ep":"0x01","hex":"1b04"}"#,
            "\n",
            r#"{"t":0.25,"dir":"out","ep":"0x01","hex":"4803"}"#,
            "\n",
            r#"{"t":0.5,"dir":"in","ep":"0x82","hex":"3003","dev":7}"#,
            "\n",
        ),
    )
    .unwrap();
    let picker = FakePicker::answering([fixture]);
    let requests = picker.requests.clone();
    let mut h = harness_with(&dir, s, move |a| a.with_file_picker(picker));
    to_cut(&mut h);
    h.get_by_role_and_label(Role::Button, "Debug panel").click();
    h.run_plan();
    h.get_by_role_and_label(Role::Tab, "Capture").click();
    h.run_plan();
    h.get_by_role_and_label(Role::Button, "Open capture...")
        .click();
    h.run_plan();
    let req = requests.lock().unwrap()[0].clone();
    assert_eq!(req.filters[0].1, vec!["jsonl".to_string()]);
    for label in ["init", "home", "reply 0", "4803", "0.250 s", "cameo.jsonl"] {
        assert!(h.query_by_label(label).is_some(), "{label}");
    }
    let rows = &app(&h).ui.debug.capture.as_ref().unwrap().rows;
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[2].dir, "in");
}

#[test]
fn a_broken_capture_says_why() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let fixture = dir.path().join("broken.jsonl");
    std::fs::write(&fixture, "{\"t\":0}\n").unwrap();
    let picker = FakePicker::answering([fixture]);
    let mut h = harness_with(&dir, s, move |a| a.with_file_picker(picker));
    to_cut(&mut h);
    h.get_by_role_and_label(Role::Button, "Debug panel").click();
    h.run_plan();
    h.get_by_role_and_label(Role::Tab, "Capture").click();
    h.run_plan();
    h.get_by_role_and_label(Role::Button, "Open capture...")
        .click();
    h.run_plan();
    let toast = app(&h).ui.toasts.last().cloned().unwrap();
    assert!(toast.text.contains("broken.jsonl"), "{}", toast.text);
    assert!(toast.text.contains("line 1"), "{}", toast.text);
    assert!(app(&h).ui.debug.capture.is_none());
}

#[test]
fn debug_listing_shows_preview_and_last_sent() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let mut h = harness(&dir, s.clone(), false);
    to_cut(&mut h);
    h.get_by_role_and_label(Role::Button, "Debug panel").click();
    h.run_plan();
    h.get_by_role_and_label(Role::Tab, "Listing").click();
    h.run_plan();
    assert!(
        h.query_by_label("Preview of the current job (.gpgl.txt)")
            .is_some()
    );
    h.get_by_role_and_label(Role::RadioButton, "Last sent")
        .click();
    h.run_plan();
    assert!(h.query_by_label("Nothing sent yet.").is_some());
    h.get_by_role_and_label(Role::Button, "Send to File Output")
        .click();
    h.run_plan();
    // The document changes after the send: the preview follows it, the
    // last sent listing does not.
    run(&s, "job.set_overrides", json!({ "speed": 2 }));
    h.run_plan();
    h.get_by_role_and_label(Role::RadioButton, "Last sent")
        .click();
    h.run_plan();
    let gpgl = files_in(&dir.path().join("output"))
        .into_iter()
        .find(|n| n.ends_with(".gpgl"))
        .unwrap();
    assert!(
        h.query_by_label(&format!("Last sent: {gpgl}.txt"))
            .is_some()
    );
    assert!(h.query_by_label("!10\t# speed 10").is_some());
    h.get_by_role_and_label(Role::RadioButton, "Preview")
        .click();
    h.run_plan();
    assert!(h.query_by_label("!2\t# speed 2").is_some());
}

fn open_last_sent(h: &mut AppHarness) {
    h.get_by_role_and_label(Role::Button, "Debug panel").click();
    h.run_plan();
    h.get_by_role_and_label(Role::Tab, "Listing").click();
    h.run_plan();
    h.get_by_role_and_label(Role::RadioButton, "Last sent")
        .click();
    h.run_plan();
}

fn sent_listing_name(dir: &tempfile::TempDir) -> String {
    let gpgl = files_in(&dir.path().join("output"))
        .into_iter()
        .find(|n| n.ends_with(".gpgl"))
        .unwrap();
    format!("Last sent: {gpgl}.txt")
}

#[test]
fn a_send_made_while_the_debug_panel_is_closed_shows_later() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let mut h = harness(&dir, s.clone(), false);
    to_cut(&mut h);
    h.get_by_role_and_label(Role::Button, "Send to File Output")
        .click();
    h.run_plan();
    // A preview after the send does not hide it.
    run(&s, "job.preview", json!({}));
    h.run_plan();
    open_last_sent(&mut h);
    assert!(h.query_by_label(&sent_listing_name(&dir)).is_some());
}

#[test]
fn last_sent_belongs_to_the_active_document() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let first = s.lock().unwrap().doc().id();
    let mut h = harness(&dir, s.clone(), false);
    to_cut(&mut h);
    h.get_by_role_and_label(Role::Button, "Send to File Output")
        .click();
    h.run_plan();
    let sent = sent_listing_name(&dir);
    open_last_sent(&mut h);
    assert!(h.query_by_label(&sent).is_some());
    run(&s, "document.new", json!({}));
    wait_for_source_check(&mut h);
    assert!(h.query_by_label("Nothing sent yet.").is_some());
    assert!(h.query_by_label(&sent).is_none());
    run(&s, "document.switch", json!({ "doc_id": first }));
    wait_for_source_check(&mut h);
    assert!(h.query_by_label(&sent).is_some());
}

#[test]
fn skipped_objects_are_left_out_of_the_cut_preview() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    run(
        &s,
        "object.import_svg",
        json!({ "svg": THREE_SVG, "name": "three" }),
    );
    let extra = run(
        &s,
        "object.import_svg",
        json!({ "svg": THREE_SVG, "name": "spare" }),
    );
    let mut h = harness(&dir, s.clone(), false);
    to_cut(&mut h);
    details(&mut h);
    assert_eq!(app(&h).ui.cut.timeline.total, 6);
    run(
        &s,
        "object.set_cut",
        json!({ "ids": [extra["id"]], "cut": false }),
    );
    h.run_plan();
    assert_eq!(app(&h).ui.cut.timeline.total, 3);
}

#[test]
fn cut_moves_are_magenta_and_travel_is_faint() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let mut h = harness(&dir, s, false);
    to_cut(&mut h);
    details(&mut h);
    // The test harness runs the dark theme, so a mat without a colour of
    // its own has the dark default.
    let default_mat = flatcraft_device::DEFAULT_MAT_COLOR_DARK;
    let [r, g, b] = flatcraft_core::colour::cut_colour(default_mat);
    let magenta = egui::Color32::from_rgb(r, g, b);
    let shapes = common::painted(&h);
    let cut_lines = shapes
        .iter()
        .filter(|s| matches!(s, egui::Shape::Path(p) if p.stroke.color == egui::epaint::ColorMode::Solid(magenta)))
        .count();
    assert!(cut_lines >= 1, "no cut line in the cut magenta");
}

#[test]
fn weeding_controls_set_the_job_and_dim_what_does_not_apply() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let mut h = harness(&dir, s.clone(), false);
    to_cut(&mut h);
    // Each weeding change starts the kept and waste worker; it asks for a
    // repaint when done, which on a busy machine comes after a few frames.
    // Settle by clock, not by a count of frames.
    common::settle(&mut h);
    // The box and the lines are on the Cut bar, in the Weeding group; the
    // other values are in its list. The three values, dimmed or not:
    let values = |h: &mut AppHarness| -> [bool; 3] {
        h.get_by_label("Weeding list").click();
        common::settle(h);
        let out = ["Box margin", "One box per object", "Line spacing"]
            .map(|l| h.get_by_label(l).accesskit_node().is_disabled());
        h.key_press(egui::Key::Escape);
        common::settle(h);
        out
    };
    // Off by default: the box margin, per object and the spacing are dimmed.
    assert_eq!(values(&mut h), [true, true, true]);
    let weed_box = h.get_by_role_and_label(Role::CheckBox, "Weed box");
    assert!(!weed_box.accesskit_node().is_disabled());
    let before = common::undo_len(&s);
    weed_box.click();
    common::settle(&mut h);
    let state = run(&s, "document.state", json!({}));
    assert_eq!(state["job"]["weed"]["box"], true);
    assert_eq!(common::undo_len(&s), before + 1, "one undo step");
    assert_eq!(values(&mut h), [false, false, true]);
    // The lines combo picks a direction; then the spacing applies.
    h.get_by_label("Weed lines").click();
    common::settle(&mut h);
    // A guard against a layout change that moves the entry out of view
    // (today it is in view and the scroll does nothing). This test flaked
    // once (Task 60); the cause is unconfirmed.
    h.get_by_label("Both").scroll_to_me();
    common::settle(&mut h);
    h.get_by_label("Both").click();
    common::settle(&mut h);
    let state = run(&s, "document.state", json!({}));
    assert_eq!(state["job"]["weed"]["lines"], "both");
    assert!(!values(&mut h)[2]);
    // The margin also sets where the lines stop: with the box off and the
    // lines on it stays enabled; with both off it is dimmed.
    run(&s, "job.set_weeding", json!({ "box": false }));
    common::settle(&mut h);
    assert_eq!(values(&mut h)[..2], [false, true]);
    run(&s, "job.set_weeding", json!({ "lines": "off" }));
    common::settle(&mut h);
    assert!(values(&mut h)[0]);
}

#[test]
fn details_count_and_the_canvas_dashes_weed_paths() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let mut h = harness(&dir, s.clone(), false);
    to_cut(&mut h);
    details(&mut h);
    let dashes = |h: &AppHarness| {
        common::painted(h)
            .iter()
            .filter(|s| matches!(s, egui::Shape::LineSegment { .. }))
            .count()
    };
    // Weeding off: the stat and the legend row stay visible, dimmed. (The
    // Cut bar's Show switches share some names; they are left out.)
    let off = |h: &AppHarness, label: &str| {
        h.query_all_by_label(label)
            .find(|n| n.accesskit_node().role() != Role::CheckBox)
            .unwrap_or_else(|| panic!("{label}"))
            .accesskit_node()
            .is_disabled()
    };
    assert!(!off(&h, flatcraft::ui::cut::LEGEND_TRAVEL.0));
    assert!(off(&h, "Weed paths"));
    assert!(off(&h, flatcraft::ui::cut::LEGEND_WEED.0));
    assert!(!off(&h, flatcraft::ui::cut::LEGEND_TRAVEL.0));
    let plain = dashes(&h);
    run(
        &s,
        "job.set_weeding",
        json!({ "box": true, "margin_mm": 10, "lines": "both", "spacing_mm": 20 }),
    );
    h.run_plan();
    assert!(!off(&h, "Weed paths"));
    assert!(!off(&h, flatcraft::ui::cut::LEGEND_WEED.0));
    // The weed box is drawn in dashes: many more line segments, in the
    // weed blue of the theme on this mat.
    assert!(dashes(&h) > plain + 20, "{} vs {plain}", dashes(&h));
    let t = app(&h).tokens;
    let blue = flatcraft::ui::canvas::weed_rgb(flatcraft_device::DEFAULT_MAT_COLOR_DARK, &t);
    let blue_dashes = common::painted(&h)
        .iter()
        .filter(|s| matches!(s, egui::Shape::LineSegment { stroke, .. } if stroke.color == blue))
        .count();
    assert!(blue_dashes > 20, "{blue_dashes} blue dashes");
}

/// One source: the window builds the cut geometry outside the session
/// lock and stores it in the document's cache; the engine then reads that
/// same build, and a move makes both build again.
#[test]
fn the_window_and_the_engine_share_the_cut_geometry() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let id = import_square(&s);
    let mut h = harness(&dir, s.clone(), false);
    to_cut(&mut h);
    let cached = s.lock().unwrap().doc().cached_cut_geometry().unwrap();
    let engine = s.lock().unwrap().cut_geometry().unwrap();
    assert!(Arc::ptr_eq(&cached, &engine));
    run(&s, "object.move", json!({ "ids": [id], "dx_mm": 3.0 }));
    let before = s.lock().unwrap().doc().cached_cut_geometry().unwrap();
    assert!(
        Arc::ptr_eq(&cached, &before),
        "the move itself built nothing"
    );
    h.run_plan();
    let moved = s.lock().unwrap().doc().cached_cut_geometry().unwrap();
    assert!(!Arc::ptr_eq(&cached, &moved), "the window built it again");
    assert!(Arc::ptr_eq(
        &moved,
        &s.lock().unwrap().cut_geometry().unwrap()
    ));
}

/// The section headers (buttons) shown now.
fn has_section(h: &AppHarness, title: &str) -> bool {
    h.query_by_role_and_label(Role::Button, title).is_some()
}

#[test]
fn cut_panels_use_sections_with_summaries() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let mut h = harness(&dir, s, false);
    to_cut(&mut h);
    assert!(has_section(&h, "Details"));
    // Open by default.
    assert!(h.query_by_label("Cut length").is_some(), "open");
    // Folded, the section shows its one-line summary.
    h.get_by_role_and_label(Role::Button, "Details").click();
    h.run_plan();
    assert!(h.query_by_label("Cut length").is_none(), "folded");
    let job = app(&h).ui.cut.job().unwrap();
    let summary = format!("1 path · {}", mm_text(job.plan.cut_mm));
    assert!(painted_texts(&h).contains(&summary), "{summary}");
    // The fold is remembered for the window, in the preferences.
    assert_eq!(
        app(&h)
            .session
            .lock()
            .unwrap()
            .prefs
            .panel_sections
            .get(flatcraft::ui::cut::DETAILS),
        Some(&false)
    );
    details(&mut h);
    assert_eq!(
        app(&h)
            .session
            .lock()
            .unwrap()
            .prefs
            .panel_sections
            .get(flatcraft::ui::cut::DETAILS),
        Some(&true)
    );
    // The simulation view has its own sections.
    app_mut(&mut h).ui.cut.sim_view = true;
    common::wait_for_workers(&mut h);
    for title in ["Numbers", "Hints", "Worst spots", "Strategies", "Legend"] {
        assert!(has_section(&h, title), "Simulation: {title}");
    }
}

#[test]
fn the_notes_are_in_details() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    run(
        &s,
        "document.set_notes",
        json!({ "notes": "Tape the corners down." }),
    );
    let mut h = harness(&dir, s, false);
    to_cut(&mut h);
    details(&mut h);
    assert!(h.query_by_label("Notes").is_some());
    assert!(h.query_by_label("Tape the corners down.").is_some());
}

#[test]
fn the_cut_panel_scrolls_long_content() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let notes: Vec<String> = (1..=40)
        .map(|i| format!("Line {i} of the notes."))
        .collect();
    run(
        &s,
        "document.set_notes",
        json!({ "notes": notes.join("\n") }),
    );
    let mut h = common::harness_sized(&dir, s, [1400.0, 600.0], 8, |a| a);
    to_cut(&mut h);
    details(&mut h);
    let header = |h: &AppHarness| h.get_by_role_and_label(Role::Button, "Details").rect();
    let send = h.get_by_label("Send to File Output").rect();
    let before = header(&h);
    h.hover_at(before.center() + egui::vec2(0.0, 120.0));
    h.event(egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(0.0, -200.0),
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Trackpad,
        modifiers: egui::Modifiers::NONE,
    });
    h.run_plan();
    let after = header(&h);
    assert!(after.top() < before.top() - 50.0, "{before:?} {after:?}");
    // The heading and the Send button stay where they are.
    let heading = h.get_by_label("Collapse the Plan panel").rect();
    assert!(heading.top() < 200.0, "{heading:?}");
    assert_eq!(h.get_by_label("Send to File Output").rect(), send);
}

/// Sending to the simulator runs off the session lock on a worker and
/// writes nothing; the toast says so once the cut has played to its end.
#[test]
fn send_to_the_simulator_writes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    s.lock()
        .unwrap()
        .execute(
            "job.set_plotter",
            json!({ "id": "simulator:silhouette-cameo-2" }),
            Origin::User,
        )
        .unwrap();
    let mut h = harness_with(&dir, s.clone(), |a| a);
    to_cut(&mut h);
    h.get_by_role_and_label(Role::Button, "Send to Simulator (Silhouette Cameo 2)")
        .click();
    for _ in 0..50 {
        h.run_plan();
        if app(&h)
            .ui
            .toasts
            .iter()
            .any(|t| t.text == flatcraft::ui::SIMULATED)
        {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert!(
        app(&h)
            .ui
            .toasts
            .iter()
            .any(|t| t.text == flatcraft::ui::SIMULATED),
        "{:?}",
        app(&h)
            .ui
            .toasts
            .iter()
            .map(|t| &t.text)
            .collect::<Vec<_>>()
    );
    // The toast came when the playback in Jobs reached the end.
    let clock = app(&h).ui.jobs.sim.clock;
    assert!(clock.playing.is_none() && clock.t_mm == clock.total_mm);
    assert!(files_in(&dir.path().join("output")).is_empty());
    let g = s.lock().unwrap();
    assert!(g.doc().last_sent().is_none());
    assert!(g.cut_log().entries.is_empty());
}

/// The filled rectangles painted inside `rect`, with their fill.
fn fills_in(h: &AppHarness, rect: egui::Rect) -> Vec<(egui::Color32, egui::Rect)> {
    common::painted(h)
        .into_iter()
        .filter_map(|s| match s {
            egui::Shape::Rect(r) if r.fill.a() > 0 && rect.contains_rect(r.rect) => {
                Some((r.fill, r.rect))
            }
            _ => None,
        })
        .collect()
}

#[test]
fn the_step_picker_shows_the_sheet_colour() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let b = import_square(&s);
    run(&s, "steps.add", json!({ "ids": [b] }));
    let red = json!({ "id": 2, "material_colour": "#D62828" });
    run(&s, "steps.set", red);
    let mut h = harness(&dir, s, false);
    to_cut(&mut h);
    let squares = |step: &str| -> Vec<egui::Rect> {
        let label = flatcraft::ui::cut::step_pick_label(step);
        let row = h.get_by_role_and_label(Role::Button, &label).rect();
        fills_in(&h, row)
            .into_iter()
            .filter(|(fill, _)| *fill == egui::Color32::from_rgb(0xD6, 0x28, 0x28))
            .map(|(_, rect)| rect)
            .collect()
    };
    assert_eq!(squares("Step 1"), []);
    let square = squares("Step 2");
    assert_eq!(square.len(), 1);
    h.get_by_role_and_label(Role::Image, "Material colour: red");
    // Its card is about the colour, without the row's own.
    use flatcraft::ui::{cut::STEP_PICK_CARD, jobs::panel::SWATCH_CARD};
    h.ctx
        .global_style_mut(|st| st.interaction.tooltip_delay = 0.0);
    h.hover_at(square[0].center());
    h.run_plan();
    h.run_plan();
    h.get_by_label_contains(SWATCH_CARD);
    assert!(h.query_by_label_contains(STEP_PICK_CARD).is_none());
}

/// Send is the Cut workspace's one filled button: the cut magenta while it
/// can be pressed, a plain dimmed button while it cannot.
#[test]
fn send_is_the_one_filled_button_in_cut() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let mut h = harness(&dir, s.clone(), false);
    to_cut(&mut h);
    let t = app(&h).tokens;
    let screen = h.ctx.content_rect();
    let send = h
        .get_by_role_and_label(Role::Button, "Send to File Output")
        .rect();
    let filled: Vec<_> = fills_in(&h, screen)
        .into_iter()
        // The workspace tile's thin colour bar is no button.
        .filter(|(c, r)| *c == t.accent_cut && r.height() >= flatcraft::ui::metrics::ICON_BUTTON)
        .collect();
    // The split button's two parts are one button to the eye: every
    // filled rect lies in the Send block (the main part and the chevron
    // that opens the Send menu), and the main part is filled.
    let chevron = h
        .get_by_role_and_label(Role::Button, flatcraft::ui::cut::SEND_MENU)
        .rect();
    assert!(
        (chevron.left() - send.right()).abs() < 1.0,
        "the chevron touches the main part: {chevron:?} {send:?}"
    );
    let block = send.union(chevron).expand(0.5);
    assert_eq!(filled.len(), 2, "{filled:?}");
    assert!(
        filled.iter().all(|(_, r)| block.contains_rect(*r)),
        "{filled:?} outside {block:?}"
    );
    assert!(
        filled.iter().any(|(_, r)| r.intersects(send)),
        "{filled:?} is not {send:?}"
    );
    assert!(
        filled.iter().any(|(_, r)| r.intersects(chevron)),
        "the chevron is filled too: {filled:?}"
    );
    // Its text is the dark ink, never white.
    let texts = common::painted(&h);
    assert!(texts.iter().any(|s| matches!(s,
        egui::Shape::Text(tx) if send.contains(tx.pos)
            && tx.galley.job.sections.iter().any(|x| x.format.color == t.on_cut))));
    // Without a material it is dimmed and not filled.
    s.lock()
        .unwrap()
        .doc_mut()
        .document
        .job
        .primary_mut()
        .material_id = "gone".into();
    // Its type and the default material are gone too: nothing can
    // stand in.
    s.lock().unwrap().prefs.default_material = "gone".into();
    s.lock()
        .unwrap()
        .doc_mut()
        .document
        .job
        .primary_mut()
        .material_type
        .clear();
    h.run_plan();
    assert!(
        h.get_by_role_and_label(Role::Button, "Send to File Output")
            .accesskit_node()
            .is_disabled()
    );
    assert!(
        fills_in(&h, screen)
            .iter()
            .all(|(c, r)| *c != t.accent_cut || r.height() < flatcraft::ui::metrics::ICON_BUTTON),
        "a dimmed Send is not filled"
    );
}

/// An empty document is where every project starts: a quiet card, not a
/// red alarm. Send stays dimmed, Details says what will show, and there
/// is no test cut card yet.
#[test]
fn an_empty_document_is_a_quiet_card_and_send_stays_dimmed() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = harness(&dir, s.clone(), false);
    to_cut(&mut h);
    let t = app(&h).tokens;
    h.get_by_label("Empty document");
    assert!(
        h.get_by_role_and_label(Role::Button, "Send to File Output")
            .accesskit_node()
            .is_disabled()
    );
    // No red anywhere in the panel: not the card, not its title line.
    let panel = h.get_by_label("Empty document").rect().expand(400.0);
    for shape in common::painted(&h) {
        match shape {
            egui::Shape::Rect(r) if panel.contains_rect(r.rect) => {
                assert_ne!(r.stroke.color, t.danger.gamma_multiply(0.6));
                assert_ne!(r.fill, t.danger.gamma_multiply(0.10));
            }
            egui::Shape::Text(tx) if panel.contains(tx.pos) => {
                assert!(
                    tx.galley
                        .job
                        .sections
                        .iter()
                        .all(|x| x.format.color != t.danger),
                    "{}",
                    tx.galley.text()
                );
            }
            _ => {}
        }
    }
    details(&mut h);
    h.get_by_label(flatcraft::ui::cut::NO_PLAN);
    assert!(h.query_by_label("...").is_none());
    assert!(
        h.query_by_label(flatcraft::ui::materials::TEST_CUT_TITLE)
            .is_none()
    );
}

/// The test cut card shows once per material and folds to one line after
/// the first Send; the line keeps the button. A send to the simulator logs
/// no cut, so the material is still new afterwards; a written file or a
/// real cut logs one, and then there is no card at all.
#[test]
fn the_test_cut_card_folds_after_the_first_send() {
    use flatcraft::ui::materials::{TEST_CUT_BUTTON, TEST_CUT_TITLE, test_cut_line};
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    run(&s, "job.set_material", json!({ "id": "copy-paper" }));
    let mut h = harness(&dir, s.clone(), false);
    to_cut(&mut h);
    h.get_by_label(TEST_CUT_TITLE);
    h.get_by_role_and_label(Role::Button, "Send to File Output")
        .click();
    h.run_plan();
    // A real send folds the card, and its cut log entry means the
    // material was cut: the card is gone.
    assert!(flatcraft::ui::materials::test_cut_was_folded(
        &h.ctx,
        "copy-paper"
    ));
    common::select_none(&s);
    common::to_layout(&mut h);
    common::show_job(&mut h);
    assert!(h.query_by_label(TEST_CUT_TITLE).is_none());
    assert!(h.query_by_label(&test_cut_line("Copy paper")).is_none());
    assert!(
        h.query_by_role_and_label(Role::Button, TEST_CUT_BUTTON)
            .is_none()
    );
}

/// A send to the simulator is no test cut: the card stays whole.
#[test]
fn a_simulator_send_leaves_the_test_cut_card_whole() {
    use flatcraft::ui::materials::TEST_CUT_TITLE;
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    run(&s, "job.set_material", json!({ "id": "copy-paper" }));
    run(
        &s,
        "job.set_plotter",
        json!({ "id": "simulator:silhouette-cameo-2" }),
    );
    let mut h = harness(&dir, s.clone(), false);
    to_cut(&mut h);
    h.get_by_label(TEST_CUT_TITLE);
    h.get_by_role_and_label(Role::Button, "Send to Simulator (Silhouette Cameo 2)")
        .click();
    // The send plays the cut; its toast comes at the end.
    common::wait_for_long(&mut h);
    h.run_plan();
    assert!(app(&h).ui.jobs.sim.clock.playing.is_none());
    assert!(
        app(&h)
            .ui
            .toasts
            .iter()
            .any(|t| t.text == flatcraft::ui::SIMULATED)
    );
    assert!(!flatcraft::ui::materials::test_cut_was_folded(
        &h.ctx,
        "copy-paper"
    ));
    common::select_none(&s);
    // The send played in Jobs: back to Prepare, where the card is.
    assert_eq!(app(&h).ui.workspace, flatcraft::ui::Workspace::Jobs);
    to_cut(&mut h);
    h.get_by_label(TEST_CUT_TITLE);
    assert!(
        h.query_by_label(&flatcraft::ui::materials::test_cut_line("Copy paper"))
            .is_none()
    );
}

/// The Send key sends like the button, only in Cut and only when Send
/// can be pressed; otherwise a notice says why. The button's card names
/// the key.
#[test]
fn the_send_key_sends_like_the_button() {
    use flatcraft::ui::Action;
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = harness(&dir, s.clone(), false);
    let doc = s.lock().unwrap().doc().id();
    let ctx = h.ctx.clone();
    // Not in Cut: a notice, nothing written.
    common::to_layout(&mut h);
    app_mut(&mut h).apply(&ctx, vec![Action::SendKey(doc)]);
    h.run_plan();
    let last = app(&h).ui.toasts.last().unwrap().text.clone();
    assert_eq!(last, flatcraft::ui::cut::SEND_KEY_ONLY_IN_CUT);
    // In Cut with nothing to cut: the button's reason.
    to_cut(&mut h);
    app_mut(&mut h).apply(&ctx, vec![Action::SendKey(doc)]);
    h.run_plan();
    let last = app(&h).ui.toasts.last().unwrap().text.clone();
    assert_eq!(last, flatcraft::ui::cut::NOTHING_TO_SEND);
    assert!(files_in(&dir.path().join("output")).is_empty());
    // Ready: it sends.
    import_square(&s);
    h.run_plan();
    app_mut(&mut h).apply(&ctx, vec![Action::SendKey(doc)]);
    h.run_plan();
    assert!(
        files_in(&dir.path().join("output"))
            .iter()
            .any(|n| n.ends_with(".gpgl"))
    );
    // While a value is still typed, the key waits: the field has not
    // counted it yet, so the job would go with the old value.
    let sent = files_in(&dir.path().join("output")).len();
    h.get_by_label("Force").click();
    h.run_plan();
    h.get_by_label("Force").type_text("12");
    h.run_plan();
    assert!(h.ctx.text_edit_focused());
    app_mut(&mut h).apply(&ctx, vec![Action::SendKey(doc)]);
    h.run_plan();
    let last = app(&h).ui.toasts.last().unwrap().text.clone();
    assert_eq!(last, flatcraft::ui::cut::SEND_KEY_FINISH_TYPING);
    assert_eq!(files_in(&dir.path().join("output")).len(), sent);
    assert!(flatcraft::ui::cut::SEND_KEY_NOTE.contains("Cmd+Enter"));
    assert!(flatcraft::ui::switcher::keys().contains("Cmd+3"));
}

/// A send that fails folds nothing: the test cut card stays whole.
#[test]
fn a_failed_send_keeps_the_test_cut_card() {
    use flatcraft::ui::Action;
    use flatcraft::ui::materials::TEST_CUT_TITLE;
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let mut h = harness(&dir, s.clone(), false);
    to_cut(&mut h);
    h.get_by_label(TEST_CUT_TITLE);
    let doc = s.lock().unwrap().doc().id();
    let ctx = h.ctx.clone();
    // The plotter the button named is no longer the job's: refused.
    app_mut(&mut h).apply(
        &ctx,
        vec![Action::Send {
            doc_id: doc,
            plotter_id: "simulator:silhouette-cameo-2".into(),
        }],
    );
    h.run_plan();
    assert!(files_in(&dir.path().join("output")).is_empty());
    h.get_by_label(TEST_CUT_TITLE);
}

/// A double click on Send sends once: the second click lands while the
/// first send is just done, so it is dropped (with a plotter it would cut
/// twice).
#[test]
fn a_double_click_on_send_sends_once() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let mut h = harness_with(&dir, s.clone(), |a| a);
    to_cut(&mut h);
    h.get_by_role_and_label(Role::Button, "Send to File Output")
        .click();
    h.step();
    h.get_by_role_and_label(Role::Button, "Send to File Output")
        .click();
    h.step();
    h.run_plan();
    assert_eq!(s.lock().unwrap().cut_log().entries.len(), 1);
    let gpgl = files_in(&dir.path().join("output"))
        .into_iter()
        .filter(|n| n.ends_with(".gpgl"))
        .count();
    assert_eq!(gpgl, 1);
}

/// A double click on "Send to Simulator" queues one simulation, not two:
/// one playback, one toast at its end.
#[test]
fn a_double_click_on_send_to_the_simulator_simulates_once() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    run(
        &s,
        "job.set_plotter",
        json!({ "id": "simulator:silhouette-cameo-2" }),
    );
    let mut h = harness_with(&dir, s.clone(), |a| a);
    to_cut(&mut h);
    let label = "Send to Simulator (Silhouette Cameo 2)";
    h.get_by_role_and_label(Role::Button, label).click();
    h.step();
    h.get_by_role_and_label(Role::Button, label).click();
    h.step();
    assert!(app(&h).long.queued() <= 1, "{}", app(&h).long.queued());
    common::wait_for_long(&mut h);
    h.run_plan();
    let simulated = app(&h)
        .ui
        .toasts
        .iter()
        .filter(|t| t.text == flatcraft::ui::SIMULATED)
        .count();
    assert_eq!(simulated, 1);
}

/// Send sends the job the Plan panel planned and shows: it does not plan
/// it again under the session lock (that froze the window on a big job).
#[test]
fn send_sends_the_job_the_panel_shows() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let mut h = harness_with(&dir, s.clone(), |a| a);
    // The panel's plans carry a mark no engine build makes.
    app_mut(&mut h).ui.cut.set_builder(|input| {
        let mut job = flatcraft_engine::job::build_classified(input)?;
        job.warnings.push("planned by the panel".into());
        Ok(job)
    });
    to_cut(&mut h);
    h.get_by_role_and_label(Role::Button, "Send to File Output")
        .click();
    h.run_plan();
    let g = s.lock().unwrap();
    let sent = g.doc().last_sent().expect("sent");
    assert!(
        sent.warnings.iter().any(|w| w == "planned by the panel"),
        "{:?}",
        sent.warnings
    );
}

/// When the document changed after the frame the person clicked in (an
/// agent moved an object), Send queues the job as Preparing and plans it
/// again on the runner, and sends the job of the document as it is now,
/// never the older one.
#[test]
fn send_plans_again_off_the_lock_when_the_job_changed() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let id = import_square(&s);
    let mut h = harness_with(&dir, s.clone(), |a| a);
    to_cut(&mut h);
    let shown = app(&h).ui.cut.job().unwrap();
    let doc_id = s.lock().unwrap().doc().id();
    run(
        &s,
        "object.move",
        json!({ "ids": [id], "dx_mm": 10.0, "dy_mm": 0.0 }),
    );
    let ctx = h.ctx.clone();
    app_mut(&mut h).apply(
        &ctx,
        vec![flatcraft::ui::Action::Send {
            doc_id,
            plotter_id: "file-output-gpgl-cameo2".into(),
        }],
    );
    common::wait_until(&mut h, |a| a.sends.busy());
    h.run_plan();
    let g = s.lock().unwrap();
    let sent = g.doc().last_sent().expect("sent");
    assert_ne!(sent.job.bytes, shown.job.bytes);
    assert_eq!(
        sent.job.bytes,
        flatcraft_engine::job::build(&g).unwrap().job.bytes
    );
    assert_eq!(g.cut_log().entries.len(), 1);
}

/// The gate checks that the plan it allows is the plan of the snapshot's
/// own job, never one of an older document state.
#[test]
fn the_send_gate_needs_the_plan_of_the_job_as_it_is() {
    use flatcraft::ui::cut::{PLANNING_SEND, send_gate};
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let id = import_square(&s);
    let mut h = harness_with(&dir, s.clone(), |a| a);
    to_cut(&mut h);
    let ctx = h.ctx.clone();
    let snap = flatcraft::ui::prepare::snapshot_with(app_mut(&mut h), &ctx, true);
    assert_eq!(send_gate(&app(&h).ui.cut, &snap), Ok(()));
    // The document changes; the panel has not planned it yet.
    run(
        &s,
        "object.move",
        json!({ "ids": [id], "dx_mm": 10.0, "dy_mm": 0.0 }),
    );
    let snap = flatcraft::ui::prepare::snapshot_with(app_mut(&mut h), &ctx, true);
    assert_eq!(send_gate(&app(&h).ui.cut, &snap), Err(PLANNING_SEND));
    // Without the job in the snapshot, the gate cannot tell: it waits.
    let snap = flatcraft::ui::prepare::snapshot(app_mut(&mut h), &ctx);
    assert_eq!(send_gate(&app(&h).ui.cut, &snap), Err(PLANNING_SEND));
}

/// A plan build that panics ends in an error card, once: Send says to fix
/// the problem, and the window does not plan the same input again on
/// every frame.
#[test]
fn a_crashed_plan_shows_an_error_and_is_not_retried() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let mut h = harness_with(&dir, s.clone(), |a| a);
    let tries = Arc::new(AtomicUsize::new(0));
    let t = tries.clone();
    app_mut(&mut h).ui.cut.set_builder(move |_| {
        t.fetch_add(1, Ordering::SeqCst);
        panic!("test: the plan build panics")
    });
    to_cut(&mut h);
    for _ in 0..5 {
        h.run_plan();
    }
    assert!(!app(&h).ui.cut.planning());
    assert!(matches!(
        &app(&h).ui.cut.plan,
        Some(Err(e)) if e.to_string().contains(flatcraft::ui::cut::PLAN_CRASHED)
    ));
    assert_eq!(tries.load(Ordering::SeqCst), 1);
    let ctx = h.ctx.clone();
    let snap = flatcraft::ui::prepare::snapshot_with(app_mut(&mut h), &ctx, true);
    assert_eq!(
        flatcraft::ui::cut::send_gate(&app(&h).ui.cut, &snap),
        Err(flatcraft::ui::cut::FIX_FIRST)
    );
}

/// A long plotter name does not grow the Send button past its panel: the
/// shown text ends in "...", the button keeps its full name for screen
/// readers and in its card.
#[test]
fn a_long_plotter_name_is_shortened_on_the_send_button() {
    let dir = tempfile::tempdir().unwrap();
    let plotters = dir.path().join("profiles").join("plotters");
    std::fs::create_dir_all(&plotters).unwrap();
    let long = "My very own Cameo in the workshop next to the laser and the 3D printer";
    std::fs::write(
        plotters.join("long.toml"),
        format!("id = \"long\"\nname = \"{long}\"\ninherits = \"silhouette-cameo-2\"\n"),
    )
    .unwrap();
    let s = session(&dir);
    import_square(&s);
    run(&s, "job.set_plotter", json!({ "id": "simulator:long" }));
    let mut h = harness_with(&dir, s.clone(), |a| a);
    to_cut(&mut h);
    let label = format!("Send to Simulator ({long})");
    let button = h.get_by_role_and_label(Role::Button, &label).rect();
    assert!(
        button.width() <= flatcraft::ui::metrics::RIGHT_PANEL_W,
        "{button:?}"
    );
    assert!(
        painted_texts(&h)
            .iter()
            .any(|t| t.starts_with("Send to Simulator") && t.ends_with("...")),
        "{:?}",
        painted_texts(&h)
    );
}

// ---------------------------------------------------------------- machines

use flatcraft_device::PresetInfo;
use flatcraft_engine::machines::{MachineId, Machines};

/// Adds a machine of the preset `profile` called `name`, saving into
/// `folder` (none: it asks), to the session and `machines.toml`.
fn add_machine(
    s: &SharedSession,
    profile: &str,
    name: &str,
    folder: Option<&std::path::Path>,
) -> MachineId {
    let mut g = s.lock().unwrap();
    let info = PresetInfo {
        id: profile.into(),
        name: name.into(),
        system: true,
        inherits: None,
        simulator: false,
        developer: false,
        import_hint: None,
    };
    let dir = g.config_dir.clone();
    let mut id = None;
    let (fresh, written) = Machines::update(&dir, &g.machines, |m| {
        let new = m.add(&info, info.id != "test-machine");
        if let Some(f) = folder
            && let Some(m) = m.list.iter_mut().find(|m| m.id == new)
        {
            m.save_to = Some(flatcraft_engine::machines::SaveTo::Remember(Some(
                f.to_path_buf(),
            )));
        }
        id = Some(new);
    });
    written.unwrap();
    g.machines = fresh;
    id.unwrap()
}

/// The line under the Send button.
fn line_shows(h: &AppHarness, text: &str) -> bool {
    h.query_by_label(text).is_some()
}

#[test]
fn send_reads_send_to_the_machine_name() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let other = dir.path().join("other");
    std::fs::create_dir_all(&other).unwrap();
    add_machine(&s, "file-output-gpgl-cameo2", "Kitchen table", Some(&other));
    let mut h = harness(&dir, s.clone(), false);
    to_cut(&mut h);
    // The document's machine: the first one of its plotter preset.
    assert!(
        h.query_by_role_and_label(Role::Button, "Send to File Output")
            .is_some()
    );
    // Pick the other machine of the same preset: Send names it and
    // writes into its folder.
    h.get_by_label("Machine").click();
    h.run_plan();
    h.get_by_label("Kitchen table").click();
    h.run_plan();
    h.get_by_role_and_label(Role::Button, "Send to Kitchen table")
        .click();
    h.run_plan();
    common::wait_until(&mut h, |a| a.long.busy());
    assert!(
        files_in(&other).iter().any(|n| n.ends_with(".gpgl")),
        "{:?}",
        files_in(&other)
    );
    assert!(files_in(&dir.path().join("output")).is_empty());
    // After a file job, the line under Send says where it went.
    let written = format!("Written to {}.", other.display());
    let start = std::time::Instant::now();
    while !line_shows(&h, &written) {
        assert!(start.elapsed() < Duration::from_secs(10), "{written}");
        h.step();
    }
    // A machine without a folder yet asks where to save.
    add_machine(&s, "file-output-gpgl-cameo2", "Spare", None);
    h.get_by_label("Machine").click();
    h.run_plan();
    h.get_by_label("Spare").click();
    h.run_plan();
    assert!(
        h.query_by_role_and_label(Role::Button, "Send to Spare")
            .is_some()
    );
    assert!(line_shows(&h, flatcraft::ui::cut::ASKS_WHERE));
}

#[test]
fn a_second_send_says_queued_behind() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    s.lock().unwrap().prefs.developer = true;
    add_machine(&s, "test-machine", "Workbench test", None);
    run(&s, "job.set_plotter", json!({ "id": "test-machine" }));
    let now = Arc::new(std::sync::Mutex::new(std::time::Instant::now()));
    let clock = now.clone();
    let mut h = harness_with(&dir, s.clone(), move |a| {
        a.with_clock(move || *clock.lock().unwrap())
    });
    to_cut(&mut h);
    let send = "Send to Workbench test";
    let wait_for = |h: &mut AppHarness, text: &str| {
        let start = std::time::Instant::now();
        while !line_shows(h, text) {
            assert!(start.elapsed() < Duration::from_secs(10), "{text}");
            h.step();
        }
    };
    // The test machine waits at its start check: a second send queues.
    h.get_by_role_and_label(Role::Button, send).click();
    h.run_plan();
    // Its check is a card in Jobs: nothing here waits for it.
    let start = std::time::Instant::now();
    while app(&h).ui.start_check.cards.is_empty() {
        assert!(start.elapsed() < Duration::from_secs(10), "the start check");
        h.step();
    }
    *now.lock().unwrap() += Duration::from_secs(2);
    h.run_plan();
    wait_for(&mut h, "A new send waits behind 1 job.");
    h.get_by_role_and_label(Role::Button, send).click();
    h.run_plan();
    *now.lock().unwrap() += Duration::from_secs(2);
    h.run_plan();
    wait_for(&mut h, "A new send waits behind 2 jobs.");
    let g = s.lock().unwrap();
    let jobs = g.jobs.jobs();
    assert_eq!(jobs.len(), 2);
    assert!(jobs.iter().all(|j| j.machine_name == "Workbench test"));
}

/// A Cricut export machine saving into `folder`, picked for the document.
fn export_machine(s: &SharedSession, folder: &std::path::Path) {
    add_machine(s, "cricut-design-space-svg", "Cricut", Some(folder));
    run(
        s,
        "job.set_plotter",
        json!({ "id": "cricut-design-space-svg" }),
    );
}

#[test]
fn an_export_machine_send_is_not_dimmed() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let out = dir.path().join("cricut");
    std::fs::create_dir_all(&out).unwrap();
    export_machine(&s, &out);
    let mut h = harness(&dir, s.clone(), false);
    to_cut(&mut h);
    let b = h.get_by_role_and_label(Role::Button, "Send to Cricut");
    assert!(!b.accesskit_node().is_disabled());
    assert_eq!(send_line(&mut h), flatcraft::ui::cut::READY_FILE);
    // What applies shows instead of the plan's error; the plotter-only
    // parts stay dimmed with why.
    let texts = painted_texts(&h);
    assert!(
        texts.iter().any(|t| t == flatcraft::ui::cut::EXPORT_TITLE),
        "{texts:?}"
    );
    assert!(
        !texts.iter().any(|t| t.contains("no plotter commands")),
        "{texts:?}"
    );
    assert!(
        flatcraft::ui::cut::export_text(&{
            let ctx = h.ctx.clone();
            flatcraft::ui::prepare::snapshot(app_mut(&mut h), &ctx)
        })
        .contains("Cricut Design Space")
    );
    assert!(
        h.get_by_label("Order numbers")
            .accesskit_node()
            .is_disabled()
    );
}

#[test]
fn an_export_machine_send_writes_the_file() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let out = dir.path().join("cricut");
    std::fs::create_dir_all(&out).unwrap();
    export_machine(&s, &out);
    let mut h = harness(&dir, s.clone(), false);
    to_cut(&mut h);
    h.get_by_role_and_label(Role::Button, "Send to Cricut")
        .click();
    h.run_plan();
    common::wait_until(&mut h, |a| a.sends.busy());
    let names = files_in(&out);
    assert!(names.iter().any(|n| n.ends_with(".svg")), "{names:?}");
    assert!(files_in(&dir.path().join("output")).is_empty());
    let texts: Vec<String> = app(&h).ui.toasts.iter().map(|t| t.text.clone()).collect();
    assert!(texts.iter().any(|t| t.starts_with("Sent")), "{texts:?}");
}

/// A machine without a folder holds its queue until the person picks
/// one. An agent's job waits there without a dialog; the person's Sends
/// behind it return at once: the window never waits on the runner.
#[test]
fn a_send_behind_a_folder_wait_does_not_block() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let id = add_machine(&s, "file-output-gpgl-cameo2", "Spare", None);
    let now = Arc::new(std::sync::Mutex::new(std::time::Instant::now()));
    let clock = now.clone();
    let mut h = harness_with(&dir, s.clone(), move |a| {
        a.with_clock(move || *clock.lock().unwrap())
    });
    to_cut(&mut h);
    h.get_by_label("Machine").click();
    h.run_plan();
    h.get_by_label("Spare").click();
    h.run_plan();
    let r = agent_send(&s, &id);
    assert_eq!(r["state"], json!("waiting"), "{r}");
    h.run_plan();
    assert!(line_shows(&h, "A new send waits behind 1 job."));
    let send = "Send to Spare";
    for n in [2, 3] {
        let started = std::time::Instant::now();
        h.get_by_role_and_label(Role::Button, send).click();
        h.run_plan();
        assert!(
            started.elapsed() < Duration::from_secs(60),
            "the window waited on the runner"
        );
        assert!(!app(&h).sends.busy());
        *now.lock().unwrap() += Duration::from_secs(2);
        h.run_plan();
        assert!(line_shows(
            &h,
            &format!("A new send waits behind {n} jobs.")
        ));
    }
    let texts: Vec<String> = app(&h).ui.toasts.iter().map(|t| t.text.clone()).collect();
    assert!(
        texts.iter().any(|t| t == flatcraft::ui::QUEUED),
        "{texts:?}"
    );
}

/// An agent's job.send to a file machine whose queue waits for the
/// person answers at once with the queued job, never waits for it.
#[test]
fn a_send_to_a_queued_file_machine_returns_at_once() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let id = add_machine(&s, "file-output-gpgl-cameo2", "Spare", None);
    let send = |s: &SharedSession| {
        let (tx, rx) = std::sync::mpsc::channel();
        let s = s.clone();
        let id = id.0.clone();
        std::thread::spawn(move || {
            let r = flatcraft_engine::unlocked::execute(
                &s,
                "job.send",
                json!({ "machine_id": id }),
                Origin::Agent,
            );
            let _ = tx.send(r);
        });
        rx.recv_timeout(Duration::from_secs(10))
            .expect("job.send returned")
            .unwrap()
    };
    let first = send(&s);
    assert_eq!(first["state"], json!("waiting"), "{first}");
    let second = send(&s);
    assert_eq!(second["state"], json!("queued"), "{second}");
    assert!(second["job_id"].as_u64().is_some());
}

/// Only an export machine lets a plan error through: a knife machine
/// with a real problem in its plan still asks for the fix.
#[test]
fn a_knife_machine_with_a_plan_error_still_says_fix_first() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let id = import_square(&s);
    s.lock().unwrap().prefs.developer = true;
    add_machine(&s, "test-machine", "Workbench test", None);
    run(&s, "job.set_plotter", json!({ "id": "test-machine" }));
    // Off the mat: the plan stops with a problem.
    run(
        &s,
        "object.move",
        json!({ "ids": [id], "dx_mm": 2000.0, "dy_mm": 0.0 }),
    );
    let mut h = harness(&dir, s.clone(), false);
    to_cut(&mut h);
    assert_eq!(send_line(&mut h), flatcraft::ui::cut::FIX_FIRST);
    let b = h.get_by_role_and_label(Role::Button, "Send to Workbench test");
    assert!(b.accesskit_node().is_disabled());
}

// ---------------------------------------------------------- folder waits

use flatcraft_engine::jobs::state::JobState;
use flatcraft_engine::machines::SaveTo;

/// Sets how the machine `id` saves, in the session and `machines.toml`.
fn set_save_to(s: &SharedSession, id: &MachineId, save_to: SaveTo) {
    let mut g = s.lock().unwrap();
    let dir = g.config_dir.clone();
    let (fresh, written) = Machines::update(&dir, &g.machines, |m| {
        if let Some(m) = m.list.iter_mut().find(|m| &m.id == id) {
            m.save_to = Some(save_to.clone());
        }
    });
    written.unwrap();
    g.machines = fresh;
}

/// Picks the machine `name` in the Cut bar and clicks its Send.
fn send_to(h: &mut AppHarness, name: &str) {
    if h.query_by_role_and_label(Role::Button, &format!("Send to {name}"))
        .is_none()
    {
        h.get_by_label("Machine").click();
        h.run_plan();
        h.get_by_label(name).click();
        h.run_plan();
    }
    h.get_by_role_and_label(Role::Button, &format!("Send to {name}"))
        .click();
    h.run_plan();
}

/// Steps frames until `done` holds; fails after 10 s.
fn step_until(h: &mut AppHarness, what: &str, done: impl Fn(&AppHarness) -> bool) {
    let start = std::time::Instant::now();
    while !done(h) {
        assert!(start.elapsed() < Duration::from_secs(10), "{what}");
        h.step();
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn jobs(s: &SharedSession) -> Vec<flatcraft_engine::jobs::state::JobView> {
    let runner = s.lock().unwrap().jobs.clone();
    runner.jobs()
}

fn toast_texts(h: &AppHarness) -> Vec<String> {
    app(h).ui.toasts.iter().map(|t| t.text.clone()).collect()
}

fn gpgl_count(dir: &std::path::Path) -> usize {
    files_in(dir)
        .iter()
        .filter(|n| n.ends_with(".gpgl"))
        .count()
}

fn gpgl_in(dir: &std::path::Path) -> bool {
    gpgl_count(dir) > 0
}

#[test]
fn an_ask_machine_send_opens_the_folder_picker() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let id = add_machine(&s, "file-output-gpgl-cameo2", "Spare", None);
    set_save_to(&s, &id, SaveTo::Ask);
    let picked = dir.path().join("picked");
    std::fs::create_dir_all(&picked).unwrap();
    let picker = FakePicker::answering([picked.clone()]);
    let kinds = picker.kinds.clone();
    let requests = picker.requests.clone();
    let mut h = harness_with(&dir, s.clone(), move |a| a.with_file_picker(picker));
    to_cut(&mut h);
    send_to(&mut h, "Spare");
    common::wait_until(&mut h, |a| a.sends.busy());
    // A folder picker, never a save dialog: the file keeps the job's name.
    assert_eq!(*kinds.lock().unwrap(), vec!["pick_folder"]);
    let req = requests.lock().unwrap()[0].clone();
    assert!(req.file_name.is_none() && req.filters.is_empty(), "{req:?}");
    assert!(!req.title.contains('\u{2014}'), "{}", req.title);
    assert!(gpgl_in(&picked), "{:?}", files_in(&picked));
    assert!(files_in(&dir.path().join("output")).is_empty());
    // The normal toast of a written file.
    let texts = toast_texts(&h);
    assert!(texts.iter().any(|t| t.starts_with("Sent")), "{texts:?}");
    assert!(jobs(&s).iter().all(|j| j.state == JobState::Done));
}

#[test]
fn a_picked_folder_writes_the_file_and_is_remembered() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let id = add_machine(&s, "file-output-gpgl-cameo2", "Spare", None);
    let picked = dir.path().join("picked");
    std::fs::create_dir_all(&picked).unwrap();
    let picker = FakePicker::answering([picked.clone()]);
    let requests = picker.requests.clone();
    let mut h = harness_with(&dir, s.clone(), move |a| a.with_file_picker(picker));
    to_cut(&mut h);
    send_to(&mut h, "Spare");
    common::wait_until(&mut h, |a| a.sends.busy());
    assert_eq!(requests.lock().unwrap().len(), 1);
    assert_eq!(gpgl_count(&picked), 1, "{:?}", files_in(&picked));
    // Remembered in machines.toml and in the session, so the Cut bar and
    // the next send see it.
    let want = SaveTo::Remember(Some(picked.clone()));
    assert_eq!(
        Machines::read(dir.path())
            .unwrap()
            .get(&id)
            .unwrap()
            .saving(),
        want
    );
    assert_eq!(s.lock().unwrap().machines.get(&id).unwrap().saving(), want);
    // The next send does not ask.
    step_until(&mut h, "Send rests", |h| {
        h.query_by_role_and_label(Role::Button, "Send to Spare")
            .is_some_and(|b| !b.accesskit_node().is_disabled())
    });
    send_to(&mut h, "Spare");
    common::wait_until(&mut h, |a| a.sends.busy());
    assert_eq!(requests.lock().unwrap().len(), 1);
    assert_eq!(gpgl_count(&picked), 2, "{:?}", files_in(&picked));
}

#[test]
fn an_ask_machine_asks_again_next_time() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let id = add_machine(&s, "file-output-gpgl-cameo2", "Spare", None);
    set_save_to(&s, &id, SaveTo::Ask);
    let (a, b) = (dir.path().join("a"), dir.path().join("b"));
    std::fs::create_dir_all(&a).unwrap();
    std::fs::create_dir_all(&b).unwrap();
    let picker = FakePicker::answering([a.clone(), b.clone()]);
    let requests = picker.requests.clone();
    let mut h = harness_with(&dir, s.clone(), move |app| app.with_file_picker(picker));
    to_cut(&mut h);
    send_to(&mut h, "Spare");
    common::wait_until(&mut h, |a| a.sends.busy());
    step_until(&mut h, "Send rests", |h| {
        h.query_by_role_and_label(Role::Button, "Send to Spare")
            .is_some_and(|b| !b.accesskit_node().is_disabled())
    });
    send_to(&mut h, "Spare");
    common::wait_until(&mut h, |a| a.sends.busy());
    assert_eq!(requests.lock().unwrap().len(), 2);
    assert!(gpgl_in(&a), "{:?}", files_in(&a));
    assert!(gpgl_in(&b), "{:?}", files_in(&b));
    // Still asks: nothing was remembered.
    assert_eq!(
        Machines::read(dir.path())
            .unwrap()
            .get(&id)
            .unwrap()
            .saving(),
        SaveTo::Ask
    );
    assert_eq!(
        s.lock().unwrap().machines.get(&id).unwrap().saving(),
        SaveTo::Ask
    );
}

#[test]
fn cancelling_the_picker_cancels_the_job() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let id = add_machine(&s, "file-output-gpgl-cameo2", "Spare", None);
    let before = std::fs::read_to_string(dir.path().join("machines.toml")).unwrap();
    // No answer: the person cancels the picker.
    let picker = FakePicker::default();
    let requests = picker.requests.clone();
    let mut h = harness_with(&dir, s.clone(), move |a| a.with_file_picker(picker));
    to_cut(&mut h);
    send_to(&mut h, "Spare");
    common::wait_until(&mut h, |a| a.sends.busy());
    assert_eq!(requests.lock().unwrap().len(), 1);
    step_until(&mut h, "the job is cancelled", |_| {
        jobs(&s).iter().all(|j| j.state == JobState::Cancelled)
    });
    assert_eq!(jobs(&s).len(), 1);
    // Nothing written, nothing remembered.
    assert!(files_in(&dir.path().join("output")).is_empty());
    assert_eq!(
        std::fs::read_to_string(dir.path().join("machines.toml")).unwrap(),
        before
    );
    assert_eq!(
        s.lock().unwrap().machines.get(&id).unwrap().saving(),
        SaveTo::Remember(None)
    );
    let texts = toast_texts(&h);
    assert!(
        !texts
            .iter()
            .any(|t| t.starts_with("Sent") || t.contains("not finished")),
        "{texts:?}"
    );
}

#[test]
fn a_missing_folder_asks_and_says_why() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let gone = dir.path().join("unplugged");
    add_machine(&s, "file-output-gpgl-cameo2", "Spare", Some(&gone));
    let picked = dir.path().join("picked");
    std::fs::create_dir_all(&picked).unwrap();
    let picker = FakePicker::answering([picked.clone()]);
    let requests = picker.requests.clone();
    let mut h = harness_with(&dir, s.clone(), move |a| a.with_file_picker(picker));
    to_cut(&mut h);
    send_to(&mut h, "Spare");
    common::wait_until(&mut h, |a| a.sends.busy());
    // It starts where the folder was: its parent is still there.
    let req = requests.lock().unwrap()[0].clone();
    assert_eq!(req.directory.as_deref(), Some(dir.path()));
    assert!(gpgl_in(&picked), "{:?}", files_in(&picked));
    // FlatCraft made no folder.
    assert!(!gone.exists());
    let why = format!(
        "The folder {} is gone, so FlatCraft asked where to save.",
        gone.display()
    );
    let texts = toast_texts(&h);
    assert!(texts.contains(&why), "{texts:?}");
    assert!(!why.contains('\u{2014}'));
}

#[test]
fn the_picker_starts_in_documents_for_a_machine_without_a_folder() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    add_machine(&s, "file-output-gpgl-cameo2", "Spare", None);
    // A folder whose parent is gone as well also starts in Documents.
    let deep = dir.path().join("gone").join("deeper");
    add_machine(&s, "file-output-gpgl-cameo2", "Lost", Some(&deep));
    let documents = dir.path().join("Documents");
    std::fs::create_dir_all(&documents).unwrap();
    let picker = FakePicker::default();
    let requests = picker.requests.clone();
    let docs = documents.clone();
    let mut h = harness_with(&dir, s.clone(), move |a| {
        a.with_file_picker(picker).with_documents_dir(docs)
    });
    to_cut(&mut h);
    send_to(&mut h, "Spare");
    common::wait_until(&mut h, |a| a.sends.busy());
    step_until(&mut h, "Send rests", |h| {
        h.query_by_role_and_label(Role::Button, "Send to Spare")
            .is_some_and(|b| !b.accesskit_node().is_disabled())
    });
    send_to(&mut h, "Lost");
    common::wait_until(&mut h, |a| a.sends.busy());
    let dirs: Vec<_> = requests
        .lock()
        .unwrap()
        .iter()
        .map(|r| r.directory.clone())
        .collect();
    assert_eq!(dirs, vec![Some(documents.clone()), Some(documents)]);
    // No folder was made.
    assert!(!deep.exists());
}

#[test]
fn an_agent_job_waiting_for_a_folder_offers_a_pick_but_no_dialog() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let id = add_machine(&s, "file-output-gpgl-cameo2", "Spare", None);
    let picked = dir.path().join("picked");
    std::fs::create_dir_all(&picked).unwrap();
    let picker = FakePicker::answering([picked.clone()]);
    let requests = picker.requests.clone();
    let mut h = harness_with(&dir, s.clone(), move |a| a.with_file_picker(picker));
    to_cut(&mut h);
    let r = agent_send(&s, &id);
    assert_eq!(r["state"], json!("waiting"), "{r}");
    let offer = "An agent's job for Spare waits for a folder.";
    step_until(&mut h, "the agent's toast", |h| {
        toast_texts(h).iter().any(|t| t == offer)
    });
    h.run_plan();
    // No dialog popped on its own.
    assert!(requests.lock().unwrap().is_empty());
    assert!(!offer.contains('\u{2014}'));
    h.get_by_role_and_label(Role::Button, flatcraft::ui::toasts::PICK_FOLDER)
        .click();
    h.run_plan();
    step_until(&mut h, "the agent's file", |_| gpgl_in(&picked));
    assert_eq!(requests.lock().unwrap().len(), 1);
    assert!(!toast_texts(&h).iter().any(|t| t == offer));
    step_until(&mut h, "the agent's job is done", |_| {
        jobs(&s).iter().all(|j| j.state == JobState::Done)
    });
}

/// An agent's `job.send` to the machine `id`, off the window's thread.
fn agent_send(s: &SharedSession, id: &MachineId) -> Value {
    let (tx, rx) = std::sync::mpsc::channel();
    let s = s.clone();
    let id = id.0.clone();
    std::thread::spawn(move || {
        let r = flatcraft_engine::unlocked::execute(
            &s,
            "job.send",
            json!({ "machine_id": id }),
            Origin::Agent,
        );
        let _ = tx.send(r);
    });
    rx.recv_timeout(Duration::from_secs(10))
        .expect("job.send returned")
        .unwrap()
}

/// On a machine that remembers its folder, the folder is read when a job
/// writes: jobs queued behind the first pick use it and never ask.
#[test]
fn jobs_queued_behind_a_first_pick_use_the_remembered_folder() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let id = add_machine(&s, "file-output-gpgl-cameo2", "Spare", None);
    // Outside the config dir: agents' jobs may not write there.
    let out = tempfile::tempdir().unwrap();
    let picked = out.path().join("picked");
    std::fs::create_dir_all(&picked).unwrap();
    let picker = FakePicker::answering([picked.clone()]);
    let requests = picker.requests.clone();
    let mut h = harness_with(&dir, s.clone(), move |a| a.with_file_picker(picker));
    to_cut(&mut h);
    // What machines.toml holds when the worker takes each job: the pick
    // is written before the first job goes on, so every job behind it
    // reads it, however the threads run.
    let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
    let record = seen.clone();
    let config = dir.path().to_path_buf();
    let machine = id.clone();
    s.lock().unwrap().jobs.set_pick_hook(move |_, job| {
        let save_to = Machines::read(&config)
            .ok()
            .and_then(|m| m.get(&machine).map(|m| m.saving()));
        record.lock().unwrap().push((job, save_to));
    });
    // An agent's job waits for a folder; a second agent job and the
    // person's own send queue behind it.
    let r = agent_send(&s, &id);
    assert_eq!(r["state"], json!("waiting"), "{r}");
    let r = agent_send(&s, &id);
    assert_eq!(r["state"], json!("queued"), "{r}");
    send_to(&mut h, "Spare");
    common::wait_until(&mut h, |a| a.sends.busy());
    assert_eq!(jobs(&s).len(), 3);
    step_until(&mut h, "the agent's toast", |h| {
        h.query_by_role_and_label(Role::Button, flatcraft::ui::toasts::PICK_FOLDER)
            .is_some()
    });
    h.run_plan();
    h.get_by_role_and_label(Role::Button, flatcraft::ui::toasts::PICK_FOLDER)
        .click();
    h.run_plan();
    step_until(&mut h, "all three jobs are done", |_| {
        jobs(&s).iter().all(|j| j.state == JobState::Done)
    });
    h.run_plan();
    // One pick, three files, no second wait.
    assert_eq!(requests.lock().unwrap().len(), 1);
    let seen = seen.lock().unwrap().clone();
    assert_eq!(seen.len(), 3, "{seen:?}");
    for (_, save_to) in &seen[1..] {
        assert_eq!(save_to, &Some(SaveTo::Remember(Some(picked.clone()))));
    }
    assert_eq!(gpgl_count(&picked), 3, "{:?}", files_in(&picked));
    assert!(
        !toast_texts(&h)
            .iter()
            .any(|t| t.starts_with("An agent's job")),
        "{:?}",
        toast_texts(&h)
    );
}

/// The folder a remember machine holds can change after the click (an
/// agent sets it, then it goes away): the picker names and starts from
/// the folder the runner found gone, not the one of the click.
#[test]
fn a_remembered_folder_gone_after_the_click_says_why_and_starts_in_its_parent() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let id = add_machine(&s, "file-output-gpgl-cameo2", "Spare", None);
    let picked = dir.path().join("picked");
    std::fs::create_dir_all(&picked).unwrap();
    let picker = FakePicker::answering([picked.clone()]);
    let requests = picker.requests.clone();
    let mut h = harness_with(&dir, s.clone(), move |a| a.with_file_picker(picker));
    to_cut(&mut h);
    // An agent's job holds the queue; the person's send is frozen behind
    // it with no folder.
    let agent = agent_send(&s, &id);
    assert_eq!(agent["state"], json!("waiting"), "{agent}");
    send_to(&mut h, "Spare");
    common::wait_until(&mut h, |a| a.sends.busy());
    // Meanwhile the machine gets a folder that is gone by the time the
    // person's job starts.
    let old = dir.path().join("old");
    std::fs::create_dir_all(&old).unwrap();
    let gone = old.join("unplugged");
    set_save_to(&s, &id, SaveTo::Remember(Some(gone.clone())));
    let runner = s.lock().unwrap().jobs.clone();
    runner.cancel(flatcraft_engine::jobs::JobId(
        agent["job_id"].as_u64().unwrap(),
    ));
    step_until(&mut h, "the person's file", |_| gpgl_in(&picked));
    common::wait_until(&mut h, |a| a.sends.busy());
    let req = requests.lock().unwrap()[0].clone();
    assert_eq!(req.directory.as_deref(), Some(old.as_path()));
    let texts = toast_texts(&h);
    assert!(
        texts.contains(&flatcraft::ui::sends::folder_gone(&gone)),
        "{texts:?}"
    );
    assert!(!gone.exists());
}

/// The "Pick a folder" button of an agent's job stays in view and works
/// with newer toasts in the stack.
#[test]
fn the_pick_a_folder_button_stays_reachable_under_other_toasts() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let id = add_machine(&s, "file-output-gpgl-cameo2", "Spare", None);
    let picked = dir.path().join("picked");
    std::fs::create_dir_all(&picked).unwrap();
    let picker = FakePicker::answering([picked.clone()]);
    let requests = picker.requests.clone();
    let mut h = harness_with(&dir, s.clone(), move |a| a.with_file_picker(picker));
    to_cut(&mut h);
    let r = agent_send(&s, &id);
    assert_eq!(r["state"], json!("waiting"), "{r}");
    step_until(&mut h, "the agent's toast", |h| {
        h.query_by_role_and_label(Role::Button, flatcraft::ui::toasts::PICK_FOLDER)
            .is_some()
    });
    for text in [
        "Saved.",
        "Copied.",
        "Queued. The job waits its turn on its machine.",
    ] {
        app_mut(&mut h).toast(flatcraft::ui::toasts::Toast::info(text));
    }
    h.run_plan();
    // All four fit: there is room over the canvas.
    let stack = flatcraft::ui::toasts::stack_rect(&h.ctx).unwrap();
    let button = h
        .get_by_role_and_label(Role::Button, flatcraft::ui::toasts::PICK_FOLDER)
        .rect();
    assert!(stack.contains_rect(button), "{button:?} outside {stack:?}");
    assert_eq!(app(&h).ui.toasts.len(), 4);
    for text in toast_texts(&h) {
        let at = h.get_by_label(&text).rect();
        assert!(stack.contains_rect(at), "{text}: {at:?} outside {stack:?}");
    }
    h.get_by_role_and_label(Role::Button, flatcraft::ui::toasts::PICK_FOLDER)
        .click();
    h.run_plan();
    step_until(&mut h, "the agent's file", |_| gpgl_in(&picked));
    assert_eq!(requests.lock().unwrap().len(), 1);
}

/// A pick the runner refuses (the folder went away in between) does not
/// open the picker again on its own: the error toast's button does.
#[test]
fn a_failed_pick_does_not_reopen_the_picker_in_a_loop() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    add_machine(&s, "file-output-gpgl-cameo2", "Spare", None);
    let vanished = dir.path().join("vanished");
    let picked = dir.path().join("picked");
    std::fs::create_dir_all(&picked).unwrap();
    let picker = FakePicker::answering([vanished, picked.clone()]);
    let requests = picker.requests.clone();
    let mut h = harness_with(&dir, s.clone(), move |a| a.with_file_picker(picker));
    to_cut(&mut h);
    send_to(&mut h, "Spare");
    for _ in 0..30 {
        h.step();
    }
    h.run_plan();
    assert_eq!(requests.lock().unwrap().len(), 1);
    assert!(
        jobs(&s).iter().all(|j| matches!(
            &j.state,
            JobState::Waiting(c) if c.reason == flatcraft_engine::jobs::state::CheckReason::Folder
        )),
        "{:?}",
        jobs(&s)
    );
    let error = app(&h)
        .ui
        .toasts
        .iter()
        .find(|t| t.action.is_some())
        .cloned()
        .expect("an error toast with a button");
    assert_eq!(error.kind, flatcraft::ui::toasts::ToastKind::Error);
    assert!(error.text.contains("is not a folder"), "{}", error.text);
    h.get_by_role_and_label(Role::Button, flatcraft::ui::toasts::PICK_FOLDER)
        .click();
    h.run_plan();
    common::wait_until(&mut h, |a| a.sends.busy());
    assert_eq!(requests.lock().unwrap().len(), 2);
    assert!(gpgl_in(&picked), "{:?}", files_in(&picked));
}

/// The folder picker is a dialog too: a job that comes to its folder
/// wait while another dialog is open waits until that one closes.
#[test]
fn the_folder_picker_waits_for_an_open_dialog() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let spare = add_machine(&s, "file-output-gpgl-cameo2", "Spare", None);
    let picked = dir.path().join("picked");
    std::fs::create_dir_all(&picked).unwrap();
    let picker = FakePicker::answering([picked.clone()]);
    let requests = picker.requests.clone();
    let mut h = harness_with(&dir, s.clone(), move |a| a.with_file_picker(picker));
    app_mut(&mut h).ui.about.open = true;
    h.run_plan();
    let s2 = s.clone();
    std::thread::spawn(move || {
        flatcraft_engine::unlocked::execute(
            &s2,
            "job.send",
            json!({ "machine_id": spare.0 }),
            Origin::User,
        )
    })
    .join()
    .unwrap()
    .unwrap();
    step_until(&mut h, "the job waits for a folder", |_| {
        jobs(&s).iter().any(|j| {
            matches!(
                &j.state,
                flatcraft_engine::jobs::JobState::Waiting(c)
                    if c.reason == flatcraft_engine::jobs::state::CheckReason::Folder
            )
        })
    });
    for _ in 0..10 {
        h.step();
    }
    assert_eq!(requests.lock().unwrap().len(), 0, "not over About");
    app_mut(&mut h).ui.about.open = false;
    step_until(&mut h, "the picker opens", |_| {
        requests.lock().unwrap().len() == 1
    });
    step_until(&mut h, "the file", |_| gpgl_in(&picked));
}

// ---------------------------------------------------------------- left out (#63)

/// A small ellipse.
const ELLIPSE_SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="200mm" height="200mm" viewBox="0 0 200 200"><ellipse cx="10" cy="10" rx="4" ry="3"/></svg>"#;

/// One square, then `n` hidden ellipses named "Ellipse 1" (the first
/// and its copies). Returns the ids of the ellipses.
fn hidden_ellipses(s: &SharedSession, n: usize) -> Vec<u64> {
    import_square(s);
    let first = run(
        s,
        "object.import_svg",
        json!({ "svg": ELLIPSE_SVG, "name": "Ellipse 1" }),
    )["id"]
        .as_u64()
        .unwrap();
    let mut ids = vec![first];
    if n > 1 {
        let copies = run(
            s,
            "object.copies",
            json!({ "id": first, "count": n - 1, "gap_mm": 1.0, "layout": { "grid": { "columns": 20 } } }),
        );
        ids.extend(
            copies["ids"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_u64().unwrap()),
        );
    }
    run(
        s,
        "object.set_visible",
        json!({ "ids": ids, "visible": false }),
    );
    ids
}

/// The rects painted around the text `text`.
fn frames_around(h: &AppHarness, text: &str) -> Vec<egui::epaint::RectShape> {
    let shapes = common::painted(h);
    let at = shapes
        .iter()
        .find_map(|s| match s {
            egui::Shape::Text(t) if t.galley.text() == text => {
                Some(t.galley.rect.translate(t.pos.to_vec2()))
            }
            _ => None,
        })
        .unwrap_or_else(|| panic!("'{text}' is not painted"));
    shapes
        .into_iter()
        .filter_map(|s| match s {
            egui::Shape::Rect(r) if r.rect.contains_rect(at) => Some(r),
            _ => None,
        })
        .collect()
}

#[test]
fn four_hundred_hidden_copies_make_one_note() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    hidden_ellipses(&s, 400);
    let mut h = harness(&dir, s.clone(), false);
    to_cut(&mut h);
    common::wait_for_workers(&mut h);
    let texts = painted_texts(&h);
    let note = "400 objects are hidden and will not be cut.";
    assert_eq!(texts.iter().filter(|t| *t == note).count(), 1, "{texts:?}");
    assert!(
        !texts.iter().any(|t| t.contains("'Ellipse 1' is hidden")),
        "{texts:?}"
    );
    assert!(texts.iter().any(|t| t == "Ellipse 1 (400)"), "{texts:?}");
    assert!(h.query_by_label("Hidden objects").is_some());
    // A note, not a warning: its frame is not amber.
    let warn = app(&h).tokens.warn;
    let frames = frames_around(&h, note);
    assert!(!frames.is_empty());
    for f in frames {
        assert_ne!(f.stroke.color, warn.gamma_multiply(0.6));
        assert_ne!(f.fill, warn.gamma_multiply(0.10));
    }
}

#[test]
fn an_earlier_warning_keeps_its_own_card_beside_the_hidden_note() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    hidden_ellipses(&s, 3);
    s.lock().unwrap().doc_mut().document.job.media_id = "gone".into();
    let mut h = harness(&dir, s.clone(), false);
    to_cut(&mut h);
    common::wait_for_workers(&mut h);
    let texts = painted_texts(&h);
    assert!(
        texts
            .iter()
            .any(|t| t.contains("The mat 'gone' is not available")),
        "{texts:?}"
    );
    assert!(
        texts
            .iter()
            .any(|t| t == "3 objects are hidden and will not be cut."),
        "{texts:?}"
    );
    assert!(
        !texts.iter().any(|t| t.contains("'Ellipse 1' is hidden")),
        "{texts:?}"
    );
}

#[test]
fn show_them_shows_the_hidden_objects() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let ids = hidden_ellipses(&s, 3);
    let mut h = harness(&dir, s.clone(), false);
    to_cut(&mut h);
    common::wait_for_workers(&mut h);
    let before = common::undo_len(&s);
    h.get_by_role_and_label(Role::Button, "Show them").click();
    h.run_plan();
    assert_eq!(common::undo_len(&s), before + 1);
    let lock = s.lock().unwrap();
    for id in ids {
        let o = lock
            .doc()
            .document
            .objects
            .iter()
            .find(|o| o.id.0 == id)
            .unwrap();
        assert!(o.visible, "{id} is still hidden");
    }
}

#[test]
fn select_them_selects_and_goes_to_prepare() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let ids = hidden_ellipses(&s, 3);
    let mut h = harness(&dir, s.clone(), false);
    to_cut(&mut h);
    common::wait_for_workers(&mut h);
    h.get_by_role_and_label(Role::Button, flatcraft::ui::left_out::SELECT_THEM)
        .click();
    h.run_plan();
    assert_eq!(app(&h).ui.workspace, Workspace::Layout);
    let mut selection: Vec<u64> = s
        .lock()
        .unwrap()
        .doc()
        .selection
        .iter()
        .map(|id| id.0)
        .collect();
    selection.sort();
    let mut want = ids;
    want.sort();
    assert_eq!(selection, want);
}

#[test]
fn a_skipped_object_gets_its_own_note() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let star = run(
        &s,
        "object.import_svg",
        json!({ "svg": ELLIPSE_SVG, "name": "Star" }),
    )["id"]
        .as_u64()
        .unwrap();
    run(&s, "object.set_cut", json!({ "ids": [star], "cut": false }));
    let mut h = harness(&dir, s.clone(), false);
    to_cut(&mut h);
    common::wait_for_workers(&mut h);
    assert!(
        h.query_by_label("'Star' is set to skip and will not be cut.")
            .is_some()
    );
    assert!(
        h.query_by_label("'Star' is skipped and will not be cut.")
            .is_none()
    );
    assert!(h.query_by_label("Skipped objects").is_some());
    h.get_by_role_and_label(Role::Button, "Include it again")
        .click();
    h.run_plan();
    let lock = s.lock().unwrap();
    let o = lock
        .doc()
        .document
        .objects
        .iter()
        .find(|o| o.id.0 == star)
        .unwrap();
    assert!(o.cut_enabled);
}

#[test]
fn outside_objects_group_into_one_red_card() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let ids: Vec<u64> = (0..3).map(|_| import_square(&s)).collect();
    run(
        &s,
        "object.move",
        json!({ "ids": ids, "dx_mm": 1000.0, "dy_mm": 0.0 }),
    );
    let mut h = harness(&dir, s, false);
    to_cut(&mut h);
    common::wait_for_workers(&mut h);
    let texts = painted_texts(&h);
    let text = "3 objects are outside or sticking out of the cutting area.";
    assert_eq!(texts.iter().filter(|t| *t == text).count(), 1, "{texts:?}");
    assert!(
        h.query_by_label("'square' is outside the cutting area.")
            .is_none()
    );
    assert!(texts.iter().any(|t| t == "square (3)"), "{texts:?}");
    let danger = app(&h).tokens.danger;
    assert!(
        frames_around(&h, text)
            .iter()
            .any(|f| f.stroke.color == danger.gamma_multiply(0.6))
    );
    assert!(h.query_all_by_label("Move onto the mat").next().is_none());
    h.get_by_role_and_label(Role::Button, flatcraft::ui::left_out::SHOW_EACH)
        .click();
    h.run_plan();
    assert_eq!(h.query_all_by_label("Move onto the mat").count(), 3);
    h.get_by_role_and_label(Role::Button, flatcraft::ui::left_out::HIDE_EACH)
        .click();
    h.run_plan();
    assert!(h.query_all_by_label("Move onto the mat").next().is_none());
}

#[test]
fn one_object_outside_keeps_its_own_card() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let id = import_square(&s);
    run(
        &s,
        "object.move",
        json!({ "ids": [id], "dx_mm": 1000.0, "dy_mm": 0.0 }),
    );
    let mut h = harness(&dir, s, false);
    to_cut(&mut h);
    common::wait_for_workers(&mut h);
    assert!(
        h.query_by_label("'square' is outside the cutting area.")
            .is_some()
    );
    assert!(
        h.query_by_label(flatcraft::ui::left_out::SHOW_EACH)
            .is_none()
    );
}

#[test]
fn mcp_issues_stay_per_object() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    hidden_ellipses(&s, 3);
    let r = run(&s, "job.preview", json!({}));
    let warnings: Vec<&str> = r["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|w| w.as_str())
        .filter(|w| w.contains("is hidden"))
        .collect();
    assert_eq!(
        warnings,
        vec!["'Ellipse 1' is hidden and will not be cut."; 3],
        "{r}"
    );
}

// ------------------------------------------------- what differs from the last good cut

use flatcraft::ui::recall;

use common::last_good::{CARD, card_says, good_cut};

/// Cardstock at speed 3, force `force`, one pass on the one step.
fn card_at(s: &SharedSession, force: u8) {
    run(s, "job.set_material", json!({ "id": CARD }));
    run(
        s,
        "steps.apply",
        json!({ "steps": [{ "id": 1, "speed": 3, "force": force, "passes": 1 }] }),
    );
}

/// A square on File Output (a Cameo 2 file) at force 18, after a good cut
/// at force 14 on that preset; the window on Cut.
fn recall_on_cut() -> (tempfile::TempDir, SharedSession, AppHarness) {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    run(
        &s,
        "job.set_plotter",
        json!({ "id": "file-output-gpgl-cameo2" }),
    );
    card_at(&s, 18);
    good_cut(
        dir.path(),
        "good",
        "file-output-gpgl-cameo2",
        14,
        1,
        json!({}),
    );
    let mut h = harness(&dir, s.clone(), false);
    h.ctx
        .global_style_mut(|st| st.interaction.tooltip_delay = 0.0);
    to_cut(&mut h);
    (dir, s, h)
}

fn use_button_disabled(h: &AppHarness) -> bool {
    h.get_by_role_and_label(Role::Button, recall::USE)
        .accesskit_node()
        .is_disabled()
}

fn step_force(s: &SharedSession) -> Option<u8> {
    s.lock().unwrap().doc().document.job.steps[0].force
}

/// The X on the card in the Plan panel hides it for good.
#[test]
fn the_last_good_cut_card_can_be_hidden() {
    use flatcraft::ui::inspector::blocks::HIDE_TIP;
    let (dir, _s, mut h) = recall_on_cut();
    h.get_by_label(recall::HEADING);
    // The X nearest to the heading is this card's.
    let heading = h.get_by_label(recall::HEADING).rect().center().y;
    h.query_all_by_role_and_label(Role::Button, HIDE_TIP)
        .min_by_key(|n| (n.rect().center().y - heading).abs() as i64)
        .unwrap()
        .click();
    h.run_plan();
    assert!(h.query_by_label(recall::HEADING).is_none());
    assert!(
        flatcraft_engine::prefs::Preferences::load(dir.path())
            .hidden_tips
            .contains("plan.last_good")
    );
    // The note's Undo brings the card back.
    // The last "Undo" is the note's; the app bar has one too.
    h.query_all_by_role_and_label(Role::Button, flatcraft::ui::toasts::UNDO)
        .last()
        .expect("a note with Undo")
        .click();
    h.run_plan();
    h.run_plan();
    h.get_by_label(recall::HEADING);
    assert!(
        !flatcraft_engine::prefs::Preferences::load(dir.path())
            .hidden_tips
            .contains("plan.last_good")
    );
}

#[test]
fn the_cut_panel_names_what_differs_for_the_picked_machine() {
    let (_dir, _s, mut h) = recall_on_cut();
    h.get_by_label(recall::HEADING);
    h.get_by_label("Force 18 (last good: 14)");
    assert!(card_says(&mut h, recall::HEADING, recall::HEADING_CARD));
    assert!(card_says(
        &mut h,
        "Force 18 (last good: 14)",
        "Last good cut: \"Fox\" on"
    ));
    assert!(!use_button_disabled(&h), "Use those works");
    assert!(card_says(&mut h, recall::USE, recall::USE_CARD));
    // In the panel's body, above the folded Details; the Send button
    // stays where it is.
    let heading = h.get_by_label(recall::HEADING).rect();
    let details = h.get_by_role_and_label(Role::Button, "Details").rect();
    assert!(heading.bottom() <= details.top());
    // Tab reaches it.
    let mut reached = false;
    for _ in 0..80 {
        h.key_press(egui::Key::Tab);
        h.run_plan();
        if h.get_by_role_and_label(Role::Button, recall::USE)
            .accesskit_node()
            .is_focused()
        {
            reached = true;
            break;
        }
    }
    assert!(reached, "Tab never reaches Use those");
}

/// The blade of the step counts, by the name the person gave it, and an id
/// is never shown.
#[test]
fn the_plan_panel_names_an_added_blade() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let cameo = "silhouette-cameo-2";
    let kitchen = common::held::add_machine(&s, cameo, "Kitchen", None);
    import_square(&s);
    run(&s, "job.set_plotter", json!({ "id": cameo }));
    card_at(&s, 14);
    let [flock, old] = ["Flock", "Old"].map(|name| {
        let new = flatcraft_engine::machine_tools::NewTool::Blade {
            numbered_cap: false,
            angle_deg: 60.0,
            offset_mm: 0.4,
            name: name.into(),
        };
        let mut s = s.lock().unwrap();
        s.add_tool(&kitchen, new, None).unwrap()
    });
    s.lock().unwrap().remove_tool(&kitchen, &old).unwrap();
    s.lock().unwrap().doc_mut().document.job.steps[0].tool_id = Some(flock);
    let mut h = harness(&dir, s.clone(), false);
    let good = |id: &str, blade: &str| {
        let extra = json!({ "machine_id": kitchen.0, "blade": blade });
        good_cut(dir.path(), id, cameo, 14, 1, extra);
    };
    good("a", "silhouette-ratchet");
    to_cut(&mut h);
    h.get_by_label("Blade Flock (last good: Ratchet blade)");
    good("b", &old);
    h.run_plan();
    h.get_by_label("Blade Flock (last good: a blade you removed)");
}

/// Two Cameo 2: the last good cut of one says nothing about the other.
#[test]
fn the_plan_panel_compares_with_a_cut_of_this_machine() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let cameo = "silhouette-cameo-2";
    let kitchen = common::held::add_machine(&s, cameo, "Kitchen", None);
    let garage = common::held::add_machine(&s, cameo, "Garage", None);
    import_square(&s);
    run(&s, "job.set_plotter", json!({ "id": cameo }));
    card_at(&s, 18);
    let extra = json!({ "machine_id": kitchen.0 });
    good_cut(dir.path(), "good", cameo, 14, 1, extra);
    let doc = s.lock().unwrap().doc().id();
    s.lock().unwrap().pick_machine(doc, Some(kitchen));
    let mut h = harness(&dir, s.clone(), false);
    to_cut(&mut h);
    h.get_by_label("Force 18 (last good: 14)");
    s.lock().unwrap().pick_machine(doc, Some(garage));
    h.run_plan();
    assert!(h.query_by_label(recall::HEADING).is_none());
}

/// The last good cut is looked up again only when something it reads
/// changed: a machine that goes from the list does, a frame does not.
#[test]
fn the_last_good_cut_is_not_looked_up_on_every_frame() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let cameo = "silhouette-cameo-2";
    let kitchen = common::held::add_machine(&s, cameo, "Kitchen", None);
    let garage = common::held::add_machine(&s, cameo, "Garage", None);
    import_square(&s);
    run(&s, "job.set_plotter", json!({ "id": cameo }));
    card_at(&s, 18);
    let extra = json!({ "machine_id": kitchen.0 });
    good_cut(dir.path(), "good", cameo, 14, 1, extra);
    let doc = s.lock().unwrap().doc().id();
    s.lock().unwrap().pick_machine(doc, Some(garage));
    let mut h = harness(&dir, s.clone(), false);
    to_cut(&mut h);
    assert!(h.query_by_label(recall::HEADING).is_none());
    let builds = |h: &AppHarness| app(h).ui.prepare.good_cache.builds;
    let before = builds(&h);
    assert!(
        before.0 >= 1 && before.1 >= 1 && before.2 >= 1,
        "{before:?}"
    );
    for i in 0..10 {
        h.hover_at(egui::pos2(400.0 + 20.0 * i as f32, 400.0));
        h.step();
    }
    assert_eq!(builds(&h), before);
    s.lock().unwrap().machines.remove(&kitchen);
    h.run_plan();
    assert_eq!(builds(&h), (before.0 + 1, before.1 + 1, before.2));
    h.get_by_label("Force 18 (last good: 14)");
    // A new line in the log is seen, for the cut to rate as well.
    good_cut(
        dir.path(),
        "later",
        cameo,
        15,
        1,
        json!({ "machine_id": "m-gone" }),
    );
    common::wait_until(&mut h, |a| {
        a.session.lock().unwrap().cut_log().entries.len() < 2
    });
    h.run_plan();
    assert_eq!(builds(&h), (before.0 + 1, before.1 + 2, before.2 + 1));
    h.get_by_label("Force 18 (last good: 15)");
}

/// A line that lands in the log between the two reads of one snapshot, its
/// revision and the log itself, is found by the next one: the cut to rate, the
/// last good cut and what differs from it.
#[test]
fn a_line_written_between_the_two_reads_is_not_lost() {
    use std::sync::atomic::{AtomicU8, Ordering};
    static LINES: AtomicU8 = AtomicU8::new(0);
    fn lands(dir: &std::path::Path) {
        let force = match LINES.swap(0, Ordering::SeqCst) {
            0 => return,
            force => force,
        };
        let id = format!("cut-{force}");
        good_cut(dir, &id, "file-output-gpgl-cameo2", force, 1, json!({}));
        // And one that nobody rated.
        let path = flatcraft_engine::cutlog::path(dir);
        let log = std::fs::read_to_string(&path).unwrap();
        let cut = log.lines().rev().nth(1).unwrap();
        let mut unrated: Value = serde_json::from_str(cut).unwrap();
        unrated["id"] = json!(format!("unrated-{force}"));
        unrated["steps"] = json!([{
            "name": "Step 1", "tool": "blade", "material_id": CARD, "material": "Cardstock",
            "speed": 3, "force": force, "passes": 1, "state": "done",
        }]);
        std::fs::write(&path, format!("{log}{unrated}\n")).unwrap();
    }
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    card_at(&s, 18);
    let mut h = harness(&dir, s.clone(), false);
    app_mut(&mut h).ui.prepare.good_cache.meanwhile = Some(lands);
    to_cut(&mut h);
    for force in [14, 15] {
        LINES.store(force, Ordering::SeqCst);
        h.step();
        assert_eq!(LINES.load(Ordering::SeqCst), 0, "the line landed");
        h.step();
        h.run_plan();
        h.get_by_label(&format!("Force 18 (last good: {force})"));
        let ctx = h.ctx.clone();
        let sn = flatcraft::ui::prepare::snapshot_with(app_mut(&mut h), &ctx, true);
        assert_eq!(sn.last_good.unwrap().force, force);
        assert_eq!(sn.to_rate.unwrap().id, format!("unrated-{force}"));
    }
}

/// A cutter over USB that speaks HPGL gets no force and no speed: only the
/// passes are compared. FlatCraft has no material machine for it.
#[test]
fn an_hpgl_cutter_compares_its_passes_and_no_force() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let jinka = "jinka-xl-pro-1351";
    let shed = common::held::add_machine(&s, jinka, "Shed", None);
    import_square(&s);
    run(&s, "job.set_plotter", json!({ "id": jinka }));
    card_at(&s, 18);
    let extra = json!({ "machine_id": shed.0, "language": "hpgl" });
    good_cut(dir.path(), "good", jinka, 14, 2, extra);
    let path = flatcraft_engine::cutlog::path(dir.path());
    let log = std::fs::read_to_string(&path).unwrap();
    let as_written = log.replace("\"machine\":\"silhouette-cameo-2\"", "\"machine\":\"\"");
    assert_ne!(as_written, log);
    std::fs::write(&path, as_written).unwrap();
    let mut h = harness(&dir, s.clone(), false);
    to_cut(&mut h);
    h.get_by_label(recall::HEADING);
    h.get_by_label("Passes 1 (last good: 2)");
    assert_eq!(h.query_all_by_label_contains("(last good: ").count(), 1);
}

#[test]
fn the_send_button_does_not_move_for_the_card() {
    let send = |with: bool| {
        let dir = tempfile::tempdir().unwrap();
        let s = session(&dir);
        import_square(&s);
        run(
            &s,
            "job.set_plotter",
            json!({ "id": "file-output-gpgl-cameo2" }),
        );
        card_at(&s, 18);
        if with {
            good_cut(
                dir.path(),
                "good",
                "file-output-gpgl-cameo2",
                14,
                1,
                json!({}),
            );
        }
        let mut h = harness(&dir, s.clone(), false);
        to_cut(&mut h);
        assert_eq!(h.query_by_label(recall::HEADING).is_some(), with);
        h.get_by_role_and_label(Role::Button, "Send to File Output")
            .rect()
    };
    assert_eq!(send(true), send(false));
}

#[test]
fn another_machine_of_the_same_model_shows_no_line() {
    // A copy of the Cameo 2 preset with a machine of its own: the good cut
    // was on the other Cameo.
    let dir = tempfile::tempdir().unwrap();
    let plotters = dir.path().join("profiles").join("plotters");
    std::fs::create_dir_all(&plotters).unwrap();
    std::fs::write(
        plotters.join("copy.toml"),
        "id = \"copy\"\nname = \"Copy\"\ninherits = \"silhouette-cameo-2\"\n",
    )
    .unwrap();
    let s = session(&dir);
    import_square(&s);
    let machine = |s: &SharedSession, id: &str, name: &str, system: bool| {
        let mut g = s.lock().unwrap();
        let info = PresetInfo {
            id: id.into(),
            name: name.into(),
            system,
            inherits: (!system).then(|| "silhouette-cameo-2".into()),
            simulator: false,
            developer: false,
            import_hint: None,
        };
        let config = g.config_dir.clone();
        let mut new = None;
        let (fresh, written) = Machines::update(&config, &g.machines, |m| {
            new = Some(m.add(&info, false));
        });
        written.unwrap();
        g.machines = fresh;
        new.unwrap()
    };
    let cameo = machine(&s, "silhouette-cameo-2", "Cameo", true);
    let copy = machine(&s, "copy", "Copy", false);
    run(&s, "job.set_plotter", json!({ "id": "silhouette-cameo-2" }));
    card_at(&s, 18);
    let extra = json!({ "machine_id": cameo.0 });
    good_cut(dir.path(), "good", "silhouette-cameo-2", 14, 1, extra);
    let mut h = harness(&dir, s.clone(), false);
    to_cut(&mut h);
    let doc = s.lock().unwrap().doc().id();
    s.lock().unwrap().pick_machine(doc, Some(cameo));
    h.run_plan();
    h.get_by_role_and_label(Role::Button, "Send to Cameo");
    h.get_by_label("Force 18 (last good: 14)");
    s.lock().unwrap().pick_machine(doc, Some(copy));
    h.run_plan();
    h.get_by_role_and_label(Role::Button, "Send to Copy");
    assert!(h.query_by_label(recall::HEADING).is_none());
}

#[test]
fn use_those_in_the_cut_panel_is_one_undo_step() {
    let (_dir, s, mut h) = recall_on_cut();
    let undo = common::undo_len(&s);
    h.get_by_role_and_label(Role::Button, recall::USE).click();
    h.run_plan();
    assert_eq!(step_force(&s), Some(14));
    assert_eq!(common::undo_len(&s), undo + 1, "one undo step");
    assert!(
        s.lock().unwrap().jobs.clone().jobs().is_empty(),
        "nothing is sent"
    );
    assert!(
        h.query_by_label(recall::HEADING).is_none(),
        "nothing differs"
    );
    run(&s, "edit.undo", json!({}));
    assert_eq!(step_force(&s), Some(18));
}

/// A transport that finishes every step at once.
struct Instantly;

struct InstantTransport;

impl flatcraft_device::Transport for InstantTransport {
    fn send_job(
        &mut self,
        job: &flatcraft_device::gpgl::CheckedJob,
        _name: &str,
        _log: &mut flatcraft_device::bytelog::ByteLog,
        ctl: &mut dyn flatcraft_device::RunControl,
    ) -> Result<flatcraft_device::SendReport, flatcraft_device::TransportError> {
        ctl.progress(1.0);
        Ok(flatcraft_device::SendReport {
            files: Vec::new(),
            bytes_sent: job.bytes.len(),
            end_confirmed: true,
        })
    }
}

impl flatcraft_engine::jobs::TransportFactory for Instantly {
    fn open(
        &self,
        _machine: &flatcraft_engine::machines::Machine,
        _profile: &flatcraft_device::PlotterProfile,
        _folder: Option<flatcraft_engine::jobs::runner::OutputFolder>,
        _estimate_s: f64,
    ) -> Result<Box<dyn flatcraft_device::Transport + Send>, flatcraft_device::TransportError> {
        Ok(Box::new(InstantTransport))
    }
}

#[test]
fn use_those_is_dimmed_while_a_job_of_the_document_runs() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    add_machine(&s, "test-machine", "Workbench test", None);
    {
        let mut g = s.lock().unwrap();
        g.prefs.developer = true;
        g.use_transports(Box::new(Instantly));
    }
    run(&s, "job.set_plotter", json!({ "id": "test-machine" }));
    card_at(&s, 18);
    {
        let mut g = s.lock().unwrap();
        let job = &mut g.doc_mut().document.job;
        let material = job.primary().material_id.clone();
        job.steps.push(flatcraft_core::document::Step::new(
            flatcraft_core::document::StepId(2),
            "Second",
            material,
        ));
        common::square_in_step(&mut g, 2);
    }
    good_cut(dir.path(), "good", "test-machine", 14, 1, json!({}));
    let mut h = harness_with(&dir, s.clone(), |a| a);
    h.ctx
        .global_style_mut(|st| st.interaction.tooltip_delay = 0.0);
    to_cut(&mut h);
    h.get_by_label(recall::HEADING);
    assert!(!use_button_disabled(&h), "nothing runs yet");
    h.get_by_role_and_label(Role::Button, "Send to Workbench test")
        .click();
    // Its start check waits in Jobs; start step 1 from there.
    step_until(&mut h, "the start check", |h| {
        !app(h).ui.start_check.cards.is_empty()
    });
    let runner = s.lock().unwrap().jobs.clone();
    let job = app(&h).ui.start_check.cards[0].job;
    runner
        .start(job, flatcraft_engine::session::Origin::User, false)
        .unwrap();
    step_until(&mut h, "the next step's check", |h| {
        app(h)
            .ui
            .start_check
            .card(job)
            .is_some_and(|c| c.title() == "Step 2 of 2 - Second")
    });
    h.run_plan();
    h.get_by_label(recall::HEADING);
    assert!(use_button_disabled(&h));
    assert!(card_says(&mut h, recall::USE, recall::RUNNING_WHY));
}

#[test]
fn an_export_machine_shows_no_line() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let out = dir.path().join("svg");
    std::fs::create_dir_all(&out).unwrap();
    export_machine(&s, &out);
    card_at(&s, 18);
    good_cut(
        dir.path(),
        "good",
        "cricut-design-space-svg",
        14,
        1,
        json!({}),
    );
    let mut h = harness(&dir, s.clone(), false);
    to_cut(&mut h);
    h.get_by_role_and_label(Role::Button, "Send to Cricut");
    assert!(h.query_by_label(recall::HEADING).is_none());
}

#[test]
fn use_those_in_the_cut_panel_is_dimmed_when_the_blade_differs() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    run(
        &s,
        "job.set_plotter",
        json!({ "id": "file-output-gpgl-cameo2" }),
    );
    card_at(&s, 18);
    good_cut(
        dir.path(),
        "good",
        "file-output-gpgl-cameo2",
        14,
        1,
        json!({ "blade": "another-blade" }),
    );
    let mut h = harness(&dir, s.clone(), false);
    h.ctx
        .global_style_mut(|st| st.interaction.tooltip_delay = 0.0);
    to_cut(&mut h);
    h.get_by_label(recall::HEADING);
    assert!(use_button_disabled(&h));
    assert!(card_says(&mut h, recall::USE, recall::BLADE_DIFFERS_WHY));
    h.get_by_role_and_label(Role::Button, recall::USE).click();
    h.run_plan();
    assert_eq!(step_force(&s), Some(18), "a dimmed button does nothing");
}

#[test]
fn an_hpgl_machine_shows_no_force_line() {
    // Ruling X2: an HPGL file holds no force. The good cut logged as HPGL,
    // and as GPGL on the same preset: neither names force.
    for logged in [json!({ "language": "hpgl" }), json!({})] {
        let dir = tempfile::tempdir().unwrap();
        let s = session(&dir);
        import_square(&s);
        run(&s, "job.set_plotter", json!({ "id": "file-output-hpgl" }));
        card_at(&s, 18);
        good_cut(
            dir.path(),
            "good",
            "file-output-hpgl",
            14,
            1,
            logged.clone(),
        );
        let mut h = harness(&dir, s.clone(), false);
        to_cut(&mut h);
        h.get_by_role_and_label(Role::Button, "Send to File Output");
        assert!(
            h.query_by_label(recall::HEADING).is_none(),
            "logged {logged}"
        );
        assert!(h.query_by_label_contains("Force 18").is_none());
    }
}

/// The line is worked out again when what it reads changes: a new good
/// cut in the log, an edit of the step.
#[test]
fn the_line_follows_the_cut_log_and_the_step() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    run(
        &s,
        "job.set_plotter",
        json!({ "id": "file-output-gpgl-cameo2" }),
    );
    card_at(&s, 18);
    let mut h = harness(&dir, s.clone(), false);
    to_cut(&mut h);
    assert!(
        h.query_by_label(recall::HEADING).is_none(),
        "no good cut yet"
    );
    good_cut(
        dir.path(),
        "good",
        "file-output-gpgl-cameo2",
        14,
        1,
        json!({}),
    );
    h.run_plan();
    h.get_by_label("Force 18 (last good: 14)");
    card_at(&s, 20);
    h.run_plan();
    h.get_by_label("Force 20 (last good: 14)");
}

#[test]
fn the_recall_texts_of_the_review_are_as_written() {
    assert_eq!(
        recall::WAITING_CHECK_WHY,
        "A job of this design waits at its start check in Jobs, with the values it had when you pressed Send. New values would not reach it. Let it run or cancel it there, then try again."
    );
    assert_eq!(
        recall::USE_CARD_HPGL,
        "Puts the passes and the blade depth of the last good cut back on the design, as one step you can undo.\nForce and speed stay with the cutter."
    );
    for text in [recall::WAITING_CHECK_WHY, recall::USE_CARD_HPGL] {
        assert!(!text.contains('\u{2014}'), "{text}");
    }
}

/// The Plan panel's "Use those" on an HPGL cutter promises no force and no
/// speed: only passes and depth go back.
#[test]
fn use_those_on_an_hpgl_cutter_says_force_and_speed_stay() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    // The File Output machine's Format decides what is written.
    common::file_output_format(&s, "file-output-hpgl");
    run(&s, "job.set_plotter", json!({ "id": "file-output-hpgl" }));
    card_at(&s, 18);
    run(
        &s,
        "steps.apply",
        json!({ "steps": [{ "id": 1, "passes": 2 }] }),
    );
    good_cut(
        dir.path(),
        "good",
        "file-output-hpgl",
        14,
        1,
        json!({ "language": "hpgl" }),
    );
    let mut h = harness(&dir, s.clone(), false);
    h.ctx
        .global_style_mut(|st| st.interaction.tooltip_delay = 0.0);
    to_cut(&mut h);
    h.get_by_label("Passes 2 (last good: 1)");
    assert!(!use_button_disabled(&h));
    assert!(card_says(&mut h, recall::USE, recall::USE_CARD_HPGL));
    assert!(!card_says(&mut h, recall::USE, recall::USE_CARD));
}

/// A step whose material is gone cuts with the default material: the
/// panel's line follows a new default material.
#[test]
fn the_line_follows_the_default_material() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    run(
        &s,
        "job.set_plotter",
        json!({ "id": "file-output-gpgl-cameo2" }),
    );
    {
        let mut g = s.lock().unwrap();
        g.prefs.default_material = "adhesive-vinyl-permanent".into();
        let step = &mut g.doc_mut().document.job.steps[0];
        step.material_id = "gone".into();
        step.material_type = String::new();
        step.material_name = String::new();
        step.speed = None;
        step.force = None;
        step.passes = None;
    }
    good_cut(
        dir.path(),
        "good",
        "file-output-gpgl-cameo2",
        5,
        1,
        json!({ "material_id": "gone" }),
    );
    let mut h = harness(&dir, s.clone(), false);
    to_cut(&mut h);
    // The panel's line, as worked out for the frame.
    let line = |h: &AppHarness| {
        app(h)
            .ui
            .cut
            .recall_cache
            .as_ref()
            .and_then(|(_, r)| r.first())
            .map(|r| flatcraft_engine::recall::line(r, false))
    };
    // The vinyl cuts at speed 5, force 10 on this machine.
    let vinyl = line(&h);
    assert_eq!(
        vinyl.as_deref(),
        Some("Force 10 (last good: 5), speed 5 (last good: 3)")
    );
    // For the light cardstock the good cut counts as its own: FlatCraft
    // suggests what worked, so nothing differs.
    s.lock().unwrap().prefs.default_material = "cardstock-light".into();
    h.run_plan();
    assert_eq!(line(&h), None, "the line follows the default material");
    // Copy paper has no good cut: the line names what it cuts with now.
    s.lock().unwrap().prefs.default_material = "copy-paper".into();
    h.run_plan();
    assert_eq!(
        line(&h).as_deref(),
        Some("Force 15 (last good: 5), speed 10 (last good: 3)")
    );
}

/// Waits for the start check card of the held window: the job waits in
/// Jobs while the person stays in Cut.
fn not_now(w: &mut common::held::Held) {
    step_until(&mut w.h, "the start check", |h| {
        !app(h).ui.start_check.cards.is_empty()
    });
    w.h.run_plan();
}

/// The panel's "Use those" while a job of the document waits at its
/// first start check or after a failure: dimmed, and a
/// click from an older frame changes nothing.
#[test]
fn use_those_is_dimmed_while_a_job_of_the_document_waits_at_its_check() {
    for failed in [false, true] {
        let mut w = common::held::held_window();
        run(
            &w.s,
            "steps.apply",
            json!({ "steps": [{ "id": 1, "speed": 3, "force": 18, "passes": 1 }] }),
        );
        good_cut(w.dir.path(), "good", "test-machine", 14, 1, json!({}));
        w.h.ctx
            .global_style_mut(|st| st.interaction.tooltip_delay = 0.0);
        to_cut(&mut w.h);
        w.h.get_by_label(recall::HEADING);
        assert!(!use_button_disabled(&w.h), "nothing waits yet");
        if failed {
            // A job that failed on this machine: the next one waits at
            // the check after a failure.
            let first = w.running_job();
            w.hold.jam();
            let s = w.s.clone();
            step_until(&mut w.h, "the first job fails", |_| {
                matches!(
                    common::held::job(&s, first).state,
                    flatcraft_engine::jobs::state::JobState::Failed(_)
                )
            });
        }
        let id = common::held::send(&w.s, &w.machine);
        let s = w.s.clone();
        step_until(&mut w.h, "the job waits at its check", |_| {
            matches!(&common::held::job(&s, id).state,
                flatcraft_engine::jobs::state::JobState::Waiting(c)
                    if matches!(c.reason, flatcraft_engine::jobs::state::CheckReason::Start)
                        != failed)
        });
        not_now(&mut w);
        w.h.run_plan();
        w.h.get_by_label(recall::HEADING);
        assert!(use_button_disabled(&w.h), "failed {failed}");
        assert!(
            card_says(&mut w.h, recall::USE, recall::WAITING_CHECK_WHY),
            "failed {failed}"
        );
        // A click drawn before the job waited.
        let doc_id = w.s.lock().unwrap().doc().id();
        let ctx = w.h.ctx.clone();
        app_mut(&mut w.h).apply(
            &ctx,
            vec![flatcraft::ui::Action::UseLastGood {
                job: None,
                doc_id,
                params: json!({ "steps": [{ "id": 1, "speed": 3, "force": 14, "passes": 1 }] }),
            }],
        );
        assert_eq!(
            step_force(&w.s),
            Some(18),
            "failed {failed}: the values stay"
        );
        assert!(
            app(&w.h)
                .ui
                .toasts
                .iter()
                .any(|t| t.text == recall::WAITING_CHECK_WHY),
            "failed {failed}: {:?}",
            app(&w.h).ui.toasts
        );
        common::held::runner(&w.s).stop(id);
    }
}

/// While a job of the document runs, is paused or waits to resume, the
/// panel's "Use those" is dimmed with why, and a click from an older
/// frame changes nothing.
#[test]
fn use_those_is_dimmed_while_a_job_runs_pauses_or_waits_to_resume() {
    use flatcraft_engine::jobs::state::{CheckReason, JobState};
    let mut w = common::held::held_window();
    run(
        &w.s,
        "steps.apply",
        json!({ "steps": [{ "id": 1, "speed": 3, "force": 18, "passes": 1 }] }),
    );
    good_cut(w.dir.path(), "good", "test-machine", 14, 1, json!({}));
    w.h.ctx
        .global_style_mut(|st| st.interaction.tooltip_delay = 0.0);
    to_cut(&mut w.h);
    let id = w.running_job();
    let runner = common::held::runner(&w.s);
    let s = w.s.clone();
    let stale_click = |w: &mut common::held::Held, what: &str| {
        let doc_id = w.s.lock().unwrap().doc().id();
        let ctx = w.h.ctx.clone();
        app_mut(&mut w.h).apply(
            &ctx,
            vec![flatcraft::ui::Action::UseLastGood {
                job: None,
                doc_id,
                params: json!({ "steps": [{ "id": 1, "speed": 3, "force": 14, "passes": 1 }] }),
            }],
        );
        assert_eq!(step_force(&w.s), Some(18), "{what}: the values stay");
        assert!(
            app(&w.h)
                .ui
                .toasts
                .iter()
                .any(|t| t.text == recall::RUNNING_WHY),
            "{what}: {:?}",
            app(&w.h).ui.toasts
        );
        app_mut(&mut w.h).ui.toasts.clear();
    };
    for what in ["running", "paused", "waiting to resume"] {
        match what {
            "paused" => {
                runner.pause(id);
                step_until(&mut w.h, "paused", |_| {
                    matches!(common::held::job(&s, id).state, JobState::Paused { .. })
                });
            }
            "waiting to resume" => {
                runner.resume(id).unwrap();
                step_until(&mut w.h, "waits to resume", |_| {
                    matches!(&common::held::job(&s, id).state,
                        JobState::Waiting(c) if c.reason == CheckReason::Resume)
                });
                not_now(&mut w);
            }
            _ => {}
        }
        w.h.run_plan();
        w.h.get_by_label(recall::HEADING);
        assert!(use_button_disabled(&w.h), "{what}");
        assert!(
            card_says(&mut w.h, recall::USE, recall::RUNNING_WHY),
            "{what}"
        );
        stale_click(&mut w, what);
    }
    runner.stop(id);
}

/// Presses the panel's "Use those" as a frame drawn before would, and
/// checks that the values stay and an error toast says `why`.
fn stale_use_click(w: &mut common::held::Held, why: &str, what: &str) {
    let doc_id = w.s.lock().unwrap().doc().id();
    let ctx = w.h.ctx.clone();
    app_mut(&mut w.h).apply(
        &ctx,
        vec![flatcraft::ui::Action::UseLastGood {
            job: None,
            doc_id,
            params: json!({ "steps": [{ "id": 1, "speed": 3, "force": 14, "passes": 1 }] }),
        }],
    );
    assert_eq!(step_force(&w.s), Some(18), "{what}: the values stay");
    assert!(
        app(&w.h).ui.toasts.iter().any(|t| t.text == why),
        "{what}: {:?}",
        app(&w.h).ui.toasts
    );
}

/// A job of the document waits at its start check, but the check's own
/// Use those cannot act on it (an agent sent it, or it cuts only part of
/// the design): the panel names that job, and not as "this job": the text shows on
/// "Use these settings" of other jobs too.
#[test]
fn the_panel_names_why_an_agents_or_a_one_off_waiting_job_holds() {
    use flatcraft_engine::jobs::state::{CheckReason, JobState};
    for (who, why) in [
        ("agent", recall::WAITING_AGENT_WHY),
        ("one-off", recall::WAITING_PART_WHY),
    ] {
        let mut w = common::held::held_window();
        run(
            &w.s,
            "steps.apply",
            json!({ "steps": [{ "id": 1, "speed": 3, "force": 18, "passes": 1 }] }),
        );
        good_cut(w.dir.path(), "good", "test-machine", 14, 1, json!({}));
        w.h.ctx
            .global_style_mut(|st| st.interaction.tooltip_delay = 0.0);
        to_cut(&mut w.h);
        let doc_id = w.s.lock().unwrap().doc().id();
        if who == "agent" {
            let s2 = w.s.clone();
            let m = w.machine.0.clone();
            std::thread::spawn(move || {
                flatcraft_engine::unlocked::execute(
                    &s2,
                    "job.send",
                    json!({ "machine_id": m }),
                    Origin::Agent,
                )
            })
            .join()
            .unwrap()
            .unwrap();
        } else {
            let square = w.s.lock().unwrap().doc().document.objects[0].id.0;
            let ctx = w.h.ctx.clone();
            app_mut(&mut w.h).apply(
                &ctx,
                vec![flatcraft::ui::Action::SendSelected {
                    doc_id,
                    plotter_id: "test-machine".into(),
                    ids: vec![square],
                }],
            );
        }
        let s = w.s.clone();
        step_until(&mut w.h, "the job waits at its check", |_| {
            common::held::runner(&s)
                .jobs()
                .iter()
                .any(|j| matches!(&j.state, JobState::Waiting(c) if c.reason == CheckReason::Start))
        });
        not_now(&mut w);
        w.h.run_plan();
        w.h.get_by_label(recall::HEADING);
        assert!(use_button_disabled(&w.h), "{who}");
        assert!(card_says(&mut w.h, recall::USE, why), "{who}");
        assert!(
            !card_says(&mut w.h, recall::USE, recall::WAITING_CHECK_WHY),
            "{who}"
        );
        stale_use_click(&mut w, why, who);
        for j in common::held::runner(&w.s).jobs() {
            common::held::runner(&w.s).stop(j.id);
        }
    }
}

/// The person's job of the document waits in the machine's line behind
/// another document's job: its values were frozen at the click, so the
/// panel's "Use those" is dimmed as for a job at its check.
#[test]
fn use_those_is_dimmed_while_a_job_of_the_document_is_queued() {
    use flatcraft_engine::jobs::state::JobState;
    let mut w = common::held::held_window();
    good_cut(w.dir.path(), "good", "test-machine", 14, 1, json!({}));
    w.h.ctx
        .global_style_mut(|st| st.interaction.tooltip_delay = 0.0);
    // The saved square's job runs; a second document goes in line.
    let first = w.running_job();
    run(&w.s, "document.new", json!({}));
    import_square(&w.s);
    run(&w.s, "job.set_plotter", json!({ "id": "test-machine" }));
    run(&w.s, "job.set_material", json!({ "id": "cardstock-light" }));
    run(
        &w.s,
        "steps.apply",
        json!({ "steps": [{ "id": 1, "speed": 3, "force": 18, "passes": 1 }] }),
    );
    let id = common::held::send(&w.s, &w.machine);
    let s = w.s.clone();
    step_until(&mut w.h, "the job is in line", |_| {
        matches!(common::held::job(&s, id).state, JobState::Queued)
    });
    to_cut(&mut w.h);
    w.h.get_by_label(recall::HEADING);
    assert!(use_button_disabled(&w.h));
    assert!(card_says(&mut w.h, recall::USE, recall::WAITING_LINE_WHY));
    assert!(!card_says(&mut w.h, recall::USE, recall::WAITING_CHECK_WHY));
    stale_use_click(&mut w, recall::WAITING_LINE_WHY, "queued");
    common::held::runner(&w.s).stop(id);
    common::held::runner(&w.s).stop(first);
}

/// The person's job of the document waits for a folder: its values were
/// frozen at the click, so the panel's "Use those" is dimmed, and its card
/// says to pick its folder or cancel it (`WAITING_FOLDER_WHY`), not that it
/// waits at a start check.
#[test]
fn use_those_is_dimmed_while_a_job_of_the_document_waits_for_a_folder() {
    use flatcraft_engine::jobs::state::{CheckReason, JobState};
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let spare = add_machine(&s, "file-output-gpgl-cameo2", "Spare", None);
    run(&s, "job.set_material", json!({ "id": CARD }));
    run(
        &s,
        "steps.apply",
        json!({ "steps": [{ "id": 1, "speed": 3, "force": 18, "passes": 1 }] }),
    );
    let plotter = s.lock().unwrap().doc().document.job.plotter_id.clone();
    let here = {
        let g = s.lock().unwrap();
        g.goes_to(g.doc().id()).machine.expect("a machine")
    };
    let extra = json!({ "machine_id": here.0 });
    good_cut(dir.path(), "good", &plotter, 14, 1, extra);
    // The picked folder is gone by the time the runner takes it: the job
    // keeps waiting for a folder (a cancelled pick would cancel it).
    let picker = FakePicker::answering([dir.path().join("vanished")]);
    let mut h = harness_with(&dir, s.clone(), move |a| a.with_file_picker(picker));
    h.ctx
        .global_style_mut(|st| st.interaction.tooltip_delay = 0.0);
    to_cut(&mut h);
    let id = common::held::send(&s, &spare);
    let s2 = s.clone();
    step_until(&mut h, "the job waits for a folder", |_| {
        matches!(&common::held::job(&s2, id).state,
            JobState::Waiting(c) if c.reason == CheckReason::Folder)
    });
    h.run_plan();
    h.get_by_label(recall::HEADING);
    assert!(use_button_disabled(&h));
    assert!(card_says(&mut h, recall::USE, recall::WAITING_FOLDER_WHY));
    assert!(!card_says(&mut h, recall::USE, recall::WAITING_CHECK_WHY));
    common::held::runner(&s).stop(id);
}

/// "Use those", "Use these settings" and "Make it again" all show these
/// texts, so they name no button of one of them.
#[test]
fn the_waiting_texts_fit_every_button_that_shows_them() {
    let mut wrong = Vec::new();
    for text in [
        recall::WAITING_CHECK_WHY,
        recall::WAITING_LINE_WHY,
        recall::WAITING_FOLDER_WHY,
        recall::WAITING_AGENT_WHY,
        recall::WAITING_PART_WHY,
    ] {
        if text.contains(recall::USE)
            || text.contains("This job")
            || !text.contains("cancel it")
            || text.contains('\u{2014}')
        {
            wrong.push(text);
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn the_waiting_texts_are_as_written() {
    assert_eq!(
        recall::WAITING_LINE_WHY,
        "A job of this design waits in line, with the values it had when you pressed Send. New values would not reach it. Let it run or cancel it in Jobs, then try again."
    );
    assert_eq!(
        recall::WAITING_FOLDER_WHY,
        "A job of this design waits for a folder, with the values it had when you pressed Send. New values would not reach it. Pick its folder or cancel it in Jobs, then try again."
    );
}

/// Scrolled to its end, the Plan panel's last row stands clear of the Send
/// block: the body ends with `SPACE_8` of room, on top of the gap.
#[test]
fn the_cut_panel_scrolls_its_last_row_clear_of_send() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let notes: Vec<String> = (1..=40)
        .map(|i| format!("Line {i} of the notes."))
        .collect();
    run(
        &s,
        "document.set_notes",
        json!({ "notes": notes.join("\n") }),
    );
    let mut h = common::harness_sized(&dir, s, [1400.0, 600.0], 8, |a| a);
    to_cut(&mut h);
    details(&mut h);
    let header = h.get_by_role_and_label(Role::Button, "Details").rect();
    h.hover_at(header.center() + egui::vec2(0.0, 120.0));
    h.event(egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(0.0, -20000.0),
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Trackpad,
        modifiers: egui::Modifiers::NONE,
    });
    h.run_plan();
    // The top of the Send block: the save area when it shows, else Send.
    let block = [flatcraft::ui::save_offer::TICK_FILE, "Send to File Output"]
        .iter()
        .filter_map(|l| h.query_by_label(l).map(|n| n.rect().top()))
        .fold(f32::INFINITY, f32::min);
    let last = h
        .get_by_role_and_label(Role::Button, flatcraft::ui::troubleshoot::LABEL)
        .rect();
    assert!(
        block - last.bottom() >= 2.0 * flatcraft::ui::metrics::SPACE_8 - 0.5,
        "the last row {last:?} and the Send block at {block}"
    );
}

/// Prepare shows the job that a send makes: the weed box of a step is that
/// of its own blade, also for the alignment cut of the step before it.
#[test]
fn prepare_plans_each_step_with_the_blades_of_all() {
    use flatcraft_engine::machine_tools::NewTool;
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    steer(&dir, &s);
    let m = common::held::add_machine(&s, "steered", "Steered", None);
    let ring = |x: f64, y: f64, w: f64, h: f64| {
        format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="200mm" height="200mm" viewBox="0 0 200 200"><rect x="{x}" y="{y}" width="{w}" height="{h}" fill="none" stroke="black"/></svg>"#
        )
    };
    let import = |svg: String| {
        let new = json!({ "svg": svg, "name": "ring" });
        run(&s, "object.import_svg", new)["id"].clone()
    };
    let wide = import(ring(7.0, 7.0, 84.0, 24.0));
    let two = run(&s, "steps.add", json!({ "tool": "blade" }))["id"].clone();
    run(&s, "object.set_step", json!({ "ids": [wide], "step": two }));
    let weed = json!({ "step": two, "box": true, "margin_mm": 5.0 });
    run(&s, "job.set_weeding", weed);
    {
        let mut s = s.lock().unwrap();
        let new = NewTool::Blade {
            numbered_cap: false,
            angle_deg: 60.0,
            offset_mm: 1.8,
            name: "Wide".into(),
        };
        let id = s.add_tool(&m, new, Some(45.0)).unwrap();
        s.doc_mut().document.job.steps[0].tool_id = Some(id);
    }
    let mut h = harness(&dir, s.clone(), false);
    to_cut(&mut h);
    for y in 36..46 {
        let small = import(ring(40.0, f64::from(y), 6.0, 6.0));
        run(&s, "object.set_step", json!({ "ids": [small], "step": 1 }));
        run(&s, "steps.show", json!({ "id": 1, "active": true }));
        h.run_plan();
        let shown = app(&h).ui.cut.job().unwrap();
        let g = s.lock().unwrap();
        let m = g.machines.get(&m).unwrap().clone();
        let job = flatcraft_engine::jobs::freeze(&g, g.doc().id(), &m, None, None).unwrap();
        let sent = job.steps[0].result.as_ref().unwrap();
        assert_eq!(shown.job.bytes, sent.job.bytes, "{y}");
        drop(g);
        run(&s, "object.delete", json!({ "ids": [small] }));
    }
}
