//! From the value of the mat and the value of the plotter to the origin of
//! the grid: printed zero minus zero of the plotter.

use serde::{Deserialize, Deserializer, Serialize};

use super::{EPS_MM, MatField, OwnValue, Value, ValueFrom, check_day, check_source, hold_mm};
use crate::profile::{
    CHECKED_FREE_EDGE_MM, Lies, Media, PlotterProfile, Protocol, UNCALIBRATED_MARGIN_MM,
};
use crate::store::ProfileStore;

/// Values this close together are the same one.
const SAME_MM: f64 = 0.001;
/// A mat ticked as calibrated may move this far and stays calibrated.
const STILL_CALIBRATED_MM: f64 = 0.05;

/// What a machine knows of the zero of its plotter.
///
/// Reading one never fails, so it cannot make the file of the machines
/// unreadable: what this version does not know is left out, an unknown
/// source counts as typed in, and a value that is no pair of numbers as none.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct PlotterZero {
    /// The person's value. It goes before the shipped one; with `at: None`
    /// there is no value, not even the shipped one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub own: Option<OwnValue>,
    /// The last cross that fitted.
    #[serde(skip_serializing_if = "Option::is_none")]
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

impl<'de> Deserialize<'de> for PlotterZero {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let zero = toml::Value::deserialize(d)?;
        Ok(Self {
            own: zero.get("own").and_then(read_own),
            check: zero.get("check").and_then(|c| c.clone().try_into().ok()),
        })
    }
}

fn read_own(own: &toml::Value) -> Option<OwnValue> {
    let own = own.as_table()?;
    let text = |key| own.get(key).and_then(toml::Value::as_str);
    Some(OwnValue {
        at: match own.get("at") {
            Some(at) => Some(read_pair(at)?),
            None => None,
        },
        from: match text("from") {
            Some("measured") => ValueFrom::Measured,
            _ => ValueFrom::Typed,
        },
        on: text("on").unwrap_or_default().to_string(),
    })
}

fn read_pair(at: &toml::Value) -> Option<[f64; 2]> {
    let [x, y] = at.as_array()?.as_slice() else {
        return None;
    };
    let number = |v: &toml::Value| v.as_float().or(v.as_integer().map(|n| n as f64));
    Some([number(x)?, number(y)?])
}

impl PlotterZero {
    /// True when there is nothing to save.
    pub fn is_empty(&self) -> bool {
        self.own.is_none() && self.check.is_none()
    }

    /// The person's value as far as it can be used on `plotter`; one that
    /// is no number or far off is not there ([`Self::validate`] says why).
    fn usable_own(&self, plotter: &PlotterProfile) -> Option<&OwnValue> {
        let usable = |own: &&OwnValue| own.at.is_none_or(|at| check_plotter(at, plotter).is_ok());
        self.own.as_ref().filter(usable)
    }

    /// Checks the person's value for `plotter` and the day of the check,
    /// before they are saved. The value may be below 0: the zero of a
    /// plotter can lie beside the mat.
    pub fn validate(&self, plotter: &PlotterProfile) -> Result<(), String> {
        if let Some(check) = &self.check {
            check_day(&check.on)?;
        }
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
    /// model. `None` when there is none, or when the person removed it. An own
    /// value that cannot be used ([`PlotterZero::validate`]) is not there.
    ///
    /// This alone does not say how far a mat moves: a shipped value is not
    /// used where [`Self::origin_by_hand`] is true. A text about the move
    /// needs both, or the [`Lies`] of the mat.
    pub fn plotter_value(&self, preset_id: &str, own: Option<&PlotterZero>) -> Option<Value> {
        self.value_on(&self.plotter(preset_id).ok()?, own)
    }

    fn value_on(&self, p: &PlotterProfile, own: Option<&PlotterZero>) -> Option<Value> {
        match own.and_then(|z| z.usable_own(p)) {
            Some(own) => own.value(),
            None => self.shipped_plotter_value(&p.id),
        }
    }

    /// True when somebody set the start of the grid of `mat` in the preset
    /// `preset_id` by hand. It counts until the machine has a value of its
    /// own. Asked is the saved preset, so `mat` may be lined up already; it
    /// counts itself only when the preset does not have it.
    pub fn origin_by_hand(&self, preset_id: &str, mat: &Media) -> bool {
        let preset = self.plotter(preset_id).ok();
        let saved = preset.and_then(|p| p.media.into_iter().find(|m| m.id == mat.id));
        by_hand(
            self.built_in(preset_id).as_ref(),
            saved.as_ref().unwrap_or(mat),
        )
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
    /// stay. An export comes back as it is, and so does a preset with any
    /// [`Media::lies`]: it is lined up already. A mat without `lies` in it had
    /// nothing to be lined up with.
    ///
    /// Never call it for the preset of a job that is frozen or stored: the job
    /// keeps its place, and its preset is used as it is. One made before
    /// anything was measured has no `lies` that would say so, and would move.
    ///
    /// The tick `calibrated` is for the origin it was set with: a mat the
    /// machine's own value moves away from there has a free edge again.
    ///
    /// A mat may end up without room: check the one a job uses with
    /// [`Media::validate_lined_up`].
    pub fn lined_up(&self, mut p: PlotterProfile, own: Option<&PlotterZero>) -> PlotterProfile {
        // A second time, the moved origin would pass for one set by hand.
        let done = p.media.iter().any(|m| m.lies.is_some());
        if done || matches!(p.protocol, Protocol::Export { .. }) {
            return p;
        }
        let plotter = self.value_on(&p, own).map(|v| v.at);
        let own_value = own.and_then(|z| z.usable_own(&p));
        let is_own = own_value.is_some_and(|v| v.at.is_some());
        let root = self.built_in(&p.id);
        let end = |m: &Media| m.grid.origin_x_mm + m.grid.width_mm;
        let rolls = p.media.iter().filter(|m| m.is_roll());
        let widest_roll = rolls.map(end).reduce(f64::max);
        let lies_of = |m: &Media| {
            let used = m.is_roll() || is_own || !by_hand(root.as_ref(), m);
            let plotter_mm = plotter.filter(|_| used);
            let value = |field| self.mat_value_on(&p.id, m, field);
            // A plain mat stands for the one its maker sells only when both
            // are measured: else it is as before anybody measured.
            let both = plotter_mm.is_some() && value(MatField::Zero).is_some();
            let at = |field| {
                let v = value(field).filter(|v| both || v.of_mat.is_none())?;
                Some(v.at)
            };
            let widest = if m.is_roll() {
                Some(end(m))
            } else {
                widest_roll
            };
            Lies {
                plotter_mm,
                mat_mm: at(MatField::Zero),
                outline_mm: at(MatField::Outline),
                hold_mm: hold_mm(m, at(MatField::Grid), at(MatField::Glue)),
                // The roll is counted from the left. On a preset that mirrors
                // sideways the plotter starts at the right edge of the mat, so
                // with a roll narrower than the mat the limit is at the wrong
                // side. No built-in preset has a mat and mirrors.
                reach_mm: [
                    widest.map_or(m.width_mm, |w| w.min(m.width_mm)),
                    m.height_mm,
                ],
            }
        };
        // The cross must have been cut where the two values say.
        let fits = |c: &Check| {
            let mat = p.media.iter().find(|m| m.id == c.mat_id).map(lies_of);
            mat.is_some_and(|l| {
                l.plotter_mm.is_some_and(|at| same(at, c.plotter_mm))
                    && l.mat_mm.is_some_and(|at| same(at, c.mat_mm))
            })
        };
        let checked = own.and_then(|z| z.check.as_ref()).is_some_and(fits);

        for m in &mut p.media {
            let lies = lies_of(m);
            if let (Some(mat), Some(plotter)) = (lies.mat_mm, lies.plotter_mm) {
                let (x, y) = (mat[0] - plotter[0], mat[1] - plotter[1]);
                let grid = &mut m.grid;
                let moved = (x - grid.origin_x_mm)
                    .abs()
                    .max((y - grid.origin_y_mm).abs());
                (grid.origin_x_mm, grid.origin_y_mm) = (x, y);
                let calibrated = m.calibrated && moved <= STILL_CALIBRATED_MM + EPS_MM;
                m.free_edge_mm = match (calibrated, checked) {
                    (true, _) => None,
                    (false, true) => Some(CHECKED_FREE_EDGE_MM),
                    (false, false) => m.calibrated.then_some(UNCALIBRATED_MARGIN_MM),
                };
            }
            let known = [lies.plotter_mm, lies.mat_mm, lies.outline_mm, lies.hold_mm];
            m.lies = known.iter().any(Option::is_some).then_some(lies);
        }
        p
    }
}
