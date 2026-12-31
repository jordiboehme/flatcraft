//! The assistant that lines up a mat: a cross is cut, two distances are
//! measured, and the zero of the plotter follows from them. Every number is
//! made up.

use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};

use flatcraft_core::document::{Document, Tool};
use flatcraft_device::bytelog::ByteLog;
use flatcraft_device::gpgl::CheckedJob;
use flatcraft_device::{
    MATS_FILE, MatField, Media, OwnValue, PlotterProfile, PlotterZero, PresetInfo, ProfileStore,
    RunControl, SendReport, Transport, TransportError, ValueFrom,
};
use flatcraft_engine::assistant::{
    ARM_MM, ASK_ABOVE_MM, BESIDE_MM, Candidate, Cross, JOB_NAME, PLANNED_MM, cross_of,
    material_for, plotter_from, queue_cross, save,
};
use flatcraft_engine::cutlog::{self, Calibration, JobEnd};
use flatcraft_engine::earlier::Look;
use flatcraft_engine::jobs::runner::OutputFolder;
use flatcraft_engine::jobs::state::{Check, JobState, Payload};
use flatcraft_engine::jobs::stored::{self, NotKept, not_kept};
use flatcraft_engine::jobs::{FrozenJob, JobId, TransportFactory};
use flatcraft_engine::machine_tools::NewTool;
use flatcraft_engine::machines::{FILE_NAME, Machine, MachineId, Machines, blade_cut_m};
use flatcraft_engine::prefs::Preferences;
use flatcraft_engine::save_offer::{JobOffer, job_offer};
use flatcraft_engine::session::{CommandError, Origin, Session};
use flatcraft_engine::{begun, outlines};
use flatcraft_materials::resolved::NO_DATA;
use kurbo::{Point, Rect};
use serde_json::json;

use crate::common::{Dirs, dirs, own_type, run, session};
use crate::cut_list_sheet::Shop;
use crate::earlier::{self, PAPER, ROLL, VINYL};
use crate::lining_up::{points, values};
use crate::stored_jobs::{finished, until};

const CAMEO: &str = "silhouette-cameo-2";
const CAMEO_1: &str = "silhouette-cameo-1";
const MAT: &str = "mat-12x12";
const MAT_AT: [f64; 2] = [12.0, 14.5];
/// Where the plotter of these tests really starts.
const PLOTTER_AT: [f64; 2] = [11.4, 14.8];
const FIRST: Point = Point::new(PLANNED_MM[0], PLANNED_MM[0]);
const SECOND: Point = Point::new(PLANNED_MM[0] + BESIDE_MM, PLANNED_MM[0]);

/// Takes every job as a plotter does, and keeps its bytes and what the
/// folder of the settings had in it while it was cut.
#[derive(Clone, Default)]
struct Takes {
    bytes: Arc<Mutex<Vec<Vec<u8>>>>,
    notes: Arc<Mutex<Vec<usize>>>,
    config: std::path::PathBuf,
    fails: Arc<Mutex<Option<String>>>,
}

fn files_in(dir: &Path) -> usize {
    std::fs::read_dir(dir).map_or(0, |all| all.count())
}

impl Transport for Takes {
    fn send_job(
        &mut self,
        job: &CheckedJob,
        _name: &str,
        _log: &mut ByteLog,
        ctl: &mut dyn RunControl,
    ) -> Result<SendReport, TransportError> {
        ctl.begins();
        let left = files_in(&self.config.join(begun::DIR)) + files_in(&self.outlines());
        self.notes.lock().unwrap().push(left);
        if let Some(why) = self.fails.lock().unwrap().take() {
            return Err(TransportError::Io(why));
        }
        self.bytes.lock().unwrap().push(job.bytes.clone());
        Ok(SendReport {
            files: Vec::new(),
            bytes_sent: job.bytes.len(),
            end_confirmed: true,
        })
    }
}

impl Takes {
    fn outlines(&self) -> std::path::PathBuf {
        self.config.join(outlines::DIR)
    }
}

impl TransportFactory for Takes {
    fn open(
        &self,
        _machine: &Machine,
        _profile: &PlotterProfile,
        _folder: Option<OutputFolder>,
        _estimate_s: f64,
    ) -> Result<Box<dyn Transport + Send>, TransportError> {
        Ok(Box::new(self.clone()))
    }

    fn profile_now(&self, _machine: &MachineId) -> Option<PlotterProfile> {
        None
    }
}

/// A session with one more machine, of the preset `preset`. Nothing reaches a
/// plotter.
struct Bench {
    d: Dirs,
    s: Mutex<Session>,
    m: MachineId,
    takes: Takes,
}

fn takes(d: &Dirs) -> Takes {
    Takes {
        config: d.config.path().to_path_buf(),
        ..Takes::default()
    }
}

impl Bench {
    fn new(preset: &str) -> Self {
        Self::with(preset, "")
    }

    /// With the values `shipped` as FlatCraft would ship them.
    fn with(preset: &str, shipped: &str) -> Self {
        let d = dirs();
        drop(session(&d));
        let profiles = ProfileStore::load_with(d.config.path(), shipped).unwrap();
        let config = d.config.path().to_path_buf();
        let mut s = Session::new(profiles, Preferences::default(), false, config);
        let takes = takes(&d);
        s.use_transports(Box::new(takes.clone()));
        let m = add(&mut s, preset);
        s.machines.save(d.config.path()).unwrap();
        let s = Mutex::new(s);
        Self { d, s, m, takes }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Session> {
        self.s.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn queue(&self, at: Point, c: &Candidate) -> Result<JobId, CommandError> {
        queue_cross(&self.s, &self.m, c, at, PAPER)
    }

    /// The cross at its start check.
    fn cross(&self, at: Point, c: &Candidate) -> (JobId, Arc<FrozenJob>) {
        let id = self.queue(at, c).unwrap();
        self.waits(id);
        let s = self.lock();
        (id, s.jobs.frozen(id).unwrap())
    }

    fn waits(&self, id: JobId) -> Check {
        let state = || self.lock().jobs.get(id).unwrap().state;
        until("no start check", || match state() {
            JobState::Failed(why) => panic!("{why}"),
            state => matches!(state, JobState::Waiting(_)),
        });
        let JobState::Waiting(check) = state() else {
            unreachable!()
        };
        check
    }

    fn cut(&self, id: JobId) -> String {
        let s = self.lock();
        let view = finished(&s, id);
        assert_eq!(view.state, JobState::Done);
        view.entry_id
    }

    fn cancel(&self, id: JobId) {
        self.lock().jobs.cancel(id);
    }

    fn machine(&self) -> Machine {
        self.lock().machines.get(&self.m).unwrap().clone()
    }

    fn zero(&self, at: [f64; 2]) {
        let zero = PlotterZero {
            own: Some(own(at, ValueFrom::Typed)),
            check: None,
        };
        self.lock().set_plotter_zero(&self.m, zero).unwrap();
    }

    /// The mats and the machines, as they are on the disk.
    fn files(&self) -> [Option<Vec<u8>>; 2] {
        [MATS_FILE, FILE_NAME].map(|f| std::fs::read(self.d.config.path().join(f)).ok())
    }

    /// The grid of the mat as a job on the machine has it.
    fn grid(&self) -> [f64; 2] {
        let s = self.lock();
        let m = s.machines.get(&self.m).unwrap();
        let plotter = s.plotter_on(&m.profile_id, Some(m)).unwrap();
        let grid = &mat(&plotter).grid;
        [grid.origin_x_mm, grid.origin_y_mm]
    }

    fn mat(&self) -> Media {
        let s = self.lock();
        let m = s.machines.get(&self.m).unwrap();
        mat(&s.profiles.plotter(&m.profile_id).unwrap()).clone()
    }

    fn own_mat(&self) -> Option<OwnValue> {
        let mat = self.mat();
        let s = self.lock();
        s.profiles.own_mat_value(&mat, MatField::Zero).cloned()
    }
}

fn mat(p: &PlotterProfile) -> &Media {
    p.media.iter().find(|m| m.id == MAT).unwrap()
}

fn info(s: &Session, id: &str) -> PresetInfo {
    let mut all = s.profiles.plotters();
    all.extend(s.profiles.developer_plotters());
    all.into_iter().find(|p| p.id == id).unwrap()
}

fn add(s: &mut Session, preset: &str) -> MachineId {
    let info = info(s, preset);
    s.machines.add(&info, false)
}

fn own(at: [f64; 2], from: ValueFrom) -> OwnValue {
    OwnValue {
        at: Some(at),
        from,
        on: "2026-02-03".into(),
    }
}

fn candidate(plotter_mm: Option<[f64; 2]>) -> Candidate {
    Candidate {
        mat_id: MAT.into(),
        mat_mm: MAT_AT,
        plotter_mm,
    }
}

fn at(mm: f64) -> Point {
    Point::new(mm, mm)
}

fn cross(planned: f64, moved: [f64; 2]) -> Cross {
    let planned = at(planned);
    Cross { planned, moved }
}

#[track_caller]
fn near(is: [f64; 2], want: [f64; 2]) {
    let near = (0..2).all(|i| (is[i] - want[i]).abs() < 1e-6);
    assert!(near, "{is:?} is not {want:?}");
}

fn middle(r: Rect) -> [f64; 2] {
    let c = r.center();
    [c.x, c.y]
}

fn bytes(job: &FrozenJob) -> &[u8] {
    let Payload::Commands(c) = &job.steps[0].payload else {
        panic!("no commands")
    };
    &c.bytes
}

/// The box of everything the plotter does in `job` but the way there and
/// home, in mm from its zero.
fn drawn(job: &FrozenJob) -> Rect {
    let all = points(bytes(job));
    let cut = all.iter().filter(|p| p[0] > 1.0 && p[1] > 1.0);
    let mut cut = cut.map(|p| Point::new(p[0], p[1]));
    let first = cut.next().unwrap();
    cut.fold(Rect::from_points(first, first), |r, p| r.union_pt(p))
}

/// What the person measures from the printed zero to `cross`, when the
/// plotter starts at `PLOTTER_AT`: the middle of what it cut.
fn measured(job: &FrozenJob) -> [f64; 2] {
    let c = drawn(job).center();
    let tenth = |mm: f64| (mm * 10.0).round() / 10.0;
    [
        tenth(PLOTTER_AT[0] + c.x - MAT_AT[0]),
        tenth(PLOTTER_AT[1] + c.y - MAT_AT[1]),
    ]
}

// ------------------------------------------------------------- the sum

#[test]
fn a_mat_at_12_plus_49_4_minus_50_is_11_4() {
    let got = plotter_from([12.0, 14.5], [49.4, 50.3], &cross(50.0, [0.0; 2])).unwrap();
    assert!((got[0] - 11.4).abs() < 1e-9, "{got:?}");
}

#[test]
fn a_mat_at_14_5_plus_50_3_minus_50_is_14_8() {
    let got = plotter_from([12.0, 14.5], [49.4, 50.3], &cross(50.0, [0.0; 2])).unwrap();
    assert!((got[1] - 14.8).abs() < 1e-9, "{got:?}");
}

#[test]
fn a_cross_at_80_and_110_gives_the_same_value() {
    let bench = Bench::new(CAMEO);
    for planned in PLANNED_MM {
        let (id, job) = bench.cross(at(planned), &candidate(None));
        let seen = cross_of(&job).unwrap();
        assert_eq!(seen, cross(planned, [0.0; 2]));
        near(
            plotter_from(MAT_AT, measured(&job), &seen).unwrap(),
            PLOTTER_AT,
        );
        bench.cancel(id);
    }
}

/// The Cameo 1 has a start of its own in its preset, and the second cross is
/// cut with the values of the first.
#[test]
fn what_was_moved_already_counts() {
    let bench = Bench::new(CAMEO_1);
    let (id, first) = bench.cross(FIRST, &candidate(None));
    let seen = cross_of(&first).unwrap();
    near(seen.moved, [9.0, 1.0]);
    near(measured(&first), [58.4, 51.3]);
    let plotter = plotter_from(MAT_AT, measured(&first), &seen).unwrap();
    near(plotter, PLOTTER_AT);
    bench.cancel(id);

    let (id, second) = bench.cross(SECOND, &candidate(Some(plotter)));
    let seen = cross_of(&second).unwrap();
    assert_eq!(seen.planned, SECOND);
    near(seen.moved, [0.6, -0.3]);
    near(measured(&second), [70.0, 50.0]);
    // Measured again: the same value.
    near(
        plotter_from(MAT_AT, measured(&second), &seen).unwrap(),
        PLOTTER_AT,
    );
    bench.cancel(id);
}

#[test]
fn what_cannot_be_measured_is_refused() {
    let c = cross(50.0, [0.0; 2]);
    for bad in [f64::NAN, f64::INFINITY, -0.1] {
        for (mat, measured) in [
            ([bad, 14.5], [49.4, 50.3]),
            ([12.0, bad], [49.4, 50.3]),
            ([12.0, 14.5], [bad, 50.3]),
            ([12.0, 14.5], [49.4, bad]),
        ] {
            let why = plotter_from(mat, measured, &c).unwrap_err();
            assert!(!why.contains('—') && why.len() > 20, "{why}");
        }
    }
}

/// The question is the window's: the number comes back whatever it is, also
/// one left of the mat.
#[test]
fn a_far_or_negative_zero_is_a_result() {
    let c = cross(50.0, [0.0; 2]);
    let far = plotter_from([12.0, 14.5], [80.0, 20.0], &c).unwrap();
    near(far, [42.0, -15.5]);
    assert!((far[0] - MAT_AT[0]).abs() > ASK_ABOVE_MM);
}

// ------------------------------------------------------------- the job

/// The middle of the cross lies where it was planned, and each line reaches
/// `ARM_MM` to both sides.
#[test]
fn the_second_cross_lies_20_mm_beside_and_does_not_touch() {
    // The Cameo 1 steers the blade itself or not, as its preset says; what is
    // cut besides the lines must not touch either.
    for preset in [CAMEO, CAMEO_1] {
        let bench = Bench::new(preset);
        let c = candidate(Some(PLOTTER_AT));
        let (id, first) = bench.cross(FIRST, &c);
        let (one, moved) = (drawn(&first), cross_of(&first).unwrap().moved);
        bench.cancel(id);
        let (id, second) = bench.cross(SECOND, &c);
        let two = drawn(&second);
        bench.cancel(id);
        near(middle(one), [50.0 + moved[0], 50.0 + moved[1]]);
        near(middle(two), [70.0 + moved[0], 50.0 + moved[1]]);
        for r in [one, two] {
            near([r.width(), r.height()], [2.0 * ARM_MM; 2]);
        }
        assert!(two.x0 - one.x1 > 9.9, "{one:?} {two:?}");
    }
}

/// With the blade steered by FlatCraft a warm-up cut lies left of the cross:
/// the second one stays clear of the first with it.
#[test]
fn a_blade_steered_by_flatcraft_keeps_the_crosses_apart() {
    let bench = Bench::new(CAMEO);
    {
        let mut s = bench.lock();
        let mut p = s.profiles.plotter(CAMEO).unwrap();
        p.id = "own".into();
        p.name = "Own".into();
        p.knife_compensation = flatcraft_device::KnifeCompensation::Host {
            offset_mm: 0.45,
            pivot_threshold_deg: 0.0,
        };
        s.profiles.save_user_plotter(&p, CAMEO).unwrap();
        s.set_machine_preset(&bench.m, "own").unwrap();
    }
    let boxes = [FIRST, SECOND].map(|at| {
        let (id, job) = bench.cross(at, &candidate(None));
        assert_eq!(cross_of(&job).unwrap().planned, at);
        bench.cancel(id);
        let near = points(bytes(&job));
        let near = near
            .into_iter()
            .map(|p| Point::new(p[0], p[1]))
            .filter(|p| (*p - at).hypot() < BESIDE_MM);
        near.fold(Rect::from_center_size(at, (0.0, 0.0)), |r, p| r.union_pt(p))
    });
    assert!(boxes[0].width() > 9.0, "{boxes:?}");
    assert!(boxes[1].x0 - boxes[0].x1 > 4.0, "{boxes:?}");
}

#[test]
fn a_cross_waits_at_the_start_check() {
    let bench = Bench::new(CAMEO);
    let (id, job) = bench.cross(FIRST, &candidate(None));
    assert!(bench.takes.bytes.lock().unwrap().is_empty());
    assert_eq!((&job.name[..], &job.document[..]), (JOB_NAME, JOB_NAME));
    assert_eq!(JOB_NAME, "Cross to line up a mat");
    assert!(job.assistant);
    assert_eq!(job.origin, Origin::User);
    assert_eq!((job.steps.len(), job.mat_id.as_str()), (1, MAT));
    let step = &job.steps[0];
    assert_eq!((step.passes, step.step.material_id.as_str()), (1, PAPER));
    let planned = Calibration::Cross {
        planned_mm: [50.0, 50.0],
    };
    assert_eq!(step.calibration(), Some(&planned));

    let entry = bench.cut(id);
    assert_eq!(*bench.takes.bytes.lock().unwrap(), [bytes(&job)]);
    let log = cutlog::read(bench.d.config.path());
    let e = log.get(&entry).unwrap();
    assert_eq!(e.document, JOB_NAME);
    assert_eq!(e.end, Some(JobEnd::Done));
    assert_eq!(e.calibration, Some(planned));
}

/// A material that is cut from the back is neither asked about nor mirrored:
/// the person measures from the printed zero.
#[test]
fn a_material_cut_from_the_back_changes_nothing() {
    let bench = Bench::new(CAMEO);
    let c = candidate(None);
    let id = queue_cross(&bench.s, &bench.m, &c, FIRST, "heat-transfer-vinyl").unwrap();
    bench.waits(id);
    let job = bench.lock().jobs.frozen(id).unwrap();
    assert_eq!(job.steps[0].step.material_id, "heat-transfer-vinyl");
    near(middle(drawn(&job)), [50.0, 50.0]);
    bench.cancel(id);
}

#[test]
fn a_cross_is_never_the_open_design() {
    let (Shop { d, mut s, .. }, _) = earlier::shop();
    let takes = takes(&d);
    s.use_transports(Box::new(takes.clone()));
    earlier::on(&mut s);
    // A cut of the design, to see that this look finds something.
    let fox = earlier::cut(&mut s);
    assert_eq!(takes.notes.lock().unwrap().last(), Some(&2));
    let ticked = earlier::now(&s).jobs.clone();
    assert_eq!(ticked, std::slice::from_ref(&fox));
    let m = s.destination(s.doc().id()).unwrap().machine.unwrap().id;
    let text = |d: &Document| serde_json::to_string(d).unwrap();
    let (doc, id) = (text(&s.doc().document), s.doc().id());
    let before = (s.doc().dirty, s.doc().revision(), s.doc().last_sent_rev());
    let offered = |s: &Session| {
        let offers = Look::of(s).unwrap().offers();
        offers.into_iter().map(|o| o.id).collect::<Vec<_>>()
    };
    assert_eq!(offered(&s), ticked);
    let last_time = s.last_good_cut(id).map(|e| e.id);

    let s = Mutex::new(s);
    let bench = Bench { d, s, m, takes };
    let cross = queue_cross(&bench.s, &bench.m, &candidate(None), FIRST, VINYL).unwrap();
    let check = bench.waits(cross);
    let said = check.info.join(" ");
    assert!(!said.contains("cut"), "{said}");
    let job = bench.lock().jobs.frozen(cross).unwrap();
    assert!(job.at_click.is_none() && job.path.is_none() && job.designs.is_empty());
    assert_eq!(not_kept(&job), Some(NotKept::Assistant));
    let entry = bench.cut(cross);

    let mut s = bench.lock();
    s.follow_tools();
    s.follow_machines();
    // The open design.
    assert_eq!(s.docs.len(), 1);
    assert_eq!(s.doc().id(), id);
    assert_eq!(text(&s.doc().document), doc);
    let after = (s.doc().dirty, s.doc().revision(), s.doc().last_sent_rev());
    assert_eq!(after, before);
    assert_eq!(job_offer(&job, None, Some(s.doc())), JobOffer::None);
    // The log.
    let log = cutlog::read(bench.d.config.path());
    let e = log.get(&entry).unwrap();
    let why = e.rateable().unwrap_err();
    assert!(why.contains("cross") && !why.contains("offset"), "{why}");
    assert!(!e.is_design_cut());
    assert_eq!(s.last_good_cut(id).map(|e| e.id), last_time);
    // Nothing to run again and no design under Recent.
    let config = bench.d.config.path();
    assert!(stored::path(config, &fox).unwrap().exists());
    assert!(!stored::path(config, &entry).unwrap().exists());
    // No earlier cut, neither ticked nor to tick, not even while it is cut.
    assert_eq!(earlier::now(&s).jobs, ticked);
    assert_eq!(offered(&s), ticked);
    assert!(outlines::path(config, &fox).unwrap().exists());
    assert!(!outlines::path(config, &entry).unwrap().exists());
    assert_eq!(files_in(&config.join(begun::DIR)), 0);
    assert_eq!(*bench.takes.notes.lock().unwrap(), [2, 1]);
}

#[test]
fn a_cross_counts_for_the_metres_of_the_blade() {
    let bench = Bench::new(CAMEO);
    {
        let mut s = bench.lock();
        let m = s.machines.list.iter_mut().find(|m| m.id == bench.m);
        m.unwrap().new_blade_at = Some("2026-01-01T00:00:00Z".into());
        s.machines.save(bench.d.config.path()).unwrap();
    }
    let cut = || {
        let log = cutlog::read(bench.d.config.path());
        blade_cut_m(&log, &bench.machine(), None).unwrap()
    };
    assert!(cut() < 1e-9);
    let (id, _) = bench.cross(FIRST, &candidate(None));
    bench.cut(id);
    assert!((cut() - 0.02).abs() < 0.002, "{}", cut());
}

/// A cross that broke off is in the log and asks for nothing.
#[test]
fn a_cross_that_failed_is_no_earlier_cut() {
    let bench = Bench::new(CAMEO);
    *bench.takes.fails.lock().unwrap() = Some("The cable is out.".into());
    let (id, _) = bench.cross(FIRST, &candidate(None));
    let view = finished(&bench.lock(), id);
    assert!(matches!(view.state, JobState::Failed(_)));
    assert_eq!(*bench.takes.notes.lock().unwrap(), [0]);
    let config = bench.d.config.path();
    let log = cutlog::read(config);
    let e = log.get(&view.entry_id).unwrap();
    assert!(matches!(e.end, Some(JobEnd::Failed { .. })), "{e:?}");
    assert_eq!(files_in(&config.join(begun::DIR)), 0);
    assert_eq!(files_in(&config.join(outlines::DIR)), 0);
}

#[test]
fn it_uses_the_tool_in_the_machine() {
    let bench = Bench::new(CAMEO);
    // Without a list of tools: what the last job had in it.
    for tool in [Tool::Blade, Tool::Pen] {
        {
            let mut s = bench.lock();
            let m = s.machines.list.iter_mut().find(|m| m.id == bench.m);
            m.unwrap().remembered.tool = Some(tool);
            s.machines.save(bench.d.config.path()).unwrap();
        }
        let (id, job) = bench.cross(FIRST, &candidate(None));
        assert_eq!(job.steps[0].tool.tool(), tool);
        assert_eq!(job.steps[0].passes, 1);
        bench.cancel(id);
    }
    // With one: the tool that is in, also when a cut went well with another.
    let tools = {
        let mut s = bench.lock();
        let blade = NewTool::Blade {
            numbered_cap: false,
            angle_deg: 60.0,
            offset_mm: 0.45,
            name: "60".into(),
        };
        let pen = NewTool::Pen {
            name: "Red".into(),
            speed: 4,
            force: 7,
        };
        let blade = s.add_tool(&bench.m, blade, Some(45.0)).unwrap();
        let pen = s.add_tool(&bench.m, pen, None).unwrap();
        let first = s.machines.get(&bench.m).unwrap().tools[0].id.clone();
        [(blade, Tool::Blade), (pen, Tool::Pen), (first, Tool::Blade)]
    };
    for (tool, kind) in tools {
        bench.lock().put_tool_in(&bench.m, &tool).unwrap();
        let (id, job) = bench.cross(FIRST, &candidate(None));
        let step = &job.steps[0];
        assert_eq!((step.tool.tool(), &step.tool_id), (kind, &Some(tool)));
        if kind == Tool::Pen {
            assert_eq!((step.speed, step.force), (4, 7));
        }
        let check = bench.waits(id);
        let asks = check.hand_actions.join(" ");
        assert!(!asks.contains("Take out"), "{asks}");
        bench.cancel(id);
    }
}

#[test]
fn the_material_is_the_last_one_of_the_machine() {
    let bench = Bench::new(CAMEO);
    assert_eq!(material_for(&bench.lock(), &bench.m), PAPER);
    let set = |id: &str| {
        let mut s = bench.lock();
        let m = s.machines.list.iter_mut().find(|m| m.id == bench.m);
        m.unwrap().remembered.material_id = Some(id.into());
    };
    set(VINYL);
    assert_eq!(material_for(&bench.lock(), &bench.m), VINYL);
    // One that is gone.
    set("nothing-like-this");
    assert_eq!(material_for(&bench.lock(), &bench.m), PAPER);
}

/// FlatCraft never cuts with a force nobody knows, so such a material is
/// neither offered nor cut.
#[test]
fn a_material_without_data_is_not_taken() {
    let bench = Bench::new(CAMEO);
    let no_start = |t: String| t.split("[[start]]").next().unwrap().to_string();
    let id = "own-mystery-0001";
    own_type(bench.d.config.path(), PAPER, id, "Mystery", no_start);
    {
        let mut s = bench.lock();
        s.reload_materials();
        let m = s.machines.list.iter_mut().find(|m| m.id == bench.m);
        m.unwrap().remembered.material_id = Some(id.into());
        assert_eq!(material_for(&s, &bench.m), PAPER);
    }
    let e = queue_cross(&bench.s, &bench.m, &candidate(None), FIRST, id).unwrap_err();
    assert_eq!(e, CommandError::Refused(NO_DATA.into()));
    assert!(bench.lock().jobs.jobs().is_empty());
}

// ------------------------------------------------------------- refusals

#[test]
fn a_roll_a_file_and_an_export_are_refused_with_why() {
    for preset in [
        "file-output-gpgl-cameo2",
        "cricut-design-space-svg",
        "test-machine",
    ] {
        let bench = Bench::new(preset);
        bench.lock().prefs.developer = true;
        let mut c = candidate(None);
        // Whatever mat it has: the machine is the reason.
        c.mat_id = {
            let s = bench.lock();
            s.profiles.plotter(preset).unwrap().media[0].id.clone()
        };
        let before = bench.files();
        let Err(CommandError::Refused(why)) = bench.queue(FIRST, &c) else {
            panic!("{preset} cuts a cross")
        };
        assert!(why.contains("USB"), "{preset}: {why}");
        c.plotter_mm = Some(PLOTTER_AT);
        let why = save(&mut bench.lock(), &bench.m, &c, true).unwrap_err();
        assert!(why.contains("USB"), "{preset}: {why}");
        assert_eq!(bench.files(), before, "{preset}");
        assert!(bench.lock().jobs.jobs().is_empty());
    }
    let bench = Bench::new(CAMEO);
    let mut c = candidate(Some(PLOTTER_AT));
    c.mat_id = ROLL.into();
    let before = bench.files();
    let Err(CommandError::Refused(why)) = bench.queue(FIRST, &c) else {
        panic!("a cross on a roll")
    };
    assert!(why.contains("roll"), "{why}");
    let why = save(&mut bench.lock(), &bench.m, &c, true).unwrap_err();
    assert!(why.contains("roll"), "{why}");
    assert_eq!(bench.files(), before);
    c.mat_id = "nothing-like-this".into();
    assert!(bench.queue(FIRST, &c).is_err());
    let gone = MachineId("m-gone".into());
    assert!(queue_cross(&bench.s, &gone, &candidate(None), FIRST, PAPER).is_err());
    let no_material = queue_cross(&bench.s, &bench.m, &candidate(None), FIRST, "nope");
    assert!(no_material.is_err());
    assert!(bench.lock().jobs.jobs().is_empty(), "nothing is queued");
}

#[test]
fn a_cross_outside_the_area_is_refused_before_it_is_queued() {
    let bench = Bench::new(CAMEO);
    // The area starts at 5 mm, and the cross reaches 5 mm to each side.
    for (at, fits) in [
        (Point::new(9.0, 50.0), false),
        (Point::new(50.0, 9.0), false),
        (Point::new(296.0, 50.0), false),
        (Point::new(50.0, 900.0), false),
        (Point::new(f64::NAN, 50.0), false),
        (Point::new(10.5, 10.5), true),
    ] {
        let queued = bench.queue(at, &candidate(None));
        match (queued, fits) {
            (Ok(id), true) => {
                bench.waits(id);
                bench.cancel(id);
            }
            (Err(CommandError::Refused(why)), false) => {
                assert!(why.contains("cross"), "{why}");
                assert!(bench.lock().jobs.jobs().is_empty());
            }
            (other, _) => panic!("{at:?}: {other:?}"),
        }
    }
    // The area is that of the candidate: with a plotter that starts far in,
    // the left of the mat is out of reach.
    let far = candidate(Some([70.0, 14.8]));
    assert!(bench.queue(FIRST, &far).is_err());
}

#[test]
fn values_that_cannot_be_are_refused_before_the_cut() {
    let bench = Bench::new(CAMEO);
    for (mat_mm, plotter_mm) in [
        ([f64::NAN, 14.5], None),
        ([900.0, 14.5], None),
        (MAT_AT, Some([f64::NAN, 14.8])),
        (MAT_AT, Some([900.0, 14.8])),
    ] {
        let c = Candidate {
            mat_mm,
            plotter_mm,
            ..candidate(None)
        };
        assert!(bench.queue(FIRST, &c).is_err(), "{c:?}");
        let before = bench.files();
        assert!(save(&mut bench.lock(), &bench.m, &c, true).is_err());
        assert_eq!(bench.files(), before, "{c:?}");
    }
    assert!(bench.lock().jobs.jobs().is_empty());
}

// ------------------------------------------------------------- saving

#[test]
fn nothing_is_saved_before_fits() {
    let bench = Bench::new(CAMEO);
    {
        let mut s = bench.lock();
        let blade = NewTool::Blade {
            numbered_cap: false,
            angle_deg: 60.0,
            offset_mm: 0.45,
            name: "60".into(),
        };
        s.add_tool(&bench.m, blade, Some(45.0)).unwrap();
    }
    let mat = bench.mat();
    let typed = Some(own([12.0, 14.0], ValueFrom::Typed));
    (bench.lock().profiles)
        .set_mat_value(&mat, MatField::Zero, typed.clone())
        .unwrap();
    let before = bench.files();
    assert!(before.iter().all(Option::is_some));
    let machine = bench.machine();
    for (at, plotter) in [(FIRST, None), (SECOND, Some(PLOTTER_AT))] {
        let (id, _) = bench.cross(at, &candidate(plotter));
        assert_eq!(bench.files(), before);
        bench.cut(id);
        assert_eq!(bench.files(), before);
        assert_eq!(bench.machine(), machine);
        assert_eq!(bench.own_mat(), typed);
        near(bench.grid(), [0.0; 2]);
    }
    assert_eq!(bench.takes.bytes.lock().unwrap().len(), 2);

    // The first cross alone: nothing was measured.
    assert!(save(&mut bench.lock(), &bench.m, &candidate(None), false).is_err());
    assert_eq!(bench.files(), before);

    let saved = save(
        &mut bench.lock(),
        &bench.m,
        &candidate(Some(PLOTTER_AT)),
        true,
    );
    assert_eq!(saved, Ok(0));
    near(bench.grid(), [0.6, -0.3]);
    let on = jiff::ZonedDateTime::now().date().to_string();
    let read = Machines::read(bench.d.config.path()).unwrap();
    let zero = read.get(&bench.m).unwrap().zero.clone();
    let value = zero.own.unwrap();
    assert_eq!(
        (value.at, value.from),
        (Some(PLOTTER_AT), ValueFrom::Measured)
    );
    assert_eq!(value.on, on);
    let check = zero.check.unwrap();
    assert_eq!((check.plotter_mm, check.mat_mm), (PLOTTER_AT, MAT_AT));
    assert_eq!((check.mat_id.as_str(), check.on), (MAT, on.clone()));
    let value = bench.own_mat().unwrap();
    assert_eq!((value.at, value.from), (Some(MAT_AT), ValueFrom::Typed));
    assert_eq!(value.on, on);
    // As the next start reads it.
    let again = ProfileStore::load_with(bench.d.config.path(), "").unwrap();
    assert_eq!(
        again.own_mat_value(&mat, MatField::Zero).unwrap().at,
        Some(MAT_AT)
    );
}

/// The zero a cross was cut with is the one that is saved.
#[test]
fn what_is_saved_is_what_was_cut() {
    for (shipped, zero) in [
        (String::new(), None),
        (values(true), None),
        (values(true), Some([14.0, 14.0])),
        (String::new(), Some([14.0, 14.0])),
    ] {
        let bench = Bench::with(CAMEO, &shipped);
        if let Some(at) = zero {
            bench.zero(at);
        }
        // Without a value, with a shipped and with an own one: the same.
        let (id, first) = bench.cross(FIRST, &candidate(None));
        let seen = cross_of(&first).unwrap();
        let plotter = plotter_from(MAT_AT, measured(&first), &seen).unwrap();
        near(plotter, PLOTTER_AT);
        bench.cancel(id);

        let c = candidate(Some(PLOTTER_AT));
        let (id, second) = bench.cross(SECOND, &c);
        bench.cancel(id);
        save(&mut bench.lock(), &bench.m, &c, true).unwrap();
        near(bench.grid(), cross_of(&second).unwrap().moved);
        near(bench.grid(), [0.6, -0.3]);
        let check = bench.machine().zero.check.unwrap();
        assert_eq!((check.plotter_mm, check.mat_mm), (PLOTTER_AT, MAT_AT));
    }
}

#[test]
fn a_shipped_value_that_fits_is_not_copied() {
    let bench = Bench::with(CAMEO, &values(true));
    let c = candidate(Some(PLOTTER_AT));
    save(&mut bench.lock(), &bench.m, &c, true).unwrap();
    let zero = bench.machine().zero;
    assert_eq!(zero.own, None);
    assert!(zero.check.is_some());
    assert_eq!(bench.own_mat(), None);
    assert_eq!(bench.files()[0], None, "no file of the mats");
    // Another mat of the same size: only that one is the person's.
    let mut c = candidate(Some(PLOTTER_AT));
    c.mat_mm = [14.0, 14.5];
    save(&mut bench.lock(), &bench.m, &c, true).unwrap();
    assert_eq!(bench.own_mat().unwrap().at, Some([14.0, 14.5]));
    assert_eq!(bench.machine().zero.own, None);
}

/// A start somebody set by hand hides the shipped value of the plotter, so
/// the same number has to be written when it was measured.
#[test]
fn a_start_set_by_hand_gives_way_to_what_was_measured() {
    let bench = Bench::with(CAMEO, &values(true));
    {
        let mut s = bench.lock();
        let mut p = s.profiles.plotter(CAMEO).unwrap();
        p.id = "own".into();
        p.name = "Own".into();
        let mat = p.media.iter_mut().find(|m| m.id == MAT).unwrap();
        mat.grid.origin_x_mm = 3.0;
        mat.grid.width_mm = 290.0;
        s.profiles.save_user_plotter(&p, CAMEO).unwrap();
        s.set_machine_preset(&bench.m, "own").unwrap();
    }
    near(bench.grid(), [3.0, 0.0]);
    let (id, first) = bench.cross(FIRST, &candidate(None));
    let seen = cross_of(&first).unwrap();
    near(seen.moved, [3.0, 0.0]);
    near(
        plotter_from(MAT_AT, measured(&first), &seen).unwrap(),
        PLOTTER_AT,
    );
    bench.cancel(id);
    let c = candidate(Some(PLOTTER_AT));
    let (id, second) = bench.cross(SECOND, &c);
    near(cross_of(&second).unwrap().moved, [0.6, -0.3]);
    bench.cancel(id);
    save(&mut bench.lock(), &bench.m, &c, true).unwrap();
    near(bench.grid(), [0.6, -0.3]);
    assert_eq!(bench.machine().zero.own.unwrap().at, Some(PLOTTER_AT));
}

/// Only a cross that fitted is a check, and one from before stays.
#[test]
fn only_a_cross_that_fits_is_a_check() {
    let bench = Bench::new(CAMEO);
    let c = candidate(Some(PLOTTER_AT));
    save(&mut bench.lock(), &bench.m, &c, false).unwrap();
    assert_eq!(bench.machine().zero.check, None);
    assert_eq!(bench.machine().zero.own.unwrap().at, Some(PLOTTER_AT));
    save(&mut bench.lock(), &bench.m, &c, true).unwrap();
    let check = bench.machine().zero.check;
    assert!(check.is_some());
    save(
        &mut bench.lock(),
        &bench.m,
        &candidate(Some([14.0, 14.8])),
        false,
    )
    .unwrap();
    assert_eq!(bench.machine().zero.check, check);
}

#[test]
fn a_failed_save_leaves_both_values() {
    for before in [None, Some([12.0, 14.0])] {
        let bench = Bench::new(CAMEO);
        bench.zero([14.0, 14.8]);
        let mat = bench.mat();
        let typed = before.map(|at| own(at, ValueFrom::Typed));
        if typed.is_some() {
            (bench.lock().profiles)
                .set_mat_value(&mat, MatField::Zero, typed.clone())
                .unwrap();
        }
        let grid = bench.grid();
        // The second file cannot be read, so it is not written either.
        let file = bench.d.config.path().join(FILE_NAME);
        std::fs::write(&file, "machine = 3").unwrap();
        let c = candidate(Some(PLOTTER_AT));
        let why = save(&mut bench.lock(), &bench.m, &c, true).unwrap_err();
        assert!(why.contains("could not be saved"), "{why}");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "machine = 3");
        assert_eq!(bench.own_mat(), typed);
        assert_eq!(bench.machine().zero.own.unwrap().at, Some([14.0, 14.8]));
        near(bench.grid(), grid);
        let read = ProfileStore::load_with(bench.d.config.path(), "").unwrap();
        let now = read.own_mat_value(&mat, MatField::Zero).cloned();
        assert_eq!(now, typed, "on the disk");
    }
}

/// A job that waits keeps the place it was made for, and the window can say
/// how many do.
#[test]
fn waiting_jobs_are_counted() {
    let bench = Bench::new(CAMEO);
    let (id, _) = bench.cross(FIRST, &candidate(None));
    let c = candidate(Some(PLOTTER_AT));
    let waiting = save(&mut bench.lock(), &bench.m, &c, false);
    assert_eq!(waiting, Ok(1));
    bench.cancel(id);
}

// ------------------------------------------------------------- the log

/// The cut log of 0.6.0, with an offset series, and a cross after it.
#[test]
fn a_log_of_0_6_0_loads() {
    let bench = Bench::new(CAMEO);
    let file = bench.d.config.path().join(cutlog::FILE);
    let series = r#""calibration":{"kind":"offset_series","offsets_mm":[0.25,0.3]},"target""#;
    let old = format!(
        "{}\n{}\n",
        crate::cut_log::LINE_0_1_0,
        crate::cut_log::LINE_0_2_0.replacen(r#""target""#, series, 1),
    );
    std::fs::write(&file, &old).unwrap();
    let (id, _) = bench.cross(FIRST, &candidate(None));
    let entry = bench.cut(id);
    let log = cutlog::read(bench.d.config.path());
    assert_eq!(log.diagnostics.len(), 0, "{:?}", log.diagnostics);
    assert_eq!(log.entries.len(), 3);
    assert_eq!(log.entries[0].calibration, None);
    let offsets_mm = vec![0.25, 0.3];
    let series = Calibration::OffsetSeries { offsets_mm };
    assert_eq!(log.entries[1].calibration, Some(series));
    assert_eq!(log.entries[2].id, entry);
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(text.starts_with(&old), "the old lines are untouched");
    let line = text.lines().last().unwrap();
    let cross = r#""calibration":{"kind":"cross","planned_mm":[50.0,50.0]}"#;
    assert!(line.contains(cross), "{line}");
    let mut s = bench.lock();
    let h = run(&mut s, "job.history", json!({}));
    assert_eq!(h["entries"][0]["calibration"]["kind"], "cross", "{h}");
}
