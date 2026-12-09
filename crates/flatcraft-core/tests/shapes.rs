use flatcraft_core::shapes::*;

fn key(x: f64) -> RingKey {
    RingKey {
        hole: true,
        closed: true,
        centre_mm: [x, 5.0],
        size_mm: [2.0, 2.0],
        measure: 4.0,
    }
}

fn sample() -> ShapeEdits {
    ShapeEdits {
        edits: vec![ShapeEdit {
            ring: key(3.0),
            affine: [1.0, 0.0, 0.0, 1.0, 0.0, -2.0],
            hidden: false,
        }],
        basis: Basis::default(),
    }
}

fn some_basis() -> Basis {
    Basis(Some(Built {
        base: Default::default(),
        index: Default::default(),
        edits: vec![],
        written: Default::default(),
        ring_map: Default::default(),
        hidden: Default::default(),
        crossing: vec![],
    }))
}

#[test]
fn edits_round_trip_without_their_basis() {
    let mut e = sample();
    e.basis = some_basis();
    let text = serde_json::to_string(&e).unwrap();
    assert!(
        !text.contains("basis") && !text.contains("hidden"),
        "{text}"
    );
    let back: ShapeEdits = serde_json::from_str(&text).unwrap();
    assert_eq!(back, e, "the basis never counts");
    assert!(back.basis.0.is_none());
}

#[test]
fn check_refuses_what_open_must_not_take() {
    assert!(sample().check().is_ok());
    let mut e = sample();
    e.edits[0].affine[4] = f64::NAN;
    assert!(e.check().is_err(), "not finite");
    let mut e = sample();
    e.edits[0].ring.measure = f64::INFINITY;
    assert!(e.check().is_err(), "a key that is not finite");
    let mut e = sample();
    e.edits[0].affine = [0.0, 0.0, 0.0, 0.0, 1.0, 1.0];
    assert!(e.check().is_err(), "flat");
    let mut e = sample();
    e.edits.push(e.edits[0].clone());
    assert!(e.check().is_err(), "two edits on one ring");
    let mut e = sample();
    e.edits[0].affine = IDENTITY;
    assert!(e.check().is_err(), "an identity edit that is shown");
    e.edits[0].hidden = true;
    assert!(e.check().is_ok(), "hidden only");
}

#[test]
fn identity_is_within_1e_9() {
    assert!(is_identity(&IDENTITY));
    assert!(is_identity(&[1.0 + 5e-10, 0.0, 0.0, 1.0, 0.0, 0.0]));
    assert!(!is_identity(&[1.0, 0.0, 0.0, 1.0, 0.0, 2e-9]));
}

#[test]
fn counts_and_the_kurbo_affine() {
    let mut e = sample();
    e.edits.push(ShapeEdit {
        ring: key(9.0),
        affine: IDENTITY,
        hidden: true,
    });
    e.edits.push(ShapeEdit {
        ring: key(20.0),
        affine: [2.0, 0.0, 0.0, 2.0, 0.0, 0.0],
        hidden: true,
    });
    e.edits.push(ShapeEdit {
        ring: key(30.0),
        affine: [1.0, 0.0, 0.0, 1.0, 4.0, 0.0],
        hidden: false,
    });
    assert_eq!(e.moved(), 2, "a hidden edit is not counted as moved");
    assert_eq!(e.hidden(), 2);
    assert_eq!(
        e.edits[0].affine(),
        kurbo::Affine::translate((0.0, -2.0)),
        "the six numbers are kurbo's coefficients"
    );
}

#[test]
fn a_broken_affine_reads_as_not_finite_and_check_refuses_it() {
    let text = r#"{"edits":[{"ring":{"hole":true,"closed":true,"centre_mm":[3.0,5.0],"size_mm":[2.0,2.0],"measure":4.0},"affine":[1,0,0,1,"NaN",-2]}]}"#;
    let e: ShapeEdits = serde_json::from_str(text).expect("a broken number does not fail the open");
    assert!(e.edits[0].affine[4].is_nan());
    assert_eq!(e.edits[0].affine[5], -2.0);
    assert!(e.check().is_err());
    for (bad, what) in [
        (r#"[1,0,0,1,"inf",0]"#, "inf"),
        (r#"[1,0,0,1,"-inf",0]"#, "-inf"),
        (r#"[1,0,0,1,null,0]"#, "null"),
        (r#"[1,0,0,1,"x",0]"#, "other text"),
        (r#"[1,0,0,1,{},0]"#, "an object"),
        (r#"[1,0,0,1]"#, "too short"),
        (r#""no""#, "not a list"),
    ] {
        let text = format!(
            r#"{{"ring":{{"hole":false,"closed":true,"centre_mm":[0,0],"size_mm":[1,1],"measure":1}},"affine":{bad}}}"#
        );
        let edit: ShapeEdit = serde_json::from_str(&text).unwrap_or_else(|e| panic!("{what}: {e}"));
        assert!(edit.affine.iter().any(|v| !v.is_finite()), "{what}");
    }
    let edit: ShapeEdit = serde_json::from_str(
        r#"{"ring":{"hole":false,"closed":true,"centre_mm":[0,0],"size_mm":[1,1],"measure":1},"affine":[1,0,0,1,"inf","-inf"]}"#,
    )
    .unwrap();
    assert_eq!(edit.affine[4], f64::INFINITY);
    assert_eq!(edit.affine[5], f64::NEG_INFINITY);
}

#[test]
fn a_missing_affine_or_a_damaged_key_reads_as_not_finite() {
    let ring = r#"{"hole":false,"closed":true,"centre_mm":[0,0],"size_mm":[1,1],"measure":1}"#;
    let edit: ShapeEdit = serde_json::from_str(&format!(r#"{{"ring":{ring},"hidden":true}}"#))
        .expect("a missing affine does not fail the open");
    assert!(edit.affine.iter().all(|v| v.is_nan()));
    for (bad, what) in [
        (
            r#"{"hole":false,"closed":true,"size_mm":[1,1],"measure":1}"#,
            "no centre",
        ),
        (
            r#"{"hole":false,"closed":true,"centre_mm":[0,null],"size_mm":[1,1],"measure":1}"#,
            "a null in the centre",
        ),
        (
            r#"{"hole":false,"closed":true,"centre_mm":[0,0],"size_mm":"x","measure":1}"#,
            "a size that is no list",
        ),
        (
            r#"{"hole":false,"closed":true,"centre_mm":[0,0],"size_mm":[1],"measure":1}"#,
            "a short size",
        ),
        (
            r#"{"hole":false,"closed":true,"centre_mm":[0,0],"size_mm":[1,1]}"#,
            "no measure",
        ),
        (
            r#"{"hole":false,"closed":true,"centre_mm":[0,0],"size_mm":[1,1],"measure":null}"#,
            "a null measure",
        ),
    ] {
        let text = format!(r#"{{"edits":[{{"ring":{bad},"affine":[1,0,0,1,2,0]}}]}}"#);
        let e: ShapeEdits =
            serde_json::from_str(&text).unwrap_or_else(|err| panic!("{what}: {err}"));
        assert!(e.check().is_err(), "{what}");
    }
}

/// An index by hand: shape 1 is an outer ring with a hole that holds an
/// island (shape 2), shape 3 an open line.
fn index() -> ShapeIndex {
    let ring = |hole: bool,
                closed: bool,
                depth: usize,
                parent: Option<usize>,
                shape: usize,
                r: kurbo::Rect| Ring {
        path: 0,
        sub: 0,
        closed,
        hole,
        depth,
        parent,
        shape,
        key: RingKey {
            hole,
            closed,
            centre_mm: [r.center().x, r.center().y],
            size_mm: [r.width(), r.height()],
            measure: r.area(),
        },
        flat: vec![],
        bounds: r,
    };
    ShapeIndex {
        rings: vec![
            ring(
                false,
                true,
                0,
                None,
                0,
                kurbo::Rect::new(0.0, 0.0, 50.0, 40.0),
            ),
            ring(
                true,
                true,
                1,
                Some(0),
                0,
                kurbo::Rect::new(10.0, 10.0, 30.0, 30.0),
            ),
            ring(
                false,
                true,
                2,
                Some(1),
                1,
                kurbo::Rect::new(15.0, 15.0, 20.0, 20.0),
            ),
            ring(
                false,
                false,
                0,
                None,
                2,
                kurbo::Rect::new(60.0, 5.0, 70.0, 5.0),
            ),
        ],
        shapes: vec![
            Shape {
                outer: 0,
                holes: vec![1],
            },
            Shape {
                outer: 2,
                holes: vec![],
            },
            Shape {
                outer: 3,
                holes: vec![],
            },
        ],
    }
}

#[test]
fn refs_are_one_based_and_find_their_rings() {
    let ix = index();
    let r = |shape, hole| ShapeRef { shape, hole };
    assert_eq!(ix.ring_of(r(1, None)), Some(0));
    assert_eq!(ix.ring_of(r(1, Some(1))), Some(1));
    assert_eq!(ix.ring_of(r(2, None)), Some(2));
    assert_eq!(ix.ring_of(r(3, None)), Some(3));
    assert_eq!(ix.ring_of(r(0, None)), None, "numbers start at 1");
    assert_eq!(ix.ring_of(r(4, None)), None);
    assert_eq!(ix.ring_of(r(1, Some(2))), None);
    assert_eq!(ix.ring_of(r(1, Some(0))), None);
    for ring in 0..ix.rings.len() {
        assert_eq!(ix.ring_of(ix.ref_of(ring)), Some(ring));
    }
    assert_eq!(ix.ref_of(1), r(1, Some(1)));
    assert_eq!(ix.ref_of(2), r(2, None));
}

#[test]
fn a_ref_writes_its_hole_only_when_it_has_one() {
    let outer = ShapeRef {
        shape: 3,
        hole: None,
    };
    assert_eq!(serde_json::to_string(&outer).unwrap(), r#"{"shape":3}"#);
    let hole: ShapeRef = serde_json::from_str(r#"{"shape":3,"hole":1}"#).unwrap();
    assert_eq!(
        hole,
        ShapeRef {
            shape: 3,
            hole: Some(1)
        }
    );
    assert_eq!(
        serde_json::from_str::<ShapeRef>(r#"{"shape":3}"#).unwrap(),
        outer
    );
}

#[test]
fn holders_and_descendants_follow_the_nesting() {
    let ix = index();
    assert_eq!(ix.holders(2), vec![0, 1], "outermost first");
    assert_eq!(ix.holders(1), vec![0]);
    assert!(ix.holders(0).is_empty());
    assert_eq!(ix.descendants(0), vec![1, 2]);
    assert_eq!(ix.descendants(1), vec![2]);
    assert!(ix.descendants(2).is_empty());
    assert!(ix.descendants(3).is_empty());
    assert_eq!(ix.bounds(), Some(kurbo::Rect::new(0.0, 0.0, 70.0, 40.0)));
    assert_eq!(ShapeIndex::default().bounds(), None);
}

#[test]
fn an_object_without_edits_writes_no_field_and_take_shared_brings_the_basis() {
    use flatcraft_core::document::Object;
    let mut a = Object::shape_only(
        Default::default(),
        kurbo::Rect::ZERO,
        Default::default(),
        Default::default(),
    );
    assert!(!serde_json::to_string(&a).unwrap().contains("shapes"));
    let mut from = a.clone();
    from.shapes = Some(sample());
    from.shapes.as_mut().unwrap().basis = some_basis();
    assert!(!a.shares_with(&from) && !a.shared_values_eq(&from));
    a.take_shared(&from);
    assert!(a.shares_with(&from) && a.shared_values_eq(&from));
    assert!(
        a.shapes.as_ref().unwrap().basis.0.is_some(),
        "the basis comes along"
    );
    assert!(
        serde_json::to_string(&a)
            .unwrap()
            .contains(r#""shapes":{"edits""#)
    );
}

#[test]
fn keep_usable_drops_what_cannot_be_read_and_counts_it() {
    let mut e = sample();
    assert_eq!(e.keep_usable(), 0);
    assert_eq!(e, sample());

    let mut e = sample();
    let mut nan = e.edits[0].clone();
    nan.ring = key(9.0);
    nan.affine[4] = f64::NAN;
    let mut flat = e.edits[0].clone();
    flat.ring = key(12.0);
    flat.affine = [0.0, 0.0, 0.0, 0.0, 1.0, 1.0];
    let mut second = e.edits[0].clone();
    second.affine[5] = -5.0;
    let mut same = e.edits[0].clone();
    same.ring = key(15.0);
    same.affine = IDENTITY;
    e.edits.extend([nan, flat, second, same]);
    assert_eq!(e.keep_usable(), 3, "not finite, flat and a second edit");
    assert_eq!(e, sample(), "the first edit of the ring stays");
    assert!(e.check().is_ok());
}

#[test]
fn same_values_takes_two_damaged_numbers_as_one() {
    let mut a = sample();
    a.edits[0].affine[4] = f64::NAN;
    a.edits[0].ring.measure = f64::NAN;
    assert_ne!(a, a.clone(), "NaN is never equal");
    assert!(a.same_values(&a.clone()));
    let mut b = a.clone();
    b.edits[0].affine[5] = 1.0;
    assert!(!a.same_values(&b));
    assert!(sample().same_values(&sample()));
    let mut c = sample();
    c.edits[0].hidden = true;
    assert!(!sample().same_values(&c));
}

#[test]
fn share_link_groups_gives_every_member_the_lead_s_edits_with_its_basis() {
    use flatcraft_core::document::{Document, GroupId, JobSettings, Source};
    let mut doc = Document::new(JobSettings::single("cameo2", "cardstock-light", "a4"));
    let source = Source::Svg {
        name: "a.svg".into(),
        bytes: b"<svg/>".to_vec().into(),
    };
    let ids: Vec<_> = (0..4)
        .map(|n| doc.add(format!("m{n}"), source.clone(), vec![]))
        .collect();
    for (n, &id) in ids.iter().enumerate() {
        let o = doc.get_mut(id).unwrap();
        o.link_group = Some(GroupId(1));
        // As a project loads them: equal values, each its own copy, no
        // basis. The lead alone has been built already.
        let mut e = sample();
        if n == 0 {
            e.basis = some_basis();
        }
        if n == 3 {
            e.edits[0].affine[5] = -7.0;
        }
        o.shapes = Some(e);
    }

    let unlinked = doc.share_link_groups();

    assert_eq!(unlinked, vec![ids[3]], "other edits leave the group");
    let last = doc.get(ids[3]).unwrap();
    assert!(last.link_group.is_none());
    assert_eq!(last.shapes.as_ref().unwrap().edits[0].affine[5], -7.0);
    for &id in &ids[..3] {
        let o = doc.get(id).unwrap();
        assert_eq!(o.link_group, Some(GroupId(1)));
        let e = o.shapes.as_ref().unwrap();
        assert_eq!(*e, sample(), "member {id:?}");
        assert!(e.basis.0.is_some(), "member {id:?} takes the lead's basis");
    }
}
