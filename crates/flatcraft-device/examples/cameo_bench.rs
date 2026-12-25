//! Bench tool for the Cameo 2 corner-speed tests T1 to T16
//! (T1 to T8: `docs/protocol/research/corner-speed-cutters.md` section 6.1, checklist
//! `docs/protocol/bench/corner-speed-cameo2.md`). A developer tool, not part
//! of the app.
//!
//! - `list`: the jobs, one line each.
//! - `print <job>`: the job bytes, one command per line. No USB.
//! - `send <job>`: sends one job to the Cameo 2 (`0b4d:112b`) through the
//!   library's own path (`CheckedJob`, `MachineTransport`, which runs
//!   `gpgl_driver` for Cameo12) and prints a timeline.
//!
//! - `roll-files <folder>`: writes the jobs of the bench test for the end of a
//!   job on a roll into a folder that is there. No USB.
//! - `send-file <file>`: sends one of these files, the same way as `send`.
//!
//! Options: `--tool pen|blade` and `--force <n>` where the test does not fix
//! them.
//!
//! Run: `cargo run -p flatcraft-device --example cameo_bench -- list`
//!
//! The job builders live in `tests/bench/mod.rs`, so the normal test suite
//! checks every job (`tests/bench_jobs.rs`).

#[path = "../tests/bench/mod.rs"]
mod bench;

use std::io::BufRead;
use std::path::Path;
use std::process::ExitCode;
use std::sync::{Arc, Mutex};

use bench::{BenchJob, Options, Tool};
use flatcraft_device::bytelog::{ByteLog, Dir, LogEntry};
use flatcraft_device::driver::{CAMEO12_MAX, END_POLL};
use flatcraft_device::gpgl::{CheckedJob, EmittedJob, check_safe};
use flatcraft_device::link::system_finder;
use flatcraft_device::{
    Checkpoint, GpglDialect, JobLanguage, MachineTransport, RunControl, Transport, TransportError,
};

/// The Cameo 2 on USB.
const VID: u16 = 0x0b4d;
const PID: u16 = 0x112b;

const USAGE: &str = "Usage:
  cameo_bench list
  cameo_bench print <job> [--tool pen|blade] [--force <n>]
  cameo_bench send <job> [--tool pen|blade] [--force <n>]
  cameo_bench roll-files <folder>
  cameo_bench send-file <file>

Run with: cargo run -p flatcraft-device --example cameo_bench -- <command>";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(code) => code,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

fn run(args: &[String]) -> Result<ExitCode, String> {
    let Some(command) = args.first() else {
        return Err(USAGE.into());
    };
    match command.as_str() {
        "list" => {
            print!("{}", bench::list_text());
            println!(
                "\nT2 is the same job as t1 (watch line 1). T7 is left out: see the checklist."
            );
            Ok(ExitCode::SUCCESS)
        }
        "print" | "send" => {
            let Some(name) = args.get(1) else {
                return Err(USAGE.into());
            };
            let opts = options(&args[2..])?;
            let job = bench::build(name, &opts)?;
            let checked = checked(job.spec.name, &job.bytes)?;
            if command == "print" {
                print_job(&job);
                Ok(ExitCode::SUCCESS)
            } else {
                describe(&job);
                send(
                    job.spec.name,
                    &format!("the {} and the mat", job.load()),
                    &checked,
                )
            }
        }
        "roll-files" => {
            let [folder] = &args[1..] else {
                return Err(USAGE.into());
            };
            roll_files(Path::new(folder))
        }
        "send-file" => {
            let [file] = &args[1..] else {
                return Err(USAGE.into());
            };
            let bytes = std::fs::read(file).map_err(|e| format!("{file}: {e}"))?;
            let checked = checked(file, &bytes)?;
            println!("File:      {file}");
            send(file, "the pen and the paper", &checked)
        }
        "help" | "--help" | "-h" => {
            println!("{USAGE}");
            Ok(ExitCode::SUCCESS)
        }
        other => Err(format!("Unknown command \"{other}\".\n\n{USAGE}")),
    }
}

fn options(args: &[String]) -> Result<Options, String> {
    let mut opts = Options::default();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let mut value = || {
            it.next()
                .ok_or_else(|| format!("{a} needs a value.\n\n{USAGE}"))
        };
        match a.as_str() {
            "--tool" => {
                opts.tool = Some(match value()?.as_str() {
                    "pen" => Tool::Pen,
                    "blade" => Tool::Blade,
                    v => return Err(format!("--tool takes pen or blade, not \"{v}\".")),
                });
            }
            "--force" => {
                let v = value()?;
                opts.force =
                    Some(v.parse().map_err(|_| {
                        format!("--force takes a number from 1 to 33, not \"{v}\".")
                    })?);
            }
            "--write-size" => {
                return Err(format!(
                    "T7 is left out: the library's Cameo12 driver writes at most {CAMEO12_MAX} bytes at a time, whatever the link allows, and this tool does not change the library."
                ));
            }
            other => return Err(format!("Unknown option \"{other}\".\n\n{USAGE}")),
        }
    }
    Ok(opts)
}

/// The job through the library's own safety check: `check_safe` (Cameo12
/// allowlist, ends with `H` or the feed block) and `CheckedJob::check`.
fn checked(name: &str, bytes: &[u8]) -> Result<CheckedJob, String> {
    check_safe(bytes).map_err(|e| format!("{name}: {e}"))?;
    CheckedJob::check(EmittedJob {
        bytes: bytes.to_vec(),
        listing: vec![],
        collapsed: vec![],
        language: JobLanguage::Gpgl(GpglDialect::Cameo12),
    })
    .map_err(|e| format!("{name}: {e}"))
}

/// Writes every file of [`bench::roll::FILES`] and a listing beside it.
fn roll_files(folder: &Path) -> Result<ExitCode, String> {
    for f in bench::roll::FILES {
        let job = bench::roll::job(f.end);
        checked(f.name, &job.bytes)?;
        let listing: String = job
            .listing
            .iter()
            .map(|l| format!("{:<44}{}\n", l.command, l.note))
            .collect();
        for (name, data) in [
            (format!("{}.gpgl", f.name), job.bytes),
            (format!("{}.txt", f.name), listing.into_bytes()),
        ] {
            let path = folder.join(name);
            std::fs::write(&path, data).map_err(|e| format!("{}: {e}", path.display()))?;
            println!("{}", path.display());
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn describe(job: &BenchJob) {
    let s = &job.spec;
    println!("Job:       {} ({})", s.name, s.test);
    println!("What:      {}", s.summary);
    println!("Load:      {}", job.load());
    println!(
        "Area:      {}, {} (mm from the top-left corner of the mat)",
        s.sheet.describe(),
        job.area.describe()
    );
    println!("Expected:  {}", s.expect);
    println!(
        "Model:     {:.1} s tool down if every speed change works, {:.1} s if only the first speed counts",
        job.model_s, job.model_first_only_s
    );
    println!("           (provisional time model: 10 mm/s per speed step, moves not counted)");
    println!(
        "Intake:    {} bytes take about {:.1} s to arrive at {} bytes per second (bench check B)",
        job.bytes.len(),
        job.intake_s(),
        bench::INTAKE_BPS
    );
    println!("Watch:     {}", s.watch);
    for note in &job.notes {
        println!("{note}");
    }
}

fn print_job(job: &BenchJob) {
    describe(job);
    println!("Safety:    passed (Cameo12 allowlist, ends with H)");
    println!();
    for line in &job.listing {
        println!("{line}");
    }
    println!();
    println!("{} commands, {} bytes.", job.listing.len(), job.bytes.len());
}

/// What a status answer means (gpgl.md section 4 and 7, driving.md
/// sections 7 and 8).
fn meaning(answer: &str) -> &'static str {
    match answer {
        "0" => "ready",
        "1" => "moving",
        "2" => "no media (a Cameo 2 never says this)",
        "3" => {
            "paused on the touchscreen, or the first answers of a cancel. Resume goes on. After a cancel press Eject before the next job."
        }
        "4" => {
            "cancelled on the touchscreen while the knife cut. Press Eject on the plotter before the next job."
        }
        _ => "unknown, not ready",
    }
}

/// The timeline, fed by the byte log as each write returns and each answer
/// comes in.
#[derive(Default)]
struct Timeline {
    /// Log time of the first job write.
    t0: Option<u64>,
    question_open: bool,
    last: Option<String>,
    bytes: usize,
    home_out: bool,
    /// Log time of the first `0` after the write with `H`.
    zero_at: Option<u64>,
    saw_pause_or_cancel: bool,
}

impl Timeline {
    fn stamp(&self, t: u64) -> String {
        match self.t0 {
            Some(t0) => format!("{:>8} ms", t.saturating_sub(t0)),
            None => "  before".to_string(),
        }
    }

    fn entry(&mut self, e: &LogEntry) {
        match e.dir {
            Dir::Out if e.bytes == b"\x1b\x05" => self.question_open = true,
            Dir::Out => {
                if self.t0.is_none() {
                    self.t0 = Some(e.t_ms);
                }
                self.bytes += e.bytes.len();
                let home = e.bytes.ends_with(b"H\x03");
                self.home_out |= home;
                println!(
                    "{}  write {} bytes ({} so far){}",
                    self.stamp(e.t_ms),
                    e.bytes.len(),
                    self.bytes,
                    if home { ", the last one, with H" } else { "" }
                );
            }
            Dir::In if self.question_open => {
                self.question_open = false;
                let text =
                    String::from_utf8_lossy(e.bytes.strip_suffix(b"\x03").unwrap_or(&e.bytes))
                        .into_owned();
                if self.last.as_deref() != Some(text.as_str()) {
                    println!(
                        "{}  status {text:?}: {}",
                        self.stamp(e.t_ms),
                        meaning(&text)
                    );
                }
                if text == "3" || text == "4" {
                    self.saw_pause_or_cancel = true;
                }
                if text == "0" && self.home_out && self.zero_at.is_none() {
                    self.zero_at = Some(e.t_ms);
                }
                self.last = Some(text);
            }
            Dir::In => println!(
                "{}  dropped {} old bytes from the plotter before a question",
                self.stamp(e.t_ms),
                e.bytes.len()
            ),
        }
    }
}

/// Never stops on its own: the person stops a job on the touchscreen.
struct Ctl;

impl RunControl for Ctl {
    fn progress(&mut self, _done: f64) {}

    fn checkpoint(&mut self) -> Checkpoint {
        Checkpoint::Go
    }
}

/// Sends `checked`, called `name`, once the person has put in `load`.
fn send(name: &str, load: &str, checked: &CheckedJob) -> Result<ExitCode, String> {
    println!("Bytes:     {}", checked.bytes.len());
    println!();
    let finder = system_finder();
    let found: Vec<_> = finder
        .find()
        .into_iter()
        .filter(|f| f.vid == VID && f.pid == PID)
        .collect();
    let first = match found.as_slice() {
        [] => {
            return Err(format!(
                "No Cameo 2 ({VID:04x}:{PID:04x}) found on USB. Nothing was sent."
            ));
        }
        [one] => one.clone(),
        _ => {
            return Err(
                "More than one Cameo 2 is connected. Connect only the one for the bench. Nothing was sent."
                    .into(),
            );
        }
    };
    println!(
        "Plotter:   {:04x}:{:04x} at {} (serial {})",
        first.vid,
        first.pid,
        first.port,
        first.serial.as_deref().unwrap_or("none")
    );
    println!();
    println!("Load {load}, then press Enter to send.");
    println!("Ctrl-C now sends nothing. After Enter stop only on the plotter's touchscreen");
    println!(
        "(pause or cancel): Ctrl-C during a write can leave part of a command in the plotter."
    );
    let mut line = String::new();
    match std::io::stdin().lock().read_line(&mut line) {
        Ok(0) | Err(_) => {
            println!("No Enter. Nothing was sent.");
            return Ok(ExitCode::FAILURE);
        }
        Ok(_) => {}
    }
    let link = match finder.open(&first) {
        Ok(link) => link,
        Err(e) => {
            return Err(format!(
                "Could not open the plotter: {e}\nClose FlatCraft (and Silhouette Studio) first. Nothing was sent."
            ));
        }
    };
    if !link.info().can_read {
        return Err(
            "This connection cannot read the plotter's answers, so the tool cannot time the job. Nothing was sent."
                .into(),
        );
    }
    let timeline = Arc::new(Mutex::new(Timeline::default()));
    let sink_state = Arc::clone(&timeline);
    let mut log = ByteLog::new().with_sink(Arc::new(move |_ep, e: &LogEntry| {
        sink_state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .entry(e);
    }));
    println!();
    println!("Time from the first job write. A status line shows each change.");
    let mut transport = MachineTransport::new(link);
    let result = transport.send_job(checked, name, &mut log, &mut Ctl);
    let t = timeline
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    println!();
    let code = match result {
        Ok(report) => {
            println!("Done: {} bytes sent.", report.bytes_sent);
            match (t.t0, t.zero_at) {
                (Some(t0), Some(z)) if report.end_confirmed => {
                    let ms = z.saturating_sub(t0);
                    println!(
                        "Total: {ms} ms ({:.1} s) from the first write to the final 0.",
                        ms as f64 / 1000.0
                    );
                    println!(
                        "The plotter is asked every {} s after the last write, so the total can be up to {} s longer than the cut. Take line times from the video.",
                        END_POLL.as_secs(),
                        END_POLL.as_secs()
                    );
                }
                _ => println!(
                    "The plotter did not confirm the end with a 0, so there is no total time."
                ),
            }
            ExitCode::SUCCESS
        }
        Err(TransportError::CancelledAtPlotter) => {
            println!("The job was cancelled on the plotter's touchscreen.");
            println!("Press Eject on the plotter before the next job.");
            ExitCode::FAILURE
        }
        Err(e) => {
            println!("Result: {e}");
            ExitCode::FAILURE
        }
    };
    if t.saw_pause_or_cancel {
        println!(
            "The plotter reported a pause or a cancel. If it was a cancel, press Eject before the next job."
        );
    }
    Ok(code)
}
