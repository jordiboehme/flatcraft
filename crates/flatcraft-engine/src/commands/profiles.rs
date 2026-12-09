//! Profile queries and job settings of the active document.

use flatcraft_core::document::{Step, StepId, WeedLines, WeedSettings};
use flatcraft_device::{PresetInfo, ProfileError};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{NoParams, command, profile_error};
use crate::session::{CommandError, Origin, Session};
use crate::steps;

fn info_json(i: &PresetInfo) -> Value {
    json!({ "id": i.id, "name": i.name, "system": i.system, "inherits": i.inherits, "simulator": i.simulator })
}

fn run_list(s: &mut Session, _: NoParams, _: Origin) -> Result<Value, CommandError> {
    let data = &s.materials.data;
    Ok(json!({
        "plotters": s.profiles.plotters().iter().map(info_json).collect::<Vec<_>>(),
        "materials": data
            .types()
            .into_iter()
            .chain(data.products())
            .map(|m| {
                json!({
                    "id": m.id,
                    "name": m.display_name(),
                    "system": !m.own,
                    "inherits": Value::Null,
                    "group": m.group,
                })
            })
            .collect::<Vec<_>>(),
    }))
}

command!(
    ProfilesList,
    id: "profiles.list",
    title: "List profiles",
    mutates: false,
    params: NoParams,
    run: run_list,
    description: "Lists the plotter and material presets, built-in (system) and user-made. After each real plotter (not File Output) comes its simulator entry, id simulator:<plotter id> and name \"Simulator (<plotter name>)\" (simulator true, system as its plotter): set it with job.set_plotter and job.send plans and simulates exactly what that plotter would get, without writing or cutting anything. It is not a preset and cannot be changed. Returns {plotters: [{id, name, system, inherits, simulator}], materials: [{id, name, system, inherits, group}]}. The materials are the types and products of the material database (system false for the person's own; inherits is always null). group is vinyl, iron_on, paper_and_card or other: the groups of the window's material picker. Use profiles.get for the values and the tips.",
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
    match s.profiles.plotter(&p.id) {
        Ok(plotter) => return to_json("plotter", &plotter),
        Err(ProfileError::UnknownPreset { .. }) => {}
        Err(e) => return Err(profile_error(e)),
    }
    let label = material_label(s, &p.id)?;
    let mut step = s.doc().document.job.primary().clone();
    put_label(&mut step, &label);
    let material = s.resolve_step(&s.doc().document, &step)?;
    to_json("material", &material)
}

command!(
    ProfilesGet,
    id: "profiles.get",
    title: "Show profile",
    mutates: false,
    params: IdParams,
    run: run_get,
    description: "Returns one plotter preset with inheritance resolved, or one material, as JSON with an extra field kind (plotter or material). Plotters list their media (mm; each with kind, physical size, printed grid origin and size, calibrated), speed_range, force_range, passes_range, knife_compensation and ring_direction (ccw or cw: the way closed shapes are cut, as seen on the canvas); a material (a type or product of the material database) is what it cuts with on the active document's plotter: id, name, type_id, group (vinyl, iron_on, paper_and_card or other), speed, force, passes, blade_depth (the number on the blade cap, null when not known), source (Setting: the person's own values that worked; Suggestion: FlatCraft's suggestion; NoMachine: an export machine; NoData: nothing known yet), reverse_alternate_passes, overcut_mm, track_enhancing, corner_mode (\"Arc\": the blade swivels at corners, or {LiftOvershoot: {overshoot_mm}}: it cuts past sharp corners into the waste, lifts and starts again; used with host knife compensation), min_radius_mm (curves tighter than this get a warning; null means the plotter's blade_offset_mm), backing (true when it sits on a backing sheet), cut_from_back (true when it is cut from the back, face down on the mat, like iron-on vinyl: the cut is then mirrored as job.set_mirror says; it mirrors nothing by itself), mat_tack (light, standard or strong: the mat grip to recommend, never sent), cut_intent, tips (built-in advice on which side goes up and how to weed), notes (the person's notes, empty when none: read them before a cut, they are the person's own experience), clip and note (lines for the person, or null). Agents cannot change notes or materials.",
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
    }
    for (name, on) in ["speed", "force", "passes"].into_iter().zip(clear) {
        if on {
            cleared.push(name);
        }
    }
    job.plotter_id = plotter.id.clone();
    Ok(json!({
        "plotter_id": job.plotter_id,
        "media_id": job.media_id,
        "cleared_overrides": cleared,
    }))
}

command!(
    JobSetPlotter,
    id: "job.set_plotter",
    title: "Set plotter",
    mutates: true,
    params: IdParams,
    run: run_set_plotter,
    description: "Sets the plotter preset of the active document. If the current media is not available on it, the plotter's first media is used. Speed, force or passes overrides outside the new plotter's ranges are cleared, in every step. Returns {plotter_id, media_id, cleared_overrides: [name]}.",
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
            "There is no material \"{id}\". profiles.list lists the materials."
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

/// Gives `step` the material `m` and clears its speed, force and passes
/// overrides, which were meant for the old one. Returns the names of the
/// overrides it cleared, in the order speed, force, passes. The same
/// material again changes nothing.
pub(crate) fn put_material(step: &mut Step, m: &MaterialLabel) -> Vec<&'static str> {
    let mut cleared = Vec::new();
    if step.material_id == m.id {
        return cleared;
    }
    put_label(step, m);
    if step.speed.take().is_some() {
        cleared.push("speed");
    }
    if step.force.take().is_some() {
        cleared.push("force");
    }
    if step.passes.take().is_some() {
        cleared.push("passes");
    }
    cleared
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MaterialParams {
    /// Material preset id, as listed by profiles.list.
    pub id: String,
    /// The step to change (see steps.list). Default: the active step.
    pub step: Option<u32>,
}

fn run_set_material(s: &mut Session, p: MaterialParams, _: Origin) -> Result<Value, CommandError> {
    let material = material_label(s, &p.id)?;
    let id = target_step(s, p.step)?;
    // The same material again changes nothing, so the session records no
    // undo step and leaves the revision alone.
    let cleared = put_material(step_mut(s, id)?, &material);
    Ok(json!({ "material_id": material.id, "cleared_overrides": cleared }))
}

command!(
    JobSetMaterial,
    id: "job.set_material",
    title: "Set material",
    mutates: true,
    params: MaterialParams,
    run: run_set_material,
    description: "Sets the material preset of a step of the active document: step (an id from steps.list), default the active step. The material gives speed, force and passes unless job.set_overrides overrides them. A different material clears the speed, force and passes overrides, in the same undo step; the same material again changes nothing. Returns {material_id, cleared_overrides: [name]}, in the order speed, force, passes.",
);

fn run_set_media(s: &mut Session, p: IdParams, _: Origin) -> Result<Value, CommandError> {
    let plotter_id = s.doc().document.job.plotter_id.clone();
    let plotter = s.profiles.plotter(&plotter_id).map_err(profile_error)?;
    let Some(media) = plotter.media.iter().find(|m| m.id == p.id) else {
        let known: Vec<&str> = plotter.media.iter().map(|m| m.id.as_str()).collect();
        return Err(CommandError::NotFound(format!(
            "plotter '{plotter_id}' has no media '{}'; available: {}",
            p.id,
            known.join(", ")
        )));
    };
    let area = plotter.cutting_area(&media.id);
    s.doc_mut().document.job.media_id = media.id.clone();
    Ok(json!({
        "media_id": media.id,
        "width_mm": media.width_mm,
        "height_mm": media.height_mm,
        "cutting_area_mm": area.map(super::rect_json),
    }))
}

command!(
    JobSetMedia,
    id: "job.set_media",
    title: "Set media",
    mutates: true,
    params: IdParams,
    run: run_set_media,
    description: "Sets the media (mat or sheet size) of the active document. The id must be one of the plotter's media (see profiles.get on the plotter). Returns {media_id, width_mm, height_mm, cutting_area_mm: {x0,y0,x1,y1}}; the origin is the 0,0 of the grid printed on the mat, y down. cutting_area_mm is the grid, minus a 5 mm safety margin while the mat is not calibrated.",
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

pub(crate) fn check_range(name: &str, v: u32, r: [u8; 2]) -> Result<u8, CommandError> {
    if v >= u32::from(r[0]) && v <= u32::from(r[1]) {
        Ok(v as u8)
    } else {
        Err(CommandError::InvalidParams(format!(
            "{name} {v} is outside the plotter's range {} to {}",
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
        let plotter_id = s.doc().document.job.plotter_id.clone();
        let plotter = s.profiles.plotter(&plotter_id).map_err(profile_error)?;
        let speed = speed
            .map(|v| {
                v.map(|v| check_range("speed", v, plotter.speed_range))
                    .transpose()
            })
            .transpose()?;
        let force = force
            .map(|v| {
                v.map(|v| check_range("force", v, plotter.force_range))
                    .transpose()
            })
            .transpose()?;
        let [lo, hi] = plotter.passes_range;
        if let Some(Some(n)) = passes
            && !(lo.max(1)..=hi).contains(&n)
        {
            return Err(CommandError::InvalidParams(format!(
                "passes {n} is outside the plotter's range {} to {hi}",
                lo.max(1)
            )));
        }
        Ok(Self {
            speed,
            force,
            passes,
        })
    }

    pub(crate) fn apply(&self, step: &mut Step) {
        if let Some(v) = self.speed {
            step.speed = v;
        }
        if let Some(v) = self.force {
            step.force = v;
        }
        if let Some(v) = self.passes {
            step.passes = v;
        }
    }
}

fn run_set_overrides(
    s: &mut Session,
    p: OverridesParams,
    _: Origin,
) -> Result<Value, CommandError> {
    let overrides = Overrides::checked(s, p.speed, p.force, p.passes)?;
    let id = target_step(s, p.step)?;
    let step = step_mut(s, id)?;
    if p.clear {
        step.speed = None;
        step.force = None;
        step.passes = None;
    }
    overrides.apply(step);
    Ok(json!({ "speed": step.speed, "force": step.force, "passes": step.passes }))
}

command!(
    JobSetOverrides,
    id: "job.set_overrides",
    title: "Set cut overrides",
    mutates: true,
    params: OverridesParams,
    run: run_set_overrides,
    description: "Overrides the material's speed, force or passes for a step of the active document: step (an id from steps.list), default the active step. Values are checked against the plotter's speed_range, force_range and passes_range (Cameo 2: speed 1-10, force 1-33, passes 1-20). Fields you leave out stay as they are; a field set to null removes that override, so the material value applies again; clear: true first removes all overrides. Returns {speed, force, passes}, where null means the material value.",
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
