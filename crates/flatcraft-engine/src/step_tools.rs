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
    /// The machine has no pen like the one the person picked: the step
    /// draws with its own speed and force, and the name is the file's.
    NotHere,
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

/// Whether the person picked a pen for `step` that has a name.
fn picked_pen(step: &Step) -> bool {
    step.tool_id.is_some() && !step.tool_name.is_empty()
}

/// The tool of `m` an agent means by `wanted`: the one with this id, else
/// the one of the kind `kind` with this name (capitals and spaces do not
/// matter). Refused when there is none, when the name fits two, when it is
/// of the other kind, and when this FlatCraft cannot use it.
pub fn tool_named<'a>(m: &'a Machine, kind: Tool, wanted: &str) -> Result<&'a MachineTool, String> {
    let fits = |t: &MachineTool| match kind {
        Tool::Blade => t.is_blade(),
        Tool::Pen => t.is_pen(),
    };
    let by_id = m.tool(wanted);
    let named: Vec<&MachineTool> = match by_id {
        Some(t) => vec![t],
        None => (m.tools.iter())
            .filter(|t| !plain(wanted).is_empty() && plain(&t.name) == plain(wanted))
            .collect(),
    };
    let of_kind: Vec<&MachineTool> = named.iter().copied().filter(|t| fits(t)).collect();
    match (of_kind.as_slice(), named.first()) {
        ([one], _) => Ok(one),
        ([a, b, ..], _) => Err(format!(
            "Two tools are called \"{}\": {} ({}) and {} ({}). Give the id of the one you mean.",
            wanted.trim(),
            a.name,
            a.id,
            b.name,
            b.id
        )),
        ([], Some(t)) if t.is_blade() => Err(format!(
            "{} is a blade, and this step draws with a pen. Set tool to blade, or give a pen.",
            t.name
        )),
        ([], Some(t)) if t.is_pen() => Err(format!(
            "{} is a pen, and this step cuts with a blade. Set tool to pen, or give a blade.",
            t.name
        )),
        ([], Some(t)) if t.needs_newer() => Err(format!("{} needs a newer FlatCraft.", t.name)),
        ([], Some(_)) => Err("That tool is damaged in the machines file.".into()),
        ([], None) if m.tools.is_empty() => Err(NO_LIST.into()),
        ([], None) => Err(format!(
            "This machine has no tool \"{}\". machines.list names its tools.",
            wanted.trim()
        )),
    }
}

/// Why no tool can be picked for a step of a machine without a list.
pub const NO_LIST: &str = "This machine has no tools to pick. Only the person adds them, on the Machine tab with \"Add tool...\". Until then a step uses the blade in the machine, or any pen.";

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
    /// picked or one like it, else one of no name, called as in the file.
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
            (None, Tool::Pen) if picked_pen(step) => StepTool {
                name: Some(step.tool_name.clone()),
                why: ToolWhy::NotHere,
                ..none
            },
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

    /// What to say about the tool of `step`, or `None` when nothing needs
    /// saying: a similar tool was taken, the picked one is not here, or no
    /// blade is picked while the machine has several.
    pub fn tool_note(
        &self,
        step: &Step,
        plotter: &PlotterProfile,
        machine: Option<&MachineId>,
    ) -> Option<String> {
        let tool = self.tool_of(step, plotter, machine);
        let name = tool.name.as_deref()?;
        let wanted = step.tool_name.as_str();
        match &tool.why {
            ToolWhy::Picked => None,
            ToolWhy::Similar { .. } => {
                let angle = step.tool_like.as_ref().and_then(|l| l.angle_deg);
                let here = self
                    .own_machine(plotter, machine)
                    .and_then(|id| self.machines.get(&id)?.tool(tool.id.as_deref()?));
                let other_angle = matches!(
                    (angle, here.and_then(|t| t.angle_deg)),
                    (Some(a), Some(b)) if !same_angle(a, b)
                );
                (plain(wanted) != plain(name) || other_angle)
                    .then(|| format!("This project used {wanted}. {name} is the closest one here."))
            }
            ToolWhy::NotHere => Some(format!(
                "This machine has no pen like {name}. The step draws with its own speed and force. Ask the person to put in {name}."
            )),
            // A picked blade that nothing here is like.
            ToolWhy::InMachine | ToolWhy::OnlyOne
                if step.tool_id.is_some() && !wanted.is_empty() =>
            {
                Some(format!(
                    "This project used {wanted}. This machine has no blade like it, so the step cuts with the {name}."
                ))
            }
            ToolWhy::InMachine => Some(format!(
                "No blade is picked for this step, so it cuts with the {name}, the one that was last in the machine. The start check names it, and asks for it when another tool is in then. Tell the person which blade that is."
            )),
            ToolWhy::Worked { day } => Some(format!(
                "This material was cut well with the {name} on {day}."
            )),
            ToolWhy::OnlyOne => None,
        }
    }

    /// The name of the blade the typed speed, force and passes of `step` are
    /// for, and what to say when the step cuts with another one.
    pub fn values_note(
        &self,
        step: &Step,
        plotter: &PlotterProfile,
        machine: Option<&MachineId>,
    ) -> (Option<String>, Option<String>) {
        let Some(typed) = step
            .values_for
            .as_deref()
            .filter(|_| step.tool == Tool::Blade)
        else {
            return (None, None);
        };
        let own = self.own_machine(plotter, machine);
        let listed = own
            .as_ref()
            .and_then(|id| self.machines.get(id)?.tool(typed));
        let was = listed.map_or_else(|| self.blade_name(own.as_ref(), typed), |t| t.name.clone());
        let now = self.tool_of(step, plotter, machine);
        let (Some(id), Some(name)) = (now.id, now.name) else {
            return (Some(was), None);
        };
        let set: Vec<&str> = [
            step.speed.map(|_| "speed"),
            step.force.map(|_| "force"),
            step.passes.map(|_| "passes"),
        ]
        .into_iter()
        .flatten()
        .collect();
        if id == typed || set.is_empty() {
            return (Some(was), None);
        }
        let (what, many) = match set.as_slice() {
            [one] => ((*one).to_string(), *one == "passes"),
            [first @ .., last] => (format!("{} and {last}", first.join(", ")), true),
            [] => unreachable!("checked above"),
        };
        let (verb, it) = if many {
            ("were", "them")
        } else {
            ("was", "it")
        };
        let article = if listed.is_some() { "the " } else { "" };
        let note = format!(
            "The {what} of this step {verb} set for {article}{was}, and the step cuts with the {name}. Tell the person, and try a small test cut. To get a suggestion for this blade, remove {it} with null."
        );
        (Some(was), Some(note))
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
