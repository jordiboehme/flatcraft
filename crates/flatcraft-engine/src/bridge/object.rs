//! The bridge object: its geometry is its centre line, unpainted, so it
//! cuts nothing of its own; its source is a cache SVG of its band.
//!
//! Its scale stays 1, so its width is true millimetres on the mat. A
//! scale of the bridge moves its points instead ([`rescale`]).

use std::fmt::Write as _;
use std::sync::Arc;

use flatcraft_core::bridge::{Bridge, NAME, SOURCE_NAME};
use flatcraft_core::document::{CutOptions, Document, KeepMode, Object, ObjectId, Source};
use flatcraft_core::geometry::{CutPath, Paint};
use flatcraft_core::transform::Transform;
use kurbo::{BezPath, Point, Rect};

use super::span;
use crate::offset::num;

/// Makes the geometry, box, frame and source of the bridge `o` from its
/// points and width: one unpainted open path through the points, and the
/// band's box as the frame. Calling it on an object that is not a bridge
/// is an internal error: a debug build stops on it, a release build
/// leaves the object as it is.
pub fn build(o: &mut Object) {
    let Some(b) = o.bridge.as_ref() else {
        debug_assert!(false, "object {} is not a bridge", o.id.0);
        return;
    };
    let mut path = BezPath::new();
    for (k, p) in b.points_mm.iter().enumerate() {
        let p = Point::new(p[0], p[1]);
        if k == 0 {
            path.move_to(p);
        } else {
            path.line_to(p);
        }
    }
    o.local_bounds = points_box(&b.points_mm).unwrap_or(Rect::ZERO);
    o.frame = span::band_box(&b.points_mm, b.width_mm).unwrap_or(Rect::ZERO);
    o.source = Source::Svg {
        name: SOURCE_NAME.to_string(),
        bytes: Arc::from(cache_svg(&b.points_mm, b.width_mm).into_bytes()),
    };
    o.geometry = Arc::new(vec![CutPath {
        path,
        color: None,
        label: None,
        paint: Paint {
            fill: None,
            stroke: None,
        },
    }]);
}

/// The box of `points`, `None` when there are none.
pub(crate) fn points_box(points: &[[f64; 2]]) -> Option<Rect> {
    points
        .iter()
        .map(|p| Rect::from_points((p[0], p[1]), (p[0], p[1])))
        .reduce(|a, b| a.union(b))
}

/// The source bytes of a bridge: its band as one filled path, on a page
/// that fits the band. The same bridge gives the same bytes.
pub fn cache_svg(points: &[[f64; 2]], width_mm: f64) -> String {
    let (x0, y0, w, h) = match span::band_box(points, width_mm) {
        Some(b) => (b.x0, b.y0, b.width(), b.height()),
        None => (0.0, 0.0, 1.0, 1.0),
    };
    let mut svg = String::new();
    let (x0, y0, w, h) = (num(x0), num(y0), num(w), num(h));
    let _ = write!(
        svg,
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="{w}mm" height="{h}mm" viewBox="{x0} {y0} {w} {h}"><path fill="#000000" d=""##
    );
    let mut first = true;
    for contour in span::band(points, width_mm) {
        for (k, p) in contour.iter().enumerate() {
            let op = match (k, first) {
                (0, true) => "M",
                (0, false) => " M",
                _ => " L",
            };
            first = false;
            let _ = write!(svg, "{op} {} {}", num(p[0]), num(p[1]));
        }
        svg.push_str(" Z");
    }
    svg.push_str(r#""/></svg>"#);
    svg
}

/// A new bridge through `points_mat` (mat mm), `width_mm` wide: its local
/// points are the mat points, and its transform puts their box centre
/// where it is, so the placement is the identity.
pub fn new_object(id: ObjectId, name: String, points_mat: &[[f64; 2]], width_mm: f64) -> Object {
    let centre = points_box(points_mat).map_or(Point::ORIGIN, |b| b.center());
    let mut o = Object {
        id,
        name,
        source: Source::Svg {
            name: SOURCE_NAME.into(),
            bytes: Arc::from(Vec::new()),
        },
        transform: Transform {
            center_mm: centre,
            ..Transform::default()
        },
        visible: true,
        step: flatcraft_core::document::StepId(1),
        projection: None,
        cut_enabled: true,
        cut_alone: false,
        cut: CutOptions::default(),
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
        bridge: Some(Bridge::new(points_mat.to_vec(), width_mm)),
        shapes: None,
        basic_shape: None,
        line_style: flatcraft_core::line_style::LineStyle::Cut,
        line_styles: Default::default(),
        handwriting: None,
    };
    build(&mut o);
    o
}

/// The points of the bridge `o` placed on the mat, mat mm. Empty for an
/// object that is not a bridge.
pub fn placed_points(o: &Object) -> Vec<[f64; 2]> {
    let Some(b) = &o.bridge else {
        return Vec::new();
    };
    let affine = o.transform.affine(o.local_bounds);
    b.points_mm
        .iter()
        .map(|p| {
            let q = affine * Point::new(p[0], p[1]);
            [q.x, q.y]
        })
        .collect()
}

/// Scales the points of the bridge `o` by `fx` across and `fy` down about
/// their box centre. The scale stays 1 and the width stays, so the band
/// keeps its true width; the geometry is built again.
pub fn rescale(o: &mut Object, fx: f64, fy: f64) {
    let Some(b) = o.bridge.as_mut() else {
        debug_assert!(false, "object {} is not a bridge", o.id.0);
        return;
    };
    let c = points_box(&b.points_mm).map_or(Point::ORIGIN, |r| r.center());
    for p in &mut b.points_mm {
        *p = [c.x + (p[0] - c.x) * fx, c.y + (p[1] - c.y) * fy];
    }
    o.transform.scale_x = 1.0;
    o.transform.scale_y = 1.0;
    build(o);
}

/// "Bridge 1", "Bridge 2", ...: the first name no object or group has.
pub fn free_name(doc: &Document) -> String {
    (1..)
        .map(|n| format!("{NAME} {n}"))
        .find(|name| {
            doc.objects.iter().all(|o| o.name != *name)
                && doc.groups.iter().all(|g| g.name != *name)
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use flatcraft_core::document::JobSettings;

    #[test]
    fn a_new_bridge_sits_where_its_points_are() {
        let pts = [[10.0, 20.0], [30.0, 20.0], [30.0, 40.0]];
        let o = new_object(ObjectId(7), "Bridge 1".into(), &pts, 2.0);
        let placed = placed_points(&o);
        for (a, b) in placed.iter().zip(&pts) {
            assert!((a[0] - b[0]).abs() < 1e-9 && (a[1] - b[1]).abs() < 1e-9);
        }
        assert_eq!(o.geometry.len(), 1);
        let p = &o.geometry[0];
        assert!(p.paint.fill.is_none() && p.paint.stroke.is_none());
        assert_eq!(o.local_bounds, Rect::new(10.0, 20.0, 30.0, 40.0));
        assert_eq!(o.frame, Rect::new(9.0, 19.0, 31.0, 41.0));
        let Source::Svg { name, bytes } = &o.source else {
            panic!("an SVG source");
        };
        assert_eq!(name, SOURCE_NAME);
        let svg = std::str::from_utf8(bytes).unwrap();
        assert!(svg.contains(r#"viewBox="9 19 22 22""#), "{svg}");
        assert!(svg.contains(" Z"), "{svg}");
    }

    #[test]
    fn rescale_moves_the_points_and_keeps_the_width() {
        let mut o = new_object(ObjectId(1), "b".into(), &[[0.0, 0.0], [10.0, 0.0]], 3.0);
        let before = placed_points(&o);
        rescale(&mut o, 2.0, 1.0);
        let after = placed_points(&o);
        assert_eq!(o.bridge.as_ref().unwrap().width_mm, 3.0);
        assert_eq!(o.transform.scale_x, 1.0);
        assert!((after[0][0] - (-5.0)).abs() < 1e-9 && (after[1][0] - 15.0).abs() < 1e-9);
        assert!((before[0][1] - after[0][1]).abs() < 1e-9);
    }

    #[test]
    fn free_names_skip_taken_ones() {
        let mut doc = Document::new(JobSettings::single("cameo2", "cardstock-light", "a4"));
        assert_eq!(free_name(&doc), "Bridge 1");
        let id = doc.take_id();
        let name = free_name(&doc);
        doc.objects
            .push(new_object(id, name, &[[0.0, 0.0], [5.0, 0.0]], 2.0));
        assert_eq!(free_name(&doc), "Bridge 2");
    }
}
