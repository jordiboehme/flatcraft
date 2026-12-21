use flatcraft_core::line_style::*;
use flatcraft_core::shapes::RingKey;
use serde_json::json;

fn key(x: f64) -> RingKey {
    RingKey {
        hole: false,
        closed: true,
        centre_mm: [x, 5.0],
        size_mm: [2.0, 2.0],
        measure: 4.0,
    }
}

fn all() -> [LineStyle; 5] {
    [
        LineStyle::Cut,
        LineStyle::fold(),
        LineStyle::tear_off(),
        LineStyle::dashed(),
        LineStyle::None,
    ]
}

#[test]
fn styles_round_trip() {
    for s in all() {
        let json = serde_json::to_string(&s).unwrap();
        assert_eq!(
            serde_json::from_str::<LineStyle>(&json).unwrap(),
            s,
            "{json}"
        );
    }
    assert_eq!(
        serde_json::to_value(LineStyle::tear_off()).unwrap(),
        json!({"kind":"tear_off","cut_mm":2.0,"gap_mm":0.5})
    );
    let keys: Vec<_> = all().iter().map(|s| (s.key(), s.name())).collect();
    assert_eq!(
        keys,
        [
            ("cut", "Solid"),
            ("fold", "Fold"),
            ("tear_off", "Tear-off"),
            ("dashed", "Dashed"),
            ("none", "None")
        ]
    );
    // An offset may be left out.
    let d: LineStyle =
        serde_json::from_value(json!({"kind":"dashed","pattern_mm":[3.0,2.0]})).unwrap();
    assert_eq!(d, LineStyle::dashed());

    let mut styles = LineStyles::default();
    styles.set(
        RingId::Ring(key(1.0)),
        Some(LineStyle::fold()),
        &LineStyle::Cut,
    );
    styles.set(RingId::Index(2), Some(LineStyle::None), &LineStyle::Cut);
    let json = serde_json::to_value(&styles).unwrap();
    assert_eq!(json[1], json!({"index": 2, "style": {"kind": "none"}}));
    assert!(json[0]["ring"].is_object(), "{json}");
    let back: LineStyles = serde_json::from_value(json).unwrap();
    assert_eq!(back, styles);
    assert_eq!(back.list, styles.list);
}

#[test]
fn cut_writes_no_keys() {
    use flatcraft_core::document::{Document, JobSettings};
    assert!(LineStyle::default().is_cut());
    assert!(LineStyles::default().is_empty());
    use flatcraft_core::document::Source;
    let mut doc = Document::new(JobSettings::single("p", "m", "d"));
    doc.add(
        "Box".into(),
        Source::Svg {
            name: "box.svg".into(),
            bytes: b"<svg/>".to_vec().into(),
        },
        vec![],
    );
    let json = serde_json::to_string(&doc).unwrap();
    assert!(json.contains("\"Box\""), "{json}");
    assert!(!json.contains("line_style"), "{json}");
}

#[test]
fn ranges_are_refused() {
    let fold = |c: f64, g: f64| LineStyle::Fold {
        cut_mm: c,
        gap_mm: g,
    };
    assert_eq!(fold(0.05, 2.0).check().unwrap_err(), LENGTH_RANGE);
    assert_eq!(fold(1.0, 100.5).check().unwrap_err(), LENGTH_RANGE);
    assert!(fold(0.1, 100.0).check().is_ok());
    let dashed = |p: Vec<f64>| LineStyle::Dashed {
        pattern_mm: p,
        offset_mm: 0.0,
    };
    assert_eq!(dashed(vec![3.0]).check().unwrap_err(), PATTERN_RANGE);
    assert_eq!(dashed(vec![1.0; 18]).check().unwrap_err(), PATTERN_RANGE);
    assert_eq!(dashed(vec![1.0; 3]).check().unwrap_err(), PATTERN_RANGE);
    assert!(dashed(vec![1.0; 16]).check().is_ok());
    assert_eq!(dashed(vec![3.0, 0.0]).check().unwrap_err(), LENGTH_RANGE);
    assert_eq!(fold(f64::NAN, 1.0).check().unwrap_err(), NOT_A_NUMBER);
    assert_eq!(
        dashed(vec![3.0, f64::INFINITY]).check().unwrap_err(),
        NOT_A_NUMBER
    );
    let off = LineStyle::Dashed {
        pattern_mm: vec![3.0, 2.0],
        offset_mm: f64::NAN,
    };
    assert_eq!(off.check().unwrap_err(), NOT_A_NUMBER);
    assert!(
        LineStyle::Dashed {
            pattern_mm: vec![3.0, 2.0],
            offset_mm: -400.0
        }
        .check()
        .is_ok()
    );
}

#[test]
fn shortest_cut() {
    assert_eq!(LineStyle::Cut.shortest_cut_mm(), None);
    assert_eq!(LineStyle::None.shortest_cut_mm(), None);
    assert_eq!(LineStyle::fold().shortest_cut_mm(), Some(1.0));
    let d = LineStyle::Dashed {
        pattern_mm: vec![3.0, 0.2, 1.5, 9.0],
        offset_mm: 0.0,
    };
    assert_eq!(d.shortest_cut_mm(), Some(1.5));
}

#[test]
fn an_exception_equal_to_the_object_style_is_not_kept() {
    let mut s = LineStyles::default();
    let at = RingId::Index(0);
    s.set(at, Some(LineStyle::fold()), &LineStyle::Cut);
    assert_eq!(s.get(&at), Some(&LineStyle::fold()));
    s.set(at, Some(LineStyle::Cut), &LineStyle::Cut);
    assert!(s.is_empty());
    s.set(at, Some(LineStyle::fold()), &LineStyle::Cut);
    s.set(RingId::Index(1), Some(LineStyle::None), &LineStyle::Cut);
    s.drop_equal_to(&LineStyle::fold());
    assert_eq!(s.list.len(), 1);
    s.set(RingId::Index(1), None, &LineStyle::Cut);
    assert!(s.is_empty());
}

#[test]
fn one_exception_per_ring() {
    let mut s = LineStyles::default();
    let at = RingId::Ring(key(1.0));
    s.set(at, Some(LineStyle::fold()), &LineStyle::Cut);
    s.set(at, Some(LineStyle::None), &LineStyle::Cut);
    s.set(
        RingId::Ring(key(2.0)),
        Some(LineStyle::dashed()),
        &LineStyle::Cut,
    );
    assert_eq!(s.list.len(), 2);
    assert_eq!(s.get(&at), Some(&LineStyle::None));
}
