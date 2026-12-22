//! `object.split_by_colour`: one step per colour of imported designs, and
//! the colours an import's reply names. [`crate::colours`] has the rules.

use std::collections::{BTreeSet, HashMap};

use flatcraft_core::colour::{same, to_hex};
use flatcraft_core::document::{Document, Object, ObjectId, StepId, Tool};
use flatcraft_core::geometry::CutPath;
use flatcraft_core::line_style::LineStyle;
use serde::Deserialize;
use serde_json::{Value, json};

use super::{command, resolve_ids};
use crate::colours::{self, Colour, Place, SplitPlan, labels};
use crate::session::{CommandError, Origin, Session};
use crate::shapes::part::{Built, build, place};
use crate::shapes::subpaths;

/// The fields `colours` and `colour_steps` of an import's reply for the new
/// objects `ids`: every colour of the design before any had to share a
/// step, and how many steps a split would use. `None` when it could not be
/// split, so also with one colour.
pub fn offer(doc: &Document, ids: &[ObjectId]) -> Option<Value> {
    let (found, steps) = colours::colours_and_steps(doc, ids)?;
    let colours: Vec<Option<[u8; 3]>> = found.iter().map(|c| c.colour).collect();
    let rows: Vec<Value> = found
        .iter()
        .zip(labels(&colours, &[]))
        .map(|(c, name)| {
            json!({
                "name": name,
                "colour": c.colour.map(to_hex),
                "shapes": c.paths.len(),
            })
        })
        .collect();
    Some(json!({ "colours": rows, "colour_steps": steps }))
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SplitByColourParams {
    /// The designs to split; empty or left out means the current selection.
    #[serde(default)]
    pub ids: Vec<u64>,
}

/// True for the name a step gets on its own: "Step " and a number.
fn is_numbered(name: &str) -> bool {
    name.strip_prefix("Step ")
        .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

/// The name of the step of each part of `plan`: a step that is there keeps
/// its name, also the own step when a person named it; the others are
/// named after their colour, apart from every name that stays.
fn step_names(doc: &Document, plan: &SplitPlan) -> Vec<String> {
    let name_of = |id: StepId| doc.job.step(id).map_or("", |s| s.name.as_str());
    let rename = is_numbered(name_of(plan.own));
    let kept = |place: Place| match place {
        Place::Step(id) => Some(id),
        Place::Own if !rename => Some(plan.own),
        Place::Own | Place::New => None,
    };
    let renamed = rename && plan.parts.iter().any(|(_, p)| *p == Place::Own);
    let taken: Vec<String> = doc
        .job
        .steps
        .iter()
        .filter(|s| !(renamed && s.id == plan.own))
        .map(|s| s.name.clone())
        .collect();
    let named: Vec<Option<[u8; 3]>> = plan
        .parts
        .iter()
        .filter(|(_, p)| kept(*p).is_none())
        .map(|(c, _)| c.colour)
        .collect();
    let mut labels = labels(&named, &taken).into_iter();
    plan.parts
        .iter()
        .map(|(_, p)| match kept(*p) {
            Some(id) => name_of(id).to_string(),
            None => labels.next().unwrap_or_default(),
        })
        .collect()
}

/// An object of several colours, ready to be taken apart.
struct Apart {
    id: ObjectId,
    name: String,
    /// Each part, bottom first: its place in the plan, how many lines it
    /// has, and what it is made of.
    parts: Vec<(usize, usize, Built)>,
}

/// The part of `o` with its paths `paths` (places in its geometry), each
/// line in its style, and how many lines it has.
fn part_of(o: &Object, paths: &[usize]) -> Result<(usize, Built), CommandError> {
    let resolved = crate::line_styles::resolve(o);
    let mut styles: Vec<LineStyle> = Vec::new();
    let mut out: Vec<CutPath> = Vec::with_capacity(paths.len());
    for &p in paths {
        let path = &o.geometry[p];
        match resolved.as_ref().and_then(|r| r.per_path.get(p)) {
            Some(rings) => styles.extend(rings.iter().map(|(_, style)| style.clone())),
            None => styles.extend(subpaths(&path.path).iter().map(|_| o.line_style.clone())),
        }
        out.push(path.clone());
    }
    Ok((styles.len(), build(o, out, styles)?))
}

/// The objects of `plan`: those of one colour, with its place in the plan,
/// and those of several, taken apart. Nothing changes yet.
fn sorted(
    doc: &Document,
    plan: &SplitPlan,
) -> Result<(HashMap<ObjectId, usize>, Vec<Apart>), CommandError> {
    // Per object, the paths of each of its colours.
    let mut of: HashMap<ObjectId, Vec<(usize, Vec<usize>)>> = HashMap::new();
    for (k, (Colour { paths, .. }, _)) in plan.parts.iter().enumerate() {
        for &(id, p) in paths {
            let list = of.entry(id).or_default();
            match list.last_mut() {
                Some((part, paths)) if *part == k => paths.push(p),
                _ => list.push((k, vec![p])),
            }
        }
    }
    let mut whole = HashMap::new();
    let mut apart = Vec::new();
    for o in &doc.objects {
        let Some(mut list) = of.remove(&o.id) else {
            continue;
        };
        if let [(k, _)] = list[..] {
            whole.insert(o.id, k);
            continue;
        }
        // Bottom first, as the object draws them.
        list.sort_by_key(|(_, paths)| paths[0]);
        let parts = list
            .into_iter()
            .map(|(k, paths)| part_of(o, &paths).map(|(lines, built)| (k, lines, built)))
            .collect::<Result<_, _>>()?;
        apart.push(Apart {
            id: o.id,
            name: o.name.clone(),
            parts,
        });
    }
    Ok((whole, apart))
}

/// Makes the steps of `plan` named `names` and returns the step of each
/// part. The active step stays.
fn put_steps(doc: &mut Document, plan: &SplitPlan, names: &[String]) -> Vec<StepId> {
    let active = doc.active_step();
    let from = doc
        .job
        .step(plan.own)
        .expect("the plan found the step")
        .clone();
    let mut at = doc.job.index_of(plan.own).expect("the step is there");
    let mut ids = Vec::with_capacity(plan.parts.len());
    for ((c, place), name) in plan.parts.iter().zip(names) {
        ids.push(match place {
            Place::Step(id) => *id,
            Place::Own => {
                let own = doc.job.step_mut(plan.own).expect("the step is there");
                own.material_colour = c.colour;
                own.name.clone_from(name);
                plan.own
            }
            Place::New => {
                let id = StepId(doc.job.steps.iter().map(|s| s.id.0).max().unwrap_or(0) + 1);
                let mut step = from.clone();
                step.id = id;
                step.name.clone_from(name);
                step.colour = doc.job.next_colour();
                step.note.clear();
                step.pause_before = true;
                step.material_colour = c.colour;
                at += 1;
                doc.job.steps.insert(at, step);
                // Step ids are used again: the new step starts shown.
                doc.step_view.hidden.remove(&id);
                id
            }
        });
    }
    doc.step_view.active = active;
    // Another sheet has to go on the mat between two sheet colours.
    let made: BTreeSet<StepId> = plan
        .parts
        .iter()
        .zip(&ids)
        .filter(|((_, place), _)| !matches!(place, Place::Step(_)))
        .map(|(_, id)| *id)
        .collect();
    for i in 1..doc.job.steps.len() {
        let (a, b) = (&doc.job.steps[i - 1], &doc.job.steps[i]);
        if (made.contains(&a.id) || made.contains(&b.id))
            && a.tool == Tool::Blade
            && b.tool == Tool::Blade
            && let (Some(x), Some(y)) = (a.material_colour, b.material_colour)
            && !same(x, y)
        {
            doc.job.steps[i - 1].mat_stays_loaded = false;
        }
    }
    ids
}

fn run_split(s: &mut Session, p: SplitByColourParams, _: Origin) -> Result<Value, CommandError> {
    let ids = resolve_ids(s, &p.ids)?;
    let doc = &s.doc().document;
    let plan = colours::plan(doc, &ids).map_err(CommandError::Refused)?;
    let names = step_names(doc, &plan);
    let (whole, apart) = sorted(doc, &plan)?;

    let st = s.doc_mut();
    let doc = &mut st.document;
    let steps = put_steps(doc, &plan, &names);
    for o in &mut doc.objects {
        if let Some(k) = whole.get(&o.id) {
            o.step = steps[*k];
        }
    }
    let mut selection: BTreeSet<ObjectId> = whole.keys().copied().collect();
    for Apart { id, name, parts } in apart {
        let lines: Vec<usize> = parts.iter().map(|(_, lines, _)| *lines).collect();
        let parts = parts
            .into_iter()
            .map(|(k, _, built)| (format!("{name} {}", names[k]), steps[k], built))
            .collect();
        let placed = place(doc, id, parts);
        // A part is read back from its SVG: every line has to be there, or
        // the split is off and the session puts the document back.
        for (part, lines) in placed.iter().zip(lines) {
            let found = doc.get(*part).map_or(0, |o| {
                o.geometry.iter().map(|p| subpaths(&p.path).len()).sum()
            });
            if found != lines {
                return Err(CommandError::Failed(format!(
                    "internal: a part of '{name}' has {found} lines instead of {lines}, so nothing was split"
                )));
            }
        }
        selection.extend(placed);
    }

    let is_new = |id: StepId| {
        plan.parts
            .iter()
            .zip(&steps)
            .any(|((_, place), s)| *s == id && *place == Place::New)
    };
    let rows: Vec<Value> = doc
        .job
        .steps
        .iter()
        .filter(|step| steps.contains(&step.id))
        .map(|step| {
            let objects: Vec<u64> = doc
                .objects
                .iter()
                .filter(|o| o.step == step.id && selection.contains(&o.id))
                .map(|o| o.id.0)
                .collect();
            json!({
                "id": step.id.0,
                "name": step.name,
                "material_colour": step.material_colour.map(to_hex),
                "objects": objects,
                "new": is_new(step.id),
            })
        })
        .collect();
    st.selection = selection;
    let skipped: Vec<Value> = plan
        .skipped
        .iter()
        .map(|(id, why)| json!({ "id": id.0, "why": why }))
        .collect();
    Ok(json!({
        "steps": rows,
        "colours_found": plan.found,
        "skipped": skipped,
    }))
}

command!(
    ObjectSplitByColour,
    id: "object.split_by_colour",
    title: "Split by colour",
    mutates: true,
    params: SplitByColourParams,
    run: run_split,
    description: "Splits imported designs into one step per colour, in one undo step (the window's Split by colour). ids are objects; an empty list means the current selection. The colour of a shape is its fill, else its line colour; colours that look the same count as one; gradients and patterns go together into a step named \"Mixed colours\". Each colour gets a step with the settings of the step the objects are in, named after the colour, with it as material_colour: the sheet or pen to load. A step with the same tool and material and that colour is used again. With more colours than a project has room for (9 steps), the closest colours share one. A shape under another colour is still cut whole. The parts are plain shapes: no file link, no linked copies. Between two sheet colours mat_stays_loaded is turned off. When an import's reply has colours, ask the person whether they want one step per colour before you run this. Returns {steps: [{id, name, material_colour, objects, new}], colours_found, skipped: [{id, why}]}. Refused, and nothing changes, when nothing can be split.",
);
