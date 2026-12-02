//! Job building, File Output and the send gate.

use std::path::{Path, PathBuf};
use std::time::Instant;

use flatcraft_device::gpgl::check_safe;
use flatcraft_device::{ProfileStore, TransportSpec};
use flatcraft_engine::gate::{GateDecision, check_send};
use flatcraft_engine::job::{output_dir, sanitize_name};
use flatcraft_engine::prefs::Preferences;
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

fn prefs(d: &Dirs) -> Preferences {
    Preferences {
        output_dir: Some(d.out.path().to_path_buf()),
        ..Preferences::default()
    }
}

fn session_with(d: &Dirs, prefs: Preferences, has_ui: bool) -> Session {
    let profiles = ProfileStore::load(d.config.path()).unwrap();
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

    // The session byte log has the job, and last_job remembers the send.
    let logged: Vec<u8> = s.byte_log.entries().flat_map(|e| e.bytes.clone()).collect();
    assert_eq!(logged, bytes);
    let last = s.doc().last_job().unwrap();
    assert_eq!(last.job.bytes, bytes);
    assert_eq!(last.sent.as_ref().unwrap().files, paths);
    assert!(last.plan.cut_mm > 119.0, "{}", last.plan.cut_mm);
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
    assert_eq!(r["settings"]["speed"], 5);
    assert_eq!(r["settings"]["force"], 10);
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
            "Nothing to cut: no visible object has cut paths. 'square' is skipped and will not be cut."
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
        CommandError::Refused("Nothing to cut: no visible object has cut paths.".into())
    );
    assert!(files(d.out.path()).is_empty());
    assert!(s.byte_log.is_empty());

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
            "Nothing to cut: no visible object has cut paths. 'square' is hidden and will not be cut."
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
            "Nothing to cut: the only cut path is shorter than half a plotter step (0.025 mm)."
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
        "Nothing to cut: the only cut path is shorter than half a plotter step (0.025 mm)."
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
fn output_dir_fallback_chain() {
    let cfg = Path::new("/cfg");
    let p = Path::new("/profile");
    let pref = Path::new("/pref");
    let docs = Path::new("/docs");
    assert_eq!(output_dir(Some(p), Some(pref), Some(docs), cfg), p);
    assert_eq!(output_dir(None, Some(pref), Some(docs), cfg), pref);
    assert_eq!(
        output_dir(None, None, Some(docs), cfg),
        docs.join("FlatCraft Output")
    );
    assert_eq!(output_dir(None, None, None, cfg), cfg.join("output"));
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
    // and its lock file.
    assert_eq!(
        files(d.config.path()),
        [
            flatcraft_engine::cutlog::FILE,
            flatcraft_engine::cutlog::LOCK_FILE
        ],
        "{:?}",
        files(d.config.path())
    );
}

/// A user plotter preset that writes File Output into `dir`.
fn file_plotter_into(config: &Path, dir: &Path, ext: &str) {
    let plotters = config.join("plotters");
    std::fs::create_dir_all(&plotters).unwrap();
    std::fs::write(
        plotters.join("into-config.toml"),
        format!(
            "id = \"into-config\"\nname = \"Into config\"\ninherits = \"silhouette-cameo-2\"\ntransport = {{ File = {{ directory = {:?}, extension = \"{ext}\" }} }}\n",
            dir.to_str().unwrap()
        ),
    )
    .unwrap();
}

#[test]
fn agent_file_output_into_config_dir_is_refused() {
    let d = dirs();
    file_plotter_into(d.config.path(), d.config.path(), "toml");
    let mut s = session(&d);
    import_square(&mut s, "square");
    run(&mut s, "job.set_plotter", json!({ "id": "into-config" }));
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

#[test]
fn agent_may_use_the_config_output_fallback() {
    let d = dirs();
    let out = d.config.path().join("output");
    file_plotter_into(d.config.path(), &out, "gpgl");
    let mut s = session(&d);
    import_square(&mut s, "square");
    run(&mut s, "job.set_plotter", json!({ "id": "into-config" }));
    let r = s
        .execute("job.send", json!({ "name": "job" }), Origin::Agent)
        .unwrap();
    assert_eq!(sent_paths(&r)[0], out.join("job.gpgl"));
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
        directory: None,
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
            "Agents may not start USB cuts in a headless session. Turn on 'Allow agents to start cuts' in the preferences.".into()
        )
    );
}

#[test]
fn agent_ui_usb_needs_confirmation() {
    assert_eq!(
        check_send(Origin::Agent, &usb(), &Preferences::default(), true),
        GateDecision::NeedsConfirmation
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

#[test]
fn usb_send_reports_not_available_in_m1() {
    let d = dirs();
    let mut s = session(&d);
    import_square(&mut s, "square");
    run(
        &mut s,
        "job.set_plotter",
        json!({ "id": "silhouette-cameo-2" }),
    );
    let e = s.execute("job.send", json!({}), Origin::User).unwrap_err();
    assert_eq!(
        e,
        CommandError::Refused(flatcraft_engine::job::USB_NOT_AVAILABLE.into())
    );
    assert!(files(d.out.path()).is_empty());
    assert!(s.byte_log.is_empty());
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
    assert!(s.pending_send().is_none());
}

#[test]
fn agent_with_pref_reaches_the_usb_transport() {
    let d = dirs();
    let mut p = prefs(&d);
    p.allow_agent_cuts = true;
    let mut s = session_with(&d, p, false);
    import_square(&mut s, "square");
    run(
        &mut s,
        "job.set_plotter",
        json!({ "id": "silhouette-cameo-2" }),
    );
    let e = s.execute("job.send", json!({}), Origin::Agent).unwrap_err();
    assert_eq!(
        e,
        CommandError::Refused(flatcraft_engine::job::USB_NOT_AVAILABLE.into())
    );
    assert!(s.pending_send().is_none());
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
    assert!(s.pending_send().is_none());
    assert!(s.byte_log.is_empty());
    assert!(files(d.out.path()).is_empty());

    // Without it, the send waits for the person.
    let e = s
        .execute("job.send", json!({ "name": "wait" }), Origin::Agent)
        .unwrap_err();
    assert_eq!(
        e,
        CommandError::Refused("Waiting for confirmation in the FlatCraft window.".into())
    );
    let pending = s.pending_send().cloned().unwrap();
    assert_eq!(pending.name, "wait");
    assert!(s.byte_log.is_empty());
    assert!(files(d.out.path()).is_empty());

    // Sending again replaces the pending request; it never sends.
    s.execute("job.send", json!({ "name": "again" }), Origin::Agent)
        .unwrap_err();
    let newer = s.pending_send().cloned().unwrap();
    assert_ne!(newer.id, pending.id);
    assert_eq!(newer.name, "again");

    // No registry command confirms.
    assert!(registry::all().iter().all(|c| !c.id().contains("confirm")));

    // A wrong id changes nothing.
    let e = s.confirm_pending(pending.id, Instant::now()).unwrap_err();
    assert!(matches!(e, CommandError::NotFound(_)), "{e}");
    assert_eq!(s.pending_send(), Some(&newer));

    // The GUI confirms: it runs as the user and reaches the USB transport.
    let e = s.confirm_pending(newer.id, Instant::now()).unwrap_err();
    assert_eq!(
        e,
        CommandError::Refused(flatcraft_engine::job::USB_NOT_AVAILABLE.into())
    );
    assert!(s.pending_send().is_none());
    let e = s.confirm_pending(newer.id, Instant::now()).unwrap_err();
    assert!(matches!(e, CommandError::NotFound(_)), "{e}");
}

// ---------------------------------------------------------------- preferences

#[test]
fn no_command_changes_preferences() {
    let d = dirs();
    for origin in [Origin::Agent, Origin::User] {
        for ui in [false, true] {
            let before = prefs(&d);
            let mut s = session_with(&d, before.clone(), ui);
            import_square(&mut s, "square");
            for c in registry::all() {
                let _ = s.execute(c.id(), json!({}), origin);
            }
            assert_eq!(s.prefs, before);
            assert!(!d.config.path().join("preferences.toml").exists());
        }
    }
}

#[test]
fn preferences_output_dir_roundtrips() {
    let d = dirs();
    let p = prefs(&d);
    p.save(d.config.path()).unwrap();
    assert_eq!(Preferences::load(d.config.path()), p);
    let none = Preferences::default();
    none.save(d.config.path()).unwrap();
    assert_eq!(Preferences::load(d.config.path()).output_dir, None);
}

// ---------------------------------------------------------------- confirmation snapshot

fn bytes_have(bytes: &[u8], needle: &[u8]) -> bool {
    bytes.windows(needle.len()).any(|w| w == needle)
}

/// A session with a window, the USB plotter, a square and speed 3, force 20.
fn usb_ui_session(d: &Dirs) -> Session {
    let mut s = session_with(d, prefs(d), true);
    import_square(&mut s, "square");
    run(
        &mut s,
        "job.set_plotter",
        json!({ "id": "silhouette-cameo-2" }),
    );
    run(
        &mut s,
        "job.set_overrides",
        json!({ "speed": 3, "force": 20 }),
    );
    s
}

fn request(s: &mut Session) -> u64 {
    let e = s
        .execute("job.send", json!({ "name": "snap" }), Origin::Agent)
        .unwrap_err();
    assert_eq!(
        e,
        CommandError::Refused("Waiting for confirmation in the FlatCraft window.".into())
    );
    s.pending_send().unwrap().id
}

#[test]
fn confirm_sends_the_snapshot_not_the_current_document() {
    let d = dirs();
    let mut s = usb_ui_session(&d);
    let id = request(&mut s);
    let snapshot = s.pending_send().cloned().unwrap();
    assert!(bytes_have(&snapshot.job.bytes, b"!3\x03"));
    assert!(bytes_have(&snapshot.job.bytes, b"FX20\x03"));
    check_safe(&snapshot.job.bytes).unwrap();
    assert_eq!(snapshot.plotter_id, "silhouette-cameo-2");
    assert!(matches!(snapshot.transport, TransportSpec::Usb { .. }));
    assert_eq!(snapshot.doc, s.doc().id());
    assert_eq!(snapshot.summary.toolpaths, 1);
    assert_eq!((snapshot.summary.speed, snapshot.summary.force), (3, 20));
    assert_eq!(snapshot.summary.passes, 1);
    assert!(snapshot.summary.cut_mm > 119.0);

    // The agent raises the force and empties the document after asking.
    run(&mut s, "job.set_overrides", json!({ "force": 30 }));
    let ids: Vec<u64> = s.doc().document.objects.iter().map(|o| o.id.0).collect();
    run(&mut s, "object.delete", json!({ "ids": ids }));
    assert!(s.doc().document.objects.is_empty());
    assert_eq!(s.pending_send().unwrap().job.bytes, snapshot.job.bytes);

    // Confirming sends the snapshot: it reaches the USB transport and never rebuilds.
    let e = s.confirm_pending(id, Instant::now()).unwrap_err();
    assert_eq!(
        e,
        CommandError::Refused(flatcraft_engine::job::USB_NOT_AVAILABLE.into())
    );
    assert!(s.pending_send().is_none());
    assert!(files(d.out.path()).is_empty());
}

#[test]
fn build_errors_go_straight_back_to_the_agent() {
    let d = dirs();
    let mut s = session_with(&d, prefs(&d), true);
    run(
        &mut s,
        "job.set_plotter",
        json!({ "id": "silhouette-cameo-2" }),
    );
    let e = s.execute("job.send", json!({}), Origin::Agent).unwrap_err();
    assert_eq!(
        e,
        CommandError::Refused("Nothing to cut: no visible object has cut paths.".into())
    );
    assert!(s.pending_send().is_none());
}

#[test]
fn closing_the_requesting_document_drops_the_pending_send() {
    let d = dirs();
    let mut s = usb_ui_session(&d);
    request(&mut s);
    run(&mut s, "document.new", json!({}));
    assert!(s.pending_send().is_some());
    run(
        &mut s,
        "document.close",
        json!({ "index": 0, "discard_changes": true }),
    );
    assert!(s.pending_send().is_none());
}

#[test]
fn switching_documents_keeps_the_snapshot() {
    let d = dirs();
    let mut s = usb_ui_session(&d);
    let id = request(&mut s);
    let bytes = s.pending_send().unwrap().job.bytes.clone();
    run(&mut s, "document.new", json!({}));
    assert_eq!(s.active, 1);
    assert!(s.doc().document.objects.is_empty());
    assert_eq!(s.pending_send().unwrap().job.bytes, bytes);
    let e = s.confirm_pending(id, Instant::now()).unwrap_err();
    assert_eq!(
        e,
        CommandError::Refused(flatcraft_engine::job::USB_NOT_AVAILABLE.into())
    );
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
fn relative_output_directory_is_refused() {
    let d = dirs();
    user_plotter(
        d.config.path(),
        "transport = { File = { directory = \"relative/out\", extension = \"gpgl\" } }\n",
    );
    let mut s = session(&d);
    import_square(&mut s, "square");
    run(&mut s, "job.set_plotter", json!({ "id": "custom" }));
    let e = s.execute("job.send", json!({}), Origin::User).unwrap_err();
    let CommandError::Refused(msg) = &e else {
        panic!("{e}")
    };
    assert!(msg.contains("relative/out"), "{msg}");
    assert!(msg.contains("absolute"), "{msg}");
    assert!(!Path::new("relative").exists());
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
fn only_the_picked_output_folder_must_be_absolute() {
    let d = dirs();
    let profile_out = d.out.path().join("from-profile");
    user_plotter(
        d.config.path(),
        &format!(
            "transport = {{ File = {{ directory = {:?}, extension = \"gpgl\" }} }}\n",
            profile_out.to_str().unwrap()
        ),
    );
    let mut p = prefs(&d);
    p.output_dir = Some(PathBuf::from("relative/prefs"));
    let mut s = session_with(&d, p, false);
    import_square(&mut s, "square");

    // The default plotter uses the relative preference: refused.
    let e = s.execute("job.send", json!({}), Origin::User).unwrap_err();
    let CommandError::Refused(msg) = &e else {
        panic!("{e}")
    };
    assert!(
        msg.contains("relative/prefs") && msg.contains("preferences"),
        "{msg}"
    );

    // An absolute profile folder wins over the relative preference.
    run(&mut s, "job.set_plotter", json!({ "id": "custom" }));
    let r = run(&mut s, "job.send", json!({ "name": "ok" }));
    assert_eq!(sent_paths(&r)[0], profile_out.join("ok.gpgl"));
    assert!(!Path::new("relative").exists());
}

#[test]
fn a_cloned_document_gets_a_new_id_and_drops_the_pending_send() {
    let d = dirs();
    let mut s = usb_ui_session(&d);
    request(&mut s);
    let original = s.doc().id();
    let copy = s.doc().clone();
    assert_ne!(copy.id(), original);
    // Replacing the document with its clone ends the pending send.
    s.docs[0] = copy;
    run(&mut s, "document.state", json!({}));
    assert!(s.pending_send().is_none());
}

/// The pending send is stamped by the session clock (the window's clock
/// in the app), not by the real one.
#[test]
fn a_pending_send_is_stamped_by_the_session_clock() {
    let d = dirs();
    let mut s = usb_ui_session(&d);
    let fixed = std::time::Instant::now() + std::time::Duration::from_secs(3600);
    s.clock = flatcraft_engine::session::AgentClock(std::sync::Arc::new(move || fixed));
    request(&mut s);
    assert_eq!(s.pending_send().unwrap().requested_at, fixed);
}

#[test]
fn a_pending_send_expires_after_five_minutes() {
    use flatcraft_engine::session::PENDING_TTL;
    let d = dirs();
    let mut s = usb_ui_session(&d);
    request(&mut s);
    let asked = s.pending_send().unwrap().requested_at;
    assert_eq!(PENDING_TTL, std::time::Duration::from_secs(300));
    assert!(!s.expire_pending(asked + PENDING_TTL - std::time::Duration::from_millis(1)));
    assert!(s.pending_send().is_some());
    assert!(s.expire_pending(asked + PENDING_TTL));
    assert!(s.pending_send().is_none());
    assert!(!s.expire_pending(asked + PENDING_TTL));
}

#[test]
fn deny_drops_only_the_named_request() {
    let d = dirs();
    let mut s = usb_ui_session(&d);
    let id = request(&mut s);
    assert!(!s.deny_pending(id + 1));
    assert!(s.pending_send().is_some());
    assert!(s.deny_pending(id));
    assert!(s.pending_send().is_none());
    let e = s.confirm_pending(id, Instant::now()).unwrap_err();
    assert!(matches!(e, CommandError::NotFound(_)), "{e}");
}

#[test]
fn confirm_uses_the_clock_it_is_given() {
    use flatcraft_engine::session::{PENDING_EXPIRED, PENDING_TTL};
    let d = dirs();
    let mut s = usb_ui_session(&d);
    let id = request(&mut s);
    let asked = s.pending_send().unwrap().requested_at;
    // Just in time: the request reaches the (missing) USB transport.
    let e = s
        .confirm_pending(
            id,
            asked + PENDING_TTL - std::time::Duration::from_millis(1),
        )
        .unwrap_err();
    assert_eq!(
        e,
        CommandError::Refused(flatcraft_engine::job::USB_NOT_AVAILABLE.into())
    );
    // Too late by the caller's clock: refused and dropped.
    let id = request(&mut s);
    let asked = s.pending_send().unwrap().requested_at;
    let e = s.confirm_pending(id, asked + PENDING_TTL).unwrap_err();
    assert_eq!(e, CommandError::Refused(PENDING_EXPIRED.into()));
    assert!(s.pending_send().is_none());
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
fn from_parts_applies_the_plotter_override_once() {
    use flatcraft_device::profile::MaterialOverride;
    use flatcraft_engine::job::JobInput;
    let d = dirs();
    let s = session(&d);
    let doc = &s.doc().document;
    let plotter = s.profiles.plotter(&doc.job.plotter_id).unwrap();
    let mut raw = s.profiles.material(&doc.job.primary().material_id).unwrap();
    raw.overrides.insert(
        plotter.id.clone(),
        MaterialOverride {
            speed: Some(9),
            ..Default::default()
        },
    );
    let from_raw = JobInput::from_parts(doc, plotter.clone(), &raw);
    assert_eq!(from_raw.material.speed, 9);
    let applied = raw.for_plotter(&plotter.id);
    let from_applied = JobInput::from_parts(doc, plotter, &applied);
    assert_eq!(from_applied, from_raw);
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
