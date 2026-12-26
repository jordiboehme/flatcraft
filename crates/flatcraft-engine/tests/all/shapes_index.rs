//! Rings and shapes of a base geometry: nesting, numbering and the cache.

use crate::common;
use common::*;
use flatcraft_core::document::ObjectId;
use flatcraft_core::shapes::ShapeRef;
use flatcraft_engine::shapes::index::*;

fn index(
    s: &flatcraft_engine::session::Session,
    id: u64,
) -> std::sync::Arc<flatcraft_core::shapes::ShapeIndex> {
    index_of(&s.doc().document.get(ObjectId(id)).unwrap().geometry)
}

#[test]
fn the_donkey_has_a_body_with_two_holes_an_island_and_a_line() {
    let d = dirs();
    let mut s = session(&d);
    let id = import_svg(&mut s, "donkey", DONKEY);
    let ix = index(&s, id);
    assert_eq!(ix.rings.len(), 5);
    assert_eq!(ix.shapes.len(), 3);
    assert_eq!(
        ix.rings.iter().map(|r| r.depth).collect::<Vec<_>>(),
        [0, 1, 2, 1, 0]
    );
    assert_eq!(ix.shapes[0].holes, [1, 3]);
    assert_eq!(
        ix.rings[2].parent,
        Some(1),
        "the island's parent is the window hole"
    );
    assert_eq!(
        ix.descendants(0),
        [1, 2, 3],
        "the body holds both holes and the island"
    );
    assert_eq!(ix.holders(2), [0, 1]);
    assert!(
        ix.shapes[1].holes.is_empty(),
        "the island is a shape of its own"
    );
    assert!(
        !ix.rings[4].closed && !ix.rings[4].hole,
        "a line is never a hole"
    );
    assert_eq!(
        ix.ref_of(3),
        ShapeRef {
            shape: 1,
            hole: Some(2)
        },
        "the belly"
    );
    assert_eq!(
        ix.ring_of(ShapeRef {
            shape: 2,
            hole: None
        }),
        Some(2)
    );
    // SVG import reads its numbers as f32, a few 1e-6 mm off.
    let belly = &ix.rings[3].key;
    assert!((belly.centre_mm[0] - 40.0).abs() < 1e-4 && (belly.centre_mm[1] - 43.0).abs() < 1e-4);
    assert!((belly.measure - 120.0).abs() < 1e-4 && belly.hole);
    assert!(
        (ix.rings[4].key.measure - 15.0).abs() < 1e-4,
        "a line measures its length"
    );
}

#[test]
fn an_svg_o_and_a_same_way_ring_both_have_a_hole() {
    let d = dirs();
    let mut s = session(&d);
    for svg in [LETTER_O, SAME_WAY] {
        let id = import_svg(&mut s, "o", svg);
        let ix = index(&s, id);
        assert_eq!((ix.shapes.len(), ix.shapes[0].holes.len()), (1, 1), "{svg}");
    }
}

#[test]
fn the_same_base_gives_the_same_numbers_and_one_cached_index() {
    let d = dirs();
    let mut s = session(&d);
    let a = import_svg(&mut s, "a", DONKEY);
    let b = import_svg(&mut s, "b", DONKEY);
    let (ia, ib) = (index(&s, a), index(&s, b));
    let keys = |ix: &flatcraft_core::shapes::ShapeIndex| {
        ix.rings
            .iter()
            .map(|r| (r.key.hole, r.shape))
            .collect::<Vec<_>>()
    };
    assert_eq!(keys(&ia), keys(&ib));
    assert!(
        std::sync::Arc::ptr_eq(&ia, &index(&s, a)),
        "cached by the base Arc"
    );
}

#[test]
fn subpaths_split_after_a_close_without_a_move() {
    let p = kurbo::BezPath::from_svg("M0 0L10 0L10 10Z L5 20").unwrap();
    let parts = subpaths(&p);
    assert_eq!(
        parts.iter().map(|(_, c)| *c).collect::<Vec<_>>(),
        [true, false]
    );

    // Built by hand, the line after the close has no move of its own: it
    // starts at the closing point.
    let mut p = kurbo::BezPath::new();
    p.move_to((0.0, 0.0));
    p.line_to((10.0, 0.0));
    p.line_to((10.0, 10.0));
    p.close_path();
    p.line_to((5.0, 20.0));
    let parts = subpaths(&p);
    assert_eq!(
        parts.iter().map(|(_, c)| *c).collect::<Vec<_>>(),
        [true, false]
    );
    assert_eq!(
        parts[1].0.elements(),
        [
            kurbo::PathEl::MoveTo((0.0, 0.0).into()),
            kurbo::PathEl::LineTo((5.0, 20.0).into())
        ]
    );

    // A move with no segment is not a subpath.
    let p = kurbo::BezPath::from_svg("M0 0 M5 5L10 5").unwrap();
    let parts = subpaths(&p);
    assert_eq!(parts.iter().map(|(_, c)| *c).collect::<Vec<_>>(), [false]);
    assert_eq!(
        parts[0].0.elements()[0],
        kurbo::PathEl::MoveTo((5.0, 5.0).into())
    );
}

#[test]
fn a_flat_closed_ring_keeps_finite_keys() {
    let p = kurbo::BezPath::from_svg("M0 0L10 0Z").unwrap();
    let base = [flatcraft_core::geometry::CutPath {
        path: p,
        color: None,
        label: None,
        paint: Default::default(),
    }];
    let ix = compute(&base);
    let k = ix.rings[0].key;
    assert!(
        k.centre_mm
            .iter()
            .chain(&k.size_mm)
            .chain([&k.measure])
            .all(|v| v.is_finite())
    );
    assert!((k.centre_mm[0] - 5.0).abs() < 1e-9 && k.centre_mm[1].abs() < 1e-9);
}

/// Reads the rings of the dense trace, which stands in for the traced rocket (20 ms in
/// release); returns the number of shapes and the time.
fn read_dense_trace() -> (usize, std::time::Duration) {
    let d = dirs();
    let mut s = session(&d);
    let png = d.out.path().join("dense.png");
    std::fs::write(&png, flatcraft_engine::bench::dense_trace_png()).unwrap();
    run(&mut s, "object.import", serde_json::json!({ "path": png }));
    let g = s.doc().document.objects.last().unwrap().geometry.clone();
    let t = std::time::Instant::now();
    let ix = compute(&g);
    (ix.shapes.len(), t.elapsed())
}

#[test]
fn rings_of_a_dense_trace_are_read() {
    let (shapes, _) = read_dense_trace();
    assert!(shapes > 0);
}

#[test]
#[ignore = "speed test, run by hand: cargo test -p flatcraft-engine --test all shapes_index:: -- --ignored"]
fn rings_of_a_dense_trace_are_read_in_time() {
    let limit = if cfg!(debug_assertions) { 400 } else { 20 };
    let (shapes, took) = read_dense_trace();
    assert!(shapes > 0);
    assert!(took.as_millis() <= limit, "{took:?}");
}

fn closed(svg: &str) -> flatcraft_core::geometry::CutPath {
    flatcraft_core::geometry::CutPath {
        path: kurbo::BezPath::from_svg(svg).unwrap(),
        color: None,
        label: None,
        paint: Default::default(),
    }
}

#[test]
fn an_overlapping_outer_whose_first_point_is_inside_reads_as_a_hole() {
    // Two squares that overlap; the second starts inside the first. Only
    // the first point decides, so today the second is read as a hole of
    // the first.
    let base = [closed("M0 0H10V10H0Z"), closed("M5 5H15V15H5Z")];
    let ix = compute(&base);
    assert_eq!(
        ix.rings
            .iter()
            .map(|r| (r.depth, r.parent, r.hole))
            .collect::<Vec<_>>(),
        [(0, None, false), (1, Some(0), true)]
    );
    assert_eq!(ix.shapes.len(), 1);
    assert_eq!(ix.shapes[0].holes, [1]);
}

#[test]
fn rings_that_hold_each_others_first_point_have_depth_but_no_parent() {
    // Each square starts inside the other: both have depth 1, yet no holder
    // is shallower, so neither has a parent and both are outer rings.
    let base = [closed("M10 10H0V0H10Z"), closed("M5 5H15V15H5Z")];
    let ix = compute(&base);
    assert_eq!(
        ix.rings
            .iter()
            .map(|r| (r.depth, r.parent, r.hole))
            .collect::<Vec<_>>(),
        [(1, None, false), (1, None, false)]
    );
    assert_eq!(ix.shapes.len(), 2);
    assert!(ix.holders(0).is_empty() && ix.holders(1).is_empty());
    assert!(ix.descendants(0).is_empty() && ix.descendants(1).is_empty());
}

/// The crossing check after one ring of the dense trace moved: the end pass runs it
/// after every shape edit (16 ms in release). Returns the number of crossings named,
/// the number of rings and the time.
fn crossing_after_a_move() -> (usize, usize, std::time::Duration) {
    use flatcraft_core::shapes::ShapeEdit;
    use flatcraft_engine::shapes::apply::crossing;
    let d = dirs();
    let mut s = session(&d);
    let png = d.out.path().join("dense.png");
    std::fs::write(&png, flatcraft_engine::bench::dense_trace_png()).unwrap();
    run(&mut s, "object.import", serde_json::json!({ "path": png }));
    let g = s.doc().document.objects.last().unwrap().geometry.clone();
    let ix = compute(&g);
    let ring = ix.shapes[ix.shapes.len() / 2].outer;
    let edits = vec![ShapeEdit {
        ring: ix.rings[ring].key,
        affine: kurbo::Affine::translate((0.3, -0.2)).as_coeffs(),
        hidden: false,
    }];
    let t = std::time::Instant::now();
    let named = crossing(&ix, &edits);
    (named.len(), ix.rings.len(), t.elapsed())
}

#[test]
fn crossing_on_a_dense_trace_with_one_ring_moved_names_known_rings() {
    let (named, rings, _) = crossing_after_a_move();
    assert!(named <= rings);
}

#[test]
#[ignore = "speed test, run by hand: cargo test -p flatcraft-engine --test all shapes_index:: -- --ignored"]
fn crossing_on_a_dense_trace_with_one_ring_moved_is_quick() {
    let limit = if cfg!(debug_assertions) { 400 } else { 16 };
    let (named, rings, took) = crossing_after_a_move();
    assert!(named <= rings);
    assert!(took.as_millis() <= limit, "{took:?}");
}
