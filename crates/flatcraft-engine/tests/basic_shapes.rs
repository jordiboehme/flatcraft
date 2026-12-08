use flatcraft_core::basic_shape::{BasicKind, BasicShape, SIZE_RANGE};
use flatcraft_core::document::{Document, JobSettings, ObjectId};
use flatcraft_engine::basic_shape::{LINE_NO_HEIGHT, free_name, new_object, rescale};
use kurbo::Point;

fn rect(w: f64, h: f64, r: f64) -> flatcraft_core::document::Object {
    new_object(
        ObjectId(1),
        "Rectangle 1".into(),
        BasicShape::Rectangle {
            width_mm: w,
            height_mm: h,
            corner_radius_mm: r,
        },
        Point::new(50.0, 50.0),
        0.0,
    )
}

#[test]
fn rescale_changes_the_settings() {
    let mut o = rect(40.0, 20.0, 4.0);
    rescale(&mut o, 2.0, 0.5).unwrap();
    assert_eq!(
        o.basic_shape,
        Some(BasicShape::Rectangle {
            width_mm: 80.0,
            height_mm: 10.0,
            corner_radius_mm: 2.0
        })
    );
    assert_eq!((o.transform.scale_x, o.transform.scale_y), (1.0, 1.0));
    assert_eq!(o.frame, kurbo::Rect::new(-40.0, -5.0, 40.0, 5.0));
}

#[test]
fn a_squash_scales_the_radius_down() {
    let mut o = rect(40.0, 40.0, 20.0);
    rescale(&mut o, 1.0, 0.25).unwrap();
    assert_eq!(
        o.basic_shape,
        Some(BasicShape::Rectangle {
            width_mm: 40.0,
            height_mm: 10.0,
            corner_radius_mm: 5.0
        })
    );
}

#[test]
fn a_line_refuses_a_height_only_scale() {
    let mut o = new_object(
        ObjectId(2),
        "Line 1".into(),
        BasicShape::Line { length_mm: 30.0 },
        Point::ORIGIN,
        0.0,
    );
    assert_eq!(rescale(&mut o, 1.0, 2.0), Err(LINE_NO_HEIGHT.to_string()));
    rescale(&mut o, 2.0, 1.0).unwrap();
    assert_eq!(o.basic_shape, Some(BasicShape::Line { length_mm: 60.0 }));
}

#[test]
fn rescale_below_the_range_is_refused() {
    let mut o = rect(1.0, 1.0, 0.0);
    let before = o.clone();
    assert_eq!(rescale(&mut o, 0.4, 0.4), Err(SIZE_RANGE.to_string()));
    assert_eq!(o.basic_shape, before.basic_shape);
    assert_eq!(o.geometry, before.geometry);
    assert_eq!(o.frame, before.frame);
}

#[test]
fn free_names_count_up() {
    let mut doc = Document::new(JobSettings::single("cameo2", "cardstock", "a4"));
    assert_eq!(free_name(&doc, BasicKind::Rectangle), "Rectangle 1");
    let id = doc.take_id();
    let name = free_name(&doc, BasicKind::Rectangle);
    doc.objects.push(new_object(
        id,
        name,
        BasicShape::new(BasicKind::Rectangle, 10.0, 10.0),
        Point::ORIGIN,
        0.0,
    ));
    assert_eq!(free_name(&doc, BasicKind::Rectangle), "Rectangle 2");
    assert_eq!(free_name(&doc, BasicKind::Star), "Star 1");
}
