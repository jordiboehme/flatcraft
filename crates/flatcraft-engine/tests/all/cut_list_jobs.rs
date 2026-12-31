//! One job from the packed designs: the same job as that of a project with
//! the same sheet, and what is kept of it.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use flatcraft_core::document::{Document, Mirror};
use flatcraft_core::project;
use flatcraft_device::{PlotterProfile, Transport, TransportError};
use flatcraft_engine::cut_list::send::{
    self, NOTHING_FITS, draft, freeze_for_file, job_name, look, look_until, open_in_layout,
};
use flatcraft_engine::cut_list::sheet::{self, Pick, Sheet};
use flatcraft_engine::cut_list::ticks::Row;
use flatcraft_engine::cut_list::{CutDesign, fits, store, take};
use flatcraft_engine::cutlog::{self, CutEntry};
use flatcraft_engine::jobs::runner::OutputFolder;
use flatcraft_engine::jobs::send::{FALLBACK_MAT, prepared_reply};
use flatcraft_engine::jobs::stored::NoDesign;
use flatcraft_engine::jobs::{FrozenJob, JobId, JobState, Payload, TransportFactory, stored};
use flatcraft_engine::machine_tools::NewTool;
use flatcraft_engine::machines::{Machine, MachineId};
use flatcraft_engine::mirror::CHOOSE_FIRST;
use flatcraft_engine::save_file::{self, Taken};
use flatcraft_engine::save_offer::{JobOffer, job_offer};
use flatcraft_engine::session::{CommandError, DocState, Origin, Session, UnlockedHook};
use flatcraft_engine::unlocked;
use flatcraft_materials::resolved::NO_DATA;
use flatcraft_path::{Toolpath, ToolpathKind};
use kurbo::Rect;
use serde_json::{Value, json};

use crate::common::kept::{edit_json, entry, unpack};
use crate::common::{Dirs, dirs, own_type, rate_all, run, session};
use crate::cut_list_sheet::{PLAIN, Shop};
use crate::save_file::Fake;

const CAMEO: &str = "silhouette-cameo-2";
const JINKA: &str = "jinka-xl-pro-721";
const FILE: &str = "file-output-gpgl-cameo2";
const VINYL: &str = "adhesive-vinyl-permanent";
const OWN: &str = "own-sparkle-0001";
const MAT: &str = "mat-12x12";
const ROLL: &str = "no-mat";

/// A session that is shared as the window shares it, on [`Fake`].
pub(crate) struct Bench {
    pub(crate) d: Dirs,
    pub(crate) s: Mutex<Session>,
    pub(crate) machine: MachineId,
    fake: Fake,
}

impl Bench {
    pub(crate) fn of(shop: Shop, preset: &str) -> Self {
        let Shop {
            d, mut s, kitchen, ..
        } = shop;
        let fake = Fake(Arc::default(), s.profiles.plotter(preset).ok());
        s.use_transports(Box::new(fake.clone()));
        Self {
            d,
            s: Mutex::new(s),
            machine: kitchen,
            fake,
        }
    }

    pub(crate) fn lock(&self) -> MutexGuard<'_, Session> {
        self.s.lock().unwrap()
    }

    fn queue(&self, sheet: &Sheet) -> Result<JobId, CommandError> {
        queue(&self.s, sheet, designs(sheet), &self.machine, Origin::User)
    }

    /// Queues the sheet and runs it to its end; the job and its bytes.
    pub(crate) fn cut(&self, sheet: &Sheet) -> (Arc<FrozenJob>, Vec<Vec<u8>>) {
        let before = self.fake.got().1.len();
        let id = self.queue(sheet).unwrap();
        assert_eq!(self.ends(id), JobState::Done);
        let job = self.lock().jobs.frozen(id).unwrap();
        (job, self.fake.got().1.split_off(before))
    }

    /// The sheet saved as a project and opened again, as the active design.
    fn as_project(&self, sheet: &Sheet) {
        let path = self.d.out.path().join("sheet.flatcraft");
        let mut s = self.lock();
        *s.doc_mut() = DocState::new(sheet.document.clone());
        run(&mut s, "project.save", json!({ "path": path }));
        run(&mut s, "project.open", json!({ "path": path }));
        let doc = s.doc().id();
        s.pick_machine(doc, Some(self.machine.clone()));
    }

    /// What `job.send` sends for that project.
    pub(crate) fn send(&self, params: Value) -> Vec<Vec<u8>> {
        let before = self.fake.got().1.len();
        let sent = run(&mut self.lock(), "job.send", params);
        let id = JobId(sent["job_id"].as_u64().unwrap());
        assert_eq!(self.ends(id), JobState::Done);
        self.fake.got().1.split_off(before)
    }

    /// Starts every step of the job until it is over; how it ended.
    fn ends(&self, id: JobId) -> JobState {
        let jobs = Arc::clone(&self.lock().jobs);
        let until = Instant::now() + Duration::from_secs(20);
        loop {
            let state = jobs.get(id).unwrap().state;
            if matches!(state, JobState::Waiting(_)) {
                let _ = jobs.start(id, Origin::User, false);
            }
            if !state.is_active() {
                return jobs.wait_finished(id).unwrap().state;
            }
            assert!(Instant::now() < until, "{state:?}");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    pub(crate) fn last_entry(&self) -> CutEntry {
        let log = cutlog::read(self.d.config.path());
        assert!(log.diagnostics.is_empty(), "{:?}", log.diagnostics);
        log.entries.last().unwrap().clone()
    }

    fn queued(&self) -> usize {
        self.lock().jobs.jobs().len()
    }
}

/// [`send::queue`] with nothing to ask last.
fn queue(
    s: &Mutex<Session>,
    sheet: &Sheet,
    designs: Vec<CutDesign>,
    machine: &MachineId,
    origin: Origin,
) -> Result<JobId, CommandError> {
    send::queue(s, sheet, designs, machine, origin, |_| Ok(()))
}

/// What is on the sheet, with the ids as names.
fn designs(sheet: &Sheet) -> Vec<CutDesign> {
    let names = ["Rocket", "Fox", "Cat"];
    (sheet.placed.iter().zip(names))
        .map(|((row, count), name)| CutDesign {
            entry: match row {
                Row::Entry(id) => Some(id.0.clone()),
                Row::Recent(_) => None,
            },
            name: name.into(),
            count: *count,
        })
        .collect()
}

/// Values that every plotter has something to send for.
fn values(shop: &mut Shop, step: &Value) {
    let what = json!({ "id": step, "speed": 5, "force": 10, "passes": 1 });
    shop.run("steps.set", what);
}

/// Two designs, 3 and 2 times, on `media`, with one step or two.
fn packed(shop: &mut Shop, media: &str, steps: usize) -> Sheet {
    packed_as(shop, media, steps, |_| {})
}

/// [`packed`] with the settings that `set` gives each design.
fn packed_as(shop: &mut Shop, media: &str, steps: usize, set: impl Fn(&mut Shop)) -> Sheet {
    let picks = [("Rocket", 3, 20.0), ("Fox", 2, 30.0)].map(|(name, count, width)| {
        shop.empty(media);
        set(shop);
        values(shop, &json!(1));
        shop.rect("base", [30.0, 40.0, width, 20.0]);
        if steps == 2 {
            let step = shop.run("steps.add", json!({}))["id"].clone();
            values(shop, &step);
            let top = shop.rect("top", [35.0, 45.0, 8.0, 5.0]);
            let to = json!({ "ids": [top], "step": step });
            shop.run("object.set_step", to);
        }
        shop.pick(name, count)
    });
    let sheet = shop.join(&picks, PLAIN);
    assert_eq!(sheet.pieces.len(), 5);
    sheet
}

/// A Cameo 2 with the sheet of [`packed`] on a mat.
pub(crate) fn cameo(steps: usize) -> (Bench, Sheet) {
    let mut shop = Shop::new(MAT);
    let sheet = packed(&mut shop, MAT, steps);
    (Bench::of(shop, CAMEO), sheet)
}

/// A sheet of a material nothing is known about, on a Cameo 2.
fn no_data() -> (Bench, Sheet) {
    let mut shop = Shop::new(MAT);
    let no_start = |t: String| t.split("[[start]]").next().unwrap().to_string();
    own_type(shop.d.config.path(), VINYL, OWN, "Sparkle", no_start);
    shop.s.reload_materials();
    shop.run("job.set_material", json!({ "id": OWN }));
    shop.rect("r", [30.0, 40.0, 20.0, 20.0]);
    let sheet = shop.join(&[shop.pick("Rocket", 2)], PLAIN);
    (Bench::of(shop, CAMEO), sheet)
}

/// A shop whose machine is the File Output of every new installation, for
/// designs on `preset`.
fn file_output(d: Dirs, preset: &str, media: &str) -> Shop {
    let s = session(&d);
    let file = s.machines.file_output(&s.profiles).unwrap().id.clone();
    let mut shop = Shop::on(d, s, preset, media);
    // The machine the shop adds would be a second one.
    let extra = std::mem::replace(&mut shop.kitchen, file);
    shop.s.machines.list.retain(|m| m.id != extra);
    shop.s.machines.save(shop.d.config.path()).unwrap();
    shop
}

/// A preset of the person's own.
fn write_preset(d: &Dirs, id: &str, from: &str, rest: &str) {
    let dir = d.config.path().join("plotters");
    std::fs::create_dir_all(&dir).unwrap();
    let text = format!("id = \"{id}\"\nname = \"{id}\"\ninherits = \"{from}\"\n{rest}");
    std::fs::write(dir.join(format!("{id}.toml")), text).unwrap();
}

fn bytes_of(job: &FrozenJob) -> Vec<Vec<u8>> {
    let bytes = |p: &Payload| match p {
        Payload::Commands(c) => c.bytes.clone(),
        other => panic!("no commands: {other:?}"),
    };
    job.steps.iter().map(|s| bytes(&s.payload)).collect()
}

fn refused(r: Result<impl std::fmt::Debug, CommandError>) -> String {
    match r {
        Err(CommandError::Refused(why)) => why,
        other => panic!("not refused: {other:?}"),
    }
}

#[test]
fn a_job_is_named_after_its_designs() {
    let of = |all: &[(&str, u32)]| {
        let all: Vec<CutDesign> = (all.iter())
            .map(|(name, count)| CutDesign {
                entry: None,
                name: (*name).into(),
                count: *count,
            })
            .collect();
        job_name(&all)
    };
    assert_eq!(of(&[("Rocket", 1)]), "Rocket");
    assert_eq!(of(&[("Rocket", 4)]), "Rocket x 4");
    assert_eq!(of(&[("Rocket", 4), ("Fox", 1)]), "Rocket + 1 more");
    assert_eq!(
        of(&[("Rocket", 1), ("Fox", 1), ("Cat", 9)]),
        "Rocket + 2 more"
    );
    // A long name never pushes out what follows it.
    let long = "R".repeat(300);
    for (name, end) in [
        (of(&[(&long, 4)]), "R x 4"),
        (of(&[(&long, 1), ("Fox", 1)]), "R + 1 more"),
    ] {
        assert!(name.ends_with(end), "{name}");
        assert_eq!(name.chars().count(), flatcraft_engine::job::MAX_NAME_LEN);
    }
}

#[test]
fn the_job_is_the_job_of_the_same_project() {
    for preset in [CAMEO, JINKA, FILE] {
        let medias: &[&str] = match preset {
            JINKA => &["roll"],
            _ => &[MAT, ROLL],
        };
        for media in medias {
            for steps in [1, 2] {
                let what = format!("{preset}, {media}, {steps} steps");
                let d = dirs();
                let mut shop = match preset {
                    FILE => file_output(d, preset, media),
                    _ => {
                        let s = session(&d);
                        Shop::on(d, s, preset, media)
                    }
                };
                let sheet = packed(&mut shop, media, steps);
                let b = Bench::of(shop, preset);
                let (job, joined) = b.cut(&sheet);
                assert_eq!(job.steps.len(), steps, "{what}");
                assert!(!joined.is_empty(), "{what}");
                b.as_project(&sheet);
                assert!(joined == b.send(json!({})), "{what}");
            }
        }
    }
}

/// File Output writes a design on an own preset derived from it with that
/// preset, unless the machine is named: then its own would be taken, and the
/// job would not be the one whose settings were compared.
#[test]
fn the_job_is_planned_with_the_preset_that_was_compared() {
    let d = dirs();
    write_preset(&d, "mine", FILE, "scale_y = 1.05\n");
    let mut shop = file_output(d, "mine", MAT);
    let sheet = packed(&mut shop, MAT, 1);
    assert_eq!(sheet.document.job.plotter_id, "mine");
    let b = Bench::of(shop, "mine");
    let (job, joined) = b.cut(&sheet);
    assert_eq!(
        (job.profile.id.as_str(), &job.machine),
        ("mine", &b.machine)
    );
    b.as_project(&sheet);
    assert!(joined == b.send(json!({})));
    let named = b.send(json!({ "machine_id": b.machine }));
    assert!(joined != named, "the two presets write the same");
}

/// What was compared must hold for the job, too.
#[test]
fn settings_that_changed_since_the_sheet_was_packed_are_refused() {
    let d = dirs();
    write_preset(&d, "stretched", CAMEO, "scale_y = 1.05\n");
    let s = session(&d);
    let mut shop = Shop::on(d, s, CAMEO, MAT);
    let sheet = packed(&mut shop, MAT, 1);
    let b = Bench::of(shop, CAMEO);
    let put = |preset: &str| {
        let mut s = b.lock();
        s.machines.put_profile(&b.machine, preset);
        s.machines.save(b.d.config.path()).unwrap();
    };
    put("stretched");
    let why = refused(b.queue(&sheet));
    assert!(why.contains("changed while"), "{why}");
    let file = freeze_for_file(&b.s, &sheet, designs(&sheet), &b.machine, Origin::User);
    assert_eq!(refused(file), why);
    // Another plotter: the job must not go to a machine that does fit.
    put(JINKA);
    refused(b.queue(&sheet));
    assert_eq!(b.queued(), 0);
    // A new name of the machine changes no cut.
    put(CAMEO);
    {
        let mut s = b.lock();
        let m = s.machines.list.iter_mut().find(|m| m.id == b.machine);
        m.unwrap().name = "Attic".into();
        s.machines.save(b.d.config.path()).unwrap();
    }
    b.cut(&sheet);
}

/// Opens nothing: the plotter is in use elsewhere.
pub(crate) struct Busy;

const BUSY: &str = "Another app is using the plotter.";

impl TransportFactory for Busy {
    fn open(
        &self,
        _machine: &Machine,
        _profile: &PlotterProfile,
        _folder: Option<OutputFolder>,
        _estimate_s: f64,
    ) -> Result<Box<dyn Transport + Send>, TransportError> {
        Err(TransportError::Io(BUSY.into()))
    }
}

#[test]
fn the_refusals_are_those_of_send() {
    // The error of the joined job, wherever Send finds it.
    let joined = |b: &Bench, sheet: &Sheet, origin| {
        let id = queue(&b.s, sheet, designs(sheet), &b.machine, origin)?;
        let state = b.ends(id);
        let jobs = Arc::clone(&b.lock().jobs);
        assert!(matches!(state, JobState::Failed(_)), "{state:?}");
        prepared_reply(&jobs, id, None).unwrap().map(|_| state)
    };
    let text = |e: CommandError| match e {
        CommandError::Refused(m) | CommandError::Failed(m) => m,
        other => panic!("{other:?}"),
    };
    let sent = |b: &Bench, sheet: &Sheet, origin| {
        b.as_project(sheet);
        let r = b.lock().execute("job.send", json!({}), origin);
        text(r.unwrap_err())
    };

    // An agent without the permission.
    let (b, sheet) = cameo(1);
    let ours = text(joined(&b, &sheet, Origin::Agent).unwrap_err());
    assert_eq!(b.queued(), 0);
    assert_eq!(ours, sent(&b, &sheet, Origin::Agent));

    // A mat the plotter does not have.
    let (b, mut sheet) = cameo(1);
    sheet.document.job.media_id = "a-mat-nobody-has".into();
    let ours = text(joined(&b, &sheet, Origin::User).unwrap_err());
    assert_eq!((ours.as_str(), b.queued()), (FALLBACK_MAT, 0));
    assert_eq!(ours, sent(&b, &sheet, Origin::User));

    // Nobody answered the question about the mirror.
    let mut shop = Shop::new(MAT);
    shop.run(
        "job.set_material",
        json!({ "id": "heat-transfer-vinyl-glitter" }),
    );
    shop.rect("r", [30.0, 40.0, 20.0, 20.0]);
    let sheet = shop.join(&[shop.pick("Rocket", 2)], PLAIN);
    let b = Bench::of(shop, CAMEO);
    let ours = text(joined(&b, &sheet, Origin::User).unwrap_err());
    assert_eq!((ours.as_str(), b.queued()), (CHOOSE_FIRST, 0));
    assert_eq!(ours, sent(&b, &sheet, Origin::User));

    // A material nothing is known about.
    let (b, sheet) = no_data();
    let ours = text(joined(&b, &sheet, Origin::User).unwrap_err());
    assert_eq!(ours, NO_DATA);
    assert_eq!(ours, sent(&b, &sheet, Origin::User));

    // A machine that is gone.
    let (b, sheet) = cameo(1);
    {
        let mut s = b.lock();
        s.machines.list.retain(|m| m.id != b.machine);
        s.machines.save(b.d.config.path()).unwrap();
    }
    let ours = b.queue(&sheet).unwrap_err();
    let named = json!({ "machine_id": b.machine });
    let theirs = b.lock().execute("job.send", named, Origin::User);
    assert_eq!(ours, theirs.unwrap_err());

    // A plotter in use elsewhere: found when the job starts, as with Send.
    let (b, sheet) = cameo(1);
    b.lock().use_transports(Box::new(Busy));
    let id = b.queue(&sheet).unwrap();
    let ours = b.ends(id);
    assert!(matches!(&ours, JobState::Failed(why) if why.contains(BUSY)));
    b.as_project(&sheet);
    let sent = run(&mut b.lock(), "job.send", json!({}));
    assert_eq!(ours, b.ends(JobId(sent["job_id"].as_u64().unwrap())));
}

/// What the preview shows is the job that a click cuts, and it is refused in
/// the same words. Only the open question how to mirror does not stop it.
#[test]
fn a_look_is_the_job_of_the_click() {
    let (b, sheet) = cameo(2);
    let seen = look(&fits::apart(&b.lock()), &sheet).unwrap();
    assert_eq!(b.queued(), 0);
    let (job, _) = b.cut(&sheet);
    assert_eq!(bytes_of(&seen), bytes_of(&job));
    assert_eq!(seen.warnings(), job.warnings());

    // The click refuses these, so they are known before anything is planned.
    let words = |sheet: &Sheet, b: &Bench| {
        let own = fits::apart(&b.lock());
        let why = refused(look(&own, sheet));
        assert_eq!(refused(draft(&own, sheet).map(|_| ())), why);
        why
    };
    let mut other = sheet.clone();
    other.document.job.media_id = "a-mat-nobody-has".into();
    assert_eq!(words(&other, &b), FALLBACK_MAT);
    let mut empty = sheet.clone();
    empty.placed.clear();
    assert_eq!(words(&empty, &b), NOTHING_FITS);
    let (b, sheet) = no_data();
    let own = fits::apart(&b.lock());
    let Err(CommandError::Refused(why) | CommandError::Failed(why)) = look(&own, &sheet) else {
        panic!("a material nothing is known about");
    };
    assert_eq!(why, NO_DATA);

    // The question how to mirror is open until it is answered.
    let mut shop = Shop::new(MAT);
    shop.run(
        "job.set_material",
        json!({ "id": "heat-transfer-vinyl-glitter" }),
    );
    shop.rect("r", [30.0, 40.0, 20.0, 20.0]);
    let mut pick = shop.pick("Rocket", 2);
    assert!(fits::asks_mirror(&shop.s, &pick.entry));
    let sheet = shop.join(std::slice::from_ref(&pick), PLAIN);
    let seen = look(&shop.s, &sheet).unwrap();
    assert_eq!(seen.steps[0].mirror, None, "the right way round");
    pick.entry.answer_mirror(Mirror::Layout);
    assert!(!fits::asks_mirror(&shop.s, &pick.entry));
    let sheet = shop.join(&[pick], PLAIN);
    let seen = look(&shop.s, &sheet).unwrap();
    assert_eq!(seen.steps[0].mirror, Some(Mirror::Layout));
}

/// What the window shows before the plan lies where the plan has it, on every
/// medium, from both ends of a roll, with and without the move to the origin,
/// and mirrored.
#[test]
fn a_draft_lies_where_the_job_does() {
    type Boxes = BTreeMap<u64, Rect>;
    let boxes = |steps: Vec<&[Toolpath]>| {
        let mut all = Boxes::new();
        for t in steps.into_iter().flatten() {
            if t.kind != ToolpathKind::Cut {
                continue;
            }
            for p in &t.points {
                let b = Rect::from_points(*p, *p);
                let of = all.entry(t.source.object.0).or_insert(b);
                *of = of.union(b);
            }
        }
        all
    };
    let mut cases = Vec::new();
    for (preset, media) in [(CAMEO, MAT), (CAMEO, ROLL), (JINKA, "roll")] {
        for front in [false, true] {
            for at_origin in [false, true] {
                for mirror in ["layout", "each_group"] {
                    for steps in [1, 2] {
                        cases.push((preset, media, front, at_origin, mirror, steps));
                    }
                }
            }
        }
    }
    for case in cases {
        let (preset, media, front, at_origin, mirror, steps) = case;
        if (media == MAT && (front || at_origin)) || (preset == CAMEO && front) {
            continue;
        }
        let d = dirs();
        let own = match front {
            true => "front",
            false => preset,
        };
        if front {
            write_preset(
                &d,
                own,
                preset,
                "[axis]\nmirror_x = false\nmirror_y = false\n",
            );
        }
        let s = session(&d);
        let mut shop = Shop::on(d, s, own, media);
        let sheet = packed_as(&mut shop, media, steps, |shop| {
            if media != MAT {
                shop.run("job.set_start_at_origin", json!({ "on": at_origin }));
            }
            let film = json!({ "id": "heat-transfer-vinyl" });
            shop.run("job.set_material", film);
            shop.run("job.set_mirror", json!({ "mirror": mirror }));
        });
        let seen = draft(&shop.s, &sheet).unwrap();
        let job = look(&shop.s, &sheet).unwrap();
        let lines = seen.steps.iter().map(|s| &s.toolpaths[..]).collect();
        let planned = job.steps.iter().map(|s| s.toolpaths().unwrap().0).collect();
        let (before, after) = (boxes(lines), boxes(planned));
        assert!(before.len() > 1, "{case:?}");
        assert!(before.keys().eq(after.keys()), "{case:?}");
        for (id, a) in &before {
            let b = after[id];
            let off = [a.x0 - b.x0, a.y0 - b.y0, a.x1 - b.x1, a.y1 - b.y1];
            assert!(off.iter().all(|o| o.abs() < 0.02), "{case:?}: {a:?} {b:?}");
        }
        let result = job.steps[0].result.as_ref().unwrap();
        assert_eq!(seen.start, result.start, "{case:?}");
        assert_eq!(seen.media.as_ref(), Some(&result.media), "{case:?}");
        assert_eq!((&seen.mat_id, &seen.profile), (&job.mat_id, &job.profile));
    }
}

/// Nobody waits for it any more: it ends without an answer, and the next one
/// is not stopped.
#[test]
fn a_look_can_be_stopped() {
    let (b, sheet) = cameo(1);
    let own = fits::apart(&b.lock());
    let stop = Arc::new(AtomicBool::new(false));
    let seen = look_until(&own, &sheet, &stop).unwrap().unwrap();
    assert_eq!(bytes_of(&seen), bytes_of(&look(&own, &sheet).unwrap()));
    stop.store(true, Ordering::Relaxed);
    assert!(look_until(&own, &sheet, &stop).is_none());
    assert_eq!(bytes_of(&seen), bytes_of(&look(&own, &sheet).unwrap()));
}

/// "Edit in Layout": a new project, active and not saved, without a pick of a
/// machine. The others stay as they are.
#[test]
fn the_sheet_opens_as_a_new_project() {
    let words = |doc: &Document| format!("{doc:?}");
    let (b, sheet) = cameo(2);
    let mut s = b.lock();
    let (before, active) = (s.docs.len(), s.doc().document.clone());
    let list = s.cut_list.entries().to_vec();
    let layout = sheet.clone().for_layout();
    let id = open_in_layout(&mut s, layout.clone());
    assert_eq!((s.docs.len(), s.doc().id()), (before + 1, id));
    let doc = s.doc();
    assert!(doc.dirty && doc.path.is_none());
    assert_eq!(words(&doc.document), words(&layout));
    assert_eq!(s.machine_pick(id), None, "only the window picks");
    assert_eq!(words(&s.docs[before - 1].document), words(&active));
    assert_eq!(s.cut_list.entries(), list);
}

/// The names and numbers are those of the pieces in the job.
#[test]
fn only_what_is_on_the_sheet_is_taken() {
    let (b, sheet) = cameo(1);
    let good = designs(&sheet);
    let changed = |change: &dyn Fn(&mut Vec<CutDesign>)| {
        let mut all = good.clone();
        change(&mut all);
        queue(&b.s, &sheet, all, &b.machine, Origin::User)
    };
    changed(&|all| all[0].count = 8).unwrap_err();
    changed(&|all| all.truncate(1)).unwrap_err();
    changed(&|all| all.swap(0, 1)).unwrap_err();
    let mut empty = sheet.clone();
    empty.placed.clear();
    let r = queue(&b.s, &empty, Vec::new(), &b.machine, Origin::User);
    let why = refused(r);
    assert!(why.contains("nothing to cut"), "{why}");
    // An entry of the list is named by its id.
    changed(&|all| all[0].entry = None).unwrap_err();
    assert_eq!(b.queued(), 0);
}

#[test]
fn the_journal_lists_the_designs() {
    let (b, sheet) = cameo(2);
    let (job, _) = b.cut(&sheet);
    let all = designs(&sheet);
    let as_json = json!([
        { "entry": all[0].entry, "name": "Rocket", "count": 3 },
        { "entry": all[1].entry, "name": "Fox", "count": 2 },
    ]);
    assert!(job.is_joined());
    assert_eq!((&job.designs, job.name.as_str()), (&all, "Rocket + 1 more"));
    let e = b.last_entry();
    assert_eq!((&e.designs, e.document.as_str()), (&all, "Rocket + 1 more"));
    assert_eq!((&e.path, e.unsaved_changes), (&None, false));

    let mut s = b.lock();
    let view = s.jobs.jobs().pop().unwrap();
    assert_eq!(view.designs, all);
    let mut ask = |id: &str, params: Value| s.execute(id, params, Origin::Agent).unwrap();
    assert_eq!(
        ask("jobs.get", json!({ "id": view.id }))["designs"],
        as_json
    );
    assert_eq!(
        ask("job.history", json!({}))["entries"][0]["designs"],
        as_json
    );
    assert_eq!(
        ask("journal.list", json!({}))["entries"][0]["designs"],
        as_json
    );
    let all = flatcraft_engine::registry::all();
    for id in ["jobs.get", "job.history", "journal.list"] {
        let c = all.iter().find(|c| c.id() == id).unwrap();
        assert!(c.description().contains("designs (only"), "{id}");
    }

    // One job, one rating.
    rate_all(&mut s, &e.id, true, "").unwrap();
    let log = s.cut_log();
    assert_eq!(log.entries.len(), 1);
    assert!(log.entries[0].rating.is_some());
}

/// 0.5.0 skips names it does not know, but it refuses a job file with an
/// entry more or less than its steps ask for.
#[test]
fn a_cut_log_and_a_job_file_read_with_the_0_5_0_rules() {
    let (b, sheet) = cameo(2);
    let (job, _) = b.cut(&sheet);
    let config = b.d.config.path();
    let e = b.last_entry();

    let file = config.join("recent-jobs").join(format!("{}.fcjob", e.id));
    let mut entries = unpack(&std::fs::read(&file).unwrap());
    let names: BTreeSet<String> = entries.iter().map(|(n, _)| n.clone()).collect();
    let step = |i| ["bin", "listing.json", "plan.json"].map(|what| format!("steps/{i}.{what}"));
    let want = ["head.json", "job.json", "thumbnail.png"].map(String::from);
    let want: BTreeSet<String> = want.into_iter().chain((0..2).flat_map(step)).collect();
    assert_eq!((&names, entries.len()), (&want, want.len()));
    let head: Value = serde_json::from_slice(entry(&mut entries, "head.json")).unwrap();
    assert_eq!(head["format_version"], 1);

    // Without the new field it is the file of 0.5.0, and that one loads.
    let read = |id: &str| stored::read(config, id).unwrap().frozen;
    assert_eq!(read(&e.id).designs, job.designs);
    edit_json(&mut entries, "job.json", |v| {
        v.as_object_mut().unwrap().remove("designs").unwrap();
    });
    std::fs::write(&file, crate::common::kept::pack(&entries)).unwrap();
    let old = read(&e.id);
    assert!(!old.is_joined());
    assert_eq!(bytes_of(&old), bytes_of(&job));

    // The line in the cut log: the same but for the new field.
    let mut line = serde_json::to_value(&e).unwrap();
    line.as_object_mut().unwrap().remove("designs").unwrap();
    let old: CutEntry = serde_json::from_value(line.clone()).unwrap();
    let mut plain = e.clone();
    plain.designs.clear();
    assert_eq!(old, plain);
    assert_eq!(serde_json::to_value(&old).unwrap(), line);
}

/// Anybody can edit the file, and the window lays out every name.
#[test]
fn a_job_file_with_too_much_in_it_is_cut_short() {
    let (b, sheet) = cameo(1);
    b.cut(&sheet);
    let config = b.d.config.path();
    let id = b.last_entry().id;
    let file = config.join("recent-jobs").join(format!("{id}.fcjob"));
    let mut entries = unpack(&std::fs::read(&file).unwrap());
    edit_json(&mut entries, "job.json", |v| {
        let one = json!({ "entry": "e".repeat(300), "name": "n".repeat(300), "count": 9_999 });
        v["designs"] = vec![one; 600].into();
    });
    std::fs::write(&file, crate::common::kept::pack(&entries)).unwrap();
    let designs = stored::read(config, &id).unwrap().frozen.designs.clone();
    assert_eq!(designs.len(), 500);
    assert_eq!(designs[0].count, 500);
    assert_eq!(designs[0].name.len(), stored::MAX_NAME);
    assert_eq!(designs[0].entry.as_ref().unwrap().len(), stored::MAX_NAME);
}

#[test]
fn the_open_project_is_not_touched() {
    let (b, sheet) = cameo(1);
    let state = |s: &Session| {
        let st = s.doc();
        let sent = st.last_sent().is_some();
        let open = s.docs.len();
        (
            st.id(),
            st.revision(),
            st.dirty,
            st.path.clone(),
            sent,
            open,
        )
    };
    let before = state(&b.lock());
    let (job, _) = b.cut(&sheet);
    let s = b.lock();
    assert_eq!(state(&s), before);
    assert_eq!(s.machine_pick(s.doc().id()), None);
    // No document stands behind it: nothing to save, and no step of a
    // design takes the values of its start check ("Use those").
    assert!(job.at_click.is_none() && job.path.is_none());
    assert_eq!(job_offer(&job, None, Some(s.doc())), JobOffer::None);
}

#[test]
fn saved_as_a_file_equals_sent() {
    for steps in [1, 2] {
        let (b, sheet) = cameo(steps);
        let all = designs(&sheet);
        let job = freeze_for_file(&b.s, &sheet, all.clone(), &b.machine, Origin::User).unwrap();
        assert_eq!((&job.designs, job.name.as_str()), (&all, "Rocket + 1 more"));
        let to = b.d.out.path().join("sheet.gpgl");
        let saved = save_file::save(&b.s, &job, &to, Taken::Refuse, Origin::User).unwrap();
        assert_eq!((b.fake.got().0, b.queued()), (0, 0), "nothing was opened");
        let files: Vec<Vec<u8>> = (saved.files.iter())
            .map(|f| std::fs::read(f).unwrap())
            .collect();
        let e = b.last_entry();
        assert!(e.is_saved_file());
        assert_eq!((&e.designs, e.document.as_str()), (&all, "Rocket + 1 more"));
        assert!(!e.unsaved_changes);
        let (_, sent) = b.cut(&sheet);
        assert_eq!(files.len(), steps);
        assert!(files == sent);
    }
}

/// Two designs in one job, and only its second step cuts with the blade
/// nobody named: an agent reads that at every step.
#[test]
fn an_agent_reads_that_a_blade_of_a_joined_job_is_not_known() {
    let d = dirs();
    let s = session(&d);
    let mut shop = Shop::on(d, s, JINKA, "roll");
    let new = NewTool::Blade {
        angle_deg: 60.0,
        offset_mm: 0.23,
        numbered_cap: false,
        name: "Known".into(),
    };
    let known = shop.s.add_tool(&shop.kitchen, new, None).unwrap();
    let first = (shop.s.machines.get(&shop.kitchen).unwrap())
        .blade_tool()
        .unwrap()
        .id
        .clone();
    let picks = ["Rocket", "Fox"].map(|name| {
        shop.empty("roll");
        shop.run("steps.set", json!({ "id": 1, "tool_id": known }));
        values(&mut shop, &json!(1));
        shop.rect("base", [30.0, 40.0, 20.0, 20.0]);
        let step = shop.run("steps.add", json!({}))["id"].clone();
        shop.run("steps.set", json!({ "id": step, "tool_id": first }));
        values(&mut shop, &step);
        let top = shop.rect("top", [35.0, 45.0, 8.0, 5.0]);
        shop.run("object.set_step", json!({ "ids": [top], "step": step }));
        shop.pick(name, 2)
    });
    let sheet = shop.join(&picks, PLAIN);
    let b = Bench::of(shop, JINKA);
    let id = b.queue(&sheet).unwrap();
    b.lock().jobs.clone().wait_placed(id).unwrap();
    let job = b.lock().jobs.frozen(id).unwrap();
    let tools: Vec<_> = job.steps.iter().map(|s| s.tool_id.clone()).collect();
    assert_eq!(tools, [Some(known), Some(first)]);
    let params = json!({ "id": id });
    let read = unlocked::execute(&b.s, "jobs.get", params, Origin::Agent).unwrap();
    let line = read["check"]["info"][0].as_str().unwrap();
    let says = "FlatCraft does not know which blade is in your Kitchen.";
    assert!(line.starts_with(says), "{line}");
}

#[test]
fn run_it_again() {
    let (b, sheet) = cameo(2);
    let (job, bytes) = b.cut(&sheet);
    let first = b.last_entry();
    assert!(job.is_joined());
    let again = |only| {
        let before = b.fake.got().1.len();
        let id = unlocked::run_again(&b.s, &first.id, only).unwrap();
        assert_eq!(b.ends(id), JobState::Done);
        (b.last_entry(), b.fake.got().1.split_off(before))
    };
    let (e, same) = again(None);
    assert!(same == bytes);
    assert_eq!((&e.designs, &e.document), (&job.designs, &first.document));
    assert_eq!(e.again_of.as_ref(), Some(&first.id));
    let (e, one) = again(Some(1));
    assert!(one == bytes[1..]);
    assert_eq!(e.designs, job.designs, "each piece got this step");
}

/// A sheet takes values typed for another blade from the design that has
/// them, so what counts is what the sheet is cut with, not its first design.
#[test]
fn values_the_sheet_has_from_another_design_are_compared_too() {
    let mut shop = Shop::new(MAT);
    let mut blade = |name: &str, angle_deg| {
        let new = NewTool::Blade {
            angle_deg,
            offset_mm: 0.4,
            numbered_cap: false,
            name: name.into(),
        };
        shop.s.add_tool(&shop.kitchen, new, None).unwrap()
    };
    let (deep, fine) = (blade("Deep", 60.0), blade("Fine", 30.0));
    own_type(shop.d.config.path(), VINYL, OWN, "Sparkle", |t| t);
    shop.s.reload_materials();
    shop.run("job.set_material", json!({ "id": OWN }));
    shop.rect("r", [30.0, 40.0, 20.0, 20.0]);
    let m = {
        let doc = &shop.s.doc().document;
        let mut step = doc.job.steps[0].clone();
        step.tool_id = Some(deep.clone());
        shop.s.resolve_step(doc, &step).unwrap()
    };
    let with = |name: &str, force, passes, values_for: &str| {
        let mut pick = shop.pick(name, 1);
        let step = &mut pick.entry.job.steps[0];
        step.tool_id = Some(deep.clone());
        step.tool_name = "Deep".into();
        (step.speed, step.force, step.passes) = (Some(m.speed), force, passes);
        step.values_for = Some(values_for.into());
        pick
    };
    let first = with("Rocket", Some(m.force), Some(m.passes), &deep);
    let other = with("Fox", None, None, &fine);
    let sheet = shop.join(&[first, other], PLAIN);
    let step = &sheet.document.job.steps[0];
    assert_eq!(
        (step.speed, step.force, step.passes),
        (Some(m.speed), None, None)
    );
    let b = Bench::of(shop, CAMEO);
    let (job, _) = b.cut(&sheet);
    assert_eq!(job.steps[0].force, m.force);

    // The material gets another force: only the values the sheet did not
    // type change.
    own_type(b.d.config.path(), VINYL, OWN, "Sparkle", |t| {
        let lines = t.lines().map(|l| match l.starts_with("force = ") {
            true => format!("force = {}", m.force + 7),
            false => l.to_string(),
        });
        lines.collect::<Vec<_>>().join("\n")
    });
    b.lock().reload_materials();
    let why = refused(b.queue(&sheet));
    assert!(why.contains("changed while"), "{why}");
    assert_eq!(b.queued(), 1);
}

/// The reply of a send, once it is there.
fn reply(b: &Bench, id: JobId) -> Result<Value, CommandError> {
    let jobs = Arc::clone(&b.lock().jobs);
    let until = Instant::now() + Duration::from_secs(20);
    loop {
        if let Some(reply) = prepared_reply(&jobs, id, None) {
            return reply.map(|sent| sent.value);
        }
        assert!(Instant::now() < until);
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn jobs_get(b: &Bench, id: JobId) -> Value {
    let what = json!({ "id": id });
    b.lock().execute("jobs.get", what, Origin::Agent).unwrap()
}

/// What opening a design said reaches whoever sent the job, once: on a
/// plotter while the job still waits for its start.
#[test]
fn the_warnings_of_the_sheet_are_those_of_the_job() {
    let line = "Rocket: a shape looks different on this computer.";
    for preset in [CAMEO, FILE] {
        let mut shop = match preset {
            FILE => file_output(dirs(), preset, MAT),
            _ => Shop::new(MAT),
        };
        let mut sheet = packed(&mut shop, MAT, 2);
        let b = Bench::of(shop, preset);
        let plain = b.queue(&sheet).unwrap();
        reply(&b, plain).unwrap();
        assert_eq!(jobs_get(&b, plain).get("warnings"), None, "{preset}");
        b.ends(plain);

        sheet.warnings.push(line.into());
        let id = b.queue(&sheet).unwrap();
        let said = reply(&b, id).unwrap();
        // On a plotter the reply comes with the plan: the job may still be
        // in line for its start check.
        let states: &[&str] = match preset {
            CAMEO => &["queued", "waiting"],
            _ => &["done"],
        };
        let state = said["state"].as_str().unwrap();
        assert!(states.contains(&state), "{preset}: {state}");
        assert_eq!(said["warnings"], json!([line]), "{preset}");
        assert_eq!(jobs_get(&b, id)["warnings"], json!([line]), "{preset}");
        assert_eq!(b.ends(id), JobState::Done);

        // A repeat of it cuts the same shapes.
        let entry = b.last_entry().id;
        let again = unlocked::run_again(&b.s, &entry, None).unwrap();
        assert_eq!(jobs_get(&b, again)["warnings"], json!([line]), "{preset}");
        b.ends(again);
    }
    let all = flatcraft_engine::registry::all();
    let get = all.iter().find(|c| c.id() == "jobs.get").unwrap();
    assert!(get.description().contains("warnings (only"));
}

/// Other jobs answer as before, with warnings or without.
#[test]
fn a_job_of_one_document_answers_as_before() {
    let mut shop = Shop::new(MAT);
    shop.bridged();
    shop.weed(json!({ "box": true }));
    let b = Bench::of(shop, CAMEO);
    let sent = run(&mut b.lock(), "job.send", json!({}));
    let id = JobId(sent["job_id"].as_u64().unwrap());
    let job = b.lock().jobs.frozen(id).unwrap();
    assert!(!job.steps[0].summary.warnings.is_empty());
    assert_eq!(sent.get("warnings"), None);
    let get = jobs_get(&b, id);
    assert_eq!((get.get("warnings"), get.get("designs")), (None, None));
    b.ends(id);
}

/// A job that could not be planned still says what it was.
#[test]
fn a_job_that_fails_while_it_is_planned_has_its_designs() {
    let (b, mut sheet) = no_data();
    sheet.warnings.push("Rocket: careful.".into());
    let id = b.queue(&sheet).unwrap();
    let before = b.lock().jobs.get(id).unwrap();
    assert_eq!(before.designs, designs(&sheet));
    assert!(matches!(b.ends(id), JobState::Failed(_)));
    assert!(b.lock().jobs.frozen(id).is_none());
    let get = jobs_get(&b, id);
    assert_eq!(get["designs"], json!(designs(&sheet)));
    assert_eq!(get["warnings"], json!(["Rocket: careful."]));
}

/// The window never waits for the planning.
#[test]
fn it_is_planned_off_the_lock() {
    let (b, sheet) = cameo(1);
    let jobs = Arc::clone(&b.lock().jobs);
    let id = b.queue(&sheet).unwrap();
    {
        // Planned to the end while somebody else has the session.
        let _held = b.lock();
        let until = Instant::now() + Duration::from_secs(20);
        while jobs.get(id).unwrap().state == JobState::Preparing {
            assert!(Instant::now() < until);
            std::thread::sleep(Duration::from_millis(2));
        }
    }
    b.ends(id);

    let s = Arc::new(b.s);
    let seen = Arc::new(Mutex::new(0));
    let (weak, count) = (Arc::downgrade(&s), seen.clone());
    s.lock().unwrap().unlocked_hook = Some(UnlockedHook(Arc::new(move |_: &str| {
        let s = weak.upgrade().unwrap();
        assert!(s.try_lock().is_ok(), "the lock is free");
        *count.lock().unwrap() += 1;
    })));
    freeze_for_file(&s, &sheet, designs(&sheet), &b.machine, Origin::User).unwrap();
    assert_eq!(*seen.lock().unwrap(), 1);
}

/// What the caller asks last is true until the job is in the queue: nobody
/// gets the session between the two. The listeners are told after that.
#[test]
fn nothing_changes_between_the_last_question_and_the_queue() {
    let (b, sheet) = cameo(1);
    let jobs = Arc::clone(&b.lock().jobs);
    let s = Arc::new(b.s);
    let ask = |answer: Result<(), CommandError>| {
        let mut other = None;
        let id = send::queue(
            &s,
            &sheet,
            designs(&sheet),
            &b.machine,
            Origin::User,
            |_| {
                let (s, jobs) = (Arc::clone(&s), Arc::clone(&jobs));
                other = Some(std::thread::spawn(move || {
                    let _s = s.lock().unwrap();
                    jobs.jobs().len()
                }));
                // It waits for the session now.
                std::thread::sleep(Duration::from_millis(20));
                answer
            },
        );
        (id, other.unwrap().join().unwrap())
    };
    let (id, seen) = ask(Err(CommandError::Refused("Other ticks.".into())));
    assert_eq!(id.unwrap_err().to_string(), "Refused: Other ticks.");
    assert_eq!((seen, jobs.jobs().len()), (0, 0));

    let free = Arc::new(AtomicBool::new(true));
    let (seen, weak) = (Arc::clone(&free), Arc::downgrade(&s));
    let me = std::thread::current().id();
    jobs.on_change(Box::new(move || {
        // Other threads may have the session in this moment.
        if std::thread::current().id() == me {
            let s = weak.upgrade().unwrap();
            let until = Instant::now() + Duration::from_secs(5);
            while s.try_lock().is_err() {
                if Instant::now() > until {
                    seen.store(false, Ordering::SeqCst);
                    return;
                }
                std::thread::yield_now();
            }
        }
    }));
    let (id, seen) = ask(Ok(()));
    id.unwrap();
    assert_eq!(seen, 1, "the session was free before the job was queued");
    assert!(free.load(Ordering::SeqCst), "told under the lock");
}

/// The file with the machines is read before the last question: the session
/// is held from then on, and a disk may be slow.
#[test]
fn the_name_of_the_machine_is_known_before_the_last_question() {
    let (b, sheet) = cameo(1);
    let rename = |s: &Session| {
        let mut all = s.machines.clone();
        all.rename(&b.machine, "Garage").unwrap();
        all.save(&s.config_dir).unwrap();
        Ok(())
    };
    let designs = designs(&sheet);
    let id = send::queue(&b.s, &sheet, designs, &b.machine, Origin::User, rename).unwrap();
    let jobs = Arc::clone(&b.lock().jobs);
    assert_eq!(jobs.get(id).unwrap().machine_name, "Kitchen");
}

/// A job under Recent is a row of the list like any other.
#[test]
fn a_recent_job_is_cut_with_the_list_and_put_on_it() {
    let mut shop = Shop::new(MAT);
    values(&mut shop, &json!(1));
    shop.rect("base", [30.0, 40.0, 20.0, 20.0]);
    let listed = shop.pick("Fox", 1);
    let b = Bench::of(shop, CAMEO);
    {
        let mut s = b.lock();
        let doc = s.doc().id();
        s.pick_machine(doc, Some(b.machine.clone()));
    }
    b.send(json!({}));
    let first = b.last_entry();
    let config = b.d.config.path();
    let head = stored::design_head(config, &first).unwrap();
    let design = Arc::new(stored::design(config, &first.id).unwrap());
    let recent = Pick {
        entry: head.clone(),
        design: Arc::clone(&design),
        count: 2,
        recent: true,
    };
    let sheet = {
        let s = b.lock();
        let of = |p: &Pick| fits::facts(&s, &p.entry).unwrap();
        assert_eq!(fits::differs(&of(&listed), &of(&recent)), None);
        sheet::join(&s, &[recent, listed.clone()], PLAIN).unwrap()
    };
    let row = Row::Recent(first.id.clone());
    assert_eq!(
        sheet.placed,
        [(row.clone(), 2), (Row::Entry(listed.entry.id.clone()), 1)]
    );
    assert_eq!(sheet.pieces[0].0, row);
    // A job's record is no entry of the list.
    let mut wrong = designs(&sheet);
    wrong[0].entry = Some(first.id.clone());
    let queued = queue(&b.s, &sheet, wrong, &b.machine, Origin::User);
    assert!(matches!(queued, Err(CommandError::Failed(_))));
    let (job, _) = b.cut(&sheet);
    assert_eq!(job.designs[0].entry, None);
    assert!(!job.design.is_held());
    let joined = b.last_entry();
    assert_eq!(stored::design_head(config, &joined), Err(NoDesign::Joined));
    let whole = stored::design(config, &joined.id).map(|_| ());
    assert_eq!(whole, Err(NoDesign::Joined));

    let put = take::put(&b.s, take::recent(config, &first.id)).unwrap();
    assert_ne!(put.id.0, first.id);
    assert_eq!((put.count, put.left), (1, None));
    assert_eq!(
        (&put.name, &put.job, put.size_mm, &put.machine),
        (&head.name, &head.job, head.size_mm, &head.machine)
    );
    let listed = store::design(config, &put.id).unwrap();
    assert_eq!(
        project::to_value(&listed).unwrap(),
        project::to_value(&design).unwrap()
    );
    assert!(store::picture(config, &put.id).is_some());
    assert_eq!(b.lock().cut_list.entries()[0].id, put.id);

    let none = |id: &str| refused(take::put(&b.s, take::recent(config, id)));
    assert_eq!(none(&joined.id), NoDesign::Joined.text());
    std::fs::remove_file(stored::design_path(config, &first.id).unwrap()).unwrap();
    assert_eq!(none(&first.id), NoDesign::Missing.text());
}
