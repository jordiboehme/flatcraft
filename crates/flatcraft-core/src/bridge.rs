//! A bridge: a stroke the person draws across the waste of a cut sheet so
//! that an island keeps its hold on the rest. The points are kept in the
//! local millimetres of the object, so the bridge moves with it.

use std::ops::RangeInclusive;

use serde::{Deserialize, Serialize};

use crate::document::ObjectId;
use crate::transform::Transform;

/// The width of a bridge, in millimetres.
pub const WIDTH_MM: RangeInclusive<f64> = 0.5..=20.0;
/// The most points one bridge has.
pub const MAX_POINTS: usize = 32;
/// The width a new bridge starts with.
pub const DEFAULT_WIDTH_MM: f64 = 2.0;
/// The name of the source a bridge object carries.
pub const SOURCE_NAME: &str = "bridge.svg";
/// The name a bridge object starts with.
pub const NAME: &str = "Bridge";

/// The line and width of a bridge, and what it follows.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Bridge {
    /// The points of the line, in local mm.
    pub points_mm: Vec<[f64; 2]>,
    pub width_mm: f64,
    /// True while the program placed it (Auto bridges).
    #[serde(default)]
    pub auto: bool,
    /// The objects this bridge holds on to in the cut: kept up to date by
    /// the engine's follow pass whenever an object under it changes, and
    /// read by following, Auto groups and Auto bridges' Replace.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hosts: Vec<ObjectId>,
    /// What the bridge last followed, so a change can be told from none.
    /// Never saved and never part of a comparison.
    #[serde(skip)]
    pub basis: Basis,
}

/// What the bridge was last placed against. Never saved and never part of
/// a comparison.
#[derive(Debug, Clone, Default)]
pub struct Basis(pub Option<Followed>);

impl PartialEq for Basis {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

/// The host placements, the bridge's transform and its value at the last
/// record.
#[derive(Debug, Clone)]
pub struct Followed {
    pub hosts: Vec<(ObjectId, kurbo::Affine)>,
    pub transform: Transform,
    pub points_mm: Vec<[f64; 2]>,
    pub width_mm: f64,
    /// The flatten tolerance and the minimum feature width the hosts were
    /// found with, mm; `None` when they are not known (just opened).
    pub knife_mm: Option<[f64; 2]>,
}

impl Bridge {
    /// A bridge by hand: not automatic, with no hosts yet.
    pub fn new(points_mm: Vec<[f64; 2]>, width_mm: f64) -> Self {
        Self {
            points_mm,
            width_mm,
            auto: false,
            hosts: Vec::new(),
            basis: Basis::default(),
        }
    }

    /// Says what is out of range, as a fragment that follows the subject.
    /// Nothing is clamped.
    pub fn check(&self) -> Result<(), String> {
        let n = self.points_mm.len();
        if !(2..=MAX_POINTS).contains(&n) {
            let points = if n == 1 { "point" } else { "points" };
            return Err(format!("has {n} {points}. A bridge has 2 to {MAX_POINTS}."));
        }
        if self.points_mm.iter().flatten().any(|v| !v.is_finite()) {
            return Err("has a point that is not a number.".into());
        }
        if !WIDTH_MM.contains(&self.width_mm) {
            return Err(format!(
                "is {} mm wide. A bridge is {} to {} mm wide.",
                self.width_mm,
                WIDTH_MM.start(),
                WIDTH_MM.end()
            ));
        }
        Ok(())
    }

    /// True if the fields linked copies share are equal: points and width.
    pub fn shared_eq(&self, o: &Bridge) -> bool {
        self.points_mm == o.points_mm && self.width_mm == o.width_mm
    }

    /// Takes the shared fields of `from`; `auto`, `hosts` and `basis` stay.
    pub fn take_shared(&mut self, from: &Bridge) {
        self.points_mm = from.points_mm.clone();
        self.width_mm = from.width_mm;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(n: usize) -> Vec<[f64; 2]> {
        (0..n).map(|i| [i as f64, 0.0]).collect()
    }

    #[test]
    fn a_bridge_round_trips_without_basis() {
        let mut b = Bridge::new(vec![[0.0, 1.0], [5.0, 1.0]], 3.0);
        b.basis = Basis(Some(Followed {
            hosts: Vec::new(),
            transform: Transform::default(),
            points_mm: Vec::new(),
            width_mm: 3.0,
            knife_mm: None,
        }));
        let json = serde_json::to_value(&b).unwrap();
        let o = json.as_object().unwrap();
        assert!(
            o.contains_key("points_mm") && o.contains_key("width_mm") && o.contains_key("auto")
        );
        assert!(!o.contains_key("basis"), "{json}");
        assert!(!o.contains_key("hosts"), "empty hosts are not written");
        let back: Bridge = serde_json::from_value(json).unwrap();
        assert_eq!(back, b);
        assert!(back.basis.0.is_none());
        b.hosts = vec![ObjectId(4)];
        let json = serde_json::to_value(&b).unwrap();
        assert!(json.get("hosts").is_some());
        assert_eq!(
            serde_json::from_value::<Bridge>(json).unwrap().hosts,
            b.hosts
        );
    }

    #[test]
    fn ranges_are_checked_not_clamped() {
        let w = |pts, width| Bridge::new(pts, width).check();
        assert!(
            w(line(1), 2.0)
                .unwrap_err()
                .contains("has 1 point. A bridge has 2 to 32.")
        );
        assert!(
            w(line(33), 2.0)
                .unwrap_err()
                .contains("has 33 points. A bridge has 2 to 32.")
        );
        assert!(
            w(line(2), 0.49)
                .unwrap_err()
                .contains("is 0.49 mm wide. A bridge is 0.5 to 20 mm wide.")
        );
        assert!(
            w(line(2), 20.01)
                .unwrap_err()
                .contains("is 20.01 mm wide. A bridge is 0.5 to 20 mm wide.")
        );
        let mut nan = line(2);
        nan[1][0] = f64::NAN;
        assert!(
            w(nan, 2.0)
                .unwrap_err()
                .contains("has a point that is not a number.")
        );
        assert!(w(line(2), 0.5).is_ok());
        assert!(w(line(32), 20.0).is_ok());
    }
}
