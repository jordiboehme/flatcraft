//! The geometry of a basic shape (line, rectangle, ellipse, polygon, star,
//! heart): its path is built from its settings, in local mm around 0,0.
//!
//! Its scale stays 1, so its size is true millimetres on the mat. A scale of
//! the shape changes its settings instead ([`rescale`]).

use std::f64::consts::PI;
use std::fmt::Write as _;
use std::sync::Arc;

use flatcraft_core::basic_shape::{
    BasicKind, BasicShape, SOURCE_NAME, polygon_vertices, star_vertices,
};
use flatcraft_core::document::{
    CutMode, CutOptions, Document, KeepMode, Object, ObjectId, Source, StepId, StrokeMode,
};
use flatcraft_core::geometry::{Cap, CutPath, FillRule, Join, Paint, StrokeInfo};
use flatcraft_core::transform::Transform;
use kurbo::{BezPath, Ellipse, Point, Rect, RoundedRect, Shape as _, Vec2};

use crate::offset::num;

/// Why the shape commands, Break apart and entering the object do not work
/// on a basic shape: its paths are made from its settings.
pub const CONVERT_FIRST: &str = "Convert to paths to move parts of a shape.";

/// Why a line's cut mode and strokes stay as they are: it has no inside,
/// and its line style sets how it is cut.
pub const LINE_CUT_FIXED: &str = "A line has no inside, so its line mode and strokes stay as they are. It starts as a fold line; Line style sets how it is cut.";

/// The refusal for a scale that changes only the height of a line.
pub const LINE_NO_HEIGHT: &str = "A line has no height. Change its length, or turn it.";

/// The width of the drawn stroke of a line, mm.
const LINE_WIDTH_MM: f64 = 0.1;

/// The paths of `shape`: one path centred on 0,0. A line is an open,
/// stroked segment, every other kind a closed, filled contour.
pub fn paths(shape: &BasicShape) -> Vec<CutPath> {
    let mut path = BezPath::new();
    let paint = match shape {
        BasicShape::Line { length_mm } => {
            path.move_to((-length_mm / 2.0, 0.0));
            path.line_to((length_mm / 2.0, 0.0));
            Paint {
                fill: None,
                stroke: Some(StrokeInfo {
                    width_mm: LINE_WIDTH_MM,
                    join: Join::Round,
                    cap: Cap::Round,
                }),
            }
        }
        _ => {
            path = closed_path(shape);
            Paint {
                fill: Some(FillRule::NonZero),
                stroke: None,
            }
        }
    };
    vec![CutPath {
        path,
        color: None,
        label: None,
        paint,
    }]
}

fn closed_path(shape: &BasicShape) -> BezPath {
    let (w, h) = shape.size();
    let rect = Rect::new(-w / 2.0, -h / 2.0, w / 2.0, h / 2.0);
    match *shape {
        BasicShape::Line { .. } => BezPath::new(),
        BasicShape::Rectangle {
            corner_radius_mm, ..
        } => {
            if corner_radius_mm > 0.0 {
                RoundedRect::from_rect(rect, corner_radius_mm).to_path(0.001)
            } else {
                rect.to_path(0.001)
            }
        }
        BasicShape::Ellipse { .. } => Ellipse::from_rect(rect).to_path(0.001),
        BasicShape::Polygon {
            sides,
            corner_radius_mm,
            ..
        } => rounded_polygon(&polygon_vertices(sides, w, h), corner_radius_mm),
        BasicShape::Star { points, depth, .. } => {
            rounded_polygon(&star_vertices(points, depth, w, h), 0.0)
        }
        BasicShape::Heart { .. } => heart(w, h),
    }
}

/// The closed contour through `v`, each corner rounded by an arc of radius
/// `r` (sharp for 0).
fn rounded_polygon(v: &[Point], r: f64) -> BezPath {
    let mut path = BezPath::new();
    let n = v.len();
    if r <= 0.0 {
        for (k, p) in v.iter().enumerate() {
            if k == 0 {
                path.move_to(*p);
            } else {
                path.line_to(*p);
            }
        }
        path.close_path();
        return path;
    }
    // For every corner: where the arc starts, its two handles and where it ends.
    let corner = |i: usize| {
        let p = v[i];
        let a = unit(p, v[(i + n - 1) % n]);
        let b = unit(p, v[(i + 1) % n]);
        let theta = (a.dot(b)).clamp(-1.0, 1.0).acos();
        let t = r / (theta / 2.0).tan();
        let k = 4.0 / 3.0 * ((PI - theta) / 4.0).tan() * r;
        let (p1, p2) = (p + a * t, p + b * t);
        (p1, p1 - a * k, p2 - b * k, p2)
    };
    let (_, _, _, start) = corner(0);
    path.move_to(start);
    for i in (1..=n).map(|i| i % n) {
        let (p1, c1, c2, p2) = corner(i);
        path.line_to(p1);
        path.curve_to(c1, c2, p2);
    }
    path.close_path();
    path
}

fn unit(from: Point, to: Point) -> Vec2 {
    (to - from).normalize()
}

fn heart(w: f64, h: f64) -> BezPath {
    let at = |x: f64, y: f64| Point::new((x - 0.5) * w, (y - 0.5) * h);
    let mut p = BezPath::new();
    p.move_to(at(0.5, 1.0));
    let curves: [[(f64, f64); 3]; 6] = [
        [(0.2, 0.78), (0.0, 0.55), (0.0, 0.3)],
        [(0.0, 0.12), (0.13, 0.0), (0.27, 0.0)],
        [(0.38, 0.0), (0.47, 0.07), (0.5, 0.18)],
        [(0.53, 0.07), (0.62, 0.0), (0.73, 0.0)],
        [(0.87, 0.0), (1.0, 0.12), (1.0, 0.3)],
        [(1.0, 0.55), (0.8, 0.78), (0.5, 1.0)],
    ];
    for [a, b, c] in curves {
        p.curve_to(at(a.0, a.1), at(b.0, b.1), at(c.0, c.1));
    }
    p.close_path();
    p
}

/// The box of `shape` around 0,0: a line is a flat box of its length.
fn shape_box(shape: &BasicShape) -> Rect {
    let (w, h) = shape.size();
    Rect::new(-w / 2.0, -h / 2.0, w / 2.0, h / 2.0)
}

/// Makes the geometry, box, frame and source of the basic shape `o` from its
/// settings. Calling it on an object that is not a basic shape is an
/// internal error: a debug build stops on it, a release build leaves the
/// object as it is.
pub fn build(o: &mut Object) {
    let Some(shape) = o.basic_shape.as_ref() else {
        debug_assert!(false, "object {} is not a basic shape", o.id.0);
        return;
    };
    let rect = shape_box(shape);
    let source = Source::Svg {
        name: SOURCE_NAME.to_string(),
        bytes: Arc::from(cache_svg(shape).into_bytes()),
    };
    let geometry = paths(shape);
    o.local_bounds = rect;
    o.frame = rect;
    o.source = source;
    o.geometry = Arc::new(geometry);
}

/// The page of the source of `shape` ([`cache_svg`]) in its local mm: its
/// box, and a line's as high as its stroke, since a line has no height.
pub fn page(shape: &BasicShape) -> Rect {
    let rect = shape_box(shape);
    if matches!(shape, BasicShape::Line { .. }) {
        rect.inflate(0.0, LINE_WIDTH_MM / 2.0)
    } else {
        rect
    }
}

/// The source bytes of a basic shape: its path on a page of its box. The
/// same shape gives the same bytes.
pub fn cache_svg(shape: &BasicShape) -> String {
    let rect = page(shape);
    let is_line = matches!(shape, BasicShape::Line { .. });
    let (x0, y0, w, h) = (
        num(rect.x0),
        num(rect.y0),
        num(rect.width()),
        num(rect.height()),
    );
    let paint = if is_line {
        format!(
            r##"fill="none" stroke="#000000" stroke-width="{}" stroke-linecap="round" stroke-linejoin="round""##,
            num(LINE_WIDTH_MM)
        )
    } else {
        r##"fill="#000000""##.to_string()
    };
    let mut svg = String::new();
    let _ = write!(
        svg,
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="{w}mm" height="{h}mm" viewBox="{x0} {y0} {w} {h}"><path {paint} d=""##
    );
    for (k, p) in paths(shape)
        .iter()
        .flat_map(|p| p.path.elements())
        .enumerate()
    {
        if k > 0 {
            svg.push(' ');
        }
        let pt = |p: &Point| format!("{} {}", num(p.x), num(p.y));
        let _ = match p {
            kurbo::PathEl::MoveTo(a) => write!(svg, "M {}", pt(a)),
            kurbo::PathEl::LineTo(a) => write!(svg, "L {}", pt(a)),
            kurbo::PathEl::QuadTo(a, b) => write!(svg, "Q {} {}", pt(a), pt(b)),
            kurbo::PathEl::CurveTo(a, b, c) => write!(svg, "C {} {} {}", pt(a), pt(b), pt(c)),
            kurbo::PathEl::ClosePath => write!(svg, "Z"),
        };
    }
    svg.push_str(r#""/></svg>"#);
    svg
}

/// A new basic shape of `shape` around `centre` (mat mm), turned by
/// `rotation_deg`. The caller sets its step. A line is cut as drawn, so its
/// cut settings are those of a centre line.
pub fn new_object(
    id: ObjectId,
    name: String,
    shape: BasicShape,
    centre: Point,
    rotation_deg: f64,
) -> Object {
    let cut = if matches!(shape, BasicShape::Line { .. }) {
        CutOptions {
            mode: CutMode::AllLines,
            strokes: StrokeMode::CentreLine,
            ..CutOptions::default()
        }
    } else {
        CutOptions::default()
    };
    let mut o = Object {
        id,
        name,
        source: Source::Svg {
            name: SOURCE_NAME.into(),
            bytes: Arc::from(Vec::new()),
        },
        transform: Transform {
            center_mm: centre,
            rotation_deg,
            ..Transform::default()
        },
        visible: true,
        step: StepId(1),
        projection: None,
        cut_enabled: true,
        cut_alone: false,
        cut,
        keep: KeepMode::Pieces,
        link: None,
        geometry: Arc::default(),
        local_bounds: Rect::ZERO,
        frame: Rect::ZERO,
        link_group: None,
        parent: None,
        test_pattern: None,
        offset: None,
        text: None,
        bridge: None,
        shapes: None,
        basic_shape: Some(shape),
        line_style: flatcraft_core::line_style::LineStyle::Cut,
        line_styles: Default::default(),
        handwriting: None,
    };
    build(&mut o);
    o
}

/// Scales the settings of the basic shape `o`: width by `fx`, height by
/// `fy`, a corner radius by the smaller of both (and at most the largest
/// the new shape takes), a line's length by `fx`.
/// The scale stays 1, so the size stays true millimetres; the geometry is
/// built again. A scale outside the limits is refused and changes nothing.
pub fn rescale(o: &mut Object, fx: f64, fy: f64) -> Result<(), String> {
    let Some(shape) = o.basic_shape.as_ref() else {
        debug_assert!(false, "object {} is not a basic shape", o.id.0);
        return Err(format!("{} is not a basic shape", o.id.0));
    };
    let mut next = shape.clone();
    let radius = fx.min(fy);
    match &mut next {
        BasicShape::Line { length_mm } => {
            if (fx - 1.0).abs() < 1e-9 && (fy - 1.0).abs() > 1e-9 {
                return Err(LINE_NO_HEIGHT.into());
            }
            *length_mm *= fx;
        }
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
        } => {
            *width_mm *= fx;
            *height_mm *= fy;
            *corner_radius_mm *= radius;
        }
        BasicShape::Ellipse {
            width_mm,
            height_mm,
        }
        | BasicShape::Star {
            width_mm,
            height_mm,
            ..
        }
        | BasicShape::Heart {
            width_mm,
            height_mm,
        } => {
            *width_mm *= fx;
            *height_mm *= fy;
        }
    }
    // The largest radius of a polygon does not shrink in step with its
    // shorter side, so a radius at the largest is cut down to the new one.
    let max = next.max_corner_radius();
    if let (
        BasicShape::Rectangle {
            corner_radius_mm, ..
        }
        | BasicShape::Polygon {
            corner_radius_mm, ..
        },
        Some(max),
    ) = (&mut next, max)
    {
        *corner_radius_mm = corner_radius_mm.min(max);
    }
    next.check()?;
    o.basic_shape = Some(next);
    o.transform.scale_x = 1.0;
    o.transform.scale_y = 1.0;
    build(o);
    Ok(())
}

/// "Rectangle 1", "Rectangle 2", ...: the first name of `kind` no object or
/// group has.
pub fn free_name(doc: &Document, kind: BasicKind) -> String {
    (1..)
        .map(|n| format!("{} {n}", kind.name()))
        .find(|name| {
            doc.objects.iter().all(|o| o.name != *name)
                && doc.groups.iter().all(|g| g.name != *name)
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bounds(paths: &[CutPath]) -> Rect {
        paths
            .iter()
            .map(|p| p.path.bounding_box())
            .reduce(|a, b| a.union(b))
            .unwrap()
    }

    fn near(a: Rect, b: (f64, f64, f64, f64)) -> bool {
        [(a.x0, b.0), (a.y0, b.1), (a.x1, b.2), (a.y1, b.3)]
            .iter()
            .all(|(x, y)| (x - y).abs() < 0.001)
    }

    #[test]
    fn every_kind_fills_its_box() {
        for kind in BasicKind::ALL {
            let shape = BasicShape::new(kind, 40.0, 30.0);
            let b = bounds(&paths(&shape));
            let want = if kind == BasicKind::Line {
                (-20.0, 0.0, 20.0, 0.0)
            } else {
                (-20.0, -15.0, 20.0, 15.0)
            };
            assert!(near(b, want), "{kind:?}: {b:?}");
        }
    }

    #[test]
    fn a_line_is_one_open_stroked_path() {
        let p = paths(&BasicShape::Line { length_mm: 40.0 });
        assert_eq!(p.len(), 1);
        assert_eq!(p[0].paint.fill, None);
        let s = p[0].paint.stroke.unwrap();
        assert_eq!(s.width_mm, 0.1);
        assert_eq!((s.join, s.cap), (Join::Round, Cap::Round));
        assert!(!p[0].path.elements().contains(&kurbo::PathEl::ClosePath));
        assert_eq!(p[0].path.elements().len(), 2);
    }

    #[test]
    fn a_rounded_rectangle_keeps_its_box() {
        let shape = BasicShape::Rectangle {
            width_mm: 40.0,
            height_mm: 30.0,
            corner_radius_mm: 5.0,
        };
        let b = bounds(&paths(&shape));
        assert_eq!(b, Rect::new(-20.0, -15.0, 20.0, 15.0));
    }

    #[test]
    fn a_rounded_polygon_stays_inside_its_box() {
        let shape = BasicShape::Polygon {
            width_mm: 40.0,
            height_mm: 40.0,
            sides: 6,
            corner_radius_mm: 3.0,
        };
        let b = bounds(&paths(&shape));
        assert!(
            b.x0 >= -20.0 && b.x1 <= 20.0 && b.y0 >= -20.0 && b.y1 <= 20.0,
            "{b:?}"
        );
        assert!(b.width() > 30.0);
    }

    #[test]
    fn cache_svg_is_stable() {
        let shape = BasicShape::new(BasicKind::Heart, 40.0, 30.0);
        assert_eq!(cache_svg(&shape), cache_svg(&shape));
        assert!(cache_svg(&shape).contains(r#"viewBox="-20 -15 40 30""#));
    }
}
