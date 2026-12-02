//! Snapping: where a dragged box (or a point) lands next to the grid, other
//! objects, the mat edges and, later, equal gaps and matching sizes.
//!
//! The core is pure: kurbo boxes and millimetres in, offsets and the matches
//! to draw out. It knows nothing of egui or of the window's `Snapshot`, so
//! the canvas and any other caller (such as a drawing tool with its own
//! points) can use it alike.
//!
//! The rules, per axis (x and y snap on their own; a drag can snap on x, on
//! y, on both or on neither):
//!
//! - Every pair of a moving line and a target line has the distance
//!   `target - moving`. Pairs with `|distance| <= tolerance_mm` match, when
//!   the target's kind is switched on (`Targets`).
//! - The pair with the smallest `|distance|` wins, and its distance is the
//!   offset of the axis. The nearest wins over the order of kinds.
//! - A tie (within `1e-6` mm of the same `|distance|`) with the same signed
//!   offset keeps both. With opposite signs the kind decides, in the order
//!   of `Kind` (object edges, object centres, equal spacing, matching sizes,
//!   mat edges, grid), then the smaller target coordinate (left or up).
//! - After the winning offset, every pair whose distance is within `1e-6` of
//!   it is a match too: all lines that line up with the same move show.
//! - Nothing is sticky: each call starts from the raw position.
//!
//! Grid lines are only the printed ones, inside `0..=width` and
//! `0..=height`. Mat edges are the cutting area.

use kurbo::{Point, Rect, Vec2};
use serde::{Deserialize, Serialize};

/// Two values closer than this are the same.
const EPS: f64 = 1e-6;

/// The axis of a line: an x-line is vertical (at an x), a y-line horizontal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Axis {
    X,
    Y,
}

/// What a target line comes from. The declaration order is the tie order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Kind {
    ObjectEdge,
    ObjectCentre,
    EqualSpacing,
    MatchingSize,
    MatEdge,
    Grid,
}

/// A line of the moving box: left or top, centre or middle, right or bottom.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Feature {
    Start,
    Centre,
    End,
}

/// The six target switches. All on by default.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Targets {
    pub grid: bool,
    pub object_centres: bool,
    pub object_edges: bool,
    pub mat_edges: bool,
    pub equal_spacing: bool,
    pub matching_sizes: bool,
}

impl Default for Targets {
    fn default() -> Self {
        Self {
            grid: true,
            object_centres: true,
            object_edges: true,
            mat_edges: true,
            equal_spacing: true,
            matching_sizes: true,
        }
    }
}

impl Targets {
    /// Whether lines of this kind may catch.
    pub fn allows(&self, k: Kind) -> bool {
        match k {
            Kind::ObjectEdge => self.object_edges,
            Kind::ObjectCentre => self.object_centres,
            Kind::EqualSpacing => self.equal_spacing,
            Kind::MatchingSize => self.matching_sizes,
            Kind::MatEdge => self.mat_edges,
            Kind::Grid => self.grid,
        }
    }
}

/// An object or group whose box gives target lines.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Candidate {
    pub id: u64,
    pub bounds: Rect,
    /// No group above it is a candidate (equal spacing uses only these).
    pub outermost: bool,
}

/// The printed grid: lines every `step_mm` from 0,0 up to its size.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Grid {
    pub step_mm: f64,
    pub width_mm: f64,
    pub height_mm: f64,
}

/// Where a target line comes from, for the feedback.
#[derive(Debug, Clone, PartialEq)]
pub enum Source {
    None,
    Object(u64),
    Gaps(Vec<Gap>),
    Size { value: f64, ids: Vec<u64> },
}

/// A gap on `axis` from `from` to `to`; `across` is the shared range on the
/// other axis, where its marker is drawn.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Gap {
    pub axis: Axis,
    pub from: f64,
    pub to: f64,
    pub across: (f64, f64),
}

/// A target line at `at` on its axis.
#[derive(Debug, Clone, PartialEq)]
pub struct Line {
    pub at: f64,
    pub kind: Kind,
    pub source: Source,
}

/// A line of the moving box at `at` on its axis.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Moving {
    pub feature: Feature,
    pub at: f64,
}

/// A moving line that sits on a target line after the snap.
#[derive(Debug, Clone, PartialEq)]
pub struct Match {
    pub axis: Axis,
    pub moving: Feature,
    pub line: Line,
}

/// The snap of one axis: the offset to add, and what lines up.
#[derive(Debug, Clone, PartialEq)]
pub struct AxisSnap {
    pub offset: f64,
    pub matches: Vec<Match>,
}

/// The snap of both axes. An axis without a snap is `None`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Snapped {
    pub x: Option<AxisSnap>,
    pub y: Option<AxisSnap>,
}

impl Snapped {
    /// The move to add (0 on an axis without a snap).
    pub fn offset(&self) -> Vec2 {
        Vec2::new(
            self.x.as_ref().map_or(0.0, |s| s.offset),
            self.y.as_ref().map_or(0.0, |s| s.offset),
        )
    }

    /// Every match, x first.
    pub fn matches(&self) -> impl Iterator<Item = &Match> {
        self.x
            .iter()
            .chain(self.y.iter())
            .flat_map(|s| s.matches.iter())
    }
}

/// The target lines that do not change during a drag: the edges and
/// centres of the candidates and the mat edges, sorted per axis.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TargetIndex {
    candidates: Vec<Candidate>,
    xs: Vec<Line>,
    ys: Vec<Line>,
}

impl TargetIndex {
    /// Builds the index from the candidates and the cutting area.
    pub fn new(candidates: Vec<Candidate>, area: Option<Rect>) -> Self {
        let mut xs = Vec::with_capacity(candidates.len() * 3 + 2);
        let mut ys = Vec::with_capacity(candidates.len() * 3 + 2);
        for c in &candidates {
            let b = c.bounds.abs();
            let centre = b.center();
            let src = || Source::Object(c.id);
            for (at, kind) in [
                (b.x0, Kind::ObjectEdge),
                (centre.x, Kind::ObjectCentre),
                (b.x1, Kind::ObjectEdge),
            ] {
                xs.push(Line {
                    at,
                    kind,
                    source: src(),
                });
            }
            for (at, kind) in [
                (b.y0, Kind::ObjectEdge),
                (centre.y, Kind::ObjectCentre),
                (b.y1, Kind::ObjectEdge),
            ] {
                ys.push(Line {
                    at,
                    kind,
                    source: src(),
                });
            }
        }
        if let Some(a) = area.map(|a| a.abs()) {
            for at in [a.x0, a.x1] {
                xs.push(Line {
                    at,
                    kind: Kind::MatEdge,
                    source: Source::None,
                });
            }
            for at in [a.y0, a.y1] {
                ys.push(Line {
                    at,
                    kind: Kind::MatEdge,
                    source: Source::None,
                });
            }
        }
        xs.sort_by(|a, b| a.at.total_cmp(&b.at));
        ys.sort_by(|a, b| a.at.total_cmp(&b.at));
        Self { candidates, xs, ys }
    }

    /// The stored lines of `axis` in `[at - reach, at + reach]`, sorted.
    pub fn lines_near(&self, axis: Axis, at: f64, reach: f64) -> &[Line] {
        let lines = match axis {
            Axis::X => &self.xs,
            Axis::Y => &self.ys,
        };
        let lo = lines.partition_point(|l| l.at < at - reach);
        let hi = lines.partition_point(|l| l.at <= at + reach);
        &lines[lo..hi.max(lo)]
    }

    /// The candidates the index was built from.
    pub fn candidates(&self) -> &[Candidate] {
        &self.candidates
    }

    /// No lines at all: no candidates and no area.
    pub fn is_empty(&self) -> bool {
        self.xs.is_empty() && self.ys.is_empty()
    }
}

/// Everything a snap looks at in one frame.
#[derive(Debug, Clone, Copy)]
pub struct Scene<'a> {
    pub index: &'a TargetIndex,
    /// The printed grid, when it is shown and its pitch counts.
    pub grid: Option<Grid>,
    pub targets: Targets,
    /// The snap distance in millimetres at the current zoom.
    pub tolerance_mm: f64,
}

/// Whether grid lines count at this zoom: their pitch on screen must be at
/// least twice the snap distance, or every place would be in reach of one.
pub fn grid_counts(step_mm: f64, px_per_mm: f64, distance_px: f64) -> bool {
    step_mm * px_per_mm >= 2.0 * distance_px
}

/// One candidate pair while an axis is searched.
struct Pair<'l> {
    d: f64,
    moving: Feature,
    line: std::borrow::Cow<'l, Line>,
}

/// Snaps the moving lines of one axis. `extra` holds per-frame lines (equal
/// spacing, matching sizes), each paired only with the moving feature it is
/// for. `None` when nothing is within the tolerance.
pub fn snap_axis(
    axis: Axis,
    moving: &[Moving],
    extra: &[(Feature, Line)],
    scene: &Scene,
) -> Option<AxisSnap> {
    use std::borrow::Cow;

    let tol = scene.tolerance_mm;
    let targets = scene.targets;
    let mut pairs: Vec<Pair> = Vec::new();
    for m in moving {
        for line in scene.index.lines_near(axis, m.at, tol) {
            if targets.allows(line.kind) {
                pairs.push(Pair {
                    d: line.at - m.at,
                    moving: m.feature,
                    line: Cow::Borrowed(line),
                });
            }
        }
        if let (Some(g), true) = (scene.grid, targets.allows(Kind::Grid)) {
            for at in grid_lines(axis, &g, m.at) {
                let d = at - m.at;
                if d.abs() <= tol {
                    pairs.push(Pair {
                        d,
                        moving: m.feature,
                        line: Cow::Owned(Line {
                            at,
                            kind: Kind::Grid,
                            source: Source::None,
                        }),
                    });
                }
            }
        }
        for (feature, line) in extra {
            let d = line.at - m.at;
            if *feature == m.feature && d.abs() <= tol && targets.allows(line.kind) {
                pairs.push(Pair {
                    d,
                    moving: m.feature,
                    line: Cow::Borrowed(line),
                });
            }
        }
    }

    let nearest = pairs.iter().map(|p| p.d.abs()).min_by(f64::total_cmp)?;
    let winner = pairs
        .iter()
        .filter(|p| p.d.abs() <= nearest + EPS)
        .min_by(|a, b| {
            a.line
                .kind
                .cmp(&b.line.kind)
                .then(a.line.at.total_cmp(&b.line.at))
        })?;
    let offset = winner.d;
    let winner_key = (winner.moving, winner.line.kind, winner.line.at);

    let mut matches: Vec<Match> = pairs
        .into_iter()
        .filter(|p| (p.d - offset).abs() <= EPS)
        .map(|p| Match {
            axis,
            moving: p.moving,
            line: p.line.into_owned(),
        })
        .collect();
    // The winner first, then by kind and place.
    matches.sort_by(|a, b| {
        let wa = (a.moving, a.line.kind, a.line.at) == winner_key;
        let wb = (b.moving, b.line.kind, b.line.at) == winner_key;
        wb.cmp(&wa)
            .then(a.line.kind.cmp(&b.line.kind))
            .then(a.line.at.total_cmp(&b.line.at))
    });
    Some(AxisSnap { offset, matches })
}

/// The printed grid lines next to `at` on `axis` (below and above, once).
fn grid_lines(axis: Axis, g: &Grid, at: f64) -> impl Iterator<Item = f64> {
    let end = match axis {
        Axis::X => g.width_mm,
        Axis::Y => g.height_mm,
    };
    let step = g.step_mm;
    let (lo, hi) = if step > 0.0 {
        ((at / step).floor() * step, (at / step).ceil() * step)
    } else {
        (f64::NAN, f64::NAN)
    };
    let inside = move |v: f64| (0.0..=end).contains(&v);
    let first = Some(lo).filter(|v| inside(*v));
    let second = Some(hi).filter(|v| inside(*v) && *v != lo);
    first.into_iter().chain(second)
}

/// The three moving lines of a box on `axis`.
fn box_lines(axis: Axis, r: Rect) -> [Moving; 3] {
    let r = r.abs();
    let (a, b) = match axis {
        Axis::X => (r.x0, r.x1),
        Axis::Y => (r.y0, r.y1),
    };
    [
        Moving {
            feature: Feature::Start,
            at: a,
        },
        Moving {
            feature: Feature::Centre,
            at: (a + b) / 2.0,
        },
        Moving {
            feature: Feature::End,
            at: b,
        },
    ]
}

/// Snaps a moved box: its edges and centre lines to object edges and
/// centres, the mat edges and the grid, each axis on its own.
pub fn snap_move(moving: Rect, scene: &Scene) -> Snapped {
    Snapped {
        x: snap_axis(Axis::X, &box_lines(Axis::X, moving), &[], scene),
        y: snap_axis(Axis::Y, &box_lines(Axis::Y, moving), &[], scene),
    }
}

/// Snaps a point: `snap_move` of the zero-size box at `p`.
pub fn snap_point(p: Point, scene: &Scene) -> Snapped {
    snap_move(Rect::from_points(p, p), scene)
}
