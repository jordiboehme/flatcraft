//! The simulator as an output device: `simulator:<plotter id>` plans and
//! simulates what the plotter would get and writes nothing.

use std::path::Path;

use flatcraft_device::{ProfileStore, TransportSpec};
use flatcraft_engine::gate::{GateDecision, check_send};
use flatcraft_engine::job;
use flatcraft_engine::prefs::Preferences;
use flatcraft_engine::session::{CommandError, Origin, Session};
use flatcraft_materials::resolved::NO_DATA;
use serde_json::{Value, json};

const SIM: &str = "simulator:silhouette-cameo-2";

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

fn session_with(d: &Dirs, has_ui: bool) -> Session {
    flatcraft_engine::machines::Machines::seeded(Some(d.out.path().to_path_buf()))
        .save(d.config.path())
        .unwrap();
    let prefs = Preferences::default();
    let profiles = ProfileStore::load(d.config.path()).unwrap();
    Session::new(profiles, prefs, has_ui, d.config.path().to_path_buf())
}

const SQUARE: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="100mm" viewBox="0 0 100 100"><rect x="20" y="20" width="30" height="30"/><circle cx="70" cy="70" r="10"/></svg>"#;

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, params, Origin::User)
        .unwrap_or_else(|e| panic!("{id} failed: {e}"))
}

/// Writes an own copy of the shipped type `from` into the own layer of
/// `d`, with the id `id` and `edit` applied to its text.
fn own_type(d: &Dirs, from: &str, id: &str, edit: impl FnOnce(&str) -> String) {
    let shipped = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../materials/types")
        .join(format!("{from}.toml"));
    let text = std::fs::read_to_string(shipped)
        .unwrap()
        .replace(&format!("id = \"{from}\""), &format!("id = \"{id}\""));
    let dir = d
        .config
        .path()
        .join(flatcraft_materials::own::OWN_DIR)
        .join("types");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join(format!("{id}.toml")), edit(&text)).unwrap();
}

fn with_square(s: &mut Session) {
    run(
        s,
        "object.import_svg",
        json!({ "svg": SQUARE, "name": "square" }),
    );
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

#[test]
fn sending_to_the_simulator_writes_nothing() {
    let d = dirs();
    let mut s = session_with(&d, false);
    with_square(&mut s);
    run(&mut s, "job.set_plotter", json!({ "id": SIM }));
    assert_eq!(s.doc().document.job.plotter_id, SIM);
    let log_before = s.cut_log().entries.len();
    let r = run(&mut s, "job.send", json!({}));
    assert_eq!(r["simulated"], json!(true), "{r}");
    assert_eq!(r["imitates"], json!("silhouette-cameo-2"));
    assert!(r["toolpaths"].as_u64().unwrap() > 0, "{r}");
    assert!(r["cut_mm"].as_f64().unwrap() > 0.0);
    assert!(r.get("files").is_none(), "{r}");
    assert!(r.get("cut_log_entry").is_none(), "{r}");
    assert_eq!(r["simulation"]["mode"], json!("firmware"));
    assert!(files(d.out.path()).is_empty());
    assert_eq!(s.cut_log().entries.len(), log_before);
    assert!(s.doc().last_sent().is_none());
    assert!(s.jobs.byte_log().is_empty());
}

#[test]
fn an_agent_may_send_to_the_simulator_without_confirmation() {
    let d = dirs();
    let mut s = session_with(&d, true);
    assert!(!s.prefs.allow_agent_cuts);
    with_square(&mut s);
    run(&mut s, "job.set_plotter", json!({ "id": SIM }));
    let r = s
        .execute("job.send", json!({}), Origin::Agent)
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(r["simulated"], json!(true), "{r}");
    assert!(files(d.out.path()).is_empty());
}

/// Every finished send to the simulator is noted with its document and
/// who sent it, so a window can play an agent's send; under the lock and
/// off it.
#[test]
fn a_simulator_send_is_noted_with_its_document_and_origin() {
    use flatcraft_engine::session::SimulatorSendNote;
    use std::sync::{Arc, Mutex};
    let d = dirs();
    let mut s = session_with(&d, true);
    assert_eq!(s.last_simulator_send(), None);
    with_square(&mut s);
    run(&mut s, "job.set_plotter", json!({ "id": SIM }));
    let doc_id = s.doc().id();
    run(&mut s, "job.send", json!({}));
    assert_eq!(
        s.last_simulator_send(),
        Some(SimulatorSendNote {
            count: 1,
            doc_id,
            origin: Origin::User
        })
    );
    // A send that is refused notes nothing; a preview notes nothing.
    run(&mut s, "job.preview", json!({}));
    assert_eq!(s.last_simulator_send().unwrap().count, 1);
    let shared = Arc::new(Mutex::new(s));
    flatcraft_engine::unlocked::execute(&shared, "job.send", json!({}), Origin::Agent).unwrap();
    assert_eq!(
        shared.lock().unwrap().last_simulator_send(),
        Some(SimulatorSendNote {
            count: 2,
            doc_id,
            origin: Origin::Agent
        })
    );
    // Every send since a count, oldest first, not only the newest.
    let g = shared.lock().unwrap();
    let counts = |n: u64| -> Vec<(u64, Origin)> {
        g.simulator_sends_since(n)
            .iter()
            .map(|n| (n.count, n.origin))
            .collect()
    };
    assert_eq!(counts(0), vec![(1, Origin::User), (2, Origin::Agent)]);
    assert_eq!(counts(1), vec![(2, Origin::Agent)]);
    assert!(counts(2).is_empty());
}

#[test]
fn the_gate_always_allows_the_simulator() {
    for origin in [Origin::User, Origin::Agent] {
        for has_ui in [false, true] {
            assert_eq!(
                check_send(
                    origin,
                    &TransportSpec::Simulator,
                    &Preferences::default(),
                    has_ui
                ),
                GateDecision::Allow
            );
        }
    }
}

#[test]
fn simulator_send_follows_the_send_gates() {
    let d = dirs();
    let mut s = session_with(&d, false);
    with_square(&mut s);
    // A material nothing is known about: no values to cut with.
    own_type(&d, "adhesive-vinyl-permanent", "own-mystery-0001", |t| {
        t[..t.find("[[start]]").unwrap()].to_string()
    });
    s.reload_materials();
    run(
        &mut s,
        "job.set_material",
        json!({ "id": "own-mystery-0001" }),
    );
    let file = s.execute("job.send", json!({}), Origin::User).unwrap_err();
    assert_eq!(file, CommandError::Refused(NO_DATA.into()));
    run(&mut s, "job.set_plotter", json!({ "id": SIM }));
    let sim = s.execute("job.send", json!({}), Origin::User).unwrap_err();
    assert_eq!(sim, file);
    assert!(files(d.out.path()).is_empty());

    // Nothing to send is refused the same way too.
    let d = dirs();
    let mut s = session_with(&d, false);
    let file = s.execute("job.send", json!({}), Origin::User).unwrap_err();
    run(&mut s, "job.set_plotter", json!({ "id": SIM }));
    let sim = s.execute("job.send", json!({}), Origin::User).unwrap_err();
    assert_eq!(sim, file);
}

#[test]
fn the_simulator_refuses_a_later_step_without_data() {
    let d = dirs();
    own_type(&d, "adhesive-vinyl-permanent", "own-mystery-0001", |t| {
        t[..t.find("[[start]]").unwrap()].to_string()
    });
    let mut s = session_with(&d, false);
    with_square(&mut s);
    // Step 2 holds a square of a material nothing is known about; step 1,
    // which is fine, stays the active one.
    let two = run(&mut s, "steps.add", json!({}))["id"].as_u64().unwrap();
    let id = run(
        &mut s,
        "object.import_svg",
        json!({ "svg": SQUARE, "name": "second" }),
    )["id"]
        .as_u64()
        .unwrap();
    run(
        &mut s,
        "object.set_step",
        json!({ "ids": [id], "step": two }),
    );
    run(
        &mut s,
        "job.set_material",
        json!({ "id": "own-mystery-0001", "step": two }),
    );
    run(&mut s, "steps.show", json!({ "id": 1, "active": true }));
    assert_eq!(s.doc().document.active_step().0, 1);
    let file = s.execute("job.send", json!({}), Origin::User).unwrap_err();
    assert_eq!(file, CommandError::Refused(NO_DATA.into()));
    run(&mut s, "job.set_plotter", json!({ "id": SIM }));
    let sim = s.execute("job.send", json!({}), Origin::User).unwrap_err();
    assert_eq!(sim, file, "the simulator plays the whole job");
    assert!(files(d.out.path()).is_empty());
}

#[test]
fn the_simulator_plans_exactly_what_its_plotter_would_get() {
    let d = dirs();
    // An own vinyl that starts at speed 3, force 12 on the Cameo 2.
    own_type(&d, "adhesive-vinyl-permanent", "own-my-vinyl-0001", |t| {
        t.lines()
            .map(|l| match l {
                l if l.starts_with("speed = ") => "speed = 3",
                l if l.starts_with("force = ") => "force = 12",
                l => l,
            })
            .collect::<Vec<_>>()
            .join("\n")
    });
    let mut s = session_with(&d, false);
    with_square(&mut s);
    run(
        &mut s,
        "job.set_material",
        json!({ "id": "own-my-vinyl-0001" }),
    );
    run(
        &mut s,
        "job.set_plotter",
        json!({ "id": "silhouette-cameo-2" }),
    );
    let real = job::build(&s).unwrap();
    run(&mut s, "job.set_plotter", json!({ "id": SIM }));
    let sim = job::build(&s).unwrap();
    assert_eq!(real.settings.speed, 3);
    assert_eq!(sim.settings, real.settings);
    assert_eq!(sim.plan, real.plan);
    assert_eq!(sim.job.bytes, real.job.bytes);
    assert!(!sim.job.bytes.is_empty());
}

#[test]
fn usb_texts_have_no_plan_name() {
    use flatcraft_engine::jobs::{check, send, usb};
    for text in [
        usb::NEEDS_RESET,
        usb::NOT_CONNECTED,
        usb::SEVERAL,
        send::FALLBACK_MAT,
        check::END_NOT_SEEN,
        check::EJECT_FIRST,
        flatcraft_engine::gate::PREFS_UNREADABLE,
    ] {
        assert!(!text.contains("milestone"), "{text}");
        assert!(!text.contains("Task"), "{text}");
        assert!(!text.contains('\u{2014}'), "no em-dash: {text}");
    }
    let d = dirs();
    let mut s = session_with(&d, false);
    with_square(&mut s);
    run(
        &mut s,
        "job.set_plotter",
        json!({ "id": "silhouette-cameo-2" }),
    );
    let e = s.execute("job.send", json!({}), Origin::User).unwrap_err();
    let CommandError::Refused(text) = e else {
        panic!("{e}")
    };
    assert!(!text.contains("milestone"), "{text}");
    assert!(!text.contains("cannot cut over USB yet"), "{text}");
}

#[test]
fn profiles_list_marks_the_simulator_entries() {
    let d = dirs();
    let mut s = session_with(&d, false);
    let r = run(&mut s, "profiles.list", json!({}));
    let plotters = r["plotters"].as_array().unwrap();
    let sim = plotters.iter().find(|p| p["id"] == json!(SIM)).unwrap();
    assert_eq!(sim["name"], json!("Simulator (Silhouette Cameo 2)"));
    assert_eq!(sim["simulator"], json!(true));
    assert_eq!(sim["system"], json!(true));
    let real = plotters
        .iter()
        .find(|p| p["id"] == json!("silhouette-cameo-2"))
        .unwrap();
    assert_eq!(real["simulator"], json!(false));
    let got = run(&mut s, "profiles.get", json!({ "id": SIM }));
    assert_eq!(got["transport"], json!("Simulator"));
}

#[test]
fn an_area_failure_is_the_same_for_the_simulator() {
    let d = dirs();
    let mut s = session_with(&d, false);
    with_square(&mut s);
    let id = s.doc().document.objects[0].id.0;
    run(
        &mut s,
        "object.move",
        json!({ "ids": [id], "dx_mm": 1000.0 }),
    );
    let file = s.execute("job.send", json!({}), Origin::User).unwrap_err();
    assert!(
        matches!(&file, CommandError::Refused(m) if m.contains("outside the cutting area")),
        "{file}"
    );
    run(&mut s, "job.set_plotter", json!({ "id": SIM }));
    let sim = s.execute("job.send", json!({}), Origin::User).unwrap_err();
    assert_eq!(sim, file);
    // Off the lock too.
    let shared = std::sync::Mutex::new(s);
    let off = flatcraft_engine::unlocked::execute(&shared, "job.send", json!({}), Origin::Agent)
        .unwrap_err();
    assert_eq!(off, file);
}

/// A plotter with host knife compensation, so the simulator really
/// simulates the blade.
fn host_session(d: &Dirs) -> Session {
    let plotters = d.config.path().join("plotters");
    std::fs::create_dir_all(&plotters).unwrap();
    std::fs::write(
        plotters.join("host.toml"),
        "id = \"host\"\nname = \"Host\"\ninherits = \"silhouette-cameo-2\"\n\
         knife_compensation = { Host = { offset_mm = 0.3, pivot_threshold_deg = 0.0 } }\n\
         blade_offset_mm = 0.3\n",
    )
    .unwrap();
    let mut s = session_with(d, true);
    with_square(&mut s);
    run(&mut s, "job.set_plotter", json!({ "id": "simulator:host" }));
    s
}

#[test]
fn a_host_simulator_send_simulates_off_the_lock() {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};
    let d = dirs();
    let shared = Arc::new(Mutex::new(host_session(&d)));
    assert!(flatcraft_engine::unlocked::may_run_unlocked("job.send"));
    let free = Arc::new(AtomicBool::new(false));
    let seen = Arc::new(AtomicBool::new(false));
    {
        let weak = Arc::downgrade(&shared);
        let (free, seen) = (free.clone(), seen.clone());
        shared.lock().unwrap().unlocked_hook = Some(flatcraft_engine::session::UnlockedHook(
            Arc::new(move |id: &str| {
                if id != "job.send" {
                    return;
                }
                seen.store(true, Ordering::SeqCst);
                if let Some(s) = weak.upgrade() {
                    free.store(s.try_lock().is_ok(), Ordering::SeqCst);
                }
            }),
        ));
    }
    let r =
        flatcraft_engine::unlocked::execute(&shared, "job.send", json!({}), Origin::Agent).unwrap();
    assert!(
        seen.load(Ordering::SeqCst),
        "the simulation ran off the lock"
    );
    assert!(
        free.load(Ordering::SeqCst),
        "the lock was free while simulating"
    );
    assert_eq!(r["simulated"], json!(true), "{r}");
    assert_eq!(r["imitates"], json!("host"));
    assert_eq!(r["simulation"]["mode"], json!("host"));
    assert_eq!(r["simulation"]["simulated"], json!(true));
    assert!(r["simulation"]["grade"].is_string(), "{r}");
    let s = shared.lock().unwrap();
    assert!(
        s.last_sim().is_some(),
        "the run is kept as the last simulation"
    );
    assert!(s.doc().last_sent().is_none());
    assert!(files(d.out.path()).is_empty());
    assert_eq!(
        r["toolpaths"].as_u64().unwrap() as usize,
        s.last_sim().unwrap().job.toolpaths_cut(),
        "the reply sums up the job that was simulated"
    );
}

#[test]
fn a_project_keeps_its_simulator() {
    let d = dirs();
    let mut s = session_with(&d, false);
    with_square(&mut s);
    run(&mut s, "job.set_plotter", json!({ "id": SIM }));
    let path = d.out.path().join("sim.flatcraft");
    run(&mut s, "project.save", json!({ "path": path }));
    let mut other = session_with(&d, false);
    run(&mut other, "project.open", json!({ "path": path }));
    assert_eq!(other.doc().document.job.plotter_id, SIM);
    let r = run(&mut other, "job.send", json!({}));
    assert_eq!(r["simulated"], json!(true), "{r}");
}

#[test]
fn the_simulator_only_send_refuses_a_real_plotter() {
    use flatcraft_engine::unlocked::{PLOTTER_CHANGED, send_to_simulator};
    for real in ["file-output-gpgl-cameo2", "silhouette-cameo-2"] {
        let d = dirs();
        let mut s = session_with(&d, true);
        with_square(&mut s);
        run(&mut s, "job.set_plotter", json!({ "id": real }));
        let doc = s.doc().id();
        // Another tab is active: still refused, never a debug panic.
        run(&mut s, "document.new", json!({}));
        let shared = std::sync::Mutex::new(s);
        for _ in 0..2 {
            let e = send_to_simulator(&shared, doc, SIM, Origin::User).unwrap_err();
            assert_eq!(e, CommandError::Refused(PLOTTER_CHANGED.into()), "{real}");
            let mut s = shared.lock().unwrap();
            let i = s.doc_index(doc).unwrap();
            s.active = i;
        }
        let s = shared.lock().unwrap();
        assert!(files(d.out.path()).is_empty(), "{real}");
        assert!(s.cut_log().entries.is_empty());
        assert!(s.jobs.byte_log().is_empty());
    }
    // On a simulator it simulates, in a tab that is not active too.
    let d = dirs();
    let mut s = session_with(&d, false);
    with_square(&mut s);
    run(&mut s, "job.set_plotter", json!({ "id": SIM }));
    let doc = s.doc().id();
    run(&mut s, "document.new", json!({}));
    let shared = std::sync::Mutex::new(s);
    let r = send_to_simulator(&shared, doc, SIM, Origin::User).unwrap();
    assert_eq!(r["simulated"], json!(true), "{r}");
    assert_eq!(r["doc_id"], json!(doc));
}

/// A simulator send for one plotter id is refused when the document's
/// plotter is now another one, even another simulator: nothing is sent.
#[test]
fn the_simulator_only_send_refuses_another_plotter_than_clicked() {
    use flatcraft_engine::unlocked::{PLOTTER_CHANGED, send_to_simulator};
    let d = dirs();
    let mut s = session_with(&d, false);
    with_square(&mut s);
    run(&mut s, "job.set_plotter", json!({ "id": SIM }));
    let doc = s.doc().id();
    let shared = std::sync::Mutex::new(s);
    let e = send_to_simulator(&shared, doc, "simulator:other", Origin::User).unwrap_err();
    assert_eq!(e, CommandError::Refused(PLOTTER_CHANGED.into()));
    let s = shared.lock().unwrap();
    assert!(s.last_sim().is_none());
    assert!(s.cut_log().entries.is_empty());
}

/// A rated send of copy paper at blade 2, speed 5, one pass, force
/// `force`, on the person's machine `machine_id` (a Cameo 2).
fn worked(d: &Dirs, machine_id: &str, force: u8) {
    use std::io::Write;
    let line = json!({
        "kind": "result",
        "record": {
            "schema": 1, "app": "0.1.0", "type": "copy-paper",
            "machine": "silhouette-cameo-2", "mapping": "2026-11-30",
            "blade": "silhouette-ratchet", "blade_depth": 2,
            "cut_intent": "through", "date": "2026-12", "origin": "send",
            "cut": [{ "speed": 5, "force": force, "passes": 1, "result": "worked" }],
        },
        "local": {
            "id": format!("r{force}"), "machine_id": machine_id,
            "material": "copy-paper", "at": "2026-12-01T10:00:00Z",
        },
    });
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(d.config.path().join(flatcraft_engine::cutlog::FILE))
        .unwrap();
    writeln!(f, "{line}").unwrap();
}

/// A session with File Output and a Cameo 2 of the person's; returns the
/// Cameo's machine id.
fn with_cameo(d: &Dirs) -> (Session, String) {
    let mut m = flatcraft_engine::machines::Machines::seeded(Some(d.out.path().to_path_buf()));
    let cameo = m.add(
        &flatcraft_device::PresetInfo {
            id: "silhouette-cameo-2".into(),
            name: "My Cameo".into(),
            system: true,
            inherits: None,
            simulator: false,
            developer: false,
            import_hint: None,
        },
        false,
    );
    m.save(d.config.path()).unwrap();
    let profiles = ProfileStore::load(d.config.path()).unwrap();
    let s = Session::new(
        profiles,
        Preferences::default(),
        false,
        d.config.path().to_path_buf(),
    );
    (s, cameo.0)
}

#[test]
fn the_simulator_plays_your_setting_of_its_plotter() {
    let d = dirs();
    let (mut s, cameo) = with_cameo(&d);
    with_square(&mut s);
    run(&mut s, "job.set_material", json!({ "id": "copy-paper" }));
    run(&mut s, "job.set_plotter", json!({ "id": SIM }));
    worked(&d, &cameo, 14);
    // simulator:silhouette-cameo-2 learns from the person's Cameo 2.
    let doc = &s.doc().document;
    let m = s.resolve_step(doc, doc.job.primary()).unwrap();
    assert_eq!(
        (m.force, m.source),
        (14, flatcraft_materials::ValueSource::Setting)
    );
    run(&mut s, "job.send", json!({}));
    let played = s.last_sim().expect("the simulator played the job");
    assert_eq!(played.job.settings.force, 14, "what the simulator played");
}

#[test]
fn a_new_result_line_makes_the_last_simulation_stale() {
    let d = dirs();
    let (mut s, cameo) = with_cameo(&d);
    with_square(&mut s);
    run(&mut s, "job.set_material", json!({ "id": "copy-paper" }));
    run(&mut s, "job.set_plotter", json!({ "id": SIM }));
    run(&mut s, "job.simulate", json!({}));
    assert_eq!(s.last_sim().unwrap().job.settings.force, 10);
    worked(&d, &cameo, 14);
    assert!(s.last_sim().is_none(), "the cut values changed");
    run(&mut s, "job.simulate", json!({}));
    assert_eq!(s.last_sim().unwrap().job.settings.force, 14);
    // An own-layer change does it too.
    flatcraft_materials::own::save_notes(
        d.config.path(),
        &[("copy-paper".to_string(), "Grain down.".to_string())].into(),
    )
    .unwrap();
    s.reload_materials();
    assert!(s.last_sim().is_none(), "the material data changed");
}

#[test]
fn the_simulator_plays_an_hpgl_printer_class_cutter() {
    // A USB preset gets a simulator entry; the HPGL printer-class presets
    // too. It plans with the HPGL emitter (40 units per mm, host offset)
    // and writes and sends nothing.
    for id in ["vevor-eh-720ts", "jinka-xl-pro-721", "uscutter-mh-mk2"] {
        let d = dirs();
        let mut s = session_with(&d, false);
        with_square(&mut s);
        let sim = format!("simulator:{id}");
        run(&mut s, "job.set_plotter", json!({ "id": sim }));
        let r = run(&mut s, "job.send", json!({}));
        assert_eq!(r["simulated"], json!(true), "{id}: {r}");
        assert_eq!(r["imitates"], json!(id), "{id}");
        assert_eq!(r["simulation"]["mode"], json!("host"), "{id}: {r}");
        assert!(r["toolpaths"].as_u64().unwrap() > 0, "{id}: {r}");
        assert!(r["cut_mm"].as_f64().unwrap() > 0.0, "{id}: {r}");
        assert!(files(d.out.path()).is_empty(), "{id}");
        assert!(s.jobs.byte_log().is_empty(), "{id}");
    }
}
