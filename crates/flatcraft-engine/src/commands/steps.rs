//! Steps: the runs of a job, each with its own tool, material and
//! settings, and the objects in each (`steps.*`, `object.set_step`). See
//! [`crate::steps`] for the rules.

use std::collections::BTreeSet;

use flatcraft_core::document::{
    Document, MAX_STEPS, ObjectId, STEP_COLOURS, Step, StepColour, StepId, Tool, ToolLike,
};
use flatcraft_device::PlotterProfile;
use serde::Deserialize;
use serde_json::{Value, json};

use super::group::clean_name;
use super::profiles::{
    Overrides, StrategyParam, WeedingParams, material_label, put_material, put_weeding, step_mut,
    weed_json,
};
use super::{NoParams, command, ids_json, resolve_ids};
use crate::machine_tools::MachineTool;
use crate::machines::Machine;
use crate::session::{CommandError, Origin, Session};
use crate::step_tools::{NO_LIST, StepTool, ToolWhy, has_several_blades, tool_named};
use crate::steps::{self, LAST, TOO_MANY, missing};

/// The most characters a step's note holds.
pub(crate) const MAX_NOTE_CHARS: usize = 2000;

/// The row of step `id` in `steps.list`, `steps.add`, `steps.set`,
/// `steps.show` and `document.state`.
pub(crate) fn step_json(s: &Session, doc: &Document, id: StepId) -> Value {
    let Some(step) = doc.job.step(id) else {
        return Value::Null;
    };
    let objects = doc.objects.iter().filter(|o| o.step == id).count();
    let ToolFacts {
        tool,
        note,
        values_for,
        values_note,
    } = tool_facts(s, doc, step);
    json!({
        "id": step.id.0,
        "name": step.name,
        "colour": step.colour.0,
        "material_colour": step.material_colour.map(flatcraft_core::colour::to_hex),
        "tool": step.tool,
        "tool_id": step.tool_id,
        "tool_name": tool.name,
        "uses_tool_id": tool.id,
        "tool_note": note,
        "values_for": values_for,
        "values_note": values_note,
        "material_id": step.material_id,
        "speed": step.speed,
        "force": step.force,
        "passes": step.passes,
        "blade_setting": step.blade_setting,
        "note": step.note,
        "pause_before": step.pause_before,
        "mat_stays_loaded": step.mat_stays_loaded,
        "strategy": step.strategy,
        "weed": weed_json(&step.weed),
        "objects": objects,
        "hidden": doc.step_view.hidden.contains(&id),
        "active": doc.active_step() == id,
        "hand_actions": steps::hand_actions_of(s, doc, id),
        "hand_action_reason": steps::hand_action_reason(s, doc, id),
    })
}

/// What the replies say about the tool of a step, where its job goes.
pub(crate) struct ToolFacts {
    pub tool: StepTool,
    pub note: Option<String>,
    pub values_for: Option<String>,
    pub values_note: Option<String>,
}

/// What an agent does about [`Session::tool_note`] of `step`.
fn tool_advice(step: &Step, tool: &StepTool) -> String {
    let not_found = step.tool_id.is_some() && !step.tool_name.is_empty();
    match (&tool.why, &tool.name) {
        (ToolWhy::NotHere, Some(name)) => format!(" Ask the person to put in {name}."),
        (ToolWhy::InMachine, _) if !not_found => " Tell the person which blade that is. If another blade goes in before the job is sent, the step cuts with that one. Pick one with tool_id to be sure.".into(),
        (ToolWhy::Worked { .. }, _) if !not_found => " The step cuts with this blade while none is picked, and the start check asks for it when another tool is in then. Tell the person. Pick one with tool_id to cut with another one.".into(),
        _ => String::new(),
    }
}

/// What an agent does about [`Session::values_note`] of `step`.
fn values_advice(step: &Step) -> String {
    let set = [step.speed.is_some(), step.force.is_some()];
    let many = step.passes.is_some() || set == [true, true];
    let it = if many { "them" } else { "it" };
    format!(
        " Tell the person, and try a small test cut. To get a suggestion for this blade, remove {it} with null."
    )
}

pub(crate) fn tool_facts(s: &Session, doc: &Document, step: &Step) -> ToolFacts {
    let mut facts = ToolFacts {
        tool: StepTool {
            id: None,
            name: None,
            offset_mm: None,
            why: ToolWhy::OnlyOne,
        },
        note: None,
        values_for: None,
        values_note: None,
    };
    if let Ok(to) = s.destination_for(doc) {
        let (plotter, machine) = (&to.plotter, to.machine_id());
        facts.tool = s.tool_of(step, plotter, machine);
        let note = s.tool_note(step, plotter, machine);
        facts.note = note.map(|note| note + &tool_advice(step, &facts.tool));
        (facts.values_for, facts.values_note) = s.values_note(step, plotter, machine);
        facts.values_note = facts.values_note.map(|note| note + &values_advice(step));
    }
    facts
}

/// The person's machine the job of the active document goes to, and the
/// preset it is planned with.
fn goes_to_machine(s: &Session) -> Result<(Option<Machine>, PlotterProfile), CommandError> {
    let to = s.destination(s.doc().id())?;
    let machine = s.own_machine(&to.plotter, to.machine_id());
    let machine = machine.and_then(|id| s.machines.get(&id).cloned());
    Ok((machine, to.plotter))
}

/// Puts `tool` of the list into `step`: a pen brings its speed and force,
/// as far as `preset` allows them.
fn put_tool(step: &mut Step, tool: &MachineTool, preset: &PlotterProfile) {
    let pen = tool.is_pen();
    let (speed, force) = if pen {
        tool.pen_values(preset)
    } else {
        (None, None)
    };
    step.tool_id = Some(tool.id.clone());
    step.tool_name.clone_from(&tool.name);
    step.tool_like = Some(ToolLike {
        angle_deg: tool.angle_deg.filter(|_| !pen),
        offset_mm: (!pen).then(|| tool.offset_mm.unwrap_or(preset.blade_offset_mm)),
        speed,
        force,
    });
    if pen {
        step.speed = speed.or(step.speed);
        step.force = force.or(step.force);
    }
}

/// Picks for `step` the blade it cuts with now where the active document
/// goes, on a machine with several: a rating or another blade in the machine
/// changes nothing for it then.
pub(crate) fn pick_used_blade(s: &Session, step: &mut Step) -> Result<(), CommandError> {
    let (Some(m), preset) = goes_to_machine(s)? else {
        return Ok(());
    };
    if step.tool == Tool::Blade
        && has_several_blades(&m)
        && let Some(id) = s.tool_of(step, &preset, Some(&m.id)).id
        && let Some(tool) = m.tool(&id)
    {
        put_tool(step, tool, &preset);
    }
    Ok(())
}

/// Why `tool_id: ""` is refused.
const EMPTY_TOOL_ID: &str =
    "tool_id is empty. Give the id or the name of a tool, or null to pick none.";

/// `tool_id` of `steps.set` and `steps.add`: an id or a name of a tool of
/// the machine, or `None` for no picked tool.
fn pick_tool(s: &mut Session, id: StepId, wanted: Option<&str>) -> Result<(), CommandError> {
    let (machine, preset) = goes_to_machine(s)?;
    let step = step_mut(s, id)?;
    let Some(wanted) = wanted else {
        step.forget_tool();
        return Ok(());
    };
    if wanted.trim().is_empty() {
        return Err(CommandError::Refused(EMPTY_TOOL_ID.into()));
    }
    let found = match &machine {
        Some(m) => tool_named(m, step.tool, wanted),
        None => Err(NO_LIST.into()),
    };
    match found {
        Ok(tool) => put_tool(step, tool, &preset),
        // The id the step has from another computer, given back.
        Err(_) if step.tool_id.as_deref() == Some(wanted) => {}
        Err(why) => return Err(CommandError::Refused(why)),
    }
    Ok(())
}

/// Whether the job of the active document goes to a machine with a list of
/// tools. Only there does a blade or a pen leave its values behind: without
/// a list everything stays as it always was.
fn has_list(s: &Session) -> bool {
    matches!(goes_to_machine(s), Ok((Some(m), _)) if !m.tools.is_empty())
}

/// Makes `step` a new pen step ([`start_pen`]) with the pen that was last
/// in the machine, when there is one.
pub(crate) fn start_new_pen(s: &Session, step: &mut Step) {
    step.tool = Tool::Pen;
    start_pen(step);
    let Ok((Some(m), preset)) = goes_to_machine(s) else {
        return;
    };
    let last = m.remembered.pen.as_deref().and_then(|id| m.tool(id));
    if let Some(pen) = last.filter(|t| t.is_pen()) {
        put_tool(step, pen, &preset);
    }
}

/// Every step of `doc` in cut order, as [`step_json`] rows.
pub(crate) fn steps_json(s: &Session, doc: &Document) -> Value {
    Value::Array(
        doc.job
            .steps
            .iter()
            .map(|st| step_json(s, doc, st.id))
            .collect(),
    )
}

// ---------------------------------------------------------------- steps.list

fn run_list(s: &mut Session, _: NoParams, _: Origin) -> Result<Value, CommandError> {
    Ok(json!({ "steps": steps_json(s, &s.doc().document) }))
}

command!(
    StepsList,
    id: "steps.list",
    title: "List steps",
    mutates: false,
    params: NoParams,
    run: run_list,
    description: concat!(
        "Lists the steps of the active document in cut order. A step is one run of the job with its own tool, material and settings, like a layer: every object is in exactly one step, and the job cuts the steps one after the other, with a pause between them where the person can change the blade, the pen or the material. Use it to see which steps there are and which one is active before you add objects (new objects go into the active step). Returns {steps: [",
        "{id, name, colour (0 to 8: one of the 9 step colours), material_colour (\"#RRGGBB\": the colour of the sheet the step is cut from, or of the pen it draws with, or null for none; the start check asks for it, and it changes no line of the design), tool: blade|pen, tool_id (the blade or pen of the machine picked for this step, null: none is picked), tool_name (the name of the blade or pen the step uses on the machine its job goes to, whether picked or not; null: a machine with one blade and no list of tools, or a pen without a name), uses_tool_id (its id there, see machines.list; it differs from tool_id when the machine does not have the picked tool and a similar one is used), tool_note (null, or what to tell the person about the tool: which blade a step without a picked one will cut with and why, or that another tool than the project's is used), values_for (null, or the name of the blade the step's speed, force and passes were typed for), values_note (null, or that these values were typed for another blade than the step cuts with, or for no blade FlatCraft knows: tell the person), material_id, speed, force, passes (null: the material's value), blade_setting (1 to 10, or null: the material's blade depth), note (what the person does before this step), pause_before (true: the job waits for the person before this step), mat_stays_loaded (true: the mat stays in the machine after this step), strategy, weed: {box, margin_mm, per_object, lines, spacing_mm}, objects (how many objects are in it), hidden (true: the window does not draw it, but it is still cut), active (true: the step being edited, where new objects go), hand_actions: [text] (what the person does by hand before this step, against the step before it: the note, the tool swap, the blade cap or another pen, the material or another colour of it, the mat; a step before with nothing to cut does not count; the job's check says the same; a step with any cannot have its pause turned off), hand_action_reason (null, or why its pause cannot be turned off: \"This step needs you to <what> first, so FlatCraft has to pause.\")}",
        "]}."
    ),
);

// ---------------------------------------------------------------- steps.add

/// What a step puts in the machine's tool holder.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ToolParam {
    /// A blade cuts.
    Blade,
    /// A pen draws.
    Pen,
}

impl From<ToolParam> for Tool {
    fn from(p: ToolParam) -> Self {
        match p {
            ToolParam::Blade => Tool::Blade,
            ToolParam::Pen => Tool::Pen,
        }
    }
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AddParams {
    /// The step's name, one line. Default "Step N" with the smallest free N.
    pub name: Option<String>,
    /// The id of the step the new one follows in the cut order, and takes its material, speed, force, passes and blade setting from. Default: the active step.
    pub after: Option<u32>,
    /// blade (default) or pen.
    pub tool: Option<ToolParam>,
    /// The blade or pen of the machine to use: its id or its name, as machines.list gives them (tools), of the kind tool says. null: none is picked. Left out: a blade step takes over that of the step it follows, a pen step takes the pen that was last in the machine.
    #[serde(default, deserialize_with = "present")]
    pub tool_id: Option<Option<String>>,
    /// The material id (see materials.list). Default: the material of the step it follows.
    pub material_id: Option<String>,
    /// Object or group ids to move into the new step (as object.set_step), or with project to project into it (as object.project). Default: none.
    #[serde(default)]
    pub ids: Vec<u64>,
    /// With ids: project them into the new step instead of moving them. Default false.
    #[serde(default)]
    pub project: bool,
    /// The colour of the sheet this step is cut from, or of the pen it draws with, as #RRGGBB, or null for none (default). It changes no line of the design.
    #[serde(default, deserialize_with = "present")]
    pub material_colour: Option<Option<String>>,
}

/// The force a new pen step starts with: a pen only needs to touch.
pub const PEN_FORCE: u8 = 10;
/// The speed a new pen step starts with.
pub const PEN_SPEED: u8 = 5;

/// Makes `step` a new pen step: force [`PEN_FORCE`], speed [`PEN_SPEED`],
/// no passes override (a pen draws each line once), no blade setting, and no
/// pen of the machine's list.
pub(crate) fn start_pen(step: &mut Step) {
    step.force = Some(PEN_FORCE);
    step.speed = Some(PEN_SPEED);
    step.passes = None;
    step.blade_setting = None;
    step.values_for = None;
    step.forget_tool();
}

/// "material_colour must look like #RRGGBB."
const BAD_MATERIAL_COLOUR: &str = "material_colour must look like #RRGGBB.";

/// A `material_colour` parameter: `None` when left out, `Some(None)` for
/// `null`, `Some(Some(colour))` for `#RRGGBB`.
fn material_colour(p: Option<Option<String>>) -> Result<Option<Option<[u8; 3]>>, CommandError> {
    p.map(|v| {
        v.map(|t| {
            flatcraft_core::colour::parse_hex(&t)
                .ok_or_else(|| CommandError::InvalidParams(BAD_MATERIAL_COLOUR.into()))
        })
        .transpose()
    })
    .transpose()
}

fn run_add(s: &mut Session, p: AddParams, origin: Origin) -> Result<Value, CommandError> {
    let name = p.name.as_deref().map(clean_name).transpose()?;
    let sheet = material_colour(p.material_colour)?;
    let material = p
        .material_id
        .as_deref()
        .map(|id| material_label(s, id))
        .transpose()?;
    let doc = &s.doc().document;
    if doc.job.steps.len() >= MAX_STEPS {
        return Err(CommandError::Refused(TOO_MANY.into()));
    }
    let after = match p.after {
        Some(id) => {
            steps::exists(doc, StepId(id))?;
            StepId(id)
        }
        None => steps::active(doc),
    };
    let mut step = doc.job.new_step(after);
    if let Some(name) = name {
        step.name = name;
    }
    if let Some(m) = material {
        put_material(&mut step, &m);
    }
    if let Some(c) = sheet {
        step.material_colour = c;
    }
    // A pen's speed and force never go to a blade.
    let listed = has_list(s);
    let after_a_pen = doc
        .job
        .step(after)
        .is_some_and(|from| from.tool == Tool::Pen && (listed || from.tool_id.is_some()));
    if after_a_pen {
        step.speed = None;
        step.force = None;
    }
    if let Some(tool) = p.tool {
        step.tool = tool.into();
        if step.tool == Tool::Pen {
            match p.tool_id {
                None => start_new_pen(s, &mut step),
                Some(_) => start_pen(&mut step),
            }
        }
    }
    let id = step.id;
    let active = doc.active_step();
    let document = &mut s.doc_mut().document;
    let job = &mut document.job;
    let at = job.index_of(after).map_or(job.steps.len(), |i| i + 1);
    job.steps.insert(at, step);
    // Step ids are used again: the new step starts shown, and the active
    // step stays the one that was active.
    document.step_view.hidden.remove(&id);
    document.step_view.active = active;
    if let Some(wanted) = &p.tool_id {
        pick_tool(s, id, wanted.as_deref())?;
    }
    // The objects go into it in the same undo step; a refusal refuses the
    // whole command, so no step is left behind.
    let moved = match (p.ids.is_empty(), p.project) {
        (true, _) => None,
        (false, false) => Some(run_set_step(
            s,
            SetStepParams {
                ids: p.ids,
                step: id.0,
            },
            origin,
        )?),
        (false, true) => Some(run_project(
            s,
            ProjectParams {
                ids: p.ids,
                step: id.0,
            },
            origin,
        )?),
    };
    let mut reply = step_json(s, &s.doc().document, id);
    if let (Some(Value::Object(m)), Value::Object(r)) = (moved, &mut reply) {
        for key in ["ids", "projections"] {
            if let Some(v) = m.get(key) {
                r.insert(key.into(), v.clone());
            }
        }
    }
    Ok(reply)
}

command!(
    StepsAdd,
    id: "steps.add",
    title: "Add step",
    mutates: true,
    params: AddParams,
    run: run_add,
    description: concat!(
        "Adds a step to the active document, in one undo step. Use it when part of the design needs another tool or material, or a pause: a pen drawing before the blade cuts around it, or a deeper cut through the backing after the person weeds and puts on transfer tape. The new step goes right after the step after (default: the active step) in the cut order and takes its material, speed, force, passes and blade setting. It gets the first step colour no other step uses, an empty note, a pause before it and the mat staying loaded after it. name defaults to \"Step N\" with the smallest free N; tool is blade (default) or pen (a pen step takes the pen that was last in the machine with its speed and force, else it starts at force 10 and speed 5; it has no passes override and no blade setting; a pen draws each line once); tool_id picks the blade or pen as steps.set does; a blade step after a pen step with a picked pen takes over no speed and force; material_id picks another material, which clears the speed, force and passes it took over. The active step stays as it is: make the new one active with steps.show to put new objects into it. ids moves those objects or groups into the new step in the same undo step, with the rules and refusals of object.set_step; with project: true they are projected into it instead, as object.project. A refusal there adds no step. material_colour: the colour of the sheet this step is cut from, or of the pen it draws with, as #RRGGBB, or null for none. The window shows it and the start check asks the person for that sheet or pen; it changes no line of the design. A new step has none unless you give one; a text that is not #RRGGBB is refused with \"material_colour must look like #RRGGBB.\" and adds no step. A project has at most 9 steps; a tenth is refused with \"A project has at most 9 steps.\" An after that names no step is refused with \"Step <id> does not exist.\" Returns the new step as steps.list lists it: ",
        "{id, name, colour, material_colour, tool, tool_id, tool_name, uses_tool_id, tool_note, values_for, values_note, material_id, speed, force, passes, blade_setting, note, pause_before, mat_stays_loaded, strategy, weed, objects, hidden, active, hand_actions, hand_action_reason}",
        ", with ids: [id] (every object that moved) after a move or projections: [id] after a projection, and became_plain when that made projections plain."
    ),
);

// ---------------------------------------------------------------- steps.set

/// A field that is present: `Some(None)` for `null`, `Some(Some(v))` for a
/// value. A missing field stays `None` (`#[serde(default)]`).
fn present<'de, D, T>(d: D) -> Result<Option<Option<T>>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(d).map(Some)
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetParams {
    /// The step to change (see steps.list).
    pub id: u32,
    /// A new name, one line.
    pub name: Option<String>,
    /// The step colour, 0 to 8.
    pub colour: Option<u32>,
    /// The colour of the sheet this step is cut from, or of the pen it draws with, as #RRGGBB. null removes it. It changes no line of the design.
    #[serde(default, deserialize_with = "present")]
    pub material_colour: Option<Option<String>>,
    /// blade or pen.
    pub tool: Option<ToolParam>,
    /// The material id (see materials.list). A different material clears the step's speed, force and passes overrides first.
    pub material_id: Option<String>,
    /// The blade or pen of the machine to use: its id or its name, as machines.list gives them (tools), of the step's kind (tool). null: none is picked. Picking a pen writes its speed and force into the step.
    #[serde(default, deserialize_with = "present")]
    pub tool_id: Option<Option<String>>,
    /// Speed override; must be inside the plotter's speed_range. null removes it.
    #[serde(default, deserialize_with = "present")]
    pub speed: Option<Option<u32>>,
    /// Force (blade pressure) override; must be inside the plotter's force_range. null removes it.
    #[serde(default, deserialize_with = "present")]
    pub force: Option<Option<u32>>,
    /// Number of passes; must be inside the plotter's passes_range. null removes the override.
    #[serde(default, deserialize_with = "present")]
    pub passes: Option<Option<u32>>,
    /// The setting of the blade cap for this step, 1 to 10. null: the material's blade depth.
    #[serde(default, deserialize_with = "present")]
    pub blade_setting: Option<Option<u32>>,
    /// What the person does before this step, in plain words. Empty for none.
    pub note: Option<String>,
    /// true: the job waits for the person before this step.
    pub pause_before: Option<bool>,
    /// true: the mat stays in the machine after this step.
    pub mat_stays_loaded: Option<bool>,
    /// quality, fast or outlines_last (see job.set_strategy).
    pub strategy: Option<StrategyParam>,
    /// Weed box and weed lines, as job.set_weeding takes them (without step).
    pub weed: Option<WeedingParams>,
}

/// "Blade setting {n} is out of range. Use 1 to 10."
fn blade_setting(n: u32) -> Result<u8, CommandError> {
    match u8::try_from(n) {
        Ok(v) if (1..=10).contains(&v) => Ok(v),
        _ => Err(CommandError::Refused(format!(
            "Blade setting {n} is out of range. Use 1 to 10."
        ))),
    }
}

fn run_set(s: &mut Session, p: SetParams, _: Origin) -> Result<Value, CommandError> {
    let id = StepId(p.id);
    steps::exists(&s.doc().document, id)?;
    let name = p.name.as_deref().map(clean_name).transpose()?;
    let colour = match p.colour {
        Some(c) if (c as usize) < STEP_COLOURS => Some(StepColour(c as u8)),
        Some(c) => {
            return Err(CommandError::InvalidParams(format!(
                "colour {c} is out of range. Use 0 to {}.",
                STEP_COLOURS - 1
            )));
        }
        None => None,
    };
    let sheet = material_colour(p.material_colour)?;
    let blade = p
        .blade_setting
        .map(|v| v.map(blade_setting).transpose())
        .transpose()?;
    if let Some(note) = &p.note
        && note.chars().count() > MAX_NOTE_CHARS
    {
        return Err(CommandError::InvalidParams(format!(
            "note must be at most {MAX_NOTE_CHARS} characters"
        )));
    }
    let material = p
        .material_id
        .as_deref()
        .map(|m| material_label(s, m))
        .transpose()?;
    let overrides = Overrides::checked(s, p.speed, p.force, p.passes)?;
    if p.weed.as_ref().is_some_and(|w| w.step.is_some()) {
        return Err(CommandError::InvalidParams(
            "weed takes no step: the step is id".into(),
        ));
    }
    let listed = has_list(s);
    // Taken before the step changes: the last pen of the machine.
    let new_pen = (p.tool_id.is_none() && p.tool == Some(ToolParam::Pen)).then(|| {
        let mut pen = s.doc().document.job.primary().clone();
        start_new_pen(s, &mut pen);
        pen
    });
    let step = step_mut(s, id)?;
    if let Some(name) = name {
        step.name = name;
    }
    if let Some(c) = colour {
        step.colour = c;
    }
    if let Some(c) = sheet {
        step.material_colour = c;
    }
    if let Some(m) = material {
        put_material(step, &m);
    }
    if let Some(t) = p.tool {
        let was = step.tool;
        step.tool = t.into();
        if step.tool != was {
            // A pen's speed and force do not fit a blade.
            if was == Tool::Pen && (listed || step.tool_id.is_some()) {
                step.speed = None;
                step.force = None;
            }
            // The tool the person picked was one of the other kind.
            step.forget_tool();
        }
        // Nor do a blade's fit a pen.
        if was == Tool::Blade
            && step.tool == Tool::Pen
            && (listed || step.speed.is_none() && step.force.is_none())
        {
            start_pen(step);
            if let Some(pen) = &new_pen {
                step.take_tool(pen);
                (step.speed, step.force) = (pen.speed, pen.force);
            }
        }
    }
    if let Some(wanted) = &p.tool_id {
        pick_tool(s, id, wanted.as_deref())?;
    }
    overrides.apply(s, id)?;
    // A number needs a cap to turn; null is always fine.
    if let Some(Some(_)) = blade {
        let (machine, preset) = goes_to_machine(s)?;
        let step = step_mut(s, id)?.clone();
        if !s.numbered_cap(&step, &preset, machine.as_ref().map(|m| &m.id)) {
            return Err(CommandError::Refused(
                crate::materials::NO_NUMBERED_CAP.into(),
            ));
        }
    }
    let step = step_mut(s, id)?;
    if let Some(b) = blade {
        step.blade_setting = b;
    }
    if let Some(note) = p.note {
        step.note = note;
    }
    if let Some(v) = p.pause_before {
        step.pause_before = v;
    }
    if let Some(v) = p.mat_stays_loaded {
        step.mat_stays_loaded = v;
    }
    if let Some(v) = p.strategy {
        step.strategy = v.into();
    }
    if let Some(w) = &p.weed {
        put_weeding(&mut step.weed, w)?;
    }
    // A step that asks a hand action of the person has a pause before it:
    // turning it off is refused, and a change that adds a hand action
    // turns it back on. A refusal leaves the document as it was.
    if let Some(why) = steps::hand_action_reason(s, &s.doc().document, id) {
        if p.pause_before == Some(false) {
            return Err(CommandError::Refused(why));
        }
        step_mut(s, id)?.pause_before = true;
    }
    Ok(step_json(s, &s.doc().document, id))
}

command!(
    StepsSet,
    id: "steps.set",
    title: "Change step",
    mutates: true,
    params: SetParams,
    run: run_set,
    description: "Changes the settings of one step (id, see steps.list), in one undo step. Use it to give a step its own material, tool, force or blade setting, to tell the person what to do before it (note), or to rename or recolour it. Fields you leave out stay as they are. name: one line. colour: 0 to 8. material_colour: the colour of the sheet this step is cut from, or of the pen it draws with, as #RRGGBB, or null for none. The window shows it and the start check asks the person for that sheet or pen; it changes no line of the design. A text that is not #RRGGBB is refused with \"material_colour must look like #RRGGBB.\" tool: blade or pen; a blade step that becomes a pen starts as a new pen step: it takes the pen that was last in the machine with its speed and force, else it starts at force 10 and speed 5, with no passes override and no blade setting; a pen draws each line once, whatever the passes. On a machine with a list of tools this drops the speed and force typed for the blade, and a pen step that becomes a blade step loses its speed and force. Without a list, a blade step with typed speed or force keeps them as a pen, and a pen step keeps them as a blade. A change between blade and pen drops the picked tool; a step that leaves a picked pen for a blade always loses its speed and force. A step with a picked pen never has an empty speed or force: null gives the pen's own value back. tool_id: which blade or pen of the machine the step uses, as its id or its name (capitals and spaces do not matter; machines.list, tools), of the step's kind; an id counts before a name, and a name that two tools have is refused with both named. null: none is picked, so a blade step cuts with the blade its material was last cut well with (the person rated the cut Worked), else with the one that was last in the machine, and a pen step draws with any pen. Only the person adds, changes and removes tools. Picking a pen (also the one the step has) writes the pen's speed and force into the step; speed and force in the same call count over them. Picking another blade changes no speed, force or passes: values that were typed stay, values_for names the blade they were typed for (null when FlatCraft does not know it) and values_note says it when that is not, or may not be, the blade the step cuts with now. Tell the person then, or remove the values with null so FlatCraft suggests values for the new blade. Without typed values the suggestion follows the blade. The start check asks the person to put the step's tool in; no command changes what is in the machine. material_id: a material (see materials.list); a different material clears the step's speed, force and passes overrides first, as job.set_material does (a step with a picked pen keeps its speed and force). A value the person says is for the blade the step cuts with now is said by giving it again, the same number too: values_for names that blade then. speed, force and passes are checked against the plotter's ranges as job.set_overrides checks them (Cameo 2: speed 1-10, force 1-33, passes 1-20); null removes an override, so the material's value applies again. blade_setting: the blade cap setting for this step, 1 to 10, null for the material's blade depth; out of range is refused with \"Blade setting <n> is out of range. Use 1 to 10.\", and a number for a blade without a numbered cap (numbered_cap false in machines.list; only the person changes that, in the window) is refused too; null is always taken. note: what the person does before this step, in plain words (at most 2000 characters, empty for none). pause_before: true makes the job wait for the person before this step (the first step always waits); false lets the step start by itself right after the step before. A step that needs a hand action (its note, a tool swap, a blade cap, pen, material or colour change, or the mat coming out; see hand_actions in steps.list) always has its pause: false is refused with \"This step needs you to <what> first, so FlatCraft has to pause.\" (<what> by the first hand action: do what the step's note says, swap the tool, turn the blade cap, swap the pen, change the material or reload the mat; hand_action_reason in steps.list), and any later change (of this step or the one before it) that adds a hand action turns the pause back on. mat_stays_loaded: true keeps the mat in the machine after this step. strategy: quality, fast or outlines_last (see job.set_strategy). weed: {box, margin_mm, per_object, lines, spacing_mm} as job.set_weeding takes them. An id that names no step is refused with \"Step <id> does not exist.\" Returns the step as steps.list lists it.",
);

// ---------------------------------------------------------------- steps.apply

/// The most items one `steps.apply` takes.
const MAX_APPLY_ITEMS: usize = 100;

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ApplyItem {
    /// The step to change (see steps.list).
    pub id: u32,
    /// The material id (see materials.list). A different material clears the step's speed, force and passes overrides first.
    pub material_id: Option<String>,
    /// Speed override; must be inside the plotter's speed_range.
    pub speed: Option<u32>,
    /// Force (blade pressure) override; must be inside the plotter's force_range.
    pub force: Option<u32>,
    /// Number of passes; must be inside the plotter's passes_range.
    pub passes: Option<u32>,
    /// The setting of the blade cap for this step, 1 to 10.
    pub blade_setting: Option<u32>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ApplyParams {
    /// The changes, 1 to 100 items, each applied like steps.set.
    pub steps: Vec<ApplyItem>,
}

fn run_apply(s: &mut Session, p: ApplyParams, origin: Origin) -> Result<Value, CommandError> {
    if p.steps.is_empty() || p.steps.len() > MAX_APPLY_ITEMS {
        return Err(CommandError::InvalidParams(format!(
            "steps must have 1 to {MAX_APPLY_ITEMS} items"
        )));
    }
    // The session puts the document back when any item is refused, and
    // records the whole call as one undo step.
    let mut ids = Vec::with_capacity(p.steps.len());
    for item in p.steps {
        ids.push(StepId(item.id));
        run_set(
            s,
            SetParams {
                id: item.id,
                name: None,
                colour: None,
                material_colour: None,
                tool: None,
                material_id: item.material_id,
                tool_id: None,
                speed: item.speed.map(Some),
                force: item.force.map(Some),
                passes: item.passes.map(Some),
                blade_setting: item.blade_setting.map(Some),
                note: None,
                pause_before: None,
                mat_stays_loaded: None,
                strategy: None,
                weed: None,
            },
            origin,
        )?;
    }
    let doc = &s.doc().document;
    let rows: Vec<Value> = ids.into_iter().map(|id| step_json(s, doc, id)).collect();
    Ok(json!({ "steps": rows }))
}

command!(
    StepsApply,
    id: "steps.apply",
    title: "Change steps",
    mutates: true,
    params: ApplyParams,
    run: run_apply,
    description: "Changes several steps at once, in one undo step: steps takes 1 to 100 items, and each item is applied like steps.set with only id, material_id, speed, force, passes and blade_setting. Items are applied in order, so an id given twice gets both, the later one last. A refusal of any item refuses the whole call and changes nothing. Returns {steps: [step as steps.list lists it]}.",
);

// ---------------------------------------------------------------- steps.move

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MoveParams {
    /// The step to move (see steps.list).
    pub id: u32,
    /// Its new place in the cut order, from 0 (cut first).
    pub index: usize,
}

fn run_move(s: &mut Session, p: MoveParams, _: Origin) -> Result<Value, CommandError> {
    let id = StepId(p.id);
    let job = &mut s.doc_mut().document.job;
    let from = job.index_of(id).ok_or_else(|| missing(id))?;
    if p.index >= job.steps.len() {
        return Err(CommandError::InvalidParams(format!(
            "index {} is past the last step; use 0 to {}",
            p.index,
            job.steps.len() - 1
        )));
    }
    let step = job.steps.remove(from);
    job.steps.insert(p.index, step);
    // A step with a new step before it may need its pause now.
    let active = s.active;
    steps::restore_pauses(s, active);
    Ok(json!({ "steps": steps_json(s, &s.doc().document) }))
}

command!(
    StepsMove,
    id: "steps.move",
    title: "Move step",
    mutates: true,
    params: MoveParams,
    run: run_move,
    description: "Changes the cut order: moves step id to place index (0 is cut first), in one undo step. Use it when one step has to be cut before another, for example a pen drawing before the blade cuts around it. Its objects stay in it. An id that names no step is refused with \"Step <id> does not exist.\", an index past the last step as invalid. Returns {steps: [step]} in the new order, as steps.list lists them.",
);

// ---------------------------------------------------------------- steps.remove

/// What `steps.remove` does with the objects of the step.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RemoveObjects {
    /// Move them into the step before (the step after, for the first step).
    #[default]
    Move,
    /// Delete them with the step.
    Delete,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RemoveParams {
    /// The step to remove (see steps.list).
    pub id: u32,
    /// move (default): its objects go into the step before (the step after, for the first step). delete: they are deleted with it.
    #[serde(default)]
    pub objects: RemoveObjects,
}

fn run_remove(s: &mut Session, p: RemoveParams, _: Origin) -> Result<Value, CommandError> {
    let id = StepId(p.id);
    let doc = &mut s.doc_mut().document;
    let at = doc.job.index_of(id).ok_or_else(|| missing(id))?;
    if doc.job.steps.len() == 1 {
        return Err(CommandError::Refused(LAST.into()));
    }
    let into = doc.job.steps[if at == 0 { 1 } else { at - 1 }].id;
    let ids: Vec<ObjectId> = doc
        .objects
        .iter()
        .filter(|o| o.step == id)
        .map(|o| o.id)
        .collect();
    let mut deleted = Vec::new();
    match p.objects {
        RemoveObjects::Move => {
            for o in doc.objects.iter_mut().filter(|o| o.step == id) {
                o.step = into;
            }
        }
        RemoveObjects::Delete => {
            for o in &ids {
                doc.remove(*o);
            }
            deleted = ids.clone();
        }
    }
    doc.job.steps.remove(at);
    if doc.step_view.active == id {
        doc.step_view.active = into;
    }
    doc.step_view.hidden.remove(&id);
    let st = s.doc_mut();
    for o in &deleted {
        st.selection.remove(o);
    }
    let active = s.active;
    steps::restore_pauses(s, active);
    Ok(json!({
        "moved_to": (p.objects == RemoveObjects::Move).then_some(into.0),
        "moved": ids_json(if p.objects == RemoveObjects::Move { &ids } else { &[] }),
        "deleted": ids_json(&deleted),
        "steps": steps_json(s, &s.doc().document),
    }))
}

command!(
    StepsRemove,
    id: "steps.remove",
    title: "Remove step",
    mutates: true,
    params: RemoveParams,
    run: run_remove,
    description: "Removes step id from the active document, in one undo step (undo brings it back with its objects). Use it when a step is no longer needed. objects: move (default) puts its objects into the step before it (the step after, for the first step); delete deletes them with it. When it was the active step, the step its objects would go to becomes active. The last step cannot be removed: refused with \"The last step cannot be removed.\" An id that names no step is refused with \"Step <id> does not exist.\" A projection (see object.project) whose original is deleted with the step, or moves into the projection's own step, becomes a plain object where it is; the reply then lists it in became_plain: [id]. A projection made by shape.move_to_step (object style none) that moves into its original's step gives its lines back to the original instead (each takes its style there) and is removed, so the lines are cut once, in that step. Returns {moved_to (the step that took its objects, null for delete), moved: [id], deleted: [id], steps: [step] (as steps.list lists them)}.",
);

// ---------------------------------------------------------------- steps.show

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ShowParams {
    /// The step (see steps.list).
    pub id: u32,
    /// true hides the step in the window, false shows it again. It is still cut either way.
    pub hidden: Option<bool>,
    /// true makes it the active step: the one being edited, where new objects go. Only true is taken.
    pub active: Option<bool>,
}

fn run_show(s: &mut Session, p: ShowParams, _: Origin) -> Result<Value, CommandError> {
    let id = StepId(p.id);
    steps::exists(&s.doc().document, id)?;
    if p.active == Some(false) {
        return Err(CommandError::InvalidParams(
            "active takes only true: make another step active instead".into(),
        ));
    }
    let view = &mut s.doc_mut().document.step_view;
    match p.hidden {
        Some(true) => {
            view.hidden.insert(id);
        }
        Some(false) => {
            view.hidden.remove(&id);
        }
        None => {}
    }
    if p.active == Some(true) {
        view.active = id;
    }
    Ok(step_json(s, &s.doc().document, id))
}

command!(
    StepsShow,
    id: "steps.show",
    title: "Show step",
    mutates: false,
    session: true,
    params: ShowParams,
    run: run_show,
    description: "Changes how the window shows step id: hidden true hides its objects in the window (they are still cut), false shows them again; active true makes it the active step, the one being edited, where new objects go (the others are dimmed). Use it to show the person the step you work on, or to put the next new objects into a step. This is a view setting: it is saved with the project, but it is no undo step and does not mark the project as changed, and undo keeps it. An id that names no step is refused with \"Step <id> does not exist.\" Returns the step as steps.list lists it.",
);

// ---------------------------------------------------------------- object.set_step

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetStepParams {
    /// Object or group ids; empty means the current selection.
    #[serde(default)]
    pub ids: Vec<u64>,
    /// The step to move them into (see steps.list).
    pub step: u32,
}

/// `ids` with what has to go along into another step: the linked
/// outlines whose shapes all go, the shapes of every outline that goes,
/// and the bridges whose objects all go.
fn with_followers(doc: &Document, ids: &[ObjectId]) -> Vec<ObjectId> {
    let mut set: BTreeSet<ObjectId> = ids.iter().copied().collect();
    loop {
        let before = set.len();
        for o in &doc.objects {
            if let Some(f) = &o.offset {
                if set.contains(&o.id) {
                    set.extend(f.sources.iter().map(|s| s.object));
                } else if !f.sources.is_empty() && f.sources.iter().all(|s| set.contains(&s.object))
                {
                    set.insert(o.id);
                }
            }
            if let Some(b) = &o.bridge
                && !b.hosts.is_empty()
                && b.hosts.iter().all(|h| set.contains(h))
            {
                set.insert(o.id);
            }
        }
        if set.len() == before {
            break;
        }
    }
    doc.objects
        .iter()
        .map(|o| o.id)
        .filter(|id| set.contains(id))
        .collect()
}

fn run_set_step(s: &mut Session, p: SetStepParams, _: Origin) -> Result<Value, CommandError> {
    let step = StepId(p.step);
    steps::exists(&s.doc().document, step)?;
    let ids = resolve_ids(s, &p.ids)?;
    let doc = &mut s.doc_mut().document;
    let moved = with_followers(doc, &ids);
    for id in &moved {
        if let Some(o) = doc.get_mut(*id) {
            o.step = step;
        }
    }
    Ok(json!({ "ids": ids_json(&moved), "step": step.0 }))
}

command!(
    ObjectSetStep,
    id: "object.set_step",
    title: "Move to step",
    mutates: true,
    params: SetStepParams,
    run: run_set_step,
    description: "Moves objects into another step (see steps.list), in one undo step. Use it when objects should be cut with another tool, material or settings, or after a pause. ids are objects or groups (a group moves with all its objects); an empty list means the current selection. Their linked outlines go with them (see object.offset), and so do the bridges that hold only these objects (see object.add_bridge). The objects of a group always share one step: one object of a group cannot go on its own, refused with \"Objects of different steps cannot be grouped. Move them into one step first.\" An outline and its shapes always share one step too: \"The outline and its shapes must be in the same step. Project the shapes into this step first.\" A step that does not exist is refused with \"Step <id> does not exist.\" An object moved into the step of its own projection (see object.project) makes that projection a plain object, and so does a projection moved into its original's step; the reply then lists them in became_plain: [id]. Returns {ids: [id] (every object that moved), step}.",
);

// ---------------------------------------------------------------- object.project

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProjectParams {
    /// Object or group ids; empty means the current selection.
    #[serde(default)]
    pub ids: Vec<u64>,
    /// The step to project them into (see steps.list).
    pub step: u32,
}

/// "'{name}' is already in {step}."
fn already_in(doc: &Document, name: &str, step: StepId) -> CommandError {
    let step = doc.job.step(step).map_or("that step", |s| s.name.as_str());
    CommandError::Refused(format!("'{name}' is already in {step}."))
}

fn run_project(s: &mut Session, p: ProjectParams, _: Origin) -> Result<Value, CommandError> {
    use crate::projection::{
        ARRANGED, BRIDGE, add, add_group, group_projection_in, group_step, original,
        original_group, projection_in,
    };
    let step = StepId(p.step);
    steps::exists(&s.doc().document, step)?;
    let (_, units) = super::resolve_units(s, &p.ids)?;
    let doc = &s.doc().document;
    let tree = doc.tree();
    // What each unit projects: an object or a group, always the original
    // (projecting a projection projects its original).
    let mut wanted: Vec<(bool, ObjectId)> = Vec::new();
    for unit in &units {
        if let Some(g) = doc.group_node(*unit) {
            if tree.holds_auto(*unit) {
                return Err(CommandError::Refused(ARRANGED.into()));
            }
            let src = original_group(doc, *unit).unwrap_or(*unit);
            if group_step(doc, src) == Some(step) {
                let name = doc.group_node(src).map_or(&g.name, |n| &n.name);
                return Err(already_in(doc, name, step));
            }
            if doc
                .tree()
                .leaves_of(src)
                .iter()
                .any(|l| doc.get(*l).is_some_and(|o| o.bridge.is_some()))
            {
                return Err(CommandError::Refused(BRIDGE.into()));
            }
            wanted.push((true, src));
        } else {
            let src = original(doc, *unit).unwrap_or(*unit);
            let Some(o) = doc.get(src) else {
                continue;
            };
            if o.step == step {
                return Err(already_in(doc, &o.name, step));
            }
            if o.bridge.is_some() {
                return Err(CommandError::Refused(BRIDGE.into()));
            }
            wanted.push((false, src));
        }
    }
    let doc = &mut s.doc_mut().document;
    let mut out: Vec<ObjectId> = Vec::new();
    for (group, src) in wanted {
        let made = if group {
            match group_projection_in(doc, src, step) {
                Some(existing) => Some(existing),
                None => add_group(doc, src, step, None),
            }
        } else {
            match projection_in(doc, src, step) {
                Some(existing) => Some(existing),
                None => add(doc, src, step, None),
            }
        };
        if let Some(id) = made
            && !out.contains(&id)
        {
            out.push(id);
        }
    }
    let st = s.doc_mut();
    // A projected group is selected by its objects, as a copied group is.
    st.selection = st.document.tree().expand(&out).into_iter().collect();
    Ok(json!({ "projections": ids_json(&out), "step": step.0 }))
}

command!(
    ObjectProject,
    id: "object.project",
    title: "Project into step",
    mutates: true,
    params: ProjectParams,
    run: run_project,
    description: "Puts a live copy (a projection) of objects into another step (see steps.list), in one undo step, and selects the projections. Use it when one shape is needed in two steps, for example a sticker: the art is kiss cut in step 1, and its projection in step 2 gets an outline (object.offset) that is cut deeper. A projection follows its original: its shape (after the original's shape edits, outline or text layout), place, turn, mirror and size; a move, turn, flip, scale or nudge of the projection moves its original instead (and so every projection of it). Its own are its name, visibility, cut on or off (object.set_cut), cut options, Keep (object.set_keep), its own shape edits on top of the original's shape, and for a text its Draw as (object.set_text with draw on the projection; its words and other settings change the original). At first it takes all of these from the original. ids are objects or groups; an empty list means the current selection. A group becomes one projected group whose members are projections of its members: a member added to the original group gets a projection, one that leaves it loses its projection, and when the original group is ungrouped the projected group becomes a plain group of projections. Projecting a projection projects its original. An object has at most one projection per step: when the step has one already, that one is returned and selected. Deleting the original, or moving it into the step of its projection, makes the projection a plain object where it is; the reply of that command lists it in became_plain. object.detach makes a projection plain on purpose. Copies of a projection (object.duplicate, object.copies, object.copy and object.paste, Auto-copy) are plain objects. Refused: an object already in that step (\"'<name>' is already in <step name>.\"), an Auto-arrange or Auto-copy group, and a projection put into one later (\"A projection follows its original's place, so it cannot be arranged. Detach it first.\"), a bridge (\"A bridge holds the objects of its own step, so it cannot be projected. Add a bridge in the other step instead.\") and a step that does not exist (\"Step <id> does not exist.\"). Returns {projections: [id] (objects, or projected groups for groups, in the order given), step}.",
);
