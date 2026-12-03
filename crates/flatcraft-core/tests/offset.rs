use flatcraft_core::document::ObjectId;
use flatcraft_core::offset::*;

fn sample() -> Offset {
    Offset {
        sources: vec![OffsetSource {
            object: ObjectId(4),
        }],
        distance_mm: 3.0,
        side: Side::Both,
        corners: Corners::Sharp,
        fill_holes: true,
        cut_original: false,
        basis: Basis::default(),
    }
}

#[test]
fn an_offset_round_trips_without_its_basis() {
    let mut o = sample();
    o.basis = Basis(Some(Built {
        sources: vec![],
        facts: Facts {
            vanished: true,
            parts_lost: 2,
        },
        transform: Default::default(),
    }));
    let text = serde_json::to_string(&o).unwrap();
    assert!(
        !text.contains("basis")
            && text.contains("\"side\":\"both\"")
            && text.contains("\"corners\":\"sharp\""),
        "{text}"
    );
    let back: Offset = serde_json::from_str(&text).unwrap();
    assert_eq!(back, o, "the basis never counts in a comparison");
    assert!(back.basis.0.is_none());
}

#[test]
fn check_refuses_what_open_must_not_take() {
    assert!(sample().check().is_ok());
    for bad in [0.05, 40.5, f64::NAN] {
        let mut o = sample();
        o.distance_mm = bad;
        assert!(o.check().is_err(), "{bad}");
    }
    let mut o = sample();
    o.sources.push(o.sources[0]);
    assert!(o.check().is_err(), "a repeated source");
    o.sources.clear();
    assert!(o.check().is_err(), "no source");
}

#[test]
fn an_object_without_an_offset_writes_no_field() {
    let o = flatcraft_core::document::Object::shape_only(
        Default::default(),
        kurbo::Rect::ZERO,
        Default::default(),
        Default::default(),
    );
    assert!(!serde_json::to_string(&o).unwrap().contains("offset"));
}
