//! A job of a plotter that was saved as a file ("Save as file..."): what the
//! cut log and everything that reads it make of it. Such a file is not a cut
//! until the person rates it.

use crate::common;
use crate::cut_log::{LINE_0_1_0, LINE_0_2_0, LINE_0_3_0};

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use common::{Dirs, dirs, rate_all, run, session};
use flatcraft_core::document::{ObjectId, Tool};
use flatcraft_device::bytelog::ByteLog;
use flatcraft_device::gpgl::CheckedJob;
use flatcraft_device::{
    PlotterProfile, PresetInfo, Protocol, RunControl, SendReport, Transport, TransportError,
    TransportSpec,
};
use flatcraft_engine::commands::job::NOTHING_SELECTED;
use flatcraft_engine::cutlog::{self, CutEntry, JobEnd, Target};
use flatcraft_engine::jobs::again;
use flatcraft_engine::jobs::runner::OutputFolder;
use flatcraft_engine::jobs::send::{Click, FALLBACK_MAT, click_for_file};
use flatcraft_engine::jobs::state::ToolLine;
use flatcraft_engine::jobs::stored::{self, Unusable};
use flatcraft_engine::jobs::{FrozenJob, JobId, JobState, Payload, StepState, TransportFactory};
use flatcraft_engine::journal::{self, EndKind, Filter, Sort};
use flatcraft_engine::machine_tools::NewTool;
use flatcraft_engine::machines::{Machine, MachineId, Machines, blade_cut_m};
use flatcraft_engine::materials::{NO_PANEL_VALUE, recent_materials};
use flatcraft_engine::mirror::CHOOSE_FIRST;
use flatcraft_engine::registry;
use flatcraft_engine::save_file::{
    self, LADDER_NOT_KEPT, Saved, TEST_NOT_KEPT, Taken, can_save, file_names,
};
use flatcraft_engine::session::{CommandError, Origin, Session};
use flatcraft_engine::unlocked;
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

// ------------------------------------------------- "Save as file..." itself

/// Transports that open nothing and keep what they were given.
#[derive(Clone, Default)]
pub(crate) struct Fake(
    pub(crate) Arc<Mutex<(usize, Vec<Vec<u8>>)>>,
    pub(crate) Option<PlotterProfile>,
);

impl Fake {
    /// How often a plotter was opened, and what it got.
    pub(crate) fn got(&self) -> (usize, Vec<Vec<u8>>) {
        self.0.lock().unwrap().clone()
    }
}

impl Transport for Fake {
    fn send_job(
        &mut self,
        job: &CheckedJob,
        _name: &str,
        _log: &mut ByteLog,
        _ctl: &mut dyn RunControl,
    ) -> Result<SendReport, TransportError> {
        self.0.lock().unwrap().1.push(job.bytes.clone());
        Ok(SendReport {
            files: Vec::new(),
            bytes_sent: job.bytes.len(),
            end_confirmed: true,
        })
    }
}

impl TransportFactory for Fake {
    /// A job that runs again is compared with it.
    fn profile_now(&self, _machine: &MachineId) -> Option<PlotterProfile> {
        self.1.clone()
    }

    fn open(
        &self,
        _machine: &Machine,
        _profile: &PlotterProfile,
        _folder: Option<OutputFolder>,
        _estimate_s: f64,
    ) -> Result<Box<dyn Transport + Send>, TransportError> {
        self.0.lock().unwrap().0 += 1;
        Ok(Box::new(self.clone()))
    }
}

const JINKA: &str = "jinka-xl-pro-721";

/// A design with a square for one machine of a preset, on [`Fake`].
pub(crate) struct Shop {
    pub(crate) d: Dirs,
    pub(crate) s: Session,
    m: MachineId,
    fake: Fake,
}

fn square(s: &mut Session, x: f64, size: f64) -> u64 {
    let what = json!({ "kind": "rectangle", "center_mm": [x, 60],
        "settings": { "width_mm": size, "height_mm": 20 } });
    run(s, "object.add_basic_shape", what)["id"]
        .as_u64()
        .unwrap()
}

/// Values of the step's own, so that every plotter has something to send.
fn values(s: &mut Session, step: u64) {
    let what = json!({ "id": step, "speed": 5, "force": 10, "passes": 1 });
    run(s, "steps.set", what);
}

pub(crate) fn shop(preset: &str) -> Shop {
    let d = dirs();
    let mut s = session(&d);
    let info = s.profiles.plotters().into_iter().find(|p| p.id == preset);
    let m = s.machines.add(&info.unwrap(), false);
    s.machines.save(d.config.path()).unwrap();
    let fake = Fake(Arc::default(), s.profiles.plotter(preset).ok());
    s.use_transports(Box::new(fake.clone()));
    run(&mut s, "job.set_plotter", json!({ "id": preset }));
    square(&mut s, 40.0, 20.0);
    values(&mut s, 1);
    Shop { d, s, m, fake }
}

impl Shop {
    /// Another step with a square of its own; its id.
    fn step(&mut self, tool: &str, x: f64) -> u64 {
        let last = self.s.doc().document.job.steps.last().unwrap().id.0;
        let what = json!({ "tool": tool, "after": last });
        let id = run(&mut self.s, "steps.add", what)["id"].as_u64().unwrap();
        let object = square(&mut self.s, x, 20.0);
        let to = json!({ "ids": [object], "step": id });
        run(&mut self.s, "object.set_step", to);
        values(&mut self.s, id);
        id
    }

    fn blade(&mut self, angle_deg: f64, offset_mm: f64) -> String {
        let new = NewTool::Blade {
            numbered_cap: false,
            angle_deg,
            offset_mm,
            name: format!("Blade {angle_deg}"),
        };
        self.s.add_tool(&self.m, new, Some(45.0)).unwrap()
    }

    fn click(&self) -> Result<Click, CommandError> {
        let doc = self.s.doc().id();
        click_for_file(&self.s, doc, None, None, None, Origin::User)
    }

    /// The job as the click for a file freezes it.
    pub(crate) fn job(&self) -> FrozenJob {
        self.click().unwrap().freeze(None).unwrap().into_job()
    }

    /// Saves `job` with the session of the shop.
    pub(crate) fn save(
        self,
        job: &FrozenJob,
        to: &Path,
        taken: Taken,
    ) -> (Self, Result<Saved, CommandError>) {
        self.save_as(job, to, taken, Origin::User)
    }

    fn save_as(
        self,
        job: &FrozenJob,
        to: &Path,
        taken: Taken,
        origin: Origin,
    ) -> (Self, Result<Saved, CommandError>) {
        let Shop { d, s, m, fake } = self;
        let s = Mutex::new(s);
        let saved = save_file::save(&s, job, to, taken, origin);
        let s = s.into_inner().unwrap();
        (Shop { d, s, m, fake }, saved)
    }

    /// Runs what Send sends to its end; what the plotter got.
    fn send(&mut self) -> Vec<Vec<u8>> {
        self.send_with(json!({}))
    }

    fn send_with(&mut self, params: Value) -> Vec<Vec<u8>> {
        let id = run(&mut self.s, "job.send", params)["job_id"]
            .as_u64()
            .unwrap();
        self.ends(JobId(id));
        self.fake.got().1
    }

    /// Starts every step of the job until it is done.
    fn ends(&self, id: JobId) {
        let until = Instant::now() + Duration::from_secs(20);
        loop {
            let state = self.s.jobs.get(id).unwrap().state;
            match state {
                JobState::Done => break,
                JobState::Waiting(_) => {
                    let _ = self.s.jobs.start(id, Origin::User, false);
                }
                _ => assert!(state.is_active(), "{state:?}"),
            }
            assert!(Instant::now() < until, "{state:?}");
            std::thread::sleep(Duration::from_millis(2));
        }
        self.s.jobs.wait_finished(id).unwrap();
    }

    fn machine(&self) -> Machine {
        let all = Machines::read(self.d.config.path()).unwrap();
        all.get(&self.m).unwrap().clone()
    }

    fn log(&self) -> cutlog::CutLog {
        cutlog::read(self.d.config.path())
    }
}

/// The names in `dir`, sorted.
fn names_in(dir: &Path) -> Vec<String> {
    let files = std::fs::read_dir(dir).unwrap();
    let mut names: Vec<String> = files
        .map(|f| f.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

fn read_all(files: &[PathBuf]) -> Vec<Vec<u8>> {
    files.iter().map(|f| std::fs::read(f).unwrap()).collect()
}

/// `job` with `n` steps, all like its first one.
fn with_steps(job: &FrozenJob, n: usize) -> FrozenJob {
    FrozenJob {
        steps: vec![job.steps[0].clone(); n],
        ..job.clone()
    }
}

#[test]
fn the_file_is_what_usb_gets() {
    let d = dirs();
    let mut all = session(&d).profiles.plotters();
    all.retain(|p| {
        let plotter = session(&d).profiles.plotter(&p.id).unwrap();
        matches!(plotter.transport, TransportSpec::Usb { .. })
    });
    assert!(all.len() > 5, "{}", all.len());
    for preset in all {
        for steps in [1, 3] {
            let mut b = shop(&preset.id);
            if steps == 3 {
                let (wide, sharp) = (b.blade(45.0, 0.38), b.blade(60.0, 0.23));
                b.step("pen", 70.0);
                let last = b.step("blade", 100.0);
                for (step, tool) in [(1, wide), (last, sharp)] {
                    run(
                        &mut b.s,
                        "steps.set",
                        json!({ "id": step, "tool_id": tool }),
                    );
                    values(&mut b.s, step);
                }
            }
            let to = b.d.out.path().join("fox.x");
            let job = b.job();
            assert_eq!(job.steps.len(), steps, "{}", preset.id);
            let (mut b, saved) = b.save(&job, &to, Taken::Refuse);
            let files = saved.unwrap().files;
            assert_eq!(files.len(), steps);
            let ending = match job.profile.protocol {
                Protocol::Hpgl { .. } => ".plt",
                _ => ".gpgl",
            };
            assert!(files.iter().all(|f| f.to_str().unwrap().ends_with(ending)));
            assert!(read_all(&files) == b.send(), "{} {steps}", preset.id);
        }
    }
}

/// The same with the settings of a job that change its bytes, and for a part
/// of it.
#[test]
fn the_file_of_other_settings_is_what_usb_gets() {
    let mirrored = |b: &mut Shop| {
        run(&mut b.s, "job.set_mirror", json!({ "mirror": "layout" }));
    };
    let twice = |b: &mut Shop| {
        run(&mut b.s, "steps.set", json!({ "id": 1, "passes": 2 }));
    };
    let on_a_roll = |b: &mut Shop, start: bool| {
        run(&mut b.s, "job.set_media", json!({ "id": "roll" }));
        let on = json!({ "on": start });
        run(&mut b.s, "job.set_start_at_origin", on);
    };
    type Change<'a> = &'a dyn Fn(&mut Shop);
    let rows: [(&str, &str, Change); 7] = [
        ("plain mat", CAMEO, &|_| ()),
        ("mirrored", CAMEO, &mirrored),
        ("two passes", CAMEO, &twice),
        ("plain roll", JINKA, &|b| on_a_roll(b, true)),
        ("start at the origin off", JINKA, &|b| on_a_roll(b, false)),
        ("roll mirrored", JINKA, &|b| {
            on_a_roll(b, true);
            mirrored(b);
        }),
        ("roll two passes", JINKA, &|b| {
            on_a_roll(b, true);
            twice(b);
        }),
    ];
    let mut plain: std::collections::BTreeMap<&str, Vec<Vec<u8>>> = Default::default();
    for (what, preset, change) in rows {
        let mut b = shop(preset);
        // Not beside each other, so a mirrored cut is another one.
        let wide = square(&mut b.s, 90.0, 35.0);
        change(&mut b);
        let one = b.s.doc().document.objects[0].id;
        assert_ne!(one.0, wide);
        let saved = |b: Shop, only: Option<BTreeSet<ObjectId>>, name: &str| {
            let doc = b.s.doc().id();
            let click = click_for_file(&b.s, doc, None, None, only, Origin::User).unwrap();
            let job = click.freeze(None).unwrap().into_job();
            let to = b.d.out.path().join(name);
            let (b, saved) = b.save(&job, &to, Taken::Refuse);
            (b, read_all(&saved.unwrap().files))
        };
        let (b, whole) = saved(b, None, "whole.x");
        let (mut b, part) = saved(b, Some(BTreeSet::from([one])), "part.x");
        assert_ne!(part, whole, "{what}");
        assert_eq!(b.send(), whole, "{what}");
        let sent = b.send_with(json!({ "ids": [one.0] }));
        assert_eq!(sent[1..], part, "{what}, a part");
        // The setting is one that changes the bytes.
        match plain.get(preset) {
            None => drop(plain.insert(preset, whole)),
            Some(plain) => assert_ne!(*plain, whole, "{what}"),
        }
    }
}

#[test]
fn nothing_else_happens() {
    let mut b = shop(CAMEO);
    let (first, _) = (b.blade(45.0, 0.45), b.blade(60.0, 0.6));
    run(&mut b.s, "steps.set", json!({ "id": 1, "tool_id": first }));
    values(&mut b.s, 1);
    let sheet = run(
        &mut b.s,
        "tools.test_patterns",
        json!({ "preset": "peel_test", "place": "free_spot" }),
    );
    let doc = b.s.doc().document.clone();
    let pattern = doc.objects.iter().find(|o| o.test_pattern.is_some());
    let only = BTreeSet::from([pattern.unwrap_or_else(|| panic!("{sheet}")).id]);
    let before = Machines::read(b.d.config.path()).unwrap();
    let out = b.d.out.path().to_path_buf();
    for only in [None, Some(only)] {
        let id = b.s.doc().id();
        let click = click_for_file(&b.s, id, None, None, only, Origin::User).unwrap();
        let job = click.freeze(None).unwrap().into_job();
        let (after, saved) = b.save(&job, &out.join("fox.gpgl"), Taken::NextFree);
        b = after;
        saved.unwrap();
    }
    assert!(b.s.jobs.jobs().is_empty());
    assert_eq!(b.fake.got().0, 0, "no plotter was opened");
    let same = format!("{:?}", b.s.doc().document) == format!("{doc:?}");
    assert!(same, "no pattern is cut alone");
    // Of the machine only the folder.
    let mut now = Machines::read(b.d.config.path()).unwrap();
    let m = now.list.iter_mut().find(|m| m.id == b.m).unwrap();
    assert_eq!(m.job_files.take(), Some(out.clone()));
    assert_eq!(now, before);
    assert_eq!(b.s.machines.get(&b.m).unwrap().job_files, Some(out));
    // A machine that never saved one has nothing of it in its file.
    let text = toml::to_string(&before).unwrap();
    assert!(!text.contains("job_files"), "{text}");
}

#[test]
fn one_file_per_step() {
    let mut b = shop(JINKA);
    let second = b.step("blade", 80.0);
    run(
        &mut b.s,
        "steps.set",
        json!({ "id": second, "name": "Rot / Gold" }),
    );
    let mut job = b.job();
    job.steps
        .iter_mut()
        .for_each(|s| s.material = "Vinyl".into());
    job.machine_name = "Jinka 721".into();
    let to = b.d.out.path().join("sticker.plt");
    let (_b, saved) = b.save(&job, &to, Taken::Refuse);
    let files = saved.unwrap().files;
    let names: Vec<&str> = files
        .iter()
        .map(|f| f.file_name().unwrap().to_str().unwrap())
        .collect();
    assert_eq!(
        names,
        [
            "sticker_1_vinyl_Blade_Jinka-721.plt",
            "sticker_2_Rot-Gold_vinyl_Blade_Jinka-721.plt"
        ]
    );
    let bytes = |i: usize| match &job.steps[i].payload {
        Payload::Commands(c) => c.bytes.clone(),
        other => panic!("{other:?}"),
    };
    assert_eq!(read_all(&files), [bytes(0), bytes(1)]);
    assert_ne!(bytes(0), bytes(1));
}

#[test]
fn ten_files_sort_right() {
    let job = shop(JINKA).job();
    for (n, first, last) in [(9, "fox_1_", "fox_9_"), (10, "fox_01_", "fox_10_")] {
        let names = file_names(&with_steps(&job, n), "fox");
        assert!(names[0].starts_with(first), "{}", names[0]);
        assert!(names[n - 1].starts_with(last), "{}", names[n - 1]);
        let mut sorted = names.clone();
        sorted.sort();
        assert_eq!(sorted, names);
    }
}

const RED: [u8; 3] = [0xD0, 0x20, 0x20];

/// The names say which vinyl and which tool to put in, like those of
/// PrusaSlicer.
#[test]
fn names_say_what_to_load() {
    let mut plain = shop(JINKA).job();
    plain.machine_name = "Jinka 721".into();
    let blade = |name: Option<&str>| ToolLine::Blade {
        setting: None,
        name: name.map(str::to_string),
    };
    let pen = |name: Option<&str>| ToolLine::Pen {
        name: name.map(str::to_string),
    };
    let long = "A very long name of a step that says nothing at all about it";
    let named = Some("Blade 45");
    let rows = [
        (
            "Step 1",
            "Vinyl",
            Some(RED),
            blade(named),
            "sticker_red-vinyl_Blade-45_Jinka-721",
        ),
        (
            "Step 1",
            "Vinyl",
            None,
            blade(named),
            "sticker_vinyl_Blade-45_Jinka-721",
        ),
        (
            "Step 1",
            "Vinyl",
            Some(RED),
            blade(None),
            "sticker_red-vinyl_Blade_Jinka-721",
        ),
        // The material says its colour itself.
        (
            "Step 1",
            "Vinyl Red",
            Some(RED),
            blade(named),
            "sticker_vinyl-red_Blade-45_Jinka-721",
        ),
        (
            "Step 1",
            "",
            None,
            blade(named),
            "sticker_Blade-45_Jinka-721",
        ),
        // The colour of a pen step is the pen's, never the paper's.
        (
            "Step 1",
            "Paper",
            Some(RED),
            pen(Some("Fineliner")),
            "sticker_paper_red-Fineliner_Jinka-721",
        ),
        (
            "Step 1",
            "Paper",
            Some(RED),
            pen(Some("Red pen")),
            "sticker_paper_Red-pen_Jinka-721",
        ),
        (
            "Step 1",
            "Paper",
            Some(RED),
            pen(None),
            "sticker_paper_red-Pen_Jinka-721",
        ),
        (
            "Step 1",
            "Paper",
            None,
            pen(None),
            "sticker_paper_Pen_Jinka-721",
        ),
        (
            "Eyes",
            "Vinyl",
            Some(RED),
            blade(named),
            "sticker_Eyes_red-vinyl_Blade-45_Jinka-721",
        ),
        (
            "Left_eye / 2",
            "Vinyl",
            None,
            blade(named),
            "sticker_Left-eye-2_vinyl_Blade-45_Jinka-721",
        ),
        // Nothing twice, and no name that FlatCraft gave.
        (
            "Red",
            "Vinyl",
            Some(RED),
            blade(named),
            "sticker_red-vinyl_Blade-45_Jinka-721",
        ),
        (
            "Red vinyl",
            "Vinyl",
            Some(RED),
            blade(named),
            "sticker_red-vinyl_Blade-45_Jinka-721",
        ),
        (
            "Step 2",
            "Vinyl",
            Some(RED),
            blade(named),
            "sticker_red-vinyl_Blade-45_Jinka-721",
        ),
        (
            "Große Äpfel",
            "Größe Café",
            None,
            blade(Some("Ölmesser 45°")),
            "sticker_Grosse-Aepfel_groesse-cafe_Oelmesser-45_Jinka-721",
        ),
        (
            "日本",
            "Vinyl",
            None,
            blade(named),
            "sticker_vinyl_Blade-45_Jinka-721",
        ),
        // Too long: without the plotter, then the name of the step.
        (
            long,
            "Vinyl",
            Some(RED),
            blade(named),
            "sticker_A-very-long-name-of-a-step-that-says-nothing-at-a_red-vinyl_Blade-45",
        ),
        // The tool has at most 24 characters.
        (
            "Step 1",
            "Vinyl",
            None,
            blade(Some("The blade with the very long name")),
            "sticker_vinyl_The-blade-with-the-very_Jinka-721",
        ),
    ];
    for (step, material, colour, tool, name) in rows {
        let mut job = plain.clone();
        let s = &mut job.steps[0];
        s.step.name = step.into();
        s.material = material.into();
        s.step.material_colour = colour;
        s.tool = tool;
        assert_eq!(file_names(&job, "sticker"), [format!("{name}.plt")]);
    }
    // The same parts twice: the number tells them apart.
    let two = file_names(&with_steps(&plain, 2), "a_b");
    assert!(two[0].starts_with("a_b_1_") && two[1].starts_with("a_b_2_"));
    assert_eq!(two[0].replacen("_1_", "_2_", 1), two[1]);

    // However long everything is: 80 characters, the same start, and always
    // the number and the tool.
    let mut job = with_steps(&plain, 12);
    for (i, s) in job.steps.iter_mut().enumerate() {
        s.step.name = long.repeat(i % 3);
        s.material = "Heat transfer vinyl with glitter ".repeat(i % 4);
        s.tool = blade(Some("The blade with the very long name"));
    }
    let names = file_names(&job, &"stem".repeat(30));
    let start = names[0].split('_').next().unwrap();
    assert!(start.len() > 40, "{start}");
    for (i, name) in names.iter().enumerate() {
        assert!(name.len() <= 80, "{name}");
        assert!(
            name.starts_with(&format!("{start}_{:02}_", i + 1)),
            "{name}"
        );
        assert!(name.contains("_The-blade-with-the-very"), "{name}");
    }
}

#[test]
fn file_output_keeps_its_names() {
    let mut b = shop(CAMEO);
    b.step("blade", 80.0);
    let file = b.s.machines.file_output(&b.s.profiles).unwrap().id.clone();
    run(
        &mut b.s,
        "job.set_plotter",
        json!({ "id": "file-output-gpgl-cameo2" }),
    );
    b.s.use_transports(Box::new(flatcraft_engine::jobs::runner::DeviceTransports));
    let what = json!({ "machine_id": file, "name": "Rot / Gold" });
    run(&mut b.s, "job.send", what);
    let names = names_in(b.d.out.path());
    let jobs: Vec<&String> = names.iter().filter(|n| n.ends_with(".gpgl")).collect();
    assert_eq!(
        jobs,
        ["Rot___Gold-1-Step_1.gpgl", "Rot___Gold-2-Step_2.gpgl"]
    );
}

#[test]
fn exports_keep_their_names() {
    let d = dirs();
    let all = session(&d).profiles.plotters();
    let mut seen = 0;
    for info in all {
        let b = shop(CAMEO);
        let profile = b.s.profiles.plotter(&info.id).unwrap();
        let (Protocol::Export { .. }, TransportSpec::File { extension }) =
            (&profile.protocol, &profile.transport)
        else {
            continue;
        };
        seen += 1;
        let Shop { d, mut s, .. } = b;
        let m = s.machines.add(&info, false);
        let config = d.config.path();
        s.machines.save(config).unwrap();
        s.machines.set_folder(config, &m, d.out.path()).unwrap();
        s.use_transports(Box::new(flatcraft_engine::jobs::runner::DeviceTransports));
        run(&mut s, "job.set_plotter", json!({ "id": info.id }));
        let what = json!({ "machine_id": m.0, "name": "Rot / Gold" });
        run(&mut s, "job.send", what);
        let name = format!("Rot___Gold.{extension}");
        assert_eq!(names_in(d.out.path()), [name], "{}", info.id);
    }
    assert!(seen >= 4, "{seen}");
}

/// The last move of a job in the Jinka form.
fn goes_back(file: &Path) -> bool {
    let text = String::from_utf8(std::fs::read(file).unwrap()).unwrap();
    text.ends_with(";PU0,0;PG;\r\n")
}

#[test]
fn same_sheet_names_the_files() {
    // (tool, does the sheet stay in after it), and the runs of files.
    type Row<'a> = (&'a [(&'a str, bool)], &'a [&'a [usize]]);
    let rows: [Row; 6] = [
        (&[("blade", true)], &[]),
        (&[("pen", true), ("blade", true)], &[&[1, 2]]),
        (&[("blade", false), ("blade", false), ("blade", false)], &[]),
        (
            &[("blade", false), ("pen", true), ("blade", true)],
            &[&[2, 3]],
        ),
        (
            &[("pen", true), ("pen", true), ("blade", false)],
            &[&[1, 2, 3]],
        ),
        (
            &[
                ("pen", true),
                ("blade", false),
                ("pen", true),
                ("blade", true),
            ],
            &[&[1, 2], &[3, 4]],
        ),
    ];
    for (steps, runs) in rows {
        let mut b = shop(JINKA);
        run(&mut b.s, "job.set_media", json!({ "id": "roll" }));
        let mut ids = vec![1];
        for (i, (tool, _)) in steps.iter().enumerate().skip(1) {
            ids.push(b.step(tool, 40.0 + 30.0 * i as f64));
        }
        // A step with nothing to cut gets no file and moves no number.
        run(&mut b.s, "steps.add", json!({ "after": 1 }));
        for (id, (tool, stays)) in ids.iter().zip(steps) {
            let what = json!({ "id": id, "tool": tool, "mat_stays_loaded": stays });
            run(&mut b.s, "steps.set", what);
            values(&mut b.s, *id);
        }
        let to = b.d.out.path().join("fox.plt");
        let job = b.job();
        let (_b, saved) = b.save(&job, &to, Taken::Refuse);
        let saved = saved.unwrap();
        assert_eq!(saved.files.len(), steps.len());
        assert_eq!(saved.same_sheet, runs, "{steps:?}");
        // All but the last one of a run go back to the start for the next.
        for (i, file) in saved.files.iter().enumerate() {
            let another = |r: &&[usize]| r.contains(&(i + 1)) && r.contains(&(i + 2));
            assert_eq!(goes_back(file), runs.iter().any(another), "{steps:?} {i}");
        }
    }
}

/// The squares of a force ladder are files of their own, on the sheet of
/// their step, also when that sheet comes out after it.
#[test]
fn a_force_ladder_stays_on_its_sheet() {
    let mut b = shop(CAMEO);
    let ladder = json!({ "tests": ["peel", "force_ladder"], "place": "free_spot" });
    let id = run(&mut b.s, "tools.test_patterns", ladder)["id"].clone();
    let three = json!({ "start_force": 12, "step": 2, "count": 3 });
    let what = json!({ "id": id, "ladder": three });
    run(&mut b.s, "object.set_test_pattern", what);
    let out = json!({ "id": 1, "mat_stays_loaded": false });
    run(&mut b.s, "steps.set", out);
    b.step("pen", 100.0);
    let job = b.job();
    let to = b.d.out.path().join("fox.gpgl");
    let (b, saved) = b.save(&job, &to, Taken::Refuse);
    let saved = saved.unwrap();
    let names = names_in(b.d.out.path());
    assert_eq!(saved.files.len(), 5, "{names:?}");
    assert_eq!(saved.same_sheet, [[1, 2, 3, 4]], "{names:?}");
    // Nobody keeps the data of a ladder, so nothing is missing.
    assert_eq!(saved.not_stored, None);
}

#[test]
fn a_taken_set_moves_as_a_whole() {
    let mut b = shop(JINKA);
    b.step("pen", 80.0);
    let job = b.job();
    let out = b.d.out.path().to_path_buf();
    let second = out.join(&file_names(&job, "fox")[1]);
    std::fs::write(&second, "old").unwrap();
    // Nobody was asked about these names, so Replace replaces nothing.
    let mut sets = Vec::new();
    for taken in [Taken::NextFree, Taken::Replace] {
        let (after, saved) = b.save(&job, &out.join("fox.plt"), taken);
        b = after;
        sets.push(saved.unwrap().files);
    }
    for (files, start) in sets.iter().zip(["fox-2_", "fox-3_"]) {
        for (i, f) in files.iter().enumerate() {
            let name = f.file_name().unwrap().to_str().unwrap();
            assert!(name.starts_with(&format!("{start}{}_", i + 1)), "{name}");
        }
    }
    assert_eq!(std::fs::read(&second).unwrap(), b"old");
    assert_eq!(names_in(&out).len(), 5, "{:?}", names_in(&out));

    let entries = b.log().entries.len();
    let (b, saved) = b.save(&job, &out.join("fox.plt"), Taken::Refuse);
    let text = format!(
        "{} is there already, so nothing was saved. Pick another name.",
        second.display()
    );
    assert_eq!(saved, Err(CommandError::Refused(text)));
    assert_eq!(names_in(&out).len(), 5);
    assert_eq!(b.log().entries.len(), entries);
}

#[test]
fn the_ending_is_added() {
    let b = shop(JINKA);
    let job = b.job();
    for (typed, first, second) in [
        ("Fox", "Fox.plt", "Fox-2.plt"),
        ("Fox.v2", "Fox.v2.plt", "Fox.v2-2.plt"),
        ("fox.svg", "fox.svg.plt", "fox.svg-2.plt"),
        ("Größe 5.plt", "Größe 5.plt", "Größe 5-2.plt"),
        ("fox.PLT", "fox.PLT", "fox-2.PLT"),
        (".plt", ".plt.plt", ".plt-2.plt"),
    ] {
        let d = tempfile::tempdir().unwrap();
        let to = d.path().join(typed);
        for name in [first, second] {
            let files = save_file::write(&job, &to, Taken::NextFree).unwrap();
            assert_eq!(files, [d.path().join(name)]);
        }
        // A name the person did not see is never replaced.
        std::fs::write(d.path().join(first), "old").unwrap();
        let files = save_file::write(&job, &to, Taken::Replace).unwrap();
        let replaced = std::fs::read(d.path().join(first)).unwrap() != b"old";
        assert_eq!(replaced, typed == first, "{typed}");
        assert_eq!(files[0] == d.path().join(first), typed == first);
    }
    // Several steps: the ending goes, the rest starts the names.
    let two = with_steps(&job, 2);
    for (typed, start) in [
        ("Fox.v2", "Fox.v2_1_"),
        ("Größe 5.plt", "Groesse_5_1_"),
        ("fox.PLT", "fox_1_"),
    ] {
        let d = tempfile::tempdir().unwrap();
        save_file::write(&two, &d.path().join(typed), Taken::Refuse).unwrap();
        let names = names_in(d.path());
        assert!(names[0].starts_with(start), "{names:?}");
        assert!(names.iter().all(|n| n.ends_with(".plt")), "{names:?}");
    }
}

#[test]
fn replace_replaces_whole() {
    let b = shop(JINKA);
    let job = b.job();
    let to = b.d.out.path().join("fox.plt");
    std::fs::write(&to, vec![b'x'; 100_000]).unwrap();
    let files = save_file::write(&job, &to, Taken::Replace).unwrap();
    assert_eq!(files, std::slice::from_ref(&to));
    let Payload::Commands(c) = &job.steps[0].payload else {
        panic!("no commands")
    };
    assert_eq!(std::fs::read(&to).unwrap(), c.bytes);
    assert_eq!(names_in(b.d.out.path()), ["fox.plt"]);
}

/// What a real folder can refuse; what a disk can is in the unit tests.
#[test]
fn a_folder_that_is_gone_is_not_made() {
    let b = shop(JINKA);
    let job = b.job();
    let gone = b.d.out.path().join("STICK");
    let (b, saved) = b.save(&job, &gone.join("fox.plt"), Taken::NextFree);
    let text = format!(
        "The folder {} is not there, so nothing was saved. Plug in its drive, or pick another folder.",
        gone.display()
    );
    assert_eq!(saved, Err(CommandError::Failed(text)));
    assert!(!gone.exists());
    assert!(b.log().entries.is_empty());
    assert_eq!(b.machine().job_files, None);
}

#[cfg(unix)]
#[test]
fn a_folder_one_may_not_write_into_says_so() {
    use std::os::unix::fs::PermissionsExt;
    let b = shop(JINKA);
    let job = b.job();
    let out = b.d.out.path().to_path_buf();
    let to = out.join("fox.plt");
    std::fs::write(&to, "old").unwrap();
    let mode = |m| std::fs::set_permissions(&out, std::fs::Permissions::from_mode(m)).unwrap();
    mode(0o555);
    let root = std::fs::write(out.join("probe"), "").is_ok();
    let results = [Taken::Replace, Taken::NextFree].map(|t| save_file::write(&job, &to, t));
    mode(0o755);
    if root {
        return; // root writes everywhere
    }
    let text = format!(
        "{} could not be saved: FlatCraft may not write there. Nothing was saved.",
        to.display()
    );
    for r in results {
        assert_eq!(r, Err(CommandError::Failed(text.clone())));
    }
    assert_eq!(std::fs::read(&to).unwrap(), b"old");
    assert_eq!(names_in(&out), ["fox.plt"]);
}

#[test]
fn a_blocked_job_is_not_saved() {
    // What stops Send because of the job stops the file, in its words.
    let same = |b: &mut Shop, what: &str| {
        let file = b.click().and_then(|c| c.freeze(None)).map(|_| ());
        let send = b.s.execute("job.send", json!({}), Origin::User).map(|_| ());
        assert_eq!(file, send, "{what}");
        match file {
            Err(CommandError::Refused(text)) => text,
            other => panic!("{what}: {other:?}"),
        }
    };
    let mut b = shop(CAMEO);
    b.s.doc_mut().document.job.media_id = "a-mat-nobody-has".into();
    assert_eq!(same(&mut b, "mat"), FALLBACK_MAT);

    let mut b = shop(CAMEO);
    b.s.machines.list.retain(|m| m.id != b.m);
    assert!(same(&mut b, "machine").starts_with("No machine uses the plotter preset"));

    let mut b = shop(CAMEO);
    run(
        &mut b.s,
        "job.set_material",
        json!({ "id": "heat-transfer-vinyl-glitter" }),
    );
    assert_eq!(same(&mut b, "mirror"), CHOOSE_FIRST);

    let mut b = shop(JINKA);
    run(&mut b.s, "job.set_media", json!({ "id": "roll" }));
    let big = square(&mut b.s, 400.0, 1500.0);
    let text = same(&mut b, "too large");
    assert!(text.starts_with("The job is "), "{text}");
    assert!(text.contains(" too wide for the roll"), "{text}");

    // A selection of only that one too: narrower than the whole job.
    square(&mut b.s, 1400.0, 20.0);
    let doc = b.s.doc().id();
    let only = Some(BTreeSet::from([ObjectId(big)]));
    let click = click_for_file(&b.s, doc, None, None, only, Origin::User);
    let file = click.and_then(|c| c.freeze(None)).map(|_| ()).unwrap_err();
    let what = json!({ "ids": [big] });
    let send = b.s.execute("job.send", what, Origin::User).unwrap_err();
    assert_eq!(file, send);
    assert!(file.to_string().contains("1500 mm"), "{file}");
    let whole = same(&mut b, "still too large");
    assert_ne!(file, CommandError::Refused(whole));

    // Not what is only about the machine: an agent may save without being
    // allowed to cut.
    let b = shop(CAMEO);
    let doc = b.s.doc().id();
    let agent = |f: fn(&Session, u64) -> bool| f(&b.s, doc);
    assert!(agent(|s, id| {
        click_for_file(s, id, None, None, None, Origin::Agent).is_ok()
    }));
    assert!(agent(|s, id| {
        flatcraft_engine::jobs::send::click(s, id, None, None, None, Origin::Agent).is_err()
    }));
}

#[test]
fn machines_that_write_files_say_so() {
    let writes = "This machine already writes files. Press Send.";
    let plays = "The simulator only plays the job.";
    let d = dirs();
    let s = session(&d);
    let test = PresetInfo {
        id: "test-machine".into(),
        name: "Bench".into(),
        system: true,
        inherits: None,
        simulator: false,
        developer: true,
        import_hint: None,
    };
    for p in s.profiles.plotters().iter().chain([&test]) {
        let profile = s.profiles.plotter(&p.id).unwrap();
        let want = match profile.transport {
            TransportSpec::Usb { .. } => Ok(()),
            TransportSpec::Simulator => Err(plays),
            TransportSpec::File { .. } | TransportSpec::Test => Err(writes),
        };
        assert_eq!(can_save(&profile), want, "{}", p.id);
    }
    // The click says it, and a job of such a machine is not written either.
    let mut b = shop(CAMEO);
    let simulator = b.s.profiles.plotters().into_iter().find(|p| p.simulator);
    for (id, text) in [
        ("file-output-gpgl-cameo2".to_string(), writes),
        ("cricut-design-space-svg".to_string(), writes),
        (simulator.unwrap().id, plays),
    ] {
        run(&mut b.s, "job.set_plotter", json!({ "id": id }));
        let e = b.click().map(|_| ()).unwrap_err();
        assert_eq!(e, CommandError::Refused(text.into()), "{id}");
    }
    let b = shop(CAMEO);
    let mut job = b.job();
    job.profile = b.s.profiles.plotter("file-output-gpgl-cameo2").unwrap();
    let e = save_file::write(&job, &b.d.out.path().join("a"), Taken::NextFree);
    assert_eq!(e, Err(CommandError::Refused(writes.into())));
    assert!(names_in(b.d.out.path()).is_empty());
}

/// Ways into the config folder `config`, with `out` a folder beside it.
fn ways_into(config: &Path, out: &Path) -> Vec<PathBuf> {
    let name = config.file_name().unwrap().to_str().unwrap();
    let mut ways = vec![
        config.to_path_buf(),
        config.join("recent-jobs").join(".."),
        out.join("..").join(name),
        config.with_file_name(name.to_uppercase()),
        config.with_file_name(name.to_lowercase()),
    ];
    std::fs::create_dir_all(config.join("recent-jobs")).unwrap();
    #[cfg(unix)]
    {
        let link = out.join("link");
        std::os::unix::fs::symlink(config, &link).unwrap();
        ways.push(link);
    }
    ways.dedup();
    ways
}

#[test]
fn an_agent_stays_out_of_the_config_folder() {
    let mut b = shop(CAMEO);
    let job = b.job();
    let config = b.d.config.path().to_path_buf();
    for way in ways_into(&config, b.d.out.path()) {
        let before = names_in(&config);
        let to = way.join("fox.gpgl");
        let (after, saved) = b.save_as(&job, &to, Taken::NextFree, Origin::Agent);
        b = after;
        let e = saved.unwrap_err().to_string();
        // Another case is another folder on some disks, which is not there.
        let there = way.is_dir();
        let config_text = "agents may not write into the FlatCraft config directory";
        assert!(!there || e.contains(config_text), "{way:?}: {e}");
        assert_eq!(names_in(&config), before, "{way:?}");
    }
}

/// An agent does not lead the next save of the person to another place.
#[test]
fn only_the_person_changes_the_folder() {
    let b = shop(CAMEO);
    let job = b.job();
    let (mine, other) = (b.d.out.path().join("mine"), b.d.out.path().join("other"));
    for folder in [&mine, &other] {
        std::fs::create_dir(folder).unwrap();
    }
    let to = other.join("a.gpgl");
    let (b, saved) = b.save_as(&job, &to, Taken::Refuse, Origin::Agent);
    saved.unwrap();
    assert_eq!(b.machine().job_files, None);
    let to = mine.join("a.gpgl");
    let (b, saved) = b.save(&job, &to, Taken::Refuse);
    saved.unwrap();
    assert_eq!(b.machine().job_files.as_ref(), Some(&mine));
    let to = other.join("b.gpgl");
    let (b, saved) = b.save_as(&job, &to, Taken::Refuse, Origin::Agent);
    saved.unwrap();
    assert_eq!(b.machine().job_files.as_ref(), Some(&mine));
    assert_eq!(b.s.machines.get(&b.m).unwrap().job_files, Some(mine));
}

#[test]
fn an_agent_replaces_nothing() {
    let b = shop(CAMEO);
    let job = b.job();
    let to = b.d.out.path().join("fox.gpgl");
    std::fs::write(&to, "old").unwrap();
    let (b, saved) = b.save_as(&job, &to, Taken::Replace, Origin::Agent);
    let text = format!(
        "{} is there already, so nothing was saved. Pick another name.",
        to.display()
    );
    assert_eq!(saved, Err(CommandError::Refused(text)));
    assert_eq!(std::fs::read(&to).unwrap(), b"old");
    assert_eq!(names_in(b.d.out.path()), ["fox.gpgl"]);
}

/// The person gets the name as typed, from a dialog that knows the disk. An
/// agent gets only a name that every computer and stick takes.
#[test]
fn an_agent_gives_a_name_for_every_computer() {
    let mut b = shop(CAMEO);
    let job = b.job();
    let out = b.d.out.path().to_path_buf();
    // Two letters in front: on Windows "a:" is a drive. There a backslash
    // makes a folder, and that is never part of a name.
    let mut bad: Vec<String> = r#"<>:"|?*\"#
        .chars()
        .filter(|&c| !std::path::is_separator(c))
        .map(|c| format!("ab{c}cd.gpgl"))
        .collect();
    for name in [
        "a\nb",
        "a\u{7f}.gpgl",
        "CON.gpgl",
        "nul",
        "Com1.v2.gpgl",
        "lpt9 ",
    ] {
        bad.push(name.into());
    }
    for name in bad {
        let (after, saved) = b.save_as(&job, &out.join(&name), Taken::Refuse, Origin::Agent);
        b = after;
        let shown: String = name.chars().filter(|c| !c.is_control()).collect();
        let text = format!(
            "'{shown}' is no file name for every computer. Leave out < > : \" / \\ | ? * and names like CON or NUL."
        );
        assert_eq!(saved, Err(CommandError::Refused(text)), "{name:?}");
        assert!(names_in(&out).is_empty(), "{name:?}");
    }
    for name in ["Größe 5 (rot).gpgl", "console.gpgl", "a+b, c.gpgl"] {
        let (after, saved) = b.save_as(&job, &out.join(name), Taken::Refuse, Origin::Agent);
        b = after;
        assert_eq!(saved.unwrap().files, [out.join(name)]);
    }
    // The names of several files are made of plain letters anyway.
    let two = with_steps(&job, 2);
    let (_b, saved) = b.save_as(&two, &out.join("ab:cd.gpgl"), Taken::Refuse, Origin::Agent);
    assert!(names_in(&out).iter().any(|n| n.starts_with("ab_cd_1_")));
    assert_eq!(saved.unwrap().files.len(), 2);
}

/// The file is good, but the job cannot run again from the Journal.
#[test]
fn data_that_is_not_kept_is_said() {
    let b = shop(JINKA);
    let job = b.job();
    std::fs::write(b.d.config.path().join("recent-jobs"), "no folder").unwrap();
    let to = b.d.out.path().join("fox.plt");
    let (b, saved) = b.save(&job, &to, Taken::Refuse);
    let saved = saved.unwrap();
    assert!(to.is_file());
    assert_eq!(b.log().entries.len(), 1);
    assert!(saved.entry_id.is_some());
    let text = saved.not_stored.unwrap();
    let start = "The data to run this job again could not be saved: ";
    assert!(text.starts_with(start), "{text}");
}

#[test]
fn the_log_has_the_files() {
    let mut b = shop(JINKA);
    let blade = b.blade(60.0, 0.23);
    run(&mut b.s, "steps.set", json!({ "id": 1, "tool_id": blade }));
    values(&mut b.s, 1);
    // The project has a file, and changes since.
    let project = b.d.out.path().join("Fox.flatcraft");
    run(&mut b.s, "project.save", json!({ "path": project }));
    b.step("pen", 80.0);
    let job = b.job();
    let to = b.d.out.path().join("fox.plt");
    let (b, saved) = b.save(&job, &to, Taken::Refuse);
    let saved = saved.unwrap();
    assert_eq!((&saved.log_error, &saved.not_stored), (&None, &None));
    let id = saved.entry_id.unwrap();
    let log = b.log();
    assert!(log.diagnostics.is_empty(), "{:?}", log.diagnostics);
    assert_eq!(log.entries.len(), 1);
    let e = log.get(&id).unwrap();
    assert_eq!(
        e.target,
        Target::Saved {
            files: saved.files.clone()
        }
    );
    assert!(!e.was_cut());
    assert_eq!(e.end, Some(JobEnd::Done));
    assert_eq!(e.machine_id.as_ref(), Some(&b.m));
    assert_eq!(e.machine, Some(b.machine().name));
    assert_eq!((e.document.as_str(), &job.document), ("Fox", &e.document));
    assert_eq!(e.path.as_ref(), Some(&project));
    assert!(e.unsaved_changes);
    assert_eq!((e.speed, e.passes), (5, 1));
    assert_eq!(e.language, cutlog::CutLanguage::Hpgl);
    let bytes: usize = read_all(&saved.files).iter().map(Vec::len).sum();
    assert_eq!(e.size.bytes, bytes);
    let steps: Vec<_> = e
        .steps
        .iter()
        .map(|s| (s.tool, s.state, s.blade.is_some(), s.blade_name.as_deref()))
        .collect();
    assert_eq!(
        steps,
        [
            (Tool::Blade, StepState::Done, true, Some("Blade 60")),
            (Tool::Pen, StepState::Done, false, None)
        ]
    );
    // The angle of the blade, as for a cut.
    let used = e.steps[0].blade.as_deref().unwrap();
    assert_eq!(log.blade_angle(&b.m.0, used), Some(60.0));
    let picture = cutlog::thumbnail_path(b.d.config.path(), e).unwrap();
    assert!(picture.is_file());
    // Its data is kept: it can run again on the plotter, byte for byte.
    let Shop { d, s, m, fake } = b;
    let s = Mutex::new(s);
    let again = flatcraft_engine::unlocked::run_again(&s, &id, None).unwrap();
    let s = s.into_inner().unwrap();
    let b = Shop { d, s, m, fake };
    b.ends(again);
    assert_eq!(b.fake.got().1, read_all(&saved.files));
    let cut = b.log().entries.last().unwrap().clone();
    assert_eq!((cut.target, cut.again_of), (Target::Usb, Some(id)));
}

#[test]
fn a_log_that_cannot_be_written_keeps_the_file() {
    let b = shop(JINKA);
    let job = b.job();
    std::fs::create_dir(cutlog::path(b.d.config.path())).unwrap();
    let to = b.d.out.path().join("fox.plt");
    let (_b, saved) = b.save(&job, &to, Taken::Refuse);
    let saved = saved.unwrap();
    assert_eq!(saved.files, std::slice::from_ref(&to));
    assert!(to.is_file());
    assert_eq!(saved.entry_id, None);
    let text = saved.log_error.unwrap();
    let start = "The file was saved, but the cut log could not be written: ";
    assert!(text.starts_with(start), "{text}");
}

// ------------------------------------------------- job.save_file for agents

impl Shop {
    /// `job.save_file` as an agent runs it, off the session lock.
    fn agent(self, params: Value) -> (Self, Result<Value, CommandError>) {
        let Shop { d, s, m, fake } = self;
        let s = Mutex::new(s);
        let r = unlocked::execute(&s, "job.save_file", params, Origin::Agent);
        let s = s.into_inner().unwrap();
        (Shop { d, s, m, fake }, r)
    }

    fn out(&self, name: &str) -> PathBuf {
        self.d.out.path().join(name)
    }
}

/// The refusal of a call that leaves nothing behind in `out`.
fn refused(r: Result<Value, CommandError>) -> String {
    match r.unwrap_err() {
        CommandError::Refused(t) | CommandError::InvalidParams(t) => t,
        other => panic!("{other:?}"),
    }
}

#[test]
fn an_agent_saves_without_being_allowed_to_cut() {
    let mut b = shop(JINKA);
    run(&mut b.s, "job.set_media", json!({ "id": "roll" }));
    let red = json!({ "id": 1, "material_colour": "#D02020" });
    run(&mut b.s, "steps.set", red);
    let pen = b.step("pen", 80.0);
    let name = json!({ "id": pen, "name": "Eyes" });
    run(&mut b.s, "steps.set", name);
    let what = json!({});
    let send = b.s.execute("job.send", what, Origin::Agent).unwrap_err();
    assert!(send.to_string().contains("Allow agents"), "{send}");

    let to = b.out("fox.plt");
    let (b, r) = b.agent(json!({ "path": to }));
    let r = r.unwrap();
    let files = [0, 1].map(|i| PathBuf::from(r["files"][i]["path"].as_str().unwrap()));
    let all = read_all(&files);
    assert_eq!(names_in(b.d.out.path()).len(), 2);
    let material = b.log().entries[0].steps[0].material.clone();
    assert_eq!(
        r["files"],
        json!([
            { "path": files[0], "step_id": 1, "step": "Step 1", "material": material,
              "panel": NO_PANEL_VALUE, "material_colour": "#D02020", "tool": "blade", "tool_name": null },
            { "path": files[1], "step_id": pen, "step": "Eyes", "material": material,
              "panel": null, "material_colour": null, "tool": "pen", "tool_name": null },
        ])
    );
    assert!(files[0].to_str().unwrap().contains("fox_1_red-"));
    assert_eq!(r["same_sheet"], json!([[1, 2]]));
    let note =
        "All files go on the same paper. Cut them one after the other and keep the start point.";
    assert_eq!(r["notes"], json!([note]));
    assert_eq!(r["bytes"], all[0].len() + all[1].len());
    assert_eq!(
        (&r["machine_id"], &r["machine"]),
        (&json!(b.m.0), &json!(b.machine().name))
    );
    assert_eq!(r["plotter_id"], JINKA);
    assert_eq!(r["entry_id"], b.log().entries[0].id);
    assert_eq!(
        (&r["log_error"], &r["not_stored"]),
        (&Value::Null, &Value::Null)
    );
    assert!(r["warnings"].is_array());
    // Nothing is queued, opened or remembered.
    assert!(b.s.jobs.jobs().is_empty());
    assert_eq!(b.fake.got().0, 0);
    assert_eq!(b.machine().job_files, None);
    // Under the lock it is the same command.
    let mut b = b;
    let what = json!({ "path": b.out("two.plt"), "name": "Rot / Gold" });
    let two = b.s.execute("job.save_file", what, Origin::Agent).unwrap();
    assert_eq!(two["bytes"], r["bytes"]);
    let id = two["entry_id"].as_str().unwrap();
    let stored = flatcraft_engine::jobs::stored::read(b.d.config.path(), id).unwrap();
    assert_eq!(stored.frozen.name, "Rot / Gold");
}

#[test]
fn an_agent_never_replaces_a_file() {
    let b = shop(JINKA);
    let to = b.out("fox.plt");
    std::fs::write(&to, "old").unwrap();
    let is_there = |p: &Path| {
        format!(
            "{} is there already, so nothing was saved. Pick another name.",
            p.display()
        )
    };
    let (mut b, r) = b.agent(json!({ "path": to }));
    assert_eq!(refused(r), is_there(&to));
    // One of three is enough.
    b.step("pen", 80.0);
    b.step("pen", 110.0);
    let second = b.out(&file_names(&b.job(), "owl")[1]);
    std::fs::write(&second, "old").unwrap();
    let before = names_in(b.d.out.path());
    let (b, r) = b.agent(json!({ "path": second.with_file_name("owl.plt") }));
    assert_eq!(refused(r), is_there(&second));
    assert_eq!(names_in(b.d.out.path()), before);
    assert_eq!(read_all(&[to, second]), [b"old", b"old"]);
    assert!(b.log().entries.is_empty());
}

#[test]
fn the_command_stays_out_of_the_config_folder() {
    let mut b = shop(CAMEO);
    let config = b.d.config.path().to_path_buf();
    for way in ways_into(&config, b.d.out.path()) {
        let before = names_in(&config);
        let (after, r) = b.agent(json!({ "path": way.join("fox.gpgl") }));
        b = after;
        let e = r.unwrap_err().to_string();
        let text = "agents may not write into the FlatCraft config directory";
        assert!(!way.is_dir() || e.contains(text), "{way:?}: {e}");
        assert_eq!(names_in(&config), before, "{way:?}");
    }
}

#[test]
fn the_path_must_be_a_full_path_in_a_folder_that_exists() {
    let mut b = shop(CAMEO);
    let out = b.d.out.path().to_path_buf();
    let not_full = |p: &str| {
        format!(
            "'{p}' is not a full path. Give one with its folder, like /Users/me/Cuts/fox.plt or C:\\Cuts\\fox.plt."
        )
    };
    let folder = |p: &Path| {
        format!(
            "'{}' is a folder. Add the name of the file, like fox.plt.",
            p.display()
        )
    };
    std::fs::create_dir(out.join("Cuts")).unwrap();
    let (cuts, slash) = (out.join("Cuts"), out.join("Cuts/"));
    let new = PathBuf::from(format!("{}/", out.join("New").display()));
    for (path, text) in [
        (PathBuf::from("fox.gpgl"), not_full("fox.gpgl")),
        (PathBuf::from("../fox.gpgl"), not_full("../fox.gpgl")),
        (PathBuf::new(), not_full("")),
        (cuts.clone(), folder(&cuts)),
        (slash.clone(), folder(&slash)),
        (new.clone(), folder(&new)),
        (out.join(".."), folder(&out.join(".."))),
    ] {
        let (after, r) = b.agent(json!({ "path": path }));
        b = after;
        assert_eq!(refused(r), text, "{path:?}");
    }
    let gone = out.join("STICK");
    let (b, r) = b.agent(json!({ "path": gone.join("fox.gpgl") }));
    let e = r.unwrap_err().to_string();
    assert!(e.contains(gone.to_str().unwrap()), "{e}");
    assert!(
        e.contains("not there") || e.contains("cannot be resolved"),
        "{e}"
    );
    assert_eq!(names_in(&out), ["Cuts"]);
    assert!(names_in(&cuts).is_empty());
    let (_b, r) = b.agent(json!({}));
    assert!(refused(r).contains("path"));
}

#[test]
fn only_some_objects() {
    let mut b = shop(CAMEO);
    let peel = json!({ "preset": "peel_test", "place": "free_spot" });
    let id = run(&mut b.s, "tools.test_patterns", peel)["id"]
        .as_u64()
        .unwrap();
    let before = format!("{:?}", b.s.doc().document);
    let to = b.out("whole.gpgl");
    let (b, r) = b.agent(json!({ "path": to }));
    let whole = r.unwrap();
    let to = b.out("test.gpgl");
    let (b, r) = b.agent(json!({ "path": to, "ids": [id] }));
    let part = r.unwrap();
    assert!(part["bytes"].as_u64() < whole["bytes"].as_u64());
    // The test is still in the job: nobody cut it yet.
    assert_eq!(format!("{:?}", b.s.doc().document), before);
    let file = PathBuf::from(part["files"][0]["path"].as_str().unwrap());
    let mut b = b;
    assert_eq!(b.send_with(json!({ "ids": [id] })), read_all(&[file]));

    // An empty list is the selection.
    b.s.doc_mut().selection.clear();
    let to = b.out("a.gpgl");
    let (mut b, r) = b.agent(json!({ "path": to, "ids": [] }));
    assert_eq!(refused(r), NOTHING_SELECTED);
    b.s.doc_mut().selection = BTreeSet::from([ObjectId(id)]);
    let to = b.out("b.gpgl");
    let (b, r) = b.agent(json!({ "path": to, "ids": [] }));
    assert_eq!(r.unwrap()["bytes"], part["bytes"]);
    let to = b.out("c.gpgl");
    let (mut b, r) = b.agent(json!({ "path": to, "ids": [9999] }));
    assert_eq!(refused(r), flatcraft_engine::job::NOT_IN_DOCUMENT);

    // A group stands for its members.
    let more = [square(&mut b.s, 90.0, 20.0), square(&mut b.s, 130.0, 20.0)];
    let group = run(&mut b.s, "object.group", json!({ "ids": more }))["group_id"].clone();
    let to = b.out("members.gpgl");
    let (b, r) = b.agent(json!({ "path": to, "ids": more }));
    let members = r.unwrap()["bytes"].clone();
    let to = b.out("group.gpgl");
    let (_b, r) = b.agent(json!({ "path": to, "ids": [group] }));
    assert_eq!(r.unwrap()["bytes"], members);
    assert_ne!(members, part["bytes"]);
}

#[test]
fn file_machines_and_the_simulator_are_refused() {
    let mut b = shop(CAMEO);
    let writes = "This machine already writes files. Press Send.";
    let file = b.s.machines.file_output(&b.s.profiles).unwrap().id.clone();
    let path = b.out("fox.gpgl");
    let to_file = json!({ "path": path, "machine_id": file });
    let (after, r) = b.agent(to_file);
    b = after;
    assert_eq!(refused(r), writes);
    let all = b.s.profiles.plotters();
    let simulator = all.into_iter().find(|p| p.simulator).unwrap().id;
    for (preset, text) in [
        ("cricut-design-space-svg", writes),
        (simulator.as_str(), "The simulator only plays the job."),
    ] {
        run(&mut b.s, "job.set_plotter", json!({ "id": preset }));
        let (after, r) = b.agent(json!({ "path": path }));
        b = after;
        assert_eq!(refused(r), text, "{preset}");
        // It is the first thing said, also for a part.
        let (after, r) = b.agent(json!({ "path": path, "ids": [1] }));
        b = after;
        assert_eq!(refused(r), text, "{preset}");
    }
    assert!(names_in(b.d.out.path()).is_empty());
}

/// The person hears which files belong on one sheet, in the words of what
/// they load.
#[test]
fn the_notes_name_the_files_of_one_sheet() {
    let mut roll = shop(JINKA);
    run(&mut roll.s, "job.set_media", json!({ "id": "roll" }));
    let (roll, mat) = (roll.job(), shop(CAMEO).job());
    let keep = "Cut them one after the other and keep the start point.";
    let leave = "Leave it on the mat between them.";
    // The job, the material of each step, the runs of files, the notes.
    type Row<'a> = (
        &'a FrozenJob,
        &'a [&'a str],
        &'a [&'a [usize]],
        &'a [String],
    );
    let rows: [Row; 8] = [
        (&roll, &["Vinyl"; 3], &[], &[]),
        (
            &roll,
            &["Vinyl"; 3],
            &[&[2, 3]],
            &[format!("Files 2 and 3 go on the same vinyl. {keep}")],
        ),
        (
            &roll,
            &["Glitter Vinyl", "Copy paper", "Paper", "Paper"],
            &[&[2, 3, 4]],
            &[format!("Files 2, 3 and 4 go on the same paper. {keep}")],
        ),
        (
            &roll,
            &["Felt", "Felt"],
            &[&[1, 2]],
            &[format!("All files go on the same material. {keep}")],
        ),
        // Two names for what lies there once.
        (
            &roll,
            &["Vinyl", "Paper", "Felt"],
            &[&[1, 2]],
            &[format!("Files 1 and 2 go on the same material. {keep}")],
        ),
        (
            &mat,
            &["Vinyl"; 3],
            &[&[1, 2]],
            &[format!("Files 1 and 2 go on the same sheet. {leave}")],
        ),
        (
            &mat,
            &["Vinyl"; 3],
            &[&[1, 2, 3]],
            &[format!("All files go on the same sheet. {leave}")],
        ),
        (
            &roll,
            &["Vinyl"; 5],
            &[&[1, 2], &[4, 5]],
            &[
                format!("Files 1 and 2 go on the same vinyl. {keep}"),
                format!("Files 4 and 5 go on the same vinyl. {keep}"),
            ],
        ),
    ];
    for (job, materials, runs, notes) in rows {
        let mut job = with_steps(job, materials.len());
        for (s, m) in job.steps.iter_mut().zip(materials) {
            s.material = (*m).into();
        }
        let runs: Vec<Vec<usize>> = runs.iter().map(|r| r.to_vec()).collect();
        assert_eq!(save_file::sheet_notes(&job, &runs), notes, "{materials:?}");
    }
}

/// From ten files on the names carry "02", so the note says it so too.
#[test]
fn the_notes_number_the_files_as_their_names_do() {
    let mut roll = shop(JINKA);
    run(&mut roll.s, "job.set_media", json!({ "id": "roll" }));
    let mut job = with_steps(&roll.job(), 12);
    for s in &mut job.steps {
        s.material = "Vinyl".into();
    }
    let names = file_names(&job, "fox");
    assert!(names[1].starts_with("fox_02_"), "{names:?}");
    let notes = save_file::sheet_notes(&job, &[vec![2, 3], vec![9, 10, 11, 12]]);
    let keep = "go on the same vinyl. Cut them one after the other and keep the start point.";
    assert_eq!(
        notes,
        [
            format!("Files 02 and 03 {keep}"),
            format!("Files 09, 10, 11 and 12 {keep}"),
        ]
    );
}

/// The window never waits for it.
#[test]
fn it_is_planned_and_written_off_the_lock() {
    use flatcraft_engine::session::UnlockedHook;
    let b = shop(CAMEO);
    let path = json!({ "path": b.out("fox.gpgl") });
    let s = Arc::new(Mutex::new(b.s));
    let seen = Arc::new(Mutex::new(Vec::new()));
    let (weak, log) = (Arc::downgrade(&s), seen.clone());
    s.lock().unwrap().unlocked_hook = Some(UnlockedHook(Arc::new(move |id: &str| {
        let s = weak.upgrade().unwrap();
        assert!(s.try_lock().is_ok(), "the lock is free");
        log.lock().unwrap().push(id.to_string());
    })));
    assert!(unlocked::may_run_unlocked("job.save_file"));
    unlocked::execute(&s, "job.save_file", path, Origin::Agent).unwrap();
    assert_eq!(*seen.lock().unwrap(), ["job.save_file"]);
}

/// What agents are told before they use it.
#[test]
fn the_command_says_what_it_is_for() {
    let all = registry::all();
    let c = all.iter().find(|c| c.id() == "job.save_file").unwrap();
    let text = c.description();
    for part in [
        "USB stick",
        "Nothing is cut",
        "need not be connected",
        "one file per step",
        "where the files are",
        "try a small one first",
    ] {
        assert!(text.contains(part), "{part}");
    }
    assert!(!c.mutates_document());
}

// ------------------------------------------------------------ older jobs

const JINKA_XL: &str = "jinka-xl-pro-721";

/// A Jinka with a job of one step, or two, that was sent and is in the
/// journal; its entry's id and what the plotter got.
fn sent(steps: usize) -> (Shop, String, Vec<Vec<u8>>) {
    let mut b = shop(JINKA_XL);
    if steps == 2 {
        b.step("pen", 80.0);
    }
    let got = b.send();
    let id = b.log().entries.last().unwrap().id.clone();
    (b, id, got)
}

/// The bytes of then, also after the design, the blade and the machine are
/// other ones.
#[test]
fn an_old_job_is_saved_as_it_was() {
    let (mut b, id, got) = sent(1);
    let sharp = b.blade(60.0, 0.23);
    let what = json!({ "id": 1, "tool_id": sharp, "speed": 2, "force": 25, "passes": 3 });
    run(&mut b.s, "steps.set", what);
    let same = |b: Shop, name: &str| {
        let old = save_file::stored(b.d.config.path(), &id).unwrap();
        let to = b.d.out.path().join(name);
        let (b, saved) = b.save(&old, &to, Taken::Refuse);
        assert_eq!(read_all(&saved.unwrap().files), got, "{name}");
        b
    };
    let mut b = same(b, "changed.plt");
    b.s.machines.remove(&b.m);
    b.s.machines.save(b.d.config.path()).unwrap();
    let b = same(b, "removed.plt");
    // A machine that is gone is not made again to remember the folder.
    let all = Machines::read(b.d.config.path()).unwrap();
    assert!(all.get(&b.m).is_none());
}

#[test]
fn the_picked_step_alone() {
    let (b, id, got) = sent(2);
    let old = save_file::stored(b.d.config.path(), &id).unwrap();
    assert_eq!(old.steps.len(), 2);
    let one = save_file::step_of(&old, 1).unwrap();
    assert!(one.name.ends_with(&old.steps[1].step.name), "{}", one.name);
    let to = b.d.out.path().join("one.plt");
    let (b, saved) = b.save(&one, &to, Taken::Refuse);
    let files = saved.unwrap().files;
    assert_eq!(files, [to]);
    assert_eq!(read_all(&files), got[1..]);
    assert!(save_file::step_of(&old, 2).is_err());
    // What is kept of the one step saves again.
    let e = b.log().entries.last().unwrap().clone();
    assert_eq!(e.steps.len(), 1);
    let again = save_file::stored(b.d.config.path(), &e.id).unwrap();
    assert_eq!(again.steps.len(), 1);
}

#[test]
fn it_names_where_it_came_from() {
    let (b, id, _) = sent(1);
    let old = save_file::stored(b.d.config.path(), &id).unwrap();
    let to = b.d.out.path().join("again.plt");
    let (b, saved) = b.save(&old, &to, Taken::Refuse);
    let log = b.log();
    let e = log.get(&saved.unwrap().entry_id.unwrap()).unwrap();
    assert!(e.is_saved_file());
    assert_eq!(e.again_of.as_deref(), Some(id.as_str()));
    assert_eq!(e.document, log.get(&id).unwrap().document);
}

#[test]
fn an_old_job_that_cannot_be_saved_says_why() {
    let why = |b: &Shop, id: &str| match save_file::stored(b.d.config.path(), id) {
        Err(CommandError::Refused(why)) => why,
        other => panic!("{other:?}"),
    };
    let kept = |b: &Shop, id: &str| stored::path(b.d.config.path(), id).unwrap();

    let (b, id, _) = sent(1);
    std::fs::write(kept(&b, &id), b"not a job").unwrap();
    assert_eq!(why(&b, &id), again::unusable(Unusable::Damaged));
    std::fs::remove_file(kept(&b, &id)).unwrap();
    assert_eq!(why(&b, &id), again::unusable(Unusable::Missing));

    // Data that is not the job of this line of the journal.
    let (mut b, first, _) = sent(1);
    let what = json!({ "id": 1, "speed": 2, "force": 25, "passes": 3 });
    run(&mut b.s, "steps.set", what);
    b.send();
    let second = b.log().entries.last().unwrap().id.clone();
    std::fs::copy(kept(&b, &second), kept(&b, &first)).unwrap();
    assert_eq!(why(&b, &first), again::unusable(Unusable::Damaged));

    let (mut b, id, _) = sent(1);
    b.s.remove_cut_entries(std::slice::from_ref(&id)).unwrap();
    assert!(save_file::stored(b.d.config.path(), &id).is_err());
    assert!(save_file::stored(b.d.config.path(), "nothing").is_err());

    // A job of a machine that writes files already.
    let d = dirs();
    let mut s = session(&d);
    let out = d.out.path().to_path_buf();
    s.machines = Machines::seeded(Some(out));
    s.machines.save(d.config.path()).unwrap();
    square(&mut s, 40.0, 20.0);
    let job = run(&mut s, "job.send", json!({}))["job_id"]
        .as_u64()
        .unwrap();
    s.jobs.wait_finished(JobId(job)).unwrap();
    let e = cutlog::read(d.config.path()).entries.pop().unwrap();
    match save_file::stored(d.config.path(), &e.id) {
        Err(CommandError::Refused(why)) => assert_eq!(why, save_file::WRITES_FILES),
        other => panic!("{other:?}"),
    }
}

/// A file did not end on a plotter, so "Done" leaves it out.
#[test]
fn a_saved_file_is_not_among_the_done_jobs() {
    let (b, id, _) = sent(1);
    let old = save_file::stored(b.d.config.path(), &id).unwrap();
    let to = b.d.out.path().join("again.plt");
    let (b, saved) = b.save(&old, &to, Taken::Refuse);
    saved.unwrap();
    let entries = b.log().entries;
    let shown = |end: Option<EndKind>| {
        let filter = Filter {
            end,
            ..Filter::default()
        };
        let (now, tz) = (jiff::Timestamp::now(), jiff::tz::TimeZone::UTC);
        journal::select(&entries, &filter, Sort::default(), now, &tz).len()
    };
    assert_eq!(shown(None), 2);
    assert_eq!(shown(Some(EndKind::Done)), 1);
}

/// A job that can never run again says why, though nothing went wrong.
#[test]
fn the_reply_says_why_a_job_cannot_run_again() {
    let mut b = shop(CAMEO);
    let ladder = json!({ "id": CARD });
    run(&mut b.s, "materials.force_ladder", ladder);
    let to = json!({ "path": b.out("ladder.gpgl") });
    let reply = run(&mut b.s, "job.save_file", to);
    assert_eq!(reply["not_stored"], json!(LADDER_NOT_KEPT), "{reply}");

    let mut b = shop(CAMEO);
    let made = run(
        &mut b.s,
        "tools.test_patterns",
        json!({ "preset": "peel_test", "place": "free_spot" }),
    );
    let to = json!({ "path": b.out("test.gpgl"), "ids": [made["id"]] });
    let reply = run(&mut b.s, "job.save_file", to);
    assert_eq!(reply["not_stored"], json!(TEST_NOT_KEPT), "{reply}");
}

/// Whether the path is a folder is asked off the session lock, so a disk
/// that sleeps holds nothing else up.
#[test]
fn the_disk_is_looked_at_off_the_lock() {
    use flatcraft_engine::session::UnlockedHook;
    let b = shop(CAMEO);
    let path = b.out("fox.gpgl");
    let made = path.clone();
    let s = Arc::new(Mutex::new(b.s));
    s.lock().unwrap().unlocked_hook = Some(UnlockedHook(Arc::new(move |_: &str| {
        std::fs::create_dir_all(&made).unwrap();
    })));
    let e =
        unlocked::execute(&s, "job.save_file", json!({ "path": path }), Origin::Agent).unwrap_err();
    assert!(e.to_string().contains("is a folder"), "{e}");
}
