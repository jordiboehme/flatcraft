//! Sending over USB: `job.send`, the start check and the runner drive a
//! scripted plotter (`FakeFinder`, `FakePlotter`), with the reset mark
//! saved before the first byte, downgraded to an Eject mark once the job
//! went out whole, and cleared only by a clean end or the person.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use flatcraft_device::ProfileStore;
use flatcraft_device::link::fake::{FakeEvent, FakeFinder};
use flatcraft_device::link::{Finder, Found, LinkError};
use flatcraft_engine::cutlog::JobEnd;
use flatcraft_engine::jobs::check::{
    EJECT_FIRST, END_NOT_SEEN, READY_AT_ORIGIN, READY_AT_ORIGIN_ROLL, READY_HEAD_LEFT,
    READY_HEAD_LEFT_PLAIN, STAY_ON,
};
use flatcraft_engine::jobs::runner::PAUSE_WAITS;
use flatcraft_engine::jobs::runner::{AGENT_START_REFUSAL, TransportFactory};
use flatcraft_engine::jobs::send::FALLBACK_MAT;
use flatcraft_engine::jobs::usb::{
    EjectAsk, MACHINES_UNREADABLE, NEEDS_RESET, NOT_CONNECTED, PLOTTER_IN_USE, PlotterTransports,
    SENDING_ELSEWHERE, SENDING_LOCK_FAILED, SEVERAL, needs_reset_of,
};
use flatcraft_engine::jobs::{JobId, JobPhase, JobState, Payload, StepState};
use flatcraft_engine::machine_preset::{PRESET_BUSY, PRESET_MARKED, PRESET_NOT_OFFERED};
use flatcraft_engine::machines::{EjectReason, MachineId, Machines, MarkKind};
use flatcraft_engine::prefs::Preferences;
use flatcraft_engine::registry;
use flatcraft_engine::session::{CommandError, Origin, Session};
use serde_json::{Value, json};

const PORT: &str = "usb-1";
const SERIAL: &str = "SER1";
const CAMEO2: &str = "silhouette-cameo-2";
const ESC_ENQ: &[u8] = &[0x1b, 0x05];

const SQUARE: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="100mm" viewBox="0 0 100 100"><rect x="20" y="20" width="30" height="30"/></svg>"#;

/// Many squares: a job long enough for several writes of 64 bytes.
fn grid_svg() -> String {
    let mut rects = String::new();
    for i in 0..6 {
        for j in 0..6 {
            rects.push_str(&format!(
                r#"<rect x="{}" y="{}" width="8" height="8"/>"#,
                10 + i * 12,
                10 + j * 12
            ));
        }
    }
    format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="100mm" viewBox="0 0 100 100">{rects}</svg>"#
    )
}

fn plotter(port: &str, serial: Option<&str>) -> Found {
    Found {
        strings: Default::default(),
        vid: 0x0b4d,
        pid: 0x112b,
        serial: serial.map(Into::into),
        port: port.into(),
    }
}

/// A plotter that is ready before the job and after it.
fn ready() -> Vec<FakeEvent> {
    vec![FakeEvent::status("0"), FakeEvent::status("0")]
}

fn info(id: &str) -> flatcraft_device::PresetInfo {
    flatcraft_device::PresetInfo {
        id: id.into(),
        name: "Cameo".into(),
        system: true,
        inherits: None,
        simulator: false,
        developer: false,
        import_hint: None,
    }
}

/// A session with one USB machine "Cameo" (a Cameo 2 bound to `SERIAL`
/// unless `serial` says otherwise), a square on the mat, the document on
/// the Cameo 2, and a fake finder that lists `plotters`.
struct Rig {
    config: tempfile::TempDir,
    _out: tempfile::TempDir,
    s: Session,
    finder: Arc<FakeFinder>,
    machine: MachineId,
}

struct Setup {
    prefs: Preferences,
    has_ui: bool,
    serial: Option<&'static str>,
    preset: &'static str,
    plotters: Vec<(Found, Vec<FakeEvent>)>,
    marked: bool,
    svg: String,
    before_session: Box<dyn FnOnce(&std::path::Path)>,
}

impl Default for Setup {
    fn default() -> Self {
        Setup {
            prefs: Preferences::default(),
            has_ui: false,
            serial: Some(SERIAL),
            preset: CAMEO2,
            plotters: vec![(plotter(PORT, Some(SERIAL)), ready())],
            marked: false,
            svg: SQUARE.to_string(),
            before_session: Box::new(|_| {}),
        }
    }
}

fn rig() -> Rig {
    rig_with(Setup::default())
}

fn rig_with(setup: Setup) -> Rig {
    let config = tempfile::tempdir().unwrap();
    let out = tempfile::tempdir().unwrap();
    let mut m = Machines::seeded(Some(out.path().to_path_buf()));
    let machine = m.add_with_serial(&info(setup.preset), false, setup.serial.map(Into::into));
    if setup.marked {
        m.list
            .iter_mut()
            .find(|x| x.id == machine)
            .unwrap()
            .needs_reset = true;
    }
    m.save(config.path()).unwrap();
    // The gate reads the preferences from the file.
    setup.prefs.save(config.path()).unwrap();
    (setup.before_session)(config.path());
    let finder = Arc::new(FakeFinder::new(setup.plotters));
    let profiles = ProfileStore::load(config.path()).unwrap();
    let mut s = Session::with_finder(
        profiles,
        setup.prefs,
        setup.has_ui,
        config.path().to_path_buf(),
        Arc::clone(&finder) as Arc<dyn Finder>,
    );
    run(&mut s, "job.set_plotter", json!({ "id": setup.preset }));
    run(
        &mut s,
        "object.import_svg",
        json!({ "svg": setup.svg, "name": "square" }),
    );
    Rig {
        config,
        _out: out,
        s,
        finder,
        machine,
    }
}

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, params, Origin::User)
        .unwrap_or_else(|e| panic!("{id} failed: {e}"))
}

impl Rig {
    /// `job.send` by `origin`; the job id.
    fn send(&mut self, origin: Origin) -> JobId {
        let r = self
            .s
            .execute("job.send", json!({}), origin)
            .unwrap_or_else(|e| panic!("job.send failed: {e}"));
        JobId(r["job_id"].as_u64().unwrap_or_else(|| panic!("{r}")))
    }

    /// The job, once it waits at its check.
    fn waiting(&self, id: JobId) -> flatcraft_engine::jobs::Check {
        match self.s.jobs.wait_settled(id).unwrap().state {
            JobState::Waiting(c) => c,
            other => panic!("not waiting: {other:?}"),
        }
    }

    /// The person confirms the check; the job once it ended.
    fn start_and_finish(&self, id: JobId) -> JobState {
        self.waiting(id);
        self.s.jobs.start(id, Origin::User, false).unwrap();
        self.s.jobs.wait_finished(id).unwrap().state
    }

    fn marked_on_disk(&self) -> bool {
        Machines::read(self.config.path())
            .unwrap()
            .get(&self.machine)
            .unwrap()
            .needs_reset
    }

    fn watched(&self) -> bool {
        self.s.devices.lock().unwrap().is_watched(&self.machine)
    }

    /// The Eject mark of the machine in `machines.toml`.
    fn eject_on_disk(&self) -> Option<EjectReason> {
        Machines::read(self.config.path())
            .unwrap()
            .get(&self.machine)
            .unwrap()
            .eject
    }

    /// Whether FlatCraft saw the machine's plotter go away and come back
    /// since it began to watch it (the window's hint).
    fn seen_away_and_back(&self) -> bool {
        let m = self.s.machines.get(&self.machine).unwrap().clone();
        self.s.devices.lock().unwrap().seen_away_and_back(&m)
    }

    /// The bytes the plotter got, all writes joined.
    fn written(&self) -> Vec<u8> {
        self.finder
            .log(PORT)
            .map(|l| l.written())
            .unwrap_or_default()
    }

    /// The bytes job `id` was frozen with at the click.
    fn frozen_bytes(&self, id: JobId) -> Vec<u8> {
        let job = self.s.jobs.frozen(id).unwrap();
        match &job.steps[0].payload {
            Payload::Commands(c) => c.bytes.clone(),
            other => panic!("not GPGL: {other:?}"),
        }
    }
}

fn contains(hay: &[u8], needle: &[u8]) -> bool {
    hay.windows(needle.len()).any(|w| w == needle)
}

fn failed(state: &JobState) -> &str {
    match state {
        JobState::Failed(reason) => reason,
        other => panic!("not failed: {other:?}"),
    }
}

#[test]
fn a_usb_job_reaches_the_plotter_after_the_start_check() {
    let mut r = rig();
    let id = r.send(Origin::User);
    let check = r.waiting(id);
    assert_eq!(check.machine, "Cameo");
    assert!(
        r.finder.opens().is_empty(),
        "nothing is opened before the check is confirmed"
    );
    assert_eq!(r.start_and_finish(id), JobState::Done);
    let bytes = r.frozen_bytes(id);
    assert!(bytes.ends_with(b"H\x03"), "the job ends with H");
    // The status question, the job exactly as frozen, the status question.
    assert_eq!(r.written(), [ESC_ENQ, &bytes, ESC_ENQ].concat());
    assert!(!r.marked_on_disk(), "a clean end leaves no mark");
}

#[test]
fn an_agent_cannot_confirm_a_usb_start_check() {
    let mut r = rig_with(Setup {
        has_ui: true,
        ..Setup::default()
    });
    let id = r.send(Origin::Agent);
    r.waiting(id);
    let e =
        r.s.execute("jobs.start", json!({ "id": id.0 }), Origin::Agent)
            .unwrap_err();
    assert_eq!(e, CommandError::Refused(AGENT_START_REFUSAL.into()));
    assert!(r.finder.opens().is_empty());
    // job.send has no way to confirm either.
    let e =
        r.s.execute("job.send", json!({ "confirmed": true }), Origin::Agent)
            .unwrap_err();
    assert!(matches!(e, CommandError::InvalidParams(_)), "{e}");
    r.s.jobs.cancel(id);
    assert!(r.written().is_empty());
}

#[test]
fn needs_reset_refuses_before_any_byte() {
    let mut r = rig_with(Setup {
        marked: true,
        ..Setup::default()
    });
    let id = r.send(Origin::User);
    let end = r.start_and_finish(id);
    assert_eq!(failed(&end), NEEDS_RESET);
    assert!(r.finder.opens().is_empty(), "not even opened");
    assert!(r.marked_on_disk());
}

#[test]
fn the_reset_mark_is_saved_before_the_first_job_byte() {
    let mut r = rig();
    let seen = Arc::new(Mutex::new(Vec::new()));
    {
        let (seen, dir, id) = (
            Arc::clone(&seen),
            r.config.path().to_path_buf(),
            r.machine.clone(),
        );
        r.finder.on_write(PORT, move |bytes| {
            let marked = Machines::read(&dir).unwrap().get(&id).unwrap().needs_reset;
            seen.lock().unwrap().push((bytes.to_vec(), marked));
        });
    }
    let id = r.send(Origin::User);
    assert_eq!(r.start_and_finish(id), JobState::Done);
    let seen = seen.lock().unwrap();
    assert!(seen.len() >= 3, "{}", seen.len());
    // Up to the write with H; the question after it sees the mark
    // downgraded (the_mark_is_downgraded_once_home_went_out).
    let job = seen.iter().rposition(|(b, _)| b != ESC_ENQ).unwrap();
    assert!(
        seen[..=job].iter().all(|(_, marked)| *marked),
        "every write, the first status question too, comes after the mark"
    );
    assert!(!r.marked_on_disk(), "and the clean end clears it");
}

/// Through the transport of the app: the question before the job is no cut,
/// and with its first byte the job is noted with its outline.
#[test]
fn a_job_is_noted_right_before_its_first_byte() {
    use flatcraft_engine::{begun, outlines};
    let mut r = rig();
    let files =
        |dir: &std::path::Path| std::fs::read_dir(dir).map_or(0, |files| files.flatten().count());
    let seen = Arc::new(Mutex::new(Vec::new()));
    let (to, dir) = (Arc::clone(&seen), r.config.path().to_path_buf());
    r.finder.on_write(PORT, move |bytes| {
        let now = [begun::DIR, outlines::DIR].map(|of| files(&dir.join(of)));
        to.lock().unwrap().push((bytes == ESC_ENQ, now));
    });
    let id = r.send(Origin::User);
    assert_eq!(r.start_and_finish(id), JobState::Done);
    let seen = seen.lock().unwrap();
    assert_eq!(seen[0], (true, [0, 0]));
    let job: Vec<_> = seen.iter().filter(|(asks, _)| !asks).collect();
    assert!(!job.is_empty() && job.iter().all(|(_, now)| *now == [1, 1]));
    assert_eq!(files(&r.config.path().join(begun::DIR)), 0);
}

#[test]
fn done_clears_the_mark() {
    let mut r = rig();
    let id = r.send(Origin::User);
    assert_eq!(r.start_and_finish(id), JobState::Done);
    assert!(!r.marked_on_disk());
    assert!(!r.watched());
    // A second job runs too.
    let id = r.send(Origin::User);
    assert_eq!(r.start_and_finish(id), JobState::Done);
    assert_eq!(r.finder.opens().len(), 2);
}

#[test]
fn a_failure_keeps_the_mark() {
    // The plotter is unplugged in the middle of the job.
    let mut r = rig_with(Setup {
        plotters: vec![(
            plotter(PORT, Some(SERIAL)),
            vec![FakeEvent::status("0"), FakeEvent::GoneAfter { bytes: 10 }],
        )],
        ..Setup::default()
    });
    let id = r.send(Origin::User);
    let end = r.start_and_finish(id);
    assert!(
        failed(&end).contains("turn it off and on"),
        "{}",
        failed(&end)
    );
    assert!(r.marked_on_disk());
    assert!(
        r.watched(),
        "the plotter is watched for a switch off and on"
    );
    // The next job is refused before any byte.
    let opens = r.finder.opens().len();
    let id = r.send(Origin::User);
    assert_eq!(failed(&r.start_and_finish(id)), NEEDS_RESET);
    assert_eq!(r.finder.opens().len(), opens);
}

#[test]
fn a_clean_stop_leaves_an_eject_mark_not_a_power_cycle() {
    // The person stops the job in the middle, every write whole.
    let mut r = rig_with(Setup {
        svg: grid_svg(),
        ..Setup::default()
    });
    r.s.set_usb_sleep(Arc::new(|_| {}));
    r.finder.max_write(PORT, 64);
    let end = stopped_job(&mut r, |r, job| {
        let runner = Arc::clone(&r.s.jobs);
        r.finder.on_write(PORT, move |bytes| {
            if bytes != ESC_ENQ {
                runner.stop(JobId(job.load(Ordering::SeqCst)));
            }
        });
    });
    assert_eq!(end, JobState::Stopped);
    let written = r.written();
    assert!(
        !written.is_empty() && !contains(&written, b"H\x03"),
        "stopped before H"
    );
    assert!(!r.marked_on_disk(), "no power cycle");
    assert_eq!(r.eject_on_disk(), Some(EjectReason::StoppedBeforeHome));
    assert!(!r.watched(), "nothing to watch for a switch off and on");
}

#[test]
fn a_partial_write_still_needs_a_power_cycle() {
    let mut r = rig_with(Setup {
        plotters: vec![(
            plotter(PORT, Some(SERIAL)),
            vec![
                FakeEvent::status("0"),
                FakeEvent::FailWriteAfter {
                    bytes: 10,
                    kind: LinkError::MaybePartial("cut off".into()),
                },
            ],
        )],
        ..Setup::default()
    });
    r.s.set_usb_sleep(Arc::new(|_| {}));
    let id = r.send(Origin::User);
    let end = r.start_and_finish(id);
    assert!(
        failed(&end).contains("turn it off and on"),
        "{}",
        failed(&end)
    );
    assert!(r.marked_on_disk());
    assert_eq!(r.eject_on_disk(), None);
    assert!(r.watched());
}

#[test]
fn a_cancel_on_the_plotter_leaves_an_eject_mark() {
    // Cutting, paused on the touchscreen, cancelled there, then ready.
    let mut r = rig_with(Setup {
        plotters: vec![(
            plotter(PORT, Some(SERIAL)),
            ["0", "1", "3", "4", "0"].map(FakeEvent::status).to_vec(),
        )],
        ..Setup::default()
    });
    r.s.set_usb_sleep(Arc::new(|_| {}));
    let id = r.send(Origin::User);
    assert_eq!(r.start_and_finish(id), JobState::CancelledAtPlotter);
    assert!(contains(&r.written(), b"H\x03"), "the whole job went out");
    assert!(!r.marked_on_disk());
    assert_eq!(r.eject_on_disk(), Some(EjectReason::CancelledAtPlotter));
    assert!(!r.watched(), "no power cycle to watch for");
    // The next start check asks for Eject first.
    let id = r.send(Origin::User);
    assert_eq!(
        r.waiting(id).hand_actions.first().map(String::as_str),
        Some(EJECT_FIRST)
    );
    r.s.jobs.cancel(id);
    assert_eq!(r.eject_on_disk(), Some(EjectReason::CancelledAtPlotter));
    // A send that skips the start check meets the mark: never opened.
    let opens = r.finder.opens().len();
    let machine = r.s.machines.get(&r.machine).unwrap().clone();
    let profile = r.s.profiles.plotter(CAMEO2).unwrap();
    let e = transports(&r)
        .open(&machine, &profile, None, 1.0)
        .map(|_| ())
        .unwrap_err();
    assert_eq!(e.to_string(), EJECT_FIRST);
    assert_eq!(r.finder.opens().len(), opens, "never opened");
    assert!(!EJECT_FIRST.contains('\u{2014}'));
}

#[test]
fn the_mark_is_downgraded_once_home_went_out() {
    let mut r = rig();
    r.s.set_usb_sleep(Arc::new(|_| {}));
    // Every write, with the marks on disk at that moment.
    type Seen = Vec<(Vec<u8>, bool, Option<EjectReason>)>;
    let seen = Arc::new(Mutex::new(Seen::new()));
    {
        let (seen, dir, id) = (
            Arc::clone(&seen),
            r.config.path().to_path_buf(),
            r.machine.clone(),
        );
        r.finder.on_write(PORT, move |bytes| {
            let all = Machines::read(&dir).unwrap();
            let m = all.get(&id).unwrap();
            seen.lock()
                .unwrap()
                .push((bytes.to_vec(), m.needs_reset, m.eject));
        });
    }
    let id = r.send(Origin::User);
    assert_eq!(r.start_and_finish(id), JobState::Done);
    let seen = seen.lock().unwrap().clone();
    let job = seen.iter().position(|(b, ..)| b != ESC_ENQ).unwrap();
    assert!(seen[job].1, "before the job write: a power cycle");
    assert_eq!(seen[job].2, None);
    let after = &seen[job + 1];
    assert_eq!(after.0, ESC_ENQ, "the first question after the job write");
    // A kill now would leave this: the whole job is in the plotter.
    assert_eq!((after.1, after.2), (false, Some(EjectReason::EndNotSeen)));
    // The ready answer then clears it.
    assert!(!r.marked_on_disk());
    assert_eq!(r.eject_on_disk(), None);
}

#[test]
fn an_unplug_during_the_watch_asks_end_not_seen() {
    // The job's length, from a job frozen the same way.
    let job_len = {
        let mut r = rig();
        let id = r.send(Origin::User);
        r.waiting(id);
        let len = r.frozen_bytes(id).len();
        r.s.jobs.cancel(id);
        len
    };
    // The pre-send question, the job, one question answered "1", and the
    // next question cut off after its first byte.
    let limit = 3 * ESC_ENQ.len() + job_len + 1;
    let mut r = rig_with(Setup {
        plotters: vec![(
            plotter(PORT, Some(SERIAL)),
            vec![
                FakeEvent::status("0"),
                FakeEvent::status("1"),
                FakeEvent::GoneAfter { bytes: limit },
            ],
        )],
        ..Setup::default()
    });
    r.s.set_usb_sleep(Arc::new(|_| {}));
    let id = r.send(Origin::User);
    assert_eq!(r.start_and_finish(id), JobState::Done);
    assert_eq!(r.written().len(), limit, "cut off in the watch");
    assert!(
        !r.marked_on_disk(),
        "the whole job went out: no power cycle"
    );
    assert_eq!(r.eject_on_disk(), Some(EjectReason::EndNotSeen));
    assert!(!r.watched());
}

#[test]
fn a_confirmed_end_leaves_no_mark() {
    let mut r = rig_with(Setup {
        plotters: vec![(
            plotter(PORT, Some(SERIAL)),
            ["0", "1", "0"].map(FakeEvent::status).to_vec(),
        )],
        ..Setup::default()
    });
    r.s.set_usb_sleep(Arc::new(|_| {}));
    let id = r.send(Origin::User);
    assert_eq!(r.start_and_finish(id), JobState::Done);
    let text = std::fs::read_to_string(r.config.path().join("machines.toml")).unwrap();
    assert!(!text.contains("needs_reset"), "{text}");
    assert!(!text.contains("eject"), "{text}");
    assert!(!r.watched());
}

/// A rig whose job is stopped by `stop_on(rig, job)` while it is sent.
fn stopped_job(r: &mut Rig, stop_on: impl FnOnce(&Rig, Arc<AtomicU64>)) -> JobState {
    let job = Arc::new(AtomicU64::new(0));
    stop_on(r, Arc::clone(&job));
    let id = r.send(Origin::User);
    job.store(id.0, Ordering::SeqCst);
    r.start_and_finish(id)
}

#[test]
fn a_stop_before_any_job_byte_ends_without_a_mark() {
    // The stop comes while the link is being opened: with an open that
    // writes nothing (nusb), and with an open that saves the mark first
    // (Windows, `set_open_writes`). The fake open sends no probe bytes, so
    // the second case covers only "mark saved before the open, then
    // cleared by the plain stop", not a probe that went out.
    for writes in [false, true] {
        let mut r = rig();
        r.finder.set_open_writes(writes);
        let end = stopped_job(&mut r, |r, job| {
            let runner = Arc::clone(&r.s.jobs);
            r.finder
                .on_open(move |_| runner.stop(JobId(job.load(Ordering::SeqCst))));
        });
        assert_eq!(end, JobState::Stopped, "open writes: {writes}");
        assert!(
            !contains(&r.written(), ESC_ENQ),
            "nothing of the job went out"
        );
        assert!(!r.marked_on_disk(), "a plain stop, open writes: {writes}");
        assert!(!r.watched());
        r.finder.on_open(|_| {});
        let id = r.send(Origin::User);
        assert_eq!(r.start_and_finish(id), JobState::Done, "the next job runs");
    }

    // The stop comes with the pre-send question, before its answer: the
    // question goes out whole and is answered, no job byte follows.
    let mut r = rig();
    let end = stopped_job(&mut r, |r, job| {
        let runner = Arc::clone(&r.s.jobs);
        r.finder.on_write(PORT, move |bytes| {
            if bytes == ESC_ENQ {
                runner.stop(JobId(job.load(Ordering::SeqCst)));
            }
        });
    });
    assert_eq!(end, JobState::Stopped);
    assert_eq!(r.written(), ESC_ENQ, "only the status question");
    assert!(!r.marked_on_disk(), "a plain stop");
    assert!(
        !r.s.machines.get(&r.machine).unwrap().needs_reset,
        "the session shows no mark"
    );
    r.finder.on_write(PORT, |_| {});
    let id = r.send(Origin::User);
    assert_eq!(r.start_and_finish(id), JobState::Done, "the next job runs");
}

#[test]
fn away_and_back_leaves_the_mark() {
    let mut r = rig_with(Setup {
        plotters: vec![(
            plotter(PORT, Some(SERIAL)),
            vec![FakeEvent::status("0"), FakeEvent::GoneAfter { bytes: 10 }],
        )],
        ..Setup::default()
    });
    let id = r.send(Origin::User);
    r.start_and_finish(id);
    assert!(r.marked_on_disk());
    assert!(
        !r.s.machines.get(&r.machine).unwrap().needs_reset,
        "not read yet"
    );
    r.s.poll_devices();
    assert!(
        r.s.machines.get(&r.machine).unwrap().needs_reset,
        "the session shows the mark the runner saved"
    );
    // A re-plug looks the same as a switch off and on, and does not reset
    // a plotter on its own power: the mark stays. FlatCraft only notes
    // what it saw, for the window's hint.
    r.finder.unplug(PORT);
    r.s.poll_devices();
    r.finder.plug_in(PORT);
    r.s.poll_devices();
    assert!(r.marked_on_disk(), "away and back is no reset");
    assert!(r.s.machines.get(&r.machine).unwrap().needs_reset);
    assert!(r.seen_away_and_back());
    let opens = r.finder.opens().len();
    let id = r.send(Origin::User);
    assert_eq!(failed(&r.start_and_finish(id)), NEEDS_RESET);
    assert_eq!(r.finder.opens().len(), opens, "nothing was sent");

    // A mark that was saved before the app started is watched too, and
    // stays the same way.
    let mut r = rig_with(Setup {
        marked: true,
        ..Setup::default()
    });
    r.s.poll_devices();
    assert!(r.watched());
    assert!(!r.seen_away_and_back());
    r.finder.unplug(PORT);
    r.s.poll_devices();
    r.finder.plug_in(PORT);
    r.s.poll_devices();
    assert!(r.marked_on_disk());
    assert!(r.seen_away_and_back());
}

#[test]
fn an_agent_cannot_clear_the_mark() {
    let mut r = rig_with(Setup {
        marked: true,
        prefs: Preferences {
            allow_agent_cuts: true,
            ..Preferences::default()
        },
        ..Setup::default()
    });
    // The machine commands an agent has: none of them clears the mark.
    let mut machine_commands: Vec<&str> = registry::all()
        .iter()
        .map(|c| c.id())
        .filter(|id| id.starts_with("machines."))
        .collect();
    machine_commands.sort_unstable();
    assert_eq!(machine_commands, ["machines.list", "machines.set_folder"]);
    r.s.execute("machines.list", json!({}), Origin::Agent)
        .unwrap();
    let e =
        r.s.execute(
            "machines.set_folder",
            json!({ "machine_id": r.machine.0, "folder": r.config.path() }),
            Origin::Agent,
        )
        .unwrap_err();
    assert!(
        matches!(&e, CommandError::Refused(t) if t.contains("does not save files")),
        "{e}"
    );
    assert!(r.marked_on_disk());
    let id = r.send(Origin::Agent);
    assert_eq!(failed(&r.start_and_finish(id)), NEEDS_RESET);
    assert!(r.marked_on_disk());
}

#[test]
fn a_fallback_mat_is_refused_for_usb() {
    let mut r = rig();
    r.s.doc_mut().document.job.media_id = "a-mat-nobody-has".into();
    let e =
        r.s.execute("job.send", json!({}), Origin::User)
            .unwrap_err();
    assert_eq!(e, CommandError::Refused(FALLBACK_MAT.into()));
    assert!(r.s.jobs.jobs().is_empty(), "nothing queued");
}

/// An own material type with track enhancing on.
fn track_type(config: &std::path::Path) {
    let types = config.join(flatcraft_materials::own::OWN_DIR).join("types");
    std::fs::create_dir_all(&types).unwrap();
    std::fs::write(
        types.join("own-track-foil.toml"),
        "id = \"own-track-foil\"\nname = \"Track foil\"\ngroup = \"other\"\n\
         cut_intent = \"kiss\"\nbacking = true\ncut_from_back = false\nmat_tack = \"light\"\n\
         overcut_mm = 0.5\ncorner_mode = \"Arc\"\ntrack_enhancing = true\n\
         reverse_alternate_passes = false\ntips = \"\"\n",
    )
    .unwrap();
}

/// A user preset like the Cameo 2 whose track enhancing capability is off.
fn no_track_preset(config: &std::path::Path) {
    let plotters = config.join("plotters");
    std::fs::create_dir_all(&plotters).unwrap();
    std::fs::write(
        plotters.join("no-track.toml"),
        "id = \"no-track\"\nname = \"No track\"\ninherits = \"silhouette-cameo-2\"\n[capabilities]\ntrack_enhancing = false\n",
    )
    .unwrap();
}

/// The step cuts the track foil, with values set by hand (it has no data).
fn use_track_foil(s: &mut Session) {
    let step = &mut s.doc_mut().document.job.steps[0];
    step.material_id = "own-track-foil".into();
    step.material_type.clear();
    step.material_name.clear();
    run(
        s,
        "job.set_overrides",
        json!({ "speed": 3, "force": 10, "passes": 1 }),
    );
}

#[test]
fn track_enhancing_is_refused_without_the_capability() {
    // FY0 is track enhancing on; FY1 off.
    let mut r = rig_with(Setup {
        preset: "no-track",
        before_session: Box::new(|c| {
            track_type(c);
            no_track_preset(c);
        }),
        ..Setup::default()
    });
    use_track_foil(&mut r.s);
    let id = r.send(Origin::User);
    assert_eq!(r.start_and_finish(id), JobState::Done);
    let written = r.written();
    assert!(
        !contains(&written, b"FY0"),
        "never on without the capability"
    );
    assert!(contains(&written, b"FY1"));

    // The same material on a plotter that has it turns it on: the test can
    // see it.
    let mut r = rig_with(Setup {
        before_session: Box::new(track_type),
        ..Setup::default()
    });
    use_track_foil(&mut r.s);
    let id = r.send(Origin::User);
    assert_eq!(r.start_and_finish(id), JobState::Done);
    assert!(contains(&r.written(), b"FY0"));
}

#[test]
fn steady_feed_is_never_asked_for_outside_cameo12() {
    // gpgl.md: FY0 only on a Cameo12 plotter; a Cameo3+ or Cameo4+ one
    // cannot be told to turn it off again, so FlatCraft leaves it off.
    let mut r = rig_with(Setup {
        before_session: Box::new(track_type),
        ..Setup::default()
    });
    use_track_foil(&mut r.s);
    let planned = |s: &mut Session, preset: &str| {
        run(s, "job.set_plotter", json!({ "id": preset }));
        run(s, "job.preview", json!({}))["settings"]["track_enhancing"].clone()
    };
    assert_eq!(planned(&mut r.s, "silhouette-cameo-4"), json!(false));
    assert_eq!(planned(&mut r.s, "silhouette-cameo-3"), json!(false));
    assert_eq!(planned(&mut r.s, CAMEO2), json!(true));
    // The Cameo 2 sends it: FY0 in the frozen bytes.
    let id = r.send(Origin::User);
    assert!(contains(&r.frozen_bytes(id), b"FY0\x03"));
    assert_eq!(r.start_and_finish(id), JobState::Done);
}

#[test]
fn prefs_are_read_fresh_and_fail_closed() {
    use flatcraft_engine::gate::{HEADLESS_REFUSAL, PREFS_UNREADABLE};
    let allowed = Preferences {
        allow_agent_cuts: true,
        ..Preferences::default()
    };
    // Headless: the gate decides on the preference alone.
    let mut r = rig_with(Setup {
        prefs: allowed.clone(),
        ..Setup::default()
    });
    let file = r.config.path().join("preferences.toml");
    let id = r.send(Origin::Agent);
    r.waiting(id);
    assert!(r.s.prefs.allow_agent_cuts, "on in memory from here on");

    // The file says off now (another FlatCraft changed it).
    std::fs::write(&file, "allow_agent_cuts = false\n").unwrap();
    let e =
        r.s.execute("job.send", json!({}), Origin::Agent)
            .unwrap_err();
    assert_eq!(e, CommandError::Refused(HEADLESS_REFUSAL.into()));
    let start = json!({ "id": id.0 });
    let e =
        r.s.execute("jobs.start", start.clone(), Origin::Agent)
            .unwrap_err();
    assert_eq!(e, CommandError::Refused(AGENT_START_REFUSAL.into()));

    // The file cannot be read: agent jobs are off.
    std::fs::write(&file, "allow_agent_cuts = [").unwrap();
    let e =
        r.s.execute("job.send", json!({}), Origin::Agent)
            .unwrap_err();
    assert_eq!(e, CommandError::Refused(PREFS_UNREADABLE.into()));
    // The MCP server runs the controls off the session lock: the same.
    let Rig {
        s, finder, config, ..
    } = r;
    let shared = Mutex::new(s);
    let e =
        flatcraft_engine::unlocked::execute(&shared, "jobs.start", start.clone(), Origin::Agent)
            .unwrap_err();
    assert_eq!(e, CommandError::Refused(AGENT_START_REFUSAL.into()));
    assert!(finder.opens().is_empty(), "nothing was opened");

    // Fixed: the agent may start its job.
    allowed.save(config.path()).unwrap();
    flatcraft_engine::unlocked::execute(&shared, "jobs.start", start, Origin::Agent).unwrap();
    let s = shared.into_inner().unwrap();
    assert_eq!(s.jobs.wait_finished(id).unwrap().state, JobState::Done);
    assert_eq!(s.jobs.jobs().len(), 1, "the refused sends queued nothing");
}

#[test]
fn the_job_sent_is_the_one_seen() {
    let mut r = rig();
    let id = r.send(Origin::User);
    let at_click = r.frozen_bytes(id);
    r.waiting(id);
    // An agent moves the square after the click.
    let square = r.s.doc().document.objects[0].id.0;
    r.s.execute(
        "object.move",
        json!({ "ids": [square], "dx_mm": 20.0, "dy_mm": 0.0 }),
        Origin::Agent,
    )
    .unwrap();
    assert_eq!(r.start_and_finish(id), JobState::Done);
    assert_eq!(r.written(), [ESC_ENQ, &at_click, ESC_ENQ].concat());
    // The move does change the job: a send now plans other bytes.
    let next = r.send(Origin::User);
    assert_ne!(r.frozen_bytes(next), at_click);
    r.s.jobs.cancel(next);
}

#[test]
fn confirm_pending_records_last_sent() {
    let mut r = rig();
    let id = r.send(Origin::User);
    let last =
        r.s.doc()
            .last_sent()
            .cloned()
            .expect("the queued job is the last sent one");
    assert_eq!(last.job.bytes, r.frozen_bytes(id));
    assert_eq!(r.start_and_finish(id), JobState::Done);
}

#[test]
fn the_start_check_says_connected() {
    let mut r = rig();
    let id = r.send(Origin::User);
    assert!(r.waiting(id).connected);
    let v =
        r.s.execute("jobs.get", json!({ "id": id.0 }), Origin::Agent)
            .unwrap();
    assert_eq!(v["check"]["connected"], true, "{v}");
    r.s.jobs.cancel(id);

    r.finder.unplug(PORT);
    let id = r.send(Origin::User);
    assert!(!r.waiting(id).connected);
    let end = r.start_and_finish(id);
    assert_eq!(failed(&end), NOT_CONNECTED);
    assert!(!r.marked_on_disk(), "nothing was sent: no mark");
}

#[test]
fn a_busy_plotter_is_refused_without_a_mark() {
    let mut r = rig();
    let busy = LinkError::Busy("Silhouette Studio".into());
    r.finder.fail_open(PORT, Some(busy.clone()));
    let id = r.send(Origin::User);
    let end = r.start_and_finish(id);
    assert_eq!(failed(&end), busy.to_string());
    assert!(r.written().is_empty());
    assert!(!r.marked_on_disk());
    assert!(!r.watched());
    // The session log still brackets the job: a start, then its failure.
    use flatcraft_engine::jobs::log::{LogRow, MarkerEdge, MarkerEnd};
    let rows: Vec<LogRow> =
        r.s.jobs
            .with_log(|l| l.rows().map(|(_, row)| row.clone()).collect());
    let edges: Vec<_> = rows
        .iter()
        .map(|row| match row {
            LogRow::Marker(m) => (m.job, m.edge),
            other => panic!("bytes of a refused job: {other:?}"),
        })
        .collect();
    assert_eq!(
        edges,
        [
            (id, MarkerEdge::Start),
            (id, MarkerEdge::End(MarkerEnd::Failed))
        ]
    );
}

#[test]
fn an_open_that_may_have_sent_a_probe_keeps_the_mark() {
    let mut r = rig();
    // Only an open that writes (the Windows probe) can send part of one.
    r.finder.set_open_writes(true);
    r.finder
        .fail_open(PORT, Some(LinkError::MaybePartial("probe cut off".into())));
    let id = r.send(Origin::User);
    let end = r.start_and_finish(id);
    assert!(
        failed(&end).contains("turn it off and on"),
        "{}",
        failed(&end)
    );
    assert!(r.marked_on_disk());
    assert!(r.watched());
}

#[test]
fn no_ready_after_home_asks_end_not_seen() {
    let mut r = rig();
    // A send-only link never says the job is done.
    r.finder.send_only(PORT);
    let id = r.send(Origin::User);
    let check = r.waiting(id);
    assert!(
        check.hand_actions.iter().all(|a| a != END_NOT_SEEN),
        "{:?}",
        check.hand_actions
    );
    assert_eq!(r.start_and_finish(id), JobState::Done);
    assert!(!r.marked_on_disk(), "the job was sent whole");
    assert_eq!(
        r.eject_on_disk(),
        Some(EjectReason::EndNotSeen),
        "the close of the link keeps the Eject mark"
    );
    let id = r.send(Origin::User);
    let check = r.waiting(id);
    assert_eq!(
        check.hand_actions.first().map(String::as_str),
        Some(END_NOT_SEEN),
        "{check:?}"
    );
    r.s.jobs.cancel(id);
}

#[test]
fn a_missing_or_ambiguous_plotter_is_refused_without_a_mark() {
    // The saved serial is not connected, another Cameo 2 is.
    let mut r = rig_with(Setup {
        plotters: vec![(plotter(PORT, Some("OTHER")), ready())],
        ..Setup::default()
    });
    let id = r.send(Origin::User);
    assert_eq!(failed(&r.start_and_finish(id)), NOT_CONNECTED);
    assert!(r.finder.opens().is_empty());
    assert!(!r.marked_on_disk());

    // No saved serial and two Cameo 2s.
    let mut r = rig_with(Setup {
        serial: None,
        plotters: vec![
            (plotter(PORT, Some("A")), ready()),
            (plotter("usb-2", Some("B")), ready()),
        ],
        ..Setup::default()
    });
    let id = r.send(Origin::User);
    assert_eq!(failed(&r.start_and_finish(id)), SEVERAL);
    assert!(r.finder.opens().is_empty());
    assert!(!r.marked_on_disk());

    // No saved serial and one Cameo 2: that one.
    let mut r = rig_with(Setup {
        serial: None,
        plotters: vec![(plotter(PORT, None), ready())],
        ..Setup::default()
    });
    let id = r.send(Origin::User);
    assert_eq!(r.start_and_finish(id), JobState::Done);
}

#[test]
fn a_mark_is_not_cleared_while_its_job_is_sent() {
    // The plotter is held in the middle of a write: the link is open and
    // the plotter may hold part of the job. Away and back meanwhile does
    // not clear the mark.
    let mut r = rig();
    let (inside_tx, inside_rx) = std::sync::mpsc::channel::<()>();
    let (go_tx, go_rx) = std::sync::mpsc::channel::<()>();
    {
        let held = Mutex::new(Some((inside_tx, go_rx)));
        r.finder.on_write(PORT, move |bytes| {
            if bytes != ESC_ENQ
                && let Some((inside, go)) = held.lock().unwrap().take()
            {
                inside.send(()).unwrap();
                go.recv().unwrap();
            }
        });
    }
    let id = r.send(Origin::User);
    r.waiting(id);
    r.s.jobs.start(id, Origin::User, false).unwrap();
    inside_rx.recv().unwrap();
    assert!(r.marked_on_disk());
    r.s.poll_devices();
    r.finder.unplug(PORT);
    r.s.poll_devices();
    r.finder.plug_in(PORT);
    r.s.poll_devices();
    assert!(r.marked_on_disk(), "its own end decides");
    go_tx.send(()).unwrap();
    assert_eq!(r.s.jobs.wait_finished(id).unwrap().state, JobState::Done);
    assert!(!r.marked_on_disk());
}

#[test]
fn a_failure_saves_the_mark_again() {
    // Something clears the mark while the job is sent; the failure sets it
    // again.
    let mut r = rig_with(Setup {
        plotters: vec![(
            plotter(PORT, Some(SERIAL)),
            vec![FakeEvent::status("0"), FakeEvent::GoneAfter { bytes: 10 }],
        )],
        ..Setup::default()
    });
    {
        let (dir, id) = (r.config.path().to_path_buf(), r.machine.clone());
        r.finder.on_write(PORT, move |bytes| {
            if bytes != ESC_ENQ {
                let mut m = Machines::read(&dir).unwrap();
                m.clear_reset(&dir, &id).unwrap();
            }
        });
    }
    let id = r.send(Origin::User);
    assert!(matches!(r.start_and_finish(id), JobState::Failed(_)));
    assert!(r.marked_on_disk());
    assert!(r.watched());
}

const OTHER_SQUARE: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="100mm" viewBox="0 0 100 100"><rect x="60" y="60" width="20" height="20"/></svg>"#;

/// Puts a second square into a second step (blade).
fn two_steps(r: &mut Rig) {
    let piece = run(
        &mut r.s,
        "object.import_svg",
        json!({ "svg": OTHER_SQUARE, "name": "piece" }),
    )["id"]
        .as_u64()
        .unwrap();
    let step = run(&mut r.s, "steps.add", json!({ "tool": "blade" }))["id"]
        .as_u64()
        .unwrap();
    run(
        &mut r.s,
        "object.set_step",
        json!({ "ids": [piece], "step": step }),
    );
}

impl Rig {
    /// The bytes of step `i` of job `id`, as frozen at the click.
    fn step_bytes(&self, id: JobId, i: usize) -> Vec<u8> {
        let job = self.s.jobs.frozen(id).unwrap();
        match &job.steps[i].payload {
            Payload::Commands(c) => c.bytes.clone(),
            other => panic!("not GPGL: {other:?}"),
        }
    }

    /// The person confirms every check of job `id`; the job once it ended.
    fn confirm_all(&self, id: JobId) -> JobState {
        // A confirmed check shows until the runner moves on: each step's
        // check is confirmed once.
        let mut confirmed = None;
        loop {
            let v = self.s.jobs.wait_settled(id).unwrap();
            match v.state {
                JobState::Waiting(c) if confirmed != Some(c.step_index) => {
                    self.s.jobs.start(id, Origin::User, false).unwrap();
                    confirmed = Some(c.step_index);
                }
                s if s.is_active() => std::thread::yield_now(),
                s => return s,
            }
        }
    }
}

/// Status answers for `n` steps on one link: ready before and after each.
fn ready_for(n: usize) -> Vec<FakeEvent> {
    (0..2 * n).map(|_| FakeEvent::status("0")).collect()
}

#[test]
fn a_two_step_job_opens_the_plotter_once() {
    let mut r = rig_with(Setup {
        plotters: vec![(plotter(PORT, Some(SERIAL)), ready_for(2))],
        ..Setup::default()
    });
    two_steps(&mut r);
    let id = r.send(Origin::User);
    assert_eq!(r.s.jobs.frozen(id).unwrap().steps.len(), 2);
    assert_eq!(r.confirm_all(id), JobState::Done);
    assert_eq!(r.finder.opens().len(), 1, "one connection for the job");
    let mut want = Vec::new();
    for i in 0..2 {
        want.extend_from_slice(ESC_ENQ);
        want.extend(r.step_bytes(id, i));
        want.extend_from_slice(ESC_ENQ);
    }
    assert_eq!(r.written(), want);
    assert!(!r.marked_on_disk());
    assert!(!r.watched());
}

#[test]
fn a_failure_in_step_one_sends_nothing_of_step_two() {
    let mut r = rig_with(Setup {
        plotters: vec![(
            plotter(PORT, Some(SERIAL)),
            vec![FakeEvent::status("0"), FakeEvent::GoneAfter { bytes: 10 }],
        )],
        ..Setup::default()
    });
    two_steps(&mut r);
    let id = r.send(Origin::User);
    assert!(matches!(r.confirm_all(id), JobState::Failed(_)));
    let step2 = r.step_bytes(id, 1);
    let written = r.written();
    assert!(written.len() <= 2 + 10, "{} bytes", written.len());
    assert!(!contains(&written, &step2));
    assert_eq!(r.finder.opens().len(), 1);
    assert!(r.marked_on_disk());
}

#[test]
fn a_failure_in_step_two_keeps_the_mark() {
    // The length of step 1 on the wire, from the same design.
    let mut probe = rig_with(Setup {
        plotters: vec![(plotter(PORT, Some(SERIAL)), ready_for(2))],
        ..Setup::default()
    });
    two_steps(&mut probe);
    let pid = probe.send(Origin::User);
    let first = 2 + probe.step_bytes(pid, 0).len() + 2;

    let mut r = rig_with(Setup {
        plotters: vec![(
            plotter(PORT, Some(SERIAL)),
            vec![
                FakeEvent::status("0"),
                FakeEvent::status("0"),
                FakeEvent::status("0"),
                FakeEvent::GoneAfter {
                    bytes: first + 2 + 10,
                },
            ],
        )],
        ..Setup::default()
    });
    two_steps(&mut r);
    let id = r.send(Origin::User);
    assert_eq!(r.step_bytes(id, 0).len() + 4, first);
    let end = r.confirm_all(id);
    assert!(failed(&end).contains("turn it off and on"), "{end:?}");
    let v = r.s.jobs.get(id).unwrap();
    assert_eq!(v.steps[0].1, StepState::Done);
    assert_eq!(r.finder.opens().len(), 1);
    assert!(r.marked_on_disk(), "a failure in step 2 keeps the mark");
    assert!(r.watched());
}

#[test]
fn pause_is_refused_for_a_usb_job() {
    let mut r = rig_with(Setup {
        prefs: Preferences {
            allow_agent_cuts: true,
            ..Preferences::default()
        },
        ..Setup::default()
    });
    let (inside_tx, inside_rx) = std::sync::mpsc::channel::<()>();
    let (go_tx, go_rx) = std::sync::mpsc::channel::<()>();
    {
        let held = Mutex::new(Some((inside_tx, go_rx)));
        r.finder.on_write(PORT, move |bytes| {
            if bytes != ESC_ENQ
                && let Some((inside, go)) = held.lock().unwrap().take()
            {
                inside.send(()).unwrap();
                go.recv().unwrap();
            }
        });
    }
    let id = r.send(Origin::User);
    r.waiting(id);
    r.s.jobs.start(id, Origin::User, false).unwrap();
    inside_rx.recv().unwrap();
    assert_eq!(r.s.jobs.can_pause(id), Err(PAUSE_WAITS));
    // The person's pause does nothing.
    r.s.jobs.pause(id);
    assert!(matches!(
        r.s.jobs.get(id).unwrap().state,
        JobState::Running { .. }
    ));
    // An agent's is refused, through both paths.
    let params = json!({ "id": id.0 });
    let e =
        r.s.execute("jobs.pause", params.clone(), Origin::Agent)
            .unwrap_err();
    assert_eq!(e, CommandError::Refused(PAUSE_WAITS.into()));
    assert!(!PAUSE_WAITS.contains('\u{2014}'));
    let Rig {
        s, _out, config, ..
    } = r;
    let shared = Mutex::new(s);
    let e = flatcraft_engine::unlocked::execute(&shared, "jobs.pause", params, Origin::Agent)
        .unwrap_err();
    assert_eq!(e, CommandError::Refused(PAUSE_WAITS.into()));
    go_tx.send(()).unwrap();
    let s = shared.into_inner().unwrap();
    assert_eq!(s.jobs.wait_finished(id).unwrap().state, JobState::Done);
    drop(config);
}

#[test]
fn a_broken_machines_file_refuses_the_send_before_any_byte() {
    let mut r = rig();
    let id = r.send(Origin::User);
    r.waiting(id);
    std::fs::write(r.config.path().join("machines.toml"), "this is [not toml").unwrap();
    r.s.jobs.start(id, Origin::User, false).unwrap();
    let end = r.s.jobs.wait_finished(id).unwrap().state;
    let text = failed(&end);
    assert!(text.starts_with(MACHINES_UNREADABLE), "{text}");
    assert!(text.contains("machines.toml"), "{text}");
    assert!(!text.contains('\u{2014}'));
    assert!(r.finder.opens().is_empty());
    assert!(r.written().is_empty());
}

// ------------------------------------------------------------ fix round 1

/// Adds a second Cameo 2 machine with `serial` to the saved machines.
fn second_machine(serial: Option<&'static str>) -> Box<dyn FnOnce(&std::path::Path)> {
    Box::new(move |dir| {
        let mut m = Machines::read(dir).unwrap();
        let mut second = info(CAMEO2);
        second.name = "Cameo B".into();
        m.add_with_serial(&second, false, serial.map(Into::into));
        m.save(dir).unwrap();
    })
}

impl Rig {
    /// The other Cameo 2 machine ([`second_machine`]).
    fn other(&self) -> MachineId {
        self.s
            .machines
            .list
            .iter()
            .find(|m| m.name == "Cameo B")
            .unwrap()
            .id
            .clone()
    }

    /// `job.send` by the person to `machine`.
    fn send_to(&mut self, machine: &MachineId) -> JobId {
        let r = self
            .s
            .execute("job.send", json!({ "machine_id": machine.0 }), Origin::User)
            .unwrap_or_else(|e| panic!("job.send failed: {e}"));
        JobId(r["job_id"].as_u64().unwrap())
    }

    fn marked(&self, id: &MachineId) -> bool {
        Machines::read(self.config.path())
            .unwrap()
            .get(id)
            .unwrap()
            .needs_reset
    }
}

/// A hook that holds the first job write until the test lets go.
fn hold_first_write(r: &Rig) -> (std::sync::mpsc::Receiver<()>, std::sync::mpsc::Sender<()>) {
    let (inside_tx, inside_rx) = std::sync::mpsc::channel::<()>();
    let (go_tx, go_rx) = std::sync::mpsc::channel::<()>();
    let held = Mutex::new(Some((inside_tx, go_rx)));
    r.finder.on_write(PORT, move |bytes| {
        if bytes != ESC_ENQ
            && let Some((inside, go)) = held.lock().unwrap().take()
        {
            inside.send(()).unwrap();
            go.recv().unwrap();
        }
    });
    (inside_rx, go_tx)
}

#[test]
fn each_step_saves_the_mark_before_its_first_byte() {
    let mut r = rig_with(Setup {
        plotters: vec![(plotter(PORT, Some(SERIAL)), ready_for(2))],
        ..Setup::default()
    });
    two_steps(&mut r);
    // Every write, with how many status questions went before it and
    // whether a mark (the reset mark, or "end not seen" once the write
    // with H went out) was on disk then.
    let seen = Arc::new(Mutex::new(Vec::<(usize, bool)>::new()));
    {
        let (seen, dir, id) = (
            Arc::clone(&seen),
            r.config.path().to_path_buf(),
            r.machine.clone(),
        );
        let questions = std::sync::atomic::AtomicUsize::new(0);
        r.finder.on_write(PORT, move |bytes| {
            let n = if bytes == ESC_ENQ {
                questions.fetch_add(1, Ordering::SeqCst)
            } else {
                questions.load(Ordering::SeqCst)
            };
            let marked = Machines::read(&dir).unwrap().get(&id).unwrap().has_mark();
            seen.lock().unwrap().push((n, marked));
        });
    }
    let id = r.send(Origin::User);
    r.waiting(id);
    r.s.jobs.start(id, Origin::User, false).unwrap();
    // Between the steps: the job holds the connection.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        match r.s.jobs.wait_settled(id).unwrap().state {
            JobState::Waiting(c) if c.step_index == 1 => break,
            s if s.is_active() => std::thread::yield_now(),
            s => panic!("did not wait between the steps: {s:?}"),
        }
        assert!(std::time::Instant::now() < deadline);
    }
    // Step 1 ended confirmed: no mark between the steps.
    assert!(!r.marked_on_disk());
    assert_eq!(r.eject_on_disk(), None);
    assert!(r.s.jobs.sending_on(&r.machine), "it holds the plotter");
    let m = listed(&mut r);
    assert_eq!(m["needs_reset"], false);
    assert_eq!(m["ready"], true);
    // Step 2 saves it again first.
    r.s.jobs.start(id, Origin::User, false).unwrap();
    assert_eq!(r.s.jobs.wait_finished(id).unwrap().state, JobState::Done);
    let seen = seen.lock().unwrap().clone();
    let step2: Vec<_> = seen.iter().filter(|(n, _)| *n >= 2).collect();
    assert!(!step2.is_empty());
    assert!(
        step2.iter().all(|(_, marked)| *marked),
        "every write of step 2 sees the mark: {seen:?}"
    );
    assert!(!r.marked_on_disk(), "the clean end clears it");
}

#[test]
fn a_marked_machine_guards_its_plotter_for_other_machines() {
    // A (marked) and B share the one plotter: B has no serial, or A has
    // none.
    for (a, b) in [(Some(SERIAL), None), (None, Some(SERIAL)), (None, None)] {
        let mut r = rig_with(Setup {
            serial: a,
            marked: true,
            before_session: second_machine(b),
            ..Setup::default()
        });
        let other = r.other();
        assert!(!r.marked(&other));
        let id = r.send_to(&other);
        assert_eq!(
            failed(&r.start_and_finish(id)),
            needs_reset_of("Cameo"),
            "{a:?} {b:?}"
        );
        assert!(r.finder.opens().is_empty(), "{a:?} {b:?}");
        assert!(r.written().is_empty());
    }
}

#[test]
fn a_plotter_held_by_a_job_is_refused_to_another() {
    let mut r = rig_with(Setup {
        before_session: second_machine(None),
        ..Setup::default()
    });
    let other = r.other();
    let (inside, go) = hold_first_write(&r);
    let a = r.send(Origin::User);
    r.waiting(a);
    r.s.jobs.start(a, Origin::User, false).unwrap();
    inside.recv().unwrap();
    let b = r.send_to(&other);
    assert_eq!(failed(&r.start_and_finish(b)), PLOTTER_IN_USE);
    assert!(!PLOTTER_IN_USE.contains('\u{2014}'));
    assert_eq!(r.finder.opens().len(), 1, "B never opened it");
    assert!(!r.marked(&other));
    go.send(()).unwrap();
    assert_eq!(r.s.jobs.wait_finished(a).unwrap().state, JobState::Done);
    // Released at the end: B's next job runs.
    let b = r.send_to(&other);
    assert_eq!(r.start_and_finish(b), JobState::Done);
}

#[test]
fn a_broken_machines_file_is_not_written_over() {
    let mut r = rig();
    let path = r.config.path().join("machines.toml");
    std::fs::write(&path, "this is [not toml").unwrap();
    let e = r.s.mark_new_blade(&r.machine, None).unwrap_err();
    assert!(e.contains("machines.toml"), "{e}");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "this is [not toml");
    assert!(!r.config.path().join("machines.toml.bak").exists());
    // Machines::update itself.
    let (_, written) = Machines::update(r.config.path(), &r.s.machines, |m| m.list.clear());
    assert!(written.is_err());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "this is [not toml");
    // A missing file: the caller's copy is the base, as before.
    std::fs::remove_file(&path).unwrap();
    let (fresh, written) = Machines::update(r.config.path(), &r.s.machines, |_| {});
    written.unwrap();
    assert!(fresh.get(&r.machine).is_some());
}

// ------------------------------------------------------------ fix round 2

#[test]
fn a_mark_of_another_machine_names_it() {
    let mut r = rig_with(Setup {
        marked: true,
        before_session: second_machine(None),
        ..Setup::default()
    });
    let other = r.other();
    let id = r.send_to(&other);
    let end = r.start_and_finish(id);
    let text = failed(&end);
    assert_eq!(text, needs_reset_of("Cameo"));
    assert!(text.contains("\"Cameo\""), "{text}");
    assert!(text.contains("remove it in Machines."), "{text}");
    assert!(!text.contains('\u{2014}'));
    // The marked machine itself gets the usual text.
    let marked = r.machine.clone();
    let id = r.send_to(&marked);
    assert_eq!(failed(&r.start_and_finish(id)), NEEDS_RESET);
}

#[test]
fn a_failed_open_lets_go_of_the_plotter() {
    for e in [
        LinkError::Busy("Silhouette Studio".into()),
        LinkError::NothingSent("no route".into()),
    ] {
        let mut r = rig();
        r.finder.fail_open(PORT, Some(e.clone()));
        let id = r.send(Origin::User);
        assert!(matches!(r.start_and_finish(id), JobState::Failed(_)));
        assert!(!r.marked_on_disk(), "{e:?}");
        r.finder.fail_open(PORT, None);
        let id = r.send(Origin::User);
        assert_eq!(r.start_and_finish(id), JobState::Done, "{e:?}");
    }
}

#[test]
fn a_panic_in_the_send_lets_go_of_the_plotter() {
    let mut r = rig();
    let panics = Arc::new(std::sync::atomic::AtomicBool::new(true));
    {
        let panics = Arc::clone(&panics);
        r.finder.on_write(PORT, move |bytes| {
            if bytes != ESC_ENQ && panics.swap(false, Ordering::SeqCst) {
                panic!("a write that crashes");
            }
        });
    }
    let id = r.send(Origin::User);
    let end = r.start_and_finish(id);
    assert!(failed(&end).contains("crashed"), "{end:?}");
    assert!(r.marked_on_disk(), "a crash in the middle keeps the mark");
    // The person switched the plotter off and on and cleared it.
    let mut m = Machines::read(r.config.path()).unwrap();
    m.clear_reset(r.config.path(), &r.machine).unwrap();
    let id = r.send(Origin::User);
    assert_eq!(
        r.start_and_finish(id),
        JobState::Done,
        "the hold was let go"
    );
}

/// The USB machine of `machines.list`.
fn listed(r: &mut Rig) -> Value {
    let list = run(&mut r.s, "machines.list", json!({}));
    list["machines"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["id"] == json!(r.machine))
        .cloned()
        .unwrap()
}

#[test]
fn machines_list_shows_a_usb_plotter() {
    let mut r = rig();
    // No poll ran: the list takes its own listing.
    let m = listed(&mut r);
    assert_eq!(m["kind"], "usb");
    assert_eq!(m["connected"], true);
    assert_eq!(m["needs_reset"], false);
    assert_eq!(m["tested"], true);
    assert_eq!(m["ready"], true);
    // Unplugged: a call after the listing went stale sees it.
    r.finder.unplug(PORT);
    r.s.devices.lock().unwrap().expire_listing();
    let m = listed(&mut r);
    assert_eq!(m["connected"], false);
    assert_eq!(m["ready"], false);
    r.finder.plug_in(PORT);
    r.s.devices.lock().unwrap().expire_listing();
    assert_eq!(listed(&mut r)["ready"], true);
    // The other machines keep their shape and get null.
    let all = run(&mut r.s, "machines.list", json!({}));
    let file = all["machines"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["kind"] == "file")
        .unwrap();
    assert!(file["connected"].is_null() && file["needs_reset"].is_null());
    assert!(file["tested"].is_null());
    assert!(r.finder.opens().is_empty(), "listing opens nothing");
}

#[test]
fn machines_list_marks_an_untested_model() {
    let mut r = rig_with(Setup {
        preset: "silhouette-portrait-1",
        plotters: vec![],
        ..Setup::default()
    });
    let m = listed(&mut r);
    assert_eq!(m["tested"], false);
    assert_eq!(m["connected"], false);
}

#[test]
fn ready_is_false_for_a_marked_machine() {
    let mut r = rig_with(Setup {
        marked: true,
        ..Setup::default()
    });
    let m = listed(&mut r);
    assert_eq!(m["connected"], true);
    assert_eq!(m["needs_reset"], true);
    assert_eq!(m["ready"], false);
}

#[test]
fn machines_list_sees_a_mark_only_the_runner_saved() {
    // No window: nothing polls and the session's own copy of the machines
    // never hears of the mark the runner saves in the file.
    let mut r = rig_with(Setup {
        has_ui: false,
        plotters: vec![(
            plotter(PORT, Some(SERIAL)),
            vec![FakeEvent::status("0"), FakeEvent::GoneAfter { bytes: 10 }],
        )],
        ..Setup::default()
    });
    assert_eq!(listed(&mut r)["ready"], true);
    let id = r.send(Origin::User);
    r.start_and_finish(id);
    assert!(r.marked_on_disk());
    r.s.devices.lock().unwrap().expire_listing();
    let m = listed(&mut r);
    assert_eq!(m["needs_reset"], true);
    assert_eq!(m["ready"], false);
}

#[test]
fn machines_list_lists_the_usb_ports_once_in_a_row() {
    let mut r = rig();
    listed(&mut r);
    listed(&mut r);
    assert_eq!(r.finder.listings(), 1, "a fresh listing is reused");
    r.s.devices.lock().unwrap().expire_listing();
    listed(&mut r);
    assert_eq!(r.finder.listings(), 2, "a stale one is made again");
}

#[test]
fn machines_list_says_why_a_plotter_is_not_connected() {
    // Found: no reason.
    let mut r = rig();
    assert!(listed(&mut r)["plotter"].is_null());
    // Not found.
    let mut r = rig_with(Setup {
        plotters: vec![],
        ..Setup::default()
    });
    assert_eq!(listed(&mut r)["plotter"], "not found");
    // Only another plotter (another serial) of the model.
    let mut r = rig_with(Setup {
        plotters: vec![(plotter(PORT, Some("OTHER")), ready())],
        ..Setup::default()
    });
    let m = listed(&mut r);
    assert_eq!(m["connected"], false);
    assert_eq!(m["plotter"], "other serial");
    // No saved serial and two plotters of the model.
    let mut r = rig_with(Setup {
        serial: None,
        plotters: vec![
            (plotter(PORT, Some("A")), ready()),
            (plotter("usb-2", Some("B")), ready()),
        ],
        ..Setup::default()
    });
    let m = listed(&mut r);
    assert_eq!(m["connected"], false);
    assert_eq!(m["plotter"], "several");
    // Not a USB machine.
    let all = run(&mut r.s, "machines.list", json!({}));
    let file = all["machines"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["kind"] == "file")
        .unwrap();
    assert!(file["plotter"].is_null());
}

#[test]
fn machines_list_keeps_the_session_mark_while_the_file_cannot_be_read() {
    let mut r = rig_with(Setup {
        marked: true,
        ..Setup::default()
    });
    // The session's own copy of the mark counts.
    std::fs::write(r.config.path().join("machines.toml"), "[[machine").unwrap();
    let m = listed(&mut r);
    assert_eq!(m["needs_reset"], true);
    assert_eq!(m["ready"], false);
}

// ------------------------------------------------------------ other processes, opens that write, early exits

/// Holds the sending lock of machine `id` from a handle of its own, as
/// another FlatCraft process does while it sends (OS file locks belong to
/// the open handle, so this thread counts as another process).
fn hold_sending_lock(config: &std::path::Path, id: &MachineId) -> std::fs::File {
    let path = flatcraft_engine::locks::sending_lock_path(config, id);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let f = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&path)
        .unwrap();
    f.lock().unwrap();
    f
}

/// Whether a handle of its own can take the sending lock of `id` now.
fn sending_lock_free(config: &std::path::Path, id: &MachineId) -> bool {
    let path = flatcraft_engine::locks::sending_lock_path(config, id);
    let Ok(f) = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(&path)
    else {
        return true;
    };
    match f.try_lock() {
        Ok(()) => true,
        Err(std::fs::TryLockError::WouldBlock) => false,
        Err(std::fs::TryLockError::Error(e)) => panic!("{e}"),
    }
}

#[test]
fn a_mark_of_a_job_sent_by_another_process_is_not_a_reset() {
    let mut r = rig_with(Setup {
        marked: true,
        ..Setup::default()
    });
    let other = hold_sending_lock(r.config.path(), &r.machine);
    let id = r.send(Origin::User);
    let check = r.waiting(id);
    assert_eq!(check.blocked.as_deref(), Some(SENDING_ELSEWHERE));
    r.s.jobs.start(id, Origin::User, false).unwrap();
    let end = r.s.jobs.wait_finished(id).unwrap().state;
    assert_eq!(failed(&end), SENDING_ELSEWHERE);
    assert!(!SENDING_ELSEWHERE.contains('\u{2014}'));
    assert!(r.finder.opens().is_empty(), "not even opened");
    assert!(r.marked_on_disk(), "the other job's guard stays");
    // That job ended and left its mark (it crashed): a reset now.
    drop(other);
    let id = r.send(Origin::User);
    assert_eq!(r.waiting(id).blocked.as_deref(), Some(NEEDS_RESET));
    r.s.jobs.start(id, Origin::User, false).unwrap();
    assert_eq!(
        failed(&r.s.jobs.wait_finished(id).unwrap().state),
        NEEDS_RESET
    );
}

#[test]
fn the_sending_lock_is_held_until_the_mark_is_settled() {
    let mut r = rig();
    let seen = Arc::new(Mutex::new(Vec::new()));
    {
        let (seen, dir, id) = (
            Arc::clone(&seen),
            r.config.path().to_path_buf(),
            r.machine.clone(),
        );
        r.finder.on_write(PORT, move |_| {
            seen.lock().unwrap().push((
                sending_lock_free(&dir, &id),
                flatcraft_engine::locks::sending_elsewhere(&dir, &id),
            ));
        });
    }
    let id = r.send(Origin::User);
    assert_eq!(r.start_and_finish(id), JobState::Done);
    let seen = seen.lock().unwrap();
    assert!(!seen.is_empty());
    assert!(
        seen.iter().all(|(free, _)| !free),
        "another process cannot take it while the job is sent: {seen:?}"
    );
    assert!(
        seen.iter().all(|(_, elsewhere)| !elsewhere),
        "this process knows the lock is its own: {seen:?}"
    );
    assert!(sending_lock_free(r.config.path(), &r.machine));
    assert!(!r.marked_on_disk());
}

#[test]
fn away_and_back_leaves_the_mark_of_a_job_sent_elsewhere() {
    let mut r = rig_with(Setup {
        marked: true,
        ..Setup::default()
    });
    let other = hold_sending_lock(r.config.path(), &r.machine);
    r.s.poll_devices();
    r.finder.unplug(PORT);
    r.s.poll_devices();
    r.finder.plug_in(PORT);
    r.s.poll_devices();
    assert!(r.marked_on_disk(), "the job that sends decides");
    drop(other);
    r.finder.unplug(PORT);
    r.s.poll_devices();
    r.finder.plug_in(PORT);
    r.s.poll_devices();
    assert!(r.marked_on_disk(), "and away and back is no reset either");
}

#[test]
fn machines_list_says_when_another_process_sends() {
    let mut r = rig_with(Setup {
        marked: true,
        ..Setup::default()
    });
    let entry = |r: &mut Rig| {
        let v = run(&mut r.s, "machines.list", json!({}));
        v["machines"]
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["id"] == r.machine.0)
            .cloned()
            .unwrap()
    };
    let other = hold_sending_lock(r.config.path(), &r.machine);
    let m = entry(&mut r);
    assert_eq!(m["needs_reset"], false, "{m}");
    assert_eq!(m["ready"], false, "{m}");
    assert_eq!(m["plotter"], "sending elsewhere", "{m}");
    drop(other);
    let m = entry(&mut r);
    assert_eq!(m["needs_reset"], true, "{m}");
    assert_eq!(m["ready"], false, "{m}");
    assert_eq!(m["plotter"], Value::Null, "{m}");
}

#[test]
fn a_mark_of_another_machine_sent_elsewhere_is_not_a_reset() {
    let mut r = rig_with(Setup {
        marked: true,
        before_session: second_machine(None),
        ..Setup::default()
    });
    let _other = hold_sending_lock(r.config.path(), &r.machine);
    let b = r.other();
    let id = r.send_to(&b);
    assert_eq!(failed(&r.start_and_finish(id)), SENDING_ELSEWHERE);
    assert!(r.finder.opens().is_empty());
    assert!(!r.marked(&b));
}

#[test]
fn a_job_of_another_process_on_the_machine_refuses_the_send() {
    // Not marked (yet): the other process holds the lock from before it
    // saves its mark.
    let mut r = rig();
    let _other = hold_sending_lock(r.config.path(), &r.machine);
    let id = r.send(Origin::User);
    assert_eq!(failed(&r.start_and_finish(id)), SENDING_ELSEWHERE);
    assert!(r.finder.opens().is_empty());
    assert!(!r.marked_on_disk(), "nothing was sent: no mark");
}

#[test]
fn an_open_that_sends_nothing_keeps_no_mark_when_the_plotter_is_gone() {
    // nusb sends nothing at the open: a plotter gone by then is a plain
    // refusal.
    let mut r = rig();
    r.finder.fail_open(PORT, Some(LinkError::Gone));
    let id = r.send(Origin::User);
    let end = r.start_and_finish(id);
    assert_eq!(failed(&end), LinkError::Gone.to_string());
    assert!(!r.marked_on_disk());
    assert!(!r.watched());
    r.finder.fail_open(PORT, None);
    let id = r.send(Origin::User);
    assert_eq!(r.start_and_finish(id), JobState::Done);
}

#[test]
fn an_open_that_writes_saves_the_mark_first() {
    // Windows: the open sends the probe (R22), so the mark is on disk
    // before it, and a plain refusal clears it again.
    for (e, kept) in [
        (LinkError::Busy("Silhouette Studio".into()), false),
        (LinkError::Denied("no access".into()), false),
        (LinkError::NothingSent("no route".into()), false),
        (LinkError::Gone, true),
        (LinkError::MaybePartial("probe cut off".into()), true),
        (LinkError::Timeout, true),
    ] {
        let mut r = rig();
        r.finder.set_open_writes(true);
        let at_open = Arc::new(Mutex::new(Vec::new()));
        {
            let (at_open, dir, id) = (
                Arc::clone(&at_open),
                r.config.path().to_path_buf(),
                r.machine.clone(),
            );
            r.finder.on_open(move |_| {
                let marked = Machines::read(&dir).unwrap().get(&id).unwrap().needs_reset;
                at_open.lock().unwrap().push(marked);
            });
        }
        r.finder.fail_open(PORT, Some(e.clone()));
        let id = r.send(Origin::User);
        assert!(matches!(r.start_and_finish(id), JobState::Failed(_)));
        assert_eq!(*at_open.lock().unwrap(), vec![true], "{e:?}");
        assert_eq!(r.marked_on_disk(), kept, "{e:?}");
        assert_eq!(r.watched(), kept, "{e:?}");
        // A good open with the mark saved first runs and clears it.
        let mut r = rig();
        r.finder.set_open_writes(true);
        let id = r.send(Origin::User);
        assert_eq!(r.start_and_finish(id), JobState::Done);
        assert!(!r.marked_on_disk());
    }
}

#[test]
fn a_link_that_may_be_send_only_asks_whether_the_plotter_is_ready() {
    let mut r = rig();
    let id = r.send(Origin::User);
    assert!(
        !r.waiting(id)
            .hand_actions
            .iter()
            .any(|a| a == READY_HEAD_LEFT),
        "a finder that can always ask says nothing"
    );
    r.s.jobs.cancel(id);
    // Windows: the finder knows only at the open whether replies come.
    r.finder.set_may_be_send_only(true);
    r.finder.send_only(PORT);
    let id = r.send(Origin::User);
    let check = r.waiting(id);
    assert_eq!(
        check.hand_actions.first().map(String::as_str),
        Some(READY_HEAD_LEFT),
        "{check:?}"
    );
    assert!(!READY_HEAD_LEFT.contains('\u{2014}'));
    assert!(
        READY_HEAD_LEFT.ends_with(" If you cancelled a job on the plotter, press Eject first."),
        "{READY_HEAD_LEFT}"
    );
    r.s.jobs.start(id, Origin::User, false).unwrap();
    assert_eq!(r.s.jobs.wait_finished(id).unwrap().state, JobState::Done);
    // The next start check asks both, END_NOT_SEEN first. Eject is
    // named once: the ready line leaves its own Eject sentence out.
    let id = r.send(Origin::User);
    let check = r.waiting(id);
    assert_eq!(
        check.hand_actions[..2],
        [END_NOT_SEEN.to_string(), READY_HEAD_LEFT_PLAIN.to_string()],
        "{check:?}"
    );
    r.s.jobs.cancel(id);
    assert!(READY_HEAD_LEFT.starts_with(READY_HEAD_LEFT_PLAIN));
    assert!(!READY_HEAD_LEFT_PLAIN.contains("Eject"));
}

#[test]
fn a_send_only_check_with_an_eject_mark_says_eject_once() {
    let mut r = rig();
    r.finder.set_may_be_send_only(true);
    r.finder.send_only(PORT);
    let mut all = Machines::read(r.config.path()).unwrap();
    all.set_marks(
        r.config.path(),
        &r.machine,
        false,
        Some(EjectReason::CancelledAtPlotter),
    )
    .unwrap();
    let id = r.send(Origin::User);
    let check = r.waiting(id);
    assert_eq!(
        check.hand_actions[..2],
        [EJECT_FIRST.to_string(), READY_HEAD_LEFT_PLAIN.to_string()],
        "{check:?}"
    );
    let ejects = check
        .hand_actions
        .iter()
        .filter(|a| a.contains("Eject"))
        .count();
    assert_eq!(ejects, 1, "{check:?}");
    r.s.jobs.cancel(id);
}

#[test]
fn the_start_check_shows_a_reset_mark() {
    let mut r = rig();
    let id = r.send(Origin::User);
    assert_eq!(r.waiting(id).blocked, None);
    let v =
        r.s.execute("jobs.get", json!({ "id": id.0 }), Origin::Agent)
            .unwrap();
    assert_eq!(v["check"]["blocked"], Value::Null, "{v}");
    r.s.jobs.cancel(id);
    let mut m = Machines::read(r.config.path()).unwrap();
    m.mark_needs_reset(r.config.path(), &r.machine).unwrap();
    let id = r.send(Origin::User);
    assert_eq!(r.waiting(id).blocked.as_deref(), Some(NEEDS_RESET));
    let v =
        r.s.execute("jobs.get", json!({ "id": id.0 }), Origin::Agent)
            .unwrap();
    assert_eq!(v["check"]["blocked"], NEEDS_RESET, "{v}");
    r.s.jobs.cancel(id);
}

#[test]
fn the_check_between_the_steps_of_a_usb_job_says_to_keep_the_plotter_on() {
    let mut r = rig_with(Setup {
        plotters: vec![(plotter(PORT, Some(SERIAL)), ready_for(2))],
        ..Setup::default()
    });
    two_steps(&mut r);
    let id = r.send(Origin::User);
    assert!(!r.waiting(id).info.iter().any(|l| l == STAY_ON));
    r.s.jobs.start(id, Origin::User, false).unwrap();
    let check = loop {
        match r.s.jobs.wait_settled(id).unwrap().state {
            JobState::Waiting(c) if c.step_index == 1 => break c,
            s if s.is_active() => std::thread::yield_now(),
            s => panic!("ended: {s:?}"),
        }
    };
    assert!(check.info.iter().any(|l| l == STAY_ON), "{check:?}");
    // Step 1 ended confirmed: no mark between the steps, nothing in the way.
    assert!(!r.marked_on_disk());
    assert_eq!(check.blocked, None, "{check:?}");
    assert!(!STAY_ON.contains('\u{2014}'));
    r.s.jobs.stop(id);
}

#[test]
fn an_early_exit_between_the_steps_lets_go_of_the_plotter() {
    // A job that ends by an early exit of the worker (here: cancelled while
    // it waits between its steps) closes its connection and is no longer
    // "sending".
    let mut r = rig_with(Setup {
        plotters: vec![(plotter(PORT, Some(SERIAL)), ready_for(2))],
        ..Setup::default()
    });
    two_steps(&mut r);
    let id = r.send(Origin::User);
    r.waiting(id);
    r.s.jobs.start(id, Origin::User, false).unwrap();
    loop {
        match r.s.jobs.wait_settled(id).unwrap().state {
            JobState::Waiting(c) if c.step_index == 1 => break,
            s if s.is_active() => std::thread::yield_now(),
            s => panic!("ended: {s:?}"),
        }
    }
    assert!(r.s.jobs.sending_on(&r.machine), "it holds the plotter");
    r.s.jobs.force_cancel(id);
    let start = std::time::Instant::now();
    while !sending_lock_free(r.config.path(), &r.machine) || r.s.jobs.sending_on(&r.machine) {
        assert!(
            start.elapsed() < std::time::Duration::from_secs(60),
            "still sending: no hidden reset for good"
        );
        std::thread::yield_now();
    }
    assert!(!r.marked_on_disk(), "step 1 ended cleanly");
}

#[test]
fn a_sending_lock_that_cannot_be_made_says_why() {
    let mut r = rig();
    // A file where the lock folder should be: no lock file can be made.
    std::fs::write(
        r.config.path().join(flatcraft_engine::locks::LOCKS_DIR),
        "x",
    )
    .unwrap();
    let id = r.send(Origin::User);
    let end = r.start_and_finish(id);
    let text = failed(&end);
    assert!(text.starts_with(SENDING_LOCK_FAILED), "{text}");
    assert!(!text.contains('\u{2014}'));
    assert!(r.finder.opens().is_empty());
    assert!(!r.marked_on_disk());
}

/// The USB transports of the rig's session, built a second time over the
/// same devices and files, to ask them directly.
fn transports(r: &Rig) -> PlotterTransports {
    PlotterTransports::new(
        Arc::clone(&r.s.devices),
        r.config.path().to_path_buf(),
        r.s.profiles.user_dir().to_path_buf(),
        Arc::new(Mutex::new(Arc::new(|_| {}))),
    )
}

#[test]
fn a_second_machine_on_the_plotter_is_refused_while_the_watch_runs() {
    let mut r = rig_with(Setup {
        plotters: vec![(
            plotter(PORT, Some(SERIAL)),
            ["0", "1", "0"].map(FakeEvent::status).to_vec(),
        )],
        before_session: second_machine(None),
        ..Setup::default()
    });
    r.s.set_usb_sleep(Arc::new(|_| {}));
    let other = r.other();
    // Hold the first question after the job write: the watch runs.
    let (inside_tx, inside_rx) = std::sync::mpsc::channel::<()>();
    let (go_tx, go_rx) = std::sync::mpsc::channel::<()>();
    {
        let held = Mutex::new(Some((inside_tx, go_rx)));
        let questions = std::sync::atomic::AtomicUsize::new(0);
        r.finder.on_write(PORT, move |bytes| {
            if bytes == ESC_ENQ
                && questions.fetch_add(1, Ordering::SeqCst) == 1
                && let Some((inside, go)) = held.lock().unwrap().take()
            {
                inside.send(()).unwrap();
                go.recv().unwrap();
            }
        });
    }
    let a = r.send(Origin::User);
    r.waiting(a);
    r.s.jobs.start(a, Origin::User, false).unwrap();
    inside_rx.recv().unwrap();
    assert!(!r.marked_on_disk(), "downgraded");
    assert_eq!(r.eject_on_disk(), Some(EjectReason::EndNotSeen));
    // The job's own mark asks nothing of B's start check.
    let profile = r.s.profiles.plotter(CAMEO2).unwrap();
    let state = transports(&r).plotter_state(&other, &profile);
    assert_eq!((state.blocked, state.eject), (None, None));
    let b = r.send_to(&other);
    assert_eq!(failed(&r.start_and_finish(b)), PLOTTER_IN_USE);
    assert!(
        PLOTTER_IN_USE.contains("the plotter may still be cutting it"),
        "it says why: {PLOTTER_IN_USE}"
    );
    assert_eq!(r.finder.opens().len(), 1, "B never opened it");
    assert!(!r.marked(&other));
    go_tx.send(()).unwrap();
    assert_eq!(r.s.jobs.wait_finished(a).unwrap().state, JobState::Done);
    assert_eq!(r.eject_on_disk(), None, "the ready answer confirmed it");
}

#[test]
fn the_eject_ask_names_the_strongest_reason_and_every_machine() {
    let r = rig_with(Setup {
        before_session: second_machine(None),
        ..Setup::default()
    });
    let (a, b) = (r.machine.clone(), r.other());
    let dir = r.config.path();
    let mut all = Machines::read(dir).unwrap();
    all.set_marks(dir, &a, false, Some(EjectReason::EndNotSeen))
        .unwrap();
    all.set_marks(dir, &b, false, Some(EjectReason::CancelledAtPlotter))
        .unwrap();
    let t = transports(&r);
    let profile = r.s.profiles.plotter(CAMEO2).unwrap();
    let state = t.plotter_state(&a, &profile);
    assert_eq!(state.blocked, None);
    assert_eq!(
        state.eject,
        Some(EjectAsk {
            reason: EjectReason::CancelledAtPlotter,
            machines: vec![a.clone(), b.clone()],
        })
    );
    assert_eq!(t.eject_mark(&a), Some(EjectReason::EndNotSeen));
    assert_eq!(t.eject_mark(&b), Some(EjectReason::CancelledAtPlotter));

    // Not connected: only the machine's own mark.
    r.finder.unplug(PORT);
    r.s.devices.lock().unwrap().expire_listing();
    let state = t.plotter_state(&a, &profile);
    assert_eq!(
        state.eject,
        Some(EjectAsk {
            reason: EjectReason::EndNotSeen,
            machines: vec![a.clone()],
        })
    );
    r.finder.plug_in(PORT);
    r.s.devices.lock().unwrap().expire_listing();

    // Confirming clears the Eject marks in one write, never a reset mark.
    all.mark_needs_reset(dir, &b).unwrap();
    t.confirm_eject(&[a.clone(), b.clone()]).unwrap();
    let back = Machines::read(dir).unwrap();
    assert_eq!(back.get(&a).unwrap().eject, None);
    assert_eq!(back.get(&b).unwrap().eject, None);
    assert!(back.get(&b).unwrap().needs_reset, "the power cycle stays");
    assert!(!back.get(&a).unwrap().needs_reset);
    assert_eq!(t.plotter_state(&a, &profile).eject, None);
}

#[test]
fn a_reset_mark_wins_over_an_eject_mark_in_the_ask() {
    let r = rig();
    let dir = r.config.path();
    let mut all = Machines::read(dir).unwrap();
    all.set_marks(dir, &r.machine, true, Some(EjectReason::StoppedBeforeHome))
        .unwrap();
    let profile = r.s.profiles.plotter(CAMEO2).unwrap();
    let state = transports(&r).plotter_state(&r.machine, &profile);
    assert_eq!(state.blocked.as_deref(), Some(NEEDS_RESET));
    assert_eq!(state.eject, None);
}

#[test]
fn confirming_an_eject_is_refused_while_another_process_sends() {
    let r = rig();
    let dir = r.config.path();
    let mut all = Machines::read(dir).unwrap();
    all.set_marks(dir, &r.machine, false, Some(EjectReason::EndNotSeen))
        .unwrap();
    let _held = hold_sending_lock(dir, &r.machine);
    assert_eq!(
        transports(&r).confirm_eject(std::slice::from_ref(&r.machine)),
        Err(SENDING_ELSEWHERE.to_string())
    );
    assert_eq!(r.eject_on_disk(), Some(EjectReason::EndNotSeen));
}

#[test]
fn the_session_sees_an_eject_mark_only_the_runner_saved() {
    let mut r = rig_with(Setup {
        plotters: vec![(
            plotter(PORT, Some(SERIAL)),
            ["0", "1", "3", "4", "0"].map(FakeEvent::status).to_vec(),
        )],
        ..Setup::default()
    });
    r.s.set_usb_sleep(Arc::new(|_| {}));
    r.s.poll_devices();
    let id = r.send(Origin::User);
    r.start_and_finish(id);
    assert_eq!(r.eject_on_disk(), Some(EjectReason::CancelledAtPlotter));
    assert_eq!(r.s.machines.get(&r.machine).unwrap().eject, None);
    r.s.poll_devices();
    assert_eq!(
        r.s.machines.get(&r.machine).unwrap().eject,
        Some(EjectReason::CancelledAtPlotter),
        "the window and machines.list see it"
    );
}

// ------------------------------------------------- phases and the Eject ask

/// A hook that holds every write to the plotter: the test gets the bytes
/// while the write waits, and lets it go with the sender. A dropped sender
/// lets every write go.
fn hold_writes(
    r: &Rig,
) -> (
    std::sync::mpsc::Receiver<Vec<u8>>,
    std::sync::mpsc::Sender<()>,
) {
    let (inside_tx, inside_rx) = std::sync::mpsc::channel::<Vec<u8>>();
    let (go_tx, go_rx) = std::sync::mpsc::channel::<()>();
    let held = Mutex::new((inside_tx, go_rx));
    r.finder.on_write(PORT, move |bytes| {
        let held = held.lock().unwrap();
        if held.0.send(bytes.to_vec()).is_ok() {
            let _ = held.1.recv();
        }
    });
    (inside_rx, go_tx)
}

/// The phase and progress of a running job; panics on any other state.
fn running(r: &Rig, id: JobId) -> (JobPhase, f64, f64) {
    match r.s.jobs.get(id).unwrap().state {
        JobState::Running {
            phase,
            progress,
            left_s,
            ..
        } => (phase, progress, left_s),
        other => panic!("not running: {other:?}"),
    }
}

/// A clock for the runner that moves only when the test says so (in ms).
fn test_clock(r: &Rig) -> Arc<AtomicU64> {
    let offset = Arc::new(AtomicU64::new(0));
    let base = std::time::Instant::now();
    let o = Arc::clone(&offset);
    r.s.jobs
        .set_clock(move || base + std::time::Duration::from_millis(o.load(Ordering::SeqCst)));
    offset
}

#[test]
fn the_job_shows_sending_then_cutting_then_paused_on_the_plotter() {
    let mut r = rig_with(Setup {
        plotters: vec![(
            plotter(PORT, Some(SERIAL)),
            ["0", "3", "1", "0"].map(FakeEvent::status).to_vec(),
        )],
        ..Setup::default()
    });
    r.s.set_usb_sleep(Arc::new(|_| {}));
    let (inside, go) = hold_writes(&r);
    let id = r.send(Origin::User);
    r.waiting(id);
    r.s.jobs.start(id, Origin::User, false).unwrap();
    // The pre-send question.
    assert_eq!(inside.recv().unwrap(), ESC_ENQ);
    go.send(()).unwrap();
    // The job write: still sending.
    assert_ne!(inside.recv().unwrap(), ESC_ENQ);
    assert_eq!(running(&r, id).0, JobPhase::Sending);
    go.send(()).unwrap();
    // The first question after H: the plotter has it all and cuts.
    assert_eq!(inside.recv().unwrap(), ESC_ENQ);
    let (phase, progress, _) = running(&r, id);
    assert_eq!((phase, progress), (JobPhase::Cutting, 1.0));
    go.send(()).unwrap();
    // "3": paused on the touchscreen.
    assert_eq!(inside.recv().unwrap(), ESC_ENQ);
    assert_eq!(running(&r, id).0, JobPhase::PausedOnPlotter);
    go.send(()).unwrap();
    // "1": cutting again.
    assert_eq!(inside.recv().unwrap(), ESC_ENQ);
    assert_eq!(running(&r, id).0, JobPhase::Cutting);
    drop(go);
    // "0": done.
    assert_eq!(r.s.jobs.wait_finished(id).unwrap().state, JobState::Done);
}

#[test]
fn watch_rows_reach_the_session_log_while_the_plotter_cuts() {
    use flatcraft_device::bytelog::Dir;
    use flatcraft_engine::jobs::log::{LogRow, MarkerEdge, MarkerEnd};
    let mut r = rig_with(Setup {
        plotters: vec![(
            plotter(PORT, Some(SERIAL)),
            ["0", "1", "1", "0"].map(FakeEvent::status).to_vec(),
        )],
        ..Setup::default()
    });
    r.s.set_usb_sleep(Arc::new(|_| {}));
    let (inside, go) = hold_writes(&r);
    let id = r.send(Origin::User);
    r.waiting(id);
    r.s.jobs.start(id, Origin::User, false).unwrap();
    // The pre-send question, the job write, two questions after H ("1",
    // "1"), and the third one is held.
    assert_eq!(inside.recv().unwrap(), ESC_ENQ);
    go.send(()).unwrap();
    assert_ne!(inside.recv().unwrap(), ESC_ENQ);
    go.send(()).unwrap();
    for _ in 0..2 {
        assert_eq!(inside.recv().unwrap(), ESC_ENQ);
        go.send(()).unwrap();
    }
    assert_eq!(inside.recv().unwrap(), ESC_ENQ);
    assert_eq!(running(&r, id).0, JobPhase::Cutting);
    let job_bytes = r.frozen_bytes(id);
    let rows: Vec<LogRow> =
        r.s.jobs
            .with_log(|l| l.rows().map(|(_, row)| row.clone()).collect());
    let LogRow::Marker(start) = &rows[0] else {
        panic!("no start marker first: {:?}", rows.first());
    };
    assert_eq!((start.job, start.edge), (id, MarkerEdge::Start));
    let mut sent = Vec::new();
    let mut after_job = Vec::new();
    for row in &rows[1..] {
        let LogRow::Bytes { job, entry, .. } = row else {
            panic!("a marker while the plotter cuts: {row:?}");
        };
        assert_eq!(*job, Some(id));
        if contains(&sent, &job_bytes) {
            after_job.push((entry.dir, entry.bytes.clone()));
        } else if entry.dir == Dir::Out {
            sent.extend_from_slice(&entry.bytes);
        }
    }
    assert!(contains(&sent, &job_bytes), "the job bytes are in the log");
    let questions = after_job
        .windows(2)
        .filter(|w| w[0] == (Dir::Out, ESC_ENQ.to_vec()) && w[1].0 == Dir::In)
        .count();
    assert!(questions >= 2, "{after_job:?}");
    drop(go);
    assert_eq!(r.s.jobs.wait_finished(id).unwrap().state, JobState::Done);
    let last =
        r.s.jobs
            .with_log(|l| l.rows().last().map(|(_, row)| row.clone()));
    let Some(LogRow::Marker(end)) = last else {
        panic!("no end marker last: {last:?}");
    };
    assert_eq!((end.job, end.edge), (id, MarkerEdge::End(MarkerEnd::Done)));
    // Every byte row once: each write to the plotter and each of its four
    // answers.
    let entries: Vec<_> = r.s.jobs.with_log(|l| l.byte_entries().cloned().collect());
    let outs: Vec<Vec<u8>> = entries
        .iter()
        .filter(|e| e.dir == Dir::Out)
        .map(|e| e.bytes.clone())
        .collect();
    assert_eq!(outs, r.finder.log(PORT).unwrap().writes());
    assert_eq!(entries.iter().filter(|e| e.dir == Dir::In).count(), 4);
}

#[test]
fn the_start_marker_names_the_plotter_serial() {
    use flatcraft_device::bytelog::{Dir, PROVISIONAL_IN_EP, PROVISIONAL_OUT_EP};
    use flatcraft_engine::jobs::log::{LogRow, MarkerEdge};
    let mut r = rig();
    let id = r.send(Origin::User);
    assert_eq!(r.start_and_finish(id), JobState::Done);
    let rows: Vec<LogRow> =
        r.s.jobs
            .with_log(|l| l.rows().map(|(_, row)| row.clone()).collect());
    let LogRow::Marker(start) = &rows[0] else {
        panic!("no start marker first: {:?}", rows.first());
    };
    assert_eq!(start.edge, MarkerEdge::Start);
    assert_eq!(start.serial, Some(SERIAL.into()));
    assert_eq!(start.machine, "Cameo");
    assert_eq!(start.machine_id, r.machine);
    // The preset's maker and model (its name only when it has no model).
    assert_eq!(start.plotter, "Silhouette Cameo 2");
    // The fake bus has no descriptor of its own: the log's endpoints are
    // the Cameo 2 ones the byte log writes.
    let mut eps = std::collections::BTreeSet::new();
    for row in &rows {
        if let LogRow::Bytes { ep, entry, .. } = row {
            let want = match entry.dir {
                Dir::Out => PROVISIONAL_OUT_EP,
                Dir::In => PROVISIONAL_IN_EP,
            };
            assert_eq!(*ep, want);
            eps.insert(*ep);
        }
    }
    assert_eq!(eps.len(), 2, "out and in rows differ");
}

#[test]
fn the_cutting_estimate_counts_down_and_then_says_soon() {
    let mut r = rig_with(Setup {
        plotters: vec![(
            plotter(PORT, Some(SERIAL)),
            ["0", "1", "1", "0"].map(FakeEvent::status).to_vec(),
        )],
        ..Setup::default()
    });
    r.s.set_usb_sleep(Arc::new(|_| {}));
    let clock = test_clock(&r);
    let (inside, go) = hold_writes(&r);
    let id = r.send(Origin::User);
    r.waiting(id);
    let estimate_s = r.s.jobs.get(id).unwrap().estimates_s[0];
    assert!(estimate_s > 0.0);
    r.s.jobs.start(id, Origin::User, false).unwrap();
    // The pre-send question, then the job write.
    assert_eq!(inside.recv().unwrap(), ESC_ENQ);
    go.send(()).unwrap();
    assert_ne!(inside.recv().unwrap(), ESC_ENQ);
    go.send(()).unwrap();
    // The first question after H: the whole estimate is left.
    assert_eq!(inside.recv().unwrap(), ESC_ENQ);
    let (phase, _, left_s) = running(&r, id);
    assert_eq!(phase, JobPhase::Cutting);
    assert!((left_s - estimate_s).abs() < 0.01, "{left_s} {estimate_s}");
    // Half the estimate passes: about half is left.
    clock.store((estimate_s * 500.0) as u64, Ordering::SeqCst);
    go.send(()).unwrap();
    assert_eq!(inside.recv().unwrap(), ESC_ENQ);
    let (phase, _, left_s) = running(&r, id);
    assert_eq!(phase, JobPhase::Cutting);
    assert!(
        (left_s - estimate_s / 2.0).abs() < 0.01,
        "{left_s} {estimate_s}"
    );
    // Past the estimate: 0, "should be done soon", and still cutting.
    clock.store((estimate_s * 1000.0) as u64 + 60_000, Ordering::SeqCst);
    go.send(()).unwrap();
    assert_eq!(inside.recv().unwrap(), ESC_ENQ);
    assert_eq!(running(&r, id), (JobPhase::Cutting, 1.0, 0.0));
    drop(go);
    assert_eq!(r.s.jobs.wait_finished(id).unwrap().state, JobState::Done);
}

#[test]
fn a_cancel_at_the_plotter_ends_the_job_cancelled() {
    let mut r = rig_with(Setup {
        plotters: vec![(
            plotter(PORT, Some(SERIAL)),
            ["0", "1", "3", "4", "0"].map(FakeEvent::status).to_vec(),
        )],
        ..Setup::default()
    });
    r.s.set_usb_sleep(Arc::new(|_| {}));
    let id = r.send(Origin::User);
    assert_eq!(r.start_and_finish(id), JobState::CancelledAtPlotter);
    assert!(!JobState::CancelledAtPlotter.is_active());
    let view = r.s.jobs.get(id).unwrap();
    assert_eq!(view.steps[0].1, StepState::Stopped);
    let entry = view.cut_log_entry.expect("the job is in the cut log");
    let log = flatcraft_engine::cutlog::read(r.config.path());
    let logged = log.entries.iter().find(|e| e.id == entry).unwrap();
    assert_eq!(logged.end, Some(JobEnd::CancelledAtPlotter));
    assert_eq!(logged.steps[0].state, StepState::Stopped);
}

#[test]
fn a_cancel_at_the_plotter_sends_no_later_step() {
    let mut r = rig_with(Setup {
        plotters: vec![(
            plotter(PORT, Some(SERIAL)),
            ["0", "1", "3", "4", "0", "0", "0"]
                .map(FakeEvent::status)
                .to_vec(),
        )],
        ..Setup::default()
    });
    r.s.set_usb_sleep(Arc::new(|_| {}));
    two_steps(&mut r);
    let id = r.send(Origin::User);
    assert_eq!(r.confirm_all(id), JobState::CancelledAtPlotter);
    let view = r.s.jobs.get(id).unwrap();
    assert_eq!(view.steps[0].1, StepState::Stopped);
    assert_eq!(view.steps[1].1, StepState::Pending, "not sent");
    assert_eq!(r.finder.opens().len(), 1, "no second open");
    // The pre-send question, step 1, and the four questions of the watch:
    // nothing after the cancel.
    let want = [
        ESC_ENQ,
        &r.step_bytes(id, 0),
        ESC_ENQ,
        ESC_ENQ,
        ESC_ENQ,
        ESC_ENQ,
    ]
    .concat();
    assert_eq!(r.written(), want);
}

#[test]
fn the_next_check_asks_for_eject_and_start_clears_it() {
    // The fake plotter plays its script again at each open: the second job
    // is cancelled on the plotter too.
    let mut r = rig_with(Setup {
        plotters: vec![(
            plotter(PORT, Some(SERIAL)),
            ["0", "1", "3", "4", "0"].map(FakeEvent::status).to_vec(),
        )],
        ..Setup::default()
    });
    r.s.set_usb_sleep(Arc::new(|_| {}));
    let id = r.send(Origin::User);
    assert_eq!(r.start_and_finish(id), JobState::CancelledAtPlotter);
    let id = r.send(Origin::User);
    let check = r.waiting(id);
    assert_eq!(check.hand_actions[0], EJECT_FIRST);
    assert!(
        !check.hand_actions.iter().any(|a| a == END_NOT_SEEN),
        "one line, never both: {check:?}"
    );
    assert_eq!(check.blocked, None);
    assert_eq!(r.eject_on_disk(), Some(EjectReason::CancelledAtPlotter));
    // The Eject mark on disk at each write of the second job.
    let seen = Arc::new(Mutex::new(Vec::new()));
    {
        let (seen, dir, machine) = (
            Arc::clone(&seen),
            r.config.path().to_path_buf(),
            r.machine.clone(),
        );
        r.finder.on_write(PORT, move |_| {
            let m = Machines::read(&dir).unwrap();
            seen.lock().unwrap().push(m.get(&machine).unwrap().eject);
        });
    }
    r.s.execute("jobs.start", json!({ "id": id.0 }), Origin::User)
        .unwrap();
    assert_eq!(
        r.s.jobs.wait_finished(id).unwrap().state,
        JobState::CancelledAtPlotter
    );
    assert_eq!(r.finder.opens().len(), 2, "the job was sent");
    assert_eq!(
        seen.lock().unwrap().first(),
        Some(&None),
        "the person pressed Eject: cleared before the first byte"
    );
    assert!(!r.marked_on_disk());
}

#[test]
fn an_agent_confirms_eject_only_when_allowed() {
    let mut r = rig();
    let dir = r.config.path().to_path_buf();
    let mut all = Machines::read(&dir).unwrap();
    all.set_marks(
        &dir,
        &r.machine,
        false,
        Some(EjectReason::CancelledAtPlotter),
    )
    .unwrap();
    let id = r.send(Origin::User);
    assert_eq!(r.waiting(id).hand_actions[0], EJECT_FIRST);
    // "Allow agents to start jobs" is off: refused, the mark stays.
    let e =
        r.s.execute("jobs.start", json!({ "id": id.0 }), Origin::Agent)
            .unwrap_err();
    assert_eq!(e, CommandError::Refused(AGENT_START_REFUSAL.into()));
    assert_eq!(r.eject_on_disk(), Some(EjectReason::CancelledAtPlotter));
    assert!(r.finder.opens().is_empty());
    // On: the agent confirms it.
    Preferences {
        allow_agent_cuts: true,
        ..Preferences::default()
    }
    .save(&dir)
    .unwrap();
    r.s.execute("jobs.start", json!({ "id": id.0 }), Origin::Agent)
        .unwrap();
    assert_eq!(r.s.jobs.wait_finished(id).unwrap().state, JobState::Done);
    assert_eq!(r.eject_on_disk(), None);
    // A power-cycle mark: the check is blocked, and jobs.start never
    // clears it.
    let mut all = Machines::read(&dir).unwrap();
    all.mark_needs_reset(&dir, &r.machine).unwrap();
    let opens = r.finder.opens().len();
    let id = r.send(Origin::User);
    assert_eq!(r.waiting(id).blocked.as_deref(), Some(NEEDS_RESET));
    let _ =
        r.s.execute("jobs.start", json!({ "id": id.0 }), Origin::Agent);
    let end = r.s.jobs.wait_finished(id).unwrap().state;
    assert_eq!(failed(&end), NEEDS_RESET);
    assert!(r.marked_on_disk(), "the power cycle stays");
    assert_eq!(r.finder.opens().len(), opens);
}

#[test]
fn end_not_seen_survives_a_restart() {
    let mut r = rig();
    r.finder.send_only(PORT);
    let id = r.send(Origin::User);
    assert_eq!(r.start_and_finish(id), JobState::Done);
    assert_eq!(r.eject_on_disk(), Some(EjectReason::EndNotSeen));
    // A new session on the same config dir: nothing in memory.
    let profiles = ProfileStore::load(r.config.path()).unwrap();
    let mut s = Session::with_finder(
        profiles,
        Preferences::default(),
        false,
        r.config.path().to_path_buf(),
        Arc::clone(&r.finder) as Arc<dyn Finder>,
    );
    run(&mut s, "job.set_plotter", json!({ "id": CAMEO2 }));
    run(
        &mut s,
        "object.import_svg",
        json!({ "svg": SQUARE, "name": "square" }),
    );
    let old = std::mem::replace(&mut r.s, s);
    drop(old);
    let id = r.send(Origin::User);
    let check = r.waiting(id);
    assert_eq!(check.hand_actions[0], END_NOT_SEEN, "{check:?}");
    assert!(!END_NOT_SEEN.contains('\u{2014}'));
    r.s.jobs.cancel(id);
    assert_eq!(r.eject_on_disk(), Some(EjectReason::EndNotSeen));
}

#[test]
fn a_second_step_after_an_unseen_end_asks_and_marks_again() {
    // Step 1 ends unseen: the plotter never answers after H, until the
    // watch gives up. Step 2 then finds it ready.
    let mut script = vec![FakeEvent::status("0")];
    script.extend((0..flatcraft_device::driver::END_SILENT).map(|_| FakeEvent::NoReply));
    script.extend(["0", "0"].map(FakeEvent::status));
    let mut r = rig_with(Setup {
        plotters: vec![(plotter(PORT, Some(SERIAL)), script)],
        ..Setup::default()
    });
    r.s.set_usb_sleep(Arc::new(|_| {}));
    two_steps(&mut r);
    let steps = run(&mut r.s, "steps.list", json!({}));
    let second = steps["steps"][1]["id"].as_u64().unwrap();
    run(
        &mut r.s,
        "steps.set",
        json!({ "id": second, "pause_before": false }),
    );
    let id = r.send(Origin::User);
    // Step 2's first job write sees the reset mark on disk, and no Eject
    // mark: the go cleared the job's own "end not seen".
    let seen = Arc::new(Mutex::new(None::<(bool, Option<EjectReason>)>));
    {
        let (seen, dir, machine) = (
            Arc::clone(&seen),
            r.config.path().to_path_buf(),
            r.machine.clone(),
        );
        let questions = std::sync::atomic::AtomicUsize::new(0);
        r.finder.on_write(PORT, move |bytes| {
            if bytes == ESC_ENQ {
                questions.fetch_add(1, Ordering::SeqCst);
            } else if questions.load(Ordering::SeqCst) > 1 {
                let m = Machines::read(&dir).unwrap();
                let mut seen = seen.lock().unwrap();
                let m = m.get(&machine).unwrap();
                seen.get_or_insert((m.needs_reset, m.eject));
            }
        });
    }
    r.waiting(id);
    r.s.jobs.start(id, Origin::User, false).unwrap();
    let check = loop {
        match r.s.jobs.wait_settled(id).unwrap().state {
            JobState::Waiting(c) if c.step_index == 1 => break c,
            s if s.is_active() => std::thread::yield_now(),
            s => panic!("did not wait for step 2: {s:?}"),
        }
    };
    assert_eq!(check.hand_actions, [END_NOT_SEEN], "{check:?}");
    r.s.jobs.start(id, Origin::User, false).unwrap();
    assert_eq!(r.s.jobs.wait_finished(id).unwrap().state, JobState::Done);
    assert_eq!(
        *seen.lock().unwrap(),
        Some((true, None)),
        "step 2 was sent marked, its Eject mark confirmed"
    );
    assert!(!r.marked_on_disk());
}

#[test]
fn an_eject_mark_of_another_machine_is_asked_too() {
    let mut r = rig_with(Setup {
        before_session: second_machine(None),
        ..Setup::default()
    });
    let other = r.other();
    let dir = r.config.path().to_path_buf();
    let mut all = Machines::read(&dir).unwrap();
    all.set_marks(
        &dir,
        &r.machine,
        false,
        Some(EjectReason::CancelledAtPlotter),
    )
    .unwrap();
    let id = r.send_to(&other);
    let check = r.waiting(id);
    assert_eq!(check.hand_actions[0], EJECT_FIRST, "{check:?}");
    assert_eq!(check.blocked, None);
    r.s.jobs.start(id, Origin::User, false).unwrap();
    assert_eq!(r.s.jobs.wait_finished(id).unwrap().state, JobState::Done);
    assert_eq!(r.eject_on_disk(), None, "A's mark is confirmed too");
}

#[test]
fn not_ready_texts_say_busy_and_paused() {
    use flatcraft_device::driver::{NOT_READY_BUSY, NOT_READY_PAUSED};
    for (answer, text) in [("1", NOT_READY_BUSY), ("3", NOT_READY_PAUSED)] {
        let mut r = rig_with(Setup {
            plotters: vec![(
                plotter(PORT, Some(SERIAL)),
                (0..40).map(|_| FakeEvent::status(answer)).collect(),
            )],
            ..Setup::default()
        });
        r.s.set_usb_sleep(Arc::new(|_| {}));
        let id = r.send(Origin::User);
        let end = r.start_and_finish(id);
        assert!(failed(&end).contains(text), "{answer}: {}", failed(&end));
        assert!(!r.marked_on_disk(), "{answer}: nothing of the job went out");
    }
}

#[test]
fn a_second_job_for_the_machine_waits_while_the_watch_runs() {
    let mut r = rig_with(Setup {
        plotters: vec![(
            plotter(PORT, Some(SERIAL)),
            ["0", "1", "0", "0", "0"].map(FakeEvent::status).to_vec(),
        )],
        ..Setup::default()
    });
    r.s.set_usb_sleep(Arc::new(|_| {}));
    let (inside, go) = hold_writes(&r);
    let first = r.send(Origin::User);
    r.waiting(first);
    r.s.jobs.start(first, Origin::User, false).unwrap();
    // The pre-send question and the job write go.
    assert_eq!(inside.recv().unwrap(), ESC_ENQ);
    go.send(()).unwrap();
    assert_ne!(inside.recv().unwrap(), ESC_ENQ);
    go.send(()).unwrap();
    // Held in the watch.
    assert_eq!(inside.recv().unwrap(), ESC_ENQ);
    assert_eq!(running(&r, first).0, JobPhase::Cutting);
    let writes = r.finder.log(PORT).unwrap().writes().len();
    let second = r.send(Origin::User);
    std::thread::sleep(std::time::Duration::from_millis(100));
    assert_eq!(r.s.jobs.get(second).unwrap().state, JobState::Queued);
    assert_eq!(r.finder.opens().len(), 1, "no second open");
    assert_eq!(
        r.finder.log(PORT).unwrap().writes().len(),
        writes,
        "nothing of the second job"
    );
    // "1", then "0": the first job is done, then the second one reaches
    // its start check.
    go.send(()).unwrap();
    assert_eq!(inside.recv().unwrap(), ESC_ENQ);
    drop(go);
    drop(inside);
    assert_eq!(r.s.jobs.wait_finished(first).unwrap().state, JobState::Done);
    assert!(matches!(
        r.s.jobs.wait_settled(second).unwrap().state,
        JobState::Waiting(_)
    ));
    r.s.jobs.cancel(second);
}

#[test]
fn an_eject_that_cannot_be_cleared_fails_the_job_before_any_byte() {
    let mut r = rig();
    let dir = r.config.path().to_path_buf();
    let mut all = Machines::read(&dir).unwrap();
    all.set_marks(
        &dir,
        &r.machine,
        false,
        Some(EjectReason::StoppedBeforeHome),
    )
    .unwrap();
    let id = r.send(Origin::User);
    assert_eq!(r.waiting(id).hand_actions[0], EJECT_FIRST);
    // Another process sends to the machine now: the mark is its job's.
    let _held = hold_sending_lock(&dir, &r.machine);
    r.s.jobs.start(id, Origin::User, false).unwrap();
    let end = r.s.jobs.wait_finished(id).unwrap();
    assert_eq!(failed(&end.state), SENDING_ELSEWHERE);
    assert_eq!(end.steps[0].1, StepState::Pending, "nothing was sent");
    assert!(r.finder.opens().is_empty());
    assert_eq!(r.eject_on_disk(), Some(EjectReason::StoppedBeforeHome));
}

/// `jobs.get` of `id` as an agent reads it.
fn job_as_agent(r: &mut Rig, id: JobId) -> Value {
    run(&mut r.s, "jobs.get", json!({ "id": id.0 }))
}

#[test]
fn agents_see_the_phase_and_never_a_job_running_at_full_progress_without_it() {
    let mut r = rig_with(Setup {
        plotters: vec![(
            plotter(PORT, Some(SERIAL)),
            ["0", "1", "3", "1", "0"].map(FakeEvent::status).to_vec(),
        )],
        ..Setup::default()
    });
    r.s.set_usb_sleep(Arc::new(|_| {}));
    let (inside, go) = hold_writes(&r);
    let id = r.send(Origin::User);
    r.waiting(id);
    r.s.jobs.start(id, Origin::User, false).unwrap();
    // The pre-send question, then the job write: sending.
    assert_eq!(inside.recv().unwrap(), ESC_ENQ);
    go.send(()).unwrap();
    assert_ne!(inside.recv().unwrap(), ESC_ENQ);
    let j = job_as_agent(&mut r, id);
    assert_eq!(
        (&j["state"], &j["phase"]),
        (&json!("running"), &json!("sending"))
    );
    go.send(()).unwrap();
    // The watch: the plotter has it all and cuts.
    assert_eq!(inside.recv().unwrap(), ESC_ENQ);
    let j = job_as_agent(&mut r, id);
    assert_eq!(j["state"], "running");
    assert_eq!(j["phase"], "cutting");
    assert_eq!(j["progress"], 1.0);
    assert!(j["left_s"].as_f64().is_some(), "{j}");
    let list = run(&mut r.s, "jobs.list", json!({}));
    assert_eq!(list["queue"][0]["phase"], "cutting", "{list}");
    // The job's own mark is no Eject for agents while it runs.
    assert_eq!(listed(&mut r)["eject"], Value::Null);
    go.send(()).unwrap();
    // "1", then "3": paused on the touchscreen.
    assert_eq!(inside.recv().unwrap(), ESC_ENQ);
    go.send(()).unwrap();
    assert_eq!(inside.recv().unwrap(), ESC_ENQ);
    assert_eq!(job_as_agent(&mut r, id)["phase"], "paused_on_plotter");
    let list = run(&mut r.s, "jobs.list", json!({}));
    assert_eq!(list["queue"][0]["phase"], "paused_on_plotter", "{list}");
    // "1": resumed there, cutting again.
    go.send(()).unwrap();
    assert_eq!(inside.recv().unwrap(), ESC_ENQ);
    assert_eq!(job_as_agent(&mut r, id)["phase"], "cutting");
    drop(go);
    assert_eq!(r.s.jobs.wait_finished(id).unwrap().state, JobState::Done);
    // An ended job has no phase.
    assert!(job_as_agent(&mut r, id).get("phase").is_none());
}

#[test]
fn an_eject_mark_of_a_job_sent_elsewhere_is_no_eject_for_agents() {
    let mut r = rig();
    let dir = r.config.path().to_path_buf();
    // Another process's job is in its watch: only "end not seen" on disk.
    let mut all = Machines::read(&dir).unwrap();
    all.set_marks(&dir, &r.machine, false, Some(EjectReason::EndNotSeen))
        .unwrap();
    let other = hold_sending_lock(&dir, &r.machine);
    let m = listed(&mut r);
    assert_eq!(
        m["plotter"],
        flatcraft_engine::commands::machines::SENDING_ELSEWHERE_WORD,
        "{m}"
    );
    assert_eq!(m["eject"], Value::Null, "{m}");
    assert_eq!(m["needs_reset"], false);
    assert_eq!(m["ready"], false);
    // That job ended and left the mark: an Eject to ask for.
    drop(other);
    let m = listed(&mut r);
    assert_eq!(m["plotter"], Value::Null, "{m}");
    assert_eq!(m["eject"], "end_not_seen");
    assert_eq!(m["ready"], false);
}

#[test]
fn agents_see_a_cancel_and_the_eject_mark() {
    let mut r = rig_with(Setup {
        plotters: vec![(
            plotter(PORT, Some(SERIAL)),
            ["0", "1", "3", "4", "0"].map(FakeEvent::status).to_vec(),
        )],
        ..Setup::default()
    });
    r.s.set_usb_sleep(Arc::new(|_| {}));
    assert_eq!(listed(&mut r)["eject"], Value::Null);
    let id = r.send(Origin::User);
    assert_eq!(r.start_and_finish(id), JobState::CancelledAtPlotter);
    assert_eq!(job_as_agent(&mut r, id)["state"], "cancelled_at_plotter");
    r.s.devices.lock().unwrap().expire_listing();
    let m = listed(&mut r);
    assert_eq!(m["eject"], "cancelled_at_plotter", "{m}");
    assert_eq!(m["needs_reset"], false);
    assert_eq!(m["connected"], true);
    assert_eq!(m["ready"], false);
    // The other machines get null.
    let all = run(&mut r.s, "machines.list", json!({}));
    let file = all["machines"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["kind"] == "file")
        .unwrap();
    assert!(file["eject"].is_null(), "{file}");
    // Every reason by its name.
    let dir = r.config.path().to_path_buf();
    for (reason, name) in [
        (EjectReason::EndNotSeen, "end_not_seen"),
        (EjectReason::StoppedBeforeHome, "stopped_before_home"),
    ] {
        let mut all = Machines::read(&dir).unwrap();
        all.set_marks(&dir, &r.machine, false, Some(reason))
            .unwrap();
        assert_eq!(listed(&mut r)["eject"], name);
    }
}

/// Pins the outcome of a stop in step 1's watch: the job ends stopped and
/// not one byte of step 2 reaches the plotter. It does not tell which
/// check ends the job; `a_stop_as_step_one_ends_confirmed_does_not_start_step_two`
/// pins the check before a step starts.
#[test]
fn a_stop_in_the_watch_of_step_one_sends_nothing_of_step_two() {
    let mut r = rig_with(Setup {
        plotters: vec![(
            plotter(PORT, Some(SERIAL)),
            ["0", "1", "1", "0", "0", "0"]
                .map(FakeEvent::status)
                .to_vec(),
        )],
        ..Setup::default()
    });
    r.s.set_usb_sleep(Arc::new(|_| {}));
    two_steps(&mut r);
    let (inside, go) = hold_writes(&r);
    let id = r.send(Origin::User);
    r.waiting(id);
    r.s.jobs.start(id, Origin::User, false).unwrap();
    // The pre-send question, then step 1's write.
    assert_eq!(inside.recv().unwrap(), ESC_ENQ);
    go.send(()).unwrap();
    assert_ne!(inside.recv().unwrap(), ESC_ENQ);
    go.send(()).unwrap();
    // The first question after H: step 1 is in its watch. Stop now.
    assert_eq!(inside.recv().unwrap(), ESC_ENQ);
    assert_eq!(running(&r, id).0, JobPhase::Cutting);
    r.s.jobs.stop(id);
    drop(go);
    assert_eq!(r.s.jobs.wait_finished(id).unwrap().state, JobState::Stopped);
    let view = r.s.jobs.get(id).unwrap();
    assert_eq!(view.steps[0].1, StepState::Done, "step 1 went out whole");
    assert_eq!(view.steps[1].1, StepState::Pending, "step 2 never started");
    assert_eq!(r.finder.opens().len(), 1, "no second open");
    // The pre-send question, step 1 and the one watch question in hand:
    // nothing of step 2.
    let want = [ESC_ENQ, &r.step_bytes(id, 0), ESC_ENQ].concat();
    assert_eq!(r.written(), want);
}

#[test]
fn a_stop_as_step_one_ends_confirmed_does_not_start_step_two() {
    // Step 2 starts by itself: its pause is off and it asks nothing.
    let mut r = rig_with(Setup {
        plotters: vec![(
            plotter(PORT, Some(SERIAL)),
            ["0", "0", "0", "0"].map(FakeEvent::status).to_vec(),
        )],
        ..Setup::default()
    });
    r.s.set_usb_sleep(Arc::new(|_| {}));
    two_steps(&mut r);
    let steps = run(&mut r.s, "steps.list", json!({}));
    let second = steps["steps"][1]["id"].as_u64().unwrap();
    run(
        &mut r.s,
        "steps.set",
        json!({ "id": second, "pause_before": false }),
    );
    // Without a stop, the job runs both steps with one check.
    let id = r.send(Origin::User);
    r.waiting(id);
    r.s.jobs.start(id, Origin::User, false).unwrap();
    loop {
        match r.s.jobs.wait_settled(id).unwrap().state {
            JobState::Waiting(c) if c.step_index > 0 => {
                panic!("waited at step {}", c.step_index + 1)
            }
            s if s.is_active() => std::thread::yield_now(),
            s => {
                assert_eq!(s, JobState::Done);
                break;
            }
        }
    }
    // The stop comes while the plotter answers step 1's watch with "0":
    // step 1 ends confirmed, and the stop ends the job before step 2.
    let (inside, go) = hold_writes(&r);
    let id = r.send(Origin::User);
    r.waiting(id);
    r.s.jobs.start(id, Origin::User, false).unwrap();
    assert_eq!(inside.recv().unwrap(), ESC_ENQ);
    go.send(()).unwrap();
    assert_ne!(inside.recv().unwrap(), ESC_ENQ);
    go.send(()).unwrap();
    assert_eq!(inside.recv().unwrap(), ESC_ENQ);
    r.s.jobs.stop(id);
    drop(go);
    assert_eq!(r.s.jobs.wait_finished(id).unwrap().state, JobState::Stopped);
    let view = r.s.jobs.get(id).unwrap();
    assert_eq!(view.steps[0].1, StepState::Done, "step 1 ended confirmed");
    assert_eq!(view.steps[1].1, StepState::Pending, "step 2 never started");
    assert_eq!(r.finder.opens().len(), 2, "one open per job");
    // The bytes of this job's link: nothing of step 2.
    let want = [ESC_ENQ, &r.step_bytes(id, 0), ESC_ENQ].concat();
    assert_eq!(r.written(), want);
    assert!(!r.marked_on_disk());
}

/// The user preset "fc20" (a Cameo 2 with FC20) in `<config>/plotters`.
fn fc20(config: &std::path::Path) {
    let plotters = config.join("plotters");
    std::fs::create_dir_all(&plotters).unwrap();
    std::fs::write(
        plotters.join("fc20.toml"),
        "id = \"fc20\"\nname = \"Cameo 2 FC20\"\ninherits = \"silhouette-cameo-2\"\nknife_compensation = { Firmware = { fc = 20 } }\n",
    )
    .unwrap();
}

#[test]
fn the_preset_changes_only_while_the_machine_is_idle_and_unmarked() {
    let mut r = rig_with(Setup {
        before_session: Box::new(fc20),
        ..Setup::default()
    });
    let file = r.config.path().join("machines.toml");
    let on_disk = |r: &Rig| {
        Machines::read(r.config.path())
            .unwrap()
            .get(&r.machine)
            .unwrap()
            .profile_id
            .clone()
    };
    // Idle: the change is saved, and the material data counts again.
    let revision = r.s.materials.revision;
    assert_eq!(r.s.set_machine_preset(&r.machine, "fc20"), Ok(()));
    assert_eq!(on_disk(&r), "fc20");
    assert_eq!(r.s.machines.get(&r.machine).unwrap().profile_id, "fc20");
    assert!(r.s.materials.revision > revision);
    // The same preset again writes nothing.
    let bytes = std::fs::read(&file).unwrap();
    let mtime = std::fs::metadata(&file).unwrap().modified().unwrap();
    assert_eq!(r.s.set_machine_preset(&r.machine, "fc20"), Ok(()));
    assert_eq!(std::fs::read(&file).unwrap(), bytes);
    assert_eq!(std::fs::metadata(&file).unwrap().modified().unwrap(), mtime);
    // Not this model's.
    assert_eq!(
        r.s.set_machine_preset(&r.machine, "file-output-gpgl-cameo2"),
        Err(PRESET_NOT_OFFERED.to_string())
    );
    assert_eq!(
        r.s.set_machine_preset(&r.machine, "nope"),
        Err(PRESET_NOT_OFFERED.to_string())
    );
    assert_eq!(on_disk(&r), "fc20");
    // Back, then a job waits at its start check: busy.
    assert_eq!(r.s.set_machine_preset(&r.machine, CAMEO2), Ok(()));
    let id = r.send(Origin::User);
    r.waiting(id);
    assert_eq!(
        r.s.set_machine_preset(&r.machine, "fc20"),
        Err(PRESET_BUSY.to_string())
    );
    assert_eq!(on_disk(&r), CAMEO2);
    r.s.jobs.cancel(id);
    r.s.jobs.wait_finished(id).unwrap();
    assert_eq!(r.s.set_machine_preset(&r.machine, "fc20"), Ok(()));
    assert_eq!(on_disk(&r), "fc20");

    // Marked: refused, the file keeps the old preset.
    let mut r = rig_with(Setup {
        marked: true,
        before_session: Box::new(fc20),
        ..Setup::default()
    });
    assert_eq!(
        r.s.set_machine_preset(&r.machine, "fc20"),
        Err(PRESET_MARKED.to_string())
    );
    assert_eq!(on_disk(&r), CAMEO2);
    assert_eq!(r.s.machines.get(&r.machine).unwrap().profile_id, CAMEO2);
}

#[test]
fn a_document_on_the_system_preset_cuts_with_the_machines_copy() {
    let mut r = rig_with(Setup {
        preset: "fc20",
        before_session: Box::new(fc20),
        ..Setup::default()
    });
    run(&mut r.s, "job.set_plotter", json!({ "id": CAMEO2 }));
    let id = r.send(Origin::User);
    let bytes = r.frozen_bytes(id);
    assert!(contains(&bytes, b"FC20\x03"));
    assert!(!contains(&bytes, b"FC18\x03"));
    assert_eq!(r.s.jobs.get(id).unwrap().machine, r.machine);
    // Finding the machine does not change the document's preset.
    assert_eq!(r.s.doc().document.job.plotter_id, CAMEO2);
}

/// The plotter preset of the rig's machine in `machines.toml`.
fn preset_on_disk(r: &Rig) -> String {
    Machines::read(r.config.path())
        .unwrap()
        .get(&r.machine)
        .unwrap()
        .profile_id
        .clone()
}

/// `change` applied to `machines.toml` as another FlatCraft would write it,
/// behind this session's back.
fn written_elsewhere(r: &Rig, change: impl FnOnce(&mut flatcraft_engine::machines::Machine)) {
    let mut m = Machines::read(r.config.path()).unwrap();
    change(m.list.iter_mut().find(|x| x.id == r.machine).unwrap());
    m.save(r.config.path()).unwrap();
}

#[test]
fn the_same_preset_again_is_ok_and_writes_nothing_even_while_busy() {
    let mut r = rig_with(Setup {
        before_session: Box::new(fc20),
        ..Setup::default()
    });
    let id = r.send(Origin::User);
    r.waiting(id);
    let file = r.config.path().join("machines.toml");
    let bytes = std::fs::read(&file).unwrap();
    let mtime = std::fs::metadata(&file).unwrap().modified().unwrap();
    let revision = r.s.materials.revision;
    // Nothing to change comes before the busy check: the job keeps its
    // preset either way.
    assert_eq!(r.s.set_machine_preset(&r.machine, CAMEO2), Ok(()));
    assert_eq!(std::fs::read(&file).unwrap(), bytes);
    assert_eq!(std::fs::metadata(&file).unwrap().modified().unwrap(), mtime);
    assert_eq!(r.s.materials.revision, revision);
    r.s.jobs.cancel(id);
    r.s.jobs.wait_finished(id).unwrap();
}

#[test]
fn busy_and_marked_together_says_busy_first() {
    let mut r = rig_with(Setup {
        before_session: Box::new(fc20),
        ..Setup::default()
    });
    let id = r.send(Origin::User);
    r.waiting(id);
    written_elsewhere(&r, |m| m.needs_reset = true);
    r.s.machines
        .list
        .iter_mut()
        .find(|m| m.id == r.machine)
        .unwrap()
        .needs_reset = true;
    assert_eq!(
        r.s.set_machine_preset(&r.machine, "fc20"),
        Err(PRESET_BUSY.to_string())
    );
    assert_eq!(preset_on_disk(&r), CAMEO2);
    r.s.jobs.cancel(id);
    r.s.jobs.wait_finished(id).unwrap();
}

#[test]
fn a_mark_saved_elsewhere_after_the_pre_check_refuses_inside_the_write() {
    let mut r = rig_with(Setup {
        before_session: Box::new(fc20),
        ..Setup::default()
    });
    // This session's copy has no mark, so only the check on the fresh
    // file inside the write can see it.
    written_elsewhere(&r, |m| m.needs_reset = true);
    assert!(!r.s.machines.get(&r.machine).unwrap().needs_reset);
    let revision = r.s.materials.revision;
    assert_eq!(
        r.s.set_machine_preset(&r.machine, "fc20"),
        Err(PRESET_MARKED.to_string())
    );
    assert_eq!(preset_on_disk(&r), CAMEO2);
    let m = r.s.machines.get(&r.machine).unwrap();
    assert_eq!(m.profile_id, CAMEO2);
    assert!(m.needs_reset, "the session took the fresh file");
    assert_eq!(r.s.materials.revision, revision);
}

#[test]
fn a_job_lock_taken_while_the_machines_file_is_locked_refuses_inside_the_write() {
    let mut r = rig_with(Setup {
        before_session: Box::new(fc20),
        ..Setup::default()
    });
    let config = r.config.path().to_path_buf();
    let machine = r.machine.clone();
    // Another FlatCraft holds the machines file: the change passes its
    // pre-check and then waits for the file. Meanwhile that FlatCraft
    // begins to send to the machine.
    let file_lock = flatcraft_engine::locks::MachinesFileLock::wait(&config).unwrap();
    let result = std::thread::scope(|scope| {
        let s = &mut r.s;
        let change = scope.spawn(|| s.set_machine_preset(&machine, "fc20"));
        // Time for the pre-check; a late thread is refused by the
        // pre-check instead, with the same answer.
        std::thread::sleep(std::time::Duration::from_millis(300));
        let sending = hold_sending_lock(&config, &machine);
        drop(file_lock);
        let result = change.join().unwrap();
        drop(sending);
        result
    });
    assert_eq!(result, Err(PRESET_BUSY.to_string()));
    assert_eq!(preset_on_disk(&r), CAMEO2);
    assert_eq!(r.s.machines.get(&r.machine).unwrap().profile_id, CAMEO2);
}

#[test]
fn a_machine_sending_elsewhere_keeps_its_preset() {
    let mut r = rig_with(Setup {
        before_session: Box::new(fc20),
        ..Setup::default()
    });
    let sending = hold_sending_lock(r.config.path(), &r.machine);
    assert_eq!(
        r.s.set_machine_preset(&r.machine, "fc20"),
        Err(PRESET_BUSY.to_string())
    );
    assert_eq!(preset_on_disk(&r), CAMEO2);
    drop(sending);
    assert_eq!(r.s.set_machine_preset(&r.machine, "fc20"), Ok(()));
    assert_eq!(preset_on_disk(&r), "fc20");
}

#[test]
fn a_preset_another_window_picked_first_still_counts_for_the_materials() {
    let mut r = rig_with(Setup {
        before_session: Box::new(fc20),
        ..Setup::default()
    });
    // Another window already picked "fc20"; this session still has the
    // Cameo 2 and asks for the same.
    written_elsewhere(&r, |m| m.profile_id = "fc20".into());
    let revision = r.s.materials.revision;
    assert_eq!(r.s.set_machine_preset(&r.machine, "fc20"), Ok(()));
    assert_eq!(r.s.machines.get(&r.machine).unwrap().profile_id, "fc20");
    assert!(r.s.materials.revision > revision);
}

/// A copy of the Cameo 2 with a wider blade offset (another knife).
fn wide(config: &std::path::Path) {
    let plotters = config.join("plotters");
    std::fs::create_dir_all(&plotters).unwrap();
    std::fs::write(
        plotters.join("wide.toml"),
        "id = \"wide\"\nname = \"Cameo 2 wide\"\ninherits = \"silhouette-cameo-2\"\nblade_offset_mm = 1.0\n",
    )
    .unwrap();
}

#[test]
fn a_one_off_send_is_narrowed_with_the_knife_of_the_machines_preset() {
    use flatcraft_engine::commands::knife_for;
    let mut r = rig_with(Setup {
        preset: "wide",
        before_session: Box::new(wide),
        ..Setup::default()
    });
    run(&mut r.s, "job.set_plotter", json!({ "id": CAMEO2 }));
    let ids = r.s.doc().document.objects.iter().map(|o| o.id).collect();
    let (copy, system) = (
        knife_for(&r.s.profiles, "wide"),
        knife_for(&r.s.profiles, CAMEO2),
    );
    assert_ne!(copy, system, "the copy cuts with another knife");
    let doc_id = r.s.doc().id();
    let click =
        flatcraft_engine::jobs::send::click(&r.s, doc_id, None, None, Some(ids), Origin::User)
            .unwrap();
    assert_eq!(click.machine().id, r.machine);
    // The knife freeze plans the job with.
    assert_eq!(click.one_off_knife(), Some(copy));
}

/// A second USB machine `name` on `preset` (serial `serial`) in the
/// machines file, before the session reads it.
fn another_machine(config: &std::path::Path, preset: &str, name: &str, serial: &str) {
    let mut m = Machines::read(config).unwrap();
    let id = m.add_with_serial(&info(preset), false, Some(serial.into()));
    m.rename(&id, name).unwrap();
    m.save(config).unwrap();
}

#[test]
fn the_window_send_takes_the_picked_machine_only_of_the_same_plotter_model() {
    let r = rig_with(Setup {
        plotters: vec![
            (plotter(PORT, Some(SERIAL)), ready()),
            (plotter("usb-2", Some("SER2")), ready()),
        ],
        before_session: Box::new(|config| {
            fc20(config);
            another_machine(config, "fc20", "Copy", "SER2");
            another_machine(config, "silhouette-cameo-4", "Four", "SER4");
        }),
        ..Setup::default()
    });
    let by_name = |name: &str| {
        r.s.machines
            .list
            .iter()
            .find(|m| m.name == name)
            .unwrap()
            .id
            .clone()
    };
    let (copy, four) = (by_name("Copy"), by_name("Four"));
    let doc_id = r.s.doc().id();
    let session = Mutex::new(r.s);
    let send = |picked: &MachineId| {
        let id = flatcraft_engine::unlocked::queue_window_send(
            &session,
            doc_id,
            CAMEO2,
            Some(&picked.0),
            None,
        )
        .unwrap();
        let runner = session.lock().unwrap().jobs.clone();
        let job = runner.wait_settled(id).unwrap();
        runner.cancel(id);
        runner.wait_finished(id).unwrap();
        job.machine
    };
    // A copy of the document's plotter model: that machine.
    assert_eq!(send(&copy), copy);
    // Another model: the document's machine instead.
    assert_eq!(send(&four), r.machine);
}

// HPGL cutters over USB (Part 6 Task 8): send-only, no Eject mark, every
// step asks READY_AT_ORIGIN.

const JINKA: &str = "jinka-xl-pro-721";

/// A Jinka (or another 0483:5750 cutter) on `PORT`, with no serial.
fn jinka() -> Found {
    Found {
        strings: Default::default(),
        vid: 0x0483,
        pid: 0x5750,
        serial: None,
        port: PORT.into(),
    }
}

/// Any read fails the job: an HPGL cutter is never read from, also when
/// its link could read (nusb with a bulk IN endpoint).
fn never_read() -> Vec<FakeEvent> {
    vec![FakeEvent::FailReadAfter {
        questions: 0,
        kind: LinkError::Gone,
    }]
}

/// A session with one machine on the Jinka XL Pro 721 and a grid of
/// squares, long enough for many writes.
fn jinka_rig() -> Rig {
    let r = rig_with(Setup {
        preset: JINKA,
        serial: None,
        plotters: vec![(jinka(), never_read())],
        svg: grid_svg(),
        ..Setup::default()
    });
    r.s.set_usb_sleep(Arc::new(|_| {}));
    r
}

impl Rig {
    fn machine_on_disk(&self) -> flatcraft_engine::machines::Machine {
        Machines::read(self.config.path())
            .unwrap()
            .get(&self.machine)
            .unwrap()
            .clone()
    }

    fn machines_toml(&self) -> String {
        std::fs::read_to_string(self.config.path().join("machines.toml")).unwrap()
    }
}

#[test]
fn an_hpgl_job_goes_to_the_jinka_without_a_probe_or_question() {
    let mut r = jinka_rig();
    // Windows-like: the finder's open may write.
    r.finder.set_open_writes(true);
    let id = r.send(Origin::User);
    let check = r.waiting(id);
    assert_eq!(check.hand_actions[0], READY_AT_ORIGIN_ROLL, "{check:?}");
    r.s.jobs.start(id, Origin::User, false).unwrap();
    let view = r.s.jobs.wait_finished(id).unwrap();
    assert_eq!(view.state, JobState::Done);
    let bytes = r.frozen_bytes(id);
    let writes = r.finder.log(PORT).unwrap().writes();
    assert_eq!(writes.concat(), bytes, "exactly the job, nothing else");
    assert!(writes.len() > 1, "{}", writes.len());
    let (last, full) = writes.split_last().unwrap();
    assert!(full.iter().all(|w| w.len() == 64), "64-byte writes");
    assert!(!last.is_empty() && last.len() <= 64);
    assert!(bytes.starts_with(b"IN;PU"), "{:?}", &bytes[..8]);
    assert_jinka_ends_behind(&bytes);
    assert!(!contains(&bytes, ESC_ENQ), "no status question");
    let entry = view.cut_log_entry.expect("in the cut log");
    let log = flatcraft_engine::cutlog::read(r.config.path());
    let logged = log.entries.iter().find(|e| e.id == entry).unwrap();
    assert_eq!(logged.end, Some(JobEnd::Done));
    let m = r.machine_on_disk();
    assert_eq!(m.mark(), None);
    assert!(!m.has_mark());
}

/// A Jinka job stops at the furthest feed it wrote, the carriage at 0
/// (hpgl.md section 5, "The end of a job on a roll").
fn assert_jinka_ends_behind(bytes: &[u8]) {
    let text = String::from_utf8_lossy(bytes);
    let (cut, end) = text.rsplit_once("PU").unwrap();
    // The feed is the first number.
    let feed = |c: &str| c.get(2..)?.split_once(',')?.0.parse::<u32>().ok();
    let far = cut.split(';').filter_map(feed).max().unwrap();
    assert!(far > 0);
    assert_eq!(end, format!("{far},0;PG;\r\n"));
}

/// Several copies of one job in the line: each ends behind its own cut.
#[test]
fn every_copy_of_a_job_in_the_line_ends_behind_its_cut() {
    let mut r = jinka_rig();
    let ids = [(); 3].map(|()| r.send(Origin::User));
    let bytes = r.frozen_bytes(ids[0]);
    assert_jinka_ends_behind(&bytes);
    for id in ids {
        assert_eq!(r.frozen_bytes(id), bytes);
        assert_eq!(r.start_and_finish(id), JobState::Done);
        // The log is that of the last connection.
        assert_eq!(r.finder.log(PORT).unwrap().writes().concat(), bytes);
    }
}

#[test]
fn a_failed_hpgl_open_sets_no_mark() {
    let mut r = jinka_rig();
    r.finder
        .fail_open(PORT, Some(LinkError::NothingSent("no port".into())));
    let id = r.send(Origin::User);
    let end = r.start_and_finish(id);
    assert!(failed(&end).contains("no port"), "{}", failed(&end));
    let m = r.machine_on_disk();
    assert!(!m.needs_reset);
    assert_eq!(m.eject, None);
    assert!(r.written().is_empty());
}

#[test]
fn a_stopped_hpgl_send_sets_the_power_cycle_mark_only() {
    let mut r = jinka_rig();
    let end = stopped_job(&mut r, |r, job| {
        let runner = Arc::clone(&r.s.jobs);
        r.finder.on_write(PORT, move |_| {
            runner.stop(JobId(job.load(Ordering::SeqCst)));
        });
    });
    assert_eq!(end, JobState::Stopped);
    assert_eq!(r.finder.log(PORT).unwrap().writes().len(), 1);
    let m = r.machine_on_disk();
    assert_eq!(m.mark(), Some(MarkKind::PowerCycle));
    assert_eq!(m.eject, None);
    let text = r.machines_toml();
    assert!(text.contains("needs_reset = true"), "{text}");
    assert!(!text.contains("eject"), "{text}");
    let listed = listed(&mut r);
    assert_eq!(listed["needs_reset"], true, "{listed}");
    assert!(listed["eject"].is_null(), "{listed}");
    // The next job is refused before any byte.
    let opens = r.finder.opens().len();
    let id = r.send(Origin::User);
    assert_eq!(failed(&r.start_and_finish(id)), NEEDS_RESET);
    assert_eq!(r.finder.opens().len(), opens);
}

#[test]
fn a_finished_hpgl_send_leaves_no_mark_on_disk() {
    let mut r = jinka_rig();
    let seen = Arc::new(Mutex::new(Vec::new()));
    {
        let (seen, dir) = (Arc::clone(&seen), r.config.path().to_path_buf());
        r.finder.on_write(PORT, move |_| {
            let text = std::fs::read_to_string(dir.join("machines.toml")).unwrap();
            seen.lock().unwrap().push(text);
        });
    }
    let id = r.send(Origin::User);
    assert_eq!(r.start_and_finish(id), JobState::Done);
    let seen = seen.lock().unwrap();
    assert!(seen.len() > 1);
    for text in seen.iter() {
        assert!(text.contains("needs_reset = true"), "{text}");
        assert!(!text.contains("eject"), "never an Eject form: {text}");
    }
    let text = r.machines_toml();
    assert!(!text.contains("needs_reset"), "{text}");
    assert!(!text.contains("eject"), "{text}");
    assert!(!r.machine_on_disk().has_mark());
    // A new session on the same config dir: nothing in memory.
    let profiles = ProfileStore::load(r.config.path()).unwrap();
    let mut s = Session::with_finder(
        profiles,
        Preferences::default(),
        false,
        r.config.path().to_path_buf(),
        Arc::clone(&r.finder) as Arc<dyn Finder>,
    );
    run(&mut s, "job.set_plotter", json!({ "id": JINKA }));
    run(
        &mut s,
        "object.import_svg",
        json!({ "svg": SQUARE, "name": "square" }),
    );
    drop(std::mem::replace(&mut r.s, s));
    let id = r.send(Origin::User);
    let check = r.waiting(id);
    assert_eq!(check.hand_actions[0], READY_AT_ORIGIN_ROLL, "{check:?}");
    assert!(!check.hand_actions.iter().any(|a| a == END_NOT_SEEN));
    r.s.jobs.cancel(id);
}

/// The ready line of a Jinka on its roll: only the first step says that
/// the origin is set again, as the steps of one job may have to fit.
fn ready_line(c: &flatcraft_engine::jobs::Check) -> &'static str {
    if c.step_index == 0 {
        READY_AT_ORIGIN_ROLL
    } else {
        READY_AT_ORIGIN
    }
}

/// The hand actions that only a USB start check adds.
fn usb_lines() -> [&'static str; 6] {
    [
        READY_AT_ORIGIN,
        READY_AT_ORIGIN_ROLL,
        END_NOT_SEEN,
        EJECT_FIRST,
        READY_HEAD_LEFT,
        READY_HEAD_LEFT_PLAIN,
    ]
}

#[test]
fn every_hpgl_step_asks_ready_at_origin() {
    let mut r = jinka_rig();
    // Windows: the finder says every link may be send-only. On an HPGL
    // cutter READY_AT_ORIGIN is still the only such line.
    r.finder.set_may_be_send_only(true);
    two_steps(&mut r);
    let steps = run(&mut r.s, "steps.list", json!({}));
    let second = steps["steps"][1]["id"].as_u64().unwrap();
    run(
        &mut r.s,
        "steps.set",
        json!({ "id": second, "pause_before": false }),
    );
    for _ in 0..2 {
        let id = r.send(Origin::User);
        assert_eq!(r.s.jobs.frozen(id).unwrap().steps.len(), 2);
        let mut checks = Vec::new();
        loop {
            match r.s.jobs.wait_settled(id).unwrap().state {
                JobState::Waiting(c) if checks.len() == c.step_index => {
                    checks.push(c);
                    r.s.jobs.start(id, Origin::User, false).unwrap();
                }
                s if s.is_active() => std::thread::yield_now(),
                s => {
                    assert_eq!(s, JobState::Done);
                    break;
                }
            }
        }
        assert_eq!(checks.len(), 2, "both steps wait: {checks:?}");
        for c in &checks {
            assert!(c.send_only, "{c:?}");
            assert_eq!(c.hand_actions[0], ready_line(c), "{c:?}");
            let usb: Vec<_> = c
                .hand_actions
                .iter()
                .filter(|a| usb_lines().contains(&a.as_str()))
                .collect();
            assert_eq!(usb, [ready_line(c)], "the only such line: {c:?}");
        }
        assert_eq!(transports(&r).eject_mark(&r.machine), None);
        assert_eq!(r.eject_on_disk(), None);
        assert!(!r.marked_on_disk());
    }
    assert!(READY_AT_ORIGIN_ROLL.starts_with(READY_AT_ORIGIN));
    assert!(!READY_AT_ORIGIN_ROLL.contains('\u{2014}'));
}

#[test]
fn an_agent_confirms_ready_at_origin_only_when_allowed() {
    let mut r = jinka_rig();
    let dir = r.config.path().to_path_buf();
    let id = r.send(Origin::User);
    assert_eq!(r.waiting(id).hand_actions[0], READY_AT_ORIGIN_ROLL);
    let e =
        r.s.execute("jobs.start", json!({ "id": id.0 }), Origin::Agent)
            .unwrap_err();
    assert_eq!(e, CommandError::Refused(AGENT_START_REFUSAL.into()));
    assert!(r.finder.opens().is_empty());
    Preferences {
        allow_agent_cuts: true,
        ..Preferences::default()
    }
    .save(&dir)
    .unwrap();
    r.s.execute("jobs.start", json!({ "id": id.0 }), Origin::Agent)
        .unwrap();
    assert_eq!(r.s.jobs.wait_finished(id).unwrap().state, JobState::Done);
    assert!(!r.written().is_empty());
}

// The byte log of an HPGL USB job (Part 6 Task 9).

#[test]
fn an_hpgl_usb_send_brackets_its_bytes_with_markers() {
    use flatcraft_device::bytelog::Dir;
    use flatcraft_engine::jobs::log::{LogRow, MarkerEdge, MarkerEnd};
    let mut r = jinka_rig();
    let id = r.send(Origin::User);
    assert_eq!(r.start_and_finish(id), JobState::Done);
    let job_bytes = r.frozen_bytes(id);
    let rows: Vec<LogRow> =
        r.s.jobs
            .with_log(|l| l.rows().map(|(_, row)| row.clone()).collect());
    let (Some(LogRow::Marker(start)), Some(LogRow::Marker(end))) = (rows.first(), rows.last())
    else {
        panic!("not bracketed by markers: {rows:?}");
    };
    assert_eq!((start.job, start.edge), (id, MarkerEdge::Start));
    // The maker and the model, as on a Cameo's markers.
    assert_eq!(start.plotter, "Jinka XL Pro 721");
    assert_eq!((end.job, end.edge), (id, MarkerEdge::End(MarkerEnd::Done)));
    let mut sent = Vec::new();
    let mut writes = Vec::new();
    for row in &rows[1..rows.len() - 1] {
        let LogRow::Bytes { job, entry, .. } = row else {
            panic!("a marker between the markers: {row:?}");
        };
        assert_eq!(*job, Some(id));
        assert_eq!(entry.dir, Dir::Out, "an HPGL cutter is never read from");
        sent.extend_from_slice(&entry.bytes);
        writes.push(entry.bytes.clone());
    }
    assert_eq!(sent, job_bytes, "the job bytes, nothing else");
    assert_eq!(writes, r.finder.log(PORT).unwrap().writes());
}

/// Ruling X3: an HPGL job over USB is logged as HPGL (the Jinka form sends
/// no speed); a Cameo job is GPGL.
#[test]
fn an_hpgl_usb_send_logs_hpgl() {
    use flatcraft_engine::cutlog::{self, CutLanguage};
    let mut r = jinka_rig();
    let id = r.send(Origin::User);
    assert_eq!(r.start_and_finish(id), JobState::Done);
    let log = cutlog::read(r.config.path());
    let e = log.entries.last().expect("in the cut log");
    assert_eq!(e.language, CutLanguage::Hpgl);
    assert_eq!(e.hpgl_speed, None);

    let mut r = rig();
    let id = r.send(Origin::User);
    assert_eq!(r.start_and_finish(id), JobState::Done);
    let log = cutlog::read(r.config.path());
    let e = log.entries.last().expect("in the cut log");
    assert_eq!(e.language, CutLanguage::Gpgl);
    assert_eq!(e.hpgl_speed, None);
}

/// The start check of a job that moved to the origin says so, once.
#[test]
fn the_check_says_that_the_job_moved() {
    use flatcraft_engine::jobs::check::STARTS_AT_ORIGIN;
    for on in [true, false] {
        let mut r = jinka_rig();
        two_steps(&mut r);
        run(&mut r.s, "job.set_start_at_origin", json!({ "on": on }));
        let id = r.send(Origin::User);
        let mut checks = Vec::new();
        loop {
            match r.s.jobs.wait_settled(id).unwrap().state {
                JobState::Waiting(c) if checks.len() == c.step_index => {
                    checks.push(c);
                    r.s.jobs.start(id, Origin::User, false).unwrap();
                }
                s if s.is_active() => std::thread::yield_now(),
                s => {
                    assert_eq!(s, JobState::Done);
                    break;
                }
            }
        }
        let says: Vec<usize> = checks
            .iter()
            .map(|c| c.info.iter().filter(|l| *l == STARTS_AT_ORIGIN).count())
            .collect();
        assert_eq!(says, [usize::from(on), 0], "{checks:?}");
        for c in &checks {
            let usb: Vec<_> = c
                .hand_actions
                .iter()
                .filter(|a| usb_lines().contains(&a.as_str()))
                .collect();
            assert_eq!(usb, [ready_line(c)], "{c:?}");
        }
    }
    assert!(!STARTS_AT_ORIGIN.contains('\u{2014}'));
}
