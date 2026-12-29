//! The dash layout of one flattened line: fold, tear-off and dashed lines,
//! fitted to their runs between corners and ends.

use flatcraft_core::line_style::LineStyle;
use flatcraft_engine::cutgeom::dashes::{
    self, CORNER_WINDOW_MM, Dashing, MIN_GAP_MM, corners, dashing, layout,
};
use kurbo::{Circle, Point, RoundedRect, Shape};

const MIN: f64 = 1.0;
const EPS: f64 = 1e-6;

fn fold(cut: f64, gap: f64) -> Dashing {
    Dashing::Fold { cut, gap }
}

fn tear(cut: f64, gap: f64) -> Dashing {
    Dashing::TearOff { cut, gap }
}

fn dashed(pattern: &[f64], offset: f64) -> Dashing {
    Dashing::Dashed {
        pattern: pattern.to_vec(),
        offset,
    }
}

/// A straight open line along x, `len` mm long.
fn straight(len: f64) -> Vec<Point> {
    vec![Point::new(0.0, 0.0), Point::new(len, 0.0)]
}

/// The dashes of a straight line along x as `[from, to]` in x.
fn spans(dashes: &[Vec<Point>]) -> Vec<[f64; 2]> {
    dashes
        .iter()
        .map(|d| [d.first().unwrap().x, d.last().unwrap().x])
        .collect()
}

fn assert_spans(got: &[[f64; 2]], want: &[[f64; 2]], tol: f64) {
    assert_eq!(got.len(), want.len(), "{got:?} != {want:?}");
    for (g, w) in got.iter().zip(want) {
        assert!(
            (g[0] - w[0]).abs() < tol && (g[1] - w[1]).abs() < tol,
            "{got:?} != {want:?}"
        );
    }
}

fn length(line: &[Point]) -> f64 {
    line.windows(2).map(|w| w[0].distance(w[1])).sum()
}

/// A closed square with side `side`, first point a corner, no repeated
/// closing point.
fn square(side: f64) -> Vec<Point> {
    vec![
        Point::new(0.0, 0.0),
        Point::new(side, 0.0),
        Point::new(side, side),
        Point::new(0.0, side),
    ]
}

/// The flattened points of a closed shape.
fn flat(shape: &impl Shape, tolerance: f64) -> Vec<Point> {
    let mut out = Vec::new();
    kurbo::flatten(
        shape.path_elements(tolerance / 10.0),
        tolerance,
        |el| match el {
            kurbo::PathEl::MoveTo(p) | kurbo::PathEl::LineTo(p) => out.push(p),
            _ => {}
        },
    );
    if out.len() > 1 && out.first().unwrap().distance(*out.last().unwrap()) < 1e-9 {
        out.pop();
    }
    out
}

/// Where `p` lies along the open polyline `line`, mm.
fn position(line: &[Point], p: Point) -> f64 {
    let mut best = (f64::INFINITY, 0.0);
    let mut s = 0.0;
    for w in line.windows(2) {
        let seg = w[1] - w[0];
        let len = seg.hypot();
        let t = ((p - w[0]).dot(seg) / (len * len)).clamp(0.0, 1.0);
        let d = p.distance(w[0] + seg * t);
        if d < best.0 {
            best = (d, s + t * len);
        }
        s += len;
    }
    best.1
}

#[test]
fn fold_on_30_mm_gives_ten_dashes_with_material_at_both_ends() {
    let got = spans(&layout(&straight(30.0), false, &fold(1.0, 2.0), MIN));
    let want: Vec<[f64; 2]> = (0..10)
        .map(|i| [1.0 + 3.0 * i as f64, 2.0 + 3.0 * i as f64])
        .collect();
    assert_spans(&got, &want, EPS);
}

#[test]
fn fold_stretches_on_31_mm() {
    let got = spans(&layout(&straight(31.0), false, &fold(1.0, 2.0), MIN));
    assert_eq!(got.len(), 10);
    assert_spans(&got[..1], &[[31.0 / 30.0, 62.0 / 30.0]], EPS);
}

#[test]
fn fold_shrinks_only_the_gaps() {
    let got = spans(&layout(&straight(2.5), false, &fold(1.0, 2.0), MIN));
    assert_spans(&got, &[[0.75, 1.75]], EPS);
}

#[test]
fn fold_leaves_a_too_short_run_uncut() {
    assert!(layout(&straight(2.0), false, &fold(1.0, 2.0), MIN).is_empty());
}

#[test]
fn fold_and_tear_off_never_lose_dashes_as_lines_grow() {
    let mut last_fold = 0;
    let mut last_tear = 0;
    for i in 50..=6000 {
        let len = i as f64 / 100.0;
        let f = layout(&straight(len), false, &fold(1.0, 2.0), MIN).len();
        let t = layout(&straight(len), false, &tear(2.0, 0.5), MIN).len();
        if len >= 2.25 {
            assert!(f >= 1, "fold on {len} mm has no dash");
        }
        if len >= 1.0 {
            assert!(t >= 1, "tear-off on {len} mm has no dash");
        }
        assert!(f >= last_fold, "fold on {len} mm: {f} < {last_fold}");
        assert!(t >= last_tear, "tear-off on {len} mm: {t} < {last_tear}");
        last_fold = f;
        last_tear = t;
    }
}

#[test]
fn tear_off_on_27_mm_ends_with_cuts() {
    let got = spans(&layout(&straight(27.0), false, &tear(2.0, 0.5), MIN));
    let want: Vec<[f64; 2]> = (0..11)
        .map(|i| [2.5 * i as f64, 2.5 * i as f64 + 2.0])
        .collect();
    assert_spans(&got, &want, EPS);
}

#[test]
fn tear_off_puts_an_l_at_every_corner() {
    let sq = square(20.0);
    let got = layout(&sq, true, &tear(2.0, 0.5), MIN);
    assert_eq!(got.len(), 32);
    let ls: Vec<&Vec<Point>> = got.iter().filter(|d| d.len() == 3).collect();
    assert_eq!(ls.len(), 4);
    for d in ls {
        assert!(
            sq.iter().any(|c| c.distance(d[1]) < EPS),
            "{d:?} has no corner in the middle"
        );
        assert!((d[0].distance(d[1]) - 1.0).abs() < EPS, "{d:?}");
        assert!((d[1].distance(d[2]) - 1.0).abs() < EPS, "{d:?}");
    }
    assert!(got.iter().filter(|d| d.len() != 3).all(|d| d.len() == 2));
}

#[test]
fn a_tiny_tear_off_square_is_never_cut_all_round() {
    let sq = square(1.5);
    let got = layout(&sq, true, &tear(2.0, 0.5), MIN);
    assert_eq!(got.len(), 4, "{got:?}");
    for d in &got {
        for c in &sq {
            assert!(
                d.iter().all(|p| p.distance(*c) > 1e-3),
                "{d:?} touches the corner {c:?}"
            );
        }
    }
    // Each side at most one dash: a dash lies on one side only.
    for side in 0..4 {
        let a = sq[side];
        let b = sq[(side + 1) % 4];
        let on = |p: &Point| {
            let ab = b - a;
            ((*p - a).cross(ab)).abs() / ab.hypot() < 1e-9
        };
        let n = got.iter().filter(|d| d.iter().all(on)).count();
        assert!(n <= 1, "side {side} has {n} dashes");
    }
    assert!(got.iter().all(|d| (0..4).any(|side| {
        let a = sq[side];
        let ab = sq[(side + 1) % 4] - a;
        d.iter()
            .all(|p| ((*p - a).cross(ab)).abs() / ab.hypot() < 1e-9)
    })));
}

#[test]
fn fold_on_a_square_fits_seven_per_side() {
    let got = layout(&square(20.0), true, &fold(1.0, 2.0), MIN);
    assert_eq!(got.len(), 28);
    let first = &got[0];
    assert!((first[0].x - 0.9286).abs() < 1e-3, "{first:?}");
    assert!((first.last().unwrap().x - 1.9286).abs() < 1e-3, "{first:?}");
    assert!(first.iter().all(|p| p.y.abs() < EPS));
}

#[test]
fn fold_on_a_circle_fits_whole_periods() {
    let circle = flat(&Circle::new((0.0, 0.0), 10.0), 0.01);
    let got = layout(&circle, true, &fold(1.0, 2.0), MIN);
    assert_eq!(got.len(), 21);
    for d in &got {
        assert!((length(d) - 1.0).abs() < 0.01, "{}", length(d));
    }
}

#[test]
fn small_arcs_are_one_corner_and_large_arcs_none() {
    let small = flat(&RoundedRect::new(0.0, 0.0, 20.0, 10.0, 0.3), 0.01);
    assert_eq!(corners(&small, true).len(), 4);
    let large = flat(&RoundedRect::new(0.0, 0.0, 20.0, 10.0, 5.0), 0.01);
    assert_eq!(corners(&large, true).len(), 0);
}

#[test]
fn tear_off_gives_a_short_open_run_one_cut() {
    let got = spans(&layout(&straight(1.5), false, &tear(2.0, 0.5), MIN));
    assert_spans(&got, &[[0.0, 1.5]], EPS);
    assert!(layout(&straight(0.8), false, &tear(2.0, 0.5), MIN).is_empty());
}

#[test]
fn dashed_runs_round_corners() {
    let l = vec![
        Point::new(0.0, 0.0),
        Point::new(6.0, 0.0),
        Point::new(6.0, 6.0),
    ];
    let got = layout(&l, false, &dashed(&[3.0, 2.0], 0.0), MIN);
    assert_eq!(got.len(), 3, "{got:?}");
    let at = |d: &Vec<Point>| [position(&l, d[0]), position(&l, *d.last().unwrap())];
    assert_spans(
        &got.iter().map(at).collect::<Vec<_>>(),
        &[[0.0, 3.0], [5.0, 8.0], [10.0, 12.0]],
        EPS,
    );
    assert_eq!(got[1].len(), 3);
    assert!(got[1][1].distance(Point::new(6.0, 0.0)) < EPS);
}

#[test]
fn dashed_drops_a_stub_at_the_end() {
    let got = spans(&layout(
        &straight(10.5),
        false,
        &dashed(&[3.0, 2.0], 0.0),
        MIN,
    ));
    assert_spans(&got, &[[0.0, 3.0], [5.0, 8.0]], EPS);
}

#[test]
fn dashed_offset_follows_svg() {
    let got = spans(&layout(
        &straight(9.5),
        false,
        &dashed(&[3.0, 2.0], 1.0),
        MIN,
    ));
    assert_spans(&got, &[[0.0, 2.0], [4.0, 7.0]], EPS);
    let got = spans(&layout(
        &straight(9.5),
        false,
        &dashed(&[3.0, 2.0], -1.0),
        MIN,
    ));
    assert_spans(&got, &[[1.0, 4.0], [6.0, 9.0]], EPS);
}

#[test]
fn a_short_cut_is_raised_to_the_minimum() {
    let got = layout(&straight(30.0), false, &fold(0.5, 2.0), MIN);
    assert!(!got.is_empty());
    for d in &got {
        assert!((length(d) - 1.0).abs() < EPS, "{}", length(d));
    }
}

#[test]
fn dashes_keep_path_order_and_direction() {
    let line = vec![
        Point::new(0.0, 0.0),
        Point::new(10.0, 0.0),
        Point::new(20.0, 5.0),
        Point::new(20.0, 15.0),
        Point::new(35.0, 15.0),
        Point::new(40.0, 30.0),
    ];
    for d in [
        fold(1.0, 2.0),
        tear(2.0, 0.5),
        dashed(&[3.0, 2.0, 1.0, 1.0], 0.5),
    ] {
        let got = layout(&line, false, &d, MIN);
        assert!(!got.is_empty());
        let mut prev = f64::NEG_INFINITY;
        for dash in &got {
            let mut last = prev;
            for p in dash {
                let s = position(&line, *p);
                assert!(s > last - 1e-9, "{d:?}: {dash:?} does not run forward");
                last = s;
            }
            let a = position(&line, dash[0]);
            let b = position(&line, *dash.last().unwrap());
            assert!(b > a, "{d:?}: {dash:?}");
            assert!(a > prev, "{d:?}: {dash:?} starts before the previous ends");
            prev = b;
        }
    }
}

#[test]
fn mirrored_lines_get_mirrored_dashes() {
    let pentagon = vec![
        Point::new(0.0, 0.0),
        Point::new(12.0, 1.0),
        Point::new(15.0, 9.0),
        Point::new(6.0, 14.0),
        Point::new(-2.0, 7.0),
    ];
    let mirrored: Vec<Point> = pentagon.iter().map(|p| Point::new(-p.x, p.y)).collect();
    for d in [fold(1.0, 2.0), tear(2.0, 0.5), dashed(&[3.0, 2.0], 0.7)] {
        let a = layout(&pentagon, true, &d, MIN);
        let b = layout(&mirrored, true, &d, MIN);
        assert!(!a.is_empty());
        assert_eq!(a.len(), b.len(), "{d:?}");
        for (da, db) in a.iter().zip(&b) {
            assert_eq!(da.len(), db.len(), "{d:?}");
            for (p, q) in da.iter().zip(db) {
                assert!(
                    (p.x + q.x).abs() < 1e-9 && (p.y - q.y).abs() < 1e-9,
                    "{d:?}: {p:?} vs {q:?}"
                );
            }
        }
    }
}

#[test]
fn a_gap_never_closes_below_the_minimum_gap() {
    for i in 10..=400 {
        let len = i as f64 / 10.0;
        let got = spans(&layout(&straight(len), false, &tear(2.0, 0.5), MIN));
        for d in &got {
            assert!(d[1] - d[0] >= 1.0 - 1e-9, "{len} mm: {got:?}");
        }
        for w in got.windows(2) {
            assert!(w[1][0] - w[0][1] >= MIN_GAP_MM - 1e-9, "{len} mm: {got:?}");
        }
    }
}

/// The gaps between consecutive dashes along `line` (closed: also the one
/// across the seam), from each dash's start and its length.
fn gaps_along(line: &[Point], closed: bool, dashes: &[Vec<Point>]) -> Vec<f64> {
    let mut path = line.to_vec();
    if closed {
        path.push(line[0]);
    }
    let total = length(&path);
    let mut at: Vec<[f64; 2]> = dashes
        .iter()
        .map(|d| {
            let a = position(&path, d[0]);
            [a, a + length(d)]
        })
        .collect();
    at.sort_by(|a, b| a[0].total_cmp(&b[0]));
    let mut gaps: Vec<f64> = at.windows(2).map(|w| w[1][0] - w[0][1]).collect();
    if closed && !at.is_empty() {
        gaps.push(at[0][0] + total - at[at.len() - 1][1]);
    }
    gaps
}

#[test]
fn a_gap_never_closes_below_the_minimum_gap_round_corners() {
    let styles = [
        tear(2.0, 0.1),
        tear(2.0, 0.5),
        fold(1.0, 0.1),
        fold(1.0, 2.0),
    ];
    // A Z whose middle run grows.
    for i in 10..=100 {
        let mid = i as f64 / 20.0;
        let z = vec![
            Point::new(0.0, 0.0),
            Point::new(10.0, 0.0),
            Point::new(10.0, mid),
            Point::new(20.0, mid),
        ];
        for d in &styles {
            let got = layout(&z, false, d, MIN);
            for g in gaps_along(&z, false, &got) {
                assert!(g >= MIN_GAP_MM - 1e-9, "{d:?} on a Z of {mid}: gap {g}");
            }
        }
    }
    // Closed squares and rectangles.
    for i in 10..=120 {
        let side = i as f64 / 10.0;
        let rect = vec![
            Point::new(0.0, 0.0),
            Point::new(side, 0.0),
            Point::new(side, 1.2),
            Point::new(0.0, 1.2),
        ];
        for ring in [square(side), rect] {
            for d in &styles {
                let got = layout(&ring, true, d, MIN);
                for g in gaps_along(&ring, true, &got) {
                    assert!(g >= MIN_GAP_MM - 1e-9, "{d:?} on {ring:?}: gap {g}");
                }
            }
        }
    }
}

#[test]
fn a_chamfered_bend_is_one_corner() {
    // Two 20 degree turns 0.4 mm apart: a 40 degree bend.
    let a = 20f64.to_radians();
    let b = 40f64.to_radians();
    let p1 = Point::new(10.0, 0.0);
    let p2 = p1 + kurbo::Vec2::new(a.cos(), a.sin()) * 0.4;
    let p3 = p2 + kurbo::Vec2::new(b.cos(), b.sin()) * 10.0;
    let line = vec![Point::new(0.0, 0.0), p1, p2, p3];
    assert_eq!(corners(&line, false).len(), 1);
}

#[test]
fn a_closed_dashed_ring_joins_its_dashes_at_the_seam() {
    let touching = |sq: &[Point], got: &[Vec<Point>]| {
        got.iter().any(|d| d[0].distance(sq[0]) < EPS)
            && got.iter().any(|d| d.last().unwrap().distance(sq[0]) < EPS)
    };
    // 164 mm round: the pattern ends in a gap, nothing touches at the seam.
    let sq = square(41.0);
    let got = layout(&sq, true, &dashed(&[3.0, 2.0], 0.0), MIN);
    assert!(!touching(&sq, &got), "{got:?}");
    // 163 mm round: the last dash ends where the first begins; 166 mm
    // round: a 1 mm stub at the end. Both join the first dash.
    for (side, joined) in [(40.75, 6.0), (41.5, 4.0)] {
        let sq = square(side);
        let got = layout(&sq, true, &dashed(&[3.0, 2.0], 0.0), MIN);
        assert!(!touching(&sq, &got), "{side}: {got:?}");
        let seam: Vec<&Vec<Point>> = got
            .iter()
            .filter(|d| d[1..d.len() - 1].iter().any(|p| p.distance(sq[0]) < EPS))
            .collect();
        assert_eq!(seam.len(), 1, "{side}: {got:?}");
        assert!((length(seam[0]) - joined).abs() < EPS, "{side}: {got:?}");
    }
}

#[test]
fn the_dashing_of_a_style() {
    assert!(dashing(&LineStyle::Cut, 1.0).is_none());
    assert!(dashing(&LineStyle::None, 1.0).is_none());
    assert_eq!(dashing(&LineStyle::fold(), 2.0), Some(fold(1.0, 2.0)));
    assert_eq!(dashing(&LineStyle::tear_off(), 2.0), Some(tear(2.0, 0.5)));
    let d = LineStyle::Dashed {
        pattern_mm: vec![3.0, 2.0],
        offset_mm: 1.0,
    };
    assert_eq!(dashing(&d, 2.0), Some(dashed(&[6.0, 4.0], 2.0)));
    assert_eq!(dashes::min_dash_mm(0.125), 1.0);
    assert_eq!(dashes::min_dash_mm(0.01), 0.2);
    assert_eq!(CORNER_WINDOW_MM, 0.5);
}

/// A line of a damaged file, hundreds of kilometres long: it stays one line,
/// which no mat holds, and its dashes do not take the memory. Lines that a
/// machine can cut are far below that.
#[test]
fn a_line_far_too_long_for_a_machine_gets_no_dashes() {
    let long = 1_000_000.0;
    for d in [fold(2.0, 1.0), tear(2.0, 1.0), dashed(&[2.0, 1.0], 0.0)] {
        let got = layout(&straight(long), false, &d, MIN);
        assert_eq!(got.len(), 1, "{d:?}");
        assert_eq!(got[0], straight(long), "{d:?}");
        // Closed, there and back.
        let round = layout(&straight(long), true, &d, MIN);
        let ends = [round[0].first(), round[0].last()];
        assert!(round.len() == 1 && ends[0] == ends[1], "{d:?}");
        let most = layout(&straight(100_000.0), false, &d, MIN).len();
        assert!(most > 33_000, "{d:?}: {most}");
    }
}
