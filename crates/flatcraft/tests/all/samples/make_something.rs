//! Make something.

use std::f64::consts::{PI, TAU};

use super::*;

pub const DESIGNS: &[Design] = &[Design::new("make-something", make_something)];

/// The pieces of a planet, each colour for itself.
struct Planet {
    ring: String,
    ball: String,
}

/// A ringed planet in three pieces that cut apart cleanly: the ring, the
/// ball above the ring's front and the sliver of ball below it. The ball
/// has radius `r` around (cx, cy); the ring is an elliptic band, 4 x and
/// 1.1 x the radius at its outer edge, tilted by `tilt` degrees. The ring
/// passes in front of the ball and behind it, and every piece keeps
/// `gap` mm from the others.
fn planet((cx, cy): (f64, f64), r: f64, tilt: f64, gap: f64) -> Planet {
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
    Planet {
        ring: place(ring),
        ball: place(top) + &place(bottom),
    }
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

/// The coloured card. The white sheet has no colour of its own: its pen step
/// comes first, and FlatCraft would ask for the sheet again before the cut.
/// Neither has the pen, because the window fills closed lines with it, and
/// the two Os of the drawn text would be blue discs.
const BLUE: &str = "#1f3354";
const ORANGE: &str = "#e8743b";

/// The words of the stencil headline, line by line.
const HEADLINE: [&str; 2] = ["DOWNLOAD AND", "MAKE SOMETHING!"];

/// The words of the pen: a text along the middle of its letters, and how it
/// goes on by hand, with the number of its writing in `drawn/hand.txt`.
const CENTRE_LINE: &str = "ONE SMALL CUT FOR A MAKER";
const BY_HAND: (&str, usize) = ("and one giant mess on the table.", 1);

/// Left and right end of the words and the stars, mm.
const LEFT: f64 = 18.0;
const RIGHT: f64 = 287.0;

/// How far the white back stands out around a planet and the rocket, mm.
const EDGE: f64 = 3.0;

/// Where the rocket flies, its size and how far it leans, in degrees.
const ROCKET: ((f64, f64), f64, f64) = ((80.0, 176.0), 0.7, 40.0);

/// The stand: a strip that is folded in the middle and stands on its long
/// edge like an open book. The rocket sits in a slot in each half.
struct Stand {
    /// Its top left corner on the mat.
    at: (f64, f64),
    /// Length and height, mm.
    size: (f64, f64),
    /// From the fold to the middle of a slot.
    slot_at: f64,
    /// Width and depth of a slot. The card goes through it at 45 degrees,
    /// two layers of it, so it needs more than the card is thick.
    slot: (f64, f64),
}

const STAND: Stand = Stand {
    at: (199.0, 197.0),
    size: (88.0, 29.0),
    slot_at: 24.7,
    slot: (1.2, 12.0),
};

impl Stand {
    fn outline(&self) -> String {
        let ((x, y), (w, h), r) = (self.at, self.size, 4.0);
        let q = PI / 2.0;
        let mut p = arc(x + r, y + r, r, 2.0 * q, 3.0 * q);
        for side in [-1.0, 1.0] {
            let middle = x + w / 2.0 + side * self.slot_at;
            let (a, b) = (middle - self.slot.0 / 2.0, middle + self.slot.0 / 2.0);
            let bottom = y + self.slot.1;
            p.extend([(a, y), (a, bottom), (b, bottom), (b, y)]);
        }
        p.extend(arc(x + w - r, y + r, r, -q, 0.0));
        p.extend([(x + w, y + h), (x, y + h)]);
        poly(&p)
    }

    fn fold(&self) -> String {
        let x = self.at.0 + self.size.0 / 2.0;
        let (y0, y1) = (self.at.1, self.at.1 + self.size.1);
        format!(r##"<path d="M{x} {y0}V{y1}" fill="none" stroke="#000" stroke-width="0.2"/>"##)
    }
}

/// The steps in the order they run.
struct Steps {
    blue: u64,
    orange: u64,
    pen: u64,
    white: u64,
}

/// Two sheets of coloured card, then a white one that a pen draws on before
/// the blade cuts it.
fn steps(s: &Session) -> Steps {
    run(s, "job.set_material", json!({ "id": "cardstock-light" }));
    let add = |after: u64, tool: &str| {
        run(s, "steps.add", json!({ "after": after, "tool": tool }))["id"]
            .as_u64()
            .unwrap()
    };
    let set = |params: serde_json::Value| run(s, "steps.set", params);
    let blue = 1;
    let orange = add(blue, "blade");
    let pen = add(orange, "pen");
    let white = add(pen, "blade");
    set(
        json!({ "id": blue, "name": "Blue card", "colour": 1, "material_colour": BLUE,
        "mat_stays_loaded": false,
        "note": "Put the dark blue card on the mat and the blade in the holder." }),
    );
    set(
        json!({ "id": orange, "name": "Orange card", "colour": 3, "material_colour": ORANGE,
        "mat_stays_loaded": false,
        "note": "Put the orange card on the mat, in the same corner." }),
    );
    set(
        json!({ "id": pen, "name": "White card: pen", "colour": 6, "material_colour": null,
        "note": "Put the white card on the mat, in the same corner, and a pen in the holder." }),
    );
    set(
        json!({ "id": white, "name": "White card: cut out", "colour": 0, "material_colour": null,
        "note": "Put the blade in the holder. Leave the mat in the plotter." }),
    );
    Steps {
        blue,
        orange,
        pen,
        white,
    }
}

fn active(s: &Session, step: u64) {
    run(s, "steps.show", json!({ "id": step, "active": true }));
}

fn group(s: &Session, name: &str, ids: &[u64]) -> u64 {
    run(s, "object.group", json!({ "ids": ids, "name": name }))["group_id"]
        .as_u64()
        .unwrap()
}

/// A text object as wide as from [`LEFT`] to [`RIGHT`], its top at `top` or
/// its baseline at `baseline`.
fn wide_text(s: &Session, words: &str, draw: &str, top: f64) -> u64 {
    let id = run(
        s,
        "object.text",
        json!({
            "text": words, "font": { "family": "IBM Plex Sans", "style": "SemiBold" },
            "size_mm": 10, "align": "left", "draw": draw, "at": { "x": LEFT, "y": 150.0 },
        }),
    )["id"]
        .as_u64()
        .unwrap();
    let (x0, _, x1, _) = bounds(s, id);
    let size = 10.0 * (RIGHT - LEFT) / (x1 - x0);
    let size = (size * 10.0).floor() / 10.0;
    run(s, "object.set_text", json!({ "id": id, "size_mm": size }));
    let (x0, _, x1, _) = bounds(s, id);
    let x = LEFT + (RIGHT - LEFT - (x1 - x0)) / 2.0;
    run(
        s,
        "object.move",
        json!({ "ids": [id], "x_mm": x, "y_mm": top }),
    );
    id
}

fn ids_in(v: &serde_json::Value) -> Vec<u64> {
    let all = v.as_array().unwrap().iter();
    all.map(|i| i.as_u64().unwrap()).collect()
}

/// The white back of `parts`, which lie in the steps of the coloured card:
/// one outline around all of them. They are projected into the white step
/// for it and taken out again, because FlatCraft warns about every original
/// that is not cut itself. So the outline is a plain shape.
fn back(s: &Session, name: &str, parts: &[u64], white: u64) {
    let shown = run(s, "object.project", json!({ "ids": parts, "step": white }));
    let shown = ids_in(&shown["projections"]);
    let made = run(
        s,
        "object.offset",
        json!({ "ids": shown, "distance_mm": EDGE, "one_outline": true, "cut_original": false }),
    );
    let outline = ids_in(&made["created"])[0];
    run(s, "object.detach_offset", json!({ "ids": [outline] }));
    run(s, "object.delete", json!({ "ids": shown }));
    run(s, "object.rename", json!({ "id": outline, "name": name }));
    // The piece is kept, and so is the sheet around it.
    run(
        s,
        "object.set_keep",
        json!({ "ids": [outline], "keep": "both" }),
    );
}

/// Two sparkles that wear a linked outline, both cut: a sparkle to glue
/// where you like, and a frame.
fn framed_sparkles(s: &Session, body: &str) {
    let sparkles = import(s, "Sparkles", body);
    let made = run(
        s,
        "object.offset",
        json!({ "ids": [sparkles], "distance_mm": EDGE, "cut_original": true }),
    );
    let outline = ids_in(&made["created"])[0];
    run(
        s,
        "object.rename",
        json!({ "id": outline, "name": "Sparkle frames" }),
    );
}

/// The showcase: two ringed planets and a rocket in two colours of card, a
/// stand with a fold line, and a white sheet with a stencil headline held by
/// Auto bridges, a row of stars made by an Auto-copy group, a line drawn as
/// Centre line and one by hand.
fn make_something(s: &Session) {
    let steps = steps(s);
    let big = planet((200.0, 146.0), 36.0, -16.0, 1.4);
    let little = planet((57.0, 109.0), 16.0, 18.0, 1.4);
    let rocket = rocket();
    let sparkles = sparkle(128.0, 98.0, 20.0) + &sparkle(165.0, 210.0, 15.0);

    active(s, steps.blue);
    let big_ball = import(s, "Big planet", &big.ball);
    let little_ring = import(s, "Little ring", &little.ring);
    let hull = import(s, "Rocket", &rocket.hull);

    active(s, steps.orange);
    let big_ring = import(s, "Big ring", &big.ring);
    let little_ball = import(s, "Little planet", &little.ball);
    let fire = import(s, "Rocket fire", &rocket.fire);
    framed_sparkles(s, &sparkles);
    let stand = import(s, "Stand", &STAND.outline());
    let fold = import(s, "Fold line", &STAND.fold());
    run(
        s,
        "object.set_line_style",
        json!({ "ids": [fold], "style": "fold" }),
    );
    group(s, "Rocket stand", &[stand, fold]);

    active(s, steps.pen);
    wide_text(s, CENTRE_LINE, "centre_line", 234.5);
    let hand = handwrite(s, BY_HAND.0, BY_HAND.1, (100.0, 260.0), 7.0);
    let (x0, _, x1, _) = bounds(s, hand);
    let to = (LEFT + RIGHT - x0 - x1) / 2.0;
    run(s, "object.move", json!({ "ids": [hand], "dx_mm": to }));

    active(s, steps.white);
    let first = wide_text(s, HEADLINE[0], "outline", 18.0);
    let (_, _, _, bottom) = bounds(s, first);
    let second = wide_text(s, HEADLINE[1], "outline", bottom + 8.0);
    let headline = group(s, "Headline", &[first, second]);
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
    back(s, "Big planet back", &[big_ball, big_ring], steps.white);
    back(
        s,
        "Little planet back",
        &[little_ball, little_ring],
        steps.white,
    );
    back(s, "Rocket back", &[hull, fire], steps.white);
    let smoke = import(s, "Smoke", &rocket.smoke);
    // A row of stars fills the bottom, from the left margin to the right one.
    // The group leaves out every star that is nearer than its spacing to
    // another object, so there is some more room under the handwriting.
    let star = import(s, "Star", &star(LEFT + 8.0, 281.0, 8.0));
    run(
        s,
        "object.set_keep",
        json!({ "ids": [smoke, star], "keep": "stencil" }),
    );
    run(
        s,
        "group.auto_copy",
        json!({ "id": star, "frame": { "x": LEFT, "y": 271.0, "w": RIGHT - LEFT, "h": 20.0 }, "layout": "grid", "across": "spread", "down": "middle", "spacing_mm": 6.0, "name": "Stars" }),
    );
    run(
        s,
        "document.set_notes",
        json!({ "description": DESCRIPTION, "notes": NOTES }),
    );
    run(s, "object.select", json!({ "ids": [] }));
}

/// The pieces of the rocket: blue ones, orange ones, and the smoke behind it.
struct Rocket {
    hull: String,
    fire: String,
    smoke: String,
}

/// A retro rocket as [`ROCKET`] says: a body with a round window and two
/// fins, a nozzle and a flame, each piece apart from the others, and three
/// puffs of smoke. Upright its nose is at 55 units above 0,0. The fins end
/// in a straight line, which sits in the stand.
fn rocket() -> Rocket {
    let ((cx, cy), k, turn) = ROCKET;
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
    let mut hull = shape(body);
    // The gap between the pieces, in the rocket's own units: at least
    // 1.4 mm on the mat.
    let g = (1.4 / k).max(2.0);
    // The window, a round hole.
    hull.push_str(&shape(arc(0.0, -18.0, 7.5, 0.0, TAU)[1..].to_vec()));
    let nozzle = 35.0 + g;
    for m in [-1.0, 1.0] {
        let fin = vec![
            (m * (side(6.0) + g), 6.0),
            (m * (33.0 + g), 31.0),
            (m * (33.0 + g), 46.0),
            (m * (side(35.0) + g + 1.0), 46.0),
        ];
        hull.push_str(&shape(round_corners(&fin, 1.0 / k)));
    }
    let mut fire = shape(vec![
        (-9.0, nozzle),
        (9.0, nozzle),
        (11.0, nozzle + 7.0),
        (-11.0, nozzle + 7.0),
    ]);
    let f = nozzle + 7.0 + g;
    let mut flame = cubic(
        (-8.0, f),
        (-12.0, f + 8.0),
        (-4.0, f + 15.0),
        (0.0, f + 22.0),
    );
    flame.extend(cubic(
        (0.0, f + 22.0),
        (4.0, f + 15.0),
        (12.0, f + 8.0),
        (8.0, f),
    ));
    fire.push_str(&shape(flame));
    // The smoke keeps off the white back, which ends EDGE behind the flame.
    let mut smoke = String::new();
    let mut y = f + 22.0 + (EDGE + 1.8) / k;
    for r in [4.0, 3.1, 2.3] {
        smoke.push_str(&shape(arc(0.0, y + r, r, 0.0, TAU)[1..].to_vec()));
        y += 2.0 * r + 1.8 / k;
    }
    Rocket { hull, fire, smoke }
}

const DESCRIPTION: &str = "Planets and a rocket from card in two colours, a stand to fold, a line by hand and a stencil headline";

const NOTES: &str = "Two planets and a rocket from three sheets of card. The rocket stands on the table, and the sheets that are left make a picture for the wall.
Do you want to look how something is done? See Where to find it at the end.

What you need
- A 12 x 12 inch mat.
- Three sheets of card of 12 x 12 inch, 160 to 200 g: dark blue, orange and white.
- A pen with a tip of about 0.5 mm.
- Paper glue.

Cut and draw
1. Put the dark blue card on the mat with its top left corner at 0,0 of the grid.
2. Cut the step Blue card.
3. Take off the pieces and keep the sheet.
4. Put the orange card in the same corner.
5. Cut the step Orange card. Keep this sheet too.
6. Put the white card in the same corner.
7. Put in the pen and draw the step White card: pen.
8. Leave the sheet in the plotter.
9. Put in the blade and cut the step White card: cut out.
10. Take off the pieces and keep the sheet. The letters, the stars and the smoke fall out.
The small bridges in A, D and O hold the middles of the letters.

Glue the planets and the rocket
1. Take a white piece. It is the back of a planet or of the rocket.
2. Look at the mat in FlatCraft to see where each blue and orange part goes.
3. Glue the parts on, with the same white edge all around.

Fold the stand
1. Take the orange strip with the two slots.
2. Fold it in the middle, along the short cuts.
3. Open it like a book, about as wide as the corner of a sheet, and stand it on the long side without slots.
4. Push the rocket down into both slots, one slot under each fin. The flame hangs between them.
The slots are 1.2 mm wide. The two layers of the rocket fit in when each is not thicker than 0.3 mm.

Make the picture
1. Lay down the orange sheet.
2. Glue the dark blue sheet on it, corner on corner.
3. Glue the white sheet on top.
4. Glue on the two orange frames that were around the sparkles.
5. The orange sparkles themselves are for any place you like.
Now the letters and the stars are blue, and the planets and the rocket have swapped their colours.

Change the headline
1. On the mat, double-click a line of the headline. The two lines are a group, so this picks one.
2. Double-click it again. Now you can type.
3. Press Cmd+A, or Ctrl+A on Windows and Linux, to select all of it.
4. Type your words in capital letters.
5. Press Esc.
6. Is the line too long now? Set Size on the right to a smaller number.
7. Click the small arrow beside Bridge, then Auto bridges... and OK.
The line drawn as Centre line changes the same way, but it needs no bridges.

Change the handwriting
1. Click the handwriting on the mat.
2. On the right, in Handwriting, type your own words.
3. Click Apply. FlatCraft writes them by hand.
The first time FlatCraft may ask to load the handwriting for a changed word.
Do you not like how a word looks? Click Write it again for another try.
A star that has not enough room under the words is left out. Move the words up a little to get it back.

Where to find it
Click a thing on the mat or in the Objects list, then look here:
- Two colours, a pen and a blade: the steps in the Objects list. Each step has its own tool and card.
- Stencil: the headline. On the right, under Lines, Keep is set to Stencil, so the sheet stays and the letters fall out.
- Bridges: the small arrow beside Bridge, then Auto bridges...
- Outline: the frames around the sparkles. Offset draws a line around a shape and follows it. Make the sparkles larger, and their frames follow.
- White backs: made with Offset too, then Detach on the right. They are plain shapes now, so move a planet and its back together.
- Fold line: the line in the middle of the stand. On the right, under Lines, Line style is set to Fold.
- Row of stars: an Auto-copy group. Change the first star, and all the others follow.
- Thin letters: ONE SMALL CUT FOR A MAKER is a text. On the right, Draw as is set to Centre line.
- Handwriting: the words under it. On the right are its words, its size and how neat it is.";

/// The file FlatCraft 0.4.0 came with.
const OLD: &str = "make-something";

// ---------------------------------------------------------------- checks

use flatcraft_core::document::{Document, KeepMode, Tool};
use flatcraft_core::line_style::LineStyle;
use flatcraft_core::text::Draw;
use kurbo::{Affine, Point, Rect};

const ID: &str = "make-something";

fn document(s: &Session) -> Document {
    s.lock().unwrap().doc().document.clone()
}

/// The solid lines the blade cuts of the objects `name` in the step `step`,
/// counted from 0.
fn lines_of(s: &Session, step: usize, name: &str) -> Vec<Vec<Point>> {
    let id = document(s).job.steps[step].id;
    let lines = BladeLines::of(s).lines.into_iter();
    let found: Vec<_> = lines
        .filter(|l| l.step == id && l.name == name && !l.dash)
        .map(|l| {
            assert!(l.closed, "{name} has an open line");
            l.points
        })
        .collect();
    assert!(!found.is_empty(), "no {name} in step {step}");
    found
}

fn rect(points: &[Point]) -> Rect {
    let first = Rect::from_points(points[0], points[0]);
    points.iter().fold(first, |r, p| r.union_pt(*p))
}

/// How far two lines are from each other, 0 when one lies inside the other.
fn apart(a: &[Point], b: &[Point]) -> f64 {
    let holds = |a: &[Point], b: &[Point]| inside(&[a.to_vec()], b[0]);
    if holds(a, b) || holds(b, a) {
        return 0.0;
    }
    use kurbo::ParamCurveNearest as _;
    let near = |a: &[Point], b: &[Point]| {
        let to = |p: Point| {
            let lines = b.windows(2).map(|w| kurbo::Line::new(w[0], w[1]));
            lines
                .map(|l| l.nearest(p, 1e-9).distance_sq)
                .fold(f64::MAX, f64::min)
        };
        a.iter().map(|p| to(*p)).fold(f64::MAX, f64::min).sqrt()
    };
    near(a, b).min(near(b, a))
}

/// Two sheets of coloured card, then the pen and the cut on the white one,
/// which stays in the plotter between them.
#[test]
fn four_steps_on_three_sheets() {
    let (_dir, s) = open(ID);
    let doc = document(&s);
    let steps: Vec<_> = doc
        .job
        .steps
        .iter()
        .map(|x| (x.name.as_str(), x.tool, x.mat_stays_loaded))
        .collect();
    assert_eq!(
        steps,
        [
            ("Blue card", Tool::Blade, false),
            ("Orange card", Tool::Blade, false),
            ("White card: pen", Tool::Pen, true),
            ("White card: cut out", Tool::Blade, true),
        ]
    );
    assert!(
        doc.job
            .steps
            .iter()
            .all(|x| x.material_id == "cardstock-light")
    );
    // Only the coloured card has a colour.
    let colours: Vec<_> = doc.job.steps.iter().map(|x| x.material_colour).collect();
    let card = |c: &str| flatcraft_core::colour::parse_hex(c);
    assert_eq!(colours, [card(BLUE), card(ORANGE), None, None]);
    // What the app asks for before each step is true: a new sheet for the
    // first three, none for the last.
    let list = run(&s, "steps.list", json!({}));
    let asks: Vec<String> = list["steps"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x["hand_actions"].to_string())
        .collect();
    assert!(asks[1].contains("orange card"), "{}", asks[1]);
    assert!(asks[2].contains("white card") && asks[2].contains("pen"));
    assert!(asks[3].contains("blade"), "{}", asks[3]);
    for word in ["in white", "in orange", "in blue", "Take the", "Load"] {
        assert!(!asks[3].contains(word), "{}", asks[3]);
    }
    // The parts in the step of their colour.
    let names = |i: usize| -> Vec<&str> {
        let of_step = doc.objects.iter().filter(|o| o.step == doc.job.steps[i].id);
        of_step.map(|o| o.name.as_str()).collect()
    };
    assert_eq!(names(0), ["Big planet", "Little ring", "Rocket"]);
    assert_eq!(
        names(1),
        [
            "Big ring",
            "Little planet",
            "Rocket fire",
            "Sparkles",
            "Sparkle frames",
            "Stand",
            "Fold line"
        ]
    );
    let pen: Vec<_> = doc
        .objects
        .iter()
        .filter(|o| o.step == doc.job.steps[2].id)
        .collect();
    assert_eq!(pen.len(), 2);
    let centre = pen[0].text.as_ref().unwrap();
    assert_eq!(
        (centre.string.as_str(), centre.draw),
        (CENTRE_LINE, Draw::CentreLine)
    );
    assert_eq!(pen[1].handwriting.as_ref().unwrap().words(), BY_HAND.0);
}

/// The stand is folded along dashes, and they are cut while the strip is
/// still held by the sheet.
#[test]
fn the_fold_line_is_cut_in_dashes_and_before_the_outline() {
    let (_dir, s) = open(ID);
    let doc = document(&s);
    let fold = doc.objects.iter().find(|o| o.name == "Fold line").unwrap();
    assert!(matches!(fold.line_style, LineStyle::Fold { .. }));
    let st = s.lock().unwrap();
    let input = flatcraft_engine::job::JobInput::of_step(&st, fold.step).unwrap();
    let plan = flatcraft_engine::job::build_input(&input).unwrap().plan;
    let area = STAND_AREA;
    let of_stand = plan.toolpaths.iter().filter(|t| {
        let r = rect(&t.points);
        area.inflate(1.0, 1.0).union(r) == area.inflate(1.0, 1.0)
    });
    let (mut dashes, mut outlines) = (Vec::new(), Vec::new());
    for (i, t) in of_stand.enumerate() {
        let r = rect(&t.points);
        if r.width() < 0.1 {
            assert!(r.height() < 2.0, "a dash of {} mm", r.height());
            assert!(
                (r.x0 - area.center().x).abs() < 0.1,
                "not in the middle: {r:?}"
            );
            dashes.push(i);
        } else {
            outlines.push(i);
        }
    }
    assert!(dashes.len() >= 8, "{} dashes", dashes.len());
    assert_eq!(outlines.len(), 1);
    assert!(
        dashes.iter().all(|d| *d < outlines[0]),
        "{dashes:?} {outlines:?}"
    );
}

/// Where the stand lies on the mat: numbers of their own, not those the
/// stand is made with.
const STAND_AREA: Rect = Rect::new(199.0, 197.0, 287.0, 226.0);

/// The slots take the two layers of the rocket at 45 degrees and are not so
/// wide that it leans. The rocket rests on the ends of the slots with its
/// flame above the table, and it does not tip over.
#[test]
fn the_rocket_fits_into_the_stand_and_stands() {
    let (_dir, s) = open(ID);
    let strip = lines_of(&s, 1, "Stand");
    assert_eq!(strip.len(), 1, "one piece");
    let strip = &strip[0];
    let area = rect(strip);
    assert!((area.width() - 88.0).abs() < 0.02 && (area.height() - 29.0).abs() < 0.02);
    let fold = area.center().x;
    // The slots: where the outline comes down from the top edge.
    let deep: Vec<Point> = strip
        .iter()
        .copied()
        .filter(|p| p.y > area.y0 + 6.0 && p.y < area.y1 - 6.0)
        .collect();
    assert_eq!(deep.len(), 4, "two slots with two corners each: {deep:?}");
    let (wide, bottom) = (deep[0].distance(deep[1]), deep[0].y);
    assert!((deep[2].distance(deep[3]) - wide).abs() < 0.01);
    assert!(deep.iter().all(|p| (p.y - bottom).abs() < 0.01));
    let to_slot = fold - deep[0].midpoint(deep[1]).x;
    assert!((deep[2].midpoint(deep[3]).x - fold - to_slot).abs() < 0.01);

    let turn = std::f64::consts::FRAC_PI_4;
    // What a slot needs for a plate of two layers through a wall of one.
    let needs = |layer: f64| 2.0 * layer / turn.sin() + layer / turn.tan();
    assert!(needs(0.3) <= wide, "{wide} mm for {} mm", needs(0.3));
    let depth = bottom - area.y0;
    let leans = ((wide - needs(0.2)) / depth).atan().to_degrees();
    assert!(leans < 3.0, "the rocket leans {leans:.1} degrees");

    // The rocket upright, y down from its middle.
    let ((cx, cy), _, lean) = ROCKET;
    let up = Affine::rotate(-lean.to_radians()) * Affine::translate((-cx, -cy));
    let upright = |p: &Vec<Point>| -> Vec<Point> { p.iter().map(|p| up * *p).collect() };
    let back = lines_of(&s, 3, "Rocket back");
    assert_eq!(back.len(), 1, "one piece");
    let back = upright(&back[0]);
    let hull: Vec<_> = lines_of(&s, 0, "Rocket").iter().map(upright).collect();
    // The lowest point of the back at `x`: there it rests.
    let lowest = |x: f64| {
        let at = back
            .windows(2)
            .filter(|w| (w[0].x - x) * (w[1].x - x) <= 0.0);
        at.map(|w| match w[1].x - w[0].x {
            0.0 => w[0].y.max(w[1].y),
            d => w[0].y + (w[1].y - w[0].y) * (x - w[0].x) / d,
        })
        .fold(f64::MIN, f64::max)
    };
    let x = to_slot * turn.sin();
    let rests = lowest(x);
    for at in [-x - 1.5, -x, -x + 1.5, x - 1.5, x + 1.5] {
        assert!((lowest(at) - rests).abs() < 0.1, "not level at {at:.1}");
    }
    // Both layers are in the slot, but for the white edge at the bottom.
    for side in [-x, x] {
        for y in [rests - 4.0, rests - depth] {
            let covered = hull
                .iter()
                .any(|h| inside(std::slice::from_ref(h), Point::new(side, y)));
            assert!(covered, "one layer at {side:.1}, {y:.1}");
        }
    }
    let whole = rect(&back);
    let wall = area.y1 - bottom;
    let above_table = wall - (whole.y1 - rests);
    assert!(
        (1.0..4.0).contains(&above_table),
        "flame {above_table:.1} mm up"
    );
    // Its weight is about in the middle of the back. The feet reach from the
    // fold to the ends of the strip.
    let high = wall + rests - whole.center().y;
    let behind = to_slot * turn.cos();
    let ahead = (area.width() / 2.0 - to_slot) * turn.cos();
    let tips = (behind.min(ahead) / high).atan().to_degrees();
    assert!(tips > 10.0, "tips over at {tips:.1} degrees");
}

/// Every back is one piece and holds its parts with the same edge around
/// them, and no middle of a letter falls out of the white sheet.
#[test]
fn every_back_is_one_piece_and_holds_its_parts() {
    let (_dir, s) = open(ID);
    // The step, the name and the number of lines of a part.
    type Part = (usize, &'static str, usize);
    let sets: [(&str, usize, &[Part]); 4] = [
        (
            "Big planet back",
            1,
            &[(0, "Big planet", 2), (1, "Big ring", 1)],
        ),
        (
            "Little planet back",
            1,
            &[(1, "Little planet", 2), (0, "Little ring", 1)],
        ),
        ("Rocket back", 1, &[(0, "Rocket", 4), (1, "Rocket fire", 2)]),
        ("Sparkle frames", 2, &[(1, "Sparkles", 2)]),
    ];
    for (name, count, parts) in sets {
        let step = if name == "Sparkle frames" { 1 } else { 3 };
        let backs = lines_of(&s, step, name);
        assert_eq!(backs.len(), count, "{name}");
        for (step, part, count) in parts {
            let lines = lines_of(&s, *step, part);
            assert_eq!(lines.len(), *count, "{part}");
            for line in lines {
                let on = backs.iter().find(|b| inside(&[b.to_vec()], line[0]));
                let on = on.unwrap_or_else(|| panic!("{part} is not on {name}"));
                let edge = line
                    .iter()
                    .flat_map(|p| on.iter().map(|q| p.distance(*q)))
                    .fold(f64::MAX, f64::min);
                assert!(edge > 2.9, "{part}: an edge of {edge:.2} mm");
            }
        }
    }
    let doc = document(&s);
    let headline: Vec<u64> = doc
        .objects
        .iter()
        .filter(|o| HEADLINE.contains(&o.text.as_ref().map_or("", |t| &t.string)))
        .map(|o| o.id.0)
        .collect();
    assert_eq!(headline.len(), 2);
    assert_eq!(islands(&s, &headline), 0, "loose middles of letters");
}

/// How many parts of `ids` fall out, with the bridges that are there.
fn islands(s: &Session, ids: &[u64]) -> u64 {
    let white = document(s).job.steps[3].id.0.into();
    active(s, white);
    let plan = run(
        s,
        "object.auto_bridges",
        json!({ "ids": ids, "replace": false, "dry_run": true }),
    );
    plan["islands"].as_u64().unwrap()
}

/// The rule of the vinyl examples holds here too: 1 mm between two cuts, and
/// nothing smaller than 2 x 2 mm.
#[test]
fn nothing_is_thinner_than_1_mm_or_too_small_to_hold() {
    let (_dir, s) = open(ID);
    let mut blade = BladeLines::of(&s);
    for l in &mut blade.lines {
        l.limit = 1.0;
    }
    let narrow = narrow_places(&blade);
    assert!(narrow.is_empty(), "{narrow:#?}");
    let small = small_parts(&blade);
    assert!(small.is_empty(), "{small:#?}");
}

/// The three sheets that are left make the picture: what falls out of the
/// white one shows blue card without a hole, no blue part lies over an
/// orange one, and the frames of the sparkles have room.
#[test]
fn the_sheets_that_are_left_make_a_picture() {
    let (_dir, s) = open(ID);
    let doc = document(&s);
    let of = |i: usize| -> Vec<(String, Vec<Point>)> {
        let lines = BladeLines::of(&s).lines.into_iter();
        lines
            .filter(|l| l.step == doc.job.steps[i].id && !l.dash)
            .map(|l| (l.name, l.points))
            .collect()
    };
    let (blue, orange, white) = (of(0), of(1), of(3));
    for (a, p) in &blue {
        for (b, q) in &orange {
            let gap = apart(p, q);
            assert!(gap > 1.0, "{a} and {b}: {gap:.2} mm");
        }
    }
    for (a, p) in white.iter().filter(|l| !l.0.ends_with(" back")) {
        for (b, q) in &blue {
            // Room for sheets that are glued a little beside each other.
            let gap = apart(p, q);
            assert!(gap > 1.5, "{a} and {b}: {gap:.2} mm");
        }
    }
    // The frames are glued on where they are now: on white card, clear of
    // all else.
    for (_, p) in orange.iter().filter(|l| l.0 == "Sparkle frames") {
        for (a, q) in &white {
            let gap = apart(p, q);
            assert!(gap > 1.5, "a frame and {a}: {gap:.2} mm");
        }
    }
    // The pen draws on white card that stays.
    let drawn = Drawn::of(&s);
    let pen = doc.job.steps[2].id;
    let lines = drawn.lines.iter().chain(&drawn.strokes);
    for l in lines.filter(|l| drawn.objects[l.object].step == pen) {
        for (a, p) in &white {
            let gap = apart(&l.points, p);
            assert!(
                gap > 3.0,
                "{}: {gap:.2} mm to {a}",
                drawn.objects[l.object].name
            );
        }
    }
}

/// The features people look up here are really used.
#[test]
fn the_parts_are_made_with_the_features_the_notes_name() {
    let (_dir, s) = open(ID);
    let doc = document(&s);
    let keep = |name: &str| {
        let white = doc.job.steps[3].id;
        let mut found = doc
            .objects
            .iter()
            .filter(|o| o.step == white && o.name == name);
        found.next().unwrap_or_else(|| panic!("no {name}")).keep
    };
    for words in HEADLINE {
        assert_eq!(keep(words), KeepMode::Stencil);
    }
    assert_eq!(
        (keep("Star"), keep("Smoke")),
        (KeepMode::Stencil, KeepMode::Stencil)
    );
    for back in ["Big planet back", "Little planet back", "Rocket back"] {
        assert_eq!(keep(back), KeepMode::Both);
    }
    assert_eq!(doc.objects.iter().filter(|o| o.name == "Star").count(), 13);
    // Make the sparkles larger, and their frames follow.
    let find = |step: usize, name: &str| {
        let step = doc.job.steps[step].id;
        let mut all = doc.objects.iter();
        all.find(|o| o.step == step && o.name == name).unwrap().id.0
    };
    let (sparkles, frames) = (find(1, "Sparkles"), find(1, "Sparkle frames"));
    run(
        &s,
        "object.scale",
        json!({ "ids": [sparkles], "factor": 1.1 }),
    );
    let (inner, frame) = (bounds(&s, sparkles), bounds(&s, frames));
    // The tips are sharp, so the round frame ends 3 mm after them.
    assert!(
        (inner.0 - frame.0 - 3.0).abs() < 0.05,
        "{inner:?} {frame:?}"
    );
    assert!(
        (frame.3 - inner.3 - 3.0).abs() < 0.05,
        "{inner:?} {frame:?}"
    );
}

/// What the notes say about a new headline: type, then Auto bridges for the
/// whole step.
#[test]
fn a_new_headline_gets_its_bridges() {
    let (_dir, s) = open(ID);
    let doc = document(&s);
    let line = doc
        .objects
        .iter()
        .find(|o| o.name == HEADLINE[1])
        .unwrap()
        .id
        .0;
    run(
        &s,
        "object.set_text",
        json!({ "id": line, "text": "BAKE A ROBOT!" }),
    );
    assert!(islands(&s, &[line]) > 0, "new letters, old bridges");
    run(&s, "object.select", json!({ "ids": [line] }));
    run(&s, "object.auto_bridges", json!({}));
    assert_eq!(islands(&s, &[line]), 0);
    let st = s.lock().unwrap();
    let step = doc.job.steps[3].id;
    let input = flatcraft_engine::job::JobInput::of_step(&st, step).unwrap();
    let warnings = flatcraft_engine::job::build_input(&input).unwrap().warnings;
    assert!(warnings.is_empty(), "{warnings:?}");
}

/// The card and the notes speak only of what is in the file.
#[test]
fn the_card_and_the_notes_say_what_is_there() {
    let (_dir, s) = open(ID);
    let doc = document(&s);
    let (card, _) = cards::file(ID).unwrap();
    let hint = card.hint();
    assert_eq!(card.title, "Make something");
    assert_eq!(
        card.sentence,
        "Ringed planets, a rocket and a stencil headline - FlatCraft's best tricks on one mat. Ignition!"
    );
    let notes = &doc.notes;
    let has_bridge = doc.objects.iter().any(|o| o.bridge.is_some());
    let has_offset = doc.objects.iter().any(|o| o.offset.is_some());
    let has_pattern = doc.objects.iter().any(|o| o.test_pattern.is_some());
    let has_hand = doc.objects.iter().any(|o| o.handwriting.is_some());
    let has_linked = doc.objects.iter().any(|o| o.link_group.is_some());
    let draws_centre = doc
        .objects
        .iter()
        .any(|o| o.text.as_ref().is_some_and(|t| t.draw == Draw::CentreLine));
    let has_fold = doc
        .objects
        .iter()
        .any(|o| matches!(o.line_style, LineStyle::Fold { .. }));
    let stencil = doc.objects.iter().any(|o| o.keep == KeepMode::Stencil);
    let copies = doc
        .groups
        .iter()
        .any(|g| g.name == "Stars" && g.auto_arrange.is_some());
    let named = |name: &str| {
        doc.objects
            .iter()
            .any(|o| o.name.to_lowercase().contains(name))
    };
    let steps = doc.job.steps.len();
    let there = [
        ("test", has_pattern),
        ("peel", has_pattern),
        ("vinyl", false),
        ("tear", false),
        ("weed", false),
        ("mirror", false),
        ("bridge", has_bridge),
        ("offset", has_offset),
        ("handwriting", has_hand),
        ("centre line", draws_centre),
        ("fold", has_fold),
        ("stencil", stencil),
        ("auto-copy", copies && has_linked),
        ("rocket", named("rocket")),
        ("planet", named("planet")),
        ("stand", named("stand")),
        ("sparkle", named("sparkle")),
        ("smoke", named("smoke")),
        ("star", named("star")),
        ("four steps", steps == 4),
    ];
    for (what, text) in [
        ("hint", hint.as_str()),
        ("sentence", card.sentence),
        ("notes", notes),
    ] {
        let text = text.to_lowercase();
        for (word, is_there) in there {
            assert!(
                is_there || !text.contains(word),
                "{what}: {word} is not in the file"
            );
        }
        for claim in ["i cut it", "i built it", "tried", "tested", "\u{2014}"] {
            assert!(!text.contains(claim), "{what}: {claim}");
        }
    }
    // The other way round: every trick is in the card and in the notes.
    for (in_card, in_notes) in [
        ("stencil", "bridge"),
        ("linked frames", "offset"),
        ("pen writing", "handwriting"),
        ("pen writing", "centre line"),
        ("folded", "fold"),
        ("stencil", "stencil"),
        ("copied stars", "auto-copy"),
        ("stand", "stand"),
    ] {
        let (hint, notes) = (hint.to_lowercase(), notes.to_lowercase());
        assert!(hint.contains(in_card), "hint: no {in_card}");
        assert!(notes.contains(in_notes), "notes: no {in_notes}");
    }
    for step in &doc.job.steps {
        assert!(
            notes.contains(&format!("the step {}.", step.name)),
            "{}",
            step.name
        );
    }
    assert!(notes.contains(CENTRE_LINE));
}

#[test]
fn it_opens_without_a_handwriting_model() {
    check_file_opens_without_a_model(ID, BY_HAND.0);
}

/// A project somebody made from the example of 0.4.0 opens as it was, plans
/// and can be saved.
#[test]
fn a_project_from_the_old_example_still_opens() {
    let old = old_samples::old_file(OLD);
    let (_dir, s) = open_file(&old, "My rocket");
    let doc = document(&s);
    assert_eq!(doc.job.steps.len(), 1);
    let names: Vec<_> = doc.objects.iter().map(|o| o.name.as_str()).collect();
    for name in [
        "Ringed planet",
        "Ringed planet outline",
        "Little planet outline",
        "Rocket",
    ] {
        assert!(names.contains(&name), "{names:?}");
    }
    assert_eq!(names.iter().filter(|n| **n == "Star").count(), 13);
    let old = flatcraft_core::project::Archive::from_bytes(&old).unwrap();
    assert_eq!(
        old.project["objects"].as_array().unwrap().len(),
        names.len()
    );
    let job = flatcraft_engine::job::build(&s.lock().unwrap()).unwrap();
    assert!(!job.plan.toolpaths.is_empty());
    assert!(job.warnings.is_empty(), "{:?}", job.warnings);
    let saved = flatcraft_core::project::to_archive(&doc, None)
        .unwrap()
        .to_bytes()
        .unwrap();
    let (_dir, again) = open_file(&saved, "My rocket");
    assert_eq!(document(&again).objects.len(), names.len());
}

/// A sample shows a design only. A test pattern in it would bring the
/// test sheet guide into the Plan panel of a person who added none.
#[test]
fn the_make_something_sample_has_no_test_pattern() {
    let (_dir, s) = open(ID);
    let objects = document(&s).objects;
    assert!(!objects.is_empty());
    assert!(
        objects.iter().all(|o| o.test_pattern.is_none()),
        "make-something holds a test pattern"
    );
}
