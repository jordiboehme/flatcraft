//! The shared driving vectors in `docs/protocol/vectors/driving/` (see the
//! README there), run through `gpgl_driver` and the scripted plotter with the
//! reference loop of `docs/protocol/driving.md` section 3.

use std::path::{Path, PathBuf};
use std::time::Duration;

use flatcraft_device::driver::{
    CONTRACT_VERSION, DRAIN, DRAIN_READS_MAX, Driver, DriverConfig, Refusal, STATUS_ANSWER,
    STILL_SENDING, Step, gpgl_driver,
};
use flatcraft_device::gpgl::{CheckedJob, EmittedJob};
use flatcraft_device::link::fake::{FakeEvent, FakeLog, FakePlotter};
use flatcraft_device::link::{Drained, Link, LinkError, drain, read_reply};
use flatcraft_device::{GpglDialect, JobLanguage};
use serde_json::Value;

const STATUS_QUESTION: &[u8] = b"\x1b\x05";
/// The exact number of vector files, the skipped ones included; a file that
/// goes missing is noticed.
const VECTOR_COUNT: usize = 57;
/// The files a runner of `CONTRACT_VERSION` runs (the rest are replaced).
const VECTORS_RUN: usize = 54;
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

/// When the runner calls `stop()`.
#[derive(Debug, Clone, Copy)]
enum StopAt {
    /// `stop_after_bytes`: once `bytes_out()` is at least this.
    Bytes(usize),
    /// `stop_after_questions`: once this many status questions were written.
    Questions(usize),
}

/// The plotter script: its events, the stop entry if there is one, and
/// whether the plotter is gone from the start (`unplugged`).
struct Script {
    events: Vec<FakeEvent>,
    stop_at: Option<StopAt>,
    unplugged: bool,
}

fn script(v: &Value) -> Script {
    let mut events = Vec::new();
    let mut stop = None;
    let mut unplugged = false;
    let mut set_stop = |at: StopAt| {
        assert!(stop.is_none(), "a vector gives at most one stop entry");
        stop = Some(at);
    };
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
            set_stop(StopAt::Bytes(bytes));
        } else if let Some(questions) = n("stop_after_questions") {
            set_stop(StopAt::Questions(questions));
        } else if e.get("unplugged").is_some() {
            unplugged = true;
        } else {
            panic!("unknown plotter entry {e}");
        }
    }
    Script {
        events,
        stop_at: stop,
        unplugged,
    }
}

fn result_name(step: &Step) -> &'static str {
    match step {
        Step::Done => "done",
        Step::CancelledAtPlotter => "cancelled_at_plotter",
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
    needs_eject: bool,
    /// `stop()` was called by the stop entry.
    stopped: bool,
}

/// The status questions the plotter received so far.
fn questions(log: &FakeLog) -> usize {
    log.writes()
        .iter()
        .filter(|w| *w == STATUS_QUESTION)
        .count()
}

/// The reference loop of driving.md section 3 over the scripted plotter.
fn run(
    driver: &mut dyn Driver,
    link: &mut dyn Link,
    log: &FakeLog,
    stop_at: Option<StopAt>,
    label: &str,
) -> Outcome {
    let mut pending = Vec::new();
    let mut waited = Duration::ZERO;
    let mut stopped = false;
    // After a stop or a failed status question: an end step only (Done is
    // allowed once the whole job is written, R12, and CancelledAtPlotter once
    // the watch after H saw a cancel). After a failed job write: a refusal
    // only.
    let mut must_end = false;
    let mut must_refuse = false;
    for _ in 0..MAX_STEPS {
        let stop_now = match stop_at {
            Some(StopAt::Bytes(n)) => driver.bytes_out() >= n,
            Some(StopAt::Questions(n)) => questions(log) >= n,
            None => false,
        };
        if stop_now && !stopped {
            driver.stop();
            stopped = true;
            must_end = true;
        }
        let step = driver.next();
        if must_end {
            assert!(
                matches!(
                    step,
                    Step::Refused(_) | Step::Done | Step::CancelledAtPlotter
                ),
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
            // R12: a stop after the whole job is written still ends with Done,
            // or with a cancel the watch after H saw.
            assert!(
                matches!(
                    step,
                    Step::Refused(Refusal::Stopped) | Step::Done | Step::CancelledAtPlotter
                ),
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
            end @ (Step::Done | Step::CancelledAtPlotter | Step::Refused(_)) => {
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
                    needs_eject: driver.needs_eject(),
                    stopped,
                };
            }
        }
    }
    panic!("{label}: no end after {MAX_STEPS} steps");
}

/// Whether a runner of `CONTRACT_VERSION` runs this file (driving.md
/// section 0): `contract` (default 1) at most that version, and no
/// `replaced_in` at or below it.
fn runs(v: &Value, label: &str) -> bool {
    let version = |key: &str| {
        v.get(key)
            .map(|n| n.as_u64().unwrap_or_else(|| panic!("{label}: {key}")))
    };
    let contract = version("contract").unwrap_or(1);
    let replaced = version("replaced_in");
    contract <= u64::from(CONTRACT_VERSION)
        && replaced.is_none_or(|r| r > u64::from(CONTRACT_VERSION))
}

/// Runs one vector file. Returns whether it ran (a file of another contract
/// version is skipped).
fn check_vector(file: &Path) -> bool {
    let label = file.file_name().unwrap().to_string_lossy().into_owned();
    let v: Value = serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap();
    if !runs(&v, &label) {
        return false;
    }
    let dialect: GpglDialect = serde_json::from_value(v["dialect"].clone()).unwrap();
    let can_read = v["can_read"].as_bool().expect("can_read");
    let max_write = v["max_write"].as_u64().expect("max_write") as usize;
    let job_bytes = bytes(&v["job"]);
    let job = CheckedJob::check(EmittedJob {
        bytes: job_bytes.clone(),
        listing: vec![],
        collapsed: vec![],
        language: JobLanguage::Gpgl(dialect),
    })
    .unwrap_or_else(|e| panic!("{label}: the job fails the safety check: {e:?}"));
    let Script {
        events,
        stop_at,
        unplugged,
    } = script(&v["plotter"]);
    let (fake, log) = FakePlotter::new(events);
    if unplugged {
        log.unplug();
    }
    let mut fake = fake.with_max_write(max_write).with_can_read(can_read);
    let mut driver = gpgl_driver(
        &job,
        dialect,
        DriverConfig {
            can_read,
            max_write,
        },
    );
    let out = run(driver.as_mut(), &mut fake, &log, stop_at, &label);

    // Every script entry is used: no answer nobody asked for, no failure that
    // never fired, no stop that never came.
    assert_eq!(
        fake.unused_events(),
        vec![],
        "{label}: unused plotter events"
    );
    assert_eq!(out.stopped, stop_at.is_some(), "{label}: the stop unused");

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
    // Version 2: the mark the machine gets; never both.
    assert!(
        !(out.needs_reset && out.needs_eject),
        "{label}: needs_reset and needs_eject"
    );
    let mark = if out.needs_reset {
        "power_cycle"
    } else if out.needs_eject {
        "eject"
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
            Some(out.end_confirmed),
            v["end_confirmed"].as_bool(),
            "{label}: end_confirmed"
        );
    } else {
        assert!(v.get("end_confirmed").is_none(), "{label}");
        assert!(!out.end_confirmed, "{label}");
    }
    if result == "done" || result == "cancelled_at_plotter" {
        let job_writes: Vec<u8> = log
            .writes()
            .into_iter()
            .filter(|w| w != STATUS_QUESTION)
            .flatten()
            .collect();
        assert_eq!(text(&job_writes), text(&job_bytes), "{label}: the job");
        assert_eq!(driver.progress(), 1.0, "{label}");
    }
    true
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
    let ran = files.iter().filter(|file| check_vector(file)).count();
    assert_eq!(
        ran, VECTORS_RUN,
        "vectors run by a version {CONTRACT_VERSION} runner"
    );
}

/// The watch after `H` waits and counts what driving.md section 11 says:
/// `END_POLL` = 2 s, `END_SILENT` = 6. A change of either changes the doc
/// first.
#[test]
fn the_watch_values_are_those_of_section_11() {
    use flatcraft_device::driver::{END_POLL, END_SILENT};
    let doc = std::fs::read_to_string(
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../docs/protocol/driving.md"),
    )
    .unwrap();
    let values = doc
        .split("## 11. Values")
        .nth(1)
        .and_then(|s| s.split("\n## ").next())
        .expect("driving.md has section 11");
    let row = |name: &str| {
        values
            .lines()
            .find(|l| l.starts_with(&format!("| `{name}` |")))
            .unwrap_or_else(|| panic!("section 11 names {name}"))
            .to_string()
    };
    assert!(
        row("END_POLL").starts_with(&format!("| `END_POLL` | {} s ", END_POLL.as_secs())),
        "{}",
        row("END_POLL")
    );
    assert_eq!(END_POLL, Duration::from_secs(2));
    assert!(
        row("END_SILENT").starts_with(&format!("| `END_SILENT` | {END_SILENT} no-answers")),
        "{}",
        row("END_SILENT")
    );
    assert_eq!(END_SILENT, 6);
}
