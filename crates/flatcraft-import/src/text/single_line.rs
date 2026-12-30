//! Single-line pen fonts: found by the shape of their letters, and their
//! strokes folded so a pen draws each one once.
//!
//! Such fonts come in two builds. Out-and-back fonts trace each stroke
//! there and back. CAD builds store each stroke as an open contour that the
//! format closes with a straight line from its end back to its start, and
//! a round letter as one closed loop. Both enclose (almost) no area for
//! their length in the letters without a counter, which is what the test
//! looks at.

use kurbo::{BezPath, PathEl, Point};

use super::layout::glyph_outline;
use super::library::Face;

/// The letters the test looks at: none of them has a counter.
const SAMPLE: [char; 6] = ['H', 'I', 'L', 'T', 'l', 'i'];

/// A contour is a stroke when its area is below this times its length
/// squared.
const STROKE_RATIO: f64 = 1e-4;

/// A closing line longer than this share of the em is the format's fake
/// closing line of an open stroke.
const CLOSING_PER_EM: f64 = 0.005;

/// Whether `face` is a single-line pen font: at least half of the sample
/// letters it has, and at least 3, are made only of stroke contours. A
/// letter counts only when the font maps it and its glyph has a contour
/// longer than 0, so blank and symbol fonts are never single-line.
pub fn is_single_line(face: &Face) -> bool {
    let charmap = face.font.charmap();
    verdict(|c| {
        let gid = charmap.map_unicode(c)?;
        glyph_outline(face, gid.to_u32())
    })
}

/// The rule of [`is_single_line`] over the outlines `outline` gives for the
/// sample letters.
fn verdict(outline: impl Fn(char) -> Option<BezPath>) -> bool {
    let (mut counted, mut strokes) = (0, 0);
    for c in SAMPLE {
        let Some(path) = outline(c) else {
            continue;
        };
        let contours: Vec<BezPath> = contours(&path)
            .into_iter()
            .filter(|c| length(&points(c, 0.1)) > 0.0)
            .collect();
        if contours.is_empty() {
            continue;
        }
        counted += 1;
        if contours.iter().all(contour_is_stroke) {
            strokes += 1;
        }
    }
    strokes >= 3 && 2 * strokes >= counted
}

/// Whether one contour is a stroke: its enclosed area is below 0.0001 times
/// its length squared. The contour is read closed, with the line from its
/// end back to its start. A contour of length 0 is no stroke.
pub fn contour_is_stroke(contour: &BezPath) -> bool {
    let pts = points(contour, 0.1);
    let len = length(&pts);
    len > 0.0 && area(&pts).abs() < STROKE_RATIO * len * len
}

/// The strokes of `glyph` (font units), each drawn once: open polylines,
/// and closed loops with their first point repeated.
///
/// A contour's closing line is dropped when it is longer than 0.5 % of the
/// em (`units_per_em`): it is the format's fake closing line of an open
/// stroke. A shorter one closes a real loop. Then the parts of a contour
/// that run back over it (within `tol_units`) are kept once, and the pieces
/// are chained into lines. Curves are followed to a quarter of `tol_units`.
pub fn fold(glyph: &BezPath, units_per_em: u16, tol_units: f64) -> Vec<Vec<[f64; 2]>> {
    let tol = tol_units.max(1e-6);
    let closing = CLOSING_PER_EM * f64::from(units_per_em);
    let mut out = Vec::new();
    for contour in contours(glyph) {
        fold_contour(&points(&contour, tol / 4.0), closing, tol, &mut out);
    }
    out
}

/// One contour of [`fold`], its points already flattened.
fn fold_contour(pts: &[Point], closing: f64, tol: f64, out: &mut Vec<Vec<[f64; 2]>>) {
    let mut pts: Vec<Point> = pts.to_vec();
    pts.dedup_by(|b, a| a.distance(*b) <= 1e-9);
    if pts.len() < 2 {
        return;
    }
    let (first, last) = (pts[0], pts[pts.len() - 1]);
    let gap = first.distance(last);
    let closed = gap <= closing;
    if closed && gap > 1e-9 {
        pts.push(first);
    }
    // Short pieces, so a piece that runs back over only part of a longer
    // one is found too.
    let step = (4.0 * tol).max(closing * 2.0);
    let mut pieces: Vec<(Point, Point)> = Vec::new();
    for w in pts.windows(2) {
        let n = (w[0].distance(w[1]) / step).ceil().max(1.0) as usize;
        for k in 0..n {
            let a = w[0].lerp(w[1], k as f64 / n as f64);
            let b = w[0].lerp(w[1], (k + 1) as f64 / n as f64);
            pieces.push((a, b));
        }
    }
    // A piece that lies along the pieces kept so far is retraced: drop it.
    let mut kept: Vec<(Point, Point)> = Vec::new();
    let mut runs: Vec<Vec<Point>> = Vec::new();
    let mut joined = false;
    for (a, b) in pieces {
        let near = |p: Point| kept.iter().any(|&(s, e)| seg_dist(p, s, e) <= tol);
        if near(a) && near(b) && near(a.midpoint(b)) {
            joined = false;
            continue;
        }
        kept.push((a, b));
        match runs.last_mut() {
            Some(run) if joined => run.push(b),
            _ => runs.push(vec![a, b]),
        }
        joined = true;
    }
    // A loop whose start was cut off joins its last run to its first.
    if closed
        && runs.len() > 1
        && let (Some(head), Some(tail)) = (runs.first(), runs.last())
        && tail.last() == head.first()
    {
        let head = runs.remove(0);
        let tail = runs.last_mut().expect("a run");
        tail.extend_from_slice(&head[1..]);
    }
    let joint = 2.0 * tol;
    chain(&mut runs, joint);
    for mut run in runs {
        // A loop: its ends meet, and it is more than a short stroke there
        // and back.
        let ends = run[0].distance(run[run.len() - 1]);
        if closed && run.len() > 2 && ends <= closing.max(joint) && length(&run) > 4.0 * closing {
            // Close the gap between them with a line, never by moving a
            // point off the letter.
            if ends > 0.0 {
                run.push(run[0]);
            }
        }
        simplify(&mut run);
        out.push(run.iter().map(|p| [p.x, p.y]).collect());
    }
}

/// Joins runs whose ends meet within `joint`, until none do.
fn chain(runs: &mut Vec<Vec<Point>>, joint: f64) {
    loop {
        let mut found = None;
        'search: for i in 0..runs.len() {
            if is_loop(&runs[i]) {
                continue;
            }
            for j in i + 1..runs.len() {
                if is_loop(&runs[j]) {
                    continue;
                }
                let (a, b) = (&runs[i], &runs[j]);
                let ends = [
                    (a[a.len() - 1], b[0], false, false),
                    (a[a.len() - 1], b[b.len() - 1], false, true),
                    (a[0], b[0], true, false),
                    (a[0], b[b.len() - 1], true, true),
                ];
                for (p, q, flip_a, flip_b) in ends {
                    if p.distance(q) <= joint {
                        found = Some((i, j, flip_a, flip_b));
                        break 'search;
                    }
                }
            }
        }
        let Some((i, j, flip_a, flip_b)) = found else {
            return;
        };
        let mut b = runs.remove(j);
        let a = &mut runs[i];
        if flip_a {
            a.reverse();
        }
        if flip_b {
            b.reverse();
        }
        a.extend_from_slice(&b[1..]);
    }
}

fn is_loop(run: &[Point]) -> bool {
    run.len() > 2 && run[0] == run[run.len() - 1]
}

/// Drops the points that lie on the straight line through their
/// neighbours, going on in the same direction.
fn simplify(run: &mut Vec<Point>) {
    let mut k = 1;
    while k + 1 < run.len() {
        let (a, b, c) = (run[k - 1], run[k], run[k + 1]);
        let (u, v) = (b - a, c - b);
        let straight = u.cross(v).abs() <= 1e-9 * u.hypot() * v.hypot() && u.dot(v) > 0.0;
        if straight {
            run.remove(k);
        } else {
            k += 1;
        }
    }
}

/// The distance of `p` from the segment `a`..`b`.
fn seg_dist(p: Point, a: Point, b: Point) -> f64 {
    let d = b - a;
    let len2 = d.hypot2();
    if len2 == 0.0 {
        return p.distance(a);
    }
    let t = ((p - a).dot(d) / len2).clamp(0.0, 1.0);
    p.distance(a + d * t)
}

/// Each contour of `path` on its own.
fn contours(path: &BezPath) -> Vec<BezPath> {
    let mut out: Vec<BezPath> = Vec::new();
    for el in path.elements() {
        if matches!(el, PathEl::MoveTo(_)) || out.is_empty() {
            out.push(BezPath::new());
        }
        out.last_mut().expect("a contour").push(*el);
    }
    out
}

/// The points of one contour, its curves followed to `tol`, without the
/// closing line.
fn points(contour: &BezPath, tol: f64) -> Vec<Point> {
    let mut pts = Vec::new();
    flatcraft_path::flatten::lines(contour.elements().iter().copied(), tol, |el| match el {
        PathEl::MoveTo(p) | PathEl::LineTo(p) => pts.push(p),
        _ => {}
    });
    pts
}

/// The length of the closed polygon `pts`, closing line included.
fn length(pts: &[Point]) -> f64 {
    if pts.len() < 2 {
        return 0.0;
    }
    pts.windows(2).map(|w| w[0].distance(w[1])).sum::<f64>() + pts[pts.len() - 1].distance(pts[0])
}

/// The signed area of the closed polygon `pts`.
fn area(pts: &[Point]) -> f64 {
    let n = pts.len();
    (0..n)
        .map(|i| {
            let (a, b) = (pts[i], pts[(i + 1) % n]);
            a.x * b.y - b.x * a.y
        })
        .sum::<f64>()
        / 2.0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::library::{FontLibrary, Lookup};
    use crate::text::testing::fixed_library;

    fn face(lib: &FontLibrary, family: &str, style: &str) -> Face {
        let id = lib
            .families_now()
            .iter()
            .filter(|f| f.name == family)
            .flat_map(|f| f.styles.iter())
            .find(|s| s.id.style == style)
            .map(|s| s.id.clone())
            .unwrap_or_else(|| panic!("no {family} {style}"));
        match lib.try_find(&id) {
            Lookup::Found(face) => face,
            other => panic!("{family} {style}: {other:?}"),
        }
    }

    fn relief(lib: &FontLibrary) -> Face {
        face(lib, "Relief SingleLine CAD", "Regular")
    }

    fn glyph(face: &Face, c: char) -> BezPath {
        let gid = face.font.charmap().map_unicode(c).expect("mapped");
        glyph_outline(face, gid.to_u32()).expect("an outline")
    }

    fn polyline_length(line: &[[f64; 2]]) -> f64 {
        line.windows(2)
            .map(|w| Point::new(w[0][0], w[0][1]).distance(Point::new(w[1][0], w[1][1])))
            .sum()
    }

    #[test]
    fn relief_cad_is_single_line_and_plex_is_not() {
        let lib = fixed_library();
        assert!(is_single_line(&relief(&lib)));
        for (family, style) in [
            ("IBM Plex Sans", "Regular"),
            ("IBM Plex Sans", "Medium"),
            ("IBM Plex Sans", "SemiBold"),
            ("IBM Plex Sans Hebrew", "Regular"),
            ("IBM Plex Sans Arabic", "Regular"),
            ("IBM Plex Mono Var", "Thin"),
            ("IBM Plex Mono Var", "Bold"),
        ] {
            assert!(
                !is_single_line(&face(&lib, family, style)),
                "{family} {style}"
            );
        }
    }

    #[test]
    fn the_fake_closing_line_is_dropped() {
        let lib = fixed_library();
        let f = relief(&lib);
        let em = f.font.units_per_em();

        let one = fold(&glyph(&f, '1'), em, 1.0);
        assert_eq!(one.len(), 1, "{one:?}");
        let (a, b) = (one[0][0], one[0][one[0].len() - 1]);
        let ends = [a, b];
        assert!(ends.contains(&[288.0, 0.0]), "{one:?}");
        assert!(ends.contains(&[70.0, 519.0]), "{one:?}");

        let o = fold(&glyph(&f, 'O'), em, 1.0);
        assert_eq!(o.len(), 1, "{o:?}");
        assert_eq!(o[0][0], o[0][o[0].len() - 1], "{o:?}");

        let h = glyph(&f, 'H');
        let lines = fold(&h, em, 1.0);
        let parts = contours(&h);
        assert_eq!(parts.len(), 3);
        assert_eq!(lines.len(), 3, "{lines:?}");
        for line in &lines {
            assert_ne!(line[0], line[line.len() - 1], "{line:?}");
        }
        let mut folded: Vec<f64> = lines.iter().map(|l| polyline_length(l)).collect();
        let mut halves: Vec<f64> = parts
            .iter()
            .map(|c| length(&points(c, 0.1)) / 2.0)
            .collect();
        folded.sort_by(f64::total_cmp);
        halves.sort_by(f64::total_cmp);
        for (f, h) in folded.iter().zip(&halves) {
            assert!((f - h).abs() <= 0.01 * h, "{folded:?} vs {halves:?}");
        }
    }

    #[test]
    fn an_out_and_back_glyph_folds_to_its_strokes() {
        let mut l = BezPath::new();
        l.move_to((0.0, 0.0));
        l.line_to((0.0, 700.0));
        l.line_to((0.0, 0.0));
        l.line_to((400.0, 0.0));
        l.line_to((0.0, 0.0));
        l.close_path();
        assert!(contour_is_stroke(&l));
        let lines = fold(&l, 1000, 1.0);
        let total: f64 = lines.iter().map(|l| polyline_length(l)).sum();
        assert!((total - 1100.0).abs() <= 1e-6, "{total} {lines:?}");
        for line in &lines {
            assert_ne!(line[0], line[line.len() - 1], "{line:?}");
        }
    }

    #[test]
    fn a_curved_out_and_back_glyph_folds_to_one_arc() {
        // A quarter circle of radius 500 there and back.
        let r = 500.0;
        let k = 0.552_284_749_830_793_6 * r;
        let mut arc = BezPath::new();
        arc.move_to((r, 0.0));
        arc.curve_to((r, k), (k, r), (0.0, r));
        arc.curve_to((k, r), (r, k), (r, 0.0));
        arc.close_path();
        assert!(contour_is_stroke(&arc));
        let lines = fold(&arc, 1000, 1.0);
        assert_eq!(lines.len(), 1, "{lines:?}");
        let line = &lines[0];
        assert_ne!(line[0], line[line.len() - 1]);
        let quarter = std::f64::consts::FRAC_PI_2 * r;
        let len = polyline_length(line);
        assert!(
            (len - quarter).abs() <= 0.01 * quarter,
            "{len} vs {quarter}"
        );
    }

    #[test]
    fn a_thin_filled_letter_is_not_a_stroke() {
        let mut bar = BezPath::new();
        bar.move_to((0.0, 0.0));
        bar.line_to((20.0, 0.0));
        bar.line_to((20.0, 700.0));
        bar.line_to((0.0, 700.0));
        bar.close_path();
        assert!(!contour_is_stroke(&bar));
    }

    #[test]
    fn an_empty_font_is_not_single_line() {
        // No letter at all, empty outlines, or a contour of one point.
        assert!(!verdict(|_| None));
        assert!(!verdict(|_| Some(BezPath::new())));
        assert!(!verdict(|_| {
            let mut dot = BezPath::new();
            dot.move_to((5.0, 5.0));
            dot.close_path();
            Some(dot)
        }));
        // Strokes for H, I and T only: 3 of 3 counted.
        let stroke = || {
            let mut p = BezPath::new();
            p.move_to((0.0, 0.0));
            p.line_to((0.0, 700.0));
            p.close_path();
            p
        };
        assert!(verdict(|c| "HIT".contains(c).then(stroke)));
        // Only 2 strokes are too few.
        assert!(!verdict(|c| "HI".contains(c).then(stroke)));
    }
}
