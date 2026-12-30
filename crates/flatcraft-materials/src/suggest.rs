//! The suggestion (spec Part 3): the force most likely to work, leaning
//! shallow, its working range, the speed, the confidence word and the count.

use serde::Serialize;

use crate::fit::{FREE_STEP, NormalPair, Posterior, Prior, result_rank};
use crate::mapping::{Clip, Mapping};
use crate::model::Start;
use crate::observe::{Observation, Pool, PoolKey};
use crate::record::CutResult;
use crate::tuning::*;

/// How much the suggestion stands on, as a word.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Confidence {
    StartingGuess,
    AFewCuts,
    WellTested,
    DialledIn,
}

impl Confidence {
    pub fn word(self) -> &'static str {
        match self {
            Confidence::StartingGuess => "Starting guess",
            Confidence::AFewCuts => "A few cuts",
            Confidence::WellTested => "Well tested",
            Confidence::DialledIn => "Dialled in",
        }
    }
}

/// Why there is no working range.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum NoRange {
    /// Some of the rated cuts contradict each other.
    CutsDisagree,
    /// The rated cuts say too little.
    TooFewCuts,
}

/// The cuts of the pool: all that count, the person's own among them, and
/// the ones the person left out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Counts {
    pub total: usize,
    pub own: usize,
    pub hidden: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Suggestion {
    pub speed: u8,
    /// The force in machine units; 0 when the machine has no force mapping
    /// and there is no start value.
    pub force: u8,
    pub passes: u32,
    pub blade_depth: Option<u8>,
    /// The working range in machine units, both ends included, with every
    /// force that worked for the person. It is the suggestion alone while
    /// there is none (`no_range`).
    pub range: (u8, u8),
    /// Set while no force has an even chance of working and none worked for
    /// the person.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub no_range: Option<NoRange>,
    pub grams: f64,
    pub speed_mm_s: Option<f64>,
    pub confidence: Confidence,
    pub counts: Counts,
    pub clip: Option<Clip>,
    /// What the suggestion is based on, for its hover card.
    pub based_on: String,
    /// Set by the app while the blade has no cuts of its own: whose values
    /// these are.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// The range is wider than T.
    pub wide: bool,
    /// The posterior summary of the edges, for "Narrow it down".
    pub edges: NormalPair,
}

pub struct SuggestInput<'a> {
    pub pool: &'a Pool,
    pub prior: &'a Prior,
    /// The start value of this machine in this pool.
    pub start: Option<&'a Start>,
    pub force: Option<&'a Mapping>,
    pub speed: Option<&'a Mapping>,
    pub key: &'a PoolKey,
    /// The machine model the suggestion is for.
    pub model: &'a str,
    /// The machine's short name ("Cameo 2"), for the based-on line.
    pub machine_name: &'a str,
}

fn rated(o: &Observation) -> bool {
    !o.hidden && o.weight > 0.0 && o.result != CutResult::Other
}

/// Two places closer than this are the same force.
const SAME_X: f64 = 1e-9;

/// The two cannot both be true of one blade: of a higher force that did not
/// go through and a lower one that worked or went too deep, or of one that
/// worked and a lower one that went too deep.
fn contradict(a: &Observation, b: &Observation) -> bool {
    let (ra, rb) = (result_rank(a.result), result_rank(b.result));
    let (less, more) = if ra < rb { (a, b) } else { (b, a) };
    ra != rb && more.x <= less.x + SAME_X
}

/// What the person's own ratings leave of the forces of a machine, as places
/// in its list of forces, both ends included.
struct OwnBounds {
    /// Above the highest force that did not go through and below the lowest
    /// that went too deep: where the working range may lie.
    range: (usize, usize),
    /// From the lowest to the highest force that worked.
    worked: Option<(usize, usize)>,
}

impl OwnBounds {
    /// Where the suggestion may lie.
    fn force(&self) -> (usize, usize) {
        self.worked.unwrap_or(self.range)
    }
}

/// The ratings of `own`, the oldest record first, that set bounds at the
/// speed `speed`:
///
/// - for each result those at that speed, and those at every other speed
///   only when there is none (the fit takes no notice of the speed);
/// - of two that contradict each other the one at that speed, and of two at
///   the same force the later one;
/// - none of two others that contradict each other: the fit weighs them.
fn that_bind<'a>(own: &[&'a Observation], speed: u8) -> Vec<&'a Observation> {
    let at_speed = |o: &Observation| o.raw.speed == speed;
    let mut left: Vec<&Observation> = (own.iter())
        .filter(|o| {
            let same_side = |p: &&&Observation| p.result == o.result;
            at_speed(o) || !own.iter().filter(same_side).any(|p| at_speed(p))
        })
        .copied()
        .collect();
    // Later ones last; those of one day stay in the order of the log.
    left.sort_by(|a, b| b.age_days.total_cmp(&a.age_days));
    let without = |all: &[&'a Observation], loses: &dyn Fn(usize, usize) -> bool| {
        let beaten = |i: usize| (0..all.len()).any(|k| contradict(all[i], all[k]) && loses(i, k));
        let kept = (0..all.len()).filter(|i| !beaten(*i));
        kept.map(|i| all[i]).collect::<Vec<_>>()
    };
    let left = without(&left, &|i, k| !at_speed(left[i]) && at_speed(left[k]));
    let same = |i: usize, k: usize| (left[i].x - left[k].x).abs() <= SAME_X;
    let left = without(&left, &|i, k| same(i, k) && i < k);
    without(&left, &|_, _| true)
}

/// The bounds that `own` sets on the forces `xs` (ln grams, rising) at the
/// speed `speed`: below the lowest force rated too deep, above the highest
/// rated not through, and at what worked.
fn own_bounds(own: &[&Observation], speed: u8, xs: &[f64]) -> OwnBounds {
    let own = that_bind(own, speed);
    let last = xs.len() - 1;
    let of = |r: CutResult| own.iter().filter(move |o| o.result == r).map(|o| o.x);
    let lowest = |r| of(r).reduce(f64::min);
    let highest = |r| of(r).reduce(f64::max);
    // The end of the machine when no force is beyond.
    let above = |x: f64| xs.iter().position(|v| *v > x + SAME_X).unwrap_or(last);
    let below = |x: f64| xs.iter().rposition(|v| *v < x - SAME_X).unwrap_or(0);
    let lo = highest(CutResult::TooShallow).map_or(0, above);
    let hi = lowest(CutResult::TooDeep).map_or(last, below);
    let good = lowest(CutResult::Worked).zip(highest(CutResult::Worked));
    OwnBounds {
        // Two forces next to each other: one of the two.
        range: (lo.min(hi), hi.max(lo)),
        worked: good.map(|(a, b)| {
            let (a, b) = (above(a - 2.0 * SAME_X), below(b + 2.0 * SAME_X));
            (a.min(b), a.max(b))
        }),
    }
}

/// The lowest-cost candidate from `from` to `to`; ties go to the lower one.
fn argmin(post: &Posterior, xs: &[f64], (from, to): (usize, usize)) -> usize {
    let mut best = (from, f64::INFINITY);
    for (i, &x) in xs.iter().enumerate().take(to + 1).skip(from) {
        let c = post.cost(x);
        if c < best.1 - 1e-12 {
            best = (i, c);
        }
    }
    best.0
}

/// The connected run around `best` where the chance of working is high
/// enough; none when even `best` is below `RANGE_ABS` (the cuts disagree, or
/// say something far from what was expected).
fn walk(post: &Posterior, xs: &[f64], best: usize) -> Option<(usize, usize)> {
    let at = post.p_w(xs[best]);
    if at < RANGE_ABS {
        return None;
    }
    let floor = RANGE_ABS.max(RANGE_REL * at);
    let (mut a, mut b) = (best, best);
    while a > 0 && post.p_w(xs[a - 1]) >= floor {
        a -= 1;
    }
    while b + 1 < xs.len() && post.p_w(xs[b + 1]) >= floor {
        b += 1;
    }
    Some((a, b))
}

/// The value with half the weight at or below it.
fn weighted_median(mut v: Vec<(f64, f64)>) -> Option<f64> {
    v.retain(|(_, w)| *w > 0.0);
    v.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
    let total: f64 = v.iter().map(|p| p.1).sum();
    let mut sum = 0.0;
    for (x, w) in &v {
        sum += w;
        if sum >= total / 2.0 - 1e-12 {
            return Some(*x);
        }
    }
    None
}

fn join(parts: &[String]) -> String {
    match parts {
        [] => String::new(),
        [a] => a.clone(),
        [a, b] => format!("{a} and {b}"),
        [rest @ .., last] => format!("{}, and {last}", rest.join(", ")),
    }
}

fn based_on(counts: &Counts, machine: &str, start: Option<&Start>) -> String {
    let reports = counts.total - counts.own;
    let mut parts = Vec::new();
    if counts.own > 0 {
        parts.push(format!("{} of yours", counts.own));
    }
    if reports > 0 {
        parts.push(format!("{reports} from reports on {machine}"));
    }
    if start.is_some() {
        parts.push("the starting guess".to_string());
    }
    if counts.total == 0 {
        if let Some(from) = start.and_then(|s| s.worked_out_from.as_ref()) {
            return format!("Worked out from the {from}.");
        }
        return format!("From {}.", join(&parts));
    }
    let cuts = if counts.total == 1 { "cut" } else { "cuts" };
    format!("From {} {cuts}: {}.", counts.total, join(&parts))
}

/// The suggestion for a pool; `None` means "No data yet".
pub fn suggest(input: &SuggestInput) -> Option<Suggestion> {
    let pool = input.pool;
    let rated_cuts: Vec<&Observation> = pool.comparable.iter().filter(|o| rated(o)).collect();
    if rated_cuts.is_empty() && input.prior.normals.is_empty() && input.start.is_none() {
        return None;
    }
    let counts = Counts {
        total: rated_cuts.len(),
        own: rated_cuts.iter().filter(|o| o.own).count(),
        hidden: pool.comparable.iter().filter(|o| o.hidden).count(),
    };
    let post = Posterior::compute(&pool.comparable, input.prior);
    // No rated cut: the start value as written (the prior centres on it).
    let guard = if rated_cuts.is_empty() {
        input.start
    } else {
        None
    };

    let start_mm_s = |s: &Start| input.speed.map(|m| m.forward(f64::from(s.speed)).value);
    let (speed, speed_mm_s) = match guard {
        Some(s) => (s.speed, start_mm_s(s)),
        None => {
            let worked = |o: &&&Observation| o.result == CutResult::Worked;
            match input.speed {
                Some(m) => {
                    let mm_s = |pick: &dyn Fn(&&&Observation) -> bool| {
                        weighted_median(
                            rated_cuts
                                .iter()
                                .filter(|o| pick(o))
                                .filter_map(|o| o.speed_mm_s.map(|v| (v, o.weight)))
                                .collect(),
                        )
                    };
                    let v = mm_s(&worked)
                        .or_else(|| input.start.and_then(start_mm_s))
                        .or_else(|| mm_s(&|_| true));
                    (v.map_or(m.range[0], |v| m.unit_floor(v)), v)
                }
                None => {
                    let raw = |pick: &dyn Fn(&&&Observation) -> bool| {
                        weighted_median(
                            rated_cuts
                                .iter()
                                .filter(|o| pick(o))
                                .map(|o| (f64::from(o.raw.speed), o.weight))
                                .collect(),
                        )
                    };
                    let v = input
                        .start
                        .map(|s| f64::from(s.speed))
                        .or_else(|| raw(&worked))
                        .or_else(|| raw(&|_| true))
                        .unwrap_or(1.0);
                    (v as u8, None)
                }
            }
        }
    };

    let (force, range, shown_range, worked, grams, width, t, clip, unit_of) = match input.force {
        Some(m) => {
            let [lo, hi] = m.range;
            let g = |u: u8| m.forward(f64::from(u)).value;
            let xs: Vec<f64> = (lo..=hi).map(|u| g(u).ln()).collect();
            // Only what the person cut on this model sets bounds.
            let own: Vec<&Observation> = rated_cuts
                .iter()
                .filter(|o| o.own && o.machine == input.model)
                .copied()
                .collect();
            let bounds = own_bounds(&own, speed, &xs);
            let best = match guard {
                Some(s) => usize::from(s.force.clamp(lo, hi) - lo),
                None => argmin(&post, &xs, bounds.force()),
            };
            let run = walk(&post, &xs, best);
            let (a, b) = run.unwrap_or((best, best));
            let unit = |i: usize| lo + i as u8;
            let u = unit(best);
            let range = (unit(a), unit(b));
            // Every force that worked for the person reads as a working one,
            // and none they rated too deep or not through. How sure the
            // suggestion is comes from the fit.
            let good = bounds.worked.unwrap_or((best, best));
            let shown_range = (
                unit(a.min(good.0).max(bounds.range.0).min(best)),
                unit(b.max(good.1).min(bounds.range.1).max(best)),
            );
            let half = T_UNITS / 2;
            let t = (T_REL * g(u))
                .max(g(u.saturating_add(half).min(hi)) - g(u.saturating_sub(half).max(lo)));
            // Only beyond the free search's own resolution: no clip from float noise.
            let wants = post.free_argmin().exp();
            let step = FREE_STEP.exp();
            let clip = if wants > g(hi) * step {
                Some(Clip::Above { wants, top: g(hi) })
            } else if wants < g(lo) / step {
                Some(Clip::Below {
                    wants,
                    bottom: g(lo),
                })
            } else {
                None
            };
            // A cut beyond the machine range never counts as near a range end.
            let unit_of = move |x: f64| {
                let inv = m.inverse(x.exp());
                inv.clip.is_none().then_some(inv.unit)
            };
            (
                u,
                range,
                shown_range,
                bounds.worked.is_some(),
                g(u),
                run.map_or(f64::INFINITY, |_| g(range.1) - g(range.0)),
                t,
                clip,
                Box::new(unit_of) as Box<dyn Fn(f64) -> Option<u8>>,
            )
        }
        None => {
            // The grams view: a fixed 0.01 grid in ln grams.
            let axis = post.axis();
            let (lo, hi) = (axis[0], axis[axis.len() - 1]);
            let steps = ((hi - lo) / FREE_STEP).floor() as usize;
            let xs: Vec<f64> = (0..=steps).map(|s| lo + s as f64 * FREE_STEP).collect();
            let best = argmin(&post, &xs, (0, xs.len() - 1));
            let run = walk(&post, &xs, best);
            let force = input.start.map_or(0, |s| s.force);
            let grams = xs[best].exp();
            (
                force,
                (force, force),
                (force, force),
                false,
                grams,
                run.map_or(f64::INFINITY, |(a, b)| xs[b].exp() - xs[a].exp()),
                T_REL * grams,
                None,
                Box::new(|_: f64| None) as Box<dyn Fn(f64) -> Option<u8>>,
            )
        }
    };

    let confidence = if rated_cuts.is_empty() {
        Confidence::StartingGuess
    } else {
        let own_w: f64 = rated_cuts.iter().filter(|o| o.own).map(|o| o.weight).sum();
        let total_w: f64 = rated_cuts.iter().map(|o| o.weight).sum();
        // The own cuts in this machine's units, each distinct force once.
        let mut own_cuts: Vec<(f64, CutResult)> = rated_cuts
            .iter()
            .filter(|o| o.own)
            .map(|o| (o.x, o.result))
            .collect();
        own_cuts.sort_by(|a, b| {
            a.0.total_cmp(&b.0)
                .then(result_rank(a.1).cmp(&result_rank(b.1)))
        });
        own_cuts.dedup_by(|a, b| a.0.to_bits() == b.0.to_bits() && a.1 == b.1);
        let own_units: Vec<(u8, CutResult)> = own_cuts
            .iter()
            .filter_map(|&(x, r)| unit_of(x).map(|u| (u, r)))
            .collect();
        let near = |end: u8, results: [CutResult; 2]| {
            own_units
                .iter()
                .any(|(u, r)| results.contains(r) && u.abs_diff(end) <= DIALLED_UNITS)
        };
        let low = near(range.0, [CutResult::TooShallow, CutResult::Worked]);
        let high = near(range.1, [CutResult::TooDeep, CutResult::Worked]);
        // Evidence on both edges: a worked cut, or a too shallow and a too deep.
        let has = |r: CutResult| rated_cuts.iter().any(|o| o.result == r);
        let both_edges =
            has(CutResult::Worked) || (has(CutResult::TooShallow) && has(CutResult::TooDeep));
        let has_range = width.is_finite();
        if !both_edges || !has_range {
            Confidence::AFewCuts
        } else if own_w >= WELL_TESTED_WEIGHT - 1e-9 && low && high {
            Confidence::DialledIn
        } else if total_w >= WELL_TESTED_WEIGHT - 1e-9 && width <= t + 1e-9 {
            Confidence::WellTested
        } else {
            Confidence::AFewCuts
        }
    };

    let no_range = (width.is_infinite() && !worked).then(|| {
        let mut pairs = (rated_cuts.iter().enumerate())
            .flat_map(|(i, a)| rated_cuts[..i].iter().map(move |b| (a, b)));
        if pairs.any(|(a, b)| contradict(a, b)) {
            NoRange::CutsDisagree
        } else {
            NoRange::TooFewCuts
        }
    });

    Some(Suggestion {
        speed,
        force,
        passes: input.key.passes,
        blade_depth: input.key.depth,
        range: shown_range,
        no_range,
        grams,
        speed_mm_s,
        confidence,
        counts,
        clip,
        based_on: based_on(&counts, input.machine_name, input.start),
        note: None,
        wide: width > t + 1e-9,
        edges: post.summary(),
    })
}

/// The low end of the range, the suggestion, the high end; with a one-unit
/// range, one below and one above, inside the machine range.
pub fn lower_standard_higher(s: &Suggestion, range: [u8; 2]) -> [u8; 3] {
    let [lo, hi] = range;
    let f = s.force.clamp(lo, hi);
    if s.range.0 == s.range.1 {
        [f.saturating_sub(1).max(lo), f, f.saturating_add(1).min(hi)]
    } else {
        [s.range.0.clamp(lo, hi), f, s.range.1.clamp(lo, hi)]
    }
}

/// The step of a force ladder between two units.
pub fn ladder_step(lo_u: u8, hi_u: u8) -> u8 {
    let span = f64::from(hi_u.saturating_sub(lo_u));
    (span / 6.0).round().clamp(1.0, 10.0) as u8
}

/// The ends of a force ladder around `x_star` (ln grams): the nearest units
/// to `x* - LADDER_HALF` and `x* + LADDER_HALF`, clipped to the machine range.
pub fn ladder_bounds(x_star: f64, force: &Mapping) -> (u8, u8) {
    (
        force.inverse((x_star - LADDER_HALF).exp()).unit,
        force.inverse((x_star + LADDER_HALF).exp()).unit,
    )
}

/// The rectangle of one material in the graph: speed in mm/s, force in ln grams.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct EnvelopeRect {
    pub speed_lo: f64,
    pub speed_hi: f64,
    pub x_lo: f64,
    pub x_hi: f64,
}

/// The convex hull of all rectangle corners, counter-clockwise from the
/// lowest speed (then lowest force), in plot coordinates (speed mm/s, ln grams).
pub fn envelope(rects: &[EnvelopeRect]) -> Vec<(f64, f64)> {
    let mut pts: Vec<(f64, f64)> = rects
        .iter()
        .flat_map(|r| {
            [
                (r.speed_lo, r.x_lo),
                (r.speed_hi, r.x_lo),
                (r.speed_hi, r.x_hi),
                (r.speed_lo, r.x_hi),
            ]
        })
        .filter(|p| p.0.is_finite() && p.1.is_finite())
        .collect();
    pts.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
    pts.dedup();
    if pts.len() < 3 {
        return pts;
    }
    let cross = |o: (f64, f64), a: (f64, f64), b: (f64, f64)| {
        (a.0 - o.0) * (b.1 - o.1) - (a.1 - o.1) * (b.0 - o.0)
    };
    let mut hull: Vec<(f64, f64)> = Vec::with_capacity(pts.len() * 2);
    for pass in [pts.clone(), pts.iter().rev().copied().collect()] {
        let start = hull.len();
        for p in pass {
            while hull.len() >= start + 2
                && cross(hull[hull.len() - 2], hull[hull.len() - 1], p) <= 0.0
            {
                hull.pop();
            }
            hull.push(p);
        }
        hull.pop();
    }
    hull
}
