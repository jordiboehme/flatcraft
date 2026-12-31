//! Run control: progress, checkpoints and the test transport.

use std::sync::{Arc, Mutex};

use flatcraft_device::gpgl::*;
use flatcraft_device::*;
use kurbo::Point;

#[derive(Clone, Default)]
struct FakeClock(Arc<Mutex<Vec<f64>>>);

impl Clock for FakeClock {
    fn sleep(&mut self, secs: f64) {
        self.0.lock().unwrap().push(secs);
    }
}

/// Goes for `go` checkpoints, then answers Stop.
struct Scripted {
    go: usize,
    checkpoints: usize,
    progress: Vec<f64>,
}

impl Scripted {
    fn new(go: usize) -> Self {
        Self {
            go,
            checkpoints: 0,
            progress: vec![],
        }
    }
}

impl RunControl for Scripted {
    fn progress(&mut self, done: f64) {
        self.progress.push(done);
    }
    fn checkpoint(&mut self) -> Checkpoint {
        self.checkpoints += 1;
        if self.checkpoints <= self.go {
            Checkpoint::Go
        } else {
            Checkpoint::Stop
        }
    }
    fn begins(&mut self) {}
}

fn line(x0: f64, x1: f64, y: f64) -> EmitPath {
    EmitPath {
        points: vec![Point::new(x0, y), Point::new(x1, y)],
        note: "line".into(),
        speeds: Vec::new(),
    }
}

/// Three paths of 10, 20 and 10 mm.
fn job() -> CheckedJob {
    let d = tempfile::tempdir().unwrap();
    let plotter = ProfileStore::load(d.path())
        .unwrap()
        .plotter("file-output-gpgl-cameo2")
        .unwrap();
    let settings = CutSettings {
        speed: 5,
        force: 10,
        track_enhancing: false,
    };
    let paths = [
        line(10.0, 20.0, 10.0),
        line(10.0, 30.0, 20.0),
        line(10.0, 20.0, 30.0),
    ];
    CheckedJob::check(
        emit_job(&paths, GeometryKind::Tip, &plotter, "mat-12x12", &settings).unwrap(),
    )
    .unwrap()
}

fn transport(clock: &FakeClock) -> TestTransport {
    TestTransport::new(0.8, Box::new(clock.clone()))
}

#[test]
fn test_transport_reports_progress_per_path_to_one() {
    let clock = FakeClock::default();
    let mut ctl = Scripted::new(usize::MAX);
    let report = transport(&clock)
        .send_job(&job(), "j", &mut ByteLog::new(), &mut ctl)
        .unwrap();
    // Slices of at most 0.2 s: 1 + 2 + 1, a checkpoint before each path and
    // between the two slices of the long one.
    assert_eq!(ctl.checkpoints, 4);
    for (got, want) in ctl.progress.iter().zip([0.25, 0.5, 0.75, 1.0]) {
        assert!((got - want).abs() < 1e-9, "{:?}", ctl.progress);
    }
    assert_eq!(ctl.progress.len(), 4);
    assert_eq!(*ctl.progress.last().unwrap(), 1.0);
    let slept = clock.0.lock().unwrap().clone();
    for (got, want) in slept.iter().zip([0.2, 0.2, 0.2, 0.2]) {
        assert!((got - want).abs() < 1e-9, "{slept:?}");
    }
    assert_eq!(slept.len(), 4);
    assert_eq!(report.bytes_sent, 0);
}

#[test]
fn test_transport_stops_at_the_next_path() {
    let clock = FakeClock::default();
    let mut ctl = Scripted::new(1);
    let e = transport(&clock)
        .send_job(&job(), "j", &mut ByteLog::new(), &mut ctl)
        .unwrap_err();
    assert_eq!(e, TransportError::Stopped);
    assert_eq!(e.to_string(), "The job was stopped.");
    assert_eq!(ctl.progress.len(), 1, "only the first path ran");
    assert_eq!(clock.0.lock().unwrap().len(), 1);
}

#[test]
fn a_long_single_path_stops_after_the_first_slice() {
    let clock = FakeClock::default();
    let mut ctl = Scripted::new(1);
    let one = CheckedJob::check(EmittedJob {
        bytes: b"M0,0\x03D0,100\x03H\x03".to_vec(),
        listing: vec![],
        collapsed: vec![],
        language: JobLanguage::Gpgl(GpglDialect::Cameo12),
    })
    .unwrap();
    let e = TestTransport::new(60.0, Box::new(clock.clone()))
        .send_job(&one, "j", &mut ByteLog::new(), &mut ctl)
        .unwrap_err();
    assert_eq!(e, TransportError::Stopped);
    assert_eq!(clock.0.lock().unwrap().len(), 1);
    assert_eq!(ctl.progress.len(), 1);
    assert!(clock.0.lock().unwrap()[0] <= 0.2 + 1e-9);
}

fn raw(bytes: &[u8]) -> CheckedJob {
    CheckedJob::check(EmittedJob {
        bytes: bytes.to_vec(),
        listing: vec![],
        collapsed: vec![],
        language: JobLanguage::Gpgl(GpglDialect::Cameo12),
    })
    .unwrap()
}

#[test]
fn a_trailing_home_move_is_a_path_with_no_share() {
    let clock = FakeClock::default();
    let mut ctl = Scripted::new(usize::MAX);
    TestTransport::new(0.2, Box::new(clock.clone()))
        .send_job(
            &raw(b"M0,0\x03D0,100\x03M0,0\x03H\x03"),
            "j",
            &mut ByteLog::new(),
            &mut ctl,
        )
        .unwrap();
    assert_eq!(ctl.progress, vec![1.0, 1.0]);
    assert_eq!(*clock.0.lock().unwrap(), vec![0.2, 0.0]);
}

#[test]
fn zero_total_length_shares_equally() {
    let clock = FakeClock::default();
    let mut ctl = Scripted::new(usize::MAX);
    TestTransport::new(0.2, Box::new(clock.clone()))
        .send_job(
            &raw(b"M5,5\x03D5,5\x03M9,9\x03H\x03"),
            "j",
            &mut ByteLog::new(),
            &mut ctl,
        )
        .unwrap();
    assert_eq!(ctl.progress, vec![0.5, 1.0]);
}

#[test]
fn other_commands_are_not_paths() {
    // Setup commands with point arguments (work area) add no path.
    let clock = FakeClock::default();
    let mut ctl = Scripted::new(usize::MAX);
    TestTransport::new(0.2, Box::new(clock.clone()))
        .send_job(
            &raw(b"\x1b\x04!5\x03FX10\x03\\0,0\x03Z6096,6096\x03M0,0\x03D0,100\x03H\x03"),
            "j",
            &mut ByteLog::new(),
            &mut ctl,
        )
        .unwrap();
    assert_eq!(ctl.checkpoints, 1);
}

#[test]
fn test_transport_writes_nothing() {
    let clock = FakeClock::default();
    let mut log = ByteLog::new();
    let report = transport(&clock)
        .send_job(&job(), "j", &mut log, &mut Scripted::new(usize::MAX))
        .unwrap();
    assert!(report.files.is_empty());
    assert_eq!(report.bytes_sent, 0);
    assert!(log.to_jsonl().is_empty());
}

#[test]
fn file_transport_reports_done_once() {
    let dir = tempfile::tempdir().unwrap();
    let mut ctl = Scripted::new(0);
    FileTransport::new(dir.path().to_path_buf(), "gpgl".into())
        .send_job(&job(), "square", &mut ByteLog::new(), &mut ctl)
        .unwrap();
    assert_eq!(ctl.progress, vec![1.0]);
    assert_eq!(ctl.checkpoints, 0);
}
