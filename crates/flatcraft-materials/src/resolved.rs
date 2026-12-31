//! What a job step cuts with (spec Part 4, "What a job uses"): the material's
//! facts plus speed, force, passes and depth, and where those came from. The
//! session puts it together; this module holds the parts that need no app
//! state: the pools of a material with their worked weight, the start pool,
//! and the suggestion with the type and product hierarchy.

use std::collections::BTreeSet;

use jiff::Timestamp;
use serde::Serialize;

use crate::facts::{CornerModeSpec, CutIntent, MatTack, MaterialGroup};
use crate::fit::{Posterior, Prior, product_prior, start_in_key, starts_prior};
use crate::layers::{Kind, MaterialRef, Materials};
use crate::mapping::Mapping;
use crate::model::{MachineFile, Start};
use crate::observe::{ObsContext, PoolKey, observations, observations_without};
use crate::record::{CutResult, OwnRecord};
use crate::suggest::{SuggestInput, Suggestion, suggest};

/// Where the speed, force and passes of a [`MaterialProfile`] come from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ValueSource {
    /// The person's own values that worked ("Your setting").
    Setting,
    /// FlatCraft's suggestion from the fit.
    Suggestion,
    /// The step sets them by hand.
    Override,
    /// The plotter has no material machine (an export): the start value or
    /// the plotter's lowest values, no grams.
    NoMachine,
    /// Nothing is known yet: the plotter's lowest values.
    NoData,
}

impl ValueSource {
    /// The word after the values on the start check and the Job card.
    pub fn word(self) -> &'static str {
        match self {
            ValueSource::Setting => "your setting",
            ValueSource::Suggestion => "suggestion",
            ValueSource::Override => "set by hand",
            ValueSource::NoMachine | ValueSource::NoData => "",
        }
    }
}

/// What a job step cuts with. Step overrides are not in it: the job applies
/// them on top.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct MaterialProfile {
    /// The material id that was used (after links and fallbacks).
    pub id: String,
    /// The name for people ("ORACAL 651 (EU)").
    pub name: String,
    pub type_id: String,
    pub group: MaterialGroup,
    pub speed: u8,
    pub force: u8,
    pub passes: u32,
    pub blade_depth: Option<u8>,
    pub source: ValueSource,
    pub reverse_alternate_passes: bool,
    pub overcut_mm: f64,
    pub track_enhancing: bool,
    pub corner_mode: CornerModeSpec,
    pub backing: bool,
    pub cut_from_back: bool,
    pub mat_tack: MatTack,
    pub cut_intent: CutIntent,
    pub tips: String,
    /// The person's notes on this material.
    pub notes: String,
    /// The suggestion wants more (or less) than the machine can do: the
    /// sentence for the person.
    pub clip: Option<String>,
    /// One quiet line for the Job card: the material was not found, the
    /// step's pool has no cuts, or there is no data yet.
    pub note: Option<String>,
    /// The blade it was resolved for has no cap to turn, so a cap setting
    /// of a step counts for nothing with it.
    #[serde(skip)]
    pub no_cap: bool,
}

/// The values part of a [`MaterialProfile`].
#[derive(Debug, Clone, PartialEq)]
pub struct Values {
    pub speed: u8,
    pub force: u8,
    pub passes: u32,
    pub blade_depth: Option<u8>,
    pub source: ValueSource,
    pub clip: Option<String>,
    pub note: Option<String>,
}

/// The plotter's own ranges: values are always clipped to them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ranges {
    pub speed: [u8; 2],
    pub force: [u8; 2],
    pub passes: [u32; 2],
}

impl MaterialProfile {
    /// The facts of `material` with `values`, clipped to `ranges`.
    pub fn new(
        materials: &Materials,
        material: &MaterialRef,
        values: Values,
        ranges: Ranges,
    ) -> Self {
        let f = &material.facts;
        let clamp_u8 = |v: u8, r: [u8; 2]| v.clamp(r[0], r[1].max(r[0]));
        let passes = values
            .passes
            .clamp(ranges.passes[0], ranges.passes[1].max(ranges.passes[0]));
        // A value outside the plotter's range is clipped, and the person is
        // told so (clip and warn). A suggestion's own clip already says why
        // its force is at the edge.
        let force_said = values.clip.is_some();
        let lines: Vec<String> = values
            .clip
            .into_iter()
            .chain(
                [
                    (
                        "speed",
                        u32::from(values.speed),
                        u32::from(clamp_u8(values.speed, ranges.speed)),
                    ),
                    (
                        "force",
                        u32::from(values.force),
                        u32::from(clamp_u8(values.force, ranges.force)),
                    ),
                    ("passes", values.passes, passes),
                ]
                .into_iter()
                .filter(|(what, v, c)| v != c && !(force_said && *what == "force"))
                .map(|(what, v, c)| clip_line(what, v, c)),
            )
            .collect();
        let clip = (!lines.is_empty()).then(|| lines.join(" "));
        MaterialProfile {
            no_cap: false,
            id: material.id.clone(),
            name: material.display_name(),
            type_id: material.type_id.clone(),
            group: material.group,
            speed: clamp_u8(values.speed, ranges.speed),
            force: clamp_u8(values.force, ranges.force),
            passes,
            blade_depth: values.blade_depth,
            source: values.source,
            reverse_alternate_passes: f.reverse_alternate_passes,
            overcut_mm: f.overcut_mm,
            track_enhancing: f.track_enhancing,
            corner_mode: f.corner_mode,
            backing: f.backing,
            cut_from_back: f.cut_from_back,
            mat_tack: f.mat_tack,
            cut_intent: f.cut_intent,
            tips: f.tips.clone(),
            notes: materials
                .own
                .notes
                .get(&material.id)
                .cloned()
                .unwrap_or_default(),
            clip,
            note: values.note,
        }
    }
}

/// The sentence for a value `wants` that the plotter cannot take: it cuts
/// at `gets` instead.
pub fn clip_line(what: &str, wants: u32, gets: u32) -> String {
    let way = if wants > gets { "more" } else { "less" };
    format!("This wants {what} {wants}, {way} than this plotter takes: it cuts at {what} {gets}.")
}

/// The text of a Job card line when there is no data at all, and why a send
/// of such a step is refused. It names what works: a test cut would be
/// refused with this text, too.
pub const NO_DATA: &str = "No data yet for this material. Cut a force ladder to find its force, or type a force for the step.";

/// Everything a fit on one of the person's machines reads.
pub struct FitInput<'a> {
    pub materials: &'a Materials,
    /// The own records of the cut log.
    pub own: &'a [OwnRecord],
    /// The person's machine (`MachineId`), or empty when there is none: then
    /// no own cut weighs 1.0.
    pub machine_id: &'a str,
    /// The material machine (model) of the plotter.
    pub machine: &'a MachineFile,
    /// The blades whose cap settings hold for the blade of the fit too, see
    /// [`start_of`].
    pub same_caps: &'a [String],
    pub now: Timestamp,
}

impl FitInput<'_> {
    fn ctx(&self) -> ObsContext<'_> {
        ObsContext {
            materials: self.materials,
            own: self.own,
            hidden: &self.materials.own.hidden,
            this_machine_id: self.machine_id,
            this_model: &self.machine.id,
            now: self.now,
        }
    }
}

/// Every pool on `blade` with `intent` that has rated cuts in the cut log or
/// the reports, with the weight of its worked cuts of `material`.
pub fn pool_weights(
    input: &FitInput,
    material: &MaterialRef,
    blade: &str,
    intent: CutIntent,
) -> Vec<(PoolKey, f64)> {
    let mut keys: BTreeSet<PoolKey> = BTreeSet::new();
    let records = input.own.iter().map(|r| &r.record).chain(
        input
            .materials
            .read_only
            .iter()
            .flat_map(|d| d.reports.iter().map(|r| &r.record)),
    );
    for r in records {
        if r.blade != blade || r.cut_intent != intent {
            continue;
        }
        for c in &r.cut {
            keys.insert(PoolKey {
                blade: r.blade.clone(),
                depth: r.blade_depth,
                passes: c.passes,
                intent,
            });
        }
    }
    let ctx = input.ctx();
    keys.into_iter()
        .map(|k| {
            let pool = observations(&ctx, material, &k);
            let w = pool
                .comparable
                .iter()
                .filter(|o| !o.hidden && o.result == CutResult::Worked)
                .map(|o| o.weight)
                .sum();
            (k, w)
        })
        .collect()
}

/// The start values of `material` for a fit on `machine` with `blade`
/// ([`Materials::starts_on`]). When it has none there for this blade, its
/// first one there counts, made for another blade: as written, but without
/// the cap setting, which says nothing about this blade unless the other one
/// is one of `same_caps`.
fn starts_with(
    materials: &Materials,
    material: &MaterialRef,
    machine: &MachineFile,
    blade: &str,
    same_caps: &[String],
) -> Vec<Start> {
    let there = materials.starts_on(machine, &material.start);
    if there.iter().any(|s| s.blade == blade) {
        return there;
    }
    let other = there.into_iter().next();
    let other = other.map(|other| Start {
        blade: blade.to_string(),
        blade_depth: (other.blade_depth).filter(|_| same_caps.contains(&other.blade)),
        ..other
    });
    other.into_iter().collect()
}

/// True when `material` has start values on `machine`, but none for `blade`.
pub fn start_is_of_another_blade(
    materials: &Materials,
    material: &MaterialRef,
    machine: &MachineFile,
    blade: &str,
) -> bool {
    let there = materials.starts_on(machine, &material.start);
    !there.is_empty() && there.iter().all(|s| s.blade != blade)
}

/// The material's start value on `machine` with `blade`, else the one it has
/// there for another blade (see [`start_is_of_another_blade`]).
/// Its cap setting is there when `same_caps` has that other blade.
pub fn start_of(
    materials: &Materials,
    material: &MaterialRef,
    machine: &MachineFile,
    blade: &str,
    same_caps: &[String],
) -> Option<Start> {
    starts_with(materials, material, machine, blade, same_caps)
        .into_iter()
        .find(|s| s.blade == blade)
}

/// The pool of [`start_of`].
pub fn start_key(
    materials: &Materials,
    material: &MaterialRef,
    machine: &MachineFile,
    blade: &str,
    same_caps: &[String],
    intent: CutIntent,
) -> Option<PoolKey> {
    let s = start_of(materials, material, machine, blade, same_caps)?;
    Some(PoolKey {
        blade: s.blade.clone(),
        depth: s.blade_depth,
        passes: s.passes,
        intent,
    })
}

/// How far the parent chain is followed (the `based_on` chain plus the type).
const MAX_PARENTS: usize = 10;

/// The parent a material borrows from: the product it is based on, else
/// its type. A type has none.
fn parent_of(materials: &Materials, material: &MaterialRef) -> Option<MaterialRef> {
    if material.kind == Kind::Type {
        return None;
    }
    material
        .parent
        .as_deref()
        .and_then(|p| materials.material_ref(p))
        .filter(|p| p.id != material.id)
        .or_else(|| materials.material_ref(&material.type_id))
}

fn prior_at(
    input: &FitInput,
    material: &MaterialRef,
    key: &PoolKey,
    exclude: &[&str],
    depth: usize,
) -> Prior {
    let mut normals = Vec::new();
    if material.start_own {
        normals.extend(starts_prior(
            input.materials,
            starts_with(
                input.materials,
                material,
                input.machine,
                &key.blade,
                input.same_caps,
            )
            .iter()
            .filter(|s| start_in_key(s, key)),
        ));
    }
    if depth < MAX_PARENTS
        && let Some(parent) = parent_of(input.materials, material)
    {
        // The parent's fit leaves this material and everything below it out,
        // so no cut counts twice.
        let mut without = exclude.to_vec();
        without.push(&material.id);
        if let Some(fit) = fit_at(input, &parent, key, &without, depth + 1) {
            normals.push(product_prior(&fit));
        }
    }
    Prior { normals }
}

fn fit_at(
    input: &FitInput,
    material: &MaterialRef,
    key: &PoolKey,
    exclude: &[&str],
    depth: usize,
) -> Option<Posterior> {
    let prior = prior_at(input, material, key, exclude, depth);
    let pool = observations_without(&input.ctx(), material, key, exclude);
    let rated = pool
        .comparable
        .iter()
        .any(|o| !o.hidden && o.weight > 0.0 && o.result != CutResult::Other);
    // A material with nothing in this pool lends nothing: a flat fit would
    // make up a suggestion from no data.
    if !rated && prior.normals.is_empty() {
        return None;
    }
    Some(Posterior::compute(&pool.comparable, &prior))
}

/// The prior of `material` in the pool `key` (spec Part 3, Priors and
/// borrowing): its own start values, times its parent's fit (the product it
/// is based on, else its type) without the cuts of `material` and of
/// `exclude`, widened by tau. The parent's fit is made the same way.
pub fn hierarchy_prior(
    input: &FitInput,
    material: &MaterialRef,
    key: &PoolKey,
    exclude: &[&str],
) -> Prior {
    prior_at(input, material, key, exclude, 0)
}

/// The fit of `material` in the pool `key` with [`hierarchy_prior`],
/// without the cuts of `exclude`; `None` when nothing is known.
pub fn hierarchy_fit(
    input: &FitInput,
    material: &MaterialRef,
    key: &PoolKey,
    exclude: &[&str],
) -> Option<Posterior> {
    fit_at(input, material, key, exclude, 0)
}

fn suggest_with(
    input: &FitInput,
    material: &MaterialRef,
    key: &PoolKey,
    prior: &Prior,
    start: Option<&Start>,
) -> Option<Suggestion> {
    let pool = observations(&input.ctx(), material, key);
    let force = input
        .machine
        .force
        .as_ref()
        .and_then(|a| Mapping::force(a).ok());
    let speed = input
        .machine
        .speed
        .as_ref()
        .and_then(|a| Mapping::speed(a).ok());
    suggest(&SuggestInput {
        pool: &pool,
        prior,
        start,
        force: force.as_ref(),
        speed: speed.as_ref(),
        key,
        model: &input.machine.id,
        machine_name: input.machine.short_name(),
    })
}

/// The suggestion for `material` in the pool `key` on the input's machine,
/// with the hierarchy of Part 3 ([`hierarchy_prior`]). `None` is "No data
/// yet".
pub fn suggestion_for(
    input: &FitInput,
    material: &MaterialRef,
    key: &PoolKey,
) -> Option<Suggestion> {
    let prior = hierarchy_prior(input, material, key, &[]);
    let starts = starts_with(
        input.materials,
        material,
        input.machine,
        &key.blade,
        input.same_caps,
    );
    let start = starts.iter().find(|s| start_in_key(s, key));
    suggest_with(input, material, key, &prior, start)
}

/// The suggestion in the pool `key` when that pool knows nothing: the start
/// value `start` of another pool, as written, with the depth and passes of
/// `key`.
pub fn suggestion_from_start(
    input: &FitInput,
    material: &MaterialRef,
    key: &PoolKey,
    start: &Start,
) -> Option<Suggestion> {
    let prior = Prior {
        normals: starts_prior(input.materials, [start]).into_iter().collect(),
    };
    suggest_with(input, material, key, &prior, Some(start))
}

/// Two quiet lines as one, in order; empty ones left out.
pub fn join_notes(a: Option<String>, b: Option<String>) -> Option<String> {
    match (a, b) {
        (Some(a), Some(b)) => Some(format!("{a} {b}")),
        (a, b) => a.or(b),
    }
}
