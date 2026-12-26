//! What the checks of all designs measure. They read the lines as the blade
//! cuts them ([`flatcraft_engine::cutgeom::CutGeometry`]) and not the
//! drawing: placed, turned and scaled, with groups, linked copies, outlines,
//! line widths and bridges worked out. Hidden and skipped objects are not in
//! them, and neither is a line that is only the source of another one.

use std::collections::{BTreeMap, HashMap};

use flatcraft_core::document::{JobSettings, StepId, Tool};
use flatcraft_core::text::Draw;
use flatcraft_engine::cutgeom::CLOSE_TOLERANCE_MM;
use flatcraft_engine::job::JobInput;
use flatcraft_materials::facts::MaterialGroup;
use kurbo::Point;

use super::Session;
use super::lettering::inside;

/// The narrowest stroke and gap of vinyl and iron-on, in mm.
const VINYL_MM: f64 = 1.0;
/// A part smaller than this in both directions is lost on the weeding hook.
const PART_MM: f64 = 2.0;
/// Room for a drawing that is exactly on a limit: its curves are read as
/// short straight lines, which lie a little inside of them. In mm.
const ROUNDING_MM: f64 = 0.02;
/// How far apart the points are that stand for a line, in mm.
const STEP_MM: f64 = 0.1;

/// The narrowest stroke and gap a design may have on `material_id`, in mm.
/// A paper with a backing (sticker paper) is weeded like vinyl, and a
/// material nobody knows counts as vinyl, the strictest.
pub fn limit_mm(material_id: &str) -> f64 {
    let shipped = flatcraft_materials::Database::shipped();
    let kind = shipped
        .products
        .get(material_id)
        .map_or(material_id, |p| p.type_id.as_str());
    match shipped.types.get(kind) {
        Some(t) if t.group == MaterialGroup::PaperAndCard && !t.backing => {
            if kind.starts_with("cardstock") {
                0.8
            } else {
                0.5
            }
        }
        _ => VINYL_MM,
    }
}

/// One line the blade cuts, flattened, in mat mm.
pub struct BladeLine {
    /// The name of its object.
    pub name: String,
    pub step: StepId,
    /// [`limit_mm`] of its step.
    pub limit: f64,
    /// A closed line repeats its first point at the end.
    pub closed: bool,
    /// One dash of a fold, tear-off or dashed line.
    pub dash: bool,
    /// How many dots the letters of its text have; `None` when it is no text.
    dots: Option<usize>,
    /// Its object, for the lines that belong together.
    object: u64,
    /// Where it runs, on the mat.
    pub points: Vec<Point>,
}

/// The lines the blade cuts in the open design, and its job. The lines of a
/// pen are not among them, nor is a text drawn as Centre line: it is one
/// stroke along its letters, with nothing to weed between its lines.
pub struct BladeLines {
    pub lines: Vec<BladeLine>,
    job: JobSettings,
}

impl BladeLines {
    pub fn of(s: &Session) -> Self {
        let st = s.lock().unwrap();
        let doc = &st.doc().document;
        let job = doc.job.clone();
        let blade: BTreeMap<StepId, f64> = job
            .steps
            .iter()
            .filter(|step| step.tool == Tool::Blade)
            .map(|step| (step.id, limit_mm(&step.material_id)))
            .collect();
        let mut lines = Vec::new();
        // A drawing for pens alone can be large: nothing to work out.
        if !doc.objects.iter().any(|o| blade.contains_key(&o.step)) {
            return Self { lines, job };
        }
        let input = JobInput::of_the_design(&st).unwrap();
        let cut = input.cut_geometry();
        for o in &input.objects {
            let Some(&limit) = blade.get(&o.step) else {
                continue;
            };
            let text = doc
                .objects
                .iter()
                .find(|x| x.id == o.original)
                .and_then(|x| x.text.as_ref());
            if !o.cut_enabled
                || o.overflow_of.is_some()
                || text.is_some_and(|t| t.draw == Draw::CentreLine)
            {
                continue;
            }
            for piece in cut.pieces(o.id) {
                for (points, closed) in flat(&piece.path) {
                    lines.push(BladeLine {
                        name: o.name.clone(),
                        step: o.step,
                        limit,
                        closed,
                        dash: piece.dash,
                        dots: text.map(|t| dots(&t.string)),
                        object: o.id.0,
                        points,
                    });
                }
            }
        }
        Self { lines, job }
    }

    /// Whether two steps cut the same sheet: a line of one does not touch a
    /// line of the other when each has a sheet of its own.
    fn same_sheet(&self, a: StepId, b: StepId) -> bool {
        a == b
            || !flatcraft_engine::steps::on_different_sheets(&self.job, a, b, |step| {
                self.lines.iter().any(|l| l.step == step)
            })
    }
}

/// The lines of `path`, flattened, and whether each is closed.
fn flat(path: &kurbo::BezPath) -> Vec<(Vec<Point>, bool)> {
    let mut lines: Vec<(Vec<Point>, bool)> = Vec::new();
    kurbo::flatten(path.iter(), 0.005, |el| match el {
        kurbo::PathEl::MoveTo(p) => lines.push((vec![p], false)),
        kurbo::PathEl::LineTo(p) => lines.last_mut().unwrap().0.push(p),
        kurbo::PathEl::ClosePath => lines.last_mut().unwrap().1 = true,
        _ => unreachable!("flatten gives lines"),
    });
    for (points, closed) in &mut lines {
        points.dedup();
        let (first, last) = (points[0], points[points.len() - 1]);
        *closed |= points.len() > 2 && first.distance(last) <= CLOSE_TOLERANCE_MM;
        if *closed && first != last {
            points.push(first);
        }
    }
    lines.retain(|(points, _)| points.len() > 1);
    lines
}

/// Points along solid lines, close enough to stand for them, with a grid of
/// 1 mm cells to find near ones.
struct Trail {
    /// (line, distance along it, point)
    points: Vec<(usize, f64, Point)>,
    /// Per line, where its points start; one more at the end.
    starts: Vec<usize>,
    /// Per line, how long it is.
    lengths: Vec<f64>,
    grid: HashMap<(i64, i64), Vec<usize>>,
}

impl Trail {
    fn of(lines: &[BladeLine]) -> Self {
        let mut t = Self {
            points: Vec::new(),
            starts: vec![0],
            lengths: Vec::new(),
            grid: HashMap::new(),
        };
        for (i, line) in lines.iter().enumerate() {
            let (mut along, mut next) = (0.0, 0.0);
            if !line.dash {
                for w in line.points.windows(2) {
                    let len = w[0].distance(w[1]);
                    while next <= along + len {
                        let at = w[0].lerp(w[1], (next - along) / len);
                        t.points.push((i, next, at));
                        next += STEP_MM;
                    }
                    along += len;
                }
                // The very end of an open line counts: it may stop short of
                // another one.
                t.points
                    .push((i, along, line.points[line.points.len() - 1]));
            }
            t.lengths.push(along);
            t.starts.push(t.points.len());
        }
        for (i, (_, _, p)) in t.points.iter().enumerate() {
            t.grid.entry(cell(*p)).or_default().push(i);
        }
        t
    }

    /// The points in the cells around `p`: all that are nearer than 1 mm.
    fn around(&self, p: Point) -> impl Iterator<Item = usize> + '_ {
        let (x, y) = cell(p);
        (-1..=1)
            .flat_map(move |dx| (-1..=1).map(move |dy| (x + dx, y + dy)))
            .filter_map(|c| self.grid.get(&c))
            .flatten()
            .copied()
    }

    /// True when the way along line `c` from point `i` to point `j` (the
    /// shorter way round a closed one) is a pointed tip or notch: the line
    /// between the two places and the way enclose about a triangle, half
    /// the box of the gap times the depth, where a stroke or a neck fills
    /// all of it or more.
    fn tip(&self, i: usize, j: usize, c: usize, closed: bool) -> bool {
        let (lo, hi) = (i.min(j), i.max(j));
        let (start, end) = (self.starts[c], self.starts[c + 1]);
        let way: Vec<Point> = if !closed || hi - lo <= (end - start) / 2 {
            (lo..=hi).map(|k| self.points[k].2).collect()
        } else {
            (hi..end)
                .chain(start..=lo)
                .map(|k| self.points[k].2)
                .collect()
        };
        let (p, q) = (way[0], way[way.len() - 1]);
        let pq = q - p;
        let depth = way
            .iter()
            .map(|r| {
                let t = ((*r - p).dot(pq) / pq.hypot2()).clamp(0.0, 1.0);
                r.distance(p + pq * t)
            })
            .fold(0.0, f64::max);
        let area = way
            .iter()
            .zip(way.iter().cycle().skip(1))
            .map(|(a, b)| a.x * b.y - b.x * a.y)
            .sum::<f64>()
            .abs()
            / 2.0;
        area < 0.85 * p.distance(q) * depth
    }
}

fn cell(p: Point) -> (i64, i64) {
    (p.x.floor() as i64, p.y.floor() as i64)
}

/// The narrowest place of each object: how wide it is, in mm, and where.
pub type Narrow = BTreeMap<String, (f64, Point)>;

/// The places where cut lines on one sheet come closer than the material
/// allows: two different lines, or one line that comes back to itself after
/// more than twice the limit along it and is no pointed tip or notch. A fold
/// line may meet a cut and cross it, but not run beside it.
pub fn narrow_places(blade: &BladeLines) -> Narrow {
    let lines = &blade.lines;
    let trail = Trail::of(lines);
    let mut narrow = Narrow::new();
    let mut found = |name: &str, gap: f64, at: Point| {
        let e = narrow.entry(name.to_string()).or_insert((gap, at));
        if gap < e.0 {
            *e = (gap, at);
        }
    };
    // Few steps, many pairs: worked out once.
    let steps: Vec<StepId> = blade.job.steps.iter().map(|s| s.id).collect();
    let mut sheets = BTreeMap::new();
    for &a in &steps {
        for &b in &steps {
            sheets.insert((a, b), blade.same_sheet(a, b));
        }
    }
    let limit = |a: &BladeLine, b: &BladeLine| a.limit.max(b.limit) - ROUNDING_MM;
    for (i, &(c, at, p)) in trail.points.iter().enumerate() {
        for j in trail.around(p).filter(|&j| j > i) {
            let (d, bt, q) = trail.points[j];
            let (a, b) = (&lines[c], &lines[d]);
            let gap = p.distance(q);
            if gap >= limit(a, b) || !sheets[&(a.step, b.step)] {
                continue;
            }
            let mut apart = (at - bt).abs();
            if a.closed {
                apart = apart.min(trail.lengths[c] - apart);
            }
            if c != d || (apart > 2.0 * a.limit && !trail.tip(i, j, c, a.closed)) {
                found(&a.name, gap, p);
            }
        }
    }
    // A dash beside a cut is about as far from it at both ends as in its
    // middle. One that meets or crosses the cut is not.
    for dash in lines.iter().filter(|l| l.dash) {
        let (p, q) = (dash.points[0], dash.points[dash.points.len() - 1]);
        let near = |at: Point| {
            trail
                .around(at)
                .map(|j| (&lines[trail.points[j].0], trail.points[j].2.distance(at)))
                .filter(|(l, gap)| *gap < limit(dash, l) && sheets[&(dash.step, l.step)])
                .map(|(_, gap)| gap)
                .min_by(f64::total_cmp)
        };
        if let (Some(a), Some(b), Some(c)) = (near(p), near(p.midpoint(q)), near(q)) {
            let (least, most) = (a.min(b).min(c), a.max(b).max(c));
            if most - least < 0.2 * p.distance(q) {
                found(&dash.name, least, p);
            }
        }
    }
    narrow
}

/// How many separate dots the letters of `text` have.
fn dots(text: &str) -> usize {
    text.chars()
        .map(|c| match c {
            'i' | 'j' | '.' | ',' | '!' | '?' | '\'' | '\u{2019}' | '\u{b7}' => 1,
            ':' | ';' | '"' | '\u{201c}' | '\u{201d}' | '\u{e4}' | '\u{f6}' | '\u{fc}'
            | '\u{c4}' | '\u{d6}' | '\u{dc}' => 2,
            '\u{2026}' => 3,
            _ => 0,
        })
        .sum()
}

/// True when `points` fit into a square of `side` mm, however it is turned.
fn fits_square(points: &[Point], side: f64) -> bool {
    let spread = |f: &dyn Fn(&Point) -> f64| {
        let (lo, hi) = points
            .iter()
            .map(f)
            .fold((f64::MAX, f64::MIN), |(lo, hi), v| (lo.min(v), hi.max(v)));
        hi - lo
    };
    // Most lines are far too large for any square of this size.
    let most = side * std::f64::consts::SQRT_2;
    if spread(&|p| p.x) > most || spread(&|p| p.y) > most {
        return false;
    }
    (0..90).any(|deg| {
        let (sin, cos) = f64::from(deg).to_radians().sin_cos();
        spread(&|p| p.x * cos + p.y * sin) < side && spread(&|p| p.y * cos - p.x * sin) < side
    })
}

/// The loops of a line that crosses itself within a short way: too short for
/// [`narrow_places`], which lets every corner come near itself.
fn small_loops(line: &BladeLine) -> Vec<Point> {
    let n = line.points.len() - 1;
    let seg = |i: usize| (line.points[i % n], line.points[i % n + 1]);
    let mut out = Vec::new();
    for i in 0..n {
        let (a, b) = seg(i);
        let mut along = 0.0;
        for j in i + 2..i + n {
            if !line.closed && j >= n {
                break;
            }
            let (c, d) = seg(j - 1);
            along += c.distance(d);
            if along > 2.0 * line.limit {
                break;
            }
            let (c, d) = seg(j);
            let side = |a: Point, b: Point, p: Point| (b - a).cross(p - a);
            if side(a, b, c) * side(a, b, d) < 0.0 && side(c, d, a) * side(c, d, b) < 0.0 {
                out.push(c);
            }
        }
    }
    out
}

/// The parts of a sheet with a backing, design or waste, that are smaller
/// than 2 mm in both directions: nobody can pick them up. Every part ends at
/// a closed line around it, and lines that touch or cross are a narrow place
/// already, so the closed lines are all there is to look at. The dots of the
/// letters of a text object are left out, as many as its letters have.
pub fn small_parts(blade: &BladeLines) -> Vec<String> {
    let mut out = Vec::new();
    let mut in_text: BTreeMap<u64, Vec<&BladeLine>> = BTreeMap::new();
    let say = |l: &BladeLine, p: Point, what: &str| {
        format!("'{}' at {:.1}, {:.1}: {what}", l.name, p.x, p.y)
    };
    let part = |l: &BladeLine| {
        let first = kurbo::Rect::from_points(l.points[0], l.points[0]);
        let r = l.points.iter().fold(first, |r, p| r.union_pt(*p));
        say(
            l,
            r.center(),
            &format!("{:.2} x {:.2} mm", r.width(), r.height()),
        )
    };
    for l in blade
        .lines
        .iter()
        .filter(|l| l.limit >= VINYL_MM && !l.dash)
    {
        out.extend(small_loops(l).into_iter().map(|p| say(l, p, "a loop")));
        if !l.closed || !fits_square(&l.points, PART_MM - ROUNDING_MM) {
            continue;
        }
        // A dot is solid: no other line of its text goes round it.
        let around: Vec<Vec<Point>> = blade
            .lines
            .iter()
            .filter(|o| l.dots.is_some() && o.object == l.object && o.closed)
            .filter(|o| !std::ptr::eq(*o, l))
            .map(|o| o.points.clone())
            .collect();
        if l.dots.is_some() && !inside(&around, l.points[0]) {
            in_text.entry(l.object).or_default().push(l);
        } else {
            out.push(part(l));
        }
    }
    for small in in_text.values() {
        if small.len() > small[0].dots.unwrap_or(0) {
            out.extend(small.iter().map(|l| part(l)));
        }
    }
    out
}

/// The side of a cell of [`pieces`], mm.
const CELL_MM: f64 = 0.2;

/// What stays of the object `panel`, as connected pieces, largest first: one
/// point of each. The object is filled on a grid, everything any other cut
/// shape covers is taken out (a hole of a shape stays), and what still
/// touches is one piece. The shapes of `panel` itself may hold holes.
pub fn pieces(blade: &BladeLines, panel: &str) -> Vec<Point> {
    let mut names: Vec<&str> = blade.lines.iter().map(|l| l.name.as_str()).collect();
    names.sort_unstable();
    names.dedup();
    // The panel first, then what is taken out of it.
    names.sort_by_key(|&n| n != panel);
    let of_panel = blade.lines.iter().filter(|l| l.name == panel);
    let mut around = of_panel.flat_map(|l| l.points.iter());
    let first = *around
        .next()
        .unwrap_or_else(|| panic!("no lines of {panel}"));
    let area = around.fold(kurbo::Rect::from_points(first, first), |r, p| {
        r.union_pt(*p)
    });
    let wide = (area.width() / CELL_MM).ceil() as usize;
    let high = (area.height() / CELL_MM).ceil() as usize;
    let mut left = vec![false; wide * high];
    for name in names {
        for row in 0..high {
            let y = area.y0 + (row as f64 + 0.5) * CELL_MM;
            let mut cuts: Vec<f64> = Vec::new();
            for line in blade.lines.iter().filter(|l| l.name == name) {
                for w in line.points.windows(2) {
                    let (a, b) = (w[0], w[1]);
                    if (a.y > y) != (b.y > y) {
                        cuts.push(a.x + (b.x - a.x) * (y - a.y) / (b.y - a.y));
                    }
                }
            }
            cuts.sort_by(f64::total_cmp);
            for &[from, to] in cuts.as_chunks::<2>().0 {
                let col =
                    |x: f64| (((x - area.x0) / CELL_MM - 0.5).ceil().max(0.0) as usize).min(wide);
                for c in col(from)..col(to) {
                    left[row * wide + c] = name == panel;
                }
            }
        }
    }
    let mut found: Vec<(usize, usize)> = Vec::new();
    for start in 0..left.len() {
        if !left[start] {
            continue;
        }
        let (mut size, mut todo) = (0, vec![start]);
        left[start] = false;
        while let Some(i) = todo.pop() {
            size += 1;
            let (c, r) = (i % wide, i / wide);
            let next = [
                (c > 0).then(|| i - 1),
                (c + 1 < wide).then(|| i + 1),
                (r > 0).then(|| i - wide),
                (r + 1 < high).then(|| i + wide),
            ];
            for n in next.into_iter().flatten() {
                if left[n] {
                    left[n] = false;
                    todo.push(n);
                }
            }
        }
        found.push((size, start));
    }
    found.sort_by_key(|f| std::cmp::Reverse(f.0));
    found
        .into_iter()
        .map(|(_, i)| {
            Point::new(
                area.x0 + ((i % wide) as f64 + 0.5) * CELL_MM,
                area.y0 + ((i / wide) as f64 + 0.5) * CELL_MM,
            )
        })
        .collect()
}

/// The corners of the cut lines that are passed more than once: where two
/// shapes meet only at a point, which is 0 mm of material.
pub fn shared_corners(blade: &BladeLines) -> Vec<(f64, f64)> {
    // To a tenth of a millimetre.
    let mut corners: Vec<(i64, i64)> = Vec::new();
    for line in &blade.lines {
        let mut p = line.points.clone();
        p.dedup_by(|a, b| a.distance(*b) < 0.05);
        if p.len() > 1 && p[0].distance(p[p.len() - 1]) < 0.05 {
            p.pop();
        }
        let n = p.len();
        for i in 0..n {
            let (a, b, c) = (p[(i + n - 1) % n], p[i], p[(i + 1) % n]);
            // Only where the line turns.
            if (b - a).cross(c - b).abs() > 0.01 {
                corners.push(((b.x * 10.0).round() as i64, (b.y * 10.0).round() as i64));
            }
        }
    }
    corners.sort_unstable();
    let mut twice: Vec<(i64, i64)> = corners
        .windows(2)
        .filter(|w| w[0] == w[1])
        .map(|w| w[0])
        .collect();
    twice.dedup();
    twice
        .into_iter()
        .map(|(x, y)| (x as f64 / 10.0, y as f64 / 10.0))
        .collect()
}

/// The closed lines that hold less than 4 mm2: a part that small, design or
/// waste, is fiddly to weed. By the name of the object, with the area.
pub fn smaller_than_4_mm2(blade: &BladeLines) -> Vec<(String, f64)> {
    let area = |p: &[Point]| {
        p.windows(2)
            .map(|w| w[0].x * w[1].y - w[1].x * w[0].y)
            .sum::<f64>()
            .abs()
            / 2.0
    };
    blade
        .lines
        .iter()
        .filter(|l| l.closed && !l.dash)
        .map(|l| (l.name.clone(), area(&l.points)))
        .filter(|(_, a)| *a < 4.0 - ROUNDING_MM)
        .collect()
}
