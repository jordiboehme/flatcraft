use flatcraft_engine::snapping::*;
use kurbo::{Point, Rect};

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-9
}
fn cand(id: u64, r: Rect) -> Candidate {
    Candidate {
        id,
        bounds: r,
        outermost: true,
    }
}
const GRID: Grid = Grid {
    step_mm: 10.0,
    width_mm: 300.0,
    height_mm: 300.0,
};
fn scene(index: &TargetIndex, grid: Option<Grid>) -> Scene<'_> {
    Scene {
        index,
        grid,
        targets: Targets::default(),
        tolerance_mm: 4.0,
    }
}

#[test]
fn a_box_snaps_its_edges_to_grid_lines() {
    let idx = TargetIndex::new(vec![], None);
    let s = snap_move(Rect::new(41.5, 20.0, 91.5, 70.0), &scene(&idx, Some(GRID)));
    let x = s.x.unwrap();
    assert!(close(x.offset, -1.5));
    let feats: Vec<Feature> = x.matches.iter().map(|m| m.moving).collect();
    assert!(
        feats.contains(&Feature::Start) && feats.contains(&Feature::End),
        "{feats:?}"
    );
    assert!(x.matches.iter().all(|m| m.line.kind == Kind::Grid));
    // y already sits on lines: a snap of 0 that still shows.
    assert!(close(s.y.unwrap().offset, 0.0));
}

#[test]
fn x_and_y_snap_on_their_own() {
    let idx = TargetIndex::new(vec![cand(1, Rect::new(100.0, 100.0, 150.0, 150.0))], None);
    let s = snap_move(Rect::new(98.0, 300.0, 148.0, 340.0), &scene(&idx, None));
    assert!(close(s.x.unwrap().offset, 2.0));
    assert!(s.y.is_none());
}

#[test]
fn nearest_wins_over_the_kind_order() {
    let idx = TargetIndex::new(vec![cand(1, Rect::new(44.0, 400.0, 60.0, 410.0))], None);
    let s = snap_point(Point::new(41.0, 500.0), &scene(&idx, Some(GRID)));
    assert_eq!(s.x.as_ref().unwrap().matches[0].line.kind, Kind::Grid);
    assert!(close(s.offset().x, -1.0));
}

#[test]
fn a_tie_of_opposite_signs_goes_to_the_kind_order() {
    let idx = TargetIndex::new(vec![cand(1, Rect::new(44.0, 400.0, 60.0, 410.0))], None);
    let s = snap_point(Point::new(42.0, 500.0), &scene(&idx, Some(GRID)));
    assert!(close(s.offset().x, 2.0));
    assert_eq!(s.x.unwrap().matches[0].line.kind, Kind::ObjectEdge);
}

#[test]
fn a_tie_of_the_same_kind_goes_to_the_smaller_coordinate() {
    let idx = TargetIndex::new(
        vec![
            cand(1, Rect::new(0.0, 400.0, 40.0, 410.0)),
            cand(2, Rect::new(44.0, 400.0, 90.0, 410.0)),
        ],
        None,
    );
    let s = snap_point(Point::new(42.0, 500.0), &scene(&idx, None));
    assert!(close(s.offset().x, -2.0));
}

#[test]
fn the_grid_ends_with_the_printed_grid() {
    let idx = TargetIndex::new(vec![], None);
    let s = snap_point(Point::new(312.0, 500.0), &scene(&idx, Some(GRID)));
    assert!(s.x.is_none() && s.y.is_none());
}

#[test]
fn switched_off_kinds_do_not_snap() {
    let idx = TargetIndex::new(vec![cand(1, Rect::new(44.0, 400.0, 60.0, 410.0))], None);
    let mut sc = scene(&idx, None);
    sc.targets.object_edges = false;
    sc.targets.object_centres = false;
    assert!(snap_point(Point::new(42.0, 500.0), &sc).x.is_none());
}

#[test]
fn mat_edges_are_the_cutting_area() {
    let idx = TargetIndex::new(vec![], Some(Rect::new(5.0, 5.0, 300.0, 300.0)));
    let s = snap_point(Point::new(7.0, 150.0), &scene(&idx, None));
    assert!(close(s.offset().x, -2.0));
    assert_eq!(s.x.unwrap().matches[0].line.kind, Kind::MatEdge);
}

#[test]
fn the_grid_counts_only_when_its_pitch_is_twice_the_distance() {
    assert!(grid_counts(10.0, 1.6, 8.0));
    assert!(!grid_counts(10.0, 1.5, 8.0));
}

#[test]
fn a_point_snaps_like_a_zero_size_box() {
    let idx = TargetIndex::new(vec![cand(1, Rect::new(44.0, 96.0, 60.0, 110.0))], None);
    let p = snap_point(Point::new(42.5, 98.0), &scene(&idx, None));
    let b = snap_move(Rect::new(42.5, 98.0, 42.5, 98.0), &scene(&idx, None));
    assert_eq!(p.offset(), b.offset());
    assert!(close(p.offset().x, 1.5) && close(p.offset().y, -2.0));
}

#[test]
fn an_extra_line_pairs_only_with_its_own_feature() {
    let idx = TargetIndex::new(vec![], None);
    let sc = scene(&idx, None);
    let moving = [
        Moving {
            feature: Feature::Start,
            at: 30.0,
        },
        Moving {
            feature: Feature::Centre,
            at: 39.0,
        },
        Moving {
            feature: Feature::End,
            at: 48.0,
        },
    ];
    let line = Line {
        at: 50.0,
        kind: Kind::EqualSpacing,
        source: Source::None,
    };
    assert!(snap_axis(Axis::X, &moving, &[(Feature::Start, line.clone())], &sc).is_none());
    let s = snap_axis(Axis::X, &moving, &[(Feature::End, line)], &sc).unwrap();
    assert!(close(s.offset, 2.0));
    assert_eq!(s.matches.len(), 1);
    assert_eq!(s.matches[0].moving, Feature::End);
}
