//! Profile queries and job settings of the active document.

use flatcraft_core::document::{PenRanges, Step, StepId, WeedLines, WeedSettings};
use flatcraft_device::PresetInfo;
use serde::Deserialize;
use serde_json::{Value, json};

use super::{NoParams, command, profile_error};
use crate::in_use::Limits;
use crate::session::{CommandError, Origin, Session};
use crate::steps;

fn info_json(i: &PresetInfo) -> Value {
    json!({ "id": i.id, "name": i.name, "system": i.system, "inherits": i.inherits, "simulator": i.simulator })
}

fn run_list(s: &mut Session, _: NoParams, _: Origin) -> Result<Value, CommandError> {
    Ok(json!({
        "plotters": s.profiles.plotters().iter().map(info_json).collect::<Vec<_>>(),
    }))
}

command!(
    ProfilesList,
    id: "profiles.list",
    title: "List profiles",
    mutates: false,
    params: NoParams,
    run: run_list,
    description: "Lists the plotter presets, built-in (system) and user-made. After each real plotter (not File Output) comes its simulator entry, id simulator:<plotter id> and name \"Simulator (<plotter name>)\" (simulator true, system as its plotter): set it with job.set_plotter and job.send plans and simulates exactly what that plotter would get, without writing or cutting anything. It is not a preset and cannot be changed. Returns {plotters: [{id, name, system, inherits, simulator}]}. Materials are not listed here: materials.list lists them, with their values and tips."
);

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct IdParams {
    /// Preset or media id, as listed by profiles.list or profiles.get.
    pub id: String,
}

fn to_json<T: serde::Serialize>(kind: &str, v: &T) -> Result<Value, CommandError> {
    let mut value = serde_json::to_value(v).map_err(|e| CommandError::Failed(e.to_string()))?;
    if let Value::Object(map) = &mut value {
        map.insert("kind".into(), kind.into());
    }
    Ok(value)
}

fn run_get(s: &mut Session, p: IdParams, _: Origin) -> Result<Value, CommandError> {
    let plotter = s.profiles.plotter(&p.id).map_err(profile_error)?;
    to_json("plotter", &plotter)
}

command!(
    ProfilesGet,
    id: "profiles.get",
    title: "Show profile",
    mutates: false,
    params: IdParams,
    run: run_get,
    description: "Returns one plotter preset with inheritance resolved, as JSON with an extra field kind (plotter). It lists the media (mm; each with kind, physical size, printed grid origin and size, calibrated), speed_range, force_range, passes_range, knife_compensation and ring_direction (ccw or cw: the way closed shapes are cut, as seen on the canvas). Materials are not here: materials.get returns one material with what it cuts with, its tips and notes."
);

fn run_set_plotter(s: &mut Session, p: IdParams, _: Origin) -> Result<Value, CommandError> {
    let plotter = s.profiles.plotter(&p.id).map_err(profile_error)?;
    let job = &mut s.doc_mut().document.job;
    if !plotter.media.iter().any(|m| m.id == job.media_id) {
        let first = plotter.media.first().ok_or_else(|| {
            CommandError::Failed(format!("plotter '{}' defines no media", plotter.id))
        })?;
        job.media_id = first.id.clone();
    }
    let mut cleared = Vec::new();
    let in_range = |v: u8, r: [u8; 2]| v >= r[0] && v <= r[1];
    let [lo, hi] = plotter.passes_range;
    // Every step: a step's override outside the new ranges is cleared.
    let mut clear = [false; 3];
    for step in &mut job.steps {
        if step
            .speed
            .is_some_and(|v| !in_range(v, plotter.speed_range))
        {
            step.speed = None;
            clear[0] = true;
        }
        if step
            .force
            .is_some_and(|v| !in_range(v, plotter.force_range))
        {
            step.force = None;
            clear[1] = true;
        }
        if step.passes.is_some_and(|v| v < lo.max(1) || v > hi) {
            step.passes = None;
            clear[2] = true;
        }
        // The values a picked pen brings back may be of another plotter.
        step.settle_values_for(Some(Limits::of(&plotter).pen()));
    }
    for (name, on) in ["speed", "force", "passes"].into_iter().zip(clear) {
        if on {
            cleared.push(name);
        }
    }
    job.plotter_id = plotter.id.clone();
    let media_id = job.media_id.clone();
    let to = s.goes_to(s.doc().id());
    let machine = to.machine.as_ref().and_then(|id| s.machines.get(id));
    Ok(json!({
        "plotter_id": plotter.id,
        "media_id": media_id,
        "cleared_overrides": cleared,
        "machine_id": to.machine,
        "machine": machine.map(|m| &m.name),
        "planned_plotter_id": to.preset,
    }))
}

command!(
    JobSetPlotter,
    id: "job.set_plotter",
    title: "Set plotter",
    mutates: true,
    params: IdParams,
    run: run_set_plotter,
    description: "Sets the plotter preset of the active document. If the current media is not available on it, the plotter's first media is used. Speed, force or passes overrides outside the new plotter's ranges are cleared, in every step. A step with a picked pen takes the pen's own speed or force again, kept inside the new ranges. A preset that a machine of the person uses, or one of that machine's model, can move the design to that machine: job.send without a machine_id cuts there then, with the preset of that machine. Returns {plotter_id (the design's preset now), media_id, cleared_overrides: [name], machine_id and machine (the id and the name of the machine the design goes to now; both null for a simulator and for a preset no machine uses), planned_plotter_id (the preset the job is planned with there: its ranges hold for speed, force and passes)}.",
);

/// The step a `job.set_*` command changes: `step` when given (it must
/// exist), else the active step.
pub(crate) fn target_step(s: &Session, step: Option<u32>) -> Result<StepId, CommandError> {
    let doc = &s.doc().document;
    match step {
        Some(id) => {
            steps::exists(doc, StepId(id))?;
            Ok(StepId(id))
        }
        None => Ok(steps::active(doc)),
    }
}

/// Step `id` of the active document, to change it.
pub(crate) fn step_mut(s: &mut Session, id: StepId) -> Result<&mut Step, CommandError> {
    s.doc_mut()
        .document
        .job
        .step_mut(id)
        .ok_or_else(|| steps::missing(id))
}

/// What a step stores about its material: the id, the type id and the
/// name, so another computer can fall back to the type.
#[derive(Debug, Clone)]
pub(crate) struct MaterialLabel {
    pub id: String,
    pub type_id: String,
    pub name: String,
}

/// The label of the material `id` in the material database; an id it
/// does not hold is refused.
pub(crate) fn material_label(s: &Session, id: &str) -> Result<MaterialLabel, CommandError> {
    let m = s.materials.data.material_ref(id).ok_or_else(|| {
        CommandError::NotFound(format!(
            "There is no material \"{id}\". materials.list lists the materials."
        ))
    })?;
    Ok(MaterialLabel {
        name: m.display_name(),
        id: m.id,
        type_id: m.type_id,
    })
}

/// Writes the id, the type and the name of `m` into `step`.
pub(crate) fn put_label(step: &mut Step, m: &MaterialLabel) {
    step.material_id = m.id.clone();
    step.material_type = m.type_id.clone();
    step.material_name = m.name.clone();
}

/// What the preset the active document is cut with allows a pen
/// ([`Step::settle_values_for`]).
pub(crate) fn pen_ranges(s: &Session) -> Option<PenRanges> {
    s.goes_to(s.doc().id()).limits.map(|l| l.pen())
}

/// Gives `step` the material `m` and clears its speed, force and passes
/// overrides, which were meant for the old one. A picked pen keeps its speed
/// and force, typed ones too: it draws the same on every material. Returns
/// the names of the overrides it cleared, in the order speed, force, passes.
/// The same material again changes nothing. `ranges`: [`pen_ranges`].
pub(crate) fn put_material(
    step: &mut Step,
    m: &MaterialLabel,
    ranges: Option<PenRanges>,
) -> Vec<&'static str> {
    let mut cleared = Vec::new();
    if step.material_id == m.id {
        return cleared;
    }
    put_label(step, m);
    let pen = step.tool == flatcraft_core::document::Tool::Pen && step.tool_id.is_some();
    if !pen && step.speed.take().is_some() {
        cleared.push("speed");
    }
    if !pen && step.force.take().is_some() {
        cleared.push("force");
    }
    if step.passes.take().is_some() {
        cleared.push("passes");
    }
    step.settle_values_for(ranges);
    cleared
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MaterialParams {
    /// Material id, as listed by materials.list.
    pub id: String,
    /// The step to change (see steps.list). Default: the active step.
    pub step: Option<u32>,
}

fn run_set_material(s: &mut Session, p: MaterialParams, _: Origin) -> Result<Value, CommandError> {
    let material = material_label(s, &p.id)?;
    let id = target_step(s, p.step)?;
    // The same material again changes nothing, so the session records no
    // undo step and leaves the revision alone.
    let ranges = pen_ranges(s);
    let cleared = put_material(step_mut(s, id)?, &material, ranges);
    let to = s.destination(s.doc().id())?;
    let step = step_mut(s, id)?.clone();
    let (setting, suggestion) = crate::materials::setting_and_suggestion(
        s,
        &material.id,
        &step,
        &to.plotter,
        to.machine_id(),
    );
    Ok(json!({
        "material_id": material.id,
        "cleared_overrides": cleared,
        "your_setting": setting,
        "suggestion": suggestion,
    }))
}

command!(
    JobSetMaterial,
    id: "job.set_material",
    title: "Set material",
    mutates: true,
    params: MaterialParams,
    run: run_set_material,
    description: "Sets the material of a step of the active document: step (an id from steps.list), default the active step. The material gives speed, force and passes unless job.set_overrides overrides them. A different material clears the speed, force and passes overrides, in the same undo step; the same material again changes nothing. A step with a picked pen keeps its speed and force: a pen draws the same on every material. id is a type, a product or one of the person's own materials (see materials.list). Returns {material_id, cleared_overrides: [name] (in the order speed, force, passes), your_setting (the person's own values that worked last time on the job's machine: {speed, force, passes, blade_depth, record_id, at, month}, or null), suggestion (FlatCraft's suggestion on that machine, as materials.list shows it, with its note when the values are from another blade, or null; both null on an export plotter)}. Without overrides the step cuts with your setting, else the suggestion.",
);

fn run_set_media(s: &mut Session, p: IdParams, _: Origin) -> Result<Value, CommandError> {
    let plotter = s.plan_plotter()?;
    let plotter_id = plotter.id.clone();
    let Some(media) = plotter.media.iter().find(|m| m.id == p.id) else {
        let known: Vec<&str> = plotter.media.iter().map(|m| m.id.as_str()).collect();
        return Err(CommandError::NotFound(format!(
            "plotter '{plotter_id}' has no media '{}'; available: {}",
            p.id,
            known.join(", ")
        )));
    };
    // It can be picked without room too: then the answer says why.
    let area = super::area_of(&plotter, media, s.doc().document.job.roll_width_mm);
    s.doc_mut().document.job.media_id = media.id.clone();
    Ok(json!({
        "media_id": media.id,
        "width_mm": media.width_mm,
        "height_mm": media.height_mm,
        "cannot": area.as_ref().err().map(CommandError::to_string),
        "cutting_area_mm": area.ok().map(super::rect_json),
    }))
}

command!(
    JobSetMedia,
    id: "job.set_media",
    title: "Set media",
    mutates: true,
    params: IdParams,
    run: run_set_media,
    description: "Sets the media (mat or sheet size) of the active document. The id must be one of the plotter's media (see profiles.get on the plotter). Returns {media_id, width_mm, height_mm, cutting_area_mm: {x0,y0,x1,y1}, cannot (null, or why nothing can be cut on this mat because its values leave no room: then cutting_area_mm is null)}; the origin is the 0,0 of the grid printed on the mat, y down. cutting_area_mm is the grid, minus a 5 mm safety margin while the mat is not calibrated. On a roll (kind Roll) the width is the job's roll width (see job.set_roll_width) and cutting_area_mm runs down to the machine's longest feed; document.state gives the part the design uses.",
);

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RollWidthParams {
    /// The width of the roll in mm, between 10 mm and the machine's widest roll; null means the widest roll.
    #[serde(deserialize_with = "present")]
    pub width_mm: Option<Option<f64>>,
}

/// The refusal for a roll wider than the machine takes.
pub fn roll_too_wide(max_mm: f64) -> String {
    format!("This machine takes rolls up to {max_mm} mm.")
}

/// The refusal for a roll narrower than [`flatcraft_device::ROLL_MIN_WIDTH_MM`].
pub fn roll_too_narrow() -> String {
    format!(
        "A roll is at least {} mm wide.",
        flatcraft_device::ROLL_MIN_WIDTH_MM
    )
}

/// The refusal when the job's media is not a roll.
pub const NOT_A_ROLL: &str = "The mat is not a roll. Pick the Roll first (job.set_media).";

fn run_set_roll_width(
    s: &mut Session,
    p: RollWidthParams,
    _: Origin,
) -> Result<Value, CommandError> {
    let job = &s.doc().document.job;
    let plotter = s.plan_plotter()?;
    let (media, _) = super::effective_media(&plotter, job)?;
    if !media.is_roll() {
        return Err(CommandError::Refused(NOT_A_ROLL.into()));
    }
    let max = media.grid.width_mm;
    let width = p.width_mm.flatten();
    if let Some(w) = width {
        if !w.is_finite() || w > max {
            return Err(CommandError::Refused(roll_too_wide(max)));
        }
        if w < flatcraft_device::ROLL_MIN_WIDTH_MM {
            return Err(CommandError::Refused(roll_too_narrow()));
        }
    }
    let media_id = media.id.clone();
    s.doc_mut().document.job.roll_width_mm = width;
    let area = plotter.cutting_area_for(&media_id, width);
    Ok(json!({
        "width_mm": width.unwrap_or(max),
        "max_width_mm": max,
        "cutting_area_mm": area.map(super::rect_json),
    }))
}

command!(
    JobSetRollWidth,
    id: "job.set_roll_width",
    title: "Set roll width",
    mutates: true,
    params: RollWidthParams,
    run: run_set_roll_width,
    description: "Sets how wide the roll of the active document is, in one undo step, while its media is a roll (document.state mat.kind roll). width_mm: the width in mm, from 10 mm to the machine's widest roll (mat.roll.max_width_mm); null means the widest roll. A roll is as wide as this and as long as the design: the cutting area ends 10 mm below the lowest object (at least 50 mm long) and may grow down to the machine's longest feed (limit_area_mm in document.state). Saved with the project. Refused, and nothing changes: media that is not a roll (\"The mat is not a roll. Pick the Roll first (job.set_media).\"), a width above the widest roll (\"This machine takes rolls up to 304.8 mm.\" with the machine's number), a width below 10 mm (\"A roll is at least 10 mm wide.\"). Returns {width_mm (the width now, the widest roll for null), max_width_mm, cutting_area_mm: {x0,y0,x1,y1} (the limit area)}.",
);

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StartAtOriginParams {
    /// Start at the origin (true) or cut where Layout has the job (false).
    pub on: Option<bool>,
    /// The distance from the edge of the roll to the first cut in mm, 0 to 1000; null takes the person's default.
    #[serde(default, deserialize_with = "present")]
    pub distance_mm: Option<Option<f64>>,
}

/// The refusal of a distance from the edge out of its range.
pub fn start_gap_range() -> String {
    format!(
        "The distance from the edge is 0 to {} mm.",
        crate::start::MAX_START_GAP_MM
    )
}

fn run_set_start_at_origin(
    s: &mut Session,
    p: StartAtOriginParams,
    _: Origin,
) -> Result<Value, CommandError> {
    if p.on.is_none() && p.distance_mm.is_none() {
        return Err(CommandError::InvalidParams(
            "give on, distance_mm or both".into(),
        ));
    }
    let job = &s.doc().document.job;
    let plotter = s.plan_plotter()?;
    let (media, _) = super::effective_media(&plotter, job)?;
    if !media.is_roll() {
        return Err(CommandError::Refused(NOT_A_ROLL.into()));
    }
    if let Some(Some(mm)) = p.distance_mm
        && !(0.0..=crate::start::MAX_START_GAP_MM).contains(&mm)
    {
        return Err(CommandError::Refused(start_gap_range()));
    }
    let job = &mut s.doc_mut().document.job;
    if let Some(on) = p.on {
        job.start_at_origin = on;
    }
    if let Some(gap) = p.distance_mm {
        job.start_gap_mm = gap;
    }
    Ok(crate::start::state_json(s))
}

command!(
    JobSetStartAtOrigin,
    id: "job.set_start_at_origin",
    title: "Start at the origin",
    mutates: true,
    params: StartAtOriginParams,
    run: run_set_start_at_origin,
    description: "On a roll, moves the whole job to the corner where the cut starts (corner), so no material is wasted. on: true (the default) or false, then the job is cut where Layout has it. distance_mm: the room between the edge of the roll and the first cut, 0 to 1000; 0 is as close as the cutter can cut, null takes default_mm, the person's setting, which no command changes. More than default_mm only goes along the feed. true_distance_mm is what the cut really keeps: with FlatCraft's own blade correction 0 becomes about 0.3 mm, and a job nearly as large as the roll gets less than you asked for; the way into a cut may come up to about 4 mm nearer, in the waste. All steps move together, and send with ids moves by the same amount (only when the whole job is too large does the part start at the origin on its own). While it is on, the place of the objects in Layout does not matter, also beside the roll or at negative coordinates: only the size of the whole job counts. A job too large for the roll is not moved and not cut, and why says by how much. The objects in the document never move: add moved_by_mm to their positions to get the place on the roll. While it is off, the head goes back to 0,0 after the job when corner is top_left or top_right, so the same design sent again cuts over the first one. Where the head stops in the other cases: see job.preview. Saved with the project. Refused while the media is not a roll. Returns {on, distance_mm (the project's, or null), default_mm, corner (bottom_right, bottom_left, top_right or top_left, as seen on the canvas), moved_by_mm: {x, y} or null, true_distance_mm: {along, across} or null, why (why nothing moves, or null)}.",
);

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct OverridesParams {
    /// Speed override; must be inside the plotter's speed_range. null removes the override, so the material value applies again.
    #[serde(default, deserialize_with = "present")]
    pub speed: Option<Option<u32>>,
    /// Force (blade pressure) override; must be inside the plotter's force_range. null removes the override.
    #[serde(default, deserialize_with = "present")]
    pub force: Option<Option<u32>>,
    /// Number of passes; must be inside the plotter's passes_range (1 to 20 by default). null removes the override.
    #[serde(default, deserialize_with = "present")]
    pub passes: Option<Option<u32>>,
    /// First remove all overrides, so the material values apply again (default false).
    #[serde(default)]
    pub clear: bool,
    /// The step to change (see steps.list). Default: the active step.
    pub step: Option<u32>,
}

/// A field that is present: `Some(None)` for `null`, `Some(Some(v))` for a
/// value. A missing field stays `None` (`#[serde(default)]`).
fn present<'de, D, T>(d: D) -> Result<Option<Option<T>>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(d).map(Some)
}

fn check_range(name: &str, v: u32, r: [u32; 2], of: &str) -> Result<u32, CommandError> {
    if (r[0]..=r[1]).contains(&v) {
        Ok(v)
    } else {
        Err(CommandError::InvalidParams(format!(
            "{name} {v} is outside the range {} to {} of {of}",
            r[0], r[1]
        )))
    }
}

/// Speed, force and passes overrides checked against the plotter's
/// ranges: `None` leaves a value as it is, `Some(None)` removes the
/// override.
pub(crate) struct Overrides {
    pub speed: Option<Option<u8>>,
    pub force: Option<Option<u8>>,
    pub passes: Option<Option<u32>>,
}

impl Overrides {
    /// Checks the values against the plotter of the active document, as
    /// `job.set_overrides` does.
    pub(crate) fn checked(
        s: &Session,
        speed: Option<Option<u32>>,
        force: Option<Option<u32>>,
        passes: Option<Option<u32>>,
    ) -> Result<Self, CommandError> {
        let to = s.destination(s.doc().id())?;
        let plotter = &to.plotter;
        // Whose limit it is: the design may be on another preset.
        let of = match &to.machine {
            Some(m) => format!("{}'s plotter preset \"{}\"", m.name, plotter.name),
            None => format!("the plotter preset \"{}\"", plotter.name),
        };
        let within = |name: &str, v: Option<Option<u32>>, r: [u32; 2]| {
            v.map(|v| v.map(|v| check_range(name, v, r, &of)).transpose())
                .transpose()
        };
        let small = |v: Option<Option<u32>>| v.map(|v| v.map(|v| v as u8));
        let speed = small(within("speed", speed, plotter.speed_range.map(u32::from))?);
        let force = small(within("force", force, plotter.force_range.map(u32::from))?);
        let [lo, hi] = plotter.passes_range;
        let passes = within("passes", passes, [lo.max(1), hi])?;
        Ok(Self {
            speed,
            force,
            passes,
        })
    }

    /// Puts the values into step `id` of the active document. What the
    /// person types is for the blade the step has now. The force decides:
    /// speed or passes typed next to a force leave it to the blade that force
    /// was typed for. Without a force the values stay those of the blade of
    /// before while a speed or passes typed for it stays.
    pub(crate) fn apply(&self, s: &mut Session, id: StepId) -> Result<(), CommandError> {
        let typed = self.speed.flatten().is_some()
            || self.force.flatten().is_some()
            || self.passes.flatten().is_some();
        let blade = typed
            .then(|| s.typed_for(s.doc().document.job.step(id)?))
            .flatten();
        let ranges = pen_ranges(s);
        let step = step_mut(s, id)?;
        if let Some(v) = self.speed {
            step.speed = v;
        }
        if let Some(v) = self.force {
            step.force = v;
        }
        if let Some(v) = self.passes {
            step.passes = v;
        }
        let stays = (self.speed.is_none() && step.speed.is_some())
            || (self.passes.is_none() && step.passes.is_some());
        let whose = match step.force {
            Some(_) => self.force.is_some(),
            None => !stays,
        };
        if typed && whose {
            step.values_for = blade;
        }
        step.settle_values_for(ranges);
        Ok(())
    }
}

fn run_set_overrides(
    s: &mut Session,
    p: OverridesParams,
    _: Origin,
) -> Result<Value, CommandError> {
    let overrides = Overrides::checked(s, p.speed, p.force, p.passes)?;
    let id = target_step(s, p.step)?;
    let ranges = pen_ranges(s);
    let step = step_mut(s, id)?;
    if p.clear {
        step.speed = None;
        step.force = None;
        step.passes = None;
        step.settle_values_for(ranges);
    }
    overrides.apply(s, id)?;
    let doc = &s.doc().document;
    let step = doc.job.step(id).ok_or_else(|| steps::missing(id))?;
    let facts = crate::commands::steps::tool_facts(s, doc, step);
    Ok(json!({
        "speed": step.speed,
        "force": step.force,
        "passes": step.passes,
        "values_for": facts.values_for,
        "values_note": facts.values_note,
    }))
}

command!(
    JobSetOverrides,
    id: "job.set_overrides",
    title: "Set cut overrides",
    mutates: true,
    params: OverridesParams,
    run: run_set_overrides,
    description: "Overrides the material's speed, force or passes for a step of the active document: step (an id from steps.list), default the active step. Values are checked against the plotter's speed_range, force_range and passes_range (Cameo 2: speed 1-10, force 1-33, passes 1-20). Fields you leave out stay as they are; a value given again, the same number too, is said for the blade the step cuts with now (values_for; when others typed for another blade stay, give the force or all of them again); a field set to null removes that override, so the material value applies again; clear: true first removes all overrides. A step with a picked pen never has an empty speed or force: null and clear give the pen's own values back. Returns {speed, force, passes, values_for (null, or the name of the blade the values were typed for), values_note (null, or that they are of another blade than the step cuts with, or of no blade FlatCraft knows: tell the person)}, where a null value means the material value, or speed 5 and force 10 on a pen step.",
);

#[derive(Debug, Clone, Copy, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StrategyParam {
    /// Clean corners first: entries on waste-side corners, few blade turns, short travel.
    Quality,
    /// Short travel first: blade turns cost nothing, except a start too
    /// wide to swivel in place when FlatCraft steers the knife.
    Fast,
    /// As quality, but every outline comes after every hole and inner piece, so the sheet holds together until the end.
    OutlinesLast,
}

impl From<StrategyParam> for flatcraft_core::document::CutStrategy {
    fn from(p: StrategyParam) -> Self {
        use flatcraft_core::document::CutStrategy;
        match p {
            StrategyParam::Quality => CutStrategy::Quality,
            StrategyParam::Fast => CutStrategy::Fast,
            StrategyParam::OutlinesLast => CutStrategy::OutlinesLast,
        }
    }
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StrategyParams {
    /// quality, fast or outlines_last.
    pub strategy: StrategyParam,
    /// The step to change (see steps.list). Default: the active step.
    pub step: Option<u32>,
}

fn run_set_strategy(s: &mut Session, p: StrategyParams, _: Origin) -> Result<Value, CommandError> {
    let id = target_step(s, p.step)?;
    let step = step_mut(s, id)?;
    step.strategy = p.strategy.into();
    Ok(json!({ "strategy": step.strategy }))
}

command!(
    JobSetStrategy,
    id: "job.set_strategy",
    title: "Set cut strategy",
    mutates: true,
    params: StrategyParams,
    run: run_set_strategy,
    description: "Sets the cut strategy of a step of the active document, in one undo step (step: an id from steps.list, default the active step): quality (clean corners first), fast (short travel first) or outlines_last (as quality, but every outline after every hole and inner piece, so the sheet holds together until the end: on a mat for the whole job; without a mat, per 50 mm feed band). Every strategy cuts the holes and inner pieces of a shape before its outline. New documents start with the strategy of the preferences. Returns {strategy}.",
);

#[derive(Debug, Clone, Copy, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum WeedLinesParam {
    /// No weed lines.
    Off,
    /// Lines across the carriage (along x).
    Horizontal,
    /// Lines in the feed direction (along y).
    Vertical,
    /// Both directions: a grid.
    Both,
}

impl From<WeedLinesParam> for WeedLines {
    fn from(p: WeedLinesParam) -> Self {
        match p {
            WeedLinesParam::Off => WeedLines::Off,
            WeedLinesParam::Horizontal => WeedLines::Horizontal,
            WeedLinesParam::Vertical => WeedLines::Vertical,
            WeedLinesParam::Both => WeedLines::Both,
        }
    }
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WeedingParams {
    /// Cut a weed box (a rectangle around the design).
    #[serde(rename = "box")]
    pub weed_box: Option<bool>,
    /// How far the weed box stays from the design, mm (1 to 50).
    pub margin_mm: Option<f64>,
    /// One weed box per object instead of one around everything.
    pub per_object: Option<bool>,
    /// Weed lines: off, horizontal, vertical or both.
    pub lines: Option<WeedLinesParam>,
    /// The distance between weed lines, mm (5 to 300).
    pub spacing_mm: Option<f64>,
    /// The step to change (see steps.list). Default: the active step.
    pub step: Option<u32>,
}

/// The weed settings as `document.state` and `job.set_weeding` show them.
pub(crate) fn weed_json(w: &WeedSettings) -> Value {
    json!({
        "box": w.weed_box,
        "margin_mm": w.margin_mm,
        "per_object": w.per_object,
        "lines": w.lines,
        "spacing_mm": w.spacing_mm,
    })
}

fn check_mm(name: &str, v: f64, lo: f64, hi: f64) -> Result<f64, CommandError> {
    if v.is_finite() && (lo..=hi).contains(&v) {
        Ok(v)
    } else {
        Err(CommandError::InvalidParams(format!(
            "{name} {v} is outside the range {lo} to {hi} mm"
        )))
    }
}

/// Puts the weed settings `p` gives into `w`; fields left out stay. A
/// margin or spacing out of range is refused, and `w` stays as it was.
pub(crate) fn put_weeding(w: &mut WeedSettings, p: &WeedingParams) -> Result<(), CommandError> {
    use flatcraft_core::limits::{
        MAX_WEED_MARGIN_MM, MAX_WEED_SPACING_MM, MIN_WEED_MARGIN_MM, MIN_WEED_SPACING_MM,
    };
    let margin = p
        .margin_mm
        .map(|v| check_mm("margin_mm", v, MIN_WEED_MARGIN_MM, MAX_WEED_MARGIN_MM))
        .transpose()?;
    let spacing = p
        .spacing_mm
        .map(|v| check_mm("spacing_mm", v, MIN_WEED_SPACING_MM, MAX_WEED_SPACING_MM))
        .transpose()?;
    if let Some(v) = p.weed_box {
        w.weed_box = v;
    }
    if let Some(v) = margin {
        w.margin_mm = v;
    }
    if let Some(v) = p.per_object {
        w.per_object = v;
    }
    if let Some(v) = p.lines {
        w.lines = v.into();
    }
    if let Some(v) = spacing {
        w.spacing_mm = v;
    }
    Ok(())
}

fn run_set_weeding(s: &mut Session, p: WeedingParams, _: Origin) -> Result<Value, CommandError> {
    let id = target_step(s, p.step)?;
    let step = step_mut(s, id)?;
    put_weeding(&mut step.weed, &p)?;
    Ok(weed_json(&step.weed))
}

command!(
    JobSetWeeding,
    id: "job.set_weeding",
    title: "Set weed box and weed lines",
    mutates: true,
    params: WeedingParams,
    run: run_set_weeding,
    description: "Sets the weed box and weed lines of a step of the active document, in one undo step (step: an id from steps.list, default the active step). Weeding means peeling the waste off the backing after the cut; these extra cuts go through the waste only and make that easier. box: a rectangle around the design, margin_mm (1 to 50, default 3) away from it; per_object: one box per object instead of one around everything (boxes that would overlap or come closer than 5 mm become one). A box that does not fit inside the cutting area with 1 mm to spare, or whose outline would cut kept material, is left out with a warning. lines: off, horizontal, vertical or both, every spacing_mm (5 to 300, default 20), across the design plus margin_mm (also with the box off), and with per_object only inside the boxes; they stop more than 1 mm before every design cut, never cut inside a shape or a letter's counter, and pieces shorter than 5 mm are left out. Weed lines are cut after the design, the weed box last; without a mat the weed lines and the box outline are cut band by band after each feed band's design, so the roll never goes back for them, and the box pieces overlap by 0.5 mm at their joins. They are cut with the job's passes, shown in the path preview and included in document.export. Fields you leave out stay as they are. Returns {box, margin_mm, per_object, lines, spacing_mm}.",
);
