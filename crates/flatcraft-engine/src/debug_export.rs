//! The byte log as a file: session log rows or capture records written as
//! Text, CSV or JSONL, and the listing of a job as Text or CSV.
//!
//! Text and CSV have the columns `time_s`, `dir`, `hex` and `meaning`; a
//! marker row has `marker` as its direction and its sentence as its
//! meaning. JSONL writes a byte row exactly as `.bytelog.jsonl` does, so
//! `capture::read_jsonl` reads an export back (it skips the marker lines).
//!
//! No format writes [`JobMarker::machine_id`]. The plotter serial goes in
//! only when [`ExportOptions::serials`] asks for it.

use flatcraft_device::bytelog::{self, Dir};
use flatcraft_device::capture::CaptureRecord;
use flatcraft_device::gpgl::{ListingLine, decode};
use serde::Serialize;

use crate::jobs::log::{JobMarker, LogRow, MarkerEdge, MarkerEnd};
use crate::jobs::state::JobId;

/// The file formats of an export.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportFormat {
    Text,
    Csv,
    Jsonl,
}

impl ExportFormat {
    /// Every format, in the order a choice of them lists them.
    pub const ALL: [ExportFormat; 3] = [Self::Text, Self::Csv, Self::Jsonl];

    /// The format's name as people see it: "Text", "CSV" or "JSONL".
    pub fn label(self) -> &'static str {
        match self {
            Self::Text => "Text",
            Self::Csv => "CSV",
            Self::Jsonl => "JSONL",
        }
    }

    /// For the save dialog's filter: one plain extension ("txt", "csv", "jsonl"). Native dialogs
    /// do not take a dotted extension.
    pub fn filter_ext(self) -> &'static str {
        match self {
            Self::Text => "txt",
            Self::Csv => "csv",
            Self::Jsonl => "jsonl",
        }
    }

    /// The end of the suggested file name: "txt", "csv", "bytelog.jsonl".
    pub fn file_suffix(self) -> &'static str {
        match self {
            Self::Text => "txt",
            Self::Csv => "csv",
            Self::Jsonl => "bytelog.jsonl",
        }
    }
}

/// What goes into an export besides the rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ExportOptions {
    /// Write the plotter serials into the markers. The window always passes false; Part 4's
    /// debug report passes its "add the serials" switch.
    pub serials: bool,
}

/// One row to export: bytes or a marker. From a session log row or a capture record.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ExportRow<'a> {
    Bytes {
        /// Seconds since the log (or capture) started.
        t_s: f64,
        dir: Dir,
        /// USB endpoint address. Session log rows carry the provisional
        /// 0x01/0x82 (also File Output rows); only JSONL writes it.
        ep: u8,
        /// USB device address, when a capture has one.
        dev: Option<u8>,
        bytes: &'a [u8],
    },
    Marker(&'a JobMarker),
}

impl<'a> From<&'a LogRow> for ExportRow<'a> {
    fn from(row: &'a LogRow) -> Self {
        match row {
            LogRow::Bytes { ep, entry, .. } => Self::Bytes {
                // The same expression as `ByteLog::to_jsonl`, so the JSONL
                // lines match to the last digit.
                t_s: entry.t_ms as f64 / 1000.0,
                dir: entry.dir,
                ep: *ep,
                dev: None,
                bytes: &entry.bytes,
            },
            LogRow::Marker(m) => Self::Marker(m),
        }
    }
}

impl<'a> From<&'a CaptureRecord> for ExportRow<'a> {
    fn from(r: &'a CaptureRecord) -> Self {
        Self::Bytes {
            t_s: r.t,
            dir: r.dir,
            ep: r.ep,
            dev: r.device,
            bytes: &r.bytes,
        }
    }
}

/// What the bytes mean: the decoded commands going out ("; " between), "reply <text>" coming in.
/// HPGL going out (see [`hpgl_meaning`]) shows its commands as they are.
pub fn meaning(dir: Dir, bytes: &[u8]) -> String {
    match dir {
        Dir::Out if let Some(text) = hpgl_meaning(bytes) => text,
        Dir::Out => decode(bytes)
            .into_iter()
            .map(|c| c.meaning)
            .collect::<Vec<_>>()
            .join("; "),
        Dir::In => {
            let text: String = bytes
                .iter()
                .map(|&b| match b {
                    0x03 => String::new(),
                    0x20..=0x7e => char::from(b).to_string(),
                    _ => format!("\\x{b:02x}"),
                })
                .collect();
            format!("reply {text}")
        }
    }
}

/// Is `b` a padding byte of HPGL: a space, or the `@` of the Vevor padding.
fn is_padding(b: u8) -> bool {
    matches!(b, b' ' | b'@')
}

/// HPGL bytes going out: their commands split on `;`, CR and LF dropped,
/// "; " between, and trailing padding as "padding (N bytes)". `None` for
/// bytes that are not HPGL: an `ESC` or `ETX`, a byte that is not
/// printable ASCII, CR or LF, or neither a `;` nor only padding. GPGL never
/// holds a `;`, so a GPGL write cut in a long command (no `ETX`) still
/// reads as GPGL.
fn hpgl_meaning(bytes: &[u8]) -> Option<String> {
    let text: Vec<u8> = bytes
        .iter()
        .copied()
        .filter(|b| !matches!(b, b'\r' | b'\n'))
        .collect();
    let hpgl = bytes
        .iter()
        .all(|&b| matches!(b, 0x20..=0x7e | b'\r' | b'\n'))
        && (text.contains(&b';') || (!text.is_empty() && text.iter().all(|&b| is_padding(b))));
    if !hpgl {
        return None;
    }
    let mut parts: Vec<String> = text
        .split(|&b| b == b';')
        .map(|c| String::from_utf8_lossy(c).into_owned())
        .collect();
    // After the last `;`: padding, part of a command, or nothing.
    let rest = parts.pop().unwrap_or_default();
    let mut parts: Vec<String> = parts.into_iter().filter(|c| !c.is_empty()).collect();
    if !rest.is_empty() {
        if rest.bytes().all(is_padding) {
            let n = rest.len();
            parts.push(format!(
                "padding ({n} byte{})",
                if n == 1 { "" } else { "s" }
            ));
        } else {
            parts.push(rest);
        }
    }
    Some(parts.join("; "))
}

/// A marker time (RFC 3339) local to `tz`, to the second. A text that is
/// not a time is shown as it is.
fn local_time(at: &str, tz: &jiff::tz::TimeZone) -> String {
    match at.parse::<jiff::Timestamp>() {
        Ok(ts) => tz.to_datetime(ts).strftime("%Y-%m-%d %H:%M:%S").to_string(),
        Err(_) => at.to_string(),
    }
}

/// "Job #3 \"Rocket tags\" started, step 1 of 2, on Cameo 2 (Silhouette Cameo 2, serial ABC) at 2026-12-18 14:03:22"
pub fn marker_text(m: &JobMarker, tz: &jiff::tz::TimeZone, with_serial: bool) -> String {
    let at = local_time(&m.at, tz);
    let job = format!("Job #{} \"{}\"", m.job.0, m.name);
    match m.edge {
        MarkerEdge::Start => {
            let step = match m.step {
                Some((i, n)) => format!(", step {i} of {n},"),
                None => String::new(),
            };
            let serial = match (&m.serial, with_serial) {
                (Some(s), true) => format!(", serial {s}"),
                _ => String::new(),
            };
            format!(
                "{job} started{step} on {} ({}{serial}) at {at}",
                m.machine, m.plotter
            )
        }
        MarkerEdge::End(end) => format!("{job} ended: {} at {at}", end.word()),
    }
}

/// The JSONL name of an end.
fn end_key(end: MarkerEnd) -> &'static str {
    match end {
        MarkerEnd::Done => "done",
        MarkerEnd::Stopped => "stopped",
        MarkerEnd::Failed => "failed",
        MarkerEnd::CancelledAtPlotter => "cancelled_at_plotter",
    }
}

/// A start marker line. The field order is the key order.
#[derive(Serialize)]
struct StartLine<'a> {
    marker: &'static str,
    at: &'a str,
    job: u64,
    name: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    step: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    steps: Option<usize>,
    machine: &'a str,
    plotter: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    serial: Option<&'a str>,
}

/// An end marker line. The field order is the key order.
#[derive(Serialize)]
struct EndLine<'a> {
    marker: &'static str,
    at: &'a str,
    job: u64,
    name: &'a str,
    end: &'static str,
}

fn marker_jsonl(m: &JobMarker, serials: bool) -> String {
    let line = match m.edge {
        MarkerEdge::Start => serde_json::to_string(&StartLine {
            marker: "start",
            at: &m.at,
            job: m.job.0,
            name: &m.name,
            step: m.step.map(|(i, _)| i),
            steps: m.step.map(|(_, n)| n),
            machine: &m.machine,
            plotter: &m.plotter,
            serial: m.serial.as_deref().filter(|_| serials),
        }),
        MarkerEdge::End(end) => serde_json::to_string(&EndLine {
            marker: "end",
            at: &m.at,
            job: m.job.0,
            name: &m.name,
            end: end_key(end),
        }),
    };
    line.expect("a marker line always serialises")
}

/// A Text field: one line, no tabs, so a row stays one row of four columns.
fn text_field(s: &str) -> String {
    s.replace(['\t', '\n', '\r'], " ")
}

/// A CSV field (RFC 4180): wrapped in `"` with inner `"` doubled when it
/// holds `,`, `"`, `\n` or `\r`.
fn csv_field(s: &str) -> String {
    if s.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}

/// The four columns of a row: time, direction, hex, meaning.
fn columns(row: &ExportRow<'_>, tz: &jiff::tz::TimeZone, opts: ExportOptions) -> [String; 4] {
    match *row {
        ExportRow::Bytes {
            t_s, dir, bytes, ..
        } => [
            format!("{t_s:.3}"),
            match dir {
                Dir::Out => "out",
                Dir::In => "in",
            }
            .to_string(),
            bytelog::hex(bytes),
            meaning(dir, bytes),
        ],
        ExportRow::Marker(m) => [
            String::new(),
            "marker".to_string(),
            String::new(),
            marker_text(m, tz, opts.serials),
        ],
    }
}

/// The rows as one String in `format`. Serial numbers only with `opts.serials`.
pub fn export<'a>(
    rows: impl IntoIterator<Item = ExportRow<'a>>,
    format: ExportFormat,
    tz: &jiff::tz::TimeZone,
    opts: ExportOptions,
) -> String {
    let mut out = String::new();
    match format {
        ExportFormat::Text => {
            out.push_str("time_s\tdir\thex\tmeaning\n");
            for row in rows {
                let cols = columns(&row, tz, opts).map(|c| text_field(&c));
                out.push_str(&cols.join("\t"));
                out.push('\n');
            }
        }
        ExportFormat::Csv => {
            out.push_str("time_s,dir,hex,meaning\r\n");
            for row in rows {
                let cols = columns(&row, tz, opts).map(|c| csv_field(&c));
                out.push_str(&cols.join(","));
                out.push_str("\r\n");
            }
        }
        ExportFormat::Jsonl => {
            for row in rows {
                match row {
                    ExportRow::Bytes {
                        t_s,
                        dir,
                        ep,
                        dev,
                        bytes,
                    } => out.push_str(&bytelog::jsonl_line(t_s, dir, ep, dev, bytes)),
                    ExportRow::Marker(m) => out.push_str(&marker_jsonl(m, opts.serials)),
                }
                out.push('\n');
            }
        }
    }
    out
}

/// The job a row belongs to.
fn job_of(row: &LogRow) -> Option<JobId> {
    match row {
        LogRow::Bytes { job, .. } => *job,
        LogRow::Marker(m) => Some(m.job),
    }
}

/// The rows of job `job`: its byte rows and its markers (by the job id every row carries).
pub fn job_rows<'a>(rows: impl IntoIterator<Item = &'a LogRow>, job: JobId) -> Vec<&'a LogRow> {
    rows.into_iter()
        .filter(|r| job_of(r) == Some(job))
        .collect()
}

/// The jobs the rows hold, oldest first, with their names (from their first marker, else "Job #<n>").
pub fn jobs_in<'a>(rows: impl IntoIterator<Item = &'a LogRow>) -> Vec<(JobId, String)> {
    // Per job: its name, and whether a marker gave it.
    let mut jobs: Vec<(JobId, String, bool)> = Vec::new();
    for row in rows {
        let Some(id) = job_of(row) else {
            continue;
        };
        let marker_name = match row {
            LogRow::Marker(m) => Some(&m.name),
            LogRow::Bytes { .. } => None,
        };
        match jobs.iter_mut().find(|(j, _, _)| *j == id) {
            Some((_, name, named)) => {
                if let (false, Some(n)) = (*named, marker_name) {
                    *name = n.clone();
                    *named = true;
                }
            }
            None => jobs.push(match marker_name {
                Some(n) => (id, n.clone(), true),
                None => (id, format!("Job #{}", id.0), false),
            }),
        }
    }
    jobs.into_iter().map(|(id, name, _)| (id, name)).collect()
}

/// Why a listing has no JSONL form, in plain words: [`listing`] returns it
/// for [`ExportFormat::Jsonl`], so it can be shown as it is.
pub const LISTING_NO_JSONL: &str = "A listing has no bytes and no times, so it has no JSONL form. Use Text or CSV, or export the Byte log tab.";

/// The listing lines as Text ("<command>\t# <note>", the .gpgl.txt shape) or CSV ("command,note").
/// JSONL has no listing shape: Err(LISTING_NO_JSONL).
pub fn listing(lines: &[ListingLine], format: ExportFormat) -> Result<String, &'static str> {
    let mut out = String::new();
    match format {
        // As the File Output transport writes it: one entry per line.
        ExportFormat::Text => out = flatcraft_device::transport::file::listing_text(lines),
        ExportFormat::Csv => {
            out.push_str("command,note\r\n");
            for l in lines {
                out.push_str(&format!(
                    "{},{}\r\n",
                    csv_field(&l.command),
                    csv_field(&l.note)
                ));
            }
        }
        ExportFormat::Jsonl => return Err(LISTING_NO_JSONL),
    }
    Ok(out)
}
