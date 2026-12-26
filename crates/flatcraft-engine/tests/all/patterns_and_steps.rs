//! The tool cards' commands: object.circular_copies, object.duplicate
//! with a count and object.copies with its own gaps per axis.

use std::path::Path;

use flatcraft_core::document::ObjectId;
use flatcraft_device::ProfileStore;
use flatcraft_engine::commands::placed_bounds;
use flatcraft_engine::prefs::Preferences;
use flatcraft_engine::session::{CommandError, Origin, Session};
use kurbo::Point;
use serde_json::{Value, json};

fn session(dir: &Path) -> Session {
    let profiles = ProfileStore::load(dir).unwrap();
    flatcraft_engine::machines::Machines::seeded(Some(dir.join("output")))
        .save(dir)
        .unwrap();
    let prefs = Preferences::default();
    Session::new(profiles, prefs, false, dir.to_path_buf())
}

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, params, Origin::User)
        .unwrap_or_else(|e| panic!("{id} failed: {e}"))
}

/// A 10 x 20 mm rectangle, moved so its centre is at `at`.
fn rect_at(s: &mut Session, at: Point) -> u64 {
    let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="10mm" height="20mm" viewBox="0 0 10 20"><rect x="0" y="0" width="10" height="20"/></svg>"#;
    let id = run(s, "object.import_svg", json!({ "svg": svg, "name": "r" }))["id"]
        .as_u64()
        .unwrap();
    run(
        s,
        "object.move",
        json!({ "ids": [id], "center_mm": [at.x, at.y] }),
    );
    id
}

fn ids(v: &Value) -> Vec<u64> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|x| x.as_u64().unwrap())
        .collect()
}

fn centre(s: &Session, id: u64) -> Point {
    s.doc()
        .document
        .get(ObjectId(id))
        .unwrap()
        .transform
        .center_mm
}

fn rotation(s: &Session, id: u64) -> f64 {
    s.doc()
        .document
        .get(ObjectId(id))
        .unwrap()
        .transform
        .rotation_deg
}

fn close(a: Point, b: Point) -> bool {
    (a - b).hypot() < 1e-9
}

#[test]
fn four_around_a_full_turn_in_one_undo_step() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(dir.path());
    let id = rect_at(&mut s, Point::new(110.0, 100.0));
    let undo = s.doc().undo.undo_len();
    let r = run(
        &mut s,
        "object.circular_copies",
        json!({ "ids": [id], "count": 4, "center_mm": [100.0, 100.0] }),
    );
    assert_eq!(s.doc().undo.undo_len(), undo + 1);
    let new = ids(&r["ids"]);
    assert_eq!(new.len(), 3);
    let want = [
        (Point::new(100.0, 110.0), 90.0),
        (Point::new(90.0, 100.0), 180.0),
        (Point::new(100.0, 90.0), 270.0),
    ];
    for (n, (p, a)) in new.iter().zip(want) {
        assert!(close(centre(&s, *n), p), "{n}: {:?}", centre(&s, *n));
        assert_eq!(rotation(&s, *n), a);
    }
    assert_eq!(r["center_mm"], json!([100.0, 100.0]));
    let sel: Vec<u64> = s.doc().selection.iter().map(|i| i.0).collect();
    assert_eq!(sel, new, "the copies become the selection");
    // A copy at 90 degrees has the original's box, turned.
    let size = |id: u64| {
        placed_bounds(
            s.doc().document.get(ObjectId(id)).unwrap(),
            Default::default(),
        )
        .unwrap()
    };
    let (o, c) = (size(id), size(new[0]));
    assert!((o.width() - c.height()).abs() < 1e-6 && (o.height() - c.width()).abs() < 1e-6);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc().document.objects.len(), 1);
}

#[test]
fn three_over_a_half_turn_without_turning_the_copies() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(dir.path());
    let id = rect_at(&mut s, Point::new(60.0, 50.0));
    let r = run(
        &mut s,
        "object.circular_copies",
        json!({
            "ids": [id],
            "count": 3,
            "total_deg": 180.0,
            "center_mm": [50.0, 50.0],
            "rotate_copies": false,
        }),
    );
    let new = ids(&r["ids"]);
    assert!(close(centre(&s, new[0]), Point::new(50.0, 60.0)));
    assert!(close(centre(&s, new[1]), Point::new(40.0, 50.0)));
    assert!(new.iter().all(|n| rotation(&s, *n) == 0.0));
}

#[test]
fn the_default_centre_is_the_centre_of_the_common_box() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(dir.path());
    let a = rect_at(&mut s, Point::new(50.0, 50.0));
    let b = rect_at(&mut s, Point::new(90.0, 50.0));
    run(&mut s, "object.select", json!({ "ids": [a, b] }));
    let r = run(&mut s, "object.circular_copies", json!({ "count": 2 }));
    assert_eq!(r["center_mm"], json!([70.0, 50.0]));
    // Half a turn about (70, 50) swaps the two places.
    let new = ids(&r["ids"]);
    assert_eq!(new.len(), 2);
    assert!(close(centre(&s, new[0]), Point::new(90.0, 50.0)));
    assert!(close(centre(&s, new[1]), Point::new(50.0, 50.0)));
}

#[test]
fn linked_circular_copies_follow_the_copies_rules() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(dir.path());
    let a = rect_at(&mut s, Point::new(60.0, 50.0));
    let r = run(
        &mut s,
        "object.circular_copies",
        json!({ "ids": [a], "count": 3, "center_mm": [50.0, 50.0], "linked": true }),
    );
    let new = ids(&r["ids"]);
    let doc = &s.doc().document;
    let g = doc.get(ObjectId(a)).unwrap().link_group;
    assert!(g.is_some());
    assert!(
        new.iter()
            .all(|n| doc.get(ObjectId(*n)).unwrap().link_group == g)
    );
    assert!(doc.link_groups_agree());
    // Shared: the scale follows; own: the rotation stays.
    run(&mut s, "object.scale", json!({ "ids": [a], "factor": 2.0 }));
    let o = s.doc().document.get(ObjectId(new[1])).unwrap();
    assert_eq!(o.transform.scale_x, 2.0);
    assert_eq!(rotation(&s, new[1]), 240.0);
    // Without linked, a copy of a linked copy is independent.
    let r = run(
        &mut s,
        "object.circular_copies",
        json!({ "ids": [new[0]], "count": 2 }),
    );
    let lone = ids(&r["ids"])[0];
    assert_eq!(
        s.doc().document.get(ObjectId(lone)).unwrap().link_group,
        None
    );
}

#[test]
fn circular_copies_outside_the_area_are_listed() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(dir.path());
    let a = rect_at(&mut s, Point::new(30.0, 30.0));
    let r = run(
        &mut s,
        "object.circular_copies",
        json!({ "ids": [a], "count": 2, "center_mm": [20.0, 20.0] }),
    );
    // Half a turn about (20, 20) puts it at (10, 10): off the cutting area
    // of an uncalibrated mat (5 mm inset) by its own half size.
    let new = ids(&r["ids"]);
    assert_eq!(ids(&r["outside_area"]), new);
    assert_eq!(r["warnings"].as_array().unwrap().len(), 1);
    // A hidden original's copies are not counted.
    run(&mut s, "edit.undo", json!({}));
    run(
        &mut s,
        "object.set_visible",
        json!({ "ids": [a], "visible": false }),
    );
    let r = run(
        &mut s,
        "object.circular_copies",
        json!({ "ids": [a], "count": 2, "center_mm": [20.0, 20.0] }),
    );
    assert!(ids(&r["outside_area"]).is_empty());
}

#[test]
fn bad_circular_params_change_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(dir.path());
    let a = rect_at(&mut s, Point::new(60.0, 50.0));
    let revision = s.doc().revision();
    for p in [
        json!({ "ids": [a], "count": 1 }),
        json!({ "ids": [a], "count": 502 }),
        json!({ "ids": [a], "count": 3, "total_deg": 0.0 }),
        json!({ "ids": [a], "count": 3, "total_deg": 400.0 }),
        json!({ "ids": [a], "count": 3, "rows": 2 }),
    ] {
        let e = s
            .execute("object.circular_copies", p.clone(), Origin::User)
            .unwrap_err();
        assert!(matches!(e, CommandError::InvalidParams(_)), "{p}: {e:?}");
    }
    // A centre past the schema's range is refused before the command
    // runs.
    let e = s
        .execute(
            "object.circular_copies",
            json!({ "ids": [a], "count": 3, "center_mm": [5.0e7, 0.0] }),
            Origin::User,
        )
        .unwrap_err();
    assert!(matches!(e, CommandError::InvalidParams(_)), "{e:?}");
    assert_eq!(s.doc().revision(), revision);
    assert_eq!(s.doc().document.objects.len(), 1);
}

/// In-range values can still put a copy past 1 km: the object near
/// (999 m, 999 m) and the circle about the mat's 0,0. Refused whole.
#[test]
fn a_circular_copy_past_1_km_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(dir.path());
    let a = rect_at(&mut s, Point::new(999_000.0, 999_000.0));
    let revision = s.doc().revision();
    let e = s
        .execute(
            "object.circular_copies",
            json!({ "ids": [a], "count": 8, "center_mm": [0.0, 0.0] }),
            Origin::User,
        )
        .unwrap_err();
    assert!(matches!(e, CommandError::Refused(_)), "{e:?}");
    assert!(e.to_string().contains("1 km"), "{e}");
    assert_eq!(s.doc().revision(), revision);
    assert_eq!(s.doc().document.objects.len(), 1);
}

#[test]
fn an_agent_makes_circular_copies() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(dir.path());
    let a = rect_at(&mut s, Point::new(110.0, 100.0));
    let r = s
        .execute(
            "object.circular_copies",
            json!({ "ids": [a], "count": 6, "center_mm": [100.0, 100.0] }),
            Origin::Agent,
        )
        .unwrap();
    assert_eq!(ids(&r["ids"]).len(), 5);
    assert_eq!(s.doc().document.objects.len(), 6);
    let schema = serde_json::to_value(
        flatcraft_engine::registry::get("object.circular_copies")
            .unwrap()
            .params_schema(),
    )
    .unwrap();
    assert_eq!(schema["required"], json!(["count"]));
}

#[test]
fn duplicate_with_a_count_steps_the_copies() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(dir.path());
    let a = rect_at(&mut s, Point::new(50.0, 50.0));
    let b = rect_at(&mut s, Point::new(80.0, 50.0));
    let undo = s.doc().undo.undo_len();
    let r = run(
        &mut s,
        "object.duplicate",
        json!({ "ids": [a, b], "offset_mm": [0.0, 25.0], "count": 3 }),
    );
    assert_eq!(s.doc().undo.undo_len(), undo + 1);
    let new = ids(&r["ids"]);
    assert_eq!(new.len(), 6);
    assert!(close(centre(&s, new[0]), Point::new(50.0, 75.0)));
    assert!(close(centre(&s, new[1]), Point::new(80.0, 75.0)));
    assert!(close(centre(&s, new[5]), Point::new(80.0, 125.0)));
    for p in [
        json!({ "ids": [a], "count": 0 }),
        json!({ "ids": [a, b], "count": 251 }),
    ] {
        assert!(s.execute("object.duplicate", p, Origin::User).is_err());
    }
}

#[test]
fn copies_take_a_gap_per_axis() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(dir.path());
    let a = rect_at(&mut s, Point::new(50.0, 50.0));
    let r = run(
        &mut s,
        "object.copies",
        json!({
            "id": a,
            "count": 3,
            "layout": { "grid": { "columns": 2 } },
            "gap_x_mm": 1.0,
            "gap_y_mm": 3.0,
        }),
    );
    let new = ids(&r["ids"]);
    // Laid out by the cut bounds of the original.
    let b = placed_bounds(
        s.doc().document.get(ObjectId(a)).unwrap(),
        Default::default(),
    )
    .unwrap();
    let (x, y) = (50.0 + b.width() + 1.0, 50.0 + b.height() + 3.0);
    assert!(close(centre(&s, new[0]), Point::new(x, 50.0)));
    assert!(close(centre(&s, new[1]), Point::new(50.0, y)));
    assert!(close(centre(&s, new[2]), Point::new(x, y)));
    let e = s
        .execute(
            "object.copies",
            json!({ "id": a, "count": 1, "gap_y_mm": -1.0 }),
            Origin::User,
        )
        .unwrap_err();
    assert!(matches!(e, CommandError::InvalidParams(_)));
}

// ---------------------------------------------------------------- the force ladder

mod ladder {
    use flatcraft_core::document::{ObjectId, StepId};
    use flatcraft_device::{PresetInfo, ProfileStore};
    use flatcraft_engine::jobs::check::{
        LADDER_EXPORT_LINE, build, hand_actions, setup_after, starts_by_itself,
    };
    use flatcraft_engine::jobs::{CheckReason, FrozenJob, FrozenStep, Payload, Setup, freeze};
    use flatcraft_engine::machines::{Machine, Machines, SaveTo};
    use flatcraft_engine::prefs::Preferences;
    use flatcraft_engine::session::{CommandError, Session};
    use serde_json::json;

    use super::{run, session};

    const FORCES: [u8; 5] = [12, 14, 16, 18, 20];

    /// A pattern holding `tests`, with the ladder 12, 14, 16, 18, 20.
    fn pattern(s: &mut Session, tests: &[&str]) -> u64 {
        let id = run(s, "tools.test_patterns", json!({ "tests": tests }))["id"]
            .as_u64()
            .unwrap();
        run(
            s,
            "object.set_test_pattern",
            json!({ "id": id, "ladder": { "start_force": 12, "step": 2, "count": 5 } }),
        );
        id
    }

    fn machine(s: &Session, name: &str) -> Machine {
        s.machines
            .list
            .iter()
            .find(|m| m.name == name)
            .unwrap_or_else(|| panic!("no machine {name}"))
            .clone()
    }

    fn frozen(s: &Session) -> FrozenJob {
        freeze(s, s.doc().id(), &machine(s, "File Output"), None, None)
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

    fn has(bytes: &[u8], what: &[u8]) -> bool {
        bytes.windows(what.len()).any(|w| w == what)
    }

    /// How many cut toolpaths the built step has.
    fn cut_paths(step: &FrozenStep) -> usize {
        step.result.as_ref().unwrap().plan.toolpaths.len()
    }

    /// How many paths of the pattern `id` belong to the ladder square of
    /// `force` and its digits.
    fn ladder_paths(s: &Session, id: u64, force: u8) -> usize {
        let square = format!("flatcraft-sheet-10-ladder-{force}");
        let value = format!("{square}-value");
        s.doc()
            .document
            .get(ObjectId(id))
            .unwrap()
            .geometry
            .iter()
            .filter(|p| {
                p.label
                    .as_deref()
                    .is_some_and(|l| l == square || l == value)
            })
            .map(rings)
            .sum()
    }

    /// How many rings (subpaths) a path has: each is cut on its own.
    fn rings(p: &flatcraft_core::geometry::CutPath) -> usize {
        p.path
            .elements()
            .iter()
            .filter(|e| matches!(e, kurbo::PathEl::MoveTo(_)))
            .count()
    }

    fn names(job: &FrozenJob) -> Vec<String> {
        job.steps.iter().map(|f| f.step.name.clone()).collect()
    }

    #[test]
    fn ladder_adds_one_run_per_force() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = session(dir.path());
        let id = pattern(&mut s, &["peel", "force_ladder"]);
        let job = frozen(&s);
        let mut want = vec!["Step 1".to_string()];
        want.extend(FORCES.iter().map(|f| format!("Force ladder {f}")));
        assert_eq!(names(&job), want);
        // The peel test stays in its step, at the step's force.
        let material_force = job.steps[0].force;
        assert!(has(
            &bytes(&job.steps[0]),
            format!("FX{material_force}\x03").as_bytes()
        ));
        let peel = s
            .doc()
            .document
            .get(ObjectId(id))
            .unwrap()
            .geometry
            .iter()
            .filter(|p| {
                p.label
                    .as_deref()
                    .is_some_and(|l| l.starts_with("flatcraft-sheet-1-"))
            })
            .map(rings)
            .sum::<usize>();
        assert_eq!(
            cut_paths(&job.steps[0]),
            peel,
            "the ladder is not in its step"
        );
        for (run, force) in job.steps[1..].iter().zip(FORCES) {
            assert_eq!(run.force, force);
            assert_eq!(run.step.force, Some(force));
            assert_eq!(run.step.id, StepId(1), "the run follows its step");
            assert!(!run.step.pause_before);
            assert!(run.step.note.is_empty());
            let b = bytes(run);
            assert!(has(&b, format!("FX{force}\x03").as_bytes()), "{force}");
            assert!(b.ends_with(b"H\x03"), "every run ends with H");
            assert_eq!(
                cut_paths(run),
                ladder_paths(&s, id, force),
                "only the square of {force} and its digits"
            );
        }
        assert!(bytes(&job.steps[0]).ends_with(b"H\x03"));
    }

    #[test]
    fn ladder_runs_start_without_pause() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = session(dir.path());
        pattern(&mut s, &["peel", "force_ladder"]);
        // The person takes the mat out after the step: the runs between
        // still keep it in, and the last one takes over the step's choice.
        run(
            &mut s,
            "steps.set",
            json!({ "id": 1, "mat_stays_loaded": false }),
        );
        let job = frozen(&s);
        assert_eq!(job.steps.len(), 6);
        for i in 1..job.steps.len() {
            assert!(starts_by_itself(&job, i), "run {i}");
            assert!(hand_actions(&setup_after(&job, i - 1), &job, i).is_empty());
        }
        assert!(job.steps[..5].iter().all(|f| f.step.mat_stays_loaded));
        assert!(!job.steps[5].step.mat_stays_loaded);
        // The force is what FlatCraft changes on its own.
        let check = build(
            CheckReason::NextStep,
            &job,
            "File Output",
            true,
            2,
            &Setup::default(),
        );
        assert_eq!(check.step_name, "Force ladder 14");
        assert_eq!(check.force, 14);
        assert!(check.hand_actions.is_empty());
    }

    #[test]
    fn ladder_runs_come_before_the_next_step() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = session(dir.path());
        pattern(&mut s, &["peel", "force_ladder"]);
        let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="20mm" height="20mm" viewBox="0 0 20 20"><path d="M0 0H20V20H0Z"/></svg>"#;
        let other = run(
            &mut s,
            "object.import_svg",
            json!({ "svg": svg, "name": "sq" }),
        )["id"]
            .as_u64()
            .unwrap();
        run(
            &mut s,
            "object.move",
            json!({ "ids": [other], "x_mm": 200.0, "y_mm": 150.0 }),
        );
        let two = run(&mut s, "steps.add", json!({ "tool": "blade" }))["id"]
            .as_u64()
            .unwrap();
        run(
            &mut s,
            "object.set_step",
            json!({ "ids": [other], "step": two }),
        );
        let job = frozen(&s);
        let n = names(&job);
        assert_eq!(n.first().map(String::as_str), Some("Step 1"));
        assert_eq!(n.last().map(String::as_str), Some("Step 2"));
        assert_eq!(n.len(), 7, "{n:?}");
    }

    #[test]
    fn file_output_writes_a_file_per_run() {
        let dir = tempfile::tempdir().unwrap();
        // The File Output machine's folder.
        std::fs::create_dir_all(dir.path().join("output")).unwrap();
        let mut s = session(dir.path());
        pattern(&mut s, &["peel", "force_ladder"]);
        let reply = run(&mut s, "job.send", json!({ "name": "ladder" }));
        assert_eq!(reply["state"], "done", "{reply}");
        let files: Vec<&str> = reply["files"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|f| f.as_str())
            .collect();
        for (i, force) in FORCES.iter().enumerate() {
            let stem = format!("ladder-{}-Force_ladder_{force}.", i + 2);
            assert!(files.iter().any(|f| f.contains(&stem)), "{stem}: {files:?}");
        }
    }

    #[test]
    fn a_ladder_alone_runs_only_its_forces() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = session(dir.path());
        pattern(&mut s, &["force_ladder"]);
        let job = frozen(&s);
        let want: Vec<String> = FORCES.iter().map(|f| format!("Force ladder {f}")).collect();
        assert_eq!(names(&job), want);
        // A hidden step says so once, on its first run.
        run(&mut s, "steps.show", json!({ "id": 1, "hidden": true }));
        let job = frozen(&s);
        let hidden: Vec<bool> = job.steps.iter().map(|f| f.hidden).collect();
        assert_eq!(hidden, [true, false, false, false, false]);
    }

    #[test]
    fn a_pen_draws_the_ladder_as_it_is() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = session(dir.path());
        pattern(&mut s, &["peel", "force_ladder"]);
        let blade: usize = frozen(&s).steps.iter().map(cut_paths).sum();
        run(&mut s, "steps.set", json!({ "id": 1, "tool": "pen" }));
        let job = frozen(&s);
        assert_eq!(names(&job), ["Step 1"]);
        assert_eq!(cut_paths(&job.steps[0]), blade, "every line once");
    }

    #[test]
    fn a_ladder_past_the_plotters_force_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = session(dir.path());
        let id = pattern(&mut s, &["peel", "force_ladder"]);
        // A file can hold a ladder past the plotter's range.
        if let Some(p) = s
            .doc_mut()
            .document
            .objects
            .iter_mut()
            .find(|o| o.id == ObjectId(id))
            .and_then(|o| o.test_pattern.as_mut())
        {
            p.ladder.start_force = 30;
        }
        let e = freeze(&s, s.doc().id(), &machine(&s, "File Output"), None, None).unwrap_err();
        assert!(matches!(e, CommandError::Refused(_)), "{e:?}");
        assert!(e.to_string().contains("highest force is 33"), "{e}");
    }

    #[test]
    fn a_simulator_send_runs_the_ladder() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = session(dir.path());
        run(
            &mut s,
            "job.set_plotter",
            json!({ "id": "simulator:silhouette-cameo-2" }),
        );
        pattern(&mut s, &["peel", "force_ladder"]);
        let r = run(&mut s, "job.send", json!({}));
        let id = r["job_id"].as_u64().unwrap_or_else(|| panic!("{r}"));
        let job = run(&mut s, "jobs.get", json!({ "id": id }));
        assert_eq!(job["steps"].as_array().map(Vec::len), Some(6), "{job}");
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
    fn export_writes_a_layer_per_force() {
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
        pattern(&mut s, &["peel", "force_ladder"]);
        let job = freeze(&s, s.doc().id(), &machine(&s, "Cricut"), None, None).unwrap();
        let Payload::Export(svg) = &job.steps[0].payload else {
            panic!("not an export");
        };
        let svg = String::from_utf8(svg.clone()).unwrap();
        let layers: Vec<&str> = svg.split("<g id=").skip(1).collect();
        assert_eq!(layers.len(), 6, "{svg}");
        assert!(layers[0].starts_with("\"1 Step 1\""), "{svg}");
        for (i, force) in FORCES.iter().enumerate() {
            let name = format!("\"{} Force ladder {force}\"", i + 2);
            assert!(layers[i + 1].starts_with(&name), "{name}: {svg}");
        }
        // The start check says to set each layer's force there.
        assert_eq!(
            LADDER_EXPORT_LINE,
            "Design Space and Studio take the force per layer: set each Force ladder layer to the force in its name."
        );
        let check = build(
            CheckReason::Start,
            &job,
            "Cricut",
            true,
            0,
            &Setup::default(),
        );
        assert!(
            check.info.iter().any(|l| l == LADDER_EXPORT_LINE),
            "{:?}",
            check.info
        );
        // A knife machine has no such line.
        let file = frozen(&s);
        let check = build(
            CheckReason::Start,
            &file,
            "File Output",
            true,
            0,
            &Setup::default(),
        );
        assert!(!check.info.iter().any(|l| l == LADDER_EXPORT_LINE));
    }
}
