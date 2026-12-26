//! Shapes for the designs, as SVG text and as points in page mm.

use std::f64::consts::{PI, TAU};
use std::fmt::Write as _;

pub fn poly(points: &[(f64, f64)]) -> String {
    let mut d = String::new();
    for (i, (x, y)) in points.iter().enumerate() {
        let _ = write!(d, "{}{x:.3},{y:.3} ", if i == 0 { "M" } else { "L" });
    }
    d.push('Z');
    format!(r#"<path d="{d}"/>"#)
}

pub fn circle(cx: f64, cy: f64, r: f64) -> String {
    format!(r#"<circle cx="{cx:.3}" cy="{cy:.3}" r="{r:.3}"/>"#)
}

/// A 300 x 300 mm page, so the shapes keep their place on the mat.
pub fn svg(body: &str) -> String {
    format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="300mm" height="300mm" viewBox="0 0 300 300">{body}</svg>"#
    )
}

pub fn polar(cx: f64, cy: f64, r: f64, a: f64) -> (f64, f64) {
    (cx + r * a.sin(), cy - r * a.cos())
}

/// A diamond along the direction `a`, from radius `r0` to `r1`, `w` wide.
pub fn diamond(cx: f64, cy: f64, a: f64, r0: f64, r1: f64, w: f64) -> String {
    let mid = (r0 + r1) / 2.0;
    let (mx, my) = polar(cx, cy, mid, a);
    let (sx, sy) = (a.cos() * w / 2.0, a.sin() * w / 2.0);
    poly(&[
        polar(cx, cy, r0, a),
        (mx + sx, my + sy),
        polar(cx, cy, r1, a),
        (mx - sx, my - sy),
    ])
}

/// The points of an arc around (cx, cy) from angle `a0` to `a1` (radians,
/// screen angles: 0 is +x, y down), ends included.
pub fn arc(cx: f64, cy: f64, r: f64, a0: f64, a1: f64) -> Vec<(f64, f64)> {
    let n = ((a1 - a0).abs() * r / 0.5).ceil().max(4.0) as usize;
    (0..=n)
        .map(|i| {
            let a = a0 + (a1 - a0) * i as f64 / n as f64;
            (cx + r * a.cos(), cy + r * a.sin())
        })
        .collect()
}

/// A rectangle with round corners of radius `r`, clockwise on screen.
pub fn rounded_rect(x: f64, y: f64, w: f64, h: f64, r: f64) -> Vec<(f64, f64)> {
    let q = PI / 2.0;
    [
        arc(x + w - r, y + r, r, -q, 0.0),
        arc(x + w - r, y + h - r, r, 0.0, q),
        arc(x + r, y + h - r, r, q, 2.0 * q),
        arc(x + r, y + r, r, 2.0 * q, 3.0 * q),
    ]
    .concat()
}

/// A polygon with round corners: each corner of `corners` is replaced by
/// an arc of radius `r` that touches both of its edges.
pub fn round_corners(corners: &[(f64, f64)], r: f64) -> Vec<(f64, f64)> {
    let n = corners.len();
    let mut out = Vec::new();
    for i in 0..n {
        let p = corners[i];
        let a = corners[(i + n - 1) % n];
        let b = corners[(i + 1) % n];
        let unit = |(x, y): (f64, f64)| {
            let l = x.hypot(y);
            (x / l, y / l)
        };
        let u = unit((a.0 - p.0, a.1 - p.1));
        let v = unit((b.0 - p.0, b.1 - p.1));
        let half = (u.0 * v.0 + u.1 * v.1).clamp(-1.0, 1.0).acos() / 2.0;
        let along = r / half.tan();
        let bis = unit((u.0 + v.0, u.1 + v.1));
        let dist = r / half.sin();
        let c = (p.0 + bis.0 * dist, p.1 + bis.1 * dist);
        let s = (p.0 + u.0 * along, p.1 + u.1 * along);
        let e = (p.0 + v.0 * along, p.1 + v.1 * along);
        let a0 = (s.1 - c.1).atan2(s.0 - c.0);
        let mut a1 = (e.1 - c.1).atan2(e.0 - c.0);
        // The short way round: a corner arc never turns more than PI.
        while a1 - a0 > PI {
            a1 -= TAU;
        }
        while a0 - a1 > PI {
            a1 += TAU;
        }
        out.extend(arc(c.0, c.1, r, a0, a1));
    }
    out
}

/// `points` moved `d` mm inwards, each edge parallel to its original.
/// Good for the gentle shapes of this file: no edge is shorter than the
/// move and no outward curve is tighter than it.
pub fn inset(points: &[(f64, f64)], d: f64) -> Vec<(f64, f64)> {
    let n = points.len();
    let area: f64 = (0..n)
        .map(|i| {
            let (a, b) = (points[i], points[(i + 1) % n]);
            a.0 * b.1 - b.0 * a.1
        })
        .sum();
    let side = area.signum();
    let normal = |i: usize| {
        let (a, b) = (points[i], points[(i + 1) % n]);
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let l = dx.hypot(dy);
        (-dy / l * side, dx / l * side)
    };
    (0..n)
        .map(|i| {
            let (n1, n2) = (normal((i + n - 1) % n), normal(i));
            let k = d / (1.0 + n1.0 * n2.0 + n1.1 * n2.1);
            (
                points[i].0 + (n1.0 + n2.0) * k,
                points[i].1 + (n1.1 + n2.1) * k,
            )
        })
        .filter(|p| p.0.is_finite() && p.1.is_finite())
        .collect()
}

/// The pixels `#` of `rows`, `side` mm each with the top left one at `at`,
/// as the outlines around them: one closed line per border, holes too, so
/// pixels that touch are one shape. No two pixels may touch at a corner only.
pub fn pixel_outline(rows: &[&str], at: (f64, f64), side: f64) -> String {
    let set = |c: i32, r: i32| {
        r >= 0
            && c >= 0
            && rows
                .get(r as usize)
                .and_then(|row| row.as_bytes().get(c as usize))
                == Some(&b'#')
    };
    // The sides of the pixels that have no neighbour, each from one corner to
    // the next with the pixel on its right.
    let mut next = std::collections::BTreeMap::new();
    for r in 0..rows.len() as i32 {
        for c in 0..rows[0].len() as i32 {
            if !set(c, r) {
                continue;
            }
            for (there, from, to) in [
                ((c, r - 1), (c, r), (c + 1, r)),
                ((c + 1, r), (c + 1, r), (c + 1, r + 1)),
                ((c, r + 1), (c + 1, r + 1), (c, r + 1)),
                ((c - 1, r), (c, r + 1), (c, r)),
            ] {
                if !set(there.0, there.1) {
                    let twice = next.insert(from, to);
                    assert!(twice.is_none(), "pixels touch at a corner: {from:?}");
                }
            }
        }
    }
    let mm = |(c, r): (i32, i32)| (at.0 + side * f64::from(c), at.1 + side * f64::from(r));
    let mut out = String::new();
    while let Some((start, mut to)) = next.pop_first() {
        let mut corners = vec![start];
        while to != start {
            corners.push(to);
            to = next.remove(&to).unwrap();
        }
        // Only the turns stay, so a straight side is one line.
        let n = corners.len();
        let turns: Vec<(f64, f64)> = (0..n)
            .filter(|&i| {
                let (a, b, c) = (corners[(i + n - 1) % n], corners[i], corners[(i + 1) % n]);
                (b.0 - a.0, b.1 - a.1) != (c.0 - b.0, c.1 - b.1)
            })
            .map(|i| mm(corners[i]))
            .collect();
        out.push_str(&poly(&turns));
    }
    out
}
