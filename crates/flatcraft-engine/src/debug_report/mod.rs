//! The debug report: a zip a person can attach to an issue. This module
//! holds the build id, the system line, the redactor every report text
//! goes through, and the report itself: [`Snapshot::take`] copies the
//! session under its lock, [`Snapshot::build`] does the rest off it, and
//! [`Report::to_zip`] writes the zip.

pub mod collect;
pub mod redact;
pub mod timeline;

use std::collections::BTreeSet;
use std::io::Write;
use std::path::PathBuf;
use std::sync::Arc;

use flatcraft_device::link::Finder;
use serde::Deserialize;
use serde_json::{Value, json};

pub use redact::{MIN_TEXT_NEEDLE, Redactor, SERIAL_MARK};

use crate::cutlog;
use crate::debug_export::{self, ExportFormat as LogFormat, ExportOptions, ExportRow};
use crate::job::JobResult;
use crate::jobs::JobView;
use crate::jobs::log::LogRow;
use crate::machines::MachineId;
use crate::session::{CommandError, Session};
use collect::{MachineCopy, Names, OwnPreset};

/// The build id: `FLATCRAFT_BUILD` at compile time (a release build sets
/// it for the whole build step), else "dev".
pub const BUILD: &str = match option_env!("FLATCRAFT_BUILD") {
    Some(b) => b,
    None => "dev",
};

/// The system FlatCraft runs on, as the bug form's "System" field shows
/// it: "macOS aarch64".
pub fn system_line() -> String {
    format!(
        "{} {}",
        match std::env::consts::OS {
            "macos" => "macOS",
            "windows" => "Windows",
            "linux" => "Linux",
            other => other,
        },
        std::env::consts::ARCH
    )
}

/// The file name of a report made on `date` (`YYYY-MM-DD`).
pub fn file_name(date: &str) -> String {
    format!("flatcraft-debug-report-{date}.zip")
}

/// How many cut log lines the report holds (the newest).
pub const CUT_LOG_TAIL: usize = 20;

/// How many jobs of the session the report holds (the newest).
pub const JOBS_KEPT: usize = 20;

/// The shape of `report.json`; it goes up when a key changes meaning.
pub const REPORT_VERSION: u32 = 1;

/// Which USB devices the report lists.
pub const USB_SCOPE: &str =
    "Silhouette vendor ids and the printer-class HPGL cutter ids 0483:5750 and 7447:5419";

/// The note of a report whose design file holds files that were not
/// cleaned: pictures, PDFs, and SVG, DXF or text files that are not UTF-8.
/// Only the text files FlatCraft could read are cleaned.
pub const DESIGN_PICTURES_NOTE: &str = "Only text files inside design.flatcraft that FlatCraft could read, like SVG, were cleaned of your home folder and names; other files, like pictures and PDFs, are kept as they are.";

/// What `report.json` calls itself.
pub const FORMAT: &str = "flatcraft-debug-report";

/// The two switches of a report. Both are off by default.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, schemars::JsonSchema)]
#[serde(default)]
pub struct ReportOptions {
    /// Put the active document in as design.flatcraft. It shows the design.
    pub include_design: bool,
    /// Keep the plotter serial numbers.
    pub include_serials: bool,
}

/// Everything a report needs, copied under the session lock. Only cheap
/// clones: no file and no USB is touched.
pub struct Snapshot {
    created: String,
    rows: Vec<LogRow>,
    machines: Vec<MachineCopy>,
    own_presets: Vec<OwnPreset>,
    system_presets: BTreeSet<String>,
    focus: Option<MachineId>,
    document: Value,
    /// Each step: its name, tool, own material (id and name) and what it
    /// resolved to.
    materials: Vec<StepMaterial>,
    jobs: Vec<JobView>,
    last_sent: Option<Arc<JobResult>>,
    design: Option<Result<Vec<u8>, String>>,
    config_dir: PathBuf,
    home_dir: Option<PathBuf>,
    finder: Arc<dyn Finder>,
    options: ReportOptions,
}

struct StepMaterial {
    step: String,
    tool: flatcraft_core::document::Tool,
    /// The step's own material, also one that is gone: id and name.
    own: Option<(String, String)>,
    resolved: Result<Value, String>,
}

/// A built report: `report.json` and the other entries, all redacted.
#[derive(Debug, Clone)]
pub struct Report {
    /// `report.json`.
    pub json: Value,
    /// The other entries, in zip order.
    pub files: Vec<(String, Vec<u8>)>,
}

impl Snapshot {
    /// Copies what the report needs from `s`. The report is about
    /// `machine`, else the machine of the active document's plotter.
    pub fn take(
        s: &Session,
        machine: Option<&MachineId>,
        opts: ReportOptions,
    ) -> Result<Self, CommandError> {
        if let Some(id) = machine
            && s.machines.get(id).is_none()
        {
            return Err(CommandError::NotFound(format!("machine {}", id.0)));
        }
        let doc = s.doc();
        let d = &doc.document;
        let focus = machine.cloned().or_else(|| {
            let to = s.destination(doc.id()).ok()?;
            to.machine.map(|m| m.id)
        });
        // The developer presets (the test machine) are left out of
        // `plotters()`, but a machine may use one.
        let mut infos = s.profiles.plotters();
        infos.extend(s.profiles.developer_plotters());
        let system_presets: BTreeSet<String> = infos
            .iter()
            .filter(|i| i.system)
            .map(|i| i.id.clone())
            .collect();
        let machines = s
            .machines
            .list
            .iter()
            .map(|m| {
                let own = infos
                    .iter()
                    .any(|i| i.id == m.profile_id && !i.system && !i.simulator);
                MachineCopy {
                    machine: m.clone(),
                    preset: s.profiles.plotter(&m.profile_id).ok(),
                    own_preset: own,
                    modified_fields: if own {
                        s.profiles.modified_plotter_fields(&m.profile_id)
                    } else {
                        Vec::new()
                    },
                    given_tool_names: (m.tools.iter())
                        .map(|t| t.has_given_name(&s.materials.data))
                        .collect(),
                }
            })
            .collect();
        let own_presets = infos
            .iter()
            .filter(|i| !i.system && !i.simulator)
            .map(|i| {
                let profile = s.profiles.plotter(&i.id).ok();
                let parent = i
                    .inherits
                    .as_deref()
                    .and_then(|p| s.profiles.plotter(p).ok())
                    .map(|p| collect::marker_plotter(&p));
                let marker = profile
                    .map(|p| collect::marker_plotter(&p))
                    .filter(|m| Some(m) != parent.as_ref());
                OwnPreset {
                    id: i.id.clone(),
                    name: i.name.clone(),
                    marker,
                }
            })
            .collect();
        let materials = d
            .job
            .steps
            .iter()
            .map(|step| StepMaterial {
                step: step.name.clone(),
                tool: step.tool,
                own: step
                    .material_id
                    .starts_with(flatcraft_materials::own::OWN_PREFIX)
                    .then(|| (step.material_id.clone(), step.material_name.clone())),
                resolved: s
                    .resolve_step(d, step)
                    .map(|m| serde_json::to_value(m).unwrap_or(Value::Null))
                    .map_err(|e| e.to_string()),
            })
            .collect();
        let mut jobs = s.jobs.jobs();
        jobs.drain(..jobs.len().saturating_sub(JOBS_KEPT));
        let design = opts.include_design.then(|| {
            let d = crate::handwriting::hands::unnamed(d, s.handwriter.built_in_name());
            flatcraft_core::project::to_archive(&d, None)
                .and_then(|a| a.to_bytes())
                .map_err(|e| e.to_string())
        });
        Ok(Self {
            created: cutlog::now(),
            rows: s
                .jobs
                .with_log(|l| l.rows().map(|(_, r)| r.clone()).collect::<Vec<LogRow>>()),
            machines,
            own_presets,
            system_presets,
            focus,
            document: json!({
                "plotter_id": d.job.plotter_id,
                "media_id": d.job.media_id,
                "steps": d.job.steps.len(),
                "objects": d.objects.len(),
            }),
            materials,
            jobs,
            last_sent: doc.last_sent().cloned(),
            design,
            config_dir: s.config_dir.clone(),
            home_dir: s.home_dir.clone(),
            finder: crate::devices::lock(&s.devices).finder(),
            options: opts,
        })
    }

    /// Builds the report off the session lock: reads the cut log, lists
    /// the USB plotters, renders the byte log and redacts every text.
    pub fn build(self) -> Report {
        self.build_with(None).0
    }

    /// [`Snapshot::build`], and the newest `rows` rows of the byte log as
    /// text (Part 3's `Text` format, markers rewritten), cleaned by the same
    /// redactor as every entry of the zip.
    pub fn build_inline(self, rows: usize) -> (Report, InlineLog) {
        let (report, log) = self.build_with(Some(rows));
        (report, log.expect("asked for the rows"))
    }

    fn build_with(self, inline_rows: Option<usize>) -> (Report, Option<InlineLog>) {
        let opts = self.options;
        let serials = opts.include_serials;
        let mut notes: Vec<String> = Vec::new();
        let mut names = Names::new(
            Redactor::new(self.home_dir.as_deref()),
            &self.machines,
            &self.own_presets,
            self.system_presets.clone(),
        );

        // USB, listed now.
        let (devices, usb_error) = match self.finder.try_find() {
            Ok(found) => (found, None),
            Err(e) => (Vec::new(), Some(e.to_string())),
        };
        if !serials {
            let all = self
                .machines
                .iter()
                .filter_map(|c| c.machine.serial.as_deref())
                .chain(devices.iter().filter_map(|f| f.serial.as_deref()));
            for serial in all {
                names.serial(serial);
            }
        }
        match &usb_error {
            Some(_) => notes.push("The USB listing failed, see usb.error.".into()),
            None if devices.is_empty() => {
                notes.push("No plotter on USB: FlatCraft sees no cutter it knows on USB.".into())
            }
            None => {}
        }
        let usb_devices: Vec<Value> = devices
            .iter()
            .map(|f| {
                json!({
                    "vid": format!("0x{:04x}", f.vid),
                    "pid": format!("0x{:04x}", f.pid),
                    "manufacturer": f.strings.manufacturer,
                    "product": f.strings.product,
                    "serial": f.serial.as_ref().filter(|_| serials),
                })
            })
            .collect();

        // Materials: the own ones first get their numbers.
        let mut materials = Vec::new();
        for (i, m) in self.materials.iter().enumerate() {
            if let Some((id, name)) = &m.own {
                names.own_material(id, name);
            }
            let material = match &m.resolved {
                Ok(v) => collect::material(&mut names, v.clone()),
                Err(e) => {
                    notes.push(format!(
                        "The material of step {} could not be read: {e}",
                        i + 1
                    ));
                    Value::Null
                }
            };
            let step = names.step(&m.step);
            materials.push(json!({ "step": step, "tool": m.tool, "material": material }));
        }

        // The cut log tail: its own presets and materials are needles
        // before any text is redacted.
        let log = cutlog::read(&self.config_dir);
        let tail = &log.entries[log.entries.len().saturating_sub(CUT_LOG_TAIL)..];
        for e in tail {
            collect::note_cut_entry(&mut names, e);
        }
        if log.entries.is_empty() {
            notes.push("The cut log is empty.".into());
        }
        notes.extend(log.plain_diagnostics.iter().cloned());
        let tail_lines: Vec<Value> = tail
            .iter()
            .map(|e| collect::cut_entry(&mut names, e))
            .collect();

        // Every own or deleted preset id the session names is mapped
        // before any text is rendered, so its needle is known to all.
        let machines: Vec<Value> = self
            .machines
            .iter()
            .map(|c| collect::machine(&mut names, c, self.focus.as_ref(), serials))
            .collect();
        let jobs = collect::jobs(&mut names, &self.jobs);
        let mut document = self.document;
        if let Some(id) = document["plotter_id"].as_str().map(str::to_string) {
            document["plotter_id"] = json!(names.preset_id(&id));
        }

        // The byte log, its markers rewritten.
        let rows = collect::markers_rewritten(&mut names, &self.rows, serials);
        if rows.is_empty() {
            notes.push("The byte log is empty: nothing went to a plotter in this session.".into());
        }
        let render = |format| {
            names.redactor.text(&debug_export::export(
                rows.iter().map(ExportRow::from),
                format,
                &jiff::tz::TimeZone::UTC,
                ExportOptions { serials },
            ))
        };
        let bytelog_jsonl = render(LogFormat::Jsonl);
        let bytelog_txt = render(LogFormat::Text);
        let inline = inline_rows.map(|n| {
            let newest = &rows[rows.len().saturating_sub(n)..];
            InlineLog {
                rows_total: rows.len(),
                rows_returned: newest.len(),
                text: names.redactor.text(&debug_export::export(
                    newest.iter().map(ExportRow::from),
                    LogFormat::Text,
                    &jiff::tz::TimeZone::UTC,
                    ExportOptions { serials },
                )),
            }
        });
        let timeline = timeline::status_timeline(&rows);
        for t in timeline.iter().filter(|t| t.left_out > 0) {
            notes.push(format!(
                "{}: {} status runs in the middle are left out of the status timeline.",
                t.job, t.left_out
            ));
        }

        let listing = self
            .last_sent
            .as_ref()
            .map(|r| &r.job.listing)
            .filter(|l| !l.is_empty())
            .and_then(|l| debug_export::listing(l, LogFormat::Text).ok())
            .map(|t| names.redactor.text(&t));
        if listing.is_none() {
            notes.push(
                "Nothing was sent from this document in this session, so there is no listing.txt."
                    .into(),
            );
        }

        let design = match self.design {
            Some(Ok(bytes)) => {
                match redacted_design(&names.redactor, &bytes, document["plotter_id"].as_str()) {
                    Ok((b, pictures)) => {
                        if pictures {
                            notes.push(DESIGN_PICTURES_NOTE.into());
                        }
                        Some(b)
                    }
                    Err(e) => {
                        notes.push(format!("The design file could not be added: {e}"));
                        None
                    }
                }
            }
            Some(Err(e)) => {
                notes.push(format!("The design file could not be added: {e}"));
                None
            }
            None => None,
        };

        if self.jobs.is_empty() {
            notes.push("No job ran in this session.".into());
        }
        if self.focus.is_none() {
            notes.push("No machine is set up for the document's plotter.".into());
        }

        let focus = self
            .focus
            .as_ref()
            .and_then(|id| {
                self.machines
                    .iter()
                    .position(|c| &c.machine.id == id)
                    .map(|i| machines[i].clone())
            })
            .unwrap_or(Value::Null);

        let mut files: Vec<(String, Vec<u8>)> = vec![
            ("bytelog.jsonl".into(), bytelog_jsonl.into_bytes()),
            ("bytelog.txt".into(), bytelog_txt.into_bytes()),
        ];
        if let Some(l) = listing {
            files.push(("listing.txt".into(), l.into_bytes()));
        }
        let mut tail_text = String::new();
        for mut line in tail_lines {
            names.redactor.value(&mut line);
            tail_text.push_str(&line.to_string());
            tail_text.push('\n');
        }
        files.push(("cutlog-tail.jsonl".into(), tail_text.into_bytes()));
        if let Some(d) = design {
            files.push(("design.flatcraft".into(), d));
        }
        let file_names: Vec<&str> = std::iter::once("report.json")
            .chain(files.iter().map(|(n, _)| n.as_str()))
            .collect();

        let mut json = json!({
            "format": FORMAT,
            "report_version": REPORT_VERSION,
            "created": self.created,
            "app": { "version": env!("CARGO_PKG_VERSION"), "build": BUILD },
            "system": {
                "os": std::env::consts::OS,
                "family": std::env::consts::FAMILY,
                "arch": std::env::consts::ARCH,
                "line": system_line(),
            },
            "privacy": {
                "serials": serials,
                "design": files.iter().any(|(n, _)| n == "design.flatcraft"),
                "home": "~",
            },
            "document": document,
            "machine": focus,
            "machines": machines,
            "materials": materials,
            "usb": {
                "scope": USB_SCOPE,
                "devices": usb_devices,
                "error": usb_error,
            },
            "jobs": jobs,
            "status_timeline": timeline,
            "cut_log": { "entries": log.entries.len(), "tail_entries": tail.len() },
            "files": file_names,
            "notes": notes,
        });
        names.redactor.value(&mut json);
        (Report { json, files }, inline)
    }
}

/// The newest rows of the byte log as `debug.report_inline` returns them.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct InlineLog {
    /// How many rows the session log holds.
    pub rows_total: usize,
    /// How many of the newest rows `text` holds.
    pub rows_returned: usize,
    /// Those rows in Part 3's `Text` format, a header line first, redacted.
    pub text: String,
}

// The report is built off the session lock, on another thread.
const _: fn() = || {
    fn send<T: Send>() {}
    send::<Snapshot>();
};

/// The source extensions whose text a report cleans. Any other file
/// (a picture, a PDF with its byte offsets) is kept as it is.
const TEXT_SOURCES: [&str; 3] = ["svg", "dxf", "txt"];

fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::Digest;
    sha2::Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// The sha256 a `sources/<sha256>.<ext>` name claims.
fn name_sha(name: &str) -> Option<&str> {
    let file = name.rsplit_once('/').map_or(name, |(_, f)| f);
    file.split_once('.').map(|(sha, _)| sha)
}

/// `bytes` (a project file) with its `project.json` and its SVG, DXF and
/// text sources redacted. A changed source gets the name of its new
/// sha256, `project.json` follows, and each link's `sha256` becomes its
/// source's, so the file still opens and no hash of the uncleaned file is
/// left. `plotter_id` is the document's plotter as the report names it.
/// Other sources stay as they are: the flag says whether there are any.
fn redacted_design(
    r: &Redactor,
    bytes: &[u8],
    plotter_id: Option<&str>,
) -> Result<(Vec<u8>, bool), String> {
    let mut a = flatcraft_core::project::Archive::from_bytes(bytes).map_err(|e| e.to_string())?;
    let mut others = false;
    let mut renamed: Vec<(String, String)> = Vec::new();
    let mut sources = std::collections::BTreeMap::new();
    for (name, data) in std::mem::take(&mut a.sources) {
        let ext = name.rsplit_once('.').map_or("", |(_, e)| e);
        let text = TEXT_SOURCES
            .iter()
            .any(|t| t.eq_ignore_ascii_case(ext))
            .then(|| std::str::from_utf8(&data).ok())
            .flatten();
        let Some(text) = text else {
            others = true;
            sources.insert(name, data);
            continue;
        };
        let clean = r.text(text);
        if clean == text {
            sources.insert(name, data);
            continue;
        }
        let sha = sha256_hex(clean.as_bytes());
        // `sources/<sha256>.<ext>`: the folder and extension stay.
        let dir = name.rsplit_once('/').map_or("", |(d, _)| d);
        let new = format!("{dir}/{sha}.{ext}");
        if let Some(old) = name_sha(&name) {
            renamed.push((old.to_string(), sha.clone()));
        }
        renamed.push((name, new.clone()));
        sources.insert(new, Arc::from(clean.into_bytes()));
    }
    a.sources = sources;
    if let (Some(id), Some(job)) = (plotter_id, a.project.get_mut("job"))
        && let Some(job) = job.as_object_mut()
        && job.contains_key("plotter_id")
    {
        job.insert("plotter_id".into(), json!(id));
    }
    rename_strings(&mut a.project, &renamed);
    link_shas(&mut a.project);
    r.value(&mut a.project);
    Ok((a.to_bytes().map_err(|e| e.to_string())?, others))
}

/// Every string of `v` that equals an old name (or old sha256) becomes
/// its new one.
fn rename_strings(v: &mut Value, renamed: &[(String, String)]) {
    match v {
        Value::String(s) => {
            if let Some((_, new)) = renamed.iter().find(|(old, _)| old == s) {
                *s = new.clone();
            }
        }
        Value::Array(items) => items.iter_mut().for_each(|i| rename_strings(i, renamed)),
        Value::Object(map) => map.values_mut().for_each(|i| rename_strings(i, renamed)),
        Value::Null | Value::Bool(_) | Value::Number(_) => {}
    }
}

/// The first `file` string inside `v`.
fn source_file(v: &Value) -> Option<&str> {
    match v {
        Value::Object(map) => map
            .get("file")
            .and_then(Value::as_str)
            .or_else(|| map.values().find_map(source_file)),
        Value::Array(items) => items.iter().find_map(source_file),
        _ => None,
    }
}

/// Each object with a `link` and a `source` gets the sha256 of its stored
/// source as the link's, so the hash of the file on disk is not left.
fn link_shas(v: &mut Value) {
    match v {
        Value::Object(map) => {
            let sha = map
                .get("source")
                .and_then(source_file)
                .and_then(name_sha)
                .map(str::to_string);
            if let (Some(sha), Some(link)) = (sha, map.get_mut("link"))
                && let Some(l) = link.as_object_mut()
                && l.contains_key("sha256")
            {
                l.insert("sha256".into(), Value::String(sha));
            }
            map.values_mut().for_each(link_shas);
        }
        Value::Array(items) => items.iter_mut().for_each(link_shas),
        _ => {}
    }
}

impl Report {
    /// The zip: `report.json` first, then [`Report::files`]. No entry
    /// carries a time, so the same report gives the same bytes.
    pub fn to_zip(&self) -> Result<Vec<u8>, CommandError> {
        use zip::CompressionMethod::{Deflated, Stored};
        use zip::write::SimpleFileOptions;
        let fail = |e: &dyn std::fmt::Display| {
            CommandError::Failed(format!("cannot write the debug report: {e}"))
        };
        let opts = |m| {
            SimpleFileOptions::default()
                .compression_method(m)
                .last_modified_time(zip::DateTime::default())
        };
        let mut out = std::io::Cursor::new(Vec::new());
        let mut z = zip::ZipWriter::new(&mut out);
        let mut json = serde_json::to_vec_pretty(&self.json).map_err(|e| fail(&e))?;
        json.push(b'\n');
        z.start_file("report.json", opts(Deflated))
            .map_err(|e| fail(&e))?;
        z.write_all(&json).map_err(|e| fail(&e))?;
        for (name, bytes) in &self.files {
            let method = if name.ends_with(".flatcraft") {
                Stored
            } else {
                Deflated
            };
            z.start_file(name.as_str(), opts(method))
                .map_err(|e| fail(&e))?;
            z.write_all(bytes).map_err(|e| fail(&e))?;
        }
        z.finish().map_err(|e| fail(&e))?;
        Ok(out.into_inner())
    }

    /// What the report holds, in short: `{files, byte_log_rows, jobs,
    /// cut_log_entries, left_out, notes}`. `left_out` names what the
    /// switches left out.
    pub fn summary(&self) -> Value {
        let byte_log_rows = self
            .files
            .iter()
            .find(|(n, _)| n == "bytelog.jsonl")
            .map_or(0, |(_, b)| {
                b.split(|&c| c == b'\n').filter(|l| !l.is_empty()).count()
            });
        let mut left_out = Vec::new();
        if self.json["privacy"]["serials"] != json!(true) {
            left_out.push("serial numbers");
        }
        if self.json["privacy"]["design"] != json!(true) {
            left_out.push("design file");
        }
        json!({
            "files": self.json["files"],
            "byte_log_rows": byte_log_rows,
            "jobs": self.json["jobs"].as_array().map_or(0, Vec::len),
            "cut_log_entries": self.json["cut_log"]["entries"],
            "left_out": left_out,
            "notes": self.json["notes"],
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sha(b: &[u8]) -> String {
        use sha2::Digest;
        sha2::Sha256::digest(b)
            .iter()
            .map(|x| format!("{x:02x}"))
            .collect()
    }

    #[test]
    fn only_svg_dxf_and_text_sources_are_cleaned_and_their_hashes_follow() {
        let r = Redactor::new(Some(std::path::Path::new("/Users/jo")));
        let svg = b"<svg><a href=\"file:///Users/jo/x.png\"/></svg>".to_vec();
        let dxf = b"0\nSECTION\n999\n/Users/jo/a.dxf\n".to_vec();
        // Valid UTF-8, but a PDF: its offsets must not move.
        let pdf = b"%PDF-1.4 /Users/jo/x".to_vec();
        let svg_name = format!("sources/{}.SVG", sha(&svg));
        let dxf_name = format!("sources/{}.dxf", sha(&dxf));
        let pdf_name = format!("sources/{}.pdf", sha(&pdf));
        let project = json!({
            "objects": [
                { "source": { "Svg": { "file": svg_name } },
                  "link": { "path": "/Users/jo/a.svg", "sha256": sha(&svg) } },
                { "source": { "Dxf": { "file": dxf_name } },
                  "link": { "path": "/Users/jo/a.dxf", "sha256": sha(b"what is on disk now") } },
                { "source": { "Pdf": { "file": pdf_name } } },
            ]
        });
        let archive = flatcraft_core::project::Archive {
            project,
            sources: [
                (svg_name.clone(), Arc::from(svg.clone())),
                (dxf_name.clone(), Arc::from(dxf.clone())),
                (pdf_name.clone(), Arc::from(pdf.clone())),
            ]
            .into_iter()
            .collect(),
            thumbnail: None,
        };
        let (bytes, others) = redacted_design(&r, &archive.to_bytes().unwrap(), None).unwrap();
        assert!(others, "the PDF is kept as it is");
        let a = flatcraft_core::project::Archive::from_bytes(&bytes).unwrap();
        assert_eq!(a.sources[&pdf_name].as_ref(), pdf.as_slice());
        let clean_svg = b"<svg><a href=\"file://~/x.png\"/></svg>";
        let clean_dxf = b"0\nSECTION\n999\n~/a.dxf\n";
        let new_svg = format!("sources/{}.SVG", sha(clean_svg));
        let new_dxf = format!("sources/{}.dxf", sha(clean_dxf));
        assert_eq!(a.sources[&new_svg].as_ref(), clean_svg.as_slice());
        assert_eq!(a.sources[&new_dxf].as_ref(), clean_dxf.as_slice());
        assert_eq!(a.sources.len(), 3);
        let o = &a.project["objects"];
        assert_eq!(o[0]["source"]["Svg"]["file"], json!(new_svg));
        assert_eq!(o[0]["link"]["sha256"], json!(sha(clean_svg)));
        assert_eq!(o[0]["link"]["path"], json!("~/a.svg"));
        assert_eq!(o[1]["source"]["Dxf"]["file"], json!(new_dxf));
        assert_eq!(o[1]["link"]["sha256"], json!(sha(clean_dxf)));
        assert_eq!(o[2]["source"]["Pdf"]["file"], json!(pdf_name));
        let (_, others) = redacted_design(
            &r,
            &flatcraft_core::project::Archive {
                project: json!({}),
                sources: [(svg_name, Arc::from(svg))].into_iter().collect(),
                thumbnail: None,
            }
            .to_bytes()
            .unwrap(),
            None,
        )
        .unwrap();
        assert!(!others);
    }

    #[test]
    fn an_svg_that_is_not_utf8_stays_raw_and_the_note_says_so() {
        let r = Redactor::new(Some(std::path::Path::new("/Users/jo")));
        let svg = b"<svg>\xff /Users/jo/x</svg>".to_vec();
        let name = format!("sources/{}.svg", sha(&svg));
        let archive = flatcraft_core::project::Archive {
            project: json!({}),
            sources: [(name.clone(), Arc::from(svg.clone()))]
                .into_iter()
                .collect(),
            thumbnail: None,
        };
        let (bytes, others) = redacted_design(&r, &archive.to_bytes().unwrap(), None).unwrap();
        assert!(others, "an SVG FlatCraft cannot read is kept as it is");
        let a = flatcraft_core::project::Archive::from_bytes(&bytes).unwrap();
        assert_eq!(a.sources[&name].as_ref(), svg.as_slice());
        // So the note must not promise that every SVG was cleaned.
        assert!(
            DESIGN_PICTURES_NOTE.contains("could read"),
            "{DESIGN_PICTURES_NOTE}"
        );
        assert!(!DESIGN_PICTURES_NOTE.contains('\u{2014}'));
    }

    #[test]
    fn the_file_name_carries_the_date() {
        assert_eq!(
            file_name("2026-12-18"),
            "flatcraft-debug-report-2026-12-18.zip"
        );
    }
}
