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
pub const USB_SCOPE: &str = "Silhouette vendor ids only";

/// The note of a report whose design file holds pictures: text files are
/// cleaned like every other entry, pictures are not.
pub const DESIGN_PICTURES_NOTE: &str = "Pictures inside design.flatcraft are kept as they are. Only its text files were cleaned of your home folder and names.";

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
            s.machines
                .for_plotter(&s.profiles, &d.job.plotter_id)
                .map(|m| m.id.clone())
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
            flatcraft_core::project::to_archive(d, None)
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
                notes.push("No plotter on USB: FlatCraft sees no Silhouette plotter.".into())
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
            materials.push(json!({ "step": m.step, "tool": m.tool, "material": material }));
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
            Some(Ok(bytes)) => match redacted_design(&names.redactor, &bytes) {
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
            },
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
        Report { json, files }
    }
}

/// `bytes` (a project file) with its `project.json` and its text sources
/// (valid UTF-8: SVG, DXF, plain text) redacted. A changed source gets the
/// name of its new sha256, and `project.json` follows, so the file still
/// opens. Pictures stay as they are: the flag says whether there are any.
fn redacted_design(r: &Redactor, bytes: &[u8]) -> Result<(Vec<u8>, bool), String> {
    use sha2::Digest;
    let mut a = flatcraft_core::project::Archive::from_bytes(bytes).map_err(|e| e.to_string())?;
    let mut pictures = false;
    let mut renamed: Vec<(String, String)> = Vec::new();
    let mut sources = std::collections::BTreeMap::new();
    for (name, data) in std::mem::take(&mut a.sources) {
        let Ok(text) = std::str::from_utf8(&data) else {
            pictures = true;
            sources.insert(name, data);
            continue;
        };
        let clean = r.text(text);
        if clean == text {
            sources.insert(name, data);
            continue;
        }
        let sha: String = sha2::Sha256::digest(clean.as_bytes())
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        // `sources/<sha256>.<ext>`: the folder and extension stay.
        let dir = name.rsplit_once('/').map_or("", |(d, _)| d);
        let ext = name.rsplit_once('.').map_or("", |(_, e)| e);
        let new = format!("{dir}/{sha}.{ext}");
        renamed.push((name, new.clone()));
        sources.insert(new, Arc::from(clean.into_bytes()));
    }
    a.sources = sources;
    rename_strings(&mut a.project, &renamed);
    r.value(&mut a.project);
    Ok((a.to_bytes().map_err(|e| e.to_string())?, pictures))
}

/// Every string of `v` that equals an old name becomes its new name.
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

    #[test]
    fn the_file_name_carries_the_date() {
        assert_eq!(
            file_name("2026-12-18"),
            "flatcraft-debug-report-2026-12-18.zip"
        );
    }
}
