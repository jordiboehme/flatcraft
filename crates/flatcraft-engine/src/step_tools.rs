//! Which tool of its machine a step uses, and the preset it cuts with then:
//! the machine's preset with the offset of the step's own blade. Every place
//! that plans, shows, simulates or sends a step takes the preset from
//! [`Session::plotter_of_step`]. A machine without a list of tools gets its
//! preset back unchanged.

use flatcraft_core::document::{Document, Step, StepId, Tool, ToolLike};
use flatcraft_device::{KnifeCompensation, PlotterProfile};

use crate::machine_tools::MachineTool;
use crate::machines::{Machine, MachineId};
use crate::session::{CommandError, Session};

/// The tool a step uses.
#[derive(Debug, Clone, PartialEq)]
pub struct StepTool {
    /// `None` for the one blade of a machine without a list, and for a pen
    /// without a name.
    pub id: Option<String>,
    pub name: Option<String>,
    /// The offset of a blade with one of its own; else the preset's counts.
    pub offset_mm: Option<f64>,
    pub why: ToolWhy,
}

/// Why a step uses its tool.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ToolWhy {
    /// There is nothing to choose from.
    OnlyOne,
    /// The person picked it.
    Picked,
    /// The machine does not have the tool the person picked, called
    /// `wanted`; this one is the most similar.
    Similar { wanted: String },
    /// This material was cut well with it on that day.
    Worked { day: String },
    /// It is the one that was last in the machine.
    InMachine,
}

/// The blade offset of each blade step of a job, mm.
pub type StepOffsets = std::collections::BTreeMap<StepId, f64>;

/// Two angles that are the same for a blade, degrees.
const SAME_ANGLE_DEG: f64 = 0.1;

/// Float noise in a comparison of angles and offsets.
const NOISE: f64 = 1e-9;

/// Whether two blades have the same angle.
pub(crate) fn same_angle(a: f64, b: f64) -> bool {
    (a - b).abs() <= SAME_ANGLE_DEG + NOISE
}

/// `name` for a comparison: capitals and spaces do not matter.
fn plain(name: &str) -> String {
    let words: Vec<&str> = name.split_whitespace().collect();
    words.join(" ").to_lowercase()
}

/// The tool of `m` with this id, else the most similar one of the kind: one
/// with the same name, then one with the same values. That is a blade with
/// the same angle, of several the one with the nearest offset, or a pen with
/// the same speed and force. Of equal ones the one that is in counts, then
/// the first. The flag says whether it is the same tool. `preset` is that of
/// the machine: it gives the offset of a blade without one of its own, and
/// what a pen may do.
pub fn find_tool<'a>(
    m: &'a Machine,
    preset: &PlotterProfile,
    kind: Tool,
    id: &str,
    name: &str,
    like: &ToolLike,
) -> Option<(&'a MachineTool, bool)> {
    let mut of_kind: Vec<&MachineTool> = (m.tools.iter())
        .filter(|t| match kind {
            Tool::Blade => t.is_blade(),
            Tool::Pen => t.is_pen(),
        })
        .collect();
    if let Some(same) = of_kind.iter().find(|t| t.id == id) {
        return Some((*same, true));
    }
    let name = plain(name);
    if let Some(named) = of_kind
        .iter()
        .find(|t| !name.is_empty() && plain(&t.name) == name)
    {
        return Some((*named, false));
    }
    let last_in = match kind {
        Tool::Blade => m.blade_tool(),
        Tool::Pen => m.tool_in(),
    };
    // A stable sort: the others stay in the order of the list.
    of_kind.sort_by_key(|t| Some(&t.id) != last_in.map(|t| &t.id));
    let similar = match kind {
        Tool::Blade => {
            let angle = like.angle_deg?;
            let apart = |t: &MachineTool| {
                let own = t.offset_mm.unwrap_or(preset.blade_offset_mm);
                like.offset_mm.map_or(0.0, |mm| (own - mm).abs())
            };
            of_kind
                .into_iter()
                .filter(|t| t.angle_deg.is_some_and(|a| same_angle(a, angle)))
                .reduce(|a, b| if apart(b) < apart(a) - NOISE { b } else { a })
        }
        Tool::Pen => {
            let wanted = (Some(like.speed?), Some(like.force?));
            of_kind.into_iter().find(|t| t.pen_values(preset) == wanted)
        }
    };
    similar.map(|t| (t, false))
}

/// The offset FlatCraft steers the blade with on `plotter`.
fn steered_mm(plotter: &PlotterProfile) -> Option<f64> {
    match plotter.knife_compensation {
        KnifeCompensation::Host { offset_mm, .. } => Some(offset_mm),
        _ => None,
    }
}

impl Session {
    /// The tool `step` uses in a job on `plotter`, on the person's `machine`,
    /// else on the machine of that plotter (a simulator plays as its plotter
    /// would cut). A blade step takes the blade the person picked or one like
    /// it, else the one that was last in; a pen step only the pen the person
    /// picked or one like it.
    pub fn tool_of(
        &self,
        step: &Step,
        plotter: &PlotterProfile,
        machine: Option<&MachineId>,
    ) -> StepTool {
        let own = self.own_machine(plotter, machine);
        let of = |tool: &MachineTool, why| StepTool {
            id: Some(tool.id.clone()),
            name: Some(tool.name.clone()),
            offset_mm: tool.offset_mm.filter(|_| tool.is_blade()),
            why,
        };
        let none = StepTool {
            id: None,
            name: None,
            offset_mm: None,
            why: ToolWhy::OnlyOne,
        };
        let Some(m) = own.and_then(|id| self.machines.get(&id)) else {
            return none;
        };
        let like = step.tool_like.clone().unwrap_or_default();
        let picked = step.tool_id.as_deref();
        let picked =
            picked.and_then(|id| find_tool(m, plotter, step.tool, id, &step.tool_name, &like));
        match (picked, step.tool) {
            (Some((tool, true)), _) => of(tool, ToolWhy::Picked),
            (Some((tool, false)), _) => {
                let wanted = step.tool_name.clone();
                of(tool, ToolWhy::Similar { wanted })
            }
            (None, Tool::Pen) => none,
            (None, Tool::Blade) => m.blade_tool().map_or(none, |tool| {
                let several = m.tools.iter().filter(|t| t.is_blade()).count() > 1;
                let why = if several {
                    ToolWhy::InMachine
                } else {
                    ToolWhy::OnlyOne
                };
                of(tool, why)
            }),
        }
    }

    /// Whose values the person types for `step` of the active document now:
    /// the id of its blade when its machine has several, else `None`.
    pub(crate) fn typed_for(&self, step: &Step) -> Option<String> {
        if step.tool != Tool::Blade {
            return None;
        }
        let to = self.destination(self.doc().id()).ok()?;
        let own = self.own_machine(&to.plotter, to.machine_id())?;
        let m = self.machines.get(&own)?;
        let several = m.tools.iter().filter(|t| t.is_blade()).count() > 1;
        several
            .then(|| self.tool_of(step, &to.plotter, to.machine_id()).id)
            .flatten()
    }

    /// `plotter` as `step` cuts with it: with the offset of its blade.
    pub fn plotter_of_step(
        &self,
        step: &Step,
        plotter: &PlotterProfile,
        machine: Option<&MachineId>,
    ) -> PlotterProfile {
        plotter.with_blade_offset(self.tool_of(step, plotter, machine).offset_mm)
    }

    /// The offsets the blade steps of `doc` are cut with in a job on
    /// `plotter`, for [`JobInput::with_offsets_of`]: empty while FlatCraft
    /// steers no blade, and while all have that of the preset.
    ///
    /// [`JobInput::with_offsets_of`]: crate::job::JobInput::with_offsets_of
    pub fn offsets_of_steps(
        &self,
        doc: &Document,
        plotter: &PlotterProfile,
        machine: Option<&MachineId>,
    ) -> StepOffsets {
        let Some(preset) = steered_mm(plotter) else {
            return StepOffsets::default();
        };
        let blades = doc.job.steps.iter().filter(|s| s.tool == Tool::Blade);
        let offsets: StepOffsets = blades
            .filter_map(|s| {
                let own = steered_mm(&self.plotter_of_step(s, plotter, machine))?;
                Some((s.id, own))
            })
            .collect();
        if offsets.values().all(|mm| *mm == preset) {
            return StepOffsets::default();
        }
        offsets
    }

    /// `plotter` for the place of the whole job of `doc` on a roll
    /// ([`crate::start`]): with the largest offset of the blades that cut
    /// something of it, since all steps get the same move.
    pub fn plotter_of_job(
        &self,
        doc: &Document,
        plotter: &PlotterProfile,
        machine: Option<&MachineId>,
    ) -> PlotterProfile {
        crate::start::blade_steps(doc)
            .into_iter()
            .map(|step| self.plotter_of_step(step, plotter, machine))
            .reduce(|a, b| {
                if steered_mm(&b) > steered_mm(&a) {
                    b
                } else {
                    a
                }
            })
            .unwrap_or_else(|| plotter.clone())
    }

    /// [`Session::plotter_of_job`] of the active document, where its job
    /// goes.
    pub fn placing_plotter(&self) -> Result<PlotterProfile, CommandError> {
        let to = self.destination(self.doc().id())?;
        Ok(self.plotter_of_job(&self.doc().document, &to.plotter, to.machine_id()))
    }
}
