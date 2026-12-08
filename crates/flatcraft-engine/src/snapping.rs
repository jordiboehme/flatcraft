//! Snapping: where a dragged box (or a point) lands next to the grid, other
//! objects, the mat edges, equal gaps in a row or column and, for a
//! resize, the sizes of other objects.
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
//! - A tie (within `SAME_PLACE_MM` of the same `|distance|`) with the same signed
//!   offset keeps both. With opposite signs the kind decides, in the order
//!   of `Kind` (object edges, object centres, equal spacing, matching sizes,
//!   mat edges, grid), then the smaller target coordinate (left or up).
//! - After the winning offset, every pair whose distance is within `SAME_PLACE_MM` of
//!   it is a match too: all lines that line up with the same move show.
//! - Nothing is sticky: each call starts from the raw position.
//!
//! Grid lines are only the printed ones, inside `0..=width` and
//! `0..=height`. Mat edges are the cutting area.
//!
//! Equal spacing (a move only) looks at the row of the moved box: the
//! outermost candidates whose range on the other axis overlaps the box's.
//! The gaps between neighbours there give target lines after the nearest
//! member on one side, before the nearest on the other side, and in the
//! middle between the two (see `spacing_lines`).
//!
//! A resize (see `snap_resize`) snaps only the edges that move: on an axis
//! whose factor can change, the edges not at the anchor. They snap to the
//! same lines as a move, plus matching sizes: for each width (x) or height
//! (y) of a candidate, the place where the edge gives the box that size.
//! Each axis snaps on its own, unless the stretch keeps the shape: then the
//! nearer axis decides the factor of both. When both edges of an axis move
//! (about the centre), the nearer one decides and the other mirrors it. A
//! snap that would need a factor below the minimum is not taken.
//!
//! The candidates come from the object tree (see `candidates`): every leaf
//! that is not dragged, and every group without a dragged member, with the
//! box of its target leaves. Those on screen when the drag starts count.

use std::collections::{BTreeMap, BTreeSet};

use flatcraft_core::document::ObjectId;
use flatcraft_core::nodes::Tree;
use kurbo::{Point, Rect, Vec2};
use serde::{Deserialize, Serialize};

/// Two values closer than this are the same.
const EPS: f64 = 1e-6;

/// Two snap offsets or lines closer than this (mm) are one place: far
/// below one device unit (0.05 mm on the Cameo), and far above the float
/// noise an import leaves on coordinates (an edge at 69.9999989 for 70).
pub const SAME_PLACE_MM: f64 = 1e-4;

/// A gap narrower than this is touching, not spacing.
pub const MIN_GAP_MM: f64 = 0.01;

/// Equal spacing looks at no more than this many row members, the nearest.
pub const MAX_ROW: usize = 200;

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
/// centres of the candidates and the mat edges, sorted per axis. It also
/// keeps the outermost candidates' boxes sorted by `x0` and by `y0`, so a
/// frame reads a row or a column for equal spacing without sorting, and
/// the candidates' widths and heights sorted and unique, so a frame finds
/// the matching sizes near an edge with a binary search.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TargetIndex {
    candidates: Vec<Candidate>,
    xs: Vec<Line>,
    ys: Vec<Line>,
    by_x0: Vec<Rect>,
    by_y0: Vec<Rect>,
    widths: Vec<Size>,
    heights: Vec<Size>,
}

/// One size of the index and every candidate that has it.
#[derive(Debug, Clone, PartialEq)]
struct Size {
    value: f64,
    ids: Vec<u64>,
}

/// The sizes, sorted, with values within `SAME_PLACE_MM` as one (the
/// first), so import noise does not split one size in two. A size of about
/// 0 is left out: it could only be reached with a factor of 0.
fn unique_sizes(mut sizes: Vec<(f64, u64)>) -> Vec<Size> {
    sizes.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    let mut out: Vec<Size> = Vec::new();
    for (value, id) in sizes.into_iter().filter(|s| s.0 > EPS) {
        match out.last_mut() {
            Some(last) if value - last.value <= SAME_PLACE_MM => {
                if !last.ids.contains(&id) {
                    last.ids.push(id);
                }
            }
            _ => out.push(Size {
                value,
                ids: vec![id],
            }),
        }
    }
    for s in &mut out {
        s.ids.sort_unstable();
    }
    out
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
        let outer: Vec<Rect> = candidates
            .iter()
            .filter(|c| c.outermost)
            .map(|c| c.bounds.abs())
            .collect();
        let mut by_x0 = outer.clone();
        by_x0.sort_by(|a, b| a.x0.total_cmp(&b.x0));
        let mut by_y0 = outer;
        by_y0.sort_by(|a, b| a.y0.total_cmp(&b.y0));
        let size = |f: fn(&Rect) -> f64| {
            unique_sizes(
                candidates
                    .iter()
                    .map(|c| (f(&c.bounds.abs()), c.id))
                    .collect(),
            )
        };
        let widths = size(Rect::width);
        let heights = size(Rect::height);
        Self {
            candidates,
            xs,
            ys,
            by_x0,
            by_y0,
            widths,
            heights,
        }
    }

    /// The stored lines of `axis` in `[at - reach, at + reach]`, sorted.
    pub fn lines_near(&self, axis: Axis, at: f64, reach: f64) -> &[Line] {
        let lines = match axis {
            Axis::X => &self.xs,
            Axis::Y => &self.ys,
        };
        // A reach below 0 would put `hi` before `lo` (see `size_lines`).
        debug_assert!(reach >= 0.0, "reach {reach}");
        let lo = lines.partition_point(|l| l.at < at - reach);
        let hi = lines.partition_point(|l| l.at <= at + reach);
        &lines[lo..hi]
    }

    /// The row of `moving` on `axis` by the rule equal spacing uses: the
    /// outermost candidates whose range on the other axis overlaps the
    /// box's, at most `MAX_ROW` of them, the nearest along `axis`, in
    /// start order.
    pub fn row(&self, axis: Axis, moving: Rect) -> Vec<Rect> {
        let (span, cross) = ranges(axis, &moving.abs());
        let sorted = match axis {
            Axis::X => &self.by_x0,
            Axis::Y => &self.by_y0,
        };
        row_near(axis, span, cross, sorted)
            .0
            .into_iter()
            .map(|(on, across)| match axis {
                Axis::X => Rect::new(on.0, across.0, on.1, across.1),
                Axis::Y => Rect::new(across.0, on.0, across.1, on.1),
            })
            .collect()
    }

    /// The candidates the index was built from.
    pub fn candidates(&self) -> &[Candidate] {
        &self.candidates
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
        .filter(|p| p.d.abs() <= nearest + SAME_PLACE_MM)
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
        .filter(|p| (p.d - offset).abs() <= SAME_PLACE_MM)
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

/// The range of `r` on `axis`, and its range on the other axis.
fn ranges(axis: Axis, r: &Rect) -> ((f64, f64), (f64, f64)) {
    match axis {
        Axis::X => ((r.x0, r.x1), (r.y0, r.y1)),
        Axis::Y => ((r.y0, r.y1), (r.x0, r.x1)),
    }
}

/// The shared part of two ranges (may be empty).
fn shared(a: (f64, f64), b: (f64, f64)) -> (f64, f64) {
    (a.0.max(b.0), a.1.min(b.1))
}

/// A row member: its range on the axis, then on the other axis.
type Member = ((f64, f64), (f64, f64));

/// The row next to a box with range `span` on `axis` and `cross` on the
/// other axis, in start order, read from `sorted` (boxes sorted by their
/// start on `axis`). It starts at the box centre and takes the nearer
/// member (by its centre) on either side until it holds `MAX_ROW`, so the
/// members are still each other's neighbours and a frame does not scan
/// every candidate. Also returns how many boxes it looked at.
fn row_near(
    axis: Axis,
    span: (f64, f64),
    cross: (f64, f64),
    sorted: &[Rect],
) -> (Vec<Member>, usize) {
    let centre = (span.0 + span.1) / 2.0;
    // Overlap by more than EPS; a zero-length box (a point) counts when it
    // lies inside a member's range.
    let in_row = |m: &Member| m.1.0 < cross.1 - EPS && m.1.1 > cross.0 + EPS;
    let dist = |m: &Member| ((m.0.0 + m.0.1) / 2.0 - centre).abs();
    let mid = sorted.partition_point(|r| ranges(axis, r).0.0 < centre);
    let mut visited = 0;
    // Walk down from the centre for the members before it, up for those
    // after it, skipping boxes of other rows.
    let mut down = mid;
    let mut up = mid;
    let mut next_down = |visited: &mut usize| {
        while down > 0 {
            down -= 1;
            *visited += 1;
            let m = ranges(axis, &sorted[down]);
            if in_row(&m) {
                return Some(m);
            }
        }
        None
    };
    let mut left = next_down(&mut visited);
    let mut next_up = |visited: &mut usize| {
        while up < sorted.len() {
            let m = ranges(axis, &sorted[up]);
            up += 1;
            *visited += 1;
            if in_row(&m) {
                return Some(m);
            }
        }
        None
    };
    let mut right = next_up(&mut visited);
    let mut before: Vec<Member> = Vec::new();
    let mut after: Vec<Member> = Vec::new();
    while before.len() + after.len() < MAX_ROW {
        match (left, right) {
            (Some(l), Some(r)) if dist(&l) <= dist(&r) => {
                before.push(l);
                left = next_down(&mut visited);
            }
            (Some(l), None) => {
                before.push(l);
                left = next_down(&mut visited);
            }
            (_, Some(r)) => {
                after.push(r);
                right = next_up(&mut visited);
            }
            (None, None) => break,
        }
    }
    before.reverse();
    before.extend(after);
    (before, visited)
}

/// The equal spacing lines of one frame on `axis`, each with the moving
/// feature it is for: `Start` after the nearest row member before the box
/// and in the middle between two members, `End` before the nearest member
/// after it. Each line's source holds every gap of its value in the row,
/// the ones there and the ones the line makes.
///
/// The row is the outermost candidates whose range on the other axis
/// overlaps the box's by more than `1e-6` (a point counts when it lies
/// inside that range), at most `MAX_ROW` of them, the nearest along `axis`.
/// A gap is the space between two neighbours in start order that do not
/// overlap; gaps under `MIN_GAP_MM` do not count, and equal gaps (within
/// `SAME_PLACE_MM`, so import noise does not split them) are one value. The middle counts when the box fits with at least
/// `MIN_GAP_MM` on each side, even with no such gap yet.
pub fn spacing_lines(axis: Axis, moving: Rect, index: &TargetIndex) -> Vec<(Feature, Line)> {
    let (span, cross) = ranges(axis, &moving.abs());
    let sorted = match axis {
        Axis::X => &index.by_x0,
        Axis::Y => &index.by_y0,
    };
    let (row, _) = row_near(axis, span, cross, sorted);
    let centre = (span.0 + span.1) / 2.0;

    let mut gaps: Vec<Gap> = row
        .windows(2)
        .filter_map(|w| {
            let (a, b) = (w[0], w[1]);
            (b.0.0 - a.0.1 >= MIN_GAP_MM).then(|| Gap {
                axis,
                from: a.0.1,
                to: b.0.0,
                across: shared(a.1, b.1),
            })
        })
        .collect();
    gaps.sort_by(|a, b| a.from.total_cmp(&b.from));
    let mut values: Vec<f64> = gaps.iter().map(|g| g.to - g.from).collect();
    values.sort_by(f64::total_cmp);
    values.dedup_by(|b, a| (*b - *a).abs() <= SAME_PLACE_MM);

    // The nearest member before the box (largest end not past the centre)
    // and after it (smallest start not before the centre).
    let before = row
        .iter()
        .filter(|r| r.0.1 <= centre)
        .max_by(|a, b| a.0.1.total_cmp(&b.0.1));
    let after = row
        .iter()
        .filter(|r| r.0.0 >= centre)
        .min_by(|a, b| a.0.0.total_cmp(&b.0.0));

    let source = |value: f64, made: &[Gap]| {
        let mut all: Vec<Gap> = gaps
            .iter()
            .filter(|g| (g.to - g.from - value).abs() <= SAME_PLACE_MM)
            .copied()
            .chain(made.iter().copied())
            .collect();
        all.sort_by(|a, b| a.from.total_cmp(&b.from));
        Source::Gaps(all)
    };
    let line = |at: f64, source: Source| Line {
        at,
        kind: Kind::EqualSpacing,
        source,
    };
    let width = span.1 - span.0;
    let mut out: Vec<(Feature, Line)> = Vec::new();

    // The middle between the two neighbours.
    let middle = before.zip(after).and_then(|(l, r)| {
        let g = (r.0.0 - l.0.1 - width) / 2.0;
        (g >= MIN_GAP_MM).then_some((l, r, g))
    });
    if let Some((l, r, g)) = middle {
        let start = l.0.1 + g;
        let made = [
            Gap {
                axis,
                from: l.0.1,
                to: start,
                across: shared(l.1, cross),
            },
            Gap {
                axis,
                from: start + width,
                to: r.0.0,
                across: shared(r.1, cross),
            },
        ];
        out.push((Feature::Start, line(start, source(g, &made))));
    }
    // A gap value the middle already makes is that same place.
    let is_middle = |g: f64| middle.is_some_and(|(_, _, m)| (g - m).abs() <= SAME_PLACE_MM);

    for &g in values.iter().filter(|g| !is_middle(**g)) {
        if let Some(l) = before {
            let made = [Gap {
                axis,
                from: l.0.1,
                to: l.0.1 + g,
                across: shared(l.1, cross),
            }];
            out.push((Feature::Start, line(l.0.1 + g, source(g, &made))));
        }
        if let Some(r) = after {
            let made = [Gap {
                axis,
                from: r.0.0 - g,
                to: r.0.0,
                across: shared(r.1, cross),
            }];
            out.push((Feature::End, line(r.0.0 - g, source(g, &made))));
        }
    }
    out
}

/// Snaps a moved box: its edges and centre lines to object edges and
/// centres, equal gaps in its row or column, the mat edges and the grid,
/// each axis on its own.
pub fn snap_move(moving: Rect, scene: &Scene) -> Snapped {
    let axis = |a: Axis| {
        let extra = if scene.targets.equal_spacing {
            spacing_lines(a, moving, scene.index)
        } else {
            Vec::new()
        };
        snap_axis(a, &box_lines(a, moving), &extra, scene)
    };
    Snapped {
        x: axis(Axis::X),
        y: axis(Axis::Y),
    }
}

/// Snaps a point: `snap_move` of the zero-size box at `p`.
pub fn snap_point(p: Point, scene: &Scene) -> Snapped {
    snap_move(Rect::from_points(p, p), scene)
}

/// Snaps the free corner of a box being drawn from `anchor`: the box edge
/// the corner is on goes to object edges and centres, the mat edges and the
/// grid, and its size to the sizes of other objects (half sizes when the
/// box grows from its centre). Each axis on its own.
pub fn snap_corner(anchor: Point, corner: Point, centre: bool, scene: &Scene) -> Snapped {
    let axis = |a: Axis| {
        let (at, from) = match a {
            Axis::X => (corner.x, anchor.x),
            Axis::Y => (corner.y, anchor.y),
        };
        let feature = if at < from {
            Feature::Start
        } else {
            Feature::End
        };
        let extra: Vec<(Feature, Line)> =
            size_lines(a, at, from, centre, scene.tolerance_mm, scene.index)
                .into_iter()
                .map(|l| (feature, l))
                .collect();
        snap_axis(a, &[Moving { feature, at }], &extra, scene)
    };
    Snapped {
        x: axis(Axis::X),
        y: axis(Axis::Y),
    }
}

/// A handle drag as `canvas::stretch` gives it, before the snap: the box at
/// the press, the fixed point, the raw factors, and which axes the handle
/// changes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Resize {
    pub start: Rect,
    pub anchor: Point,
    pub fx: f64,
    pub fy: f64,
    /// The stretch keeps the shape: the drag's Keep rule (Keep aspect,
    /// flipped by Shift, or a turn that is not a multiple of 90 degrees).
    /// Not `fx == fy`, which a side drag without Keep can also give.
    pub uniform: bool,
    /// The box scales about its centre (Option or Alt). An axis whose
    /// anchor lies in the middle of the box (the other axis of a side
    /// handle that keeps the shape) uses half sizes (`S / 2`) on its own,
    /// so callers pass the drag's flag and need not work this out.
    pub centre: bool,
    pub moves_x: bool,
    pub moves_y: bool,
    /// The smallest factor a drag may give.
    pub min_factor: f64,
}

/// The snapped factors and what lines up at them, x first; the match that
/// decided comes first.
#[derive(Debug, Clone, PartialEq)]
pub struct ResizeSnap {
    pub fx: f64,
    pub fy: f64,
    pub matches: Vec<Match>,
}

/// The matching size lines for a moving edge at `edge` of an axis whose
/// fixed point is `anchor`: one line per width (x) or height (y) of the
/// candidates, at `anchor + sign(edge - anchor) * S`, or `* S / 2` when the
/// box scales about its centre on this axis. Only the sizes whose line is
/// within `reach` of `edge` are read (a binary search in the sorted sizes).
/// Each line names every candidate of its size.
pub fn size_lines(
    axis: Axis,
    edge: f64,
    anchor: f64,
    centre: bool,
    reach: f64,
    index: &TargetIndex,
) -> Vec<Line> {
    let span = (edge - anchor).abs();
    if span <= 1e-9 {
        return Vec::new();
    }
    let sign = (edge - anchor).signum();
    let k = if centre { 0.5 } else { 1.0 };
    let sizes = match axis {
        Axis::X => &index.widths,
        Axis::Y => &index.heights,
    };
    // A reach below 0 would put `hi` before `lo`. The tolerance never is:
    // `SnapPrefs::distance` is at least 2 px, and the zoom is above 0.
    debug_assert!(reach >= 0.0, "reach {reach}");
    let lo = sizes.partition_point(|s| s.value * k < span - reach);
    let hi = sizes.partition_point(|s| s.value * k <= span + reach);
    sizes[lo..hi]
        .iter()
        .map(|s| Line {
            at: anchor + sign * s.value * k,
            kind: Kind::MatchingSize,
            source: Source::Size {
                value: s.value,
                ids: s.ids.clone(),
            },
        })
        .collect()
}

/// One axis of a resize.
struct ResizeAxis {
    axis: Axis,
    anchor: f64,
    /// The edges at the press.
    start: (f64, f64),
    factor: f64,
    /// Both edges move about the middle (centre scaling, or the other axis
    /// of a side handle that keeps the shape).
    centre: bool,
}

impl ResizeAxis {
    fn new(axis: Axis, r: &Resize, start: &Rect) -> Self {
        let ((lo, hi), anchor, factor) = match axis {
            Axis::X => ((start.x0, start.x1), r.anchor.x, r.fx),
            Axis::Y => ((start.y0, start.y1), r.anchor.y, r.fy),
        };
        let centre = r.centre || (anchor - (lo + hi) / 2.0).abs() <= 1e-9;
        Self {
            axis,
            anchor,
            start: (lo, hi),
            factor,
            centre,
        }
    }

    /// The edges at `factor` that are not at the anchor.
    fn moving(&self, factor: f64) -> Vec<Moving> {
        let a = self.anchor;
        [(Feature::Start, self.start.0), (Feature::End, self.start.1)]
            .into_iter()
            .map(|(feature, e)| Moving {
                feature,
                at: a + factor * (e - a),
            })
            .filter(|m| (m.at - a).abs() > 1e-9)
            .collect()
    }

    /// Snaps the moving edges at `factor` against `scene`.
    fn snap(&self, factor: f64, scene: &Scene) -> Option<AxisSnap> {
        let moving = self.moving(factor);
        if moving.is_empty() {
            return None;
        }
        let extra: Vec<(Feature, Line)> = if scene.targets.matching_sizes {
            moving
                .iter()
                .flat_map(|m| {
                    size_lines(
                        self.axis,
                        m.at,
                        self.anchor,
                        self.centre,
                        scene.tolerance_mm,
                        scene.index,
                    )
                    .into_iter()
                    .map(|l| (m.feature, l))
                })
                .collect()
        } else {
            Vec::new()
        };
        snap_axis(self.axis, &moving, &extra, scene)
    }

    /// The factor that puts the winning edge on its line, and how far it
    /// moved; `None` when nothing is near or the factor would be too small.
    fn best(&self, scene: &Scene, min_factor: f64) -> Option<(f64, f64, Match)> {
        let snap = self.snap(self.factor, scene)?;
        let winner = snap.matches.first()?.clone();
        let e0 = match winner.moving {
            Feature::Start => self.start.0,
            _ => self.start.1,
        };
        let factor = (winner.line.at - self.anchor) / (e0 - self.anchor);
        (factor.is_finite() && factor >= min_factor).then_some((factor, snap.offset.abs(), winner))
    }
}

/// Snaps a handle drag: the moving edges to the lines of a move (without
/// equal spacing) and to matching sizes. Free, each axis on its own; with
/// `uniform`, the nearer axis decides the factor of both, and the other
/// shows its matches only when it then lies on a line. When both edges of
/// an axis move, the nearer decides and the other mirrors it. A snap that
/// needs a factor below `min_factor` is not taken. `None` when nothing
/// snaps.
pub fn snap_resize(r: &Resize, scene: &Scene) -> Option<ResizeSnap> {
    let start = r.start.abs();
    let x = ResizeAxis::new(Axis::X, r, &start);
    let y = ResizeAxis::new(Axis::Y, r, &start);
    let bx = r.moves_x.then(|| x.best(scene, r.min_factor)).flatten();
    let by = r.moves_y.then(|| y.best(scene, r.min_factor)).flatten();
    let (fx, fy, decided) = if r.uniform {
        let won = match (bx, by) {
            (Some(a), Some(b)) => {
                if b.1 < a.1 {
                    b
                } else {
                    a
                }
            }
            (a, b) => a.or(b)?,
        };
        (won.0, won.0, vec![won.2])
    } else {
        if bx.is_none() && by.is_none() {
            return None;
        }
        let fx = bx.as_ref().map_or(r.fx, |b| b.0);
        let fy = by.as_ref().map_or(r.fy, |b| b.0);
        (fx, fy, bx.into_iter().chain(by).map(|b| b.2).collect())
    };
    // What lines up at the new factors: the pairs that are now on a line.
    let exact = Scene {
        tolerance_mm: SAME_PLACE_MM,
        ..*scene
    };
    let mut matches: Vec<Match> = Vec::new();
    for (ax, f, moves) in [(&x, fx, r.moves_x), (&y, fy, r.moves_y)] {
        if let Some(s) = moves.then(|| ax.snap(f, &exact)).flatten() {
            matches.extend(s.matches);
        }
    }
    // The match that decided comes first.
    let first = |m: &Match| {
        decided.iter().any(|d| {
            d.axis == m.axis
                && d.moving == m.moving
                && d.line.kind == m.line.kind
                && (d.line.at - m.line.at).abs() <= SAME_PLACE_MM
        })
    };
    matches.sort_by_key(|m| !first(m));
    Some(ResizeSnap { fx, fy, matches })
}

/// The candidates of a drag, from the object tree: one per leaf in `boxes`
/// that is not dragged, and one per group (at any depth) that has a leaf in
/// `boxes` and no dragged leaf, with the box of its leaves in `boxes`.
///
/// `boxes` holds every leaf that counts as a target, on screen or not: a
/// group's box is built from all of them, so a group that is partly off
/// screen keeps its true edges and centre. Only then are the candidates
/// whose box does not touch `screen` dropped (`None` keeps them all).
/// Never filter `boxes` by the screen before: that shrinks group boxes.
///
/// `dragged` may name objects or groups. A candidate is outermost when no
/// group above it is a kept candidate. Leaves come first, in the order of
/// `boxes`, then groups in the tree's order.
pub fn candidates(
    tree: &Tree,
    boxes: &[(ObjectId, Rect)],
    dragged: &[ObjectId],
    screen: Option<Rect>,
) -> Vec<Candidate> {
    let mut dragged_leaves: BTreeSet<ObjectId> = BTreeSet::new();
    // Groups that hold a dragged object, or are dragged themselves.
    let mut holds_dragged: BTreeSet<ObjectId> = BTreeSet::new();
    for &d in dragged {
        dragged_leaves.insert(d);
        if tree.is_group(d) {
            holds_dragged.insert(d);
        }
        holds_dragged.extend(tree.ancestors(d));
        for leaf in tree.leaves_of(d) {
            dragged_leaves.insert(leaf);
            holds_dragged.extend(tree.ancestors(leaf));
        }
    }

    let mut leaves: Vec<(ObjectId, Rect)> = Vec::new();
    let mut groups: BTreeMap<ObjectId, Rect> = BTreeMap::new();
    for &(id, r) in boxes {
        if dragged_leaves.contains(&id) {
            continue;
        }
        let r = r.abs();
        leaves.push((id, r));
        for g in tree.ancestors(id) {
            if !holds_dragged.contains(&g) {
                groups.entry(g).and_modify(|b| *b = b.union(r)).or_insert(r);
            }
        }
    }

    let touches = |r: &Rect| {
        screen.is_none_or(|s| {
            let s = s.abs();
            r.x0 <= s.x1 && r.x1 >= s.x0 && r.y0 <= s.y1 && r.y1 >= s.y0
        })
    };
    let kept_groups: BTreeSet<ObjectId> = groups
        .iter()
        .filter(|(_, r)| touches(r))
        .map(|(g, _)| *g)
        .collect();
    let outermost = |id: ObjectId| !tree.ancestors(id).iter().any(|g| kept_groups.contains(g));
    let group_order = tree.groups().iter().map(|g| g.id);
    leaves
        .into_iter()
        .filter(|(_, r)| touches(r))
        .chain(
            group_order
                .filter(|g| kept_groups.contains(g))
                .map(|g| (g, groups[&g])),
        )
        .map(|(id, bounds)| Candidate {
            id: id.0,
            bounds,
            outermost: outermost(id),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_row_looks_at_only_the_boxes_near_the_box() {
        // 5000 in the row, each with a neighbour in another row.
        let mut boxes: Vec<Rect> = (-2500..2500)
            .flat_map(|k| {
                let x = 30.0 * k as f64;
                [
                    Rect::new(x, 0.0, x + 20.0, 20.0),
                    Rect::new(x + 5.0, 100.0, x + 25.0, 120.0),
                ]
            })
            .collect();
        boxes.sort_by(|a, b| a.x0.total_cmp(&b.x0));
        let (row, visited) = row_near(Axis::X, (1.5, 21.5), (0.0, 20.0), &boxes);
        assert_eq!(row.len(), MAX_ROW);
        assert!(visited <= 2 * MAX_ROW + 4, "{visited}");
    }
}
