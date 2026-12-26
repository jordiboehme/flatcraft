//! Placing each ring by the edits of its shape, its holes and its own.

use crate::common;
use std::sync::Arc;

use common::*;
use flatcraft_core::document::ObjectId;
use flatcraft_core::geometry::CutPath;
use flatcraft_core::shapes::{IDENTITY, ShapeEdit, ShapeIndex};
use flatcraft_engine::shapes::apply::*;
use flatcraft_engine::shapes::index::{compute, index_of, subpaths};
use kurbo::{Affine, PathEl, Point};

/// The donkey's base geometry and its index. Rings: 0 body, 1 window hole,
/// 2 island in the window, 3 belly hole, 4 line; one path each.
fn donkey() -> (Arc<Vec<CutPath>>, Arc<ShapeIndex>) {
    let d = dirs();
    let mut s = session(&d);
    let id = import_svg(&mut s, "donkey", DONKEY);
    let base = s.doc().document.get(ObjectId(id)).unwrap().geometry.clone();
    let ix = index_of(&base);
    (base, ix)
}

fn moved(ix: &ShapeIndex, ring: usize, x: f64, y: f64) -> ShapeEdit {
    ShapeEdit {
        ring: ix.rings[ring].key,
        affine: Affine::translate((x, y)).as_coeffs(),
        hidden: false,
    }
}

fn hidden(ix: &ShapeIndex, ring: usize) -> ShapeEdit {
    ShapeEdit {
        ring: ix.rings[ring].key,
        affine: IDENTITY,
        hidden: true,
    }
}

fn assert_affine(a: Affine, b: Affine) {
    let (a, b) = (a.as_coeffs(), b.as_coeffs());
    assert!(
        a.iter().zip(b).all(|(x, y)| (x - y).abs() <= 1e-12),
        "{a:?} != {b:?}"
    );
}

fn assert_point(a: Point, b: Point) {
    assert!(a.distance(b) <= 1e-12, "{a:?} != {b:?}");
}

/// Every point of every element, in order.
fn points(p: &kurbo::BezPath) -> Vec<Point> {
    p.elements()
        .iter()
        .flat_map(|el| match *el {
            PathEl::MoveTo(a) | PathEl::LineTo(a) => vec![a],
            PathEl::QuadTo(a, b) => vec![a, b],
            PathEl::CurveTo(a, b, c) => vec![a, b, c],
            PathEl::ClosePath => vec![],
        })
        .collect()
}

#[test]
fn ring_edits_look_up_what_each_ring_would_find() {
    let (_, ix) = donkey();
    let turn = ShapeEdit {
        ring: ix.rings[0].key,
        affine: Affine::rotate(0.5).as_coeffs(),
        hidden: false,
    };
    for edits in [
        vec![],
        vec![moved(&ix, 3, 0.0, -2.0), turn.clone()],
        vec![
            moved(&ix, 2, 1.0, 0.0),
            hidden(&ix, 1),
            moved(&ix, 1, 0.0, 1.0),
        ],
        vec![hidden(&ix, 0), hidden(&ix, 3), moved(&ix, 4, 1.0, 1.0)],
    ] {
        let looked = RingEdits::new(&ix, &edits);
        for r in 0..ix.rings.len() {
            assert_eq!(looked.own(r), edit_of(&ix, &edits, r), "ring {r}");
            assert_affine(looked.placed(r), placed_affine(&ix, &edits, r));
            assert_eq!(looked.hidden(r), is_hidden(&ix, &edits, r), "ring {r}");
        }
        assert_eq!(looked.hidden_count(&ix), hidden_count(&ix, &edits));
    }
}

#[test]
fn a_hole_edit_follows_a_later_shape_edit() {
    let (_, ix) = donkey();
    let edits = [moved(&ix, 3, 0.0, -2.0), moved(&ix, 0, 10.0, 0.0)];
    assert_affine(
        placed_affine(&ix, &edits, 0),
        Affine::translate((10.0, 0.0)),
    );
    assert_affine(
        placed_affine(&ix, &edits, 3),
        Affine::translate((10.0, -2.0)),
    );
    assert_affine(
        placed_affine(&ix, &edits, 1),
        Affine::translate((10.0, 0.0)),
    );
    assert_affine(placed_affine(&ix, &edits, 4), Affine::IDENTITY);
    assert_eq!(edit_of(&ix, &edits, 3), Some(&edits[0]));
    assert_eq!(edit_of(&ix, &edits, 1), None);
}

#[test]
fn an_island_follows_its_hole_and_its_shape() {
    let (_, ix) = donkey();
    let mut edits = vec![moved(&ix, 1, 0.0, 1.0), moved(&ix, 0, 10.0, 0.0)];
    assert_affine(
        placed_affine(&ix, &edits, 2),
        Affine::translate((10.0, 1.0)),
    );

    edits.push(moved(&ix, 2, 2.0, 0.0));
    assert_affine(
        placed_affine(&ix, &edits, 2),
        Affine::translate((12.0, 1.0)),
    );
    assert_affine(
        placed_affine(&ix, &edits, 1),
        Affine::translate((10.0, 1.0)),
    );
}

#[test]
fn a_holder_turn_is_applied_after_the_own_edit() {
    let (_, ix) = donkey();
    let turn = Affine::rotate(0.5);
    let edits = [
        ShapeEdit {
            ring: ix.rings[0].key,
            affine: turn.as_coeffs(),
            hidden: false,
        },
        moved(&ix, 3, 1.0, 0.0),
    ];
    assert_affine(
        placed_affine(&ix, &edits, 3),
        turn * Affine::translate((1.0, 0.0)),
    );
}

#[test]
fn hidden_outer_drops_its_holes_and_hidden_hole_is_filled() {
    let (base, ix) = donkey();

    let edits = [hidden(&ix, 0)];
    assert!((0..4).all(|r| is_hidden(&ix, &edits, r)));
    assert!(!is_hidden(&ix, &edits, 4));
    let a = apply(&base, &ix, &edits);
    assert_eq!(a.paths, [base[4].clone()], "only the line is written");
    assert_eq!(a.ring_map, [vec![4]]);
    assert_eq!(
        a.hidden.iter().map(|c| c.path.clone()).collect::<Vec<_>>(),
        base[..4].iter().map(|c| c.path.clone()).collect::<Vec<_>>(),
        "the body, both holes and the island are hidden in place"
    );
    assert!(a.crossing.is_empty());

    let edits = [hidden(&ix, 3)];
    let a = apply(&base, &ix, &edits);
    assert_eq!(a.ring_map, [vec![0], vec![1], vec![2], vec![4]]);
    assert_eq!(a.paths[0], base[0], "the body keeps its outer ring");
    assert_eq!(a.hidden, [base[3].clone()]);

    let edits = [hidden(&ix, 1)];
    assert!(is_hidden(&ix, &edits, 2), "the island goes with its hole");
    let a = apply(&base, &ix, &edits);
    assert_eq!(a.ring_map, [vec![0], vec![3], vec![4]]);
    assert_eq!(a.hidden, [base[1].clone(), base[2].clone()]);
}

#[test]
fn hidden_rings_are_placed_like_shown_ones() {
    let (base, ix) = donkey();
    let edits = [moved(&ix, 0, 10.0, 0.0), hidden(&ix, 1)];
    let a = apply(&base, &ix, &edits);
    let shift = Affine::translate((10.0, 0.0));
    assert_eq!(a.hidden.len(), 2);
    for (h, b) in a.hidden.iter().zip(&base[1..3]) {
        assert_eq!(
            (&h.color, &h.label, &h.paint),
            (&b.color, &b.label, &b.paint)
        );
        for (p, q) in points(&h.path).into_iter().zip(points(&b.path)) {
            assert_point(p, shift * q);
        }
    }
}

#[test]
fn one_path_with_two_rings_keeps_the_shown_one() {
    let p = kurbo::BezPath::from_svg("M0 0H20V20H0Z M5 5V15H15V5Z").unwrap();
    let base = vec![CutPath {
        path: p,
        color: Some([1, 2, 3]),
        label: Some("o".into()),
        paint: Default::default(),
    }];
    let ix = compute(&base);
    let a = apply(&base, &ix, &[moved(&ix, 1, 1.0, 0.0)]);
    assert_eq!(a.ring_map, [vec![0, 1]]);
    assert_eq!(
        (&a.paths[0].color, &a.paths[0].label),
        (&base[0].color, &base[0].label)
    );
    let parts = subpaths(&a.paths[0].path);
    assert_eq!(parts.len(), 2);
    assert_point(
        parts[1].0.elements()[0].end_point().unwrap(),
        Point::new(6.0, 5.0),
    );

    let a = apply(&base, &ix, &[hidden(&ix, 1)]);
    assert_eq!(a.ring_map, [vec![0]]);
    assert_eq!(subpaths(&a.paths[0].path).len(), 1);

    let a = apply(&base, &ix, &[hidden(&ix, 0)]);
    assert!(a.paths.is_empty(), "a path left with no subpath is dropped");
    assert!(a.ring_map.is_empty());
    assert_eq!(a.hidden.len(), 2);
}

#[test]
fn the_curves_are_moved_not_flattened() {
    let p = kurbo::BezPath::from_svg("M0 0C10 0 20 10 20 20L0 20Z").unwrap();
    let base = vec![CutPath {
        path: p,
        color: None,
        label: None,
        paint: Default::default(),
    }];
    let ix = compute(&base);
    let a = apply(&base, &ix, &[moved(&ix, 0, 3.0, 4.0)]);
    let (written, original) = (&a.paths[0].path, &base[0].path);
    assert_eq!(written.elements().len(), original.elements().len());
    assert!(matches!(written.elements()[1], PathEl::CurveTo(..)));
    let shift = Affine::translate((3.0, 4.0));
    for (p, q) in points(written).into_iter().zip(points(original)) {
        assert_point(p, shift * q);
    }
}

#[test]
fn no_edits_writes_the_base_rings_unchanged() {
    let (base, ix) = donkey();
    let a = apply(&base, &ix, &[]);
    assert_eq!(a.paths, *base);
    assert_eq!(a.ring_map, (0..5).map(|r| vec![r]).collect::<Vec<_>>());
    assert!(a.hidden.is_empty() && a.crossing.is_empty());
}

#[test]
fn identity_edits_disappear() {
    let (_, ix) = donkey();
    let identity_shown = ShapeEdit {
        ring: ix.rings[1].key,
        affine: IDENTITY,
        hidden: false,
    };
    let edits = vec![moved(&ix, 0, 1.0, 0.0), identity_shown, hidden(&ix, 2)];
    assert_eq!(
        identity_free(edits.clone()),
        [edits[0].clone(), edits[2].clone()]
    );
}

#[test]
fn a_ring_follows_its_parent_chain_not_its_depth() {
    let square = |svg: &str| CutPath {
        path: kurbo::BezPath::from_svg(svg).unwrap(),
        color: None,
        label: None,
        paint: Default::default(),
    };
    // Each square starts inside the other: depth 1 each, no parent.
    let ix = compute(&[square("M10 10H0V0H10Z"), square("M5 5H15V15H5Z")]);
    let edits = [moved(&ix, 0, 1.0, 0.0), hidden(&ix, 0)];
    assert_affine(placed_affine(&ix, &edits[..1], 1), Affine::IDENTITY);
    assert!(!is_hidden(&ix, &edits[1..], 1));

    // The second starts inside the first only: it is the first one's hole
    // and moves with it.
    let ix = compute(&[square("M0 0H10V10H0Z"), square("M5 5H15V15H5Z")]);
    let edits = [moved(&ix, 0, 1.0, 0.0)];
    assert_affine(placed_affine(&ix, &edits, 1), Affine::translate((1.0, 0.0)));
}
