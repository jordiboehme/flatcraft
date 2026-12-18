//! The HPGL driving vectors in `docs/protocol/vectors/driving-hpgl/` (see the
//! README there, section "HPGL driving vectors"), run through `hpgl_driver`
//! and the scripted cutter with the reference loop of
//! `docs/protocol/driving.md` section 3.

use std::path::{Path, PathBuf};
use std::time::Duration;

use flatcraft_device::driver::{Driver, DriverConfig, Refusal, Step, hpgl_driver};
use flatcraft_device::gpgl::{CheckedJob, EmittedJob};
use flatcraft_device::link::fake::{FakeEvent, FakeLog, FakePlotter};
use flatcraft_device::link::{Link, LinkError, LinkInfo};
use flatcraft_device::{HpglPacing, HpglVariant, JobLanguage};
use serde_json::Value;

/// The exact number of vector files (vectors README); a file that goes
/// missing is noticed.
const VECTOR_COUNT: usize = 16;
/// No vector needs more steps; a driver that loops forever fails here.
const MAX_STEPS: usize = 100_000;

fn docs() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../docs/protocol/vectors")
}

fn bytes(v: &Value) -> Vec<u8> {
    v.as_str()
        .expect("bytes are a string")
        .chars()
        .map(|c| u8::try_from(u32::from(c)).expect("vector bytes are 0-255"))
        .collect()
}

fn text(b: &[u8]) -> String {
    b.iter().map(|&c| char::from(c)).collect()
}

fn kind(name: &str) -> LinkError {
    match name {
        "maybe_partial" => LinkError::MaybePartial("scripted".into()),
        "gone" => LinkError::Gone,
        "timeout" => LinkError::Timeout,
        "nothing_sent" => LinkError::NothingSent("scripted".into()),
        "busy" => LinkError::Busy("scripted".into()),
        "denied" => LinkError::Denied("scripted".into()),
        other => panic!("unknown failure kind {other}"),
    }
}

/// The cutter script: its events, the `stop_after_bytes` entry if there is
/// one, and whether the cutter is gone from the start (`unplugged`).
struct Script {
    events: Vec<FakeEvent>,
    stop_after_bytes: Option<usize>,
    unplugged: bool,
}

/// Only the entries the README allows for HPGL: no status questions.
fn script(v: &Value) -> Script {
    let mut events = Vec::new();
    let mut stop = None;
    let mut unplugged = false;
    for e in v.as_array().expect("plotter is a list") {
        let n = |k: &str| e[k].as_u64().map(|n| n as usize);
        if let Some(bytes) = n("fail_write_after") {
            events.push(FakeEvent::FailWriteAfter {
                bytes,
                kind: kind(e["kind"].as_str().unwrap()),
            });
        } else if let Some(bytes) = n("gone_after") {
            events.push(FakeEvent::GoneAfter { bytes });
        } else if let Some(bytes) = n("stop_after_bytes") {
            assert!(stop.is_none(), "a vector gives at most one stop entry");
            stop = Some(bytes);
        } else if e.get("unplugged") == Some(&Value::Bool(true)) {
            unplugged = true;
        } else {
            panic!("not an HPGL plotter entry {e}");
        }
    }
    Script {
        events,
        stop_after_bytes: stop,
        unplugged,
    }
}

/// The scripted cutter, counting every read the loop tries. An HPGL cutter
/// is never read from (driving-hpgl.md section 2).
struct NoReads {
    inner: FakePlotter,
    reads: usize,
}

impl Link for NoReads {
    fn write(&mut self, bytes: &[u8], timeout: Duration) -> Result<(), LinkError> {
        self.inner.write(bytes, timeout)
    }

    fn read(&mut self, buf: &mut [u8], timeout: Duration) -> Result<usize, LinkError> {
        self.reads += 1;
        self.inner.read(buf, timeout)
    }

    fn info(&self) -> &LinkInfo {
        self.inner.info()
    }
}

fn result_name(step: &Step) -> &'static str {
    match step {
        Step::Done => "done",
        Step::Refused(Refusal::Stopped) => "stopped",
        Step::Refused(Refusal::Failed(_)) => "failed",
        other => panic!("not an HPGL end step: {other:?}"),
    }
}

struct Outcome {
    end: Step,
    waited: Duration,
    /// `stop()` was called by the stop entry.
    stopped: bool,
}

/// The reference loop of driving.md section 3 over the scripted cutter. The
/// HPGL driver never hands out `AskStatus`, so that arm is a failure here.
fn run(
    driver: &mut dyn Driver,
    link: &mut dyn Link,
    stop_after_bytes: Option<usize>,
    label: &str,
) -> Outcome {
    let mut waited = Duration::ZERO;
    let mut stopped = false;
    let mut must_refuse = false;
    for _ in 0..MAX_STEPS {
        if stop_after_bytes.is_some_and(|n| driver.bytes_out() >= n) && !stopped {
            driver.stop();
            stopped = true;
        }
        let step = driver.next();
        if must_refuse {
            assert!(
                matches!(step, Step::Refused(_)),
                "{label}: a step after a failed write: {step:?}"
            );
        }
        if stopped {
            assert!(
                matches!(step, Step::Refused(Refusal::Stopped) | Step::Done),
                "{label}: {step:?} after a stop"
            );
        }
        match step {
            Step::Write(b) => {
                if let Err(e) = link.write(&b, Duration::from_secs(30)) {
                    driver.link_failed(&e);
                    must_refuse = true;
                }
            }
            Step::Wait(d) => waited += d,
            Step::AskStatus => panic!("{label}: the HPGL driver asked a status question"),
            Step::CancelledAtPlotter => panic!("{label}: CancelledAtPlotter needs an answer"),
            end @ (Step::Done | Step::Refused(_)) => {
                // The first end wins: nothing changes it, and it repeats.
                driver.stop();
                driver.reply("0");
                driver.link_failed(&LinkError::Gone);
                for _ in 0..5 {
                    assert_eq!(driver.next(), end, "{label}: the end changed");
                }
                if matches!(end, Step::Refused(_)) {
                    for _ in 0..20 {
                        let step = driver.next();
                        assert!(
                            matches!(step, Step::Refused(_)),
                            "{label}: a step after the end: {step:?}"
                        );
                    }
                }
                return Outcome {
                    end,
                    waited,
                    stopped,
                };
            }
        }
    }
    panic!("{label}: no end after {MAX_STEPS} steps");
}

/// The form of a job: the README says every job is a golden of
/// `hpgl/jobs.json`, so it is looked up there.
fn form_of(job: &[u8], label: &str) -> HpglVariant {
    let jobs: Value =
        serde_json::from_str(&std::fs::read_to_string(docs().join("hpgl/jobs.json")).unwrap())
            .unwrap();
    let case = jobs["cases"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| bytes(&c["bytes"]) == job)
        .unwrap_or_else(|| panic!("{label}: the job is not a golden of hpgl/jobs.json"));
    serde_json::from_value(case["variant"].clone()).unwrap()
}

fn check_vector(file: &Path) {
    let label = file.file_name().unwrap().to_string_lossy().into_owned();
    let v: Value = serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap();
    for key in ["dialect", "can_read", "contract", "replaced_in"] {
        assert!(v.get(key).is_none(), "{label}: an HPGL vector has no {key}");
    }
    let max_write = v["max_write"].as_u64().expect("max_write") as usize;
    let pacing: HpglPacing = serde_json::from_value(v["pacing"].clone()).expect("pacing");
    let job_bytes = bytes(&v["job"]);
    let variant = form_of(&job_bytes, &label);
    let job = CheckedJob::check(EmittedJob {
        bytes: job_bytes.clone(),
        listing: vec![],
        collapsed: vec![],
        language: JobLanguage::Hpgl(variant),
    })
    .unwrap_or_else(|e| panic!("{label}: the job fails the safety check: {e:?}"));
    let Script {
        events,
        stop_after_bytes,
        unplugged,
    } = script(&v["plotter"]);
    let (fake, log): (FakePlotter, FakeLog) = FakePlotter::new(events);
    if unplugged {
        log.unplug();
    }
    // `can_read` true, which the driver must ignore (README).
    let mut link = NoReads {
        inner: fake.with_max_write(max_write).with_can_read(true),
        reads: 0,
    };
    let mut driver = hpgl_driver(
        &job,
        pacing,
        DriverConfig {
            can_read: true,
            max_write,
        },
    );
    let out = run(driver.as_mut(), &mut link, stop_after_bytes, &label);

    assert_eq!(link.reads, 0, "{label}: the cutter saw a read");
    assert_eq!(
        link.inner.unused_events(),
        vec![],
        "{label}: unused plotter events"
    );
    assert_eq!(
        out.stopped,
        stop_after_bytes.is_some(),
        "{label}: the stop unused"
    );

    let want: Vec<String> = v["writes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|w| text(&bytes(w)))
        .collect();
    let got: Vec<String> = log.writes().iter().map(|w| text(w)).collect();
    assert_eq!(got, want, "{label}: writes");
    assert_eq!(
        out.waited.as_millis(),
        u128::from(v["waited_ms"].as_u64().expect("waited_ms")),
        "{label}: waited_ms"
    );
    assert_eq!(
        Some(driver.needs_reset()),
        v["needs_reset"].as_bool(),
        "{label}: needs_reset"
    );
    assert_eq!(
        driver.bytes_out() as u64,
        v["bytes_out"].as_u64().expect("bytes_out"),
        "{label}: bytes_out"
    );
    assert!(!driver.needs_eject(), "{label}: needs_eject");
    assert_eq!(driver.end_watch(), None, "{label}: end_watch");
    let mark = if driver.needs_reset() {
        "power_cycle"
    } else {
        "none"
    };
    assert_eq!(
        v["mark"].as_str().expect("mark is required"),
        mark,
        "{label}: mark"
    );
    let result = v["result"].as_str().unwrap();
    assert_eq!(result_name(&out.end), result, "{label}: {:?}", out.end);
    if result == "done" {
        assert_eq!(
            v["end_confirmed"].as_bool(),
            Some(false),
            "{label}: end_confirmed in the vector"
        );
        assert!(!driver.end_confirmed(), "{label}: end_confirmed");
        assert_eq!(log.written(), job_bytes, "{label}: the job");
        assert_eq!(driver.progress(), 1.0, "{label}");
    } else {
        assert!(v.get("end_confirmed").is_none(), "{label}");
        assert!(!driver.end_confirmed(), "{label}");
    }
}

#[test]
fn every_hpgl_driving_vector_holds() {
    let mut files: Vec<_> = std::fs::read_dir(docs().join("driving-hpgl"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "json"))
        .collect();
    files.sort();
    assert_eq!(files.len(), VECTOR_COUNT, "a vector file was added or lost");
    for file in &files {
        check_vector(file);
    }
}

#[test]
fn unplugged_counts_only_when_true() {
    assert!(script(&serde_json::json!([{ "unplugged": true }])).unplugged);
}

#[test]
#[should_panic(expected = "not an HPGL plotter entry")]
fn unplugged_false_is_not_an_entry() {
    script(&serde_json::json!([{ "unplugged": false }]));
}
