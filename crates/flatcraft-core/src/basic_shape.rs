//! The data of a basic shape (line, rectangle, ellipse, polygon, star,
//! heart): the settings an object is built from, their limits and the
//! vertex maths the window and the corner radius limit share.

use std::f64::consts::{PI, TAU};
use std::ops::RangeInclusive;

use kurbo::Point;
use serde::{Deserialize, Serialize};

/// Width, height and line length, in mm.
pub const SIZE_MM: RangeInclusive<f64> = 0.5..=3000.0;
/// Sides of a polygon.
pub const SIDES: RangeInclusive<u8> = 3..=12;
/// Points of a star.
pub const POINTS: RangeInclusive<u8> = 3..=20;
/// The inner radius of a star as a share of the outer: 0.2 is spiky, 0.9 almost round.
pub const DEPTH: RangeInclusive<f64> = 0.2..=0.9;
pub const DEFAULT_SIDES: u8 = 6;
pub const DEFAULT_POINTS: u8 = 5;
pub const DEFAULT_DEPTH: f64 = 0.5;
pub const DEFAULT_SIZE_MM: f64 = 50.0;
/// The name of the cached source of a basic shape.
pub const SOURCE_NAME: &str = "shape.svg";

pub const SIZE_RANGE: &str = "A shape's width and height stay between 0.5 and 3000 mm.";
pub const LENGTH_RANGE: &str = "A line stays between 0.5 and 3000 mm long.";
pub const SIDES_RANGE: &str = "A polygon has 3 to 12 sides.";
pub const POINTS_RANGE: &str = "A star has 3 to 20 points.";
pub const DEPTH_RANGE: &str = "A star's depth is 20 % to 90 %.";
pub const NOT_A_NUMBER: &str = "A shape setting is not a number.";

/// The radius refusal for a shape whose largest radius is `max` mm.
pub fn radius_range(max: f64) -> String {
    // Rounded down, so the value the text names is always accepted.
    let floored = (max * 100.0 + 1e-6).floor() / 100.0;
    let text = format!("{floored:.2}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    format!("The corner radius is 0 to {text} mm for this shape.")
}

/// A shape an object is built from. Every size is in mm.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum BasicShape {
    Line {
        length_mm: f64,
    },
    Rectangle {
        width_mm: f64,
        height_mm: f64,
        corner_radius_mm: f64,
    },
    Ellipse {
        width_mm: f64,
        height_mm: f64,
    },
    Polygon {
        width_mm: f64,
        height_mm: f64,
        sides: u8,
        corner_radius_mm: f64,
    },
    Star {
        width_mm: f64,
        height_mm: f64,
        points: u8,
        depth: f64,
    },
    Heart {
        width_mm: f64,
        height_mm: f64,
    },
}

/// The kind of a [`BasicShape`], without its settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BasicKind {
    Line,
    Rectangle,
    Ellipse,
    Polygon,
    Star,
    Heart,
}

impl BasicKind {
    pub const ALL: [BasicKind; 6] = [
        BasicKind::Line,
        BasicKind::Rectangle,
        BasicKind::Ellipse,
        BasicKind::Polygon,
        BasicKind::Star,
        BasicKind::Heart,
    ];

    /// The lower case key used in files and commands.
    pub fn key(self) -> &'static str {
        match self {
            BasicKind::Line => "line",
            BasicKind::Rectangle => "rectangle",
            BasicKind::Ellipse => "ellipse",
            BasicKind::Polygon => "polygon",
            BasicKind::Star => "star",
            BasicKind::Heart => "heart",
        }
    }

    /// The name shown to people.
    pub fn name(self) -> &'static str {
        match self {
            BasicKind::Line => "Line",
            BasicKind::Rectangle => "Rectangle",
            BasicKind::Ellipse => "Ellipse",
            BasicKind::Polygon => "Polygon",
            BasicKind::Star => "Star",
            BasicKind::Heart => "Heart",
        }
    }
}

impl BasicShape {
    pub fn kind(&self) -> BasicKind {
        match self {
            BasicShape::Line { .. } => BasicKind::Line,
            BasicShape::Rectangle { .. } => BasicKind::Rectangle,
            BasicShape::Ellipse { .. } => BasicKind::Ellipse,
            BasicShape::Polygon { .. } => BasicKind::Polygon,
            BasicShape::Star { .. } => BasicKind::Star,
            BasicShape::Heart { .. } => BasicKind::Heart,
        }
    }

    /// A shape of `kind` with the other settings at their defaults. A line
    /// takes `width_mm` as its length.
    pub fn new(kind: BasicKind, width_mm: f64, height_mm: f64) -> Self {
        match kind {
            BasicKind::Line => BasicShape::Line {
                length_mm: width_mm,
            },
            BasicKind::Rectangle => BasicShape::Rectangle {
                width_mm,
                height_mm,
                corner_radius_mm: 0.0,
            },
            BasicKind::Ellipse => BasicShape::Ellipse {
                width_mm,
                height_mm,
            },
            BasicKind::Polygon => BasicShape::Polygon {
                width_mm,
                height_mm,
                sides: DEFAULT_SIDES,
                corner_radius_mm: 0.0,
            },
            BasicKind::Star => BasicShape::Star {
                width_mm,
                height_mm,
                points: DEFAULT_POINTS,
                depth: DEFAULT_DEPTH,
            },
            BasicKind::Heart => BasicShape::Heart {
                width_mm,
                height_mm,
            },
        }
    }

    /// Width and height; a line is `(length, 0.0)`.
    pub fn size(&self) -> (f64, f64) {
        match *self {
            BasicShape::Line { length_mm } => (length_mm, 0.0),
            BasicShape::Rectangle {
                width_mm,
                height_mm,
                ..
            }
            | BasicShape::Ellipse {
                width_mm,
                height_mm,
            }
            | BasicShape::Polygon {
                width_mm,
                height_mm,
                ..
            }
            | BasicShape::Star {
                width_mm,
                height_mm,
                ..
            }
            | BasicShape::Heart {
                width_mm,
                height_mm,
            } => (width_mm, height_mm),
        }
    }

    /// The largest corner radius that fits, `None` for a kind without one.
    /// A rectangle allows half its shorter side. A polygon allows the
    /// largest radius whose arcs fit on every edge, never more than half
    /// the shorter side.
    pub fn max_corner_radius(&self) -> Option<f64> {
        match *self {
            BasicShape::Rectangle {
                width_mm,
                height_mm,
                ..
            } => Some(width_mm.min(height_mm) / 2.0),
            BasicShape::Polygon {
                width_mm,
                height_mm,
                sides,
                ..
            } => {
                let half = width_mm.min(height_mm) / 2.0;
                if !SIDES.contains(&sides) {
                    return Some(half);
                }
                let v = polygon_vertices(sides, width_mm, height_mm);
                let n = v.len();
                // cot(theta / 2) of the interior angle at each vertex: the
                // tangent length of a radius r there is r times this.
                let cot: Vec<f64> = (0..n)
                    .map(|i| {
                        let a = unit(v[i], v[(i + n - 1) % n]);
                        let b = unit(v[i], v[(i + 1) % n]);
                        let cos = (a.0 * b.0 + a.1 * b.1).clamp(-1.0, 1.0);
                        ((1.0 + cos) / (1.0 - cos)).sqrt()
                    })
                    .collect();
                let fit = (0..n)
                    .map(|i| {
                        let j = (i + 1) % n;
                        v[i].distance(v[j]) / (cot[i] + cot[j])
                    })
                    .fold(half, f64::min);
                Some(fit)
            }
            _ => None,
        }
    }

    /// Refuses a shape outside its limits with a message; never clamps.
    pub fn check(&self) -> Result<(), String> {
        let numbers: &[f64] = match self {
            BasicShape::Line { length_mm } => &[*length_mm],
            BasicShape::Rectangle {
                width_mm,
                height_mm,
                corner_radius_mm,
            }
            | BasicShape::Polygon {
                width_mm,
                height_mm,
                corner_radius_mm,
                ..
            } => &[*width_mm, *height_mm, *corner_radius_mm],
            BasicShape::Ellipse {
                width_mm,
                height_mm,
            }
            | BasicShape::Heart {
                width_mm,
                height_mm,
            } => &[*width_mm, *height_mm],
            BasicShape::Star {
                width_mm,
                height_mm,
                depth,
                ..
            } => &[*width_mm, *height_mm, *depth],
        };
        if numbers.iter().any(|n| !n.is_finite()) {
            return Err(NOT_A_NUMBER.into());
        }
        if let BasicShape::Line { length_mm } = self {
            if !SIZE_MM.contains(length_mm) {
                return Err(LENGTH_RANGE.into());
            }
            return Ok(());
        }
        let (w, h) = self.size();
        if !SIZE_MM.contains(&w) || !SIZE_MM.contains(&h) {
            return Err(SIZE_RANGE.into());
        }
        match self {
            BasicShape::Polygon { sides, .. } if !SIDES.contains(sides) => {
                return Err(SIDES_RANGE.into());
            }
            BasicShape::Star { points, .. } if !POINTS.contains(points) => {
                return Err(POINTS_RANGE.into());
            }
            BasicShape::Star { depth, .. } if !DEPTH.contains(depth) => {
                return Err(DEPTH_RANGE.into());
            }
            _ => {}
        }
        if let (
            BasicShape::Rectangle {
                corner_radius_mm: r,
                ..
            }
            | BasicShape::Polygon {
                corner_radius_mm: r,
                ..
            },
            Some(max),
        ) = (self, self.max_corner_radius())
            && (*r < 0.0 || *r > max + 1e-9)
        {
            return Err(radius_range(max));
        }
        Ok(())
    }
}

fn unit(from: Point, to: Point) -> (f64, f64) {
    let d = to - from;
    let len = d.hypot();
    (d.x / len, d.y / len)
}

/// Points on the unit circle (radius `r`), first at the top, clockwise on
/// screen (y down).
fn on_circle(angle: f64, r: f64) -> Point {
    Point::new(r * angle.sin(), -r * angle.cos())
}

/// The natural (unstretched) vertices of a regular polygon.
fn natural_polygon(n: u8) -> Vec<Point> {
    (0..n)
        .map(|k| on_circle(TAU * f64::from(k) / f64::from(n), 1.0))
        .collect()
}

/// The natural vertices of a star: outer and inner points alternate, the
/// inner ones at `depth` of the outer radius.
fn natural_star(n: u8, depth: f64) -> Vec<Point> {
    (0..2 * u32::from(n))
        .map(|k| {
            let angle = PI * f64::from(k) / f64::from(n);
            on_circle(angle, if k % 2 == 0 { 1.0 } else { depth })
        })
        .collect()
}

fn natural_box(points: &[Point]) -> (f64, f64) {
    let (mut min, mut max) = (
        Point::new(f64::MAX, f64::MAX),
        Point::new(f64::MIN, f64::MIN),
    );
    for p in points {
        min = Point::new(min.x.min(p.x), min.y.min(p.y));
        max = Point::new(max.x.max(p.x), max.y.max(p.y));
    }
    (max.x - min.x, max.y - min.y)
}

/// Stretches `points` to fill a `w` x `h` box centred on 0,0 exactly.
fn stretch(points: Vec<Point>, w: f64, h: f64) -> Vec<Point> {
    let (mut min, mut max) = (
        Point::new(f64::MAX, f64::MAX),
        Point::new(f64::MIN, f64::MIN),
    );
    for p in &points {
        min = Point::new(min.x.min(p.x), min.y.min(p.y));
        max = Point::new(max.x.max(p.x), max.y.max(p.y));
    }
    let (bw, bh) = (max.x - min.x, max.y - min.y);
    // Both shapes are symmetric about the vertical axis, so x stays centred.
    let cx = (min.x + max.x) / 2.0;
    points
        .into_iter()
        .map(|p| Point::new((p.x - cx) / bw * w, (p.y - min.y) / bh * h - h / 2.0))
        .collect()
}

/// The vertices of a polygon stretched to fill `w` x `h` around 0,0: the
/// first at the top, then clockwise on screen.
pub fn polygon_vertices(n: u8, w: f64, h: f64) -> Vec<Point> {
    stretch(natural_polygon(n), w, h)
}

/// The vertices of a star stretched to fill `w` x `h` around 0,0: the
/// first (an outer point) at the top, outer and inner points alternating,
/// clockwise on screen.
pub fn star_vertices(n: u8, depth: f64, w: f64, h: f64) -> Vec<Point> {
    stretch(natural_star(n, depth), w, h)
}

/// Width divided by height of the regular (unstretched) shape: what Shift
/// and the lock keep. Polygons and stars follow their vertices; every
/// other kind is 1.
pub fn regular_aspect(kind: BasicKind, n: u8, depth: f64) -> f64 {
    let points = match kind {
        BasicKind::Polygon => natural_polygon(n),
        BasicKind::Star => natural_star(n, depth),
        _ => return 1.0,
    };
    let (w, h) = natural_box(&points);
    w / h
}
