//! The shapes of a DXF and their way into an SVG.

use std::f64::consts::{PI, TAU};
use std::fmt::{self, Write};

use kurbo::{Affine, CubicBez, ParamCurveExtrema, Point, QuadBez, Rect, Vec2};

use super::colours::{BLACK, Rgb};
use super::lines::LineType;
use super::pairs::damaged;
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

/// The largest place and radius, in tolerances. Up to here the rounding of
/// a number is less than a quarter of the tolerance. In mm it is 2 million
/// kilometres.
const FAR: f64 = 1e15;

/// How far a side of a polyline may bulge and still be drawn straight, when
/// its radius is over [`FAR`], in tolerances: 0.005 mm for a drawing without
/// a unit that is read in mm. With a unit such a side is far less off, or
/// longer than a drawing may be.
const NEARLY_STRAIGHT: f64 = 64.0;

/// The most the points of a spline may lie apart, in tolerances: 20 km, or
/// 790 m for a drawing without a unit that is read in mm. That is more than
/// a drawing may measure and few enough steps to cut any curve in pieces.
const WIDE: f64 = 1e10;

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
    /// that is off the straight line by `flat` or less.
    fn bulged(a: Point, b: Point, bulge: f64, flat: f64) -> Option<Arc> {
        let chord = b - a;
        if chord.hypot() * bulge.abs() / 2.0 <= flat {
            return None;
        }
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

    /// [`close_enough`] for its centre and radius: its places are as exact
    /// as these.
    fn close_enough(&self, tolerance: f64) -> Done {
        close_enough(self.centre, tolerance)?;
        let radius = self.u.hypot() + self.v.hypot();
        close_enough(Point::new(radius, 0.0), tolerance)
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
    /// long, as seen from `origin`. Every point is the spline's polar form
    /// with the start of the span for some of its arguments and the end for
    /// the others.
    fn span(&self, k: usize, to: Affine, origin: Vec2, out: &mut Vec<Weighted>) {
        let p = self.degree;
        let first = k - p;
        let mut around = [[0.0; 3]; MAX_DEGREE + 1];
        for (i, a) in (first..=k).zip(&mut around) {
            let w = self.weights.get(i).copied().unwrap_or(1.0);
            let at = to * self.points[i] - origin;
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

    /// How much work one of its pieces was: the higher the degree of a
    /// spline, the more it takes to bring it into form.
    fn piece_weight(&self) -> usize {
        match self {
            Shape::Spline(s) => (s.degree * s.degree / 4).max(1),
            _ => 1,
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
                let [a, b, c, d, ..] = to.as_coeffs();
                let flat = tolerance / 2.0 / (a.hypot(b) + c.hypot(d));
                let side = |a: Point, b: Point, bulge: f64| {
                    let arc = Arc::bulged(a, b, bulge, flat).map(|arc| arc.placed(to));
                    let off = (to * b - to * a).hypot() * bulge.abs() / 2.0;
                    match arc {
                        Some(arc)
                            if off > NEARLY_STRAIGHT * tolerance
                                || arc.close_enough(tolerance).is_ok() =>
                        {
                            Piece::Arc(arc, to * b)
                        }
                        _ => Piece::Line(to * b),
                    }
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
    // Before anything is cut: rounding would keep the pieces of a curve like
    // this from ever fitting.
    let mut around: Option<Rect> = None;
    for p in &s.points {
        let p = to * *p;
        close_enough(p, tolerance)?;
        around = Some(around.map_or(Rect::from_points(p, p), |r| r.union_pt(p)));
    }
    let around = around.unwrap_or_default();
    if around.width().max(around.height()) > WIDE * tolerance {
        return Err(too_far());
    }
    // Seen from close by, the numbers are as exact as they can be.
    let origin = around.origin().to_vec2();
    let near = |a: Point, b: Point| (a - b).hypot() <= tolerance;
    let mut each = |piece| {
        each(match piece {
            Piece::Move(p) => Piece::Move(p + origin),
            Piece::Line(p) => Piece::Line(p + origin),
            Piece::Quad(a, b) => Piece::Quad(a + origin, b + origin),
            Piece::Cubic(a, b, c) => Piece::Cubic(a + origin, b + origin, c + origin),
            Piece::Arc(..) | Piece::Close => piece,
        })
    };
    let mut ends: Option<(Point, Point)> = None;
    let mut span = Vec::with_capacity(s.degree + 1);
    for k in s.degree..s.points.len() {
        if s.knots[k] >= s.knots[k + 1] {
            continue;
        }
        s.span(k, to, origin, &mut span);
        if span.iter().any(|w| !point(*w).is_finite()) {
            return Err(too_far());
        }
        let (from, end) = (point(span[0]), point(span[s.degree]));
        // It goes on where it was, but for enough knots on one spot.
        let start = match ends {
            Some((start, last)) if near(last, from) => start,
            _ => {
                each(Piece::Move(from))?;
                from
            }
        };
        draw_span(&span, tolerance, MAX_HALVINGS, &mut each)?;
        ends = Some((start, end));
    }
    match ends {
        Some((start, end)) if s.closed && near(start, end) => each(Piece::Close),
        _ => Ok(()),
    }
}

/// How often one curve of a spline may be halved. With [`WIDE`] and the
/// weights that are read, about 20 are enough for any.
const MAX_HALVINGS: usize = 40;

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
    // close as this says. Half the tolerance is for what lies between. With
    // weights far apart too much could, so these are always halved, which
    // brings the weights together.
    let (least, most) = span
        .iter()
        .fold((f64::INFINITY, 0.0f64), |(least, most), w| {
            (least.min(w[2]), most.max(w[2]))
        });
    let fits = most <= 4.0 * least
        && (1..8).all(|i| {
            let t = f64::from(i) / 8.0;
            let u = 1.0 - t;
            let on = (curve.p0.to_vec2() * u + curve.p1.to_vec2() * (3.0 * t)) * (u * u)
                + (curve.p2.to_vec2() * (3.0 * u) + curve.p3.to_vec2() * t) * (t * t);
            (point(on_span(span, t)).to_vec2() - on).hypot() <= tolerance / 2.0
        });
    if fits {
        return each(Piece::Cubic(curve.p1, curve.p2, curve.p3));
    }
    if halvings == 0 {
        return Err(too_far());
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
pub(super) struct Extent {
    pub all: Option<Rect>,
    /// How much more may be measured. This comes before the pen, which
    /// counts too, so it has to stop on its own.
    work: usize,
}

impl Extent {
    pub fn new(work: usize) -> Self {
        Extent { all: None, work }
    }

    /// Adds `shape`, placed by `to`. `false` when it draws nothing: it has
    /// no points, or all of them on one spot.
    pub fn add(&mut self, shape: &Shape, to: Affine, tolerance: f64) -> Result<bool, ImportError> {
        let mut own: Option<Rect> = None;
        let mut at = Point::ZERO;
        let (work, each) = (&mut self.work, shape.piece_weight());
        shape.draw(to, tolerance, &mut |piece| {
            *work = work.checked_sub(each).ok_or(ImportError::TooManySegments)?;
            let mut reach = |p: Point| {
                close_enough(p, tolerance)?;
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
                    [b, c]
                        .into_iter()
                        .try_for_each(|p| close_enough(p, tolerance))?;
                    let r = QuadBez::new(at, b, c).bounding_box();
                    reach(r.origin())?;
                    reach(Point::new(r.x1, r.y1))?;
                    at = c;
                }
                Piece::Cubic(b, c, d) => {
                    [b, c, d]
                        .into_iter()
                        .try_for_each(|p| close_enough(p, tolerance))?;
                    let r = CubicBez::new(at, b, c, d).bounding_box();
                    reach(r.origin())?;
                    reach(Point::new(r.x1, r.y1))?;
                    at = d;
                }
                Piece::Arc(arc, end) => {
                    arc.close_enough(tolerance)?;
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

/// How a line looks.
#[derive(Clone, Copy)]
pub(super) struct Look<'a> {
    pub colour: Rgb,
    pub line: &'a LineType,
    /// How long a dash of 1 is, in units of the drawing.
    pub line_scale: f64,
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
    /// Units of the SVG in one of the drawing.
    scale: f64,
    segments: usize,
}

/// A path being written.
struct Path<'a> {
    look: Look<'a>,
    /// Whether anything of it is written yet.
    begun: bool,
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
    /// Starts an SVG for a drawing of `size` units, each `mm_per_unit`;
    /// everything drawn later is in [`UNITS_PER_MM`].
    pub fn new(mut out: W, size: [f64; 2], mm_per_unit: f64) -> Result<Self, ImportError> {
        // An SVG without a width or height is refused. A single level line
        // has none.
        let [w, h] = size.map(|side| (side * mm_per_unit).max(0.01));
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
            scale: mm_per_unit * UNITS_PER_MM,
            segments: 0,
        })
    }

    pub fn finish(mut self) -> Result<W, ImportError> {
        self.out.write_str("</g></svg>").map_err(full)?;
        Ok(self.out)
    }

    /// Writes `shape`, placed by `to`, as one path.
    pub fn add(&mut self, shape: &Shape, to: Affine, look: Look) -> Done {
        self.drawing = false;
        let mut path = Path { look, begun: false };
        shape.draw(to, TOLERANCE, &mut |piece| {
            match piece {
                Piece::Move(p) => {
                    self.at = steps(p);
                    self.start = self.at;
                    self.drawing = false;
                }
                Piece::Line(p) => self.piece('l', &[p], &mut path)?,
                Piece::Quad(b, c) => self.piece('q', &[b, c], &mut path)?,
                Piece::Cubic(b, c, d) => self.piece('c', &[b, c, d], &mut path)?,
                Piece::Arc(arc, end) => self.arc(&arc, end, &mut path)?,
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
        if path.begun {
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
    fn begin(&mut self, path: &mut Path) -> Done {
        if self.drawing {
            return Ok(());
        }
        self.count(1)?;
        if !path.begun {
            self.out.write_str("<path ").map_err(full)?;
            let look = path.look;
            if look.colour != BLACK {
                let [r, g, b] = look.colour;
                write!(self.out, "stroke=\"#{r:02x}{g:02x}{b:02x}\" ").map_err(full)?;
            }
            let dashes = look.line.attributes(look.line_scale * self.scale);
            self.out.write_str(&dashes).map_err(full)?;
            self.out.write_str("d=\"").map_err(full)?;
        }
        let [x, y] = self.at.map(Steps);
        write!(self.out, "M{x}{y}").map_err(full)?;
        path.begun = true;
        self.drawing = true;
        Ok(())
    }

    /// Writes `points` one after the other, each from where the pen is.
    /// These distances are between rounded places, so nothing adds up.
    fn piece(&mut self, letter: char, points: &[Point], path: &mut Path) -> Done {
        if points.iter().all(|p| steps(*p) == self.at) {
            return Ok(());
        }
        self.begin(path)?;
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
    fn arc(&mut self, arc: &Arc, end: Point, path: &mut Path) -> Done {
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
                self.piece('l', &[to], path)?;
            } else if safe {
                let before = self.at;
                if steps(to) == before {
                    continue;
                }
                self.begin(path)?;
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
                    self.piece('c', &[b, c, d], path)?;
                }
            }
        }
        Ok(())
    }
}

fn too_far() -> ImportError {
    damaged("it draws something too large or too far away to be exact")
}

/// Refuses a place that is too far away, and one that is no number.
fn close_enough(p: Point, tolerance: f64) -> Done {
    let far = FAR * tolerance;
    if p.x.abs() <= far && p.y.abs() <= far {
        Ok(())
    } else {
        Err(too_far())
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

#[cfg(test)]
mod tests {
    use super::*;

    /// A spline that goes from side to side, `size` wide.
    fn zigzag(degree: usize, size: f64, weights: Vec<f64>) -> Shape {
        let n = degree + 3;
        Shape::Spline(Box::new(Spline {
            degree,
            closed: false,
            knots: (0..n + degree + 1).map(|k| k as f64).collect(),
            points: (0..n)
                .map(|i| Point::new(size * (i % 2) as f64, size * (i * 7 % 5) as f64))
                .collect(),
            weights,
        }))
    }

    fn pieces(shape: &Shape, tolerance: f64) -> (Done, usize) {
        let mut n = 0;
        let done = shape.draw(Affine::IDENTITY, tolerance, &mut |_| {
            n += 1;
            Ok(())
        });
        (done, n)
    }

    /// A curve whose numbers are too large to ever be exact is refused
    /// before it is cut, not after a million pieces.
    #[test]
    fn a_spline_too_large_to_be_exact_is_not_cut() {
        for shape in [
            zigzag(4, 1e14, vec![]),
            zigzag(3, 1e14, vec![1.0, 2.0, 1.0, 2.0, 1.0, 2.0]),
        ] {
            let (done, n) = pieces(&shape, 0.002);
            assert!(done.is_err());
            assert_eq!(n, 0);
        }
        // 100 m wide is fine and takes few pieces.
        let (done, n) = pieces(&zigzag(4, 1e4, vec![]), 0.002);
        assert!(done.is_ok() && n < 2000, "{n}");
    }

    /// The pieces are counted while the size is measured, before anything
    /// is written.
    #[test]
    fn measuring_stops_at_the_limit() {
        let shape = zigzag(4, 1000.0, vec![]);
        let (_, n) = pieces(&shape, 0.002);
        let work = n * 4;
        let mut enough = Extent::new(work);
        assert!(enough.add(&shape, Affine::IDENTITY, 0.002).unwrap());
        let mut less = Extent::new(work - 1);
        let e = less.add(&shape, Affine::IDENTITY, 0.002).unwrap_err();
        assert!(matches!(e, ImportError::TooManySegments));
    }

    /// The largest distance from `span`, taken at many places, to `curves`.
    fn farthest(span: &[Weighted], curves: &[CubicBez]) -> f64 {
        use kurbo::ParamCurveNearest;
        // Close together at both ends, where uneven weights move fast.
        let places = (0..=400).flat_map(|i| {
            let t = 10f64.powf(-f64::from(i) / 50.0) / 2.0;
            [t, 1.0 - t]
        });
        places
            .map(|t| {
                let p = point(on_span(span, t));
                curves
                    .iter()
                    .map(|c| c.nearest(p, 1e-9).distance_sq)
                    .fold(f64::INFINITY, f64::min)
                    .sqrt()
            })
            .fold(0.0, f64::max)
    }

    /// The largest distance from a spline of one span to the curves it is
    /// drawn with.
    fn off(degree: usize, weights: &[f64], tolerance: f64) -> f64 {
        let mut knots = vec![0.0; degree + 1];
        knots.resize(2 * degree + 2, 1.0);
        let points: Vec<Point> = (0..=degree)
            .map(|i| Point::new(40.0 * i as f64, 300.0 * (i % 2) as f64))
            .collect();
        let span: Vec<Weighted> = points
            .iter()
            .zip(weights)
            .map(|(p, w)| [p.x * w, p.y * w, *w])
            .collect();
        let shape = Shape::Spline(Box::new(Spline {
            degree,
            closed: false,
            knots,
            points,
            weights: weights.to_vec(),
        }));
        let mut at = Point::ZERO;
        let mut curves = Vec::new();
        shape
            .draw(Affine::IDENTITY, tolerance, &mut |piece| {
                match piece {
                    Piece::Move(p) => at = p,
                    Piece::Cubic(b, c, d) => {
                        curves.push(CubicBez::new(at, b, c, d));
                        at = d;
                    }
                    _ => panic!("no curve"),
                }
                Ok(())
            })
            .unwrap();
        farthest(&span, &curves)
    }

    #[test]
    fn uneven_weights_stay_exact() {
        // Every mix of small, middle and large weights.
        let sizes = [1.0, 30.0, 1e4];
        let mixes = (0..3usize.pow(4)).map(|mix| {
            let weights = (0..4).map(|i| sizes[mix / 3usize.pow(i) % 3]);
            weights.collect::<Vec<f64>>()
        });
        for weights in mixes.filter(|w| w.iter().any(|v| *v != w[0])) {
            let off = off(weights.len() - 1, &weights, 0.002);
            assert!(off <= 0.002, "{weights:?}: {off}");
        }
    }

    /// One weight far above the others pulls the curve to its point so fast
    /// that a few places in between do not show how far off one piece is.
    #[test]
    fn far_apart_weights_are_cut_before_they_are_compared() {
        let points = (0..7).map(|i| match i {
            2 => Point::new(5000.0, 5000.0),
            _ => Point::ZERO,
        });
        let span: Vec<Weighted> = points
            .enumerate()
            .map(|(i, p)| (p, if i == 3 { 1.0 } else { 1e-6 }))
            .map(|(p, w)| [p.x * w, p.y * w, w])
            .collect();
        let mut at = point(span[0]);
        let mut curves = Vec::new();
        draw_span(&span, TOLERANCE, MAX_HALVINGS, &mut |piece| {
            if let Piece::Cubic(b, c, d) = piece {
                curves.push(CubicBez::new(at, b, c, d));
                at = d;
            }
            Ok(())
        })
        .unwrap();
        let off = farthest(&span, &curves);
        assert!(off <= TOLERANCE, "{off} with {} curves", curves.len());
    }
}
