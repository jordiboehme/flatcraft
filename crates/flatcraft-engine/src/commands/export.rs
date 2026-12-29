//! `document.export`: writes what will be cut as SVG, DXF or PDF.

use std::path::PathBuf;

use flatcraft_core::document::{ObjectId, Tool};
use serde::Deserialize;
use serde_json::{Value, json};

use super::command;
use super::project::{CheckedTarget, write_target};
use crate::export::{self, ExportFormat, ExportLayers, ExportScope};
use crate::job::JobInput;
use crate::session::{CommandError, Origin, Session};

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ExportParams {
    /// File to write. It is written as given; give it the format's extension (.svg, .dxf or .pdf).
    pub path: PathBuf,
    /// File format: "svg", "dxf" or "pdf".
    pub format: ExportFormat,
    /// "selected" (the selected objects) or "all". Default: "selected" when something is selected, else "all".
    pub scope: Option<ExportScope>,
    /// Also export objects that are switched off for cutting (skipped). Hidden objects are never exported. Default false.
    #[serde(default)]
    pub include_skipped: bool,
    /// "steps" (one layer per step in the colour of the step, named "<n> <step name>") or "objects" (one layer per object, all in black). Default: "steps" when the exported objects lie on more than one step, else "objects".
    pub layers: Option<ExportLayers>,
    /// What "selected" means instead of the selection as it is now. The
    /// window gives what was selected at the click. It is left out of the
    /// schema, so agents are not offered it; the error for a wrong parameter
    /// still names it.
    #[schemars(skip)]
    pub selected: Option<Vec<u64>>,
}

/// The warning of an exported object that reaches past the mat grid.
pub fn off_page_warning(name: &str) -> String {
    format!(
        "'{name}' reaches past the mat grid, so part of it is off the exported page. A cut refuses it too: move it inside the grid."
    )
}

/// The whole design on its own preset, with the document's cut geometry.
fn design(s: &Session) -> Result<JobInput, CommandError> {
    Ok(JobInput::of_the_design(s)?.with_seed(Some(s.cut_geometry()?)))
}

/// What an export of the active document reads: the whole document for
/// one blade step, else one input per step in cut order, so each object is
/// exported with its own step's cut modes and weeding, and the lines of a pen
/// as they are. Never flipped:
/// an export is the design the right way round.
fn step_inputs(s: &Session) -> Result<Vec<JobInput>, CommandError> {
    let doc = &s.doc().document;
    if doc.job.steps.len() == 1 && doc.job.primary().tool == Tool::Blade {
        return Ok(vec![design(s)?]);
    }
    let plotter = s
        .profiles
        .plotter(&doc.job.plotter_id)
        .map_err(super::profile_error)?;
    let whole = design(s)?.cut_geometry();
    doc.job
        .steps
        .iter()
        .map(|step| {
            let material = s.resolve_material(step, &plotter, None)?;
            let plotter = s.plotter_of_step(step, &plotter, None);
            Ok(JobInput::for_step(doc, step.id, plotter, &material).with_seed(Some(whole.clone())))
        })
        .collect()
}

fn run_export(s: &mut Session, p: ExportParams, origin: Origin) -> Result<Value, CommandError> {
    prepare_export(s, p, origin)?.write()
}

/// An export made and checked, ready to write (see [`prepare_export`]).
pub(crate) struct PreparedExport {
    path: PathBuf,
    target: CheckedTarget,
    bytes: Vec<u8>,
    out: Value,
}

/// Everything of `document.export` but writing the file: checks the
/// scope and the target and makes the bytes. An agent's export runs it
/// off the session lock and writes only while the document is unchanged
/// (`crate::unlocked`).
pub(crate) fn prepare_export(
    s: &mut Session,
    p: ExportParams,
    origin: Origin,
) -> Result<PreparedExport, CommandError> {
    let selection: Vec<ObjectId> = match &p.selected {
        Some(ids) => ids.iter().copied().map(ObjectId).collect(),
        None => s.doc().selection.iter().copied().collect(),
    };
    let scope = p
        .scope
        .unwrap_or_else(|| ExportScope::default_for(!selection.is_empty()));
    let ids = match scope {
        ExportScope::All => None,
        ExportScope::Selected if selection.is_empty() => {
            return Err(CommandError::InvalidParams(
                "scope is \"selected\" but nothing is selected".into(),
            ));
        }
        ExportScope::Selected => Some(selection.as_slice()),
    };
    let parts = export::collect_steps(&step_inputs(s)?, ids, p.include_skipped)?;
    let layers = p
        .layers
        .unwrap_or_else(|| ExportLayers::default_for(parts.steps.len()));
    let coloured = match layers {
        ExportLayers::Steps => Some(parts.layers(&s.doc().document.job.steps)),
        ExportLayers::Objects => None,
    };
    let doc = parts.joined();
    let target = write_target(&p.path, &s.config_dir, origin)?;
    let bytes = match &coloured {
        Some(layers) => export::write_coloured((doc.width_mm, doc.height_mm), layers, p.format),
        None => export::write(&doc, p.format),
    };
    let warnings: Vec<String> = doc.off_page().into_iter().map(off_page_warning).collect();
    let out = json!({
        "path": p.path,
        "format": p.format.extension(),
        "layers": layers.id(),
        "objects": doc.objects.len(),
        "shapes": doc.shape_count(),
        "width_mm": doc.width_mm,
        "height_mm": doc.height_mm,
        "warnings": warnings,
    });
    Ok(PreparedExport {
        path: p.path,
        target,
        bytes,
        out,
    })
}

impl PreparedExport {
    /// Writes the file crash-safely to the checked target and returns
    /// what `document.export` returns.
    pub(crate) fn write(self) -> Result<Value, CommandError> {
        self.target.write(&self.bytes).map_err(|e| {
            CommandError::Failed(format!("cannot write {}: {e}", self.path.display()))
        })?;
        Ok(self.out)
    }
}

command!(
    DocumentExport,
    id: "document.export",
    title: "Export cut paths",
    mutates: false,
    params: ExportParams,
    run: run_export,
    description: "Writes what will be cut as an SVG, DXF or PDF file: the cut shapes of the objects as placed on the mat (after tracing, scale, rotation and mirror), as closed and open polylines in mm, flattened with the plotter's flatten tolerance. Each object is exported as its own step cuts it (a pen step draws every line). The weed box and weed lines of each step (job.set_weeding) are cut, so they are exported too, made for the exported objects of that step on a layer of their own. layers: \"steps\" gives one layer per step in cut order, named \"<n> <step name>\" with the step's number in the job, its lines in the colour of the step, and right after it the layer \"<n> Weed box and weed lines\" when the step has them; \"objects\" gives one layer per object, all in black (weed lines in SVG group id \"weed\", DXF layer WEED; the PDF has no layers). Left out, it is \"steps\" when the exported objects lie on more than one step, else \"objects\". SVG layers are groups that Inkscape shows as layers; DXF layer names are upper case, at most 31 characters, in the closest of the numbered DXF colours; PDF layers can be switched on and off in viewers that know layers. Overcut, passes, knife compensation and travel are not included. Coordinates: the mat grid's 0,0 is 0,0 and the page is the size of the grid. SVG keeps y down (width and height in mm); DXF is ASCII R12 in mm with y up (flipped, so the layout reads the right way round); PDF is one page at 1:1. Hidden objects are never exported; skipped objects only with include_skipped. This is not a project save: the document keeps its path and unsaved state. Agents may not write inside the FlatCraft config directory. Returns {path, format, layers (steps or objects, the one that was used), objects, shapes (weed shapes included), width_mm, height_mm, warnings: [text] (an object that reaches past the grid is still exported, but that part is off the page)}.",
);
