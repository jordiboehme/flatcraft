//! `debug.report` and `debug.report_inline`: the debug report for agents.
//! The snapshot is taken under the session lock; the report is built (and
//! written) off it, see `crate::unlocked`.

use std::path::PathBuf;

use serde::Deserialize;
use serde_json::{Value, json};

use super::command;
use super::project::{CheckedTarget, write_target};
use crate::debug_report::{ReportOptions, Snapshot};
use crate::machines::MachineId;
use crate::session::{CommandError, Origin, Session};

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReportParams {
    /// The .zip file to write. Agents may not write inside the FlatCraft config directory.
    pub path: PathBuf,
    /// Add the active document as design.flatcraft. Default false. Only when the person asked for it.
    #[serde(default)]
    pub include_design: bool,
    /// Keep the plotters' serial numbers. Default false. Only when the person asked for it.
    #[serde(default)]
    pub include_serials: bool,
    /// The machine the report is about (an id from machines.list). Default: the machine of the document's plotter.
    pub machine_id: Option<String>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct InlineParams {
    /// How many of the newest byte-log rows to return, as text. Default 200, at most 2000.
    #[schemars(range(min = 0, max = 2000))]
    pub rows: Option<u32>,
    /// Keep the plotters' serial numbers. Default false. Only when the person asked for it.
    #[serde(default)]
    pub include_serials: bool,
    /// The machine the report is about (an id from machines.list). Default: the machine of the document's plotter.
    pub machine_id: Option<String>,
}

/// How many byte-log rows `debug.report_inline` returns by default.
pub const INLINE_ROWS_DEFAULT: u32 = 200;

/// How many byte-log rows `debug.report_inline` returns at most.
pub const INLINE_ROWS_MAX: u32 = 2000;

/// True for the two report commands, which `crate::unlocked` builds off
/// the session lock.
pub fn is_report(id: &str) -> bool {
    matches!(id, "debug.report" | "debug.report_inline")
}

/// The machine a report is about, checked: an unknown id is refused with
/// the wording of `machines.set_folder`.
fn machine(s: &Session, id: Option<String>) -> Result<Option<MachineId>, CommandError> {
    let Some(id) = id else {
        return Ok(None);
    };
    let id = MachineId(id);
    if s.machines.get(&id).is_none() {
        return Err(CommandError::NotFound(format!(
            "There is no machine with the id '{}'. machines.list names them.",
            id.0
        )));
    }
    Ok(Some(id))
}

/// A report command checked and snapshot under the session lock: the heavy
/// part ([`Prepared::finish`]) runs without it.
pub(crate) enum Prepared {
    Report {
        snapshot: Snapshot,
        path: PathBuf,
        target: CheckedTarget,
    },
    Inline {
        snapshot: Snapshot,
        rows: usize,
    },
}

/// Parses and checks the params of the report command `id`, checks the
/// target file, and takes the snapshot. Cheap: no file is read and no USB
/// is listed.
pub(crate) fn prepare(
    s: &Session,
    id: &str,
    params: Value,
    origin: Origin,
) -> Result<Prepared, CommandError> {
    if id == "debug.report" {
        let p: ReportParams = super::parse(params)?;
        prepare_report(s, p, origin)
    } else {
        let p: InlineParams = super::parse(params)?;
        prepare_inline(s, p)
    }
}

fn prepare_report(s: &Session, p: ReportParams, origin: Origin) -> Result<Prepared, CommandError> {
    let machine = machine(s, p.machine_id)?;
    let target = write_target(&p.path, &s.config_dir, origin)?;
    let snapshot = Snapshot::take(
        s,
        machine.as_ref(),
        ReportOptions {
            include_design: p.include_design,
            include_serials: p.include_serials,
        },
    )?;
    Ok(Prepared::Report {
        snapshot,
        path: p.path,
        target,
    })
}

fn prepare_inline(s: &Session, p: InlineParams) -> Result<Prepared, CommandError> {
    // Both paths check the schema's range first; this only guards the cap.
    let rows = p.rows.unwrap_or(INLINE_ROWS_DEFAULT);
    if rows > INLINE_ROWS_MAX {
        return Err(CommandError::InvalidParams(format!(
            "rows must be from 0 to {INLINE_ROWS_MAX}; it was {rows}"
        )));
    }
    let machine = machine(s, p.machine_id)?;
    let snapshot = Snapshot::take(
        s,
        machine.as_ref(),
        ReportOptions {
            include_design: false,
            include_serials: p.include_serials,
        },
    )?;
    Ok(Prepared::Inline {
        snapshot,
        rows: rows as usize,
    })
}

impl Prepared {
    /// Builds the report and, for `debug.report`, writes the zip to the
    /// checked target. Needs no session.
    pub(crate) fn finish(self) -> Result<Value, CommandError> {
        match self {
            Prepared::Report {
                snapshot,
                path,
                target,
            } => {
                let report = snapshot.build();
                let zip = report.to_zip()?;
                target.write(&zip).map_err(|e| {
                    CommandError::Failed(format!("cannot write {}: {e}", path.display()))
                })?;
                let mut out = json!({ "path": path, "bytes": zip.len() });
                if let (Some(out), Value::Object(summary)) = (out.as_object_mut(), report.summary())
                {
                    out.extend(summary);
                }
                Ok(out)
            }
            Prepared::Inline { snapshot, rows } => {
                let (report, log) = snapshot.build_inline(rows);
                Ok(json!({ "report": report.json, "byte_log": log }))
            }
        }
    }
}

fn run_report(s: &mut Session, p: ReportParams, origin: Origin) -> Result<Value, CommandError> {
    prepare_report(s, p, origin)?.finish()
}

fn run_inline(s: &mut Session, p: InlineParams, _: Origin) -> Result<Value, CommandError> {
    prepare_inline(s, p)?.finish()
}

command!(
    DebugReport,
    id: "debug.report",
    title: "Save debug report",
    mutates: false,
    params: ReportParams,
    run: run_report,
    description: "Writes a debug report: a .zip the person can attach to a bug report when something went wrong with a plotter or a job. It holds report.json (FlatCraft's version and build, the system, the document's plotter, mat and step materials, the machines, the USB plotters seen now, the last 20 jobs of this session and a status timeline per job), the byte log of this session (bytelog.jsonl and bytelog.txt: every byte sent to and read from a plotter, with what it means), listing.txt (the last job sent from the active document, when there was one) and cutlog-tail.jsonl (the newest 20 cut log lines). Left out by default: the plotters' serial numbers (include_serials keeps them) and the design file (include_design adds the active document as design.flatcraft, which shows the design). Always cleaned: the home folder is written as ~, the names the person gave machines, own plotter presets and own materials become placeholders like \"machine 1\", and material notes are dropped. Document and job names stay. Set include_serials or include_design only when the person asked for it. machine_id picks the machine the report is about (an id from machines.list; default the machine of the document's plotter; an unknown id is refused). It changes nothing in FlatCraft: no document, setting, machine or cut log. Agents may not write inside the FlatCraft config directory. debug.report_inline shows the same report without writing a file. Returns {path, bytes (the size of the zip), files (the entries), byte_log_rows, jobs, cut_log_entries, left_out: [\"serial numbers\", \"design file\"] (what the switches left out), notes: [text] (what is missing and why)}.",
);

command!(
    DebugReportInline,
    id: "debug.report_inline",
    title: "Debug report (inline)",
    mutates: false,
    params: InlineParams,
    run: run_inline,
    description: "Returns the debug report that debug.report writes, without writing a file: report.json as report, cleaned the same way (no serial numbers unless include_serials, the home folder as ~, the person's own names of machines, presets and materials as placeholders, no material notes), and the newest rows of this session's byte log as text. rows is how many (default 200, at most 2000; more is refused with \"rows must be from 0 to 2000; it was <n>\"). machine_id picks the machine the report is about (an id from machines.list; default the machine of the document's plotter; an unknown id is refused). There is no design file here. Set include_serials only when the person asked for it. It changes nothing. Returns {report (the report.json object), byte_log: {rows_total (rows in the session log), rows_returned, text (a header line \"time_s dir hex meaning\", tab-separated, then one line per row, oldest first: time in seconds, out, in or marker, the bytes in hex, and what they mean)}}.",
);
