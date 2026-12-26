//! Jobs of several steps: each step cuts only its own objects with its
//! own settings, a pen step draws, and Send selected only takes the steps
//! of the selection.

use crate::common;

use std::collections::BTreeSet;

use common::{LETTER_O, dirs, import_svg, run, session};
use flatcraft_core::document::{ObjectId, StepId};
use flatcraft_device::{PresetInfo, ProfileStore};
use flatcraft_engine::jobs::{FrozenJob, FrozenStep, Payload, ToolLine, freeze};
use flatcraft_engine::machines::{Machine, Machines, SaveTo};
use flatcraft_engine::prefs::Preferences;
use flatcraft_engine::session::{Origin, Session};
use serde_json::{Value, json};

const SQUARE: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="20mm" height="20mm" viewBox="0 0 20 20"><path d="M0 0H20V20H0Z"/></svg>"#;

const BIG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="30mm" height="30mm" viewBox="0 0 30 30"><path d="M0 0H30V30H0Z"/></svg>"#;

/// An O, 20 mm wide: a 4 mm stroke round a 12 mm counter.
const O_RING: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="20mm" height="20mm" viewBox="0 0 20 20"><path fill-rule="evenodd" d="M0 10A10 10 0 1 0 20 10A10 10 0 1 0 0 10Z M4 10A6 6 0 1 0 16 10A6 6 0 1 0 4 10Z"/></svg>"#;

/// Imports `svg` named `name` with its top-left at `x`, `y`.
fn place(s: &mut Session, name: &str, svg: &str, x: f64, y: f64) -> u64 {
    let id = import_svg(s, name, svg);
    run(
        s,
        "object.move",
        json!({ "ids": [id], "x_mm": x, "y_mm": y }),
    );
    id
}

fn add_step(s: &mut Session, tool: &str) -> u64 {
    run(s, "steps.add", json!({ "tool": tool }))["id"]
        .as_u64()
        .unwrap()
}

fn set_step(s: &mut Session, ids: &[u64], step: u64) {
    run(s, "object.set_step", json!({ "ids": ids, "step": step }));
}

fn machine(s: &Session, name: &str) -> Machine {
    s.machines
        .list
        .iter()
        .find(|m| m.name == name)
        .unwrap_or_else(|| panic!("no machine {name}"))
        .clone()
}

/// The active document frozen for File Output.
fn frozen(s: &Session, only: Option<&[u64]>) -> FrozenJob {
    let only: Option<BTreeSet<ObjectId>> =
        only.map(|ids| ids.iter().map(|i| ObjectId(*i)).collect());
    let m = machine(s, "File Output");
    let knife = flatcraft_engine::commands::knife_for(&s.profiles, &m.profile_id);
    freeze(
        s,
        s.doc().id(),
        &m,
        None,
        only.as_ref().map(|ids| (ids, knife)),
    )
    .unwrap_or_else(|e| panic!("freeze failed: {e}"))
}

fn bytes(step: &FrozenStep) -> Vec<u8> {
    step.result
        .as_ref()
        .expect("a built step")
        .job
        .bytes
        .clone()
}

/// The object ids the listing of a built step names.
fn objects_of(step: &FrozenStep) -> BTreeSet<u64> {
    step.result
        .as_ref()
        .expect("a built step")
        .job
        .listing
        .iter()
        .filter_map(|l| l.note.strip_prefix("object "))
        .filter_map(|n| n.split(' ').next())
        .filter_map(|n| n.parse().ok())
        .collect()
}

/// The object ids a `job.preview` listing names.
fn listed(preview: &Value) -> BTreeSet<u64> {
    preview["listing"]
        .as_array()
        .unwrap_or_else(|| panic!("{preview}"))
        .iter()
        .filter_map(|l| l["note"].as_str())
        .filter_map(|n| n.strip_prefix("object "))
        .filter_map(|n| n.split(' ').next())
        .filter_map(|n| n.parse().ok())
        .collect()
}

fn commands(preview: &Value) -> Vec<String> {
    preview["listing"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| l["command"].as_str().unwrap().to_string())
        .collect()
}

#[test]
fn each_step_cuts_only_its_objects() {
    let d = dirs();
    let mut s = session(&d);
    let a = place(&mut s, "a", SQUARE, 10.0, 10.0);
    let b = place(&mut s, "b", SQUARE, 60.0, 10.0);
    let two = add_step(&mut s, "blade");
    set_step(&mut s, &[b], two);

    let reply = run(&mut s, "job.send", json!({ "name": "tags" }));
    assert_eq!(reply["state"], "done", "{reply}");
    let files: Vec<String> = reply["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f.as_str().unwrap().to_string())
        .collect();
    let listing = |stem: &str| -> String {
        let f = files
            .iter()
            .find(|f| f.contains(stem) && f.ends_with(".txt"))
            .unwrap_or_else(|| panic!("no listing {stem} in {files:?}"));
        std::fs::read_to_string(f).unwrap()
    };
    let ids = |text: &str| -> BTreeSet<u64> {
        text.lines()
            .filter_map(|l| l.split("object ").nth(1))
            .filter_map(|n| n.split(' ').next())
            .filter_map(|n| n.parse().ok())
            .collect()
    };
    assert_eq!(ids(&listing("tags-1-Step_1.")), BTreeSet::from([a]));
    assert_eq!(ids(&listing("tags-2-Step_2.")), BTreeSet::from([b]));
}

#[test]
fn each_step_gets_a_start_marker_and_the_job_one_end() {
    use flatcraft_engine::jobs::log::{LogRow, MarkerEdge, MarkerEnd};
    let d = dirs();
    let mut s = session(&d);
    place(&mut s, "a", SQUARE, 10.0, 10.0);
    let b = place(&mut s, "b", SQUARE, 60.0, 10.0);
    let two = add_step(&mut s, "blade");
    set_step(&mut s, &[b], two);
    let reply = run(&mut s, "job.send", json!({ "name": "tags" }));
    assert_eq!(reply["state"], "done", "{reply}");
    let markers: Vec<(MarkerEdge, Option<(usize, usize)>)> = s.jobs.with_log(|l| {
        l.rows()
            .filter_map(|(_, r)| match r {
                LogRow::Marker(m) => Some((m.edge, m.step)),
                LogRow::Bytes { .. } => None,
            })
            .collect()
    });
    // The end names the step the job ended in.
    assert_eq!(
        markers,
        [
            (MarkerEdge::Start, Some((1, 2))),
            (MarkerEdge::Start, Some((2, 2))),
            (MarkerEdge::End(MarkerEnd::Done), Some((2, 2))),
        ]
    );
}

#[test]
fn keep_of_one_step_ignores_the_other_step() {
    let d = dirs();
    let mut s = session(&d);
    let stencil = place(&mut s, "stencil", BIG, 10.0, 10.0);
    run(
        &mut s,
        "object.set_keep",
        json!({ "ids": [stencil], "keep": "stencil" }),
    );
    let piece = place(&mut s, "piece", SQUARE, 25.0, 25.0);
    let two = add_step(&mut s, "blade");
    set_step(&mut s, &[piece], two);
    let job = frozen(&s, None);
    assert_eq!(job.steps.len(), 2);

    // The stencil alone, in a project of one step.
    let d1 = dirs();
    let mut alone = session(&d1);
    let id = place(&mut alone, "stencil", BIG, 10.0, 10.0);
    run(
        &mut alone,
        "object.set_keep",
        json!({ "ids": [id], "keep": "stencil" }),
    );
    let one = frozen(&alone, None);
    assert_eq!(bytes(&job.steps[0]), bytes(&one.steps[0]));

    // And the piece alone.
    let d2 = dirs();
    let mut alone = session(&d2);
    place(&mut alone, "piece", SQUARE, 25.0, 25.0);
    let one = frozen(&alone, None);
    assert_eq!(bytes(&job.steps[1]), bytes(&one.steps[0]));
}

#[test]
fn visible_outline_is_not_covered_by_another_step() {
    let d = dirs();
    let mut s = session(&d);
    let back = place(&mut s, "back", SQUARE, 10.0, 10.0);
    run(
        &mut s,
        "object.set_cut_options",
        json!({ "ids": [back], "mode": "visible_outline" }),
    );
    let front = place(&mut s, "front", BIG, 5.0, 5.0);
    // In one step the front square covers the back one completely.
    assert!(s.cut_geometry().unwrap().covered.contains(&ObjectId(back)));
    let two = add_step(&mut s, "blade");
    set_step(&mut s, &[front], two);
    let cut = s.cut_geometry().unwrap();
    assert!(
        !cut.covered.contains(&ObjectId(back)),
        "an object of another step covers nothing"
    );
    assert_eq!(cut.pieces(ObjectId(back)).len(), 1);
}

#[test]
fn a_bridge_of_another_step_changes_no_cut() {
    let d = dirs();
    let mut s = session(&d);
    let o = place(&mut s, "o", O_RING, 50.0, 50.0);
    run(
        &mut s,
        "object.set_keep",
        json!({ "ids": [o], "keep": "stencil" }),
    );
    let unbridged = s.cut_geometry().unwrap().pieces(ObjectId(o)).to_vec();
    let bridge = run(
        &mut s,
        "object.add_bridge",
        json!({ "points_mm": [[45.0, 60.0], [75.0, 60.0]], "width_mm": 2.0 }),
    )["id"]
        .as_u64()
        .unwrap();
    let bridged = s.cut_geometry().unwrap().pieces(ObjectId(o)).to_vec();
    assert_ne!(bridged, unbridged, "the bridge holds the O in its own step");
    let two = add_step(&mut s, "blade");
    set_step(&mut s, &[bridge], two);
    assert_eq!(
        s.doc().document.get(ObjectId(bridge)).unwrap().step,
        StepId(two as u32)
    );
    assert_eq!(
        s.cut_geometry().unwrap().pieces(ObjectId(o)).to_vec(),
        unbridged,
        "a bridge of another step leaves the O as it is"
    );
}

#[test]
fn pen_step_sends_fc0_and_no_overcut() {
    let d = dirs();
    let mut s = session(&d);
    let a = place(&mut s, "a", SQUARE, 10.0, 10.0);
    let b = place(&mut s, "b", SQUARE, 60.0, 10.0);
    let pen = add_step(&mut s, "pen");
    set_step(&mut s, &[b], pen);
    for step in [1, pen] {
        run(
            &mut s,
            "job.set_weeding",
            json!({ "step": step, "box": true, "lines": "both" }),
        );
    }
    let first = s.doc().document.job.steps[0].id.0;
    let blade = run(&mut s, "job.preview", json!({ "step": first }));
    let drawn = run(&mut s, "job.preview", json!({ "step": pen }));
    assert_eq!(listed(&blade), BTreeSet::from([a]), "{blade}");
    assert_eq!(listed(&drawn), BTreeSet::from([b]), "{drawn}");
    assert!(commands(&drawn).iter().any(|c| c == "FC0"), "{drawn}");
    assert!(
        !commands(&drawn)
            .iter()
            .any(|c| c.starts_with("FC") && c != "FC0")
    );
    assert!(
        commands(&blade)
            .iter()
            .any(|c| c.starts_with("FC") && c != "FC0")
    );
    // The blade's square is cut past its start; the pen draws it once.
    let cut = |v: &Value| v["cut_mm"].as_f64().unwrap();
    assert!((cut(&drawn) - 80.0).abs() < 0.05, "{drawn}");
    assert!(cut(&blade) > 80.4, "{blade}");
    // No weed box or weed lines in the pen step, although weeding is on.
    let weeds = |v: &Value| {
        v["listing"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|l| l["note"].as_str().unwrap_or("").starts_with("weed"))
            .count()
    };
    assert!(weeds(&blade) > 0, "{blade}");
    assert_eq!(weeds(&drawn), 0, "{drawn}");

    // The frozen job sends the same.
    let job = frozen(&s, None);
    let sent = bytes(&job.steps[1]);
    assert!(sent.windows(4).any(|w| w == b"FC0\x03"));
    assert_eq!(job.steps[1].tool, ToolLine::Pen { name: None });
}

#[test]
fn pen_draws_hidden_keep_paths_too() {
    let d = dirs();
    let mut s = session(&d);
    let first = s.doc().document.job.steps[0].id.0;
    let o = place(&mut s, "o", LETTER_O, 10.0, 10.0);
    run(
        &mut s,
        "object.set_keep",
        json!({ "ids": [o], "keep": "stencil" }),
    );
    let pen = add_step(&mut s, "pen");
    set_step(&mut s, &[o], pen);
    // Something for the first step to cut.
    place(&mut s, "a", SQUARE, 60.0, 10.0);
    let _ = first;
    let drawn = run(&mut s, "job.preview", json!({ "step": pen }));
    assert_eq!(drawn["toolpaths"], 2, "both rings are drawn: {drawn}");
    assert!(
        (drawn["cut_mm"].as_f64().unwrap() - 120.0).abs() < 0.05,
        "{drawn}"
    );
}

#[test]
fn blade_setting_of_the_step_wins() {
    let d = dirs();
    let mut s = session(&d);
    place(&mut s, "a", SQUARE, 10.0, 10.0);
    run(
        &mut s,
        "job.set_material",
        json!({ "id": "cardstock-light" }),
    );
    let job = frozen(&s, None);
    assert_eq!(
        job.steps[0].tool,
        ToolLine::Blade {
            setting: Some("3".into()),
            name: None,
        }
    );
    let first = s.doc().document.job.steps[0].id.0;
    run(
        &mut s,
        "steps.set",
        json!({ "id": first, "blade_setting": 6 }),
    );
    let job = frozen(&s, None);
    assert_eq!(
        job.steps[0].tool,
        ToolLine::Blade {
            setting: Some("6".into()),
            name: None,
        }
    );
}

#[test]
fn cut_selected_uses_the_steps_of_the_selection() {
    let d = dirs();
    let mut s = session(&d);
    let a = place(&mut s, "a", SQUARE, 10.0, 10.0);
    let b = place(&mut s, "b", SQUARE, 40.0, 10.0);
    let c = place(&mut s, "c", SQUARE, 70.0, 10.0);
    let a2 = place(&mut s, "a2", SQUARE, 100.0, 10.0);
    let two = add_step(&mut s, "blade");
    set_step(&mut s, &[b], two);
    let three = add_step(&mut s, "blade");
    set_step(&mut s, &[c], three);

    let job = frozen(&s, Some(&[a, c]));
    let names: Vec<&str> = job.steps.iter().map(|f| f.step.name.as_str()).collect();
    assert_eq!(names, ["Step 1", "Step 3"]);
    assert_eq!(objects_of(&job.steps[0]), BTreeSet::from([a]), "not a2");
    assert_eq!(objects_of(&job.steps[1]), BTreeSet::from([c]));

    let job = frozen(&s, Some(&[b]));
    assert_eq!(job.steps.len(), 1);
    assert_eq!(job.steps[0].step.id, StepId(two as u32));
    assert_eq!(objects_of(&job.steps[0]), BTreeSet::from([b]));

    let whole = frozen(&s, None);
    assert_eq!(objects_of(&whole.steps[0]), BTreeSet::from([a, a2]));
}

fn preset(id: &str, name: &str) -> PresetInfo {
    PresetInfo {
        id: id.into(),
        name: name.into(),
        system: true,
        inherits: None,
        simulator: false,
        developer: false,
        import_hint: None,
    }
}

#[test]
fn export_layers_hold_only_their_step() {
    let config = tempfile::tempdir().unwrap();
    let out = tempfile::tempdir().unwrap();
    let mut m = Machines::seeded(Some(out.path().to_path_buf()));
    let cricut = m.add(&preset("cricut-design-space-svg", "Cricut"), true);
    m.list.iter_mut().find(|m| m.id == cricut).unwrap().save_to =
        Some(SaveTo::Remember(Some(out.path().to_path_buf())));
    m.save(config.path()).unwrap();
    let profiles = ProfileStore::load(config.path()).unwrap();
    let mut s = Session::new(
        profiles,
        Preferences::default(),
        false,
        config.path().to_path_buf(),
    );
    place(&mut s, "a", SQUARE, 10.0, 10.0);
    let b = place(&mut s, "b", SQUARE, 60.0, 10.0);
    let two = add_step(&mut s, "pen");
    set_step(&mut s, &[b], two);
    let job = freeze(&s, s.doc().id(), &machine(&s, "Cricut"), None, None).unwrap();
    let Payload::Export(svg) = &job.steps[0].payload else {
        panic!("not an export");
    };
    let svg = String::from_utf8(svg.clone()).unwrap();
    let layers: Vec<&str> = svg.split("<g id=").skip(1).collect();
    assert_eq!(layers.len(), 2, "{svg}");
    assert!(layers[0].starts_with("\"1 Step 1\""), "{svg}");
    assert!(layers[1].starts_with("\"2 Step 2\""), "{svg}");
    for layer in layers {
        assert_eq!(layer.matches("<path").count(), 1, "one square each: {svg}");
    }
}

#[test]
fn new_pen_step_starts_at_force_10_speed_5() {
    let d = dirs();
    let mut s = session(&d);
    let pen = run(&mut s, "steps.add", json!({ "tool": "pen" }));
    assert_eq!(
        (pen["force"].clone(), pen["speed"].clone()),
        (json!(10), json!(5)),
        "{pen}"
    );

    // A blade step without overrides that becomes a pen.
    let blade = add_step(&mut s, "blade");
    let row = run(&mut s, "steps.set", json!({ "id": blade, "tool": "pen" }));
    assert_eq!(
        (row["force"].clone(), row["speed"].clone()),
        (json!(10), json!(5)),
        "{row}"
    );

    // So does one with a force typed for the blade.
    let own = add_step(&mut s, "blade");
    run(&mut s, "steps.set", json!({ "id": own, "force": 20 }));
    let row = run(&mut s, "steps.set", json!({ "id": own, "tool": "pen" }));
    assert_eq!(
        (row["force"].clone(), row["speed"].clone()),
        (json!(10), json!(5)),
        "{row}"
    );
}

#[test]
fn preview_takes_a_step() {
    let d = dirs();
    let mut s = session(&d);
    let a = place(&mut s, "a", SQUARE, 10.0, 10.0);
    let b = place(&mut s, "b", SQUARE, 60.0, 10.0);
    let first = s.doc().document.job.steps[0].id.0;
    let two = add_step(&mut s, "blade");
    set_step(&mut s, &[b], two);

    // The active step by default.
    let p = run(&mut s, "job.preview", json!({}));
    assert_eq!(p["step"], first, "{p}");
    assert_eq!(listed(&p), BTreeSet::from([a]));
    assert!(p["estimate_s"].as_f64().unwrap() > 0.0, "{p}");

    let p = run(&mut s, "job.preview", json!({ "step": two }));
    assert_eq!(p["step"], two, "{p}");
    assert_eq!(listed(&p), BTreeSet::from([b]));

    run(&mut s, "steps.show", json!({ "id": two, "active": true }));
    let p = run(&mut s, "job.preview", json!({}));
    assert_eq!(p["step"], two, "{p}");

    // The simulation too.
    let sim = run(&mut s, "job.simulate", json!({ "step": first }));
    assert_eq!(sim["step"], first, "{sim}");
    let refused = s.execute("job.preview", json!({ "step": 99 }), Origin::User);
    assert!(refused.is_err());
}

#[test]
fn jobs_get_lists_estimates_per_step_and_in_total() {
    let d = dirs();
    let mut s = session(&d);
    place(&mut s, "a", SQUARE, 10.0, 10.0);
    let b = place(&mut s, "b", BIG, 60.0, 10.0);
    let two = add_step(&mut s, "blade");
    set_step(&mut s, &[b], two);
    let reply = run(&mut s, "job.send", json!({}));
    let job = run(&mut s, "jobs.get", json!({ "id": reply["job_id"] }));
    let steps = job["steps"].as_array().unwrap();
    let each: Vec<f64> = steps
        .iter()
        .map(|st| st["estimate_s"].as_f64().unwrap_or_else(|| panic!("{job}")))
        .collect();
    assert_eq!(each.len(), 2);
    assert!(each.iter().all(|e| *e > 0.0), "{job}");
    let total = job["estimate_s"].as_f64().unwrap();
    assert!((total - each.iter().sum::<f64>()).abs() < 1e-9, "{job}");
}

#[test]
fn a_pen_step_on_a_host_plotter_draws_the_tip_path() {
    let d = dirs();
    let plotters = d.config.path().join("plotters");
    std::fs::create_dir_all(&plotters).unwrap();
    std::fs::write(
        plotters.join("host.toml"),
        "id = \"host\"\nname = \"host\"\ninherits = \"file-output-gpgl-cameo2\"\nknife_compensation = { Host = { offset_mm = 0.25, pivot_threshold_deg = 0.0 } }\n",
    )
    .unwrap();
    let mut s = session(&d);
    run(&mut s, "job.set_plotter", json!({ "id": "host" }));
    place(&mut s, "a", SQUARE, 10.0, 10.0);
    let b = place(&mut s, "b", SQUARE, 60.0, 10.0);
    let pen = add_step(&mut s, "pen");
    set_step(&mut s, &[b], pen);
    let first = s.doc().document.job.steps[0].id.0;
    let blade = run(&mut s, "job.preview", json!({ "step": first }));
    assert!(
        commands(&blade).iter().any(|c| c == "FC0"),
        "host sends FC0"
    );
    let drawn = run(&mut s, "job.preview", json!({ "step": pen }));
    assert!(commands(&drawn).iter().any(|c| c == "FC0"), "{drawn}");
    assert!(
        (drawn["cut_mm"].as_f64().unwrap() - 80.0).abs() < 0.05,
        "{drawn}"
    );
    assert!(blade["cut_mm"].as_f64().unwrap() > 80.4, "{blade}");
    let sim = run(&mut s, "job.simulate", json!({ "step": pen }));
    assert_eq!(sim["step"], pen, "{sim}");
}

#[test]
fn a_pen_step_is_simulated_as_a_pen() {
    for host in [true, false] {
        let d = dirs();
        if host {
            let plotters = d.config.path().join("plotters");
            std::fs::create_dir_all(&plotters).unwrap();
            std::fs::write(
                plotters.join("host.toml"),
                "id = \"host\"\nname = \"host\"\ninherits = \"file-output-gpgl-cameo2\"\nblade_offset_mm = 0.3\nknife_compensation = { Host = { offset_mm = 0.3, pivot_threshold_deg = 0.0 } }\n",
            )
            .unwrap();
        }
        let mut s = session(&d);
        if host {
            run(&mut s, "job.set_plotter", json!({ "id": "host" }));
        }
        place(&mut s, "a", SQUARE, 10.0, 10.0);
        let b = place(&mut s, "b", SQUARE, 60.0, 10.0);
        let pen = add_step(&mut s, "pen");
        set_step(&mut s, &[b], pen);
        let sim = run(&mut s, "job.simulate", json!({ "step": pen }));
        // A pen draws where the head is: no blade trails behind it.
        assert_eq!(sim["mode"], "pen", "host {host}: {sim}");
        assert_eq!(sim["simulated"], true, "host {host}: {sim}");
        assert_eq!(sim["grade"], "good", "host {host}: {sim}");
        let corner = sim["metrics"]["max_corner_deviation_mm"].as_f64().unwrap();
        assert!(corner < 0.05, "host {host}: {sim}");
        assert!(
            !sim["warnings"]
                .to_string()
                .contains("no knife compensation"),
            "host {host}: {sim}"
        );
    }
}

#[test]
fn a_step_with_nothing_to_cut_is_left_out() {
    let d = dirs();
    let mut s = session(&d);
    let a = place(&mut s, "a", SQUARE, 10.0, 10.0);
    let hidden = place(&mut s, "hidden", SQUARE, 60.0, 10.0);
    let two = add_step(&mut s, "blade");
    set_step(&mut s, &[hidden], two);
    run(
        &mut s,
        "object.set_visible",
        json!({ "ids": [hidden], "visible": false }),
    );
    let o = place(&mut s, "o", O_RING, 50.0, 50.0);
    let bridge = run(
        &mut s,
        "object.add_bridge",
        json!({ "points_mm": [[45.0, 60.0], [75.0, 60.0]], "width_mm": 2.0 }),
    )["id"]
        .as_u64()
        .unwrap();
    let three = add_step(&mut s, "blade");
    set_step(&mut s, &[bridge], three);
    let job = frozen(&s, None);
    let names: Vec<&str> = job.steps.iter().map(|f| f.step.name.as_str()).collect();
    assert_eq!(
        names,
        ["Step 1"],
        "only hidden objects or a bridge: nothing to cut"
    );
    assert_eq!(objects_of(&job.steps[0]), BTreeSet::from([a, o]));
}

#[test]
fn a_pen_draws_each_line_once_whatever_the_passes() {
    let d = dirs();
    // An own paper that starts at two passes.
    common::own_type(
        d.config.path(),
        "copy-paper",
        "own-twice-0001",
        "Twice",
        |t| {
            t.replace("passes = 1", "passes = 2").replace(
                "reverse_alternate_passes = false",
                "reverse_alternate_passes = true",
            )
        },
    );
    let mut s = session(&d);
    run(
        &mut s,
        "job.set_material",
        json!({ "id": "own-twice-0001" }),
    );
    let first = s.doc().document.job.steps[0].id.0;
    run(&mut s, "steps.set", json!({ "id": first, "passes": 2 }));
    place(&mut s, "a", SQUARE, 10.0, 10.0);
    let b = place(&mut s, "b", SQUARE, 60.0, 10.0);
    let row = run(&mut s, "steps.add", json!({ "tool": "pen" }));
    assert_eq!(
        row["passes"],
        Value::Null,
        "the passes override is not taken over: {row}"
    );
    let pen = row["id"].as_u64().unwrap();
    set_step(&mut s, &[b], pen);
    let blade = run(&mut s, "job.preview", json!({ "step": first }));
    assert_eq!(blade["settings"]["passes"], 2, "{blade}");
    let drawn = run(&mut s, "job.preview", json!({ "step": pen }));
    assert_eq!(drawn["settings"]["passes"], 1, "{drawn}");
    assert!(
        (drawn["cut_mm"].as_f64().unwrap() - 80.0).abs() < 0.05,
        "{drawn}"
    );
    // Even with its own passes override.
    run(&mut s, "steps.set", json!({ "id": pen, "passes": 3 }));
    let drawn = run(&mut s, "job.preview", json!({ "step": pen }));
    assert!(
        (drawn["cut_mm"].as_f64().unwrap() - 80.0).abs() < 0.05,
        "{drawn}"
    );
    let job = frozen(&s, None);
    assert_eq!(job.steps[1].passes, 1);
}

/// One non-zero path whose inner ring runs the same way: painted solid,
/// so its outline is the outer ring only.
const SAME_WAY: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="20mm" height="20mm" viewBox="0 0 20 20"><path d="M0 0H20V20H0Z M5 5H15V15H5Z"/></svg>"#;

#[test]
fn a_pen_ignores_cut_modes_and_bridges() {
    let d = dirs();
    let mut s = session(&d);
    // Something for the first step.
    place(&mut s, "a", SQUARE, 200.0, 200.0);
    let pen = add_step(&mut s, "pen");
    run(&mut s, "steps.show", json!({ "id": pen, "active": true }));
    // A solid shape whose outline leaves out its inner ring.
    let solid = place(&mut s, "solid", SAME_WAY, 10.0, 10.0);
    // A shape in Visible outline under a bigger one.
    let back = place(&mut s, "back", SQUARE, 60.0, 10.0);
    run(
        &mut s,
        "object.set_cut_options",
        json!({ "ids": [back], "mode": "visible_outline" }),
    );
    let front = place(&mut s, "front", BIG, 55.0, 5.0);
    // An O with a bridge across it.
    let o = place(&mut s, "o", O_RING, 50.0, 50.0);
    run(
        &mut s,
        "object.set_keep",
        json!({ "ids": [o], "keep": "stencil" }),
    );
    run(
        &mut s,
        "object.add_bridge",
        json!({ "points_mm": [[45.0, 60.0], [75.0, 60.0]], "width_mm": 2.0 }),
    );
    for id in [solid, back, front, o] {
        assert_eq!(
            s.doc().document.get(ObjectId(id)).unwrap().step,
            StepId(pen as u32)
        );
    }
    let drawn = run(&mut s, "job.preview", json!({ "step": pen }));
    let paths = |id: u64| {
        drawn["listing"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|l| {
                l["command"].as_str().unwrap_or("").starts_with('M')
                    && l["note"]
                        .as_str()
                        .unwrap_or("")
                        .starts_with(&format!("object {id} "))
            })
            .count()
    };
    assert_eq!(paths(solid), 2, "both rings of the solid shape: {drawn}");
    assert_eq!(paths(back), 1, "the covered square is drawn: {drawn}");
    assert_eq!(paths(front), 1, "{drawn}");
    assert_eq!(paths(o), 2, "the O keeps both whole rings: {drawn}");
    // 80 + 40 + 80 + 120 mm of squares and the O's two circles.
    let circles = std::f64::consts::PI * (20.0 + 12.0);
    let want = 80.0 + 40.0 + 80.0 + 120.0 + circles;
    assert!(
        (drawn["cut_mm"].as_f64().unwrap() - want).abs() < 0.5,
        "{want}: {drawn}"
    );
}

const SIM: &str = "simulator:silhouette-cameo-2";

#[test]
fn the_simulator_plays_every_step_with_the_check_between() {
    let d = dirs();
    let mut s = session(&d);
    run(&mut s, "job.set_plotter", json!({ "id": SIM }));
    place(&mut s, "a", SQUARE, 10.0, 10.0);
    let b = place(&mut s, "b", SQUARE, 60.0, 10.0);
    let two = add_step(&mut s, "pen");
    set_step(&mut s, &[b], two);
    let reply = run(&mut s, "job.send", json!({}));
    let id = reply["job_id"].clone();
    assert!(id.is_u64(), "{reply}");
    let view = |s: &mut Session| run(s, "jobs.get", json!({ "id": id }));
    let names: Vec<String> = view(&mut s)["steps"]
        .as_array()
        .unwrap()
        .iter()
        .map(|st| st["name"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(names, ["Step 1", "Step 2"]);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    let mut seen_check = false;
    loop {
        let v = view(&mut s);
        match v["state"].as_str().unwrap() {
            "waiting" => {
                let check = &v["check"];
                if check["step_index"] == 1 {
                    assert_eq!(check["reason"]["kind"], "next_step", "{v}");
                    assert_eq!(check["step_name"], "Step 2", "{v}");
                    assert_eq!(check["tool"]["kind"], "pen", "{v}");
                    seen_check = true;
                }
                s.jobs
                    .start(
                        flatcraft_engine::jobs::JobId(id.as_u64().unwrap()),
                        Origin::User,
                        false,
                    )
                    .unwrap();
            }
            "done" => break,
            "failed" | "stopped" | "cancelled" => panic!("{v}"),
            _ => {}
        }
        assert!(std::time::Instant::now() < deadline, "{v}");
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(seen_check, "the pause card comes before step 2");
    let v = view(&mut s);
    for st in v["steps"].as_array().unwrap() {
        assert_eq!(st["state"], "done", "{v}");
    }
}

#[test]
fn an_agent_plays_a_simulated_job_on_without_the_preference() {
    let d = dirs();
    let mut s = session(&d);
    assert!(!s.prefs.allow_agent_cuts);
    run(&mut s, "job.set_plotter", json!({ "id": SIM }));
    place(&mut s, "a", SQUARE, 10.0, 10.0);
    let b = place(&mut s, "b", SQUARE, 60.0, 10.0);
    let two = add_step(&mut s, "pen");
    set_step(&mut s, &[b], two);
    let id = s.execute("job.send", json!({}), Origin::Agent).unwrap()["job_id"].clone();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        let v = run(&mut s, "jobs.get", json!({ "id": id }));
        match v["state"].as_str().unwrap() {
            "waiting" => {
                assert_eq!(v["check"]["step_index"], 1, "{v}");
                s.execute("jobs.start", json!({ "id": id }), Origin::Agent)
                    .unwrap_or_else(|e| panic!("nothing is cut: {e}"));
            }
            "done" => break,
            "failed" | "stopped" | "cancelled" => panic!("{v}"),
            _ => {}
        }
        assert!(std::time::Instant::now() < deadline, "{v}");
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}
