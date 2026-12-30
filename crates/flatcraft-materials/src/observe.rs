//! Observations: the rated cuts of one material, translated to grams, split
//! into the cuts that are comparable to a pool key and the others, and
//! weighted.

use std::collections::BTreeMap;

use jiff::Timestamp;
use serde::{Deserialize, Serialize};

use crate::facts::CutIntent;
use crate::layers::{Kind, MaterialRef, Materials};
use crate::mapping::Mapping;
use crate::own::Hidden;
use crate::record::{CutResult, OwnRecord, RecordCut, RecordOrigin, ResultRecord};
use crate::tuning::*;

/// What makes two cuts comparable apart from the material.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct PoolKey {
    pub blade: String,
    pub depth: Option<u8>,
    pub passes: u32,
    pub intent: CutIntent,
}

/// Where an observation comes from; the hidden points are named by it.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ObsSource {
    Own {
        record_id: String,
        cut_index: usize,
        machine_id: String,
    },
    Report {
        file_id: String,
        cut_index: usize,
        type_only: bool,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Observation {
    /// ln(grams).
    pub x: f64,
    pub speed_mm_s: Option<f64>,
    pub result: CutResult,
    pub weight: f64,
    /// How long ago an own cut was made, in days; 0 when nobody knows, and
    /// for a report.
    pub age_days: f64,
    pub own: bool,
    pub source: ObsSource,
    pub raw: RecordCut,
    /// The machine model id.
    pub machine: String,
    /// The force lies outside the anchors of the mapping.
    pub extrapolated: bool,
    /// The person left this point out: it stays in the list with weight 0.
    pub hidden: bool,
}

/// Everything the observations of a material are made from.
pub struct ObsContext<'a> {
    pub materials: &'a Materials,
    pub own: &'a [OwnRecord],
    pub hidden: &'a Hidden,
    pub this_machine_id: &'a str,
    /// The model id of the machine the fit is for.
    pub this_model: &'a str,
    pub now: Timestamp,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Pool {
    pub key: PoolKey,
    /// Cuts that match the key and the thickness: they go into the fit.
    pub comparable: Vec<Observation>,
    /// Cuts of the material that do not: drawn dimmed, listed apart.
    pub other: Vec<Observation>,
}

/// The weight of one observation before the caps.
pub fn weight(
    o: &ObsSource,
    same_machine_id: bool,
    same_model: bool,
    extrapolated: bool,
    age_days: f64,
) -> f64 {
    let mut w = match o {
        ObsSource::Own { .. } => {
            let base = if same_machine_id {
                W_OWN_SAME
            } else if same_model {
                W_OWN_OTHER_SAME_MODEL
            } else {
                W_OWN_OTHER_MODEL
            };
            let age = 0.5_f64.powf(age_days.max(0.0) / AGE_HALF_LIFE_DAYS);
            base * age.max(AGE_FLOOR)
        }
        ObsSource::Report { type_only, .. } => {
            let base = if same_model {
                W_REPORT_SAME_MODEL
            } else {
                W_REPORT_OTHER_MODEL
            };
            if *type_only { base * X_TYPE_ONLY } else { base }
        }
    };
    if extrapolated {
        w *= X_EXTRAPOLATED;
    }
    w
}

/// The two caps: one report weighs at most `REPORT_CAP` in the pool, then the
/// community total is at most `OWN_WINS_NUM / (1 + own total)`.
pub fn apply_caps(obs: &mut [Observation]) {
    let mut per_file: BTreeMap<String, f64> = BTreeMap::new();
    for o in obs.iter() {
        if let ObsSource::Report { file_id, .. } = &o.source {
            *per_file.entry(file_id.clone()).or_default() += o.weight;
        }
    }
    for o in obs.iter_mut() {
        if let ObsSource::Report { file_id, .. } = &o.source {
            let sum = per_file[file_id];
            if sum > REPORT_CAP {
                o.weight *= REPORT_CAP / sum;
            }
        }
    }
    let own_total: f64 = obs.iter().filter(|o| o.own).map(|o| o.weight).sum();
    let community: f64 = obs.iter().filter(|o| !o.own).map(|o| o.weight).sum();
    let cap = OWN_WINS_NUM / (1.0 + own_total);
    if community > cap {
        let scale = cap / community;
        for o in obs.iter_mut().filter(|o| !o.own) {
            o.weight *= scale;
        }
    }
}

/// The thickness and grammage of a material, as middles.
#[derive(Clone, Copy)]
struct Measures {
    thickness: Option<f64>,
    grammage: Option<f64>,
}

impl Measures {
    fn of(m: &MaterialRef) -> Measures {
        Measures {
            thickness: m.facts.thickness_um.map(|b| b.middle()),
            grammage: m.facts.grammage_gsm.map(|b| b.middle()),
        }
    }

    /// Within the factor of the reference: on thickness when both have it,
    /// else on grammage; in when there is nothing to compare.
    fn fits(&self, reference: &Measures) -> bool {
        let close = |a: f64, b: f64| a.max(b) / a.min(b) <= THICKNESS_FACTOR + 1e-9;
        match (self.thickness, reference.thickness) {
            (Some(a), Some(b)) => close(a, b),
            _ => match (self.grammage, reference.grammage) {
                (Some(a), Some(b)) => close(a, b),
                _ => true,
            },
        }
    }
}

type Maps = BTreeMap<String, Option<(Mapping, Option<Mapping>)>>;

struct Builder<'a> {
    ctx: &'a ObsContext<'a>,
    maps: Maps,
}

impl Builder<'_> {
    fn maps_for(&mut self, model: &str) -> Option<&(Mapping, Option<Mapping>)> {
        let materials = self.ctx.materials;
        self.maps
            .entry(model.to_string())
            .or_insert_with(|| {
                let m = materials.machine(model)?;
                let force = Mapping::force(m.force.as_ref()?).ok()?;
                let speed = m.speed.as_ref().and_then(|a| Mapping::speed(a).ok());
                Some((force, speed))
            })
            .as_ref()
    }

    /// The observation of one cut, or none for a cut that never enters.
    fn make(
        &mut self,
        record: &ResultRecord,
        index: usize,
        source: ObsSource,
        same_machine_id: bool,
        age_days: f64,
        hidden: bool,
    ) -> Option<Observation> {
        let cut = record.cut.get(index)?;
        if cut.result == CutResult::Other || record.machine.is_empty() {
            return None;
        }
        let (force, speed) = self.maps_for(&record.machine)?;
        let t = force.forward(f64::from(cut.force));
        let speed_mm_s = speed
            .as_ref()
            .map(|m| m.forward(f64::from(cut.speed)).value);
        let own = matches!(source, ObsSource::Own { .. });
        let same_model = record.machine == self.ctx.this_model;
        let w = if hidden {
            0.0
        } else {
            weight(
                &source,
                same_machine_id,
                same_model,
                t.extrapolated,
                age_days,
            )
        };
        Some(Observation {
            x: t.value.ln(),
            speed_mm_s,
            result: cut.result,
            weight: w,
            age_days,
            own,
            source,
            raw: cut.clone(),
            machine: record.machine.clone(),
            extrapolated: t.extrapolated,
            hidden,
        })
    }
}

/// When the cut of `rec` was made: for a result the person added, the
/// first day of the month they gave; else when FlatCraft wrote it.
fn cut_at(rec: &OwnRecord) -> Option<Timestamp> {
    match rec.record.origin {
        RecordOrigin::Added => format!("{}-01T00:00:00Z", rec.record.date).parse().ok(),
        _ => rec.local.at.parse().ok(),
    }
}

fn matches_key(record: &ResultRecord, cut: &RecordCut, key: &PoolKey) -> bool {
    record.blade == key.blade
        && record.blade_depth == key.depth
        && cut.passes == key.passes
        && record.cut_intent == key.intent
}

/// The rated cuts of `material` (a product, or a type with all its products
/// and the type-only reports), split by `key`.
pub fn observations(ctx: &ObsContext, material: &MaterialRef, key: &PoolKey) -> Pool {
    observations_except(ctx, material, key, None)
}

/// As [`observations`], but without the cuts of `exclude_product` (own cuts
/// count for their canonical id). They are left out before the caps.
pub fn observations_except(
    ctx: &ObsContext,
    material: &MaterialRef,
    key: &PoolKey,
    exclude_product: Option<&str>,
) -> Pool {
    let exclude: Vec<&str> = exclude_product.into_iter().collect();
    observations_without(ctx, material, key, &exclude)
}

/// As [`observations`], but without the cuts of every material in
/// `exclude` (own cuts count for their canonical id). They are left out
/// before the caps.
pub fn observations_without(
    ctx: &ObsContext,
    material: &MaterialRef,
    key: &PoolKey,
    exclude: &[&str],
) -> Pool {
    let reference = Measures::of(material);
    let has_reference = reference.thickness.is_some() || reference.grammage.is_some();
    let is_type = material.kind == Kind::Type;
    let mut b = Builder {
        ctx,
        maps: Maps::new(),
    };
    let mut comparable = Vec::new();
    let mut other = Vec::new();
    let mut put = |o: Observation, keyed: bool, measures: Option<Measures>| {
        let thick_ok = !has_reference || measures.is_none_or(|m| m.fits(&reference));
        if keyed && thick_ok {
            comparable.push(o);
        } else {
            other.push(o);
        }
    };

    // A cut written twice (the result and the setting made from it) counts
    // once: from the record the other one names, while that one is there.
    let ids: std::collections::HashSet<&str> =
        ctx.own.iter().map(|r| r.local.id.as_str()).collect();
    for rec in ctx.own {
        if rec
            .local
            .same_cut_as
            .as_deref()
            .is_some_and(|id| ids.contains(id))
        {
            continue;
        }
        let picked = ctx.materials.canonical(&rec.local.material);
        if exclude.contains(&picked) {
            continue;
        }
        let cut_material = ctx
            .materials
            .material_ref(picked)
            .or_else(|| ctx.materials.material_ref(&rec.record.type_id));
        let belongs = if is_type {
            cut_material
                .as_ref()
                .is_some_and(|m| m.type_id == material.id)
                || rec.record.type_id == material.id
        } else {
            picked == material.id
        };
        if !belongs {
            continue;
        }
        let measures = cut_material.as_ref().map(Measures::of);
        let at = cut_at(rec);
        let age_days = at.map_or(0.0, |t| {
            (ctx.now.as_second() - t.as_second()) as f64 / 86_400.0
        });
        for (i, cut) in rec.record.cut.iter().enumerate() {
            let hidden = ctx.hidden.own.contains(&(rec.local.id.clone(), i));
            let source = ObsSource::Own {
                record_id: rec.local.id.clone(),
                cut_index: i,
                machine_id: rec.local.machine_id.clone(),
            };
            let same_id = rec.local.machine_id == ctx.this_machine_id;
            if let Some(o) = b.make(&rec.record, i, source, same_id, age_days, hidden) {
                put(o, matches_key(&rec.record, cut, key), measures);
            }
        }
    }

    for db in &ctx.materials.read_only {
        for r in &db.reports {
            let belongs = if is_type {
                r.record.type_id == material.id
            } else {
                r.product.as_deref() == Some(material.id.as_str())
            };
            if !belongs || r.product.as_deref().is_some_and(|p| exclude.contains(&p)) {
                continue;
            }
            let cut_material = match &r.product {
                Some(p) => ctx.materials.material_ref(p),
                None => ctx.materials.material_ref(&r.record.type_id),
            };
            let measures = cut_material.as_ref().map(Measures::of);
            for (i, cut) in r.record.cut.iter().enumerate() {
                let hidden = ctx.hidden.reports.contains(&(r.file_id.clone(), i));
                let source = ObsSource::Report {
                    file_id: r.file_id.clone(),
                    cut_index: i,
                    type_only: r.type_only,
                };
                if let Some(o) = b.make(&r.record, i, source, false, 0.0, hidden) {
                    put(o, matches_key(&r.record, cut, key), measures);
                }
            }
        }
    }

    apply_caps(&mut comparable);
    Pool {
        key: key.clone(),
        comparable,
        other,
    }
}
