//! The shapes of a DXF and their way into an SVG.

use std::f64::consts::{PI, TAU};
use std::fmt::{self, Write};

use kurbo::{Affine, CubicBez, ParamCurveExtrema, Point, QuadBez, Rect, Vec2};

use super::colours::{BLACK, Rgb};
use super::pairs::{MAX_NUMBER, damaged};
use crate::ImportError;
use crate::svg::MAX_SEGMENTS;

/// Units of the SVG in a millimetre. The SVG import turns arcs into curves
/// that are up to 0.1 units off, so this keeps them within 0.002 mm.
pub(super) const UNITS_PER_MM: f64 = 50.0;

/// Places are written in steps of 1/100 unit, 0.0002 mm.
const STEPS: f64 = 100.0;

/// How far a curve may be off that cannot be written as it is, in units of
/// the SVG: 0.002 mm.
const TOLERANCE: f64 = 0.1;

/// The highest degree of a spline that is drawn. Drawing apps make 3, and
/// up to this when asked.
pub(super) const MAX_DEGREE: usize = 10;

type Done = Result<(), ImportError>;

/// A part of an ellipse: `centre + u cos t + v sin t` for t from `start`
/// over `sweep`. So it can be moved, turned and scaled in any way.
#[derive(Debug, Clone, Copy)]
pub(super) struct Arc {
    pub centre: Point,
    pub u: Vec2,
    pub v: Vec2,
    pub start: f64,
    pub sweep: f64,
}

impl Arc {
    pub fn at(&self, t: f64) -> Point {
        let (sin, cos) = t.sin_cos();
        self.centre + self.u * cos + self.v * sin
    }

    fn end(&self) -> Point {
        self.at(self.start + self.sweep)
    }

    fn placed(&self, to: Affine) -> Arc {
        let turn = to.with_translation(Vec2::ZERO);
        let along = |v: Vec2| (turn * v.to_point()).to_vec2();
        Arc {
            centre: to * self.centre,
            u: along(self.u),
            v: along(self.v),
            ..*self
        }
    }

    /// The arc from `a` to `b` that bulges out by `bulge`: the tangent of a
    /// quarter of its angle, positive when it turns left. `None` for one
    /// that is as good as straight.
    fn bulged(a: Point, b: Point, bulge: f64) -> Option<Arc> {
        // 100 m long, it would be 0.0005 mm off the straight line.
        if bulge.abs() < 1e-8 {
            return None;
        }
        let chord = b - a;
        let left = Vec2::new(-chord.y, chord.x);
        let centre = a.midpoint(b) + left * ((1.0 / bulge - bulge) / 4.0);
        let u = a - centre;
        Some(Arc {
            centre,
            u,
            v: Vec2::new(-u.y, u.x),
            start: 0.0,
            sweep: 4.0 * bulge.atan(),
        })
    }

    /// The half axes and the angle of the longer one.
    fn axes(&self) -> (Vec2, f64) {
        let (u, v) = (self.u, self.v);
        let a = u.x * u.x + v.x * v.x;
        let b = u.x * u.y + v.x * v.y;
        let d = u.y * u.y + v.y * v.y;
        let off = ((a - d) / 2.0).hypot(b);
        let long = ((a + d) / 2.0 + off).sqrt();
        let short = if long > 0.0 {
            u.cross(v).abs() / long
        } else {
            0.0
        };
        // Which way a circle points does not matter.
        let angle = if long - short <= long * 1e-9 {
            0.0
        } else {
            (2.0 * b).atan2(a - d) / 2.0
        };
        (Vec2::new(long, short), angle)
    }

    /// Its outermost points, without its ends.
    fn reach(&self) -> impl Iterator<Item = Point> {
        let (from, sweep) = if self.sweep < 0.0 {
            (self.start + self.sweep, -self.sweep)
        } else {
            (self.start, self.sweep)
        };
        // Where x and where y turns back, each on two sides.
        let turns = [self.v.x.atan2(self.u.x), self.v.y.atan2(self.u.y)];
        let arc = *self;
        turns
            .into_iter()
            .flat_map(|t| [t, t + PI])
            .filter(move |t| (t - from).rem_euclid(TAU) <= sweep)
            .map(move |t| arc.at(t))
    }

    /// The curve of degree 3 that is closest to the part over `sweep` from
    /// `start`.
    fn curve(&self, start: f64, sweep: f64) -> (Point, Point) {
        let arm = 4.0 / 3.0 * (sweep / 4.0).tan();
        let along = |t: f64| {
            let (sin, cos) = t.sin_cos();
            (self.v * cos - self.u * sin) * arm
        };
        let end = start + sweep;
        (self.at(start) + along(start), self.at(end) - along(end))
    }
}

#[derive(Debug, Clone)]
pub(super) struct Spline {
    /// At most [`MAX_DEGREE`].
    pub degree: usize,
    pub closed: bool,
    /// `points.len() + degree + 1` of them, never falling, and some of the
    /// ones in the middle rising.
    pub knots: Vec<f64>,
    pub points: Vec<Point>,
    /// As many as points and all above zero, or none when all are the same.
    pub weights: Vec<f64>,
}

/// A point times its weight, and the weight.
type Weighted = [f64; 3];

fn mix(a: Weighted, b: Weighted, t: f64) -> Weighted {
    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t)
}

fn point([x, y, w]: Weighted) -> Point {
    Point::new(x / w, y / w)
}

impl Spline {
    /// The curve between the knots `k` and `k + 1`, `degree + 1` points
    /// long. Every point is the spline's polar form with the start of the
    /// span for some of its arguments and the end for the others.
    fn span(&self, k: usize, to: Affine, out: &mut Vec<Weighted>) {
        let p = self.degree;
        let first = k - p;
        let mut around = [[0.0; 3]; MAX_DEGREE + 1];
        for (i, a) in (first..=k).zip(&mut around) {
            let w = self.weights.get(i).copied().unwrap_or(1.0);
            let at = to * self.points[i];
            *a = [at.x * w, at.y * w, w];
        }
        let (start, end) = (self.knots[k], self.knots[k + 1]);
        out.clear();
        for ends in 0..=p {
            let mut d = around;
            for r in 1..=p {
                let u = if r <= ends { end } else { start };
                for j in (r..=p).rev() {
                    let (a, b) = (self.knots[first + j], self.knots[k + 1 + j - r]);
                    d[j] = mix(d[j - 1], d[j], (u - a) / (b - a));
                }
            }
            out.push(d[p]);
        }
    }
}

#[derive(Debug, Clone)]
pub(super) enum Shape {
    Line(Point, Point),
    Arc(Box<Arc>),
    /// Its corners, each with the bulge of the side after it.
    Polyline {
        corners: Vec<(Point, f64)>,
        closed: bool,
    },
    Spline(Box<Spline>),
}

/// A piece of a shape, from where the one before it ended.
pub(super) enum Piece {
    Move(Point),
    Line(Point),
    Quad(Point, Point),
    Cubic(Point, Point, Point),
    /// With its end, which is the exact corner of a polyline.
    Arc(Arc, Point),
    Close,
}

impl Shape {
    /// About how much work it is to draw.
    pub fn weight(&self) -> usize {
        match self {
            Shape::Line(..) | Shape::Arc(_) => 1,
            Shape::Polyline { corners, .. } => 1 + corners.len(),
            Shape::Spline(s) => 1 + s.points.len() * (s.degree * s.degree / 4).max(1),
        }
    }

    /// The shape piece by piece after `to`. Curves that need it are brought
    /// into form with `tolerance`, in the units after `to`.
    pub fn draw(&self, to: Affine, tolerance: f64, each: &mut dyn FnMut(Piece) -> Done) -> Done {
        match self {
            Shape::Line(a, b) => {
                each(Piece::Move(to * *a))?;
                each(Piece::Line(to * *b))
            }
            Shape::Arc(arc) => {
                let arc = arc.placed(to);
                each(Piece::Move(arc.at(arc.start)))?;
                if arc.sweep.abs() < TAU {
                    return each(Piece::Arc(arc, arc.end()));
                }
                each(Piece::Arc(arc, arc.at(arc.start)))?;
                each(Piece::Close)
            }
            Shape::Polyline { corners, closed } => {
                let side = |a: Point, b: Point, bulge| match Arc::bulged(a, b, bulge) {
                    Some(arc) => Piece::Arc(arc.placed(to), to * b),
                    None => Piece::Line(to * b),
                };
                let (Some(&(first, _)), Some(&(last, bulge))) = (corners.first(), corners.last())
                else {
                    return Ok(());
                };
                each(Piece::Move(to * first))?;
                for pair in corners.windows(2) {
                    each(side(pair[0].0, pair[1].0, pair[0].1))?;
                }
                if *closed {
                    if bulge != 0.0 {
                        each(side(last, first, bulge))?;
                    }
                    each(Piece::Close)?;
                }
                Ok(())
            }
            Shape::Spline(s) => draw_spline(s, to, tolerance, each),
        }
    }
}

fn draw_spline(
    s: &Spline,
    to: Affine,
    tolerance: f64,
    each: &mut dyn FnMut(Piece) -> Done,
) -> Done {
    let near = |a: Point, b: Point| (a - b).hypot() <= tolerance;
    let mut ends: Option<(Point, Point)> = None;
    let mut span = Vec::with_capacity(s.degree + 1);
    for k in s.degree..s.points.len() {
        if s.knots[k] >= s.knots[k + 1] {
            continue;
        }
        s.span(k, to, &mut span);
        span.iter().try_for_each(|w| finite(point(*w)))?;
        let (from, end) = (point(span[0]), point(span[s.degree]));
        // It goes on where it was, but for enough knots on one spot.
        let start = match ends {
            Some((start, last)) if near(last, from) => start,
            _ => {
                each(Piece::Move(from))?;
                from
            }
        };
        draw_span(&span, tolerance, 20, each)?;
        ends = Some((start, end));
    }
    match ends {
        Some((start, end)) if s.closed && near(start, end) => each(Piece::Close),
        _ => Ok(()),
    }
}

/// One curve of a spline: as it is when an SVG knows its kind, otherwise in
/// curves of degree 3 that leave it by `tolerance` at most.
fn draw_span(
    span: &[Weighted],
    tolerance: f64,
    halvings: usize,
    each: &mut dyn FnMut(Piece) -> Done,
) -> Done {
    let even = |w: &Weighted| (w[2] - span[0][2]).abs() <= span[0][2] * 1e-12;
    match span {
        [_, b] => return each(Piece::Line(point(*b))),
        [_, b, c] if span.iter().all(even) => return each(Piece::Quad(point(*b), point(*c))),
        [_, b, c, d] if span.iter().all(even) => {
            return each(Piece::Cubic(point(*b), point(*c), point(*d)));
        }
        _ => {}
    }
    let last = span.len() - 1;
    let (p, w) = (|i: usize| point(span[i]), |i: usize| span[i][2]);
    // With the same place and direction at both ends.
    let third = last as f64 / 3.0;
    let curve = CubicBez::new(
        p(0),
        p(0) + (p(1) - p(0)) * (third * w(1) / w(0)),
        p(last) - (p(last) - p(last - 1)) * (third * w(last - 1) / w(last)),
        p(last),
    );
    // The two are compared at the same parameter, so they are at least as
    // close as this says. Half the tolerance is for what lies between.
    let fits = (1..8).all(|i| {
        let t = f64::from(i) / 8.0;
        let u = 1.0 - t;
        let on = (curve.p0.to_vec2() * u + curve.p1.to_vec2() * (3.0 * t)) * (u * u)
            + (curve.p2.to_vec2() * (3.0 * u) + curve.p3.to_vec2() * t) * (t * t);
        (point(on_span(span, t)).to_vec2() - on).hypot() <= tolerance / 2.0
    });
    if fits || halvings == 0 {
        return each(Piece::Cubic(curve.p1, curve.p2, curve.p3));
    }
    let (a, b) = halve(span);
    draw_span(&a, tolerance, halvings - 1, each)?;
    draw_span(&b, tolerance, halvings - 1, each)
}

/// The point of the curve at `t`.
fn on_span(span: &[Weighted], t: f64) -> Weighted {
    let mut d = [[0.0; 3]; MAX_DEGREE + 1];
    d[..span.len()].copy_from_slice(span);
    for r in (0..span.len()).rev() {
        for i in 0..r {
            d[i] = mix(d[i], d[i + 1], t);
        }
    }
    d[0]
}

/// The two halves of the curve.
fn halve(span: &[Weighted]) -> (Vec<Weighted>, Vec<Weighted>) {
    let mut left = Vec::with_capacity(span.len());
    let mut right = span.to_vec();
    for r in (0..span.len()).rev() {
        left.push(right[0]);
        for i in 0..r {
            right[i] = mix(right[i], right[i + 1], 0.5);
        }
    }
    (left, right)
}

/// The box around everything drawn, in the units it is given.
#[derive(Default)]
pub(super) struct Extent {
    pub all: Option<Rect>,
}

impl Extent {
    /// Adds `shape`, placed by `to`. `false` when it draws nothing: it has
    /// no points, or all of them on one spot.
    pub fn add(&mut self, shape: &Shape, to: Affine, tolerance: f64) -> Result<bool, ImportError> {
        let mut own: Option<Rect> = None;
        let mut at = Point::ZERO;
        shape.draw(to, tolerance, &mut |piece| {
            let mut reach = |p: Point| {
                // Also refuses what is no number.
                if !(p.x.abs() <= MAX_NUMBER && p.y.abs() <= MAX_NUMBER) {
                    return Err(damaged("it draws something far too far away"));
                }
                own = Some(own.map_or(Rect::from_points(p, p), |r| r.union_pt(p)));
                Ok(())
            };
            match piece {
                Piece::Close => {}
                Piece::Move(p) | Piece::Line(p) => {
                    reach(p)?;
                    at = p;
                }
                Piece::Quad(b, c) => {
                    [b, c].into_iter().try_for_each(finite)?;
                    let r = QuadBez::new(at, b, c).bounding_box();
                    reach(r.origin())?;
                    reach(Point::new(r.x1, r.y1))?;
                    at = c;
                }
                Piece::Cubic(b, c, d) => {
                    [b, c, d].into_iter().try_for_each(finite)?;
                    let r = CubicBez::new(at, b, c, d).bounding_box();
                    reach(r.origin())?;
                    reach(Point::new(r.x1, r.y1))?;
                    at = d;
                }
                Piece::Arc(arc, end) => {
                    arc.reach().chain([end]).try_for_each(reach)?;
                    at = end;
                }
            }
            Ok(())
        })?;
        match own {
            Some(own) if own.width() > 0.0 || own.height() > 0.0 => {
                self.all = Some(self.all.map_or(own, |r| r.union(own)));
                Ok(true)
            }
            _ => Ok(false),
        }
    }
}

/// Writes shapes as SVG paths and counts their lines and curves the way the
/// SVG import does.
pub(super) struct Pen<W> {
    out: W,
    /// Where it is and where the path began, in [`STEPS`].
    at: [i64; 2],
    start: [i64; 2],
    /// Whether the path has been written up to `at`.
    drawing: bool,
    colour: Rgb,
    segments: usize,
}

/// A number of [`STEPS`] in units, without a space where none is needed.
struct Steps(i64);

impl fmt::Display for Steps {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let n = self.0.unsigned_abs();
        let sign = if self.0 < 0 { "-" } else { " " };
        write!(f, "{sign}{}", n / 100)?;
        match n % 100 {
            0 => Ok(()),
            part if part % 10 == 0 => write!(f, ".{}", part / 10),
            part => write!(f, ".{part:02}"),
        }
    }
}

fn steps(p: Point) -> [i64; 2] {
    [p.x, p.y].map(|v| (v * STEPS).round() as i64)
}

/// Over the limit of what `out` takes.
fn full(_: fmt::Error) -> ImportError {
    ImportError::DxfTooDetailed
}

impl<W: Write> Pen<W> {
    /// Starts an SVG of `size` in mm; everything drawn later is in
    /// [`UNITS_PER_MM`].
    pub fn new(mut out: W, size: [f64; 2]) -> Result<Self, ImportError> {
        // An SVG without a width or height is refused. A single level line
        // has none.
        let [w, h] = size.map(|mm| mm.max(0.01));
        // 96 px are an inch in SVG.
        let px = 96.0 / 25.4 / UNITS_PER_MM;
        write!(
            out,
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{w}mm\" height=\"{h}mm\">\
             <g transform=\"scale({px})\" fill=\"none\" stroke=\"#000000\" stroke-width=\"5\">"
        )
        .map_err(full)?;
        Ok(Pen {
            out,
            at: [0; 2],
            start: [0; 2],
            drawing: false,
            colour: BLACK,
            segments: 0,
        })
    }

    pub fn finish(mut self) -> Result<W, ImportError> {
        self.out.write_str("</g></svg>").map_err(full)?;
        Ok(self.out)
    }

    /// Writes `shape`, placed by `to`, as one path.
    pub fn add(&mut self, shape: &Shape, to: Affine, colour: Rgb) -> Done {
        self.drawing = false;
        self.colour = colour;
        let mut any = false;
        shape.draw(to, TOLERANCE, &mut |piece| {
            match piece {
                Piece::Move(p) => {
                    self.at = steps(p);
                    self.start = self.at;
                    self.drawing = false;
                }
                Piece::Line(p) => self.piece('l', &[p], &mut any)?,
                Piece::Quad(b, c) => self.piece('q', &[b, c], &mut any)?,
                Piece::Cubic(b, c, d) => self.piece('c', &[b, c, d], &mut any)?,
                Piece::Arc(arc, end) => self.arc(&arc, end, &mut any)?,
                Piece::Close => {
                    if self.drawing {
                        self.count(1)?;
                        self.out.write_char('z').map_err(full)?;
                        self.at = self.start;
                    }
                }
            }
            Ok(())
        })?;
        if any {
            self.out.write_str("\"/>").map_err(full)?;
        }
        Ok(())
    }

    fn count(&mut self, segments: usize) -> Done {
        self.segments += segments;
        if self.segments > MAX_SEGMENTS {
            return Err(ImportError::TooManySegments);
        }
        Ok(())
    }

    /// Writes where the path starts, unless that is done.
    fn begin(&mut self, any: &mut bool) -> Done {
        if self.drawing {
            return Ok(());
        }
        self.count(1)?;
        if !*any {
            self.out.write_str("<path ").map_err(full)?;
            if self.colour != BLACK {
                let [r, g, b] = self.colour;
                write!(self.out, "stroke=\"#{r:02x}{g:02x}{b:02x}\" ").map_err(full)?;
            }
            self.out.write_str("d=\"").map_err(full)?;
        }
        let [x, y] = self.at.map(Steps);
        write!(self.out, "M{x}{y}").map_err(full)?;
        *any = true;
        self.drawing = true;
        Ok(())
    }

    /// Writes `points` one after the other, each from where the pen is.
    /// These distances are between rounded places, so nothing adds up.
    fn piece(&mut self, letter: char, points: &[Point], any: &mut bool) -> Done {
        if points.iter().all(|p| steps(*p) == self.at) {
            return Ok(());
        }
        self.begin(any)?;
        self.count(1)?;
        self.out.write_char(letter).map_err(full)?;
        let from = self.at;
        for p in points {
            self.at = steps(*p);
            self.step(from)?;
        }
        Ok(())
    }

    fn step(&mut self, from: [i64; 2]) -> Done {
        let [x, y] = std::array::from_fn(|i| Steps(self.at[i].saturating_sub(from[i])));
        write!(self.out, "{x}{y}").map_err(full)
    }

    /// Writes an arc in parts of up to 72 degrees. With larger ones, the
    /// centre an SVG reader finds depends too much on rounding, and with
    /// quarters it often needs two curves where one is enough.
    fn arc(&mut self, arc: &Arc, end: Point, any: &mut bool) -> Done {
        let (radii, angle) = arc.axes();
        let (long, short) = (radii.x, radii.y);
        let parts = (arc.sweep.abs() / (TAU / 5.0) - 1e-9).ceil().max(1.0);
        let sweep = arc.sweep / parts;
        // How often the SVG import cuts each part. The part it finds may be
        // a little longer.
        let within = |sweep: f64| {
            kurbo::Arc::new(Point::ZERO, radii, 0.0, sweep, 0.0)
                .append_iter(TOLERANCE)
                .count()
        };
        let curves = within(sweep * 1.001).max(1);
        // Less than 0.001 mm away from the straight line.
        let straight = long * (1.0 - (sweep / 2.0).cos()) < 0.05;
        // An arc that is very thin, small or large is not safe to write
        // with rounded ends. Such ones are written as curves.
        let safe = short >= 10.0 && long <= short * 100.0 && long <= 1e8;
        let turns_right = usize::from((arc.u.cross(arc.v) > 0.0) == (sweep > 0.0));
        let parts = parts as usize;
        for i in 0..parts {
            let from = arc.start + sweep * i as f64;
            let to = if i + 1 == parts {
                end
            } else {
                arc.at(from + sweep)
            };
            if straight {
                self.piece('l', &[to], any)?;
            } else if safe {
                let before = self.at;
                if steps(to) == before {
                    continue;
                }
                self.begin(any)?;
                self.count(curves)?;
                write!(
                    self.out,
                    "a{long:.4} {short:.4} {} 0 {turns_right}",
                    angle.to_degrees()
                )
                .map_err(full)?;
                self.at = steps(to);
                self.step(before)?;
            } else {
                let step = sweep / curves as f64;
                for j in 0..curves {
                    let start = from + step * j as f64;
                    let (b, c) = arc.curve(start, step);
                    let d = if j + 1 == curves {
                        to
                    } else {
                        arc.at(start + step)
                    };
                    self.piece('c', &[b, c, d], any)?;
                }
            }
        }
        Ok(())
    }
}

fn finite(p: Point) -> Done {
    if p.is_finite() {
        Ok(())
    } else {
        Err(damaged("it draws something far too far away"))
    }
}

/// Counts what is written and keeps none of it, up to a limit.
pub(super) struct Room(pub usize);

impl Write for Room {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        self.0 = self.0.checked_sub(s.len()).ok_or(fmt::Error)?;
        Ok(())
    }
}
