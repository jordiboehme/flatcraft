use flatcraft_core::document::ObjectId;
use flatcraft_core::nodes::{GroupNode, Tree};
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

fn row(xs: &[(f64, f64)]) -> Vec<Candidate> {
    xs.iter()
        .enumerate()
        .map(|(i, (a, b))| cand(i as u64 + 1, Rect::new(*a, 0.0, *b, 20.0)))
        .collect()
}
fn spacing_only(idx: &TargetIndex) -> Scene<'_> {
    let mut s = scene(idx, None);
    s.targets = Targets {
        object_edges: false,
        object_centres: false,
        ..Targets::default()
    };
    s
}

#[test]
fn the_fourth_in_a_row_takes_the_gap_of_the_others() {
    let idx = TargetIndex::new(row(&[(0.0, 20.0), (30.0, 50.0), (60.0, 80.0)]), None);
    let s = snap_move(Rect::new(91.5, 0.0, 111.5, 20.0), &spacing_only(&idx));
    let x = s.x.unwrap();
    assert!(close(x.offset, -1.5));
    let m = &x.matches[0];
    assert_eq!(m.line.kind, Kind::EqualSpacing);
    let Source::Gaps(gaps) = &m.line.source else {
        panic!()
    };
    assert_eq!(gaps.len(), 3, "two gaps there and the new one: {gaps:?}");
    assert!(gaps.iter().all(|g| close(g.to - g.from, 10.0)));
}

#[test]
fn the_middle_between_two_neighbours_counts_without_a_gap_there() {
    let idx = TargetIndex::new(row(&[(0.0, 20.0), (70.0, 90.0)]), None);
    let s = snap_move(Rect::new(31.5, 0.0, 61.5, 20.0), &spacing_only(&idx));
    assert!(close(s.offset().x, -1.5));
    let Source::Gaps(gaps) = &s.x.unwrap().matches[0].line.source else {
        panic!()
    };
    assert_eq!(gaps.len(), 2);
    // The box lands at 30..60: 10 mm on each side.
    assert!(gaps.iter().all(|g| close(g.to - g.from, 10.0)));
}

#[test]
fn a_gap_of_zero_does_not_count() {
    let idx = TargetIndex::new(row(&[(0.0, 20.0), (20.0, 40.0)]), None);
    let lines = spacing_lines(Axis::X, Rect::new(41.5, 0.0, 61.5, 20.0), &idx);
    assert!(lines.iter().all(|(_, l)| !close(l.at, 40.0)), "{lines:?}");
    // Touching is the edges' job.
    let s = snap_move(Rect::new(41.5, 0.0, 61.5, 20.0), &scene(&idx, None));
    assert!(
        s.x.unwrap()
            .matches
            .iter()
            .all(|m| m.line.kind != Kind::EqualSpacing)
    );
}

#[test]
fn two_equal_gaps_are_one_target() {
    let idx = TargetIndex::new(row(&[(0.0, 20.0), (30.0, 50.0), (60.0, 80.0)]), None);
    let lines = spacing_lines(Axis::X, Rect::new(91.5, 0.0, 111.5, 20.0), &idx);
    assert_eq!(lines.iter().filter(|(_, l)| close(l.at, 90.0)).count(), 1);
}

#[test]
fn only_the_row_makes_gaps() {
    let mut c = row(&[(0.0, 20.0), (30.0, 50.0)]);
    c.push(cand(9, Rect::new(60.0, 100.0, 80.0, 120.0))); // another row
    let idx = TargetIndex::new(c, None);
    let lines = spacing_lines(Axis::X, Rect::new(61.5, 0.0, 81.5, 20.0), &idx);
    assert!(
        lines.iter().any(|(_, l)| close(l.at, 60.0)),
        "after 50 with the gap 10"
    );
    // No gap reaches the other row (its y-range is 100..120).
    assert!(lines.iter().all(|(_, l)| match &l.source {
        Source::Gaps(g) => g.iter().all(|g| g.across.1 <= 20.0 + 1e-9),
        _ => true,
    }));
}

#[test]
fn spacing_uses_only_outermost_candidates() {
    let mut c = vec![
        Candidate {
            id: 10,
            bounds: Rect::new(0.0, 0.0, 50.0, 20.0),
            outermost: true,
        },
        Candidate {
            id: 1,
            bounds: Rect::new(0.0, 0.0, 20.0, 20.0),
            outermost: false,
        },
        Candidate {
            id: 2,
            bounds: Rect::new(30.0, 0.0, 50.0, 20.0),
            outermost: false,
        },
    ];
    c.push(cand(3, Rect::new(60.0, 0.0, 80.0, 20.0)));
    let idx = TargetIndex::new(c, None);
    let lines = spacing_lines(Axis::X, Rect::new(91.5, 0.0, 111.5, 20.0), &idx);
    // The only gap is 50..60; the members' gap 20..30 does not count.
    assert!(lines.iter().any(|(_, l)| close(l.at, 90.0)));
    assert!(!lines.iter().any(|(_, l)| match &l.source {
        Source::Gaps(g) => g.iter().any(|g| close(g.from, 20.0)),
        _ => false,
    }));
}

#[test]
fn equal_spacing_looks_at_no_more_than_200_row_members() {
    let c: Vec<Candidate> = (0..5000)
        .map(|i| {
            cand(
                i,
                Rect::new(-30.0 * (i as f64) - 20.0, 0.0, -30.0 * (i as f64), 20.0),
            )
        })
        .collect();
    let idx = TargetIndex::new(c, None);
    let lines = spacing_lines(Axis::X, Rect::new(11.5, 0.0, 31.5, 20.0), &idx);
    let gaps: usize = lines
        .iter()
        .map(|(_, l)| match &l.source {
            Source::Gaps(g) => g.len(),
            _ => 0,
        })
        .max()
        .unwrap();
    assert!(gaps <= MAX_ROW + 1, "{gaps}");
}

#[test]
fn a_tie_at_the_same_offset_keeps_both_and_the_winner_comes_first() {
    let mut c = row(&[(0.0, 20.0), (30.0, 50.0), (60.0, 80.0)]);
    c.push(cand(9, Rect::new(90.0, 100.0, 130.0, 120.0))); // not in the row
    let idx = TargetIndex::new(c, None);
    let mut sc = scene(&idx, None);
    sc.targets.object_centres = false;
    let x = snap_move(Rect::new(91.5, 0.0, 111.5, 20.0), &sc).x.unwrap();
    assert!(close(x.offset, -1.5));
    let kinds: Vec<Kind> = x.matches.iter().map(|m| m.line.kind).collect();
    assert_eq!(kinds, [Kind::ObjectEdge, Kind::EqualSpacing]);
    assert!(x.matches.iter().all(|m| m.moving == Feature::Start));
}

#[test]
fn equal_spacing_works_on_y_for_a_column() {
    let c: Vec<Candidate> = [(0.0, 20.0), (30.0, 50.0)]
        .iter()
        .enumerate()
        .map(|(i, (a, b))| cand(i as u64 + 1, Rect::new(0.0, *a, 20.0, *b)))
        .collect();
    let idx = TargetIndex::new(c, None);
    let s = snap_move(Rect::new(0.0, 62.0, 20.0, 82.0), &spacing_only(&idx));
    let y = s.y.unwrap();
    assert!(close(y.offset, -2.0));
    let Source::Gaps(gaps) = &y.matches[0].line.source else {
        panic!()
    };
    assert_eq!(gaps.len(), 2);
    assert!(
        gaps.iter()
            .all(|g| g.axis == Axis::Y && close(g.to - g.from, 10.0))
    );
}

#[test]
fn a_point_between_two_objects_snaps_to_the_middle() {
    let idx = TargetIndex::new(row(&[(0.0, 20.0), (70.0, 90.0)]), None);
    let s = snap_point(Point::new(46.5, 10.0), &spacing_only(&idx));
    let x = s.x.unwrap();
    assert!(close(x.offset, -1.5));
    assert_eq!(x.matches[0].line.kind, Kind::EqualSpacing);
    let Source::Gaps(gaps) = &x.matches[0].line.source else {
        panic!()
    };
    assert_eq!(gaps.len(), 2);
    assert!(gaps.iter().all(|g| close(g.to - g.from, 25.0)));
}

#[test]
fn equal_spacing_keeps_the_nearest_200_on_both_sides() {
    // A row every 30 mm on both sides of the box, with another row between.
    let mut c: Vec<Candidate> = Vec::new();
    for k in (-500..500).filter(|k| *k != 0) {
        let x = 30.0 * k as f64;
        c.push(cand(c.len() as u64, Rect::new(x, 0.0, x + 20.0, 20.0)));
        c.push(cand(c.len() as u64, Rect::new(x, 100.0, x + 20.0, 120.0)));
    }
    let idx = TargetIndex::new(c, None);
    let lines = spacing_lines(Axis::X, Rect::new(1.5, 0.0, 21.5, 20.0), &idx);
    // The middle between -30..-10 and 30..50 (a 20 mm box) is also the
    // gap 10 after the left neighbour: one line at 0.
    let (_, after_left) = lines
        .iter()
        .find(|(f, l)| *f == Feature::Start && close(l.at, 0.0))
        .expect("a line at 0");
    let Source::Gaps(gaps) = &after_left.source else {
        panic!()
    };
    // 100 members on each side: 99 gaps each, and the two new ones.
    assert_eq!(gaps.len(), 200);
    let lo = gaps.iter().map(|g| g.from).fold(f64::MAX, f64::min);
    let hi = gaps.iter().map(|g| g.to).fold(f64::MIN, f64::max);
    assert!(close(lo, -30.0 * 99.0 - 10.0), "{lo}");
    assert!(close(hi, 30.0 * 100.0), "{hi}");
}

fn resize(start: Rect, anchor: Point, fx: f64, fy: f64) -> Resize {
    Resize {
        start,
        anchor,
        fx,
        fy,
        uniform: false,
        centre: false,
        moves_x: true,
        moves_y: true,
        min_factor: 0.01,
    }
}

#[test]
fn a_free_corner_snaps_each_axis() {
    let idx = TargetIndex::new(vec![], None);
    let r = resize(
        Rect::new(20.0, 20.0, 70.0, 70.0),
        Point::new(20.0, 20.0),
        1.43,
        1.0,
    );
    let s = snap_resize(&r, &scene(&idx, Some(GRID))).unwrap();
    assert!(close(s.fx, 1.4), "{}", s.fx);
    assert!(close(s.fy, 1.0));
}

#[test]
fn a_uniform_corner_follows_the_nearer_axis() {
    let idx = TargetIndex::new(vec![], None);
    let mut r = resize(
        Rect::new(20.0, 20.0, 70.0, 80.0),
        Point::new(20.0, 20.0),
        1.45,
        1.45,
    );
    r.uniform = true;
    let s = snap_resize(&r, &scene(&idx, Some(GRID))).unwrap();
    assert!(close(s.fx, 1.4) && close(s.fy, 1.4));
    assert!(s.matches.iter().all(|m| m.axis == Axis::X));
}

#[test]
fn a_side_handle_snaps_only_its_axis() {
    let idx = TargetIndex::new(vec![], None);
    let mut r = resize(
        Rect::new(20.0, 21.0, 70.0, 71.0),
        Point::new(20.0, 46.0),
        1.43,
        1.0,
    );
    r.moves_y = false;
    let s = snap_resize(&r, &scene(&idx, Some(GRID))).unwrap();
    assert!(close(s.fx, 1.4) && close(s.fy, 1.0));
    assert!(s.matches.iter().all(|m| m.axis == Axis::X));
}

#[test]
fn centre_scaling_mirrors_the_nearer_edge() {
    let idx = TargetIndex::new(vec![], None);
    let mut r = resize(
        Rect::new(22.0, 20.0, 72.0, 70.0),
        Point::new(47.0, 45.0),
        1.14,
        1.0,
    );
    r.centre = true;
    r.moves_y = false;
    let s = snap_resize(&r, &scene(&idx, Some(GRID))).unwrap();
    assert!(close(s.fx, 1.08), "{}", s.fx);
}

#[test]
fn the_width_matches_another_objects_width() {
    let idx = TargetIndex::new(vec![cand(7, Rect::new(200.0, 200.0, 280.0, 250.0))], None);
    let mut r = resize(
        Rect::new(20.0, 20.0, 70.0, 70.0),
        Point::new(20.0, 20.0),
        1.57,
        1.0,
    );
    r.moves_y = false;
    let s = snap_resize(&r, &scene(&idx, None)).unwrap();
    assert!(close(s.fx, 1.6), "{}", s.fx);
    let m = &s.matches[0];
    assert_eq!(m.line.kind, Kind::MatchingSize);
    assert!(
        matches!(&m.line.source, Source::Size { value, ids } if close(*value, 80.0) && ids == &vec![7])
    );
}

#[test]
fn a_matching_size_with_centre_scaling() {
    let idx = TargetIndex::new(vec![cand(7, Rect::new(200.0, 200.0, 280.0, 250.0))], None);
    let mut r = resize(
        Rect::new(20.0, 20.0, 70.0, 70.0),
        Point::new(45.0, 45.0),
        1.57,
        1.0,
    );
    r.centre = true;
    r.moves_y = false;
    let s = snap_resize(&r, &scene(&idx, None)).unwrap();
    assert!(close(s.fx, 1.6), "{}", s.fx);
}

#[test]
fn two_objects_of_one_size_are_one_target_and_both_show() {
    let idx = TargetIndex::new(
        vec![
            cand(7, Rect::new(200.0, 200.0, 280.0, 250.0)),
            cand(8, Rect::new(200.0, 260.0, 280.0, 290.0)),
        ],
        None,
    );
    let lines = size_lines(Axis::X, 98.5, 20.0, false, 4.0, &idx);
    let at_100: Vec<_> = lines.iter().filter(|l| close(l.at, 100.0)).collect();
    assert_eq!(at_100.len(), 1);
    assert!(matches!(&at_100[0].source, Source::Size { ids, .. } if ids == &vec![7, 8]));
}

#[test]
fn a_snap_below_the_minimum_factor_is_not_taken() {
    let idx = TargetIndex::new(vec![], None);
    let mut r = resize(
        Rect::new(20.0, 20.0, 70.0, 70.0),
        Point::new(20.0, 20.0),
        0.03,
        1.0,
    );
    r.min_factor = 0.05; // the line at 20 would need a factor of 0
    r.moves_y = false;
    let s = snap_resize(&r, &scene(&idx, Some(GRID)));
    assert!(s.is_none_or(|s| s.fx >= 0.05));
}

#[test]
fn a_uniform_corner_shows_the_other_axis_when_it_lines_up_too() {
    let idx = TargetIndex::new(vec![], None);
    // 60 x 40 at 20,20 at 1.48: x1 = 108.8 is 1.2 from a grid line, y1 =
    // 79.2 only 0.8, so y decides: 1.5. Then x1 = 110 is on a line too.
    let mut r = resize(
        Rect::new(20.0, 20.0, 80.0, 60.0),
        Point::new(20.0, 20.0),
        1.48,
        1.48,
    );
    r.uniform = true;
    let s = snap_resize(&r, &scene(&idx, Some(GRID))).unwrap();
    assert!(close(s.fx, 1.5) && close(s.fy, 1.5), "{} {}", s.fx, s.fy);
    assert!(s.matches.iter().any(|m| m.axis == Axis::X));
    assert!(s.matches.iter().any(|m| m.axis == Axis::Y));
}

#[test]
fn a_kept_side_handle_matches_the_height_about_its_middle() {
    // The right side handle with Keep aspect: x grows from the left side, y
    // about the middle (the anchor is the left side's midpoint). Only the
    // height of the other object is near: 50 x 50 at 1.18 is 59 high, the
    // other is 60 high, so y snaps to 60 and x follows.
    let idx = TargetIndex::new(vec![cand(7, Rect::new(300.0, 300.0, 500.0, 360.0))], None);
    let mut r = resize(
        Rect::new(20.0, 20.0, 70.0, 70.0),
        Point::new(20.0, 45.0),
        1.18,
        1.18,
    );
    r.uniform = true;
    let s = snap_resize(&r, &scene(&idx, None)).unwrap();
    assert!(close(s.fx, 1.2) && close(s.fy, 1.2), "{} {}", s.fx, s.fy);
    assert!(matches!(&s.matches[0].line.source, Source::Size { value, .. } if close(*value, 60.0)));
}

fn group(id: u64, parent: Option<u64>) -> GroupNode {
    GroupNode {
        id: ObjectId(id),
        name: String::new(),
        parent: parent.map(ObjectId),
        rotation_deg: 0.0,
        auto_arrange: None,
        projection: None,
    }
}

#[test]
fn a_member_never_snaps_to_its_own_group() {
    // Group 10 holds 1 and 2; 1 is dragged.
    let tree = Tree::new(
        vec![group(10, None)],
        vec![
            (ObjectId(1), Some(ObjectId(10))),
            (ObjectId(2), Some(ObjectId(10))),
        ],
    );
    let boxes = [
        (ObjectId(1), Rect::new(0.0, 0.0, 10.0, 10.0)),
        (ObjectId(2), Rect::new(20.0, 0.0, 30.0, 10.0)),
    ];
    let c = candidates(&tree, &boxes, &[ObjectId(1)], None);
    let ids: Vec<u64> = c.iter().map(|c| c.id).collect();
    assert_eq!(ids, vec![2]);
    assert!(c[0].outermost);
}

#[test]
fn a_group_inside_a_group_gives_two_boxes() {
    // 20 holds 11 and 3; 11 holds 1 and 2. Nothing dragged among them.
    let tree = Tree::new(
        vec![group(20, None), group(11, Some(20))],
        vec![
            (ObjectId(1), Some(ObjectId(11))),
            (ObjectId(2), Some(ObjectId(11))),
            (ObjectId(3), Some(ObjectId(20))),
            (ObjectId(9), None),
        ],
    );
    let boxes = [
        (ObjectId(1), Rect::new(0.0, 0.0, 10.0, 10.0)),
        (ObjectId(2), Rect::new(20.0, 0.0, 30.0, 10.0)),
        (ObjectId(3), Rect::new(0.0, 40.0, 10.0, 50.0)),
        (ObjectId(9), Rect::new(100.0, 0.0, 110.0, 10.0)),
    ];
    let c = candidates(&tree, &boxes, &[ObjectId(9)], None);
    let get = |id: u64| c.iter().find(|c| c.id == id).unwrap();
    assert_eq!(get(11).bounds, Rect::new(0.0, 0.0, 30.0, 10.0));
    assert_eq!(get(20).bounds, Rect::new(0.0, 0.0, 30.0, 50.0));
    assert!(get(20).outermost && !get(11).outermost && !get(1).outermost);
    assert!(c.iter().all(|c| c.id != 9));
}

#[test]
fn a_group_without_target_leaves_gives_no_box() {
    let tree = Tree::new(
        vec![group(10, None)],
        vec![(ObjectId(1), Some(ObjectId(10)))],
    );
    assert!(candidates(&tree, &[], &[], None).is_empty());
}

#[test]
fn a_group_partly_off_screen_keeps_its_whole_box() {
    // Group 10 holds 1 (on screen) and 2 (off screen, right of it). The
    // group's box is still both leaves: its right edge and its centre come
    // from 2. Only 2 itself drops out.
    let tree = Tree::new(
        vec![group(10, None)],
        vec![
            (ObjectId(1), Some(ObjectId(10))),
            (ObjectId(2), Some(ObjectId(10))),
            (ObjectId(3), None),
        ],
    );
    let boxes = [
        (ObjectId(1), Rect::new(0.0, 0.0, 10.0, 10.0)),
        (ObjectId(2), Rect::new(200.0, 0.0, 210.0, 10.0)),
        (ObjectId(3), Rect::new(300.0, 0.0, 310.0, 10.0)),
    ];
    let screen = Rect::new(-5.0, -5.0, 100.0, 100.0);
    let c = candidates(&tree, &boxes, &[], Some(screen));
    let ids: Vec<u64> = c.iter().map(|c| c.id).collect();
    assert_eq!(ids, vec![1, 10]);
    let g = c.iter().find(|c| c.id == 10).unwrap();
    assert_eq!(g.bounds, Rect::new(0.0, 0.0, 210.0, 10.0));
    assert!(close(g.bounds.center().x, 105.0));
    assert!(g.outermost);
    assert!(!c[0].outermost);
}

#[test]
fn a_box_that_touches_the_screen_edge_counts() {
    let tree = Tree::new(vec![], vec![(ObjectId(1), None), (ObjectId(2), None)]);
    let boxes = [
        (ObjectId(1), Rect::new(100.0, 0.0, 110.0, 10.0)),
        (ObjectId(2), Rect::new(100.1, 0.0, 110.0, 10.0)),
    ];
    let c = candidates(&tree, &boxes, &[], Some(Rect::new(0.0, 0.0, 100.0, 100.0)));
    let ids: Vec<u64> = c.iter().map(|c| c.id).collect();
    assert_eq!(ids, vec![1]);
}

#[test]
fn a_dragged_group_and_every_group_around_it_give_no_box() {
    // 20 holds 11 and 3; 11 holds 1 and 2. The whole group 11 is dragged.
    let tree = Tree::new(
        vec![group(20, None), group(11, Some(20))],
        vec![
            (ObjectId(1), Some(ObjectId(11))),
            (ObjectId(2), Some(ObjectId(11))),
            (ObjectId(3), Some(ObjectId(20))),
        ],
    );
    let boxes = [
        (ObjectId(1), Rect::new(0.0, 0.0, 10.0, 10.0)),
        (ObjectId(2), Rect::new(20.0, 0.0, 30.0, 10.0)),
        (ObjectId(3), Rect::new(0.0, 40.0, 10.0, 50.0)),
    ];
    let c = candidates(&tree, &boxes, &[ObjectId(11)], None);
    let ids: Vec<u64> = c.iter().map(|c| c.id).collect();
    assert_eq!(ids, vec![3]);
    assert!(c[0].outermost);
}

proptest::proptest! {
    #[test]
    fn the_index_finds_what_a_brute_force_pass_finds(
        boxes in proptest::collection::vec(
            (0.0f64..300.0, 0.0f64..300.0, 1.0f64..50.0, 1.0f64..50.0),
            0..300,
        ),
        at in 0.0f64..300.0,
        reach in 0.0f64..20.0,
    ) {
        let c: Vec<Candidate> = boxes
            .iter()
            .enumerate()
            .map(|(i, (x, y, w, h))| cand(i as u64, Rect::new(*x, *y, x + w, y + h)))
            .collect();
        let idx = TargetIndex::new(c.clone(), None);
        let mut got: Vec<f64> = idx.lines_near(Axis::X, at, reach).iter().map(|l| l.at).collect();
        let mut want: Vec<f64> = c
            .iter()
            .flat_map(|c| [c.bounds.x0, c.bounds.center().x, c.bounds.x1])
            .filter(|v| (v - at).abs() <= reach)
            .collect();
        got.sort_by(f64::total_cmp);
        want.sort_by(f64::total_cmp);
        proptest::prop_assert_eq!(got, want);
    }
}

/// Builds the index of 20,000 leaves in nested groups; returns the number of candidates
/// and how long the build took.
fn build_nested_index() -> (usize, std::time::Duration) {
    // 1000 groups of 2 groups of 10 leaves: 20,000 leaves, 3000 groups.
    let mut groups = Vec::new();
    let mut leaves = Vec::new();
    let mut boxes = Vec::new();
    let mut next = 100_000;
    for g in 0..1000u64 {
        let top = next;
        next += 1;
        groups.push(group(top, None));
        for sub in 0..2u64 {
            let inner = next;
            next += 1;
            groups.push(group(inner, Some(top)));
            for k in 0..10u64 {
                let id = g * 20 + sub * 10 + k;
                leaves.push((ObjectId(id), Some(ObjectId(inner))));
                let (x, y) = ((id % 200) as f64 * 12.0, (id / 200) as f64 * 12.0);
                boxes.push((ObjectId(id), Rect::new(x, y, x + 10.0, y + 10.0)));
            }
        }
    }
    let tree = Tree::new(groups, leaves);
    let screen = Some(Rect::new(0.0, 0.0, 1200.0, 600.0));
    let started = std::time::Instant::now();
    let cands = candidates(&tree, &boxes, &[ObjectId(0)], screen);
    let index = TargetIndex::new(cands, Some(Rect::new(0.0, 0.0, 300.0, 300.0)));
    let took = started.elapsed();
    (index.candidates().len(), took)
}

#[test]
fn the_index_of_20000_leaves_in_nested_groups_has_candidates() {
    let (n, _) = build_nested_index();
    assert!(n > 0);
}

#[test]
#[ignore = "speed test, run by hand: cargo test -p flatcraft-engine --test all snapping:: -- --ignored"]
fn the_index_of_20000_leaves_in_nested_groups_is_built_fast_enough_for_a_drag() {
    let (n, took) = build_nested_index();
    assert!(n > 0);
    // Once per drag, in a debug build too: a loose bound.
    assert!(took < std::time::Duration::from_secs(2), "{took:?}");
}

#[test]
fn import_noise_still_lines_up_at_the_same_offset() {
    // Imported edges a few millionths off the grid lines at 20 and 70
    // are one place on screen: both show, and the object edge leads by
    // its kind.
    let idx = TargetIndex::new(
        vec![cand(1, Rect::new(0.0, 20.000003, 50.0, 69.999997))],
        None,
    );
    let s = snap_move(
        Rect::new(120.0, 21.5, 170.0, 71.5),
        &scene(&idx, Some(GRID)),
    );
    let y = s.y.unwrap();
    let kinds: Vec<(Kind, f64)> = y.matches.iter().map(|m| (m.line.kind, m.line.at)).collect();
    assert_eq!(y.matches[0].line.kind, Kind::ObjectEdge, "{kinds:?}");
    let at = |k: Kind, v: f64| kinds.iter().any(|(kk, a)| *kk == k && (a - v).abs() < 1e-5);
    assert!(
        at(Kind::ObjectEdge, 70.0) && at(Kind::Grid, 70.0),
        "{kinds:?}"
    );
    assert!(
        at(Kind::ObjectEdge, 20.0) && at(Kind::Grid, 20.0),
        "{kinds:?}"
    );
}

#[test]
fn places_a_device_unit_apart_are_not_one() {
    // 0.05 mm is one unit of the Cameo: two lines that far apart are two.
    let idx = TargetIndex::new(vec![cand(1, Rect::new(0.0, 400.0, 70.05, 410.0))], None);
    let s = snap_point(Point::new(71.0, 500.0), &scene(&idx, Some(GRID)));
    let x = s.x.unwrap();
    assert!(
        x.matches.iter().all(|m| m.line.kind == Kind::ObjectEdge),
        "{:?}",
        x.matches
    );
}

#[test]
fn import_noise_does_not_split_a_gap_or_a_size() {
    // Two gaps of 10 mm, one a few millionths off as an import leaves it:
    // one target that names both.
    let idx = TargetIndex::new(row(&[(0.0, 20.0), (30.0, 50.0), (60.000002, 80.0)]), None);
    let lines = spacing_lines(Axis::X, Rect::new(91.5, 0.0, 111.5, 20.0), &idx);
    let near_90: Vec<_> = lines
        .iter()
        .filter(|(_, l)| (l.at - 90.0).abs() < 1e-4)
        .collect();
    assert_eq!(near_90.len(), 1, "{lines:?}");
    let Source::Gaps(gaps) = &near_90[0].1.source else {
        panic!()
    };
    assert_eq!(gaps.len(), 3, "both gaps there and the new one: {gaps:?}");

    // Two widths of 80 mm, one a few millionths off: one size.
    let idx = TargetIndex::new(
        vec![
            cand(7, Rect::new(200.0, 200.0, 280.0, 250.0)),
            cand(8, Rect::new(200.0, 260.0, 280.000002, 290.0)),
        ],
        None,
    );
    let lines = size_lines(Axis::X, 98.5, 20.0, false, 4.0, &idx);
    let at_100: Vec<_> = lines
        .iter()
        .filter(|l| (l.at - 100.0).abs() < 1e-4)
        .collect();
    assert_eq!(at_100.len(), 1, "{lines:?}");
    assert!(matches!(&at_100[0].source, Source::Size { ids, .. } if ids == &vec![7, 8]));
}

#[test]
fn the_row_of_a_box_is_the_one_equal_spacing_reads() {
    let mut c = row(&[(0.0, 20.0), (30.0, 50.0)]);
    // Touches the row's band only at its edge: not in it.
    c.push(cand(9, Rect::new(60.0, 20.0, 80.0, 40.0)));
    c.push(cand(10, Rect::new(90.0, 100.0, 110.0, 120.0)));
    let idx = TargetIndex::new(c, None);
    let r = idx.row(Axis::X, Rect::new(61.5, 0.0, 81.5, 20.0));
    assert_eq!(
        r,
        vec![
            Rect::new(0.0, 0.0, 20.0, 20.0),
            Rect::new(30.0, 0.0, 50.0, 20.0)
        ]
    );
    // A column on y gives its boxes back the right way round.
    let col = TargetIndex::new(vec![cand(1, Rect::new(0.0, 0.0, 20.0, 10.0))], None);
    assert_eq!(
        col.row(Axis::Y, Rect::new(5.0, 30.0, 15.0, 40.0)),
        vec![Rect::new(0.0, 0.0, 20.0, 10.0)]
    );
}

#[test]
fn a_drawn_corner_snaps_to_an_object_edge() {
    let idx = TargetIndex::new(vec![cand(1, Rect::new(40.0, 200.0, 70.0, 230.0))], None);
    let s = snap_corner(
        Point::new(0.0, 0.0),
        Point::new(39.8, 10.0),
        false,
        &scene(&idx, None),
    );
    let x = s.x.unwrap();
    assert!(close(x.offset, 0.2));
    assert_eq!(x.matches[0].line.kind, Kind::ObjectEdge);
    assert_eq!(x.matches[0].moving, Feature::End);
    assert!(s.y.is_none());
}

#[test]
fn a_drawn_box_matches_a_size() {
    let idx = TargetIndex::new(vec![cand(1, Rect::new(500.0, 500.0, 530.0, 560.0))], None);
    let s = snap_corner(
        Point::new(100.0, 100.0),
        Point::new(129.9, 120.0),
        false,
        &scene(&idx, None),
    );
    let x = s.x.unwrap();
    assert!(close(x.offset, 0.1));
    assert!(x.matches.iter().any(|m| m.line.kind == Kind::MatchingSize));
}

#[test]
fn from_the_centre_matches_half_sizes() {
    let idx = TargetIndex::new(vec![cand(1, Rect::new(500.0, 500.0, 530.0, 560.0))], None);
    let s = snap_corner(
        Point::new(100.0, 100.0),
        Point::new(114.9, 120.0),
        true,
        &scene(&idx, None),
    );
    let x = s.x.unwrap();
    assert!(close(x.offset, 0.1));
    assert!(x.matches.iter().any(|m| m.line.kind == Kind::MatchingSize));
}

#[test]
fn nothing_in_reach_does_not_snap() {
    let idx = TargetIndex::new(vec![cand(1, Rect::new(500.0, 500.0, 530.0, 560.0))], None);
    let s = snap_corner(
        Point::new(100.0, 100.0),
        Point::new(150.0, 140.0),
        false,
        &scene(&idx, None),
    );
    assert!(s.x.is_none() && s.y.is_none());
}
