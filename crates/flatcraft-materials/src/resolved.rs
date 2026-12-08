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
use crate::model::MachineFile;
use crate::observe::{ObsContext, PoolKey, observations, observations_except};
use crate::record::{CutResult, OwnRecord};
use crate::suggest::{SuggestInput, Suggestion, suggest};

/// Where the speed, force and passes of a [`MaterialProfile`] come from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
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
    pub min_radius_mm: Option<f64>,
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
        MaterialProfile {
            id: material.id.clone(),
            name: material.display_name(),
            type_id: material.type_id.clone(),
            group: material.group,
            speed: clamp_u8(values.speed, ranges.speed),
            force: clamp_u8(values.force, ranges.force),
            passes: values
                .passes
                .clamp(ranges.passes[0], ranges.passes[1].max(ranges.passes[0])),
            blade_depth: values.blade_depth,
            source: values.source,
            reverse_alternate_passes: f.reverse_alternate_passes,
            overcut_mm: f.overcut_mm,
            track_enhancing: f.track_enhancing,
            corner_mode: f.corner_mode,
            min_radius_mm: f.min_radius_mm,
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
            clip: values.clip,
            note: values.note,
        }
    }
}

/// The text of a Job card line when there is no data at all.
pub const NO_DATA: &str = "No data yet. Every legend starts with a test cut.";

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

/// The pool of the material's start value on `machine` with `blade` (else
/// its first start value on that machine).
pub fn start_key(
    material: &MaterialRef,
    machine: &MachineFile,
    blade: &str,
    intent: CutIntent,
) -> Option<PoolKey> {
    let on_machine = || material.start.iter().filter(|s| s.machine == machine.id);
    let s = on_machine()
        .find(|s| s.blade == blade)
        .or_else(|| on_machine().next())?;
    Some(PoolKey {
        blade: s.blade.clone(),
        depth: s.blade_depth,
        passes: s.passes,
        intent,
    })
}

/// The suggestion for `material` in the pool `key` on the input's machine,
/// with the hierarchy of Part 3: a type uses its start values as the prior;
/// a product uses its type's fit without the product's cuts, widened, times
/// the product's own start values. `None` is "No data yet".
pub fn suggestion_for(
    input: &FitInput,
    material: &MaterialRef,
    key: &PoolKey,
) -> Option<Suggestion> {
    let ctx = input.ctx();
    let materials = input.materials;
    let mut normals = Vec::new();
    if material.start_own {
        normals.extend(starts_prior(
            materials,
            material.start.iter().filter(|s| start_in_key(s, key)),
        ));
    }
    if material.kind == Kind::Product
        && let Some(type_ref) = materials.material(&material.type_id)
    {
        let type_pool = observations_except(&ctx, &type_ref, key, Some(&material.id));
        let type_starts = starts_prior(
            materials,
            type_ref.start.iter().filter(|s| start_in_key(s, key)),
        );
        let rated = type_pool
            .comparable
            .iter()
            .any(|o| !o.hidden && o.weight > 0.0 && o.result != CutResult::Other);
        // A type with nothing in this pool lends nothing: a flat fit would
        // make up a suggestion from no data.
        if rated || type_starts.is_some() {
            let prior = Prior {
                normals: type_starts.into_iter().collect(),
            };
            let fit = Posterior::compute(&type_pool.comparable, &prior);
            normals.push(product_prior(&fit));
        }
    }
    let pool = observations(&ctx, material, key);
    let start = material
        .start
        .iter()
        .find(|s| s.machine == input.machine.id && start_in_key(s, key));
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
        prior: &Prior { normals },
        start,
        force: force.as_ref(),
        speed: speed.as_ref(),
        key,
        machine_name: input.machine.short_name(),
    })
}

/// Two quiet lines as one, in order; empty ones left out.
pub fn join_notes(a: Option<String>, b: Option<String>) -> Option<String> {
    match (a, b) {
        (Some(a), Some(b)) => Some(format!("{a} {b}")),
        (a, b) => a.or(b),
    }
}
