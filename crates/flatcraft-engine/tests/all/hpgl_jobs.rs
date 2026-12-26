//! HPGL through the engine: the File Output presets that write HPGL build,
//! preview and send their jobs as `.plt` files.

use std::path::PathBuf;

use flatcraft_device::hpgl::check_safe;
use flatcraft_device::{HpglVariant, JobLanguage, ProfileStore};
use flatcraft_engine::job::{self, JobInput};
use flatcraft_engine::machines::Machines;
use flatcraft_engine::prefs::Preferences;
use flatcraft_engine::session::{CommandError, Origin, Session};
use flatcraft_path::AppliedCompensation;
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

/// A session whose seeded File Output machine (folder `d.out`) and active
/// document both use the plotter preset `preset`.
fn session(d: &Dirs, preset: &str) -> Session {
    let profiles = ProfileStore::load(d.config.path()).unwrap();
    let mut machines = Machines::seeded(Some(d.out.path().to_path_buf()));
    machines.list[0].profile_id = preset.into();
    machines.save(d.config.path()).unwrap();
    let prefs = Preferences::default();
    let mut s = Session::new(profiles, prefs, false, d.config.path().to_path_buf());
    run(&mut s, "job.set_plotter", json!({ "id": preset }));
    s
}

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, params, Origin::User)
        .unwrap_or_else(|e| panic!("{id} failed: {e}"))
}

fn import(s: &mut Session, svg: &str, name: &str) -> u64 {
    run(s, "object.import_svg", json!({ "svg": svg, "name": name }))["id"]
        .as_u64()
        .unwrap()
}

const SQUARE: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="100mm" viewBox="0 0 100 100"><rect x="20" y="20" width="30" height="30"/></svg>"#;

fn files(reply: &Value) -> Vec<PathBuf> {
    reply["files"]
        .as_array()
        .unwrap_or_else(|| panic!("no files: {reply}"))
        .iter()
        .map(|f| PathBuf::from(f.as_str().unwrap()))
        .collect()
}

fn contains(hay: &[u8], needle: &[u8]) -> bool {
    hay.windows(needle.len()).any(|w| w == needle)
}

/// Whether a plain or pen select job stops at the side at the furthest
/// feed it wrote (hpgl.md section 5, "The end of a job on a roll").
fn ends_behind_the_cut(text: &str) -> bool {
    let (cut, end) = text.rsplit_once("PU").unwrap();
    let numbers =
        |list: &str| -> Vec<u32> { list.split(',').map(|n| n.parse().unwrap()).collect() };
    let far = cut
        .split(';')
        .filter_map(|c| c.strip_prefix("PA"))
        .flat_map(|list| numbers(list).into_iter().skip(1).step_by(2))
        .max()
        .unwrap();
    end.starts_with(&format!("0,{far};"))
}

#[test]
fn an_hpgl_host_job_has_an_alignment_cut_too() {
    use flatcraft_path::ToolpathKind;
    let d = dirs();
    let mut s = session(&d, "file-output-hpgl");
    import(&mut s, SQUARE, "square");
    let result = job::build_input(&JobInput::of(&s).unwrap()).unwrap();
    let cut = &result.plan.toolpaths[0];
    assert_eq!(cut.kind, ToolpathKind::Alignment);
    check_safe(&result.job.bytes, HpglVariant::Plain).unwrap();
    // The first line of the job, in the size its blade offset of 0.25 mm asks for.
    let mm: f64 = cut.points.windows(2).map(|w| w[0].distance(w[1])).sum();
    assert!(
        (mm - flatcraft_path::align::arc_cut_mm(0.25)).abs() < 0.02,
        "{mm}"
    );
    let notes: Vec<&str> = result.job.listing.iter().map(|l| &*l.note).collect();
    let at = |what: &str| notes.iter().position(|n| n.starts_with(what)).unwrap();
    assert!(at("warm-up cut") < at("object "), "{notes:?}");
}

#[test]
fn hpgl_preview_is_host_compensated_hpgl() {
    let d = dirs();
    let mut s = session(&d, "file-output-hpgl");
    import(&mut s, SQUARE, "square");
    let input = JobInput::of(&s).unwrap();
    let result = job::build_input(&input).unwrap();
    assert_eq!(
        result.plan.compensation,
        AppliedCompensation::Host { offset_mm: 0.25 }
    );
    assert_eq!(result.job.language, JobLanguage::Hpgl(HpglVariant::Plain));
    let bytes = &result.job.bytes;
    let text = String::from_utf8_lossy(bytes);
    assert!(bytes.starts_with(b"IN;PU;PA"), "{text}");
    assert!(ends_behind_the_cut(&text), "{text}");
    check_safe(bytes, HpglVariant::Plain).unwrap();
    assert!(!contains(bytes, b"FS"), "{text}");
    assert!(!contains(bytes, b"FC"), "{text}");
    assert!(!bytes.contains(&0x1b), "{text}");
}

#[test]
fn hpgl_send_writes_a_plt_with_listing_and_log() {
    use flatcraft_engine::jobs::log::{LogRow, MarkerEdge, MarkerEnd};
    let d = dirs();
    let mut s = session(&d, "file-output-hpgl-pen-select");
    import(&mut s, SQUARE, "square");
    // Preview first, and keep its bytes: job.send replaces the last job.
    run(&mut s, "job.preview", json!({}));
    let preview = s.doc().last_job().unwrap().job.bytes.clone();
    let sent = run(&mut s, "job.send", json!({ "name": "sq" }));
    assert_eq!(sent["state"], "done", "{sent}");
    let out = d.out.path();
    assert_eq!(
        files(&sent),
        [
            out.join("sq.plt"),
            out.join("sq.plt.txt"),
            out.join("sq.bytelog.jsonl"),
        ]
    );
    let plt = std::fs::read(out.join("sq.plt")).unwrap();
    assert_eq!(plt, preview, "the file differs from job.preview");
    assert!(
        plt.starts_with(b"IN;SP1;"),
        "{}",
        String::from_utf8_lossy(&plt)
    );
    let text = String::from_utf8_lossy(&plt);
    assert!(
        text.ends_with(";SP0; ") && ends_behind_the_cut(&text),
        "{text}"
    );
    check_safe(&plt, HpglVariant::PenSelect).unwrap();
    assert!(out.join("sq.plt.txt").is_file());
    assert!(out.join("sq.bytelog.jsonl").is_file());

    let rows: Vec<LogRow> = s
        .jobs
        .with_log(|l| l.rows().map(|(_, r)| r.clone()).collect());
    let LogRow::Marker(start) = rows.first().unwrap() else {
        panic!("the first row is no marker: {:?}", rows.first());
    };
    assert_eq!(start.edge, MarkerEdge::Start);
    assert_eq!(start.machine, "File Output");
    let LogRow::Marker(end) = rows.last().unwrap() else {
        panic!("the last row is no marker: {:?}", rows.last());
    };
    assert_eq!(end.edge, MarkerEdge::End(MarkerEnd::Done));
    assert_eq!(end.job, start.job);
    let mut logged = Vec::new();
    for row in &rows[1..rows.len() - 1] {
        match row {
            LogRow::Bytes { job, entry, .. } => {
                assert_eq!(*job, Some(start.job));
                logged.extend_from_slice(&entry.bytes);
            }
            LogRow::Marker(m) => panic!("a marker between the bytes: {m:?}"),
        }
    }
    assert_eq!(logged, plt);
}

#[test]
fn hpgl_pen_step_draws_tip_paths() {
    let d = dirs();
    let mut s = session(&d, "file-output-hpgl");
    import(&mut s, SQUARE, "square");
    let step = s.doc().document.job.steps[0].id.0;
    run(&mut s, "steps.set", json!({ "id": step, "tool": "pen" }));
    let input = JobInput::of(&s).unwrap();
    let result = job::build_input(&input).unwrap();
    assert_eq!(result.plan.compensation, AppliedCompensation::Tip);
    assert!(result.plan.toolpaths.iter().all(|t| t.axis.is_none()));
    check_safe(&result.job.bytes, HpglVariant::Plain).unwrap();
}

#[test]
fn hpgl_steps_write_one_complete_file_each() {
    let d = dirs();
    let mut s = session(&d, "file-output-hpgl");
    let a = import(&mut s, SQUARE, "a");
    run(
        &mut s,
        "object.move",
        json!({ "ids": [a], "x_mm": 10.0, "y_mm": 10.0 }),
    );
    let b = import(&mut s, SQUARE, "b");
    run(
        &mut s,
        "object.move",
        json!({ "ids": [b], "x_mm": 60.0, "y_mm": 10.0 }),
    );
    let two = run(&mut s, "steps.add", json!({ "tool": "blade" }))["id"]
        .as_u64()
        .unwrap();
    run(
        &mut s,
        "object.set_step",
        json!({ "ids": [b], "step": two }),
    );
    let sent = run(&mut s, "job.send", json!({ "name": "two" }));
    assert_eq!(sent["state"], "done", "{sent}");
    let plts: Vec<PathBuf> = files(&sent)
        .into_iter()
        .filter(|f| f.extension().is_some_and(|e| e == "plt"))
        .collect();
    let out = d.out.path();
    assert_eq!(
        plts,
        [out.join("two-1-Step_1.plt"), out.join("two-2-Step_2.plt")]
    );
    for (i, f) in plts.iter().enumerate() {
        let bytes = std::fs::read(f).unwrap();
        let text = String::from_utf8_lossy(&bytes);
        assert!(bytes.starts_with(b"IN;"), "{}: {text}", f.display());
        // The second step is cut on the same sheet: the first one goes back.
        let home = bytes.ends_with(b"PU0,0; ");
        assert_eq!(home, i == 0, "{}: {text}", f.display());
        assert!(
            home || ends_behind_the_cut(&text),
            "{}: {text}",
            f.display()
        );
        check_safe(&bytes, HpglVariant::Plain).unwrap();
    }
}

#[test]
fn hpgl_object_outside_the_roll_is_refused_by_name() {
    let d = dirs();
    let mut s = session(&d, "file-output-hpgl");
    // At the origin the place in Layout does not matter.
    run(&mut s, "job.set_start_at_origin", json!({ "on": false }));
    let id = import(&mut s, SQUARE, "edge");
    // Past the left edge: the cutting area check names it, nothing is built.
    run(
        &mut s,
        "object.move",
        json!({ "ids": [id], "x_mm": -20.0, "y_mm": 10.0 }),
    );
    let preview = run(&mut s, "job.preview", json!({}));
    assert_eq!(preview["ready"], false, "{preview}");
    assert!(
        preview["reason"].as_str().unwrap().contains("edge"),
        "{preview}"
    );
    let e = s
        .execute("job.send", json!({ "name": "edge" }), Origin::User)
        .unwrap_err();
    assert!(e.to_string().contains("edge"), "{e}");
    // Moved to where the cutting area of the uncalibrated roll starts,
    // it builds.
    run(
        &mut s,
        "object.move",
        json!({ "ids": [id], "x_mm": 5.0, "y_mm": 5.0 }),
    );
    let moved = run(&mut s, "job.preview", json!({}));
    assert_eq!(moved["ready"], true, "{moved}");
    assert!(!std::fs::read_dir(d.out.path()).unwrap().any(|_| true));
}

#[test]
fn hpgl_axis_past_the_roll_edge_is_refused_by_name() {
    // A calibrated roll: the cutting area reaches the roll's edge, and the
    // host compensated axis runs ahead of the tip, past it.
    let d = dirs();
    let plotters = d.config.path().join("plotters");
    std::fs::create_dir_all(&plotters).unwrap();
    std::fs::write(
        plotters.join("flush.toml"),
        "id = \"flush\"\nname = \"Flush\"\ninherits = \"file-output-hpgl\"\nmedia = [{ id = \"roll\", name = \"Roll\", kind = \"Roll\", width_mm = 1200.0, height_mm = 5000.0, calibrated = true, grid = { origin_x_mm = 0.0, origin_y_mm = 0.0, width_mm = 1200.0, height_mm = 5000.0 } }]\n",
    )
    .unwrap();
    let mut s = session(&d, "flush");
    run(&mut s, "job.set_start_at_origin", json!({ "on": false }));
    let id = import(&mut s, SQUARE, "edge");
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
    assert!(text.contains("'edge'"), "{text}");
    assert!(text.contains("HPGL"), "{text}");
    // Moved in by more than the offset, it builds.
    run(
        &mut s,
        "object.move",
        json!({ "ids": [id], "x_mm": 1.0, "y_mm": 1.0 }),
    );
    let moved = run(&mut s, "job.preview", json!({}));
    assert_eq!(moved["ready"], true, "{moved}");
}

#[test]
fn the_line_form_preset_writes_one_command_per_line() {
    let d = dirs();
    let mut s = session(&d, "file-output-hpgl-lines");
    import(&mut s, SQUARE, "square");
    let input = JobInput::of(&s).unwrap();
    let result = job::build_input(&input).unwrap();
    let bytes = &result.job.bytes;
    assert_eq!(
        result.job.language,
        JobLanguage::Hpgl(HpglVariant::LinePerCommand)
    );
    for (i, b) in bytes.iter().enumerate() {
        if *b == b';' {
            assert_eq!(
                bytes.get(i + 1),
                Some(&b'\n'),
                "{}",
                String::from_utf8_lossy(bytes)
            );
        }
    }
    check_safe(bytes, HpglVariant::LinePerCommand).unwrap();
}

/// A user preset derived from the GPGL File Output has no machine of its
/// own: it saves with the File Output machine, also once that machine's
/// Format is HPGL, and still writes GPGL there.
#[test]
fn a_derived_gpgl_preset_saves_with_file_output_after_its_format_turned_hpgl() {
    let d = dirs();
    let plotters = d.config.path().join("plotters");
    std::fs::create_dir_all(&plotters).unwrap();
    std::fs::write(
        plotters.join("mine.toml"),
        "id = \"mine\"\nname = \"Mine\"\ninherits = \"file-output-gpgl-cameo2\"\n",
    )
    .unwrap();
    // The seeded File Output machine writes HPGL now.
    let mut s = session(&d, "file-output-hpgl");
    run(&mut s, "job.set_plotter", json!({ "id": "mine" }));
    import(&mut s, SQUARE, "square");
    run(&mut s, "job.preview", json!({}));
    let preview = s.doc().last_job().unwrap().job.bytes.clone();
    let sent = run(&mut s, "job.send", json!({ "name": "sq" }));
    assert_eq!(sent["state"], "done", "{sent}");
    let written = files(&sent);
    assert!(
        written.iter().all(|f| f.parent() == Some(d.out.path())),
        "{written:?}"
    );
    let job = written
        .iter()
        .find(|f| {
            f.extension()
                .is_some_and(|e| e != "plt" && e != "txt" && e != "jsonl")
        })
        .unwrap_or_else(|| panic!("no GPGL file: {written:?}"));
    let bytes = std::fs::read(job).unwrap();
    assert_eq!(bytes, preview, "the file differs from job.preview");
    assert!(!contains(&bytes, b"PU0,0;"), "HPGL instead of GPGL");
    assert!(
        bytes.ends_with(b"H\x03"),
        "{}",
        String::from_utf8_lossy(&bytes)
    );
    // The machine keeps its HPGL format.
    assert_eq!(s.machines.list[0].profile_id, "file-output-hpgl");
}

/// Ruling X3: an HPGL job sends no force and a speed only as the preset's
/// `VS`, so its cut log entry says it was HPGL and which `VS` it sent.
#[test]
fn an_hpgl_file_send_logs_its_language_and_the_speed_it_sent() {
    use flatcraft_engine::cutlog::{self, CutLanguage};
    let d = dirs();
    let mut s = session(&d, "file-output-hpgl");
    import(&mut s, SQUARE, "square");
    let sent = run(&mut s, "job.send", json!({ "name": "sq" }));
    assert_eq!(sent["state"], "done", "{sent}");
    let e = s.cut_log().entries.last().unwrap().clone();
    assert_eq!(e.language, CutLanguage::Hpgl);
    assert_eq!(e.hpgl_speed, None);
    let text = std::fs::read_to_string(d.config.path().join(cutlog::FILE)).unwrap();
    assert!(text.contains(r#""language":"hpgl""#), "{text}");
    assert!(!text.contains("hpgl_speed"), "{text}");

    // A user copy of File Output (HPGL) that sends VS20.
    let d = dirs();
    let plotters = d.config.path().join("plotters");
    std::fs::create_dir_all(&plotters).unwrap();
    std::fs::write(
        plotters.join("mine.toml"),
        "id = \"mine\"\nname = \"Mine\"\ninherits = \"file-output-hpgl\"\nprotocol = { Hpgl = { variant = \"Plain\", speed = 20 } }\n",
    )
    .unwrap();
    let mut s = session(&d, "mine");
    import(&mut s, SQUARE, "square");
    let sent = run(&mut s, "job.send", json!({ "name": "sq" }));
    assert_eq!(sent["state"], "done", "{sent}");
    let plt = std::fs::read(d.out.path().join("sq.plt")).unwrap();
    assert!(
        contains(&plt, b"VS20;"),
        "{}",
        String::from_utf8_lossy(&plt)
    );
    let e = s.cut_log().entries.last().unwrap().clone();
    assert_eq!(e.language, CutLanguage::Hpgl);
    assert_eq!(e.hpgl_speed, Some(20));
    let text = std::fs::read_to_string(d.config.path().join(cutlog::FILE)).unwrap();
    assert!(text.contains(r#""hpgl_speed":20"#), "{text}");
}

/// A session whose seeded File Output machine (folder `d.out`) is on
/// `preset`, while the active document stays on the default preset (the
/// GPGL File Output, as every new document and every older project).
fn machine_on(d: &Dirs, preset: &str) -> Session {
    let profiles = ProfileStore::load(d.config.path()).unwrap();
    let mut machines = Machines::seeded(Some(d.out.path().to_path_buf()));
    machines.list[0].profile_id = preset.into();
    machines.save(d.config.path()).unwrap();
    Session::new(
        profiles,
        Preferences::default(),
        false,
        d.config.path().to_path_buf(),
    )
}

/// The one job file a File Output send wrote (not its listing or byte log).
fn job_file(sent: &Value) -> PathBuf {
    let jobs: Vec<PathBuf> = files(sent)
        .into_iter()
        .filter(|f| f.extension().is_some_and(|e| e != "txt" && e != "jsonl"))
        .collect();
    assert_eq!(jobs.len(), 1, "one job file: {jobs:?}");
    jobs[0].clone()
}

/// Ruling: the File Output machine's Format decides what a
/// document on a shipped File Output preset writes. A new document is on
/// the GPGL preset; with the machine's Format on HPGL it writes a `.plt`.
#[test]
fn a_new_document_writes_the_format_of_the_file_output_machine() {
    let d = dirs();
    let mut s = machine_on(&d, "file-output-hpgl");
    assert_eq!(s.doc().document.job.plotter_id, "file-output-gpgl-cameo2");
    import(&mut s, SQUARE, "square");
    let sent = run(&mut s, "job.send", json!({ "name": "sq" }));
    assert_eq!(sent["state"], "done", "{sent}");
    let job = job_file(&sent);
    assert_eq!(job.extension().unwrap(), "plt", "{job:?}");
    let bytes = std::fs::read(&job).unwrap();
    assert!(
        bytes.starts_with(b"IN;"),
        "{}",
        String::from_utf8_lossy(&bytes)
    );
}

/// An older project saved on the GPGL File Output, opened after the
/// machine's Format turned HPGL, writes HPGL.
#[test]
fn an_older_gpgl_project_writes_hpgl_after_the_format_switch() {
    let d = dirs();
    let saved = tempfile::tempdir().unwrap();
    let project = saved.path().join("old.flatcraft");
    {
        let mut s = machine_on(&d, "file-output-gpgl-cameo2");
        import(&mut s, SQUARE, "square");
        run(&mut s, "project.save", json!({ "path": project }));
    }
    let mut s = machine_on(&d, "file-output-hpgl");
    run(&mut s, "project.open", json!({ "path": project }));
    assert_eq!(s.doc().document.job.plotter_id, "file-output-gpgl-cameo2");
    let sent = run(&mut s, "job.send", json!({}));
    let job = job_file(&sent);
    assert_eq!(job.extension().unwrap(), "plt", "{job:?}");
    assert!(std::fs::read(&job).unwrap().starts_with(b"IN;"));
}

/// The other way round: a document on an HPGL File Output preset whose
/// File Output machine writes GPGL writes GPGL, as the Format says.
#[test]
fn an_hpgl_document_writes_gpgl_when_the_format_is_gpgl() {
    let d = dirs();
    let mut s = machine_on(&d, "file-output-gpgl-cameo2");
    run(
        &mut s,
        "job.set_plotter",
        json!({ "id": "file-output-hpgl" }),
    );
    import(&mut s, SQUARE, "square");
    let sent = run(&mut s, "job.send", json!({}));
    let job = job_file(&sent);
    assert_ne!(job.extension().unwrap(), "plt", "{job:?}");
    let bytes = std::fs::read(&job).unwrap();
    assert!(
        bytes.ends_with(b"H\x03"),
        "{}",
        String::from_utf8_lossy(&bytes)
    );
}

/// job.send names the plotter preset it planned with, so an agent
/// sees when it differs from the document's (and job.preview's).
#[test]
fn job_send_names_the_preset_it_planned_with() {
    let d = dirs();
    let mut s = machine_on(&d, "file-output-hpgl");
    import(&mut s, SQUARE, "square");
    let sent = run(&mut s, "job.send", json!({}));
    assert_eq!(sent["plotter_id"], "file-output-hpgl", "{sent}");
    assert!(sent["files"].is_array(), "the old fields stay: {sent}");
}

// ------------------------------------------------------------- corner speed

/// [`SQUARE_50`] at `VS20` without corner speed: the alignment cut, and then
/// the bytes of f4d8adc1 without the arc at the start of the square, since
/// the blade is turned already.
const PLAIN_SQUARE: &str = "IN;VS20;PU;PA696,757;PD;PA703,751,712,749,722,749,730,753,737,759,742,767,743,777,743,857;PU;PA800,810;PD;PA800,2810,802,2810,803,2809,805,2809,806,2808,808,2806,809,2805,809,2803,810,2802,810,2800,2810,2800,2810,2798,2809,2797,2809,2795,2808,2794,2806,2792;PA2805,2791,2803,2791,2802,2790,2800,2790,2800,790,2798,790,2797,791,2795,791,2794,792,2792,794,2791,795,2791,797,2790,798,2790,800,790,800,790,802;PA791,803,791,805,792,806,794,808,795,809,797,809,798,810,800,810,800,830;PU0,2810; ";

const SQUARE_50: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="100mm" viewBox="0 0 100 100"><rect x="20" y="20" width="50" height="50"/></svg>"#;

/// The job of [`SQUARE_50`] with `protocol` and `rest`, and its estimate.
fn square_job(protocol: &str, rest: &str, tool: &str) -> (String, f64) {
    let d = dirs();
    let plotters = d.config.path().join("plotters");
    std::fs::create_dir_all(&plotters).unwrap();
    std::fs::write(
        plotters.join("mine.toml"),
        format!(
            "id = \"mine\"\nname = \"Mine\"\ninherits = \"file-output-hpgl\"\nprotocol = {{ Hpgl = {{ variant = \"Plain\"{protocol} }} }}\n{rest}"
        ),
    )
    .unwrap();
    let mut s = session(&d, "mine");
    import(&mut s, SQUARE_50, "square");
    let step = s.doc().document.job.steps[0].id.0;
    run(&mut s, "steps.set", json!({ "id": step, "tool": tool }));
    let result = job::build_input(&JobInput::of(&s).unwrap()).unwrap();
    check_safe(&result.job.bytes, HpglVariant::Plain).unwrap();
    let estimate = run(&mut s, "job.preview", json!({}))["estimate_s"].clone();
    (
        String::from_utf8(result.job.bytes).unwrap(),
        estimate.as_f64().unwrap(),
    )
}

fn speeds(job: &str) -> Vec<u16> {
    let speeds = job.split(';').filter_map(|c| c.strip_prefix("VS"));
    speeds.map(|v| v.parse().unwrap()).collect()
}

#[test]
fn an_hpgl_job_slows_to_a_fifth_at_most() {
    // Nobody knows the unit of `VS`, so the speeds are parts of the one the
    // person set: here a corner of 90 degrees gets a fifth of it.
    for (protocol, set, slow) in [
        (", speed = 20", 20, 4),
        (", speed = 21", 21, 5),
        (", speed = 400", 400, 80),
        // Never below what the cutter takes.
        (", speed = 50, vs_range = [20, 400]", 50, 20),
        (", speed = 50, vs_range = [5, 400]", 50, 10),
    ] {
        let (job, _) = square_job(protocol, "", "blade");
        assert!(job.starts_with(&format!("IN;VS{set};PU;")), "{job}");
        let (cut, _) = job.rsplit_once("PU").unwrap();
        assert!(cut.ends_with(&format!(";VS{set};")), "{job}");
        assert!(ends_behind_the_cut(&job), "{job}");
        assert_eq!(
            speeds(&job),
            [set, slow, set, slow, set, slow, set, slow, set],
            "{protocol}"
        );
    }
    for (protocol, set) in [
        (", speed = 1", 1),
        (", speed = 20, vs_range = [20, 400]", 20),
    ] {
        let (job, _) = square_job(protocol, "", "blade");
        assert_eq!(speeds(&job), [set], "no slower speed than {set}");
    }
}

#[test]
fn an_hpgl_job_without_corner_speed_is_unchanged() {
    let off = "corner_speed = false\n";
    let (job, _) = square_job(", speed = 20", off, "blade");
    assert_eq!(job, PLAIN_SQUARE);
    // Without a speed there is none to go back to.
    let silent = PLAIN_SQUARE.replace("VS20;", "");
    for rest in ["", off] {
        assert_eq!(square_job("", rest, "blade").0, silent, "{rest}");
    }
    let none = "knife_compensation = \"None\"\n";
    assert_eq!(speeds(&square_job(", speed = 20", none, "blade").0), [20]);
}

#[test]
fn an_hpgl_pen_step_has_one_speed() {
    let on = square_job(", speed = 20", "", "pen").0;
    assert_eq!(speeds(&on), [20]);
    let off = square_job(", speed = 20", "corner_speed = false\n", "pen").0;
    assert_eq!(on, off);
}

/// The estimate counts in parts of the set speed, whatever its unit: the
/// slow parts at a fifth of it, and 0.1 s for each change.
#[test]
fn the_estimate_of_an_hpgl_job_knows_no_unit() {
    let (_, one) = square_job(", speed = 20", "corner_speed = false\n", "blade");
    let (_, slow) = square_job(", speed = 20", "", "blade");
    let (_, other_unit) = square_job(", speed = 400", "", "blade");
    assert!((slow - other_unit).abs() < 1e-9, "{slow} and {other_unit}");
    // About 10 mm of the 200 take 5 times as long, and there are 7 changes.
    let mm_s = 10.0 * {
        let d = dirs();
        let mut s = session(&d, "file-output-hpgl");
        import(&mut s, SQUARE_50, "square");
        f64::from(job::build(&s).unwrap().settings.speed)
    };
    let slow_mm = (slow - one - 0.7) * mm_s / 4.0;
    assert!((8.0..12.0).contains(&slow_mm), "{slow_mm}");
}
