//! Host knife compensation through the engine: the profile mapping, the
//! one guarded emit path, the shared send and the job warnings.

use std::path::Path;

use flatcraft_device::gpgl::quantize::device_grid;
use flatcraft_device::gpgl::{check_safe, decode};
use flatcraft_device::{ProfileStore, gpgl::CutSettings};
use flatcraft_engine::job::{self, JobInput, PLAN_MISMATCH};
use flatcraft_engine::prefs::Preferences;
use flatcraft_engine::session::{CommandError, Origin, Session};
use flatcraft_path::{AppliedCompensation, ToolpathKind};
use flatcraft_sim::{SimSettings, measure_kept, simulate};
use serde_json::{Value, json};

struct Dirs {
    config: tempfile::TempDir,
    out: tempfile::TempDir,
}

fn dirs() -> Dirs {
    Dirs {
        config: tempfile::tempdir().unwrap(),
        out: tempfile::tempdir().unwrap(),
    }
}

fn session(d: &Dirs) -> Session {
    let profiles = ProfileStore::load(d.config.path()).unwrap();
    flatcraft_engine::machines::Machines::seeded(Some(d.out.path().to_path_buf()))
        .save(d.config.path())
        .unwrap();
    let prefs = Preferences::default();
    Session::new(profiles, prefs, false, d.config.path().to_path_buf())
}

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, params, Origin::User)
        .unwrap_or_else(|e| panic!("{id} failed: {e}"))
}

/// A user plotter preset `id` that inherits File Output, with `body`.
fn user_plotter(config: &Path, id: &str, body: &str) {
    let plotters = config.join("plotters");
    std::fs::create_dir_all(&plotters).unwrap();
    std::fs::write(
        plotters.join(format!("{id}.toml")),
        format!("id = \"{id}\"\nname = \"{id}\"\ninherits = \"file-output-gpgl-cameo2\"\n{body}"),
    )
    .unwrap();
}

/// Host compensation with offset `offset` and a blade of `blade` mm.
fn host_body(offset: f64, blade: f64) -> String {
    format!(
        "knife_compensation = {{ Host = {{ offset_mm = {offset:?}, pivot_threshold_deg = 0.0 }} }}\nblade_offset_mm = {blade:?}\n"
    )
}

/// A session on a user plotter `id` with host compensation.
fn host_session(d: &Dirs, id: &str, offset: f64, blade: f64, extra: &str) -> Session {
    user_plotter(
        d.config.path(),
        id,
        &format!("{}{extra}", host_body(offset, blade)),
    );
    let mut s = session(d);
    run(&mut s, "job.set_plotter", json!({ "id": id }));
    s
}

fn import(s: &mut Session, svg: &str, name: &str) -> u64 {
    run(s, "object.import_svg", json!({ "svg": svg, "name": name }))["id"]
        .as_u64()
        .unwrap()
}

const SQUARE: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="100mm" viewBox="0 0 100 100"><rect x="20" y="20" width="30" height="30"/></svg>"#;

/// The M and D points of `bytes`, one list per `M`, as (y, x) device units.
fn sent_paths(bytes: &[u8]) -> Vec<Vec<(i64, i64)>> {
    let mut paths: Vec<Vec<(i64, i64)>> = Vec::new();
    for c in decode(bytes) {
        let (head, rest) = c.raw.split_at(1);
        if head != "M" && head != "D" {
            continue;
        }
        let n: Vec<i64> = rest.split(',').map(|t| t.parse().unwrap()).collect();
        let pts = n.chunks(2).map(|p| (p[0], p[1]));
        if head == "M" {
            paths.push(pts.collect());
        } else {
            paths.last_mut().unwrap().extend(pts);
        }
    }
    paths
}

/// What the plotter should get for the planned runs of `result`: each run
/// rounded through the one device transform, neighbours merged, runs that
/// collapse to one point left out.
fn planned_paths(input: &JobInput, result: &job::JobResult) -> Vec<Vec<(i64, i64)>> {
    let media = input.plotter.media_or_first(&input.job.media_id).unwrap().0;
    let g = device_grid(&input.plotter, media);
    result
        .plan
        .toolpaths
        .iter()
        .flat_map(|t| t.runs())
        .map(|r| {
            let mut units: Vec<(i64, i64)> = r
                .points
                .iter()
                .map(|&q| {
                    let u = g.rounded_units(q);
                    (u.y as i64, u.x as i64)
                })
                .collect();
            units.dedup();
            units
        })
        .filter(|u| u.len() >= 2)
        .collect()
}

fn warnings(r: &Value) -> Vec<String> {
    r["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|w| w.as_str().unwrap().to_string())
        .collect()
}

#[test]
fn host_profile_job_sends_compensated_axis() {
    let d = dirs();
    let mut s = host_session(&d, "host", 0.3, 0.3, "");
    import(&mut s, SQUARE, "square");
    let input = JobInput::of(&s).unwrap();
    let result = job::build_input(&input).unwrap();
    assert_eq!(
        result.plan.compensation,
        AppliedCompensation::Host { offset_mm: 0.3 }
    );
    check_safe(&result.job.bytes).unwrap();
    let listing: Vec<&str> = result
        .job
        .listing
        .iter()
        .map(|l| l.command.as_str())
        .collect();
    assert!(listing.contains(&"FC0"), "{listing:?}");
    assert!(!listing.iter().any(|c| c.starts_with("FB") || *c == "TB72"));
    assert_eq!(listing.last(), Some(&"H"));

    // The first cut of the design: its tip starts at corner P0 heading t; the axis runs
    // 0.3 mm ahead of the tip, so the plotter is sent P0 + 0.3 t.
    let t = &result.plan.toolpaths[1];
    assert_eq!(t.kind, ToolpathKind::Cut);
    let p0 = t.points[0];
    let dir = (t.points[1] - p0).normalize();
    let media = input.plotter.media_or_first(&input.job.media_id).unwrap().0;
    let g = device_grid(&input.plotter, media);
    let want = g.rounded_units(p0 + 0.3 * dir);
    let want = (want.y as i64, want.x as i64);
    let sent = sent_paths(&result.job.bytes);
    let tip = g.rounded_units(p0);
    let tip = (tip.y as i64, tip.x as i64);
    assert!(sent[1].contains(&want), "{want:?} not in {:?}", sent[1]);
    // It is exactly where the cut of the first segment starts: the axis
    // point before the first move that cuts segment 0 (after any swivel).
    let run0 = &t.runs()[0];
    let j = run0.seg.iter().position(|&k| k == 0).unwrap();
    let start = g.rounded_units(run0.points[j - 1]);
    assert_eq!((start.y as i64, start.x as i64), want);
    assert!(
        !sent[1].contains(&tip),
        "the tip corner itself is never sent"
    );
    // The bytes are exactly the planned device-grid points.
    assert_eq!(sent, planned_paths(&input, &result));
}

#[test]
fn a_host_job_turns_the_blade_first() {
    let (_, result) = at_ten(&host_body(0.45, 0.45), SQUARE_50);
    let cut = &result.plan.toolpaths[0];
    assert_eq!(cut.kind, ToolpathKind::Alignment);
    let first = result
        .job
        .listing
        .iter()
        .find(|l| l.command.starts_with('M'));
    assert_eq!(first.unwrap().note, "alignment stroke");
    // 4 mm in device units, and then the design.
    let sent = sent_paths(&result.job.bytes);
    assert_eq!(sent.len(), 2);
    let [(y0, x0), (y1, x1)] = sent[0][..] else {
        panic!("one line: {:?}", sent[0])
    };
    let mm = ((x1 - x0) as f64).hypot((y1 - y0) as f64) / 20.0;
    assert!((mm - 4.0).abs() < 0.08, "{mm}");
    // The square is 20 to 70 mm both ways.
    let inside = |v: i64| (400..=1400).contains(&v);
    assert!(!(inside(y0) && inside(x0)) && !(inside(y1) && inside(x1)));
}

/// What the card of the step says is the box of the design.
#[test]
fn the_card_shows_the_design_box() {
    let d = dirs();
    let mut s = host_session(&d, "host", 0.45, 0.45, "");
    import(&mut s, SQUARE, "square");
    let mut m = s.machines.list[0].clone();
    m.profile_id = "host".into();
    let job = flatcraft_engine::jobs::freeze(&s, s.doc().id(), &m, None, None).unwrap();
    let step = &job.steps[0];
    let (paths, _) = step.toolpaths().unwrap();
    assert_eq!(paths[0].kind, ToolpathKind::Alignment);
    let b = step.bounds.unwrap();
    for (is, want) in [(b.x0, 20.0), (b.y0, 20.0), (b.x1, 50.0), (b.y1, 50.0)] {
        assert!((is - want).abs() < 1e-6, "{b:?}");
    }
    assert_eq!(step.summary.toolpaths, 1);
}

#[test]
fn firmware_job_commands_the_intended_points() {
    let d = dirs();
    let mut s = session(&d);
    import(&mut s, SQUARE, "square");
    let input = JobInput::of(&s).unwrap();
    let result = job::build_input(&input).unwrap();
    assert_eq!(result.plan.compensation, AppliedCompensation::Tip);
    assert!(result.plan.toolpaths.iter().all(|t| t.axis.is_none()));
    let listing: Vec<&str> = result
        .job
        .listing
        .iter()
        .map(|l| l.command.as_str())
        .collect();
    assert!(listing.contains(&"FC18"), "{listing:?}");
    // The tip path itself: the firmware compensates.
    assert_eq!(
        sent_paths(&result.job.bytes),
        planned_paths(&input, &result)
    );
    check_safe(&result.job.bytes).unwrap();
}

fn media_id(s: &Session) -> String {
    s.doc().document.job.media_id.clone()
}

fn settings(r: &job::JobResult) -> CutSettings {
    r.settings
}

#[test]
fn forged_plan_with_axis_under_firmware_is_refused() {
    let d = dirs();
    let mut s = session(&d);
    import(&mut s, SQUARE, "square");
    let input = JobInput::of(&s).unwrap();
    let result = job::build_input(&input).unwrap();
    let mut plan = result.plan.clone();
    assert_eq!(plan.compensation, AppliedCompensation::Tip);
    plan.toolpaths[0].axis = Some(plan.toolpaths[0].runs());
    let e = job::emit_plan(
        &plan,
        &input.objects,
        &input.cut_geometry(),
        &input.plotter,
        &media_id(&s),
        &settings(&result),
    )
    .unwrap_err();
    assert_eq!(e, CommandError::Failed(PLAN_MISMATCH.into()));
    // The untouched plan still emits.
    job::emit_plan(
        &result.plan,
        &input.objects,
        &input.cut_geometry(),
        &input.plotter,
        &media_id(&s),
        &settings(&result),
    )
    .unwrap();
}

#[test]
fn host_plan_missing_axis_is_refused() {
    let d = dirs();
    let mut s = host_session(&d, "host", 0.3, 0.3, "");
    import(&mut s, SQUARE, "square");
    let input = JobInput::of(&s).unwrap();
    let result = job::build_input(&input).unwrap();
    let mut plan = result.plan.clone();
    plan.toolpaths[0].axis = None;
    let e = job::emit_plan(
        &plan,
        &input.objects,
        &input.cut_geometry(),
        &input.plotter,
        &media_id(&s),
        &settings(&result),
    )
    .unwrap_err();
    assert_eq!(e, CommandError::Failed(PLAN_MISMATCH.into()));
}

#[test]
fn host_axis_outside_media_is_refused_with_object_name() {
    let d = dirs();
    // A calibrated mat whose grid is the whole mat: the cutting area
    // reaches the mat's edge, and the axis runs ahead of the tip.
    let media = "media = [{ id = \"mat-12x12\", name = \"Flush mat\", kind = \"Mat\", color = \"#FBF4E4\", width_mm = 304.8, height_mm = 304.8, calibrated = true, grid = { origin_x_mm = 0.0, origin_y_mm = 0.0, width_mm = 304.8, height_mm = 304.8 } }]\n";
    let mut s = host_session(&d, "flush", 0.3, 0.3, media);
    let id = import(&mut s, SQUARE, "edge piece");
    run(
        &mut s,
        "object.move",
        json!({ "ids": [id], "x_mm": 0.0, "y_mm": 0.0 }),
    );
    let e = s
        .execute("job.preview", json!({}), Origin::User)
        .unwrap_err();
    let CommandError::Refused(text) = &e else {
        panic!("{e}")
    };
    assert!(text.contains("'edge piece'"), "{text}");
    assert!(text.contains("outside the mat"), "{text}");
    // Moved in by more than the offset, it builds.
    run(
        &mut s,
        "object.move",
        json!({ "ids": [id], "x_mm": 1.0, "y_mm": 1.0 }),
    );
    run(&mut s, "job.preview", json!({}));
}

/// A filled circle of radius `r` at `cx`, `cy`, and a big square.
fn circle_svg(r: f64) -> String {
    format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="100mm" viewBox="0 0 100 100"><rect x="40" y="40" width="30" height="30"/><circle cx="20" cy="20" r="{r}"/></svg>"#
    )
}

#[test]
fn tight_curves_warn_in_every_mode() {
    let d = dirs();
    // Firmware, blade 0.25: a 0.2 mm circle is tighter (a 0.1 mm one is a sliver now,
    // thinner than half the blade offset, and not cut), a 5 mm one is not.
    let mut s = session(&d);
    import(&mut s, &circle_svg(0.2), "dot");
    let w = warnings(&run(&mut s, "job.preview", json!({})));
    assert!(
        w.iter()
            .any(|w| w == "1 curve is tighter than 0.25 mm. It may come out rounded or torn."),
        "{w:?}"
    );
    let mut s = session(&d);
    import(&mut s, &circle_svg(5.0), "coin");
    let w = warnings(&run(&mut s, "job.preview", json!({})));
    assert!(!w.iter().any(|w| w.contains("tighter than")), "{w:?}");

    // Host, blade 0.3: the same warning, with the blade offset.
    let mut s = host_session(&d, "host", 0.3, 0.3, "");
    import(&mut s, &circle_svg(0.2), "dot");
    let w = warnings(&run(&mut s, "job.preview", json!({})));
    assert!(
        w.iter()
            .any(|w| w == "1 curve is tighter than 0.3 mm. It may come out rounded or torn."),
        "{w:?}"
    );

    // Two passes cut the same curve twice, but it is one curve.
    let mut s = session(&d);
    import(&mut s, &circle_svg(0.2), "dot");
    run(&mut s, "job.set_overrides", json!({ "passes": 2 }));
    let w = warnings(&run(&mut s, "job.preview", json!({})));
    assert!(
        w.iter().any(|w| w.starts_with("1 curve is tighter")),
        "{w:?}"
    );
}

#[test]
fn dropped_short_paths_warn() {
    let d = dirs();
    let mut s = session(&d);
    import(&mut s, SQUARE, "square");
    // 0.02 mm: under half a step, so the plan drops it.
    let short = r#"<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="100mm" viewBox="0 0 100 100"><path d="M60 60 L60.02 60" stroke="black" fill="none"/></svg>"#;
    // 0.03 mm from x = 9.98 mm: both ends round to one device unit, so the
    // emitter leaves it out.
    let speck = r#"<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="100mm" viewBox="0 0 100 100"><path d="M60 60 L60.03 60" stroke="black" fill="none"/></svg>"#;
    for (svg, x) in [(short, 70.0), (speck, 9.98)] {
        let id = import(&mut s, svg, "speck");
        run(
            &mut s,
            "object.set_cut_options",
            json!({ "ids": [id], "mode": "all_lines", "strokes": "centre_line", "auto_threshold_mm": 1.5 }),
        );
        run(
            &mut s,
            "object.move",
            json!({ "ids": [id], "x_mm": x, "y_mm": 20.0 }),
        );
    }
    // Two passes send the speck twice; it is still one path.
    run(&mut s, "job.set_overrides", json!({ "passes": 2 }));
    let w = warnings(&run(&mut s, "job.preview", json!({})));
    let job = s.doc().last_job().unwrap();
    assert_eq!(job.plan.dropped_short, 1);
    assert_eq!(job.job.collapsed.len(), 2, "both passes of the speck");
    // "Paths" counts what is cut: the speck's two passes are not.
    let planned = job.plan.toolpaths.len();
    assert_eq!(job.toolpaths_cut(), planned - 2);
    let r = run(&mut s, "job.preview", json!({}));
    assert_eq!(r["toolpaths"], planned - 2);
    let small: Vec<&String> = w.iter().filter(|w| w.contains("plotter step")).collect();
    assert_eq!(
        small,
        [
            "1 path is shorter than half a plotter step and is not cut.",
            "1 path fits inside one plotter step and is not cut.",
        ],
        "{w:?}"
    );
}

#[test]
fn offset_mismatch_warns() {
    let d = dirs();
    let mut s = host_session(&d, "differs", 0.3, 0.25, "");
    import(&mut s, SQUARE, "square");
    let w = warnings(&run(&mut s, "job.preview", json!({})));
    assert!(
        w.iter().any(|w| w
            == "Host compensation uses 0.3 mm, the blade offset is 0.25 mm. The simulator uses the blade offset."),
        "{w:?}"
    );
    let mut s = host_session(&d, "same", 0.3, 0.3, "");
    import(&mut s, SQUARE, "square");
    let w = warnings(&run(&mut s, "job.preview", json!({})));
    assert!(
        !w.iter().any(|w| w.contains("Host compensation uses")),
        "{w:?}"
    );
    // Firmware never compares.
    let mut s = session(&d);
    import(&mut s, SQUARE, "square");
    let w = warnings(&run(&mut s, "job.preview", json!({})));
    assert!(w.is_empty(), "{w:?}");
}

#[test]
fn set_strategy_is_undoable_and_saved() {
    let d = dirs();
    let mut s = session(&d);
    import(&mut s, SQUARE, "square");
    let strategy = |s: &mut Session| run(s, "document.state", json!({}))["job"]["strategy"].clone();
    assert_eq!(strategy(&mut s), "quality");
    let r = run(&mut s, "job.set_strategy", json!({ "strategy": "fast" }));
    assert_eq!(r["strategy"], "fast");
    assert_eq!(strategy(&mut s), "fast");
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(strategy(&mut s), "quality");
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(strategy(&mut s), "fast");
    for bad in ["keep_sheet", "slow"] {
        let e = s
            .execute("job.set_strategy", json!({ "strategy": bad }), Origin::User)
            .unwrap_err();
        assert!(matches!(e, CommandError::InvalidParams(_)), "{bad}: {e}");
    }
    let e = s
        .execute(
            "job.set_strategy",
            json!({ "strategy": "fast", "extra": 1 }),
            Origin::User,
        )
        .unwrap_err();
    assert!(matches!(e, CommandError::InvalidParams(_)), "{e}");
    run(
        &mut s,
        "job.set_strategy",
        json!({ "strategy": "outlines_last" }),
    );
    let path = d.out.path().join("strategy.flatcraft");
    run(&mut s, "project.save", json!({ "path": path }));
    let mut s = session(&d);
    run(&mut s, "project.open", json!({ "path": path }));
    assert_eq!(strategy(&mut s), "outlines_last");
}

/// Task 10's check through the engine: host mode plans on the plotter's
/// device grid, the emitted M and D points are exactly the planned points,
/// and the device simulation of those points never pushes the blade. The
/// test pattern of `tools.test_patterns` with every test, on a calibrated, mirrored plotter
/// with a grid origin off the unit lattice.
#[test]
fn host_engine_job_sends_the_planned_device_grid() {
    let d = dirs();
    let calibrated = "scale_x = 1.002\nscale_y = 0.998\nmedia = [{ id = \"mat-12x12\", name = \"Mat 12x12\", kind = \"Mat\", color = \"#FBF4E4\", width_mm = 304.8, height_mm = 330.2, calibrated = false, grid = { origin_x_mm = 0.37, origin_y_mm = 0.013, width_mm = 300.0, height_mm = 300.0 } }]\n[axis]\nmirror_x = true\nmirror_y = false\n";
    for (name, blade) in [("sheet-25", 0.25), ("sheet-30", 0.3)] {
        let mut s = host_session(&d, name, blade, blade, calibrated);
        // The real test pattern: V tips 15 to 170 deg, circles r 0.5 to 25,
        // squares, a round hole, an S curve, the F and the rulers.
        run(
            &mut s,
            "tools.test_patterns",
            json!({ "preset": "everything", "width_mm": 280 }),
        );
        let input = JobInput::of(&s).unwrap();
        assert!(input.plotter.axis.mirror_x);
        let result = job::build_input(&input).unwrap();
        assert!(result.job.collapsed.is_empty(), "{name}");
        let want = planned_paths(&input, &result);
        assert_eq!(
            want.len(),
            result
                .plan
                .toolpaths
                .iter()
                .map(|t| t.runs().len())
                .sum::<usize>(),
            "{name}: no planned run collapses"
        );
        assert_eq!(sent_paths(&result.job.bytes), want, "{name}");
        check_safe(&result.job.bytes).unwrap();

        let media = input.plotter.media_or_first(&input.job.media_id).unwrap().0;
        let g = device_grid(&input.plotter, media);
        // Every planned point already lies on a device unit.
        for t in &result.plan.toolpaths {
            for r in t.runs() {
                for q in r.points {
                    let (u, v) = (g.to_units(q), g.rounded_units(q));
                    assert!(
                        (u.x - v.x).abs() < 1e-6 && (u.y - v.y).abs() < 1e-6,
                        "{name}: {q:?} is off the device grid"
                    );
                }
            }
        }
        let sim = SimSettings::device(input.plotter.blade_offset_mm, g);
        let trace = simulate(&result.plan.toolpaths, result.plan.home, &sim).unwrap();
        let (m, _) = measure_kept(&result.plan.toolpaths, &trace, &sim, &result.plan.kept);
        assert_eq!(m.pushed, 0, "{name}");
    }
}

/// A toolpath cut as several blade-down runs numbers them in its notes.
#[test]
fn several_runs_get_run_numbers_in_the_listing() {
    let d = dirs();
    // Lift and overshoot lifts the blade at sharp corners into the waste.
    let mut s = host_session(&d, "host", 0.3, 0.3, "");
    run(
        &mut s,
        "job.set_material",
        json!({ "id": "cardstock-light" }),
    );
    import(&mut s, SQUARE, "square");
    let r = run(&mut s, "job.preview", json!({}));
    let notes: Vec<&str> = r["listing"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| l["note"].as_str().unwrap())
        .collect();
    let job = s.doc().last_job().unwrap();
    let several = job
        .plan
        .toolpaths
        .iter()
        .any(|t| t.axis.as_ref().is_some_and(|r| r.len() > 1));
    assert!(several, "cardstock lifts at the square's corners");
    assert!(
        notes
            .iter()
            .any(|n| n.starts_with("object ") && n.ends_with(", pass 1 run 2")),
        "{notes:?}"
    );
    // A single run has no number.
    let mut s = host_session(&d, "host2", 0.3, 0.3, "");
    import(&mut s, SQUARE, "square");
    let r = run(&mut s, "job.preview", json!({}));
    assert!(
        !r["listing"].to_string().contains(" run "),
        "{}",
        r["listing"]
    );
}

/// People and agents read "plotter step", one word for one thing.
#[test]
fn no_user_facing_text_says_device_step() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut files = vec![root.join("README.md")];
    let mut dirs = vec![root.join("crates"), root.join("docs")];
    while let Some(dir) = dirs.pop() {
        for e in std::fs::read_dir(&dir).unwrap() {
            let p = e.unwrap().path();
            let name = p.file_name().unwrap().to_string_lossy().into_owned();
            if p.is_dir() {
                // Plans and specs are not shown to anyone; tests may name
                // the old word to check it is gone.
                if !matches!(name.as_str(), "superpowers" | "target" | "tests") {
                    dirs.push(p);
                }
            } else if name.ends_with(".rs") || name.ends_with(".md") || name.ends_with(".toml") {
                files.push(p);
            }
        }
    }
    for f in files {
        let text = std::fs::read_to_string(&f).unwrap_or_default();
        assert!(
            !text.to_lowercase().contains("device step"),
            "{} says device step",
            f.display()
        );
    }
}

/// A job is only sent with the plotter profile it was built for, with the
/// same settings.
#[test]
fn a_built_job_is_only_frozen_for_the_plotter_it_was_built_for() {
    use flatcraft_engine::jobs::freeze::freeze_built;
    let d = dirs();
    let mut s = session(&d);
    import(&mut s, SQUARE, "square");
    let result = job::build(&s).unwrap();
    let doc_id = s.doc().id();
    let mut machine = s
        .machines
        .for_profile(&result.built_for.id)
        .or_else(|| s.machines.list.first())
        .unwrap()
        .clone();
    machine.profile_id = result.built_for.id.clone();
    // Built for other settings of the same preset, or for another one.
    let mut other_settings = result.clone();
    other_settings.built_for.blade_offset_mm = 0.3;
    let mut other_machine = machine.clone();
    other_machine.profile_id = "silhouette-cameo-2".into();
    for (m, r) in [(&machine, other_settings), (&other_machine, result.clone())] {
        let e = freeze_built(&s, doc_id, m, std::sync::Arc::new(r), None).unwrap_err();
        assert_eq!(
            e,
            CommandError::Failed(job::BUILT_FOR_OTHER_PLOTTER.into()),
            "{}",
            m.profile_id
        );
    }
    let job = freeze_built(
        &s,
        doc_id,
        &machine,
        std::sync::Arc::new(result),
        Some("ok".into()),
    )
    .unwrap();
    let id = s.jobs.submit(job);
    let view = s.jobs.wait_finished(id).unwrap();
    assert_eq!(view.state, flatcraft_engine::jobs::JobState::Done);
    assert_eq!(view.files.len(), 3, "{view:?}");
    assert!(view.files[0].ends_with("ok.gpgl"));
}

/// A tile with four corners rounded with the blade's own radius warns
/// about exactly 4 curves, however coarsely the plotter flattens curves.
#[test]
fn rounded_corners_warn_at_any_flatten_tolerance() {
    let d = dirs();
    let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="100mm" viewBox="0 0 100 100"><rect x="20" y="20" width="10" height="6" rx="0.25"/></svg>"#;
    for (k, tol) in [0.005, 0.01, 0.02, 0.03, 0.05].into_iter().enumerate() {
        let id = format!("tol-{k}");
        user_plotter(
            d.config.path(),
            &id,
            &format!("flatten_tolerance_mm = {tol:?}\n"),
        );
        let mut s = session(&d);
        run(&mut s, "job.set_plotter", json!({ "id": id }));
        import(&mut s, svg, "tile");
        let w = warnings(&run(&mut s, "job.preview", json!({})));
        assert!(
            w.iter()
                .any(|w| w
                    == "4 curves are tighter than 0.25 mm. They may come out rounded or torn."),
            "tolerance {tol}: {w:?}"
        );
    }
}

/// The bytes of [`SQUARE`] on the plain preset, whose plotter steers the
/// blade, as 0.3.0 sent them (blade offset 0.25 then, 0.45 now).
const FIRMWARE_SQUARE: &str = r"\u{1b}\u{4}!5\u{3}FX10\u{3}FC18\u{3}FY1\u{3}FN0\u{3}TB50,0\u{3}\\0,0\u{3}Z6604,6096\u{3}L0\u{3}FE0,0\u{3}FF0,0,0\u{3}M400,400\u{3}D1000,400,1000,1000,400,1000,400,400,410,400\u{3}H\u{3}";

#[test]
fn a_firmware_job_is_unchanged() {
    let d = dirs();
    user_plotter(d.config.path(), "old", "blade_offset_mm = 0.25\n");
    let mut s = session(&d);
    import(&mut s, SQUARE, "square");
    for id in ["file-output-gpgl-cameo2", "old"] {
        run(&mut s, "job.set_plotter", json!({ "id": id }));
        let result = job::build_input(&JobInput::of(&s).unwrap()).unwrap();
        let sent = String::from_utf8(result.job.bytes.clone()).unwrap();
        assert_eq!(sent.escape_debug().to_string(), FIRMWARE_SQUARE, "{id}");
    }
}

/// A Host offset of 0.45 is the blade offset of the preset, and the old
/// default 0.25 follows it: neither job warns that the two differ.
#[test]
fn an_equal_offset_does_not_warn() {
    let d = dirs();
    for (id, offset) in [("typed", 0.45), ("default", 0.25), ("own", 0.3)] {
        let host = format!(
            "knife_compensation = {{ Host = {{ offset_mm = {offset:?}, pivot_threshold_deg = 0.0 }} }}\n"
        );
        user_plotter(d.config.path(), id, &host);
    }
    let mut s = session(&d);
    import(&mut s, SQUARE, "square");
    let mut bad = Vec::new();
    for (id, want) in [
        ("typed", None),
        ("default", None),
        (
            "own",
            Some(
                "Host compensation uses 0.3 mm, the blade offset is 0.25 mm. The simulator uses the blade offset.",
            ),
        ),
    ] {
        run(&mut s, "job.set_plotter", json!({ "id": id }));
        let w = warnings(&run(&mut s, "job.preview", json!({})));
        let got = w.iter().find(|w| w.contains("Host compensation uses"));
        if got.map(String::as_str) != want {
            bad.push(format!("{id}: {got:?}"));
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

/// The simulator shows the real blade, and the comparison with FlatCraft's
/// own correction steers with it.
#[test]
fn the_simulator_uses_the_blade_of_the_preset() {
    use flatcraft_engine::simulate::{SimGrid, snapshot, with_host_compensation};
    let d = dirs();
    let mut s = session(&d);
    import(&mut s, SQUARE, "square");
    let input = with_host_compensation(snapshot(&s, None, SimGrid::Device).unwrap());
    assert_eq!(
        input.input.plotter.knife_compensation,
        flatcraft_device::KnifeCompensation::Host {
            offset_mm: 0.45,
            pivot_threshold_deg: 0.0
        }
    );
}

// ------------------------------------------------------------- corner speed

const OFF: &str = "corner_speed = false\n";

const SQUARE_50: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="100mm" viewBox="0 0 100 100"><rect x="20" y="20" width="50" height="50"/></svg>"#;

/// [`SQUARE_50`] with FlatCraft's compensation of 0.45 mm at speed 10 and
/// without corner speed: the alignment cut 1.85 mm beside the square, and
/// then the bytes of f4d8adc1 without the arc at its start, since the blade
/// is turned already.
const HOST_SQUARE: &str = r"\u{1b}\u{4}!10\u{3}FX10\u{3}FC0\u{3}FY1\u{3}FN0\u{3}TB50,0\u{3}\\0,0\u{3}Z6604,6096\u{3}L0\u{3}FE0,0\u{3}FF0,0,0\u{3}M335,363\u{3}D415,363\u{3}M409,400\u{3}D1409,400,1409,402,1408,403,1408,405,1407,406,1406,407,1404,408,1403,408,1402,409,1400,409,1400,1409,1398,1409,1397,1408,1395,1408,1394,1407,1393,1406\u{3}D1392,1404,1392,1403,1391,1402,1391,1400,391,1400,391,1398,392,1397,392,1395,393,1394,394,1393,396,1392,397,1392,398,1391,400,1391,400,391,402,391\u{3}D403,392,405,392,406,393,407,394,408,396,408,397,409,398,409,400,419,400\u{3}H\u{3}";

/// The job of `svg` at speed 10 on a preset with `body`.
fn at_ten(body: &str, svg: &str) -> (JobInput, job::JobResult) {
    let d = dirs();
    user_plotter(d.config.path(), "mine", body);
    let mut s = session(&d);
    run(&mut s, "job.set_plotter", json!({ "id": "mine" }));
    import(&mut s, svg, "part");
    run(&mut s, "job.set_overrides", json!({ "speed": 10 }));
    let input = JobInput::of(&s).unwrap();
    let result = job::build_input(&input).unwrap();
    (input, result)
}

fn text_of(bytes: &[u8]) -> String {
    String::from_utf8(bytes.to_vec())
        .unwrap()
        .escape_debug()
        .to_string()
}

/// The speed commands of `bytes`, in order.
fn speeds(bytes: &[u8]) -> Vec<u16> {
    let all = decode(bytes);
    let speeds = all.iter().filter_map(|c| c.raw.strip_prefix('!'));
    speeds.map(|v| v.parse().unwrap()).collect()
}

/// A device point as sent, (y, x), and the speed of the move to it.
type Move = ((i64, i64), u16);

/// Every blade-down move of `bytes` with the speed that holds there, one
/// list per `M`. The first entry is the `M` itself.
fn sent_moves(bytes: &[u8]) -> Vec<Vec<Move>> {
    let mut paths: Vec<Vec<Move>> = Vec::new();
    let mut speed = 0;
    for c in decode(bytes) {
        let (head, rest) = c.raw.split_at(1);
        if head == "!" {
            speed = rest.parse().unwrap();
        }
        if head != "M" && head != "D" {
            continue;
        }
        let n: Vec<i64> = rest.split(',').map(|t| t.parse().unwrap()).collect();
        let moves = n.chunks(2).map(|p| ((p[0], p[1]), speed));
        if head == "M" {
            paths.push(moves.collect());
        } else {
            paths.last_mut().unwrap().extend(moves);
        }
    }
    paths
}

/// Corners, small and wide curves, a sharp star and an open zigzag.
const MIXED: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="100mm" viewBox="0 0 100 100"><rect x="10" y="10" width="30" height="20"/><circle cx="60" cy="20" r="2"/><circle cx="75" cy="20" r="9"/><path d="M20 50L24 62L36 62L26 69L30 81L20 73L10 81L14 69L4 62L16 62Z"/><path fill="none" stroke="black" stroke-width="0.1" d="M50 50L60 51L50 52L60 60L61 90"/></svg>"#;

#[test]
fn a_host_job_slows_at_corners() {
    let (_, result) = at_ten(&host_body(0.45, 0.45), SQUARE_50);
    let bytes = &result.job.bytes;
    check_safe(bytes).unwrap();
    // The speed of the job first, and slow at the three corners and at the
    // one the cut starts and ends at.
    assert_eq!(speeds(bytes), [10, 2, 10, 2, 10, 2, 10, 2]);
    let sent = decode(bytes);
    assert_eq!(sent[1].raw, "!10");
    assert_eq!(sent.last().unwrap().raw, "H");
    // Slow from 1 mm before a corner to 1 mm after it, and nowhere else.
    let [_, path] = &sent_moves(bytes)[..] else {
        panic!("the alignment cut and one line")
    };
    let slow_mm: f64 = path
        .windows(2)
        .filter(|w| w[1].1 == 2)
        .map(|w| {
            let ((a, b), (c, d)) = (w[0].0, w[1].0);
            ((a - c) as f64).hypot((b - d) as f64) / 20.0
        })
        .sum();
    // Each corner has an arc of 0.45 mm * 90 degrees, 0.71 mm. The overcut
    // of 0.5 mm ends the last one early.
    assert!((9.5..12.0).contains(&slow_mm), "{slow_mm}");
}

#[test]
fn a_firmware_job_ignores_the_switch() {
    let (_, plain) = at_ten("", SQUARE_50);
    assert_eq!(speeds(&plain.job.bytes), [10]);
    for body in ["corner_speed = true\n", OFF] {
        // The bytes of 0.3.0.
        let d = dirs();
        user_plotter(d.config.path(), "mine", body);
        let mut s = session(&d);
        run(&mut s, "job.set_plotter", json!({ "id": "mine" }));
        import(&mut s, SQUARE, "square");
        let input = JobInput::of(&s).unwrap();
        assert_eq!(input.plotter.corner_speed, body != OFF);
        let result = job::build_input(&input).unwrap();
        assert_eq!(text_of(&result.job.bytes), FIRMWARE_SQUARE, "{body}");

        let (_, r) = at_ten(body, SQUARE_50);
        assert_eq!(r.job.bytes, plain.job.bytes, "{body}");
        let none = format!("knife_compensation = \"None\"\n{body}");
        assert_eq!(speeds(&at_ten(&none, MIXED).1.job.bytes), [10], "{none}");
    }
}

#[test]
fn the_switch_off_keeps_the_bytes() {
    let (_, result) = at_ten(&format!("{}{OFF}", host_body(0.45, 0.45)), SQUARE_50);
    assert_eq!(text_of(&result.job.bytes), HOST_SQUARE);
    assert_eq!(result.plan.speed_work, 0);
}

/// `with` holds the points of `without` in the same order, and besides them
/// only points where the speed changes, on a whole unit beside the line.
fn only_speeds_were_added(without: &[Vec<Move>], with: &[Vec<Move>]) {
    assert_eq!(with.len(), without.len());
    for (a, b) in without.iter().zip(with) {
        assert_eq!(a[0].0, b[0].0, "both start at the same point");
        let mut want = a.iter().map(|m| m.0).enumerate().peekable();
        for (i, &(p, speed)) in b.iter().enumerate() {
            if want.next_if(|w| w.1 == p).is_some() {
                continue;
            }
            assert_ne!(speed, b[i + 1].1, "{p:?} is there for a change of speed");
            let &(k, to) = want.peek().expect("an added point has a point after it");
            let from = a[k - 1].0;
            let (dy, dx) = ((to.0 - from.0) as f64, (to.1 - from.1) as f64);
            let (y, x) = ((p.0 - from.0) as f64, (p.1 - from.1) as f64);
            let beside = (dy * x - dx * y).abs() / dy.hypot(dx);
            assert!(beside <= 0.5 + 1e-9, "{p:?} is {beside} units off the line");
        }
        assert_eq!(want.next(), None, "every point is still there");
    }
}

#[test]
fn corner_speed_adds_only_speeds() {
    for body in [
        host_body(0.45, 0.45),
        host_body(0.25, 0.25),
        format!(
            "{}scale_x = 1.002\nscale_y = 0.998\naxis = {{ mirror_x = true, mirror_y = false }}\n",
            host_body(0.45, 0.45)
        ),
    ] {
        let (_, on) = at_ten(&body, MIXED);
        let (_, off) = at_ten(&format!("{OFF}{body}"), MIXED);
        let (with, without) = (sent_moves(&on.job.bytes), sent_moves(&off.job.bytes));
        assert!(without.iter().flatten().all(|m| m.1 == 10));
        only_speeds_were_added(&without, &with);
        let changes = speeds(&on.job.bytes);
        assert!(changes.len() > 5, "{changes:?}");
        assert!(changes.windows(2).all(|w| w[0] != w[1]), "{changes:?}");
        assert!(
            changes.iter().all(|v| (1..=10).contains(v)),
            "never above the speed of the job: {changes:?}"
        );
        // The same commands but for the moves and the speeds.
        let others = |bytes: &[u8]| -> Vec<String> {
            let all = decode(bytes).into_iter().map(|c| c.raw);
            all.filter(|c| !c.starts_with(['D', '!'])).collect()
        };
        assert_eq!(others(&on.job.bytes), others(&off.job.bytes));
    }
}

/// A session on a Cameo 4 that FlatCraft steers, with `extra` in its preset.
fn cameo_4(extra: &str) -> (Dirs, Session) {
    let d = dirs();
    let plotters = d.config.path().join("plotters");
    std::fs::create_dir_all(&plotters).unwrap();
    std::fs::write(
        plotters.join("four.toml"),
        format!(
            "id = \"four\"\nname = \"four\"\ninherits = \"silhouette-cameo-4\"\n{}{extra}",
            host_body(0.45, 0.45)
        ),
    )
    .unwrap();
    let mut s = session(&d);
    run(&mut s, "job.set_plotter", json!({ "id": "four" }));
    (d, s)
}

/// Twenty squares of 5 mm in rows of five.
fn small_squares() -> String {
    let rects: String = (0..20)
        .map(|i| {
            let (x, y) = (10 + 8 * (i % 5), 10 + 8 * (i / 5));
            format!("<rect x=\"{x}\" y=\"{y}\" width=\"5\" height=\"5\"/>")
        })
        .collect();
    format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"100mm\" height=\"100mm\" viewBox=\"0 0 100 100\">{rects}</svg>"
    )
}

/// The speeds a newer Cameo sends, `!<n>,1`.
fn tool_speeds(bytes: &[u8]) -> Vec<u16> {
    let all = decode(bytes);
    let speeds = all.iter().filter_map(|c| c.raw.strip_prefix('!'));
    let speeds = speeds.map(|v| v.strip_suffix(",1").unwrap().parse().unwrap());
    speeds.collect()
}

/// The speed at a corner of 90 degrees is 20 mm/s, whatever the job's speed.
#[test]
fn a_square_corner_has_speed_2_at_every_set_speed() {
    let (_d, mut s) = cameo_4("");
    import(&mut s, SQUARE_50, "square");
    for set in 3..=30 {
        run(&mut s, "job.set_overrides", json!({ "speed": set }));
        let r = job::build_input(&JobInput::of(&s).unwrap()).unwrap();
        let sent = tool_speeds(&r.job.bytes);
        assert_eq!(sent[0], set, "{sent:?}");
        assert_eq!(sent.iter().min(), Some(&2), "{sent:?}");
    }
}

/// A higher speed never makes a job longer: every speed the slower job used
/// is there for the faster one as well.
#[test]
fn a_faster_setting_is_no_slower_job() {
    let text = |s: &mut Session, mm: f64| {
        let at = json!({ "x": 20.0, "y": 60.0 });
        run(
            s,
            "object.text",
            json!({ "text": "FlatCraft rocks", "at": at, "size_mm": mm }),
        );
    };
    type Draw<'a> = &'a dyn Fn(&mut Session);
    let designs: [(&str, Draw); 6] = [
        ("square 50 mm", &|s| _ = import(s, SQUARE_50, "part")),
        ("20 squares 5 mm", &|s| {
            _ = import(s, &small_squares(), "part")
        }),
        ("mixed", &|s| _ = import(s, MIXED, "part")),
        ("text 3 mm", &|s| text(s, 3.0)),
        ("text 5 mm", &|s| text(s, 5.0)),
        ("text 15 mm", &|s| text(s, 15.0)),
    ];
    let mut bad = Vec::new();
    for (name, draw) in designs {
        let took = |extra: &str| -> Vec<f64> {
            let (_d, mut s) = cameo_4(extra);
            draw(&mut s);
            let at = |set: u16| {
                run(&mut s, "job.set_overrides", json!({ "speed": set }));
                let r = job::build_input(&JobInput::of(&s).unwrap()).unwrap();
                flatcraft_engine::jobs::freeze::estimate(&r)
            };
            (1..=30).map(at).collect()
        };
        let (on, off) = (took(""), took(OFF));
        for (i, w) in on.windows(2).enumerate() {
            if w[1] > w[0] + 1e-9 {
                bad.push(format!(
                    "{name}: {:.2} s at {}, {:.2} s at {}",
                    w[0],
                    i + 1,
                    w[1],
                    i + 2
                ));
            }
        }
        // The table of the report: `--no-capture` shows it.
        for (i, (on, off)) in on.iter().zip(&off).enumerate() {
            println!("TABLE|{name}|{}|{off:.1}|{on:.1}|{:.1}", i + 1, on / off);
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

/// The lowest speed of the preset is the lowest one sent, and a job at that
/// speed has nothing to slow down to.
#[test]
fn no_corner_is_slower_than_the_preset_allows() {
    let body = format!("{}speed_range = [4, 10]\n", host_body(0.45, 0.45));
    let (_, r) = at_ten(&body, MIXED);
    let sent = speeds(&r.job.bytes);
    assert_eq!(sent.iter().min(), Some(&4), "{sent:?}");
    let body = format!("{}speed_range = [10, 10]\n", host_body(0.45, 0.45));
    assert_eq!(speeds(&at_ten(&body, MIXED).1.job.bytes), [10]);
}

#[test]
fn a_pen_step_has_one_speed() {
    let mut bytes = Vec::new();
    for extra in ["", OFF] {
        let d = dirs();
        let mut s = host_session(&d, "host", 0.45, 0.45, extra);
        import(&mut s, MIXED, "part");
        let step = s.doc().document.job.steps[0].id.0;
        run(&mut s, "steps.set", json!({ "id": step, "tool": "pen" }));
        run(&mut s, "job.set_overrides", json!({ "speed": 10 }));
        let result = job::build_input(&JobInput::of(&s).unwrap()).unwrap();
        assert_eq!(speeds(&result.job.bytes), [10]);
        bytes.push(result.job.bytes);
    }
    assert_eq!(bytes[0], bytes[1]);
}

/// The simulator, the plan and the bytes have the same points and the same
/// speeds, and the estimate counts the changes that are sent.
#[test]
fn the_simulator_cuts_what_is_sent() {
    use flatcraft_engine::simulate::{SimGrid, compute, snapshot};
    let d = dirs();
    let mut s = host_session(&d, "host", 0.45, 0.45, "");
    import(&mut s, MIXED, "part");
    run(&mut s, "job.set_overrides", json!({ "speed": 10 }));
    let input = JobInput::of(&s).unwrap();
    let built = job::build_input(&input).unwrap();
    let sim = compute(snapshot(&s, None, SimGrid::Device).unwrap()).unwrap();
    assert_eq!(sim.job.plan.toolpaths, built.plan.toolpaths);
    assert_eq!(sim.job.job.bytes, built.job.bytes);

    let media = input.plotter.media_or_first(&input.job.media_id).unwrap().0;
    let g = device_grid(&input.plotter, media);
    let planned: Vec<Vec<Move>> = built
        .plan
        .toolpaths
        .iter()
        .flat_map(|t| t.runs())
        .map(|r| {
            assert_eq!(r.speed.len(), r.points.len());
            let units = r.points.iter().map(|p| g.rounded_units(*p));
            let mut moves: Vec<Move> = units
                .zip(&r.speed)
                .map(|(u, v)| ((u.y as i64, u.x as i64), *v))
                .collect();
            moves.dedup_by(|next, kept| next.0 == kept.0);
            moves
        })
        .collect();
    assert_eq!(sent_moves(&built.job.bytes), planned);

    // The time of the moves at their speeds, a lift per line, and each
    // change of speed but the first, which sets the job up.
    let sent = sent_moves(&built.job.bytes);
    let mut at = g.rounded_units(built.plan.home);
    let mut seconds = 0.0;
    for path in &sent {
        for (i, ((y, x), v)) in path.iter().enumerate() {
            let to = kurbo::Point::new(*x as f64, *y as f64);
            let mm = (to.x - at.x).abs().max((to.y - at.y).abs()) / 20.0;
            seconds += mm / (10.0 * if i == 0 { 10.0 } else { f64::from(*v) });
            at = to;
        }
        seconds += 0.15;
    }
    seconds += 0.1 * (speeds(&built.job.bytes).len() - 1) as f64;
    assert!(
        (sim.estimate_s - seconds).abs() < 1e-6,
        "{} and {seconds}",
        sim.estimate_s
    );
    let shown = run(&mut s, "job.preview", json!({}))["estimate_s"].clone();
    assert!((shown.as_f64().unwrap() - seconds).abs() < 1e-6, "{shown}");
}
