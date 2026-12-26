//! Lettering for the designs: IBM Plex Sans, outlined, its ink traps closed.

use std::fmt::Write as _;

/// The IBM Plex Sans weights FlatCraft ships (OFL-1.1), the only fonts the
/// lettering of the samples is set in.
const PLEX: [&[u8]; 3] = [
    include_bytes!("../../../../../assets/fonts/IBMPlexSans-Regular.ttf"),
    include_bytes!("../../../../../assets/fonts/IBMPlexSans-Medium.ttf"),
    include_bytes!("../../../../../assets/fonts/IBMPlexSans-SemiBold.ttf"),
];

/// Lines of IBM Plex Sans SemiBold, centred on `x`, the block of lines
/// centred on `y` (by their capital letters), `size` mm, `lead` mm from one
/// baseline to the next. `spacing` is extra space between letters, in mm.
pub fn words(x: f64, y: f64, size: f64, lead: f64, spacing: f64, lines: &[&str]) -> String {
    let mut out = String::new();
    let first = y - (lines.len() as f64 - 1.0) * lead / 2.0 + 0.349 * size;
    for (i, line) in lines.iter().enumerate() {
        let line = line.replace('&', "&amp;");
        let _ = write!(
            out,
            r#"<text x="{:.3}" y="{:.3}" font-family="IBM Plex Sans" font-weight="600" font-size="{size}" letter-spacing="{spacing}" text-anchor="middle">{line}</text>"#,
            // Letter spacing also follows the last letter: half of it
            // to the right keeps the line centred.
            x + spacing / 2.0,
            first + i as f64 * lead
        );
    }
    LETTERING.with(|l| l.borrow_mut().push(out.clone()));
    out
}

thread_local! {
    /// Every line block [`words`] made on this thread, so a test can check
    /// all the lettering of the samples.
    pub static LETTERING: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// `body` with every `<text>` turned into the outlines of its letters, as
/// paths in page mm. The samples keep no text, so they look the same on
/// every computer, whatever fonts it has.
pub fn outlined(body: &str) -> String {
    outlined_with(body, true)
}

/// [`outlined`], with the ink traps of the letters filled or not.
pub fn outlined_with(body: &str, fill: bool) -> String {
    let mut fonts = usvg::fontdb::Database::new();
    for font in PLEX {
        fonts.load_font_data(font.to_vec());
    }
    let fonts = usvg::FontdbResolver::new(move || fonts);
    let resolvers = usvg::Resolvers {
        font: &fonts,
        ..usvg::Resolvers::default()
    };
    let page = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="300" height="300" viewBox="0 0 300 300">{body}</svg>"#
    );
    let tree = usvg::Tree::from_str(&page, &usvg::Options::default(), &resolvers).unwrap();
    let mut out = String::new();
    walk(tree.root(), false, fill, &mut out);
    out
}

/// Writes the paths of `group` in page mm. The letters (`letters`) get
/// their ink traps filled, see [`fill_ink_traps`].
fn walk(group: &usvg::Group, letters: bool, fill: bool, out: &mut String) {
    use usvg::tiny_skia_path::PathSegment;
    for node in group.children() {
        match node {
            usvg::Node::Group(g) => walk(g, letters, fill, out),
            usvg::Node::Text(t) => walk(t.flattened(), fill, fill, out),
            usvg::Node::Path(p) => {
                let path = p.data().clone().transform(p.abs_transform()).unwrap();
                let mut d = String::new();
                if letters {
                    let mut bez = kurbo::BezPath::new();
                    let pt =
                        |a: usvg::tiny_skia_path::Point| kurbo::Point::new(a.x.into(), a.y.into());
                    for seg in path.segments() {
                        match seg {
                            PathSegment::MoveTo(a) => bez.move_to(pt(a)),
                            PathSegment::LineTo(a) => bez.line_to(pt(a)),
                            PathSegment::QuadTo(a, b) => bez.quad_to(pt(a), pt(b)),
                            PathSegment::CubicTo(a, b, c) => bez.curve_to(pt(a), pt(b), pt(c)),
                            PathSegment::Close => bez.close_path(),
                        }
                    }
                    for line in fill_ink_traps(&bez) {
                        for (i, q) in line.iter().enumerate() {
                            let _ = write!(
                                d,
                                "{}{:.3},{:.3}",
                                if i == 0 { "M" } else { "L" },
                                q.x,
                                q.y
                            );
                        }
                        d.push('Z');
                    }
                } else {
                    for seg in path.segments() {
                        let _ = match seg {
                            PathSegment::MoveTo(a) => write!(d, "M{:.3},{:.3}", a.x, a.y),
                            PathSegment::LineTo(a) => write!(d, "L{:.3},{:.3}", a.x, a.y),
                            PathSegment::QuadTo(a, b) => {
                                write!(d, "Q{:.3},{:.3} {:.3},{:.3}", a.x, a.y, b.x, b.y)
                            }
                            PathSegment::CubicTo(a, b, c) => write!(
                                d,
                                "C{:.3},{:.3} {:.3},{:.3} {:.3},{:.3}",
                                a.x, a.y, b.x, b.y, c.x, c.y
                            ),
                            PathSegment::Close => write!(d, "Z"),
                        };
                    }
                }
                let _ = write!(out, r#"<path d="{d}"/>"#);
            }
            usvg::Node::Image(_) => {}
        }
    }
}

/// True when `p` is inside the shape of `lines` (even-odd).
pub fn inside(lines: &[Vec<kurbo::Point>], p: kurbo::Point) -> bool {
    let mut odd = false;
    for line in lines {
        for (i, a) in line.iter().enumerate() {
            let b = line[(i + 1) % line.len()];
            if (a.y > p.y) != (b.y > p.y) && p.x < a.x + (p.y - a.y) / (b.y - a.y) * (b.x - a.x) {
                odd = !odd;
            }
        }
    }
    odd
}

/// The outlines of a line of letters as closed polylines, with the ink
/// traps filled. IBM Plex cuts small slits into some joins (in G, B and
/// many lower case letters) to soak up ink spread in print. Vinyl has no
/// ink, and a slit leaves a neck under 1 mm that tears when you weed. A
/// slit is a notch of the background into a letter, under 0.5 mm wide at
/// its mouth, at least as deep as it is wide and at most 4 mm round: it is
/// closed with a straight line across its mouth. Counters, the crotches of
/// V, W and M and open counters like the e's are wider or longer, and stay.
fn fill_ink_traps(path: &kurbo::BezPath) -> Vec<Vec<kurbo::Point>> {
    const MOUTH: f64 = 0.5;
    const ROUND: f64 = 4.0;
    const STEP: f64 = 0.05;
    // Flattened, then no segment longer than STEP.
    let mut lines: Vec<Vec<kurbo::Point>> = Vec::new();
    kurbo::flatten(path.iter(), 0.005, |el| match el {
        kurbo::PathEl::MoveTo(p) => lines.push(vec![p]),
        kurbo::PathEl::LineTo(p) => {
            let line = lines.last_mut().unwrap();
            let a = *line.last().unwrap();
            let n = (a.distance(p) / STEP).ceil().max(1.0) as usize;
            line.extend((1..=n).map(|k| a.lerp(p, k as f64 / n as f64)));
        }
        kurbo::PathEl::ClosePath => {
            let line = lines.last_mut().unwrap();
            let (a, p) = (*line.last().unwrap(), line[0]);
            let n = (a.distance(p) / STEP).ceil().max(1.0) as usize;
            line.extend((1..n).map(|k| a.lerp(p, k as f64 / n as f64)));
        }
        _ => unreachable!("flatten gives lines"),
    });
    lines.retain(|l| l.len() > 2);
    let original = lines.clone();
    let window = (ROUND / STEP * 1.5) as usize;
    for line in &mut lines {
        let n = line.len();
        // Per start point, the longest notch that starts there: (from, points round).
        let mut notches: Vec<(usize, usize)> = Vec::new();
        for i in 0..n {
            let mut round = 0.0;
            let mut longest = None;
            for k in 1..window.min(n - 1) {
                round += line[(i + k - 1) % n].distance(line[(i + k) % n]);
                if round > ROUND {
                    break;
                }
                let (p, q) = (line[i], line[(i + k) % n]);
                let chord = p.distance(q);
                if k < 2 || chord >= MOUTH || round < chord + 0.1 {
                    continue;
                }
                // A slit at least as deep as it is wide: not the round end
                // of a narrow counter, nor the wedge where two curves meet.
                let depth = (1..k)
                    .map(|m| {
                        let r = line[(i + m) % n];
                        let ab = q - p;
                        let t = ((r - p).dot(ab) / ab.hypot2()).clamp(0.0, 1.0);
                        r.distance(p + ab * t)
                    })
                    .fold(0.0, f64::max);
                if depth < chord.max(0.5) {
                    continue;
                }
                if [0.25, 0.5, 0.75]
                    .iter()
                    .any(|&t| inside(&original, p.lerp(q, t)))
                {
                    continue;
                }
                longest = Some(k);
            }
            if let Some(k) = longest {
                notches.push((i, k));
            }
        }
        // The longest notches first; a notch inside a closed one is gone.
        notches.sort_by_key(|n| std::cmp::Reverse(n.1));
        let mut skip = vec![false; n];
        let mut close = vec![None; n];
        for (i, k) in notches {
            if (0..=k).any(|m| skip[(i + m) % n] || close[(i + m) % n].is_some()) {
                continue;
            }
            for m in 1..k {
                skip[(i + m) % n] = true;
            }
            close[i] = Some((i + k) % n);
        }
        let mut next = Vec::with_capacity(n);
        for i in 0..n {
            if skip[i] {
                continue;
            }
            next.push(line[i]);
            if let Some(j) = close[i] {
                let (p, q) = (line[i], line[j]);
                let steps = (p.distance(q) / STEP).ceil().max(1.0) as usize;
                next.extend((1..steps).map(|m| p.lerp(q, m as f64 / steps as f64)));
            }
        }
        *line = next;
    }
    lines.iter().map(|l| simplify(l, 0.002)).collect()
}

/// A closed polyline with the points dropped that lie within `tol` of the
/// line between their neighbours that stay (Ramer-Douglas-Peucker).
fn simplify(line: &[kurbo::Point], tol: f64) -> Vec<kurbo::Point> {
    fn rdp(pts: &[kurbo::Point], tol: f64, out: &mut Vec<kurbo::Point>) {
        let (a, b) = (pts[0], pts[pts.len() - 1]);
        let (far, dist) = pts[1..pts.len() - 1]
            .iter()
            .enumerate()
            .map(|(i, p)| {
                let ab = b - a;
                let t = if a == b {
                    0.0
                } else {
                    ((*p - a).dot(ab) / ab.hypot2()).clamp(0.0, 1.0)
                };
                let d = p.distance(a + ab * t);
                (i + 1, d)
            })
            .fold((0, -1.0), |m, x| if x.1 > m.1 { x } else { m });
        if dist > tol {
            rdp(&pts[..=far], tol, out);
            out.pop();
            rdp(&pts[far..], tol, out);
        } else {
            out.extend([a, b]);
        }
    }
    // Split at the point farthest from the first, so both halves are open.
    let far = (0..line.len())
        .max_by(|&x, &y| {
            line[0]
                .distance(line[x])
                .total_cmp(&line[0].distance(line[y]))
        })
        .unwrap();
    let mut out = Vec::new();
    rdp(&line[..=far], tol, &mut out);
    out.pop();
    let mut back: Vec<kurbo::Point> = line[far..].to_vec();
    back.push(line[0]);
    rdp(&back, tol, &mut out);
    out.pop();
    out
}
