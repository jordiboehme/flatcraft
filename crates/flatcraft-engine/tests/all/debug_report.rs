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
use flatcraft_engine::debug_report::{
    DESIGN_PICTURES_NOTE, Redactor, Report, ReportOptions, SERIAL_MARK, Snapshot,
};
use flatcraft_engine::jobs::log::{JobMarker, LogRow, MarkerEdge};
use flatcraft_engine::jobs::{JobId, JobPhase, JobState};
use flatcraft_engine::machine_tools::NewTool;
use flatcraft_engine::machines::{MachineId, Machines, SaveTo};
use flatcraft_engine::materials::NewMaterial;
use flatcraft_engine::prefs::Preferences;
use flatcraft_engine::session::{CommandError, Origin, Session};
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

/// An SVG as Inkscape saves it: absolute paths in the home in an export
/// file name and in a `file:///` link.
fn inkscape_svg(home: &Path) -> String {
    let home = home.display();
    format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" xmlns:inkscape="http://www.inkscape.org/namespaces/inkscape" width="100mm" height="100mm" viewBox="0 0 100 100" inkscape:export-filename="{home}/Exports/star.png"><a xlink:href="file://{home}/Art/photo.png"><rect x="20" y="20" width="30" height="30"/></a></svg>"#
    )
}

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
pub(crate) fn all_texts(zip: &[u8]) -> Vec<(String, String)> {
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

/// `text` as it reads inside a JSON string: on Windows the `\\` of a path
/// is doubled there.
fn in_json(text: &str) -> String {
    let quoted = serde_json::to_string(text).unwrap();
    quoted[1..quoted.len() - 1].to_string()
}

/// The home path `~` with `parts` below it, with this system's separator,
/// as plain text and as it reads inside a JSON string (the same on Linux
/// and macOS).
fn tilde(parts: &[&str]) -> [String; 2] {
    let path = parts
        .iter()
        .fold(PathBuf::from("~"), |p, part| p.join(part));
    let plain = path.to_str().unwrap().to_string();
    let json = in_json(&plain);
    [plain, json]
}

/// Whether `text` holds the path `~/<parts>` in either form of [`tilde`].
fn holds_tilde(text: &str, parts: &[&str]) -> bool {
    tilde(parts).iter().any(|form| text.contains(form.as_str()))
}

/// No entry holds `needle`, as plain text or as it reads inside a JSON
/// string.
fn assert_nowhere(zip: &[u8], needle: &str) {
    for (name, text) in all_texts(zip) {
        for needle in [needle.to_string(), in_json(needle)] {
            assert!(
                !text.contains(&needle),
                "{name} holds {needle:?}:\n{}",
                context(&text, &needle)
            );
        }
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
    assert!(
        holds_tilde(&tail, &["Projects", "Badge.flatcraft"]),
        "{tail}"
    );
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
    let home = r.h.home.to_str().unwrap();
    for needle in [home.to_string(), in_json(home), USER.to_string()] {
        assert!(!project.contains(&needle), "{project}");
    }
    assert!(holds_tilde(&project, &["Art", "star.svg"]), "{project}");
}

/// The files with the data to run a job again are in no report, whatever
/// is ticked. The lines of the journal are: the card of the setting Recent
/// jobs says both.
#[test]
fn a_debug_report_has_nothing_of_the_stored_jobs() {
    use flatcraft_engine::jobs::stored;
    use flatcraft_engine::outlines;
    let r = usb_rig(SERIAL);
    // The outline is written after the job is over.
    let id = &cutlog::read(&r.h.config).entries[0].id;
    let started = std::time::Instant::now();
    while outlines::read(&r.h.config, id).is_err() {
        assert!(started.elapsed().as_secs() < 20, "no outline");
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    let files = names_in(&r.h.config.join(stored::DIR));
    // The job's data and its design.
    assert_eq!(files.len(), 2, "{files:?}");
    let all = ReportOptions {
        include_design: true,
        ..with_serials()
    };
    for opts in [ReportOptions::default(), all] {
        let zip = report(&r.s, opts).to_zip().unwrap();
        assert_nowhere(&zip, stored::DIR);
        assert_nowhere(&zip, stored::EXTENSION);
        // What every such file starts with, packed or not.
        assert_nowhere(&zip, stored::DESIGN_EXTENSION);
        assert_nowhere(&zip, "flatcraft-recent-job");
        assert_nowhere(&zip, "flatcraft-cut-list-entry");
        assert_nowhere(&zip, "listing.json");
        assert_nowhere(&zip, outlines::DIR);
        assert_nowhere(&zip, "flatcraft-cut-outline");
        for (name, _) in entries(&zip) {
            assert!(!files.contains(&name), "{name}");
        }
        let journal = entry(&zip, "cutlog-tail.jsonl").expect("the newest jobs");
        for line in ["Badge.flatcraft", "\"document\"", "\"force\""] {
            assert!(journal.contains(line), "{line} is not in {journal}");
        }
    }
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
    assert_eq!(j["usb"]["scope"], json!(HPGL_SCOPE));
}

const HPGL_SCOPE: &str =
    "Silhouette vendor ids and the printer-class HPGL cutter ids 0483:5750 and 7447:5419";

#[test]
fn the_report_lists_an_hpgl_cutter_with_its_strings() {
    let cutter = Found {
        vid: 0x0483,
        pid: 0x5750,
        serial: None,
        port: "20-1.4".into(),
        strings: UsbStrings {
            manufacturer: Some("XILI".into()),
            product: Some("STM32 USB DEVICE".into()),
        },
    };
    let (_h, s) = fresh(Arc::new(FakeFinder::new(vec![(cutter, vec![])])));
    let j = report(&s, ReportOptions::default()).json;
    assert_eq!(
        j["usb"]["devices"][0],
        json!({
            "vid": "0x0483",
            "pid": "0x5750",
            "manufacturer": "XILI",
            "product": "STM32 USB DEVICE",
            "serial": null,
        })
    );
    assert_eq!(j["usb"]["scope"], json!(HPGL_SCOPE));
    assert_eq!(flatcraft_engine::debug_report::USB_SCOPE, HPGL_SCOPE);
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
    // HPGL cutters over USB count too, not only Silhouette plotters.
    assert!(
        n.contains("No plotter on USB: FlatCraft sees no cutter it knows on USB."),
        "{n}"
    );
    assert!(!n.contains("Silhouette"), "{n}");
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
    // A linked file in the home, as Inkscape saves it, and a project
    // saved there.
    let art = r.h.home.join("Art");
    std::fs::create_dir_all(&art).unwrap();
    let star = art.join("star.svg");
    std::fs::write(&star, inkscape_svg(&r.h.home)).unwrap();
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
        if opts.include_design {
            assert!(any("~/Exports/star.png"), "the export file name as ~");
            assert!(any("file://~/Art/photo.png"), "the file link as ~");
            design_opens_with_matching_hashes(&zip);
        }
        let any_tilde = |parts: &[&str]| all.iter().any(|(_, t)| holds_tilde(t, parts));
        assert!(any_tilde(&["Projects", "Badge.flatcraft"]));
        assert!(
            any_tilde(&["held.lock"]),
            "the error text keeps its path as ~"
        );
    }
    // With the serials switch, the serial is in, and only the serial.
    let zip = report(&r.s, with_serials()).to_zip().unwrap();
    for needle in [USER, OWN_NAME, "Garage Cameo"] {
        assert_nowhere(&zip, needle);
    }
    assert!(entry(&zip, "report.json").unwrap().contains(SERIAL));
}

/// The `design.flatcraft` entry opens as a project: every source is there
/// under the sha256 its name claims.
fn design_opens_with_matching_hashes(zip: &[u8]) {
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(zip)).unwrap();
    let mut bytes = Vec::new();
    std::io::Read::read_to_end(&mut z.by_name("design.flatcraft").unwrap(), &mut bytes).unwrap();
    let a = flatcraft_core::project::Archive::from_bytes(&bytes).unwrap();
    for (name, b) in &a.sources {
        use sha2::Digest;
        let sha: String = sha2::Sha256::digest(b.as_ref())
            .iter()
            .map(|x| format!("{x:02x}"))
            .collect();
        assert!(name.contains(&sha), "{name} holds other bytes");
    }
    flatcraft_core::project::load_report_bytes(&bytes).unwrap();
    // No hash of a file before it was cleaned is left: every sha256 in
    // project.json is one of a stored source.
    let shas: Vec<String> = a
        .sources
        .keys()
        .map(|n| {
            n.trim_start_matches("sources/")
                .split('.')
                .next()
                .unwrap()
                .to_string()
        })
        .collect();
    let text = a.project.to_string();
    let hex = |c: char| c.is_ascii_hexdigit() && !c.is_ascii_uppercase();
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if hex(chars[i]) && (i == 0 || !hex(chars[i - 1])) {
            let run: String = chars[i..].iter().take_while(|c| hex(**c)).collect();
            if run.len() == 64 {
                assert!(shas.contains(&run), "{run} is no stored source: {text}");
            }
            i += run.len();
        } else {
            i += 1;
        }
    }
}

/// A 40 x 40 px PNG with a black square: a picture source.
fn png() -> Vec<u8> {
    let img = image::GrayImage::from_fn(40, 40, |x, y| {
        let inside = (10..30).contains(&x) && (10..30).contains(&y);
        image::Luma([if inside { 0 } else { 255 }])
    });
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

#[test]
fn text_sources_are_cleaned_and_pictures_are_kept_with_a_note() {
    let mut r = usb_rig(SERIAL);
    let art = r.h.home.join("Art");
    std::fs::create_dir_all(&art).unwrap();
    let star = art.join("star.svg");
    std::fs::write(&star, inkscape_svg(&r.h.home)).unwrap();
    run(&mut r.s, "object.import", json!({ "path": star }));
    let design = ReportOptions {
        include_design: true,
        ..ReportOptions::default()
    };
    let zip = report(&r.s, design).to_zip().unwrap();
    assert_nowhere(&zip, USER);
    design_opens_with_matching_hashes(&zip);
    assert!(!notes(&report_json(&zip)).contains("Pictures"));

    let photo = art.join("photo.png");
    std::fs::write(&photo, png()).unwrap();
    run(&mut r.s, "object.import", json!({ "path": photo }));
    let zip = report(&r.s, design).to_zip().unwrap();
    design_opens_with_matching_hashes(&zip);
    let n = notes(&report_json(&zip));
    assert!(n.contains(DESIGN_PICTURES_NOTE), "{n}");
}

#[test]
fn machine_labels_are_the_names_markers_jobs_and_the_cut_log_use() {
    let r = usb_rig(SERIAL);
    let zip = report(&r.s, ReportOptions::default()).to_zip().unwrap();
    let j = report_json(&zip);
    let labels: Vec<&str> = j["machines"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["label"].as_str().unwrap())
        .collect();
    assert_eq!(labels, ["File Output", "machine 2"]);
    for m in j["machines"].as_array().unwrap() {
        assert_eq!(m["label"], m["name"]);
    }
    let start = start_marker(&entry(&zip, "bytelog.jsonl").unwrap());
    assert_eq!(start["machine"], json!(labels[1]));
    assert_eq!(j["jobs"][0]["machine_name"], json!(labels[1]));
    let tail = entry(&zip, "cutlog-tail.jsonl").unwrap();
    let line: Value = serde_json::from_str(tail.lines().next().unwrap()).unwrap();
    assert_eq!(line["machine"], json!(labels[1]));
}

/// A session with an own preset "Rx" (id "rx", no maker or model, so a
/// marker names it by its name), a machine "Studio X" on it, and a send
/// to its simulator.
fn rx_rig() -> (Home, Session) {
    let h = home();
    let plotters = h.config.join("plotters");
    std::fs::create_dir_all(&plotters).unwrap();
    std::fs::write(
        plotters.join("rx.toml"),
        "id = \"rx\"\nname = \"Rx\"\ninherits = \"silhouette-cameo-2\"\nvendor = \"\"\nmodel = \"\"\n",
    )
    .unwrap();
    let mut m = Machines::seeded(Some(h.out.clone()));
    let studio = m.add(&info("rx", "Rx"), false);
    m.rename(&studio, "Studio X").unwrap();
    m.save(&h.config).unwrap();
    let profiles = ProfileStore::load(&h.config).unwrap();
    let mut s = Session::with_finder(
        profiles,
        Preferences::default(),
        true,
        h.config.clone(),
        Arc::new(FakeFinder::new(vec![])) as Arc<dyn Finder>,
    );
    s.home_dir = Some(h.home.clone());
    run(
        &mut s,
        "object.import_svg",
        json!({ "svg": SQUARE, "name": "square" }),
    );
    run(&mut s, "job.set_plotter", json!({ "id": "simulator:rx" }));
    let sent = run(&mut s, "job.send", json!({}));
    if let Some(id) = sent["job_id"].as_u64() {
        s.jobs.wait_finished(JobId(id)).unwrap();
    }
    (h, s)
}

#[test]
fn short_own_presets_and_their_simulator_become_placeholders() {
    let (_h, s) = rx_rig();
    let design = ReportOptions {
        include_design: true,
        ..ReportOptions::default()
    };
    let zip = report(&s, design).to_zip().unwrap();
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(&zip)).unwrap();
    let mut bytes = Vec::new();
    std::io::Read::read_to_end(&mut z.by_name("design.flatcraft").unwrap(), &mut bytes).unwrap();
    let a = flatcraft_core::project::Archive::from_bytes(&bytes).unwrap();
    assert_eq!(
        a.project["job"]["plotter_id"],
        json!("simulator:own-preset-1")
    );
    for (name, text) in all_texts(&zip) {
        for leak in ["simulator:rx", "\"rx\""] {
            assert!(!text.contains(leak), "{name} holds {leak}: {text}");
        }
    }
    let j = report_json(&zip);
    assert_eq!(j["document"]["plotter_id"], json!("simulator:own-preset-1"));
    let studio = &j["machines"][1];
    assert_eq!(studio["profile_id"], json!("own-preset-1"));
    assert_eq!(studio["preset"]["name"], json!("own preset 1"));
    let job = &j["jobs"][0];
    assert_eq!(job["machine"], json!("simulator:own-preset-1"), "{job}");
    assert_eq!(job["machine_name"], json!("Simulator (own preset 1)"));
    // A simulator run writes no markers; one put in by hand, as a
    // simulator of an own preset would name itself, and one of the own
    // machine on the preset with no maker or model.
    let marker = |machine_id: &str, machine: &str, plotter: &str| {
        LogRow::Marker(JobMarker {
            edge: MarkerEdge::Start,
            at: "2026-12-18T10:00:00Z".into(),
            job: JobId(77),
            name: "badge".into(),
            step: None,
            machine: machine.into(),
            machine_id: MachineId(machine_id.into()),
            plotter: plotter.into(),
            serial: None,
        })
    };
    s.jobs
        .push_log_row(marker("simulator:rx", "Simulator (Rx)", "Simulator (Rx)"));
    let studio_id = s.machines.list[1].id.0.clone();
    s.jobs.push_log_row(marker(&studio_id, "Studio X", "Rx"));
    let zip = report(&s, ReportOptions::default()).to_zip().unwrap();
    let markers: Vec<Value> = entry(&zip, "bytelog.jsonl")
        .unwrap()
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .filter(|v| v["marker"] == json!("start"))
        .collect();
    assert_eq!(markers[0]["machine"], json!("Simulator (own preset 1)"));
    assert_eq!(markers[0]["plotter"], json!("Simulator (own preset 1)"));
    assert_eq!(markers[1]["machine"], json!("machine 2"));
    assert_eq!(markers[1]["plotter"], json!("own preset 1"));
    for (name, text) in all_texts(&zip) {
        for leak in ["\"Rx\"", "(Rx)", "simulator:rx", "\"rx\"", "on Rx"] {
            assert!(!text.contains(leak), "{name} holds {leak}: {text}");
        }
    }
}

#[test]
fn material_notes_are_left_out() {
    let mut r = usb_rig(SERIAL);
    let id = r.s.doc().document.job.primary().material_id.clone();
    r.s.set_notes(&id, "Behind the red door").unwrap();
    let zip = report(&r.s, ReportOptions::default()).to_zip().unwrap();
    assert_nowhere(&zip, "Behind the red door");
    let j = report_json(&zip);
    let material = &j["materials"][0]["material"];
    assert_eq!(material["id"], json!(id));
    assert!(material.get("notes").is_none(), "{material}");
}

// The registry commands `debug.report` and `debug.report_inline`.

/// The file names right in `dir`, sorted.
fn names_in(dir: &Path) -> Vec<String> {
    let mut n: Vec<String> = std::fs::read_dir(dir)
        .map(|r| {
            r.flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    n.sort();
    n
}

fn no_plotter() -> Arc<FakeFinder> {
    Arc::new(FakeFinder::new(Vec::new()))
}

#[test]
fn an_agent_cannot_write_a_report_into_the_config_dir() {
    let (h, mut s) = fresh(no_plotter());
    let before = names_in(&h.config);
    for path in [
        h.config.join("report.zip"),
        h.config.join("sub").join("..").join("report.zip"),
    ] {
        let e = s
            .execute("debug.report", json!({ "path": path }), Origin::Agent)
            .unwrap_err();
        assert!(matches!(e, CommandError::Refused(_)), "{e}");
        assert!(e.to_string().contains("config directory"), "{e}");
        // The path would show the account name.
        assert!(!e.to_string().contains(h.config.to_str().unwrap()), "{e}");
    }
    assert_eq!(
        names_in(&h.config),
        before,
        "nothing went into the config dir"
    );
    let path = h.config.join("report.zip");
    s.execute("debug.report", json!({ "path": path }), Origin::User)
        .unwrap();
    assert!(path.is_file(), "the person may save it there");
}

#[test]
fn the_report_command_writes_the_zip_and_returns_its_summary() {
    let mut r = usb_rig(SERIAL);
    let out = tempfile::tempdir().unwrap();
    let path = out.path().join("r.zip");
    let v = run(&mut r.s, "debug.report", json!({ "path": path }));
    assert_eq!(v["path"], json!(path), "{v}");
    let bytes = std::fs::read(&path).unwrap();
    assert_eq!(v["bytes"], json!(bytes.len()), "{v}");
    assert!(
        v["files"]
            .as_array()
            .unwrap()
            .contains(&json!("report.json")),
        "{v}"
    );
    assert_eq!(
        v["left_out"],
        json!(["serial numbers", "design file"]),
        "{v}"
    );
    assert_nowhere(&bytes, SERIAL);
    assert!(entry(&bytes, "design.flatcraft").is_none());

    let v = run(
        &mut r.s,
        "debug.report",
        json!({ "path": path, "include_design": true, "include_serials": true, "machine_id": r.machine.0 }),
    );
    assert_eq!(v["left_out"], json!([]), "{v}");
    let bytes = std::fs::read(&path).unwrap();
    assert!(entry(&bytes, "design.flatcraft").is_some());
    assert_eq!(report_json(&bytes)["machine"]["id"], json!(r.machine.0));

    let unknown = CommandError::NotFound(
        "There is no machine with the id 'nope'. machines.list names them.".into(),
    );
    let e =
        r.s.execute(
            "debug.report",
            json!({ "path": path, "machine_id": "nope" }),
            Origin::Agent,
        )
        .unwrap_err();
    assert_eq!(e, unknown);
    let e =
        r.s.execute(
            "debug.report_inline",
            json!({ "machine_id": "nope" }),
            Origin::Agent,
        )
        .unwrap_err();
    assert_eq!(e, unknown);
}

#[test]
fn the_inline_report_matches_the_zip_and_writes_nothing() {
    let mut r = usb_rig(SERIAL);
    let out = tempfile::tempdir().unwrap();
    let path = out.path().join("r.zip");
    run(&mut r.s, "debug.report", json!({ "path": path }));
    let mut zipped = report_json(&std::fs::read(&path).unwrap());
    let config = names_in(&r.h.config);
    let folder = names_in(out.path());
    let v =
        r.s.execute("debug.report_inline", json!({}), Origin::Agent)
            .unwrap();
    let mut inline = v["report"].clone();
    zipped.as_object_mut().unwrap().remove("created");
    inline.as_object_mut().unwrap().remove("created");
    assert_eq!(inline, zipped);
    assert_eq!(names_in(&r.h.config), config);
    assert_eq!(names_in(out.path()), folder);
    let text = v["byte_log"]["text"].as_str().unwrap();
    assert!(text.starts_with("time_s\tdir\thex\tmeaning\n"), "{text}");
    assert!(!text.contains(SERIAL), "{text}");
    assert!(!text.contains(OWN_NAME), "{text}");
    assert!(!text.contains(r.h.home.to_str().unwrap()), "{text}");
    let total = v["byte_log"]["rows_total"].as_u64().unwrap();
    assert!(total > 0, "{v}");
    assert_eq!(v["byte_log"]["rows_returned"], json!(total.min(200)));
}

#[test]
fn a_full_byte_log_is_packed_whole_and_capped_inline() {
    use flatcraft_device::bytelog::{CAPACITY, Dir, LogEntry};
    let (h, mut s) = fresh(no_plotter());
    assert_eq!(CAPACITY, 100_000);
    for i in 0..CAPACITY {
        s.jobs.push_byte_log_entry(LogEntry {
            t_ms: i as u64,
            dir: Dir::Out,
            bytes: ESC_ENQ.to_vec(),
        });
    }
    let path = h.out.join("r.zip");
    run(&mut s, "debug.report", json!({ "path": path }));
    let jsonl = entry(&std::fs::read(&path).unwrap(), "bytelog.jsonl").unwrap();
    assert_eq!(jsonl.lines().count(), CAPACITY);

    // The registry checks the schema range first ...
    let e = s
        .execute(
            "debug.report_inline",
            json!({ "rows": 5000 }),
            Origin::Agent,
        )
        .unwrap_err();
    assert!(
        matches!(&e, CommandError::InvalidParams(m) if m.contains("rows") && m.contains("2000")),
        "{e}"
    );
    let v = run(&mut s, "debug.report_inline", json!({}));
    assert_eq!(v["byte_log"]["rows_total"], json!(CAPACITY));
    assert_eq!(v["byte_log"]["rows_returned"], json!(200));
    let text = v["byte_log"]["text"].as_str().unwrap();
    assert_eq!(text.lines().count(), 201, "a header and 200 rows");
    // The newest rows: the last one is at 99.999 s.
    assert!(text.lines().last().unwrap().starts_with("99.999"), "{text}");
    let v = run(&mut s, "debug.report_inline", json!({ "rows": 2000 }));
    assert_eq!(v["byte_log"]["rows_returned"], json!(2000));
    let v = run(&mut s, "debug.report_inline", json!({ "rows": 0 }));
    assert_eq!(v["byte_log"]["rows_returned"], json!(0));
    // ... and the agents' path, which builds off the lock, refuses with
    // the same words.
    let locked = e;
    let shared = Mutex::new(s);
    let e = flatcraft_engine::unlocked::execute(
        &shared,
        "debug.report_inline",
        json!({ "rows": 5000 }),
        Origin::Agent,
    )
    .unwrap_err();
    assert_eq!(e, locked);
    let v = flatcraft_engine::unlocked::execute(
        &shared,
        "debug.report_inline",
        json!({}),
        Origin::Agent,
    )
    .unwrap();
    assert_eq!(v["byte_log"]["rows_returned"], json!(200));
}

#[test]
fn the_agents_path_refuses_the_config_dir_and_unknown_machines() {
    use flatcraft_engine::unlocked;
    let (h, s) = fresh(no_plotter());
    assert!(unlocked::may_run_unlocked("debug.report"));
    assert!(unlocked::may_run_unlocked("debug.report_inline"));
    let shared = Mutex::new(s);
    let before = names_in(&h.config);
    let e = unlocked::execute(
        &shared,
        "debug.report",
        json!({ "path": h.config.join("x.zip") }),
        Origin::Agent,
    )
    .unwrap_err();
    assert!(matches!(e, CommandError::Refused(_)), "{e}");
    assert!(e.to_string().contains("config directory"), "{e}");
    assert_eq!(names_in(&h.config), before);
    let unknown = CommandError::NotFound(
        "There is no machine with the id 'nope'. machines.list names them.".into(),
    );
    let path = h.out.join("r.zip");
    for (id, params) in [
        (
            "debug.report",
            json!({ "path": path, "machine_id": "nope" }),
        ),
        ("debug.report_inline", json!({ "machine_id": "nope" })),
    ] {
        let e = unlocked::execute(&shared, id, params, Origin::Agent).unwrap_err();
        assert_eq!(e, unknown, "{id}");
    }
    assert!(!path.exists());
    let v = unlocked::execute(
        &shared,
        "debug.report",
        json!({ "path": path }),
        Origin::Agent,
    )
    .unwrap();
    assert_eq!(v["bytes"], json!(std::fs::metadata(&path).unwrap().len()));
}

#[test]
fn the_report_commands_change_nothing() {
    let mut r = usb_rig(SERIAL);
    let prefs = r.h.config.join("preferences.toml");
    let machines = r.h.config.join("machines.toml");
    let before = (
        r.s.doc().revision(),
        r.s.doc().undo.undo_len(),
        r.s.doc().dirty,
        std::fs::read(&prefs).unwrap(),
        std::fs::read(&machines).unwrap(),
    );
    let out = tempfile::tempdir().unwrap();
    let all = json!({ "path": out.path().join("r.zip"), "include_design": true, "include_serials": true });
    for origin in [Origin::User, Origin::Agent] {
        r.s.execute("debug.report", all.clone(), origin).unwrap();
        r.s.execute(
            "debug.report_inline",
            json!({ "include_serials": true }),
            origin,
        )
        .unwrap();
    }
    let after = (
        r.s.doc().revision(),
        r.s.doc().undo.undo_len(),
        r.s.doc().dirty,
        std::fs::read(&prefs).unwrap(),
        std::fs::read(&machines).unwrap(),
    );
    assert_eq!(after, before);
}

#[test]
fn the_report_lists_the_tools_without_the_names_a_person_typed() {
    use flatcraft_engine::machine_tools::NewTool;
    let mut r = usb_rig(SERIAL);
    let m = r.machine.clone();
    let blade = |angle_deg, name: &str| NewTool::Blade {
        numbered_cap: false,
        angle_deg,
        offset_mm: 0.4,
        name: name.into(),
    };
    let sixty = r.s.add_tool(&m, blade(60.0, "60° blade"), None).unwrap();
    r.s.add_tool(&m, blade(45.0, "Annas best knife"), None)
        .unwrap();
    let pen = NewTool::Pen {
        name: "Bo".into(),
        speed: 3,
        force: 7,
    };
    let pen = r.s.add_tool(&m, pen, None).unwrap();
    r.s.put_tool_in(&m, &sixty).unwrap();
    r.s.put_tool_in(&m, &pen).unwrap();
    // A tool of a newer FlatCraft: its own fields only by their names.
    let path = r.h.config.join(flatcraft_engine::machines::FILE_NAME);
    let text = std::fs::read_to_string(&path).unwrap();
    let roller = "\n[[machine.tools]]\nid = \"r-1\"\nkind = \"roller\"\nname = \"Annas roller\"\nnote = \"from Annas mother\"\n";
    std::fs::write(&path, format!("{text}{roller}")).unwrap();
    r.s.machines = Machines::read(&r.h.config).unwrap();
    assert_eq!(r.s.machines.list.last().unwrap().id, m);

    let zip = report(&r.s, ReportOptions::default()).to_zip().unwrap();
    assert_nowhere(&zip, "Annas");
    let j = report_json(&zip);
    let mine = j["machines"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["id"] == json!(m.0))
        .unwrap();
    assert_eq!(mine["blade"], json!(sixty));
    assert_eq!(mine["tool_in"], json!(pen));
    let tools = mine["tools"].as_array().unwrap();
    let names: Vec<&Value> = tools.iter().map(|t| &t["name"]).collect();
    assert_eq!(
        json!(names),
        json!([
            "Ratchet blade",
            "60° blade",
            "own tool 1",
            "own tool 2",
            "own tool 3"
        ])
    );
    let own: Vec<&Value> = tools.iter().map(|t| &t["default_name"]).collect();
    assert_eq!(json!(own), json!([true, true, false, false, false]));
    assert_eq!(tools[1]["kind"], json!("blade"));
    assert_eq!(tools[1]["angle_deg"], json!(60.0));
    assert_eq!(tools[1]["offset_mm"], json!(0.4));
    assert!(
        tools[1]["new_blade_at"].is_string(),
        "an added blade is new"
    );
    assert_eq!(tools[3]["id"], json!(pen));
    assert_eq!(
        (&tools[3]["speed"], &tools[3]["force"]),
        (&json!(3), &json!(7))
    );
    assert_eq!(tools[4]["kind"], json!("roller"));
    assert_eq!(tools[4]["not_read"], json!(["note"]));
}

/// A tool may be called like a key or a word of the report itself.
#[test]
fn a_tool_called_like_a_word_of_the_report_garbles_nothing() {
    use flatcraft_engine::machine_tools::NewTool;
    let build = |names: [&str; 4]| {
        let mut r = usb_rig(SERIAL);
        let m = r.machine.clone();
        for name in names {
            let pen = NewTool::Pen {
                name: name.into(),
                speed: 3,
                force: 7,
            };
            r.s.add_tool(&m, pen, None).unwrap();
        }
        let zip = report(&r.s, ReportOptions::default()).to_zip().unwrap();
        report_json(&zip)["machines"]
            .as_array()
            .unwrap()
            .iter()
            .find(|x| x["id"] == json!(m.0))
            .unwrap()
            .clone()
    };
    /// Keys and strings of `v`, without ids, which differ in every rig.
    fn words(v: &Value, out: &mut Vec<String>) {
        match v {
            Value::String(s) => out.push(s.clone()),
            Value::Array(a) => a.iter().for_each(|v| words(v, out)),
            Value::Object(o) => o.iter().filter(|(k, _)| *k != "id").for_each(|(k, v)| {
                out.push(k.clone());
                words(v, out);
            }),
            _ => {}
        }
    }
    let of = |names| {
        let mut out = Vec::new();
        words(&build(names), &mut out);
        out
    };
    let plain = of(["Annas one", "Annas two", "Annas three", "Annas four"]);
    let odd = of(["speed", "pen", "usb", "name"]);
    assert!(plain.contains(&"own tool 4".to_string()));
    assert_eq!(
        odd, plain,
        "only the typed names are swapped, by their number"
    );
}

/// The design names the tool of a step, also one that is no longer there.
#[test]
fn the_design_hides_the_name_of_a_tool_a_person_typed() {
    use flatcraft_engine::machine_tools::NewTool;
    let mut r = usb_rig(SERIAL);
    let m = r.machine.clone();
    let blade = |name: &str| NewTool::Blade {
        numbered_cap: false,
        angle_deg: 60.0,
        offset_mm: 0.4,
        name: name.into(),
    };
    r.s.add_tool(&m, blade("Annas"), None).unwrap();
    r.s.add_tool(&m, blade("60° blade"), None).unwrap();
    let named = |r: &mut Rig, name: &str| {
        r.s.doc_mut().document.job.steps[0].tool_name = name.into();
        let options = ReportOptions {
            include_design: true,
            ..ReportOptions::default()
        };
        let zip = report(&r.s, options).to_zip().unwrap();
        assert_nowhere(&zip, "Annas");
        assert_nowhere(&zip, "Berta");
        let texts = all_texts(&zip);
        let design = texts.iter().find(|(n, _)| n.ends_with("project.json"));
        let design: Value = serde_json::from_str(&design.expect("a design").1).unwrap();
        design["job"]["steps"][0]["tool_name"].clone()
    };
    assert_eq!(named(&mut r, "Annas"), json!("own tool 1"));
    assert_eq!(named(&mut r, "Berta"), json!("own tool"));
    assert_eq!(named(&mut r, "60° blade"), json!("60° blade"));
}

/// The names of the files "Save as file..." writes hold the machine, the
/// material, the tool and the step: none of them, and no folder of a stick,
/// gets into a report.
#[test]
fn a_saved_file_brings_no_own_name_into_the_report() {
    let mut r = usb_rig(SERIAL);
    r.s.machines.rename(&r.machine, "Quokka Cutter").unwrap();
    r.s.machines.save(&r.h.config).unwrap();
    let new = NewTool::Blade {
        name: "Narwhal Edge".into(),
        offset_mm: 0.5,
        numbered_cap: true,
        angle_deg: 45.0,
    };
    let tool = r.s.add_tool(&r.machine, new, Some(45.0)).unwrap();
    let material =
        r.s.new_material(NewMaterial {
            name: "Wombat Sparkle".into(),
            brand: None,
            type_id: "adhesive-vinyl-permanent".into(),
            facts: FactsOverride::default(),
            new_kind: false,
            cleared: Default::default(),
        })
        .unwrap();
    r.s.pick_machine(r.s.doc().id(), Some(r.machine.clone()));
    run(
        &mut r.s,
        "steps.set",
        json!({ "id": 1, "name": "Axolotl Layer", "material_id": material, "tool_id": tool }),
    );
    // A second step, so the names have every part.
    let step = run(&mut r.s, "steps.add", json!({ "name": "Ocelot Layer" }))["id"].clone();
    run(
        &mut r.s,
        "object.add_basic_shape",
        json!({ "kind": "rectangle", "step": step, "center_mm": [120, 50],
                "settings": { "width_mm": 20, "height_mm": 20 } }),
    );
    let step_one = json!({ "id": step, "material_id": material, "tool_id": tool });
    run(&mut r.s, "steps.set", step_one);
    // Outside the home folder, like a stick.
    let stick = tempfile::tempdir().unwrap();
    let folder = stick.path().join("Pangolin Stick");
    std::fs::create_dir(&folder).unwrap();
    let reply = run(
        &mut r.s,
        "job.save_file",
        json!({ "path": folder.join("fox.gpgl"), "machine_id": r.machine.0 }),
    );
    assert!(reply["log_error"].is_null(), "{reply}");
    let written = reply["files"][1]["path"].as_str().unwrap().to_lowercase();
    let own = ["quokka", "wombat", "narwhal", "ocelot"];
    for part in own.iter().chain(&["pangolin"]) {
        assert!(written.contains(part), "{part}: {written}");
    }
    let all = ReportOptions {
        include_design: false,
        ..with_serials()
    };
    for opts in [ReportOptions::default(), all] {
        let (report, log) = Snapshot::take(&r.s, None, opts).unwrap().build_inline(50);
        let zip = report.to_zip().unwrap();
        let mut texts = all_texts(&zip);
        texts.push(("inline".into(), log.text));
        for (name, text) in &texts {
            let text = text.to_lowercase();
            for word in own.iter().chain(&["axolotl", "pangolin"]) {
                let around = context(&text, word);
                assert!(!text.contains(word), "{name} holds {word}: {around}");
            }
        }
        // The files are still told apart, by number and ending.
        let journal = entry(&zip, "cutlog-tail.jsonl").unwrap();
        assert!(journal.contains("saved file 2.gpgl"), "{journal}");
    }
}
