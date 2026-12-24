//! Corners and joints: how the straight strokes of a letter meet.
//!
//! The runs of a branch know exactly where a stroke lies, but between them
//! the skeleton cuts every corner and dents every stroke another one
//! joins. Here two runs that follow each other meet where their lines
//! cross, strokes that end on a junction share one point there, and a
//! stroke that runs through a junction stays one straight line.
//!
//! In steps: each run is a [`Piece`]; the short bridges in the middle of an
//! "X" go; pieces on one line are linked into a [`Straight`]; every place
//! where straights meet is a [`Meeting`]; the straights are aimed at their
//! meetings; the branches are drawn from that.

use kurbo::{Point, Vec2};

use super::{Edges, Line, MAX_SAMPLES, Path, Run, SAME_DEG, SAME_POINT, STEP, turn};
use crate::skeleton::{Branch, End, Skeleton};

/// Two strokes whose directions differ by less than this at their point make
/// it a sharp one, degrees (the "Z", not the "L").
const SHARP_DEG: f64 = 80.0;

/// A sharp corner lies at most this many `w` from its runs: the edges
/// between two strokes meet far from the tip...
const SHARP_REACH: f64 = 3.5;

/// ...and any other one at most this many.
const REACH: f64 = 1.8;

/// A flat tip up to this many `w` wide is a point.
const FLAT: f64 = 1.3;

/// Up to this many `w` it still is one when the tip is one straight edge...
const FLAT_WIDER: f64 = 1.6;

/// ...and the point lies at most this many `w` back from where the strokes
/// cross. In a narrow letter it would lie so far back that both strokes
/// lean visibly.
const FLAT_BACK: f64 = 1.5;

/// A point lies at least this many `w` inside the letter...
const INSIDE: f64 = 0.35;

/// ...or this share of the width of its thinnest stroke, where that is
/// less: no place in a hairline is deeper than half its width.
const INSIDE_THIN: f64 = 0.45;

/// A stroke this near to upright or level, degrees, never tilts.
const UPRIGHT_DEG: f64 = 2.0;

/// A branch shorter than this many `w` between two junctions can be the
/// bridge in the middle of an "X" or a "K".
const BRIDGE: f64 = 1.9;

/// The middles of strokes that pass a point nearer than this many `w` meet
/// there.
const MEETS: f64 = 0.35;

/// A corner moved back into a tip lies at most this many `w` beside the
/// strokes that lean over to it.
const LEANS: f64 = 1.0;

/// Where a stroke runs on, through a junction or over a bridge, the skeleton
/// lies at most this many `w` beside its line.
const ALONG: f64 = 0.35;

/// Between a run and the junction it reaches, the skeleton stays this near
/// to its line, in `w`. Where it does not, a curve lies between them.
const STRAY: f64 = 0.6;

/// A stroke that leans over to its corner passes the inner corners of the
/// letter at least this many `w` inside.
const CLEAR: f64 = 0.05;

/// Two pieces are one stroke when they turn less than this, degrees...
const ONE_STROKE_DEG: f64 = 6.0;

/// ...and lie at most this many `w` beside each other.
const ONE_STROKE_OFF: f64 = 0.15;

/// The pieces of a stroke that runs through junctions end at most this many
/// `w` beside its line. Over a long arm a slight bend adds up to more.
const ONE_STROKE_END: f64 = 0.1;

/// A branch with its straight parts.
pub(super) struct Traced {
    pub path: Path,
    pub runs: Vec<Run>,
}

/// One straight part of a branch and the straight it belongs to. Its two
/// sides are numbers: twice its index for its beginning, one more for its
/// end.
struct Piece {
    run: Run,
    /// The points of the branch at both ends.
    ends: [Point; 2],
    straight: usize,
}

/// A stroke as long as it runs straight on, also through junctions.
struct Straight {
    line: Line,
    /// The narrowest of its pieces.
    width: f64,
    length: f64,
    /// Upright or level: it stays exactly on the middle of its edges.
    fixed: bool,
}

/// Where straights meet: a corner within a branch, or a junction.
struct Meeting {
    /// The sides of the pieces that end or run through here.
    sides: Vec<usize>,
    /// The point they share. That of a corner is added on purpose: it goes
    /// further into a tip than the skeleton.
    at: Point,
    /// The junction as the skeleton has it, `None` for a corner.
    junction: Option<Point>,
}

/// One end of a branch at a junction.
#[derive(Clone, Copy)]
struct Arm {
    branch: usize,
    /// The side of the piece that ends near the junction.
    side: Option<usize>,
}

/// The skeleton `s`, whose branches are `traced`, with its strokes drawn
/// straight from meeting to meeting.
pub(super) fn draw(s: &Skeleton, traced: &[Traced], edges: &Edges, w: f64) -> Skeleton {
    let mut net = Net::of(s, traced, edges, w);
    net.remove_bridges();
    net.continue_over_bridges();
    loop {
        net.link();
        net.make_straights();
        net.meet();
        net.aim();
        if !net.remove_backward_bridge() {
            return net.drawn();
        }
    }
}

struct Net<'a> {
    s: &'a Skeleton,
    traced: &'a [Traced],
    edges: &'a Edges,
    w: f64,
    pieces: Vec<Piece>,
    /// Per branch the indices of its pieces.
    of_branch: Vec<Vec<usize>>,
    /// Per junction the one it became part of (itself, unless a bridge
    /// went).
    joint: Vec<usize>,
    /// Per branch whether it was a bridge and is gone.
    gone: Vec<bool>,
    /// Per side the side the stroke runs on into.
    linked: Vec<Option<usize>>,
    straights: Vec<Straight>,
    /// One per junction, by its number (without sides where it became part
    /// of another one), then the corners.
    meetings: Vec<Meeting>,
    /// Per side its meeting.
    meeting_of: Vec<Option<usize>>,
}

impl<'a> Net<'a> {
    fn of(s: &'a Skeleton, traced: &'a [Traced], edges: &'a Edges, w: f64) -> Self {
        let mut net = Self {
            s,
            traced,
            edges,
            w,
            pieces: Vec::new(),
            of_branch: vec![Vec::new(); traced.len()],
            joint: (0..s.junctions.len()).collect(),
            gone: vec![false; traced.len()],
            linked: Vec::new(),
            straights: Vec::new(),
            meetings: Vec::new(),
            meeting_of: Vec::new(),
        };
        for (b, t) in traced.iter().enumerate() {
            for run in &t.runs {
                net.add_piece(b, run.clone());
            }
        }
        net
    }

    fn add_piece(&mut self, branch: usize, run: Run) {
        let path = &self.traced[branch].path;
        self.of_branch[branch].push(self.pieces.len());
        self.pieces.push(Piece {
            ends: [path.point(run.from), path.point(run.to)],
            run,
            straight: 0,
        });
        self.linked.extend([None, None]);
        self.meeting_of.extend([None, None]);
    }

    /// The direction in which the stroke leaves its piece at `side`, on the
    /// line `line`.
    fn out(&self, side: usize, line: &Line) -> Vec2 {
        let u = self.pieces[side / 2].run.line.u;
        let forward = (u.dot(line.u) > 0.0) != is_start(side);
        if forward { line.u } else { -line.u }
    }

    /// The line of the piece of `side`, and the end of the piece there.
    fn own(&self, side: usize) -> (Line, Point) {
        let piece = &self.pieces[side / 2];
        let line = piece.run.line;
        (line, line.foot(piece.ends[side % 2]))
    }

    /// The part of the branch `b` between the end it has at `side`, that of
    /// its first or last piece, and the piece.
    fn gap(&self, b: usize, side: usize) -> (f64, f64) {
        let run = &self.pieces[side / 2].run;
        if is_start(side) {
            (0.0, run.from)
        } else {
            (run.to, self.traced[b].path.length())
        }
    }

    /// The branch ends at the junction `j` and those joined to it.
    fn arms(&self, j: usize) -> Vec<Arm> {
        let mut arms = Vec::new();
        for (b, branch) in self.s.branches.iter().enumerate() {
            if self.gone[b] || branch.points.len() < 2 {
                continue;
            }
            let pieces = &self.of_branch[b];
            for (at_start, end) in [(true, branch.start), (false, branch.end)] {
                if !matches!(end, End::Junction(k) if self.joint[k] == j) {
                    continue;
                }
                let nearest = if at_start {
                    pieces.first().map(|p| 2 * p)
                } else {
                    pieces.last().map(|p| 2 * p + 1)
                };
                let reaches = |side: &usize| {
                    let (from, to) = self.gap(b, *side);
                    to - from <= SHARP_REACH * self.w
                        && self.stays_near(b, side / 2, from, to, STRAY)
                };
                arms.push(Arm {
                    branch: b,
                    side: nearest.filter(reaches),
                });
            }
        }
        arms
    }

    /// The branches that may be bridges, with the two joints they connect.
    fn bridges(&self) -> Vec<(usize, usize, usize)> {
        let short = |b: usize| self.traced[b].path.length() < BRIDGE * self.w;
        (0..self.traced.len())
            .filter(|b| !self.gone[*b] && short(*b))
            .filter_map(
                |b| match (self.s.branches[b].start, self.s.branches[b].end) {
                    (End::Junction(j), End::Junction(k)) if self.joint[j] != self.joint[k] => {
                        Some((b, self.joint[j], self.joint[k]))
                    }
                    _ => None,
                },
            )
            .collect()
    }

    /// Takes out every bridge whose other strokes all cross in one place
    /// near it: the two junctions are one then.
    fn remove_bridges(&mut self) {
        while let Some((b, j, k)) = self
            .bridges()
            .into_iter()
            .find(|(b, j, k)| self.crosses_at_bridge(*b, *j, *k))
        {
            self.remove_bridge(b, j, k);
        }
    }

    /// Takes out the bridge `b`: the joint `k` becomes part of `j`.
    fn remove_bridge(&mut self, b: usize, j: usize, k: usize) {
        self.gone[b] = true;
        for joint in &mut self.joint {
            if *joint == k {
                *joint = j;
            }
        }
    }

    /// Takes out a bridge that would run backwards, because the points at
    /// its two ends changed places: in the middle of a heavy "X" it would
    /// draw a small triangle. Its strokes share one point instead. Whether
    /// there was one: the strokes must be put together again then.
    fn remove_backward_bridge(&mut self) -> bool {
        let backward = |(b, j, k): &(usize, usize, usize)| {
            let points = &self.traced[*b].path.points;
            let was = points[points.len() - 1] - points[0];
            let is = self.meetings[*k].at - self.meetings[*j].at;
            was.dot(is) < 0.0 && !self.is_loop(*b, *j, *k)
        };
        let Some((b, j, k)) = self.bridges().into_iter().find(backward) else {
            return false;
        };
        self.remove_bridge(b, j, k);
        true
    }

    /// The branch ends at the joints `j` and `k` without those of the
    /// bridge `b` between them.
    fn arms_beside(&self, b: usize, j: usize, k: usize) -> Vec<Arm> {
        [j, k]
            .iter()
            .flat_map(|j| self.arms(*j))
            .filter(|a| a.branch != b)
            .collect()
    }

    /// Whether another branch connects the two joints of the bridge `b`
    /// too: a loop, which must stay.
    fn is_loop(&self, b: usize, j: usize, k: usize) -> bool {
        let arms = self.arms_beside(b, j, k);
        arms.iter()
            .enumerate()
            .any(|(n, a)| arms[..n].iter().any(|o| o.branch == a.branch))
    }

    /// Whether the strokes at the joints `j` and `k` of the bridge `b` all
    /// cross in one place near it.
    fn crosses_at_bridge(&self, b: usize, j: usize, k: usize) -> bool {
        let sides: Option<Vec<usize>> = self.arms_beside(b, j, k).iter().map(|a| a.side).collect();
        let (false, Some(sides)) = (self.is_loop(b, j, k), sides) else {
            return false;
        };
        let lines: Vec<Line> = sides.iter().map(|s| self.own(*s).0).collect();
        // Where the two that cross most squarely do.
        let mut best: Option<(f64, Point)> = None;
        for (n, l) in lines.iter().enumerate() {
            for m in &lines[..n] {
                let square = l.u.cross(m.u).abs();
                if best.is_none_or(|(s, _)| square > s)
                    && let Some(q) = crossing(l, m)
                {
                    best = Some((square, q));
                }
            }
        }
        let Some((_, q)) = best else { return false };
        let points = &self.traced[b].path.points;
        points.iter().any(|p| p.distance(q) <= self.w)
            && lines
                .iter()
                .all(|l| l.foot(q).distance(q) <= MEETS * self.w)
    }

    /// Where a stroke runs on over a bridge too short to have a straight
    /// part of its own, the bridge becomes a piece of it: the arm of a "K"
    /// between its leg and the stem.
    fn continue_over_bridges(&mut self) {
        for (b, j, k) in self.bridges() {
            if !self.of_branch[b].is_empty() {
                continue;
            }
            let points = &self.traced[b].path.points;
            let (from, to) = (points[0], points[points.len() - 1]);
            let mut best: Option<(f64, usize)> = None;
            for side in [j, k]
                .iter()
                .flat_map(|j| self.arms(*j))
                .filter_map(|a| a.side)
            {
                let line = self.own(side).0;
                let off = |p: Point| line.foot(p).distance(p);
                let far = off(from).max(off(to));
                if far <= ALONG * self.w && best.is_none_or(|(f, _)| far < f) {
                    best = Some((far, side));
                }
            }
            let Some((_, side)) = best else { continue };
            let mut run = self.pieces[side / 2].run.clone();
            if run.line.u.dot(to - from) < 0.0 {
                run.line.u = -run.line.u;
                run.edges.reverse();
            }
            run.end_edges = [run.edges; 2];
            (run.from, run.to) = (0.0, self.traced[b].path.length());
            self.add_piece(b, run);
        }
    }

    /// Links the sides where one stroke goes on: within a branch and
    /// through a junction.
    fn link(&mut self) {
        self.linked.fill(None);
        for b in 0..self.of_branch.len() {
            for n in 1..self.of_branch[b].len() {
                let (p, q) = (self.of_branch[b][n - 1], self.of_branch[b][n]);
                let (from, to) = (self.pieces[p].run.to, self.pieces[q].run.from);
                if self.runs_on(2 * p + 1, 2 * q).is_some()
                    && !self.kinks(2 * p + 1, 2 * q)
                    && self.stays_near(b, p, from, to, ALONG)
                {
                    self.link_sides(2 * p + 1, 2 * q);
                }
            }
        }
        for j in 0..self.joint.len() {
            let mut open: Vec<usize> = self
                .arms(j)
                .iter()
                .filter_map(|a| a.side.map(|side| (a.branch, side)))
                .filter(|(b, side)| {
                    let (from, to) = self.gap(*b, *side);
                    self.stays_near(*b, side / 2, from, to, ALONG)
                })
                .map(|(_, side)| side)
                .collect();
            // The straightest pair first.
            loop {
                let mut best: Option<(f64, usize, usize)> = None;
                for n in 0..open.len() {
                    for m in 0..n {
                        if let Some(t) = self.runs_on(open[m], open[n])
                            && best.is_none_or(|(b, ..)| t < b)
                            && self.on_one_line(open[m], open[n])
                        {
                            best = Some((t, m, n));
                        }
                    }
                }
                let Some((_, m, n)) = best else { break };
                let (e, d) = (open.remove(n), open.remove(m));
                self.link_sides(d, e);
            }
        }
    }

    fn link_sides(&mut self, a: usize, b: usize) {
        self.linked[a] = Some(b);
        self.linked[b] = Some(a);
    }

    /// Whether the stroke at side `a` goes straight on at side `b`: how
    /// much it turns, radians.
    fn runs_on(&self, a: usize, b: usize) -> Option<f64> {
        let ((l, p), (m, q)) = (self.own(a), self.own(b));
        let t = turn(self.out(a, &l), -self.out(b, &m));
        let mid = p.midpoint(q);
        (a / 2 != b / 2
            && t < ONE_STROKE_DEG.to_radians()
            && l.foot(mid).distance(m.foot(mid)) <= ONE_STROKE_OFF * self.w)
            .then_some(t)
    }

    /// Whether the strokes that the sides `a` and `b` belong to are one
    /// stroke together: every piece begins and ends near the line it gets.
    fn on_one_line(&self, a: usize, b: usize) -> bool {
        let mut members = self.members(a / 2);
        members.extend(self.members(b / 2));
        members.sort_unstable();
        let sides = || members.iter().flat_map(|m| [2 * m, 2 * m + 1]);
        let mut line = self.longest(&members).line;
        // A slanted stroke is aimed from its one end to the other.
        let outer: Vec<Point> = sides()
            .filter(|s| self.linked[*s].is_none() && *s != a && *s != b)
            .map(|s| self.own(s).1)
            .collect();
        if let [p, q] = outer[..]
            && !is_upright(&line)
            && p != q
        {
            line = Line {
                p,
                u: (q - p).normalize(),
            };
        }
        sides()
            .map(|s| self.own(s).1)
            .all(|p| line.foot(p).distance(p) <= ONE_STROKE_END * self.w)
    }

    /// Whether the lines at two sides that face each other on a branch cross
    /// between them: a slight kink, which stays one.
    fn kinks(&self, a: usize, b: usize) -> bool {
        let ((l, p), (m, q)) = (self.own(a), self.own(b));
        let near = |c: Point| p.distance(c).max(q.distance(c)) <= REACH * self.w;
        crossing(&l, &m).is_some_and(near)
    }

    /// Whether the branch `b` keeps near the line of its piece `p` between
    /// two places on it: at most `off` times `w` beside it.
    fn stays_near(&self, b: usize, p: usize, from: f64, to: f64, off: f64) -> bool {
        let path = &self.traced[b].path;
        let line = self.pieces[p].run.line;
        path.points
            .iter()
            .zip(&path.at)
            .filter(|(_, at)| **at >= from && **at <= to)
            .all(|(p, _)| line.foot(*p).distance(*p) <= off * self.w)
    }

    /// The pieces linked to `piece` and itself, by number.
    fn members(&self, piece: usize) -> Vec<usize> {
        let mut members = vec![piece];
        let mut n = 0;
        while n < members.len() {
            for side in [2 * members[n], 2 * members[n] + 1] {
                if let Some(next) = self.linked[side].map(|s| s / 2)
                    && !members.contains(&next)
                {
                    members.push(next);
                }
            }
            n += 1;
        }
        members.sort_unstable();
        members
    }

    /// The longest of `members`, the first of equal ones: its line is that
    /// of the stroke.
    fn longest(&self, members: &[usize]) -> &Run {
        let mut longest = &self.pieces[members[0]].run;
        for m in members {
            let run = &self.pieces[*m].run;
            if run.to - run.from > longest.to - longest.from {
                longest = run;
            }
        }
        longest
    }

    /// The linked pieces as one straight each.
    fn make_straights(&mut self) {
        self.straights.clear();
        let mut seen = vec![false; self.pieces.len()];
        for first in 0..self.pieces.len() {
            if seen[first] {
                continue;
            }
            let members = self.members(first);
            let line = self.longest(&members).line;
            let (mut width, mut length) = (f64::INFINITY, 0.0);
            for m in &members {
                let run = &self.pieces[*m].run;
                width = width.min(run.width);
                length += run.to - run.from;
            }
            let straight = Straight {
                line,
                width,
                length,
                fixed: is_upright(&line),
            };
            for m in members {
                seen[m] = true;
                self.pieces[m].straight = self.straights.len();
            }
            self.straights.push(straight);
        }
    }

    fn straight(&self, side: usize) -> &Straight {
        &self.straights[self.pieces[side / 2].straight]
    }

    /// Finds the meetings: the junctions, then the corners.
    fn meet(&mut self) {
        self.meetings.clear();
        self.meeting_of.fill(None);
        for j in 0..self.joint.len() {
            let meeting = self.joint_at(j);
            self.add_meeting(meeting);
        }
        for b in 0..self.of_branch.len() {
            let pieces = self.of_branch[b].clone();
            let mut pairs: Vec<(usize, usize)> = pieces
                .windows(2)
                .map(|p| (2 * p[0] + 1, 2 * p[1]))
                .collect();
            if self.s.branches[b].start == End::Loop && pieces.len() > 1 {
                pairs.push((2 * pieces[pieces.len() - 1] + 1, 2 * pieces[0]));
            }
            for (p, q) in pairs {
                if !self.gone[b]
                    && self.linked[p].is_none()
                    && let Some(at) = self.corner(p, q)
                {
                    self.add_meeting(Meeting {
                        sides: vec![p, q],
                        at,
                        junction: None,
                    });
                }
            }
        }
    }

    fn add_meeting(&mut self, meeting: Meeting) {
        for side in &meeting.sides {
            self.meeting_of[*side] = Some(self.meetings.len());
        }
        self.meetings.push(meeting);
    }

    /// The junction `j`: the strokes that reach it, and their point.
    fn joint_at(&self, j: usize) -> Meeting {
        let junction = {
            let [x, y] = self.s.junctions[j];
            Point::new(x, y)
        };
        let mut meeting = Meeting {
            sides: self.arms(j).iter().filter_map(|a| a.side).collect(),
            at: junction,
            junction: Some(junction),
        };
        // Leave out strokes that miss the point, one at a time: without
        // them it moves.
        while !meeting.sides.is_empty() {
            let Some(at) = self.point_of(&meeting.sides, Some(junction)) else {
                meeting.sides.clear();
                break;
            };
            let mut worst = (1.0, None);
            for (n, side) in meeting.sides.iter().enumerate() {
                let far = self.misses(*side, &meeting.sides, at, MEETS);
                if far > worst.0 {
                    worst = (far, Some(n));
                }
            }
            match worst.1 {
                Some(n) => {
                    meeting.sides.remove(n);
                }
                None => {
                    meeting.at = at;
                    break;
                }
            }
        }
        meeting
    }

    /// How badly the stroke at `side` misses the point `at` of `sides`:
    /// more than 1 when it is more than `off` times `w` beside its line or
    /// beyond its reach, or when the point lies behind the whole piece.
    fn misses(&self, side: usize, sides: &[usize], at: Point, off: f64) -> f64 {
        // It runs through: the point is put on its line.
        if self.linked[side].is_some() {
            return 0.0;
        }
        let line = self.straight(side).line;
        let out = self.out(side, &line);
        let end = line.foot(self.pieces[side / 2].ends[side % 2]);
        let other = line.foot(self.pieces[side / 2].ends[1 - side % 2]);
        if (at - other).dot(out) <= 0.0 {
            return f64::INFINITY;
        }
        let sharp = sides.iter().any(|o| self.sharp(side, *o));
        let reach = if sharp { SHARP_REACH } else { REACH };
        let far = end.distance(line.foot(at)) / (reach * self.w);
        let beside = line.foot(at).distance(at) / (off * self.w);
        far.max(beside)
    }

    /// Whether the strokes at the sides `a` and `b` make a sharp point.
    fn sharp(&self, a: usize, b: usize) -> bool {
        let out = |side: usize| self.out(side, &self.straight(side).line);
        a != b && turn(out(a), out(b)) < SHARP_DEG.to_radians()
    }

    /// The corner between the sides `a` and `b` of pieces that follow each
    /// other, when there is one.
    fn corner(&self, a: usize, b: usize) -> Option<Point> {
        let sides = [a, b];
        let (l, m) = (self.straight(a).line, self.straight(b).line);
        let (out_a, out_b) = (self.out(a, &l), self.out(b, &m));
        let cross = crossing(&l, &m)?;
        let mut flat = FLAT * self.w;
        if self.sharp(a, b) {
            // The end of an upright stem is wide itself.
            for side in sides {
                if self.straight(side).fixed {
                    flat += self.straight(side).width / 2.0;
                }
            }
        }
        let at = self.point_of(&sides, None)?;
        let reached =
            |p: Point, off: f64| sides.iter().all(|s| self.misses(*s, &sides, p, off) <= 1.0);
        if !reached(cross, MEETS) || !reached(at, LEANS) {
            return None;
        }
        // The edges on the outer side of the turn reach the corner, or end
        // at its flat tip. A curve between them is longer than that.
        let outer = usize::from(out_a.cross(-out_b) > 0.0);
        let mut tip: Option<(f64, Point, Point)> = None;
        for e in self.beside(a, outer) {
            for f in self.beside(b, outer) {
                let (p, q) = (self.edge_end(e, out_a), self.edge_end(f, out_b));
                // Beside a slight kink the outer edge can run straight on.
                let wide = if e == f { 0.0 } else { p.distance(q) };
                if tip.is_none_or(|(w, ..)| wide < w) {
                    tip = Some((wide, p, q));
                }
            }
        }
        let (wide, p, q) = tip?;
        let one_edge = |e: &(Point, Point)| *e == (p, q) || *e == (q, p);
        (wide <= flat
            || wide <= FLAT_WIDER * self.w
                && at.distance(cross) <= FLAT_BACK * self.w
                && self.edges.ends.iter().any(one_edge))
        .then_some(at)
    }

    /// The edges on the left (0) or right (1) of the piece of `side`: that
    /// of the whole run, and that of its end there. They differ where the
    /// edge has a slight kink.
    fn beside(&self, side: usize, right: usize) -> [usize; 2] {
        let run = &self.pieces[side / 2].run;
        [run.edges[right], run.end_edges[side % 2][right]]
    }

    /// The end of the edge `e` that lies further in the direction `out`.
    fn edge_end(&self, e: usize, out: Vec2) -> Point {
        let (p, q) = self.edges.ends[e];
        if (q - p).dot(out) > 0.0 { q } else { p }
    }

    /// The point where the strokes at `sides` meet: on the stroke that runs
    /// through, else on an upright or level one, else where they cross.
    /// Strokes that only end here meet far enough inside the letter.
    /// `junction` is where the skeleton has it.
    fn point_of(&self, sides: &[usize], junction: Option<Point>) -> Option<Point> {
        let index = |side: usize| self.pieces[side / 2].straight;
        let through = |side: usize| sides.iter().filter(|s| index(**s) == index(side)).count() > 1;
        // The stroke whose line the point must not leave.
        let mut base: Option<usize> = None;
        for &side in sides {
            let rank = |s: usize| (through(s), self.straight(s).fixed, self.straight(s).length);
            if (through(side) || self.straight(side).fixed)
                && base.is_none_or(|b| {
                    let (r, q) = (rank(side), rank(b));
                    (r.0, r.1)
                        .cmp(&(q.0, q.1))
                        .then(r.2.total_cmp(&q.2))
                        .is_gt()
                })
            {
                base = Some(side);
            }
        }
        let Some(base) = base else {
            let lines: Vec<Line> = sides.iter().map(|s| self.straight(*s).line).collect();
            let at = match (&lines[..], junction) {
                ([line], Some(j)) => return Some(line.foot(j)),
                ([l, m], _) => crossing(l, m)?,
                _ => nearest_to_all(&lines)?,
            };
            let out: Vec2 = sides
                .iter()
                .zip(&lines)
                .fold(Vec2::ZERO, |sum, (s, l)| sum + self.out(*s, l));
            return self.pulled(at, -out, sides);
        };
        let line = self.straight(base).line;
        // Another stroke that runs through decides where on it.
        let others: Vec<usize> = sides
            .iter()
            .copied()
            .filter(|s| index(*s) != index(base))
            .collect();
        let crosses = |only_through: bool| -> Vec<Point> {
            others
                .iter()
                .filter(|s| !only_through || through(**s))
                .filter_map(|s| crossing(&line, &self.straight(*s).line))
                .collect()
        };
        let mut found = crosses(true);
        if found.is_empty() {
            found = crosses(false);
        }
        let at = if found.is_empty() {
            line.foot(junction?)
        } else {
            let sum = found.iter().fold(Vec2::ZERO, |sum, q| sum + (*q - line.p));
            line.foot(line.p + sum / found.len() as f64)
        };
        if through(base) || found.is_empty() {
            return Some(at);
        }
        self.pulled(at, -self.out(base, &line), sides)
    }

    /// `at`, moved along `back` until it lies far enough inside the letter.
    /// `None` when it never does within reach, or only beyond a gap in
    /// another stroke. A corner that is not sharp stays where it is when
    /// that is inside: `back` leads across the strokes there, not along
    /// them.
    fn pulled(&self, at: Point, back: Vec2, sides: &[usize]) -> Option<Point> {
        let thin = sides
            .iter()
            .map(|s| self.straight(*s).width)
            .fold(f64::INFINITY, f64::min);
        let deep = (INSIDE * self.w).min(INSIDE_THIN * thin);
        let inside = |p: Point| self.edges.depth(p) >= deep;
        if inside(at) {
            return Some(at);
        }
        let mut entered = self.edges.depth(at) >= 0.0;
        let sharp = |n: usize| sides[..n].iter().any(|s| self.sharp(*s, sides[n]));
        if entered && !(1..sides.len()).any(sharp) {
            return Some(at);
        }
        if back.hypot() < 1e-6 {
            return None;
        }
        let back = back.normalize();
        // Out first in steps, then to the exact place.
        let step = self.w / 32.0;
        let (mut near, mut far) = (0.0, step);
        while !inside(at + back * far) {
            let deep = self.edges.depth(at + back * far);
            if entered && deep < 0.0 || far >= SHARP_REACH * self.w {
                return None;
            }
            entered |= deep >= 0.0;
            (near, far) = (far, far + step);
        }
        for _ in 0..40 {
            let mid = (near + far) / 2.0;
            if inside(at + back * mid) {
                far = mid;
            } else {
                near = mid;
            }
        }
        Some(at + back * far)
    }

    /// Aims every slanted stroke straight at its two ends, where a meeting
    /// moved off its line, and moves the meetings along with the strokes. A
    /// meeting stays where it is when a stroke would miss the new place.
    fn aim(&mut self) {
        for s in 0..self.straights.len() {
            if let Some(line) = self.aimed(s) {
                self.straights[s].line = line;
            }
        }
        for m in 0..self.meetings.len() {
            let meeting = &self.meetings[m];
            let sides = &meeting.sides;
            let off = if meeting.junction.is_some() {
                MEETS
            } else {
                LEANS
            };
            if let Some(at) = self.point_of(sides, meeting.junction)
                && sides.iter().all(|s| self.misses(*s, sides, at, off) <= 1.0)
            {
                self.meetings[m].at = at;
            }
        }
    }

    /// The line from one end of the straight `s` to the other, when an end
    /// lies off its line now.
    fn aimed(&self, s: usize) -> Option<Line> {
        let straight = &self.straights[s];
        if straight.fixed {
            return None;
        }
        let ends: Vec<Point> = (0..self.linked.len())
            .filter(|side| self.pieces[side / 2].straight == s && self.linked[*side].is_none())
            .map(|side| match self.meeting_of[side] {
                Some(m) => self.meetings[m].at,
                None => self.own(side).1,
            })
            .collect();
        let [a, b] = ends[..] else { return None };
        let off = |p: Point| straight.line.foot(p).distance(p) > SAME_POINT * 1e-3 * self.w;
        if !(off(a) || off(b)) || a.distance(b) <= self.w {
            return None;
        }
        let u = (b - a).normalize();
        Some(Line {
            p: a,
            u: if u.dot(straight.line.u) < 0.0 { -u } else { u },
        })
    }

    /// The branches that are left, drawn, and the junctions that are left.
    fn drawn(&self) -> Skeleton {
        let mut index = vec![0; self.joint.len()];
        let mut junctions = Vec::new();
        for (j, joint) in self.joint.iter().enumerate() {
            // A joint keeps the number of its first junction.
            if *joint == j {
                index[j] = junctions.len();
                junctions.push([self.meetings[j].at.x, self.meetings[j].at.y]);
            }
        }
        let end = |e: End| match e {
            End::Junction(j) => End::Junction(index[self.joint[j]]),
            e => e,
        };
        Skeleton {
            branches: (0..self.s.branches.len())
                .filter(|b| !self.gone[*b])
                .map(|b| Branch {
                    points: self.drawn_branch(b),
                    start: end(self.s.branches[b].start),
                    end: end(self.s.branches[b].end),
                })
                .collect(),
            junctions,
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

    /// The points of the branch `b`: its pieces from meeting to meeting.
    /// Where a piece has none, it goes over into the points of the
    /// skeleton. None of those lies nearer than one step to a piece: they
    /// lie beside its line by a fraction of a pixel, which would give a
    /// tiny hook. A piece that runs into a junction it does not meet stops
    /// one step before it, so the line bends towards it gently.
    fn drawn_branch(&self, b: usize) -> Vec<[f64; 2]> {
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
        if branch.points.len() < 2 || pieces.is_empty() && moved(start) + moved(end) == 0.0 {
            return branch.points.clone();
        }
        let step = STEP * self.w;
        let total = path.length();
        let mut out: Vec<Point> = Vec::new();
        // The points of the skeleton between two places on the path.
        let between = |from: f64, to: f64, out: &mut Vec<Point>| {
            for (p, at) in path.points.iter().zip(&path.at) {
                if *at > from + step && *at < to - step {
                    out.push(*p);
                }
            }
        };
        // Up to where the path is drawn.
        let mut done = f64::NEG_INFINITY;
        match (start, pieces.first()) {
            (Some((at, by)), _) => {
                out.push(at);
                done = by;
            }
            (None, Some(p)) if self.pieces[*p].run.from <= 0.0 => {}
            // The corner of a loop lies where it begins.
            (None, Some(p)) if self.meeting_of[2 * p].is_some() => {}
            _ => {
                out.push(path.points[0]);
                done = 0.0;
            }
        }
        // Where the stroke at hand begins in `out`.
        let mut begins = 0;
        for p in pieces {
            let run = &self.pieces[*p].run;
            let line = self.straights[self.pieces[*p].straight].line;
            for side in [2 * p, 2 * p + 1] {
                let at_start = is_start(side);
                if let Some(m) = self.meeting_of[side] {
                    out.push(self.meetings[m].at);
                } else if self.linked[side].is_some() {
                    // It goes on in the next piece of this branch.
                    continue;
                } else {
                    let at = if at_start {
                        between(done, run.from, &mut out);
                        run.from.max(if start.is_some() { step } else { 0.0 })
                    } else {
                        run.to.min(if end.is_some() { total - step } else { total })
                    };
                    out.push(line.foot(path.point(at)));
                }
                if at_start {
                    begins = out.len() - 1;
                } else if let Some(z) = out.pop() {
                    self.keep_inside(out[begins], z, &run.line, 1, &mut out);
                    out.push(z);
                }
            }
            done = run.to;
        }
        let last = pieces.last().map(|p| 2 * p + 1);
        let meets = last.is_some_and(|side| self.meeting_of[side].is_some());
        match (end, branch.end) {
            (Some((at, by)), _) => {
                if !meets {
                    between(done, total - by, &mut out);
                }
                out.push(at);
            }
            (None, End::Loop) => {
                if !meets {
                    between(done, total, &mut out);
                }
                out.push(out[0]);
            }
            _ if done < total => {
                between(done, total, &mut out);
                out.push(path.points[path.points.len() - 1]);
            }
            _ => {}
        }
        // The end stays exactly where it is, on its junction or on the
        // first point of its loop, also when the point before it goes.
        let tip = out[out.len() - 1];
        out.dedup_by(|b, a| a.distance(*b) <= SAME_POINT * self.w);
        if out.len() < 2 {
            out.push(tip);
        } else if let Some(p) = out.last_mut() {
            *p = tip;
        }
        out.into_iter().map(|p| [p.x, p.y]).collect()
    }
}

/// Whether `side` is the beginning of its piece.
fn is_start(side: usize) -> bool {
    side.is_multiple_of(2)
}

/// Whether `line` is upright or level.
fn is_upright(line: &Line) -> bool {
    line.u.x.abs().min(line.u.y.abs()) <= UPRIGHT_DEG.to_radians().sin()
}

/// Where two lines cross, `None` when they run almost side by side.
fn crossing(l: &Line, m: &Line) -> Option<Point> {
    let square = l.u.cross(m.u);
    (square.abs() > SAME_DEG.to_radians().sin())
        .then(|| l.p + l.u * ((m.p - l.p).cross(m.u) / square))
}

/// The point with the least distance to all `lines` (their squares added).
fn nearest_to_all(lines: &[Line]) -> Option<Point> {
    let origin = lines.first()?.p;
    // Each line gives the part of a step that goes across it.
    let (mut xx, mut xy, mut yy, mut sum) = (0.0, 0.0, 0.0, Vec2::ZERO);
    for l in lines {
        let n = l.u.turn_90();
        let off = n.dot(l.p - origin);
        xx += n.x * n.x;
        xy += n.x * n.y;
        yy += n.y * n.y;
        sum += n * off;
    }
    let det = xx * yy - xy * xy;
    (det > SAME_DEG.to_radians().sin().powi(2)).then(|| {
        origin
            + Vec2::new(
                (yy * sum.x - xy * sum.y) / det,
                (xx * sum.y - xy * sum.x) / det,
            )
    })
}

#[cfg(test)]
mod tests {
    use super::super::redraw;
    use super::super::tests::{along_across, circle, letter, outline, turned};
    use super::*;

    type Ring = Vec<[f64; 2]>;

    /// `rings` drawn again: the skeleton, its lines as text joins them, and
    /// the mean stroke width.
    fn drawn(rings: Vec<Ring>) -> (Skeleton, Vec<Ring>, f64) {
        let (s, rings, w) = letter(rings);
        let r = redraw(&s, &rings, w).unwrap();
        for b in &r.branches {
            for (end, p) in [
                (b.start, b.points[0]),
                (b.end, b.points[b.points.len() - 1]),
            ] {
                if let End::Junction(j) = end {
                    assert_eq!(p, r.junctions[j], "{r:?}");
                }
            }
        }
        let lines = r.joined();
        (r, lines, w)
    }

    fn near(p: [f64; 2], q: [f64; 2], by: f64) -> bool {
        (p[0] - q[0]).hypot(p[1] - q[1]) <= by
    }

    /// The inner points of `line` where it turns more than a millionth of
    /// a degree: a joint in the middle of a straight stroke is none.
    fn turns(line: &[[f64; 2]]) -> Vec<[f64; 2]> {
        let to = |a: [f64; 2], b: [f64; 2]| Vec2::new(b[0] - a[0], b[1] - a[1]);
        line.windows(3)
            .filter(|p| turn(to(p[0], p[1]), to(p[1], p[2])).to_degrees() > 1e-6)
            .map(|p| p[1])
            .collect()
    }

    /// Bars 1 wide that leave `c` at the angles `degs` (rising, at most
    /// 180 degrees apart), each `length` long.
    fn star(c: [f64; 2], degs: &[f64], length: f64) -> Ring {
        let c = Point::new(c[0], c[1]);
        let mut ring = Vec::new();
        for (k, deg) in degs.iter().enumerate() {
            let u = Vec2::from_angle(deg.to_radians());
            let v = Vec2::from_angle(degs[(k + 1) % degs.len()].to_radians());
            let (n, m) = (u.turn_90() / 2.0, v.turn_90() / 2.0);
            let (n, m) = if u.cross(n) > 0.0 { (n, m) } else { (-n, -m) };
            ring.extend([c + u * length - n, c + u * length + n]);
            // The corner between this arm and the next one.
            if u.cross(v).abs() > 1e-9 {
                let t = (-m - n).cross(v) / u.cross(v);
                ring.push(c + n + u * t);
            }
        }
        ring.into_iter().map(|p| [p.x, p.y]).collect()
    }

    /// A "V" 10 wide and 10 high with strokes 1 thick and a flat tip.
    fn v(flat: f64) -> Ring {
        let dx = 5.0 - flat / 2.0;
        let h = dx.hypot(10.0) / 10.0;
        let inner = 10.0 - (5.0 - h) * 10.0 / dx;
        let mut ring = vec![[0.0, 10.0], [5.0 - flat / 2.0, 0.0]];
        if flat > 0.0 {
            ring.push([5.0 + flat / 2.0, 0.0]);
        }
        ring.extend([[10.0, 10.0], [10.0 - h, 10.0], [5.0, inner], [h, 10.0]]);
        ring
    }

    /// An "A" with the strokes and the tip of [`v`], and a bar 1 thick.
    fn a(flat: f64) -> Vec<Ring> {
        let dx = 5.0 - flat / 2.0;
        let h = dx.hypot(10.0) / 10.0;
        // The inner edge of the left leg.
        let x = |y: f64| h + y * dx / 10.0;
        let mut outer = vec![
            [0.0, 0.0],
            [h, 0.0],
            [x(3.0), 3.0],
            [10.0 - x(3.0), 3.0],
            [10.0 - h, 0.0],
            [10.0, 0.0],
            [5.0 + flat / 2.0, 10.0],
        ];
        if flat > 0.0 {
            outer.push([5.0 - flat / 2.0, 10.0]);
        }
        let hole = vec![
            [x(4.0), 4.0],
            [5.0, (5.0 - h) * 10.0 / dx],
            [10.0 - x(4.0), 4.0],
        ];
        vec![outer, hole]
    }

    /// An "N" with stems 1 wide. The upper edge of its diagonal begins `by`
    /// along the top, the lower one `high` up its stem; the other end is
    /// the same turned round.
    fn n(by: f64, high: f64) -> Ring {
        vec![
            [0.0, 0.0],
            [1.0, 0.0],
            [1.0, high],
            [8.0 - by, 0.0],
            [8.0, 0.0],
            [8.0, 10.0],
            [7.0, 10.0],
            [7.0, 10.0 - high],
            [by, 10.0],
            [0.0, 10.0],
        ]
    }

    #[test]
    fn an_l_has_a_square_corner() {
        let ring = [
            [0.0, 0.0],
            [6.0, 0.0],
            [6.0, 1.0],
            [1.0, 1.0],
            [1.0, 10.0],
            [0.0, 10.0],
        ];
        for deg in [0.0, 20.0] {
            let (_, lines, _) = drawn(vec![turned(&ring, deg)]);
            assert_eq!(lines.len(), 1, "{lines:?}");
            assert_eq!(lines[0].len(), 3, "{lines:?}");
            let corner = turned(&[[0.5, 0.5]], deg)[0];
            assert!(near(lines[0][1], corner, 1e-6), "{lines:?}");
        }
    }

    #[test]
    fn a_v_and_an_a_have_one_point() {
        for share in [0.0, 0.6, 1.0, 1.29] {
            // The mean width hardly depends on the flat tip.
            let flat = share * letter(vec![v(share)]).2;
            let (_, lines, w) = drawn(vec![v(flat)]);
            assert_eq!(lines.len(), 1, "{share}: {lines:?}");
            assert_eq!(lines[0].len(), 3, "{share}: {lines:?}");
            let tip = lines[0][1];
            assert!((tip[0] - 5.0).abs() < 1e-6, "{share}: {lines:?}");
            assert!(tip[1] >= 0.35 * w - 1e-6, "{share}: {lines:?}");
            assert!(tip[1] < 2.0 * w, "{share}: {lines:?}");

            let (r, lines, w) = drawn(a(flat));
            assert_eq!((r.branches.len(), r.junctions.len()), (4, 2), "{r:?}");
            let tips: Vec<_> = lines.iter().flat_map(|l| turns(l)).collect();
            assert_eq!(tips.len(), 1, "{share}: {lines:?}");
            assert!((tips[0][0] - 5.0).abs() < 1e-6, "{share}: {lines:?}");
            assert!(10.0 - tips[0][1] >= 0.35 * w - 1e-6, "{share}: {lines:?}");
            assert!(10.0 - tips[0][1] < 2.0 * w, "{share}: {lines:?}");
        }
    }

    #[test]
    fn a_wide_flat_top_is_no_point() {
        // A little wider than 1.3 still is one (the "A" of IBM Plex Sans
        // has 1.41), but not in a narrow letter, where the strokes cross
        // far outside.
        let (dx, h) = (1.75, 1.75_f64.hypot(10.0) / 10.0);
        let narrow = vec![
            [0.0, 10.0],
            [dx, 0.0],
            [dx + 1.45, 0.0],
            [2.0 * dx + 1.45, 10.0],
            [2.0 * dx + 1.45 - h, 10.0],
            [dx + 0.725, 10.0 - (dx + 0.725 - h) * 10.0 / dx],
            [h, 10.0],
        ];
        for (ring, points) in [(v(1.45), true), (narrow, false), (v(2.0), false)] {
            let (_, lines, _) = drawn(vec![ring]);
            assert_eq!(lines[0].len() == 3, points, "{lines:?}");
        }
    }

    #[test]
    fn the_stems_of_an_n_stay_upright() {
        // The middle of the diagonal meets that of a stem too near the
        // edge, or outside the letter.
        for (by, high) in [(1.0, 8.0), (1.3, 8.0), (1.6, 8.0), (1.75, 9.2)] {
            let ring = n(by, high);
            let (_, lines, w) = drawn(vec![ring.clone()]);
            assert_eq!(lines.len(), 1, "{by}: {lines:?}");
            let mut line = lines[0].clone();
            if line[0][0] > 4.0 {
                line.reverse();
            }
            let last = line.len() - 1;
            for (k, x) in [(0, 0.5), (1, 0.5), (last - 1, 7.5), (last, 7.5)] {
                assert!((line[k][0] - x).abs() < 1e-6, "{by}: {line:?}");
            }
            assert!(10.0 - line[1][1] >= 0.35 * w - 1e-6, "{by}: {line:?}");
            assert!(line[last - 1][1] >= 0.35 * w - 1e-6, "{by}: {line:?}");
            // The last one is so wide that its diagonal must go round both
            // inner corners.
            let points = if by < 1.7 { 4 } else { 6 };
            assert_eq!(line.len(), points, "{by}: {line:?}");
            assert!(least_depth(&line, &[ring], w) > 0.02, "{by}: {line:?}");
        }
    }

    #[test]
    fn a_t_has_no_dent() {
        for deg in [0.0, 20.0] {
            let ring = star([0.0, 0.0], &[-90.0, 0.0, 180.0], 5.0);
            let (r, lines, _) = drawn(vec![turned(&ring, deg)]);
            assert_eq!((r.branches.len(), r.junctions.len()), (3, 1), "{r:?}");
            let joint = turned(&[[0.0, 0.0]], deg)[0];
            assert!(near(r.junctions[0], joint, 1e-6), "{r:?}");
            assert!(r.branches.iter().all(|b| b.points.len() == 2), "{r:?}");
            assert!(lines.iter().all(|l| turns(l).is_empty()), "{lines:?}");
        }
    }

    #[test]
    fn an_h_has_no_dent() {
        // Wide, and so narrow that its bar is as short as a bridge.
        for x in [6.0, 2.4] {
            let ring = vec![
                [0.0, 0.0],
                [1.0, 0.0],
                [1.0, 4.5],
                [x, 4.5],
                [x, 0.0],
                [x + 1.0, 0.0],
                [x + 1.0, 10.0],
                [x, 10.0],
                [x, 5.5],
                [1.0, 5.5],
                [1.0, 10.0],
                [0.0, 10.0],
            ];
            let (r, _, _) = drawn(vec![ring]);
            assert_eq!((r.branches.len(), r.junctions.len()), (5, 2), "{r:?}");
            for b in &r.branches {
                assert_eq!(b.points.len(), 2, "{b:?}");
                let on = |c: usize, at: f64| b.points.iter().all(|p| (p[c] - at).abs() < 1e-6);
                assert!(on(0, 0.5) || on(0, x + 0.5) || on(1, 5.0), "{b:?}");
            }
        }
    }

    #[test]
    fn an_x_is_two_lines_that_cross() {
        for deg in [50.0, 60.0, 35.0] {
            let degs = [deg, 180.0 - deg, 180.0 + deg, 360.0 - deg];
            let (r, lines, _) = drawn(vec![star([5.0, 5.0], &degs, 6.0)]);
            // Each line is its two ends and the crossing, which the two
            // share: a skeleton has a junction where branches meet.
            assert_eq!((r.branches.len(), r.junctions.len()), (4, 1), "{r:?}");
            assert!(near(r.junctions[0], [5.0, 5.0], 1e-6), "{r:?}");
            assert!(r.branches.iter().all(|b| b.points.len() == 2), "{r:?}");
            assert_eq!(lines.len(), 2, "{lines:?}");
            assert!(lines.iter().all(|l| turns(l).is_empty()), "{lines:?}");
        }
    }

    #[test]
    fn a_k_meets_its_stem_in_one_place() {
        let ring = star([0.5, 5.0], &[-90.0, -42.0, 42.0, 90.0], 5.0);
        let (r, _, _) = drawn(vec![ring]);
        assert_eq!((r.branches.len(), r.junctions.len()), (4, 1), "{r:?}");
        assert!(near(r.junctions[0], [0.5, 5.0], 1e-6), "{r:?}");
        assert!(r.branches.iter().all(|b| b.points.len() == 2), "{r:?}");
    }

    #[test]
    fn a_leg_that_leaves_the_arm_of_a_k_meets_it_on_its_middle() {
        // The arm rises at 45 degrees from the stem at 0.5,4; the leg
        // falls at 45 from the arm. Once so near the stem that the arm
        // between them has no straight part of its own.
        let h = 0.5_f64.sqrt();
        for x in [3.5, 1.7, 1.3] {
            let y = x + 3.5;
            // The ends of the leg and the arm.
            let (leg, arm) = ([x + 5.0, y - 5.0], [7.5, 11.0]);
            let ring = vec![
                [0.0, 0.0],
                [1.0, 0.0],
                [1.0, 4.5 - h],
                [x, y - h],
                [leg[0] - h / 2.0, leg[1] - h / 2.0],
                [leg[0] + h / 2.0, leg[1] + h / 2.0],
                [x + h, y],
                [arm[0] + h / 2.0, arm[1] - h / 2.0],
                [arm[0] - h / 2.0, arm[1] + h / 2.0],
                [1.0, 4.5 + h],
                [1.0, 11.0],
                [0.0, 11.0],
            ];
            let (r, _, _) = drawn(vec![ring]);
            assert_eq!((r.branches.len(), r.junctions.len()), (5, 2), "{r:?}");
            for at in [[0.5, 4.0], [x, y]] {
                assert!(r.junctions.iter().any(|j| near(*j, at, 1e-6)), "{r:?}");
            }
            assert!(r.branches.iter().all(|b| b.points.len() == 2), "{r:?}");
        }
    }

    #[test]
    fn a_round_corner_is_no_square_one() {
        // A quarter ring, 2 to its middle, between two straight strokes.
        let arc = |r: f64| {
            (0..=12).map(move |k| {
                let a = std::f64::consts::PI * (1.0 + f64::from(k) / 24.0);
                [2.5 + r * a.cos(), 2.5 + r * a.sin()]
            })
        };
        let mut ring = vec![[1.0, 10.0], [0.0, 10.0]];
        ring.extend(arc(2.5));
        ring.extend([[8.0, 0.0], [8.0, 1.0]]);
        ring.extend(arc(1.5).collect::<Vec<_>>().into_iter().rev());
        let (_, lines, _) = drawn(vec![ring]);
        assert_eq!(lines.len(), 1);
        for p in &lines[0] {
            assert!(!near(*p, [0.5, 0.5], 0.5), "{lines:?}");
        }
        assert!(turns(&lines[0]).len() > 3, "{lines:?}");
    }

    #[test]
    fn a_frame_has_four_corners() {
        let outer = [[0.0, 0.0], [8.0, 0.0], [8.0, 10.0], [0.0, 10.0]];
        let hole = [[1.0, 1.0], [1.0, 9.0], [7.0, 9.0], [7.0, 1.0]];
        for deg in [0.0, 20.0] {
            let (r, _, _) = drawn(vec![turned(&outer, deg), turned(&hole, deg)]);
            assert_eq!(r.branches.len(), 1, "{r:?}");
            let points = &r.branches[0].points;
            assert_eq!(points.len(), 5, "{points:?}");
            assert_eq!(points.first(), points.last());
            for c in turned(&[[0.5, 0.5], [7.5, 0.5], [7.5, 9.5], [0.5, 9.5]], deg) {
                assert!(points.iter().any(|p| near(*p, c, 1e-6)), "{points:?}");
            }
        }
    }

    #[test]
    fn two_pieces_with_a_slight_kink_meet_where_they_cross() {
        // Each edge turns 4 degrees in its middle.
        let s = 2.0_f64.to_radians().tan();
        let ring = vec![
            [-6.0, -6.0 * s],
            [0.0, 0.0],
            [6.0, -6.0 * s],
            [6.0, 1.0 - 6.0 * s],
            [0.0, 1.0],
            [-6.0, 1.0 - 6.0 * s],
        ];
        let (_, lines, _) = drawn(vec![ring]);
        assert_eq!(lines[0].len(), 3, "{lines:?}");
        assert!(near(lines[0][1], [0.0, 0.5], 1e-6), "{lines:?}");
    }

    /// How far inside the letter `line` lies at its worst place, in `w`.
    fn least_depth(line: &[[f64; 2]], rings: &[Ring], w: f64) -> f64 {
        let edges = Edges::of(rings, w);
        let mut least = f64::INFINITY;
        for p in line.windows(2) {
            let (a, b) = (
                Point::from((p[0][0], p[0][1])),
                Point::from((p[1][0], p[1][1])),
            );
            for k in 0..=100 {
                least = least.min(edges.depth(a.lerp(b, f64::from(k) / 100.0)) / w);
            }
        }
        least
    }

    #[test]
    fn a_w_whose_edges_have_slight_kinks_has_three_points() {
        // The "W" of IBM Plex Sans Regular. Its edges turn 1 to 2 degrees
        // half way, each at another height.
        let ring = outline(
            "M2.722,0 L0.287,10 L1.562,10 L2.636,5.186 L3.467,1.447 L3.496,1.447 L4.427,5.186 \
             L5.688,10 L7.063,10 L8.281,5.186 L9.212,1.461 L9.255,1.461 L10.115,5.186 \
             L11.246,10 L12.479,10 L9.914,0 L8.582,0 L7.278,4.986 L6.361,8.653 L6.332,8.653 \
             L5.387,4.986 L4.054,0 Z",
        );
        let (_, lines, _) = drawn(vec![ring]);
        assert_eq!(lines.len(), 1);
        let to = |a: [f64; 2], b: [f64; 2]| Vec2::new(b[0] - a[0], b[1] - a[1]);
        let turns: Vec<f64> = lines[0]
            .windows(3)
            .map(|p| turn(to(p[0], p[1]), to(p[1], p[2])).to_degrees())
            .collect();
        assert_eq!(turns.iter().filter(|t| **t > 140.0).count(), 3, "{lines:?}");
        assert!(turns.iter().all(|t| *t > 140.0 || *t < 6.0), "{turns:?}");
    }

    #[test]
    fn a_diagonal_that_leans_to_its_stem_stays_inside() {
        // The "4" of IBM Plex Sans Regular: the straight way to the upper
        // end of its stem cuts the inner corner below it.
        let rings = vec![
            outline(
                "M5.372,0 L5.372,1.963 L0.544,1.963 L0.544,3.023 L4.728,10 L6.519,10 L6.519,2.966 \
                 L7.966,2.966 L7.966,1.963 L6.519,1.963 L6.519,0 Z",
            ),
            outline("M1.676,2.966 L5.372,2.966 L5.372,9.069 L5.301,9.069 Z"),
        ];
        let (r, lines, w) = drawn(rings.clone());
        for line in &lines {
            let deep = least_depth(line, &rings, w);
            assert!(deep > 0.02, "{deep}: {lines:?}");
        }
        // The stem and the bar cross, and the diagonal joins them: one
        // junction, and the stem is straight up to its end.
        assert_eq!((r.branches.len(), r.junctions.len()), (3, 1), "{r:?}");
        assert!(near(r.junctions[0], [5.9455, 2.4645], 1e-6), "{r:?}");
    }

    #[test]
    fn a_hairline_ends_in_a_point_too() {
        // An "N" with stems 0.3 wide: no place in them is deeper than
        // 0.15, less than half of 0.35 `w`.
        for by in [0.7, 0.85] {
            let ring = vec![
                [0.0, 0.0],
                [0.3, 0.0],
                [0.3, 9.2],
                [8.0 - by, 0.0],
                [8.0, 0.0],
                [8.0, 10.0],
                [7.7, 10.0],
                [7.7, 0.8],
                [by, 10.0],
                [0.0, 10.0],
            ];
            let (_, lines, w) = drawn(vec![ring]);
            for (x, y) in [(0.15, 10.0), (7.85, 0.0)] {
                let meets = |p: &[f64; 2]| (p[0] - x).abs() < 1e-6 && (p[1] - y).abs() < 0.5;
                assert!(lines[0].iter().any(meets), "{by}, {w}: {lines:?}");
            }
        }
    }

    #[test]
    fn the_tip_of_a_narrow_v_reaches_far() {
        // The strokes part 3 widths above the tip.
        let ring = vec![
            [0.0, 10.0],
            [1.8, 0.0],
            [3.6, 10.0],
            [2.584, 10.0],
            [1.8, 5.644],
            [1.016, 10.0],
        ];
        let (_, lines, _) = drawn(vec![ring]);
        assert_eq!(lines[0].len(), 3, "{lines:?}");
        assert!((lines[0][1][0] - 1.8).abs() < 1e-6, "{lines:?}");
    }

    #[test]
    fn the_bowls_of_a_b_do_not_become_corners() {
        // The "B" of IBM Plex Sans SemiBold: its bars are straight and end
        // not far from its waist, but its bowls lie between.
        let rings = vec![
            outline(
                "M1.175,10 L5.802,10 Q6.418,10 6.913,9.814 Q7.407,9.628 7.751,9.298 \
                 Q8.095,8.968 8.274,8.489 Q8.453,8.009 8.453,7.436 Q8.453,6.862 8.302,6.468 \
                 Q8.152,6.074 7.901,5.817 Q7.65,5.559 7.328,5.43 Q7.006,5.301 6.662,5.287 \
                 L6.662,5.201 Q6.991,5.201 7.371,5.072 Q7.751,4.943 8.073,4.663 \
                 Q8.395,4.384 8.61,3.947 Q8.825,3.51 8.825,2.865 Q8.825,2.264 8.632,1.741 \
                 Q8.438,1.218 8.095,0.831 Q7.751,0.444 7.278,0.222 Q6.805,0 6.246,0 \
                 L1.175,0 Z",
            ),
            outline(
                "M3.066,1.605 L5.702,1.605 Q6.246,1.605 6.547,1.884 Q6.848,2.163 6.848,2.693 \
                 L6.848,3.181 Q6.848,3.711 6.547,3.997 Q6.246,4.284 5.702,4.284 L3.066,4.284 Z",
            ),
            outline(
                "M3.066,5.831 L5.401,5.831 Q5.917,5.831 6.203,6.11 Q6.49,6.39 6.49,6.891 \
                 L6.49,7.335 Q6.49,7.837 6.203,8.116 Q5.917,8.395 5.401,8.395 L3.066,8.395 Z",
            ),
        ];
        let (_, lines, w) = drawn(rings.clone());
        for line in &lines {
            assert!(least_depth(line, &rings, w) > 0.1, "{lines:?}");
        }
    }

    #[test]
    fn a_ring_without_strokes_keeps_its_line() {
        let (s, rings, w) = letter(vec![circle(4.0, 60, 1.0), circle(3.0, 60, -1.0)]);
        assert_eq!(redraw(&s, &rings, w), Some(s));
    }

    #[test]
    fn a_slight_kink_at_a_waist_stays_in_its_stroke() {
        // A "U" whose left arm narrows to its middle and turns there. No
        // place at the waist is as deep as a point should be, but the right
        // arm, 1.2 beside it, is.
        for waist in [0.3, 0.4, 0.5, 0.6] {
            for deg in [8.0_f64, 14.0] {
                let mid = 6.0 * (deg / 2.0).to_radians().tan();
                // The left edge of the left arm at the top of the base.
                let share = 5.3 / 6.0;
                let low = |waist: f64, end: f64| waist + (end - waist) * share;
                let x = mid + 0.5 + 1.2;
                let ring = vec![
                    [-0.3, -0.3],
                    [x + 1.0, -0.3],
                    [x + 1.0, 12.0],
                    [x, 12.0],
                    [x, 0.7],
                    [low(waist / 2.0, mid + 0.5), 0.7],
                    [waist / 2.0, 6.0],
                    [mid + 0.5, 12.0],
                    [mid - 0.5, 12.0],
                    [-waist / 2.0, 6.0],
                    [low(-waist / 2.0, mid - 0.5), 0.7],
                    [-0.3, 0.7],
                ];
                let (_, lines, w) = drawn(vec![ring.clone()]);
                for line in &lines {
                    let deep = least_depth(line, std::slice::from_ref(&ring), w);
                    assert!(deep > 0.1, "{waist}, {deg}: {deep}: {lines:?}");
                }
                // The kink is one point, where the middles cross.
                let at_kink = |p: &&[f64; 2]| (p[1] - 6.0).abs() < 1.0;
                let kink: Vec<_> = lines[0].iter().filter(at_kink).collect();
                assert_eq!(kink.len(), 1, "{waist}, {deg}: {lines:?}");
                assert!(
                    near(*kink[0], [0.0, 6.0], 0.05),
                    "{waist}, {deg}: {lines:?}"
                );
            }
        }
    }

    #[test]
    fn the_arms_of_a_bent_t_stay_on_their_middle() {
        // The top turns 3 degrees at the stem: over long arms that is no
        // straight stroke any more.
        let s = 1.5_f64.to_radians().tan();
        for long in [10.0, 12.0, 16.0, 20.0] {
            for deg in [0.0, 20.0] {
                let ring = [
                    [-0.5, -6.0],
                    [0.5, -6.0],
                    [0.5, -0.5 - 0.5 * s],
                    [long, -0.5 - long * s],
                    [long, 0.5 - long * s],
                    [0.0, 0.5],
                    [-long, 0.5 - long * s],
                    [-long, -0.5 - long * s],
                    [-0.5, -0.5 - 0.5 * s],
                ];
                let (r, _, w) = drawn(vec![turned(&ring, deg)]);
                assert_eq!((r.branches.len(), r.junctions.len()), (3, 1), "{r:?}");
                for b in &r.branches {
                    for p in b.points.iter().map(|p| along_across(*p, deg)) {
                        let arm = (p[1] + p[0].abs() * s).abs();
                        let off = if p[1] < -1.0 { p[0].abs() } else { arm };
                        assert!(off <= 0.05 * w, "{long}, {deg}: {off}: {r:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn a_heavy_x_has_no_triangle_in_its_middle() {
        // The "X" of IBM Plex Mono Bold: its upper strokes cross below the
        // place where its lower ones do.
        let ring = outline(
            "M5.659,5.143 L8.467,0 L6.017,0 L4.986,1.991 L4.284,3.567 L4.155,3.567 L3.438,1.991 \
             L2.378,0 L0.129,0 L2.937,5.172 L0.315,10 L2.765,10 L3.582,8.41 L4.312,6.805 \
             L4.427,6.805 L5.172,8.41 L6.032,10 L8.281,10 Z",
        );
        for deg in [0.0, 20.0] {
            let (r, _, w) = drawn(vec![turned(&ring, deg)]);
            assert_eq!((r.branches.len(), r.junctions.len()), (4, 1), "{r:?}");
            let middle = turned(&[[4.29, 5.16]], deg)[0];
            assert!(near(r.junctions[0], middle, 0.15 * w), "{r:?}");
        }
    }

    #[test]
    fn a_blunt_tip_does_not_jump_over_the_gap_behind_it() {
        // A "V" cut off where the middles of its legs cross, and a thicker
        // one inside it, joined to it by a bar at the top. In the outer tip
        // no place is deep enough, but in the inner one there is.
        let (sin, cos) = 39.0_f64.to_radians().sin_cos();
        let tan = sin / cos;
        // The right edges of the outer legs, of the gap between the two and
        // of the inner legs, at a height.
        let outer = |y: f64| y * tan + 0.5 / cos;
        let inner = |y: f64| y * tan - 0.5 / cos;
        let notch = 0.5 / sin;
        let second = |y: f64| (y - notch - 0.3) * tan;
        let deepest = notch + 0.3 + 1.8 / sin;
        let third = |y: f64| (y - deepest) * tan;
        let ring = vec![
            [-outer(0.0), 0.0],
            [outer(0.0), 0.0],
            [outer(11.0), 11.0],
            [-outer(11.0), 11.0],
        ];
        let hole = vec![
            [0.0, notch],
            [-inner(10.0), 10.0],
            [-second(10.0), 10.0],
            [0.0, notch + 0.3],
            [second(10.0), 10.0],
            [inner(10.0), 10.0],
        ];
        let middle = vec![[0.0, deepest], [-third(10.0), 10.0], [third(10.0), 10.0]];
        let rings = [ring, hole, middle];
        let (_, lines, w) = drawn(rings.to_vec());
        for line in &lines {
            assert!(least_depth(line, &rings, w) > 0.0, "{lines:?}");
        }
    }
}
