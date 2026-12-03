//! Finding shape edits again on a new base after a retrace, reload or open.

use flatcraft_core::geometry::CutPath;
use flatcraft_core::shapes::{IDENTITY, RingKey, ShapeEdit, ShapeIndex};
use flatcraft_engine::shapes::index::compute;
use flatcraft_engine::shapes::matching::*;
use kurbo::{Affine, BezPath, Circle, Shape};

fn cut(svg: &str) -> CutPath {
    CutPath {
        path: kurbo::BezPath::from_svg(svg).unwrap(),
        color: None,
        label: None,
        paint: Default::default(),
    }
}

fn circle(x: f64, y: f64, r: f64) -> CutPath {
    CutPath {
        path: BezPath::from_iter(Circle::new((x, y), r).path_elements(0.001)),
        color: None,
        label: None,
        paint: Default::default(),
    }
}

fn index(paths: &[&str]) -> ShapeIndex {
    compute(&paths.iter().map(|p| cut(p)).collect::<Vec<_>>())
}

const BODY: &str = "M0 0H80V50H0Z";
const WINDOW: &str = "M5 5H25V25H5Z";
const ISLAND: &str = "M10 10H20V20H10Z";
const BELLY: &str = "M30 40H50V46H30Z";
const LINE: &str = "M60 10L75 10";

/// The donkey drawn by hand: 0 body, 1 window hole, 2 island in the
/// window, 3 belly hole, 4 line.
fn donkey() -> ShapeIndex {
    index(&[BODY, WINDOW, ISLAND, BELLY, LINE])
}

fn edit(key: RingKey, dx: f64) -> ShapeEdit {
    ShapeEdit {
        ring: key,
        affine: Affine::translate((dx, 0.0)).as_coeffs(),
        hidden: false,
    }
}

fn hide(key: RingKey) -> ShapeEdit {
    ShapeEdit {
        ring: key,
        affine: IDENTITY,
        hidden: true,
    }
}

fn shifted(mut key: RingKey, dx: f64) -> RingKey {
    key.centre_mm[0] += dx;
    key
}

#[test]
fn the_same_base_keeps_every_edit_on_its_ring() {
    let old = donkey();
    let edits = vec![
        edit(old.rings[0].key, 3.0),
        hide(old.rings[3].key),
        edit(old.rings[4].key, -1.0),
    ];
    let m = rematch(&edits, &donkey());
    assert_eq!((m.reset, m.kept), (0, 3));
    assert_eq!(m.edits, edits);
}

#[test]
fn a_small_change_keeps_the_edit_and_takes_the_new_key() {
    let old = donkey();
    let edits = vec![edit(old.rings[3].key, 2.0)];
    // 0.3 mm wider to the right and 0.2 mm lower.
    let new = index(&[BODY, WINDOW, ISLAND, "M30 40.2H50.3V46.2H30Z", LINE]);
    assert_ne!(new.rings[3].key, old.rings[3].key);
    let m = rematch(&edits, &new);
    assert_eq!((m.reset, m.kept), (0, 1));
    assert_eq!(m.edits[0].ring, new.rings[3].key);
    assert_eq!(m.edits[0].affine, edits[0].affine);
    assert_eq!(find_ring(&old.rings[3].key, &new), Some(3));
}

#[test]
fn a_removed_or_split_shape_resets_only_its_edit() {
    let old = donkey();
    let edits = vec![edit(old.rings[3].key, 1.0), hide(old.rings[1].key)];
    let new = index(&[
        BODY,
        WINDOW,
        ISLAND,
        "M30 40H39.9V46H30Z",
        "M40.1 40H50V46H40.1Z",
        LINE,
    ]);
    let m = rematch(&edits, &new);
    assert_eq!((m.reset, m.kept), (1, 1));
    assert_eq!(m.edits, vec![hide(new.rings[1].key)]);
    assert_eq!(find_ring(&old.rings[3].key, &new), None);

    let gone = index(&[BODY, WINDOW, ISLAND, LINE]);
    let m = rematch(&edits, &gone);
    assert_eq!((m.reset, m.kept), (1, 1));
    assert_eq!(m.edits, vec![hide(gone.rings[1].key)]);
}

#[test]
fn two_edits_never_take_one_ring() {
    let ix = donkey();
    let key = ix.rings[3].key;
    // The nearer key keeps the ring, whatever the order of the edits.
    let edits = vec![edit(shifted(key, 0.2), 1.0), edit(shifted(key, 0.1), 2.0)];
    let m = rematch(&edits, &ix);
    assert_eq!((m.reset, m.kept), (1, 1));
    assert_eq!(m.edits, vec![edit(key, 2.0)]);

    // At the same distance the first edit keeps it.
    let edits = vec![edit(shifted(key, -0.1), 1.0), edit(shifted(key, 0.1), 2.0)];
    let m = rematch(&edits, &ix);
    assert_eq!((m.reset, m.kept), (1, 1));
    assert_eq!(m.edits, vec![edit(key, 1.0)]);
    let swapped = vec![edits[1].clone(), edits[0].clone()];
    assert_eq!(rematch(&swapped, &ix).edits, vec![edit(key, 2.0)]);
}

#[test]
fn kind_must_agree() {
    let ix = donkey();
    let far = 1e9;
    for ring in &ix.rings {
        assert_eq!(candidate(&ring.key, ring, far), Some(0.0));
        let mut other_kind = ring.key;
        other_kind.hole = !other_kind.hole;
        assert_eq!(candidate(&other_kind, ring, far), None);
        let mut other_closed = ring.key;
        other_closed.closed = !other_closed.closed;
        assert_eq!(candidate(&other_closed, ring, far), None);
    }
    // The outer body never takes the window hole's edit, even by rematch.
    let mut outer = ix.rings[1].key;
    outer.hole = false;
    let m = rematch(&[hide(outer)], &ix);
    assert_eq!((m.reset, m.kept), (1, 0));
}

#[test]
fn limits_are_the_named_constants() {
    const SQUARE: &str = "M0 0H10V10H0Z";
    let old = index(&[SQUARE]);
    let edits = [hide(old.rings[0].key)];
    assert_eq!(place_limit(&old), MATCH_PLACE_MIN_MM);
    assert_eq!(place_limit(&ShapeIndex::default()), MATCH_PLACE_MIN_MM);

    let moved = |dx: f64| {
        let p = format!("M{dx} 0H{}V10H{dx}Z", 10.0 + dx);
        rematch(&edits, &index(&[&p]))
    };
    assert_eq!(moved(MATCH_PLACE_MIN_MM + 0.01).reset, 1);
    assert_eq!(moved(MATCH_PLACE_MIN_MM - 0.01).kept, 1);

    // A large design: the place limit is a fraction of the new box.
    let big = index(&["M0 0H300V400H0Z"]);
    assert!((place_limit(&big) - MATCH_PLACE_FRACTION * 500.0).abs() < 1e-9);

    // The measure alone, on a ring large enough that the fraction is above
    // the edge-shift floor: 6 % larger resets, 4 % keeps.
    let large = index(&["M0 0H100V100H0Z"]);
    let ring = &large.rings[0];
    let mut key = ring.key;
    key.measure = ring.key.measure / 1.06;
    assert_eq!(candidate(&key, ring, MATCH_PLACE_MIN_MM), None);
    key.measure = ring.key.measure / 1.04;
    assert_eq!(candidate(&key, ring, MATCH_PLACE_MIN_MM), Some(0.0));
    let ring = &old.rings[0];

    // The box sides: a fraction of the key's side on a large ring (here
    // the key's side k is chosen so 10 - k is the limit -/+ 0.01 mm), at
    // least MATCH_SIZE_MIN_MM on a small one.
    let mut key = ring.key;
    key.size_mm[0] = (10.0 - 0.01) / (1.0 + MATCH_SIZE_FRACTION);
    assert_eq!(candidate(&key, ring, MATCH_PLACE_MIN_MM), None);
    key.size_mm[0] = (10.0 + 0.01) / (1.0 + MATCH_SIZE_FRACTION);
    assert_eq!(candidate(&key, ring, MATCH_PLACE_MIN_MM), Some(0.0));
    let small = index(&["M0 0H1V1H0Z"]);
    let ring = &small.rings[0];
    let mut key = ring.key;
    key.size_mm[1] += MATCH_SIZE_MIN_MM + 0.01;
    assert_eq!(candidate(&key, ring, MATCH_PLACE_MIN_MM), None);
    key.size_mm[1] = ring.key.size_mm[1] + MATCH_SIZE_MIN_MM - 0.01;
    assert_eq!(candidate(&key, ring, MATCH_PLACE_MIN_MM), Some(0.0));
}

#[test]
fn an_even_edge_shift_keeps_small_and_thin_rings() {
    // A 3 mm round eye hole whose edge grows evenly by 0.08 mm: its area
    // grows by about 11 %, yet it keeps its edit.
    let body = cut("M0 0H80V50H0Z");
    let old = compute(&[body.clone(), circle(20.0, 20.0, 1.5)]);
    assert!(old.rings[1].key.hole);
    let new = compute(&[body.clone(), circle(20.0, 20.0, 1.58)]);
    let edits = [hide(old.rings[1].key)];
    let m = rematch(&edits, &new);
    assert_eq!((m.reset, m.kept), (0, 1));
    assert_eq!(m.edits[0].ring, new.rings[1].key);

    // A 1 x 50 mm stroke grown evenly by 0.08 mm: about 16 % more area.
    let old = index(&[BODY, "M10 10H60V11H10Z"]);
    let new = index(&[BODY, "M9.92 9.92H60.08V11.08H9.92Z"]);
    let m = rematch(&[hide(old.rings[1].key)], &new);
    assert_eq!((m.reset, m.kept), (0, 1));

    // A 2 mm open line grown by 0.08 mm at each end: 8 % longer.
    let old = index(&[BODY, "M60 10L62 10"]);
    let new = index(&[BODY, "M59.92 10L62.08 10"]);
    let m = rematch(&[hide(old.rings[1].key)], &new);
    assert_eq!((m.reset, m.kept), (0, 1));

    // A hole whose area doubles still resets.
    let eye = compute(&[body, circle(20.0, 20.0, 1.5)]);
    let ring = &eye.rings[1];
    let mut key = ring.key;
    key.measure = ring.key.measure / 2.0;
    assert_eq!(candidate(&key, ring, 1e9), None);
    let m = rematch(&[hide(key)], &eye);
    assert_eq!((m.reset, m.kept), (1, 0));
}

#[test]
fn an_edit_never_jumps_to_a_twin_ring() {
    // Two identical 2 mm eyes 8 mm apart on a 300 x 400 design, where the
    // design-based place limit is 10 mm. The edited eye is gone in the new
    // base: its edit is reset, not moved to the other eye.
    let body = cut("M0 0H300V400H0Z");
    let old = compute(&[
        body.clone(),
        circle(100.0, 100.0, 1.0),
        circle(108.0, 100.0, 1.0),
    ]);
    let new = compute(&[body, circle(108.0, 100.0, 1.0)]);
    assert!(place_limit(&new) > 8.0);
    let m = rematch(&[hide(old.rings[1].key)], &new);
    assert_eq!((m.reset, m.kept), (1, 0));
    assert_eq!(find_ring(&old.rings[1].key, &new), None);
    // The other eye's edit still finds it.
    let m = rematch(&[hide(old.rings[2].key)], &new);
    assert_eq!((m.reset, m.kept), (0, 1));
}

#[test]
fn an_exact_key_takes_its_own_ring_not_a_near_twin_before_it() {
    // Two lines with the same centre and nearly the same length: each is
    // a candidate for the other's key at distance 0.
    let ix = index(&["M0 0L10 0", "M0.05 0L9.95 0"]);
    let short = ix.rings[1].key;
    let m = rematch(&[edit(short, 1.0)], &ix);
    assert_eq!(m.reset, 0);
    assert_eq!(m.edits[0].ring, short);
    assert_eq!(RingFinder::new(&ix).find(&short, &ix), Some(1));
    // A key that is no ring's exactly is still found the tolerant way.
    let near = shifted(short, 0.01);
    assert_eq!(RingFinder::new(&ix).find(&near, &ix), find_ring(&near, &ix));
    assert!(find_ring(&near, &ix).is_some());
}
