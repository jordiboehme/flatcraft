use flatcraft_core::basic_shape::*;
use flatcraft_core::document::{Document, JobSettings, Source};
use flatcraft_core::project::{self, Archive};

fn job() -> JobSettings {
    JobSettings::single("cameo2", "cardstock-light", "a4")
}

#[test]
fn ranges_are_refused_not_clamped() {
    let rect = |w, h, r| BasicShape::Rectangle {
        width_mm: w,
        height_mm: h,
        corner_radius_mm: r,
    };
    assert_eq!(rect(0.4, 10.0, 0.0).check(), Err(SIZE_RANGE.into()));
    assert_eq!(
        BasicShape::Line { length_mm: 3000.1 }.check(),
        Err(LENGTH_RANGE.into())
    );
    let poly = BasicShape::Polygon {
        width_mm: 20.0,
        height_mm: 20.0,
        sides: 13,
        corner_radius_mm: 0.0,
    };
    assert_eq!(poly.check(), Err(SIDES_RANGE.into()));
    let star = |points, depth| BasicShape::Star {
        width_mm: 20.0,
        height_mm: 20.0,
        points,
        depth,
    };
    assert_eq!(star(2, 0.5).check(), Err(POINTS_RANGE.into()));
    assert_eq!(star(5, 0.95).check(), Err(DEPTH_RANGE.into()));
    let radius = "The corner radius is 0 to 10 mm for this shape.";
    assert_eq!(rect(40.0, 20.0, 10.01).check(), Err(radius.into()));
    assert_eq!(rect(40.0, 20.0, -1.0).check(), Err(radius.into()));
    let nan = BasicShape::Ellipse {
        width_mm: f64::NAN,
        height_mm: 5.0,
    };
    assert_eq!(nan.check(), Err(NOT_A_NUMBER.into()));
    assert_eq!(rect(40.0, 20.0, 10.0).check(), Ok(()));
}

#[test]
fn the_radius_text_names_a_value_that_is_accepted() {
    assert_eq!(
        radius_range(15.4508),
        "The corner radius is 0 to 15.45 mm for this shape."
    );
}

#[test]
fn polygon_vertices_fill_the_box() {
    for n in 3..=12u8 {
        let v = polygon_vertices(n, 40.0, 30.0);
        assert_eq!(v.len(), usize::from(n));
        let min_x = v.iter().map(|p| p.x).fold(f64::MAX, f64::min);
        let max_x = v.iter().map(|p| p.x).fold(f64::MIN, f64::max);
        let min_y = v.iter().map(|p| p.y).fold(f64::MAX, f64::min);
        let max_y = v.iter().map(|p| p.y).fold(f64::MIN, f64::max);
        assert!((min_x + 20.0).abs() < 1e-9, "n {n}");
        assert!((max_x - 20.0).abs() < 1e-9, "n {n}");
        assert!((min_y + 15.0).abs() < 1e-9, "n {n}");
        assert!((max_y - 15.0).abs() < 1e-9, "n {n}");
        assert!(v[0].x.abs() < 1e-9 && (v[0].y + 15.0).abs() < 1e-9, "n {n}");
    }
}

#[test]
fn star_vertices_alternate() {
    let v = star_vertices(5, 0.5, 50.0, 50.0);
    assert_eq!(v.len(), 10);
    let min_x = v.iter().map(|p| p.x).fold(f64::MAX, f64::min);
    let max_x = v.iter().map(|p| p.x).fold(f64::MIN, f64::max);
    let min_y = v.iter().map(|p| p.y).fold(f64::MAX, f64::min);
    let max_y = v.iter().map(|p| p.y).fold(f64::MIN, f64::max);
    for (got, want) in [(min_x, -25.0), (max_x, 25.0), (min_y, -25.0), (max_y, 25.0)] {
        assert!((got - want).abs() < 1e-9, "{got} {want}");
    }
    let d = |i: usize| v[i % 10].to_vec2().hypot();
    for k in (1..10).step_by(2) {
        assert!(d(k) < d(k - 1) && d(k) < d(k + 1), "point {k}");
    }
}

#[test]
fn regular_aspects() {
    let hex = regular_aspect(BasicKind::Polygon, 6, 0.5);
    assert!((hex - 0.8660254).abs() < 1e-6, "{hex}");
    assert!((regular_aspect(BasicKind::Polygon, 4, 0.5) - 1.0).abs() < 1e-9);
    for kind in [BasicKind::Rectangle, BasicKind::Ellipse, BasicKind::Heart] {
        assert_eq!(regular_aspect(kind, 5, 0.5), 1.0);
    }
}

#[test]
fn a_polygon_radius_fits_its_edges() {
    let shape = |r| BasicShape::Polygon {
        width_mm: 50.0,
        height_mm: 50.0,
        sides: 3,
        corner_radius_mm: r,
    };
    let r = shape(0.0).max_corner_radius().unwrap();
    assert!(r > 0.0 && r < 25.0, "{r}");
    assert_eq!(shape(r).check(), Ok(()));
    assert!(shape(r + 0.01).check().is_err());

    let v = polygon_vertices(3, 50.0, 50.0);
    let edge = |i: usize| v[i].distance(v[(i + 1) % 3]);
    let shortest = (0..3).map(edge).fold(f64::MAX, f64::min);
    // The interior angle at the two bottom vertices of the stretched triangle.
    let a = (v[0] - v[1]).normalize();
    let b = (v[2] - v[1]).normalize();
    let theta = a.dot(b).acos();
    let tangent = r / (theta / 2.0).tan();
    assert!(
        (tangent - shortest / 2.0).abs() < 1e-9,
        "{tangent} {shortest}"
    );

    assert_eq!(
        BasicShape::new(BasicKind::Star, 5.0, 5.0).max_corner_radius(),
        None
    );
}

#[test]
fn kinds_and_new() {
    assert_eq!(BasicKind::ALL.len(), 6);
    for kind in BasicKind::ALL {
        let shape = BasicShape::new(kind, 40.0, 20.0);
        assert_eq!(shape.kind(), kind);
        assert_eq!(kind.name().to_lowercase(), kind.key());
        assert_eq!(shape.check(), Ok(()), "{kind:?}");
    }
    assert_eq!(
        BasicShape::new(BasicKind::Line, 40.0, 20.0).size(),
        (40.0, 0.0)
    );
}

#[test]
fn shapes_round_trip_and_skip_when_absent() {
    let mut doc = Document::new(job());
    let source = || Source::Svg {
        name: SOURCE_NAME.into(),
        bytes: b"<svg/>".to_vec().into(),
    };
    let a = doc.add("Star".into(), source(), Vec::new());
    let b = doc.add("Plain".into(), source(), Vec::new());
    let star = BasicShape::Star {
        width_mm: 30.0,
        height_mm: 30.0,
        points: 7,
        depth: 0.4,
    };
    doc.get_mut(a).unwrap().basic_shape = Some(star.clone());

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("shapes.flatcraft");
    project::save(&doc, &path).unwrap();

    let json = Archive::read(&path).unwrap().project;
    let objects = json["objects"].as_array().unwrap();
    assert_eq!(objects[0]["basic_shape"]["kind"], "star");
    assert_eq!(objects[0]["basic_shape"]["width_mm"], 30.0);
    assert!(objects[1].get("basic_shape").is_none(), "{json}");

    let loaded = project::load(&path).unwrap();
    assert_eq!(loaded.get(a).unwrap().basic_shape, Some(star));
    assert_eq!(loaded.get(b).unwrap().basic_shape, None);
}

#[test]
fn a_stars_depth_is_its_inner_radius_share() {
    // Four points on a square box are not stretched, so the distances are exact.
    for depth in [0.2, 0.5, 0.9] {
        let v = star_vertices(4, depth, 50.0, 50.0);
        let outer = v[0].to_vec2().hypot();
        let inner = v[1].to_vec2().hypot();
        assert!(
            (inner / outer - depth).abs() < 1e-9,
            "{depth}: {}",
            inner / outer
        );
    }
    assert!(regular_aspect(BasicKind::Star, 5, 0.2) > 0.0);
}
