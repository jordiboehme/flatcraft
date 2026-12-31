//! A job knows the tool of each step: the start check asks for it, a waiting
//! job keeps it, the log counts the metres of each blade.

use crate::common;

use std::rc::Rc;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use common::kept::{edit_json, entry, pack, rehash, unpack};
use common::{Dirs, dirs, import_svg, run, session};
use flatcraft_core::document::{StepId, Tool, ToolLike};
use flatcraft_device::bytelog::ByteLog;
use flatcraft_device::gpgl::CheckedJob;
use flatcraft_device::{Checkpoint, PlotterProfile, RunControl, SendReport, Transport};
use flatcraft_device::{PresetInfo, ProfileStore, TransportError};
use flatcraft_engine::Preferences;
use flatcraft_engine::cutlog::{self, CutEntry, LoggedStep};
use flatcraft_engine::jobs::again as repeat;
use flatcraft_engine::jobs::check::{
    STARTS_AT_ORIGIN, hand_actions, setup_after, starts_by_itself,
};
use flatcraft_engine::jobs::runner::OutputFolder;
use flatcraft_engine::jobs::stored::{self, Logged, Unusable};
use flatcraft_engine::jobs::{
    Check, FrozenJob, JobId, JobState, Payload, Setup, StepState, ToolLine, TransportFactory,
    freeze,
};
use flatcraft_engine::machine_tools::{FIRST_BLADE, NewTool, RemovedTool, ToolChange};
use flatcraft_engine::machines::{Machine, MachineId, Machines, blade_cut_m};
use flatcraft_engine::materials::{Backing, StepAnswer, Through};
use flatcraft_engine::session::{Origin, Session};
use flatcraft_materials::record::BladeAge;
use serde_json::{Value, json};

const JINKA: &str = "jinka-xl-pro-721";
const CAMEO: &str = "silhouette-cameo-2";
const GPGL: &str = "file-output-gpgl-cameo2";
const ID: &str = "18c2f-7";
const SQUARE: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="20mm" height="20mm" viewBox="0 0 20 20"><rect width="20" height="20"/></svg>"#;

// ------------------------------------------------------------- the bench

#[derive(Default)]
struct Sent {
    bytes: Vec<Vec<u8>>,
    /// The next send breaks off.
    fail: bool,
    /// Sends wait before their only checkpoint.
    hold: bool,
    preset: Option<PlotterProfile>,
}

/// Transports that open nothing and keep what they were given.
#[derive(Clone, Default)]
struct Fake(Arc<(Mutex<Sent>, Condvar)>);

impl Fake {
    fn with<R>(&self, f: impl FnOnce(&mut Sent) -> R) -> R {
        let r = f(&mut self.0.0.lock().unwrap());
        self.0.1.notify_all();
        r
    }
}

impl Transport for Fake {
    fn send_job(
        &mut self,
        job: &CheckedJob,
        _name: &str,
        _log: &mut ByteLog,
        ctl: &mut dyn RunControl,
    ) -> Result<SendReport, TransportError> {
        self.with(|s| s.bytes.push(job.bytes.clone()));
        ctl.progress(0.5);
        let guard = self.0.0.lock().unwrap();
        let wait = Duration::from_secs(10);
        let (guard, out) = self
            .0
            .1
            .wait_timeout_while(guard, wait, |s| s.hold)
            .unwrap();
        drop(guard);
        assert!(!out.timed_out(), "the send was never let go");
        if ctl.checkpoint() == Checkpoint::Stop {
            return Err(TransportError::Stopped);
        }
        if self.with(|s| std::mem::take(&mut s.fail)) {
            return Err(TransportError::Io("cut off".into()));
        }
        Ok(SendReport {
            files: Vec::new(),
            bytes_sent: job.bytes.len(),
            end_confirmed: true,
        })
    }
}

impl TransportFactory for Fake {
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
        self.with(|s| s.preset.clone())
    }
}

struct Bench {
    d: Rc<Dirs>,
    s: Session,
    m: MachineId,
    fake: Fake,
}

/// A machine of the preset `id` with a design of one square, on transports
/// that open nothing.
fn bench(id: &str) -> Bench {
    let d = dirs();
    let mut s = session(&d);
    let m = if id == GPGL {
        s.machines.for_profile(GPGL).unwrap().id.clone()
    } else {
        let preset = s.profiles.plotters().into_iter().find(|p| p.id == id);
        let preset = preset.unwrap_or_else(|| PresetInfo {
            id: id.into(),
            name: "Bench".into(),
            system: true,
            inherits: None,
            simulator: false,
            developer: true,
            import_hint: None,
        });
        s.machines.add(&preset, false)
    };
    s.machines.save(d.config.path()).unwrap();
    window(Rc::new(d), s, m)
}

/// A window with the session `s`: transports that open nothing, and a design
/// of one square for the machine `m`.
fn window(d: Rc<Dirs>, mut s: Session, m: MachineId) -> Bench {
    let fake = Fake::default();
    s.use_transports(Box::new(fake.clone()));
    let id = s.machines.get(&m).unwrap().profile_id.clone();
    let mut b = Bench { d, s, m, fake };
    run(&mut b.s, "job.set_plotter", json!({ "id": id }));
    import_svg(&mut b.s, "square", SQUARE);
    b.values(1);
    b
}

impl Bench {
    /// Another window on the same machines, or this one after a restart.
    fn window(&self) -> Bench {
        let dir = self.d.config.path().to_path_buf();
        let profiles = ProfileStore::load(&dir).unwrap();
        let s = Session::new(profiles, Preferences::default(), false, dir);
        window(Rc::clone(&self.d), s, self.m.clone())
    }

    /// The step of the design draws with a pen of no name.
    fn any_pen(&mut self) {
        let step = self.step_mut(1);
        step.tool = Tool::Pen;
        step.forget_tool();
    }

    /// The step of the design cuts with the blade `id`.
    fn cuts_with(&mut self, id: &str) {
        self.step_mut(1).tool = Tool::Blade;
        self.pick(1, id);
    }

    /// [`Bench::window`] with this design's cap setting, cutting with `id`.
    fn window_like(&self, id: &str) -> Bench {
        let setting = self.s.doc().document.job.primary().blade_setting;
        let mut b = self.window();
        b.cuts_with(id);
        b.step_mut(1).blade_setting = setting;
        b
    }

    /// What the check of the design asks to take out and put in, now.
    fn asks(&self) -> Option<String> {
        let id = self.s.jobs.submit(self.frozen());
        let c = self.check(id, 0);
        self.s.jobs.cancel(id);
        self.until("cancelled", id, |s| *s == JobState::Cancelled);
        swap(&c.hand_actions).map(str::to_string)
    }

    fn values(&mut self, step: u32) {
        let what = json!({ "id": step, "speed": 5, "force": 10, "passes": 1 });
        run(&mut self.s, "steps.set", what);
    }

    /// Another step with a square of its own; its id.
    fn step(&mut self, tool: &str) -> u32 {
        let last = self.s.doc().document.job.steps.last().unwrap().id.0;
        let what = json!({ "tool": tool, "after": last });
        let id = run(&mut self.s, "steps.add", what)["id"].as_u64().unwrap();
        let object = import_svg(&mut self.s, "more", SQUARE);
        run(
            &mut self.s,
            "object.set_step",
            json!({ "ids": [object], "step": id }),
        );
        self.values(id as u32);
        self.step_mut(id as u32).forget_tool();
        id as u32
    }

    fn step_mut(&mut self, id: u32) -> &mut flatcraft_core::document::Step {
        self.s.doc_mut().document.job.step_mut(StepId(id)).unwrap()
    }

    /// The person picks the tool `tool` for step `id`.
    fn pick(&mut self, id: u32, tool: &str) {
        self.step_mut(id).tool_id = Some(tool.into());
    }

    fn blade(&mut self, angle_deg: f64, offset_mm: f64) -> String {
        let new = NewTool::Blade {
            numbered_cap: false,
            angle_deg,
            offset_mm,
            name: format!("{angle_deg}° blade"),
        };
        self.s.add_tool(&self.m, new, Some(45.0)).unwrap()
    }

    fn pen(&mut self, name: &str) -> String {
        let new = NewTool::Pen {
            name: name.into(),
            speed: 5,
            force: 10,
        };
        self.s.add_tool(&self.m, new, Some(45.0)).unwrap()
    }

    /// The blade that was there before the list.
    fn first(&self) -> String {
        self.machine().tools[0].id.clone()
    }

    fn machine(&self) -> Machine {
        self.s.machines.get(&self.m).unwrap().clone()
    }

    /// The machine as the file has it.
    fn saved(&self) -> Machine {
        let all = Machines::read(self.d.config.path()).unwrap();
        all.get(&self.m).unwrap().clone()
    }

    /// The job of the design. A cap setting of the material is left out, so
    /// the lines of the check are about the tools; one of a step stays.
    fn frozen(&self) -> FrozenJob {
        let mut job = freeze(&self.s, self.s.doc().id(), &self.machine(), None, None)
            .unwrap_or_else(|e| panic!("freeze failed: {e}"));
        for step in &mut job.steps {
            if step.step.blade_setting.is_none() {
                step.tool = ToolLine::of(step.step.tool, None, None)
                    .named(step.tool.name().map(str::to_string));
            }
        }
        job
    }

    fn until(&self, what: &str, id: JobId, f: impl Fn(&JobState) -> bool) -> JobState {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let state = self.s.jobs.get(id).unwrap().state;
            if f(&state) {
                return state;
            }
            assert!(Instant::now() < deadline, "never {what}: {state:?}");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    /// Waits for the check of step `i`.
    fn check(&self, id: JobId, i: usize) -> Check {
        let at = |s: &JobState| matches!(s, JobState::Waiting(c) if c.step_index == i);
        match self.until("a check", id, at) {
            JobState::Waiting(c) => c,
            _ => unreachable!(),
        }
    }

    fn start(&self, id: JobId) {
        self.s.jobs.start(id, Origin::User, false).unwrap();
    }

    fn ended(&self, id: JobId) -> JobState {
        self.until("the end", id, |s| !s.is_active());
        self.s.jobs.wait_finished(id).unwrap().state
    }

    /// Runs `job` to its end with a go at every check; the checks.
    fn run(&self, job: FrozenJob) -> Vec<Check> {
        let n = job.steps.len();
        let id = self.s.jobs.submit(job);
        let mut checks = Vec::new();
        for i in 0..n {
            let c = self.check(id, i);
            if c.changed_since.is_empty() {
                self.start(id);
            } else {
                let jobs = &self.s.jobs;
                jobs.start_as_then(id, c.number, i, &c.reason, &c.changed_since, Origin::User)
                    .unwrap();
            }
            checks.push(c);
        }
        assert_eq!(self.ended(id), JobState::Done);
        checks
    }

    fn sent(&self) -> Vec<Vec<u8>> {
        self.fake.with(|s| s.bytes.clone())
    }

    fn metres(&self, blade: Option<&str>) -> Option<f64> {
        blade_cut_m(&self.s.cut_log(), &self.machine(), blade)
    }
}

/// Waits until `f` holds, and says what never came when it takes too long.
fn wait_until(what: &str, f: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !f() {
        assert!(Instant::now() < deadline, "never {what}");
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn bytes(job: &FrozenJob) -> Vec<Vec<u8>> {
    let of = |p: &Payload| match p {
        Payload::Commands(c) => c.bytes.clone(),
        other => panic!("{other:?}"),
    };
    job.steps.iter().map(|s| of(&s.payload)).collect()
}

/// The line that swaps the tool.
fn swap(lines: &[String]) -> Option<&str> {
    let mut all = lines.iter().filter(|l| l.starts_with("Take out"));
    let one = all.next();
    assert_eq!(all.next(), None, "{lines:?}");
    one.map(String::as_str)
}

fn near(a: Option<f64>, b: f64) {
    assert!(a.is_some_and(|a| (a - b).abs() < 1e-6), "{a:?} is not {b}");
}

// -------------------------------------------------------- the start check

#[test]
fn the_check_names_the_tool() {
    let mut b = bench(JINKA);
    let sixty = b.blade(60.0, 0.38);
    let fine = b.pen("Fineliner 0.4");
    let (two, three, four) = (b.step("blade"), b.step("pen"), b.step("blade"));
    let first = b.first();
    b.pick(1, &first);
    b.pick(two, &sixty);
    b.pick(three, &fine);
    b.pick(four, &sixty);
    b.step_mut(four).blade_setting = Some(3);
    let job = b.frozen();
    let line = |i: usize| {
        let lines = hand_actions(&setup_after(&job, i - 1), &job, i);
        swap(&lines).unwrap().to_string()
    };
    assert_eq!(line(1), "Take out the 45° blade and put in the 60° blade.");
    assert_eq!(line(2), "Take out the 60° blade and put in Fineliner 0.4.");
    assert_eq!(line(3), "Take out Fineliner 0.4 and put in the 60° blade.");
    // The machine knows what is in it before the first step.
    assert_eq!(swap(&hand_actions(&job.previous, &job, 0)), None);
    b.s.put_tool_in(&b.m.clone(), &fine).unwrap();
    let job = b.frozen();
    assert_eq!(
        swap(&hand_actions(&job.previous, &job, 0)),
        Some("Take out Fineliner 0.4 and put in the 45° blade.")
    );
    // The tool line names it too, also where nothing changes.
    let names: Vec<Option<&str>> = job.steps.iter().map(|s| s.tool.name()).collect();
    assert_eq!(
        names,
        [
            Some("45° blade"),
            Some("60° blade"),
            Some("Fineliner 0.4"),
            Some("60° blade")
        ]
    );
    // The list of steps says the same before anything is sent.
    let listed = run(&mut b.s, "steps.list", json!({}));
    let said = listed["steps"][1]["hand_actions"].to_string();
    assert!(said.contains("put in the 60° blade"), "{said}");
}

#[test]
fn a_pen_of_no_name_is_any_pen() {
    let mut b = bench(JINKA);
    let fine = b.pen("Fineliner 0.4");
    let brush = b.pen("Brush");
    let ids = [b.step("pen"), b.step("pen"), b.step("pen"), b.step("pen")];
    b.pick(ids[1], &fine);
    b.pick(ids[2], &brush);
    let job = b.frozen();
    let line = |i: usize| {
        let lines = hand_actions(&setup_after(&job, i - 1), &job, i);
        swap(&lines).map(str::to_string)
    };
    let some = |s: &str| Some(s.to_string());
    assert_eq!(line(1), some("Take out the 45° blade and put in the pen."));
    assert_eq!(line(2), some("Take out the pen and put in Fineliner 0.4."));
    assert_eq!(line(3), some("Take out Fineliner 0.4 and put in Brush."));
    assert_eq!(line(4), None, "any pen will do");
}

#[test]
fn without_names_the_check_reads_as_before() {
    let mut b = bench(CAMEO);
    let two = b.step("pen");
    let three = b.step("blade");
    let four = b.step("blade");
    let lines = |b: &Bench, i: usize| {
        let job = b.frozen();
        assert!(job.steps.iter().all(|s| s.tool.name().is_none()));
        assert!(job.steps.iter().all(|s| s.tool_id.is_none()));
        let mut lines = hand_actions(&setup_after(&job, i - 1), &job, i);
        lines.retain(|l| !l.contains("mat"));
        lines
    };
    assert_eq!(lines(&b, 1), ["Take out the blade and put in the pen."]);
    b.step_mut(two).material_colour = Some([255, 0, 0]);
    assert_eq!(lines(&b, 1), ["Take out the blade and put in the red pen."]);
    assert_eq!(lines(&b, 2), ["Take out the pen and put in the blade."]);
    b.step_mut(three).blade_setting = Some(3);
    b.step_mut(four).blade_setting = Some(5);
    assert_eq!(
        lines(&b, 2),
        ["Take out the pen and put in the blade (set to 3)."]
    );
    assert_eq!(lines(&b, 3), ["Turn the blade cap from 3 to 5."]);
    b.step_mut(three).tool = Tool::Pen;
    b.step_mut(three).material_colour = Some([0, 0, 255]);
    assert_eq!(
        lines(&b, 2),
        ["Put in the blue pen instead of the red one."]
    );
    // As the JSON of 0.4.0.
    let of = |tool, setting| serde_json::to_value(ToolLine::of(tool, setting, None)).unwrap();
    assert_eq!(of(Tool::Pen, None), json!({ "kind": "pen" }));
    assert_eq!(
        of(Tool::Blade, Some(3)),
        json!({ "kind": "blade", "setting": "3" })
    );
}

/// The swap says the setting of the blade that goes in. A line that turns
/// the cap comes only for the blade that stays, in the same place.
#[test]
fn the_swap_comes_after_the_note_and_before_the_cap() {
    let mut b = bench(JINKA);
    let sixty = b.blade(60.0, 0.38);
    let (two, three) = (b.step("blade"), b.step("blade"));
    b.pick(two, &sixty);
    b.pick(three, &sixty);
    for (id, setting) in [(1, 2), (two, 3), (three, 5)] {
        let step = b.step_mut(id);
        step.blade_setting = Some(setting);
        step.note = "Mind the cat.".into();
        step.mat_stays_loaded = false;
        step.material_id = format!("own-{id}");
    }
    let job = b.frozen();
    let lines = |i: usize| hand_actions(&setup_after(&job, i - 1), &job, i);
    let got = lines(1);
    assert_eq!(
        got[..2],
        [
            "Mind the cat.",
            "Take out the 45° blade and put in the 60° blade."
        ]
    );
    assert!(got[2].starts_with("Load "), "{got:?}");
    assert!(got[3].starts_with("Unload the mat"), "{got:?}");
    assert_eq!(got.len(), 4);
    // The added blade has no numbered cap to turn.
    let got = lines(2);
    assert_eq!(got[0], "Mind the cat.");
    assert!(got[1].starts_with("Load "), "{got:?}");
}

#[test]
fn a_step_with_another_tool_never_starts_by_itself() {
    let mut b = bench(JINKA);
    let sixty = b.blade(60.0, 0.38);
    let two = b.step("blade");
    b.step_mut(two).pause_before = false;
    assert!(starts_by_itself(&b.frozen(), 1), "the same blade");
    b.pick(two, &sixty);
    assert!(!starts_by_itself(&b.frozen(), 1));
}

// ------------------------------------------------------- what is in it

#[test]
fn starting_puts_the_tool_in() {
    let mut b = bench(JINKA);
    let sixty = b.blade(60.0, 0.38);
    let fine = b.pen("Fineliner 0.4");
    let (two, three) = (b.step("pen"), b.step("blade"));
    b.pick(1, &sixty);
    b.pick(two, &fine);
    let was = b.saved();
    // A job that never started changes nothing.
    let id = b.s.jobs.submit(b.frozen());
    b.check(id, 0);
    b.s.jobs.cancel(id);
    b.until("cancelled", id, |s| *s == JobState::Cancelled);
    assert_eq!(b.saved(), was);
    // The go puts the tool in, also when the job is stopped later.
    let id = b.s.jobs.submit(b.frozen());
    b.check(id, 0);
    b.start(id);
    b.check(id, 1);
    let is = b.saved();
    assert_eq!((is.blade.as_deref(), is.pen_in), (Some(&*sixty), None));
    b.start(id);
    // Nobody picked a blade for the last step: at the click it was the first.
    let c = b.check(id, 2);
    assert_eq!(c.tool.name(), Some("45° blade"));
    assert_eq!(
        swap(&c.hand_actions),
        Some("Take out Fineliner 0.4 and put in the 45° blade.")
    );
    let is = b.saved();
    assert_eq!(is.pen_in.as_deref(), Some(&*fine));
    assert_eq!(is.blade.as_deref(), Some(&*sixty), "the last blade");
    b.s.jobs.stop(id);
    assert_eq!(b.ended(id), JobState::Stopped);
    assert_eq!(b.saved().pen_in.as_deref(), Some(&*fine));
    // The session follows: a step without a tool takes the last blade.
    let revision = b.s.materials_revision();
    assert_eq!(b.machine().pen_in, None);
    b.s.follow_tools();
    assert_eq!(b.machine().pen_in.as_deref(), Some(&*fine));
    assert_ne!(b.s.materials_revision(), revision, "the plans are old");
    assert_eq!(b.frozen().steps[2].tool_id.as_deref(), Some(&*sixty));
    let _ = three;
}

/// What the person says on the Machine tab wins over the last job.
#[test]
fn the_person_may_change_the_tool_between_two_jobs() {
    let mut b = bench(JINKA);
    let sixty = b.blade(60.0, 0.38);
    b.pick(1, &sixty);
    let first = b.run(b.frozen()).remove(0);
    assert_eq!(
        swap(&first.hand_actions),
        Some("Take out the 45° blade and put in the 60° blade.")
    );
    let again = b.run(b.frozen()).remove(0);
    assert_eq!(swap(&again.hand_actions), None);
    let (m, old) = (b.m.clone(), b.first());
    b.s.put_tool_in(&m, &old).unwrap();
    let third = b.run(b.frozen()).remove(0);
    assert_eq!(swap(&third.hand_actions), swap(&first.hand_actions));
}

/// A pen of no name is in no list. The last job knows of it, until a tool of
/// the list goes in.
#[test]
fn a_pen_of_no_name_stays_in_mind() {
    let mut b = bench(JINKA);
    let sixty = b.blade(60.0, 0.38);
    let m = b.m.clone();
    run(&mut b.s, "steps.set", json!({ "id": 1, "tool": "pen" }));
    b.values(1);
    b.run(b.frozen());
    run(&mut b.s, "steps.set", json!({ "id": 1, "tool": "blade" }));
    b.pick(1, &sixty);
    let is_in = |b: &Bench| {
        let job = b.frozen();
        let lines = hand_actions(&job.previous, &job, 0);
        swap(&lines).map(str::to_string)
    };
    let line = Some("Take out the pen and put in the 60° blade.".to_string());
    assert_eq!(is_in(&b), line);
    b.s.put_tool_in(&m, &sixty).unwrap();
    assert_eq!(is_in(&b), None);
}

#[test]
fn a_waiting_job_keeps_its_tool() {
    let mut b = bench(JINKA);
    let sixty = b.blade(60.0, 0.38);
    b.pick(1, &sixty);
    let job = b.frozen();
    let want = bytes(&job);
    let ahead = b.s.jobs.submit(job.clone());
    let id = b.s.jobs.submit(job);
    b.check(ahead, 0);
    let m = b.m.clone();
    b.s.change_tool(&m, &sixty, ToolChange::Offset(0.9))
        .unwrap();
    assert_ne!(bytes(&b.frozen()), want, "a new job has the new offset");
    b.s.remove_tool(&m, &sixty).unwrap();
    b.s.jobs.cancel(ahead);
    let c = b.check(id, 0);
    assert_eq!(c.tool.name(), Some("60° blade"));
    assert_eq!(
        swap(&c.hand_actions),
        Some("Take out the 45° blade and put in the 60° blade.")
    );
    b.start(id);
    assert_eq!(b.ended(id), JobState::Done);
    assert_eq!(b.sent(), want);
    // The blade is gone from the list, so nothing says it is in.
    assert_ne!(b.saved().blade.as_deref(), Some(&*sixty));
}

/// A rating that leads to another blade counts for the next job. The one that
/// waits keeps the blade it was made with.
#[test]
fn a_waiting_job_does_not_follow_a_new_rating() {
    let mut b = bench(JINKA);
    let sixty = b.blade(60.0, 0.38);
    let first = b.first();
    let like = sample(&b);
    let rated = |b: &mut Bench, blade: &str| {
        let made = StepState::Done;
        log(b, &like, &[(Some(blade), Tool::Blade, 1.0, made)]);
        let id = b.s.cut_log().entries.last().unwrap().id.clone();
        b.s.record_rating(&id, &[answer(0)], "", false).unwrap();
    };
    rated(&mut b, &sixty);
    let job = b.frozen();
    let want = bytes(&job);
    let id = b.s.jobs.submit(job);
    let c = b.check(id, 0);
    let asked = Some("Take out the 45° blade and put in the 60° blade.");
    assert_eq!(swap(&c.hand_actions), asked);
    rated(&mut b, &first);
    assert_eq!(b.frozen().steps[0].tool_id.as_deref(), Some(&*first));
    let waits = b.s.jobs.frozen(id).unwrap();
    assert_eq!(waits.steps[0].tool_id.as_deref(), Some(&*sixty));
    assert_eq!(b.check(id, 0).tool.name(), Some("60° blade"));
    b.start(id);
    assert_eq!(b.ended(id), JobState::Done);
    assert_eq!(b.sent().last(), want.last());
    assert_eq!(b.saved().blade.as_deref(), Some(&*sixty));
}

/// The files of File Output follow the blade of the step, and it counts as
/// in the machine like on a plotter.
#[test]
fn file_output_cuts_with_the_blade_of_the_step() {
    let mut b = bench(GPGL);
    let sixty = b.blade(60.0, 0.38);
    b.pick(1, &sixty);
    let id = b.s.jobs.submit(b.frozen());
    assert_eq!(b.ended(id), JobState::Done);
    assert_eq!(b.saved().blade.as_deref(), Some(&*sixty));
    let log = b.s.cut_log();
    let step = &log.entries.last().unwrap().steps[0];
    assert_eq!(step.blade.as_deref(), Some(&*sixty));
}

// --------------------------------------------------------- run it again

/// Two steps on the Jinka, the second with a blade of 0.38 mm, kept to run
/// again.
fn kept() -> (Bench, FrozenJob, String) {
    let mut b = bench(JINKA);
    let sixty = b.blade(60.0, 0.38);
    let two = b.step("blade");
    b.pick(two, &sixty);
    let job = b.frozen();
    write(&b, &job);
    (b, job, sixty)
}

fn write(b: &Bench, job: &FrozenJob) {
    let logged = Logged {
        entry_id: ID,
        machine_name: "Jinka",
        document: "Star",
        path: None,
        unsaved_changes: false,
    };
    stored::write(b.d.config.path(), job, &logged).unwrap();
}

/// Changes the kept job as somebody would by hand.
fn change(b: &Bench, f: impl FnOnce(&mut Value)) {
    let file = stored::path(b.d.config.path(), ID).unwrap();
    let mut entries = unpack(&std::fs::read(&file).unwrap());
    edit_json(&mut entries, "job.json", f);
    rehash(&mut entries);
    std::fs::write(file, pack(&entries)).unwrap();
}

/// Reads the kept job, runs it again and gives its checks.
fn run_again(b: &Bench) -> Vec<Check> {
    let kept = repeat::read(b.d.config.path(), ID).unwrap();
    let today = repeat::today(&b.s, &kept, Origin::User).unwrap();
    b.fake.with(|s| s.preset = Some(today.profile.clone()));
    b.run(repeat::rebuild(&kept, today, None).unwrap())
}

#[test]
fn a_job_with_two_offsets_runs_again() {
    let (mut b, job, sixty) = kept();
    let offsets: Vec<Option<f64>> = job.steps.iter().map(|s| s.offset_mm).collect();
    assert_eq!(offsets, [None, Some(0.38)]);
    let back = repeat::read(b.d.config.path(), ID).unwrap();
    for (a, b) in job.steps.iter().zip(&back.frozen.steps) {
        assert_eq!(
            (a.offset_mm, &a.tool_id, &a.tool),
            (b.offset_mm, &b.tool_id, &b.tool)
        );
    }
    // Its name of now changes nothing of what it sends.
    let m = b.m.clone();
    b.s.change_tool(&m, &sixty, ToolChange::Name("Sharp one".into()))
        .unwrap();
    let checks = run_again(&b);
    assert_eq!(b.sent(), bytes(&job));
    assert!(checks.iter().all(|c| c.changed_since.is_empty()));
    assert_eq!(checks[1].tool.name(), Some("Sharp one"));
    assert!(swap(&checks[1].hand_actions).is_some());
}

/// The preset changed since: only the step that cut with its offset says so.
#[test]
fn a_changed_preset_concerns_only_the_steps_with_its_offset() {
    let (b, _, _) = kept();
    let kept = repeat::read(b.d.config.path(), ID).unwrap();
    let today = repeat::today(&b.s, &kept, Origin::User).unwrap();
    let now = today.profile.with_blade_offset(Some(0.3));
    b.fake.with(|s| s.preset = Some(now));
    let id =
        b.s.jobs
            .submit(repeat::rebuild(&kept, today, None).unwrap());
    let c = b.check(id, 0);
    assert_eq!(c.changed_since.len(), 1, "{c:?}");
    assert!(c.changed_since[0].starts_with("Blade compensation was"));
    b.s.jobs
        .start_as_then(id, c.number, 0, &c.reason, &c.changed_since, Origin::User)
        .unwrap();
    assert_eq!(b.check(id, 1).changed_since, Vec::<String>::new());
    b.s.jobs.stop(id);
    b.ended(id);
}

#[test]
fn a_kept_job_whose_offset_does_not_fit_is_damaged() {
    let bad = [
        json!(null),
        json!(0.0),
        json!(-0.38),
        json!(2.5),
        json!("wide"),
    ];
    for offset in bad {
        let (b, _, _) = kept();
        assert!(repeat::read(b.d.config.path(), ID).is_ok());
        change(&b, |v| v["steps"][1]["offset_mm"] = offset.clone());
        let got = repeat::read(b.d.config.path(), ID).map(|_| ());
        assert_eq!(got, Err(Unusable::Damaged), "{offset}");
    }
    // A pen has none.
    let mut b = bench(JINKA);
    b.step("pen");
    write(&b, &b.frozen());
    change(&b, |v| v["steps"][1]["offset_mm"] = json!(0.38));
    let got = repeat::read(b.d.config.path(), ID).map(|_| ());
    assert_eq!(got, Err(Unusable::Damaged));
}

/// The kept file of FlatCraft 0.4.0 itself: a blade step and a pen step,
/// `{"kind": "pen"}` without a name.
#[test]
fn a_stored_job_of_0_4_0_runs_again() {
    let fixture = include_bytes!("../fixtures/job-0.4.0.fcjob");
    let mut entries = unpack(fixture);
    let old: Value = serde_json::from_slice(entry(&mut entries, "job.json")).unwrap();
    assert_eq!(old["steps"][1]["tool"], json!({ "kind": "pen" }));
    let mut b = bench(JINKA);
    // The machine it ran on.
    let id = MachineId(old["machine"].as_str().unwrap().into());
    let m = b.s.machines.list.iter_mut().find(|m| m.id == b.m).unwrap();
    m.id = id.clone();
    b.s.machines.save(b.d.config.path()).unwrap();
    b.m = id;
    let file = stored::path(b.d.config.path(), ID).unwrap();
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(file, fixture).unwrap();
    let kept = repeat::read(b.d.config.path(), ID).unwrap();
    let tools: Vec<&ToolLine> = kept.frozen.steps.iter().map(|s| &s.tool).collect();
    assert_eq!(tools[1], &ToolLine::Pen { name: None });
    assert_eq!((tools[0].tool(), tools[0].name()), (Tool::Blade, None));
    let checks = run_again(&b);
    assert_eq!(b.sent(), bytes(&kept.frozen));
    assert_eq!(
        swap(&checks[1].hand_actions),
        Some("Take out the blade and put in the pen.")
    );
    // The machine has two blades since: the job cut with the first one. The
    // file has a number for its cap, and a Jinka has none.
    let sixty = b.blade(60.0, 0.38);
    let m = b.m.clone();
    b.s.put_tool_in(&m, &sixty).unwrap();
    let checks = run_again(&b);
    assert_eq!(
        swap(&checks[0].hand_actions),
        Some("Take out the 60° blade and put in the 45° blade.")
    );
    assert_eq!(b.sent()[2..], bytes(&kept.frozen));
}

/// The kept file of a job with strokes cut as outlines, bridges and a pen
/// step, made with kurbo 0.13.1. The lines of the design are other points on
/// the same edges since. The job sends the bytes it sent then: it is never
/// planned again from the design.
#[test]
fn a_stored_job_of_the_old_outlines_sends_the_same_bytes() {
    let fixture = include_bytes!("../fixtures/job-0.5.0.fcjob");
    let mut entries = unpack(fixture);
    let old: Value = serde_json::from_slice(entry(&mut entries, "job.json")).unwrap();
    let mut b = bench(JINKA);
    let id = MachineId(old["machine"].as_str().unwrap().into());
    let m = b.s.machines.list.iter_mut().find(|m| m.id == b.m).unwrap();
    m.id = id.clone();
    b.s.machines.save(b.d.config.path()).unwrap();
    b.m = id;
    let file = stored::path(b.d.config.path(), ID).unwrap();
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(file, fixture).unwrap();
    run_again(&b);
    let steps: Vec<Vec<u8>> = entries
        .iter()
        .filter(|(name, _)| name.ends_with(".bin"))
        .map(|(_, data)| data.clone())
        .collect();
    assert_eq!(steps.len(), 2);
    assert_eq!(b.sent(), steps);
}

/// The kept file of FlatCraft 0.6.0 itself, on a Cameo 2. The mat and the
/// plotter are measured since: the job keeps its place and its bytes.
#[test]
fn a_stored_job_of_0_6_0_loads_and_says_how_far_off_it_is() {
    use flatcraft_device::{MatField, OwnValue, PlotterZero, ValueFrom};
    let fixture = include_bytes!("../fixtures/job-0.6.0.fcjob");
    let mut entries = unpack(fixture);
    let old: Value = serde_json::from_slice(entry(&mut entries, "job.json")).unwrap();
    assert!(!old.to_string().contains("lies"));
    let mut b = bench(CAMEO);
    let id = MachineId(old["machine"].as_str().unwrap().into());
    let m = b.s.machines.list.iter_mut().find(|m| m.id == b.m).unwrap();
    m.id = id.clone();
    b.s.machines.save(b.d.config.path()).unwrap();
    b.m = id;
    let file = stored::path(b.d.config.path(), ID).unwrap();
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(file, fixture).unwrap();
    let kept = repeat::read(b.d.config.path(), ID).unwrap();
    let grid = kept.frozen.profile.media[0].grid;
    assert_eq!((grid.origin_x_mm, grid.origin_y_mm), (0.0, 0.0));
    let checks = run_again(&b);
    assert!(checks.iter().all(|c| c.changed_since.is_empty()));

    let typed = |at| OwnValue {
        at: Some(at),
        from: ValueFrom::Typed,
        on: String::new(),
    };
    let mat = b.s.profiles.plotter(CAMEO).unwrap().media[0].clone();
    b.s.profiles
        .set_mat_value(&mat, MatField::Zero, Some(typed([12.0, 14.5])))
        .unwrap();
    let zero = PlotterZero {
        own: Some(typed([11.4, 14.8])),
        check: None,
    };
    let m = b.m.clone();
    b.s.set_plotter_zero(&m, zero).unwrap();
    let checks = run_again(&b);
    let want = [
        "Mat 12x12 was calibrated again.",
        "This job lands up to 0.7 mm from where a new one would.",
    ];
    assert_eq!(checks[0].changed_since, want);
    let then = bytes(&kept.frozen);
    assert_eq!(b.sent(), [then.clone(), then].concat());
}

/// A machine without tools writes what 0.4.0 wrote, so that one reads it.
#[test]
fn a_job_without_tools_is_kept_as_0_4_0_kept_it() {
    let mut entries = unpack(include_bytes!("../fixtures/job-0.4.0.fcjob"));
    let old: Value = serde_json::from_slice(entry(&mut entries, "job.json")).unwrap();
    let mut b = bench(JINKA);
    b.step("pen");
    write(&b, &b.frozen());
    let file = stored::path(b.d.config.path(), ID).unwrap();
    let mut entries = unpack(&std::fs::read(file).unwrap());
    let new: Value = serde_json::from_slice(entry(&mut entries, "job.json")).unwrap();
    let keys = |v: &Value| -> Vec<String> { v.as_object().unwrap().keys().cloned().collect() };
    for i in 0..2 {
        let (old, new) = (&old["steps"][i], &new["steps"][i]);
        assert_eq!(keys(old), keys(new), "step {i}");
        assert_eq!(keys(&old["tool"]), keys(&new["tool"]), "step {i}");
        assert_eq!(keys(&old["step"]), keys(&new["step"]), "step {i}");
    }
}

// ------------------------------------- what the start check says of tools

/// The check's notes: without the line about the start of the roll.
fn notes(c: Check) -> Vec<String> {
    let mut info = c.info;
    info.retain(|l| l != STARTS_AT_ORIGIN);
    info
}

/// The line of `lines` that holds `part`.
fn line_with<'a>(lines: &'a [String], part: &str) -> Option<&'a str> {
    lines.iter().find(|l| l.contains(part)).map(String::as_str)
}

/// Two blade steps, the first with values typed for the 45° blade and the
/// 60° one picked, the second with a blade this machine has nothing like.
fn noted() -> (Bench, u32, String) {
    let mut b = bench(JINKA);
    let sixty = b.blade(60.0, 0.38);
    let two = b.step("blade");
    // Typed while the 45° blade is in.
    b.values(1);
    b.pick(1, &sixty);
    let step = b.step_mut(two);
    step.tool_id = Some("elsewhere".into());
    step.tool_name = "Old blade".into();
    (step.speed, step.force, step.passes, step.values_for) = (None, None, None, None);
    (b, two, sixty)
}

const TYPED: &str = "The speed, force and passes of this step were set for the 45° blade, and the step cuts with the 60° blade.";
const NOTHING_ALIKE: &str = "This project used Old blade. This machine has no blade like it, so the step cuts with the 45° blade.";

#[test]
fn the_first_check_says_what_every_step_has_to_say_of_its_tool() {
    let (b, _, _) = noted();
    let job = b.frozen();
    let names: Vec<String> = job.steps.iter().map(|s| s.step.name.clone()).collect();
    let id = b.s.jobs.submit(job);
    let first = b.check(id, 0);
    assert_eq!(first.tool_notes, 2, "both stand first: {:?}", first.info);
    let first = first.info;
    let typed = format!("{}: {TYPED}", names[0]);
    let alike = format!("{}: {NOTHING_ALIKE}", names[1]);
    assert_eq!(line_with(&first, "set for"), Some(&*typed), "{first:?}");
    assert_eq!(line_with(&first, "Old blade"), Some(&*alike), "{first:?}");
    b.start(id);
    // A later check says its own step's alone.
    let second = b.check(id, 1).info;
    assert_eq!(line_with(&second, "Old blade"), Some(&*alike), "{second:?}");
    assert_eq!(line_with(&second, "set for"), None, "{second:?}");
    b.s.jobs.stop(id);
    b.ended(id);
}

/// A job of one step names none, and nothing is said without a pick or
/// about values that fit.
#[test]
fn a_job_of_one_step_does_not_name_it() {
    let mut b = bench(JINKA);
    let sixty = b.blade(60.0, 0.38);
    // Typed while the 45° blade is in.
    b.values(1);
    let id = b.s.jobs.submit(b.frozen());
    assert_eq!(
        notes(b.check(id, 0)),
        Vec::<String>::new(),
        "nothing picked"
    );
    b.s.jobs.cancel(id);
    b.pick(1, &sixty);
    let job = b.frozen();
    write(&b, &job);
    let id = b.s.jobs.submit(job);
    assert_eq!(notes(b.check(id, 0)), [TYPED]);
    b.s.jobs.cancel(id);
    // Kept, it says it again when it runs again: it sends the old values.
    let back = repeat::read(b.d.config.path(), ID).unwrap();
    assert_eq!(back.frozen.steps[0].values_note.as_deref(), Some(TYPED));
    assert_eq!(notes(run_again(&b).remove(0)), [TYPED]);
    // As 0.4.0 wrote it, without the field.
    change(&b, |v| {
        v["steps"][0].as_object_mut().unwrap().remove("values_note");
    });
    let back = repeat::read(b.d.config.path(), ID).unwrap();
    assert_eq!(back.frozen.steps[0].values_note, None);
    assert_eq!(back.frozen.steps[0].tool_note, None);
}

#[test]
fn the_note_of_a_tool_is_kept_with_the_job() {
    let (b, _, _) = noted();
    write(&b, &b.frozen());
    let back = repeat::read(b.d.config.path(), ID).unwrap();
    let kept = back.frozen.steps[1].tool_note.as_deref();
    assert_eq!(kept, Some(NOTHING_ALIKE));
    assert!(!back.frozen.steps[1].pen_values);
}

/// The speed and force of a picked pen are its own, nobody typed them.
#[test]
fn a_picked_pens_own_values_are_not_set_by_hand() {
    let mut b = bench(CAMEO);
    let fine = b.pen("Fineliner 0.4");
    run(&mut b.s, "steps.set", json!({ "id": 1, "tool": "pen" }));
    run(&mut b.s, "steps.set", json!({ "id": 1, "tool_id": fine }));
    let values = |b: &Bench| {
        write(b, &b.frozen());
        let now = b.s.jobs.submit(b.frozen());
        let line = b.check(now, 0).values;
        b.s.jobs.cancel(now);
        assert_eq!(run_again(b)[0].values, line, "and so when it runs again");
        line
    };
    let own = values(&b);
    assert!(own.contains("speed 5, force 10"), "{own}");
    assert!(!own.contains("set by hand"), "{own}");
    run(&mut b.s, "steps.set", json!({ "id": 1, "force": 14 }));
    let typed = values(&b);
    assert!(typed.ends_with("(set by hand)"), "{typed}");
}

/// The runs of a force ladder set their force: values typed for another
/// blade are said once, without it.
#[test]
fn a_force_ladder_says_a_note_once() {
    let mut b = bench(CAMEO);
    let sixty = b.blade(60.0, 0.38);
    run(
        &mut b.s,
        "materials.force_ladder",
        json!({ "id": "copy-paper" }),
    );
    let ladder = b.s.doc().document.job.steps.last().unwrap().id.0;
    // Typed while the 45° blade is in.
    b.values(ladder);
    b.pick(ladder, &sixty);
    let job = b.frozen();
    assert!(job.steps.len() > 2, "a run for every force");
    let id = b.s.jobs.submit(job);
    let info = b.check(id, 0).info;
    let said: Vec<&String> = info.iter().filter(|l| l.contains("set for")).collect();
    assert_eq!(said.len(), 1, "{info:?}");
    let want = "The speed and passes of this step were set for the 45° blade, and the step cuts with the 60° blade.";
    assert!(said[0].ends_with(want), "{}", said[0]);
    b.s.jobs.cancel(id);
}

/// The other app cuts an export with a blade of its own.
#[test]
fn an_export_says_nothing_of_a_tool() {
    let mut b = bench("cricut-design-space-svg");
    let step = b.step_mut(1);
    (step.speed, step.values_for) = (Some(5), Some("45-blade".into()));
    (step.tool_id, step.tool_name) = (Some("gone".into()), "Old blade".into());
    let job = b.frozen();
    let notes = (&job.steps[0].values_note, &job.steps[0].tool_note);
    assert_eq!(notes, (&None, &None));
}

// ------------------------------------------------- the name a tool has now

const PUT_IN_SHARP: &str = "Take out the 45° blade and put in the Sharp one.";

fn rename(b: &mut Bench, id: &str, name: &str) {
    let m = b.m.clone();
    b.s.change_tool(&m, id, ToolChange::Name(name.into()))
        .unwrap();
}

#[test]
fn a_job_run_again_calls_a_tool_by_its_name_of_now() {
    let (mut b, _, sixty) = kept();
    rename(&mut b, &sixty, "Sharp one");
    // Another blade has the old name now.
    let other = b.blade(30.0, 0.2);
    rename(&mut b, &other, "60° blade");
    let checks = run_again(&b);
    assert_eq!(swap(&checks[1].hand_actions), Some(PUT_IN_SHARP));
    assert_eq!(checks[1].tool.name(), Some("Sharp one"));
}

/// The notes of the check use the names of now as well: the blade the
/// values were set for, and the one that cuts.
#[test]
fn the_notes_of_a_check_call_the_tools_by_their_names_of_now() {
    let (mut b, _, sixty) = noted();
    let job = b.frozen();
    let names: Vec<String> = job.steps.iter().map(|s| s.step.name.clone()).collect();
    let first = b.s.machines.get(&b.m).unwrap().tools[0].id.clone();
    rename(&mut b, &first, "Vinyl one");
    rename(&mut b, &sixty, "Sharp one");
    let id = b.s.jobs.submit(job);
    let said = b.check(id, 0).info;
    let typed = "The speed, force and passes of this step were set for the Vinyl one, and the step cuts with the Sharp one.";
    let alike = "This project used Old blade. This machine has no blade like it, so the step cuts with the Vinyl one.";
    let typed = format!("{}: {typed}", names[0]);
    let alike = format!("{}: {alike}", names[1]);
    assert_eq!(line_with(&said, "set for"), Some(&*typed), "{said:?}");
    assert_eq!(line_with(&said, "Old blade"), Some(&*alike), "{said:?}");
}

#[test]
fn a_tool_renamed_while_the_check_is_open_is_asked_for_again() {
    let mut b = bench(JINKA);
    let sixty = b.blade(60.0, 0.38);
    b.pick(1, &sixty);
    let id = b.s.jobs.submit(b.frozen());
    let open = b.check(id, 0);
    rename(&mut b, &sixty, "Sharp one");
    b.start(id);
    let again = |s: &JobState| matches!(s, JobState::Waiting(c) if c.number > open.number);
    b.until("the check again", id, again);
    assert_eq!(swap(&b.check(id, 0).hand_actions), Some(PUT_IN_SHARP));
    assert!(b.sent().is_empty());
    b.start(id);
    assert_eq!(b.ended(id), JobState::Done);
    assert_eq!(b.saved().blade.as_deref(), Some(&*sixty));
}

/// The check after a pause says the name of now too.
#[test]
fn a_resume_calls_the_tool_by_its_name_of_now() {
    let mut b = bench("test-machine");
    let sixty = b.blade(60.0, 0.38);
    b.pick(1, &sixty);
    let job = b.frozen();
    rename(&mut b, &sixty, "Sharp one");
    b.fake.with(|s| s.hold = true);
    let id = b.s.jobs.submit(job);
    b.check(id, 0);
    b.start(id);
    b.until("running", id, |s| matches!(s, JobState::Running { .. }));
    b.s.jobs.pause(id);
    b.s.jobs.resume(id).unwrap();
    assert_eq!(b.check(id, 0).tool.name(), Some("Sharp one"));
    b.fake.with(|s| s.hold = false);
    b.s.jobs.stop(id);
    b.ended(id);
}

/// A blade that is gone keeps the name it had, and says so when another one
/// has that name now.
#[test]
fn a_tool_that_is_gone_is_not_taken_for_one_of_its_name() {
    let (mut b, _, sixty) = kept();
    let m = b.m.clone();
    b.s.remove_tool(&m, &sixty).unwrap();
    let ask = |b: &Bench| {
        let line = swap(&run_again(b)[1].hand_actions).unwrap().to_string();
        line.split_once(" and put in ").unwrap().1.to_string()
    };
    assert_eq!(ask(&b), "the 60° blade.");
    b.blade(60.0, 0.38);
    let new = ask(&b);
    assert_eq!(
        new,
        "the 60° blade that is no longer in the list of this machine."
    );
}

// -------------------------------------------------------------- the log

fn mark(b: &mut Bench, ids: &[&str]) {
    for id in ids {
        b.s.mark_new_blade(&b.m.clone(), Some(id)).unwrap();
    }
}

/// The entry of a real job of the bench, to make others of.
fn sample(b: &Bench) -> CutEntry {
    b.run(b.frozen());
    b.s.cut_log().entries.last().unwrap().clone()
}

/// Logs `steps` (blade id or a pen, metres, how it ended) as one job.
fn log(b: &Bench, from: &CutEntry, steps: &[(Option<&str>, Tool, f64, StepState)]) {
    let step = |(blade, tool, m, state): &(Option<&str>, Tool, f64, StepState)| LoggedStep {
        blade: blade.map(str::to_string),
        tool: *tool,
        cut_mm: Some(m * 1000.0),
        state: *state,
        ..from.steps[0].clone()
    };
    let mut e = from.clone();
    e.id = cutlog::new_id();
    e.date = cutlog::now();
    e.steps = steps.iter().map(step).collect();
    e.size.cut_mm = steps.iter().map(|s| s.2 * 1000.0).sum();
    e.blade = e.steps[0].blade.clone();
    cutlog::append(b.d.config.path(), &e).unwrap();
}

/// The same as an entry of 0.4.0 has it.
fn log_old(b: &Bench, from: &CutEntry, blade: Option<&str>, metres: f64) {
    let mut e = from.clone();
    e.id = cutlog::new_id();
    e.date = cutlog::now();
    e.blade = blade.map(str::to_string);
    e.size.cut_mm = metres * 1000.0;
    for s in &mut e.steps {
        s.blade.clone_from(&e.blade);
        s.cut_mm = None;
        s.blade_cut_m = None;
    }
    cutlog::append(b.d.config.path(), &e).unwrap();
}

#[test]
fn metres_count_per_blade() {
    use StepState::{Done, Failed, Pending, Stopped};
    for preset in [JINKA, CAMEO] {
        let mut b = bench(preset);
        let sixty = b.blade(60.0, 0.38);
        let first = b.first();
        let e = sample(&b);
        let id = e.steps[0].blade.clone();
        assert_eq!(id.as_deref(), Some(&*first), "{preset}");
        let mm = e.steps[0].cut_mm.unwrap();
        assert!((mm - e.size.cut_mm).abs() < 1e-9, "one step");
        mark(&mut b, &[&first, &sixty]);
        let from = b.metres(Some(&first)).unwrap();
        let (forty, sharp) = (id.as_deref(), Some(&*sixty));
        log(
            &b,
            &e,
            &[
                (forty, Tool::Blade, 3.0, Done),
                (sharp, Tool::Blade, 2.0, Done),
                (None, Tool::Pen, 7.0, Done),
            ],
        );
        near(b.metres(Some(&first)), from + 3.0);
        near(b.metres(Some(&sixty)), 2.0);
        near(b.metres(None), from + 3.0);
        // An older entry counts in full for its blade, one without an id for
        // the first one.
        log_old(&b, &e, sharp, 10.0);
        log_old(&b, &e, None, 20.0);
        near(b.metres(Some(&first)), from + 23.0);
        near(b.metres(Some(&sixty)), 12.0);
        // A step that broke off counts in full, one that never began not.
        log(
            &b,
            &e,
            &[
                (sharp, Tool::Blade, 1.0, Stopped),
                (forty, Tool::Blade, 5.0, Pending),
            ],
        );
        log(
            &b,
            &e,
            &[
                (sharp, Tool::Blade, 1.0, Failed),
                (forty, Tool::Blade, 5.0, Pending),
            ],
        );
        near(b.metres(Some(&first)), from + 23.0);
        near(b.metres(Some(&sixty)), 14.0);
        // The mark of one leaves the other alone. What the log holds of the
        // very same second still counts, so only the other one is looked at.
        mark(&mut b, &[&first]);
        near(b.metres(Some(&sixty)), 14.0);
        assert_eq!(b.metres(Some("blade-gone-0")), None);
    }
}

/// Nothing changes for a machine without a list: all it cut is its one
/// blade's.
#[test]
fn without_a_list_the_whole_job_counts() {
    let mut b = bench(JINKA);
    b.s.mark_new_blade(&b.m.clone(), None).unwrap();
    let e = sample(&b);
    let from = b.metres(None).unwrap();
    log(
        &b,
        &e,
        &[
            (None, Tool::Blade, 3.0, StepState::Done),
            (None, Tool::Pen, 7.0, StepState::Done),
        ],
    );
    log_old(&b, &e, None, 5.0);
    near(b.metres(None), from + 15.0);
}

#[test]
fn an_added_blade_is_new() {
    let mut b = bench(JINKA);
    let sixty = b.blade(60.0, 0.38);
    assert_eq!(b.metres(Some(&sixty)), Some(0.0));
    assert_eq!(b.metres(Some(FIRST_BLADE)), None, "nobody knows");
}

/// A job of two blades on File Output, the second one nearly blunt.
fn two_blades() -> (Bench, CutEntry, [String; 2]) {
    let mut b = bench(GPGL);
    let sixty = b.blade(60.0, 0.38);
    let first = b.first();
    let two = b.step("blade");
    b.pick(1, &first);
    b.pick(two, &sixty);
    b.step_mut(1).blade_setting = Some(2);
    let id = b.s.jobs.submit(b.frozen());
    assert_eq!(b.ended(id), JobState::Done);
    let e = b.s.cut_log().entries.last().unwrap().clone();
    mark(&mut b, &[&first, &sixty]);
    log(
        &b,
        &e,
        &[(Some(&*sixty), Tool::Blade, 60.0, StepState::Done)],
    );
    b.s.follow_tools();
    let id = b.s.jobs.submit(b.frozen());
    assert_eq!(b.ended(id), JobState::Done);
    let e = b.s.cut_log().entries.last().unwrap().clone();
    (b, e, [first, sixty])
}

fn answer(step: u32) -> StepAnswer {
    StepAnswer {
        step,
        through: Through::Yes,
        backing: Some(Backing::No),
        something_else: false,
        blade_depth: None,
    }
}

#[test]
fn a_rating_gets_the_age_of_its_blade() {
    let (mut b, e, _) = two_blades();
    assert!(e.steps[0].blade_cut_m.unwrap() < 10.0);
    assert!(e.steps[1].blade_cut_m.unwrap() > 50.0);
    assert_eq!(e.blade_cut_m, e.steps[0].blade_cut_m);
    let both = [answer(0), answer(1)];
    b.s.record_rating(&e.id, &both, "", false).unwrap();
    let log = b.s.cut_log();
    let ages: Vec<BladeAge> = log.records().iter().map(|r| r.record.blade_age).collect();
    assert_eq!(ages, [BladeAge::Under10, BladeAge::From50To200]);
    // One of 0.4.0 has only that of the job.
    let mut old = e.clone();
    old.id = cutlog::new_id();
    old.blade_cut_m = Some(20.0);
    for s in &mut old.steps {
        (s.cut_mm, s.blade_cut_m) = (None, None);
    }
    cutlog::append(b.d.config.path(), &old).unwrap();
    b.s.record_rating(&old.id, &[answer(1)], "", false).unwrap();
    let log = b.s.cut_log();
    let last = log.records().last().unwrap();
    assert_eq!(last.record.blade_age, BladeAge::From10To50);
}

/// "I just put in a new blade" is about the blade of the rated step.
#[test]
fn a_new_blade_in_a_rating_is_that_of_the_step() {
    let marks = |b: &Bench| -> Vec<Option<String>> {
        let of = |t: &flatcraft_engine::machine_tools::MachineTool| t.new_blade_at.clone();
        b.saved().tools.iter().map(of).collect()
    };
    for (steps, which) in [(vec![0], 0), (vec![1], 1), (vec![0, 1], 1)] {
        let (mut b, e, _) = two_blades();
        // The last job left the second blade in. Old marks tell what changes.
        b.s.follow_tools();
        for m in &mut b.s.machines.list {
            for t in &mut m.tools {
                t.new_blade_at = Some("2026-01-01T00:00:00Z".into());
            }
        }
        b.s.machines.save(b.d.config.path()).unwrap();
        let was = marks(&b);
        let answers: Vec<StepAnswer> = steps.iter().map(|i| answer(*i)).collect();
        let saved = b.s.record_rating(&e.id, &answers, "", true).unwrap();
        assert_eq!(saved.warning, None);
        let is = marks(&b);
        let changed: Vec<usize> = (0..2).filter(|i| was[*i] != is[*i]).collect();
        assert_eq!(changed, [which], "{steps:?}");
    }
    // Its blade is gone: nothing else gets the mark.
    let (mut b, e, [_, sixty]) = two_blades();
    b.s.remove_tool(&b.m.clone(), &sixty).unwrap();
    let was = marks(&b);
    let saved = b.s.record_rating(&e.id, &[answer(1)], "", true).unwrap();
    let warning = saved.warning.unwrap();
    assert_eq!(warning.matches("The new blade was not noted:").count(), 1);
    assert_eq!(marks(&b), was);
}

/// The angle is there from the first cut on, once.
#[test]
fn a_cut_logs_the_angle_of_its_blade() {
    for preset in [GPGL, JINKA] {
        let mut b = bench(preset);
        let sixty = b.blade(60.0, 0.38);
        let first = b.first();
        b.pick(1, &sixty);
        let two = b.step("blade");
        b.pick(two, &first);
        let angles = |b: &Bench| {
            let text = std::fs::read_to_string(cutlog::path(b.d.config.path())).unwrap();
            let is = |l: &&str| l.contains("\"kind\":\"blade_angle\"");
            text.lines().filter(is).count()
        };
        for _ in 0..2 {
            let id = b.s.jobs.submit(b.frozen());
            if preset == JINKA {
                b.check(id, 0);
                b.start(id);
                b.check(id, 1);
                b.start(id);
            }
            assert_eq!(b.ended(id), JobState::Done);
            assert_eq!(angles(&b), 2, "{preset}");
        }
        let log = b.s.cut_log();
        assert_eq!(log.blade_angle(&b.m.0, &sixty), Some(60.0));
        assert_eq!(log.blade_angle(&b.m.0, &first), Some(45.0));
    }
    // A step that never began cut nothing.
    let mut b = bench(JINKA);
    let sixty = b.blade(60.0, 0.38);
    let two = b.step("blade");
    b.pick(two, &sixty);
    let id = b.s.jobs.submit(b.frozen());
    b.check(id, 0);
    b.start(id);
    b.check(id, 1);
    b.s.jobs.stop(id);
    b.ended(id);
    assert_eq!(b.s.cut_log().blade_angle(&b.m.0, &sixty), None);
    assert_eq!(b.s.cut_log().blade_angle(&b.m.0, FIRST_BLADE), Some(45.0));
}

/// An entry of a machine without tools has the fields of 0.4.0, and the cut
/// length of each step.
#[test]
fn an_unknown_age_is_not_written() {
    let b = bench(JINKA);
    b.run(b.frozen());
    let text = std::fs::read_to_string(cutlog::path(b.d.config.path())).unwrap();
    assert!(text.contains("\"cut_mm\""));
    assert!(!text.contains("blade_cut_m"), "{text}");
    assert!(!text.contains("blade_angle"));
}

// ------------------------------------------------- steps and their tools

/// Force and tool belong together: a new step that takes the one over takes
/// the other too.
#[test]
fn a_new_step_takes_the_tool_with_the_force() {
    let mut b = bench(JINKA);
    let sixty = b.blade(60.0, 0.38);
    let like = ToolLike {
        angle_deg: Some(60.0),
        ..ToolLike::default()
    };
    {
        let step = b.step_mut(1);
        step.tool_id = Some(sixty.clone());
        step.tool_name = "60° blade".into();
        step.tool_like = Some(like.clone());
    }
    let id = run(&mut b.s, "steps.add", json!({}))["id"]
        .as_u64()
        .unwrap() as u32;
    let new = b.step_mut(id).clone();
    assert_eq!(new.force, Some(10));
    assert_eq!(
        (new.tool_id.as_deref(), &*new.tool_name, new.tool_like),
        (Some(&*sixty), "60° blade", Some(like))
    );
    // A pen step has no blade, and a blade step no pen.
    let what = json!({ "tool": "pen" });
    let id = run(&mut b.s, "steps.add", what)["id"].as_u64().unwrap() as u32;
    let pen = b.step_mut(id).clone();
    assert_eq!(
        (pen.tool_id, &*pen.tool_name, pen.tool_like),
        (None, "", None)
    );
    run(&mut b.s, "steps.set", json!({ "id": 1, "tool": "pen" }));
    assert_eq!(b.step_mut(1).tool_id, None);
    // The same tool again changes nothing.
    b.pick(1, "pen-1");
    run(&mut b.s, "steps.set", json!({ "id": 1, "tool": "pen" }));
    assert_eq!(b.step_mut(1).tool_id.as_deref(), Some("pen-1"));
    run(&mut b.s, "steps.add", json!({ "after": 1 }));
    let steps = &b.s.doc().document.job.steps;
    assert_eq!((steps[1].tool, &steps[1].tool_id), (Tool::Blade, &None));
}

#[test]
fn a_test_project_cuts_with_the_tool_of_the_design() {
    use flatcraft_engine::test_project::{MatTest, open};
    let mut b = bench(GPGL);
    let sixty = b.blade(60.0, 0.38);
    b.pick(1, &sixty);
    b.step_mut(1).tool_name = "60° blade".into();
    open(&mut b.s, &MatTest::Peel).unwrap();
    let step = b.s.doc().document.job.primary().clone();
    assert_eq!(step.tool_id.as_deref(), Some(&*sixty));
    assert_eq!(step.tool_name, "60° blade");
}

/// The machine is remembered over a restart.
#[test]
fn a_new_session_knows_what_is_in_the_machine() {
    let mut b = bench(JINKA);
    let sixty = b.blade(60.0, 0.38);
    b.pick(1, &sixty);
    b.run(b.frozen());
    let dir = b.d.config.path().to_path_buf();
    let profiles = ProfileStore::load(&dir).unwrap();
    let s = Session::new(profiles, Preferences::default(), false, dir);
    let m = s.machines.get(&b.m).unwrap();
    assert_eq!(m.tool_in().map(|t| &t.id), Some(&sixty));
    let before = Setup {
        tool: Some(Tool::Blade),
        tool_id: Some(sixty),
        tool_name: Some("60° blade".into()),
        ..Setup::default()
    };
    let job = freeze(&b.s, b.s.doc().id(), m, None, None).unwrap();
    assert_eq!(
        (
            job.previous.tool,
            job.previous.tool_id,
            job.previous.tool_name
        ),
        (before.tool, before.tool_id, before.tool_name)
    );
}

// -------------------------------------------------- what is in the machine

const FORTY_IN: &str = "Take out the pen and put in the 45° blade.";
const SIXTY_OUT: &str = "Take out the 60° blade and put in the 45° blade.";
const SIXTY_IN: &str = "Take out the 45° blade and put in the 60° blade.";

/// A pen of no name stays in when a blade goes out of the list.
#[test]
fn a_removed_blade_leaves_the_pen_in() {
    let mut b = bench(JINKA);
    let sixty = b.blade(60.0, 0.38);
    let first = b.first();
    b.cuts_with(&sixty);
    b.run(b.frozen());
    b.any_pen();
    b.run(b.frozen());
    b.s.remove_tool(&b.m.clone(), &sixty).unwrap();
    b.cuts_with(&first);
    assert_eq!(b.asks().as_deref(), Some(FORTY_IN));
}

/// Another window drew with a pen of no name.
#[test]
fn the_pen_of_another_window_is_seen() {
    let mut b = bench(JINKA);
    b.blade(60.0, 0.38);
    let first = b.first();
    b.cuts_with(&first);
    b.run(b.frozen());
    let mut other = b.window();
    other.any_pen();
    other.run(other.frozen());
    assert_eq!(b.asks().as_deref(), Some(FORTY_IN));
}

/// The person took the pen out and says so on the Machine tab.
#[test]
fn a_blade_the_person_put_in_after_a_pen_is_in() {
    let mut b = bench(JINKA);
    b.blade(60.0, 0.38);
    let first = b.first();
    b.cuts_with(&first);
    b.run(b.frozen());
    b.any_pen();
    b.run(b.frozen());
    b.cuts_with(&first);
    assert_eq!(b.asks().as_deref(), Some(FORTY_IN));
    b.s.put_tool_in(&b.m.clone(), &first).unwrap();
    assert_eq!(b.asks(), None);
}

/// Undo of "Remove tool" brings the blade back into the list. It is in the
/// machine only while nothing else went in, or was said to be in.
#[test]
fn an_undo_after_another_tool_went_in_leaves_that_one_in() {
    for by_a_job in [true, false] {
        let mut b = bench(JINKA);
        let sixty = b.blade(60.0, 0.38);
        let (m, first) = (b.m.clone(), b.first());
        b.cuts_with(&sixty);
        b.run(b.frozen());
        let was = b.s.remove_tool(&m, &sixty).unwrap();
        b.cuts_with(&first);
        if by_a_job {
            b.run(b.frozen());
        } else {
            b.s.put_tool_in(&m, &first).unwrap();
        }
        b.s.put_tool_back(&m, was).unwrap();
        assert_eq!(b.asks(), None, "by a job: {by_a_job}");
        b.cuts_with(&sixty);
        assert_eq!(b.asks().as_deref(), Some(SIXTY_IN));
    }
}

/// An old job ran again with a blade that is not in the list any more: after
/// a restart it is still in the machine.
#[test]
fn a_blade_gone_from_the_list_is_in_after_a_restart() {
    let (mut b, _, sixty) = kept();
    let first = b.first();
    b.s.remove_tool(&b.m.clone(), &sixty).unwrap();
    run_again(&b);
    let mut b = b.window();
    b.cuts_with(&first);
    assert_eq!(b.asks().as_deref(), Some(SIXTY_OUT));
    // The next tool wins.
    b.run(b.frozen());
    let text = std::fs::read_to_string(b.d.config.path().join("machines.toml")).unwrap();
    assert!(!text.contains(&sixty), "{text}");
    let mut b = b.window();
    b.cuts_with(&first);
    assert_eq!(b.asks(), None);
}

/// What the steps of a walk do. `1` and `2` are two windows.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Do {
    /// A job of a window with a tool.
    Job(usize, &'static str),
    /// "It is in the machine" on the Machine tab of a window.
    Tab(usize, &'static str),
    Remove,
    Undo,
    Restart,
    /// "Run it again" of a job that cut with the 60° blade.
    Again,
    /// The 60° blade goes in while a check for the 45° blade is open.
    Open,
    /// The 60° blade goes in during each step of a job with the 45° blade.
    During,
}

const FORTY: &str = "the 45° blade";
const SIXTY: &str = "the 60° blade";
const FINE: &str = "Fineliner 0.4";
const PEN: &str = "the pen";

/// What really is in the machine and in its list.
#[derive(Debug, Clone, Copy)]
struct Truth {
    is_in: &'static str,
    /// The 60° blade is in the list.
    listed: bool,
    /// "Remove tool" can be undone: what was in before, and whether nothing
    /// went in since.
    removed: Option<(&'static str, bool)>,
}

impl Truth {
    const START: Truth = Truth {
        is_in: FORTY,
        listed: true,
        removed: None,
    };

    fn put_in(&mut self, tool: &'static str) {
        self.is_in = tool;
        if let Some((_, untouched)) = &mut self.removed {
            *untouched = false;
        }
    }

    /// The truth after `what`; `None` when nobody can do it now.
    fn after(mut self, what: Do) -> Option<Truth> {
        match what {
            Do::Job(_, SIXTY) | Do::Tab(_, SIXTY) | Do::Remove | Do::During if !self.listed => {
                return None;
            }
            // The check asks nothing new when that blade is in already.
            Do::Open if !self.listed || self.is_in == SIXTY => return None,
            Do::Job(_, tool) | Do::Tab(_, tool) => self.put_in(tool),
            Do::Remove => {
                self.listed = false;
                self.removed = Some((self.is_in, true));
                if self.is_in == SIXTY {
                    // By the design the first blade counts as in.
                    self.is_in = FORTY;
                }
            }
            Do::Undo => {
                let (before, untouched) = self.removed.take()?;
                self.listed = true;
                if untouched {
                    self.is_in = before;
                }
            }
            Do::Restart => self.removed = None,
            Do::Again | Do::During => self.put_in(SIXTY),
            Do::Open => self.put_in(FORTY),
        }
        Some(self)
    }

    /// What the check has to ask before `tool`.
    fn wants(&self, tool: &str) -> Option<String> {
        let same = self.is_in == tool || (tool == PEN && self.is_in == FINE);
        (!same).then(|| format!("Take out {} and put in {tool}.", self.is_in))
    }
}

/// The machine of the walks with its three tools, a kept job with the 60°
/// blade and one of two steps with the 45° blade.
fn walked() -> (Bench, [(&'static str, String); 3], FrozenJob) {
    let mut b = bench(JINKA);
    let (sixty, first) = (b.blade(60.0, 0.38), b.first());
    let fine = b.pen(FINE);
    b.cuts_with(&sixty);
    write(&b, &b.frozen());
    let two = b.step("blade");
    b.cuts_with(&first);
    b.pick(two, &first);
    let both = b.frozen();
    (b, [(FORTY, first), (SIXTY, sixty), (FINE, fine)], both)
}

fn id_of<'a>(ids: &'a [(&'static str, String); 3], tool: &str) -> &'a str {
    &ids.iter().find(|(name, _)| *name == tool).unwrap().1
}

/// Every sequence of up to four things on the machine alone, as
/// machines.toml keeps it: it always says what really is in it.
#[test]
fn a_machine_knows_what_is_in_it_after_every_sequence() {
    use flatcraft_engine::machine_tools::{
        back_on_the_list, is_in_now, setup_is_in, take_off_the_list,
    };
    let (mut b, ids, _) = walked();
    let two = b.s.doc().document.job.steps[1].id.0;
    run(&mut b.s, "steps.remove", json!({ "id": two }));
    let mut setups: Vec<(&str, Setup)> = Vec::new();
    for tool in [FORTY, SIXTY, FINE, PEN] {
        match tool {
            PEN => b.any_pen(),
            _ => b.pick(1, id_of(&ids, tool)),
        }
        b.step_mut(1).tool = match tool {
            FORTY | SIXTY => Tool::Blade,
            _ => Tool::Pen,
        };
        setups.push((tool, setup_after(&b.frozen(), 0)));
    }
    let put = |m: &mut Machine, tool: &str| {
        let setup = setups.iter().find(|(name, _)| *name == tool);
        setup_is_in(m, &setup.unwrap().1);
    };
    let all = [
        Do::Job(1, FORTY),
        Do::Job(1, SIXTY),
        Do::Job(1, FINE),
        Do::Job(1, PEN),
        Do::Tab(1, FORTY),
        Do::Tab(1, SIXTY),
        Do::Tab(1, FINE),
        Do::Remove,
        Do::Undo,
        Do::Restart,
        Do::Again,
        Do::Open,
        Do::During,
    ];
    let mut wrong = Vec::new();
    let mut seen = 0;
    let mut open = vec![(Vec::new(), b.saved(), Truth::START, None::<RemovedTool>)];
    while let Some((walk, m, truth, removed)) = open.pop() {
        for what in all {
            let Some(truth) = truth.after(what) else {
                continue;
            };
            let (mut m, mut removed) = (m.clone(), removed.clone());
            match what {
                Do::Job(_, tool) => put(&mut m, tool),
                Do::Tab(_, tool) => is_in_now(&mut m, id_of(&ids, tool)).unwrap(),
                Do::Remove => {
                    removed = Some(take_off_the_list(&mut m, id_of(&ids, SIXTY)).unwrap());
                }
                Do::Undo => back_on_the_list(&mut m, removed.take().unwrap()).unwrap(),
                Do::Restart => {
                    let kept = serde_json::to_value(&m).unwrap();
                    m = serde_json::from_value(kept).unwrap();
                    removed = None;
                }
                Do::Again => put(&mut m, SIXTY),
                Do::Open => {
                    is_in_now(&mut m, id_of(&ids, SIXTY)).unwrap();
                    put(&mut m, FORTY);
                }
                Do::During => {
                    put(&mut m, FORTY);
                    is_in_now(&mut m, id_of(&ids, SIXTY)).unwrap();
                }
            }
            seen += 1;
            let mut walk = walk.clone();
            walk.push(what);
            let is = m.holds().unwrap();
            let says = match (is.tool, is.id.as_deref(), is.name.as_deref()) {
                (Tool::Blade, Some(_), Some("45° blade" | "First blade")) => FORTY,
                (Tool::Blade, Some(_), Some("60° blade")) => SIXTY,
                (Tool::Pen, Some(_), Some(FINE)) => FINE,
                (Tool::Pen, None, None) => PEN,
                _ => "something else",
            };
            if says != truth.is_in {
                wrong.push(format!("{walk:?}: {says}, not {}", truth.is_in));
            }
            if walk.len() < 4 {
                open.push((walk, m, truth, removed));
            }
        }
    }
    assert!(seen > 10_000, "{seen}");
    wrong.sort_by_key(String::len);
    let first = &wrong[..wrong.len().min(20)];
    assert!(wrong.is_empty(), "{} of {seen}: {first:#?}", wrong.len());
}

/// Two windows on one config dir. They serve one walk after the other.
struct Walk {
    windows: Vec<Bench>,
    ids: [(&'static str, String); 3],
    /// Two steps with the 45° blade.
    both: FrozenJob,
    /// The files as they were before the first walk.
    files: Vec<(std::path::PathBuf, Vec<u8>)>,
    truth: Truth,
    removed: Option<RemovedTool>,
}

fn files_in(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
    let mut files = Vec::new();
    let mut dirs = vec![dir.to_path_buf()];
    while let Some(dir) = dirs.pop() {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                dirs.push(path);
            } else {
                files.push(path);
            }
        }
    }
    files
}

impl Walk {
    fn new() -> Self {
        let (b, ids, both) = walked();
        let files = files_in(b.d.config.path()).into_iter();
        Self {
            files: files
                .map(|p| (p.clone(), std::fs::read(p).unwrap()))
                .collect(),
            windows: vec![b.window(), b.window()],
            ids,
            both,
            truth: Truth::START,
            removed: None,
        }
    }

    /// As new: the files of before, and windows whose runners know nothing.
    fn reset(&mut self) {
        let dir = self.windows[0].d.config.path().to_path_buf();
        for path in files_in(&dir) {
            if !self.files.iter().any(|(p, _)| *p == path) {
                std::fs::remove_file(path).unwrap();
            }
        }
        for (path, bytes) in &self.files {
            std::fs::write(path, bytes).unwrap();
        }
        for b in &mut self.windows {
            b.fake = Fake::default();
            // Makes a new runner: all it remembers is in there.
            b.s.use_transports(Box::new(b.fake.clone()));
            assert!(b.s.jobs.jobs().is_empty());
            b.s.machines = Machines::read(&dir).unwrap();
        }
        (self.truth, self.removed) = (Truth::START, None);
    }

    fn design(&mut self, w: usize, tool: &str) {
        let b = &mut self.windows[w - 1];
        if tool == PEN {
            return b.any_pen();
        }
        b.step_mut(1).tool = if tool == FINE { Tool::Pen } else { Tool::Blade };
        b.pick(1, id_of(&self.ids, tool));
    }

    fn tab(&mut self, w: usize, tool: &str) {
        let b = &mut self.windows[w - 1];
        let id = id_of(&self.ids, tool);
        b.s.put_tool_in(&b.m.clone(), id).unwrap();
    }

    fn right(&self, tool: &str, c: &Check) -> Result<(), String> {
        let (asked, wanted) = (swap(&c.hand_actions), self.truth.wants(tool));
        if asked == wanted.as_deref() {
            return Ok(());
        }
        Err(format!("asked {asked:?}, not {wanted:?}"))
    }

    /// An error: a check was wrong.
    fn step(&mut self, what: Do) -> Result<(), String> {
        let after = self.truth.after(what).expect("a walk that is possible");
        let m = self.windows[0].m.clone();
        match what {
            Do::Job(w, tool) => {
                self.design(w, tool);
                let b = &self.windows[w - 1];
                self.right(tool, &b.run(b.frozen())[0])?;
            }
            Do::Tab(w, tool) => self.tab(w, tool),
            Do::Remove => {
                let id = id_of(&self.ids, SIXTY);
                self.removed = Some(self.windows[0].s.remove_tool(&m, id).unwrap());
            }
            Do::Undo => {
                let was = self.removed.take().unwrap();
                self.windows[0].s.put_tool_back(&m, was).unwrap();
            }
            Do::Restart => {
                self.windows[0] = self.windows[0].window();
                self.removed = None;
            }
            Do::Again => self.right(SIXTY, &run_again(&self.windows[0])[0])?,
            Do::Open => {
                self.design(1, FORTY);
                let b = &self.windows[0];
                let id = b.s.jobs.submit(b.frozen());
                let old = b.check(id, 0);
                self.right(FORTY, &old)?;
                self.tab(2, SIXTY);
                self.truth.put_in(SIXTY);
                let b = &self.windows[0];
                b.start(id);
                let asks_again = |s: &JobState| match s {
                    JobState::Waiting(c) => c.number != old.number,
                    JobState::Running { .. } | JobState::Done => true,
                    _ => false,
                };
                b.until("a new check", id, asks_again);
                let JobState::Waiting(new) = b.s.jobs.get(id).unwrap().state else {
                    return Err("the go for the old check started the job".into());
                };
                self.right(FORTY, &new)?;
                b.start(id);
                assert_eq!(b.ended(id), JobState::Done);
            }
            Do::During => {
                let id = self.windows[0].s.jobs.submit(self.both.clone());
                for i in 0..2 {
                    let b = &self.windows[0];
                    let sent = b.sent().len();
                    self.right(FORTY, &b.check(id, i))?;
                    b.fake.with(|s| s.hold = true);
                    b.start(id);
                    wait_until("sent", || b.sent().len() != sent);
                    self.tab(2, SIXTY);
                    self.truth.put_in(SIXTY);
                    self.windows[0].fake.with(|s| s.hold = false);
                }
                assert_eq!(self.windows[0].ended(id), JobState::Done);
            }
        }
        self.truth = after;
        Ok(())
    }

    /// Both windows ask the right thing before both blades and the pen.
    fn probe(&mut self) -> Result<(), String> {
        for (w, tool) in [(1, FORTY), (2, FORTY), (1, PEN), (1, SIXTY)] {
            if tool == SIXTY && !self.truth.listed {
                continue;
            }
            self.design(w, tool);
            let (asked, wanted) = (self.windows[w - 1].asks(), self.truth.wants(tool));
            if asked != wanted {
                return Err(format!("then window {w} asked {asked:?}, not {wanted:?}"));
            }
        }
        Ok(())
    }
}

/// The same through the real runner and the real files of two windows: the
/// next check asks for what is really in the machine.
#[test]
fn the_check_knows_what_is_in_after_any_sequence() {
    let walks: &[&[Do]] = &[
        // Each thing once.
        &[Do::Job(1, FORTY)],
        &[Do::Job(1, SIXTY)],
        &[Do::Job(1, FINE)],
        &[Do::Job(1, PEN)],
        &[Do::Job(2, FORTY)],
        &[Do::Job(2, PEN)],
        &[Do::Tab(1, FORTY)],
        &[Do::Tab(1, SIXTY)],
        &[Do::Tab(1, FINE)],
        &[Do::Tab(2, FORTY)],
        &[Do::Remove],
        &[Do::Remove, Do::Undo],
        &[Do::Restart],
        &[Do::Again],
        &[Do::Open],
        &[Do::During],
        // Around a pen of no name.
        &[Do::Job(1, FORTY), Do::Job(2, PEN)],
        &[Do::Job(1, FORTY), Do::Job(1, PEN), Do::Tab(1, FORTY)],
        &[Do::Job(1, PEN), Do::Tab(2, FORTY)],
        &[Do::Job(1, PEN), Do::Open, Do::Restart],
        &[Do::Job(1, SIXTY), Do::Job(1, PEN), Do::Remove],
        &[Do::Job(1, PEN), Do::Remove, Do::Restart],
        &[Do::Job(1, PEN), Do::Remove, Do::Again, Do::Job(1, FORTY)],
        // Around a removed blade.
        &[Do::Job(1, SIXTY), Do::Remove, Do::Undo],
        &[Do::Job(1, SIXTY), Do::Remove, Do::Job(1, FORTY), Do::Undo],
        &[Do::Job(1, SIXTY), Do::Remove, Do::Tab(2, FORTY), Do::Undo],
        &[Do::Job(1, SIXTY), Do::Remove, Do::Again, Do::Restart],
        &[Do::Job(1, SIXTY), Do::Remove, Do::Again, Do::Undo],
        &[Do::Tab(1, FINE), Do::Remove, Do::Again, Do::Tab(1, FORTY)],
        &[Do::During, Do::Remove, Do::Restart, Do::Again],
    ];
    let next = Mutex::new(walks.iter());
    let wrong = Mutex::new(Vec::new());
    std::thread::scope(|threads| {
        for _ in 0..4 {
            threads.spawn(|| {
                let mut w = Walk::new();
                loop {
                    let Some(walk) = next.lock().unwrap().next() else {
                        return;
                    };
                    let mut done = walk.iter().try_for_each(|what| w.step(*what));
                    if done.is_ok() {
                        done = w.probe();
                    }
                    if let Err(why) = done {
                        wrong.lock().unwrap().push(format!("{walk:?}: {why}"));
                        // A job may wait still.
                        w = Walk::new();
                    }
                    w.reset();
                }
            });
        }
    });
    let mut wrong = wrong.into_inner().unwrap();
    wrong.sort();
    assert!(
        wrong.is_empty(),
        "{} wrong:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
}

/// The person changes the tool, or another window does, while a check is
/// open: the go for the old check starts nothing.
#[test]
fn another_tool_while_the_check_is_open_asks_again() {
    let mut b = bench(JINKA);
    let sixty = b.blade(60.0, 0.38);
    let first = b.first();
    b.cuts_with(&first);
    let id = b.s.jobs.submit(b.frozen());
    assert_eq!(swap(&b.check(id, 0).hand_actions), None);
    let mut other = b.window();
    other.s.put_tool_in(&b.m, &sixty).unwrap();
    b.start(id);
    let asks = |s: &JobState| match s {
        JobState::Waiting(c) => swap(&c.hand_actions) == Some(SIXTY_OUT),
        _ => false,
    };
    b.until("the new check", id, asks);
    assert!(b.sent().is_empty());
    b.start(id);
    assert_eq!(b.ended(id), JobState::Done);
}

/// The same while a step runs: the next one asks, also when it would start
/// by itself, and what the person said stays after the job.
#[test]
fn another_tool_during_a_step_is_seen_by_the_next() {
    // A send-only plotter waits before every step, the Cameo does not.
    for (preset, pause) in [(JINKA, true), (JINKA, false), (CAMEO, true), (CAMEO, false)] {
        let mut b = bench(preset);
        let sixty = b.blade(60.0, 0.38);
        let (m, first) = (b.m.clone(), b.first());
        let name = b.saved().tools[0].name.clone();
        let wanted = format!("Take out the 60° blade and put in the {name}.");
        let two = b.step("blade");
        b.pick(1, &first);
        b.pick(two, &first);
        b.step_mut(two).pause_before = pause;
        b.fake.with(|s| s.hold = true);
        let id = b.s.jobs.submit(b.frozen());
        b.check(id, 0);
        b.start(id);
        let sends = |s: &JobState| matches!(s, JobState::Running { .. });
        b.until("running", id, sends);
        wait_until("sent", || !b.sent().is_empty());
        b.s.put_tool_in(&m, &sixty).unwrap();
        b.fake.with(|s| s.hold = false);
        assert_eq!(swap(&b.check(id, 1).hand_actions), Some(&*wanted));
        b.s.jobs.stop(id);
        b.ended(id);
        assert_eq!(
            b.asks().as_deref(),
            Some(&*wanted),
            "{preset}, pause {pause}"
        );
    }
}

/// What the person says during the last step stays after the job.
#[test]
fn the_end_of_a_job_changes_no_tool() {
    let mut b = bench(JINKA);
    let sixty = b.blade(60.0, 0.38);
    b.any_pen();
    b.fake.with(|s| s.hold = true);
    let id = b.s.jobs.submit(b.frozen());
    b.check(id, 0);
    b.start(id);
    wait_until("sent", || !b.sent().is_empty());
    b.s.put_tool_in(&b.m.clone(), &sixty).unwrap();
    b.fake.with(|s| s.hold = false);
    assert_eq!(b.ended(id), JobState::Done);
    b.cuts_with(&sixty);
    assert_eq!(b.asks(), None);
}

/// A job that waits since before the machine had a list was made for the
/// blade of then: with another one in, its check asks for that.
#[test]
fn a_job_from_before_the_list_asks_for_the_blade_of_then() {
    let mut b = bench(JINKA);
    let job = b.frozen();
    assert_eq!(job.steps[0].tool_id, None);
    let ahead = b.s.jobs.submit(job.clone());
    let id = b.s.jobs.submit(job);
    b.check(ahead, 0);
    let sixty = b.blade(60.0, 0.38);
    b.s.put_tool_in(&b.m.clone(), &sixty).unwrap();
    b.s.jobs.cancel(ahead);
    let c = b.check(id, 0);
    assert_eq!(swap(&c.hand_actions), Some(SIXTY_OUT));
    b.start(id);
    assert_eq!(b.ended(id), JobState::Done);
    assert_eq!(b.saved().blade.as_deref(), Some(FIRST_BLADE));
}

/// machines.toml cannot be read or written while a step starts: this window
/// knows all the same what is in, until the person says something else.
#[cfg(unix)]
#[test]
fn a_failed_write_does_not_forget_the_tool() {
    use std::os::unix::fs::PermissionsExt;
    for broken in [true, false] {
        for later in [true, false] {
            let mut b = bench(JINKA);
            let sixty = b.blade(60.0, 0.38);
            let (m, first) = (b.m.clone(), b.first());
            b.cuts_with(&sixty);
            let job = b.frozen();
            let dir = b.d.config.path().to_path_buf();
            let file = dir.join("machines.toml");
            let good = std::fs::read(&file).unwrap();
            let rights = |mode| {
                std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(mode)).unwrap();
            };
            let mend = || {
                rights(0o755);
                std::fs::write(&file, &good).unwrap();
            };
            b.fake.with(|s| s.hold = true);
            let id = b.s.jobs.submit(job);
            b.check(id, 0);
            if broken {
                std::fs::write(&file, "[[machine").unwrap();
            } else {
                rights(0o555);
            }
            b.start(id);
            wait_until("sent", || !b.sent().is_empty());
            if !later {
                mend();
            }
            b.fake.with(|s| s.hold = false);
            assert_eq!(b.ended(id), JobState::Done);
            if later {
                mend();
            } else {
                // The end of the job wrote it down after all.
                let saved = b.saved().blade;
                assert_eq!(saved.as_deref(), Some(&*sixty), "broken {broken}");
            }
            b.cuts_with(&first);
            let what = format!("broken {broken}, later {later}");
            assert_eq!(b.asks().as_deref(), Some(SIXTY_OUT), "{what}");
            b.s.put_tool_in(&m, &first).unwrap();
            assert_eq!(b.asks(), None, "{what}");
        }
    }
}

/// The setting of a cap belongs to its blade.
#[test]
fn the_cap_of_another_blade_is_not_named() {
    let cap = |b: &Bench| {
        let id = b.s.jobs.submit(b.frozen());
        let lines = b.check(id, 0).hand_actions;
        b.s.jobs.cancel(id);
        b.until("cancelled", id, |s| *s == JobState::Cancelled);
        lines.into_iter().find(|l| l.contains("blade cap"))
    };
    let turned = Some("Turn the blade cap from 3 to 5.".to_string());
    // The job ran before the machine had a list.
    let mut b = bench(CAMEO);
    b.step_mut(1).blade_setting = Some(3);
    b.run(b.frozen());
    b.step_mut(1).blade_setting = Some(5);
    assert_eq!(cap(&b), turned);
    let sixty = b.blade(60.0, 0.38);
    let (m, first) = (b.m.clone(), b.first());
    b.cuts_with(&first);
    assert_eq!(cap(&b), turned, "the same blade");
    b.s.put_tool_in(&m, &sixty).unwrap();
    b.cuts_with(&sixty);
    assert_eq!(cap(&b), None, "put in on the Machine tab");
    b.s.put_tool_in(&m, &first).unwrap();
    b.cuts_with(&first);
    // The same after a job with the list.
    b.step_mut(1).blade_setting = Some(3);
    b.run(b.frozen());
    b.step_mut(1).blade_setting = Some(5);
    assert_eq!(cap(&b), turned);
    assert_eq!(cap(&b.window_like(&first)), turned, "after a restart");
    // An added blade has no numbered cap to turn.
    b.cuts_with(&sixty);
    b.s.put_tool_in(&m, &sixty).unwrap();
    assert_eq!(cap(&b), None);
    assert_eq!(cap(&b.window_like(&sixty)), None, "restart");
}

#[test]
fn a_blade_step_takes_the_pen_out() {
    let mut b = bench(JINKA);
    let fine = b.pen("Fineliner 0.4");
    let first = b.first();
    b.any_pen();
    b.pick(1, &fine);
    b.run(b.frozen());
    assert_eq!(b.saved().pen_in.as_deref(), Some(&*fine));
    b.cuts_with(&first);
    b.run(b.frozen());
    assert_eq!(b.saved().pen_in, None);
}

#[test]
fn a_renamed_tool_goes_by_its_new_name() {
    let mut b = bench(JINKA);
    let sixty = b.blade(60.0, 0.38);
    let (m, first) = (b.m.clone(), b.first());
    b.cuts_with(&sixty);
    b.run(b.frozen());
    let name = ToolChange::Name("Sharp one".into());
    b.s.change_tool(&m, &sixty, name).unwrap();
    b.cuts_with(&first);
    assert_eq!(
        b.asks().as_deref(),
        Some("Take out the Sharp one and put in the 45° blade.")
    );
}

/// The blade of a kept job has another offset now: the job keeps its own,
/// and its check says so once, for the step with that blade.
#[test]
fn run_it_again_names_the_changed_offset_of_its_blade() {
    let (mut b, job, sixty) = kept();
    let m = b.m.clone();
    b.s.change_tool(&m, &sixty, ToolChange::Offset(0.9))
        .unwrap();
    let checks = run_again(&b);
    assert_eq!(checks[0].changed_since, Vec::<String>::new());
    assert_eq!(
        checks[1].changed_since,
        ["The blade offset was 0.38 mm and is 0.90 mm now. This job keeps 0.38 mm."]
    );
    assert_eq!(b.sent(), bytes(&job));
    // The first blade got an offset of its own since.
    let first = b.first();
    b.s.change_tool(&m, &sixty, ToolChange::Offset(0.38))
        .unwrap();
    b.s.change_tool(&m, &first, ToolChange::Offset(0.5))
        .unwrap();
    let checks = run_again(&b);
    // It had that of the preset then.
    let of_the_preset = b.s.profiles.plotter(JINKA).unwrap().blade_offset_mm;
    let line = format!(
        "The blade offset was {of_the_preset:.2} mm and is 0.50 mm now. This job keeps {of_the_preset:.2} mm."
    );
    assert_eq!(checks[0].changed_since, [line]);
    assert_eq!(checks[1].changed_since, Vec::<String>::new());
    assert_eq!(b.sent()[2..], bytes(&job));
}

/// The blade of a kept job is not in the list any more.
#[test]
fn run_it_again_says_that_its_blade_is_gone() {
    let (mut b, job, sixty) = kept();
    let m = b.m.clone();
    b.s.remove_tool(&m, &sixty).unwrap();
    let checks = run_again(&b);
    assert_eq!(checks[0].changed_since, Vec::<String>::new());
    assert_eq!(
        checks[1].changed_since,
        [
            "The 60° blade of this job is not in the list of tools any more. Put it in to run the job as it was, or press Use these settings instead."
        ]
    );
    assert_eq!(b.sent(), bytes(&job));

    // A job from before the list names no blade.
    let mut b = bench(JINKA);
    write(&b, &b.frozen());
    let sixty = b.blade(60.0, 0.38);
    let m = b.m.clone();
    b.s.remove_tool(&m, FIRST_BLADE).unwrap();
    b.s.put_tool_in(&m, &sixty).unwrap();
    let c = run_again(&b).remove(0);
    assert_eq!(
        c.changed_since,
        [
            "The blade of this job is not in the list of tools any more. Put it in to run the job as it was, or press Use these settings instead."
        ]
    );
    assert_eq!(
        swap(&c.hand_actions),
        Some("Take out the 60° blade and put in the blade.")
    );
}

/// An entry of 0.4.0 of a job that only drew wears no blade.
#[test]
fn an_old_pen_job_counts_no_metres() {
    let mut b = bench(JINKA);
    b.blade(60.0, 0.38);
    let first = b.first();
    let mut e = sample(&b);
    mark(&mut b, &[&first]);
    let from = b.metres(Some(&first)).unwrap();
    log_old(&b, &e, None, 5.0);
    near(b.metres(Some(&first)), from + 5.0);
    for s in &mut e.steps {
        s.tool = Tool::Pen;
    }
    log_old(&b, &e, None, 7.0);
    near(b.metres(Some(&first)), from + 5.0);
}

/// The preset got a material machine file after the list was made: the
/// first blade still has its old id there, and its cuts that of the file.
#[test]
fn the_first_blade_has_the_id_of_the_machine_file_in_the_log() {
    let mut b = bench(CAMEO);
    b.blade(60.0, 0.38);
    let of_the_file = b.first();
    assert_ne!(of_the_file, FIRST_BLADE);
    let mut all = Machines::read(b.d.config.path()).unwrap();
    let m = all.list.iter_mut().find(|m| m.id == b.m).unwrap();
    m.tools[0].id = FIRST_BLADE.into();
    m.tools[0].new_blade_at = Some("2026-01-01T00:00:00Z".into());
    m.blade = Some(FIRST_BLADE.into());
    all.save(b.d.config.path()).unwrap();
    let mut b = b.window();
    b.cuts_with(FIRST_BLADE);
    b.run(b.frozen());
    let log = b.s.cut_log();
    let e = log.entries.last().unwrap().clone();
    assert_eq!(e.steps[0].blade.as_deref(), Some(&*of_the_file));
    assert_eq!(log.blade_angle(&b.m.0, &of_the_file), Some(45.0));
    near(b.metres(Some(FIRST_BLADE)), e.size.cut_mm / 1000.0);
    let mark = |b: &Bench| b.saved().tools[0].new_blade_at.clone();
    let was = mark(&b);
    b.s.record_rating(&e.id, &[answer(0)], "", true).unwrap();
    assert_ne!(mark(&b), was);
}

/// Several blades were rated and none of them is in: the last one is new.
#[test]
fn of_several_rated_blades_the_last_one_is_new() {
    let (mut b, e, _) = two_blades();
    let m = b.m.clone();
    let third = b.blade(30.0, 0.3);
    b.s.put_tool_in(&m, &third).unwrap();
    let marks = |b: &Bench| -> Vec<Option<String>> {
        let tools = b.saved().tools;
        tools.iter().map(|t| t.new_blade_at.clone()).collect()
    };
    let was = marks(&b);
    b.s.record_rating(&e.id, &[answer(0), answer(1)], "", true)
        .unwrap();
    let is = marks(&b);
    let changed: Vec<usize> = (0..3).filter(|i| was[*i] != is[*i]).collect();
    assert_eq!(changed, [1]);
}

/// A force ladder is made for the blade picked for the active step.
#[test]
fn a_force_ladder_takes_the_picked_blade() {
    let mut b = bench(GPGL);
    let sixty = b.blade(60.0, 0.38);
    b.cuts_with(&sixty);
    b.step_mut(1).tool_name = "60° blade".into();
    run(
        &mut b.s,
        "materials.force_ladder",
        json!({ "id": "copy-paper" }),
    );
    let step = b.s.doc().document.job.steps.last().unwrap();
    assert_ne!(step.id, StepId(1));
    assert_eq!(
        (step.tool_id.as_deref(), &*step.tool_name),
        (Some(&*sixty), "60° blade")
    );
}

/// machines.toml keeps its shape while no tool is gone from the list.
#[test]
fn a_machine_without_tools_is_written_as_before() {
    let b = bench(JINKA);
    b.run(b.frozen());
    let text = std::fs::read_to_string(b.d.config.path().join("machines.toml")).unwrap();
    for new in ["gone", "tool_at", "pen_in", "tools"] {
        assert!(!text.contains(new), "{new}: {text}");
    }
}

/// A go is for the check it was given for: once the job asks again, because
/// another tool went in, one for the check of before starts nothing.
#[test]
fn a_go_for_the_old_check_does_not_start_the_new_one() {
    use flatcraft_engine::jobs::runner::{ASKS_AGAIN, OTHER_CHECK};
    use flatcraft_engine::session::CommandError;
    let refused = |why: &str| Err(CommandError::Refused(why.into()));
    for by_command in [false, true] {
        let mut b = bench(JINKA);
        let sixty = b.blade(60.0, 0.38);
        let (m, first) = (b.m.clone(), b.first());
        b.cuts_with(&first);
        std::fs::write(
            b.d.config.path().join("preferences.toml"),
            "allow_agent_cuts = true\n",
        )
        .unwrap();
        let id = b.s.jobs.submit(b.frozen());
        let old = b.check(id, 0);
        b.s.put_tool_in(&m, &sixty).unwrap();
        // An agent's go for the check it read: asked again.
        b.s.jobs.start(id, Origin::Agent, true).unwrap();
        b.until("the new check", id, |s| match s {
            JobState::Waiting(c) => c.number != old.number,
            _ => false,
        });
        let new = b.check(id, 0);
        assert_eq!(swap(&new.hand_actions), Some(SIXTY_OUT));
        let jobs = Arc::clone(&b.s.jobs);
        let click = jobs.start_if(id, old.number, 0, &old.reason, Origin::User, false);
        assert_eq!(click, refused(OTHER_CHECK), "a click");
        let mut agent = |number: Option<u64>| {
            if by_command {
                let mut p = json!({ "id": id.0 });
                if let Some(n) = number {
                    p["check"] = json!(n);
                }
                b.s.execute("jobs.start", p, Origin::Agent).map(|_| ())
            } else {
                jobs.start_numbered(id, number, Origin::Agent, true)
            }
        };
        assert_eq!(agent(Some(old.number)), refused(OTHER_CHECK));
        assert_eq!(agent(None), refused(ASKS_AGAIN));
        // jobs.get shows the number.
        agent(Some(new.number)).unwrap();
        assert_eq!(b.ended(id), JobState::Done);
        assert_eq!(b.sent().len(), 1);
    }
    let mut b = bench(JINKA);
    let id = b.s.jobs.submit(b.frozen());
    let c = b.check(id, 0);
    let got =
        b.s.execute("jobs.get", json!({ "id": id.0 }), Origin::Agent);
    assert_eq!(got.unwrap()["check"]["number"], json!(c.number));
    // A check that did not change needs no number.
    b.s.jobs.start(id, Origin::Agent, true).unwrap();
    assert_eq!(b.ended(id), JobState::Done);
}

/// While a job cuts, the list of its machine keeps the tools it has.
#[test]
fn a_running_job_keeps_the_tools_in_the_list() {
    const BUSY: &str = "A job is running on this machine. Change its tools when it is done.";
    let busy = || Err::<(), String>(BUSY.into());
    let fine = NewTool::Pen {
        name: "Fineliner 0.4".into(),
        speed: 5,
        force: 10,
    };
    let hold = |b: &Bench| {
        b.fake.with(|s| s.hold = true);
        let id = b.s.jobs.submit(b.frozen());
        b.check(id, 0);
        id
    };
    let go = |b: &Bench, id: JobId| {
        b.start(id);
        wait_until("sent", || !b.sent().is_empty());
    };
    let done = |b: &Bench, id: JobId| {
        b.fake.with(|s| s.hold = false);
        assert_eq!(b.ended(id), JobState::Done);
    };

    // The first list.
    let mut b = bench(JINKA);
    let m = b.m.clone();
    let id = hold(&b);
    go(&b, id);
    let before = b.saved();
    assert_eq!(b.s.add_tool(&m, fine.clone(), None).map(|_| ()), busy());
    assert_eq!(b.saved(), before);
    done(&b, id);
    b.s.add_tool(&m, fine.clone(), None).unwrap();

    // A list that is there: more tools may come, none may go or come back.
    let mut b = bench(JINKA);
    let m = b.m.clone();
    let (sixty, thirty) = (b.blade(60.0, 0.38), b.blade(30.0, 0.3));
    let was = b.s.remove_tool(&m, &thirty).unwrap();
    let id = hold(&b);
    // One that only waits is frozen: it blocks nothing.
    b.s.put_tool_back(&m, was).unwrap();
    let was = b.s.remove_tool(&m, &thirty).unwrap();
    go(&b, id);
    let tools = b.saved().tools;
    assert_eq!(b.s.remove_tool(&m, &sixty).map(|_| ()), busy());
    assert_eq!(b.s.put_tool_back(&m, was.clone()), busy());
    assert_eq!(b.saved().tools, tools);
    b.s.add_tool(&m, fine, None).unwrap();
    done(&b, id);
    b.s.put_tool_back(&m, was).unwrap();
    b.s.remove_tool(&m, &sixty).unwrap();
}

/// A window that sends over USB holds a lock that the others see.
#[test]
fn the_usb_job_of_another_window_keeps_the_tools_too() {
    let mut b = bench(CAMEO);
    let sixty = b.blade(60.0, 0.38);
    let m = b.m.clone();
    let path = flatcraft_engine::locks::sending_lock_path(b.d.config.path(), &m);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let lock = std::fs::File::create(&path).unwrap();
    lock.lock().unwrap();
    let got = b.s.remove_tool(&m, &sixty).map(|_| ());
    assert_eq!(
        got,
        Err("A job is running on this machine. Change its tools when it is done.".into())
    );
    lock.unlock().unwrap();
    b.s.remove_tool(&m, &sixty).unwrap();
}

#[test]
fn a_job_start_remembers_the_pen_used_last() {
    let mut b = bench(JINKA);
    let gel = b.pen("Gel");
    let step = b.step_mut(1);
    step.tool = Tool::Pen;
    step.tool_id = Some(gel.clone());
    step.tool_name = "Gel".into();
    assert_eq!(b.saved().remembered.pen, None);
    b.run(b.frozen());
    assert_eq!(b.saved().remembered.pen, Some(gel));
}

/// The step draws with a pen of another computer, known by its name.
fn pen_of_elsewhere(b: &mut Bench, name: &str) {
    let step = b.step_mut(1);
    step.tool = Tool::Pen;
    step.tool_id = Some("pen-of-another-computer".into());
    step.tool_name = name.into();
}

#[test]
fn a_pen_known_by_name_is_remembered_after_a_job() {
    let mut b = bench(JINKA);
    b.blade(60.0, 0.38);
    pen_of_elsewhere(&mut b, "Fineliner 0.4");
    assert!(b.asks().is_some());
    b.run(b.frozen());
    assert_eq!(b.asks(), None, "{:?}", b.saved().remembered);
    // Capitals and spaces aside.
    pen_of_elsewhere(&mut b, "fineliner   0.4");
    assert_eq!(b.asks(), None);
    pen_of_elsewhere(&mut b, "Biro");
    assert_eq!(
        b.asks().as_deref(),
        Some("Take out Fineliner 0.4 and put in Biro.")
    );
    // The blade goes back in.
    let first = b.first();
    b.s.put_tool_in(&b.m.clone(), &first).unwrap();
    assert_eq!(b.saved().remembered.gone, None);
}

#[test]
fn removing_the_pen_known_by_name_forgets_it_too() {
    let mut b = bench(JINKA);
    b.blade(60.0, 0.38);
    pen_of_elsewhere(&mut b, "Fineliner 0.4");
    b.run(b.frozen());
    let listed = b.pen("Fineliner 0.4");
    b.s.remove_tool(&b.m.clone(), &listed).unwrap();
    let held = b.saved().holds().unwrap();
    assert_eq!((held.tool, held.id), (Tool::Blade, Some(b.first())));
    assert_eq!(b.saved().remembered.gone, None);
}

/// A cap that is switched off while its job waits is not asked for any more,
/// and the go for the check of before starts nothing. The job stays as it is:
/// with the cap on again it asks for its number. The log has no number for a
/// blade without a cap.
#[test]
fn a_cap_switched_off_is_not_asked_for() {
    let cap = |c: &Check| c.hand_actions.iter().find(|l| l.contains("cap")).cloned();
    let mut b = bench(CAMEO);
    b.blade(60.0, 0.38);
    let (m, first) = (b.m.clone(), b.first());
    b.cuts_with(&first);
    b.step_mut(1).blade_setting = Some(3);
    b.run(b.frozen());
    assert_eq!(logged_caps(&b), (Some(3), Some(3)));
    let sent = b.sent();
    b.step_mut(1).blade_setting = Some(5);
    let id = b.s.jobs.submit(b.frozen());
    let c = b.check(id, 0);
    assert!(cap(&c).is_some_and(|l| l.contains('5')), "{c:?}");
    // The cap is switched, then the go for the check `old`: the next check.
    let switched = |b: &mut Bench, on: bool, old: &Check| {
        b.s.change_tool(&m, &first, ToolChange::NumberedCap(on))
            .unwrap();
        b.start(id);
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let again = b.check(id, 0);
            if again.number != old.number {
                assert_eq!(b.sent(), sent, "nothing was sent");
                break again;
            }
            assert!(Instant::now() < deadline, "no other check");
            std::thread::sleep(Duration::from_millis(2));
        }
    };
    let off = switched(&mut b, false, &c);
    assert_eq!((cap(&off), off.tool.setting()), (None, None), "{off:?}");
    let on = switched(&mut b, true, &off);
    assert!(cap(&on).is_some_and(|l| l.contains('5')), "{on:?}");
    let off = switched(&mut b, false, &on);
    assert_eq!((cap(&off), off.tool.setting()), (None, None), "{off:?}");
    b.start(id);
    assert_eq!(b.ended(id), JobState::Done);
    assert_eq!(logged_caps(&b), (None, None));
}

/// The cap number of the last job in the log, and that of its first step.
fn logged_caps(b: &Bench) -> (Option<u8>, Option<u8>) {
    let log = b.s.cut_log();
    let e = log.entries.last().unwrap();
    (e.blade_depth, e.steps[0].blade_depth)
}

/// The same for a kept job that runs again.
#[test]
fn run_it_again_asks_for_no_cap_that_is_gone() {
    let mut b = bench(CAMEO);
    let sixty = b.blade(60.0, 0.38);
    let (m, first) = (b.m.clone(), b.first());
    b.cuts_with(&first);
    b.step_mut(1).blade_setting = Some(5);
    let job = b.frozen();
    write(&b, &job);
    b.s.put_tool_in(&m, &sixty).unwrap();
    assert_eq!(run_again(&b)[0].tool.setting(), Some("5"));
    assert_eq!(logged_caps(&b), (Some(5), Some(5)));
    b.s.change_tool(&m, &first, ToolChange::NumberedCap(false))
        .unwrap();
    let checks = run_again(&b);
    assert_eq!(checks[0].tool.setting(), None, "{:?}", checks[0]);
    assert_eq!(logged_caps(&b), (None, None));
    assert_eq!(b.sent()[1..], bytes(&job), "it sends what it sent");
}

// ------------------------------------------- another FlatCraft process

/// The offset of the tool `id` as an agent sees it; `None`: not listed.
fn listed_offset(b: &mut Bench, id: &str) -> Option<f64> {
    let all = run(&mut b.s, "machines.list", json!({}));
    let m = (all["machines"].as_array().unwrap().iter()).find(|m| m["id"] == *b.m.0);
    let tools = m.unwrap()["tools"].as_array().unwrap().clone();
    tools.iter().find(|t| t["id"] == *id)?["offset_mm"].as_f64()
}

/// A process without a window never polls. Its commands still know the tools
/// another one changed, and a job that waits stays as it was made.
#[test]
fn a_process_without_a_window_follows_the_tools_of_another() {
    let mut a = bench(JINKA);
    let mut other = a.window();
    let m = a.m.clone();
    run(&mut a.s, "machines.list", json!({}));
    let sixty = other.blade(60.0, 0.38);
    assert_eq!(listed_offset(&mut a, &sixty), Some(0.38));
    // The first command after a change may be any.
    let thirty = other.blade(30.0, 0.3);
    run(&mut a.s, "steps.set", json!({ "id": 1, "tool_id": thirty }));
    let picked = run(&mut a.s, "steps.set", json!({ "id": 1, "tool_id": sixty }));
    assert_eq!(picked["uses_tool_id"], *sixty);
    let kept = a.frozen();
    let was = bytes(&kept);
    let id = a.s.jobs.submit(kept);
    a.check(id, 0);

    other
        .s
        .change_tool(&m, &sixty, ToolChange::Offset(0.9))
        .unwrap();
    run(&mut a.s, "steps.list", json!({}));
    other.cuts_with(&sixty);
    let now = bytes(&a.frozen());
    assert_ne!(now, was);
    assert_eq!(now, bytes(&other.frozen()));
    a.start(id);
    assert_eq!(a.ended(id), JobState::Done);
    assert_eq!(a.sent(), was, "the frozen job keeps its bytes");
}

/// The same for a command that plans without the session lock.
#[test]
fn a_send_off_the_lock_cuts_with_the_offset_of_now() {
    let mut a = bench(JINKA);
    let mut other = a.window();
    let sixty = other.blade(60.0, 0.38);
    run(&mut a.s, "steps.set", json!({ "id": 1, "tool_id": sixty }));
    let m = a.m.clone();
    other
        .s
        .change_tool(&m, &sixty, ToolChange::Offset(0.9))
        .unwrap();
    other.cuts_with(&sixty);
    let want = bytes(&other.frozen());
    let shared = Mutex::new(a.s);
    let params = json!({ "machine_id": m.0 });
    let sent =
        flatcraft_engine::unlocked::execute(&shared, "job.send", params, Origin::User).unwrap();
    a.s = shared.into_inner().unwrap();
    let id = a.s.jobs.jobs()[0].id;
    a.check(id, 0);
    a.start(id);
    assert_eq!(a.ended(id), JobState::Done);
    assert_eq!(a.sent(), want, "{sent}");
}

/// A change in the same moment, with a file of the same size, looks like no
/// change from outside.
#[test]
fn a_change_with_the_same_time_and_size_is_not_missed() {
    let mut a = bench(JINKA);
    let sixty = a.blade(60.0, 0.38);
    assert_eq!(listed_offset(&mut a, &sixty), Some(0.38));
    let path = a.d.config.path().join("machines.toml");
    let (text, time) = (
        std::fs::read_to_string(&path).unwrap(),
        std::fs::metadata(&path).unwrap().modified().unwrap(),
    );
    let new = text.replace("0.38", "0.41");
    assert!(new != text && new.len() == text.len());
    std::fs::write(&path, new).unwrap();
    let file = std::fs::File::options().write(true).open(&path).unwrap();
    file.set_modified(time).unwrap();
    assert_eq!(listed_offset(&mut a, &sixty), Some(0.41));
}

/// A file that is broken or half written keeps the list of before, until it
/// can be read again.
#[test]
fn a_broken_machines_file_keeps_the_tools() {
    let mut a = bench(JINKA);
    let sixty = a.blade(60.0, 0.38);
    let path = a.d.config.path().join("machines.toml");
    let text = std::fs::read_to_string(&path).unwrap();
    // Half written: it ends inside a number, so it is broken on every system.
    // Half the length can end between two machines, which is a whole file.
    let half = &text[..text.find("0.38").unwrap() + 2];
    for broken in ["", "[[machine]]\nid = ", half] {
        std::fs::write(&path, broken).unwrap();
        for _ in 0..2 {
            assert_eq!(listed_offset(&mut a, &sixty), Some(0.38), "{broken:?}");
            a.s.follow_tools();
            a.s.take_device_listing(Ok(Vec::new()));
        }
    }
    std::fs::remove_file(&path).unwrap();
    assert_eq!(listed_offset(&mut a, &sixty), Some(0.38), "no file");
    std::fs::write(&path, text.replace("0.38", "0.41")).unwrap();
    assert_eq!(listed_offset(&mut a, &sixty), Some(0.41));
}

/// What could not be written holds in this process: reading the file again
/// does not take it away while nobody changed the file.
#[test]
fn a_change_that_was_not_written_holds() {
    let mut a = bench(JINKA);
    let m = a.m.clone();
    // The last change of this process that was written.
    a.blade(60.0, 0.38);
    a.s.machines.rename(&m, "Only here").unwrap();
    for _ in 0..2 {
        run(&mut a.s, "machines.list", json!({}));
        a.s.follow_tools();
        assert_eq!(a.machine().name, "Only here");
    }
}

/// A window follows in its next frame, and with every USB listing.
#[test]
fn a_window_follows_the_tools_of_another() {
    for by_listing in [false, true] {
        let mut a = bench(JINKA);
        let mut other = a.window();
        let m = a.m.clone();
        let follow = |a: &mut Bench| match by_listing {
            true => a.s.take_device_listing(Ok(Vec::new())),
            false => a.s.follow_tools(),
        };
        follow(&mut a);
        let sixty = other.blade(60.0, 0.38);
        let revision = a.s.materials_revision();
        follow(&mut a);
        assert_eq!(a.machine(), other.machine(), "listing: {by_listing}");
        assert_ne!(a.s.materials_revision(), revision, "the plans are old");
        other
            .s
            .change_tool(&m, &sixty, ToolChange::Offset(0.9))
            .unwrap();
        follow(&mut a);
        assert_eq!(a.machine(), other.machine(), "listing: {by_listing}");
        other.s.put_tool_in(&m, &sixty).unwrap();
        follow(&mut a);
        assert_eq!(a.machine().blade.as_deref(), Some(&*sixty));
    }
}

/// On a cutter whose panel sets the force the start check says what to set
/// there, also when the job runs again. The kept job has no line, so an older
/// FlatCraft reads it.
#[test]
fn the_check_says_what_to_set_on_the_panel() {
    let mut b = bench(JINKA);
    let to = json!({ "id": "adhesive-vinyl-permanent" });
    run(&mut b.s, "job.set_material", to);
    let pen = b.step("pen");
    let job = b.frozen();
    write(&b, &job);
    let want = "Set on the panel: about 70 g and 200 mm/s. Let the blade stick out 0.15 mm.";
    assert_eq!(job.steps[0].panel.as_deref(), Some(want));
    assert_eq!(job.steps[1].step.id.0, pen);
    let lines = |checks: &[Check]| -> Vec<Option<String>> {
        checks.iter().map(|c| c.panel.clone()).collect()
    };
    let both = [Some(want.to_string()), None];
    assert_eq!(lines(&b.run(job)), both, "a pen has none");
    assert_eq!(lines(&run_again(&b)), both);
    change(&b, |job| {
        for step in job["steps"].as_array_mut().unwrap() {
            assert!(step.get("panel").is_none());
        }
    });

    let b = bench(CAMEO);
    assert_eq!(b.frozen().steps[0].panel, None);
}

/// A job of the design as it is sent, with every line of its check.
fn as_sent(b: &Bench) -> FrozenJob {
    freeze(&b.s, b.s.doc().id(), &b.machine(), None, None).unwrap()
}

/// No number of a cap in a job of an HPGL cutter: not that of the material,
/// and not one a step has from before.
#[test]
fn an_hpgl_job_names_no_number_of_a_cap() {
    let mut b = bench(JINKA);
    for setting in [None, Some(3), Some(5)] {
        b.step_mut(1).blade_setting = setting;
        let job = as_sent(&b);
        assert_eq!(job.steps[0].tool.setting(), None, "{setting:?}");
        assert_eq!(job.steps[0].blade_depth, None, "{setting:?}");
        let c = b.run(job).remove(0);
        assert!(!c.hand_actions.iter().any(|l| l.contains("cap")), "{c:?}");
        assert!(!c.values.contains("blade"), "{}", c.values);
        assert_eq!(logged_caps(&b), (None, None));
    }
    b.blade(60.0, 0.38);
    let first = b.first();
    b.cuts_with(&first);
    let tool = as_sent(&b).steps[0].tool.clone();
    assert_eq!((tool.setting(), tool.name()), (None, Some("45° blade")));
}

/// The start check has a row for the blade only when it can say something:
/// not for a nameless one without a cap.
#[test]
fn the_check_knows_when_the_blade_has_no_line() {
    let check = |b: &Bench| b.run(as_sent(b)).remove(0);
    let mut b = bench(JINKA);
    assert!(!check(&b).names_tool);
    b.blade(60.0, 0.38);
    let first = b.first();
    b.cuts_with(&first);
    assert!(check(&b).names_tool);
    assert!(check(&bench(CAMEO)).names_tool);
}

/// A job kept with a number, from before: the check of the next run has none,
/// with a list and without. What the old entry says stays.
#[test]
fn a_kept_hpgl_job_with_a_number_asks_for_no_cap() {
    for listed in [false, true] {
        let mut b = bench(JINKA);
        if listed {
            b.blade(60.0, 0.38);
            let first = b.first();
            b.cuts_with(&first);
        }
        let mut job = as_sent(&b);
        let step = &mut job.steps[0];
        let name = step.tool.name().map(str::to_string);
        step.tool = ToolLine::of(Tool::Blade, Some(3), None).named(name);
        step.blade_depth = Some(3);
        write(&b, &job);
        let c = run_again(&b).remove(0);
        assert_eq!(c.tool.setting(), None, "{listed}");
        assert!(!c.hand_actions.iter().any(|l| l.contains("cap")), "{c:?}");
        assert_eq!(logged_caps(&b), (None, None), "{listed}");
        assert_eq!(b.sent(), bytes(&job), "{listed}");
        let kept = repeat::read(b.d.config.path(), ID).unwrap();
        assert_eq!(kept.frozen.steps[0].blade_depth, Some(3));
    }
}

/// The number was never sent: with a cap and without one, the same bytes.
#[test]
fn the_cap_changes_no_byte_of_an_hpgl_job() {
    let mut b = bench(JINKA);
    let alone = bytes(&as_sent(&b));
    b.blade(60.0, 0.38);
    let (m, first) = (b.m.clone(), b.first());
    b.cuts_with(&first);
    let without = bytes(&as_sent(&b));
    b.s.change_tool(&m, &first, ToolChange::NumberedCap(true))
        .unwrap();
    b.step_mut(1).blade_setting = Some(7);
    let job = as_sent(&b);
    assert_eq!(job.steps[0].blade_depth, Some(7));
    assert_eq!(bytes(&job), without);
    assert_eq!(alone, without);
}
