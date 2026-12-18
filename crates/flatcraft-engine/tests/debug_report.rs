//! The debug report: what goes into the zip and what never does. Every
//! session here lists plotters through a `FakeFinder`, never the real USB
//! bus, and every privacy check reads the decompressed entries.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use flatcraft_device::ProfileStore;
use flatcraft_device::link::fake::{FakeEvent, FakeFinder};
use flatcraft_device::link::{Finder, Found, LinkError, UsbStrings};
use flatcraft_engine::cutlog;
use flatcraft_engine::debug_export::{self, ExportFormat as LogFormat, ExportOptions, ExportRow};
use flatcraft_engine::debug_report::{Redactor, Report, ReportOptions, SERIAL_MARK, Snapshot};
use flatcraft_engine::jobs::log::LogRow;
use flatcraft_engine::jobs::{JobId, JobPhase, JobState};
use flatcraft_engine::machines::{MachineId, Machines, SaveTo};
use flatcraft_engine::materials::NewMaterial;
use flatcraft_engine::prefs::Preferences;
use flatcraft_engine::session::{Origin, Session};
use flatcraft_materials::model::FactsOverride;
use serde_json::{Value, json};

const PORT: &str = "usb-1";
const SERIAL: &str = "SER-PLANTED-0042";
const CAMEO2: &str = "silhouette-cameo-2";
const FILE_OUTPUT: &str = "file-output-gpgl-cameo2";
const OWN_NAME: &str = "Jordi's Cutter";
const USER: &str = "jordi-test-name";
const ESC_ENQ: &[u8] = &[0x1b, 0x05];

const SQUARE: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="100mm" viewBox="0 0 100 100"><rect x="20" y="20" width="30" height="30"/></svg>"#;

fn plotter() -> Found {
    Found {
        vid: 0x0b4d,
        pid: 0x112b,
        serial: Some(SERIAL.into()),
        port: PORT.into(),
        strings: UsbStrings {
            manufacturer: Some("Graphtec".into()),
            product: Some("CAMEO".into()),
        },
    }
}

fn info(id: &str, name: &str) -> flatcraft_device::PresetInfo {
    flatcraft_device::PresetInfo {
        id: id.into(),
        name: name.into(),
        system: true,
        inherits: None,
        simulator: false,
        developer: false,
        import_hint: None,
    }
}

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, params, Origin::User)
        .unwrap_or_else(|e| panic!("{id} failed: {e}"))
}

/// A home folder named after a person, with the config dir and the File
/// Output folder inside it, as on a real computer.
struct Home {
    _tmp: tempfile::TempDir,
    home: PathBuf,
    config: PathBuf,
    out: PathBuf,
}

fn home() -> Home {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join(USER);
    let config = home.join("Library").join("FlatCraft");
    let out = home.join("Cuts");
    std::fs::create_dir_all(&config).unwrap();
    std::fs::create_dir_all(&out).unwrap();
    Home {
        _tmp: tmp,
        home,
        config,
        out,
    }
}

struct Rig {
    h: Home,
    s: Session,
    finder: Arc<FakeFinder>,
    machine: MachineId,
}

/// A Cameo 2 machine named "Jordi's Cutter" bound to `SERIAL`, a fake
/// plotter with that serial answering `script`, the File Output folder
/// under the home, a square on the Cameo 2, and the home on the session.
fn usb_rig_with(script: Vec<FakeEvent>) -> Rig {
    let h = home();
    let mut m = Machines::seeded(Some(h.out.clone()));
    let machine = m.add_with_serial(&info(CAMEO2, "Cameo 2"), false, Some(SERIAL.into()));
    m.rename(&machine, OWN_NAME).unwrap();
    m.save(&h.config).unwrap();
    Preferences::default().save(&h.config).unwrap();
    let finder = Arc::new(FakeFinder::new(vec![(plotter(), script)]));
    let profiles = ProfileStore::load(&h.config).unwrap();
    let mut s = Session::with_finder(
        profiles,
        Preferences::default(),
        false,
        h.config.clone(),
        Arc::clone(&finder) as Arc<dyn Finder>,
    );
    s.home_dir = Some(h.home.clone());
    s.set_usb_sleep(Arc::new(|_| {}));
    run(&mut s, "job.set_plotter", json!({ "id": CAMEO2 }));
    run(
        &mut s,
        "object.import_svg",
        json!({ "svg": SQUARE, "name": "square" }),
    );
    Rig {
        h,
        s,
        finder,
        machine,
    }
}

/// [`usb_rig_with`] with one job sent, started and finished, and a cut
/// log line for a project in the home folder.
fn usb_rig(serial: &str) -> Rig {
    assert_eq!(serial, SERIAL);
    let r = usb_rig_with(["0", "0", "0"].map(FakeEvent::status).to_vec());
    let mut r = r;
    let id = send(&mut r.s);
    start_and_finish(&r.s, id);
    let mut entry = cutlog::read(&r.h.config).entries.last().unwrap().clone();
    entry.id = cutlog::new_id();
    entry.path = Some(r.h.home.join("Projects").join("Badge.flatcraft"));
    cutlog::append(&r.h.config, &entry).unwrap();
    r
}

fn send(s: &mut Session) -> JobId {
    let r = run(s, "job.send", json!({}));
    JobId(r["job_id"].as_u64().unwrap_or_else(|| panic!("{r}")))
}

fn start_and_finish(s: &Session, id: JobId) -> JobState {
    match s.jobs.wait_settled(id).unwrap().state {
        JobState::Waiting(_) => {}
        other => panic!("not waiting: {other:?}"),
    }
    s.jobs.start(id, Origin::User, false).unwrap();
    s.jobs.wait_finished(id).unwrap().state
}

fn report(s: &Session, opts: ReportOptions) -> Report {
    Snapshot::take(s, None, opts).unwrap().build()
}

/// Every entry of the zip, decompressed, as text.
fn entries(zip: &[u8]) -> Vec<(String, String)> {
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(zip)).unwrap();
    (0..z.len())
        .map(|i| {
            let mut f = z.by_index(i).unwrap();
            let mut bytes = Vec::new();
            std::io::Read::read_to_end(&mut f, &mut bytes).unwrap();
            (
                f.name().unwrap().to_string(),
                String::from_utf8_lossy(&bytes).into_owned(),
            )
        })
        .collect()
}

fn entry(zip: &[u8], name: &str) -> Option<String> {
    entries(zip)
        .into_iter()
        .find(|(n, _)| n == name)
        .map(|(_, t)| t)
}

fn report_json(zip: &[u8]) -> Value {
    serde_json::from_str(&entry(zip, "report.json").unwrap()).unwrap()
}

/// Every text of the zip, the `project.json` inside `design.flatcraft`
/// included (a zip in a zip: its raw bytes prove nothing).
fn all_texts(zip: &[u8]) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(zip)).unwrap();
    for i in 0..z.len() {
        let mut f = z.by_index(i).unwrap();
        let name = f.name().unwrap().to_string();
        let mut bytes = Vec::new();
        std::io::Read::read_to_end(&mut f, &mut bytes).unwrap();
        if name == "design.flatcraft" {
            let a = flatcraft_core::project::Archive::from_bytes(&bytes).unwrap();
            out.push((
                "design.flatcraft/project.json".to_string(),
                a.project.to_string(),
            ));
            for (src, b) in &a.sources {
                out.push((
                    format!("design.flatcraft/{src}"),
                    String::from_utf8_lossy(b).into_owned(),
                ));
            }
        }
        out.push((name, String::from_utf8_lossy(&bytes).into_owned()));
    }
    out
}

fn assert_nowhere(zip: &[u8], needle: &str) {
    for (name, text) in all_texts(zip) {
        assert!(
            !text.contains(needle),
            "{name} holds {needle:?}:\n{}",
            context(&text, needle)
        );
    }
}

fn context(text: &str, needle: &str) -> String {
    let at = text.find(needle).unwrap_or(0);
    let from = text.floor_char_boundary(at.saturating_sub(120));
    let to = text.ceil_char_boundary((at + needle.len() + 120).min(text.len()));
    text[from..to].to_string()
}

fn with_serials() -> ReportOptions {
    ReportOptions {
        include_serials: true,
        ..ReportOptions::default()
    }
}

#[test]
fn by_default_no_serial_appears_in_any_entry() {
    let r = usb_rig(SERIAL);
    let zip = report(&r.s, ReportOptions::default()).to_zip().unwrap();
    assert_nowhere(&zip, SERIAL);
    let j = report_json(&zip);
    let mine = j["machines"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["id"] == json!(r.machine.0))
        .unwrap();
    assert_eq!(mine["serial"], Value::Null);
    assert_eq!(j["usb"]["devices"][0]["serial"], Value::Null);
    assert_eq!(j["privacy"]["serials"], json!(false));
}

#[test]
fn add_serial_numbers_keeps_them() {
    let r = usb_rig(SERIAL);
    let zip = report(&r.s, with_serials()).to_zip().unwrap();
    let text = entry(&zip, "report.json").unwrap();
    assert!(!text.contains(SERIAL_MARK), "{text}");
    let j = report_json(&zip);
    assert!(
        j["machines"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m["serial"] == json!(SERIAL)),
        "{j}"
    );
    assert_eq!(j["usb"]["devices"][0]["serial"], json!(SERIAL));
    assert_eq!(j["privacy"]["serials"], json!(true));
}

#[test]
fn home_paths_become_a_tilde_everywhere() {
    let r = usb_rig(SERIAL);
    let zip = report(&r.s, ReportOptions::default()).to_zip().unwrap();
    assert_nowhere(&zip, r.h.home.to_str().unwrap());
    assert_nowhere(&zip, USER);
    let tail = entry(&zip, "cutlog-tail.jsonl").unwrap();
    assert!(tail.contains("~/Projects/Badge.flatcraft"), "{tail}");
    let j = report_json(&zip);
    let file_output = j["machines"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["name"] == json!("File Output"))
        .unwrap();
    assert!(
        file_output["folder"].as_str().unwrap().starts_with('~'),
        "{file_output}"
    );
    assert_eq!(j["privacy"]["home"], json!("~"));
}

#[test]
fn the_design_file_is_only_in_with_the_switch() {
    let mut r = usb_rig(SERIAL);
    let zip = report(&r.s, ReportOptions::default()).to_zip().unwrap();
    assert!(entry(&zip, "design.flatcraft").is_none());
    assert_eq!(report_json(&zip)["privacy"]["design"], json!(false));

    // A linked file in the home folder.
    let art = r.h.home.join("Art");
    std::fs::create_dir_all(&art).unwrap();
    let star = art.join("star.svg");
    std::fs::write(&star, SQUARE).unwrap();
    run(&mut r.s, "object.import", json!({ "path": star }));
    let design = ReportOptions {
        include_design: true,
        ..ReportOptions::default()
    };
    let zip = report(&r.s, design).to_zip().unwrap();
    assert_eq!(report_json(&zip)["privacy"]["design"], json!(true));
    let names: Vec<String> = entries(&zip).into_iter().map(|(n, _)| n).collect();
    assert_eq!(names.last().map(String::as_str), Some("design.flatcraft"));
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(&zip)).unwrap();
    let mut bytes = Vec::new();
    std::io::Read::read_to_end(&mut z.by_name("design.flatcraft").unwrap(), &mut bytes).unwrap();
    let a = flatcraft_core::project::Archive::from_bytes(&bytes).unwrap();
    let project = a.project.to_string();
    assert!(!project.contains(r.h.home.to_str().unwrap()), "{project}");
    assert!(!project.contains(USER), "{project}");
    assert!(project.contains("~/Art/star.svg"), "{project}");
}

/// Saves an own plotter preset "Garage Cameo" (a copy of the Cameo 2) and
/// puts a third machine on it, named like the preset.
fn garage_cameo(r: &mut Rig) -> MachineId {
    let mut p = r.s.profiles.plotter(CAMEO2).unwrap();
    p.id = "garage-cameo".into();
    p.name = "Garage Cameo".into();
    p.inherits = Some(CAMEO2.into());
    p.notes = Some("left of the workbench".into());
    r.s.profiles.save_user_plotter(&p, CAMEO2).unwrap();
    let info =
        r.s.profiles
            .plotters()
            .into_iter()
            .find(|i| i.id == "garage-cameo")
            .unwrap();
    assert!(!info.system);
    let id = r.s.machines.add(&info, false);
    r.s.machines.save(&r.h.config).unwrap();
    id
}

#[test]
fn own_names_become_placeholders_and_default_names_stay() {
    let mut r = usb_rig(SERIAL);
    let garage = garage_cameo(&mut r);
    let zip = report(&r.s, ReportOptions::default()).to_zip().unwrap();
    assert_nowhere(&zip, OWN_NAME);
    assert_nowhere(&zip, "Garage Cameo");
    assert_nowhere(&zip, "garage-cameo");
    assert_nowhere(&zip, "left of the workbench");
    let j = report_json(&zip);
    let machines = j["machines"].as_array().unwrap();
    let mine = machines
        .iter()
        .find(|m| m["id"] == json!(r.machine.0))
        .unwrap();
    assert_eq!(mine["name"], json!("machine 2"));
    assert_eq!(mine["default_name"], json!(false));
    let file_output = &machines[0];
    assert_eq!(file_output["name"], json!("File Output"));
    assert_eq!(file_output["default_name"], json!(true));
    let g = machines
        .iter()
        .find(|m| m["id"] == json!(garage.0))
        .unwrap();
    assert_eq!(g["preset"]["id"], json!("own-preset-1"));
    assert_eq!(g["preset"]["name"], json!("own preset 1"));
    assert_eq!(g["preset"]["inherits"], json!(CAMEO2));
    assert_eq!(g["profile_id"], json!("own-preset-1"));
    assert_eq!(g["name"], json!("own preset 1"));
    assert!(g["modified_fields"].is_array(), "{g}");
    assert_eq!(g["marks"], json!({ "needs_reset": false, "eject": null }));
}

/// A session on File Output (folder under the home) with an own material
/// "Glitter vinyl", the File Output machine renamed "Bob", one job sent
/// with the material, then the machine renamed "Rex2" and the material
/// deleted.
fn bob_rig() -> (Home, Session) {
    let h = home();
    Machines::seeded(Some(h.out.clone()))
        .save(&h.config)
        .unwrap();
    let profiles = ProfileStore::load(&h.config).unwrap();
    let mut s = Session::with_finder(
        profiles,
        Preferences::default(),
        false,
        h.config.clone(),
        Arc::new(FakeFinder::new(vec![])) as Arc<dyn Finder>,
    );
    s.home_dir = Some(h.home.clone());
    run(&mut s, "job.set_plotter", json!({ "id": FILE_OUTPUT }));
    run(
        &mut s,
        "object.import_svg",
        json!({ "svg": SQUARE, "name": "square" }),
    );
    let fo = s.machines.list[0].id.clone();
    s.machines.rename(&fo, "Bob").unwrap();
    s.machines.save(&h.config).unwrap();
    let material = s
        .new_material(NewMaterial {
            name: "Glitter vinyl".into(),
            brand: Some("Sparkle".into()),
            type_id: "adhesive-vinyl-permanent".into(),
            facts: FactsOverride::default(),
            new_kind: false,
            cleared: Default::default(),
        })
        .unwrap();
    run(&mut s, "job.set_material", json!({ "id": material }));
    let id = send(&mut s);
    assert_eq!(s.jobs.wait_finished(id).unwrap().state, JobState::Done);
    s.machines.rename(&fo, "Rex2").unwrap();
    s.machines.save(&h.config).unwrap();
    s.delete_material(&material).unwrap();
    (h, s)
}

#[test]
fn short_and_old_machine_names_never_leak() {
    let (_h, s) = bob_rig();
    let zip = report(&s, ReportOptions::default()).to_zip().unwrap();
    let j = report_json(&zip);
    assert_eq!(j["jobs"][0]["machine_name"], json!("machine 1"));
    assert_eq!(j["machines"][0]["name"], json!("machine 1"));
    let tail = entry(&zip, "cutlog-tail.jsonl").unwrap();
    let line: Value = serde_json::from_str(tail.lines().last().unwrap()).unwrap();
    assert_eq!(line["machine"], json!("machine 1"));
    assert_eq!(line["material_id"], json!("own-material-1"));
    assert_eq!(line["material"], json!("own material 1"));
    assert_eq!(line["steps"][0]["material_id"], json!("own-material-1"));
    assert_eq!(line["steps"][0]["material"], json!("own material 1"));
    assert_nowhere(&zip, "Rex2");
    assert_nowhere(&zip, "Glitter vinyl");
    assert_nowhere(&zip, "own-glitter-vinyl");
    for (name, text) in all_texts(&zip) {
        assert!(!text.contains("\"Bob\""), "{name}: {text}");
        assert!(!text.contains("on Bob"), "{name}: {text}");
    }
}

#[test]
fn usb_devices_list_ids_and_strings() {
    let r = usb_rig(SERIAL);
    let j = report(&r.s, ReportOptions::default()).json;
    assert_eq!(
        j["usb"]["devices"],
        json!([{
            "vid": "0x0b4d",
            "pid": "0x112b",
            "manufacturer": "Graphtec",
            "product": "CAMEO",
            "serial": null,
        }])
    );
    assert_eq!(j["usb"]["error"], Value::Null);
    assert_eq!(j["usb"]["scope"], json!("Silhouette vendor ids only"));
}

/// The session log rows with the markers rewritten as the report does
/// for the rig: the own machine by its label, no serial unless asked.
fn rewritten(s: &Session, serials: bool) -> Vec<LogRow> {
    let rows: Vec<LogRow> = s
        .jobs
        .with_log(|l| l.rows().map(|(_, r)| r.clone()).collect());
    rows.into_iter()
        .map(|row| match row {
            LogRow::Marker(mut m) => {
                let label = match s.machines.list.iter().position(|x| x.id == m.machine_id) {
                    Some(0) => "File Output".to_string(),
                    Some(i) => format!("machine {}", i + 1),
                    None => "machine (removed)".to_string(),
                };
                m.machine = label;
                if !serials {
                    m.serial = None;
                }
                LogRow::Marker(m)
            }
            other => other,
        })
        .collect()
}

#[test]
fn the_byte_log_entries_are_part_3s_export() {
    let r = usb_rig(SERIAL);
    let zip = report(&r.s, ReportOptions::default()).to_zip().unwrap();
    let rows = rewritten(&r.s, false);
    let mut redactor = Redactor::new(Some(&r.h.home));
    redactor.replace(SERIAL, SERIAL_MARK);
    redactor.replace(OWN_NAME, "machine 2");
    for (format, name) in [
        (LogFormat::Jsonl, "bytelog.jsonl"),
        (LogFormat::Text, "bytelog.txt"),
    ] {
        let want = redactor.text(&debug_export::export(
            rows.iter().map(ExportRow::from),
            format,
            &jiff::tz::TimeZone::UTC,
            ExportOptions { serials: false },
        ));
        assert_eq!(entry(&zip, name).unwrap(), want, "{name}");
    }
    let jsonl = entry(&zip, "bytelog.jsonl").unwrap();
    assert!(jsonl.contains("\"marker\":\"start\""), "{jsonl}");
    assert!(jsonl.contains("\"marker\":\"end\""), "{jsonl}");
    let text = entry(&zip, "bytelog.txt").unwrap();
    assert!(text.contains("started"), "{text}");
    assert!(text.contains("ended: done"), "{text}");
    let j = report_json(&zip);
    let runs = j["status_timeline"].as_array().unwrap().last().unwrap()["runs"]
        .as_array()
        .unwrap()
        .clone();
    assert_eq!(runs.last().unwrap()["status"], json!("0"));
}

fn start_marker(jsonl: &str) -> Value {
    jsonl
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .find(|v| v["marker"] == json!("start"))
        .unwrap()
}

#[test]
fn marker_lines_hold_no_serial_and_no_own_machine_name() {
    let r = usb_rig(SERIAL);
    let zip = report(&r.s, ReportOptions::default()).to_zip().unwrap();
    let start = start_marker(&entry(&zip, "bytelog.jsonl").unwrap());
    assert_eq!(start["machine"], json!("machine 2"));
    assert!(start.get("serial").is_none(), "{start}");
    let text = entry(&zip, "bytelog.txt").unwrap();
    assert!(text.contains("on machine 2 (Silhouette Cameo 2)"), "{text}");

    let zip = report(&r.s, with_serials()).to_zip().unwrap();
    let start = start_marker(&entry(&zip, "bytelog.jsonl").unwrap());
    assert_eq!(start["serial"], json!(SERIAL));

    let (_h, s) = bob_rig();
    let zip = report(&s, ReportOptions::default()).to_zip().unwrap();
    let start = start_marker(&entry(&zip, "bytelog.jsonl").unwrap());
    assert_eq!(start["machine"], json!("machine 1"));
    for (name, text) in all_texts(&zip) {
        assert!(!text.contains("on Bob"), "{name}: {text}");
        assert!(!text.contains("\"Bob\""), "{name}: {text}");
    }
}

#[test]
fn a_report_during_a_watch_holds_the_watch_rows() {
    let mut r = usb_rig_with(["0", "1", "1", "0"].map(FakeEvent::status).to_vec());
    // Hold the fourth status question (the third of the watch): two
    // answered watch questions are in the log by then.
    let (inside_tx, inside_rx) = std::sync::mpsc::channel::<()>();
    let (go_tx, go_rx) = std::sync::mpsc::channel::<()>();
    {
        let held = Mutex::new(Some((inside_tx, go_rx)));
        let questions = AtomicUsize::new(0);
        r.finder.on_write(PORT, move |bytes| {
            if bytes == ESC_ENQ
                && questions.fetch_add(1, Ordering::SeqCst) == 3
                && let Some((inside, go)) = held.lock().unwrap().take()
            {
                inside.send(()).unwrap();
                go.recv().unwrap();
            }
        });
    }
    let id = send(&mut r.s);
    match r.s.jobs.wait_settled(id).unwrap().state {
        JobState::Waiting(_) => {}
        other => panic!("not waiting: {other:?}"),
    }
    r.s.jobs.start(id, Origin::User, false).unwrap();
    inside_rx.recv().unwrap();
    let view = r.s.jobs.jobs().into_iter().find(|j| j.id == id).unwrap();
    assert!(
        matches!(
            view.state,
            JobState::Running {
                phase: JobPhase::Cutting,
                ..
            }
        ),
        "{:?}",
        view.state
    );
    let rep = report(&r.s, ReportOptions::default());
    let zip = rep.to_zip().unwrap();
    let jsonl = entry(&zip, "bytelog.jsonl").unwrap();
    assert!(jsonl.contains("\"marker\":\"start\""), "{jsonl}");
    assert!(!jsonl.contains("\"marker\":\"end\""), "{jsonl}");
    let questions = jsonl.lines().filter(|l| l.contains("\"1b05\"")).count();
    assert!(questions >= 3, "{jsonl}");
    let j = report_json(&zip);
    let job = j["jobs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["id"] == json!(id.0))
        .unwrap();
    assert_eq!(job["state"]["state"], json!("running"), "{job}");
    assert_eq!(job["state"]["detail"]["phase"], json!("cutting"), "{job}");
    let group = j["status_timeline"].as_array().unwrap().last().unwrap();
    assert!(
        group["runs"]
            .as_array()
            .unwrap()
            .iter()
            .any(|run| run["status"] == json!("1")),
        "{group}"
    );
    go_tx.send(()).unwrap();
    assert_eq!(r.s.jobs.wait_finished(id).unwrap().state, JobState::Done);
}

fn fresh(finder: Arc<FakeFinder>) -> (Home, Session) {
    let h = home();
    Machines::seeded(Some(h.out.clone()))
        .save(&h.config)
        .unwrap();
    let profiles = ProfileStore::load(&h.config).unwrap();
    let mut s = Session::with_finder(
        profiles,
        Preferences::default(),
        false,
        h.config.clone(),
        finder as Arc<dyn Finder>,
    );
    s.home_dir = Some(h.home.clone());
    (h, s)
}

fn notes(j: &Value) -> String {
    j["notes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n.as_str().unwrap().to_string())
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn a_report_of_a_fresh_session_has_notes_not_errors() {
    let (_h, s) = fresh(Arc::new(FakeFinder::new(vec![])));
    let rep = report(&s, ReportOptions::default());
    let zip = rep.to_zip().unwrap();
    assert!(entry(&zip, "listing.txt").is_none());
    let j = report_json(&zip);
    assert_eq!(j["jobs"], json!([]));
    assert_eq!(j["cut_log"]["entries"], json!(0));
    let n = notes(&j);
    for want in [
        "Nothing was sent",
        "No plotter on USB",
        "The cut log is empty",
    ] {
        assert!(n.contains(want), "{n}");
    }
    assert!(!n.contains('\u{2014}'), "{n}");
    let names: Vec<String> = entries(&zip).into_iter().map(|(n, _)| n).collect();
    assert_eq!(
        names,
        [
            "report.json",
            "bytelog.jsonl",
            "bytelog.txt",
            "cutlog-tail.jsonl"
        ]
    );
    assert_eq!(j["files"], json!(names));
    assert_eq!(j["format"], json!("flatcraft-debug-report"));
    assert_eq!(j["report_version"], json!(1));
    let summary = rep.summary();
    assert_eq!(summary["files"], json!(names));
    assert_eq!(summary["jobs"], json!(0));
    assert_eq!(summary["byte_log_rows"], json!(0));
    assert_eq!(summary["cut_log_entries"], json!(0));
    assert_eq!(
        summary["left_out"],
        json!(["serial numbers", "design file"])
    );
}

#[test]
fn a_failed_usb_listing_is_noted() {
    let finder = Arc::new(FakeFinder::new(vec![(plotter(), vec![])]));
    finder.fail_listing(Some(LinkError::Denied("no access to USB".into())));
    let (_h, s) = fresh(Arc::clone(&finder));
    let j = report(&s, ReportOptions::default()).json;
    assert_eq!(j["usb"]["devices"], json!([]));
    let error = j["usb"]["error"].as_str().unwrap();
    assert!(error.contains("no access to USB"), "{error}");
}

#[test]
fn the_same_snapshot_gives_the_same_zip() {
    let r = usb_rig(SERIAL);
    let rep = report(
        &r.s,
        ReportOptions {
            include_design: true,
            include_serials: false,
        },
    );
    assert_eq!(rep.to_zip().unwrap(), rep.to_zip().unwrap());
}

/// Puts the File Output machine's folder on `folder`.
fn file_output_folder(s: &mut Session, config: &Path, folder: PathBuf) {
    s.machines.list[0].save_to = Some(SaveTo::Remember(Some(folder)));
    s.machines.save(config).unwrap();
}

/// The privacy proof: a session full of personal things (a home named
/// after a person in document, cut log, machine folder and linked source
/// paths and in an error text; serials; own machine, preset and material
/// names) and not one of them in any entry of the zip.
#[test]
fn no_personal_text_reaches_any_entry() {
    let mut r = usb_rig(SERIAL);
    garage_cameo(&mut r);
    // A linked file in the home and a project saved there.
    let art = r.h.home.join("Art");
    std::fs::create_dir_all(&art).unwrap();
    let star = art.join("star.svg");
    std::fs::write(&star, SQUARE).unwrap();
    run(&mut r.s, "object.import", json!({ "path": star }));
    let projects = r.h.home.join("Projects");
    std::fs::create_dir_all(&projects).unwrap();
    run(
        &mut r.s,
        "project.save",
        json!({ "path": projects.join("Badge.flatcraft") }),
    );
    // A USB send whose open fails with a text that names a path in the
    // home: the job fails with it.
    let held = r.h.home.join("held.lock");
    r.finder.fail_open(
        PORT,
        Some(LinkError::Busy(format!("{} is held", held.display()))),
    );
    let failed = send(&mut r.s);
    let state = r.s.jobs.wait_settled(failed).unwrap().state;
    let state = match state {
        JobState::Waiting(_) => {
            r.s.jobs.start(failed, Origin::User, false).unwrap();
            r.s.jobs.wait_finished(failed).unwrap().state
        }
        other => other,
    };
    let reason = format!("{state:?}");
    assert!(reason.contains(USER), "the error names the path: {reason}");
    r.finder.fail_open(PORT, None);
    run(&mut r.s, "job.set_plotter", json!({ "id": FILE_OUTPUT }));
    let config = r.h.config.clone();
    // Then a good send into the home's Cuts folder.
    let out = r.h.out.clone();
    file_output_folder(&mut r.s, &config, out);
    let done = send(&mut r.s);
    assert_eq!(r.s.jobs.wait_finished(done).unwrap().state, JobState::Done);

    for opts in [
        ReportOptions::default(),
        ReportOptions {
            include_design: true,
            include_serials: false,
        },
    ] {
        let zip = report(&r.s, opts).to_zip().unwrap();
        for needle in [
            USER,
            r.h.home.to_str().unwrap(),
            SERIAL,
            OWN_NAME,
            "Garage Cameo",
            "garage-cameo",
        ] {
            assert_nowhere(&zip, needle);
        }
        let all = all_texts(&zip);
        let any = |s: &str| all.iter().any(|(_, t)| t.contains(s));
        assert!(any("~/Projects/Badge.flatcraft"));
        assert!(any("~/held.lock"), "the error text keeps its path as ~");
    }
    // With the serials switch, the serial is in, and only the serial.
    let zip = report(&r.s, with_serials()).to_zip().unwrap();
    for needle in [USER, OWN_NAME, "Garage Cameo"] {
        assert_nowhere(&zip, needle);
    }
    assert!(entry(&zip, "report.json").unwrap().contains(SERIAL));
}
