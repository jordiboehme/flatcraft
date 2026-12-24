//! Where a curve leaves a stem: arches, bowls and the ends they hide.
//!
//! Beside a stem the skeleton of an arch turns towards it, and where the
//! arch leaves near the top of the stem the skeleton has no line to that
//! top at all: the "n", the "u", the "b". The edges tell more. The arch
//! goes on in its own direction until it meets the middle of the stem, and
//! a stem whose edge runs on to a flat end runs on to that end too.

use kurbo::{Point, Vec2};

use super::{Arm, CLEAR, Net, SHARP_REACH, crossing, is_start};
use crate::grid::segment_distance;
use crate::redraw::{Line, Path, RUN, STEP, TAPER_DEG, turn};
use crate::skeleton::End;

/// The direction of an arch is read this many stem widths beside the stem:
/// nearer, the skeleton turns towards it.
const ARCH_AT: [f64; 5] = [1.1, 1.4, 1.7, 2.0, 0.8];

/// Beside the stem the skeleton lies at most this many `w` inside the line
/// of the arch...
const DENT: f64 = 0.45;

/// ...and this many outside it.
const BULGE: f64 = 0.1;

/// An arch whose direction has less than this share along its stem is
/// level: neither side of it is the outer one.
const LEVEL: f64 = 0.1;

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

/// An arch nearer to its stem than this, degrees, does not reach its end.
const STEEP_DEG: f64 = 30.0;

/// The joint of an arch lies at most this many `w` from the place where the
/// skeleton leaves the stem.
const REACHES: f64 = 1.2;

/// The cap of a flat end turns this far from the stem at least, degrees: a
/// slanted stem ends level too.
const CAP_DEG: f64 = 35.0;

/// The far corner of a cap lies at most this many stem widths beside the
/// middle of the stem. Where it is wider, the cap belongs to a bar.
const CAP: f64 = 0.85;

/// A stroke that leaves its stem at least this far from it, degrees, is a
/// bar: the two make a corner.
const BAR_DEG: f64 = 72.0;

/// An arch is at most this many times as wide as its stem where it is read.
const THIN: f64 = 1.4;

/// An arch that ends free within this many `w` is a serif or a foot.
const SERIF: f64 = 2.5;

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
        let closed = self.s.branches[way.branch].start == End::Loop;
        ARCH_AT.iter().find_map(|at| {
            let at = self.leaves(way, line, at * width, left, reach)?;
            let place = self.place(way, at);
            let u = self.path(way).heading(place, closed, self.w)? * way.dir;
            let p = self.path(way).point(place);
            // Beside a straight edge that begins at the stem it is a bar and
            // runs like that edge.
            let u = self.bar_beside(p, u, line, width).unwrap_or(u);
            // It must lead away from the stem.
            let away = p - line.foot(p);
            let arch = Line { p, u };
            let mut joint = crossing(line, &arch)?;
            if let Some((end, out)) = end
                && (end - joint).dot(out) < AT_END * self.w
            {
                joint = end;
            }
            // The new line leaves out the dent beside the stem, not the
            // top of the arch, and the arch goes over into it gently.
            let direct = Line {
                p,
                u: (p - joint).normalize(),
            };
            let gentle = turn(direct.u, u) < GENTLE_DEG.to_radians();
            let slope = u.dot(line.u);
            let outside = line.u * slope.signum();
            let most = if slope.abs() < LEVEL { DENT } else { BULGE };
            let steps = ((at - left) / (STEP * self.w)).ceil() as usize;
            let near = (0..steps).all(|k| {
                let q = self.point(way, left + k as f64 * STEP * self.w);
                let by = (q - direct.foot(q)).dot(outside) / self.w;
                line.foot(q).distance(q) < 0.8 * width || -DENT <= by && by <= most
            });
            (u.dot(away) > 0.0 && gentle && near && self.clear(joint, p))
                .then_some((joint, arch, at))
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
    /// direction `out` of its middle `line`.
    fn flat_end(&self, side: usize, line: &Line, out: Vec2) -> Option<FlatEnd> {
        let run = &self.pieces[side / 2].run;
        let mut best: Option<FlatEnd> = None;
        for e in run.end_edges[side % 2].into_iter().chain(run.edges) {
            let (a, b) = self.edges.ends[e];
            let along = (b - a).normalize();
            if along.dot(out).abs() < TAPER_DEG.to_radians().cos() {
                continue;
            }
            // The corner at its far end, the cap from there and what
            // follows the cap.
            let forward = along.dot(out) > 0.0;
            let next = |e: usize| self.edges.beside[e][usize::from(forward)];
            let end = |e: usize| {
                let (a, b) = self.edges.ends[e];
                if forward { (a, b) } else { (b, a) }
            };
            // A slight kink is no corner: many a stem is a little wider at
            // its end.
            let mut e = e;
            let side = Line { p: a, u: along };
            for _ in 0..self.edges.ends.len() {
                let ((a, b), (c, d)) = (end(e), end(next(e)));
                if turn(b - a, d - c) > TAPER_DEG.to_radians()
                    || side.foot(d).distance(d) > FLARE * self.w
                {
                    break;
                }
                e = next(e);
            }
            let corner = end(e).1;
            let (from, to) = end(next(e));
            let cap = (to - from).normalize();
            let inward = line.foot(corner) - corner;
            if cap.dot(out).abs() > CAP_DEG.to_radians().cos() {
                continue;
            }
            let beyond = to - line.foot(to);
            // It crosses the whole stem.
            if beyond.dot(inward) <= 0.0 || beyond.hypot() < 0.25 * run.width {
                continue;
            }
            let Some(tip) = crossing(line, &Line { p: from, u: cap }) else {
                continue;
            };
            let (c, d) = end(next(next(e)));
            let returns = beyond.hypot() <= CAP * run.width
                && (d - c).normalize().dot(out) < -CAP_DEG.to_radians().cos();
            if best.as_ref().is_none_or(|b| (tip - b.tip).dot(out) > 0.0) {
                best = Some(FlatEnd { tip, returns });
            }
        }
        best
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
            }
        }
    }

    /// Moves the joint `j` on a stem that runs through it to where its
    /// arch meets the stem.
    fn move_to_arch(&mut self, j: usize) {
        let sides = &self.meetings[j].sides;
        let &[a, b] = &sides[..] else { return };
        let line = |s: usize| self.straight(s).line;
        let (out_a, out_b) = (self.out(a, &line(a)), self.out(b, &line(b)));
        if turn(out_a, -out_b) > TAPER_DEG.to_radians() {
            return;
        }
        // A stem that gets wider at its end is two pieces.
        let long = |s: usize| (self.straight(s).fixed, self.straight(s).length);
        let stem = if long(a) >= long(b) { a } else { b };
        let (line, width) = (line(stem), self.straight(stem).width);
        let old = self.meetings[j].at;
        let mut found: Vec<Leaving> = Vec::new();
        for arm in self.arms(j).iter().filter(|a| a.side.is_none()) {
            let way = self.way_of(arm);
            // An arch from one stem to the next one is shared by both.
            let b = &self.s.branches[arm.branch];
            let far = if arm.at_start { b.end } else { b.start };
            let most = if far == End::Free { 1.0 } else { 0.5 };
            if let Some((q, arch, at)) = self.arch_line(&way, &line, width, None)
                && at <= most * way.length
            {
                found.push(Leaving {
                    branch: arm.branch,
                    end: usize::from(!arm.at_start),
                    from: self.place(&way, at),
                    begins: arch.p,
                    joint: q,
                });
            }
        }
        if found.is_empty() {
            return;
        }
        // A curve that crosses the stem is no arch, also when the skeleton
        // has two junctions there.
        let left = |p: Point| line.u.cross(p - line.p) > 0.0;
        let one_side = left(found[0].begins);
        let beside = self.bridges().into_iter().filter_map(|(_, i, k)| match j {
            _ if i == j => Some(k),
            _ if k == j => Some(i),
            _ => None,
        });
        let crosses = std::iter::once(j).chain(beside).any(|j| {
            self.arms(j).iter().filter(|a| a.side.is_none()).any(|arm| {
                let way = self.way_of(arm);
                self.leaves(&way, &line, width, 0.0, ARCH_REACH * self.w)
                    .is_some_and(|d| left(self.point(&way, d)) != one_side)
            })
        });
        if crosses {
            return;
        }
        let sum = found
            .iter()
            .fold(Vec2::ZERO, |sum, f| sum + (f.joint - line.p));
        let at = line.p + sum / found.len() as f64;
        let good = found.iter().all(|f| {
            f.joint.distance(old) <= REACHES * self.w.max(width) && self.clear(at, f.begins)
        });
        let at = if good { at } else { old };
        self.meetings[j].at = at;
        for f in found {
            if self.clear(at, f.begins) {
                self.resumes[f.branch][f.end] = Some(f.from);
            }
        }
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
        if !free || way.length > TAIL * self.w {
            return None;
        }
        let flat = self.flat_end(side, &line, out).filter(|f| f.returns)?;
        let end = flat.tip - out * (run.width / 2.0);
        // Else it is an arm that leaves the stem.
        let old = self.point(&way, way.length);
        (line.foot(old).distance(old) <= run.width / 2.0
            && self.clear(line.foot(self.point(&way, 0.0)), end))
        .then_some(end)
    }

    /// The arch or bar that leaves the stem at `side` where its piece ends.
    fn arch_at(&self, side: usize) -> Option<Arch> {
        if self.linked[side].is_some() || self.meeting_of[side].is_some() {
            return None;
        }
        let (way, free) = self.way_from(side)?;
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
        let limit = flat.returns.then_some((end, out));
        let (joint, arch, at) = self.arch_line(&way, &line, run.width, limit)?;
        let from = self.place(&way, at);
        let bar = arch.u.dot(out).abs() < BAR_DEG.to_radians().cos();
        if free && way.length < SERIF * self.w && !flat.returns {
            return None;
        }
        let at_end = (end - joint).dot(out) < AT_END * self.w;
        if at_end && arch.u.dot(out).abs() > STEEP_DEG.to_radians().cos() {
            return None;
        }
        // The bar of a serif is thinner than the stem it leads to.
        let thin = self.edges.depth(arch.p) <= THIN / 2.0 * run.width;
        let (joint, end) = if at_end && flat.returns {
            (end, None)
        } else if at_end && bar {
            // A bar at the end makes a corner with the stem.
            (joint, None)
        } else if flat.returns && !bar && thin {
            (joint, Some(end))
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
    use crate::redraw::tests::{letter, outline};
    use crate::redraw::{Edges, redraw};
    use crate::skeleton::Skeleton;

    type Ring = Vec<[f64; 2]>;

    fn drawn(rings: Vec<Ring>) -> Skeleton {
        let (s, rings, w) = letter(rings);
        redraw(&s, &rings, w).unwrap()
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
        assert!(near(ends[0], [0.5, 0.5], 1e-6), "{ends:?}");
        assert!(near(ends[1], [0.5, 5.5], 1e-6), "{ends:?}");
        assert!(s.branches.iter().all(|b| b.start != End::Loop), "{s:?}");
        for b in &s.branches {
            for (end, p) in [
                (b.start, b.points[0]),
                (b.end, b.points[b.points.len() - 1]),
            ] {
                if let End::Junction(j) = end {
                    assert_eq!(p, s.junctions[j], "{s:?}");
                }
            }
        }
    }

    #[test]
    fn an_arch_stays_inside_a_letter_that_leans() {
        for (t, leaves) in [(1.0, 7.0), (1.0, 6.4), (0.6, 6.7), (1.6, 6.4)] {
            let (old, rings, w) = letter(leaning(vec![n(t, leaves, 8.0)], 12.0));
            let s = redraw(&old, &rings, w).unwrap();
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

    #[test]
    fn a_serif_is_no_lost_end() {
        for foot in [1.5, 2.0] {
            // A stem 1 wide that turns into a short foot.
            let ring = outline(&format!(
                "M0,10 L0,1 C0,0.3 0.4,0 1,0 L{x},0 L{x},0.8 L1.3,0.8 C1.1,0.8 1,0.9 1,1.2 L1,10 Z",
                x = 1.0 + foot
            ));
            let s = drawn(vec![ring]);
            assert_eq!((s.branches.len(), s.junctions.len()), (1, 0), "{s:?}");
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
        for arm in beside(&s, 3.5) {
            let sharp = turns(&arm).iter().any(|(_, t)| *t > 40.0);
            assert!(!sharp, "{arm:?}");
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
        let s = redraw(&old, &rings, w).unwrap();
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
