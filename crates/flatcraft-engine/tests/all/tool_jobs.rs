//! A job knows the tool of each step: the start check asks for it, a waiting
//! job keeps it, the log counts the metres of each blade.

use crate::common;

use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use common::kept::{edit_json, entry, pack, rehash, unpack};
use common::{Dirs, dirs, import_svg, run, session};
use flatcraft_core::document::{StepId, Tool, ToolLike};
use flatcraft_device::bytelog::ByteLog;
use flatcraft_device::gpgl::CheckedJob;
use flatcraft_device::{Checkpoint, PlotterProfile, RunControl, SendReport, Transport};
use flatcraft_device::{ProfileStore, TransportError};
use flatcraft_engine::Preferences;
use flatcraft_engine::cutlog::{self, CutEntry, LoggedStep};
use flatcraft_engine::jobs::again as repeat;
use flatcraft_engine::jobs::check::{hand_actions, setup_after, starts_by_itself};
use flatcraft_engine::jobs::runner::OutputFolder;
use flatcraft_engine::jobs::stored::{self, Logged, Unusable};
use flatcraft_engine::jobs::{
    Check, FrozenJob, JobId, JobState, Payload, Setup, StepState, ToolLine, TransportFactory,
    freeze,
};
use flatcraft_engine::machine_tools::{FIRST_BLADE, NewTool, ToolChange};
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
    d: Dirs,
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
        s.machines.add(&preset.unwrap(), false)
    };
    s.machines.save(d.config.path()).unwrap();
    let fake = Fake::default();
    s.use_transports(Box::new(fake.clone()));
    let mut b = Bench { d, s, m, fake };
    run(&mut b.s, "job.set_plotter", json!({ "id": id }));
    import_svg(&mut b.s, "square", SQUARE);
    b.values(1);
    b
}

impl Bench {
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
            checks.push(self.check(id, i));
            self.start(id);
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
    assert_eq!(
        line(3),
        "Take out Fineliner 0.4 and put in the 60° blade (set to 3)."
    );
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
    let mut b = bench(JINKA);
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
            "Take out the 45° blade and put in the 60° blade (set to 3)."
        ]
    );
    assert!(got[2].starts_with("Load "), "{got:?}");
    assert!(got[3].starts_with("Unload the mat"), "{got:?}");
    assert_eq!(got.len(), 4);
    let got = lines(2);
    assert_eq!(
        got[..2],
        ["Mind the cat.", "Turn the blade cap from 3 to 5."]
    );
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
    // What the tool is now changes nothing of it.
    let m = b.m.clone();
    b.s.change_tool(&m, &sixty, ToolChange::Offset(0.9))
        .unwrap();
    b.s.change_tool(&m, &sixty, ToolChange::Name("Sharp one".into()))
        .unwrap();
    let checks = run_again(&b);
    assert_eq!(b.sent(), bytes(&job));
    assert!(checks.iter().all(|c| c.changed_since.is_empty()));
    assert_eq!(checks[1].tool.name(), Some("60° blade"));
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
        .start_as_then(id, 0, &c.reason, &c.changed_since, Origin::User)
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
    // The machine has two blades since: the job cut with the first one.
    let sixty = b.blade(60.0, 0.38);
    let m = b.m.clone();
    b.s.put_tool_in(&m, &sixty).unwrap();
    let checks = run_again(&b);
    assert_eq!(
        swap(&checks[0].hand_actions),
        Some("Take out the 60° blade and put in the 45° blade (set to 2).")
    );
    assert_eq!(b.sent()[2..], bytes(&kept.frozen));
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
    assert!(saved.warning.unwrap().contains("not noted"));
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
