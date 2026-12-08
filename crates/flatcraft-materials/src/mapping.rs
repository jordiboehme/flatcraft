//! The per-machine monotone mappings between machine units (force 1-33,
//! speed 1-10) and physical values (grams, mm/s).
//!
//! Between the anchors the mapping is a monotone cubic (Fritsch-Carlson), so
//! it passes through every anchor and never wiggles. Outside the outer
//! anchors it continues linearly with the slope of the outer segment and says
//! so (`extrapolated`).

use crate::model::AxisFile;

/// A mapping from machine units to a physical value.
#[derive(Debug, Clone, PartialEq)]
pub struct Mapping {
    pub range: [u8; 2],
    /// (unit, value) pairs, both columns strictly rising.
    pub anchors: Vec<(f64, f64)>,
    slopes: Vec<f64>,
}

/// The physical value of a unit and whether it lies outside the anchors.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Translated {
    pub value: f64,
    pub extrapolated: bool,
}

/// What a wanted physical value cannot reach.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize)]
pub enum Clip {
    /// The machine tops out below what is wanted.
    Above { wants: f64, top: f64 },
    /// The machine cannot go as light as wanted.
    Below { wants: f64, bottom: f64 },
}

/// The nearest whole unit for a wanted value, and the clip if it is out of reach.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Inverse {
    pub unit: u8,
    pub clip: Option<Clip>,
}

impl Mapping {
    /// The force mapping (anchors carry `grams`).
    pub fn force(axis: &AxisFile) -> Result<Mapping, String> {
        Mapping::build(axis, "grams", |a| a.grams)
    }

    /// The speed mapping (anchors carry `mm_s`).
    pub fn speed(axis: &AxisFile) -> Result<Mapping, String> {
        Mapping::build(axis, "mm_s", |a| a.mm_s)
    }

    fn build(
        axis: &AxisFile,
        field: &str,
        pick: impl Fn(&crate::model::Anchor) -> Option<f64>,
    ) -> Result<Mapping, String> {
        let [lo, hi] = axis.range;
        if lo >= hi {
            return Err(format!("range {lo}-{hi} is not rising"));
        }
        if axis.anchors.len() < 3 {
            return Err(format!(
                "needs at least 3 anchors, has {}",
                axis.anchors.len()
            ));
        }
        let mut anchors = Vec::with_capacity(axis.anchors.len());
        for a in &axis.anchors {
            let Some(v) = pick(a) else {
                return Err(format!("anchor at {} has no {field}", a.value));
            };
            if !v.is_finite() || v <= 0.0 {
                return Err(format!("anchor at {} needs a {field} above 0", a.value));
            }
            if a.value < lo || a.value > hi {
                return Err(format!(
                    "anchor at {} is outside the range {lo}-{hi}",
                    a.value
                ));
            }
            anchors.push((f64::from(a.value), v));
        }
        for w in anchors.windows(2) {
            if w[1].0 <= w[0].0 {
                return Err("the anchor units must rise".to_string());
            }
            if w[1].1 <= w[0].1 {
                return Err(format!("the anchor {field} must rise"));
            }
        }
        let slopes = slopes(&anchors);
        Ok(Mapping {
            range: axis.range,
            anchors,
            slopes,
        })
    }

    /// The physical value of a unit (fractions allowed).
    pub fn forward(&self, v: f64) -> Translated {
        let p = &self.anchors;
        let n = p.len();
        if v < p[0].0 {
            let d = (p[1].1 - p[0].1) / (p[1].0 - p[0].0);
            // The outer slope, but never below the straight line to the origin:
            // still rising, always above zero (the fit takes ln of it).
            let linear = p[0].1 + d * (v - p[0].0);
            return Translated {
                value: linear.max(p[0].1 * v / p[0].0),
                extrapolated: true,
            };
        }
        if v > p[n - 1].0 {
            let d = (p[n - 1].1 - p[n - 2].1) / (p[n - 1].0 - p[n - 2].0);
            return Translated {
                value: p[n - 1].1 + d * (v - p[n - 1].0),
                extrapolated: true,
            };
        }
        let k = p.windows(2).position(|w| v <= w[1].0).unwrap_or(n - 2);
        let (v0, g0) = p[k];
        let (v1, g1) = p[k + 1];
        let h = v1 - v0;
        let t = (v - v0) / h;
        let (t2, t3) = (t * t, t * t * t);
        let value = (2.0 * t3 - 3.0 * t2 + 1.0) * g0
            + (t3 - 2.0 * t2 + t) * h * self.slopes[k]
            + (-2.0 * t3 + 3.0 * t2) * g1
            + (t3 - t2) * h * self.slopes[k + 1];
        Translated {
            value,
            extrapolated: false,
        }
    }

    /// The nearest whole unit for a wanted value; a value beyond either end
    /// of the range gives the end unit and a clip that says how far off.
    pub fn inverse(&self, target: f64) -> Inverse {
        let [lo, hi] = self.range;
        let top = self.forward(f64::from(hi)).value;
        let bottom = self.forward(f64::from(lo)).value;
        if target > top {
            return Inverse {
                unit: hi,
                clip: Some(Clip::Above { wants: target, top }),
            };
        }
        if target < bottom {
            return Inverse {
                unit: lo,
                clip: Some(Clip::Below {
                    wants: target,
                    bottom,
                }),
            };
        }
        let (mut a, mut b) = (f64::from(lo), f64::from(hi));
        for _ in 0..60 {
            let mid = (a + b) / 2.0;
            if self.forward(mid).value < target {
                a = mid;
            } else {
                b = mid;
            }
        }
        let v = (a + b) / 2.0;
        // Nearest whole unit; an exact half goes to the lower unit.
        let unit = (v - 0.5).ceil().clamp(f64::from(lo), f64::from(hi));
        Inverse {
            unit: unit as u8,
            clip: None,
        }
    }

    /// The largest unit whose value is at most `target`, at least `range[0]`.
    pub fn unit_floor(&self, target: f64) -> u8 {
        let [lo, hi] = self.range;
        (lo..=hi)
            .rev()
            .find(|&u| self.forward(f64::from(u)).value <= target + 1e-9)
            .unwrap_or(lo)
    }
}

/// The clip as a sentence for the person. `word` is the machine's own word
/// for the axis ("force", "pressure").
pub fn clip_text(clip: &Clip, machine_short: &str, word: &str, range: [u8; 2]) -> String {
    match clip {
        Clip::Above { wants, top } => format!(
            "This wants about {wants:.0} g. The {machine_short} tops out near {top:.0} g at {word} {hi}. Try 2 passes.",
            hi = range[1]
        ),
        Clip::Below { bottom, .. } => format!(
            "This wants less than the lightest touch of this machine (about {bottom:.0} g). Use a shallower blade setting."
        ),
    }
}

/// Fritsch-Carlson tangents: monotone through every point.
fn slopes(p: &[(f64, f64)]) -> Vec<f64> {
    let n = p.len();
    let d: Vec<f64> = p
        .windows(2)
        .map(|w| (w[1].1 - w[0].1) / (w[1].0 - w[0].0))
        .collect();
    let mut m = vec![0.0; n];
    m[0] = d[0];
    m[n - 1] = d[n - 2];
    for k in 1..n - 1 {
        m[k] = if d[k - 1] * d[k] <= 0.0 {
            0.0
        } else {
            (d[k - 1] + d[k]) / 2.0
        };
    }
    for k in 0..n - 1 {
        let (a, b) = (m[k] / d[k], m[k + 1] / d[k]);
        let s = a * a + b * b;
        if s > 9.0 {
            let t = 3.0 / s.sqrt();
            m[k] = t * a * d[k];
            m[k + 1] = t * b * d[k];
        }
    }
    m
}
