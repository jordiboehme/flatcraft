//! A cut that FlatCraft did not see the end of (`begun`): what a crash in the
//! middle of a job leaves, and what the next start makes of it. A crash is a
//! copy of the config dir as it was at that moment, without the locks, which
//! a process that is gone holds no more.

use std::path::Path;
use std::sync::{Arc, Mutex};

use flatcraft_device::bytelog::ByteLog;
use flatcraft_device::gpgl::CheckedJob;
use flatcraft_device::{
    PlotterProfile, ProfileStore, RunControl, SendReport, Transport, TransportError,
};
use flatcraft_engine::cutlog::{self, CLOSED_WHILE_CUT, CutEntry, JobEnd};
use flatcraft_engine::earlier::Look;
use flatcraft_engine::jobs::runner::OutputFolder;
use flatcraft_engine::jobs::{JobState, StepState, TransportFactory};
use flatcraft_engine::machines::Machine;
use flatcraft_engine::prefs::Preferences;
use flatcraft_engine::session::{Origin, Session};
use flatcraft_engine::{begun, outlines};
use kurbo::Rect;
use serde_json::json;
use tempfile::TempDir;

use crate::common::{import_svg, run};
use crate::cut_list_sheet::Shop;
use crate::earlier::{
    MAT, PAPER, ROLL, VINYL, cut, frozen, mat_at, next_sheet, now, on, plotter_at, shop,
};
use crate::stored_jobs::{finished, until};

const CAMEO: &str = "silhouette-cameo-2";

/// When a [`Plotter`] looks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum At {
    /// The connection is open, no byte is sent.
    Before,
    /// Right before the first byte.
    First,
    /// Everything is sent.
    Sent,
}

type Eye = Arc<dyn Fn(At, usize) + Send + Sync>;

/// Takes every job as a plotter does and lets somebody look meanwhile; the
/// number is that of the step.
#[derive(Clone)]
struct Plotter {
    eye: Eye,
    step: Arc<Mutex<usize>>,
    end: Arc<Mutex<Option<TransportError>>>,
}

impl Plotter {
    fn with(eye: impl Fn(At, usize) + Send + Sync + 'static) -> Self {
        Self {
            eye: Arc::new(eye),
            step: Arc::default(),
            end: Arc::default(),
        }
    }
}

impl Transport for Plotter {
    fn send_job(
        &mut self,
        job: &CheckedJob,
        _name: &str,
        _log: &mut ByteLog,
        ctl: &mut dyn RunControl,
    ) -> Result<SendReport, TransportError> {
        let step = std::mem::replace(&mut *self.step.lock().unwrap(), 1);
        (self.eye)(At::Before, step);
        ctl.begins();
        (self.eye)(At::First, step);
        if let Some(e) = self.end.lock().unwrap().take() {
            return Err(e);
        }
        (self.eye)(At::Sent, step);
        Ok(SendReport {
            files: Vec::new(),
            bytes_sent: job.bytes.len(),
            end_confirmed: true,
        })
    }
}

impl TransportFactory for Plotter {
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

/// What is on the disk when FlatCraft is gone now.
fn crash(config: &Path) -> TempDir {
    fn copy(from: &Path, to: &Path) {
        for file in std::fs::read_dir(from).unwrap() {
            let file = file.unwrap();
            let to = to.join(file.file_name());
            if file.file_type().unwrap().is_dir() {
                std::fs::create_dir_all(&to).unwrap();
                copy(&file.path(), &to);
            } else {
                std::fs::copy(file.path(), to).unwrap();
            }
        }
    }
    let left = tempfile::tempdir().unwrap();
    copy(config, left.path());
    let _ = std::fs::remove_dir_all(left.path().join("locks"));
    left
}

/// Starts FlatCraft on `config`, with an empty design for the vinyl.
fn start(config: &Path) -> Session {
    let profiles = ProfileStore::load(config).unwrap();
    let mut s = Session::new(profiles, Preferences::default(), false, config.into());
    run(&mut s, "job.set_plotter", json!({ "id": CAMEO }));
    run(&mut s, "job.set_media", json!({ "id": MAT }));
    run(&mut s, "job.set_material", json!({ "id": VINYL }));
    s
}

/// Cuts the design of `shop`, with a crash at each `at` of the first step.
fn crashes(shop: &mut Shop, at: &[At]) -> Vec<TempDir> {
    let left: Arc<Mutex<Vec<TempDir>>> = Arc::default();
    let (to, config, at) = (
        left.clone(),
        shop.d.config.path().to_path_buf(),
        at.to_vec(),
    );
    shop.s
        .use_transports(Box::new(Plotter::with(move |now, step| {
            if step == 0 && at.contains(&now) {
                to.lock().unwrap().push(crash(&config));
            }
        })));
    finished(&shop.s, shop.s.jobs.submit(frozen(&shop.s)));
    shop.s.follow_tools();
    std::mem::take(&mut *left.lock().unwrap())
}

fn entries(config: &Path) -> Vec<CutEntry> {
    cutlog::read(config).entries
}

fn notes(config: &Path) -> Vec<String> {
    let files = std::fs::read_dir(config.join(begun::DIR));
    let names = files.into_iter().flatten().flatten().map(|f| f.file_name());
    names.map(|n| n.into_string().unwrap()).collect()
}

fn states(e: &CutEntry) -> Vec<StepState> {
    e.steps.iter().map(|s| s.state).collect()
}

fn boxes(s: &Session) -> Vec<[f64; 4]> {
    let round = |b: &Rect| [b.x0, b.y0, b.x1, b.y1].map(f64::round);
    Look::of(s)
        .unwrap()
        .ghosts()
        .boxes
        .iter()
        .map(round)
        .collect()
}

const FOX: [f64; 4] = [30.0, 40.0, 50.0, 50.0];

#[test]
fn a_crash_in_the_middle_of_a_cut_leaves_an_earlier_cut() {
    let (mut shop, _) = shop();
    on(&mut shop.s);
    for left in crashes(&mut shop, &[At::First, At::Sent]) {
        let config = left.path();
        assert!(entries(config).is_empty());
        let mut s = start(config);
        let all = entries(config);
        assert_eq!(all.len(), 1);
        let e = &all[0];
        let end = e.end.clone().unwrap();
        assert!(end.is_unknown());
        assert_eq!(e.reached, Some(true));
        assert_eq!(states(e), [StepState::Failed]);
        assert_eq!(e.rateable(), Err(CLOSED_WHILE_CUT));
        assert_eq!(notes(config), [] as [String; 0]);

        let offers = Look::of(&s).unwrap().offers();
        assert_eq!(offers.len(), 1);
        assert_eq!((&offers[0].id, &offers[0].end), (&e.id, &end));
        assert_eq!(offers[0].usable, Ok(()));
        assert_eq!(now(&s).jobs, std::slice::from_ref(&e.id));
        assert_eq!(boxes(&s), [FOX]);
        assert_eq!(s.take_prefs_warning(), None);

        // The next job in the same place is warned of it.
        let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="5mm" height="5mm" viewBox="0 0 5 5"><path d="M0 0H5V5H0Z"/></svg>"#;
        let id = import_svg(&mut s, "badge", svg);
        run(
            &mut s,
            "object.move",
            json!({ "ids": [id], "x_mm": 32.0, "y_mm": 42.0 }),
        );
        let report = run(&mut s, "document.check", json!({})).to_string();
        assert!(report.contains("on_earlier_cut"), "{report}");

        // Nothing more at the start after that.
        drop(s);
        let s = start(config);
        assert_eq!((entries(config).len(), now(&s).jobs.len()), (1, 1));
    }
}

/// The same as for a job that ended well.
#[test]
fn it_is_not_ticked_while_that_is_off() {
    let (mut shop, _) = shop();
    let left = crashes(&mut shop, &[At::First]);
    let s = start(left[0].path());
    assert!(!now(&s).on && now(&s).jobs.is_empty());
    assert_eq!(Look::of(&s).unwrap().offers().len(), 1);
}

#[test]
fn a_crash_before_the_first_byte_leaves_nothing() {
    let (mut shop, _) = shop();
    on(&mut shop.s);
    let left = crashes(&mut shop, &[At::Before]);
    let s = start(left[0].path());
    assert!(entries(left[0].path()).is_empty());
    assert!(now(&s).jobs.is_empty());
}

/// The job is over in the log, and its note is still there.
#[test]
fn a_crash_between_the_log_and_the_note_gives_one_entry() {
    let (mut shop, _) = shop();
    on(&mut shop.s);
    let left = crashes(&mut shop, &[At::Sent]);
    let config = shop.d.config.path();
    assert_eq!(notes(config), [] as [String; 0], "the job is over");
    let before = entries(config);
    assert_eq!(before[0].end, Some(JobEnd::Done));
    let note = &notes(left[0].path())[0];
    let folder = config.join(begun::DIR);
    std::fs::copy(
        left[0].path().join(begun::DIR).join(note),
        folder.join(note),
    )
    .unwrap();
    let after = crash(config);
    let s = start(after.path());
    assert_eq!(entries(after.path()), before);
    assert_eq!(now(&s).jobs, std::slice::from_ref(&before[0].id));
    assert_eq!(notes(after.path()), [] as [String; 0]);

    // Also when the person removed it from the journal meanwhile.
    std::fs::copy(
        left[0].path().join(begun::DIR).join(note),
        folder.join(note),
    )
    .unwrap();
    let id = before[0].id.clone();
    shop.s.remove_cut_entries(&[id]).unwrap();
    let after = crash(shop.d.config.path());
    start(after.path());
    assert!(entries(after.path()).is_empty());
    assert_eq!(notes(after.path()), [] as [String; 0]);
}

/// The first step is cut, and the second one waits for the person.
#[test]
fn a_crash_while_the_next_step_waits_counts_the_first() {
    let (mut shop, _) = shop();
    on(&mut shop.s);
    next_sheet(&mut shop, PAPER, 80.0);
    let second: Arc<Mutex<Vec<TempDir>>> = Arc::default();
    let (to, config) = (second.clone(), shop.d.config.path().to_path_buf());
    shop.s
        .use_transports(Box::new(Plotter::with(move |now, step| {
            if step == 1 && now == At::First {
                to.lock().unwrap().push(crash(&config));
            }
        })));
    let id = shop.s.jobs.submit(frozen(&shop.s));
    let waits = |at: usize| match shop.s.jobs.get(id).unwrap().state {
        JobState::Waiting(check) => check.step_index == at,
        _ => false,
    };
    until("the first step never waited", || waits(0));
    shop.s.jobs.start(id, Origin::User, false).unwrap();
    until("the second step never waited", || waits(1));
    let left = crash(shop.d.config.path());
    let s = start(left.path());
    let all = entries(left.path());
    assert_eq!(states(&all[0]), [StepState::Done, StepState::Pending]);
    assert!(all[0].end.as_ref().unwrap().is_unknown());
    assert_eq!((now(&s).jobs.len(), boxes(&s)), (1, vec![FOX]));
    let steps_in = |config: &Path| {
        let mut steps: Vec<usize> = (outlines::read(config, &all[0].id).unwrap().paths)
            .iter()
            .map(|p| p.step)
            .collect();
        steps.dedup();
        steps
    };
    assert_eq!(steps_in(left.path()), [0]);

    finished(&shop.s, id);
    let second = second.lock().unwrap().remove(0);
    start(second.path());
    let all = entries(second.path());
    assert_eq!(states(&all[0]), [StepState::Done, StepState::Failed]);
    assert_eq!(steps_in(second.path()), [0, 1]);
}

/// The note of a window that still cuts is no crash.
#[test]
fn another_window_leaves_the_note_of_a_running_job_alone() {
    let (mut shop, _) = shop();
    on(&mut shop.s);
    let config = shop.d.config.path().to_path_buf();
    let seen: Arc<Mutex<Vec<(usize, usize)>>> = Arc::default();
    let (to, at) = (seen.clone(), config.clone());
    shop.s.use_transports(Box::new(Plotter::with(move |now, _| {
        if now == At::First {
            let mut s = start(&at);
            assert_eq!(s.take_prefs_warning(), None);
            to.lock()
                .unwrap()
                .push((entries(&at).len(), notes(&at).len()));
        }
    })));
    let view = finished(&shop.s, shop.s.jobs.submit(frozen(&shop.s)));
    assert_eq!(*seen.lock().unwrap(), [(0, 1)]);
    assert_eq!(view.state, JobState::Done);
    let all = entries(&config);
    assert_eq!((all.len(), &all[0].end), (1, &Some(JobEnd::Done)));
    assert_eq!(notes(&config), [] as [String; 0]);
}

/// It stays where it is, and the person hears of it.
#[test]
fn a_note_that_cannot_be_read_is_kept() {
    let (mut shop, _) = shop();
    on(&mut shop.s);
    let left = crashes(&mut shop, &[At::First]);
    let file = left[0]
        .path()
        .join(begun::DIR)
        .join(&notes(left[0].path())[0]);
    let good = std::fs::read_to_string(&file).unwrap();
    let newer = good.replacen("\"format_version\":1", "\"format_version\":2", 1);
    assert_ne!(newer, good);
    let other_job = good.replacen("\"id\":\"", "\"id\":\"x", 1);
    for (text, why) in [
        (newer.as_str(), "newer FlatCraft"),
        ("{\"kind\":", "damaged"),
        ("", "damaged"),
        (other_job.as_str(), "damaged"),
    ] {
        std::fs::write(&file, text).unwrap();
        let mut s = start(left[0].path());
        assert!(entries(left[0].path()).is_empty());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), text);
        // `main` tells of the preferences after the start.
        s.note_prefs_warning("the preferences".into());
        let told = s.take_prefs_warning().unwrap();
        assert!(told.contains(why), "{told}");
        assert!(told.contains("Look at the sheet"), "{told}");
        assert_eq!(s.take_prefs_warning().as_deref(), Some("the preferences"));
        assert_eq!(s.take_prefs_warning(), None);
    }
}

/// The disk takes no note: the job is cut all the same.
#[test]
fn a_note_that_cannot_be_written_stops_no_job() {
    let (mut shop, _) = shop();
    on(&mut shop.s);
    std::fs::write(shop.d.config.path().join(begun::DIR), "in the way").unwrap();
    let left = crashes(&mut shop, &[At::First]);
    assert_eq!(left.len(), 1);
    let all = entries(shop.d.config.path());
    assert_eq!((all.len(), &all[0].end), (1, &Some(JobEnd::Done)));
    assert_eq!(boxes(&shop.s), [FOX]);
}

/// Neither the note nor the log: no start brings it back.
#[test]
fn a_cut_that_is_written_nowhere_is_told() {
    let (mut shop, _) = shop();
    on(&mut shop.s);
    let config = shop.d.config.path();
    std::fs::write(config.join(begun::DIR), "in the way").unwrap();
    std::fs::create_dir(config.join(cutlog::FILE)).unwrap();
    shop.s.use_transports(Box::new(Plotter::with(|_, _| {})));
    let view = finished(&shop.s, shop.s.jobs.submit(frozen(&shop.s)));
    let why = view.cut_log_error.unwrap();
    assert!(why.contains("is not among the earlier cuts"), "{why}");
}

/// Nothing of the job reached the plotter: nothing is left of the note.
#[test]
fn a_job_that_was_refused_leaves_no_note() {
    let (mut shop, _) = shop();
    on(&mut shop.s);
    let plotter = Plotter::with(|_, _| {});
    let refused = TransportError::Refused("Load the material.".into());
    *plotter.end.lock().unwrap() = Some(refused);
    shop.s.use_transports(Box::new(plotter));
    let id = cut(&mut shop.s);
    let config = shop.d.config.path();
    assert_eq!(notes(config), [] as [String; 0]);
    assert!(!outlines::path(config, &id).unwrap().exists());
}

/// The log could not be written at the end, as on a full disk: the note
/// stays, and the next start has the cut from it.
#[test]
fn a_log_that_cannot_be_written_keeps_the_note() {
    let (mut shop, _) = shop();
    on(&mut shop.s);
    let config = shop.d.config.path().to_path_buf();
    std::fs::create_dir(config.join(cutlog::FILE)).unwrap();
    shop.s.use_transports(Box::new(Plotter::with(|_, _| {})));
    let view = finished(&shop.s, shop.s.jobs.submit(frozen(&shop.s)));
    assert_eq!(view.state, JobState::Done);
    let why = view.cut_log_error.unwrap();
    assert!(
        why.contains("becomes an earlier cut of its sheet at the next start of FlatCraft"),
        "{why}"
    );
    assert_eq!(notes(&config).len(), 1);
    // Still not possible: the person hears of it, and it is tried again.
    let left = crash(&config);
    let told = start(left.path()).take_prefs_warning().unwrap();
    assert!(told.contains("Look at the sheet"), "{told}");
    assert_eq!(notes(left.path()).len(), 1);
    std::fs::remove_dir(left.path().join(cutlog::FILE)).unwrap();
    let mut s = start(left.path());
    assert_eq!(s.take_prefs_warning(), None);
    assert_eq!(entries(left.path())[0].id, view.entry_id);
    assert_eq!(boxes(&s), [FOX]);
}

/// FlatCraft on the disk of `left`, open since before the crash of another
/// one there, with a square where that one cut.
fn beside_a_crash(left: &TempDir) -> Session {
    let config = left.path();
    let note = config.join(begun::DIR).join(&notes(config)[0]);
    let text = std::fs::read(&note).unwrap();
    std::fs::remove_file(&note).unwrap();
    let mut s = start(config);
    run(
        &mut s,
        "steps.set",
        json!({ "id": 1, "speed": 5, "force": 10, "passes": 1 }),
    );
    let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="5mm" height="5mm" viewBox="0 0 5 5"><path d="M0 0H5V5H0Z"/></svg>"#;
    let id = import_svg(&mut s, "badge", svg);
    run(
        &mut s,
        "object.move",
        json!({ "ids": [id], "x_mm": 32.0, "y_mm": 42.0 }),
    );
    std::fs::write(&note, text).unwrap();
    assert!(entries(config).is_empty() && now(&s).jobs.is_empty());
    s
}

/// The window that was open already hears of the crash of the other one when
/// it plans the next job for the sheet.
#[test]
fn a_crash_of_another_window_counts_for_the_next_plan() {
    let (mut shop, _) = shop();
    on(&mut shop.s);
    let left = crashes(&mut shop, &[At::First]).remove(0);
    let s = Mutex::new(beside_a_crash(&left));
    let check = flatcraft_engine::unlocked::execute(&s, "document.check", json!({}), Origin::Agent);
    let check = check.unwrap().to_string();
    assert!(check.contains("on_earlier_cut"), "{check}");
    let s = s.into_inner().unwrap();
    assert_eq!((entries(left.path()).len(), now(&s).jobs.len()), (1, 1));
    assert_eq!(notes(left.path()), [] as [String; 0]);
}

/// And when a job waits at its start check that was planned before.
#[test]
fn a_crash_of_another_window_counts_for_the_start_check() {
    let (mut shop, _) = shop();
    on(&mut shop.s);
    let left = crashes(&mut shop, &[At::First]).remove(0);
    let mut s = beside_a_crash(&left);
    s.use_transports(Box::new(Plotter::with(|_, _| {})));
    let id = s.jobs.submit(frozen(&s));
    until("no start check", || {
        matches!(s.jobs.get(id).unwrap().state, JobState::Waiting(_))
    });
    let JobState::Waiting(check) = s.jobs.get(id).unwrap().state else {
        unreachable!()
    };
    let said = |w: &String| w.contains("lies on an earlier cut");
    assert!(check.info.iter().any(said), "{:?}", check.info);
    s.jobs.cancel(id);
}

/// The note stayed since its file could not be deleted. The journal has the
/// real end, and the person took the tick away.
#[cfg(unix)]
#[test]
fn a_note_that_cannot_be_deleted_ticks_nothing_again() {
    use std::os::unix::fs::PermissionsExt as _;
    let (mut shop, _) = shop();
    on(&mut shop.s);
    let config = shop.d.config.path().to_path_buf();
    let folder = config.join(begun::DIR);
    let may = |mode| {
        let mode = std::fs::Permissions::from_mode(mode);
        std::fs::set_permissions(&folder, mode).unwrap();
    };
    let locked = folder.clone();
    shop.s.use_transports(Box::new(Plotter::with(move |now, _| {
        if now == At::Sent {
            let mode = std::fs::Permissions::from_mode(0o555);
            std::fs::set_permissions(&locked, mode).unwrap();
        }
    })));
    cut(&mut shop.s);
    assert_eq!(now(&shop.s).jobs.len(), 1);
    crate::earlier::tick(&mut shop.s, &[]);
    may(0o755);
    let left = crash(&config);
    let mut s = start(left.path());
    assert_eq!(s.take_prefs_warning(), None);
    assert_eq!(entries(left.path())[0].end, Some(JobEnd::Done));
    assert_eq!(now(&s).jobs, [] as [String; 0]);
    assert_eq!(notes(left.path()), [] as [String; 0]);
}

/// Nothing on them counts as an earlier cut.
#[test]
fn a_roll_and_a_file_leave_no_note() {
    let (mut shop, _) = shop();
    shop.run("job.set_media", json!({ "id": ROLL }));
    let left = crashes(&mut shop, &[At::First]);
    assert_eq!(notes(left[0].path()), [] as [String; 0]);
}

/// The mat was lined up between the crash and the next start: the job is in
/// the journal, and the person is told that it is not ticked. Once. The note
/// of FlatCraft 0.6.0 does not say where the grid started.
#[test]
fn a_crash_from_before_the_mat_was_lined_up_is_told() {
    let (mut shop, _) = shop();
    on(&mut shop.s);
    let both = crashes(&mut shop, &[At::First, At::Sent]);
    for (left, of_0_6_0) in both.iter().zip([false, true]) {
        let note = left.path().join(begun::DIR).join(&notes(left.path())[0]);
        let mut text: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&note).unwrap()).unwrap();
        std::fs::remove_file(&note).unwrap();
        if of_0_6_0 {
            text.as_object_mut().unwrap().remove("start_mm").unwrap();
        }
        let mut s = start(left.path());
        mat_at(&mut s, [12.0, 14.5]);
        plotter_at(&mut s, [11.4, 14.8]);
        std::fs::write(&note, text.to_string()).unwrap();

        let mut s = start(left.path());
        let told = s.take_prefs_warning().unwrap();
        assert!(told.contains("lined up since"), "{told}");
        assert_eq!(entries(left.path()).len(), 1);
        assert_eq!(now(&s).jobs, [] as [String; 0]);
        assert_eq!(notes(left.path()), [] as [String; 0]);
        assert_eq!(start(left.path()).take_prefs_warning(), None);
    }
}

/// The same while FlatCraft runs: it is told once, not only at the next start.
#[test]
fn a_crash_beside_a_mat_that_was_lined_up_since_is_told_once() {
    let (mut shop, _) = shop();
    on(&mut shop.s);
    let both = crashes(&mut shop, &[At::First, At::Sent]);
    for (left, at_the_check) in both.iter().zip([false, true]) {
        let mut s = beside_a_crash(left);
        mat_at(&mut s, [12.0, 14.5]);
        plotter_at(&mut s, [11.4, 14.8]);
        let s = Mutex::new(s);
        let look = || {
            let mut own = s.lock().unwrap();
            if !at_the_check {
                drop(own);
                let done = flatcraft_engine::unlocked::execute(
                    &s,
                    "document.check",
                    json!({}),
                    Origin::Agent,
                );
                done.unwrap();
                return;
            }
            own.use_transports(Box::new(Plotter::with(|_, _| {})));
            let id = own.jobs.submit(frozen(&own));
            until("no start check", || {
                matches!(own.jobs.get(id).unwrap().state, JobState::Waiting(_))
            });
            own.jobs.cancel(id);
        };
        look();
        let told = s.lock().unwrap().take_prefs_warning().unwrap();
        assert!(told.contains("lined up since"), "{told}");
        assert_eq!(notes(left.path()), [] as [String; 0]);
        assert_eq!(entries(left.path()).len(), 1);
        look();
        assert_eq!(s.lock().unwrap().take_prefs_warning(), None);
        assert_eq!(start(left.path()).take_prefs_warning(), None);
    }
}

/// Whether the mat was lined up since cannot be read: the note stays for the
/// next start.
#[test]
fn a_crash_whose_mat_cannot_be_checked_waits() {
    let (mut shop, _) = shop();
    on(&mut shop.s);
    let left = crashes(&mut shop, &[At::First]).remove(0);
    let mats = left.path().join(flatcraft_device::MATS_FILE);
    std::fs::write(&mats, "mat = 3").unwrap();
    let told = start(left.path()).take_prefs_warning().unwrap();
    assert!(told.contains("I try again at the next start"), "{told}");
    assert_eq!(notes(left.path()).len(), 1);
    std::fs::remove_file(&mats).unwrap();
    let mut s = start(left.path());
    assert_eq!(s.take_prefs_warning(), None);
    assert_eq!(now(&s).jobs.len(), 1);
    assert_eq!(entries(left.path()).len(), 1);
}
