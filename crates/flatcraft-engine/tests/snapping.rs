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
