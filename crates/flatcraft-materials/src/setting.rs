//! "Your setting" (spec Part 4) and the pool a job step uses (Part 3, Which
//! pool). The person's own worked values win over anything in the database
//! until one of their own cuts with them fails (R1).

use jiff::Timestamp;
use serde::Serialize;

use crate::facts::CutIntent;
use crate::layers::Materials;
use crate::observe::PoolKey;
use crate::record::{CutResult, OwnRecord, RecordCut, RecordOrigin};

/// What "Your setting" is looked up for.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SettingQuery<'a> {
    /// The material id; own cuts count for their canonical id.
    pub material: &'a str,
    pub machine_id: &'a str,
    /// The blade in the machine now: a setting made with another blade is
    /// not this blade's setting.
    pub blade: &'a str,
    /// The step's `blade_setting`, when it sets one.
    pub step_depth: Option<u8>,
    /// The step's passes, when it sets them.
    pub step_passes: Option<u32>,
}

/// The person's own values that worked, raw.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Setting {
    pub speed: u8,
    pub force: u8,
    pub passes: u32,
    pub blade_depth: Option<u8>,
    /// The own record it came from.
    pub record_id: String,
    /// The exact time of that record.
    pub at: String,
    /// The month of that record, "YYYY-MM".
    pub month: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SettingState {
    Active(Setting),
    /// A newer own cut with the same values failed. The reason is shown until
    /// the next own record for this material and machine. `pool` is the
    /// ended setting's pool (blade, depth, passes, intent): the blade is still
    /// set there, so the suggestion stays in it.
    Ended {
        reason: String,
        pool: PoolKey,
    },
    None,
}

/// Newest first is decided by the parsed time; a time that does not parse
/// counts as the oldest. Equal times keep the cut log order.
fn time(r: &OwnRecord) -> Option<Timestamp> {
    r.local.at.parse::<Timestamp>().ok()
}

/// `a` (at index `ia`) is newer than `b` (at index `ib`).
fn newer(a: &OwnRecord, ia: usize, b: &OwnRecord, ib: usize) -> bool {
    (time(a), ia) > (time(b), ib)
}

fn worked_cut<'r>(r: &'r OwnRecord, q: &SettingQuery) -> Option<&'r RecordCut> {
    if q.step_depth.is_some() && r.record.blade_depth != q.step_depth {
        return None;
    }
    r.record
        .cut
        .iter()
        .rev()
        .find(|c| c.result == CutResult::Worked && q.step_passes.is_none_or(|p| c.passes == p))
}

/// The id own cuts count for; without the layers (types) the id itself.
fn canonical<'a>(materials: Option<&'a Materials>, id: &'a str) -> &'a str {
    materials.map_or(id, |m| m.canonical(id))
}

fn setting_with(
    materials: Option<&Materials>,
    records: &[OwnRecord],
    q: &SettingQuery,
) -> SettingState {
    let material = canonical(materials, q.material);
    let ours = |r: &OwnRecord| {
        r.local.machine_id == q.machine_id && canonical(materials, &r.local.material) == material
    };
    // Only a setting made with the blade in the machine now counts.
    let this_blade = |r: &OwnRecord| r.record.blade == q.blade;

    // The newest record from a send or "Save as my setting" with a worked cut.
    let mut best: Option<(usize, &OwnRecord, &RecordCut)> = None;
    for (i, r) in records.iter().enumerate() {
        if !ours(r)
            || !this_blade(r)
            || !matches!(r.record.origin, RecordOrigin::Send | RecordOrigin::Saved)
        {
            continue;
        }
        let Some(cut) = worked_cut(r, q) else {
            continue;
        };
        if best.is_none_or(|(bi, b, _)| newer(r, i, b, bi)) {
            best = Some((i, r, cut));
        }
    }
    let Some((si, rec, cut)) = best else {
        return SettingState::None;
    };
    let setting = Setting {
        speed: cut.speed,
        force: cut.force,
        passes: cut.passes,
        blade_depth: rec.record.blade_depth,
        record_id: rec.local.id.clone(),
        at: rec.local.at.clone(),
        month: rec.record.date.clone(),
    };

    // A newer send in the same pool (blade, depth, intent) with the same speed
    // and passes that failed ends it; the newest such failure gives the reason.
    let mut failure: Option<(usize, &OwnRecord, String)> = None;
    for (i, r) in records.iter().enumerate() {
        if i == si
            || !ours(r)
            || r.record.origin != RecordOrigin::Send
            || r.record.blade != rec.record.blade
            || r.record.blade_depth != setting.blade_depth
            || r.record.cut_intent != rec.record.cut_intent
            || !newer(r, i, rec, si)
        {
            continue;
        }
        let failed = r.record.cut.iter().rev().find_map(|c| {
            if c.speed != setting.speed || c.passes != setting.passes {
                return None;
            }
            match c.result {
                CutResult::TooShallow if c.force >= setting.force => {
                    Some(format!("Force {} was too shallow last time", c.force))
                }
                CutResult::TooDeep if c.force <= setting.force => {
                    Some(format!("Force {} was too deep last time", c.force))
                }
                _ => None,
            }
        });
        if let Some(why) = failed
            && failure
                .as_ref()
                .is_none_or(|(fi, f, _)| newer(r, i, f, *fi))
        {
            failure = Some((i, r, why));
        }
    }
    let Some((fi, frec, why)) = failure else {
        return SettingState::Active(setting);
    };
    // The reason stays only until the next own record here.
    let later = records
        .iter()
        .enumerate()
        .any(|(i, r)| i != fi && ours(r) && newer(r, i, frec, fi));
    if later {
        SettingState::None
    } else {
        SettingState::Ended {
            reason: format!("{why}, so FlatCraft suggests a new value."),
            pool: PoolKey {
                blade: rec.record.blade.clone(),
                depth: setting.blade_depth,
                passes: setting.passes,
                intent: rec.record.cut_intent,
            },
        }
    }
}

/// "Your setting" for one material on one of the person's machines: the
/// newest own record from a send or "Save as my setting" with a worked cut
/// and the blade in the machine now, in any pool unless the step sets its
/// depth or passes. Ladders and added
/// results never make and never end it. A newer send with the same blade,
/// depth, intent, speed and passes that was too shallow at the setting's force or above, or
/// too deep at it or below, ends it, with no fall back to an older one.
pub fn your_setting(
    materials: &Materials,
    records: &[OwnRecord],
    q: &SettingQuery,
) -> SettingState {
    setting_with(Some(materials), records, q)
}

/// The hover card line when a product has no setting but its type has one.
pub fn type_setting_hint(
    records: &[OwnRecord],
    type_id: &str,
    type_name: &str,
    machine_id: &str,
    blade: &str,
) -> Option<String> {
    let q = SettingQuery {
        material: type_id,
        machine_id,
        blade,
        step_depth: None,
        step_passes: None,
    };
    // Types are never linked, so their ids are already canonical.
    match setting_with(None, records, &q) {
        SettingState::Active(s) => Some(format!(
            "You have a setting for {type_name}: speed {}, force {}.",
            s.speed, s.force
        )),
        _ => None,
    }
}

/// The pool key of a job step. The step's own depth and passes win; then
/// "Your setting", or the pool of a setting that just ended; then the pool with the most worked weight on this blade
/// (ties: fewer passes, then lower depth, no depth first); with no cuts, the
/// start value's pool. With no start either: the step's values, no depth and
/// one pass.
pub fn choose_pool(
    q: &SettingQuery,
    setting: &SettingState,
    pools: &[(PoolKey, f64)],
    start_key: Option<&PoolKey>,
    blade: &str,
    intent: CutIntent,
) -> PoolKey {
    let key = |depth: Option<u8>, passes: u32| PoolKey {
        blade: blade.to_string(),
        depth: q.step_depth.or(depth),
        passes: q.step_passes.unwrap_or(passes),
        intent,
    };
    match setting {
        SettingState::Active(s) => return key(s.blade_depth, s.passes),
        // The blade is still at the ended setting's depth: stay in its pool,
        // unless the blade or the intent in use is another one now.
        SettingState::Ended { pool, .. } if pool.blade == blade && pool.intent == intent => {
            return key(pool.depth, pool.passes);
        }
        _ => {}
    }
    let fits = |k: &PoolKey| {
        k.blade == blade
            && k.intent == intent
            && q.step_depth.is_none_or(|d| k.depth == Some(d))
            && q.step_passes.is_none_or(|p| k.passes == p)
    };
    let mut best: Option<(&PoolKey, f64)> = None;
    for (k, w) in pools {
        if !fits(k) || *w <= 0.0 {
            continue;
        }
        let better = match best {
            None => true,
            Some((bk, bw)) => {
                if (*w - bw).abs() > 1e-9 {
                    *w > bw
                } else {
                    (k.passes, k.depth) < (bk.passes, bk.depth)
                }
            }
        };
        if better {
            best = Some((k, *w));
        }
    }
    match (best, start_key) {
        (Some((k, _)), _) | (None, Some(k)) => key(k.depth, k.passes),
        (None, None) => key(None, 1),
    }
}

fn describe(k: &PoolKey, depth_differs: bool) -> String {
    if depth_differs && let Some(d) = k.depth {
        format!("blade {d}")
    } else if k.passes == 1 {
        "1 pass".to_string()
    } else {
        format!("{} passes", k.passes)
    }
}

/// The line on the Job card when the step's pool (`step_key`) has no cuts
/// and the values shown are that pool's own first guess, worked out from
/// the material's start value, whose pool is `start`. `start` only picks
/// what to name: the blade when the depths differ, else the passes.
/// A pool without a blade setting is named as one ("without a blade
/// setting"), never as an automatic blade.
pub fn other_pool_note(step_key: &PoolKey, start: &PoolKey) -> String {
    let depth_differs = step_key.depth != start.depth;
    if depth_differs && step_key.depth.is_none() {
        return "No cuts without a blade setting yet. This is FlatCraft's first guess without one."
            .to_string();
    }
    let what = describe(step_key, depth_differs);
    format!("No cuts with {what} yet. This is FlatCraft's first guess for {what}.")
}
