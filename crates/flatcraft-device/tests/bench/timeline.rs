//! What the bench tool prints while a job runs, and before a job from a file
//! goes out. Here and not in the example, so the test suite runs it without
//! a plotter.

use flatcraft_device::bytelog::{Dir, LogEntry};
use flatcraft_device::gpgl::CheckedJob;

/// Device units of a Cameo 2 per mm.
const UNITS_PER_MM: f64 = 20.0;

/// The box, the speed and the force of a job from a file, read back from its
/// bytes. A file whose bytes do not say for sure what they do is refused.
pub fn facts_text(name: &str, job: &CheckedJob) -> Result<String, String> {
    let f = job.facts(false).ok_or_else(|| {
        format!("{name}: the bytes do not say for sure where the job moves. Nothing was sent.")
    })?;
    let mm = |[from, to]: [u32; 2]| {
        let mm = |v| f64::from(v) / UNITS_PER_MM;
        format!("{} to {} mm", mm(from), mm(to))
    };
    let list = |v: Vec<String>| match v.is_empty() {
        true => "not in the file".to_string(),
        false => v.join(", "),
    };
    Ok(format!(
        "Box:       feed {}, across {}\nSpeed:     {}\nForce:     {}\n",
        mm(f.y),
        mm(f.x),
        list(f.speeds.iter().map(ToString::to_string).collect()),
        list(f.forces.iter().map(ToString::to_string).collect()),
    ))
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
pub struct Timeline {
    /// How long the job is: the write that reaches it is the last one,
    /// whatever the job ends with.
    job_len: usize,
    /// Log time of the first job write.
    pub t0: Option<u64>,
    question_open: bool,
    last: Option<String>,
    bytes: usize,
    /// Log time of the first `0` after the last write.
    pub zero_at: Option<u64>,
    pub saw_pause_or_cancel: bool,
}

impl Timeline {
    pub fn new(job_len: usize) -> Self {
        Self {
            job_len,
            t0: None,
            question_open: false,
            last: None,
            bytes: 0,
            zero_at: None,
            saw_pause_or_cancel: false,
        }
    }

    fn all_out(&self) -> bool {
        self.bytes >= self.job_len
    }

    fn stamp(&self, t: u64) -> String {
        match self.t0 {
            Some(t0) => format!("{:>8} ms", t.saturating_sub(t0)),
            None => "  before".to_string(),
        }
    }

    /// Takes one entry of the log. The line to print for it.
    pub fn entry(&mut self, e: &LogEntry) -> Option<String> {
        match e.dir {
            Dir::Out if e.bytes == b"\x1b\x05" => {
                self.question_open = true;
                None
            }
            Dir::Out => {
                self.t0.get_or_insert(e.t_ms);
                self.bytes += e.bytes.len();
                Some(format!(
                    "{}  write {} bytes ({} so far){}",
                    self.stamp(e.t_ms),
                    e.bytes.len(),
                    self.bytes,
                    if self.all_out() { ", the last one" } else { "" }
                ))
            }
            Dir::In if self.question_open => {
                self.question_open = false;
                let text =
                    String::from_utf8_lossy(e.bytes.strip_suffix(b"\x03").unwrap_or(&e.bytes))
                        .into_owned();
                if text == "3" || text == "4" {
                    self.saw_pause_or_cancel = true;
                }
                if text == "0" && self.all_out() {
                    self.zero_at.get_or_insert(e.t_ms);
                }
                let line = (self.last.as_deref() != Some(text.as_str())).then(|| {
                    format!(
                        "{}  status {text:?}: {}",
                        self.stamp(e.t_ms),
                        meaning(&text)
                    )
                });
                self.last = Some(text);
                line
            }
            Dir::In => Some(format!(
                "{}  dropped {} old bytes from the plotter before a question",
                self.stamp(e.t_ms),
                e.bytes.len()
            )),
        }
    }
}
