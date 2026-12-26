//! Where a curve leaves a stem: arches, bowls and the ends they hide.
//!
//! Beside a stem the skeleton of an arch turns towards it, and where the
//! arch leaves near the top of the stem the skeleton has no line to that
//! top at all: the "n", the "u", the "b". The edges tell more. The arch
//! goes on in its own direction until it meets the middle of the stem, and
//! a stem whose edge runs on to a flat end runs on to that end too.
//!
//! ```text
//!      cap
//!    +-----+   ______
//!    |  x  |  /      \     x  end: half a stroke under the cap
//!    |  |  | /  ____  \
//!    |  o-----./    \  \   o  joint: the arch meets the middle of the stem
//!    |  |  |  |      |  |  .  where the arch is read: from here on the
//!    |  |  |  |      |  |     skeleton is drawn
//!    | stem|
//! ```
//!
//! A bar is an arch that leaves the stem level at its end: joint and end
//! are one corner there.

use kurbo::{Point, Vec2};

use super::{Arm, CLEAR, Net, SHARP_REACH, bows::LEAN_DEG, crossing, is_start};
use crate::grid::segment_distance;
use crate::redraw::{Line, Path, RUN, SAME_DEG, STEP, TAPER_DEG, turn};
use crate::skeleton::End;

/// The direction of an arch is read this many stem widths beside the stem:
/// nearer, the skeleton turns towards it.
const ARCH_AT: [f64; 5] = [1.1, 1.4, 1.7, 2.0, 0.8];

/// Beside the stem the skeleton lies at most this many `w` inside the line
/// of the arch...
const DENT: f64 = 0.45;

/// ...and this many outside it.
const BULGE: f64 = 0.1;

/// Where its new line begins, an arch turns less than this, degrees.
const GENTLE_DEG: f64 = 20.0;

/// The skeleton leaves a stem where it lies this many `w` beside its line.
const LEFT: f64 = 0.175;

/// An arch reaches that place within this many `w` of its stem...
const ARCH_REACH: f64 = 3.0;

/// A joint nearer to the end of the stem than this many `w` is that end.
const AT_END: f64 = 0.8;

/// A stem can get this many `w` wider on each side towards its end.
const FLARE: f64 = 0.15;

/// The joint of an arch lies at most this many `w` from the place where the
/// skeleton leaves the stem.
const REACHES: f64 = 1.2;

/// The line of an arch that bends into the top of a stem goes at least this
/// many `w` over the joint there.
const OVER: f64 = 0.5;

/// A new line from a junction to its arch that has more than this share of
/// its direction along the stem can slant across the stem...
const SLANTS: f64 = 0.42;

/// ...and does when it lies less than this many `w` inside the letter...
const SHALLOW: f64 = 0.15;

/// ...and at least this many `w` less than the line from the old junction.
const DEEPER: f64 = 0.2;

/// The cap of a flat end turns this far from the stem at least, degrees: a
/// slanted stem ends level too.
const CAP_DEG: f64 = 35.0;

/// The far corner of a cap lies at most this many stem widths beside the
/// middle of the stem. Where it is wider, the cap belongs to a bar.
const CAP: f64 = 0.85;

/// A stroke that leaves its stem at least this far from it, degrees, is a
/// bar: the two make a corner...
pub(super) const BAR_DEG: f64 = 72.0;

/// ...and it turns less than this from the cap of that stem, degrees: the
/// cap is its outer edge.
const OFF_CAP_DEG: f64 = 35.0;

/// A stroke that turns less than this from an arch, degrees, runs on into it.
const SAME_WAY_DEG: f64 = 40.0;

/// An arch is at most this many times as wide as its stem where it is read.
const THIN: f64 = 1.4;

/// A stem has its end already when the skeleton ends within this many `w`
/// of it.
const HAS_END: f64 = 0.5;

/// The skeleton of a stroke with a wide flat end turns off to one of its
/// corners over at most this many `w`.
const TAIL: f64 = 1.5;

/// How a curve leaves the end of a piece.
#[derive(Debug, Clone, Copy)]
pub(super) struct Arch {
    /// Where it meets the middle of the stem.
    pub joint: Point,
    /// Where the stem ends beyond that, when it runs on.
    pub end: Option<Point>,
    /// From where on the skeleton is drawn, measured along the branch.
    pub from: f64,
    /// How far that is from the end of the piece.
    read: f64,
}

/// An arch that leaves a stem at a junction the stem runs through.
struct Leaving {
    branch: usize,
    /// Whether at the beginning (0) or the end (1) of the branch.
    end: usize,
    /// From where on the skeleton is drawn, measured along the branch, and
    /// the point there.
    from: f64,
    begins: Point,
    /// Where it meets the middle of the stem.
    joint: Point,
}

/// The flat end of a stem.
struct FlatEnd {
    /// The direction of the cap.
    cap: Vec2,
    /// Where the middle of the stem crosses the cap.
    tip: Point,
    /// Whether the letter goes back along the stem after the cap.
    returns: bool,
}

/// A way along a branch, away from a piece or a junction.
#[derive(Clone, Copy)]
struct Way {
    branch: usize,
    /// Where it begins, measured along the branch.
    begin: f64,
    /// Forward (1) or backward (-1).
    dir: f64,
    /// How long it is.
    length: f64,
}

impl Net<'_> {
    /// The place `d` along `way`, measured along its branch. A closed
    /// branch goes on at its other end.
    fn place(&self, way: &Way, d: f64) -> f64 {
        let at = way.begin + way.dir * d;
        if self.s.branches[way.branch].start == End::Loop {
            let total = self.traced[way.branch].path.length();
            if at < 0.0 {
                return at + total;
            } else if at > total {
                return at - total;
            }
        }
        at
    }

    fn path(&self, way: &Way) -> &Path {
        &self.traced[way.branch].path
    }

    /// The way from the end of a piece at `side` to the next piece or the
    /// end of the branch. Whether it ends free.
    fn way_from(&self, side: usize) -> Option<(Way, bool)> {
        let piece = side / 2;
        let branch = self.of_branch.iter().position(|p| p.contains(&piece))?;
        let pieces = &self.of_branch[branch];
        let n = pieces.iter().position(|p| *p == piece)?;
        let run = &self.pieces[piece].run;
        let b = &self.s.branches[branch];
        let total = self.traced[branch].path.length();
        let around = b.start == End::Loop;
        let (length, end) = if is_start(side) {
            match n.checked_sub(1) {
                Some(m) => (run.from - self.pieces[pieces[m]].run.to, None),
                None if around => {
                    let last = pieces[pieces.len() - 1];
                    (run.from + total - self.pieces[last].run.to, None)
                }
                None => (run.from, Some(b.start)),
            }
        } else {
            match pieces.get(n + 1) {
                Some(m) => (self.pieces[*m].run.from - run.to, None),
                None if around => (total - run.to + self.pieces[pieces[0]].run.from, None),
                None => (total - run.to, Some(b.end)),
            }
        };
        let way = Way {
            branch,
            begin: if is_start(side) { run.from } else { run.to },
            dir: if is_start(side) { -1.0 } else { 1.0 },
            length,
        };
        Some((way, end == Some(End::Free)))
    }

    /// The side of the next piece of the branch that faces `side`.
    fn next_side(&self, side: usize) -> Option<usize> {
        let piece = side / 2;
        let branch = self.of_branch.iter().position(|p| p.contains(&piece))?;
        let pieces = &self.of_branch[branch];
        let n = pieces.iter().position(|p| *p == piece)?;
        let around = self.s.branches[branch].start == End::Loop;
        if is_start(side) {
            let before = n.checked_sub(1).or(around.then_some(pieces.len() - 1))?;
            Some(2 * pieces[before] + 1)
        } else {
            let after = pieces.get(n + 1).or(around.then_some(&pieces[0]))?;
            Some(2 * after)
        }
    }

    /// Where `way` first lies more than `off` beside `line`, by the
    /// distance along it, looked for between two such distances.
    fn leaves(&self, way: &Way, line: &Line, off: f64, from: f64, to: f64) -> Option<f64> {
        let step = STEP / 2.0 * self.w;
        let steps = ((to.min(way.length) - from) / step).floor().max(0.0) as usize;
        (0..=steps).map(|k| from + k as f64 * step).find(|d| {
            let p = self.path(way).point(self.place(way, *d));
            line.foot(p).distance(p) > off
        })
    }

    /// The arch that goes along `way` and leaves a stem `width` wide with
    /// the middle `line`: where it meets that middle, where it is read and
    /// how far along `way` that is. Read too near, an arch can lead back
    /// across its own edge: then it is read a little further out. Near the
    /// `end` of the stem it meets it there.
    fn arch_line(
        &self,
        way: &Way,
        line: &Line,
        width: f64,
        end: Option<(Point, Vec2)>,
    ) -> Option<(Point, Line, f64)> {
        let left = self.leaves(way, line, LEFT * self.w, 0.0, f64::INFINITY)?;
        let reach = left + ARCH_REACH * self.w;
        ARCH_AT.iter().find_map(|at| {
            let at = self.leaves(way, line, at * width, left, reach)?;
            let arch = self.arch_read_at(way, at, line, width)?;
            let mut joint = crossing(line, &arch)?;
            if let Some((end, out)) = end
                && (end - joint).dot(out) < AT_END * self.w
            {
                joint = end;
            }
            // The new line goes over into it gently.
            let direct = Line {
                p: arch.p,
                u: (arch.p - joint).normalize(),
            };
            (turn(direct.u, arch.u) < GENTLE_DEG.to_radians()
                && self.only_leaves_out_a_dent(way, (left, at), &direct, &arch, line, width)
                && self.clear(joint, arch.p))
            .then_some((joint, arch, at))
        })
    }

    /// The line of the arch along `way`, read `at` that far along it.
    /// Beside a straight edge that begins at the stem it is a bar and runs
    /// like that edge.
    fn arch_read_at(&self, way: &Way, at: f64, line: &Line, width: f64) -> Option<Line> {
        let place = self.place(way, at);
        let closed = self.s.branches[way.branch].start == End::Loop;
        let u = self.path(way).heading(place, closed, self.w)? * way.dir;
        let p = self.path(way).point(place);
        let u = self.bar_beside(p, u, line, width).unwrap_or(u);
        Some(Line { p, u })
    }

    /// Whether the skeleton `from` one place along `way` to another lies
    /// near the new line `direct` of `arch`: that leaves out the dent beside
    /// the stem, not the top of the arch.
    fn only_leaves_out_a_dent(
        &self,
        way: &Way,
        (from, to): (f64, f64),
        direct: &Line,
        arch: &Line,
        line: &Line,
        width: f64,
    ) -> bool {
        let outside = line.u * arch.u.dot(line.u).signum();
        let steps = ((to - from) / (STEP * self.w)).ceil() as usize;
        (0..steps).all(|k| {
            let q = self.point(way, from + k as f64 * STEP * self.w);
            let by = (q - direct.foot(q)).dot(outside) / self.w;
            line.foot(q).distance(q) < 0.8 * width || (-DENT..=BULGE).contains(&by)
        })
    }

    /// The direction of the straight edges beside `p` that run about like
    /// `u` and lead away from the stem `width` wide with the middle `line`.
    fn bar_beside(&self, p: Point, u: Vec2, line: &Line, width: f64) -> Option<Vec2> {
        let mut sum = Vec2::ZERO;
        for (k, &(a, b)) in self.edges.ends.iter().enumerate() {
            let along = b - a;
            if self.edges.curved[k] || along.hypot() <= RUN * self.w {
                continue;
            }
            let along = along.normalize();
            let along = if along.dot(u) < 0.0 { -along } else { along };
            let begins = |q: Point| line.foot(q).distance(q) <= width;
            if along.dot(u) >= TAPER_DEG.to_radians().cos()
                && begins(a) != begins(b)
                && segment_distance(p, a, b) <= width
            {
                sum += along;
            }
        }
        (sum.hypot() > 0.0).then(|| sum.normalize())
    }

    /// Whether the straight piece from `a` to `b` lies inside the letter,
    /// also beside its inner corners.
    fn clear(&self, a: Point, b: Point) -> bool {
        let steps = (a.distance(b) / (STEP * self.w)).ceil().clamp(1.0, 64.0) as usize;
        (0..=steps).all(|k| {
            let p = a.lerp(b, k as f64 / steps as f64);
            self.edges.depth(p) >= CLEAR * self.w
        })
    }

    /// The flat end of the stem at `side` beyond its piece, in the
    /// direction `out` of its middle `line`: the furthest one that an edge
    /// of the stem leads to.
    fn flat_end(&self, side: usize, line: &Line, out: Vec2) -> Option<FlatEnd> {
        let run = &self.pieces[side / 2].run;
        let own = self.pieces[side / 2].ends[side % 2];
        let mut best: Option<FlatEnd> = None;
        for e in run.end_edges[side % 2].into_iter().chain(run.edges) {
            let Some(flat) = self.cap_after(e, line, out, run.width) else {
                continue;
            };
            // Another stroke on the same line has an end of its own.
            if self.clear(line.foot(own), flat.tip - out * (run.width / 2.0))
                && best
                    .as_ref()
                    .is_none_or(|b| (flat.tip - b.tip).dot(out) > 0.0)
            {
                best = Some(flat);
            }
        }
        best
    }

    /// The flat end that edge `e` of a stem `width` wide leads to, in the
    /// direction `out` of its middle `line`.
    fn cap_after(&self, e: usize, line: &Line, out: Vec2, width: f64) -> Option<FlatEnd> {
        let (a, b) = self.edges.ends[e];
        let along = (b - a).normalize();
        if along.dot(out).abs() < TAPER_DEG.to_radians().cos() {
            return None;
        }
        // Edges are looked at in the direction `out`: the corner at the far
        // end, the cap from there and what follows the cap.
        let forward = along.dot(out) > 0.0;
        let next = |e: usize| self.edges.beside[e][usize::from(forward)];
        let ends = |e: usize| {
            let (a, b) = self.edges.ends[e];
            if forward { (a, b) } else { (b, a) }
        };
        // A slight kink is no corner: many a stem is a little wider at its
        // end.
        let mut last = e;
        let edge = Line { p: a, u: along };
        for _ in 0..self.edges.ends.len() {
            let ((a, b), (c, d)) = (ends(last), ends(next(last)));
            if turn(b - a, d - c) > TAPER_DEG.to_radians()
                || edge.foot(d).distance(d) > FLARE * self.w
            {
                break;
            }
            last = next(last);
        }
        let (corner, to) = ends(next(last));
        let cap = (to - corner).normalize();
        // It crosses the whole stem. That it ends beyond the middle has no
        // test: no made-up letter shows it, but without it the "E" of some
        // fonts with flared strokes loses its corners.
        let inward = line.foot(corner) - corner;
        let beyond = to - line.foot(to);
        if beyond.dot(inward) <= 0.0 || beyond.hypot() < 0.25 * width {
            return None;
        }
        let tip = crossing(line, &Line { p: corner, u: cap })?;
        let (c, d) = ends(next(next(last)));
        let returns = beyond.hypot() <= CAP * width
            && (d - c).normalize().dot(out) < -CAP_DEG.to_radians().cos();
        Some(FlatEnd { cap, tip, returns })
    }

    /// The way along the branch of `arm`, away from its junction, to the
    /// first piece or the other end.
    fn way_of(&self, arm: &Arm) -> Way {
        let total = self.traced[arm.branch].path.length();
        let pieces = &self.of_branch[arm.branch];
        let (begin, dir, length) = if arm.at_start {
            let to = pieces.first().map_or(total, |p| self.pieces[*p].run.from);
            (0.0, 1.0, to)
        } else {
            let to = pieces.last().map_or(0.0, |p| self.pieces[*p].run.to);
            (total, -1.0, total - to)
        };
        Way {
            branch: arm.branch,
            begin,
            dir,
            length,
        }
    }

    fn point(&self, way: &Way, d: f64) -> Point {
        self.path(way).point(self.place(way, d))
    }

    /// Finds the arches: at the ends of pieces that meet nothing, then at
    /// the stems that run through a junction.
    pub(super) fn find_arches(&mut self) {
        self.arches = (0..2 * self.pieces.len())
            .map(|side| self.arch_at(side))
            .collect();
        // Two arches that take the same part of a branch exclude each other.
        for side in 0..self.arches.len() {
            if let Some(next) = self.next_side(side)
                && let (Some(a), Some(b)) = (self.arches[side], self.arches[next])
                && let Some((way, _)) = self.way_from(side)
                && a.read + b.read >= way.length
            {
                self.arches[side] = None;
                self.arches[next] = None;
            }
        }
        self.stops = (0..2 * self.pieces.len())
            .map(|side| self.stop_at(side))
            .collect();
        for j in 0..self.joint.len() {
            if self.joint[j] == j {
                self.move_to_arch(j);
                if self.bows {
                    self.find_arch_at_shoulder(j);
                }
            }
        }
    }

    /// Moves the joint `j` on a stem that runs through it to where its
    /// arch meets the stem.
    fn move_to_arch(&mut self, j: usize) {
        let Some((line, width)) = self.stem_through(j) else {
            return;
        };
        let found = self.leaving(j, &line, width);
        let Some(first) = found.first() else { return };
        if self.crosses(j, &line, width, first.begins) {
            return;
        }
        let old = self.meetings[j].at;
        let sum = found
            .iter()
            .fold(Vec2::ZERO, |sum, f| sum + (f.joint - line.p));
        let good = found
            .iter()
            .all(|f| f.joint.distance(old) <= REACHES * self.w.max(width));
        let at = if good {
            line.p + sum / found.len() as f64
        } else {
            old
        };
        self.meetings[j].at = at;
        for f in found {
            if self.clear(at, f.begins) {
                self.resumes[f.branch][f.end] = Some(f.from);
            }
        }
    }

    /// Finds the second arch of an "m". Its stem does not run through the
    /// joint `j`: the first arch ends there and bends into it. The line of
    /// that one, read beside the stem, still goes far over the joint. The
    /// second one may meet the stem where it likes and as flat as it likes:
    /// it bows from the joint anyway.
    fn find_arch_at_shoulder(&mut self, j: usize) {
        let &[side] = &self.meetings[j].sides[..] else {
            return;
        };
        let (line, width) = (self.straight(side).line, self.straight(side).width);
        // Neither the waist of a "B" nor the leg of an "&" is a stem.
        if line.u.x.abs() > LEAN_DEG.to_radians().sin() {
            return;
        }
        let (at, out) = (self.meetings[j].at, self.out(side, &line));
        let arms = self.arms(j);
        let read = arms.iter().filter(|a| a.side.is_none()).map(|arm| {
            let way = self.way_of(arm);
            let (joint, arch, d) = self.arch_line(&way, &line, width, None)?;
            Some((arm, way, arch, d, (joint - at).dot(out) / self.w))
        });
        let Some([a, b]) = read
            .collect::<Option<Vec<_>>>()
            .and_then(|r| <[_; 2]>::try_from(r).ok())
        else {
            return;
        };
        let (shoulder, (arm, way, arch, d, _)) = if a.4 > b.4 { (a, b) } else { (b, a) };
        // An arch rises from its stem. A stroke that goes back beside it hangs
        // from the shoulder: the leg of a "K", the tail of a "y".
        if shoulder.4 >= OVER && arch.u.dot(out) > SAME_DEG.to_radians().sin() {
            self.resumes[arm.branch][usize::from(!arm.at_start)] = Some(self.place(&way, d));
        }
    }

    /// The middle and the width of the stem that runs through the joint
    /// `j`.
    fn stem_through(&self, j: usize) -> Option<(Line, f64)> {
        let &[a, b] = &self.meetings[j].sides[..] else {
            return None;
        };
        let line = |s: usize| self.straight(s).line;
        let (out_a, out_b) = (self.out(a, &line(a)), self.out(b, &line(b)));
        if turn(out_a, -out_b) > TAPER_DEG.to_radians() {
            return None;
        }
        // A stem that gets wider at its end is two pieces.
        let long = |s: usize| (self.straight(s).fixed, self.straight(s).length);
        let stem = if long(a) >= long(b) { a } else { b };
        Some((line(stem), self.straight(stem).width))
    }

    /// The arches that leave the stem `width` wide with the middle `line`
    /// at the joint `j`.
    fn leaving(&self, j: usize, line: &Line, width: f64) -> Vec<Leaving> {
        let arms = self.arms(j);
        let arches = arms.iter().filter(|a| a.side.is_none()).filter_map(|arm| {
            let way = self.way_of(arm);
            let (joint, arch, at) = self.arch_line(&way, line, width, None)?;
            if self.slants(joint, arch.p, self.meetings[j].at, line) {
                return None;
            }
            (at <= self.room(arm, &way, arch.u)).then(|| Leaving {
                branch: arm.branch,
                end: usize::from(!arm.at_start),
                from: self.place(&way, at),
                begins: arch.p,
                joint,
            })
        });
        arches.collect()
    }

    /// Whether the line from `joint` on a stem with the middle `line` to its
    /// arch at `p` slants across the stem, near an edge, while the one from
    /// the `old` junction does not: the bar of a heavy "P" bends so soon that
    /// its direction is read in the bend.
    fn slants(&self, joint: Point, p: Point, old: Point, line: &Line) -> bool {
        let least = |from: Point| {
            let steps = 40;
            (0..=steps)
                .map(|k| {
                    self.edges
                        .depth(from.lerp(p, f64::from(k) / f64::from(steps)))
                })
                .fold(f64::INFINITY, f64::min)
        };
        (p - joint).normalize().dot(line.u).abs() > SLANTS && {
            let new = least(joint);
            new < SHALLOW * self.w && new + DEEPER * self.w <= least(old)
        }
    }

    /// Whether a curve beside `p` crosses the stem at the joint `j`: then it
    /// is no arch, also when the skeleton has two junctions there.
    fn crosses(&self, j: usize, line: &Line, width: f64, p: Point) -> bool {
        let left = |p: Point| line.u.cross(p - line.p) > 0.0;
        let beside = self.bridges().into_iter().filter_map(|(_, i, k)| match j {
            _ if i == j => Some(k),
            _ if k == j => Some(i),
            _ => None,
        });
        std::iter::once(j).chain(beside).any(|j| {
            self.arms(j).iter().filter(|a| a.side.is_none()).any(|arm| {
                let way = self.way_of(arm);
                self.leaves(&way, line, width, 0.0, ARCH_REACH * self.w)
                    .is_some_and(|d| left(self.point(&way, d)) != left(p))
            })
        })
    }

    /// How much of `way`, which begins at the junction of `arm`, an arch in
    /// the direction `u` may take: one between two stems is shared by both.
    fn room(&self, arm: &Arm, way: &Way, u: Vec2) -> f64 {
        let b = &self.s.branches[arm.branch];
        let pieces = &self.of_branch[arm.branch];
        let (next, far) = if arm.at_start {
            (pieces.first(), b.end)
        } else {
            (pieces.last(), b.start)
        };
        let alone = match next {
            // The arch only leads to the stroke it belongs to.
            Some(p) => {
                let v = self.pieces[*p].run.line.u;
                turn(u, v).min(turn(u, -v)) < SAME_WAY_DEG.to_radians()
            }
            None => far == End::Free,
        };
        if alone { way.length } else { way.length / 2.0 }
    }

    /// Where the stroke at `side` runs straight to a flat end and the
    /// skeleton only turns off to a corner of it: that end.
    fn stop_at(&self, side: usize) -> Option<Point> {
        if self.linked[side].is_some()
            || self.meeting_of[side].is_some()
            || self.arches[side].is_some()
        {
            return None;
        }
        let (way, free) = self.way_from(side)?;
        let line = self.straight(side).line;
        let out = self.out(side, &line);
        let run = &self.pieces[side / 2].run;
        if !self.lost_ends || !free || way.length > TAIL * self.w {
            return None;
        }
        let flat = self.flat_end(side, &line, out).filter(|f| f.returns)?;
        let end = flat.tip - out * (run.width / 2.0);
        // Else it is an arm that leaves the stem.
        let old = self.point(&way, way.length);
        (line.foot(old).distance(old) <= run.width / 2.0).then_some(end)
    }

    /// Where the bar `bar` at the flat end of a stem meets the middle of the
    /// stem. The cap is the outer edge of the bar too, so its middle lies
    /// half its thickness under it, also when it soon bends down like the
    /// bow of a heavy "D". `out` is the direction of the stem to its end and
    /// `joint` the place where the lines of the two cross.
    fn corner_under(&self, flat: &FlatEnd, bar: &Line, joint: Point, out: Vec2) -> Point {
        let deep = self.edges.depth(bar.p) / flat.cap.cross(out).abs();
        let under = flat.tip - out * deep;
        if self.clear(under, bar.p) {
            under
        } else {
            joint
        }
    }

    /// Whether the skeleton has a free end near `p`.
    fn has_end(&self, p: Point) -> bool {
        self.s.branches.iter().any(|b| {
            [(b.start, b.points.first()), (b.end, b.points.last())]
                .iter()
                .any(|(end, q)| {
                    *end == End::Free
                        && q.is_some_and(|q| Point::new(q[0], q[1]).distance(p) < HAS_END * self.w)
                })
        })
    }

    /// The arch or bar that leaves the stem at `side` where its piece ends.
    fn arch_at(&self, side: usize) -> Option<Arch> {
        if self.linked[side].is_some() || self.meeting_of[side].is_some() {
            return None;
        }
        let (way, _) = self.way_from(side)?;
        // Two strokes with a sharp corner between them are no arch, also
        // where the corner is too wide for a point.
        if way.length < SHARP_REACH * self.w
            && let Some(next) = self.next_side(side)
            && self.sharp(side, next)
        {
            return None;
        }
        let straight = self.straight(side);
        let line = straight.line;
        let out = self.out(side, &line);
        let run = &self.pieces[side / 2].run;
        let flat = self.flat_end(side, &line, out)?;
        let end = flat.tip - out * (run.width / 2.0);
        // The stem of a flat end runs on to it, beyond the skeleton.
        let lost = flat.returns && self.lost_ends;
        let limit = lost.then_some((end, out));
        let (joint, arch, at) = self.arch_line(&way, &line, run.width, limit)?;
        let from = self.place(&way, at);
        let bar = arch.u.dot(out).abs() < BAR_DEG.to_radians().cos()
            && turn(flat.cap, arch.u).min(turn(flat.cap, -arch.u)) < OFF_CAP_DEG.to_radians();
        let at_end = (end - joint).dot(out) < AT_END * self.w;
        // The bar of a serif is thinner than the stem it leads to.
        let thin = self.edges.depth(arch.p) <= THIN / 2.0 * run.width;
        let (joint, end) = if at_end && lost {
            (end, None)
        } else if at_end && bar {
            // A bar at the end makes a corner with the stem.
            (self.corner_under(&flat, &arch, joint, out), None)
        } else if flat.returns && !bar && thin {
            let back = self.lost_ends && !self.has_end(end);
            (joint, back.then_some(end))
        } else {
            return None;
        };
        Some(Arch {
            joint,
            end,
            from,
            read: at,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::redraw::Edges;
    use crate::redraw::tests::{again, letter, outline};
    use crate::skeleton::Skeleton;

    type Ring = Vec<[f64; 2]>;

    fn drawn(rings: Vec<Ring>) -> Skeleton {
        let (s, rings, w) = letter(rings);
        again(&s, &rings, w)
    }

    /// The free ends of `s`, from the bottom up.
    fn free_ends(s: &Skeleton) -> Ring {
        let mut ends: Ring = s
            .branches
            .iter()
            .flat_map(|b| [(b.start, b.points.first()), (b.end, b.points.last())])
            .filter_map(|(e, p)| p.copied().filter(|_| e == End::Free))
            .collect();
        ends.sort_by(|p, q| p[1].total_cmp(&q[1]));
        ends
    }

    fn near(p: [f64; 2], q: [f64; 2], by: f64) -> bool {
        (p[0] - q[0]).hypot(p[1] - q[1]) <= by
    }

    /// The turns of `line` above 10 degrees, and where.
    fn turns(line: &[[f64; 2]]) -> Vec<([f64; 2], f64)> {
        let to = |a: [f64; 2], b: [f64; 2]| Vec2::new(b[0] - a[0], b[1] - a[1]);
        line.windows(3)
            .map(|p| (p[1], turn(to(p[0], p[1]), to(p[1], p[2])).to_degrees()))
            .filter(|(_, t)| *t > 10.0)
            .collect()
    }

    /// An "n" 8 high with strokes `t` thick. The upper edge of its arch
    /// leaves the left stem, which reaches up to `top`, at `leaves`.
    fn n(t: f64, leaves: f64, top: f64) -> Ring {
        let (r, x) = (3.0 - t, 6.0 - t);
        outline(&format!(
            "M0,0 L{t},0 L{t},5 C{t},{} {},{i} 3,{i} C{},{i} {x},{} {x},5 L{x},0 L6,0 L6,5 \
             C6,6.7 4.7,8 3,8 C1.8,8 {},{} {t},{leaves} L{t},{top} L0,{top} Z",
            7.6 - t,
            3.0 - 0.8 * r,
            3.0 + 0.55 * r,
            5.0 + 0.55 * r,
            t + 0.3,
            leaves + 0.5,
            i = 8.0 - t,
        ))
    }

    /// A stem `t` thick from `low` to `high` with a bowl on its right side
    /// between 0 and 6: "p", "b" or "a", by where the stem ends.
    fn bowl(t: f64, low: f64, high: f64) -> Vec<Ring> {
        let (r, x) = (3.0 - t, 6.0 - t);
        let k = 0.5523 * r;
        let hole = outline(&format!(
            "M{t},3 C{t},{hi} {lo},{x} 3,{x} C{hi},{x} {x},{hi} {x},3 \
             C{x},{lo} {hi},{t} 3,{t} C{lo},{t} {t},{lo} {t},3 Z",
            lo = 3.0 - k,
            hi = 3.0 + k,
        ));
        let outer = outline(&format!(
            "M0,{low} L{t},{low} L{t},0.9 C{a},0.3 2,0 3,0 C4.657,0 6,1.343 6,3 \
             C6,4.657 4.657,6 3,6 C2,6 {a},5.7 {t},5.1 L{t},{high} L0,{high} Z",
            a = t + 0.4,
        ));
        vec![outer, hole]
    }

    /// `rings` leaning to the right by `deg`.
    fn leaning(rings: Vec<Ring>, deg: f64) -> Vec<Ring> {
        let slope = deg.to_radians().tan();
        rings
            .iter()
            .map(|r| r.iter().map(|p| [p[0] + slope * p[1], p[1]]).collect())
            .collect()
    }

    /// The branches of `s` that do not lie on the upright line at `x`.
    fn beside(s: &Skeleton, x: f64) -> Vec<Ring> {
        let on = |p: &[f64; 2]| (p[0] - x).abs() < 1e-6;
        s.branches
            .iter()
            .filter(|b| !b.points.iter().all(on))
            .map(|b| b.points.clone())
            .collect()
    }

    #[test]
    fn the_stem_of_an_n_reaches_its_top() {
        // The arch leaves about a stroke below the top.
        for (t, leaves) in [
            (1.0, 7.0),
            (1.0, 7.2),
            (1.0, 7.5),
            (0.6, 7.3),
            (0.5, 7.4),
            (1.6, 6.6),
        ] {
            let s = drawn(vec![n(t, leaves, 8.0)]);
            let ends = free_ends(&s);
            assert_eq!(ends.len(), 3, "{t} {leaves}: {s:?}");
            let top = ends[2];
            assert!(
                near(top, [t / 2.0, 8.0 - t / 2.0], 1e-6),
                "{t} {leaves}: {top:?}"
            );
            // One straight stem, and one arch that leaves it with no dent.
            let arch = beside(&s, t / 2.0);
            assert_eq!(arch.len(), 1, "{t} {leaves}: {s:?}");
            assert!(turns(&arch[0]).is_empty(), "{t} {leaves}: {arch:?}");
        }
    }

    #[test]
    fn a_trimmed_letter_gets_no_stem_end_back() {
        let (s, rings, w) = letter(vec![n(1.0, 7.0, 8.0)]);
        let top = |s: &Skeleton| {
            let on = s.branches.iter().flat_map(|b| &b.points);
            let ys = on.filter(|p| p[0] < 1.0).map(|p| p[1]);
            ys.fold(f64::MIN, f64::max)
        };
        let with = crate::redraw::redraw(&s, &rings, w).unwrap();
        let without = crate::redraw::redraw_trimmed(&s, &rings, w).unwrap();
        assert!((top(&with) - 7.5).abs() < 1e-6, "{with:?}");
        // The stem goes no further up than the skeleton, but for a pixel.
        assert!(top(&without) < top(&s) + 0.1 * w, "{without:?}");
    }

    #[test]
    fn the_stem_of_a_very_heavy_n_reaches_its_top() {
        // Strokes 2.2 thick in a letter 7.5 wide: read near the stem, the
        // arch would lead to its top and take the notch between them away.
        let ring = outline(
            "M0,0 L2.2,0 L2.2,4.25 C2.2,5.4 2.51,5.8 3.75,5.8 C4.61,5.8 5.3,5.11 5.3,4.25 L5.3,0 \
             L7.5,0 L7.5,4.25 C7.5,6.32 5.82,8 3.75,8 C2.7,8 2.5,7.4 2.2,6.9 L2.2,8 L0,8 Z",
        );
        let s = drawn(vec![ring]);
        let ends = free_ends(&s);
        assert_eq!(ends.len(), 3, "{s:?}");
        assert!(near(ends[2], [1.1, 6.9], 1e-6), "{ends:?}");
    }

    #[test]
    fn a_stem_that_gets_wider_at_its_end_reaches_it_too() {
        // From 6.5 up the stem gets 0.1 wider on each side.
        let mut ring = n(1.0, 7.0, 8.0);
        let last = ring.len();
        assert_eq!((ring[last - 2], ring[last - 1]), ([1.0, 8.0], [0.0, 8.0]));
        ring[last - 2] = [1.1, 8.0];
        ring[last - 1] = [-0.1, 8.0];
        ring.push([0.0, 6.5]);
        let ends = free_ends(&drawn(vec![ring]));
        assert_eq!(ends.len(), 3, "{ends:?}");
        assert!(near(ends[2], [0.5, 7.5], 1e-6), "{ends:?}");
    }

    #[test]
    fn an_arch_meets_a_stem_that_runs_through() {
        // An "h": the arch goes straight on to the middle of the stem.
        for t in [0.4, 1.0, 1.5] {
            let s = drawn(vec![n(t, 7.2, 12.0)]);
            let ends = free_ends(&s);
            assert_eq!((ends.len(), s.junctions.len()), (3, 1), "{t}: {s:?}");
            assert!(near(ends[2], [t / 2.0, 12.0 - t / 2.0], 1e-6), "{t}: {s:?}");
            let arch = beside(&s, t / 2.0);
            assert_eq!(arch.len(), 1, "{t}: {s:?}");
            assert!(turns(&arch[0]).is_empty(), "{t}: {arch:?}");
        }
        // A "p": the bowl is even, so its two joints are too.
        for t in [1.0, 1.5] {
            let s = drawn(bowl(t, -3.0, 8.0));
            assert_eq!(
                (s.junctions.len(), free_ends(&s).len()),
                (2, 2),
                "{t}: {s:?}"
            );
            let [a, b] = [s.junctions[0], s.junctions[1]];
            assert!((a[1] + b[1] - 6.0).abs() < 0.2, "{t}: {a:?} {b:?}");
            let bowl = beside(&s, t / 2.0);
            assert_eq!(bowl.len(), 1, "{t}: {s:?}");
            assert!(turns(&bowl[0]).is_empty(), "{t}: {bowl:?}");
        }
    }

    #[test]
    fn a_loop_on_a_stem_gets_both_ends_back() {
        // An "a" of one storey: its skeleton is one loop without an end.
        let (old, ..) = letter(bowl(1.0, 0.0, 6.0));
        assert!(
            old.junctions.is_empty() && old.branches.len() == 1,
            "{old:?}"
        );
        let s = drawn(bowl(1.0, 0.0, 6.0));
        let ends = free_ends(&s);
        assert_eq!((ends.len(), s.junctions.len()), (2, 2), "{s:?}");
        // The bowl, the stem between its joints and the two ends.
        assert_eq!(s.branches.len(), 4, "{s:?}");
        assert!(near(ends[0], [0.5, 0.5], 1e-6), "{ends:?}");
        assert!(near(ends[1], [0.5, 5.5], 1e-6), "{ends:?}");
        assert!(s.branches.iter().all(|b| b.start != End::Loop), "{s:?}");
    }

    /// The lowest place of the line of `s` inside the letter `rings`.
    fn least_depth(s: &Skeleton, rings: &[Ring], w: f64) -> f64 {
        let edges = Edges::of(rings, w);
        let mut least = f64::INFINITY;
        for b in &s.branches {
            for p in b.points.windows(2) {
                let (a, z) = (Point::new(p[0][0], p[0][1]), Point::new(p[1][0], p[1][1]));
                for k in 0..=20 {
                    least = least.min(edges.depth(a.lerp(z, f64::from(k) / 20.0)));
                }
            }
        }
        least
    }

    fn length(s: &Skeleton) -> f64 {
        s.branches.iter().map(|b| b.length()).sum()
    }

    /// An "Ω": a ring that is open at the bottom, with two feet on one line
    /// and `gap` between them.
    fn omega(gap: f64) -> Ring {
        let g = gap / 2.0;
        let on = |r: f64, deg: f64| {
            let u = Vec2::from_angle(deg.to_radians());
            [r * u.x, 4.2 + r * u.y]
        };
        let a = (g / 3.0).asin().to_degrees();
        // Where the outer edge reaches the top of a foot.
        let b = (3.2_f64 / 4.0).acos().to_degrees();
        let share = |k: i32| f64::from(k) / 60.0;
        let mut ring = vec![[g, 0.0], [4.0, 0.0], [4.0, 1.0]];
        ring.extend((0..=60).map(|k| on(4.0, b - 90.0 + (360.0 - 2.0 * b) * share(k))));
        ring.extend([[-4.0, 1.0], [-4.0, 0.0], [-g, 0.0]]);
        ring.extend((0..=60).map(|k| on(3.0, 270.0 - a - (360.0 - 2.0 * a) * share(k))));
        ring
    }

    #[test]
    fn a_foot_does_not_reach_across_a_gap() {
        for deg in [6.0, 10.0] {
            let (old, rings, w) = letter(leaning(vec![omega(1.0)], deg));
            let s = again(&old, &rings, w);
            let least = least_depth(&s, &rings, w);
            assert!(least > 0.1 * w, "{deg}: {least} {s:?}");
        }
        // Across a narrow gap the foot would lose its corner.
        let long = |deg: f64| {
            let (old, rings, w) = letter(leaning(vec![omega(0.4)], deg));
            length(&again(&old, &rings, w)) / w
        };
        let upright = long(0.0);
        for deg in [4.0, 7.0] {
            let leans = long(deg);
            assert!((leans - upright).abs() < 0.4, "{deg}: {leans} {upright}");
        }
    }

    #[test]
    fn an_arch_does_not_jump_the_notch_beside_its_stem() {
        for (t, wide, below, deg) in [(1.0, 7.5, 2.0, 15.0), (1.2, 7.0, 1.5, 5.0)] {
            let (old, rings, w) = letter(leaning(low_n(t, wide, below, 0.0), deg));
            let least = least_depth(&again(&old, &rings, w), &rings, w);
            assert!(least > -0.04 * w, "{t}: {least}");
        }
    }

    #[test]
    fn two_arches_share_the_way_between_their_stems() {
        // A heavy "μ" with stems 2.2 thick and only 1.8 between them.
        let ring = outline(
            "M0,-3 L2.2,-3 L2.2,0.05 C2.5,-0.15 2.8,-0.25 3.1,-0.25 C3.5,-0.25 3.8,-0.1 4,0.1 \
             L4,0 L6.2,0 L6.2,7.5 L4,7.5 L4,2.6 C3.8,1.9 3.5,1.6 3.1,1.6 C2.5,1.6 2.2,2 2.2,2.8 \
             L2.2,7.5 L0,7.5 Z",
        );
        let (old, rings, w) = letter(vec![ring]);
        let s = again(&old, &rings, w);
        // From stem to stem the line only goes on to the right.
        for b in &s.branches {
            let mut way = b.points.clone();
            if way[0][0] > way[way.len() - 1][0] {
                way.reverse();
            }
            let back = way.windows(2).any(|p| p[1][0] < p[0][0] - 1e-6);
            assert!(!back, "{way:?}");
        }
    }

    /// A "ф" with strokes `t` thick: a stem with a bowl on each side.
    fn phi(t: f64) -> Vec<Ring> {
        let right = bowl(t, -3.0, 9.0);
        let mirrored =
            |r: &[[f64; 2]]| -> Ring { r.iter().rev().map(|p| [t - p[0], p[1]]).collect() };
        // Without the left side of the stem.
        let side = &right[0][1..right[0].len() - 1];
        vec![
            [side.to_vec(), mirrored(side)].concat(),
            right[1].clone(),
            mirrored(&right[1]),
        ]
    }

    /// An "n" with strokes `t` thick, `wide` and 8 high, that leans by 12
    /// degrees. Its arch is half a circle and leaves the stem, which begins
    /// at `foot`, `below` strokes under the top.
    fn low_n(t: f64, wide: f64, below: f64, foot: f64) -> Vec<Ring> {
        let (r, x) = (wide / 2.0, wide - t);
        let q = r - t;
        let ring = outline(&format!(
            "M0,{foot} L{t},{foot} L{t},{y} C{t},{} {},{i} {r},{i} C{},{i} {x},{} {x},{y} L{x},0 \
             L{wide},0 L{wide},{y} C{wide},{} {},8 {r},8 C{},8 {},{} {t},{} L{t},8 L0,8 Z",
            8.0 - t - 0.45 * q,
            r - 0.55 * q,
            r + 0.55 * q,
            8.0 - t - 0.45 * q,
            8.0 - 0.45 * r,
            wide - 0.45 * r,
            0.6 * r,
            1.2 * t,
            8.0 - 0.3 * below * t,
            8.0 - below * t,
            y = 8.0 - r,
            i = 8.0 - t,
        ));
        leaning(vec![ring], 12.0)
    }

    #[test]
    fn a_stem_is_drawn_once() {
        // The skeleton of these has all ends of their stems already: an "n"
        // that leans, its arch leaves low, and a "ф". Its own junction is
        // better than a joint far down on the stem.
        for (k, rings) in [
            low_n(0.7, 9.0, 2.2, -3.0),
            low_n(0.45, 5.0, 1.5, -3.0),
            low_n(0.3, 8.0, 2.8, 0.0),
            low_n(0.6, 5.0, 2.8, 0.0),
            low_n(1.05, 8.0, 2.7, 0.0),
            phi(0.4),
            phi(1.0),
        ]
        .into_iter()
        .enumerate()
        {
            let (old, rings, w) = letter(rings);
            let s = again(&old, &rings, w);
            assert_eq!(free_ends(&s).len(), free_ends(&old).len(), "{k}: {s:?}");
            let by = (length(&s) - length(&old)) / w;
            assert!(by < 0.8, "{k}: {by} {s:?}");
        }
    }

    #[test]
    fn a_gap_between_two_bars_is_no_stem() {
        for gap in [0.6, 1.0, 1.6] {
            // Two bars on a stem; their far edges are slightly curved.
            let b = 2.4 + gap;
            let ring = outline(&format!(
                "M0,0 L1,0 L1,1.4 C2.5,1.2 4.5,1.2 6,1.4 L6,2.4 L1,2.4 L1,{b} L6,{b} L6,{c} \
                 C4.5,{d} 2.5,{d} 1,{c} L1,10 L0,10 Z",
                c = b + 1.0,
                d = b + 1.2,
            ));
            let (old, rings, w) = letter(vec![ring]);
            let s = again(&old, &rings, w);
            // Each bar still ends in its own middle.
            for y in [1.9, b + 0.5] {
                let there = |p: &[f64; 2]| p[0] > 4.0 && (p[1] - y).abs() < 0.1;
                assert!(free_ends(&s).iter().any(there), "{gap} {y}: {s:?}");
            }
        }
    }

    #[test]
    fn an_arch_stays_inside_a_letter_that_leans() {
        for (t, leaves) in [(1.0, 7.0), (1.0, 6.4), (0.6, 6.7), (1.6, 6.4)] {
            let (old, rings, w) = letter(leaning(vec![n(t, leaves, 8.0)], 12.0));
            let s = again(&old, &rings, w);
            // Its joint stays near where the skeleton has it.
            let [j] = s.junctions[..] else {
                panic!("{t} {leaves}: {s:?}")
            };
            if let Some(old) = old.junctions.first() {
                assert!(near(j, *old, 1.25 * w), "{t} {leaves}: {j:?} {old:?}");
            }
            let edges = Edges::of(&rings, w);
            for b in &s.branches {
                for p in b.points.windows(2) {
                    let at =
                        |k: f64| Point::new(p[0][0], p[0][1]).lerp(Point::new(p[1][0], p[1][1]), k);
                    let deep = (0..=20).map(|k| edges.depth(at(f64::from(k) / 20.0)));
                    let least = deep.fold(f64::INFINITY, f64::min);
                    assert!(least > 0.04 * w, "{t} {leaves}: {least} {p:?}");
                }
            }
        }
    }

    #[test]
    fn a_bar_makes_a_corner_with_its_stem() {
        // A "D": its bars leave the ends of the stem, so there is no arch.
        for (t, s, off) in [(1.0, 2.0, 0.01), (1.0, 1.2, 0.15), (0.4, 1.2, 0.05)] {
            let (k, q) = (0.5523 * 4.0, 4.0 - t);
            let outer = outline(&format!(
                "M0,0 L{s},0 C{},0 {r},{} {r},4 C{r},{} {},8 {s},8 L0,8 Z",
                s + k,
                4.0 - k,
                4.0 + k,
                s + k,
                r = s + 4.0,
            ));
            let j = 0.5523 * q;
            let mut hole = outline(&format!(
                "M{t},{t} L{s},{t} C{},{t} {r},{} {r},4 C{r},{} {},{h} {s},{h} L{t},{h} Z",
                s + j,
                4.0 - j,
                4.0 + j,
                s + j,
                r = s + q,
                h = 8.0 - t,
            ));
            hole.reverse();
            let d = drawn(vec![outer, hole]);
            assert_eq!(
                (d.branches.len(), d.junctions.len()),
                (1, 0),
                "{t} {s}: {d:?}"
            );
            let line = &d.branches[0].points;
            for y in [t / 2.0, 8.0 - t / 2.0] {
                let corner = line.iter().any(|p| near(*p, [t / 2.0, y], off));
                assert!(corner, "{t} {s} {y}: {line:?}");
            }
            // And nothing else turns.
            assert!(turns(line).len() <= 2, "{t} {s}: {line:?}");
        }
    }

    /// A "D" with strokes `t` thick, 8 high. Its bars run straight on up to
    /// `s`, then the bow begins, `r` wide.
    fn d(t: f64, s: f64, r: f64) -> Vec<Ring> {
        let half = |x: f64, y: f64, dir: f64| {
            let (k, j) = (0.5523 * x, 0.5523 * y);
            outline(&format!(
                "M{a},{} L{s},{} C{},{} {z},{} {z},4 C{z},{} {},{} {s},{} L{a},{} Z",
                4.0 - y,
                4.0 - y,
                s + k,
                4.0 - y,
                4.0 - j,
                4.0 + j,
                s + k,
                4.0 + y,
                4.0 + y,
                4.0 + y,
                a = if dir > 0.0 { 0.0 } else { t },
                z = s + x,
            ))
        };
        let mut hole = half(r - t, 4.0 - t, -1.0);
        hole.reverse();
        vec![half(r, 4.0, 1.0), hole]
    }

    #[test]
    fn a_bar_that_bends_at_once_is_level() {
        // Beside the stem the bars begin to bend, but they are no slanted
        // strokes.
        for (t, s) in [(1.7, 2.2), (2.0, 2.5), (2.0, 2.8)] {
            for deg in [0.0, 10.0] {
                let line = drawn(leaning(d(t, s, 4.0), deg)).branches[0].points.clone();
                let slopes = line.windows(2).filter_map(|p| {
                    let (x, y) = (p[1][0] - p[0][0], p[1][1] - p[0][1]);
                    // The long pieces but for the stem.
                    (x.abs() > 0.6 * t && y.abs() < x.abs()).then_some(y / x)
                });
                let slopes: Vec<f64> = slopes.collect();
                assert!(!slopes.is_empty(), "{t} {s} {deg}: {line:?}");
                let level = slopes.iter().all(|s| s.abs() < 0.1);
                assert!(level, "{t} {s} {deg}: {slopes:?}");
            }
        }
    }

    #[test]
    fn a_thin_bar_stays_at_the_end_of_a_heavy_stem() {
        // A "D" whose bars are half as thick as its stem. The cap of the
        // stem is their outer edge, and no edge goes back down after it.
        for (t, h, s) in [(1.8, 0.9, 2.2), (1.6, 0.8, 2.0)] {
            let bow = |x: f64, y: f64, left: f64| {
                let (k, j) = (0.5523 * x, 0.5523 * y);
                let (low, high) = (4.0 - y, 4.0 + y);
                outline(&format!(
                    "M{left},{low} L{s},{low} C{a},{low} {z},{} {z},4 \
                     C{z},{} {a},{high} {s},{high} L{left},{high} Z",
                    4.0 - j,
                    4.0 + j,
                    a = s + k,
                    z = s + x,
                ))
            };
            let mut hole = bow(3.5 - t, 4.0 - h, t);
            hole.reverse();
            let line = &drawn(vec![bow(3.5, 4.0, 0.0), hole]).branches[0].points;
            for y in [h / 2.0, 8.0 - h / 2.0] {
                let corner = line.iter().any(|p| near(*p, [t / 2.0, y], 0.05));
                assert!(corner, "{t} {y}: {line:?}");
            }
        }
    }

    #[test]
    fn two_stems_do_not_both_claim_a_wide_tip() {
        // The top of an "A" is too wide for a corner of its two legs. It is
        // the end of both of them, but no arch leads from one to the other.
        for (x, a, b, tip) in [(4.1, 1.18, 6.55, 8.2), (5.1, 1.1, 7.15, 8.5)] {
            let ring = outline(&format!(
                "M-{x},0 L-1.1,10 L1.1,10 L{x},0 L{i},0 L{a},{b} Q{c},{d} 0,{tip} \
                 Q-{c},{d} -{a},{b} L-{i},0 Z",
                i = x - 1.0,
                c = a / 2.0,
                d = (b + tip) / 2.0,
            ));
            let s = drawn(vec![ring]);
            assert_eq!((s.branches.len(), s.junctions.len()), (1, 0), "{s:?}");
            let back = turns(&s.branches[0].points).iter().any(|(_, t)| *t > 100.0);
            assert!(!back, "{x}: {s:?}");
        }
    }

    #[test]
    fn a_loop_begins_with_a_straight_part() {
        // The skeleton of a "D" can begin in the middle of its bow. The way
        // from the last straight part to the first is one curve all the same.
        for (t, s, r, deg) in [(1.8, 2.5, 2.5, 4.0), (1.4, 1.9, 3.5, 11.0)] {
            let (old, rings, w) = letter(leaning(d(t, s, r), deg));
            let s = again(&old, &rings, w);
            let by = (length(&s) - length(&old)).abs() / w;
            assert!(by < 0.5, "{t}: {by} {s:?}");
            assert!(least_depth(&s, &rings, w) > 0.35 * w, "{t}: {s:?}");
        }
    }

    #[test]
    fn a_steep_stroke_meets_its_stem_at_the_top() {
        // One half of a heavy "M", with rounded edges between its strokes.
        for ring in [
            "M0,0 L0,10 L1.2,10 L4.2,0 L2.6,0 L1.625,4.875 Q1.4625,6.1875 1.1,7.5 \
             Q1,6.45 1,5.4 L1,0 Z",
            "M0,0 L0,10 L1.2,10 L5.2,0 L3.7,0 L2.11,4.68 Q1.78,5.94 1.25,7.2 \
             Q1,6.65 1,6.1 L1,0 Z",
        ] {
            let s = drawn(vec![outline(ring)]);
            let top = s.branches.iter().flat_map(|b| &b.points);
            let top = top.map(|p| p[1]).fold(0.0, f64::max);
            assert!(top > 9.2, "{top}: {s:?}");
        }
    }

    /// A heavy soft sign that leans by 10 degrees: a stem and a bowl of
    /// straight bars that begin to bend at `s`, as `[t, h, s, r, b]`, with
    /// the stem `t` thick, the bowl `h` high, the bow `r` wide and the bars
    /// `b` thick.
    fn soft_sign([t, h, s, r, b]: [f64; 5]) -> Vec<Ring> {
        let (z, y, q) = (s + r, h / 2.0, h / 2.0 - b);
        let x = z - t;
        let k = 0.55;
        let outer = outline(&format!(
            "M0,0 L{s},0 C{c},0 {z},{} {z},{y} C{z},{} {c},{h} {s},{h} L{t},{h} L{t},8.5 L0,8.5 Z",
            (1.0 - k) * y,
            h - (1.0 - k) * y,
            c = s + k * r,
        ));
        let hole = outline(&format!(
            "M{t},{b} L{t},{i} L{s},{i} C{c},{i} {x},{} {x},{y} C{x},{} {c},{b} {s},{b} Z",
            y + k * q,
            y - k * q,
            i = h - b,
            c = s + k * (x - s),
        ));
        leaning(vec![outer, hole], 10.0)
    }

    #[test]
    fn a_bar_runs_like_its_straight_edges() {
        // The bow begins so soon that the skeleton slopes where the bar
        // still runs level.
        for sign in [[2.2, 5.8, 3.4, 2.6, 1.8], [1.5, 4.8, 2.3, 1.8, 1.2]] {
            let (old, rings, w) = letter(soft_sign(sign));
            let s = again(&old, &rings, w);
            let sharpest = s.branches.iter().flat_map(|b| turns(&b.points));
            let sharpest = sharpest.map(|t| t.1).fold(0.0, f64::max);
            assert!((sharpest - 100.0).abs() < 3.0, "{sharpest}: {s:?}");
        }
    }

    #[test]
    fn a_short_arm_beside_a_heavy_stem_stays() {
        // A heavy "r". Its arm begins with the stem and is no tail of it.
        let (old, rings, w) = letter(leaning(
            vec![outline(
                "M0,0 L3.1,0 L3.1,5.5 C3.1,6 3.7,6.3 4.6,6.4 L5,8 C4,8 3.4,7.7 3.1,7.2 \
                 L3.1,8 L0,8 Z",
            )],
            5.0,
        ));
        let s = again(&old, &rings, w);
        assert!(length(&s) > length(&old) - 0.3 * w, "{s:?}");
    }

    #[test]
    fn a_heavy_arch_keeps_its_distance_to_the_notch() {
        for ring in [
            // The arch rises beside the stem.
            "M0,0 L2.3,0 L2.3,2.8 C2.3,3.2 2.6,4.1 3.49,4.2 C5.02,4.2 5.7,3.1 5.7,2 L5.7,0 \
             L8,0 L8,2.8 C8,5.5 6.8,6.5 5.14,6.5 C3.2,6.5 2.7,7.1 2.3,6.6 L2.3,8 L0,8 Z",
            // The other stem begins at once.
            "M0,0 L2.7,0 L2.7,4 C2.7,4.4 3,4 3.47,4.1 C4.46,4.1 4.9,4.3 4.9,3.2 L4.9,0 \
             L7.6,0 L7.6,4 C7.6,5.9 6.4,6.9 4.67,6.9 C3.6,6.9 3.1,6.9 2.7,6.4 L2.7,8 L0,8 Z",
        ] {
            let (old, rings, w) = letter(vec![outline(ring)]);
            let least = least_depth(&again(&old, &rings, w), &rings, w);
            assert!(least > 0.4 * w, "{least} {ring}");
        }
    }

    #[test]
    fn a_leg_that_falls_away_from_a_flat_tip_is_no_bar() {
        // A heavy circumflex: with a corner in one of its legs the line
        // would cut the notch between them.
        for ring in [
            "M-4.6,0 L-0.5,3.5 L1.9,3.5 L4.6,0 L0.9,0 L0.35,1.7 L-0.9,0 Z",
            "M-4.4,0 L-0.6,3.1 L1.8,3.1 L4.4,0 L1,0 L0.3,1.7 L-1,0 Z",
        ] {
            let (old, rings, w) = letter(vec![outline(ring)]);
            let least = least_depth(&again(&old, &rings, w), &rings, w);
            assert!(least > 0.35 * w, "{least} {ring}");
        }
    }

    #[test]
    fn the_bar_of_a_heavy_bowl_does_not_slant_across_its_stem() {
        // A heavy "P" with a small counter.
        let (old, rings, w) = letter(vec![
            outline("M0,0 L3,0 L3,3.6 L3.8,3.6 A3.2,3.2 0 0 1 7,6.8 A3.2,3.2 0 0 1 3.8,10 L0,10 Z"),
            outline("M3,6.2 L3,7.4 L3.8,7.4 A0.5,0.6 0 0 0 4.3,6.8 A0.5,0.6 0 0 0 3.8,6.2 Z"),
        ]);
        let least = least_depth(&again(&old, &rings, w), &rings, w);
        assert!(least > 0.35 * w, "{}", least / w);
    }

    #[test]
    fn two_strokes_at_an_angle_are_no_stem() {
        // A thin "R": its bar and its leg meet beside the bowl.
        let (old, rings, w) = letter(vec![
            outline(
                "M0,0 L0.86,0 L0.86,4.62 L1.396,4.62 L3.981,-0.203 L4.739,0.203 L2.372,4.62 \
                 A2.69,2.69 0 0 1 5.03,7.31 A2.69,2.69 0 0 1 2.34,10 L0,10 Z",
            ),
            outline(
                "M0.86,5.41 L0.86,9.21 L2.34,9.21 A1.9,1.9 0 0 0 4.24,7.31 \
                 A1.9,1.9 0 0 0 2.34,5.41 Z",
            ),
        ]);
        let least = least_depth(&again(&old, &rings, w), &rings, w);
        assert!(least > 0.4 * w, "{}", least / w);
    }

    #[test]
    fn a_stem_stays_upright_where_a_leg_begins_near_it() {
        // A heavy "R" whose leg starts close to the stem.
        let (old, rings, w) = letter(vec![
            outline(
                "M0,0 L1.809,0 L1.809,4.047 L4.23,-0.43 L5.821,0.43 L3.357,4.987 \
                 A2.601,2.601 0 0 1 4.986,7.399 A2.601,2.601 0 0 1 2.385,10 L0,10 Z",
            ),
            outline(
                "M1.809,6.562 L1.809,8.236 L2.385,8.236 A0.837,0.837 0 0 0 3.222,7.399 \
                 A0.837,0.837 0 0 0 2.385,6.562 Z",
            ),
        ]);
        let least = least_depth(&again(&old, &rings, w), &rings, w);
        assert!(least > 0.37 * w, "{}", least / w);
    }

    #[test]
    fn a_serif_is_not_the_end_of_a_wide_stem() {
        // A heavy "z" whose bars have upright serifs with a round inner
        // side: the serif is much higher than the bar it stands on.
        let half = outline("M0,1.3 L0,0 L7,0 L7,2.8 L5.2,2.8 Q5.1,1.3 3.9,1.3 L2.9,1.3 Z");
        let mut z = half.clone();
        z.extend(half.iter().map(|p| [7.0 - p[0], 7.0 - p[1]]));
        let (old, rings, w) = letter(vec![z]);
        let least = least_depth(&again(&old, &rings, w), &rings, w);
        assert!(least > 0.3 * w, "{}", least / w);
    }

    #[test]
    fn a_serif_is_no_lost_end() {
        // A stem 1 wide on a short foot with a square heel: the cap under
        // both is too wide to be the end of the stem.
        for (foot, high) in [(0.5, 1.0), (0.6, 1.0), (0.8, 0.8), (1.0, 0.8)] {
            let x = 1.0 + foot;
            let ring = outline(&format!("M0,10 L0,0 L{x},0 L{x},{high} L1,{high} L1,10 Z"));
            let s = drawn(vec![ring]);
            assert_eq!((s.branches.len(), s.junctions.len()), (1, 0), "{s:?}");
            let line = &s.branches[0].points;
            // The foot is still there, and it makes a corner with the stem
            // as soon as it is longer than half a stroke.
            let ends = free_ends(&s);
            assert!(near(ends[0], [x - 0.5, high / 2.0], 0.11), "{ends:?}");
            let corner = line.iter().any(|p| near(*p, [0.5, high / 2.0], 0.05));
            assert!(corner || foot <= 0.5, "{foot}: {line:?}");
        }
    }

    #[test]
    fn the_serifs_of_a_bar_are_no_stems() {
        // A "T" whose bar bends down into a serif at each end.
        let ring = outline(
            "M3,0 L4,0 L4,9 L6.4,9 C6.6,9 6.7,8.5 6.8,8 L7.2,8 L7,10 L0,10 L-0.2,8 L0.2,8 \
             C0.3,8.5 0.4,9 0.6,9 L3,9 Z",
        );
        let s = drawn(vec![ring]);
        assert_eq!((s.branches.len(), s.junctions.len()), (3, 1), "{s:?}");
        // Each arm goes along the bar and ends in its serif.
        let ends = free_ends(&s);
        assert!(ends[1..].iter().all(|p| p[1] < 9.0), "{ends:?}");
        for arm in beside(&s, 3.5) {
            assert!(turns(&arm).len() <= 1, "{arm:?}");
        }
    }

    #[test]
    fn a_curve_across_a_stroke_is_no_arch() {
        // An "x" of a straight stroke and a curve. The skeleton has two
        // junctions where they cross, and the way between them leads on
        // along the stroke.
        let ring = outline(
            "M0,0 L1.3,0 L4,3.4 C4.8,2 5.5,0.8 6.6,0 L7.6,0.6 C6.6,1.6 5.6,2.8 4.7,4.3 L7.6,8 \
             L6.3,8 L4,5.1 C3.2,6.4 2.4,7.4 1.4,8 L0.4,7.4 C1.5,6.6 2.4,5.4 3.3,4.2 Z",
        );
        let s = drawn(vec![ring]);
        let mut joints = s.junctions.clone();
        joints.sort_by(|p, q| p[0].total_cmp(&q[0]));
        assert_eq!(joints.len(), 2, "{s:?}");
        // The straight ends belong to the joint on their own side.
        for (end, joint) in [([1.0, 0.5], joints[0]), ([6.6, 7.6], joints[1])] {
            let own = s.branches.iter().any(|b| {
                let (p, q) = (b.points[0], b.points[b.points.len() - 1]);
                near(p, end, 0.3) && q == joint || near(q, end, 0.3) && p == joint
            });
            assert!(own, "{end:?}: {s:?}");
        }
    }

    #[test]
    fn an_arm_beside_a_stem_is_no_flat_end() {
        // An "ß": its stem goes over into the arch on top, and the arm
        // between its two bowls and the lower bowl end beside the stem.
        let ring = outline(
            "M0,0 L1,0 L1,7 C1,8.4 2.2,9 4.3,9 C5.8,9 6.4,8.5 6.4,7.6 C6.4,6.7 5.8,6.1 4.8,6.1 \
             L2,6.1 L2,5.1 L5,5.1 C6.4,5.1 7,4.3 7,3 C7,1.7 6.4,1 5,1 L2,1 L2,0 L5,0 \
             C7,0 8,1.1 8,3 C8,4.4 7.4,5.3 6.4,5.7 C7,6.1 7.4,6.8 7.4,7.7 C7.4,9.1 6.4,10 4.3,10 \
             C1.4,10 0,8.9 0,7 Z",
        );
        let (old, rings, w) = letter(vec![ring]);
        let s = again(&old, &rings, w);
        assert_eq!(s.branches.len(), old.branches.len(), "{s:?}");
        assert_eq!(free_ends(&s).len(), 3, "{s:?}");
        for line in s.joined() {
            for (p, t) in turns(&line) {
                // Only where the arm meets the bowls.
                assert!(p[0] > 5.0, "{t} at {p:?}: {line:?}");
            }
        }
    }
}
