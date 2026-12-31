//! What is already cut on the sheet on the mat (`earlier`): what is
//! remembered of it, which jobs are offered, and where the ticked ones cut.

use std::sync::Mutex;

use flatcraft_core::colour;
use flatcraft_core::document::StepId;
use flatcraft_device::bytelog::ByteLog;
use flatcraft_device::gpgl::CheckedJob;
use flatcraft_device::{
    MatField, OwnValue, PlotterProfile, PlotterZero, ProfileStore, RunControl, SendReport,
    Transport, TransportError, ValueFrom,
};
use flatcraft_engine::cut_list::{CutDesign, send, ticks::Row};
use flatcraft_engine::cutlog::{self, JobEnd};
use flatcraft_engine::earlier::{self, Ghosts, Look, Offer, Sheet, SheetKey};
use flatcraft_engine::jobs::runner::OutputFolder;
use flatcraft_engine::jobs::{FrozenJob, JobState, TransportFactory, freeze};
use flatcraft_engine::machines::{self, Machine, MachineId, Machines};
use flatcraft_engine::outlines;
use flatcraft_engine::prefs::Preferences;
use flatcraft_engine::save_file::{self, Taken};
use flatcraft_engine::session::{Origin, Session};
use flatcraft_engine::unlocked;
use kurbo::Rect;
use serde_json::{Value, json};

use crate::common::{Dirs, dirs, kept, rate_all, run};
use crate::cut_list_sheet::{PLAIN, Shop};
use crate::earlier_place::off_lock;
use crate::stored_jobs::{Ends, finished, until, workshop};

const CAMEO: &str = "silhouette-cameo-2";
pub(crate) const MAT: &str = "mat-12x12";
const LONG_MAT: &str = "mat-12x24";
pub(crate) const ROLL: &str = "no-mat";
pub(crate) const VINYL: &str = "adhesive-vinyl-permanent";
pub(crate) const PAPER: &str = "copy-paper";

/// A shop with one rectangle, whose Cameo 2 takes every job.
pub(crate) fn shop() -> (Shop, Ends) {
    let mut shop = Shop::new(MAT);
    let ends = Ends::default();
    shop.s.use_transports(Box::new(ends.clone()));
    values(&mut shop, 1);
    shop.rect("fox", [30.0, 40.0, 20.0, 10.0]);
    (shop, ends)
}

/// Values every material has something to send for.
pub(crate) fn values(shop: &mut Shop, step: u64) {
    let what = json!({ "id": step, "speed": 5, "force": 10, "passes": 1 });
    shop.run("steps.set", what);
}

pub(crate) fn set_material(shop: &mut Shop, id: &str) {
    shop.run("job.set_material", json!({ "id": id }));
    values(shop, 1);
}

/// The job of the active design where it goes.
pub(crate) fn frozen(s: &Session) -> FrozenJob {
    let doc = s.doc().id();
    let machine = s.destination(doc).unwrap().machine.unwrap();
    freeze(s, doc, &machine, None, None).unwrap()
}

/// Cuts the active design; the id of the job.
pub(crate) fn cut(s: &mut Session) -> String {
    let view = finished(s, s.jobs.submit(frozen(s)));
    assert_eq!(view.cut_log_entry.as_ref(), Some(&view.entry_id));
    s.follow_tools();
    view.entry_id
}

pub(crate) fn key(s: &Session) -> SheetKey {
    earlier::key(s).unwrap()
}

pub(crate) fn now(s: &Session) -> Sheet {
    earlier::sheet(s, &key(s))
}

fn offers(s: &Session) -> Vec<Offer> {
    Look::of(s).unwrap().offers()
}

fn offered(s: &Session) -> Vec<String> {
    offers(s).into_iter().map(|o| o.id).collect()
}

fn ghosts(s: &Session) -> Ghosts {
    Look::of(s).unwrap().ghosts()
}

pub(crate) fn on(s: &mut Session) {
    let key = key(s);
    earlier::set(s, &key, true).unwrap();
}

pub(crate) fn tick(s: &mut Session, ids: &[&String]) {
    let key = key(s);
    let ids: Vec<String> = ids.iter().map(|id| id.to_string()).collect();
    pick(s, &key, &ids);
}

/// Ticks the jobs `ids` on the sheet `at`.
pub(crate) fn pick(s: &mut Session, at: &SheetKey, ids: &[String]) {
    let picked = Look::at(s, at.clone()).pick(ids);
    earlier::set_jobs(s, picked).unwrap();
}

/// Another window on the same computer, with an empty design for `like`.
pub(crate) fn window(shop: &Shop) -> Session {
    let config = shop.d.config.path();
    let profiles = ProfileStore::load(config).unwrap();
    let mut s = Session::new(profiles, Preferences::default(), false, config.into());
    s.use_transports(Box::new(Ends::default()));
    run(&mut s, "job.set_plotter", json!({ "id": CAMEO }));
    run(&mut s, "job.set_media", json!({ "id": MAT }));
    run(&mut s, "job.set_material", json!({ "id": VINYL }));
    s
}

/// The box to whole tenths: the overcut and the thinning are smaller.
fn rounded(b: &Rect) -> [f64; 4] {
    [b.x0, b.y0, b.x1, b.y1].map(f64::round)
}

fn boxes(g: &Ghosts) -> Vec<[f64; 4]> {
    g.boxes.iter().map(rounded).collect()
}

fn machines_text(d: &Dirs) -> String {
    std::fs::read_to_string(d.config.path().join(machines::FILE_NAME)).unwrap()
}

// ------------------------------------------------------------ what is remembered

#[test]
fn off_by_default() {
    let (mut shop, _) = shop();
    let id = cut(&mut shop.s);
    let sheet = now(&shop.s);
    assert!(!sheet.on && sheet.jobs.is_empty());
    assert_eq!(sheet.distance_mm, 5.0);
    assert_eq!(ghosts(&shop.s), Ghosts::default());
    assert!(!machines_text(&shop.d).contains("earlier"));
    // Ticked, and still off.
    tick(&mut shop.s, &[&id]);
    assert_eq!(ghosts(&shop.s), Ghosts::default());
    on(&mut shop.s);
    assert_eq!(boxes(&ghosts(&shop.s)), [[30.0, 40.0, 50.0, 50.0]]);
}

#[test]
fn only_the_same_machine_mat_and_material() {
    let (mut shop, ends) = shop();
    let kitchen = shop.kitchen.clone();
    let vinyl = [cut(&mut shop.s), cut(&mut shop.s)];
    set_material(&mut shop, PAPER);
    let paper = cut(&mut shop.s);
    assert_eq!(offered(&shop.s), [paper]);
    set_material(&mut shop, VINYL);
    shop.run("job.set_media", json!({ "id": LONG_MAT }));
    assert_eq!(offered(&shop.s), [] as [String; 0]);
    let long = cut(&mut shop.s);
    assert_eq!(offered(&shop.s), [long]);
    shop.run("job.set_media", json!({ "id": MAT }));

    // Another plotter of the same model.
    let mut all = shop.s.machines.clone();
    let mut cellar = all.get(&kitchen).unwrap().clone();
    cellar.id = MachineId("m-cellar".into());
    cellar.name = "Cellar".into();
    all.list.push(cellar.clone());
    all.save(shop.d.config.path()).unwrap();
    shop.s.take_machines(all);
    let doc = shop.s.doc().id();
    shop.s.pick_machine(doc, Some(cellar.id.clone()));
    assert_eq!(key(&shop.s).machine, cellar.id);
    assert_eq!(offered(&shop.s), [] as [String; 0]);
    let there = cut(&mut shop.s);
    assert_eq!(offered(&shop.s), [there]);
    shop.s.pick_machine(doc, Some(kitchen));

    // Newest first, without a job that never reached the plotter.
    ends.next([Err(TransportError::Refused("Load the material.".into()))]);
    cut(&mut shop.s);
    let offers = offers(&shop.s);
    let ids: Vec<&String> = offers.iter().map(|o| &o.id).collect();
    assert_eq!(ids, [&vinyl[1], &vinyl[0]]);
    let log = shop.s.cut_log();
    for o in offers {
        let e = log.get(&o.entry).unwrap();
        assert_eq!((&o.name, &o.date), (&e.document, &e.date));
        assert_eq!((o.end, o.usable), (JobEnd::Done, Ok(())));
    }
}

/// Files, the simulator and jobs from before 0.6.0 are not offered; a job
/// that was saved as a file is once the person rated it.
#[test]
fn only_what_a_plotter_cut() {
    let (mut shop, _) = shop();
    let job = frozen(&shop.s);
    let to = shop.d.out.path().join("fox.gpgl");
    let session = Mutex::new(shop.s);
    let saved = save_file::save(&session, &job, &to, Taken::NextFree, Origin::User);
    let saved = saved.unwrap().entry_id.unwrap();
    shop.s = session.into_inner().unwrap();
    assert_eq!(offered(&shop.s), [] as [String; 0]);
    rate_all(&mut shop.s, &saved, true, "").unwrap();
    until("the job left no outline", || {
        offers(&shop.s).iter().any(|o| o.usable.is_ok())
    });
    assert_eq!(offered(&shop.s), [saved]);

    // As 0.5.0 wrote it.
    let id = cut(&mut shop.s);
    let log = shop.d.config.path().join(cutlog::FILE);
    let text = std::fs::read_to_string(&log).unwrap();
    std::fs::write(&log, text.replace(",\"reached\":true", "")).unwrap();
    assert!(!offered(&shop.s).contains(&id));

    let d = dirs();
    let (mut s, _) = workshop(&d);
    let refused = |s: &Session| Look::of(s).err().unwrap();
    assert_eq!(refused(&s), earlier::ONLY_A_PLOTTER);
    let simulator = s.profiles.plotters().into_iter().find(|p| p.simulator);
    let to = json!({ "id": simulator.unwrap().id });
    run(&mut s, "job.set_plotter", to);
    assert_eq!(refused(&s), earlier::ONLY_A_PLOTTER);
    let session = Mutex::new(s);
    assert_eq!(earlier::offers(&session), []);
    assert_eq!(earlier::ghosts(&session), Ghosts::default());
}

#[test]
fn ticks_come_back_with_the_material() {
    let (mut shop, _) = shop();
    let vinyl = cut(&mut shop.s);
    on(&mut shop.s);
    tick(&mut shop.s, &[&vinyl]);
    let with_ticks = (now(&shop.s), ghosts(&shop.s));
    assert_eq!(with_ticks.1.boxes.len(), 1);
    set_material(&mut shop, PAPER);
    assert_eq!(now(&shop.s).jobs, [] as [String; 0]);
    assert_eq!(ghosts(&shop.s), Ghosts::default());
    shop.run("job.set_media", json!({ "id": LONG_MAT }));
    assert_eq!(now(&shop.s).jobs, [] as [String; 0]);
    shop.run("job.set_media", json!({ "id": MAT }));
    set_material(&mut shop, VINYL);
    assert_eq!((now(&shop.s), ghosts(&shop.s)), with_ticks);
}

#[test]
fn a_job_cut_meanwhile_is_ticked() {
    let (mut shop, ends) = shop();
    cut(&mut shop.s);
    assert_eq!(now(&shop.s).jobs, [] as [String; 0]);
    on(&mut shop.s);
    let done = cut(&mut shop.s);
    // It may have cut some of it.
    ends.next([Err(TransportError::Stopped)]);
    let stopped = cut(&mut shop.s);
    ends.next([Err(TransportError::Refused("Load the material.".into()))]);
    cut(&mut shop.s);
    assert_eq!(now(&shop.s).jobs, [done.clone(), stopped.clone()]);
    // On a sheet of its own.
    set_material(&mut shop, PAPER);
    let paper = cut(&mut shop.s);
    assert_eq!(now(&shop.s).jobs, [paper]);
    set_material(&mut shop, VINYL);
    assert_eq!(now(&shop.s).jobs, [done.clone(), stopped.clone()]);

    // A job of the cut list.
    let sheet = shop.join(&[shop.pick("Rocket", 3)], PLAIN);
    let designs = (sheet.placed.iter())
        .map(|(row, count)| CutDesign {
            entry: match row {
                Row::Entry(id) => Some(id.0.clone()),
                Row::Recent(_) => None,
            },
            name: "Rocket".into(),
            count: *count,
        })
        .collect();
    let session = Mutex::new(shop.s);
    let id = send::queue(
        &session,
        &sheet,
        designs,
        &shop.kitchen,
        Origin::User,
        |_| Ok(()),
    )
    .unwrap();
    let mut s = session.into_inner().unwrap();
    let joined = finished(&s, id).entry_id;
    s.follow_tools();
    assert_eq!(now(&s).jobs, [done, stopped, joined.clone()]);
    tick(&mut s, &[&joined]);
    assert_eq!(ghosts(&s).boxes.len(), 3, "one for each piece");
}

#[test]
fn new_sheet_clears() {
    let (mut shop, _) = shop();
    on(&mut shop.s);
    let key = key(&shop.s);
    earlier::set_distance(&mut shop.s, &key, 12.5).unwrap();
    cut(&mut shop.s);
    set_material(&mut shop, PAPER);
    let paper = cut(&mut shop.s);
    earlier::new_sheet(&mut shop.s, &key).unwrap();
    assert_eq!(now(&shop.s).jobs, [paper]);
    set_material(&mut shop, VINYL);
    let sheet = now(&shop.s);
    assert!(sheet.on && sheet.jobs.is_empty());
    assert_eq!(sheet.distance_mm, 12.5);
    assert_eq!(ghosts(&shop.s), Ghosts::default());
    // The jobs can still be picked.
    assert_eq!(offered(&shop.s).len(), 1);
}

#[test]
fn kept_after_a_restart() {
    let (mut shop, _) = shop();
    on(&mut shop.s);
    let key = key(&shop.s);
    earlier::set_distance(&mut shop.s, &key, 7.5).unwrap();
    let id = cut(&mut shop.s);
    let again = window(&shop);
    let sheet = now(&again);
    assert_eq!((sheet.on, sheet.distance_mm), (true, 7.5));
    assert_eq!(sheet.jobs, [id]);
    assert_eq!(ghosts(&again), ghosts(&shop.s));
    // Off, without ticks and with the usual distance: nothing to keep.
    earlier::new_sheet(&mut shop.s, &key).unwrap();
    earlier::set_distance(&mut shop.s, &key, 5.0).unwrap();
    earlier::set(&mut shop.s, &key, false).unwrap();
    assert!(!machines_text(&shop.d).contains("earlier"));
}

#[test]
fn a_distance_out_of_range_is_refused() {
    let (mut shop, _) = shop();
    let key = key(&shop.s);
    for mm in [-0.1, 100.1, f64::NAN] {
        assert!(earlier::set_distance(&mut shop.s, &key, mm).is_err());
    }
    for mm in [0.0, 100.0] {
        earlier::set_distance(&mut shop.s, &key, mm).unwrap();
        assert_eq!(now(&shop.s).distance_mm, mm);
        // Somebody wrote another one into the file.
        let odd = format!("distance_mm = {mm:.1}");
        let text = machines_text(&shop.d);
        assert!(text.contains(&odd), "{text}");
        for value in ["nan", "-3", "1e9"] {
            let text = text.replace(&odd, &format!("distance_mm = {value}"));
            let all: Machines = toml::from_str(&text).unwrap();
            let m = all.get(&key.machine).unwrap();
            assert_eq!(m.remembered.earlier.distance_mm, None, "{value}");
        }
    }
}

#[test]
fn a_change_that_cannot_be_saved_is_not_made() {
    let (mut shop, _) = shop();
    let key = key(&shop.s);
    let file = shop.d.config.path().join(machines::FILE_NAME);
    std::fs::write(&file, "machine = 3").unwrap();
    let why = earlier::set(&mut shop.s, &key, true).unwrap_err();
    assert!(
        why.starts_with("The machines could not be saved: "),
        "{why}"
    );
    assert!(!now(&shop.s).on);
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "machine = 3");
    // The machine was removed in another window.
    std::fs::write(&file, "machine = []").unwrap();
    assert!(earlier::set(&mut shop.s, &key, true).is_err());
}

/// The shape 0.5.0 wrote.
#[test]
fn machines_of_0_5_0_load() {
    let d = dirs();
    let old = r#"[[machine]]
id = "m-1"
name = "Kitchen"
profile_id = "silhouette-cameo-2"
tools = []

[machine.remembered]
last_used = "2026-12-20T11:00:00Z"
mat_id = "mat-12x12"
material_id = "adhesive-vinyl-permanent"
tool = "blade"
blade = "3"
tool_at = "2026-12-20T10:00:00Z"
pen = "t-2"

[machine.remembered.gone]
id = "t-1"
name = "Fine"
"#;
    let file = d.config.path().join(machines::FILE_NAME);
    std::fs::write(&file, old).unwrap();
    let all = Machines::read(d.config.path()).unwrap();
    let r = &all.list[0].remembered;
    assert_eq!(r.earlier, earlier::Earlier::default());
    assert_eq!(
        (r.blade.as_deref(), r.pen.as_deref()),
        (Some("3"), Some("t-2"))
    );
    assert_eq!(r.gone.as_ref().unwrap().name.as_deref(), Some("Fine"));
    all.save(d.config.path()).unwrap();
    assert!(!machines_text(&d).contains("earlier"));

    let profiles = ProfileStore::load(d.config.path()).unwrap();
    let config = d.config.path().to_path_buf();
    let mut s = Session::new(profiles, Preferences::default(), false, config);
    run(&mut s, "job.set_plotter", json!({ "id": CAMEO }));
    run(&mut s, "job.set_media", json!({ "id": MAT }));
    assert!(!now(&s).on);
    on(&mut s);
    let back = Machines::read(d.config.path()).unwrap();
    let r = &back.list[0].remembered;
    assert!(r.earlier.on);
    assert_eq!(r.gone, all.list[0].remembered.gone);
}

#[test]
fn on_a_roll_it_is_off() {
    let (mut shop, _) = shop();
    on(&mut shop.s);
    let id = cut(&mut shop.s);
    shop.run("job.set_media", json!({ "id": ROLL }));
    assert_eq!(earlier::key(&shop.s).unwrap_err(), earlier::ON_A_ROLL);
    assert_eq!(Look::of(&shop.s).err().as_deref(), Some(earlier::ON_A_ROLL));
    let on_the_roll = cut(&mut shop.s);
    let session = Mutex::new(shop.s);
    assert_eq!(earlier::ghosts(&session), Ghosts::default());
    assert_eq!(earlier::offers(&session), []);
    // Back on the mat it is as it was.
    shop.s = session.into_inner().unwrap();
    shop.run("job.set_media", json!({ "id": MAT }));
    assert_eq!(now(&shop.s).jobs, [id]);
    assert!(!offered(&shop.s).contains(&on_the_roll));
    assert!(now(&shop.s).on, "the roll does not switch it off");
    assert!(!machines_text(&shop.d).contains(&on_the_roll));
}

// -------------------------------------------------------------- where they cut

#[test]
fn a_missing_outline_is_named() {
    let (mut shop, _) = shop();
    let ids: Vec<String> = (0..5).map(|_| cut(&mut shop.s)).collect();
    on(&mut shop.s);
    tick(&mut shop.s, &ids.iter().collect::<Vec<_>>());
    let config = shop.d.config.path().to_path_buf();
    let file = |i: usize| outlines::path(&config, &ids[i]).unwrap();
    std::fs::remove_file(file(0)).unwrap();
    std::fs::write(file(1), b"mine").unwrap();
    // That of another job.
    std::fs::copy(file(4), file(2)).unwrap();
    shop.s.remove_cut_entries(&ids[3..4]).unwrap();

    let name = shop.s.cut_log().get(&ids[0]).unwrap().document.clone();
    let none = "FlatCraft has no outline of it.";
    let damaged = "The file with its outline is damaged.";
    let deleted = "It was deleted from the journal, and its outline with it.";
    let g = ghosts(&shop.s);
    assert_eq!(
        g.missing,
        [none, damaged, damaged, deleted].map(|why| format!("{name}: {why}"))
    );
    assert_eq!(boxes(&g), [[30.0, 40.0, 50.0, 50.0]], "the last one works");

    // Not one is left out, but for the deleted one.
    let offers = offers(&shop.s);
    let said: Vec<(&String, Option<&str>)> = (offers.iter())
        .map(|o| (&o.id, o.usable.as_ref().err().map(String::as_str)))
        .collect();
    assert_eq!(
        said,
        [
            (&ids[4], None),
            (&ids[2], Some(damaged)),
            (&ids[1], Some(damaged)),
            (&ids[0], Some(none)),
        ]
    );
    // A job nobody knows any more.
    tick(&mut shop.s, &[&"never-0".to_string()]);
    assert_eq!(ghosts(&shop.s).missing, [format!("An earlier job: {none}")]);
}

#[test]
fn mirrored_jobs_lie_as_cut() {
    for (how, wide, small) in [
        ("off", 30.0_f64, 60.0),
        // Across the middle of both, at 50.
        ("layout", 50.0, 30.0),
    ] {
        let mut shop = Shop::new(MAT);
        shop.s.use_transports(Box::new(Ends::default()));
        values(&mut shop, 1);
        shop.rect("wide", [30.0, 40.0, 20.0, 10.0]);
        shop.rect("small", [60.0, 40.0, 10.0, 10.0]);
        shop.run("job.set_mirror", json!({ "mirror": how }));
        on(&mut shop.s);
        cut(&mut shop.s);
        let mut want: [[f64; 4]; 2] = [
            [wide, 40.0, wide + 20.0, 50.0],
            [small, 40.0, small + 10.0, 50.0],
        ];
        want.sort_by(|a, b| a[0].total_cmp(&b[0]));
        let g = ghosts(&shop.s);
        assert_eq!(boxes(&g), want, "{how}");
        assert_eq!(g.rings.len(), 2);
        assert!(g.rings.iter().all(|r| r.first() == r.last()));
        // Without the mirror now: what is cut stays where it is.
        shop.run("job.set_mirror", json!({ "mirror": "off" }));
        assert_eq!(ghosts(&shop.s), g);
    }
}

#[test]
fn the_same_place_twice() {
    let (mut shop, _) = shop();
    on(&mut shop.s);
    let first = cut(&mut shop.s);
    let once = ghosts(&shop.s);
    let second = cut(&mut shop.s);
    assert_eq!(now(&shop.s).jobs, [first.clone(), second.clone()]);
    assert_eq!(ghosts(&shop.s), once);
    assert_eq!(once.boxes.len(), 1);
    // Ticked twice.
    tick(&mut shop.s, &[&second, &first, &second]);
    assert_eq!(now(&shop.s).jobs, [second, first]);
}

/// What lies in a hole needs no room of its own, and a weeding line has one
/// apart from the design.
#[test]
fn a_box_for_each_piece() {
    let (mut shop, _) = shop();
    shop.rect("in it", [35.0, 42.0, 5.0, 5.0]);
    shop.rect("beside", [80.0, 40.0, 10.0, 10.0]);
    on(&mut shop.s);
    cut(&mut shop.s);
    let two = [[30.0, 40.0, 50.0, 50.0], [80.0, 40.0, 90.0, 50.0]];
    let g = ghosts(&shop.s);
    assert_eq!(boxes(&g), two);
    assert_eq!(g.rings.len(), 3, "all are drawn");

    let key = key(&shop.s);
    earlier::new_sheet(&mut shop.s, &key).unwrap();
    shop.weed(json!({ "box": true, "margin_mm": 4.0, "lines": "off" }));
    cut(&mut shop.s);
    assert_eq!(boxes(&ghosts(&shop.s)), [[26.0, 36.0, 94.0, 54.0]]);
}

#[test]
fn a_stopped_job_keeps_its_whole_outline_free() {
    let (mut shop, ends) = shop();
    let step = shop.run("steps.add", json!({}))["id"].as_u64().unwrap();
    values(&mut shop, step);
    let top = shop.rect("top", [80.0, 40.0, 10.0, 10.0]);
    shop.run("object.set_step", json!({ "ids": [top], "step": step }));
    on(&mut shop.s);
    ends.next([Err(TransportError::Stopped)]);
    cut(&mut shop.s);
    assert_eq!(offers(&shop.s)[0].end, JobEnd::Stopped);
    assert_eq!(
        ghosts(&shop.s).boxes.len(),
        2,
        "the step that never ran too"
    );
}

/// Adds a step on a sheet of its own with one rectangle at `x`.
pub(crate) fn next_sheet(shop: &mut Shop, material: &str, x: f64) {
    let steps = &shop.s.doc().document.job.steps;
    let last = u64::from(steps.last().unwrap().id.0);
    shop.run(
        "steps.set",
        json!({ "id": last, "mat_stays_loaded": false }),
    );
    let id = shop.run("steps.add", json!({ "after": last }))["id"].as_u64();
    let id = id.unwrap();
    shop.run("steps.set", json!({ "id": id, "material_id": material }));
    values(shop, id);
    let r = shop.rect("r", [x, 40.0, 10.0, 10.0]);
    shop.run("object.set_step", json!({ "ids": [r], "step": id }));
}

pub(crate) fn active(shop: &mut Shop, step: u32) {
    shop.s.doc_mut().document.step_view.active = StepId(step);
}

pub(crate) fn colour(shop: &mut Shop, step: u32, colour: Option<&str>) {
    let what = json!({ "id": step, "material_colour": colour });
    shop.run("steps.set", what);
}

pub(crate) const RED: &str = "#D62828";
pub(crate) const BLUE: &str = "#1D4ED8";
const GREEN: &str = "#2F9E44";

#[test]
fn each_colour_is_a_sheet_of_its_own() {
    let (mut shop, _) = shop();
    // Before any colour was set.
    let plain = cut(&mut shop.s);
    colour(&mut shop, 1, Some(RED));
    assert_eq!(offered(&shop.s), std::slice::from_ref(&plain));
    on(&mut shop.s);
    next_sheet(&mut shop, VINYL, 80.0);
    colour(&mut shop, 2, Some(BLUE));
    // Switched on once, each step has its ticks.
    let both = cut(&mut shop.s);
    let each = [1, 2].map(|n| format!("{both}#{n}"));
    let (left, right) = ([30.0, 40.0, 50.0, 50.0], [80.0, 40.0, 90.0, 50.0]);
    for (step, place) in [(1, left), (2, right)] {
        active(&mut shop, step);
        let own = &each[step as usize - 1];
        assert!(now(&shop.s).on);
        assert_eq!(offered(&shop.s), [own.clone(), plain.clone()]);
        assert_eq!(now(&shop.s).jobs, std::slice::from_ref(own));
        assert_eq!(boxes(&ghosts(&shop.s)), [place]);
    }
    let blue = (now(&shop.s), ghosts(&shop.s));
    // No colour may be any colour.
    colour(&mut shop, 2, None);
    assert_eq!(now(&shop.s).jobs, each);
    assert_eq!(boxes(&ghosts(&shop.s)), [left, right]);
    let [one, two] = each;
    assert_eq!(offered(&shop.s), [one, two, plain.clone()]);
    colour(&mut shop, 2, Some("#FFD400"));
    assert_eq!(now(&shop.s).jobs, [] as [String; 0]);
    assert_eq!(offered(&shop.s), [plain]);
    // One that nobody would tell from the blue one.
    colour(&mut shop, 2, Some("#1D4FD8"));
    assert_eq!((now(&shop.s), ghosts(&shop.s)), blue);
    let key = key(&shop.s);
    earlier::set_distance(&mut shop.s, &key, 9.0).unwrap();
    colour(&mut shop, 2, Some(BLUE));
    assert_eq!(now(&shop.s).distance_mm, 9.0);
}

/// The switch and the distance are those of the machine, the ticks those of
/// the sheet.
#[test]
fn one_switch_for_a_machine() {
    let (mut shop, _) = shop();
    colour(&mut shop, 1, Some(RED));
    on(&mut shop.s);
    let red = key(&shop.s);
    earlier::set_distance(&mut shop.s, &red, 8.0).unwrap();
    let on_red = cut(&mut shop.s);
    let here = |s: &Session| {
        let sheet = now(s);
        (sheet.on, sheet.distance_mm, sheet.jobs)
    };
    colour(&mut shop, 1, Some(BLUE));
    assert_eq!(here(&shop.s), (true, 8.0, vec![]));
    let on_blue = cut(&mut shop.s);
    assert_eq!(here(&shop.s), (true, 8.0, vec![on_blue.clone()]));
    set_material(&mut shop, PAPER);
    assert_eq!(here(&shop.s), (true, 8.0, vec![]));
    set_material(&mut shop, VINYL);
    shop.run("job.set_media", json!({ "id": LONG_MAT }));
    assert_eq!(here(&shop.s), (true, 8.0, vec![]));
    // Off here is off there, and the ticks stay.
    let long = key(&shop.s);
    earlier::set(&mut shop.s, &long, false).unwrap();
    earlier::set_distance(&mut shop.s, &long, 2.0).unwrap();
    shop.run("job.set_media", json!({ "id": MAT }));
    colour(&mut shop, 1, Some(RED));
    assert_eq!(here(&shop.s), (false, 2.0, vec![on_red]));
    colour(&mut shop, 1, Some(BLUE));
    assert_eq!(here(&shop.s), (false, 2.0, vec![on_blue.clone()]));
    earlier::set(&mut shop.s, &long, true).unwrap();
    earlier::new_sheet(&mut shop.s, &red).unwrap();
    assert_eq!(here(&shop.s), (true, 2.0, vec![on_blue]));

    // Another plotter.
    let mut all = shop.s.machines.clone();
    let mut cellar = all.get(&shop.kitchen).unwrap().clone();
    cellar.id = MachineId("m-cellar".into());
    cellar.name = "Cellar".into();
    cellar.remembered = Default::default();
    all.list.push(cellar.clone());
    all.save(shop.d.config.path()).unwrap();
    shop.s.take_machines(all);
    let doc = shop.s.doc().id();
    shop.s.pick_machine(doc, Some(cellar.id));
    assert_eq!(here(&shop.s), (false, 5.0, vec![]));
    cut(&mut shop.s);
    assert_eq!(here(&shop.s), (false, 5.0, vec![]));
    shop.s.pick_machine(doc, Some(shop.kitchen.clone()));
    assert!(now(&shop.s).on);
}

/// A sheet nobody opened yet begins with what may lie on it.
#[test]
fn a_job_without_a_colour_is_ticked_for_colours_to_come() {
    let (mut shop, _) = shop();
    on(&mut shop.s);
    let plain = cut(&mut shop.s);
    colour(&mut shop, 1, Some(RED));
    assert_eq!(now(&shop.s).jobs, [plain.as_str()]);
    let red = cut(&mut shop.s);
    assert_eq!(now(&shop.s).jobs, [plain.as_str(), red.as_str()]);
    colour(&mut shop, 1, Some(BLUE));
    assert_eq!(now(&shop.s).jobs, [plain.as_str()], "not the red one");
    // A new blue sheet has none, though the one without a colour does.
    let blue = key(&shop.s);
    earlier::new_sheet(&mut shop.s, &blue).unwrap();
    assert_eq!(now(&shop.s).jobs, [] as [String; 0]);
    colour(&mut shop, 1, None);
    assert_eq!(now(&shop.s).jobs, [plain, red]);
    // What is off that sheet is for no colour to come.
    let none = key(&shop.s);
    earlier::new_sheet(&mut shop.s, &none).unwrap();
    assert_eq!(now(&shop.s).jobs, [] as [String; 0]);
    colour(&mut shop, 1, Some("#FFD400"));
    assert_eq!(now(&shop.s).jobs, [] as [String; 0]);
}

/// The colour of a pen says nothing about the sheet it draws on.
#[test]
fn a_pen_draws_on_the_sheet_of_the_blade() {
    let (mut shop, _) = shop();
    colour(&mut shop, 1, Some(RED));
    let what = json!({ "tool": "pen", "after": 1 });
    let pen = shop.run("steps.add", what)["id"].as_u64().unwrap() as u32;
    let r = shop.rect("drawn", [80.0, 40.0, 10.0, 10.0]);
    shop.run("object.set_step", json!({ "ids": [r], "step": pen }));
    shop.run("steps.set", json!({ "id": pen, "material_id": VINYL }));
    colour(&mut shop, pen, Some("#000000"));
    active(&mut shop, 1);
    on(&mut shop.s);
    let id = cut(&mut shop.s);
    for step in [1, pen] {
        active(&mut shop, step);
        assert_eq!(now(&shop.s).jobs, std::slice::from_ref(&id), "{step}");
        assert_eq!(ghosts(&shop.s).boxes.len(), 2);
    }
}

/// Adds a step after the last one on the same sheet, as "Add step" does, with
/// one rectangle at `x`; the id of the step.
fn same_sheet(shop: &mut Shop, x: f64) -> u32 {
    let steps = &shop.s.doc().document.job.steps;
    let last = u64::from(steps.last().unwrap().id.0);
    let id = shop.run("steps.add", json!({ "after": last }))["id"].as_u64();
    let id = id.unwrap();
    values(shop, id);
    let r = shop.rect("r", [x, 40.0, 10.0, 10.0]);
    shop.run("object.set_step", json!({ "ids": [r], "step": id }));
    let step = shop.s.doc().document.job.step(StepId(id as u32)).unwrap();
    assert!(step.mat_stays_loaded && step.material_colour.is_none());
    id as u32
}

/// "Add step" copies the material without its colour.
#[test]
fn an_added_step_is_on_the_sheet_of_the_first() {
    let (mut shop, _) = shop();
    colour(&mut shop, 1, Some(RED));
    let added = same_sheet(&mut shop, 80.0);
    active(&mut shop, 1);
    on(&mut shop.s);
    let id = cut(&mut shop.s);
    let place = |x: f64, w: f64| [x, 40.0, x + w, 50.0];
    let (first, second, third) = (place(30.0, 20.0), place(80.0, 10.0), place(120.0, 10.0));
    for step in [1, added] {
        active(&mut shop, step);
        assert_eq!(key(&shop.s).colour, Some([0xD6, 0x28, 0x28]), "{step}");
        assert!(now(&shop.s).on);
        assert_eq!(now(&shop.s).jobs, [id.as_str()]);
        assert_eq!(offered(&shop.s), [id.as_str()]);
        assert_eq!(boxes(&ghosts(&shop.s)), [first, second]);
    }
    // Between two colours it may be on either.
    let blue = same_sheet(&mut shop, 120.0);
    colour(&mut shop, blue, Some(BLUE));
    active(&mut shop, blue);
    on(&mut shop.s);
    let both = cut(&mut shop.s);
    for (step, places) in [(1, [first, second]), (blue, [second, third])] {
        active(&mut shop, step);
        assert!(now(&shop.s).jobs.contains(&both), "{step}");
        let of_it = Look::of(&shop.s).unwrap();
        let of_it = of_it.ghosts_of(std::slice::from_ref(&both));
        assert_eq!(boxes(&of_it), places, "{step}");
    }
    // Without a colour the design may be for any of them.
    active(&mut shop, 1);
    colour(&mut shop, 1, None);
    colour(&mut shop, blue, None);
    assert_eq!(offered(&shop.s), [both.clone(), id]);
    // Without its outline nobody knows which steps shared a sheet.
    std::fs::remove_file(outlines::path(shop.d.config.path(), &both).unwrap()).unwrap();
    for c in [None, Some(RED), Some(BLUE)] {
        colour(&mut shop, 1, c);
        assert!(offered(&shop.s).contains(&both), "{c:?}");
    }
}

fn show(shop: &mut Shop, object: u64, visible: bool) {
    let what = json!({ "ids": [object], "visible": visible });
    shop.run("object.set_visible", what);
}

/// A pen drew on a sheet, and the job does not say on which.
#[test]
fn a_pen_alone_may_have_drawn_on_any_colour() {
    let (mut shop, _) = shop();
    let fox = shop.s.doc().document.objects[0].id.0;
    let what = json!({ "tool": "pen", "after": 1 });
    let pen = shop.run("steps.add", what)["id"].as_u64().unwrap();
    let r = shop.rect("drawn", [80.0, 40.0, 10.0, 10.0]);
    shop.run("object.set_step", json!({ "ids": [r], "step": pen }));
    shop.run("steps.set", json!({ "id": pen, "material_id": VINYL }));
    active(&mut shop, 1);
    let colours = [None, Some(RED), Some(BLUE)];
    for c in colours {
        colour(&mut shop, 1, c);
        on(&mut shop.s);
    }
    show(&mut shop, fox, false);
    let id = cut(&mut shop.s);
    assert_eq!(shop.s.cut_log().get(&id).unwrap().steps.len(), 1);
    show(&mut shop, fox, true);
    for c in colours {
        colour(&mut shop, 1, c);
        assert_eq!(now(&shop.s).jobs, [id.as_str()], "{c:?}");
        assert_eq!(offered(&shop.s), [id.as_str()], "{c:?}");
        assert_eq!(boxes(&ghosts(&shop.s)), [[80.0, 40.0, 90.0, 50.0]]);
    }
    // Of the material it is known.
    set_material(&mut shop, PAPER);
    assert_eq!(offered(&shop.s), [] as [String; 0]);
}

/// "Send selected only" of an added step: the job does not say that the sheet
/// was red.
#[test]
fn a_step_without_a_colour_sent_alone_is_on_the_red_sheet() {
    let (mut shop, _) = shop();
    let fox = shop.s.doc().document.objects[0].id.0;
    colour(&mut shop, 1, Some(RED));
    let added = same_sheet(&mut shop, 80.0);
    active(&mut shop, added);
    on(&mut shop.s);
    show(&mut shop, fox, false);
    let id = cut(&mut shop.s);
    show(&mut shop, fox, true);
    assert_eq!(key(&shop.s).colour, Some([0xD6, 0x28, 0x28]));
    assert_eq!(now(&shop.s).jobs, [id.as_str()]);
    assert_eq!(offered(&shop.s), [id.as_str()]);
    assert_eq!(boxes(&ghosts(&shop.s)), [[80.0, 40.0, 90.0, 50.0]]);
}

#[test]
fn a_design_with_only_a_pen_sees_the_red_sheet() {
    let (mut shop, _) = shop();
    colour(&mut shop, 1, Some(RED));
    on(&mut shop.s);
    let red = cut(&mut shop.s);
    shop.run("steps.set", json!({ "id": 1, "tool": "pen" }));
    colour(&mut shop, 1, Some("#000000"));
    assert_eq!(key(&shop.s).colour, None);
    assert_eq!(offered(&shop.s), [red.as_str()]);
    on(&mut shop.s);
    tick(&mut shop.s, &[&red]);
    assert_eq!(boxes(&ghosts(&shop.s)), [[30.0, 40.0, 50.0, 50.0]]);
    let drawn = cut(&mut shop.s);
    let both = [red, drawn];
    assert_eq!(now(&shop.s).jobs, both);
    shop.run("steps.set", json!({ "id": 1, "tool": "blade" }));
    colour(&mut shop, 1, Some(RED));
    assert_eq!(now(&shop.s).jobs, both);
}

/// The clearing goes by the loads of the job there too: only two that may be
/// told to be of one colour are a new sheet.
#[test]
fn a_design_without_a_colour_sees_every_colour() {
    let of = |colours: &[Option<&str>]| {
        let (mut shop, _) = shop();
        on(&mut shop.s);
        let before = cut(&mut shop.s);
        colour(&mut shop, 1, colours[0]);
        for (i, c) in colours.iter().enumerate().skip(1) {
            next_sheet(&mut shop, VINYL, 60.0 + 20.0 * i as f64);
            colour(&mut shop, i as u32 + 1, *c);
        }
        let id = cut(&mut shop.s);
        active(&mut shop, 1);
        colour(&mut shop, 1, None);
        assert!(now(&shop.s).on);
        let jobs = now(&shop.s).jobs;
        assert!(jobs.iter().all(|j| offered(&shop.s).contains(j)));
        // The first sheet of the job is cut where the job before was.
        let places = jobs.len() - usize::from(jobs.contains(&before));
        assert_eq!(ghosts(&shop.s).boxes.len(), places);
        let short = |j: String| j.replace(&before, "before").replace(&id, "job");
        jobs.into_iter().map(short).collect::<Vec<_>>()
    };
    let (red, blue) = (Some(RED), Some(BLUE));
    assert_eq!(of(&[red]).len(), 2);
    assert_eq!(of(&[None, None]), ["job#2"]);
    assert_eq!(of(&[red, red]), ["job#2"]);
    let all = ["before", "job#1", "job#2", "job#3"];
    assert_eq!(of(&[red, blue, red]), all);
    assert_eq!(of(&[red, None, red]), all);
}

/// Two sheets without a colour may both be the red one, and need not be.
#[test]
fn sheets_without_a_colour_take_no_tick_from_the_red_one() {
    let (mut shop, _) = shop();
    colour(&mut shop, 1, Some(RED));
    on(&mut shop.s);
    let before = cut(&mut shop.s);
    colour(&mut shop, 1, None);
    next_sheet(&mut shop, VINYL, 80.0);
    active(&mut shop, 1);
    let id = cut(&mut shop.s);
    colour(&mut shop, 1, Some(RED));
    let (one, two) = (format!("{id}#1"), format!("{id}#2"));
    assert_eq!(now(&shop.s).jobs, [before, one, two]);
}

/// The job leaves out a step whose objects are all hidden, and takes its mat
/// out with it.
#[test]
fn a_hidden_step_takes_no_mat_out() {
    let (mut shop, _) = shop();
    colour(&mut shop, 1, None);
    let hidden = same_sheet(&mut shop, 80.0);
    let object = shop.s.doc().document.objects.last().unwrap().id.0;
    let red = same_sheet(&mut shop, 120.0);
    colour(&mut shop, red, Some(RED));
    let what = json!({ "id": hidden, "mat_stays_loaded": false });
    shop.run("steps.set", what);
    active(&mut shop, 1);
    assert_eq!(key(&shop.s).colour, None);
    show(&mut shop, object, false);
    assert_eq!(key(&shop.s).colour, Some([0xD6, 0x28, 0x28]));
}

/// Cuts red, then a sheet of vinyl in each of `colours`, with red switched on
/// and one job ticked before: that one, the job, and what is ticked.
fn sheets_after_red(colours: &[&str]) -> (String, String, Vec<String>) {
    let (mut shop, _) = shop();
    colour(&mut shop, 1, Some(RED));
    active(&mut shop, 1);
    on(&mut shop.s);
    let before = cut(&mut shop.s);
    for (i, c) in colours.iter().enumerate() {
        next_sheet(&mut shop, VINYL, 60.0 + 20.0 * i as f64);
        colour(&mut shop, i as u32 + 2, Some(c));
    }
    active(&mut shop, 1);
    let id = cut(&mut shop.s);
    assert_eq!(ghosts(&shop.s).boxes.len(), now(&shop.s).jobs.len());
    let jobs = now(&shop.s).jobs;
    (before, id, jobs)
}

/// The same colour twice in a row is a new sheet; with another one between
/// them the first sheet came back.
#[test]
fn a_sheet_that_comes_back_keeps_its_ticks() {
    let (_, id, jobs) = sheets_after_red(&[RED]);
    assert_eq!(jobs, [format!("{id}#2")]);
    let (_, id, jobs) = sheets_after_red(&[RED, BLUE, RED]);
    assert_eq!(jobs, [format!("{id}#2"), format!("{id}#4")]);
    let (_, id, jobs) = sheets_after_red(&[BLUE, RED, RED]);
    assert_eq!(jobs, [format!("{id}#4")]);
}

#[test]
fn red_blue_red_is_one_red_sheet() {
    let (mut shop, _) = shop();
    colour(&mut shop, 1, Some(RED));
    on(&mut shop.s);
    shop.run("steps.set", json!({ "id": 1, "mat_stays_loaded": true }));
    let before = cut(&mut shop.s);
    // An added step has the colour of its sheet here too.
    let added = same_sheet(&mut shop, 60.0);
    next_sheet(&mut shop, VINYL, 80.0);
    colour(&mut shop, added + 1, Some(BLUE));
    next_sheet(&mut shop, VINYL, 100.0);
    colour(&mut shop, added + 2, Some(RED));
    active(&mut shop, 1);
    let id = cut(&mut shop.s);
    let (one, three) = (format!("{id}#1"), format!("{id}#3"));
    assert_eq!(now(&shop.s).jobs, [before, one.clone(), three.clone()]);
    assert_eq!(offered(&shop.s)[..2], [one, three]);
    let first = [30.0, 40.0, 50.0, 50.0];
    let (added, last) = ([60.0, 40.0, 70.0, 50.0], [100.0, 40.0, 110.0, 50.0]);
    assert_eq!(boxes(&ghosts(&shop.s)), [first, added, last]);
}

/// A sheet nobody knows the colour of takes no tick away.
#[test]
fn a_pen_alone_is_no_new_sheet() {
    let (mut shop, _) = shop();
    colour(&mut shop, 1, Some(RED));
    active(&mut shop, 1);
    on(&mut shop.s);
    let before = cut(&mut shop.s);
    next_sheet(&mut shop, VINYL, 80.0);
    let what = json!({ "id": 2, "tool": "pen" });
    shop.run("steps.set", what);
    active(&mut shop, 1);
    let id = cut(&mut shop.s);
    let (one, two) = (format!("{id}#1"), format!("{id}#2"));
    assert_eq!(now(&shop.s).jobs, [before, one, two]);
}

#[test]
fn a_ticked_job_from_an_archive_is_offered() {
    let (mut shop, _) = shop();
    colour(&mut shop, 1, Some(RED));
    on(&mut shop.s);
    let old = cut(&mut shop.s);
    let entry = shop.s.cut_log().get(&old).unwrap().clone();
    let config = shop.d.config.path().to_path_buf();
    let archive = cutlog::archive_path(&config, 2026);
    std::fs::create_dir_all(archive.parent().unwrap()).unwrap();
    std::fs::rename(config.join(cutlog::FILE), &archive).unwrap();
    let new = cut(&mut shop.s);
    let all = offers(&shop.s);
    let ids: Vec<&String> = all.iter().map(|o| &o.id).collect();
    assert_eq!(ids, [&new, &old]);
    assert_eq!((&all[1].name, &all[1].date), (&entry.document, &entry.date));
    assert_eq!(all[1].usable, Ok(()));
    // Nobody knows it any more, but where it cut.
    std::fs::remove_file(&archive).unwrap();
    let gone = offers(&shop.s).pop().unwrap();
    assert_eq!((&gone.id, &gone.usable), (&old, &Ok(())));
    assert_eq!((&*gone.name, &*gone.date), ("An earlier job", ""));
    std::fs::remove_file(outlines::path(&config, &old).unwrap()).unwrap();
    assert!(offers(&shop.s).pop().unwrap().usable.is_err());
    tick(&mut shop.s, &[&new]);
    assert_eq!(offered(&shop.s), [new]);
}

/// Three shades of red: the first looks like the second and the second like
/// the third, but the first not like the third.
fn shades() -> [String; 3] {
    let shade = |g: u8| [0xD6, g, 0x28];
    let a = shade(0x28);
    let b = (0x28..=255).map(shade).rfind(|c| colour::same(a, *c));
    let b = b.unwrap();
    let c = (b[1]..=255).map(shade).find(|c| !colour::same(a, *c));
    let c = c.unwrap();
    assert!(colour::same(b, c));
    [a, b, c].map(|c| format!("#{:02X}{:02X}{:02X}", c[0], c[1], c[2]))
}

/// The ticks are those of the remembered sheet, and a job that looks like the
/// design's own colour can be ticked too.
#[test]
fn a_shade_away_is_still_the_remembered_sheet() {
    let [a, b, c] = shades();
    let (mut shop, _) = shop();
    colour(&mut shop, 1, Some(&a));
    on(&mut shop.s);
    let own = cut(&mut shop.s);
    colour(&mut shop, 1, Some(&c));
    let other = cut(&mut shop.s);
    colour(&mut shop, 1, Some(&b));
    assert_eq!(now(&shop.s).jobs, [own.as_str()]);
    assert_eq!(offered(&shop.s), [other.as_str(), own.as_str()]);
    tick(&mut shop.s, &[&own, &other]);
    assert_eq!(ghosts(&shop.s).missing, [] as [String; 0]);
}

/// Makes a new design in a window of its own. `what` has the steps by colour,
/// with a `|` where the mat comes out and a `*` after the active step.
fn design(shop: &mut Shop, what: &str) {
    shop.s = window(shop);
    let [a, b, c] = shades();
    let loads: Vec<&str> = what.split('|').collect();
    let mut last = 0;
    let mut open = 1;
    for load in &loads {
        let steps: Vec<&str> = load.split_whitespace().collect();
        for (i, step) in steps.iter().enumerate() {
            let name = step.trim_end_matches('*');
            let id = match last {
                0 => 1,
                _ => shop.run("steps.add", json!({ "after": last }))["id"]
                    .as_u64()
                    .unwrap(),
            };
            last = id;
            let stays = i + 1 < steps.len();
            let tool = if name == "pen" { "pen" } else { "blade" };
            let set = json!({ "id": id, "tool": tool, "mat_stays_loaded": stays });
            shop.run("steps.set", set);
            shop.run("steps.set", json!({ "id": id, "material_id": VINYL }));
            if name != "pen" {
                values(shop, id);
            }
            let is = match name {
                "red" => Some(RED),
                "blue" => Some(BLUE),
                "a" => Some(a.as_str()),
                "b" => Some(b.as_str()),
                "c" => Some(c.as_str()),
                "none" | "pen" => None,
                other => panic!("{other}"),
            };
            colour(shop, id as u32, is);
            let r = shop.rect(name, [15.0 * id as f64, 40.0, 10.0, 10.0]);
            shop.run("object.set_step", json!({ "ids": [r], "step": id }));
            if step.ends_with('*') {
                open = id as u32;
            }
        }
    }
    active(shop, open);
}

/// Which sheet a cut is on, in one place. The jobs are cut one after another
/// while it is on, then a design is opened and its active step looked at.
/// `1#2` is the second sheet of the first job. Every sheet of every job is in
/// one of the last three columns, so none is left out without a word: `away`
/// is only for what surely is on another sheet.
#[test]
fn which_sheet_a_cut_is_on() {
    #[rustfmt::skip]
    let table: &[(&[&str], &str, &str, &str, &str)] = &[
        // jobs, design, ticked, offered only, away
        (&["red"], "red", "1", "", ""),
        (&["red"], "blue", "", "", "1"),
        (&["red"], "none", "1", "", ""),
        (&["red"], "pen", "1", "", ""),
        // Without a colour it may be any.
        (&["none"], "none", "1", "", ""),
        (&["none"], "red", "1", "", ""),
        (&["pen"], "red", "1", "", ""),
        (&["red", "none"], "red", "1 2", "", ""),
        (&["red", "none"], "blue", "2", "", "1"),
        // What shares a load shares the colour.
        (&["red none"], "red", "1", "", ""),
        (&["red none"], "blue", "", "", "1"),
        (&["red pen"], "blue", "", "", "1"),
        (&["red none blue"], "red", "1", "", ""),
        (&["red none blue"], "blue", "1", "", ""),
        (&["red"], "red none*", "1", "", ""),
        (&["blue"], "red none*", "", "", "1"),
        // Between two colours it may be either.
        (&["red"], "red none* blue", "1", "", ""),
        (&["blue"], "red none* blue", "1", "", ""),
        (&["red", "blue"], "red pen* blue", "1 2", "", ""),
        (&["red"], "blue none* red", "1", "", ""),
        (&["red"], "red none blue*", "", "", "1"),
        // Several loads: the same sheet back, or a new one.
        (&["red|blue"], "red", "1#1", "", "1#2"),
        (&["red|blue"], "none", "1#1 1#2", "", ""),
        (&["red|blue|red"], "red", "1#1 1#3", "", "1#2"),
        (&["red", "red|red"], "red", "2#2", "1 2#1", ""),
        (&["red", "red|red|blue|red"], "red", "2#2 2#4", "1 2#1", "2#3"),
        (&["red", "none|none"], "red", "1 2#1 2#2", "", ""),
        (&["red", "none|none"], "none", "2#2", "1 2#1", ""),
        (&["red|none"], "blue", "1#2", "", "1#1"),
        (&["red|pen|red"], "red", "1#1 1#2 1#3", "", ""),
        (&["red", "pen|pen"], "red", "1 2#1 2#2", "", ""),
        (&["red", "red none|red"], "red", "2#2", "1 2#1", ""),
        (&["red", "red none blue|blue"], "red none* blue", "1 2#1 2#2", "", ""),
        // A mat that came out elsewhere takes nothing from colours to come.
        (&["none", "blue|blue"], "red", "1", "", "2#1 2#2"),
        (&["none", "blue|blue"], "blue", "2#2", "1 2#1", ""),
        (&["none", "blue|blue"], "none", "2#2", "1 2#1", ""),
        (&["none|none"], "red", "1#1 1#2", "", ""),
        // Shades: `b` looks like both others.
        (&["a", "c"], "b", "1", "2", ""),
        (&["c", "a"], "b", "1", "2", ""),
        (&["a", "c"], "a", "1", "", "2"),
        (&["a", "c"], "a none* c", "1 2", "", ""),
        // The step may be on either of two that look the same.
        (&["c"], "b none* a", "1", "", ""),
    ];
    let mut wrong = Vec::new();
    for (jobs, look, ticked, offers, away) in table {
        let (mut shop, _) = shop();
        on(&mut shop.s);
        let mut ids = Vec::new();
        let mut every = Vec::new();
        for (i, job) in jobs.iter().enumerate() {
            design(&mut shop, job);
            ids.push(cut(&mut shop.s));
            let n = i + 1;
            match job.split('|').count() {
                1 => every.push(format!("{n}")),
                all => every.extend((1..=all).map(|sheet| format!("{n}#{sheet}"))),
            }
        }
        design(&mut shop, look);
        let short = |list: Vec<String>| {
            let one = |mut id: String| {
                for (i, entry) in ids.iter().enumerate() {
                    id = id.replace(entry, &format!("{}", i + 1));
                }
                id
            };
            let mut list: Vec<String> = list.into_iter().map(one).collect();
            list.sort();
            list
        };
        let is_ticked = short(now(&shop.s).jobs);
        let mut is_offered = short(offered(&shop.s));
        let missing = ghosts(&shop.s).missing;
        // What is ticked can be unticked.
        let open = is_ticked.iter().all(|id| is_offered.contains(id));
        is_offered.retain(|id| !is_ticked.contains(id));
        let is_away: Vec<String> = (every.into_iter())
            .filter(|id| !is_ticked.contains(id) && !is_offered.contains(id))
            .collect();
        let is = [is_ticked.join(" "), is_offered.join(" "), is_away.join(" ")];
        if is != [*ticked, *offers, *away] || !open || !missing.is_empty() {
            wrong.push(format!("{jobs:?} from {look:?}: {is:?} {open} {missing:?}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Only the person takes a job without a colour off the sheets to come.
#[test]
fn a_job_without_a_colour_stays_for_colours_to_come() {
    let (mut shop, _) = shop();
    let not = cut(&mut shop.s);
    on(&mut shop.s);
    let plain = cut(&mut shop.s);
    let none = key(&shop.s);
    design(&mut shop, "blue|blue");
    let blue = cut(&mut shop.s);
    let second = format!("{blue}#2");
    design(&mut shop, "none");
    assert_eq!(now(&shop.s).jobs, [second.as_str()]);
    // Its outline stays too, though it is ticked on no sheet.
    crowd(&shop.d, &not);
    crowd(&shop.d, &plain);
    set_material(&mut shop, PAPER);
    cut(&mut shop.s);
    let there = |id: &str| outlines::path(shop.d.config.path(), id).unwrap().exists();
    until("the oldest one stays", || !there(&not));
    assert!(there(&plain));
    // The person unticks the last one: they said nothing about the first.
    let red = SheetKey {
        colour: Some([0xD6, 0x28, 0x28]),
        ..none.clone()
    };
    pick(&mut shop.s, &none, &[]);
    assert_eq!(earlier::sheet(&shop.s, &none).jobs, [] as [String; 0]);
    assert_eq!(earlier::sheet(&shop.s, &red).jobs, [plain.as_str()]);
    // A new sheet, with nothing ticked on the old one any more.
    earlier::new_sheet(&mut shop.s, &none).unwrap();
    assert_eq!(earlier::sheet(&shop.s, &red).jobs, [] as [String; 0]);
}

#[test]
fn a_job_without_a_colour_can_be_ticked_by_hand() {
    let (mut shop, _) = shop();
    let plain = cut(&mut shop.s);
    let none = key(&shop.s);
    let blue = SheetKey {
        colour: Some([0x1D, 0x4E, 0xD8]),
        ..none.clone()
    };
    design(&mut shop, "red");
    let red = cut(&mut shop.s);
    design(&mut shop, "red none|none|red");
    let mixed = cut(&mut shop.s);
    let sheets = [1, 2, 3].map(|n| format!("{mixed}#{n}"));
    let [first, second, third] = &sheets;
    let all = [
        plain.clone(),
        red,
        first.clone(),
        second.clone(),
        third.clone(),
    ];
    pick(&mut shop.s, &none, &all);
    let there = |s: &Session| earlier::sheet(s, &blue).jobs;
    assert_eq!(there(&shop.s), [plain.as_str(), second.as_str()]);
    // Unticked by hand it is gone there too.
    pick(&mut shop.s, &none, &all[1..]);
    assert_eq!(there(&shop.s), [second.as_str()]);
}

/// What another window took off the sheet meanwhile is ticked anew here.
#[test]
fn a_tick_after_a_new_sheet_in_another_window() {
    let (mut shop, _) = shop();
    on(&mut shop.s);
    let plain = cut(&mut shop.s);
    let none = key(&shop.s);
    let red = SheetKey {
        colour: Some([0xD6, 0x28, 0x28]),
        ..none.clone()
    };
    let mut other = window(&shop);
    earlier::new_sheet(&mut other, &none).unwrap();
    assert_eq!(earlier::sheet(&other, &red).jobs, [] as [String; 0]);
    // This window did not read it yet.
    assert_eq!(now(&shop.s).jobs, [plain.as_str()]);
    tick(&mut shop.s, &[&plain]);
    assert_eq!(now(&shop.s).jobs, [plain.as_str()]);
    assert_eq!(earlier::sheet(&shop.s, &red).jobs, [plain.as_str()]);
}

/// Nobody can tick a job on a roll.
#[test]
fn a_roll_never_asks_for_a_tick() {
    let (mut shop, _) = shop();
    on(&mut shop.s);
    shop.run("job.set_media", json!({ "id": ROLL }));
    let file = shop.d.config.path().join(machines::FILE_NAME);
    shop.s.use_transports(Box::new(Breaks(file)));
    let view = finished(&shop.s, shop.s.jobs.submit(frozen(&shop.s)));
    assert_eq!(view.state, JobState::Done);
    assert_eq!(view.not_ticked, None);
}

/// Without its outline a job has one row, unless its sheets are ticked.
#[test]
fn a_ticked_sheet_without_an_outline_has_one_row() {
    let (mut shop, _) = shop();
    on(&mut shop.s);
    design(&mut shop, "red|blue|red");
    let id = cut(&mut shop.s);
    let sheets = [3, 1].map(|n| format!("{id}#{n}"));
    std::fs::remove_file(outlines::path(shop.d.config.path(), &id).unwrap()).unwrap();
    assert_eq!(offered(&shop.s), sheets);
    assert!(offers(&shop.s).iter().all(|o| o.usable.is_err()));
    tick(&mut shop.s, &[]);
    assert_eq!(offered(&shop.s), [id]);
}

#[test]
fn what_changes_nothing_is_not_written() {
    let (mut shop, _) = shop();
    on(&mut shop.s);
    let id = cut(&mut shop.s);
    let key = key(&shop.s);
    let file = shop.d.config.path().join(machines::FILE_NAME);
    let mine = machines_text(&shop.d) + "# mine\n";
    std::fs::write(&file, &mine).unwrap();
    earlier::set(&mut shop.s, &key, true).unwrap();
    pick(&mut shop.s, &key, &[id]);
    earlier::set_distance(&mut shop.s, &key, 5.0).unwrap();
    assert_eq!(machines_text(&shop.d), mine);
    earlier::new_sheet(&mut shop.s, &key).unwrap();
    assert!(!machines_text(&shop.d).contains("# mine"));
}

// ----------------------------------------------------- when it cannot be ticked

/// Sends well, and breaks a file while it does.
#[derive(Clone)]
struct Breaks(std::path::PathBuf);

impl Transport for Breaks {
    fn send_job(
        &mut self,
        job: &CheckedJob,
        name: &str,
        log: &mut ByteLog,
        ctl: &mut dyn RunControl,
    ) -> Result<SendReport, TransportError> {
        std::fs::write(&self.0, "machine = 3").unwrap();
        Ends::default().send_job(job, name, log, ctl)
    }
}

impl TransportFactory for Breaks {
    fn open(
        &self,
        _machine: &Machine,
        _profile: &PlotterProfile,
        _folder: Option<OutputFolder>,
        _estimate_s: f64,
    ) -> Result<Box<dyn Transport + Send>, TransportError> {
        Ok(Box::new(self.clone()))
    }
}

#[test]
fn a_tick_that_cannot_be_written_is_said() {
    let (mut shop, _) = shop();
    on(&mut shop.s);
    let fine = finished(&shop.s, shop.s.jobs.submit(frozen(&shop.s)));
    assert_eq!(fine.not_ticked, None);
    let file = shop.d.config.path().join(machines::FILE_NAME);
    shop.s.use_transports(Box::new(Breaks(file.clone())));
    let view = finished(&shop.s, shop.s.jobs.submit(frozen(&shop.s)));
    assert_eq!(view.state, JobState::Done);
    assert_eq!(view.cut_log_error, None);
    let why = view.not_ticked.unwrap();
    assert!(why.contains("earlier cut") && !why.contains('/'), "{why}");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "machine = 3");
}

/// No outline and no tick then.
#[test]
fn a_job_that_is_not_in_the_log_says_that_it_is_no_earlier_cut() {
    let (mut shop, _) = shop();
    on(&mut shop.s);
    std::fs::create_dir(shop.d.config.path().join(cutlog::FILE)).unwrap();
    let view = finished(&shop.s, shop.s.jobs.submit(frozen(&shop.s)));
    let why = view.cut_log_error.unwrap();
    assert!(why.contains("the cut log could not be written"), "{why}");
    assert!(why.contains("earlier cut"), "{why}");
    shop.s.follow_tools();
    assert_eq!(now(&shop.s).jobs, [] as [String; 0]);
}

/// The window calls `follow_tools` in every frame: that is all it needs.
#[test]
fn a_tick_of_a_job_is_seen_at_once() {
    let (mut shop, _) = shop();
    let grew = |s: &mut Session| {
        let before = s.jobs.tools_put_in();
        let id = cut(s);
        (s.jobs.tools_put_in() - before, id)
    };
    let (without, _) = grew(&mut shop.s);
    on(&mut shop.s);
    let (with, id) = grew(&mut shop.s);
    assert_eq!(with, without + 1);
    assert_eq!(Look::of(&shop.s).unwrap().sheet.jobs, [id]);
}

#[test]
fn a_sheet_that_was_never_begun_is_not_there() {
    let (mut shop, ends) = shop();
    on(&mut shop.s);
    let before = cut(&mut shop.s);
    next_sheet(&mut shop, PAPER, 80.0);
    active(&mut shop, 2);
    on(&mut shop.s);
    next_sheet(&mut shop, VINYL, 120.0);
    ends.next([Err(TransportError::Stopped)]);
    let id = cut(&mut shop.s);
    active(&mut shop, 1);
    let one = format!("{id}#1");
    assert_eq!(offered(&shop.s), [one.clone(), before.clone()]);
    assert_eq!(now(&shop.s).jobs, [before, one]);
    let of_job = |s: &Session| Look::of(s).unwrap().ghosts_of(std::slice::from_ref(&id));
    assert_eq!(boxes(&of_job(&shop.s)), [[30.0, 40.0, 50.0, 50.0]]);
    active(&mut shop, 2);
    assert_eq!(offered(&shop.s), [] as [String; 0]);
    assert!(now(&shop.s).on && now(&shop.s).jobs.is_empty());
    assert_eq!(of_job(&shop.s).missing.len(), 1);
    // Without its outline too.
    std::fs::remove_file(outlines::path(shop.d.config.path(), &id).unwrap()).unwrap();
    assert_eq!(offered(&shop.s), [] as [String; 0]);
    active(&mut shop, 1);
    let ticked = offers(&shop.s).pop().unwrap();
    assert_eq!(ticked.id, format!("{id}#1"));
    assert!(ticked.usable.is_err());
    assert!(!offered(&shop.s).contains(&id), "one row is enough");
}

#[test]
fn only_the_newest_jobs_without_an_outline_are_listed() {
    let (mut shop, _) = shop();
    let id = cut(&mut shop.s);
    let log = shop.d.config.path().join(cutlog::FILE);
    let line = std::fs::read_to_string(&log).unwrap();
    let mut text = line.clone();
    let mut names: Vec<String> = vec!["ticked".into(), "old".into()];
    names.extend((0..100).map(|i| format!("new-{i}")));
    for name in &names {
        text += &line.replace(&id, name);
    }
    std::fs::write(&log, text).unwrap();
    tick(&mut shop.s, &[&names[0]]);
    let mut want: Vec<String> = names.iter().rev().cloned().collect();
    want.retain(|n| n != "old");
    want.push(id);
    assert_eq!(offered(&shop.s), want);
}

#[test]
fn each_sheet_of_a_job_is_offered_on_its_own() {
    let (mut shop, _) = shop();
    on(&mut shop.s);
    let before = cut(&mut shop.s);
    assert_eq!(now(&shop.s).jobs, std::slice::from_ref(&before));
    shop.s
        .remove_cut_entries(std::slice::from_ref(&before))
        .unwrap();
    next_sheet(&mut shop, PAPER, 80.0);
    next_sheet(&mut shop, VINYL, 120.0);
    active(&mut shop, 1);
    let id = cut(&mut shop.s);
    let name = shop.s.cut_log().get(&id).unwrap().document.clone();
    let list = |s: &Session| -> Vec<(String, String)> {
        let all = offers(s).into_iter();
        all.inspect(|o| assert_eq!((&o.entry, &o.usable), (&id, &Ok(()))))
            .map(|o| (o.id, o.name))
            .collect()
    };
    let (one, three) = (format!("{id}#1"), format!("{id}#3"));
    assert_eq!(
        list(&shop.s),
        [
            (one.clone(), format!("{name}, sheet 1 of 3")),
            (three.clone(), format!("{name}, sheet 3 of 3")),
        ]
    );
    // The sheet was put back after the paper.
    assert_eq!(now(&shop.s).jobs, [before, one.clone(), three]);
    let (left, right) = ([30.0, 40.0, 50.0, 50.0], [120.0, 40.0, 130.0, 50.0]);
    assert_eq!(boxes(&ghosts(&shop.s)), [left, right]);
    tick(&mut shop.s, &[&one]);
    assert_eq!(boxes(&ghosts(&shop.s)), [left]);
    // A sheet of another material, and none at all.
    for odd in ["2", "7", "x"] {
        tick(&mut shop.s, &[&format!("{id}#{odd}")]);
        let g = ghosts(&shop.s);
        assert_eq!((g.boxes.len(), g.missing.len()), (0, 1), "{odd}");
    }
    // Only one sheet of paper.
    set_material(&mut shop, PAPER);
    assert_eq!(list(&shop.s), [(id.clone(), name.clone())]);
    let of_paper = Look::of(&shop.s)
        .unwrap()
        .ghosts_of(std::slice::from_ref(&id));
    assert_eq!(boxes(&of_paper), [[80.0, 40.0, 90.0, 50.0]]);
}

// ----------------------------------------------------------------- two windows

#[test]
fn another_window_cut_one() {
    let (mut shop, _) = shop();
    let mut other = window(&shop);
    on(&mut shop.s);
    other.follow_tools();
    assert!(now(&other).on);
    let id = cut(&mut shop.s);
    other.follow_tools();
    assert_eq!(now(&other).jobs, [id.as_str()]);
    assert_eq!(offered(&other), [id.as_str()]);
    assert_eq!(ghosts(&other).boxes.len(), 1);
    // A change here keeps what the other one said meanwhile.
    let key = key(&shop.s);
    let next = cut(&mut shop.s);
    earlier::set_distance(&mut other, &key, 8.0).unwrap();
    assert_eq!(now(&other).jobs, [id, next]);
    shop.s.follow_tools();
    assert_eq!(now(&shop.s), now(&other));
}

/// Far too many files of other jobs, all newer than that of `id`.
fn crowd(d: &Dirs, id: &str) {
    let path = |id: &str| outlines::path(d.config.path(), id).unwrap();
    let old = std::time::SystemTime::now() - std::time::Duration::from_secs(9999);
    let file = std::fs::File::options().write(true).open(path(id)).unwrap();
    file.set_modified(old).unwrap();
    for i in 0..outlines::MAX_FILES {
        std::fs::write(path(&format!("other-{i}")), b"x").unwrap();
    }
}

#[test]
fn a_ticked_job_keeps_its_outline() {
    let (mut shop, _) = shop();
    let (ticked, not) = (cut(&mut shop.s), cut(&mut shop.s));
    // In another window, for another sheet than that of the next job.
    let mut other = window(&shop);
    tick(&mut other, &[&format!("{ticked}#1")]);
    crowd(&shop.d, &ticked);
    crowd(&shop.d, &not);
    set_material(&mut shop, PAPER);
    cut(&mut shop.s);
    let there = |id: &str| outlines::path(shop.d.config.path(), id).unwrap().exists();
    until("the old one stays", || !there(&not));
    assert!(there(&ticked));
}

/// The names in the file are for ever.
#[test]
fn what_the_file_says() {
    let (mut shop, _) = shop();
    colour(&mut shop, 1, Some(RED));
    on(&mut shop.s);
    let red = cut(&mut shop.s);
    // It may be on the red sheet too.
    colour(&mut shop, 1, None);
    let plain = cut(&mut shop.s);
    let text = machines_text(&shop.d);
    let file: toml::Value = toml::from_str(&text).unwrap();
    let machines = file["machine"].as_array().unwrap();
    let m = machines
        .iter()
        .find(|m| m["id"].as_str() == Some(&shop.kitchen.0));
    let said: Value = m.unwrap()["remembered"]["earlier"]
        .clone()
        .try_into()
        .unwrap();
    assert_eq!(
        said,
        json!({
            "on": true,
            "sheets": [
                {
                    "mat_id": MAT, "material_id": VINYL, "colour": RED,
                    "start_mm": [0.0, 0.0], "jobs": [red, plain],
                },
                {
                    "mat_id": MAT, "material_id": VINYL, "start_mm": [0.0, 0.0],
                    "jobs": [red, plain], "any_colour": [plain],
                },
            ],
        })
    );
}

// ------------------------------------------------------------ lined up again
// Every number is made up.

fn typed(at: [f64; 2]) -> OwnValue {
    OwnValue {
        at: Some(at),
        from: ValueFrom::Typed,
        on: "2026-02-03".into(),
    }
}

/// The zero that the person typed for the machine of the design.
pub(crate) fn plotter_at(s: &mut Session, at: [f64; 2]) {
    let zero = PlotterZero {
        own: Some(typed(at)),
        check: None,
    };
    let machine = key(s).machine;
    s.set_plotter_zero(&machine, zero).unwrap();
}

/// The one for the mat [`MAT`].
pub(crate) fn mat_at(s: &mut Session, at: [f64; 2]) {
    let preset = s.machines.get(&key(s).machine).unwrap().profile_id.clone();
    let plotter = s.profiles.plotter(&preset).unwrap();
    let mat = plotter.media.iter().find(|m| m.id == MAT).unwrap();
    s.profiles
        .set_mat_value(mat, MatField::Zero, Some(typed(at)))
        .unwrap();
}

/// A shop whose mat and plotter have a zero.
fn lined_up() -> Shop {
    let (mut shop, _) = shop();
    mat_at(&mut shop.s, [12.0, 14.5]);
    plotter_at(&mut shop.s, [11.4, 14.8]);
    shop
}

/// The answers that speak of earlier cuts, as an agent gets them.
fn told(s: &mut Session) -> [String; 3] {
    ["document.check", "job.preview", "earlier.get"].map(|id| run(s, id, json!({})).to_string())
}

const NOTHING: [String; 0] = [];

/// [`window`] with the machine of the shop.
fn restarted(shop: &Shop) -> Session {
    let mut s = window(shop);
    let doc = s.doc().id();
    s.pick_machine(doc, Some(shop.kitchen.clone()));
    s
}

#[test]
fn a_change_of_either_value_unticks_with_a_note() {
    let changes: [fn(&mut Session); 2] =
        [|s| plotter_at(s, [11.4, 14.5]), |s| mat_at(s, [12.0, 14.0])];
    for change in changes {
        let mut shop = lined_up();
        on(&mut shop.s);
        let id = cut(&mut shop.s);
        // Less than a plotter can show changes nothing.
        plotter_at(&mut shop.s, [11.44, 14.8]);
        let sheet = now(&shop.s);
        assert_eq!((sheet.jobs, sheet.moved), (vec![id.clone()], false));
        assert_eq!(ghosts(&shop.s).boxes.len(), 1);
        assert!(
            told(&mut shop.s)
                .iter()
                .all(|t| !t.contains(earlier::MOVED))
        );
        plotter_at(&mut shop.s, [11.4, 14.8]);

        change(&mut shop.s);
        let sheet = now(&shop.s);
        assert_eq!((sheet.on, sheet.moved), (true, true));
        assert_eq!(sheet.jobs, NOTHING);
        assert_eq!(ghosts(&shop.s), Ghosts::default());
        for text in told(&mut shop.s) {
            assert!(text.contains(earlier::MOVED), "{text}");
            assert!(!text.contains("lies on an earlier cut"), "{text}");
        }
        // The file has them until the next change, and for another window too.
        assert!(machines_text(&shop.d).contains(&id));
        assert!(now(&restarted(&shop)).moved);
        let sheet = key(&shop.s);
        earlier::forget_moved(&mut shop.s, &sheet).unwrap();
        assert!(!machines_text(&shop.d).contains(&id));
        let sheet = now(&shop.s);
        assert_eq!((sheet.on, sheet.moved, sheet.jobs), (true, false, vec![]));
        assert!(
            told(&mut shop.s)
                .iter()
                .all(|t| !t.contains(earlier::MOVED))
        );
    }
}

/// The next tick takes the place of those that do not count any more, and it
/// counts from where the mat lies now.
#[test]
fn a_new_tick_replaces_the_old_ones() {
    let mut shop = lined_up();
    on(&mut shop.s);
    let old = cut(&mut shop.s);
    plotter_at(&mut shop.s, [11.4, 14.5]);
    let new = cut(&mut shop.s);
    let sheet = now(&shop.s);
    assert_eq!((sheet.jobs, sheet.moved), (vec![new.clone()], false));
    assert!(!machines_text(&shop.d).contains(&old));
    // Back again: now that one does not count.
    plotter_at(&mut shop.s, [11.4, 14.8]);
    assert!(now(&shop.s).moved);
    tick(&mut shop.s, &[&old]);
    let sheet = now(&shop.s);
    assert_eq!((sheet.jobs, sheet.moved), (vec![old], false));
}

/// Nothing of 0.6.0 says where the grid started.
fn as_0_6_0(d: &Dirs, id: &str) {
    let file = d.config.path().join(machines::FILE_NAME);
    let mut all: toml::Value = toml::from_str(&machines_text(d)).unwrap();
    let mut starts = 0;
    for m in all["machine"].as_array_mut().unwrap() {
        let sheets = m
            .get_mut("remembered")
            .and_then(|r| r.get_mut("earlier"))
            .and_then(|e| e.get_mut("sheets"));
        for sheet in sheets.and_then(|s| s.as_array_mut()).into_iter().flatten() {
            starts += usize::from(sheet.as_table_mut().unwrap().remove("start_mm").is_some());
        }
    }
    assert_eq!(starts, 1);
    std::fs::write(&file, toml::to_string(&all).unwrap()).unwrap();
    let file = outlines::path(d.config.path(), id).unwrap();
    let mut entries = kept::unpack(&std::fs::read(&file).unwrap());
    kept::edit_json(&mut entries, "outline.json", |v| {
        assert!(v.as_object_mut().unwrap().remove("start_mm").is_some());
    });
    std::fs::write(&file, kept::pack(&entries)).unwrap();
}

#[test]
fn ticks_of_0_6_0_count_while_nothing_is_lined_up() {
    let (mut shop, _) = shop();
    on(&mut shop.s);
    let id = cut(&mut shop.s);
    as_0_6_0(&shop.d, &id);
    let mut s = restarted(&shop);
    let ticked = |s: &Session| (now(s).jobs, now(s).moved);
    assert_eq!(ticked(&s), (vec![id.clone()], false));
    assert_eq!(boxes(&ghosts(&s)), [[30.0, 40.0, 50.0, 50.0]]);
    // It can be picked again too.
    tick(&mut s, &[]);
    tick(&mut s, &[&id]);
    assert_eq!(ticked(&s), (vec![id.clone()], false));
    // One value alone lines nothing up.
    mat_at(&mut s, [12.0, 14.5]);
    assert_eq!(ticked(&s), (vec![id.clone()], false));
    plotter_at(&mut s, [11.4, 14.8]);
    assert_eq!(ticked(&s), (vec![], true));
    assert_eq!(offers(&s)[0].usable, Err(earlier::BEFORE.into()));
}

#[test]
fn another_mat_keeps_its_ticks() {
    let mut shop = lined_up();
    on(&mut shop.s);
    cut(&mut shop.s);
    shop.run("job.set_media", json!({ "id": LONG_MAT }));
    let long = cut(&mut shop.s);
    mat_at(&mut shop.s, [12.0, 14.0]);
    let sheet = now(&shop.s);
    assert_eq!((sheet.jobs, sheet.moved), (vec![long.clone()], false));
    shop.run("job.set_media", json!({ "id": MAT }));
    assert!(now(&shop.s).moved);
    let sheet = key(&shop.s);
    earlier::forget_moved(&mut shop.s, &sheet).unwrap();
    shop.run("job.set_media", json!({ "id": LONG_MAT }));
    assert_eq!(now(&shop.s).jobs, [long]);
}

#[test]
fn a_job_that_waited_over_the_change_is_not_ticked() {
    let mut shop = lined_up();
    let early = [frozen(&shop.s), frozen(&shop.s)];
    let [off, waited] = early;
    plotter_at(&mut shop.s, [11.4, 14.5]);
    // While it is off there is nothing to say.
    let view = finished(&shop.s, shop.s.jobs.submit(off));
    assert_eq!(view.not_ticked, None);
    on(&mut shop.s);
    let id = shop.s.jobs.submit(waited);
    until("no start check", || {
        matches!(shop.s.jobs.get(id).unwrap().state, JobState::Waiting(_))
    });
    let JobState::Waiting(check) = shop.s.jobs.get(id).unwrap().state else {
        unreachable!()
    };
    let made = |w: &String| w.contains("made before this mat was lined up");
    assert!(check.info.iter().any(made), "{:?}", check.info);
    let view = finished(&shop.s, id);
    assert_eq!(view.state, JobState::Done);
    let why = view.not_ticked.unwrap();
    assert!(made(&why) && why.contains("did not tick"), "{why}");
    shop.s.follow_tools();
    assert_eq!(now(&shop.s).jobs, NOTHING);
    assert_eq!(offers(&shop.s)[0].usable, Err(earlier::BEFORE.into()));
    // One that is made now is ticked, and its start check says nothing of it.
    let id = cut(&mut shop.s);
    assert_eq!(now(&shop.s).jobs, [id]);
}

/// Ticks of today say nothing about where a job of before lies.
#[test]
fn a_waiting_job_is_not_measured_against_the_ticks_of_today() {
    let mut shop = lined_up();
    on(&mut shop.s);
    let early = frozen(&shop.s);
    plotter_at(&mut shop.s, [11.4, 14.5]);
    cut(&mut shop.s);
    let id = shop.s.jobs.submit(early);
    until("no start check", || {
        matches!(shop.s.jobs.get(id).unwrap().state, JobState::Waiting(_))
    });
    let JobState::Waiting(check) = shop.s.jobs.get(id).unwrap().state else {
        unreachable!()
    };
    shop.s.jobs.cancel(id);
    let has = |what: &str| check.info.iter().any(|w| w.contains(what));
    assert!(has("made before this mat was lined up"), "{:?}", check.info);
    assert!(!has("lies on an earlier cut or") && !has(earlier::MOVED));
}

#[test]
fn a_job_from_before_cannot_be_ticked() {
    let mut shop = lined_up();
    let old = cut(&mut shop.s);
    plotter_at(&mut shop.s, [11.4, 14.5]);
    let new = cut(&mut shop.s);
    let usable: Vec<_> = offers(&shop.s)
        .into_iter()
        .map(|o| (o.id, o.usable))
        .collect();
    let want = [
        (new.clone(), Ok(())),
        (old.clone(), Err(earlier::BEFORE.into())),
    ];
    assert_eq!(usable, want);
    on(&mut shop.s);
    tick(&mut shop.s, &[&new, &old]);
    assert_eq!(now(&shop.s).jobs, std::slice::from_ref(&new));
    // Nor can an agent name it for one call.
    let params = json!({ "around": [old] });
    let refused = off_lock(&mut shop, |s| {
        unlocked::execute(s, "arrange.auto", params, Origin::Agent)
    });
    let why = refused.unwrap_err().to_string();
    assert!(why.contains(earlier::BEFORE), "{why}");

    // Lined up while the person picked.
    let sheet = key(&shop.s);
    let picked = Look::at(&shop.s, sheet).pick(&[new]);
    plotter_at(&mut shop.s, [11.4, 14.8]);
    assert!(earlier::set_jobs(&mut shop.s, picked).is_err());
    assert_eq!(now(&shop.s).jobs, NOTHING);
}

/// A sheet with a colour begins with the jobs without one. They count no more
/// for it either, and that is said once.
#[test]
fn a_sheet_that_begins_with_old_jobs_says_it_once() {
    let mut shop = lined_up();
    on(&mut shop.s);
    let plain = cut(&mut shop.s);
    colour(&mut shop, 1, Some(RED));
    assert_eq!(now(&shop.s).jobs, [plain]);
    plotter_at(&mut shop.s, [11.4, 14.5]);
    assert_eq!((now(&shop.s).jobs, now(&shop.s).moved), (vec![], true));
    let red = key(&shop.s);
    earlier::forget_moved(&mut shop.s, &red).unwrap();
    assert!(!now(&shop.s).moved);
    assert!(!earlier::sheet(&restarted(&shop), &red).moved);
    // The sheet without a colour was not looked at yet.
    colour(&mut shop, 1, None);
    assert!(now(&shop.s).moved);
}

/// Jobs without a colour count for a sheet of every colour. The note about
/// them comes once, not again for the next colour, and not at the next start.
#[test]
fn the_note_about_jobs_without_a_colour_comes_once() {
    let mut shop = lined_up();
    on(&mut shop.s);
    let plain = cut(&mut shop.s);
    plotter_at(&mut shop.s, [11.4, 14.5]);
    colour(&mut shop, 1, Some(RED));
    assert!(now(&shop.s).moved);
    let mut at = key(&shop.s);
    earlier::forget_moved(&mut shop.s, &at).unwrap();
    let mut again = restarted(&shop);
    for next in [RED, BLUE, GREEN] {
        colour(&mut shop, 1, Some(next));
        assert!(!now(&shop.s).moved, "{next}");
        at.colour = key(&shop.s).colour;
        assert!(!earlier::sheet(&again, &at).moved, "{next}");
    }
    // The sheet without a colour has its own note, also after a start.
    at.colour = None;
    assert!(earlier::sheet(&again, &at).moved);
    assert!(machines_text(&shop.d).contains(&plain));
    earlier::forget_moved(&mut again, &at).unwrap();
    assert!(!earlier::sheet(&again, &at).moved);
    assert!(!machines_text(&shop.d).contains(&plain));
    // What is cut without a colour now counts for all of them.
    shop.s.follow_machines();
    colour(&mut shop, 1, None);
    let new = cut(&mut shop.s);
    for next in [RED, BLUE] {
        colour(&mut shop, 1, Some(next));
        let sheet = now(&shop.s);
        assert_eq!((sheet.jobs, sheet.moved), (vec![new.clone()], false));
    }
}

/// The ticks of another colour were not looked at: they keep their note.
#[test]
fn a_note_told_for_one_colour_keeps_that_of_another() {
    let mut shop = lined_up();
    on(&mut shop.s);
    for own in [RED, BLUE] {
        colour(&mut shop, 1, Some(own));
        cut(&mut shop.s);
    }
    plotter_at(&mut shop.s, [11.4, 14.5]);
    let blue = key(&shop.s);
    earlier::forget_moved(&mut shop.s, &blue).unwrap();
    assert!(!now(&shop.s).moved);
    colour(&mut shop, 1, Some(RED));
    assert!(now(&shop.s).moved);
}

/// A twentieth of a mm is the same start, each way.
#[test]
fn the_tolerance_ends_above_a_twentieth() {
    for i in [0, 1] {
        let mut shop = lined_up();
        on(&mut shop.s);
        let id = cut(&mut shop.s);
        for (off, moved) in [(0.04, false), (-0.04, false), (0.06, true), (-0.06, true)] {
            let mut at = [11.4, 14.8];
            at[i] += off;
            plotter_at(&mut shop.s, at);
            let sheet = now(&shop.s);
            let jobs = if moved { vec![] } else { vec![id.clone()] };
            assert_eq!((sheet.jobs, sheet.moved), (jobs, moved), "{i} {off}");
        }
    }
}

/// The zero is that of one plotter: another one of the same preset lies as it
/// did.
#[test]
fn another_machine_of_the_preset_keeps_its_ticks() {
    let mut shop = lined_up();
    on(&mut shop.s);
    cut(&mut shop.s);
    let mut all = shop.s.machines.clone();
    let mut cellar = all.get(&shop.kitchen).unwrap().clone();
    cellar.id = MachineId("m-cellar".into());
    cellar.name = "Cellar".into();
    cellar.remembered = Default::default();
    all.list.push(cellar.clone());
    all.save(shop.d.config.path()).unwrap();
    shop.s.take_machines(all);
    let doc = shop.s.doc().id();
    shop.s.pick_machine(doc, Some(cellar.id));
    on(&mut shop.s);
    let there = cut(&mut shop.s);
    shop.s.pick_machine(doc, Some(shop.kitchen.clone()));
    plotter_at(&mut shop.s, [11.4, 14.5]);
    assert!(now(&shop.s).moved);
    shop.s.pick_machine(doc, Some(MachineId("m-cellar".into())));
    let sheet = now(&shop.s);
    assert_eq!((sheet.jobs, sheet.moved), (vec![there], false));
}

/// The grid of the Cameo 1 starts at 9,1 in its preset, and that of an own
/// preset where the person typed it. What 0.6.0 ticked there counts until the
/// mat is lined up.
#[test]
fn ticks_of_0_6_0_begin_where_the_preset_has_the_grid() {
    let d = dirs();
    let s = crate::common::session(&d);
    let cameo_1 = Shop::on(d, s, "silhouette-cameo-1", MAT);
    let d = dirs();
    let mut s = crate::common::session(&d);
    let mut own = s.profiles.plotter(CAMEO).unwrap();
    own.id = "by-hand".into();
    own.name = "By hand".into();
    let mat = own.media.iter_mut().find(|m| m.id == MAT).unwrap();
    (mat.grid.origin_x_mm, mat.grid.origin_y_mm) = (14.0, 12.0);
    mat.grid.width_mm -= 20.0;
    mat.grid.height_mm -= 20.0;
    s.profiles.save_user_plotter(&own, CAMEO).unwrap();
    let by_hand = Shop::on(d, s, "by-hand", MAT);

    for (mut shop, start) in [(cameo_1, [9.0, 1.0]), (by_hand, [14.0, 12.0])] {
        shop.s.use_transports(Box::new(Ends::default()));
        values(&mut shop, 1);
        shop.rect("fox", [30.0, 40.0, 20.0, 10.0]);
        on(&mut shop.s);
        let id = cut(&mut shop.s);
        let text: String = machines_text(&shop.d).split_whitespace().collect();
        let [x, y] = start;
        assert!(text.contains(&format!("start_mm=[{x:.1},{y:.1}")), "{text}");
        as_0_6_0(&shop.d, &id);
        shop.s.follow_machines();
        let sheet = now(&shop.s);
        assert_eq!((sheet.jobs, sheet.moved), (vec![id.clone()], false));
        assert_eq!(offers(&shop.s)[0].usable, Ok(()));
        mat_at(&mut shop.s, [12.0, 14.5]);
        plotter_at(&mut shop.s, [11.4, 14.8]);
        assert!(now(&shop.s).moved, "{start:?}");
        assert_eq!(offers(&shop.s)[0].usable, Err(earlier::BEFORE.into()));
    }
}

/// Nobody can say whether the mat was lined up: that is not the same as "it
/// was not".
#[test]
fn a_job_whose_mat_cannot_be_checked_is_not_ticked() {
    let mut shop = lined_up();
    on(&mut shop.s);
    let mats = shop.d.config.path().join(flatcraft_device::MATS_FILE);
    let good = std::fs::read(&mats).unwrap();
    std::fs::write(&mats, "mat = 3").unwrap();
    let view = finished(&shop.s, shop.s.jobs.submit(frozen(&shop.s)));
    assert_eq!(view.state, JobState::Done);
    let why = view.not_ticked.unwrap();
    assert!(why.contains("could not check"), "{why}");
    shop.s.follow_tools();
    assert_eq!(now(&shop.s).jobs, NOTHING);
    std::fs::write(&mats, good).unwrap();
    let id = cut(&mut shop.s);
    assert_eq!(now(&shop.s).jobs, [id]);
}

#[test]
fn there_is_no_note_while_it_is_off() {
    let mut shop = lined_up();
    on(&mut shop.s);
    cut(&mut shop.s);
    plotter_at(&mut shop.s, [11.4, 14.5]);
    let at = key(&shop.s);
    earlier::set(&mut shop.s, &at, false).unwrap();
    for text in told(&mut shop.s) {
        assert!(!text.contains(earlier::MOVED), "{text}");
    }
}
