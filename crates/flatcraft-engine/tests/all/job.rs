//! Job building, File Output and the send gate.

use std::path::{Path, PathBuf};

use flatcraft_device::gpgl::check_safe;
use flatcraft_device::{ProfileStore, TransportSpec};
use flatcraft_engine::gate::{GateDecision, check_send};
use flatcraft_engine::handwriting::hands::{Hand, HandId};
use flatcraft_engine::job::sanitize_name;
use flatcraft_engine::jobs::stored;
use flatcraft_engine::machines::{Machines, SaveTo};
use flatcraft_engine::prefs::{HandwritingPrefs, HoverCards, Preferences};
use flatcraft_engine::registry;
use flatcraft_engine::session::{CommandError, Origin, Session};
use serde_json::{Value, json};

/// A config dir and a separate output dir, both temporary.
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

fn prefs(_d: &Dirs) -> Preferences {
    Preferences::default()
}

/// A session whose machines save into the `out` folder.
fn session_with(d: &Dirs, prefs: Preferences, has_ui: bool) -> Session {
    let profiles = ProfileStore::load(d.config.path()).unwrap();
    Machines::seeded(Some(d.out.path().to_path_buf()))
        .save(d.config.path())
        .unwrap();
    Session::new(profiles, prefs, has_ui, d.config.path().to_path_buf())
}

fn session(d: &Dirs) -> Session {
    session_with(d, prefs(d), false)
}

const SQUARE: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="100mm" viewBox="0 0 100 100"><rect x="20" y="20" width="30" height="30"/></svg>"#;

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, params, Origin::User)
        .unwrap_or_else(|e| panic!("{id} failed: {e}"))
}

fn import_square(s: &mut Session, name: &str) -> u64 {
    let r = run(
        s,
        "object.import_svg",
        json!({ "svg": SQUARE, "name": name }),
    );
    r["id"].as_u64().unwrap()
}

fn files(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir)
        .map(|it| {
            it.map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    v.sort();
    v
}

fn sent_paths(r: &Value) -> Vec<PathBuf> {
    r["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| PathBuf::from(f.as_str().unwrap()))
        .collect()
}

// ---------------------------------------------------------------- end to end

#[test]
fn send_square_to_file_output_end_to_end() {
    let d = dirs();
    let mut s = session(&d);
    let id = import_square(&mut s, "square");
    let r = s
        .execute("job.send", json!({ "name": "square" }), Origin::Agent)
        .unwrap();
    let paths = sent_paths(&r);
    assert_eq!(paths.len(), 3);
    assert_eq!(paths[0], d.out.path().join("square.gpgl"));
    let bytes = std::fs::read(&paths[0]).unwrap();
    assert!(bytes.ends_with(b"H\x03"));
    check_safe(&bytes).unwrap();
    assert_eq!(r["bytes_sent"].as_u64().unwrap() as usize, bytes.len());

    let txt = std::fs::read_to_string(d.out.path().join("square.gpgl.txt")).unwrap();
    let note = format!("object {id} 'square', path 0, pass 1");
    assert!(txt.lines().any(|l| l.ends_with(&note)), "{txt}");

    // The runner's byte log has the job, and last_job remembers the send.
    let logged: Vec<u8> = s
        .jobs
        .byte_log()
        .entries()
        .flat_map(|e| e.bytes.clone())
        .collect();
    assert_eq!(logged, bytes);
    let last = s.doc().last_job().unwrap();
    assert_eq!(last.job.bytes, bytes);
    assert_eq!(last.sent.as_ref().unwrap().files, paths);
    assert!(last.plan.cut_mm > 119.0, "{}", last.plan.cut_mm);
}

#[test]
fn a_send_brackets_its_bytes_with_markers() {
    use flatcraft_engine::jobs::log::{LogRow, MarkerEdge, MarkerEnd};
    let d = dirs();
    let mut s = session(&d);
    import_square(&mut s, "square");
    let r = s
        .execute("job.send", json!({ "name": "square" }), Origin::Agent)
        .unwrap();
    let written = std::fs::read(&sent_paths(&r)[0]).unwrap();
    let rows: Vec<LogRow> = s
        .jobs
        .with_log(|l| l.rows().map(|(_, r)| r.clone()).collect());
    let LogRow::Marker(start) = rows.first().unwrap() else {
        panic!("the first row is no marker: {:?}", rows.first());
    };
    assert_eq!(start.edge, MarkerEdge::Start);
    assert_eq!(start.name, "square");
    assert_eq!(start.step, None);
    assert_eq!(start.machine, "File Output");
    assert_eq!(start.serial, None);
    let LogRow::Marker(end) = rows.last().unwrap() else {
        panic!("the last row is no marker: {:?}", rows.last());
    };
    assert_eq!(end.edge, MarkerEdge::End(MarkerEnd::Done));
    assert_eq!(end.job, start.job);
    let mut bytes = Vec::new();
    for row in &rows[1..rows.len() - 1] {
        match row {
            LogRow::Bytes { job, entry, .. } => {
                assert_eq!(*job, Some(start.job));
                bytes.extend_from_slice(&entry.bytes);
            }
            LogRow::Marker(m) => panic!("a marker between the bytes: {m:?}"),
        }
    }
    assert_eq!(bytes, written);
}

#[test]
fn default_name_comes_from_the_project_file() {
    let d = dirs();
    let mut s = session(&d);
    import_square(&mut s, "square");
    let r = run(&mut s, "job.send", json!({}));
    assert_eq!(sent_paths(&r)[0], d.out.path().join("flatcraft-job.gpgl"));

    let project = d.out.path().join("My Badge.flatcraft");
    run(&mut s, "project.save", json!({ "path": project }));
    let r = run(&mut s, "job.send", json!({}));
    assert_eq!(sent_paths(&r)[0], d.out.path().join("My_Badge.gpgl"));
    let r = run(&mut s, "job.send", json!({}));
    assert_eq!(sent_paths(&r)[0], d.out.path().join("My_Badge-2.gpgl"));
}

#[test]
fn preview_summarises_and_stores_last_job() {
    let d = dirs();
    let mut s = session(&d);
    import_square(&mut s, "square");
    let r = run(&mut s, "job.preview", json!({}));
    assert_eq!(r["toolpaths"], 1);
    assert!(r["cut_mm"].as_f64().unwrap() > 119.0, "{r}");
    assert!(r["travel_mm"].as_f64().unwrap() > 0.0, "{r}");
    assert!(r["warnings"].is_array());
    let listing = r["listing"].as_array().unwrap();
    assert!(!listing.is_empty() && listing.len() <= 200);
    assert_eq!(listing.last().unwrap()["command"], "H");
    assert_eq!(r["settings"]["speed"], 10);
    assert_eq!(r["settings"]["force"], 15);
    assert_eq!(r["settings"]["passes"], 1);
    let last = s.doc().last_job().unwrap();
    assert!(last.sent.is_none());
    // Preview writes nothing.
    assert!(files(d.out.path()).is_empty());
}

#[test]
fn hidden_objects_are_not_cut_and_named_in_warnings() {
    let d = dirs();
    let mut s = session(&d);
    import_square(&mut s, "shown");
    let hidden = import_square(&mut s, "ghost");
    run(
        &mut s,
        "object.set_visible",
        json!({ "ids": [hidden], "visible": false }),
    );
    let r = run(&mut s, "job.preview", json!({}));
    assert_eq!(r["toolpaths"], 1);
    let w = r["warnings"].to_string();
    assert!(w.contains("ghost"), "{w}");
}

#[test]
fn skipped_objects_are_not_cut_and_named_in_warnings() {
    let d = dirs();
    let mut s = session(&d);
    import_square(&mut s, "shown");
    let skipped = import_square(&mut s, "spare");
    run(
        &mut s,
        "object.set_cut",
        json!({ "ids": [skipped], "cut": false }),
    );
    let r = run(&mut s, "job.preview", json!({}));
    assert_eq!(r["toolpaths"], 1);
    let w = r["warnings"].to_string();
    assert!(w.contains("'spare' is skipped and will not be cut."), "{w}");
    // Cut again: both are cut and the warning is gone.
    run(
        &mut s,
        "object.set_cut",
        json!({ "ids": [skipped], "cut": true }),
    );
    let r = run(&mut s, "job.preview", json!({}));
    assert_eq!(r["toolpaths"], 2);
    assert!(!r["warnings"].to_string().contains("skipped"));
}

#[test]
fn only_skipped_objects_give_nothing_to_cut() {
    let d = dirs();
    let mut s = session(&d);
    let id = import_square(&mut s, "square");
    run(
        &mut s,
        "object.set_cut",
        json!({ "ids": [id], "cut": false }),
    );
    let e = s.execute("job.send", json!({}), Origin::User).unwrap_err();
    assert_eq!(
        e,
        CommandError::Refused(
            "Nothing to send: no visible object has cut paths. 'square' is skipped and will not be cut."
                .into()
        )
    );
    assert!(files(d.out.path()).is_empty());
}

#[test]
fn send_empty_document_is_refused_and_writes_nothing() {
    let d = dirs();
    let mut s = session(&d);
    let e = s.execute("job.send", json!({}), Origin::User).unwrap_err();
    assert_eq!(
        e,
        CommandError::Refused("Nothing to send: no visible object has cut paths.".into())
    );
    assert!(files(d.out.path()).is_empty());
    assert!(s.jobs.byte_log().is_empty());

    // Only hidden objects: the same.
    let id = import_square(&mut s, "square");
    run(
        &mut s,
        "object.set_visible",
        json!({ "ids": [id], "visible": false }),
    );
    let e = s.execute("job.send", json!({}), Origin::User).unwrap_err();
    assert_eq!(
        e,
        CommandError::Refused(
            "Nothing to send: no visible object has cut paths. 'square' is hidden and will not be cut."
                .into()
        )
    );
    assert!(files(d.out.path()).is_empty());
}

#[test]
fn send_out_of_area_names_object() {
    let d = dirs();
    let mut s = session(&d);
    import_square(&mut s, "inside");
    let id = import_square(&mut s, "runaway");
    run(
        &mut s,
        "object.move",
        json!({ "ids": [id], "dx_mm": 1000.0 }),
    );
    let e = s.execute("job.send", json!({}), Origin::User).unwrap_err();
    let CommandError::Refused(msg) = &e else {
        panic!("{e}")
    };
    assert_eq!(
        msg,
        "These objects are outside the cutting area: runaway. Move or scale them, or pick a bigger mat."
    );
    assert!(files(d.out.path()).is_empty());
}

#[test]
fn a_line_below_half_a_step_is_dropped_with_a_warning() {
    let d = dirs();
    let mut s = session(&d);
    import_square(&mut s, "square");
    // 0.02 mm: under half a step of the Cameo 2 (0.025 mm).
    let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="100mm" viewBox="0 0 100 100"><path d="M60 60 L60.02 60" stroke="black" fill="none"/></svg>"#;
    let id = run(
        &mut s,
        "object.import_svg",
        json!({ "svg": svg, "name": "speck" }),
    )["id"]
        .as_u64()
        .unwrap();
    run(
        &mut s,
        "object.set_cut_options",
        json!({ "ids": [id], "mode": "all_lines", "strokes": "centre_line", "auto_threshold_mm": 1.5 }),
    );
    let r = run(&mut s, "job.preview", json!({}));
    assert_eq!(r["toolpaths"], 1);
    let w = r["warnings"].to_string();
    assert!(
        w.contains("1 path is shorter than half a plotter step and is not cut."),
        "{w}"
    );
    assert!(!w.contains('\u{2014}'));
    assert_eq!(s.doc().last_job().unwrap().plan.dropped_short, 1);
}

#[test]
fn a_line_inside_one_plotter_step_is_left_out_with_a_warning() {
    let d = dirs();
    let mut s = session(&d);
    import_square(&mut s, "square");
    // 0.03 mm: above half a step, so the planner keeps it, but from
    // x = 9.98 mm both ends round to device unit 200 (9.98 * 20 = 199.6,
    // 10.01 * 20 = 200.2), so the emitter leaves it out.
    let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="100mm" viewBox="0 0 100 100"><path d="M60 60 L60.03 60" stroke="black" fill="none"/></svg>"#;
    let id = run(
        &mut s,
        "object.import_svg",
        json!({ "svg": svg, "name": "speck" }),
    )["id"]
        .as_u64()
        .unwrap();
    run(
        &mut s,
        "object.set_cut_options",
        json!({ "ids": [id], "mode": "all_lines", "strokes": "centre_line", "auto_threshold_mm": 1.5 }),
    );
    run(
        &mut s,
        "object.move",
        json!({ "ids": [id], "x_mm": 9.98, "y_mm": 20.0 }),
    );
    let r = run(&mut s, "job.preview", json!({}));
    let w = r["warnings"].to_string();
    assert!(
        w.contains("1 path fits inside one plotter step and is not cut."),
        "{w}"
    );
    let job = s.doc().last_job().unwrap();
    assert_eq!(job.plan.dropped_short, 0);
    assert_eq!(job.job.collapsed.len(), 1);
}

#[test]
fn a_job_of_only_too_short_lines_says_why_nothing_is_cut() {
    let d = dirs();
    let mut s = session(&d);
    let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="100mm" viewBox="0 0 100 100"><path d="M60 60 L60.02 60" stroke="black" fill="none"/></svg>"#;
    let id = run(
        &mut s,
        "object.import_svg",
        json!({ "svg": svg, "name": "speck" }),
    )["id"]
        .as_u64()
        .unwrap();
    run(
        &mut s,
        "object.set_cut_options",
        json!({ "ids": [id], "mode": "all_lines", "strokes": "centre_line", "auto_threshold_mm": 1.5 }),
    );
    let err = s
        .execute("job.send", json!({}), Origin::User)
        .unwrap_err()
        .to_string();
    assert!(
        err.contains(
            "Nothing to send: the only cut path is shorter than half a plotter step (0.025 mm)."
        ),
        "{err}"
    );
    assert!(!err.contains('\u{2014}'));
    // job.preview gives the same words as data, with the reasons.
    let p = run(&mut s, "job.preview", json!({}));
    assert_eq!(p["ready"], false);
    assert_eq!(p["nothing_to_cut"], true);
    assert_eq!(
        p["reason"],
        "Nothing to send: the only cut path is shorter than half a plotter step (0.025 mm)."
    );
    assert_eq!(p["issues"][0]["code"], "too_small");
}

#[test]
fn the_job_strategy_reaches_the_order() {
    use flatcraft_core::document::CutStrategy;
    // Two frames with a hole each, side by side.
    let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="200mm" height="100mm" viewBox="0 0 200 100"><path fill-rule="evenodd" d="M10 10 H60 V60 H10 Z M30 30 H40 V40 H30 Z M100 10 H150 V60 H100 Z M120 30 H130 V40 H120 Z"/></svg>"#;
    let holes_first = |strategy: CutStrategy| {
        let d = dirs();
        let mut s = session(&d);
        run(
            &mut s,
            "object.import_svg",
            json!({ "svg": svg, "name": "frames" }),
        );
        s.doc_mut().document.job.primary_mut().strategy = strategy;
        run(&mut s, "job.preview", json!({}));
        let plan = &s.doc().last_job().unwrap().plan;
        let keep: Vec<_> = plan.toolpaths.iter().map(|t| t.keep).collect();
        assert_eq!(keep.len(), 4);
        keep[..2]
            .iter()
            .all(|k| *k == flatcraft_path::KeepSide::Outside)
    };
    assert!(!holes_first(CutStrategy::Quality));
    assert!(holes_first(CutStrategy::OutlinesLast));
}

#[test]
fn overrides_reach_the_emitter() {
    let d = dirs();
    let mut s = session(&d);
    import_square(&mut s, "square");
    run(
        &mut s,
        "job.set_overrides",
        json!({ "speed": 3, "force": 20, "passes": 2 }),
    );
    let r = run(&mut s, "job.send", json!({ "name": "fast" }));
    let bytes = std::fs::read(&sent_paths(&r)[0]).unwrap();
    let has = |needle: &[u8]| bytes.windows(needle.len()).any(|w| w == needle);
    assert!(has(b"!3\x03"), "{}", String::from_utf8_lossy(&bytes));
    assert!(has(b"FX20\x03"), "{}", String::from_utf8_lossy(&bytes));
    let last = s.doc().last_job().unwrap();
    assert_eq!(last.settings.speed, 3);
    assert_eq!(last.settings.force, 20);
    // The square's two passes are chained laps of one toolpath.
    assert!(last.plan.toolpaths.iter().all(|t| t.laps == 2));
    let txt = std::fs::read_to_string(&sent_paths(&r)[1]).unwrap();
    assert!(txt.contains("passes 1-2"), "{txt}");
}

#[test]
fn summary_reports_chained_passes() {
    let d = dirs();
    let mut s = session(&d);
    import_square(&mut s, "square");
    run(&mut s, "job.set_overrides", json!({ "passes": 3 }));
    let r = run(&mut s, "job.preview", json!({}));
    assert_eq!(r["settings"]["passes"], 3, "{r}");
    let last = s.doc().last_job().unwrap();
    assert_eq!(last.plan.toolpaths.len(), 1);
    assert_eq!(flatcraft_engine::job::summary(last).passes, 3);
    assert!(
        r["listing"]
            .as_array()
            .unwrap()
            .iter()
            .any(|l| l["note"].as_str().unwrap().ends_with(", passes 1-3")),
        "{r}"
    );
}

#[test]
fn notes_carry_cut_path_labels_and_no_line_breaks() {
    let d = dirs();
    let mut s = session(&d);
    let id = import_square(&mut s, "two\nlines");
    {
        let o = s
            .doc_mut()
            .document
            .get_mut(flatcraft_core::document::ObjectId(id))
            .unwrap();
        let mut paths = (*o.geometry).clone();
        paths[0].label = Some("outer".into());
        o.set_geometry(paths);
    }
    let r = run(&mut s, "job.send", json!({ "name": "labels" }));
    let txt = std::fs::read_to_string(&sent_paths(&r)[1]).unwrap();
    let note = format!("object {id} 'two lines', path 0 [outer], pass 1");
    assert!(txt.lines().any(|l| l.ends_with(&note)), "{txt}");
}

// ---------------------------------------------------------------- names and dirs

#[test]
fn names_are_sanitised() {
    assert_eq!(sanitize_name("square"), "square");
    assert_eq!(sanitize_name("My Badge v2.1"), "My_Badge_v2.1");
    // Umlauts are spelled out, other marks go; a Mac stores a name with the
    // marks apart.
    assert_eq!(
        sanitize_name("Gewürzgläser Etiketten Küche"),
        "Gewuerzglaeser_Etiketten_Kueche"
    );
    assert_eq!(sanitize_name("Þór Ðe ħ Ŧ"), "Thor_De_h_T");
    for name in [
        "Gewürzgläser groß Öl",
        "Gewu\u{308}rzgla\u{308}ser groß O\u{308}l",
    ] {
        assert_eq!(sanitize_name(name), "Gewuerzglaeser_gross_Oel");
    }
    let plain = "l L o O i ae Ae oe Oe ss d D".replace(' ', "_");
    assert_eq!(sanitize_name("ł Ł ø Ø ı æ Æ œ Œ ẞ đ Đ"), plain);
    // Windows keeps these for devices, with any ending.
    for (name, file) in [("aux", "aux_"), ("CON.v2", "CON_.v2"), ("Lpt1", "Lpt1_")] {
        assert_eq!(sanitize_name(name), file);
    }
    assert_eq!(sanitize_name("Console"), "Console");
    assert_eq!(sanitize_name("Café Señor Čaj 日本"), "Cafe_Senor_Caj___");
    assert_eq!(sanitize_name("../../mcp-token"), "_.._mcp-token");
    assert_eq!(sanitize_name("..\\x"), "_x");
    assert_eq!(sanitize_name("..."), "flatcraft-job");
    assert_eq!(sanitize_name(""), "flatcraft-job");
    assert_eq!(sanitize_name("/etc/passwd"), "_etc_passwd");
    assert_eq!(sanitize_name(&"a".repeat(300)).len(), 100);
    for n in ["a/b", "a\\b", "a:b", "a\0b", "\u{e9}t\u{e9}"] {
        let s = sanitize_name(n);
        assert!(
            s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b)),
            "{n} -> {s}"
        );
        assert!(!s.starts_with('.'));
    }
}

#[test]
fn agent_job_names_never_reach_the_config_dir() {
    let d = dirs();
    let mut s = session(&d);
    import_square(&mut s, "square");
    for name in ["../mcp-token", "../../preferences", "/etc/passwd", ".."] {
        let r = s
            .execute("job.send", json!({ "name": name }), Origin::Agent)
            .unwrap();
        for f in sent_paths(&r) {
            assert_eq!(f.parent().unwrap(), d.out.path(), "{name}: {}", f.display());
        }
    }
    assert!(!d.config.path().join("mcp-token").exists());
    // Only FlatCraft's own cut log, which every completed send adds to,
    // with its lock file, the job pictures and the data of recent jobs, and
    // the machines the test saved, with the lock file their writes take.
    assert_eq!(
        files(d.config.path()),
        [
            flatcraft_engine::cutlog::THUMBNAIL_DIR,
            flatcraft_engine::cutlog::FILE,
            flatcraft_engine::cutlog::LOCK_FILE,
            flatcraft_engine::machines::FILE_NAME,
            flatcraft_engine::locks::MACHINES_LOCK,
            stored::DIR
        ],
        "{:?}",
        files(d.config.path())
    );
    // Named by the log's ids, never by the job.
    let mut kept: Vec<String> = flatcraft_engine::cutlog::read(d.config.path())
        .entries
        .iter()
        .flat_map(|e| {
            [stored::EXTENSION, stored::DESIGN_EXTENSION].map(|end| format!("{}.{end}", e.id))
        })
        .collect();
    kept.sort();
    assert_eq!(files(&d.config.path().join(stored::DIR)), kept);
}

/// A session whose File Output machine saves into `dir`.
fn session_into(d: &Dirs, dir: &Path) -> Session {
    let mut s = session_with(d, prefs(d), false);
    s.machines.list[0].save_to = Some(SaveTo::Remember(Some(dir.to_path_buf())));
    s
}

#[test]
fn agent_file_output_into_config_dir_is_refused() {
    let d = dirs();
    let mut s = session_into(&d, d.config.path());
    import_square(&mut s, "square");
    let before = files(d.config.path());
    let e = s
        .execute("job.send", json!({ "name": "preferences" }), Origin::Agent)
        .unwrap_err();
    assert!(matches!(e, CommandError::Refused(_)), "{e}");
    assert_eq!(files(d.config.path()), before);
    // The person may do it.
    s.execute("job.send", json!({ "name": "mine" }), Origin::User)
        .unwrap();
}

/// `<config dir>/output` is inside the config dir: no exception for
/// agents.
#[test]
fn agent_may_not_use_the_config_output_folder() {
    let d = dirs();
    let out = d.config.path().join("output");
    std::fs::create_dir(&out).unwrap();
    let mut s = session_into(&d, &out);
    import_square(&mut s, "square");
    let e = s
        .execute("job.send", json!({ "name": "job" }), Origin::Agent)
        .unwrap_err();
    assert!(e.to_string().contains("config directory"), "{e}");
    assert!(files(&out).is_empty());
}

#[test]
fn agent_cannot_write_into_config_dir() {
    let d = dirs();
    let mut s = session(&d);
    import_square(&mut s, "square");
    let token = d.config.path().join("mcp-token");
    let e = s
        .execute("project.save", json!({ "path": token }), Origin::Agent)
        .unwrap_err();
    assert!(matches!(e, CommandError::Refused(_)), "{e}");
    assert!(!token.exists());
}

// ---------------------------------------------------------------- gate

fn usb() -> TransportSpec {
    TransportSpec::Usb {
        vid: 0x0b4d,
        pid: 0x112b,
    }
}

fn file() -> TransportSpec {
    TransportSpec::File {
        extension: "gpgl".into(),
    }
}

fn with_agent_cuts() -> Preferences {
    Preferences {
        allow_agent_cuts: true,
        ..Preferences::default()
    }
}

#[test]
fn agent_headless_usb_refused() {
    assert_eq!(
        check_send(Origin::Agent, &usb(), &Preferences::default(), false),
        GateDecision::Refuse(
            "Agents may not start a job on a machine that moves a knife (a plotter or the test machine) in a headless session. Turn on 'Allow agents to start jobs' in the preferences.".into()
        )
    );
}

/// With a window, an agent's knife job is queued and waits at its start
/// check for the person.
#[test]
fn agent_ui_usb_waits_at_its_check() {
    for knife in [usb(), TransportSpec::Test] {
        assert_eq!(
            check_send(Origin::Agent, &knife, &Preferences::default(), true),
            GateDecision::Allow
        );
    }
    assert_ne!(
        check_send(
            Origin::Agent,
            &TransportSpec::Test,
            &Preferences::default(),
            false
        ),
        GateDecision::Allow,
        "headless, the test machine is a knife machine too"
    );
}

#[test]
fn agent_with_pref_allowed() {
    for ui in [false, true] {
        assert_eq!(
            check_send(Origin::Agent, &usb(), &with_agent_cuts(), ui),
            GateDecision::Allow
        );
    }
}

#[test]
fn agent_file_always_allowed() {
    for ui in [false, true] {
        for p in [Preferences::default(), with_agent_cuts()] {
            assert_eq!(
                check_send(Origin::Agent, &file(), &p, ui),
                GateDecision::Allow
            );
        }
    }
}

#[test]
fn user_usb_allowed() {
    for ui in [false, true] {
        assert_eq!(
            check_send(Origin::User, &usb(), &Preferences::default(), ui),
            GateDecision::Allow
        );
    }
}

// ---------------------------------------------------------------- USB and confirmation

/// The refusal of a send to a USB plotter preset no machine uses.
fn assert_no_usb_machine(e: &CommandError) {
    let CommandError::Refused(text) = e else {
        panic!("{e}")
    };
    assert!(
        text.starts_with("No machine uses the plotter preset"),
        "{text}"
    );
}

#[test]
fn a_usb_send_without_a_usb_machine_is_refused() {
    let d = dirs();
    let mut s = session(&d);
    import_square(&mut s, "square");
    run(
        &mut s,
        "job.set_plotter",
        json!({ "id": "silhouette-cameo-2" }),
    );
    let e = s.execute("job.send", json!({}), Origin::User).unwrap_err();
    assert_no_usb_machine(&e);
    assert!(files(d.out.path()).is_empty());
    assert!(s.jobs.byte_log().is_empty());
    assert!(s.jobs.jobs().is_empty());
}

#[test]
fn agent_headless_usb_send_is_refused_by_the_gate() {
    let d = dirs();
    let mut s = session(&d);
    import_square(&mut s, "square");
    run(
        &mut s,
        "job.set_plotter",
        json!({ "id": "silhouette-cameo-2" }),
    );
    let e = s.execute("job.send", json!({}), Origin::Agent).unwrap_err();
    let CommandError::Refused(msg) = &e else {
        panic!("{e}")
    };
    assert!(msg.contains("headless"), "{msg}");
}

#[test]
fn agent_with_pref_passes_the_usb_gate() {
    let d = dirs();
    let mut p = prefs(&d);
    p.allow_agent_cuts = true;
    // The gate reads the preference from the file.
    p.save(d.config.path()).unwrap();
    let mut s = session_with(&d, p, false);
    import_square(&mut s, "square");
    run(
        &mut s,
        "job.set_plotter",
        json!({ "id": "silhouette-cameo-2" }),
    );
    let e = s.execute("job.send", json!({}), Origin::Agent).unwrap_err();
    // Past the gate: the next refusal is the missing machine.
    assert_no_usb_machine(&e);
}

#[test]
fn agent_cannot_self_confirm() {
    let d = dirs();
    let mut s = session_with(&d, prefs(&d), true);
    import_square(&mut s, "square");
    run(
        &mut s,
        "job.set_plotter",
        json!({ "id": "silhouette-cameo-2" }),
    );
    let e = s
        .execute("job.send", json!({ "confirmed": true }), Origin::Agent)
        .unwrap_err();
    assert!(matches!(e, CommandError::InvalidParams(_)), "{e}");
    assert!(e.to_string().contains("confirmed"), "{e}");
    assert!(s.jobs.byte_log().is_empty());
    assert!(files(d.out.path()).is_empty());

    // Without it, nothing reaches a plotter no machine is for.
    let e = s
        .execute("job.send", json!({ "name": "wait" }), Origin::Agent)
        .unwrap_err();
    assert_no_usb_machine(&e);
    assert!(s.jobs.byte_log().is_empty());
    assert!(files(d.out.path()).is_empty());

    // No registry command confirms; jobs.start is refused for an agent
    // without the preference (see the commands tests).
    assert!(registry::all().iter().all(|c| !c.id().contains("confirm")));
}

// ---------------------------------------------------------------- preferences

#[test]
fn no_command_changes_preferences() {
    let d = dirs();
    for origin in [Origin::Agent, Origin::User] {
        for ui in [false, true] {
            let before = Preferences {
                // Not the default, so putting it back would show, too.
                hover_cards: HoverCards::AlwaysFull,
                handwriting: HandwritingPrefs {
                    last: HandId::parse("0123456789ab"),
                    hands: vec![Hand {
                        id: HandId::parse("0123456789ab").unwrap(),
                        name: "mine".into(),
                        passed: 1,
                        tries: 2,
                        sample: None,
                        letters_from: "mine".into(),
                        model: None,
                    }],
                },
                ..prefs(&d)
            };
            let mut s = session_with(&d, before.clone(), ui);
            import_square(&mut s, "square");
            for c in registry::all() {
                // Nobody but the person picks the hand that writes.
                let words = format!("{} {:?}", c.id(), c.params_schema()).to_lowercase();
                for field in ["handwriting_model", "own_model", "\"model\""] {
                    assert!(!words.contains(field), "{} names {field}", c.id());
                }
                let _ = s.execute(c.id(), json!({}), origin);
            }
            assert_eq!(s.prefs, before);
            assert!(!d.config.path().join("preferences.toml").exists());
        }
    }
}

#[test]
fn preferences_roundtrip() {
    let d = dirs();
    let p = Preferences {
        developer: true,
        ..prefs(&d)
    };
    p.save(d.config.path()).unwrap();
    assert_eq!(Preferences::load(d.config.path()), p);
}

/// A knife job that cannot be planned never queues: the agent gets the
/// reason at once.
#[test]
fn build_errors_go_straight_back_to_the_agent() {
    let d = dirs();
    let profiles = ProfileStore::load(d.config.path()).unwrap();
    let mut m = Machines::seeded(Some(d.out.path().to_path_buf()));
    let bench = m.add(
        &flatcraft_device::PresetInfo {
            id: "test-machine".into(),
            name: "Bench".into(),
            system: true,
            inherits: None,
            simulator: false,
            developer: true,
            import_hint: None,
        },
        false,
    );
    m.save(d.config.path()).unwrap();
    let p = Preferences {
        developer: true,
        ..prefs(&d)
    };
    let mut s = Session::new(profiles, p, true, d.config.path().to_path_buf());
    let e = s
        .execute("job.send", json!({ "machine_id": bench.0 }), Origin::Agent)
        .unwrap_err();
    assert_eq!(
        e,
        CommandError::Refused("Nothing to send: no visible object has cut paths.".into())
    );
    assert!(s.jobs.jobs().is_empty(), "nothing was queued");
}

#[test]
fn documents_have_stable_unique_ids() {
    let d = dirs();
    let mut s = session(&d);
    let first = s.doc().id();
    run(&mut s, "document.new", json!({}));
    let second = s.doc().id();
    assert!(second > first);
    run(&mut s, "document.switch", json!({ "index": 0 }));
    assert_eq!(s.doc().id(), first);
    import_square(&mut s, "square");
    assert_eq!(s.doc().id(), first);
}

// ---------------------------------------------------------------- profile problems

fn user_plotter(config: &Path, body: &str) {
    let plotters = config.join("plotters");
    std::fs::create_dir_all(&plotters).unwrap();
    std::fs::write(
        plotters.join("custom.toml"),
        format!(
            "id = \"custom\"\nname = \"Custom\"\ninherits = \"file-output-gpgl-cameo2\"\n{body}"
        ),
    )
    .unwrap();
}

#[test]
fn invalid_pipeline_settings_are_refused() {
    let d = dirs();
    user_plotter(d.config.path(), "flatten_tolerance_mm = 0.0\n");
    let mut s = session(&d);
    import_square(&mut s, "square");
    // The profile check refuses the preset before any job is built.
    let e = s
        .execute("job.set_plotter", json!({ "id": "custom" }), Origin::User)
        .unwrap_err();
    assert!(e.to_string().contains("flatten tolerance"), "{e}");
}

#[test]
fn a_relative_output_folder_is_refused() {
    let d = dirs();
    let mut s = session_into(&d, Path::new("relative/prefs"));
    import_square(&mut s, "square");
    let e = s.execute("job.send", json!({}), Origin::User).unwrap_err();
    let CommandError::Refused(msg) = &e else {
        panic!("{e}")
    };
    assert!(
        msg.contains("relative/prefs") && msg.contains("absolute"),
        "{msg}"
    );
    assert!(!Path::new("relative").exists());
}

#[test]
fn a_cloned_document_gets_a_new_id() {
    let d = dirs();
    let mut s = session(&d);
    import_square(&mut s, "square");
    let original = s.doc().id();
    let copy = s.doc().clone();
    assert_ne!(copy.id(), original);
}

#[test]
fn the_last_send_is_kept_apart_from_previews() {
    let d = dirs();
    let mut s = session(&d);
    import_square(&mut s, "square");
    assert_eq!(s.doc().last_sent_rev(), 0);
    run(&mut s, "job.preview", json!({}));
    assert_eq!(s.doc().last_sent_rev(), 0);
    assert!(s.doc().last_sent().is_none());
    run(&mut s, "job.send", json!({}));
    assert_eq!(s.doc().last_sent_rev(), 1);
    let sent = s.doc().last_sent().unwrap().clone();
    assert!(sent.sent.is_some());
    // A later preview replaces the last job, not the last send.
    run(&mut s, "job.set_overrides", json!({ "speed": 2 }));
    run(&mut s, "job.preview", json!({}));
    assert!(s.doc().last_job().unwrap().sent.is_none());
    assert!(std::sync::Arc::ptr_eq(s.doc().last_sent().unwrap(), &sent));
    assert_eq!(s.doc().last_sent_rev(), 1);
}

#[test]
fn travel_starts_at_the_media_corner_not_the_grid_origin() {
    let d = dirs();
    let mut s = session(&d);
    let plotter_id = s.doc().document.job.plotter_id.clone();
    let mut p = s.profiles.plotter(&plotter_id).unwrap();
    p.id = "shifted".into();
    p.name = "Shifted".into();
    let mat = p.media.iter_mut().find(|m| m.id == "mat-12x12").unwrap();
    mat.grid.origin_x_mm = 10.0;
    mat.grid.origin_y_mm = 20.0;
    mat.grid.width_mm = 280.0;
    mat.grid.height_mm = 280.0;
    s.profiles.save_user_plotter(&p, &plotter_id).unwrap();
    s.doc_mut().document.job.plotter_id = "shifted".into();
    import_square(&mut s, "square");
    let r = run(&mut s, "job.preview", json!({}));
    let plan = &s.doc().last_job().unwrap().plan;
    assert_eq!(plan.toolpaths.len(), 1);
    let first = plan.toolpaths[0].points[0];
    assert_eq!(
        plan.home,
        kurbo::Point::new(-10.0, -20.0),
        "viewers draw from here"
    );
    let expected = kurbo::Point::new(-10.0, -20.0).distance(first);
    let travel = r["travel_mm"].as_f64().unwrap();
    assert!((travel - expected).abs() < 1e-6, "{travel} vs {expected}");
}

/// Two pieces that a plain nearest-neighbour order cuts low-then-high-then
/// back: from the media corner the near one (feed band 1) comes first. With
/// feed bands the one in band 0 comes first.
const TWO_PIECES: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="200mm" height="100mm" viewBox="0 0 200 100"><rect x="0" y="60" width="5" height="5"/><rect x="150" y="10" width="5" height="5"/></svg>"#;

/// The largest y of each toolpath of the job, in cut order.
fn cut_order_tops(s: &mut Session, media: &str) -> Vec<f64> {
    run(s, "job.set_media", json!({ "id": media }));
    run(s, "job.preview", json!({}));
    let plan = &s.doc().last_job().unwrap().plan;
    plan.toolpaths
        .iter()
        .map(|t| t.points.iter().map(|p| p.y).fold(f64::MIN, f64::max))
        .collect()
}

#[test]
fn no_mat_media_turns_it_on() {
    let d = dirs();
    let mut s = session(&d);
    run(
        &mut s,
        "object.import_svg",
        json!({ "svg": TWO_PIECES, "name": "two" }),
    );
    let on_mat = cut_order_tops(&mut s, "mat-12x12");
    assert_eq!(on_mat.len(), 2);
    assert!(
        on_mat[0] > on_mat[1],
        "a mat keeps the nearest order: {on_mat:?}"
    );
    let no_mat = cut_order_tops(&mut s, "no-mat");
    assert_eq!(no_mat.len(), 2);
    assert!(
        no_mat[0] < no_mat[1],
        "no mat cuts in feed bands: {no_mat:?}"
    );
}

// ------------------------------------------------- folders at the write

/// A session on `config` whose File Output machine saves into `folder`,
/// with a square.
#[cfg(unix)]
fn saving_into(config: &Path, folder: PathBuf) -> Session {
    let profiles = ProfileStore::load(config).unwrap();
    Machines::seeded(Some(folder)).save(config).unwrap();
    let mut s = Session::new(
        profiles,
        Preferences::default(),
        false,
        config.to_path_buf(),
    );
    import_square(&mut s, "sq");
    s
}

/// The files in `dir` but the cut log and the job's data the send adds
/// there.
#[cfg(unix)]
fn listing(dir: &Path) -> Vec<String> {
    files(dir)
        .into_iter()
        .filter(|n| {
            !n.starts_with("cut-log")
                && n != flatcraft_engine::machines::FILE_NAME
                && !n.starts_with("machines.toml")
                && n != stored::DIR
        })
        .collect()
}

/// Carry from the click to the write: an agent's folder that is fine at
/// the click and is swapped for a link into the config dir before the
/// runner writes. The runner checks the folder again at the write, so
/// nothing lands in the config dir and the job fails with the reason.
#[cfg(unix)]
#[test]
fn an_agent_folder_swapped_for_a_link_after_the_click_is_refused_at_the_write() {
    let config = tempfile::tempdir().unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    let out = elsewhere.path().join("out");
    std::fs::create_dir(&out).unwrap();
    let mut s = saving_into(config.path(), out.clone());
    let before = listing(config.path());
    let (from, cfg) = (out.clone(), config.path().to_path_buf());
    s.jobs.set_pick_hook(move |_, _| {
        std::fs::remove_dir(&from).unwrap();
        std::os::unix::fs::symlink(&cfg, &from).unwrap();
    });
    let e = s
        .execute("job.send", json!({ "name": "swap" }), Origin::Agent)
        .unwrap_err();
    let CommandError::Failed(text) = &e else {
        panic!("{e}")
    };
    assert!(
        text.contains("agents may not write into the FlatCraft config directory"),
        "{text}"
    );
    // The path would show the account name.
    assert!(!text.contains(config.path().to_str().unwrap()), "{text}");
    assert_eq!(
        listing(config.path()),
        before,
        "nothing went into the config dir"
    );
}

/// A link in the output folder's path re-pointed into the config dir
/// after the runner checked and opened the folder: the job still goes to
/// the folder that was checked, and the reply names the folder as given.
#[cfg(unix)]
#[test]
fn a_link_re_pointed_after_the_check_does_not_redirect_file_output() {
    let config = tempfile::tempdir().unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    let real = elsewhere.path().join("real");
    std::fs::create_dir_all(real.join("jobs")).unwrap();
    let via = elsewhere.path().join("via");
    std::os::unix::fs::symlink(&real, &via).unwrap();
    let out = via.join("jobs");
    let mut s = saving_into(config.path(), out.clone());
    let cfg = config.path().to_path_buf();
    std::fs::create_dir(cfg.join("jobs")).unwrap();
    let link = via.clone();
    s.jobs.set_folder_hook(move |stage| {
        if stage == flatcraft_engine::jobs::runner::FolderStage::Opened {
            std::fs::remove_file(&link).unwrap();
            std::os::unix::fs::symlink(&cfg, &link).unwrap();
        }
    });
    let r = s
        .execute("job.send", json!({ "name": "swap" }), Origin::Agent)
        .unwrap();
    assert!(
        !config.path().join("jobs/swap.gpgl").exists(),
        "the job went through the re-pointed link"
    );
    assert!(real.join("jobs/swap.gpgl").exists());
    assert_eq!(
        sent_paths(&r)[0],
        out.join("swap.gpgl"),
        "the folder as given"
    );
}

/// A real output folder, moved away and replaced by a link to the config
/// dir after the runner opened it, does not redirect File Output: the
/// files land in the folder that was opened. Swapped after the check and
/// before the open, the open does not follow the link and the job fails.
#[cfg(unix)]
#[test]
fn a_folder_swapped_for_a_link_does_not_redirect_file_output() {
    use flatcraft_engine::jobs::runner::FolderStage;
    for stage in [FolderStage::Opened, FolderStage::Checked] {
        let config = tempfile::tempdir().unwrap();
        let elsewhere = tempfile::tempdir().unwrap();
        let real = elsewhere.path().join("real");
        std::fs::create_dir(&real).unwrap();
        let mut s = saving_into(config.path(), real.clone());
        let before = listing(config.path());
        let moved = elsewhere.path().join("moved");
        let (from, to, cfg) = (real.clone(), moved.clone(), config.path().to_path_buf());
        s.jobs.set_folder_hook(move |at| {
            if at == stage {
                std::fs::rename(&from, &to).unwrap();
                std::os::unix::fs::symlink(&cfg, &from).unwrap();
            }
        });
        let r = s.execute("job.send", json!({ "name": "swap" }), Origin::Agent);
        assert_eq!(
            listing(config.path()),
            before,
            "{stage:?}: the job went into the config dir"
        );
        match stage {
            FolderStage::Opened => {
                let r = r.unwrap();
                assert!(moved.join("swap.gpgl").is_file());
                assert_eq!(
                    sent_paths(&r)[0],
                    real.join("swap.gpgl"),
                    "the folder as given"
                );
            }
            FolderStage::Checked => {
                assert!(r.is_err(), "{r:?}");
                assert!(!moved.join("swap.gpgl").exists());
            }
        }
    }
}

/// Errors name the output folder as the person set it, not the folder
/// it resolves to.
#[cfg(unix)]
#[test]
fn file_output_errors_name_the_folder_as_given() {
    let config = tempfile::tempdir().unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    let real = elsewhere.path().join("real");
    std::fs::create_dir(&real).unwrap();
    // A file where the job folder should be: creating it fails.
    std::fs::write(real.join("jobs"), "not a folder").unwrap();
    let via = elsewhere.path().join("via");
    std::os::unix::fs::symlink(&real, &via).unwrap();
    let mut s = saving_into(config.path(), via.join("jobs"));
    let e = s
        .execute("job.send", json!({ "name": "named" }), Origin::User)
        .unwrap_err()
        .to_string();
    assert!(e.contains(&via.join("jobs").display().to_string()), "{e}");
    assert!(!e.contains("real"), "{e}");
}

/// An output folder an agent names with a `..` after a folder that does
/// not exist is refused, not guessed.
#[cfg(unix)]
#[test]
fn an_unresolvable_output_folder_is_not_guessed() {
    let config = tempfile::tempdir().unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    std::os::unix::fs::symlink(config.path(), elsewhere.path().join("cfglink")).unwrap();
    let dir = elsewhere.path().join("cfglink/nonexist/../jobs");
    let mut s = saving_into(config.path(), dir);
    let e = s
        .execute("job.send", json!({ "name": "dots" }), Origin::Agent)
        .unwrap_err();
    assert!(matches!(e, CommandError::Refused(_)), "{e}");
    assert!(!config.path().join("jobs").exists());
}

/// An agent's job name cannot turn the start check's title around or
/// hide text: bidi and other invisible format characters are dropped.
#[test]
fn a_job_name_drops_bidi_and_format_characters() {
    use flatcraft_engine::job::display_name;
    assert_eq!(display_name("tags\u{202E}gnp.exe"), "tagsgnp.exe");
    assert_eq!(
        display_name("\u{2066}Rocket\u{2069} tags\u{200B}\u{00AD}"),
        "Rocket tags"
    );
    assert_eq!(display_name("\u{202E}\u{FEFF}"), "flatcraft-job");
    // What a name needs stays: letters, umlauts, emoji with joiners.
    assert_eq!(
        display_name("Anhänger 👩\u{200D}🔧"),
        "Anhänger 👩\u{200D}🔧"
    );
}

#[test]
fn a_new_material_clears_the_overrides_in_one_step() {
    let d = dirs();
    let mut s = session(&d);
    run(
        &mut s,
        "job.set_material",
        json!({ "id": "cardstock-light" }),
    );
    run(
        &mut s,
        "job.set_overrides",
        json!({ "force": 20, "passes": 2 }),
    );
    let steps = s.doc().undo.undo_len();
    let r = run(&mut s, "job.set_material", json!({ "id": "copy-paper" }));
    assert_eq!(r["cleared_overrides"], json!(["force", "passes"]));
    assert_eq!(r["material_id"], "copy-paper");
    let p = s.doc().document.job.primary().clone();
    assert_eq!((p.speed, p.force, p.passes), (None, None, None));
    assert_eq!(s.doc().undo.undo_len(), steps + 1);
    run(&mut s, "edit.undo", json!({}));
    let p = s.doc().document.job.primary().clone();
    assert_eq!(p.material_id, "cardstock-light");
    assert_eq!((p.force, p.passes), (Some(20), Some(2)));
}

#[test]
fn the_same_material_again_changes_nothing() {
    let d = dirs();
    let mut s = session(&d);
    run(
        &mut s,
        "job.set_material",
        json!({ "id": "cardstock-light" }),
    );
    run(&mut s, "job.set_overrides", json!({ "force": 20 }));
    let steps = s.doc().undo.undo_len();
    let r = run(
        &mut s,
        "job.set_material",
        json!({ "id": "cardstock-light" }),
    );
    assert_eq!(r["cleared_overrides"], json!([]));
    assert_eq!(s.doc().document.job.primary().force, Some(20));
    assert_eq!(s.doc().undo.undo_len(), steps);
}

// ------------------------------------------------- the material database

mod materials_db {
    use super::*;
    use crate::common;
    use flatcraft_engine::cutlog;
    use flatcraft_engine::jobs::check::values_line;
    use flatcraft_engine::jobs::{FrozenJob, freeze};
    use flatcraft_engine::machines::Machine;
    use flatcraft_materials::ValueSource;
    use flatcraft_materials::facts::CutIntent;
    use flatcraft_materials::resolved::NO_DATA;

    fn file_output(s: &Session) -> Machine {
        s.machines.list[0].clone()
    }

    fn frozen(s: &Session, machine: &Machine) -> FrozenJob {
        freeze(s, s.doc().id(), machine, None, None)
            .unwrap_or_else(|e| panic!("freeze failed: {e}"))
    }

    /// A rated send of `material` (of its own type) at blade `depth`,
    /// speed 5, one pass, on the machine `machine_id` (a Cameo 2).
    fn result_line(material: &str, machine_id: &str, depth: u8, force: u8) -> Value {
        json!({
            "kind": "result",
            "record": {
                "schema": 1, "app": "0.1.0", "type": material,
                "machine": "silhouette-cameo-2", "mapping": "2026-11-30",
                "blade": "silhouette-ratchet", "blade_depth": depth,
                "cut_intent": "through", "date": "2026-12", "origin": "send",
                "cut": [{ "speed": 5, "force": force, "passes": 1, "result": "worked" }],
            },
            "local": {
                "id": format!("r-{material}-{force}"), "machine_id": machine_id,
                "material": material, "at": "2026-12-01T10:00:00Z",
            },
        })
    }

    fn append(d: &Dirs, line: &Value) {
        use std::io::Write;
        let mut f = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(d.config.path().join(cutlog::FILE))
            .unwrap();
        writeln!(f, "{line}").unwrap();
    }

    /// A square on File Output and `material`.
    fn ready(d: &Dirs, material: &str) -> Session {
        let mut s = session(d);
        import_square(&mut s, "sq");
        run(
            &mut s,
            "job.set_plotter",
            json!({ "id": "file-output-gpgl-cameo2" }),
        );
        run(&mut s, "job.set_material", json!({ "id": material }));
        s
    }

    #[test]
    fn freeze_uses_your_setting_else_the_suggestion_for_the_target_machine() {
        let d = dirs();
        let mut s = ready(&d, "copy-paper");
        let machine = file_output(&s);
        // Nothing cut yet: the start value, as a suggestion.
        let job = frozen(&s, &machine);
        let st = &job.steps[0];
        assert_eq!((st.speed, st.force, st.passes), (10, 15, 1));
        assert_eq!(st.source, ValueSource::Suggestion);
        assert_eq!(st.blade_depth, Some(2));
        let preview = run(&mut s, "job.preview", json!({}));
        assert_eq!(preview["settings"]["force"], 15, "{preview}");
        // A cut that worked on another machine is no setting of this one.
        append(&d, &result_line("copy-paper", "m-other", 2, 14));
        assert_eq!(
            frozen(&s, &machine).steps[0].source,
            ValueSource::Suggestion
        );
        // One on this machine is your setting, and the next cut uses it
        // at once: the new result line changes the cached values too.
        append(&d, &result_line("copy-paper", &machine.id.0, 2, 14));
        let st = &frozen(&s, &machine).steps[0];
        assert_eq!((st.force, st.source), (14, ValueSource::Setting));
        let preview = run(&mut s, "job.preview", json!({}));
        assert_eq!(preview["settings"]["force"], 14, "{preview}");
    }

    #[test]
    fn step_overrides_win_over_your_setting() {
        let d = dirs();
        let mut s = ready(&d, "copy-paper");
        let machine = file_output(&s);
        append(&d, &result_line("copy-paper", &machine.id.0, 2, 14));
        assert_eq!(frozen(&s, &machine).steps[0].force, 14);
        run(&mut s, "job.set_overrides", json!({ "force": 11 }));
        let st = &frozen(&s, &machine).steps[0];
        assert_eq!((st.force, st.source), (11, ValueSource::Override));
        // The same value as your setting is no override.
        run(&mut s, "job.set_overrides", json!({ "force": 14 }));
        assert_eq!(frozen(&s, &machine).steps[0].source, ValueSource::Setting);
    }

    #[test]
    fn the_cut_log_entry_records_blade_depth_and_intent() {
        let d = dirs();
        let mut s = ready(&d, "adhesive-vinyl-permanent");
        let resolved = common::resolved(&s, "adhesive-vinyl-permanent");
        run(&mut s, "job.send", json!({}));
        let log = cutlog::read(d.config.path());
        let e = log.entries.last().unwrap();
        assert_eq!(e.blade.as_deref(), Some("silhouette-ratchet"));
        assert_eq!(e.blade_depth, resolved.blade_depth);
        assert_eq!(e.blade_depth, Some(1));
        assert_eq!(e.cut_intent, Some(CutIntent::Kiss));
        assert_eq!(e.steps[0].blade.as_deref(), Some("silhouette-ratchet"));
        assert_eq!(e.steps[0].cut_intent, Some(CutIntent::Kiss));
        // The step's own blade setting wins over the material's depth.
        let id = s.doc().document.job.primary().id.0;
        run(&mut s, "steps.set", json!({ "id": id, "blade_setting": 3 }));
        run(&mut s, "job.send", json!({}));
        let log = cutlog::read(d.config.path());
        let e = log.entries.last().unwrap();
        assert_eq!(e.blade_depth, Some(3));
        assert_eq!(e.steps[0].blade_depth, Some(3));
    }

    #[test]
    fn passes_or_a_blade_of_the_step_are_set_by_hand() {
        let d = dirs();
        let mut s = ready(&d, "copy-paper");
        let machine = file_output(&s);
        let id = s.doc().document.job.primary().id.0;
        run(
            &mut s,
            "steps.set",
            json!({ "id": id, "passes": 2, "blade_setting": 3 }),
        );
        let job = frozen(&s, &machine);
        let st = &job.steps[0];
        assert_eq!((st.passes, st.blade_depth), (2, Some(3)));
        // The values come from the step's own pool, but they differ from
        // what the material gives without them: set by hand, as the Job
        // card says (it compares values, not where they come from).
        assert_eq!(st.source, ValueSource::Override);
        assert!(
            values_line(st).ends_with("(set by hand)"),
            "{}",
            values_line(st)
        );
        let doc = &s.doc().document;
        let m = s.resolve_step(doc, doc.job.primary()).unwrap();
        assert_eq!((m.passes, m.blade_depth), (2, Some(3)));
        // A blade setting and passes equal to the material's own are no
        // change.
        let plain = {
            let mut p = doc.job.primary().clone();
            p.passes = None;
            p.blade_setting = None;
            s.resolve_step(doc, &p).unwrap()
        };
        run(
            &mut s,
            "steps.set",
            json!({ "id": id, "passes": plain.passes, "blade_setting": plain.blade_depth }),
        );
        let job = frozen(&s, &machine);
        assert_eq!(job.steps[0].source, ValueSource::Suggestion);
    }

    #[test]
    fn the_start_check_names_the_source() {
        let d = dirs();
        let mut s = ready(&d, "adhesive-vinyl-permanent");
        let machine = file_output(&s);
        append(
            &d,
            &result_line("adhesive-vinyl-permanent", &machine.id.0, 1, 10),
        );
        let job = frozen(&s, &machine);
        assert_eq!(
            values_line(&job.steps[0]),
            "Adhesive vinyl (permanent): speed 5, force 10, 1 pass, blade 1 (your setting)"
        );
        run(&mut s, "job.set_overrides", json!({ "force": 11 }));
        let job = frozen(&s, &machine);
        assert_eq!(
            values_line(&job.steps[0]),
            "Adhesive vinyl (permanent): speed 5, force 11, 1 pass, blade 1 (set by hand)"
        );
        // jobs.get shows the check as JSON: the line and the source.
        let check = flatcraft_engine::jobs::check::build(
            flatcraft_engine::jobs::CheckReason::Start,
            &job,
            "File Output",
            true,
            0,
            &flatcraft_engine::jobs::Setup::default(),
        );
        let v = serde_json::to_value(&check).unwrap();
        assert_eq!(v["source"], "override", "{v}");
        assert_eq!(v["values"], values_line(&job.steps[0]));
        // An export machine: the other app sets the values.
        let mut m = Machines::load(d.config.path());
        let cricut = m.add(
            &flatcraft_device::PresetInfo {
                id: "cricut-design-space-svg".into(),
                name: "Cricut".into(),
                system: true,
                inherits: None,
                simulator: false,
                developer: false,
                import_hint: None,
            },
            true,
        );
        let export = m.list.iter().find(|x| x.id == cricut).unwrap().clone();
        let job = frozen(&s, &export);
        assert_eq!(values_line(&job.steps[0]), "Adhesive vinyl (permanent)");
    }

    #[test]
    fn a_force_ladder_cuts_a_material_without_data() {
        let d = dirs();
        common::own_type(
            d.config.path(),
            "copy-paper",
            "own-mystery-0001",
            "Mystery",
            |t| t.split("[[start]]").next().unwrap().to_string(),
        );
        let mut s = session(&d);
        run(
            &mut s,
            "job.set_plotter",
            json!({ "id": "file-output-gpgl-cameo2" }),
        );
        run(
            &mut s,
            "job.set_material",
            json!({ "id": "own-mystery-0001" }),
        );
        let id = run(
            &mut s,
            "tools.test_patterns",
            json!({ "tests": ["force_ladder"] }),
        )["id"]
            .as_u64()
            .unwrap();
        run(
            &mut s,
            "object.set_test_pattern",
            json!({ "id": id, "ladder": { "start_force": 4, "step": 2, "count": 3 } }),
        );
        // Every run sets its own force: the ladder is how a legend starts.
        let job = frozen(&s, &file_output(&s));
        let forces: Vec<u8> = job.steps.iter().map(|st| st.force).collect();
        assert_eq!(forces, [4, 6, 8]);
    }

    #[test]
    fn every_new_step_names_its_type_and_name() {
        let d = dirs();
        let mut s = session(&d);
        run(&mut s, "document.new", json!({}));
        let named = |s: &Session| {
            s.doc()
                .document
                .job
                .steps
                .iter()
                .map(|st| {
                    (
                        st.material_id.clone(),
                        st.material_type.clone(),
                        st.material_name.clone(),
                    )
                })
                .collect::<Vec<_>>()
        };
        let paper = (
            "copy-paper".to_string(),
            "copy-paper".to_string(),
            "Copy paper".to_string(),
        );
        assert_eq!(named(&s), std::slice::from_ref(&paper));
        run(&mut s, "steps.add", json!({}));
        assert_eq!(named(&s), [paper.clone(), paper.clone()]);
        run(
            &mut s,
            "job.set_material",
            json!({ "id": "orafol-oracal-651-eu", "step": 2 }),
        );
        assert_eq!(
            named(&s)[1],
            (
                "orafol-oracal-651-eu".to_string(),
                "adhesive-vinyl-permanent".to_string(),
                "ORACAL 651 (EU)".to_string(),
            )
        );
    }

    #[test]
    fn a_material_without_data_is_refused_at_send_but_not_on_an_export() {
        let d = dirs();
        common::own_type(
            d.config.path(),
            "copy-paper",
            "own-mystery-0001",
            "Mystery",
            |t| t.split("[[start]]").next().unwrap().to_string(),
        );
        let mut s = ready(&d, "own-mystery-0001");
        let machine = file_output(&s);
        let e = freeze(&s, s.doc().id(), &machine, None, None).unwrap_err();
        assert_eq!(e, CommandError::Refused(NO_DATA.into()));
        let e = s.execute("job.send", json!({}), Origin::User).unwrap_err();
        assert_eq!(e, CommandError::Refused(NO_DATA.into()));
        assert!(files(d.out.path()).is_empty(), "nothing was written");
        // An export machine needs no values: the other app sets them.
        let mut m = Machines::load(d.config.path());
        let cricut = m.add(
            &flatcraft_device::PresetInfo {
                id: "cricut-design-space-svg".into(),
                name: "Cricut".into(),
                system: true,
                inherits: None,
                simulator: false,
                developer: false,
                import_hint: None,
            },
            true,
        );
        let export = m.list.iter().find(|x| x.id == cricut).unwrap().clone();
        let job = freeze(&s, s.doc().id(), &export, None, None).unwrap();
        assert_eq!(job.steps[0].source, ValueSource::NoMachine);
        // A pen draws whatever the material.
        let id = s.doc().document.job.primary().id.0;
        run(&mut s, "steps.set", json!({ "id": id, "tool": "pen" }));
        assert!(freeze(&s, s.doc().id(), &machine, None, None).is_ok());
        run(&mut s, "steps.set", json!({ "id": id, "tool": "blade" }));
        // A speed of its own gives no force: never an invented one.
        // (The pen left its own force behind: cleared first.)
        run(
            &mut s,
            "job.set_overrides",
            json!({ "speed": 3, "force": null }),
        );
        assert_eq!(s.doc().document.job.primary().force, None);
        let e = freeze(&s, s.doc().id(), &machine, None, None).unwrap_err();
        assert_eq!(e, CommandError::Refused(NO_DATA.into()));
        // A force set by hand is a value to cut with.
        run(&mut s, "job.set_overrides", json!({ "force": 9 }));
        assert!(freeze(&s, s.doc().id(), &machine, None, None).is_ok());
    }
}

#[test]
fn left_out_names_hidden_and_skipped_objects() {
    use flatcraft_core::document::ObjectId;
    use flatcraft_engine::job::LeftOutKind;
    let d = dirs();
    let mut s = session(&d);
    import_square(&mut s, "a");
    let b = import_square(&mut s, "b");
    let c = import_square(&mut s, "c");
    run(
        &mut s,
        "object.set_visible",
        json!({ "ids": [b], "visible": false }),
    );
    run(
        &mut s,
        "object.set_cut",
        json!({ "ids": [c], "cut": false }),
    );
    let r = flatcraft_engine::job::build(&s).unwrap();
    assert_eq!(r.left_out.len(), 2, "{:?}", r.left_out);
    let hidden = &r.left_out[0];
    assert_eq!(hidden.kind, LeftOutKind::Hidden);
    assert_eq!(hidden.id, ObjectId(b));
    assert_eq!(hidden.name, "b");
    assert_eq!(
        r.warnings[hidden.warning],
        "'b' is hidden and will not be cut."
    );
    let skipped = &r.left_out[1];
    assert_eq!(skipped.kind, LeftOutKind::Skipped);
    assert_eq!(skipped.id, ObjectId(c));
    assert_eq!(skipped.name, "c");
    assert_eq!(
        r.warnings[skipped.warning],
        "'c' is skipped and will not be cut."
    );
    // The MCP side is unchanged: both are still choice warnings.
    assert_eq!(r.choice_warnings, 2);
}

#[test]
fn left_out_indexes_point_past_an_earlier_warning() {
    use flatcraft_engine::job::LeftOutKind;
    let d = dirs();
    let mut s = session(&d);
    import_square(&mut s, "a");
    let b = import_square(&mut s, "b");
    let c = import_square(&mut s, "c");
    run(
        &mut s,
        "object.set_visible",
        json!({ "ids": [b], "visible": false }),
    );
    run(
        &mut s,
        "object.set_cut",
        json!({ "ids": [c], "cut": false }),
    );
    // A mat nobody has: its warning comes first.
    s.doc_mut().document.job.media_id = "a-mat-nobody-has".into();
    let r = flatcraft_engine::job::build(&s).unwrap();
    assert!(
        r.warnings[0].starts_with("The mat 'a-mat-nobody-has'"),
        "{:?}",
        r.warnings
    );
    let hidden = &r.left_out[0];
    assert_eq!(hidden.kind, LeftOutKind::Hidden);
    assert_eq!(hidden.warning, 1);
    assert_eq!(
        r.warnings[hidden.warning],
        "'b' is hidden and will not be cut."
    );
    let skipped = &r.left_out[1];
    assert_eq!(skipped.kind, LeftOutKind::Skipped);
    assert_eq!(skipped.warning, 2);
    assert_eq!(
        r.warnings[skipped.warning],
        "'c' is skipped and will not be cut."
    );
}
