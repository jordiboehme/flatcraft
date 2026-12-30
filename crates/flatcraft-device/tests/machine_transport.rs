//! The transport that drives a plotter through a link: the real version of
//! the reference loop of `docs/protocol/driving.md` section 3, over the
//! scripted plotter. Nothing here sleeps.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use flatcraft_device::driver::{END_POLL, EndWatch};
use flatcraft_device::gpgl::{CheckedJob, EmittedJob};
use flatcraft_device::link::fake::{FakeEvent, FakeLog, FakePlotter};
use flatcraft_device::link::{Link, LinkError, LinkInfo};
use flatcraft_device::transport::HPGL_NOT_OVER_USB;
use flatcraft_device::transport::MachineTransport;
use flatcraft_device::transport::machine::WAIT_SLICE;
use flatcraft_device::{
    ByteLog, Checkpoint, Dir, GpglDialect, HpglPacing, HpglVariant, JobLanguage, RunControl,
    Transport, TransportError,
};

const ESC_ENQ: &[u8] = &[0x1b, 0x05];
const ETX: u8 = 0x03;

const C12_HEAD: &str = "\x1b\x04!5\x03FX10\x03FC18\x03FY1\x03FN0\x03TB50,0\x03\\0,0\x03Z6096,6096\x03L0\x03FE0,0\x03FF0,0,0\x03M200,200\x03";
const C4_HEAD: &str = "\x1b\x04TG1\x03FN0\x03TB50,0\x03\\0,0\x03Z6604,6096\x03J1\x03FX10,1\x03TJ0\x03!5,1\x03FC0,1,1\x03FE0,1\x03FF0,0,1\x03FF0,0,1\x03FX10,1\x03TJ3\x03FC18,1,1\x03L0\x03M200,200\x03";
const D: &str = "D200,600,600,600,600,200,200,200\x03";

fn checked(bytes: Vec<u8>, dialect: GpglDialect) -> CheckedJob {
    CheckedJob::check(EmittedJob {
        bytes,
        listing: vec![],
        collapsed: vec![],
        language: JobLanguage::Gpgl(dialect),
    })
    .unwrap()
}

/// A Cameo 1/2 job: the head, `n` draws and `H`.
fn c12_job(n: usize) -> CheckedJob {
    let text = format!("{C12_HEAD}{}H\x03", D.repeat(n));
    checked(text.into_bytes(), GpglDialect::Cameo12)
}

/// A Cameo 4 job: the head, `n` draws and `H`. 60 draws make three chunks.
fn c4_job(n: usize) -> CheckedJob {
    let text = format!("{C4_HEAD}{}H\x03", D.repeat(n));
    checked(text.into_bytes(), GpglDialect::Cameo4Plus)
}

/// Counts every call that reaches the link, also the ones a fake that is
/// gone refuses without recording. So "nothing more goes out" means no
/// call at all, not only no recorded byte.
///
/// Each status question is three calls: the drain read before it (R17),
/// the write of `ESC 0x05` and the read of its reply.
struct Counted {
    inner: FakePlotter,
    calls: Arc<Mutex<Vec<&'static str>>>,
}

impl Link for Counted {
    fn write(&mut self, bytes: &[u8], timeout: Duration) -> Result<(), LinkError> {
        self.calls.lock().unwrap().push("write");
        self.inner.write(bytes, timeout)
    }
    fn read(&mut self, buf: &mut [u8], timeout: Duration) -> Result<usize, LinkError> {
        self.calls.lock().unwrap().push("read");
        self.inner.read(buf, timeout)
    }
    fn info(&self) -> &LinkInfo {
        self.inner.info()
    }
}

/// A transport over the fake that never sleeps: it only adds up the waits.
struct Rig {
    transport: MachineTransport,
    log: FakeLog,
    calls: Arc<Mutex<Vec<&'static str>>>,
    slept: Arc<Mutex<Duration>>,
    /// Every single sleep, in order.
    pieces: Arc<Mutex<Vec<Duration>>>,
}

fn rig(fake: FakePlotter, log: FakeLog) -> Rig {
    let calls = Arc::new(Mutex::new(Vec::new()));
    let slept = Arc::new(Mutex::new(Duration::ZERO));
    let sum = slept.clone();
    let pieces = Arc::new(Mutex::new(Vec::new()));
    let each = pieces.clone();
    let link = Counted {
        inner: fake,
        calls: calls.clone(),
    };
    let transport = MachineTransport::with_sleeper(
        Box::new(link),
        Box::new(move |d| {
            *sum.lock().unwrap() += d;
            each.lock().unwrap().push(d);
        }),
    );
    Rig {
        transport,
        log,
        calls,
        slept,
        pieces,
    }
}

fn fake(script: Vec<FakeEvent>) -> Rig {
    let (fake, log) = FakePlotter::new(script);
    rig(fake, log)
}

/// A control that records progress and stops at one checkpoint.
#[derive(Default)]
struct Ctl {
    progress: Vec<f64>,
    checkpoints: usize,
    /// How many reports of progress there were at each "it begins".
    begun: Vec<usize>,
    /// Every change of the watch after `H`.
    watched: Vec<EndWatch>,
    /// The checkpoint (counted from 1) that answers Stop, and every later one.
    stop_at: Option<usize>,
}

impl Ctl {
    fn stop_at(n: usize) -> Self {
        Ctl {
            stop_at: Some(n),
            ..Ctl::default()
        }
    }
}

impl RunControl for Ctl {
    fn progress(&mut self, done: f64) {
        self.progress.push(done);
    }
    fn checkpoint(&mut self) -> Checkpoint {
        self.checkpoints += 1;
        match self.stop_at {
            Some(n) if self.checkpoints >= n => Checkpoint::Stop,
            _ => Checkpoint::Go,
        }
    }
    fn begins(&mut self) {
        self.begun.push(self.progress.len());
    }
    fn watching(&mut self, w: EndWatch) {
        self.watched.push(w);
    }
}

fn send(
    rig: &mut Rig,
    job: &CheckedJob,
    log: &mut ByteLog,
    ctl: &mut Ctl,
) -> Result<flatcraft_device::SendReport, TransportError> {
    rig.transport.send_job(job, "job", log, ctl)
}

fn outs(log: &ByteLog) -> Vec<Vec<u8>> {
    log.entries()
        .filter(|e| e.dir == Dir::Out)
        .map(|e| e.bytes.clone())
        .collect()
}

#[test]
fn a_ready_plotter_gets_the_job_and_home() {
    let job = c12_job(3);
    let mut r = fake(vec![FakeEvent::status("0"), FakeEvent::status("0")]);
    let report = send(&mut r, &job, &mut ByteLog::new(), &mut Ctl::default()).unwrap();
    let writes = r.log.writes();
    assert_eq!(
        writes.first().unwrap(),
        ESC_ENQ,
        "the status check comes first"
    );
    assert_eq!(
        writes.last().unwrap(),
        ESC_ENQ,
        "the end wait asks once more"
    );
    let job_bytes: Vec<u8> = writes[1..writes.len() - 1].concat();
    assert_eq!(job_bytes, job.bytes);
    assert!(job_bytes.ends_with(b"H\x03"));
    assert_eq!(report.bytes_sent, job.bytes.len());
    assert!(report.end_confirmed);
    assert!(report.files.is_empty());
}

#[test]
fn progress_reaches_one() {
    let job = c4_job(60);
    let mut r = fake(vec![FakeEvent::status("0"); 4]);
    let mut ctl = Ctl::default();
    send(&mut r, &job, &mut ByteLog::new(), &mut ctl).unwrap();
    assert_eq!(ctl.progress.len(), 3, "one report per job write");
    assert!(ctl.progress.windows(2).all(|w| w[0] < w[1]));
    assert_eq!(*ctl.progress.last().unwrap(), 1.0);
}

/// Once, before the first bytes, and never for a job that sends none.
#[test]
fn the_control_hears_that_the_job_begins() {
    let mut r = fake(vec![FakeEvent::status("0"); 4]);
    let mut ctl = Ctl::default();
    send(&mut r, &c4_job(60), &mut ByteLog::new(), &mut ctl).unwrap();
    assert_eq!((ctl.begun, ctl.progress.len()), (vec![0], 3));

    let mut r = fake(vec![FakeEvent::status("2")]);
    let mut ctl = Ctl::default();
    send(&mut r, &c4_job(60), &mut ByteLog::new(), &mut ctl).unwrap_err();
    assert!(ctl.begun.is_empty());
}

#[test]
fn stop_at_a_checkpoint_sends_nothing_more() {
    // Cameo 4, three chunks. Steps: AskStatus, Write, AskStatus, Write, ...
    // The first three checkpoints go: the status check, the first chunk and
    // the ready question after it. The fourth stops before the second chunk.
    let job = c4_job(60);
    let mut r = fake(vec![FakeEvent::status("0"), FakeEvent::status("0")]);
    let mut ctl = Ctl::stop_at(4);
    let e = send(&mut r, &job, &mut ByteLog::new(), &mut ctl).unwrap_err();
    assert_eq!(e, TransportError::Stopped);
    let writes = r.log.writes();
    assert_eq!(writes.len(), 3, "{writes:?}");
    assert_eq!(writes[0], ESC_ENQ);
    assert_eq!(writes[2], ESC_ENQ);
    assert!(!r.log.written().ends_with(b"H\x03"));
    assert_eq!(
        *r.calls.lock().unwrap(),
        ["read", "write", "read", "write", "read", "write", "read"],
        "no call reaches the link after the stop"
    );
    assert_eq!(ctl.checkpoints, 4, "no checkpoint after the stop");
}

#[test]
fn no_media_is_refused_without_reset() {
    let mut r = fake(vec![FakeEvent::status("2")]);
    let e = send(
        &mut r,
        &c12_job(3),
        &mut ByteLog::new(),
        &mut Ctl::default(),
    )
    .unwrap_err();
    assert_eq!(e, TransportError::Refused("Load the material.".into()));
    assert_eq!(r.log.writes(), vec![ESC_ENQ.to_vec()]);
}

#[test]
fn a_plotter_that_is_not_ready_is_refused() {
    // Contract version 2: a Cameo12 answering 1 (busy) or 3 (paused) gets its
    // own text, anything else the head-parked text.
    for (status, want) in [
        (
            "4",
            "The plotter is not ready. Check that the head is parked on the left.",
        ),
        ("1", "The plotter is still busy with a job."),
        (
            "3",
            "The plotter is paused. Go on or cancel on its touchscreen first.",
        ),
    ] {
        let mut r = fake(vec![FakeEvent::status(status)]);
        let e = send(
            &mut r,
            &c12_job(3),
            &mut ByteLog::new(),
            &mut Ctl::default(),
        )
        .unwrap_err();
        let TransportError::Refused(text) = &e else {
            panic!("{e:?}");
        };
        assert_eq!(text, want, "{status}");
        assert_eq!(r.log.writes(), vec![ESC_ENQ.to_vec()]);
    }
}

#[test]
fn a_plotter_that_does_not_answer_is_refused() {
    let mut r = fake(vec![FakeEvent::NoReply]);
    let e = send(
        &mut r,
        &c12_job(3),
        &mut ByteLog::new(),
        &mut Ctl::default(),
    )
    .unwrap_err();
    let TransportError::Refused(text) = &e else {
        panic!("{e:?}");
    };
    assert!(text.starts_with("The plotter did not answer"), "{text}");
    assert!(!text.contains('\u{2014}'));
    assert_eq!(r.log.writes(), vec![ESC_ENQ.to_vec()]);
}

#[test]
fn a_partial_write_needs_a_reset() {
    let job = c12_job(200);
    let (fake, log) = FakePlotter::new(vec![
        FakeEvent::status("0"),
        FakeEvent::FailWriteAfter {
            bytes: 3000,
            kind: LinkError::MaybePartial("cable".into()),
        },
    ]);
    let mut r = rig(fake.with_max_write(1024), log);
    let mut ctl = Ctl::default();
    let e = send(&mut r, &job, &mut ByteLog::new(), &mut ctl).unwrap_err();
    let TransportError::NeedsReset(_) = &e else {
        panic!("{e:?}");
    };
    let text = e.to_string();
    assert!(text.contains("turn it off and on"), "{text}");
    assert!(!text.contains('\u{2014}'));
    assert_eq!(r.log.written().len(), 3000);
    assert!(!r.log.written().ends_with(b"H\x03"));
    // The status check, then writes until the one that failed: nothing after.
    let calls = r.calls.lock().unwrap().clone();
    let writes = calls.iter().filter(|c| **c == "write").count();
    assert_eq!(calls.last(), Some(&"write"), "{calls:?}");
    assert_eq!(writes, r.log.writes().len(), "{calls:?}");
}

#[test]
fn every_write_is_in_the_byte_log() {
    let job = c4_job(60);
    let mut r = fake(vec![FakeEvent::status("0"); 4]);
    let mut log = ByteLog::new();
    send(&mut r, &job, &mut log, &mut Ctl::default()).unwrap();
    assert_eq!(outs(&log), r.log.writes());
    let ins: Vec<Vec<u8>> = log
        .entries()
        .filter(|e| e.dir == Dir::In)
        .map(|e| e.bytes.clone())
        .collect();
    assert_eq!(ins, vec![b"0\x03".to_vec(); 4], "each reply with its ETX");
}

#[test]
fn a_checkpoint_never_splits_a_command() {
    // About 1 MB of short draws. A stop comes at checkpoint 5000, in the
    // middle of the job.
    let draw = "D100,200\x03";
    let n = 1_000_000 / draw.len();
    let text = format!("\x1b\x04M100,100\x03{}H\x03", draw.repeat(n));
    let job = checked(text.into_bytes(), GpglDialect::Cameo12);
    let (fake, log) = FakePlotter::new(vec![FakeEvent::status("0")]);
    let mut r = rig(fake.with_max_write(64), log);
    let mut ctl = Ctl::stop_at(5000);
    let e = send(&mut r, &job, &mut ByteLog::new(), &mut ctl).unwrap_err();
    // Cameo 1/2, every write whole: the plotter holds part of the job, so
    // Eject, not a reset.
    assert_eq!(e, TransportError::StoppedBeforeHome);
    let writes = r.log.writes();
    assert_eq!(writes.len(), 4999);
    for w in &writes {
        assert!(w.len() <= 64);
        assert!(w == ESC_ENQ || w.last() == Some(&ETX), "{w:?}");
    }

    // The whole job goes out in whole commands too.
    let job_text = format!("\x1b\x04M100,100\x03{}H\x03", draw.repeat(n));
    let job = checked(job_text.into_bytes(), GpglDialect::Cameo12);
    let (fake, log) = FakePlotter::new(vec![FakeEvent::status("0"), FakeEvent::status("0")]);
    let mut r = rig(fake.with_max_write(64), log);
    let report = send(&mut r, &job, &mut ByteLog::new(), &mut Ctl::default()).unwrap();
    assert_eq!(report.bytes_sent, job.bytes.len());
    for w in r.log.writes() {
        assert!(w.len() <= 64);
        assert!(w == ESC_ENQ || w.last() == Some(&ETX), "{w:?}");
    }
}

#[test]
fn unplugging_mid_job_needs_a_reset() {
    let job = c12_job(200);
    let (fake, log) = FakePlotter::new(vec![
        FakeEvent::status("0"),
        FakeEvent::GoneAfter { bytes: 2000 },
    ]);
    let mut r = rig(fake.with_max_write(512), log);
    let e = send(&mut r, &job, &mut ByteLog::new(), &mut Ctl::default()).unwrap_err();
    assert!(matches!(e, TransportError::NeedsReset(_)), "{e:?}");
    assert!(
        e.to_string().starts_with("The plotter was unplugged"),
        "{e}"
    );
    let calls = r.calls.lock().unwrap().clone();
    assert_eq!(calls.last(), Some(&"write"), "{calls:?}");
    assert_eq!(r.log.written().len(), 2000);
}

#[test]
fn unplugging_from_a_write_hook_needs_a_reset() {
    // The cable is pulled while the third write goes out: that write still
    // arrives, the next one finds the plotter gone.
    let job = c12_job(200);
    let (fake, log) = FakePlotter::new(vec![FakeEvent::status("0")]);
    let pull = log.clone();
    let mut n = 0;
    let fake = fake.with_max_write(512).with_write_hook(move |_| {
        n += 1;
        if n == 3 {
            pull.unplug();
        }
    });
    let mut r = rig(fake, log);
    let e = send(&mut r, &job, &mut ByteLog::new(), &mut Ctl::default()).unwrap_err();
    assert!(matches!(e, TransportError::NeedsReset(_)), "{e:?}");
    assert_eq!(r.log.writes().len(), 3);
    assert_eq!(
        r.calls
            .lock()
            .unwrap()
            .iter()
            .filter(|c| **c == "write")
            .count(),
        4,
        "one write found the plotter gone, none came after it"
    );
}

#[test]
fn a_busy_plotter_on_the_first_write_is_refused() {
    let (fake, log) = FakePlotter::new(vec![FakeEvent::FailWriteAfter {
        bytes: 0,
        kind: LinkError::Busy(String::new()),
    }]);
    let mut r = rig(fake, log);
    let mut log = ByteLog::new();
    let e = send(&mut r, &c12_job(3), &mut log, &mut Ctl::default()).unwrap_err();
    let TransportError::Refused(text) = &e else {
        panic!("{e:?}");
    };
    assert!(
        text.starts_with("Another program is using the plotter."),
        "{text}"
    );
    assert!(r.log.writes().is_empty());
    assert_eq!(*r.calls.lock().unwrap(), ["read", "write"]);
    assert!(log.is_empty(), "nothing left, so nothing is logged");
}

#[test]
fn a_cameo4_that_never_gets_ready_needs_a_reset() {
    // Ready before the start, then "1" until the 120 s of the ready wait
    // after the first chunk are used up: 1715 questions, 1714 waits, each
    // question with its drain of 20 ms counted (R21).
    let mut script = vec![FakeEvent::status("0")];
    script.extend(std::iter::repeat_n(FakeEvent::status("1"), 1715));
    let mut r = fake(script);
    let e = send(
        &mut r,
        &c4_job(60),
        &mut ByteLog::new(),
        &mut Ctl::default(),
    )
    .unwrap_err();
    let TransportError::NeedsReset(text) = &e else {
        panic!("{e:?}");
    };
    assert!(text.contains("2 minutes"), "{text}");
    assert_eq!(*r.slept.lock().unwrap(), Duration::from_millis(1714 * 50));
    let writes = r.log.writes();
    assert_eq!(writes.len(), 1 + 1 + 1715);
    assert_eq!(writes.last().unwrap(), ESC_ENQ);
}

#[test]
fn a_cameo4_that_never_answers_needs_a_reset() {
    // No answer to any question after the first chunk: 40 questions of 3 s
    // and 39 waits, all counted, none slept for real.
    let mut r = fake(vec![FakeEvent::status("0")]);
    let e = send(
        &mut r,
        &c4_job(60),
        &mut ByteLog::new(),
        &mut Ctl::default(),
    )
    .unwrap_err();
    assert!(matches!(e, TransportError::NeedsReset(_)), "{e:?}");
    assert_eq!(
        *r.slept.lock().unwrap(),
        Duration::from_millis(39 * 50),
        "only the waits sleep"
    );
    assert_eq!(r.log.writes().len(), 1 + 1 + 40);
}

#[test]
fn stop_during_a_cameo4_ready_wait_sends_nothing_more() {
    // Not ready after the first chunk; the stop comes during the waits.
    // Checkpoints: status check, chunk 1, then one per question and wait.
    let mut script = vec![FakeEvent::status("0")];
    script.extend(std::iter::repeat_n(FakeEvent::status("1"), 10));
    let mut r = fake(script);
    let mut ctl = Ctl::stop_at(8);
    let e = send(&mut r, &c4_job(60), &mut ByteLog::new(), &mut ctl).unwrap_err();
    assert_eq!(e, TransportError::Stopped);
    // Questions at checkpoints 3, 5 and 7, waits at 4 and 6.
    let writes = r.log.writes();
    assert_eq!(writes.len(), 2 + 3, "{writes:?}");
    assert_eq!(writes.last().unwrap(), ESC_ENQ);
    assert_eq!(*r.slept.lock().unwrap(), Duration::from_millis(100));
    let calls = r.calls.lock().unwrap().clone();
    assert_eq!(calls.last(), Some(&"read"), "{calls:?}");
    assert_eq!(calls.len(), 3 + 1 + 3 * 3);
}

#[test]
fn stop_after_home_is_done_unconfirmed() {
    // Cameo 1/2 with one job write: status check, the write with H, then
    // the end wait. The stop comes at the checkpoint of the end question.
    let job = c12_job(3);
    let mut r = fake(vec![FakeEvent::status("0")]);
    let mut ctl = Ctl::stop_at(3);
    let report = send(&mut r, &job, &mut ByteLog::new(), &mut ctl).unwrap();
    assert!(!report.end_confirmed);
    assert_eq!(report.bytes_sent, job.bytes.len());
    let writes = r.log.writes();
    assert_eq!(writes.len(), 2);
    assert!(writes[1].ends_with(b"H\x03"));
    assert_eq!(*r.calls.lock().unwrap(), ["read", "write", "read", "write"]);
}

#[test]
fn a_send_only_cameo12_link_asks_nothing() {
    let job = c12_job(50);
    let (fake, log) = FakePlotter::new(vec![]);
    let mut r = rig(fake.with_can_read(false).with_max_write(512), log);
    let mut bytes = ByteLog::new();
    let report = send(&mut r, &job, &mut bytes, &mut Ctl::default()).unwrap();
    assert!(!report.end_confirmed);
    assert_eq!(report.bytes_sent, job.bytes.len());
    assert_eq!(r.log.written(), job.bytes);
    assert!(r.log.writes().iter().all(|w| w != ESC_ENQ));
    assert!(r.calls.lock().unwrap().iter().all(|c| *c == "write"));
    assert!(bytes.entries().all(|e| e.dir == Dir::Out));
}

#[test]
fn a_failed_write_is_logged_only_when_bytes_may_have_left() {
    let job = c12_job(200);
    // Cameo12 writes carry at most 256 bytes: 300 bytes in, the second
    // job write fails part way.
    let (fake, log) = FakePlotter::new(vec![
        FakeEvent::status("0"),
        FakeEvent::FailWriteAfter {
            bytes: 300,
            kind: LinkError::MaybePartial(String::new()),
        },
    ]);
    let mut r = rig(fake.with_max_write(1024), log);
    let mut bytes = ByteLog::new();
    send(&mut r, &job, &mut bytes, &mut Ctl::default()).unwrap_err();
    // The failed write may have gone out in part: it is in the log whole.
    let out = outs(&bytes);
    let arrived = r.log.writes();
    assert_eq!(out.len(), 3);
    assert_eq!(out[..2], arrived[..2]);
    assert!(out[2].starts_with(&arrived[2]) && out[2].len() > arrived[2].len());

    let (fake, log) = FakePlotter::new(vec![
        FakeEvent::status("0"),
        FakeEvent::FailWriteAfter {
            bytes: 300,
            kind: LinkError::NothingSent(String::new()),
        },
    ]);
    let mut r = rig(fake.with_max_write(1024), log);
    let mut bytes = ByteLog::new();
    let e = send(&mut r, &job, &mut bytes, &mut Ctl::default()).unwrap_err();
    assert!(
        matches!(e, TransportError::NeedsEject(_)),
        "job bytes went out before, every write whole: {e:?}"
    );
    assert_eq!(
        outs(&bytes).len(),
        2,
        "a write that sent nothing is not logged"
    );
}

#[test]
fn a_status_question_cut_off_before_the_start_needs_a_reset() {
    // The write of ESC 0x05 times out after the ESC: a lone ESC may be in
    // the plotter. That is a failed write, never "no answer" (R13).
    let (fake, log) = FakePlotter::new(vec![FakeEvent::FailWriteAfter {
        bytes: 1,
        kind: LinkError::Timeout,
    }]);
    let mut r = rig(fake, log);
    let mut bytes = ByteLog::new();
    let e = send(&mut r, &c12_job(3), &mut bytes, &mut Ctl::default()).unwrap_err();
    assert!(matches!(e, TransportError::NeedsReset(_)), "{e:?}");
    assert_eq!(
        *r.calls.lock().unwrap(),
        ["read", "write"],
        "no reply read, no retry"
    );
    assert_eq!(r.log.writes(), vec![vec![0x1b]]);
    assert_eq!(
        outs(&bytes),
        vec![ESC_ENQ.to_vec()],
        "the question may have left"
    );
}

#[test]
fn a_status_question_cut_off_between_chunks_ends_the_job() {
    let job = c4_job(60);
    // The first chunk's length, from a clean run.
    let mut clean = fake(vec![FakeEvent::status("0"); 4]);
    send(&mut clean, &job, &mut ByteLog::new(), &mut Ctl::default()).unwrap();
    let first = clean.log.writes()[1].len();

    let (fake, log) = FakePlotter::new(vec![
        FakeEvent::status("0"),
        FakeEvent::FailWriteAfter {
            bytes: 2 + first + 1,
            kind: LinkError::Timeout,
        },
    ]);
    let mut r = rig(fake, log);
    let e = send(&mut r, &job, &mut ByteLog::new(), &mut Ctl::default()).unwrap_err();
    assert!(matches!(e, TransportError::NeedsReset(_)), "{e:?}");
    assert_eq!(
        *r.calls.lock().unwrap(),
        ["read", "write", "read", "write", "read", "write"],
        "nothing after the cut-off question"
    );
    assert_eq!(r.log.writes().last().unwrap(), &vec![0x1b]);
    // The driver itself ended the job (it was told of a cut-off write, not
    // of a missing answer); the loop's guard did not have to step in.
    assert!(
        e.to_string()
            .starts_with("The status question to the plotter was cut off."),
        "{e}"
    );
}

#[test]
fn a_busy_first_job_write_is_refused_without_reset() {
    // R18: no byte of the busy write left, so nothing of the job is in the
    // plotter. The person sees the busy text alone, with no reset sentence.
    let (fake, log) = FakePlotter::new(vec![
        FakeEvent::status("0"),
        FakeEvent::FailWriteAfter {
            bytes: 2,
            kind: LinkError::Busy(String::new()),
        },
    ]);
    let mut r = rig(fake, log);
    let e = send(
        &mut r,
        &c12_job(3),
        &mut ByteLog::new(),
        &mut Ctl::default(),
    )
    .unwrap_err();
    assert_eq!(
        e,
        TransportError::Refused(LinkError::Busy(String::new()).to_string())
    );
    assert_eq!(*r.calls.lock().unwrap(), ["read", "write", "read", "write"]);
}

#[test]
fn a_late_answer_is_not_taken_for_the_next_one() {
    // R17: the answer to the first ready question comes too late. A late
    // "0" must not release the second chunk: the next question gets "1".
    let job = c4_job(60);
    let mut r = fake(vec![
        FakeEvent::status("0"),
        FakeEvent::LateStatus("0".into()),
        FakeEvent::status("1"),
        FakeEvent::status("0"),
        FakeEvent::status("0"),
        FakeEvent::status("0"),
    ]);
    let mut bytes = ByteLog::new();
    let report = send(&mut r, &job, &mut bytes, &mut Ctl::default()).unwrap();
    assert!(report.end_confirmed);
    let questions: Vec<bool> = r.log.writes().iter().map(|w| w == ESC_ENQ).collect();
    assert_eq!(
        questions,
        [true, false, true, true, true, false, true, false, true],
        "chunk 2 waits for a real ready"
    );
    assert_eq!(*r.slept.lock().unwrap(), Duration::from_millis(100));
    // The drained late answer is in the byte log as it came in.
    let ins: Vec<Vec<u8>> = bytes
        .entries()
        .filter(|e| e.dir == Dir::In)
        .map(|e| e.bytes.clone())
        .collect();
    assert_eq!(ins.len(), 6, "{ins:?}");
}

const RESET: &str = " The plotter may hold part of what was sent, so turn it off and on before you send anything else.";

/// The full text a failing job write gives, after one good job write.
fn failed_job_write(kind: LinkError) -> String {
    let job = c12_job(200);
    let (fake, log) = FakePlotter::new(vec![
        FakeEvent::status("0"),
        FakeEvent::FailWriteAfter { bytes: 1500, kind },
    ]);
    let mut r = rig(fake.with_max_write(1024), log);
    let e = send(&mut r, &job, &mut ByteLog::new(), &mut Ctl::default()).unwrap_err();
    assert!(matches!(e, TransportError::NeedsReset(_)), "{e:?}");
    e.to_string()
}

#[test]
fn the_reset_text_of_a_cut_off_question_names_no_job() {
    let (fake, log) = FakePlotter::new(vec![FakeEvent::FailWriteAfter {
        bytes: 1,
        kind: LinkError::Timeout,
    }]);
    let mut r = rig(fake, log);
    let e = send(
        &mut r,
        &c12_job(3),
        &mut ByteLog::new(),
        &mut Ctl::default(),
    )
    .unwrap_err();
    assert_eq!(
        e.to_string(),
        format!("The status question to the plotter was cut off.{RESET}")
    );
}

#[test]
fn the_reset_text_of_a_partial_write_says_it_once() {
    assert_eq!(
        failed_job_write(LinkError::MaybePartial("broken pipe".into())),
        format!("The connection to the plotter failed while sending (broken pipe).{RESET}")
    );
    assert_eq!(
        failed_job_write(LinkError::MaybePartial("Broken pipe.".into())),
        format!("The connection to the plotter failed while sending (Broken pipe).{RESET}")
    );
    assert_eq!(
        failed_job_write(LinkError::MaybePartial(String::new())),
        format!("The connection to the plotter failed while sending.{RESET}")
    );
}

#[test]
fn the_reset_text_of_an_unplugged_plotter_reads_in_order() {
    assert_eq!(
        failed_job_write(LinkError::Gone),
        format!(
            "The plotter was unplugged or switched off while FlatCraft was sending. Check the USB cable.{RESET}"
        )
    );
}

#[test]
fn the_reset_text_of_a_ready_wait_run_out_ends_once() {
    let mut script = vec![FakeEvent::status("0")];
    script.extend(std::iter::repeat_n(FakeEvent::status("1"), 1715));
    let mut r = fake(script);
    let e = send(
        &mut r,
        &c4_job(60),
        &mut ByteLog::new(),
        &mut Ctl::default(),
    )
    .unwrap_err();
    assert_eq!(
        e.to_string(),
        format!(
            "The plotter did not get ready again within 2 minutes, so FlatCraft sent nothing more.{RESET}"
        )
    );
}

#[test]
fn a_plotter_gone_before_a_ready_question_needs_a_reset() {
    // The cable is pulled during the first chunk: the drain before the
    // ready question finds the plotter gone, and nothing is written after.
    let (fake, log) = FakePlotter::new(vec![FakeEvent::status("0")]);
    let pull = log.clone();
    let mut n = 0;
    let fake = fake.with_write_hook(move |_| {
        n += 1;
        if n == 2 {
            pull.unplug();
        }
    });
    let mut r = rig(fake, log);
    let e = send(
        &mut r,
        &c4_job(60),
        &mut ByteLog::new(),
        &mut Ctl::default(),
    )
    .unwrap_err();
    assert_eq!(
        e.to_string(),
        format!(
            "The plotter was unplugged or switched off while FlatCraft was sending. Check the USB cable.{RESET}"
        )
    );
    assert_eq!(
        *r.calls.lock().unwrap(),
        ["read", "write", "read", "write", "read"]
    );
}

#[test]
fn a_plotter_that_keeps_sending_before_the_start_is_refused() {
    // R19: the drain gives up after 64 reads and the question is never
    // written; nothing left, so no reset.
    let (fake, log) = FakePlotter::new(vec![FakeEvent::FloodAfter { questions: 0 }]);
    let mut r = rig(fake, log);
    let e = send(
        &mut r,
        &c12_job(3),
        &mut ByteLog::new(),
        &mut Ctl::default(),
    )
    .unwrap_err();
    assert_eq!(
        e,
        TransportError::Refused(
            "The plotter keeps sending data, so FlatCraft cannot ask it for its status.".into()
        )
    );
    assert!(r.log.writes().is_empty());
    assert_eq!(*r.calls.lock().unwrap(), ["read"; 64]);
}

#[test]
fn a_plotter_that_keeps_sending_between_chunks_needs_a_reset() {
    let (fake, log) = FakePlotter::new(vec![
        FakeEvent::status("0"),
        FakeEvent::FloodAfter { questions: 1 },
    ]);
    let mut r = rig(fake, log);
    let e = send(
        &mut r,
        &c4_job(60),
        &mut ByteLog::new(),
        &mut Ctl::default(),
    )
    .unwrap_err();
    assert_eq!(
        e.to_string(),
        format!(
            "The plotter keeps sending data, so FlatCraft cannot ask it for its status.{RESET}"
        )
    );
    let writes = r.log.writes();
    assert_eq!(writes.len(), 2, "the status check and the first chunk only");
    let calls = r.calls.lock().unwrap().clone();
    assert_eq!(calls.len(), 3 + 1 + 64, "{calls:?}");
    assert!(calls[4..].iter().all(|c| *c == "read"));
}

#[test]
fn a_plotter_gone_before_anything_is_refused_without_reset() {
    // R20: the drain before the first question finds the plotter gone.
    // Nothing at all was written, so there is nothing to reset.
    let (fake, log) = FakePlotter::new(vec![]);
    log.unplug();
    let mut r = rig(fake, log);
    let e = send(
        &mut r,
        &c12_job(3),
        &mut ByteLog::new(),
        &mut Ctl::default(),
    )
    .unwrap_err();
    assert_eq!(
        e,
        TransportError::Refused(
            "The plotter was unplugged or switched off. Check the USB cable.".into()
        )
    );
    assert_eq!(*r.calls.lock().unwrap(), ["read"]);
    assert!(r.log.writes().is_empty());
}

#[test]
fn a_read_error_before_anything_is_refused_without_reset() {
    // R20: a drain error that is not Gone, before anything was written, is a
    // plain refusal with the link's detail. Nothing left, so no reset.
    let (fake, log) = FakePlotter::new(vec![FakeEvent::FailReadAfter {
        questions: 0,
        kind: LinkError::NothingSent("pipe error".into()),
    }]);
    let mut r = rig(fake, log);
    let e = send(
        &mut r,
        &c12_job(3),
        &mut ByteLog::new(),
        &mut Ctl::default(),
    )
    .unwrap_err();
    assert_eq!(
        e,
        TransportError::Refused("Reading from the plotter failed (pipe error).".into())
    );
    assert_eq!(*r.calls.lock().unwrap(), ["read"]);
    assert!(r.log.writes().is_empty());
}

#[test]
fn a_stop_before_any_job_byte_needs_no_reset() {
    // Before the pre-send question: nothing at all went out.
    let job = c4_job(60);
    let mut r = fake(vec![FakeEvent::status("0")]);
    let e = send(&mut r, &job, &mut ByteLog::new(), &mut Ctl::stop_at(1)).unwrap_err();
    assert_eq!(e, TransportError::StoppedNothingSent);
    assert!(r.log.writes().is_empty());
    // After the pre-send answer, before the first chunk: only the question
    // went out, whole, and it was answered.
    let mut r = fake(vec![FakeEvent::status("0")]);
    let e = send(&mut r, &job, &mut ByteLog::new(), &mut Ctl::stop_at(2)).unwrap_err();
    assert_eq!(e, TransportError::StoppedNothingSent);
    assert_eq!(r.log.writes(), vec![ESC_ENQ.to_vec()]);
    assert_eq!(e.to_string(), "The job was stopped.");
    // After the first chunk: the plotter may hold part of the job.
    let mut r = fake(vec![FakeEvent::status("0"), FakeEvent::status("0")]);
    let e = send(&mut r, &job, &mut ByteLog::new(), &mut Ctl::stop_at(3)).unwrap_err();
    assert_eq!(e, TransportError::Stopped);
}

#[test]
fn a_cancel_on_the_touchscreen_is_cancelled_at_plotter() {
    // Cameo 1/2: cutting, paused, cancelled, ready.
    let job = c12_job(3);
    let mut r = fake(
        ["0", "1", "3", "4", "0"]
            .into_iter()
            .map(FakeEvent::status)
            .collect(),
    );
    let e = send(&mut r, &job, &mut ByteLog::new(), &mut Ctl::default()).unwrap_err();
    assert_eq!(e, TransportError::CancelledAtPlotter);
    assert_eq!(e.to_string(), "The job was cancelled on the plotter.");
    // Three waits of END_POLL between the four watch questions, each slept
    // in pieces of WAIT_SLICE.
    assert_eq!(*r.slept.lock().unwrap(), END_POLL * 3);
    assert_eq!(*r.slept.lock().unwrap(), Duration::from_secs(6));
    let pieces = r.pieces.lock().unwrap().clone();
    assert!(pieces.iter().all(|p| *p <= WAIT_SLICE), "{pieces:?}");
    assert_eq!(
        pieces.len(),
        3 * (END_POLL.as_millis() / WAIT_SLICE.as_millis()) as usize
    );
}

/// The watch after `H` asks and reads like any other question: every
/// question goes into the byte log, and so does every answer.
#[test]
fn the_watch_questions_are_in_the_byte_log() {
    // Cameo 1/2: ready before the job, then cutting, paused, resumed, done.
    let job = c12_job(3);
    let script = ["0", "1", "3", "1", "0"];
    let mut r = fake(script.into_iter().map(FakeEvent::status).collect());
    let mut log = ByteLog::new();
    let report = send(&mut r, &job, &mut log, &mut Ctl::default()).unwrap();
    assert!(report.end_confirmed);
    assert_eq!(outs(&log), r.log.writes());
    let questions = outs(&log)
        .iter()
        .filter(|w| w.as_slice() == b"\x1b\x05")
        .count();
    assert_eq!(
        questions,
        script.len(),
        "the pre-send one and 4 of the watch"
    );
    let ins: Vec<Vec<u8>> = log
        .entries()
        .filter(|e| e.dir == Dir::In)
        .map(|e| e.bytes.clone())
        .collect();
    let want: Vec<Vec<u8>> = script
        .iter()
        .map(|a| format!("{a}\x03").into_bytes())
        .collect();
    assert_eq!(ins, want, "each answer with its ETX");
}

#[test]
fn the_run_control_hears_cutting_and_paused() {
    let job = c12_job(3);
    let mut r = fake(
        ["0", "1", "3", "1", "0"]
            .into_iter()
            .map(FakeEvent::status)
            .collect(),
    );
    let mut ctl = Ctl::default();
    let report = send(&mut r, &job, &mut ByteLog::new(), &mut ctl).unwrap();
    assert!(report.end_confirmed);
    assert_eq!(
        ctl.watched,
        [EndWatch::Cutting, EndWatch::Paused, EndWatch::Cutting]
    );
}

#[test]
fn a_stop_during_a_watch_wait_ends_within_a_slice() {
    // Checkpoints: the status check, the write with H, the first watch
    // question, the wait after it, then one before every later piece of
    // that wait. The 5th comes after the first piece.
    let job = c12_job(3);
    let mut script = vec![FakeEvent::status("0")];
    script.extend(std::iter::repeat_n(FakeEvent::status("1"), 5));
    let mut r = fake(script);
    let mut ctl = Ctl::stop_at(5);
    let report = send(&mut r, &job, &mut ByteLog::new(), &mut ctl).unwrap();
    assert!(!report.end_confirmed);
    assert_eq!(report.bytes_sent, job.bytes.len());
    let slept = *r.slept.lock().unwrap();
    assert_eq!(slept, WAIT_SLICE);
    assert_eq!(ctl.checkpoints, 5, "no checkpoint after the stop");
    let writes = r.log.writes();
    assert_eq!(writes.len(), 3, "no question after the stop: {writes:?}");
}

#[test]
fn a_clean_stop_on_cameo12_asks_for_eject() {
    // The stop comes at the checkpoint after the first job write.
    let job = c12_job(40);
    let (fake, log) = FakePlotter::new(vec![FakeEvent::status("0")]);
    let mut r = rig(fake.with_max_write(64), log);
    let e = send(&mut r, &job, &mut ByteLog::new(), &mut Ctl::stop_at(3)).unwrap_err();
    assert_eq!(e, TransportError::StoppedBeforeHome);
    assert_eq!(e.to_string(), "The job was stopped.");
    assert_eq!(r.log.writes().len(), 2);
}

#[test]
fn a_busy_later_write_on_cameo12_asks_for_eject() {
    // 300 bytes in: the first job write goes out whole, the second is
    // refused as busy, so no byte of it left.
    let job = c12_job(40);
    let (fake, log) = FakePlotter::new(vec![
        FakeEvent::status("0"),
        FakeEvent::FailWriteAfter {
            bytes: 300,
            kind: LinkError::Busy(String::new()),
        },
    ]);
    let mut r = rig(fake.with_max_write(1024), log);
    let e = send(&mut r, &job, &mut ByteLog::new(), &mut Ctl::default()).unwrap_err();
    let TransportError::NeedsEject(why) = &e else {
        panic!("{e:?}");
    };
    assert!(why.ends_with('.'), "{why}");
    assert!(
        e.to_string().ends_with(
            " The plotter has part of the job, so press Eject on the plotter and load the mat again before you send anything else."
        ),
        "{e}"
    );
    assert_eq!(r.log.writes().len(), 2, "nothing after the busy write");
}

#[test]
fn machine_transport_refuses_an_hpgl_job_before_any_byte() {
    let job = CheckedJob::check(EmittedJob {
        bytes: b"IN;PU;PA0,0;PD;PA40,0;PU0,0; ".to_vec(),
        listing: vec![],
        collapsed: vec![],
        language: JobLanguage::Hpgl(HpglVariant::Plain),
    })
    .unwrap();
    let mut r = fake(vec![FakeEvent::status("0"), FakeEvent::status("0")]);
    let mut log = ByteLog::new();
    let mut ctl = Ctl::default();
    let e = send(&mut r, &job, &mut log, &mut ctl).unwrap_err();
    assert_eq!(e, TransportError::Refused(HPGL_NOT_OVER_USB.into()));
    assert!(r.log.writes().is_empty(), "no byte reached the plotter");
    assert!(
        r.calls.lock().unwrap().is_empty(),
        "no call on the link at all"
    );
    assert!(log.is_empty(), "nothing in the byte log");
    assert_eq!(ctl.checkpoints, 0);
    assert!(ctl.progress.is_empty());
}

/// A 40-byte plain HPGL job, made by hand. The space at its end is the
/// padding of the plain form: one space is the last byte (hpgl.md
/// section 5).
fn hpgl_job() -> CheckedJob {
    let job = CheckedJob::check(EmittedJob {
        bytes: b"IN;PU;PA1000,1000;PD;PA4000,1000;PU0,0; ".to_vec(),
        listing: vec![],
        collapsed: vec![],
        language: JobLanguage::Hpgl(HpglVariant::Plain),
    })
    .unwrap();
    assert_eq!(job.bytes.len(), 40);
    job
}

/// A rig over a fake printer-class cutter with the id `vid:pid` that could
/// read, and the HPGL pacing `pacing` when it is given.
fn hpgl_rig(vid: u16, pid: u16, pacing: Option<HpglPacing>, script: Vec<FakeEvent>) -> Rig {
    let (fake, log) = FakePlotter::new(script);
    let fake = fake.with_info(LinkInfo {
        vid,
        pid,
        serial: None,
        can_read: true,
        max_write: 4096,
    });
    let mut r = rig(fake, log);
    if let Some(pacing) = pacing {
        r.transport = r.transport.with_hpgl(pacing);
    }
    r
}

const SK720T: HpglPacing = HpglPacing {
    max_write: 16,
    pause_ms: 10,
};

#[test]
fn an_hpgl_job_goes_out_in_paced_chunks() {
    let job = hpgl_job();
    let mut r = hpgl_rig(0x0483, 0x5750, Some(SK720T), vec![]);
    let mut log = ByteLog::new();
    let mut ctl = Ctl::default();
    let report = send(&mut r, &job, &mut log, &mut ctl).unwrap();
    let sizes: Vec<usize> = r.log.writes().iter().map(Vec::len).collect();
    assert_eq!(sizes, [16, 16, 8]);
    assert_eq!(r.log.written(), job.bytes);
    assert_eq!(
        *r.pieces.lock().unwrap(),
        [Duration::from_millis(10); 2],
        "a pause between writes, none after the last"
    );
    assert!(
        r.calls.lock().unwrap().iter().all(|c| *c == "write"),
        "an HPGL cutter is never read from"
    );
    assert!(log.entries().all(|e| e.dir == Dir::Out));
    assert_eq!(outs(&log).concat(), job.bytes);
    assert_eq!(*ctl.progress.last().unwrap(), 1.0);
    assert!(!report.end_confirmed);
    assert_eq!(report.bytes_sent, 40);
    assert!(report.files.is_empty());
}

#[test]
fn hpgl_goes_out_to_the_second_known_id_too() {
    let job = hpgl_job();
    let mut r = hpgl_rig(0x7447, 0x5419, Some(HpglPacing::default()), vec![]);
    let report = send(&mut r, &job, &mut ByteLog::new(), &mut Ctl::default()).unwrap();
    assert_eq!(
        r.log.writes(),
        std::slice::from_ref(&job.bytes),
        "64 bytes a write"
    );
    assert!(r.pieces.lock().unwrap().is_empty(), "no pause by default");
    assert_eq!(report.bytes_sent, 40);
}

#[test]
fn hpgl_is_refused_to_an_unknown_id_or_without_pacing() {
    let job = hpgl_job();
    for (vid, pid, pacing) in [
        (0x0b4d, 0x112b, Some(SK720T)),
        (0x0483, 0x5750, None),
        (0x7447, 0x5419, None),
    ] {
        let mut r = hpgl_rig(vid, pid, pacing, vec![]);
        let mut log = ByteLog::new();
        let mut ctl = Ctl::default();
        let e = send(&mut r, &job, &mut log, &mut ctl).unwrap_err();
        let at = format!("{vid:04x}:{pid:04x} {pacing:?}");
        assert_eq!(e, TransportError::Refused(HPGL_NOT_OVER_USB.into()), "{at}");
        assert!(
            r.calls.lock().unwrap().is_empty(),
            "{at}: no call on the link"
        );
        assert!(log.is_empty(), "{at}");
        assert_eq!(ctl.checkpoints, 0, "{at}");
    }
}

#[test]
fn a_gpgl_job_on_an_hpgl_connection_is_refused() {
    let job = c12_job(3);
    let mut r = hpgl_rig(0x0483, 0x5750, Some(SK720T), vec![FakeEvent::status("0")]);
    let e = send(&mut r, &job, &mut ByteLog::new(), &mut Ctl::default()).unwrap_err();
    assert_eq!(
        e,
        TransportError::Refused(
            "internal: a GPGL job on an HPGL connection, nothing was sent.".into()
        )
    );
    assert!(r.calls.lock().unwrap().is_empty(), "no call on the link");
}

#[test]
fn a_stop_mid_hpgl_job_is_stopped_with_reset() {
    let job = hpgl_job();
    let mut r = hpgl_rig(0x0483, 0x5750, Some(SK720T), vec![]);
    // Checkpoint 1 hands out the first write; the stop comes at checkpoint 2.
    let mut ctl = Ctl::stop_at(2);
    let e = send(&mut r, &job, &mut ByteLog::new(), &mut ctl).unwrap_err();
    assert_eq!(e, TransportError::Stopped);
    assert_eq!(r.log.writes(), [job.bytes[..16].to_vec()], "nothing more");
    assert!(r.pieces.lock().unwrap().is_empty());
}

#[test]
fn a_stop_before_any_hpgl_byte_is_a_plain_stop() {
    let job = hpgl_job();
    let mut r = hpgl_rig(0x0483, 0x5750, Some(SK720T), vec![]);
    let e = send(&mut r, &job, &mut ByteLog::new(), &mut Ctl::stop_at(1)).unwrap_err();
    assert_eq!(e, TransportError::StoppedNothingSent);
    assert!(r.calls.lock().unwrap().is_empty());
}

#[test]
fn a_busy_later_hpgl_write_needs_a_reset_never_an_eject() {
    // The first 16 bytes go out whole, the second write is refused as busy.
    let job = hpgl_job();
    let mut r = hpgl_rig(
        0x0483,
        0x5750,
        Some(SK720T),
        vec![FakeEvent::FailWriteAfter {
            bytes: 20,
            kind: LinkError::Busy(String::new()),
        }],
    );
    let mut log = ByteLog::new();
    let e = send(&mut r, &job, &mut log, &mut Ctl::default()).unwrap_err();
    assert_eq!(
        e,
        TransportError::NeedsReset("The connection to the plotter failed while sending.".into())
    );
    assert_eq!(r.log.writes().len(), 1, "nothing after the busy write");
    assert_eq!(r.log.written(), job.bytes[..16]);
    assert_eq!(
        outs(&log).concat(),
        job.bytes[..16],
        "the busy write sent nothing, so it is not logged"
    );
    assert_eq!(*r.calls.lock().unwrap(), ["write", "write"]);
}

#[test]
fn a_gone_or_partial_hpgl_write_needs_a_reset() {
    // Also on the very first write: bytes may have left, so the cutter may
    // hold a part of the job.
    let job = hpgl_job();
    for at in [0, 20] {
        for kind in [LinkError::Gone, LinkError::MaybePartial("cable".into())] {
            let mut r = hpgl_rig(
                0x0483,
                0x5750,
                Some(SK720T),
                vec![FakeEvent::FailWriteAfter {
                    bytes: at,
                    kind: kind.clone(),
                }],
            );
            let e = send(&mut r, &job, &mut ByteLog::new(), &mut Ctl::default()).unwrap_err();
            assert!(
                matches!(e, TransportError::NeedsReset(_)),
                "{at} {kind:?}: {e:?}"
            );
            let writes = if at == 0 { 1 } else { 2 };
            assert_eq!(
                r.calls.lock().unwrap().len(),
                writes,
                "{at} {kind:?}: nothing after the failed write"
            );
        }
    }
}

#[test]
fn a_busy_first_hpgl_write_is_a_plain_refusal() {
    let job = hpgl_job();
    let mut r = hpgl_rig(
        0x0483,
        0x5750,
        Some(SK720T),
        vec![FakeEvent::FailWriteAfter {
            bytes: 0,
            kind: LinkError::Busy(String::new()),
        }],
    );
    let mut log = ByteLog::new();
    let e = send(&mut r, &job, &mut log, &mut Ctl::default()).unwrap_err();
    assert_eq!(
        e,
        TransportError::Refused(LinkError::Busy(String::new()).to_string()),
        "no byte left: no reset and never an Eject"
    );
    assert!(r.log.writes().is_empty());
    assert!(log.is_empty(), "nothing left, so nothing is logged");
    assert_eq!(*r.calls.lock().unwrap(), ["write"]);
}

#[test]
fn a_stop_during_a_long_hpgl_pause_is_stopped_with_reset() {
    // A pause longer than one slice: the stop ends it after the first
    // slice. Checkpoint 1 hands out the first write, 2 the pause, 3 comes
    // before the second slice.
    let job = hpgl_job();
    let pacing = HpglPacing {
        max_write: 16,
        pause_ms: 250,
    };
    assert!(Duration::from_millis(pacing.pause_ms.into()) > WAIT_SLICE);
    let mut r = hpgl_rig(0x0483, 0x5750, Some(pacing), vec![]);
    let mut ctl = Ctl::stop_at(3);
    let e = send(&mut r, &job, &mut ByteLog::new(), &mut ctl).unwrap_err();
    assert_eq!(e, TransportError::Stopped);
    assert_eq!(*r.pieces.lock().unwrap(), [WAIT_SLICE], "part of the wait");
    assert_eq!(r.log.writes(), [job.bytes[..16].to_vec()], "nothing more");
    assert_eq!(ctl.checkpoints, 3, "no checkpoint after the stop");
}
