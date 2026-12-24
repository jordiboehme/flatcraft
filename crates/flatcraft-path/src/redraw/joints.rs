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
//! meetings; the branches are drawn from that, and a leg with slight kinks
//! becomes one line (`joints/legs.rs`) and an arch leaves its stem in a curve
//! (`joints/bows.rs`).

mod arches;
mod bows;
mod drawing;
mod legs;
mod points;

use arches::Arch;
use kurbo::{Point, Vec2};

use super::{Edges, Line, MAX_SAMPLES, Path, Run, SAME_DEG, SAME_POINT, STEP, turn};
use crate::skeleton::{End, Skeleton};

/// A sharp corner lies at most this many `w` from its runs: the edges
/// between two strokes meet far from the tip...
const SHARP_REACH: f64 = 3.5;

/// ...and any other one at most this many.
const REACH: f64 = 1.8;

/// A stroke this near to upright or level, degrees, never tilts.
const UPRIGHT_DEG: f64 = 2.0;

/// A branch shorter than this many `w` between two junctions can be the
/// bridge in the middle of an "X" or a "K".
const BRIDGE: f64 = 1.9;

/// The middles of strokes that pass a point nearer than this many `w` meet
/// there.
const MEETS: f64 = 0.35;

/// Where a stroke runs on, within a branch or over a bridge, the skeleton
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
    /// The junction as the skeleton has it, or the middle of those that
    /// became one. `None` for a corner.
    junction: Option<Point>,
}

/// One end of a branch at a junction.
#[derive(Clone, Copy)]
struct Arm {
    branch: usize,
    /// Whether it is the beginning of the branch.
    at_start: bool,
    /// The side of the piece that ends near the junction.
    side: Option<usize>,
}

/// The skeleton `s`, whose branches are `traced`, with its strokes drawn
/// straight from meeting to meeting. Also gives the points added on purpose,
/// which the skeleton does not reach. With `bows` every arch leaves its stem
/// in a curve; `None` when one of them has no room for it.
pub(super) fn draw(
    s: &Skeleton,
    traced: &[Traced],
    edges: &Edges,
    w: f64,
    lost_ends: bool,
    bows: bool,
) -> Option<(Skeleton, Vec<[f64; 2]>)> {
    let mut net = Net::of(s, traced, edges, w);
    (net.lost_ends, net.bows) = (lost_ends, bows);
    net.remove_bridges();
    net.continue_over_bridges();
    loop {
        net.link();
        net.make_straights();
        net.meet();
        net.aim();
        if !net.remove_backward_bridge() {
            net.find_arches();
            return Some((net.drawn()?, net.added()));
        }
    }
}

/// The strokes of a skeleton and how they hang together. Each step of
/// [`draw`] fills in what the next ones read:
///
/// - `of`: the pieces that are runs, with `of_branch`
/// - `remove_bridges`: `joint` and `gone`
/// - `continue_over_bridges`: the pieces that are bridges
/// - `link`: `linked`
/// - `make_straights`: `straights`, and `straight` of every piece
/// - `meet`: `meetings` and `meeting_of`
/// - `aim`: the lines of the straights and the points of the meetings, moved
/// - `remove_backward_bridge`: `joint` and `gone` again; then the steps from
///   `link` on begin anew
/// - `find_arches`: `arches`, `stops` and `resumes`, and the points of the
///   meetings that arches move
struct Net<'a> {
    s: &'a Skeleton,
    traced: &'a [Traced],
    edges: &'a Edges,
    w: f64,
    /// Whether stems get back an end the skeleton has lost.
    lost_ends: bool,
    /// Whether arches leave their stems in a curve.
    bows: bool,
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
    /// Per side the arch that leaves the stem there.
    arches: Vec<Option<Arch>>,
    /// Per side the flat end the stroke runs straight to.
    stops: Vec<Option<Point>>,
    /// Per branch, for its beginning and its end, from where on the
    /// skeleton is drawn when it is an arch on a stem that runs through.
    resumes: Vec<[Option<f64>; 2]>,
}

impl<'a> Net<'a> {
    fn of(s: &'a Skeleton, traced: &'a [Traced], edges: &'a Edges, w: f64) -> Self {
        let mut net = Self {
            s,
            traced,
            edges,
            w,
            lost_ends: true,
            bows: true,
            pieces: Vec::new(),
            of_branch: vec![Vec::new(); traced.len()],
            joint: (0..s.junctions.len()).collect(),
            gone: vec![false; traced.len()],
            linked: Vec::new(),
            straights: Vec::new(),
            meetings: Vec::new(),
            meeting_of: Vec::new(),
            arches: Vec::new(),
            stops: Vec::new(),
            resumes: vec![[None; 2]; traced.len()],
        };
        for (b, t) in traced.iter().enumerate() {
            for run in &t.runs {
                net.add_piece(b, run.clone());
            }
        }
        net
    }

    /// The points the strokes go to on purpose: corners, and where stems
    /// and arches meet and end.
    fn added(&self) -> Vec<[f64; 2]> {
        let corners = self.meetings.iter().filter(|m| m.junction.is_none());
        let arches = self.arches.iter().flatten();
        corners
            .map(|m| m.at)
            .chain(arches.flat_map(|a| [Some(a.joint), a.end]).flatten())
            .chain(self.stops.iter().copied().flatten())
            .map(|p| [p.x, p.y])
            .collect()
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
                    at_start,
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
                    && self.on_one_line(2 * p + 1, 2 * q)
                {
                    self.link_sides(2 * p + 1, 2 * q);
                }
            }
        }
        for j in 0..self.joint.len() {
            let mut open: Vec<usize> = self.arms(j).iter().filter_map(|a| a.side).collect();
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
        let (mut sides, mut corners) = (Vec::new(), Vec::new());
        for (b, pieces) in self.of_branch.iter().enumerate() {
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
                    && let Some(corner) = self.corner(p, q)
                {
                    sides.push(vec![p, q]);
                    corners.push(corner);
                }
            }
        }
        for (corner, sides) in corners.iter().zip(sides) {
            if corner.holds(&corners) {
                self.add_meeting(Meeting {
                    sides,
                    at: corner.at,
                    junction: None,
                });
            }
        }
    }

    fn add_meeting(&mut self, meeting: Meeting) {
        for side in &meeting.sides {
            self.meeting_of[*side] = Some(self.meetings.len());
        }
        self.meetings.push(meeting);
    }

    /// The junction `j`: the strokes that reach it, and their point. Where a
    /// bridge went, it is looked for from the middle of the junctions that
    /// are one now: from one of them the strokes of the other would bend.
    fn joint_at(&self, j: usize) -> Meeting {
        let (mut sum, mut count) = (Vec2::ZERO, 0.0);
        for (k, [x, y]) in self.s.junctions.iter().enumerate() {
            if k == j || self.joint[k] == j {
                sum += Vec2::new(*x, *y);
                count += 1.0;
            }
        }
        let junction = (sum / count).to_point();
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
                let far = self.misses(*side, &meeting.sides, at);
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

    /// Aims every slanted stroke straight at its two ends, where a meeting
    /// moved off its line, and moves the meetings along with the strokes.
    fn aim(&mut self) {
        for s in 0..self.straights.len() {
            if let Some(line) = self.aimed(s) {
                self.straights[s].line = line;
            }
        }
        for m in 0..self.meetings.len() {
            let meeting = &self.meetings[m];
            if let Some(at) = self.point_of(&meeting.sides, meeting.junction) {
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
}

/// Whether `side` is the beginning of its piece.
fn is_start(side: usize) -> bool {
    side.is_multiple_of(2)
}

/// How far the straight way from `a` to `z` lies inside the letter where it
/// is nearest to the edge. It is asked at every quarter of a step, so the tip
/// of a notch between two of those points makes no difference.
fn least_depth(edges: &Edges, a: Point, z: Point, w: f64) -> f64 {
    let steps = (4.0 * a.distance(z) / (STEP * w))
        .ceil()
        .clamp(1.0, MAX_SAMPLES) as usize;
    let at = |k: usize| a.lerp(z, k as f64 / steps as f64);
    let depths = (0..=steps).map(|k| edges.depth(at(k)));
    depths.fold(f64::INFINITY, f64::min)
}

/// Whether `line` is upright or level.
fn is_upright(line: &Line) -> bool {
    line.u.x.abs().min(line.u.y.abs()) <= UPRIGHT_DEG.to_radians().sin()
}

/// Where two lines cross, `None` when they run almost side by side.
pub(super) fn crossing(l: &Line, m: &Line) -> Option<Point> {
    let square = l.u.cross(m.u);
    (square.abs() > SAME_DEG.to_radians().sin())
        .then(|| l.p + l.u * ((m.p - l.p).cross(m.u) / square))
}

#[cfg(test)]
mod tests {
    use super::super::tests::{
        again, along_across, circle, letter, outline, stays_a_curve, turned,
    };
    use super::*;
    use crate::grid::segment_distance;
    use crate::skeleton::Branch;

    type Ring = Vec<[f64; 2]>;

    /// `rings` drawn again: the skeleton, its lines as text joins them, and
    /// the mean stroke width.
    fn drawn(rings: Vec<Ring>) -> (Skeleton, Vec<Ring>, f64) {
        let (s, rings, w) = letter(rings);
        let r = again(&s, &rings, w);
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
    fn a_ring_without_strokes_stays_a_curve() {
        let (s, rings, w) = letter(vec![circle(4.0, 60, 1.0), circle(3.0, 60, -1.0)]);
        stays_a_curve(&again(&s, &rings, w), &s, w);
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

    #[test]
    fn a_softly_bent_stroke_stays_on_its_middle() {
        // Two arms and an arc between them, 6 long, that turns so little
        // that the arms look like one straight stroke.
        for deg in [4.0_f64, 5.0] {
            for long in [6.0, 12.0] {
                for by in [0.0, 20.0] {
                    let bend = deg.to_radians();
                    let r = 6.0 / bend;
                    let mut middle = vec![(Point::new(-long, 0.0), Vec2::new(0.0, 1.0))];
                    middle.extend((0..=12).map(|k| {
                        let n = Vec2::from_angle(bend * f64::from(k) / 12.0).turn_90();
                        (Point::new(0.0, -r) + n * r, n)
                    }));
                    // The arc turns to the right.
                    for (p, n) in &mut middle[1..] {
                        (p.x, n.x) = (-p.x, -n.x);
                    }
                    let (p, n) = middle[middle.len() - 1];
                    middle.push((p - n.turn_90() * long, n));
                    let side = |by: f64| middle.iter().map(move |(p, n)| *p + *n * by);
                    let mut ring: Vec<Point> = side(-0.5).collect();
                    ring.extend(side(0.5).collect::<Vec<_>>().into_iter().rev());
                    let ring: Ring = ring.iter().map(|p| [p.x, p.y]).collect();
                    let ring = turned(&ring, by);
                    let (_, lines, w) = drawn(vec![ring.clone()]);
                    assert_eq!(lines.len(), 1, "{lines:?}");
                    let deep = least_depth(&lines[0], &[ring], w);
                    // The middle is half a stroke deep.
                    assert!(deep > 0.4, "{deg}, {long}, {by}: {deep}: {lines:?}");
                }
            }
        }
    }

    #[test]
    fn a_heavy_slanted_x_does_not_bend_in_its_middle() {
        // The inner edges of its thick stroke are slightly curved, so its
        // arms have no straight part; the two junctions become one.
        let ring = outline(
            "M1.357,0.000 L2.322,0.000 L3.784,2.167 L3.955,1.816 L4.117,1.461 L4.268,1.102 L4.408,0.739 \
             L4.539,0.372 L4.659,0.000 L6.169,0.000 L4.725,3.574 L6.950,7.000 L5.996,7.000 L4.359,4.480 \
             L4.164,4.889 L3.979,5.303 L3.804,5.721 L3.639,6.143 L3.485,6.570 L3.341,7.000 L1.831,7.000 \
             L3.422,3.062 Z",
        );
        let (r, lines, _) = drawn(vec![ring]);
        assert_eq!((r.branches.len(), r.junctions.len()), (4, 1), "{r:?}");
        let to = |a: [f64; 2], b: [f64; 2]| Vec2::new(b[0] - a[0], b[1] - a[1]);
        for p in lines.iter().flat_map(|l| l.windows(3)) {
            let deg = turn(to(p[0], p[1]), to(p[1], p[2])).to_degrees();
            let middle = (p[1][1] - 3.5).abs() < 1.5;
            assert!(!middle || deg < 6.0, "{deg} at {:?}: {lines:?}", p[1]);
        }
    }

    #[test]
    fn a_slanted_x_with_a_slight_bend_is_two_straight_lines() {
        // One stroke turns 1.5 degrees in the middle. From the line of its
        // one half the other end is too far off, but not from the line
        // that runs from end to end, and that is the one it gets.
        for deg in [128.5, 131.5] {
            let ring = star([6.0, 6.0], &[50.0, deg, 230.0, 310.0], 6.0);
            let (r, lines, _) = drawn(vec![ring]);
            assert_eq!((r.branches.len(), r.junctions.len()), (4, 1), "{r:?}");
            assert_eq!(lines.len(), 2, "{deg}: {lines:?}");
            for line in &lines {
                assert_eq!(turns(line), Vec::<[f64; 2]>::new(), "{deg}: {line:?}");
            }
        }
    }

    #[test]
    fn the_diagonals_of_a_heavy_frame_stay_inside() {
        // A frame 8 x 10 with bars 2 thick and two diagonals as thick. At
        // the corners the skeleton lies far beside their lines.
        let m = 9.6 / 7.6;
        let h = 1.0_f64.hypot(m);
        let (x, y) = (h / m, (3.0 - h) / m);
        let rings = vec![
            vec![[0.0, 0.0], [8.0, 0.0], [8.0, 10.0], [0.0, 10.0]],
            vec![[4.0, 5.0 + h], [4.0 - y, 8.0], [4.0 + y, 8.0]],
            vec![[4.0, 5.0 - h], [4.0 + y, 2.0], [4.0 - y, 2.0]],
            vec![
                [4.0 - x, 5.0],
                [2.0, 5.0 - 2.0 * m + h],
                [2.0, 5.0 + 2.0 * m - h],
            ],
            vec![
                [4.0 + x, 5.0],
                [6.0, 5.0 + 2.0 * m - h],
                [6.0, 5.0 - 2.0 * m + h],
            ],
        ];
        let (_, lines, w) = drawn(rings.clone());
        for line in &lines {
            let deep = least_depth(line, &rings, w);
            assert!(deep > 0.2, "{deep}: {lines:?}");
        }
    }

    #[test]
    fn a_blunt_tip_is_not_pulled_off_the_thick_leg() {
        // The left leg is nearly upright and counts as upright: pulled back
        // along it, the point would lie far beside the right leg.
        let ring = outline("M1.17,10 L0,10 L0.68,0 L1.72,0 L5.96,10 L5.07,10 L1.17,1.76 Z");
        let (_, lines, w) = drawn(vec![ring.clone()]);
        for line in &lines {
            let deep = least_depth(line, std::slice::from_ref(&ring), w);
            assert!(deep > 0.25, "{deep}: {lines:?}");
        }
    }

    #[test]
    fn a_short_stroke_across_a_joint_keeps_its_end() {
        // Three bars over each other; the end of the short one looks out
        // just beside the place where two junctions became one.
        let rings = vec![outline(
            "M3.880,-1.050 L6.008,3.695 L6.450,3.840 L6.313,4.255 L8.380,3.910 L8.610,5.290 L6.854,5.583 L7.050,6.020 L5.780,6.600 L5.430,5.821 L0.290,6.680 L0.060,5.300 L4.265,4.597 L3.480,4.340 L3.910,3.010 L4.212,3.109 L2.600,-0.480 Z",
        )];
        let (_, lines, _) = drawn(rings);
        let ends = lines.iter().flat_map(|l| [l[0], l[l.len() - 1]]);
        let mut found = ends.filter(|p| near(*p, [6.135, 5.572], 0.1));
        assert!(found.next().is_some(), "{lines:?}");
    }

    #[test]
    fn a_slanted_stroke_runs_on_past_a_heavy_bar() {
        // The bar leaves the stroke with a wide inner curve, so the skeleton
        // has its junction far beside the stroke.
        for deg in [47.0_f64, 55.0] {
            let u = Vec2::from_angle(deg.to_radians());
            let side = Vec2::new(u.y, -u.x) / 2.0;
            let at = |along: f64, k: f64| {
                let p = u * along + side * k;
                format!("{},{}", p.x, p.y)
            };
            // Where the right edge of the stroke is 2 high.
            let x = 2.0 * u.x / u.y + 0.5 / u.y;
            let ring = outline(&format!(
                "M{} L{} L{} C{} 1.68,0 4.36,0 L6,0 L6,2 L{x},2 L{} L{} Z",
                at(-3.0, -1.0),
                at(-3.0, 1.0),
                at(-2.8, 1.0),
                at(-0.84, 1.0),
                at(9.0, 1.0),
                at(9.0, -1.0),
            ));
            let (s, ..) = drawn(vec![ring]);
            let [j] = s.junctions[..] else {
                panic!("{deg}: {s:?}")
            };
            let j = Point::new(j[0], j[1]);
            assert!(u.cross(j.to_vec2()).abs() < 0.05, "{deg}: {j:?}");
        }
    }

    /// How far the line of a letter that is its own mirror image, `wide`
    /// wide, lies from that of its mirror image.
    fn uneven(s: &Skeleton, wide: f64) -> f64 {
        let point = |p: &[f64; 2]| Point::new(p[0], p[1]);
        let ways = || s.branches.iter().flat_map(|b| b.points.windows(2));
        let off = |p: &[f64; 2]| {
            let mirrored = Point::new(wide - p[0], p[1]);
            ways()
                .map(|q| segment_distance(mirrored, point(&q[0]), point(&q[1])))
                .fold(f64::INFINITY, f64::min)
        };
        let points = s.branches.iter().flat_map(|b| &b.points);
        points.map(off).fold(0.0, f64::max)
    }

    #[test]
    fn both_shoulders_of_an_m_are_pointed_or_neither() {
        // The limits of a corner lie between the two: the pixels of the
        // skeleton make one a little wider than the other.
        let ring = outline(
            "M0,0 L1.4,0 L1.4,7.8 L3.37,0 L4.63,0 L6.6,7.8 L6.6,0 L8,0 L8,10 L5.76,10 \
             L4,2.6 L2.24,10 L0,10 Z",
        );
        let (s, _, w) = drawn(vec![ring]);
        assert!(uneven(&s, 8.0) < 0.1 * w, "{s:?}");
    }

    #[test]
    fn a_wide_shoulder_of_an_m_is_no_point_because_another_one_is() {
        // How high the line goes on the left and on the right.
        let tops = |ring: &str, middle: f64| {
            let (s, ..) = drawn(vec![outline(ring)]);
            let top = |left: bool| {
                let points = s.branches.iter().flat_map(|b| &b.points);
                let side = points.filter(|p| (p[0] < middle) == left);
                side.map(|p| p[1]).fold(0.0, f64::max)
            };
            [top(true), top(false)]
        };
        // The right stem is wider: a little, then a lot.
        let m = |wide: f64| {
            format!(
                "M0,0 L1.4,0 L1.4,7.8 L3.37,0 L4.63,0 L6.6,7.8 L6.6,0 L{wide},0 L{wide},10 \
                 L5.76,10 L4,2.6 L2.24,10 L0,10 Z"
            )
        };
        let [left, right] = tops(&m(8.5), 4.0);
        assert!(left > 9.4 && right > 9.4, "{left} {right}");
        let [left, right] = tops(&m(9.1), 4.0);
        assert!(left > 9.4 && right < 9.0, "{left} {right}");
        // Two shoulders just too wide. Only the foot is a point, and that
        // is another kind of corner.
        let [left, right] = tops(
            "M0,0 L1.4,0 L1.4,7.8 L3.12,0 L4.38,0 L6.1,7.8 L6.1,0 L7.5,0 L7.5,10 L5.26,10 \
             L3.75,2.6 L2.24,10 L0,10 Z",
            3.75,
        );
        assert!(left < 9.0 && right < 9.0, "{left} {right}");
    }

    #[test]
    fn a_round_corner_beside_a_square_one_stays_round() {
        let u = outline(
            "M0,0 L4.4,0 C5.3,0 6,0.7 6,1.6 L6,8 L5,8 L5,1.6 C5,1.3 4.7,1 4.4,1 L1,1 L1,8 \
             L0,8 Z",
        );
        let (s, ..) = drawn(vec![u]);
        let near = |to: Point| {
            let points = s.branches.iter().flat_map(|b| &b.points);
            let far = points.map(|p| Point::new(p[0], p[1]).distance(to));
            far.fold(f64::INFINITY, f64::min)
        };
        assert!(near(Point::new(0.5, 0.5)) < 0.01, "{s:?}");
        assert!(near(Point::new(5.5, 0.5)) > 0.15, "{s:?}");
    }

    #[test]
    fn a_narrow_n_is_drawn_once() {
        // The skeleton gives its diagonal an end of its own beside each
        // stem, and the corner of the two lies far beyond the junction: that
        // end would lie on the diagonal.
        for wide in [3.6, 3.8] {
            let ring = outline(&format!(
                "M0,0 L1,0 L1,6.5 L{},0 L{wide},0 L{wide},10 L{x},10 L{x},3.5 L1.1,10 L0,10 Z",
                wide - 1.1,
                x = wide - 1.0,
            ));
            let (s, lines, _) = drawn(vec![ring]);
            let line = &lines[0];
            assert_eq!((lines.len(), line.len()), (1, 4), "{wide}: {s:?}");
            let turns = [line[1], line[2]];
            for (x, high) in [(0.5, true), (wide - 0.5, false)] {
                let at = |p: &&[f64; 2]| (p[0] - x).abs() < 1e-6 && (p[1] > 5.0) == high;
                assert_eq!(turns.iter().filter(at).count(), 1, "{wide}: {line:?}");
            }
        }
        // At 3.3 (about 14 degrees) one of the two corners is not found and
        // the line would get a hook, so the old line stays.
        let ring =
            outline("M0,0 L1,0 L1,6.5 L2.2,0 L3.3,0 L3.3,10 L2.3,10 L2.3,3.5 L1.1,10 L0,10 Z");
        let (s, rings, w) = letter(vec![ring]);
        assert_eq!(crate::redraw::redraw(&s, &rings, w), None);
    }

    #[test]
    fn a_free_end_that_leaves_its_neighbour_stays() {
        // The leg of a "λ" begins near the stem and ends far from it.
        let ring = outline("M0,0 L1,0 L1,4.2 L3.4,0 L4.6,0 L1,6.3 L1,10 L0,10 Z");
        let (s, ..) = drawn(vec![ring]);
        let free = |b: &&Branch| b.start == End::Free || b.end == End::Free;
        assert_eq!(s.branches.iter().filter(free).count(), 3, "{s:?}");
    }
}
