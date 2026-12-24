//! The branches of a letter from what is known about its strokes.

use kurbo::Point;

use super::super::curves::{self, Dot, Stroke};
use super::{CLEAR, Net, is_start};
use crate::redraw::{Line, MAX_SAMPLES, SAME_POINT, STEP};
use crate::skeleton::{Branch, End, Skeleton};

impl Net<'_> {
    /// The branches that are left, drawn, and the junctions that are left.
    /// Where a stem has an end beyond its arch, their joint is a new
    /// junction and the way to that end a new branch, both after the others.
    pub(super) fn drawn(&self) -> Skeleton {
        let mut index = vec![0; self.joint.len()];
        let mut junctions = Vec::new();
        for (j, joint) in self.joint.iter().enumerate() {
            // A joint keeps the number of its first junction.
            if *joint == j {
                index[j] = junctions.len();
                junctions.push(self.meetings[j].at);
            }
        }
        let end = |e: End| match e {
            End::Junction(j) => End::Junction(index[self.joint[j]]),
            e => e,
        };
        let (mut strokes, mut added) = (Vec::new(), Vec::new());
        for (b, branch) in self.s.branches.iter().enumerate() {
            if self.gone[b] {
                continue;
            }
            let (dots, tips) = self.drawn_branch(b);
            let mut stroke = Stroke {
                dots,
                start: end(branch.start),
                end: end(branch.end),
            };
            // From the last joint to the first, so the places stay right.
            let mut moved = 0;
            for (at, tip) in tips.into_iter().rev() {
                let at = at + moved;
                let (j, joint) = (junctions.len(), stroke.dots[at].at);
                junctions.push(joint);
                added.push(Stroke {
                    dots: vec![Dot::straight(joint), Dot::straight(tip)],
                    start: End::Junction(j),
                    end: End::Free,
                });
                if stroke.start == End::Loop {
                    // It begins and ends at its last joint now, and the
                    // points before that come later.
                    stroke.begin_at(at, j);
                    moved = stroke.dots.len() - 1 - at;
                } else {
                    added.push(stroke.split(at, j));
                }
            }
            strokes.push(stroke);
        }
        strokes.extend(added);
        curves::smooth(&mut strokes, &mut junctions, self.w);
        let point = |p: Point| [p.x, p.y];
        Skeleton {
            branches: strokes
                .into_iter()
                .map(|s| Branch {
                    points: s.dots.iter().map(|d| point(d.at)).collect(),
                    start: s.start,
                    end: s.end,
                })
                .collect(),
            junctions: junctions.into_iter().map(point).collect(),
        }
    }

    /// Adds the points to `out` a stroke needs between its ends `a` and `z`
    /// to stay inside the letter. A stroke that leans over to a corner on a
    /// stem can cut the inner corner beside it: there it goes round that
    /// corner as closely as [`CLEAR`] says, on the side of `own`, the middle
    /// of its edges. Then `again` times for both parts: a stroke can have
    /// such a corner at each end.
    fn keep_inside(&self, a: Point, z: Point, own: &Line, again: usize, out: &mut Vec<Point>) {
        let leans = |p: Point| own.foot(p).distance(p) > SAME_POINT * self.w;
        if !(leans(a) || leans(z)) {
            return;
        }
        let steps = (4.0 * a.distance(z) / (STEP * self.w))
            .ceil()
            .min(MAX_SAMPLES);
        // Halfway is near enough: a corner the stroke went round already is
        // no reason to go round it again.
        let mut worst = (CLEAR / 2.0 * self.w, None);
        for k in 1..steps as usize {
            let p = a.lerp(z, k as f64 / steps);
            let deep = self.edges.depth(p);
            if deep < worst.0 {
                worst = (deep, Some(p));
            }
        }
        let Some(p) = worst.1 else { return };
        let corner = self
            .edges
            .ends
            .iter()
            .map(|(c, _)| *c)
            .min_by(|c, d| c.distance(p).total_cmp(&d.distance(p)));
        let back = own.foot(p) - p;
        let (Some(corner), true) = (corner, back.hypot() > 0.0) else {
            return;
        };
        let q = corner + back.normalize() * (CLEAR * self.w);
        if self.edges.depth(q) <= worst.0 {
            return;
        }
        if again > 0 {
            self.keep_inside(a, q, own, again - 1, out);
        }
        out.push(q);
        if again > 0 {
            self.keep_inside(q, z, own, again - 1, out);
        }
    }

    /// The end `at` of the piece of `side` on its `line`, or one step before
    /// the junction `joint` when that moved back along the piece: past it,
    /// the line would go there and back again.
    fn short_of(&self, joint: Point, side: usize, line: &Line, at: Point) -> Point {
        let out = self.out(side, line);
        let past = (at - joint).dot(out);
        if past <= 0.0 {
            return at;
        }
        let other = line.foot(self.pieces[side / 2].ends[1 - side % 2]);
        at - out * (past + STEP * self.w).min((at - other).dot(out)).max(0.0)
    }

    /// The points of the branch `b`: its pieces from meeting to meeting.
    /// Where a piece has none, it goes over into the points of the
    /// skeleton. None of those lies nearer than one step to a piece: they
    /// lie beside its line by a fraction of a pixel, which would give a
    /// tiny hook. A piece that runs into a junction it does not meet stops
    /// one step before it, so the line bends towards it gently.
    ///
    /// Also gives the ends of stems that hang on it: the index of their
    /// joint and the end.
    fn drawn_branch(&self, b: usize) -> (Vec<Dot>, Vec<(usize, Point)>) {
        let branch = &self.s.branches[b];
        let path = &self.traced[b].path;
        // The junction at an end, and how far from it the branch ended.
        let joint = |e: End| match e {
            End::Junction(j) => {
                let at = self.meetings[self.joint[j]].at;
                let [x, y] = self.s.junctions[j];
                Some((at, at.distance(Point::new(x, y))))
            }
            _ => None,
        };
        let (start, end) = (joint(branch.start), joint(branch.end));
        let moved = |e: Option<(Point, f64)>| e.map_or(0.0, |(_, by)| by);
        let pieces = &self.of_branch[b];
        let resumes = self.resumes[b];
        if branch.points.len() < 2
            || pieces.is_empty() && moved(start) + moved(end) == 0.0 && resumes == [None; 2]
        {
            let mut dots: Vec<Dot> = branch
                .points
                .iter()
                .map(|p| Dot::curve(Point::new(p[0], p[1])))
                .collect();
            // The skeleton can end a rounding error beside its junction.
            if let (Some((at, _)), Some(first)) = (start, dots.first_mut()) {
                first.at = at;
            }
            if let (Some((at, _)), Some(last)) = (end, dots.last_mut()) {
                last.at = at;
            }
            return (dots, Vec::new());
        }
        let step = STEP * self.w;
        let total = path.length();
        let mut out: Vec<Dot> = Vec::new();
        // The points of the skeleton between two places on the path.
        let between = |from: f64, to: f64, out: &mut Vec<Dot>| {
            for (p, at) in path.points.iter().zip(&path.at) {
                if *at > from + step && *at < to - step {
                    out.push(Dot::curve(*p));
                }
            }
        };
        // Up to where the path is drawn.
        let mut done = f64::NEG_INFINITY;
        match (start, pieces.first()) {
            (Some((at, by)), _) => {
                out.push(Dot::curve(at));
                done = by;
                if let Some(from) = resumes[0] {
                    out.push(Dot::straight(path.point(from)));
                    done = from;
                }
            }
            (None, Some(p)) if self.pieces[*p].run.from <= 0.0 => {}
            // The corner of a loop lies where it begins.
            (None, Some(p)) if self.meeting_of[2 * p].is_some() => {}
            (None, Some(p)) if branch.start == End::Loop && self.arches[2 * p].is_some() => {}
            _ => {
                out.push(Dot::curve(path.points[0]));
                done = 0.0;
            }
        }
        // Where the stroke at hand begins in `out`.
        let mut begins = 0;
        let mut tips: Vec<(Point, Point)> = Vec::new();
        // Where the way to the first piece of a loop begins.
        let mut into_loop = None;
        for p in pieces {
            let run = &self.pieces[*p].run;
            let line = self.straights[self.pieces[*p].straight].line;
            for side in [2 * p, 2 * p + 1] {
                let at_start = is_start(side);
                let dot = if at_start { Dot::curve } else { Dot::straight };
                if let Some(m) = self.meeting_of[side] {
                    out.push(dot(self.meetings[m].at));
                } else if self.linked[side].is_some() {
                    // It goes on in the next piece of this branch.
                    continue;
                } else if let Some(stop) = self.stops[side] {
                    if at_start {
                        out.clear();
                    }
                    out.push(dot(stop));
                } else if let Some(arch) = self.arches[side] {
                    if !at_start {
                        out.push(dot(arch.joint));
                    } else if branch.start == End::Loop && *p == pieces[0] {
                        into_loop = Some(arch.from);
                        out.push(dot(arch.joint));
                    } else {
                        between(done, arch.from, &mut out);
                        out.push(Dot::curve(path.point(arch.from)));
                        out.push(Dot::straight(arch.joint));
                    }
                    tips.extend(arch.end.map(|end| (arch.joint, end)));
                } else {
                    // Whether it runs up to the junction itself.
                    let (at, joint) = if at_start {
                        between(done, run.from, &mut out);
                        let near = start.filter(|_| run.from <= step);
                        (run.from.max(near.map_or(0.0, |_| step)), near)
                    } else {
                        let near = end.filter(|_| run.to >= total - step);
                        (run.to.min(near.map_or(total, |_| total - step)), near)
                    };
                    let at = line.foot(path.point(at));
                    out.push(dot(match joint {
                        Some((joint, _)) => self.short_of(joint, side, &line, at),
                        None => at,
                    }));
                }
                if at_start {
                    begins = out.len() - 1;
                } else if let Some(z) = out.pop() {
                    let mut round = Vec::new();
                    self.keep_inside(out[begins].at, z.at, &run.line, 1, &mut round);
                    out.extend(round.into_iter().map(Dot::straight));
                    out.push(z);
                }
            }
            done = run.to;
            if let Some(arch) = self.arches[2 * p + 1] {
                out.push(Dot::straight(path.point(arch.from)));
                done = arch.from;
            }
        }
        let last = pieces.last().map(|p| 2 * p + 1);
        let ends_there = last.is_some_and(|side| self.stops[side].is_some());
        let meets = last.is_some_and(|side| self.meeting_of[side].is_some());
        match (end, branch.end) {
            (Some((at, by)), _) => {
                if let Some(from) = resumes[1] {
                    between(done, from, &mut out);
                    out.push(Dot::curve(path.point(from)));
                    out.push(Dot::straight(at));
                } else {
                    if !meets {
                        between(done, total - by, &mut out);
                    }
                    out.push(Dot::curve(at));
                }
            }
            (None, End::Loop) => {
                if let Some(from) = into_loop {
                    between(done, from, &mut out);
                    out.push(Dot::curve(path.point(from)));
                    out.push(Dot::straight(out[0].at));
                } else {
                    if !meets {
                        between(done, total, &mut out);
                    }
                    out.push(Dot::curve(out[0].at));
                }
            }
            _ if ends_there => {}
            _ if done < total => {
                between(done, total, &mut out);
                out.push(Dot::curve(path.points[path.points.len() - 1]));
            }
            _ => {}
        }
        // The end stays exactly where it is, on its junction or on the
        // first point of its loop, also when the point before it goes.
        let tip = out[out.len() - 1];
        out.dedup_by(|b, a| a.at.distance(b.at) <= SAME_POINT * self.w);
        if out.len() < 2 {
            out.push(tip);
        } else if let Some(p) = out.last_mut() {
            p.at = tip.at;
        }
        let last = out.len() - 1;
        let closed = branch.start == End::Loop;
        let tips = tips
            .into_iter()
            .filter_map(|(joint, tip)| {
                let at = out
                    .iter()
                    .position(|p| p.at.distance(joint) <= SAME_POINT * self.w)?;
                (closed || at > 0 && at < last).then_some((at, tip))
            })
            .collect();
        (out, tips)
    }
}
