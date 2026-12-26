//! `object.split_by_colour`: one step per colour of imported designs, and
//! the colours an import's reply names. [`crate::colours`] has the rules.

use std::collections::{BTreeSet, HashMap};

use flatcraft_core::colour::to_hex;
use flatcraft_core::document::{Document, Mirror, Object, ObjectId, Step, StepId, Tool};
use flatcraft_core::geometry::CutPath;
use flatcraft_core::line_style::LineStyle;
use serde::Deserialize;
use serde_json::{Value, json};

use super::{command, resolve_ids};
use crate::colours::{self, Colour, Place, SplitPlan, labels};
use crate::mirror::MirrorFacts;
use crate::session::{CommandError, Origin, Session};
use crate::shapes::part::{Built, build, hidden_shapes, place};
use crate::shapes::subpaths;
use crate::steps::another_sheet;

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
pub(crate) fn is_numbered(name: &str) -> bool {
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
    put_mats(doc, plan, &ids, from.mat_stays_loaded);
    ids
}

/// Whether the mat stays in after the steps of `plan` (`ids`, the step of
/// each part). The steps the split made stand in the place of the one step
/// there was, so it stays in between them, and after the last one it is as
/// it was after the own step (`stayed`). Then it comes out wherever another
/// sheet follows, next to a step the split made. A blade step without a
/// colour that is no part of the split counts as one: nobody knows its sheet.
fn put_mats(doc: &mut Document, plan: &SplitPlan, ids: &[StepId], stayed: bool) {
    let at = |wanted: Place| {
        plan.parts
            .iter()
            .zip(ids)
            .filter(move |((_, place), _)| *place == wanted)
            .map(|((c, _), id)| (*id, c.colour))
    };
    let took_own = at(Place::Own).next().is_some();
    let new: Vec<StepId> = at(Place::New).map(|(id, _)| id).collect();
    if let Some((last, others)) = new.split_last() {
        for step in &mut doc.job.steps {
            if step.id == *last {
                step.mat_stays_loaded = stayed;
            } else if others.contains(&step.id) {
                step.mat_stays_loaded = true;
            } else if step.id == plan.own && (took_own || step.tool == Tool::Pen) {
                // A sheet that is no part of the split comes out as before.
                step.mat_stays_loaded = true;
            }
        }
    }
    let made: BTreeSet<StepId> = at(Place::Own)
        .chain(at(Place::New))
        .map(|(id, _)| id)
        .collect();
    // The own step may hold the mixed colours under a name of its own.
    let mixed = at(Place::Own).any(|(_, colour)| colour.is_none());
    let mixed_beside =
        |a: &Step, b: &Step| mixed && a.id == plan.own && b.material_colour.is_some();
    let of_others = |s: &Step| s.material_colour.is_none() && !ids.contains(&s.id);
    for i in 1..doc.job.steps.len() {
        let (a, b) = (&doc.job.steps[i - 1], &doc.job.steps[i]);
        if !(made.contains(&a.id) || made.contains(&b.id)) {
            continue;
        }
        let blades = a.tool == Tool::Blade && b.tool == Tool::Blade;
        let unknown = of_others(a) || of_others(b) || mixed_beside(a, b) || mixed_beside(b, a);
        if another_sheet(a, b) || blades && unknown {
            doc.job.steps[i - 1].mat_stays_loaded = false;
        }
    }
}

/// The note of a split when the job flips each group on its own.
pub const EACH_FLIPS: &str = "Mirror is set to Each group in place, so every colour flips on its own. Pick Whole layout to keep them together.";

fn run_split(s: &mut Session, p: SplitByColourParams, _: Origin) -> Result<Value, CommandError> {
    let ids = resolve_ids(s, &p.ids)?;
    let doc = &s.doc().document;
    let plan = colours::plan(doc, &ids).map_err(CommandError::Refused)?;
    let names = step_names(doc, &plan);
    let (whole, apart) = sorted(doc, &plan)?;
    let dropped_hidden: usize = apart
        .iter()
        .filter_map(|a| doc.get(a.id))
        .map(hidden_shapes)
        .sum();
    // An object flips as one; its parts each on their own.
    let each_flips = !apart.is_empty()
        && doc.job.mirror == Some(Mirror::EachGroup)
        && MirrorFacts::from_session(doc, s)
            .mirrored()
            .contains(&plan.own);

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
    let mut out = json!({
        "steps": rows,
        "colours_found": plan.found,
        "dropped_hidden": dropped_hidden,
        "skipped": skipped,
    });
    if each_flips {
        out["note"] = EACH_FLIPS.into();
    }
    Ok(out)
}

command!(
    ObjectSplitByColour,
    id: "object.split_by_colour",
    title: "Split by colour",
    mutates: true,
    params: SplitByColourParams,
    run: run_split,
    description: "Splits imported designs into one step per colour, in one undo step (the window's Split by colour). ids are objects; an empty list means the current selection. The colour of a shape is its fill, else its line colour; colours that look the same count as one; gradients and patterns go together into a step named \"Mixed colours\". Each colour gets a step with the settings of the step the objects are in, named after the colour, with it as material_colour: the sheet or pen to load. A step with the same tool and material and that colour is used again. With more colours than a project has room for (9 steps), the closest colours share one. A shape under another colour is still cut whole. The parts are plain shapes: no file link, no linked copies. An object of one colour is only moved and keeps its file link. Hidden shapes are left out of the parts and counted in dropped_hidden. Between two sheets (another colour, another material, or \"Mixed colours\" beside a colour) mat_stays_loaded is turned off. When the cut is mirrored with Each group in place (job.set_mirror each_group), every part flips on its own, so the reply has a note that says to pick Whole layout. When an import's reply has colours, ask the person whether they want one step per colour before you run this. Returns {steps: [{id, name, material_colour, objects, new}], colours_found, dropped_hidden, skipped: [{id, why}]}, plus note when the mirror flips every colour on its own. Refused, and nothing changes, when nothing can be split.",
);
