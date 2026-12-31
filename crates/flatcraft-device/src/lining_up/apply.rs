//! From the value of the mat and the value of the plotter to the origin of
//! the grid: printed zero minus zero of the plotter.

use serde::{Deserialize, Serialize};

use super::{EPS_MM, MatField, OwnValue, Value, check_source};
use crate::profile::{CHECKED_FREE_EDGE_MM, Lies, Media, PlotterProfile, Protocol};
use crate::store::ProfileStore;

/// Values this close together are the same one.
const SAME_MM: f64 = 0.001;

/// What a machine knows of the zero of its plotter.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PlotterZero {
    /// The person's value. It goes before the shipped one; with `at: None`
    /// there is no value, not even the shipped one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub own: Option<OwnValue>,
    /// The last cross that fitted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub check: Option<Check>,
}

/// A cross that lay where it should, and the values it was cut with. It
/// counts while they are those of today, so nobody has to clear it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Check {
    pub plotter_mm: [f64; 2],
    /// The mat it was cut on, as in the plotter's list of mats.
    pub mat_id: String,
    pub mat_mm: [f64; 2],
    /// The day, `YYYY-MM-DD`; empty when it is not known.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub on: String,
}

impl PlotterZero {
    /// True when there is nothing to save.
    pub fn is_empty(&self) -> bool {
        self.own.is_none() && self.check.is_none()
    }

    fn own_at(&self) -> Option<[f64; 2]> {
        self.own.as_ref()?.at
    }

    /// Checks the person's value for `plotter`, before it is saved. It may
    /// be below 0: the zero of a plotter can lie beside the mat.
    pub fn validate(&self, plotter: &PlotterProfile) -> Result<(), String> {
        let Some(own) = &self.own else { return Ok(()) };
        check_source(own)?;
        own.at.map_or(Ok(()), |at| check_plotter(at, plotter))
    }
}

/// Refuses a zero that is no number, or further away than the largest mat
/// of `plotter` is long (the largest roll on a plotter without mats).
pub(super) fn check_plotter(at: [f64; 2], plotter: &PlotterProfile) -> Result<(), String> {
    if at.iter().any(|v| !v.is_finite()) {
        return Err("the zero of the plotter needs two numbers in mm".into());
    }
    let rolls_only = plotter.media.iter().all(Media::is_roll);
    let media = || (plotter.media.iter()).filter(|m| rolls_only || !m.is_roll());
    let width = media().map(|m| m.width_mm).fold(0.0, f64::max);
    let height = media().map(|m| m.height_mm).fold(0.0, f64::max);
    for (v, size, from, long) in [
        (at[0], width, "left", "wide"),
        (at[1], height, "top", "long"),
    ] {
        if v.abs() > size + EPS_MM {
            let what = if rolls_only { "roll" } else { "mat" };
            return Err(format!(
                "the zero of the plotter cannot lie {v:.1} mm from the {from} edge: the largest {what} is {size:.1} mm {long}"
            ));
        }
    }
    Ok(())
}

fn same(a: [f64; 2], b: [f64; 2]) -> bool {
    (0..2).all(|i| (a[i] - b[i]).abs() <= SAME_MM + EPS_MM)
}

/// True when somebody set the start of the grid of `m`: another one than in
/// the built-in preset `root`, or the mat is ticked as calibrated. For a mat
/// `root` does not have, and without a `root`, every start but 0.
fn by_hand(root: Option<&PlotterProfile>, m: &Media) -> bool {
    let built_in = root.and_then(|r| r.media.iter().find(|b| b.id == m.id));
    let (x, y) = built_in.map_or((0.0, 0.0), |b| (b.grid.origin_x_mm, b.grid.origin_y_mm));
    let moved = (m.grid.origin_x_mm - x).abs() > EPS_MM || (m.grid.origin_y_mm - y).abs() > EPS_MM;
    m.calibrated || moved
}

impl ProfileStore {
    /// Where the zero of a machine with the preset `preset_id` lands on a
    /// mat: the machine's own value, else the shipped one of the plotter
    /// model. `None` when there is none, or when the person removed it. On a
    /// mat whose start somebody set by hand ([`Self::origin_by_hand`]) the
    /// shipped value is not used.
    pub fn plotter_value(&self, preset_id: &str, own: Option<&PlotterZero>) -> Option<Value> {
        match own.and_then(|z| z.own.as_ref()) {
            Some(own) => own.value(),
            None => self.shipped_plotter_value(preset_id),
        }
    }

    /// True when somebody set the start of the grid of `mat` in the preset
    /// `preset_id` by hand. It counts until the machine has a value of its
    /// own. `mat` is that of [`Self::plotter`], not lined up yet.
    pub fn origin_by_hand(&self, preset_id: &str, mat: &Media) -> bool {
        by_hand(self.built_in(preset_id).as_ref(), mat)
    }

    /// The built-in preset that `preset_id` is or inherits from.
    fn built_in(&self, preset_id: &str) -> Option<PlotterProfile> {
        self.plotter(self.built_in_root(preset_id)?).ok()
    }

    /// `p`, a preset as [`Self::plotter`] gives it, with every mat where it
    /// lies in the plotter of a machine with the zero `own`.
    ///
    /// The origin of a grid is the printed zero minus the zero of the
    /// plotter. It changes only when both are known, and never on a roll,
    /// which has no printed zero. An origin set by hand goes before the
    /// shipped value of the plotter. The area shrinks to what the plotter
    /// reaches and what the mat holds ([`Media::usable`]), sizes and mat code
    /// stay. An export comes back as it is.
    ///
    /// A mat may end up without room: check the one a job uses with
    /// [`Media::validate_lined_up`].
    pub fn lined_up(&self, mut p: PlotterProfile, own: Option<&PlotterZero>) -> PlotterProfile {
        // A second time, the moved origin would pass for one set by hand.
        debug_assert!(
            p.media.iter().all(|m| m.lies.is_none()),
            "{} is lined up already",
            p.id
        );
        if matches!(p.protocol, Protocol::Export { .. }) {
            return p;
        }
        let at = |m: &Media, field| self.mat_value(m, field).map(|v| v.at);
        let plotter = self.plotter_value(&p.id, own).map(|v| v.at);
        let is_own = own.and_then(PlotterZero::own_at).is_some();
        let check = own.and_then(|z| z.check.as_ref());
        let checked = check.is_some_and(|c| {
            let mat = p.media.iter().find(|m| m.id == c.mat_id);
            let mat = mat.and_then(|m| at(m, MatField::Zero));
            plotter.is_some_and(|at| same(at, c.plotter_mm))
                && mat.is_some_and(|at| same(at, c.mat_mm))
        });
        let root = self.built_in(&p.id);
        let end = |m: &Media| m.grid.origin_x_mm + m.grid.width_mm;
        let rolls = p.media.iter().filter(|m| m.is_roll());
        let widest_roll = rolls.map(end).reduce(f64::max);

        for m in &mut p.media {
            let used = if m.is_roll() || is_own || !by_hand(root.as_ref(), m) {
                plotter
            } else {
                None
            };
            let widest = if m.is_roll() {
                Some(end(m))
            } else {
                widest_roll
            };
            let lies = Lies {
                plotter_mm: used,
                mat_mm: at(m, MatField::Zero),
                outline_mm: at(m, MatField::Outline),
                hold_mm: self.mat_hold_mm(m),
                reach_mm: [
                    widest.map_or(m.width_mm, |w| w.min(m.width_mm)),
                    m.height_mm,
                ],
            };
            if let (Some(mat), Some(plotter)) = (lies.mat_mm, lies.plotter_mm) {
                m.grid.origin_x_mm = mat[0] - plotter[0];
                m.grid.origin_y_mm = mat[1] - plotter[1];
                // A mat ticked as calibrated has no free edge anyway.
                m.free_edge_mm = (checked && !m.calibrated).then_some(CHECKED_FREE_EDGE_MM);
            }
            let known = [lies.plotter_mm, lies.mat_mm, lies.outline_mm, lies.hold_mm];
            m.lies = known.iter().any(Option::is_some).then_some(lies);
        }
        p
    }
}
