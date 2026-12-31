//! How far the tool of a stored step travels down: its bytes, its plan and
//! its card must agree ([`super::again`] asks).
//!
//! Only lengths are compared, never points. Another line of the same length
//! inside the shown box passes.
//!
//! A cut the plotter compensates, or nobody, and a pen draw the points of
//! the plan: only rounding is allowed. Under host compensation the bytes
//! hold the way of the knife holder, and the plan the line it cuts. What
//! the holder does besides comes from the code of `flatcraft-path::knife`:
//! a way in to each path, an arc round each corner, and a new start at
//! each corner it lifts at. The laps and the overcut are in the plan.

use std::f64::consts::{FRAC_PI_2, PI, SQRT_2};

use flatcraft_core::device_grid::DeviceGrid;
use flatcraft_core::document::Tool;
use flatcraft_core::limits::{MAX_CORNER_OVERSHOOT_MM, MAX_HOST_OFFSET_MM};
use flatcraft_device::{JobFacts, KnifeCompensation, PlotterProfile};
use flatcraft_path::knife::HOLE_LEAD_IN_RADIUS_MM;
use flatcraft_path::plan::CORNER_DEG;
use flatcraft_path::{Toolpath, ToolpathKind};
use kurbo::{Point, Vec2};

use super::state::FrozenStep;
use crate::cutlog::Calibration;

/// The file keeps a point in whole micrometres: so far off is each
/// coordinate, with some room for the last bits.
const OFF_MM: f64 = 0.000_51;

/// What that does to the length of one move: both ends move.
pub(super) const MOVE_OFF_MM: f64 = 2.0 * SQRT_2 * OFF_MM;

/// The last bits of a sum.
const EPS: f64 = 1e-3;

/// Whether the drawn length in the bytes (`f`) and on the card is that of
/// the step's plan, `paths`, and the plan has the card's passes. `grid` is
/// that of the step's medium in the preset `then`.
pub(super) fn is_the_plans(
    f: &JobFacts,
    s: &FrozenStep,
    paths: &[Toolpath],
    grid: &DeviceGrid,
    then: &PlotterProfile,
) -> bool {
    let passes = paths
        .iter()
        .map(|t| t.pass.saturating_add(t.laps.max(1) - 1))
        .max();
    if passes != Some(s.summary.passes) || !paths.iter().all(has_its_laps) {
        return false;
    }
    let card_mm = s.summary.cut_mm;
    match host_offset_mm(s, then) {
        None => as_drawn(paths, grid).holds(f.drawn) && as_planned(paths).holds(card_mm),
        Some(d) => {
            let (bytes, card) = with_the_holder(paths, grid, d, f.strokes);
            bytes.holds(f.drawn) && card.holds(card_mm) && is_the_cards(f.drawn, card_mm, grid)
        }
    }
}

/// The offset host compensation cut step `s` with, `None` for a step it
/// did not touch. Of an offset series the largest.
pub(super) fn host_offset_mm(s: &FrozenStep, then: &PlotterProfile) -> Option<f64> {
    host_offsets_mm(s, then).map(|[_, most]| most)
}

/// [`host_offset_mm`], of an offset series the smallest: which of its tiles
/// the alignment cut was made for is not in the file.
pub(super) fn least_host_offset_mm(s: &FrozenStep, then: &PlotterProfile) -> Option<f64> {
    host_offsets_mm(s, then).map(|[least, _]| least)
}

/// The smallest and the largest offset.
fn host_offsets_mm(s: &FrozenStep, then: &PlotterProfile) -> Option<[f64; 2]> {
    let KnifeCompensation::Host { offset_mm, .. } = then.knife_compensation else {
        return None;
    };
    // The step's blade may have an offset of its own.
    let offset_mm = s.offset_mm.unwrap_or(offset_mm);
    if s.tool.tool() == Tool::Pen {
        return None;
    }
    let tiles = match s.calibration() {
        Some(Calibration::OffsetSeries { offsets_mm }) => &offsets_mm[..],
        Some(Calibration::Cross { .. }) | None => &[],
    };
    let of = |pick: fn(f64, f64) -> f64| {
        let picked = tiles.iter().fold(offset_mm, |a, b| pick(a, *b));
        picked.min(MAX_HOST_OFFSET_MM)
    };
    Some([of(f64::min), of(f64::max)])
}

/// A length, and how much less or more it may be.
#[derive(Debug, Clone, Copy, Default)]
struct Length {
    is: f64,
    less: f64,
    more: f64,
}

impl Length {
    fn holds(&self, v: f64) -> bool {
        (self.is - self.less - EPS..=self.is + self.more + EPS).contains(&v)
    }
}

fn length(points: &[Point]) -> f64 {
    points.windows(2).map(|w| w[0].distance(w[1])).sum()
}

/// Whether the points of `t` are as many laps as it says, and an overcut of
/// at most one more (`flatcraft-path::overcut`). Only a closed path has
/// laps.
fn has_its_laps(t: &Toolpath) -> bool {
    if !t.closed {
        return t.laps == 1;
    }
    let lap = length(t.lap());
    let off = MOVE_OFF_MM * t.points.len() as f64 * f64::from(t.laps + 1) + EPS;
    let laps = f64::from(t.laps);
    (laps * lap - off..=(laps + 1.0) * lap + off).contains(&length(&t.points))
}

/// The bytes of a plan that is drawn as it is, in units: each of its points
/// as the emitter rounds it. A path that rounds to one point has no length
/// here and is not in the bytes.
fn as_drawn(paths: &[Toolpath], grid: &DeviceGrid) -> Length {
    let mut sum = Length::default();
    for t in paths {
        let units: Vec<Point> = t.points.iter().map(|p| grid.rounded_units(*p)).collect();
        sum.is += length(&units);
        // A coordinate right between two units may have gone the other
        // way: one unit, on the move before and the move after.
        for p in &t.points {
            let off = Vec2::new(OFF_MM, OFF_MM);
            let (a, b) = (grid.rounded_units(*p - off), grid.rounded_units(*p + off));
            let either = f64::from(u8::from(a.x != b.x) + u8::from(a.y != b.y));
            sum.less += 2.0 * either;
            sum.more += 2.0 * either;
        }
    }
    sum
}

/// The card of such a plan, in mm.
fn as_planned(paths: &[Toolpath]) -> Length {
    let off = MOVE_OFF_MM * paths.iter().map(|t| t.points.len()).sum::<usize>() as f64;
    Length {
        is: paths.iter().map(|t| length(&t.points)).sum(),
        less: off,
        more: off,
    }
}

/// The bytes (in units) and the card (in mm) of a plan cut with host
/// compensation of `d` mm, in `strokes` separate lines.
fn with_the_holder(
    paths: &[Toolpath],
    grid: &DeviceGrid,
    d: f64,
    strokes: usize,
) -> (Length, Length) {
    let scale = (grid.scale.x, grid.scale.y);
    // One device unit in mm.
    let unit = 1.0 / (grid.units_per_mm * scale.0.min(scale.1));
    // The way in to a path (`Knife::align`): the lead-in runs up to 8
    // offsets after a turn of at most a quarter, the hole's arc is a
    // quarter after a turn of at most a half. Points on whole units make
    // an arc up to the root of 2 longer: that is a staircase round it.
    let way_in = (8.0 * d + SQRT_2 * FRAC_PI_2 * d)
        .max(SQRT_2 * (PI * d + FRAC_PI_2 * (d + HOLE_LEAD_IN_RADIUS_MM)))
        + 3.0 * unit;

    let (mut units, mut mm) = (Length::default(), Length::default());
    let (mut surely_drawn, mut corners) = (0usize, 0usize);
    for t in paths {
        let is = length(&t.points);
        mm.is += is;
        units.is += t
            .points
            .windows(2)
            .map(|w| grid.to_units(w[0]).distance(grid.to_units(w[1])))
            .sum::<f64>();
        let off = MOVE_OFF_MM * t.points.len() as f64;
        surely_drawn += usize::from(is > 4.0 * unit);
        let turns = turns(&t.points);
        let turned: f64 = turns.iter().sum();
        // Rounding moves a point to a unit beside it, and drops points
        // that would push the blade (`round_runs`): up to 2 units inside
        // each turn and at both ends.
        mm.less += is.min((2.6 * turned + 4.0) * unit) + off;
        // Rounding makes a move at most a diagonal of a unit longer, and a
        // short one a staircase.
        let rounded: f64 = t
            .points
            .windows(2)
            .map(|w| (SQRT_2 * unit).min((SQRT_2 - 1.0) * w[0].distance(w[1])))
            .sum();
        mm.more += rounded + off;
        if t.kind == ToolpathKind::Alignment {
            continue;
        }
        // The arc round every corner.
        // An open path has no waste beside it: the blade only turns there.
        let start = if t.closed {
            way_in
        } else {
            SQRT_2 * PI * d + 3.0 * unit
        };
        mm.more += start + turned * (SQRT_2 * d + 4.0 / PI * unit);
        if t.closed {
            let corner = (CORNER_DEG - 0.5).to_radians();
            corners += turns.iter().filter(|a| **a >= corner).count();
        }
    }
    // At a corner it lifts at, the knife runs past it and starts anew. The
    // bytes say how often: more lines than paths.
    let lifts = strokes.saturating_sub(surely_drawn).min(corners);
    mm.more += lifts as f64 * (MAX_CORNER_OVERSHOOT_MM + way_in);

    let per_mm = grid.units_per_mm * scale.0.max(scale.1);
    units.less = mm.less * per_mm;
    units.more = mm.more * per_mm;
    (units, mm)
}

/// Whether the bytes draw the card's `mm`. Under host compensation the card
/// has the way of the holder, on whole units already (`round_runs`), so
/// both are one length. Only a preset that scales its axes apart leaves
/// room: it depends on the direction.
fn is_the_cards(units: f64, mm: f64, grid: &DeviceGrid) -> bool {
    let (x, y) = (grid.scale.x, grid.scale.y);
    let mm = mm * grid.units_per_mm;
    (mm * x.min(y) - EPS..=mm * x.max(y) + EPS).contains(&units)
}

/// How far the line turns at each of its points, in radians.
fn turns(points: &[Point]) -> Vec<f64> {
    let moves: Vec<Vec2> = points
        .windows(2)
        .map(|w| w[1] - w[0])
        .filter(|v| v.hypot() > 0.0)
        .collect();
    moves
        .windows(2)
        .map(|v| v[0].cross(v[1]).atan2(v[0].dot(v[1])).abs())
        .collect()
}
