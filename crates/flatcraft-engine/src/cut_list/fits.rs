//! What fits together: the first ticked design sets it, and every other one
//! that differs says what differs.
//!
//! [`facts`] works out what must be equal, from the head of an entry and the
//! session alone, never from the design on disk. [`differs`] compares two.
//! Values are compared as a job sent right now would get them, so facts are
//! good only as long as the plotter presets, the materials, the cut log, the
//! machines and the preferences (default material, distance from the edge on
//! a roll) stay as they are: [`Basis`].

use flatcraft_core::document::{JobSettings, Mirror, Step, Tool, WeedLines, WeedSettings};
use flatcraft_device::{PlotterProfile, ProfileError, Protocol, TransportSpec};

use super::Entry;
use crate::machines::{Machine, MachineKind, Machines, kind};
use crate::materials::{invented_values, step_depth, values_of_cut};
use crate::mirror::MirrorFacts;
use crate::session::{CommandError, Session};
use crate::step_tools::ToolWhy;
use crate::troubleshoot::strategy_name;

/// The reason of an entry that came from a design without a machine.
pub const NO_MACHINE: &str =
    "No machine picked. Pick one in Prepare and put the design on the cut list again.";

/// What to do about a thing that is gone, after the sentence that says so.
const PICK_ANOTHER: &str = "Pick another one in Prepare and put the design on the cut list again.";

/// One thing that must be equal.
#[derive(Debug, Clone, PartialEq)]
struct Fact {
    /// What it is called in the window.
    name: &'static str,
    /// What is compared.
    is: String,
    says: Says,
}

/// How a difference is said.
#[derive(Debug, Clone, PartialEq)]
enum Says {
    /// "Other material: Copy paper."
    Name(String),
    /// "Other tool: Deep blade." Two tools can have one name; then it says
    /// what sets them apart: "Other tool: Deep blade, 45° instead of 60°."
    Tool { called: String, like: Like },
    /// "Other speed: 8 instead of 5."
    Value,
    /// "Weed box is on instead of off."
    Switch,
}

/// What a tool is, as far as it is known.
#[derive(Debug, Clone, PartialEq)]
struct Like {
    tool: Tool,
    angle_deg: Option<f64>,
    offset_mm: Option<f64>,
}

impl Like {
    /// The first thing in which `other` differs from this one, in words.
    fn against(&self, other: &Self) -> Option<String> {
        let kind = |tool| match tool {
            Tool::Blade => "a blade",
            Tool::Pen => "a pen",
        };
        let short = |n: f64| (n * 1000.0).round() / 1000.0;
        let differ = |was: Option<f64>, is: Option<f64>, unit: &str| {
            let (was, is) = (short(was?), short(is?));
            (was != is).then(|| format!("{is}{unit} instead of {was}{unit}"))
        };
        if self.tool != other.tool {
            return Some(format!(
                "{} instead of {}",
                kind(other.tool),
                kind(self.tool)
            ));
        }
        differ(self.angle_deg, other.angle_deg, "°")
            .or_else(|| differ(self.offset_mm, other.offset_mm, " mm offset"))
    }
}

impl Fact {
    /// A thing with a name for people, told apart by `id`.
    fn named(name: &'static str, id: impl Into<String>, called: impl Into<String>) -> Self {
        Self {
            name,
            is: id.into(),
            says: Says::Name(called.into()),
        }
    }

    fn value(name: &'static str, value: impl ToString) -> Self {
        Self {
            name,
            is: value.to_string(),
            says: Says::Value,
        }
    }

    fn switch(name: &'static str, on: bool) -> Self {
        Self {
            name,
            is: if on { "on" } else { "off" }.into(),
            says: Says::Switch,
        }
    }

    /// A length, to a thousandth of a millimetre.
    fn mm(name: &'static str, mm: f64) -> Self {
        Self::value(name, format!("{} mm", (mm * 1000.0).round() / 1000.0))
    }

    /// The setting `name` where it does nothing. An earlier fact says why
    /// one design has it and the other has not.
    fn unused(name: &'static str) -> Self {
        Self::value(name, "none")
    }

    /// What `other` says when it differs from this one, the first design's.
    fn against(&self, other: &Self) -> Option<String> {
        let (name, is, was) = (other.name, &other.is, &self.is);
        (is != was).then(|| match &other.says {
            Says::Name(called) => format!("Other {name}: {called}."),
            Says::Tool { called, like } => match &self.says {
                Says::Tool {
                    called: first,
                    like: first_like,
                } if first == called => match first_like.against(like) {
                    Some(apart) => format!("Other {name}: {called}, {apart}."),
                    None => format!("Other {name}: another one with the name {called}."),
                },
                _ => format!("Other {name}: {called}."),
            },
            Says::Value => format!("Other {name}: {is} instead of {was}."),
            Says::Switch => format!("{name} is {is} instead of {was}."),
        })
    }
}

/// What must be equal for two designs to be cut in one job.
#[derive(Debug, Clone, PartialEq)]
pub struct Facts {
    job: Vec<Fact>,
    steps: Vec<StepFacts>,
}

#[derive(Debug, Clone, PartialEq)]
struct StepFacts {
    /// Said in front of a difference, never compared.
    name: String,
    facts: Vec<Fact>,
}

/// What facts depend on besides the entry. While it [holds](Basis::holds),
/// facts worked out before are still right.
#[derive(Debug, Clone, PartialEq)]
pub struct Basis {
    profiles: u64,
    /// The materials and the cut log.
    materials: u64,
    machines: Machines,
    default_material: String,
    roll_start_gap: f64,
    developer: bool,
}

impl Basis {
    pub fn of(s: &Session) -> Self {
        Self {
            profiles: s.profiles.revision(),
            materials: s.materials_revision(),
            machines: s.machines.clone(),
            default_material: s.prefs.default_material.clone(),
            roll_start_gap: s.prefs.roll_start_gap(),
            developer: s.prefs.developer,
        }
    }

    /// Whether `s` still gives the same facts.
    pub fn holds(&self, s: &Session) -> bool {
        self.profiles == s.profiles.revision()
            && self.materials == s.materials_revision()
            && self.machines == s.machines
            && self.default_material == s.prefs.default_material
            && self.roll_start_gap == s.prefs.roll_start_gap()
            && self.developer == s.prefs.developer
    }
}

/// A private copy of `s` to work out [`facts`] of many entries away from the
/// session lock.
pub fn apart(s: &Session) -> Session {
    s.scratch_with(s.new_doc_state())
}

/// Whether the question how to mirror is still open for `e`: a step of it
/// is cut from the back, and nobody chose yet.
pub fn asks_mirror(s: &Session, e: &Entry) -> bool {
    MirrorFacts::of_cutting_steps(&e.job, s).asks()
}

/// Whether `a` and `b` have the same [`facts`] in the same session: they
/// differ at most in their names, numbers and dates.
pub fn same_facts(a: &Entry, b: &Entry) -> bool {
    // Taken apart, so a new field has to be thought of here.
    let Entry {
        id,
        name: _,
        date: _,
        machine,
        machine_name,
        plotter_name,
        media_name,
        job,
        size_mm: _,
        count: _,
        left: _,
        out: _,
    } = a;
    (id, machine, job) == (&b.id, &b.machine, &b.job)
        && (machine_name, plotter_name, media_name)
            == (&b.machine_name, &b.plotter_name, &b.media_name)
}

/// What of `e` must be equal, with the values a job sent right now would
/// get. The error is the reason the row is dimmed by itself: something the
/// design needs is gone. Sending would take a stand-in for some of these;
/// the list never does.
pub fn facts(s: &Session, e: &Entry) -> Result<Facts, String> {
    let (machine, plotter) = cut_on(s, e)?;
    let job = &e.job;
    let media = plotter.media.iter().find(|m| m.id == job.media_id);
    let Some(media) = media else {
        return Err(format!(
            "The mat {} is not available on {}. {PICK_ANOTHER}",
            name_or_id(&e.media_name, &job.media_id),
            machine.name
        ));
    };
    let on_roll = media.is_roll();
    let width = plotter
        .cutting_area_for(&media.id, job.roll_width_mm)
        .filter(|_| on_roll)
        .map_or_else(
            || Fact::unused("roll width"),
            |area| Fact::mm("roll width", area.x0 + area.x1),
        );
    let mirror = MirrorFacts::of_cutting_steps(job, s);
    let mut all = vec![
        Fact::named("machine", &machine.id.0, &machine.name),
        Fact::named("plotter preset", &plotter.id, &plotter.name),
        Fact::named("mat", &media.id, &media.name),
        width,
        Fact::value("mirror", mirror_word(mirror.pressed())),
    ];
    all.extend(start(s, job, &plotter, on_roll));

    let last = job.steps.len() - 1;
    let steps = job.steps.iter().enumerate().map(|(i, step)| {
        let facts = of_step(s, step, &plotter, machine, i == 0, i == last);
        let facts = facts.map_err(|why| match last {
            0 => why,
            _ => format!("{}: {why}", step.name),
        })?;
        Ok(StepFacts {
            name: step.name.clone(),
            facts,
        })
    });
    Ok(Facts {
        steps: steps.collect::<Result<_, String>>()?,
        job: all,
    })
}

/// The first thing in which `other` differs from `first`, the first ticked
/// design; `None` when the two can be cut together.
pub fn differs(first: &Facts, other: &Facts) -> Option<String> {
    let of = |a: &[Fact], b: &[Fact]| a.iter().zip(b).find_map(|(a, b)| a.against(b));
    of(&first.job, &other.job)
        .or_else(|| {
            let steps = |f: &Facts| Fact::value("number of steps", f.steps.len());
            steps(first).against(&steps(other))
        })
        .or_else(|| {
            let several = other.steps.len() > 1;
            first.steps.iter().zip(&other.steps).find_map(|(a, b)| {
                let what = of(&a.facts, &b.facts)?;
                Some(match several {
                    true => format!("{}: {what}", b.name),
                    false => what,
                })
            })
        })
}

/// The machine of `e` and the preset its job is planned with there
/// ([`Session::destination_of`]).
fn cut_on<'s>(s: &'s Session, e: &Entry) -> Result<(&'s Machine, PlotterProfile), String> {
    let Some(id) = &e.machine else {
        return Err(NO_MACHINE.into());
    };
    let Some(machine) = s.machines.get(id) else {
        return Err(format!(
            "The machine {} is gone. {PICK_ANOTHER}",
            name_or_id(&e.machine_name, &id.0)
        ));
    };
    let plotter_id = &e.job.plotter_id;
    match s.profiles.plotter(plotter_id) {
        Ok(_) => {}
        Err(ProfileError::UnknownPreset { .. }) => {
            return Err(format!(
                "The plotter preset {} is gone. {PICK_ANOTHER}",
                name_or_id(&e.plotter_name, plotter_id)
            ));
        }
        Err(broken) => return Err(crate::commands::profile_problem_text(&broken)),
    }
    let to = s.destination_of(Some(id), plotter_id).map_err(reason)?;
    if to.machine_id() != Some(id) {
        return Err(not_there(s, machine, &to.plotter));
    }
    Ok((machine, to.plotter))
}

/// Why a design whose own preset is here does not go to its `machine`;
/// `plotter` is what it is planned with instead.
fn not_there(s: &Session, machine: &Machine, plotter: &PlotterProfile) -> String {
    let name = &machine.name;
    if plotter.transport == TransportSpec::Simulator {
        return "This design is set to a simulator, and that cuts nothing. Pick a machine in Prepare and put the design on the cut list again.".into();
    }
    match s.profiles.plotter(&machine.profile_id) {
        Err(ProfileError::UnknownPreset { .. }) => {
            format!("The plotter preset of {name} is missing. Pick another one for it in Machines.")
        }
        Err(broken) => crate::commands::profile_problem_text(&broken),
        Ok(p) if kind(&p) == MachineKind::Test && !s.prefs.developer => format!(
            "{name} is a test machine, and test machines are switched off. Turn on Show developer machines in Settings, or pick another machine in Prepare and put the design on the cut list again."
        ),
        Ok(_) => format!(
            "{name} has another plotter preset now, and this design is not made for it. Pick the machine again in Prepare and put the design on the cut list again."
        ),
    }
}

/// The words of `e` for a person, without the kind of error in front.
pub(crate) fn reason(e: CommandError) -> String {
    match e {
        CommandError::InvalidParams(m)
        | CommandError::NotFound(m)
        | CommandError::Refused(m)
        | CommandError::Failed(m)
        | CommandError::UnitMissing { text: m, .. } => m,
        unknown @ CommandError::UnknownCommand(_) => unknown.to_string(),
    }
}

/// The name a thing had when the design was put on the list, else its id.
fn name_or_id<'a>(name: &'a str, id: &'a str) -> &'a str {
    if name.trim().is_empty() { id } else { name }
}

fn mirror_word(pressed: Option<Mirror>) -> &'static str {
    match pressed {
        None => "not chosen yet",
        Some(Mirror::Off) => "Off",
        Some(Mirror::Layout) => "Whole layout",
        Some(Mirror::EachGroup) => "Each group in place",
    }
}

/// Start at the origin and its distance. Both do nothing on a mat and on a
/// machine that writes a file for another app.
fn start(s: &Session, job: &JobSettings, plotter: &PlotterProfile, on_roll: bool) -> [Fact; 2] {
    const START: &str = "Start at the origin";
    const GAP: &str = "distance from the edge";
    if !on_roll || matches!(plotter.protocol, Protocol::Export { .. }) {
        return [Fact::unused(START), Fact::unused(GAP)];
    }
    let gap = match job.start_at_origin {
        true => Fact::mm(GAP, crate::start::wanted(job, s.prefs.roll_start_gap()).0),
        false => Fact::unused(GAP),
    };
    [Fact::switch(START, job.start_at_origin), gap]
}

fn of_step(
    s: &Session,
    step: &Step,
    plotter: &PlotterProfile,
    machine: &Machine,
    first: bool,
    last: bool,
) -> Result<Vec<Fact>, String> {
    let on = Some(&machine.id);
    let tool = s.tool_of(step, plotter, on);
    let picked = (step.tool_id.as_deref()).map(|id| (id, name_or_id(&step.tool_name, id)));
    // Without a list a machine has one blade and nothing to pick. A pick
    // made elsewhere still says which tool the design is for.
    let listed = !machine.tools.is_empty();
    let (id, called) = match picked {
        Some((_, name)) if listed && tool.why != ToolWhy::Picked => {
            return Err(format!(
                "The tool {name} is not on {}. {PICK_ANOTHER}",
                machine.name
            ));
        }
        Some((id, name)) if !listed => (Some(id), Some(name)),
        _ => (tool.id.as_deref(), tool.name.as_deref()),
    };
    // Two tools of one machine never share a name, so what the pick saved of
    // its tool is enough.
    let picked_like = step.tool_like.clone().unwrap_or_default();
    let found = crate::materials::find_material(&s.materials.data, step, &s.prefs.default_material);
    if found.missing.is_some() {
        return Err(format!(
            "The material {} is not on this computer. {PICK_ANOTHER}",
            name_or_id(&step.material_name, &step.material_id)
        ));
    }
    let material = s.resolve_material(step, plotter, on).map_err(reason)?;
    let (speed, force, passes) = values_of_cut(step, &material);
    let any = match step.tool {
        Tool::Blade => "Blade",
        Tool::Pen => "Pen",
    };
    let force = match invented_values(step, &material) {
        true => Fact::value("force", "not known"),
        false => Fact::value("force", force),
    };
    let depth = step_depth(step, &material).map_or("none".into(), |d| d.to_string());
    let mut out = vec![
        Fact {
            name: "tool",
            is: format!("{:?}", (step.tool, id, called)),
            says: Says::Tool {
                called: called.unwrap_or(any).into(),
                like: Like {
                    tool: step.tool,
                    angle_deg: picked_like.angle_deg,
                    offset_mm: picked_like.offset_mm,
                },
            },
        },
        Fact::named("material", &material.id, &material.name),
        Fact::value("speed", speed),
        force,
        Fact::value("passes", passes),
        Fact::value("blade setting", depth),
        Fact::value("strategy", strategy_name(step.strategy)),
    ];
    let weed = match step.tool {
        Tool::Blade => step.weed,
        Tool::Pen => WeedSettings::default(),
    };
    out.extend(weeding(&weed));
    // Nothing comes after the last step and nothing before the first one.
    out.extend([
        Fact::switch(
            "Mat stays loaded after this step",
            last || step.mat_stays_loaded,
        ),
        Fact::switch("Pause before this step", first || step.pause_before),
    ]);
    Ok(out)
}

/// The weeding settings, the two switches first: they say which of the
/// others do something.
fn weeding(w: &WeedSettings) -> [Fact; 5] {
    let lines = match w.lines {
        WeedLines::Off => "Off",
        WeedLines::Horizontal => "Horizontal",
        WeedLines::Vertical => "Vertical",
        WeedLines::Both => "Both",
    };
    let mm = |name, mm, used: bool| match used {
        true => Fact::mm(name, mm),
        false => Fact::unused(name),
    };
    [
        Fact::switch("Weed box", w.weed_box),
        Fact::value("weed lines", lines),
        mm("box margin", w.margin_mm, w.any()),
        Fact::switch("One box per object", w.weed_box && w.per_object),
        mm("line spacing", w.spacing_mm, w.lines != WeedLines::Off),
    ]
}
