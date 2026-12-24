//! The rules of steps: every object is in one step of the job, the
//! members of a group share one step, a linked outline is in the step of
//! its shapes, a projection is in no Auto-arrange or Auto-copy group, and
//! new objects go into the active step.

use std::collections::HashMap;

use flatcraft_core::colour;
use flatcraft_core::document::{Document, JobSettings, ObjectId, Step, StepId, Tool};

use crate::jobs::ToolLine;
use crate::jobs::check::{ActionKind, Next, actions, pause_reason, sentences, swap};
use crate::jobs::state::Setup;
use crate::session::{CommandError, Session};

/// Refused: a group would hold objects of two steps.
pub const GROUPED: &str =
    "Objects of different steps cannot be grouped. Move them into one step first.";
/// Refused: an outline and its shapes would be in different steps.
pub const OUTLINE: &str =
    "The outline and its shapes must be in the same step. Project the shapes into this step first.";
/// Refused: a bridge was given objects of another step.
pub const BRIDGE: &str = "A bridge only holds objects of its own step.";
/// Refused: the tenth step.
pub const TOO_MANY: &str = "A project has at most 9 steps.";
/// Refused: the only step.
pub const LAST: &str = "The last step cannot be removed.";

/// "Step {id} does not exist."
pub fn missing(id: StepId) -> CommandError {
    CommandError::Refused(format!("Step {} does not exist.", id.0))
}

/// Fails unless the job of `doc` has step `id`.
pub fn exists(doc: &Document, id: StepId) -> Result<(), CommandError> {
    match doc.job.step(id) {
        Some(_) => Ok(()),
        None => Err(missing(id)),
    }
}

/// The step new objects go into: the active step.
pub fn active(doc: &Document) -> StepId {
    doc.active_step()
}

/// Whether steps `a` and `b` are cut from two different sheets: both are
/// blade steps, and they have another material, or both have a material
/// colour and these do not look the same ([`colour::same`]), or one has a
/// colour and the other one holds the "Mixed colours" of a split
/// ([`crate::colours::is_mixed`]).
///
/// It answers "can what these two cut overlap": the hints about close and
/// overlapping objects ask it ([`on_different_sheets`]), and the split by
/// colour takes the mat out by it. It is false beside a pen step, and it
/// takes "Mixed colours" for a sheet of their own, so it is not for a cut
/// that must stay clear of what lies on a sheet: that is
/// [`surely_another_sheet`]. What the person is told to load is a third
/// question (`jobs::check::swap`), about the sheet that is in now. A step
/// whose sheet nobody knows the colour of may be cut
/// from the same one. The order of `a` and `b` does not matter.
pub fn another_sheet(a: &Step, b: &Step) -> bool {
    a.tool == Tool::Blade
        && b.tool == Tool::Blade
        && (a.material_id != b.material_id || other_colour(a, b))
}

/// What a step says about the sheet it is cut from.
#[derive(Debug, Clone, Copy)]
pub struct CutFrom<'a> {
    pub tool: Tool,
    pub material_id: &'a str,
    pub material_colour: Option<[u8; 3]>,
}

impl<'a> From<&'a Step> for CutFrom<'a> {
    fn from(s: &'a Step) -> Self {
        Self {
            tool: s.tool,
            material_id: &s.material_id,
            material_colour: s.material_colour,
        }
    }
}

/// Whether steps `a` and `b` surely need two different sheets: another
/// material, whatever the tools, or two blade steps with two known colours
/// that do not look the same. In any doubt they share one: no colour, "Mixed
/// colours", or a pen, whose colour says nothing about the sheet.
///
/// It answers "may a cut of `a` ignore what `b` has on the mat", once the
/// mat came out between them: the warm-up cut goes by it
/// (`sheet::on_the_sheet_of`). The sentences for
/// the person must not be used for that: they say what is not in now, and a
/// sheet that comes back still has its pieces on it.
pub fn surely_another_sheet<'a>(a: impl Into<CutFrom<'a>>, b: impl Into<CutFrom<'a>>) -> bool {
    let (a, b) = (a.into(), b.into());
    a.material_id != b.material_id
        || a.tool == Tool::Blade
            && b.tool == Tool::Blade
            && matches!(
                (a.material_colour, b.material_colour),
                (Some(x), Some(y)) if !colour::same(x, y)
            )
}

/// Whether the material colours of `a` and `b` surely differ: the sheets of
/// two blade steps, or the pens of two pen steps. What nobody knows does not
/// differ, but the "Mixed colours" of a split are another one than any colour.
pub(crate) fn other_colour(a: &Step, b: &Step) -> bool {
    match (a.material_colour, b.material_colour) {
        (Some(x), Some(y)) => !colour::same(x, y),
        (Some(_), None) => crate::colours::is_mixed(b),
        (None, Some(_)) => crate::colours::is_mixed(a),
        (None, None) => false,
    }
}

/// Whether steps `a` and `b` of `job` surely lie on two different sheets
/// when they are cut: they need different ones ([`another_sheet`]), and the
/// mat comes out somewhere between them. While it stays in, both cut what
/// lies on it. A step between them counts only when it `holds_a_cut`: the
/// job leaves the others out, and their "Mat stays loaded" with them. False
/// for a step the job does not have.
pub fn on_different_sheets(
    job: &JobSettings,
    a: StepId,
    b: StepId,
    holds_a_cut: impl Fn(StepId) -> bool,
) -> bool {
    let (Some(i), Some(j)) = (job.index_of(a), job.index_of(b)) else {
        return false;
    };
    let first = i.min(j);
    another_sheet(&job.steps[i], &job.steps[j])
        && job.steps[first..i.max(j)]
            .iter()
            .enumerate()
            .any(|(k, s)| !s.mat_stays_loaded && (k == 0 || holds_a_cut(s.id)))
}

/// Puts the new objects `ids` into the active step. A group id stands
/// for every object in it.
pub fn place_new(doc: &mut Document, ids: &[ObjectId]) {
    let step = active(doc);
    let leaves = if doc.groups.is_empty() {
        ids.to_vec()
    } else {
        doc.tree().expand(ids)
    };
    for id in leaves {
        if let Some(o) = doc.get_mut(id) {
            o.step = step;
        }
    }
}

/// The one step every object of `ids` is in; refused with [`GROUPED`]
/// when they are in different steps. A group id stands for every object
/// in it. `ids` must not be empty.
pub fn check_same_step(doc: &Document, ids: &[ObjectId]) -> Result<StepId, CommandError> {
    let leaves = if doc.groups.is_empty() {
        ids.to_vec()
    } else {
        doc.tree().expand(ids)
    };
    let mut steps = leaves.iter().filter_map(|id| doc.get(*id)).map(|o| o.step);
    let first = steps
        .next()
        .ok_or_else(|| CommandError::InvalidParams("no objects given".into()))?;
    if steps.all(|s| s == first) {
        Ok(first)
    } else {
        Err(CommandError::Refused(GROUPED.into()))
    }
}

/// One way a document breaks a rule of steps, with what breaks it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Problem {
    /// An object is in a step the job does not have.
    MissingStep(ObjectId, StepId),
    /// A group holds objects of different steps.
    Grouped(ObjectId),
    /// A linked outline is not in the step of all its shapes.
    Outline(ObjectId),
    /// A projection (an object or a group) is in an Auto-arrange or
    /// Auto-copy group, or is one.
    Arranged(ObjectId),
}

impl Problem {
    /// What the person reads when a command is refused for it.
    pub fn message(&self) -> String {
        match self {
            Problem::MissingStep(_, step) => format!("Step {} does not exist.", step.0),
            Problem::Grouped(_) => GROUPED.into(),
            Problem::Outline(_) => OUTLINE.into(),
            Problem::Arranged(_) => crate::projection::ARRANGED.into(),
        }
    }
}

/// Every way `doc` breaks a rule of steps, in a fixed order: objects in a
/// step the job does not have, groups whose objects are in different
/// steps, linked outlines that are not in the step of their shapes, and
/// projections in Auto-arrange or Auto-copy groups. A projection in its
/// original's step or without its original is no problem here: the
/// follow pass after the command makes it plain
/// ([`crate::projection::follow`]).
pub fn problems(doc: &Document) -> Vec<Problem> {
    let mut out = Vec::new();
    for o in &doc.objects {
        if doc.job.step(o.step).is_none() {
            out.push(Problem::MissingStep(o.id, o.step));
        }
    }
    if !doc.groups.is_empty() {
        let parent: HashMap<ObjectId, Option<ObjectId>> =
            doc.groups.iter().map(|g| (g.id, g.parent)).collect();
        let mut step_of: HashMap<ObjectId, StepId> = HashMap::new();
        let mut mixed: Vec<ObjectId> = Vec::new();
        for o in &doc.objects {
            let mut at = o.parent;
            // A sound tree has no cycles; the bound guards a broken one.
            for _ in 0..=doc.groups.len() {
                let Some(g) = at else { break };
                if *step_of.entry(g).or_insert(o.step) != o.step && !mixed.contains(&g) {
                    mixed.push(g);
                }
                at = parent.get(&g).copied().flatten();
            }
        }
        out.extend(mixed.into_iter().map(Problem::Grouped));
    }
    for o in &doc.objects {
        if let Some(f) = &o.offset
            && f.sources
                .iter()
                .filter_map(|s| doc.get(s.object))
                .any(|s| s.step != o.step)
        {
            out.push(Problem::Outline(o.id));
        }
    }
    let arranged = doc.groups.iter().any(|g| g.auto_arrange.is_some())
        && (doc.objects.iter().any(|o| o.projection.is_some())
            || doc.groups.iter().any(|g| g.projection.is_some()));
    if arranged {
        let tree = doc.tree();
        for o in doc.objects.iter().filter(|o| o.projection.is_some()) {
            if tree.auto_of(o.id).is_some() {
                out.push(Problem::Arranged(o.id));
            }
        }
        for g in doc.groups.iter().filter(|g| g.projection.is_some()) {
            if g.auto_arrange.is_some() || tree.auto_of(g.id).is_some() {
                out.push(Problem::Arranged(g.id));
            }
        }
    }
    out
}

/// Why `doc` breaks a rule of steps ([`problems`], the first of them), or
/// `Ok`.
pub fn check(doc: &Document) -> Result<(), String> {
    match problems(doc).first() {
        Some(p) => Err(p.message()),
        None => Ok(()),
    }
}

/// The refusal for a command that took `before` to `after` and broke a
/// rule of steps ([`problems`]) that `before` did not break already. A
/// document that broke one already (a file edited by hand) keeps that
/// one, so it can still be repaired, but nothing new may break.
pub(crate) fn guard(before: &Document, after: &Document) -> Result<(), String> {
    let now = problems(after);
    if now.is_empty() {
        return Ok(());
    }
    let old = problems(before);
    match now.into_iter().find(|p| !old.contains(p)) {
        Some(p) => Err(p.message()),
        None => Ok(()),
    }
}

/// The tool line, the id of the tool and the material's name of `step` of
/// `doc`, as a job would freeze them: the step's blade setting, else the
/// resolved depth of its material. A material that cannot be resolved goes
/// by its id.
fn tool_and_material(
    s: &Session,
    doc: &Document,
    step: &Step,
) -> (ToolLine, Option<String>, String) {
    let tool = s
        .destination_for(doc)
        .ok()
        .map(|to| s.tool_of(step, &to.plotter, to.machine_id()));
    let (id, name) = tool.map_or((None, None), |t| (t.id, t.name));
    let (depth, material) = match s.resolve_step(doc, step) {
        Ok(m) => (crate::materials::step_depth(step, &m), m.name),
        Err(_) => (step.blade_setting, step.material_id.clone()),
    };
    let line = ToolLine::of(step.tool, None, depth).named(name);
    (line, id, material)
}

/// What the person does by hand before step `id` of `doc`, against the
/// step before it in the document: the same sentences as the job's check
/// (`jobs::check::hand_actions`). A step before with nothing to cut does not
/// count, as the job leaves it out, unless none before has anything to cut.
/// For the first step only its note: what the machine holds before a job is
/// not known here. Empty for a step that does not exist.
pub fn hand_actions_of(s: &Session, doc: &Document, id: StepId) -> Vec<String> {
    sentences(kinds_of(s, doc, id))
}

/// Why the pause before step `id` of `doc` cannot be turned off: "This
/// step needs you to {what} first, so FlatCraft has to pause.", or `None`
/// when the step needs no hand action. `steps.set` refuses with it, and
/// `steps.list` lists it as `hand_action_reason`.
pub fn hand_action_reason(s: &Session, doc: &Document, id: StepId) -> Option<String> {
    pause_reason(&kinds_of(s, doc, id))
}

/// [`hand_actions_of`] with the kind of each action.
fn kinds_of(s: &Session, doc: &Document, id: StepId) -> Vec<(ActionKind, String)> {
    let Some(i) = doc.job.index_of(id) else {
        return Vec::new();
    };
    let step = &doc.job.steps[i];
    let earlier = steps_before(doc, i);
    let before = match earlier.last() {
        Some(prev) => {
            let (tool, tool_id, material) = tool_and_material(s, doc, prev);
            Setup {
                tool: Some(tool.tool()),
                tool_id,
                tool_name: tool.name().map(str::to_string),
                blade: tool.setting().map(str::to_string),
                material_id: Some(prev.material_id.clone()),
                material: Some(material),
                material_colour: prev.material_colour,
                ..Setup::default()
            }
        }
        None => Setup::default(),
    };
    let (tool, tool_id, material) = tool_and_material(s, doc, step);
    let mat_kept = earlier.last().map(|prev| prev.mat_stays_loaded);
    // The mat's name is said only when the mat comes out.
    let mat = if mat_kept == Some(false) {
        s.destination_for(doc)
            .ok()
            .and_then(|to| {
                crate::commands::effective_media(&to.plotter, &doc.job)
                    .ok()
                    .map(|(m, _)| m.name.clone())
            })
            .unwrap_or_else(|| doc.job.media_id.clone())
    } else {
        String::new()
    };
    actions(
        &before,
        &Next {
            note: &step.note,
            tool: &tool,
            tool_id: tool_id.as_deref(),
            material_id: &step.material_id,
            material: &material,
            material_colour: step.material_colour,
            swap: swap(&earlier, step),
            mat_id: &doc.job.media_id,
            mat: &mat,
            mat_kept,
        },
    )
}

/// The steps the job runs before step `i` of `doc`, in order: those that
/// hold something to cut. All of them while none does.
fn steps_before(doc: &Document, i: usize) -> Vec<&Step> {
    let all: Vec<&Step> = doc.job.steps[..i].iter().collect();
    if i < 2 {
        return all;
    }
    let left = crate::offset::links::left_out(doc);
    let run: Vec<&Step> = all
        .iter()
        .copied()
        .filter(|st| crate::jobs::freeze::holds_a_cut(doc, &left, st))
        .collect();
    if run.is_empty() { all } else { run }
}

/// Turns the pause back on before every step of the open document
/// `index` of `s` that asks a hand action of the person
/// ([`hand_actions_of`]): a step without a pause never needs one.
pub(crate) fn restore_pauses(s: &mut Session, index: usize) {
    let doc = &s.docs[index].document;
    let needs: Vec<StepId> = doc
        .job
        .steps
        .iter()
        .filter(|st| !st.pause_before)
        .map(|st| st.id)
        .filter(|id| !hand_actions_of(s, doc, *id).is_empty())
        .collect();
    for st in s.docs[index].document.job.steps.iter_mut() {
        if needs.contains(&st.id) {
            st.pause_before = true;
        }
    }
}
