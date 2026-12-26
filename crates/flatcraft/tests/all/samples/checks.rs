//! What the checks of all samples measure.

/// The cut lines of the objects that are cut, on the mat, as points about
/// every 0.1 mm: (contour, distance along it, point). Per contour: its
/// length and the name of its object. A bridge cuts nothing (its line only
/// says where the cuts under it stop), and a text drawn as Centre line is
/// one stroke along its letters, with nothing to weed between its lines:
/// both are left out.
pub struct CutLines {
    pub points: Vec<(usize, f64, kurbo::Point)>,
    pub contours: Vec<(f64, String)>,
}

pub fn cut_lines(doc: &flatcraft_core::document::Document) -> CutLines {
    let mut points = Vec::new();
    let mut contours = Vec::new();
    let centre_line = |o: &flatcraft_core::document::Object| {
        o.text
            .as_ref()
            .is_some_and(|t| t.draw == flatcraft_core::text::Draw::CentreLine)
    };
    for o in doc
        .objects
        .iter()
        .filter(|o| o.cut_enabled && o.bridge.is_none() && !centre_line(o))
    {
        let affine = o.transform.affine(o.local_bounds);
        for cut in o.geometry.iter() {
            let mut lines: Vec<Vec<kurbo::Point>> = Vec::new();
            kurbo::flatten(affine * cut.path.clone(), 0.005, |el| match el {
                kurbo::PathEl::MoveTo(p) => lines.push(vec![p]),
                kurbo::PathEl::LineTo(p) => lines.last_mut().unwrap().push(p),
                kurbo::PathEl::ClosePath => {
                    let line = lines.last_mut().unwrap();
                    let first = line[0];
                    line.push(first);
                }
                _ => unreachable!("flatten gives lines"),
            });
            for line in lines {
                let contour = contours.len();
                let mut along = 0.0;
                let mut next = 0.0;
                for w in line.windows(2) {
                    let len = w[0].distance(w[1]);
                    while next <= along + len {
                        let t = if len > 0.0 { (next - along) / len } else { 0.0 };
                        points.push((contour, next, w[0].lerp(w[1], t)));
                        next += 0.1;
                    }
                    along += len;
                }
                contours.push((along, o.name.clone()));
            }
        }
    }
    CutLines { points, contours }
}

/// The places where cut lines come closer than 1 mm: two different lines,
/// or one line that comes back to itself after more than 2 mm along it
/// (a stroke or a gap under 1 mm wide, from about 0.6 mm long). A pointed
/// tip or notch is fine: there the line between the two places and the
/// way round enclose about a triangle, half the box of the gap times the
/// depth, where a stroke or a neck fills all of it or more. Returns, per
/// object name, the narrowest place in mm and where it is.
pub fn narrow_places(lines: &CutLines) -> std::collections::BTreeMap<String, (f64, kurbo::Point)> {
    // Where each contour's points start in `lines.points`.
    let mut starts = vec![0; lines.contours.len() + 1];
    for (i, (c, _, _)) in lines.points.iter().enumerate().rev() {
        starts[*c] = i;
    }
    starts[lines.contours.len()] = lines.points.len();
    // True when the shorter way round from point i to point j of one
    // contour is a pointed tip or notch.
    let tip = |i: usize, j: usize, c: usize| {
        let (lo, hi) = (i.min(j), i.max(j));
        let (start, end) = (starts[c], starts[c + 1]);
        let way: Vec<kurbo::Point> = if hi - lo <= (end - start) / 2 {
            (lo..=hi).map(|k| lines.points[k].2).collect()
        } else {
            (hi..end)
                .chain(start..=lo)
                .map(|k| lines.points[k].2)
                .collect()
        };
        let (p, q) = (way[0], way[way.len() - 1]);
        let pq = q - p;
        let depth = way
            .iter()
            .map(|r| {
                let t = ((*r - p).dot(pq) / pq.hypot2()).clamp(0.0, 1.0);
                r.distance(p + pq * t)
            })
            .fold(0.0, f64::max);
        let area = way
            .iter()
            .zip(way.iter().cycle().skip(1))
            .map(|(a, b)| a.x * b.y - b.x * a.y)
            .sum::<f64>()
            .abs()
            / 2.0;
        area < 0.85 * p.distance(q) * depth
    };
    let cell = |p: kurbo::Point| (p.x.floor() as i64, p.y.floor() as i64);
    let mut grid: std::collections::HashMap<(i64, i64), Vec<usize>> = Default::default();
    for (i, (_, _, p)) in lines.points.iter().enumerate() {
        grid.entry(cell(*p)).or_default().push(i);
    }
    let mut narrow = std::collections::BTreeMap::<String, (f64, kurbo::Point)>::new();
    for (i, &(c, at, p)) in lines.points.iter().enumerate() {
        let (gx, gy) = cell(p);
        for dx in -1..=1 {
            for dy in -1..=1 {
                for &j in grid.get(&(gx + dx, gy + dy)).into_iter().flatten() {
                    let (d, bt, q) = lines.points[j];
                    let gap = p.distance(q);
                    if j <= i || gap >= 1.0 {
                        continue;
                    }
                    let length = lines.contours[c].0;
                    let apart = (at - bt).abs().min(length - (at - bt).abs());
                    if d != c || (apart > 2.0 && !tip(i, j, c)) {
                        let name = &lines.contours[c].1;
                        let e = narrow.entry(name.clone()).or_insert((gap, p));
                        if gap < e.0 {
                            *e = (gap, p);
                        }
                    }
                }
            }
        }
    }
    narrow
}
