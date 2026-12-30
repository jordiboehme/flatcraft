//! Which tool of its machine a step uses, and the preset it cuts with then:
//! the machine's preset with the offset of the step's own blade. Every place
//! that plans, shows, simulates or sends a step takes the preset from
//! [`Session::plotter_of_step`]. A machine without a list of tools gets its
//! preset back unchanged.

use flatcraft_core::document::{Document, Step, StepId, Tool, ToolLike};
use flatcraft_device::{KnifeCompensation, PlotterProfile};

use crate::cutlog::{Whose, day_in_words};
use crate::machine_tools::MachineTool;
use crate::machines::{Machine, MachineId, blade_of_cuts};
use crate::materials::{ANOTHER_BLADE, REMOVED_BLADE};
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
    /// This material was cut well with it on that day ("12 Dec"). `like` is
    /// set when that blade is gone and this one takes its place by the angle:
    /// what both are, "60° blade".
    Worked { day: String, like: Option<String> },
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
pub(crate) fn plain(name: &str) -> String {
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

/// What [`Session::unsettled_values`] finds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UnsettledValues {
    /// Typed for another blade; both as they stand in a sentence.
    Other { was: String, now: String },
    /// They name no blade while the machine has several. `now` is the name
    /// of the blade the step cuts with.
    Unknown { now: String },
}

impl UnsettledValues {
    /// Why "Save as my setting" is dimmed.
    pub fn save_why(&self) -> String {
        match self {
            Self::Other { was, now } => crate::materials::save_other_blade_why(was, now),
            Self::Unknown { now } => crate::materials::save_unknown_blade_why(now),
        }
    }
}

/// The blade the typed values of a blade step are of ([`Session::values_note`]).
enum TypedBlade {
    /// A pen step, or nothing to say.
    Nothing,
    /// They name no blade, on a machine with several; it cuts with `now`.
    Unknown { now: String },
    /// They are of the blade it cuts with.
    Fits { was: String },
    /// Of another one. `now` is `None` on a machine without a list.
    Other {
        was: String,
        article: &'static str,
        now: Option<String>,
    },
}

/// The line of a step whose picked blade is not on this machine, and none
/// like it either.
fn nothing_like(wanted: &str, name: &str) -> String {
    format!(
        "This project used {wanted}. This machine has no blade like it, so the step cuts with the {name}."
    )
}

/// The line of a step that takes the tool closest to its own.
fn closest_here(wanted: &str, name: &str) -> String {
    format!("This project used {wanted}. {name} is the closest one here.")
}

/// Which of speed, force and passes are typed for `step`.
fn typed_words(step: &Step) -> Vec<&'static str> {
    [
        step.speed.map(|_| "speed"),
        step.force.map(|_| "force"),
        step.passes.map(|_| "passes"),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// "The speed and force of this step were", for the values `set` (not
/// empty).
fn typed_lead(set: &[&str]) -> String {
    let what = match set {
        [] => String::new(),
        [one] => (*one).to_string(),
        [first @ .., last] => format!("{} and {last}", first.join(", ")),
    };
    let many = set.len() > 1 || set == ["passes"];
    let verb = if many { "were" } else { "was" };
    format!("The {what} of this step {verb}")
}

/// The line of values typed for the blade `was` (with its article) in a
/// step that cuts with another one.
fn typed_for_another(set: &[&str], was: &str, cuts: &str) -> String {
    format!("{} set for {was}, and {cuts}.", typed_lead(set))
}

/// The line of typed values FlatCraft knows no blade of.
fn typed_for_none(set: &[&str], now: &str) -> String {
    format!(
        "{} set by hand, and FlatCraft does not know for which blade. The step cuts with the {now}.",
        typed_lead(set)
    )
}

/// `note`, a line of [`Session::values_note`] about `step`, with the names
/// the blades have now: `was`, the blade the values were typed for, and
/// `now`, the one that cuts. The same facts, so a line it does not know
/// stays as it is.
pub(crate) fn values_note_today(
    note: &str,
    step: &Step,
    was: Option<&str>,
    now: &str,
) -> Option<String> {
    let set = typed_words(step);
    let lead = typed_lead(&set);
    let rest = note.strip_prefix(lead.as_str())?;
    if rest.starts_with(" set by hand,") {
        Some(typed_for_none(&set, now))
    } else if rest.starts_with(" set for the ") && rest.contains(", and the step cuts with the ") {
        let was = format!("the {}", was?);
        Some(typed_for_another(
            &set,
            &was,
            &format!("the step cuts with the {now}"),
        ))
    } else {
        None
    }
}

/// `note`, a line of [`Session::tool_note`] about a step that wanted the
/// tool `wanted`, with the name `now` in the place of `then`.
pub(crate) fn tool_note_today(note: &str, wanted: &str, then: &str, now: &str) -> Option<String> {
    [nothing_like, closest_here]
        .into_iter()
        .find(|line| line(wanted, then) == note)
        .map(|line| line(wanted, now))
}

/// "a 45° blade".
fn a_blade(angle_deg: f64) -> String {
    let name = crate::machine_tools::blade_name(angle_deg);
    let article = if name.starts_with('8') { "an" } else { "a" };
    format!("{article} {name}")
}

/// The offset FlatCraft steers the blade with on `plotter`.
pub(crate) fn steered_mm(plotter: &PlotterProfile) -> Option<f64> {
    match plotter.knife_compensation {
        KnifeCompensation::Host { offset_mm, .. } => Some(offset_mm),
        _ => None,
    }
}

/// Whether `m` has blades to choose from.
pub(crate) fn has_several_blades(m: &Machine) -> bool {
    m.tools.iter().filter(|t| t.is_blade()).count() > 1
}

impl Session {
    /// The tool `step` uses in a job on `plotter`, on the person's `machine`,
    /// else on the machine of that plotter (a simulator plays as its plotter
    /// would cut). A blade step takes the blade the person picked or one like
    /// it, else the one its material was last cut well with
    /// ([`CutLog::blade_that_worked`]) or one like that, else the one that was
    /// last in; a pen step only the pen the person
    /// picked or one like it, else one of no name, called as in the file.
    ///
    /// [`CutLog::blade_that_worked`]: crate::cutlog::CutLog::blade_that_worked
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
            (None, Tool::Blade) => {
                if !has_several_blades(m) {
                    return m
                        .blade_tool()
                        .map_or(none, |tool| of(tool, ToolWhy::OnlyOne));
                }
                self.worked_with(step, plotter, m)
                    .or_else(|| Some((m.blade_tool()?, ToolWhy::InMachine)))
                    .map_or(none, |(tool, why)| of(tool, why))
            }
        }
    }

    /// The blade of `m` the material of `step` was last cut well with. When
    /// that one is gone, the one of the same name takes its place, then the
    /// one [`find_tool`] finds by the angle. Never a blade that is known to
    /// have another angle: what worked with 60 degrees says nothing of 45.
    fn worked_with<'m>(
        &self,
        step: &Step,
        plotter: &PlotterProfile,
        m: &'m Machine,
    ) -> Option<(&'m MachineTool, ToolWhy)> {
        let was = self.blade_that_worked(&step.material_id, plotter, &m.id)?;
        let other_angle = |t: &MachineTool| matches!((t.angle_deg, was.angle_deg), (Some(a), Some(b)) if !same_angle(a, b));
        let day = || {
            let tz = jiff::tz::TimeZone::system();
            day_in_words(&was.date, jiff::Timestamp::now(), &tz)
        };
        // The first blade has one id on every machine of a model.
        let same = self
            .blade_tool_of(m, &was.blade)
            .or_else(|| blade_of_cuts(m, Some(&was.blade)))
            .filter(|t| was.whose == Whose::Own || !other_angle(t));
        let name = was.name.as_deref().map(plain).unwrap_or_default();
        let named = || {
            let mut blades = m.tools.iter().filter(|t| t.is_blade());
            blades.find(|t| !name.is_empty() && plain(&t.name) == name && !other_angle(t))
        };
        if let Some(tool) = same.or_else(named) {
            let why = ToolWhy::Worked {
                day: day(),
                like: None,
            };
            return Some((tool, why));
        }
        let like = ToolLike {
            angle_deg: Some(was.angle_deg?),
            ..ToolLike::default()
        };
        let (tool, _) = find_tool(m, plotter, Tool::Blade, "", "", &like)?;
        let why = ToolWhy::Worked {
            day: day(),
            like: was.angle_deg.map(crate::machine_tools::blade_name),
        };
        Some((tool, why))
    }

    /// The person's machine whose tools a step of a job on `plotter` uses
    /// ([`Session::tool_of`]).
    pub fn machine_for_step(
        &self,
        plotter: &PlotterProfile,
        machine: Option<&MachineId>,
    ) -> Option<&Machine> {
        self.machines.get(&self.own_machine(plotter, machine)?)
    }

    /// What to say about the tool of `step`, or `None` when nothing needs
    /// saying: a similar tool was taken, the picked one is not here, or no
    /// blade is picked while the machine has several, and why it is this one.
    pub fn tool_note(
        &self,
        step: &Step,
        plotter: &PlotterProfile,
        machine: Option<&MachineId>,
    ) -> Option<String> {
        let tool = self.tool_of(step, plotter, machine);
        let name = tool.name.as_deref()?;
        let wanted = step.tool_name.as_str();
        let not_here = step.tool_id.is_some() && !wanted.is_empty();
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
                let angles = angle.zip(here.and_then(|t| t.angle_deg));
                match angles.filter(|_| other_angle && plain(wanted) == plain(name)) {
                    Some((was, is)) => Some(format!(
                        "This project used {} called {wanted}. The {name} here is {}, and this step cuts with it.",
                        a_blade(was),
                        a_blade(is)
                    )),
                    None => (plain(wanted) != plain(name) || other_angle)
                        .then(|| closest_here(wanted, name)),
                }
            }
            ToolWhy::NotHere => Some(format!(
                "This machine has no pen like {name}. The step draws with its own speed and force."
            )),
            // A picked blade that nothing here is like.
            ToolWhy::InMachine | ToolWhy::OnlyOne if not_here => Some(nothing_like(wanted, name)),
            ToolWhy::InMachine => Some(format!(
                "No blade is picked for this step, so it cuts with the {name}, the one that was last in the machine. The start check names it, and asks for it when another tool is in then."
            )),
            ToolWhy::Worked { day, like } => {
                let material = self.material_said(step);
                let why = match like {
                    Some(like) => format!(
                        "{material} worked with another {like} on {day}. The {name} is the closest one here."
                    ),
                    None => format!("{material} worked with the {name} on {day}."),
                };
                Some(if not_here {
                    format!("{} {why}", nothing_like(wanted, name))
                } else {
                    why
                })
            }
            ToolWhy::OnlyOne => None,
        }
    }

    /// The name of the blade the typed speed, force and passes of `step` are
    /// for, and what to say when the step cuts with another one, or when
    /// they name no blade on a machine with several. Facts only: each place
    /// adds what to do about them.
    pub fn values_note(
        &self,
        step: &Step,
        plotter: &PlotterProfile,
        machine: Option<&MachineId>,
    ) -> (Option<String>, Option<String>) {
        let set = typed_words(step);
        match self.typed_blade(step, plotter, machine) {
            TypedBlade::Nothing => (None, None),
            TypedBlade::Unknown { now } => {
                let note = (!set.is_empty()).then(|| typed_for_none(&set, &now));
                (None, note)
            }
            TypedBlade::Fits { was } => (Some(was), None),
            TypedBlade::Other { was, article, now } => {
                let cuts = match &now {
                    Some(now) => format!("the step cuts with the {now}"),
                    None => "this machine cuts with another blade".into(),
                };
                let note = (!set.is_empty())
                    .then(|| typed_for_another(&set, &format!("{article}{was}"), &cuts));
                (Some(was), note)
            }
        }
    }

    /// Why the typed values of `step` are no setting of the blade it cuts
    /// with yet, when [`Session::values_note`] says something.
    pub fn unsettled_values(
        &self,
        step: &Step,
        plotter: &PlotterProfile,
        machine: Option<&MachineId>,
    ) -> Option<UnsettledValues> {
        self.values_note(step, plotter, machine).1?;
        match self.typed_blade(step, plotter, machine) {
            TypedBlade::Other { was, article, now } => Some(UnsettledValues::Other {
                was: format!("{article}{was}"),
                now: now.map_or_else(|| ANOTHER_BLADE.into(), |now| format!("the {now}")),
            }),
            TypedBlade::Unknown { now } => Some(UnsettledValues::Unknown { now }),
            TypedBlade::Nothing | TypedBlade::Fits { .. } => None,
        }
    }

    /// Which blade the typed values of `step` are of, next to the one it
    /// cuts with.
    fn typed_blade(
        &self,
        step: &Step,
        plotter: &PlotterProfile,
        machine: Option<&MachineId>,
    ) -> TypedBlade {
        if step.tool != Tool::Blade {
            return TypedBlade::Nothing;
        }
        let own = self.own_machine(plotter, machine);
        let m = own.as_ref().and_then(|id| self.machines.get(id));
        let now = self.tool_of(step, plotter, machine);
        let Some(typed) = step.values_for.as_deref() else {
            let several = m.is_some_and(has_several_blades);
            return match now.name {
                Some(now) if several => TypedBlade::Unknown { now },
                _ => TypedBlade::Nothing,
            };
        };
        let listed = m.and_then(|m| m.tool(typed));
        // The step still has the pick the values were typed for.
        let picked = step.tool_id.as_deref() == Some(typed);
        let in_file = Some(step.tool_name.as_str()).filter(|n| picked && !n.is_empty());
        let kept = own
            .as_ref()
            .and_then(|id| self.cut_log().blade_angle(&id.0, typed));
        let (was, article) = match (listed, kept, in_file) {
            (Some(tool), ..) => (tool.name.clone(), "the "),
            (None, Some(_), _) => (REMOVED_BLADE.to_string(), ""),
            (None, None, Some(name)) => (name.to_string(), "the "),
            // No name for it anywhere.
            (None, None, None) if self.materials.data.blade(typed).is_none() => {
                (ANOTHER_BLADE.to_string(), "")
            }
            (None, None, None) => (self.blade_name(own.as_ref(), typed), "the "),
        };
        let same = match &now.id {
            Some(id) => id == typed,
            None => self.blade_of_cut(step, plotter, machine).as_deref() == Some(typed),
        };
        // A blade of the same name and angle is that blade to the person.
        let name = listed.map(|t| t.name.as_str()).or(in_file);
        let angle = listed
            .and_then(|t| t.angle_deg)
            .or_else(|| step.tool_like.as_ref()?.angle_deg.filter(|_| picked))
            .or(kept);
        let here = now.id.as_deref().and_then(|id| m?.tool(id)?.angle_deg);
        let alike = name
            .map(plain)
            .is_some_and(|n| Some(n) == now.name.as_deref().map(plain))
            && matches!((angle, here), (Some(a), Some(b)) if same_angle(a, b));
        if same || alike {
            TypedBlade::Fits { was }
        } else {
            TypedBlade::Other {
                was,
                article,
                now: now.name.filter(|_| now.id.is_some()),
            }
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
        has_several_blades(m)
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
