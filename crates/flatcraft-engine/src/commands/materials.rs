//! The material database for agents: the list, one material, the counts
//! and the force ladder. Ratings, "Save as my setting", own materials,
//! notes, links and hidden points stay with the person, in the window:
//! no command writes them.

use serde::Deserialize;
use serde_json::{Value, json};

use super::tools::PlaceParam;
use super::{NoParams, command};
use crate::machines::MachineId;
use crate::materials::{self, RowQuery, Shown};
use crate::session::{CommandError, Origin, Session};

fn to_value<T: serde::Serialize>(v: &T) -> Result<Value, CommandError> {
    serde_json::to_value(v).map_err(|e| CommandError::Failed(e.to_string()))
}

/// Which rows `materials.list` returns.
#[derive(Debug, Clone, Copy, Default, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ShownParam {
    /// Every material.
    #[default]
    Everything,
    /// Only materials with your setting on the machine.
    HasMySetting,
    /// Only materials with one of your own worked cuts on the machine.
    TriedHere,
    /// Only materials whose suggestion is still the starting guess.
    StartingGuessesOnly,
}

impl From<ShownParam> for Shown {
    fn from(p: ShownParam) -> Self {
        match p {
            ShownParam::Everything => Shown::Everything,
            ShownParam::HasMySetting => Shown::HasMySetting,
            ShownParam::TriedHere => Shown::TriedHere,
            ShownParam::StartingGuessesOnly => Shown::StartingGuessesOnly,
        }
    }
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ListParams {
    /// Search text: matches brand, product, type, aliases, region and datasheet id, ignoring case and accents. Default: everything.
    pub query: Option<String>,
    /// Only this type and its products (a type id).
    #[serde(rename = "type")]
    pub type_id: Option<String>,
    /// Only products of this brand.
    pub brand: Option<String>,
    /// The machine the values are for (an id from machines.list). Default: the machine of the active document's plotter.
    pub machine: Option<String>,
    /// everything (default), has_my_setting, tried_here or starting_guesses_only.
    pub shown: Option<ShownParam>,
}

fn machine_id(m: Option<String>) -> Option<MachineId> {
    m.map(MachineId)
}

fn run_list(s: &mut Session, p: ListParams, _: Origin) -> Result<Value, CommandError> {
    let machine = machine_id(p.machine);
    // An unknown machine is named, not shown as "no values".
    materials::plotter_for(s, machine.as_ref())?;
    let rows = materials::rows(
        s,
        &RowQuery {
            query: p.query.unwrap_or_default(),
            type_id: p.type_id,
            brand: p.brand,
            machine,
            shown: p.shown.unwrap_or_default().into(),
        },
    );
    Ok(json!({ "count": rows.len(), "materials": to_value(&rows)? }))
}

command!(
    MaterialsList,
    id: "materials.list",
    title: "List materials",
    mutates: false,
    params: ListParams,
    run: run_list,
    description: "Lists the materials of the material database, as the list in Materials shows them: one row per type (brand null, as \"Any\") and per product, the person's own ones too (own true). Use it to find the id for job.set_material or steps.add, and to see what a material cuts with on a machine. machine (an id from machines.list, default the machine of the active document's plotter) picks whose values; query searches brand, product, type, aliases, region and datasheet id, ignoring case and accents; type and brand filter; shown is everything (default), has_my_setting, tried_here (one of the person's own worked cuts on that machine) or starting_guesses_only. Order: the type groups, then each type followed by its products. Values are the machine's own numbers. Returns {count, materials: [{id, kind (type or product), own, brand, product (the product's name with its region, null for a type), type_id, type_name, group, blade (only there on a machine with several blades: the name of the one the values are for. It is the one a step without a picked blade cuts this material with: the one the material was last cut well with, else the one in the machine. A step with another tool picked needs that tool's numbers: job.set_material and steps.list are for the step), setting (your setting: {speed, force, passes, blade_depth, record_id, at, month} or null: the person's own values that worked last time on that machine), suggestion (FlatCraft's suggestion or null: {speed, force, passes, blade_depth, range: [low, high] (the forces that work, machine units), no_range (only while there is no such range, and range is the suggestion alone: cuts_disagree or too_few_cuts), grams, speed_mm_s, confidence (starting_guess, a_few_cuts, well_tested or dialled_in), counts: {total, own, hidden}, clip, based_on, note (only when it is there: the blade has no cuts of its own, so the values are a first guess made for another blade or come from the person's cuts with another blade of the same angle; tell the person, and suggest a small test cut), wide, edges}), clipped (the suggestion wants more or less than the machine can do), thickness (micrometres), backing, mat_tack}]}. On an export machine setting and suggestion are null: the other app sets the values. materials.get shows one material in full.",
);

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GetParams {
    /// Material id, as listed by materials.list.
    pub id: String,
    /// The machine the values are for (an id from machines.list). Default: the machine of the active document's plotter.
    pub machine: Option<String>,
}

/// The detail as agents read it: pools as objects, and no machine id or
/// exact time of any cut.
fn detail_json(d: &materials::Detail) -> Result<Value, CommandError> {
    let mut v = to_value(d)?;
    v["pools"] = d
        .pools
        .iter()
        .map(|(pool, suggestion)| {
            Ok(json!({ "pool": to_value(pool)?, "suggestion": to_value(suggestion)? }))
        })
        .collect::<Result<Vec<Value>, CommandError>>()?
        .into();
    if let Some(cuts) = v["cuts"].as_array_mut() {
        for c in cuts {
            if let Some(c) = c.as_object_mut() {
                c.remove("at");
            }
            if let Some(own) = c
                .get_mut("source")
                .and_then(|s| s.get_mut("own"))
                .and_then(Value::as_object_mut)
            {
                own.remove("machine_id");
            }
        }
    }
    Ok(v)
}

fn run_get(s: &mut Session, p: GetParams, _: Origin) -> Result<Value, CommandError> {
    let machine = machine_id(p.machine);
    detail_json(&materials::detail(s, &p.id, machine.as_ref())?)
}

command!(
    MaterialsGet,
    id: "materials.get",
    title: "Show material",
    mutates: false,
    params: GetParams,
    run: run_get,
    description: "One material of the material database with everything the details in Materials show, for one machine (machine: an id from machines.list, default the machine of the active document's plotter). Returns {material: {id, kind (type or product), own, name, brand, type_id, group, region, facts: {cut_intent, thickness_um, grammage_gsm, backing, cut_from_back (cut face down, mirrored, like iron-on vinyl: see job.set_mirror), mat_tack, overcut_mm, corner_mode, track_enhancing, reverse_alternate_passes, tips}, start (the starting values on this machine, with worked_out_from when FlatCraft worked them out from those of another model through grams and mm/s: then they are a careful guess. Empty when there is none. On an HPGL cutter: the values of the machines named in them, only to compare, never what to set there. An export machine: those of every machine), start_own, parent}, tips, notes (the person's notes on it; only the person writes them, in the window), blade (only there on a machine with several blades: the name of the one the values are for. It is the one a step without a picked blade cuts this material with: the one the material was last cut well with, else the one in the machine. A step with another tool picked needs that tool's numbers: job.set_material and steps.list are for the step), setting (your setting: {active: {speed, force, passes, blade_depth, record_id, at, month}}, {ended: {reason, pool}} or none; your setting wins over the suggestion until a cut with it goes wrong), panel (only there on a cutter whose panel sets the force, like a Jinka: what the person sets on it by hand, or that no value is known; FlatCraft sends none of it, except a speed the line leaves out), type_hint (a product with no setting whose type has one says so), pools: [{pool: {blade, depth, passes, intent}, suggestion (as in materials.list, or null, with its note when the values are from another blade)}] (the main pool, the one a step without a picked blade uses, first), disagree (a line when the person's own cuts contradict each other), link_offer, cuts: [{source ({own: {record_id, cut_index}} or {report: {file_id, cut_index, type_only}}), own, month, machine_name (own cuts: the machine it was cut on), machine_model, raw: {speed, force, passes, result (too_shallow, worked, too_deep), through, backing}, blade_depth, intent, grams, mm_s, translated (cut on another machine model, compared through grams), extrapolated, in_pool (comparable to the main pool), hidden (left out of the fit by the person), origin (send, ladder, saved or added)}] (own first, then reports, hidden ones last; only the rated cuts the fit reads: cuts rated other and ratings of export cuts are not listed, job.history has the full history), hidden (how many are hidden)}. On an export machine only the material, tips and notes: the other app sets the values. No paths and no machine ids. To try the suggestion in a job, set it with job.set_overrides on a step that cuts with that blade (tool_name in steps.list).",
);

fn run_status(s: &mut Session, _: NoParams, _: Origin) -> Result<Value, CommandError> {
    let data = &s.materials.data;
    let reports: usize = data.read_only.iter().map(|d| d.reports.len()).sum();
    Ok(json!({
        "types": data.types().len(),
        "products": data.products().len(),
        "reports": reports,
        "own_records": s.cut_log().records().len(),
        "app_version": env!("CARGO_PKG_VERSION"),
        "diagnostics": data.own.diagnostics,
    }))
}

command!(
    MaterialsStatus,
    id: "materials.status",
    title: "Material database status",
    mutates: false,
    params: NoParams,
    run: run_status,
    description: "Counts of the material database: {types, products (the person's own ones included), reports (rated cuts shipped with the app), own_records (the person's own rated results in the cut log), app_version (the app version the shipped data came with), diagnostics: [text] (the person's own material files that could not be read and were skipped, by file name)}. No input.",
);

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ForceLadderParams {
    /// Material id, as listed by materials.list.
    pub id: String,
    /// The machine the suggestion is for (an id from machines.list). Default: the machine of the active document's plotter.
    pub machine: Option<String>,
    /// Where the ladder goes: free_spot (default, the first free spot of the cutting area, 5 mm away from every object) or top_left (the top-left of the cutting area).
    pub place: Option<PlaceParam>,
    /// Narrow it down (default false): after a rated force ladder, while the working range is still wide, a second ladder of 7 squares with step 1 around the less certain edge of the range. Refused when there is nothing to narrow.
    #[serde(default)]
    pub narrow: bool,
}

fn run_force_ladder(
    s: &mut Session,
    p: ForceLadderParams,
    _: Origin,
) -> Result<Value, CommandError> {
    let machine = machine_id(p.machine);
    let (id, ladder) = materials::add_force_ladder(
        s,
        &p.id,
        machine.as_ref(),
        p.place.unwrap_or(PlaceParam::FreeSpot),
        p.narrow,
    )?;
    let doc = &s.doc().document;
    let step = doc.objects.iter().find(|o| o.id == id).map(|o| o.step);
    let blade = step
        .and_then(|st| doc.job.step(st))
        .and_then(|st| crate::commands::steps::tool_facts(s, doc, st).tool.name);
    let step = step.map(|st| st.0);
    Ok(json!({
        "id": id.0, "step": step, "blade": blade,
        "ladder": ladder, "forces": ladder.forces(),
    }))
}

command!(
    MaterialsForceLadder,
    id: "materials.force_ladder",
    title: "Cut a force ladder",
    mutates: true,
    params: ForceLadderParams,
    run: run_force_ladder,
    description: "Adds a force ladder for a material to the active document, in one undo step: a new step named \"Force ladder\" at the end of the job, with this material and no overrides, holding a test pattern with the force ladder alone (test 10: 10 mm squares in a row, each cut at its own force in a run of its own; see tools.test_patterns), at a free spot (place free_spot, the default) or the top-left of the cutting area (top_left). The ladder is for the blade picked for the active step (steps.set tool_id), else for the one this material was last cut well with, else for the blade that is in the machine: its values come from that blade, and the start check asks for it. On a machine with several blades the new step has it picked, so a later rating or another blade in the machine does not change it. The reply names it (blade); tell the person which blade to put in. The ladder has 7 squares around FlatCraft's suggestion for that blade on the machine (machine: an id from machines.list, default the machine of the active document's plotter), from about 70 to 140 percent of the suggested force in grams, held inside the plotter's force range (the step between squares shrinks when the range is narrow); with no suggestion yet it starts around the middle of the force range at the lowest speed. With narrow: true it is the \"Narrow it down\" ladder instead: once the person rated a force ladder in the window and the working range is still wide (wide in materials.get), 7 squares with step 1 around the less certain edge of the range; refused with \"There is nothing to narrow down yet. That needs a rated force ladder, a range that is still wide, and no ladder with step 1 at that edge yet.\" when there is none (no rated ladder, a narrow range, or a step-1 ladder at that edge already). The ladder is always for the plotter of the active document: a machine of another plotter is refused. Use it when nothing is known about a material yet (confidence starting_guess) or a cut went wrong: the person cuts it and rates the squares in the window. The active step stays as it is. Refused for a plotter FlatCraft does not drive (an export) with \"A force ladder needs a machine FlatCraft drives. Pick a machine in the job first.\", when the job has 9 steps already, or when there is no free spot. Returns {id (the test pattern), step (the new step's id), blade (the name of the blade it is for; null on a machine with one blade and no list of tools), ladder: {start_force, step, count}, forces: [force of each square]}.",
);
