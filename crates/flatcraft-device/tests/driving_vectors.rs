//! The shared driving vectors in `docs/protocol/vectors/driving/` (see the
//! README there), run through `gpgl_driver` and the scripted plotter with the
//! reference loop of `docs/protocol/driving.md` section 3.

use std::path::{Path, PathBuf};
use std::time::Duration;

use flatcraft_device::GpglDialect;
use flatcraft_device::driver::{
    DRAIN, DRAIN_READS_MAX, Driver, DriverConfig, Refusal, STATUS_ANSWER, STILL_SENDING, Step,
    gpgl_driver,
};
use flatcraft_device::gpgl::{CheckedJob, EmittedJob};
use flatcraft_device::link::fake::{FakeEvent, FakePlotter};
use flatcraft_device::link::{Drained, Link, LinkError, drain, read_reply};
use serde_json::Value;

const STATUS_QUESTION: &[u8] = b"\x1b\x05";
/// The exact number of vector files; a file that goes missing is noticed.
const VECTOR_COUNT: usize = 39;
/// No vector needs more steps; a driver that loops forever fails here.
const MAX_STEPS: usize = 100_000;

fn vector_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../docs/protocol/vectors/driving")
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

/// The plotter script: its events, the `stop_after_bytes` value if there is
/// one, and whether the plotter is gone from the start (`unplugged`).
struct Script {
    events: Vec<FakeEvent>,
    stop_after: Option<usize>,
    unplugged: bool,
}

fn script(v: &Value) -> Script {
    let mut events = Vec::new();
    let mut stop = None;
    let mut unplugged = false;
    for e in v.as_array().expect("plotter is a list") {
        let n = |k: &str| e[k].as_u64().map(|n| n as usize);
        if let Some(s) = e.get("status") {
            events.push(FakeEvent::status(s.as_str().unwrap()));
        } else if let Some(questions) = n("flood_after_questions") {
            events.push(FakeEvent::FloodAfter { questions });
        } else if let Some(questions) = n("fail_read_after_questions") {
            events.push(FakeEvent::FailReadAfter {
                questions,
                kind: kind(e["kind"].as_str().unwrap()),
            });
        } else if let Some(s) = e.get("late_status") {
            events.push(FakeEvent::LateStatus(s.as_str().unwrap().into()));
        } else if e.get("no_reply").is_some() {
            events.push(FakeEvent::NoReply);
        } else if let Some(bytes) = n("fail_write_after") {
            events.push(FakeEvent::FailWriteAfter {
                bytes,
                kind: kind(e["kind"].as_str().unwrap()),
            });
        } else if let Some(bytes) = n("gone_after") {
            events.push(FakeEvent::GoneAfter { bytes });
        } else if let Some(bytes) = n("stop_after_bytes") {
            stop = Some(bytes);
        } else if e.get("unplugged").is_some() {
            unplugged = true;
        } else {
            panic!("unknown plotter entry {e}");
        }
    }
    Script {
        events,
        stop_after: stop,
        unplugged,
    }
}

fn result_name(step: &Step) -> &'static str {
    match step {
        Step::Done => "done",
        Step::Refused(Refusal::NoMedia) => "no_media",
        Step::Refused(Refusal::NotReady(_)) => "not_ready",
        Step::Refused(Refusal::NoAnswer) => "no_answer",
        Step::Refused(Refusal::Stopped) => "stopped",
        Step::Refused(Refusal::Failed(_)) => "failed",
        other => panic!("not an end step: {other:?}"),
    }
}

/// After a refusal, a stop or a failed write: the driver only refuses, many
/// times over, never writes and never asks.
fn assert_refuses_forever(driver: &mut dyn Driver, label: &str) {
    for _ in 0..20 {
        let step = driver.next();
        assert!(
            matches!(step, Step::Refused(_)),
            "{label}: a step after the end: {step:?}"
        );
    }
}

struct Outcome {
    end: Step,
    waited: Duration,
    end_confirmed: bool,
    needs_reset: bool,
    /// `stop()` was called by the `stop_after_bytes` entry.
    stopped: bool,
}

/// The reference loop of driving.md section 3 over the scripted plotter.
fn run(
    driver: &mut dyn Driver,
    link: &mut dyn Link,
    stop_after: Option<usize>,
    label: &str,
) -> Outcome {
    let mut pending = Vec::new();
    let mut waited = Duration::ZERO;
    let mut stopped = false;
    // After a stop or a failed status question: an end step only (Done is
    // allowed once the whole job is written, R12). After a failed job write:
    // a refusal only.
    let mut must_end = false;
    let mut must_refuse = false;
    for _ in 0..MAX_STEPS {
        if let Some(n) = stop_after
            && !stopped
            && driver.bytes_out() >= n
        {
            driver.stop();
            stopped = true;
            must_end = true;
        }
        let step = driver.next();
        if must_end {
            assert!(
                matches!(step, Step::Refused(_) | Step::Done),
                "{label}: a step after a stop or a failed question: {step:?}"
            );
        }
        if must_refuse {
            assert!(
                matches!(step, Step::Refused(_)),
                "{label}: a step after a failed write: {step:?}"
            );
        }
        if stopped {
            // R12: a stop after the whole job is written still ends with Done.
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
            Step::AskStatus => {
                // R17: a late answer to an earlier question is dropped first.
                pending.clear();
                // R19: a plotter that keeps sending is never asked.
                let failed = match drain(link, DRAIN, DRAIN_READS_MAX) {
                    Ok(Drained::Quiet(_)) => None,
                    Ok(Drained::StillSending(_)) => {
                        Some(LinkError::NothingSent(STILL_SENDING.into()))
                    }
                    // R20: the question was never written, so nothing of
                    // it left.
                    Err(e) => Some(LinkError::NothingSent(e.to_string())),
                };
                if let Some(e) = failed {
                    driver.link_failed(&e);
                    must_end = true;
                    continue;
                }
                if let Err(e) = link.write(STATUS_QUESTION, STATUS_ANSWER) {
                    // A question that timed out may have gone out in part: it is
                    // never reported as "no answer" (driving.md section 3).
                    let e = match e {
                        LinkError::Timeout => {
                            LinkError::MaybePartial("the status question timed out".into())
                        }
                        e => e,
                    };
                    driver.link_failed(&e);
                    must_end = true;
                    continue;
                }
                match read_reply(link, &mut pending, STATUS_ANSWER) {
                    Ok(text) => driver.reply(&text),
                    Err(e) => {
                        // No answer in time is not a failure; any other read
                        // error ends the run, as in MachineTransport.
                        must_end |= e != LinkError::Timeout;
                        driver.link_failed(&e);
                    }
                }
            }
            Step::Wait(d) => waited += d,
            end @ (Step::Done | Step::Refused(_)) => {
                // The first end wins: nothing changes it, and it repeats.
                driver.stop();
                driver.reply("0");
                driver.link_failed(&LinkError::Gone);
                for _ in 0..5 {
                    assert_eq!(driver.next(), end, "{label}: the end changed");
                }
                if matches!(end, Step::Refused(_)) {
                    assert_refuses_forever(driver, label);
                }
                return Outcome {
                    end,
                    waited,
                    end_confirmed: driver.end_confirmed(),
                    needs_reset: driver.needs_reset(),
                    stopped,
                };
            }
        }
    }
    panic!("{label}: no end after {MAX_STEPS} steps");
}

fn check_vector(file: &Path) {
    let label = file.file_name().unwrap().to_string_lossy().into_owned();
    let v: Value = serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap();
    let dialect: GpglDialect = serde_json::from_value(v["dialect"].clone()).unwrap();
    let can_read = v["can_read"].as_bool().expect("can_read");
    let max_write = v["max_write"].as_u64().expect("max_write") as usize;
    let job_bytes = bytes(&v["job"]);
    let job = CheckedJob::check(EmittedJob {
        bytes: job_bytes.clone(),
        listing: vec![],
        collapsed: vec![],
        dialect,
    })
    .unwrap_or_else(|e| panic!("{label}: the job fails the safety check: {e:?}"));
    let Script {
        events,
        stop_after,
        unplugged,
    } = script(&v["plotter"]);
    let (fake, log) = FakePlotter::new(events);
    if unplugged {
        log.unplug();
    }
    let mut fake = fake.with_max_write(max_write).with_can_read(can_read);
    let mut driver = gpgl_driver(
        &job,
        DriverConfig {
            can_read,
            max_write,
        },
    );
    let out = run(driver.as_mut(), &mut fake, stop_after, &label);

    // Every script entry is used: no answer nobody asked for, no failure that
    // never fired, no stop that never came.
    assert_eq!(
        fake.unused_events(),
        vec![],
        "{label}: unused plotter events"
    );
    assert_eq!(
        out.stopped,
        stop_after.is_some(),
        "{label}: stop_after_bytes unused"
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
        Some(out.needs_reset),
        v["needs_reset"].as_bool(),
        "{label}: needs_reset"
    );
    assert_eq!(
        driver.bytes_out() as u64,
        v["bytes_out"].as_u64().expect("bytes_out"),
        "{label}: bytes_out"
    );
    let result = v["result"].as_str().unwrap();
    assert_eq!(result_name(&out.end), result, "{label}: {:?}", out.end);
    if result == "done" {
        assert_eq!(
            Some(out.end_confirmed),
            v["end_confirmed"].as_bool(),
            "{label}: end_confirmed"
        );
        let job_writes: Vec<u8> = log
            .writes()
            .into_iter()
            .filter(|w| w != STATUS_QUESTION)
            .flatten()
            .collect();
        assert_eq!(text(&job_writes), text(&job_bytes), "{label}: the job");
        assert_eq!(driver.progress(), 1.0, "{label}");
    } else {
        assert!(v.get("end_confirmed").is_none(), "{label}");
        assert!(!out.end_confirmed, "{label}");
    }
}

#[test]
fn every_driving_vector_holds() {
    let mut files: Vec<_> = std::fs::read_dir(vector_dir())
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
