//! A job of a plotter that was saved as a file ("Save as file..."): what the
//! cut log and everything that reads it make of it. Such a file is not a cut
//! until the person rates it.

use crate::common;
use crate::cut_log::{LINE_0_1_0, LINE_0_2_0, LINE_0_3_0};

use std::path::PathBuf;

use common::{Dirs, dirs, rate_all, run, session};
use flatcraft_device::PresetInfo;
use flatcraft_engine::cutlog::{self, CutEntry, Target};
use flatcraft_engine::machines::{MachineId, Machines, blade_cut_m};
use flatcraft_engine::materials::recent_materials;
use flatcraft_engine::registry;
use flatcraft_engine::session::{Origin, Session};
use flatcraft_materials::record::CutResult;
use serde_json::{Value, json};

const CAMEO: &str = "silhouette-cameo-2";
const CARD: &str = "cardstock-light";

/// A job with cardstock on `machine` that went to `target`, with everything
/// Done, as the entry of a finished job of 4 m.
fn entry(id: &str, date: &str, machine: &MachineId, target: Target) -> CutEntry {
    serde_json::from_value(json!({
        "id": id, "date": date, "document": "Fox",
        "plotter_id": CAMEO, "plotter": "Silhouette Cameo 2",
        "material_id": CARD, "material": "Card",
        "mat_id": "cameo-12x12", "mat": "Cameo 12 x 12 in",
        "speed": 3, "force": 14, "passes": 2, "strategy": "quality",
        "size": { "bytes": 1, "toolpaths": 1, "cut_mm": 4000.0, "travel_mm": 1.0 },
        "target": target, "machine_id": machine, "machine": "Cameo",
        "end": { "state": "done" },
        "steps": [{
            "name": "Cut", "tool": "blade", "material_id": CARD, "material": "Card",
            "speed": 3, "force": 14, "passes": 2, "state": "done",
            "blade": "silhouette-ratchet", "step_id": 1, "cut_mm": 4000.0,
        }],
        "blade": "silhouette-ratchet",
    }))
    .unwrap()
}

fn saved() -> Target {
    Target::Saved {
        files: vec![PathBuf::from("/Volumes/STICK/Fox.gpgl")],
    }
}

/// A session whose open design in cardstock goes to a Cameo 2, with that
/// machine.
fn on_a_cameo(d: &Dirs) -> (Session, MachineId) {
    let mut s = session(d);
    s.machines = Machines::default();
    let machine = s.machines.add(
        &PresetInfo {
            id: CAMEO.into(),
            name: "Cameo".into(),
            system: true,
            inherits: None,
            simulator: false,
            developer: false,
            import_hint: None,
        },
        false,
    );
    s.machines.save(d.config.path()).unwrap();
    run(
        &mut s,
        "object.add_basic_shape",
        json!({ "kind": "rectangle", "settings": { "width_mm": 20, "height_mm": 20 }, "center_mm": [50, 50] }),
    );
    run(&mut s, "job.set_material", json!({ "id": CARD }));
    run(&mut s, "job.set_plotter", json!({ "id": CAMEO }));
    s.pick_machine(s.doc().id(), Some(machine.clone()));
    (s, machine)
}

fn add(d: &Dirs, e: &CutEntry) {
    cutlog::append(d.config.path(), e).unwrap();
}

/// What the log says about cardstock, by entry id: last time, last good, the
/// cut to rate and the last good cut where the design goes.
fn says(s: &Session) -> [Option<String>; 4] {
    let log = s.cut_log();
    let id = |e: Option<&CutEntry>| e.map(|e| e.id.clone());
    [
        id(log.last_time(CARD)),
        id(log.last_good(CARD)),
        id(log.to_rate(CARD)),
        id(s.last_good_cut(s.doc().id()).as_ref()),
    ]
}

fn ids<const N: usize>(of: [&str; N]) -> [Option<String>; N] {
    of.map(|id| (!id.is_empty()).then(|| id.to_string()))
}

#[test]
fn it_is_no_cut_until_it_is_rated() {
    let d = dirs();
    let (mut s, m) = on_a_cameo(&d);
    // Alone in the log: the material was never cut.
    add(&d, &entry("file", "2026-12-03T10:00:00Z", &m, saved()));
    assert_eq!(says(&s), ids(["", "", "", ""]));
    let known = |s: &Session| s.cut_log().has_cut(&s.materials.data, CARD);
    assert!(!known(&s));
    assert!(recent_materials(&s, 5).is_empty());
    assert!(!s.cut_log().entries[0].was_cut());

    // Between two cuts, and as the newest.
    add(&d, &entry("cut", "2026-12-04T10:00:00Z", &m, Target::Usb));
    add(&d, &entry("file-2", "2026-12-05T10:00:00Z", &m, saved()));
    assert_eq!(says(&s), ids(["cut", "", "cut", ""]));
    rate_all(&mut s, "cut", true, "").unwrap();
    assert_eq!(says(&s), ids(["cut", "cut", "", "cut"]));

    // The person cut the file and says so: now it is a cut like any other.
    rate_all(&mut s, "file-2", true, "from the stick").unwrap();
    assert_eq!(says(&s), ids(["file-2", "file-2", "", "file-2"]));
    let log = s.cut_log();
    let e = log.get("file-2").unwrap();
    assert!(e.is_saved_file() && e.was_cut() && e.is_design_cut());
    assert_eq!(
        e.rating.as_ref().unwrap().steps,
        [(0, CutResult::Worked)],
        "rated as a cut is"
    );
    assert!(!log.get("file").unwrap().was_cut(), "the other one is not");
}

/// A rating that says it did not work means it was cut, too.
#[test]
fn a_bad_rating_makes_it_a_cut_but_no_good_one() {
    let d = dirs();
    let (mut s, m) = on_a_cameo(&d);
    add(&d, &entry("file", "2026-12-03T10:00:00Z", &m, saved()));
    rate_all(&mut s, "file", false, "").unwrap();
    assert_eq!(says(&s), ids(["file", "", "", ""]));
    assert_eq!(recent_materials(&s, 5), [CARD]);
    assert!(s.cut_log().has_cut(&s.materials.data, CARD));
}

#[test]
fn it_wears_no_blade() {
    let d = dirs();
    let (mut s, m) = on_a_cameo(&d);
    s.mark_new_blade(&m, None).unwrap();
    let metres = |s: &Session| blade_cut_m(&s.cut_log(), s.machines.get(&m).unwrap(), None);
    let now = cutlog::now();
    add(&d, &entry("cut", &now, &m, Target::Usb));
    assert_eq!(metres(&s), Some(4.0));
    add(&d, &entry("file", &now, &m, saved()));
    assert_eq!(metres(&s), Some(4.0));
    rate_all(&mut s, "file", true, "").unwrap();
    assert!(s.cut_log().get("file").unwrap().was_cut());
    assert_eq!(metres(&s), Some(4.0), "also after a rating");
    // A removed job keeps its metres. This one has none.
    s.remove_cut_entries(&["file".to_string()]).unwrap();
    assert_eq!(s.cut_log().removed_entries.len(), 1);
    assert_eq!(metres(&s), Some(4.0));
}

/// A done cut as 0.4.0 wrote it, run again from another one.
const LINE_0_4_0: &str = r##"{"kind":"cut","id":"c-0004","date":"2026-12-22T10:00:00Z","document":"Cat","path":"/designs/Cat.flatcraft","plotter_id":"silhouette-cameo-2","plotter":"Silhouette Cameo 2","material_id":"adhesive-vinyl-permanent","material":"Adhesive vinyl","mat_id":"cameo-12x12","mat":"Cameo 12 x 12 in","speed":5,"force":12,"passes":1,"strategy":"quality","keep_mode":"pieces","size":{"bytes":900,"toolpaths":2,"cut_mm":300.0,"travel_mm":80.0},"target":{"kind":"usb"},"machine_id":"m-fedcba9876543210","machine":"Cameo","end":{"state":"done"},"steps":[{"name":"Cut","tool":"blade","material_id":"adhesive-vinyl-permanent","material":"Adhesive vinyl","speed":5,"force":12,"passes":1,"state":"done","blade":"silhouette-ratchet","blade_depth":2,"cut_intent":"kiss","step_id":1,"material_type":"vinyl","bounds":{"x0":20.0,"y0":20.0,"x1":70.0,"y1":70.0},"material_colour":"#D02020"}],"thumbnail":"c-0004.png","blade":"silhouette-ratchet","blade_depth":2,"cut_intent":"kiss","blade_cut_m":1.5,"again_of":"c-0002"}"##;

/// The lines of every release before load as they did, are written back byte
/// for byte, and none of them is a saved file.
#[test]
fn a_log_of_0_4_0_loads() {
    let d = dirs();
    let lines = [LINE_0_1_0, LINE_0_2_0, LINE_0_3_0, LINE_0_4_0];
    let text = lines.map(|l| format!("{l}\n")).concat();
    std::fs::write(cutlog::path(d.config.path()), &text).unwrap();
    let log = cutlog::read(d.config.path());
    assert!(log.diagnostics.is_empty(), "{:?}", log.diagnostics);
    let found: Vec<&str> = log.entries.iter().map(|e| e.id.as_str()).collect();
    assert_eq!(found, ["c-0001", "c-0002", "c-0003", "c-0004"]);
    assert!(
        log.entries
            .iter()
            .all(|e| e.was_cut() && !e.is_saved_file())
    );
    let other = dirs();
    log.entries.iter().for_each(|e| add(&other, e));
    let written = std::fs::read_to_string(cutlog::path(other.config.path())).unwrap();
    assert_eq!(written, text);
}

/// Agents see that it was a file and which, so that they do not take it for a
/// cut: the history by name only, the journal with the folder.
#[test]
fn agents_see_that_it_was_saved_as_a_file() {
    let d = dirs();
    let (mut s, m) = on_a_cameo(&d);
    add(&d, &entry("cut", "2026-12-03T10:00:00Z", &m, Target::Usb));
    add(&d, &entry("file", "2026-12-04T10:00:00Z", &m, saved()));
    let mut ask = |id: &str| s.execute(id, json!({}), Origin::Agent).unwrap();
    let target = json!({ "kind": "saved", "files": ["Fox.gpgl"] });
    assert_eq!(ask("job.history")["entries"][0]["target"], target);
    let jobs = ask("jobs.list");
    assert_eq!(jobs["history"][0]["entry"]["target"], target);
    let journal = ask("journal.list");
    assert_eq!(
        journal["entries"][0]["saved_files"],
        json!(["/Volumes/STICK/Fox.gpgl"])
    );
    assert_eq!(journal["entries"][1].get("saved_files"), None::<&Value>);
    let all = registry::all();
    for (id, word) in [
        ("job.history", "saved (with files"),
        ("jobs.list", "saved as a file"),
        ("journal.list", "saved_files"),
    ] {
        let c = all.iter().find(|c| c.id() == id).unwrap();
        assert!(c.description().contains(word), "{id}: {word}");
    }
}

/// A note without an id goes to the newer of the last job that ended and the
/// newest saved file, and to the same one after a restart. The reply says
/// that it is a file.
#[test]
fn a_note_goes_to_the_newer_of_cut_and_file() {
    let d = dirs();
    let (mut s, m) = on_a_cameo(&d);
    let note = |s: &mut Session| {
        let text = json!({ "text": "It tore" });
        let v = s.execute("journal.note", text, Origin::Agent).unwrap();
        (v["entry_id"].clone(), v.get("saved_files").cloned())
    };
    let files = Some(json!(["/Volumes/STICK/Fox.gpgl"]));
    add(&d, &entry("cut", "2026-12-03T10:00:00Z", &m, Target::Usb));
    add(&d, &entry("file", "2026-12-04T10:00:00Z", &m, saved()));
    assert_eq!(note(&mut s), (json!("file"), files.clone()));
    assert_eq!(note(&mut session(&d)), (json!("file"), files));
    add(&d, &entry("cut-2", "2026-12-05T10:00:00Z", &m, Target::Usb));
    assert_eq!(note(&mut s), (json!("cut-2"), None));
    assert_eq!(note(&mut session(&d)), (json!("cut-2"), None));
}
