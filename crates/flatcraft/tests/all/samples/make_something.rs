//! Make something.

use std::f64::consts::{PI, TAU};

use super::*;

pub const DESIGNS: &[Design] = &[Design::new("make-something", make_something)];

/// A ringed planet in three pieces that cut apart cleanly: the ring, the
/// ball above the ring's front and the sliver of ball below it. The ball
/// has radius `r` around (cx, cy); the ring is an elliptic band, 4 x and
/// 1.1 x the radius at its outer edge, tilted by `tilt` degrees. The ring
/// passes in front of the ball and behind it, and every piece keeps
/// `gap` mm from the others.
fn planet(cx: f64, cy: f64, r: f64, tilt: f64, gap: f64) -> String {
    let (a1, b1, a2, b2) = (2.0 * r, 0.56 * r, 1.59 * r, 0.32 * r);
    let bite = r + gap;
    // Points in the ring's frame: x along the ring, y down, 0,0 the
    // middle of the ball. `t` runs round an ellipse; 0 to PI is its
    // front half (y > 0).
    let ellipse = |a: f64, b: f64, t: f64| (a * t.cos(), b * t.sin());
    // A point of the ellipse moved `d` mm out along its normal.
    let moved = |a: f64, b: f64, t: f64, d: f64| {
        let (nx, ny) = (t.cos() / a, t.sin() / b);
        let l = nx.hypot(ny);
        (a * t.cos() + d * nx / l, b * t.sin() + d * ny / l)
    };
    // The `t` between `lo` and `hi` where `at(t)` is `radius` from the
    // middle: one end is outside that radius, the other inside.
    let cross = |at: &dyn Fn(f64) -> (f64, f64), radius: f64, mut lo: f64, mut hi: f64| {
        let out = |t: f64| {
            let (x, y) = at(t);
            x.hypot(y) > radius
        };
        let lo_out = out(lo);
        for _ in 0..60 {
            let mid = (lo + hi) / 2.0;
            if out(mid) == lo_out {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        (lo + hi) / 2.0
    };
    // From `from` to `to`, ends included, about `per` steps a radian.
    let steps = |from: f64, to: f64, per: f64| {
        let n = ((to - from).abs() * per).ceil().max(2.0) as usize;
        (0..=n).map(move |i| from + (to - from) * i as f64 / n as f64)
    };
    let angle = |(x, y): (f64, f64)| y.atan2(x);
    let circle_arc = |radius: f64, from: f64, to: f64| {
        steps(from, to, radius * 2.0)
            .map(|a| (radius * a.cos(), radius * a.sin()))
            .collect::<Vec<_>>()
    };
    // The short way round the bite from one angle to another.
    let bite_arc = |from: f64, to: f64| {
        let turn = (to - from + PI).rem_euclid(TAU) - PI;
        circle_arc(bite, from, from + turn)
    };
    let outer = |t: f64| ellipse(a1, b1, t);
    let inner = |t: f64| ellipse(a2, b2, t);
    let per = r * 2.0;
    // The ring, with the part behind the ball bitten off.
    let (ol, or) = (
        cross(&outer, bite, PI, 1.5 * PI),
        cross(&outer, bite, TAU, 1.5 * PI),
    );
    let (il, ir) = (
        cross(&inner, bite, PI, 1.5 * PI),
        cross(&inner, bite, TAU, 1.5 * PI),
    );
    let mut ring: Vec<(f64, f64)> = steps(or - TAU, ol, per).map(outer).collect();
    ring.extend(bite_arc(angle(outer(ol)), angle(inner(il))));
    ring.extend(steps(il, ir - TAU, per).map(inner));
    ring.extend(bite_arc(angle(inner(ir)), angle(outer(or))));
    // The ball above the ring's front: its top edge, then the inner edge
    // of the ring, `gap` away.
    let above = |t: f64| moved(a2, b2, t, -gap);
    let (ta, tb) = (
        cross(&above, r, 0.0, PI / 2.0),
        cross(&above, r, PI, PI / 2.0),
    );
    let mut top = circle_arc(r, angle(above(ta)), angle(above(tb)) - TAU);
    top.extend(steps(tb, ta, per).map(above));
    // The sliver below the ring's front.
    let below = |t: f64| moved(a1, b1, t, gap);
    let (tc, td) = (
        cross(&below, r, 0.0, PI / 2.0),
        cross(&below, r, PI, PI / 2.0),
    );
    let mut bottom: Vec<(f64, f64)> = steps(tc, td, per).map(below).collect();
    bottom.extend(circle_arc(r, angle(below(td)), angle(below(tc))));
    // Onto the mat: turned by the tilt, moved to the middle.
    let (sin, cos) = tilt.to_radians().sin_cos();
    let place = |pts: Vec<(f64, f64)>| {
        let mut pts: Vec<(f64, f64)> = pts
            .into_iter()
            .map(|(x, y)| (cx + x * cos - y * sin, cy + x * sin + y * cos))
            .collect();
        pts.dedup_by(|p, q| (p.0 - q.0).hypot(p.1 - q.1) < 1e-6);
        poly(&pts)
    };
    [place(ring), place(top), place(bottom)].concat()
}

/// A four-point sparkle around (cx, cy), `size` mm from tip to tip, its
/// sides curved in.
fn sparkle(cx: f64, cy: f64, size: f64) -> String {
    let h = size / 2.0;
    let k = size * 0.06;
    format!(
        r#"<path d="M{cx:.3} {t:.3} Q{a:.3} {b:.3} {r:.3} {cy:.3} Q{a:.3} {e:.3} {cx:.3} {bt:.3} Q{c:.3} {e:.3} {l:.3} {cy:.3} Q{c:.3} {b:.3} {cx:.3} {t:.3} Z"/>"#,
        t = cy - h,
        bt = cy + h,
        l = cx - h,
        r = cx + h,
        a = cx + k,
        c = cx - k,
        b = cy - k,
        e = cy + k,
    )
}

/// A five-point star around (cx, cy), `r` mm to its tips, the corners
/// rounded a little so the blade turns them cleanly.
fn star(cx: f64, cy: f64, r: f64) -> String {
    let corners: Vec<(f64, f64)> = (0..10)
        .map(|i| {
            polar(
                cx,
                cy,
                if i % 2 == 0 { r } else { r * 0.45 },
                PI / 5.0 * i as f64,
            )
        })
        .collect();
    poly(&round_corners(&corners, r * 0.06))
}

/// The words of the stencil headline, line by line.
const HEADLINE: [&str; 2] = ["DOWNLOAD AND", "MAKE SOMETHING!"];

/// The centre line text of the showcase.
const CENTRE_LINE: &str = "ONE SMALL CUT FOR A MAKER";

/// The showcase of the hero screenshot: a stencil headline held by Auto
/// bridges, two ringed planets wearing linked outlines, a little rocket,
/// a row of stars made by an Auto-copy group, a line of text drawn as
/// Centre line, on cardstock.
fn make_something(s: &Session) {
    run(s, "job.set_material", json!({ "id": "cardstock-light" }));
    // Both lines of the headline as wide as each other: each line is
    // set once, then sized to the width.
    let (left, right) = (18.0, 287.0);
    let mut lines = Vec::new();
    let mut top = 18.0;
    for line in HEADLINE {
        let id = import(
            s,
            line,
            &outlined(&words(150.0, 150.0, 30.0, 0.0, 0.0, &[line])),
        );
        let (x0, _, x1, _) = bounds(s, id);
        run(
            s,
            "object.scale",
            json!({ "ids": [id], "factor": (right - left) / (x1 - x0) }),
        );
        let (_, y0, _, y1) = bounds(s, id);
        run(
            s,
            "object.move",
            json!({ "ids": [id], "x_mm": left, "y_mm": top }),
        );
        top += y1 - y0 + 8.0;
        lines.push(id);
    }
    let headline = run(
        s,
        "object.group",
        json!({ "ids": lines, "name": "Headline" }),
    )["group_id"]
        .as_u64()
        .unwrap();
    run(
        s,
        "object.set_keep",
        json!({ "ids": [headline], "keep": "stencil" }),
    );
    // 3 mm bridges, wide enough to see at a glance.
    run(
        s,
        "object.auto_bridges",
        json!({ "ids": [headline], "width_mm": 3 }),
    );
    // Two ringed planets with their sparkles, each wearing a 3 mm
    // outline, and a little rocket on its way to them.
    let big = format!(
        "{}{}{}",
        planet(190.0, 160.0, 37.0, -16.0, 1.4),
        sparkle(126.0, 104.0, 20.0),
        sparkle(266.0, 206.0, 14.0)
    );
    let outlined_art = [
        import(s, "Ringed planet", &big),
        import(s, "Little planet", &planet(58.0, 116.0, 16.0, 18.0, 1.4)),
    ];
    import(s, "Rocket", &rocket(70.0, 178.0, 0.56, 40.0));
    for id in outlined_art {
        run(
            s,
            "object.offset",
            json!({ "ids": [id], "distance_mm": 3, "cut_original": true }),
        );
    }
    // The tagline, drawn along the middle of its letters, as wide as the
    // headline.
    let font = json!({ "family": "IBM Plex Sans", "style": "SemiBold" });
    let tagline = run(
        s,
        "object.text",
        json!({ "text": CENTRE_LINE, "font": font, "size_mm": 10, "align": "left", "draw": "centre_line", "at": { "x": left, "y": 250.5 } }),
    )["id"]
        .as_u64()
        .unwrap();
    let (x0, _, x1, _) = bounds(s, tagline);
    let size = 10.0 * (right - left) / (x1 - x0);
    run(
        s,
        "object.set_text",
        json!({ "id": tagline, "size_mm": (size * 10.0).round() / 10.0 }),
    );
    // Its first stroke starts on the headline's left edge.
    let (x0, _, _, _) = bounds(s, tagline);
    run(
        s,
        "object.move",
        json!({ "ids": [tagline], "dx_mm": left - x0 }),
    );
    // A row of stars fills the bottom, from the left margin to the right one.
    let star = import(s, "Star", &star(left + 8.0, 277.0, 8.0));
    run(
        s,
        "group.auto_copy",
        json!({ "id": star, "frame": { "x": left, "y": 267.0, "w": right - left, "h": 20.0 }, "layout": "grid", "across": "spread", "down": "middle", "spacing_mm": 6.0, "name": "Stars" }),
    );
    run(s, "object.select", json!({ "ids": [] }));
}

/// A retro rocket, nose up before the turn: a body with a round window,
/// two fins, a nozzle, a flame and three puffs of smoke, each piece
/// apart from the others. `k` scales it (1 is about 130 mm from the nose to
/// the end of the flame), `turn` turns it clockwise in degrees about
/// (cx, cy).
fn rocket(cx: f64, cy: f64, k: f64, turn: f64) -> String {
    let (sin, cos) = turn.to_radians().sin_cos();
    let at = |(x, y): (f64, f64)| {
        let (x, y) = (x * k, y * k);
        (cx + x * cos - y * sin, cy + x * sin + y * cos)
    };
    let shape = |pts: Vec<(f64, f64)>| poly(&pts.into_iter().map(at).collect::<Vec<_>>());
    let cubic = |p0: (f64, f64), p1: (f64, f64), p2: (f64, f64), p3: (f64, f64)| {
        (0..=24)
            .map(|i| {
                let t = f64::from(i) / 24.0;
                let u = 1.0 - t;
                let w = [u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t];
                (
                    w[0] * p0.0 + w[1] * p1.0 + w[2] * p2.0 + w[3] * p3.0,
                    w[0] * p0.1 + w[1] * p1.1 + w[2] * p2.1 + w[3] * p3.1,
                )
            })
            .collect::<Vec<_>>()
    };
    // The body, its nose a curve on each side.
    let mut body = cubic((0.0, -55.0), (14.0, -40.0), (18.0, -20.0), (17.0, 0.0));
    body.extend([(13.0, 35.0), (-13.0, 35.0)]);
    body.extend(cubic(
        (-17.0, 0.0),
        (-18.0, -20.0),
        (-14.0, -40.0),
        (0.0, -55.0),
    ));
    body.pop();
    let side = |y: f64| 17.0 - 4.0 * y / 35.0;
    let mut out = shape(body);
    // The gap between the pieces, in the rocket's own units: at least
    // 1.4 mm on the mat.
    let g = (1.4 / k).max(2.0);
    // The window, a round hole.
    out.push_str(&shape(arc(0.0, -18.0, 7.5, 0.0, TAU)[1..].to_vec()));
    let nozzle = 35.0 + g;
    for m in [-1.0, 1.0] {
        let fin = vec![
            (m * (side(6.0) + g), 6.0),
            (m * (34.0 + g), 32.0),
            (m * (32.0 + g), 47.0),
            (m * (side(35.0) + g + 1.0), nozzle + 5.0),
        ];
        out.push_str(&shape(round_corners(&fin, 1.0 / k)));
    }
    out.push_str(&shape(vec![
        (-9.0, nozzle),
        (9.0, nozzle),
        (11.0, nozzle + 7.0),
        (-11.0, nozzle + 7.0),
    ]));
    let f = nozzle + 7.0 + g;
    let mut flame = cubic(
        (-8.0, f),
        (-12.0, f + 11.0),
        (-4.0, f + 21.0),
        (0.0, f + 31.0),
    );
    flame.extend(cubic(
        (0.0, f + 31.0),
        (4.0, f + 21.0),
        (12.0, f + 11.0),
        (8.0, f),
    ));
    flame.pop();
    out.push_str(&shape(flame));
    let mut y = f + 31.0 + g;
    for r in [5.0, 3.8, 2.6] {
        out.push_str(&shape(arc(0.0, y + r, r, 0.0, TAU)[1..].to_vec()));
        y += 2.0 * r + g;
    }
    out
}

/// A sample shows a design only. A test pattern in it would bring the
/// test sheet guide into the Plan panel of a person who added none.
#[test]
fn the_make_something_sample_has_no_test_pattern() {
    let (_dir, s) = open("make-something");
    let st = s.lock().unwrap();
    let objects = &st.doc().document.objects;
    assert!(!objects.is_empty());
    assert!(
        objects.iter().all(|o| o.test_pattern.is_none()),
        "make-something holds a test pattern"
    );
}
