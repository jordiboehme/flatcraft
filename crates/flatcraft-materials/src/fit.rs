//! The two-edge fit (spec Part 3): two unknown edges in x = ln(grams), L
//! (below it the blade does not get through) and U (above it the blade goes
//! too deep), computed on a grid with priors from the start values and from
//! the type.

use serde::Serialize;

use crate::layers::{MaterialRef, Materials};
use crate::mapping::Mapping;
use crate::model::Start;
use crate::observe::{ObsContext, Observation, PoolKey, observations_except};
use crate::record::CutResult;
use crate::tuning::*;

/// The step of the free search in ln grams (grams view and clip).
pub const FREE_STEP: f64 = 0.01;

/// Two independent normals, one for each edge, in ln grams.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct NormalPair {
    pub m_l: f64,
    pub s_l: f64,
    pub m_u: f64,
    pub s_u: f64,
}

/// The prior over (L, U): the product of its normals; empty is flat.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Prior {
    pub normals: Vec<NormalPair>,
}

/// The prior of a start force `x0` (in ln grams).
pub fn start_prior(x0: f64) -> NormalPair {
    NormalPair {
        m_l: x0 + START_L,
        s_l: START_SD,
        m_u: x0 + START_U,
        s_u: START_SD,
    }
}

/// The start prior of several start values in one pool key: their forces
/// averaged in ln grams. Starts on machines without a force mapping are left
/// out; nothing when none is left.
pub fn starts_prior<'a>(
    materials: &Materials,
    starts: impl IntoIterator<Item = &'a Start>,
) -> Option<NormalPair> {
    let xs: Vec<f64> = starts
        .into_iter()
        .filter_map(|s| {
            let axis = materials.machine(&s.machine)?.force.as_ref()?;
            let m = Mapping::force(axis).ok()?;
            Some(m.forward(f64::from(s.force)).value.ln())
        })
        .collect();
    if xs.is_empty() {
        return None;
    }
    Some(start_prior(xs.iter().sum::<f64>() / xs.len() as f64))
}

/// Whether a start value belongs to a pool key (the intent is the material's).
pub fn start_in_key(s: &Start, key: &PoolKey) -> bool {
    s.blade == key.blade && s.blade_depth == key.depth && s.passes == key.passes
}

pub(crate) fn sig(z: f64) -> f64 {
    if z >= 0.0 {
        1.0 / (1.0 + (-z).exp())
    } else {
        let e = z.exp();
        e / (1.0 + e)
    }
}

/// ln(sig(z)), stable for large |z|.
fn ln_sig(z: f64) -> f64 {
    if z >= 0.0 {
        -(-z).exp().ln_1p()
    } else {
        z - z.exp().ln_1p()
    }
}

/// The weighted log chance of one observed result, with the mislabel
/// allowance for community cuts.
fn ln_p(p: f64, ln_p_exact: f64, own: bool) -> f64 {
    if own {
        ln_p_exact
    } else {
        ((1.0 - LAMBDA) * p + LAMBDA / 3.0).ln()
    }
}

/// One merged observation: identical (x, result, own) share one weight.
#[derive(Debug, Clone, Copy)]
struct Merged {
    x: f64,
    result: CutResult,
    own: bool,
    weight: f64,
}

pub(crate) fn result_rank(r: CutResult) -> u8 {
    match r {
        CutResult::TooShallow => 0,
        CutResult::Worked => 1,
        CutResult::TooDeep => 2,
        CutResult::Other => 3,
    }
}

/// Sorted first, so the sums do not depend on the input order.
fn merge(obs: &[Observation]) -> Vec<Merged> {
    let mut v: Vec<Merged> = obs
        .iter()
        .filter(|o| o.weight > 0.0 && o.result != CutResult::Other && o.x.is_finite())
        .map(|o| Merged {
            x: o.x,
            result: o.result,
            own: o.own,
            weight: o.weight,
        })
        .collect();
    v.sort_by(|a, b| {
        a.x.total_cmp(&b.x)
            .then(result_rank(a.result).cmp(&result_rank(b.result)))
            .then(a.own.cmp(&b.own))
            .then(a.weight.total_cmp(&b.weight))
    });
    let mut out: Vec<Merged> = Vec::with_capacity(v.len());
    for m in v {
        match out.last_mut() {
            Some(l) if l.x.to_bits() == m.x.to_bits() && l.result == m.result && l.own == m.own => {
                l.weight += m.weight;
            }
            _ => out.push(m),
        }
    }
    out
}

/// The posterior over the (L, U) grid.
#[derive(Debug, Clone, PartialEq)]
pub struct Posterior {
    axis: Vec<f64>,
    /// (index of L, index of U, probability); only cells with U - L >= MIN_WIDTH.
    cells: Vec<(u16, u16, f64)>,
    /// Marginal of L over the axis.
    p_l: Vec<f64>,
    /// Marginal of U over the axis.
    p_u: Vec<f64>,
}

impl Posterior {
    pub fn compute(obs: &[Observation], prior: &Prior) -> Posterior {
        let merged = merge(obs);
        let axis = grid(&merged, prior);
        let n = axis.len();

        // Shallow terms depend on L only, deep terms on U only.
        let mut shallow_ll = vec![0.0; n];
        let mut deep_ll = vec![0.0; n];
        let worked: Vec<&Merged> = merged
            .iter()
            .filter(|m| m.result == CutResult::Worked)
            .collect();
        // ps[i * k + o], pd[j * k + o] for the worked observations.
        let k = worked.len();
        let mut ps = vec![0.0; n * k];
        let mut pd = vec![0.0; n * k];
        for (i, &a) in axis.iter().enumerate() {
            for m in &merged {
                match m.result {
                    CutResult::TooShallow => {
                        let z = (a - m.x) / SLOPE;
                        shallow_ll[i] += m.weight * ln_p(sig(z), ln_sig(z), m.own);
                    }
                    CutResult::TooDeep => {
                        let z = (m.x - a) / SLOPE;
                        deep_ll[i] += m.weight * ln_p(sig(z), ln_sig(z), m.own);
                    }
                    _ => {}
                }
            }
            for (o, m) in worked.iter().enumerate() {
                ps[i * k + o] = sig((a - m.x) / SLOPE);
                pd[i * k + o] = sig((m.x - a) / SLOPE);
            }
        }

        let mut cells: Vec<(u16, u16, f64)> = Vec::new();
        for i in 0..n {
            let l = axis[i];
            let prior_l: f64 = prior
                .normals
                .iter()
                .map(|p| -0.5 * ((l - p.m_l) / p.s_l).powi(2))
                .sum();
            for j in 0..n {
                let u = axis[j];
                if u - l < MIN_WIDTH {
                    continue;
                }
                let mut lp = prior_l
                    + prior
                        .normals
                        .iter()
                        .map(|p| -0.5 * ((u - p.m_u) / p.s_u).powi(2))
                        .sum::<f64>();
                lp += shallow_ll[i] + deep_ll[j];
                for (o, m) in worked.iter().enumerate() {
                    let w = (1.0 - ps[i * k + o] - pd[j * k + o]).max(1e-6);
                    let lam = if m.own { 0.0 } else { LAMBDA };
                    lp += m.weight * ((1.0 - lam) * w + lam / 3.0).ln();
                }
                cells.push((i as u16, j as u16, lp));
            }
        }

        let max = cells.iter().map(|c| c.2).fold(f64::NEG_INFINITY, f64::max);
        let total: f64 = cells.iter().map(|c| (c.2 - max).exp()).sum();
        let mut p_l = vec![0.0; n];
        let mut p_u = vec![0.0; n];
        for c in &mut cells {
            c.2 = (c.2 - max).exp() / total;
            p_l[c.0 as usize] += c.2;
            p_u[c.1 as usize] += c.2;
        }
        Posterior {
            axis,
            cells,
            p_l,
            p_u,
        }
    }

    /// The grid axis (the same for L and U).
    pub fn axis(&self) -> &[f64] {
        &self.axis
    }

    /// Expected chance of too shallow at `x` (ln grams).
    pub fn p_s(&self, x: f64) -> f64 {
        self.axis
            .iter()
            .zip(&self.p_l)
            .map(|(a, p)| p * sig((a - x) / SLOPE))
            .sum()
    }

    /// Expected chance of too deep at `x` (ln grams).
    pub fn p_d(&self, x: f64) -> f64 {
        self.axis
            .iter()
            .zip(&self.p_u)
            .map(|(a, p)| p * sig((x - a) / SLOPE))
            .sum()
    }

    /// Expected chance that a cut at `x` (ln grams) works.
    pub fn p_w(&self, x: f64) -> f64 {
        let s: Vec<f64> = self.axis.iter().map(|a| sig((a - x) / SLOPE)).collect();
        let d: Vec<f64> = self.axis.iter().map(|a| sig((x - a) / SLOPE)).collect();
        self.cells
            .iter()
            .map(|&(i, j, p)| p * (1.0 - s[i as usize] - d[j as usize]).max(1e-6))
            .sum()
    }

    /// The cost of cutting at `x`: too deep costs `KAPPA` times too shallow.
    pub fn cost(&self, x: f64) -> f64 {
        self.p_s(x) + KAPPA * self.p_d(x)
    }

    /// Posterior means and standard deviations of L and U.
    pub fn summary(&self) -> NormalPair {
        let moments = |p: &[f64]| {
            let m: f64 = self.axis.iter().zip(p).map(|(a, p)| a * p).sum();
            let v: f64 = self
                .axis
                .iter()
                .zip(p)
                .map(|(a, p)| p * (a - m).powi(2))
                .sum();
            (m, v.max(0.0).sqrt())
        };
        let (m_l, s_l) = moments(&self.p_l);
        let (m_u, s_u) = moments(&self.p_u);
        NormalPair { m_l, s_l, m_u, s_u }
    }

    /// The lowest-cost x on a 0.01 grid over the fit grid; ties go lower.
    pub fn free_argmin(&self) -> f64 {
        let (lo, hi) = (self.axis[0], self.axis[self.axis.len() - 1]);
        let steps = ((hi - lo) / FREE_STEP).floor() as usize;
        // sig((a - x) / s) = 1 / (1 + e^(x/s) e^(-a/s)), and the same for too
        // deep: one exp per x instead of one per grid point.
        let e_l: Vec<f64> = self.axis.iter().map(|a| (-a / SLOPE).exp()).collect();
        let e_u: Vec<f64> = self.axis.iter().map(|a| (a / SLOPE).exp()).collect();
        let mut best = (lo, f64::INFINITY);
        for s in 0..=steps {
            let x = lo + s as f64 * FREE_STEP;
            let (ex, enx) = ((x / SLOPE).exp(), (-x / SLOPE).exp());
            let mut c = 0.0;
            for k in 0..self.axis.len() {
                c += self.p_l[k] / (1.0 + ex * e_l[k]) + KAPPA * self.p_u[k] / (1.0 + enx * e_u[k]);
            }
            if c < best.1 - 1e-12 {
                best = (x, c);
            }
        }
        best.0
    }
}

/// The grid axis: the data and the prior means plus a margin, clipped, with
/// at most `GRID_MAX` points.
fn grid(obs: &[Merged], prior: &Prior) -> Vec<f64> {
    let values = obs
        .iter()
        .map(|o| o.x)
        .chain(prior.normals.iter().flat_map(|p| [p.m_l, p.m_u]));
    let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
    for v in values {
        lo = lo.min(v);
        hi = hi.max(v);
    }
    if lo > hi {
        // Nothing known: the whole range.
        lo = LN_MIN + GRID_PAD;
        hi = LN_MAX - GRID_PAD;
    }
    let lo = (lo - GRID_PAD).max(LN_MIN);
    let hi = (hi + GRID_PAD).min(LN_MAX).max(lo + 2.0 * GRID_STEP);
    let h = GRID_STEP.max((hi - lo) / (GRID_MAX - 1) as f64);
    let count = ((hi - lo) / h).floor() as usize + 1;
    (0..count.min(GRID_MAX))
        .map(|i| lo + i as f64 * h)
        .collect()
}

/// The fit of a type: every comparable cut of its products and of the
/// type-only reports, with the type's start prior on the machine of `ctx`.
/// `exclude_product` leaves one product's cuts out (own cuts count for their
/// canonical id).
pub fn fit_type(
    ctx: &ObsContext,
    type_ref: &MaterialRef,
    key: &PoolKey,
    exclude_product: Option<&str>,
) -> Posterior {
    let pool = observations_except(ctx, type_ref, key, exclude_product);
    let machine = ctx.materials.machine(ctx.this_model);
    let starts = machine.map_or_else(Vec::new, |m| ctx.materials.starts_on(m, &type_ref.start));
    let prior = Prior {
        normals: starts_prior(
            ctx.materials,
            starts.iter().filter(|s| start_in_key(s, key)),
        )
        .into_iter()
        .collect(),
    };
    Posterior::compute(&pool.comparable, &prior)
}

/// A product's prior from its type's fit without the product's cuts,
/// widened by `TAU`.
pub fn product_prior(type_fit_without_product: &Posterior) -> NormalPair {
    let s = type_fit_without_product.summary();
    NormalPair {
        m_l: s.m_l,
        s_l: s.s_l.hypot(TAU),
        m_u: s.m_u,
        s_u: s.s_u.hypot(TAU),
    }
}
