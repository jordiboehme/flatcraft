//! Night sky on glass: a panel of 200 x 250 mm in vinyl with a frame, stars,
//! a moon, the Big Dipper, mountains, hills with firs and a tent, two names
//! and a date. All of it is cut out of the panel, which stays in one piece:
//! what is weeded away lets the light through.

use std::f64::consts::PI;
use std::fmt::Write as _;

use super::*;

pub const DESIGNS: &[Design] = &[Design::new("night-sky-on-glass", night_sky)];

/// The panel's top left corner on the mat, and its size, in mm.
const LEFT: f64 = 50.0;
const TOP: f64 = 30.0;
const WIDE: f64 = 200.0;
const HIGH: f64 = 250.0;
/// The width of the drawn lines, in mm: what is weeded out of them.
const LINE: f64 = 1.6;

/// The names and the date, as they are in the example.
const NAMES: &str = "ANNA & TOM";
const DATE: &str = "14 JUNE 2024";

/// The width of the bridges that hold the middles of the letters, in mm.
const BRIDGE: f64 = 1.3;
/// The object with the edge of the panel.
const EDGE: &str = "Panel edge";

/// A point of the panel, on the mat.
fn at(u: f64, v: f64) -> (f64, f64) {
    (LEFT + u, TOP + v)
}

/// A line of [`LINE`] mm along `d`, which is given on the panel.
fn line(d: &str) -> String {
    format!(
        r##"<path d="{d}" transform="translate({LEFT} {TOP})" fill="none" stroke="#000" stroke-width="{LINE}" stroke-linejoin="miter" stroke-linecap="round"/>"##
    )
}

/// The frame: a line 8 mm inside the edge, open at the corners and in the
/// middle of each side, where the panel inside holds on to its border.
fn frame() -> String {
    let (i, r, b) = (8.0, WIDE - 8.0, HIGH - 8.0);
    let (corner, middle) = (7.0, 4.0);
    let (mx, my) = (WIDE / 2.0, HIGH / 2.0);
    let mut d = String::new();
    for (x0, y0, x1, y1) in [
        (i + corner, i, mx - middle, i),
        (mx + middle, i, r - corner, i),
        (i + corner, b, mx - middle, b),
        (mx + middle, b, r - corner, b),
        (i, i + corner, i, my - middle),
        (i, my + middle, i, b - corner),
        (r, i + corner, r, my - middle),
        (r, my + middle, r, b - corner),
    ] {
        let _ = write!(d, "M{x0} {y0}L{x1} {y1}");
    }
    line(&d)
}

/// A star of five tips, `r` mm to them.
fn star(u: f64, v: f64, r: f64) -> String {
    let (x, y) = at(u, v);
    let corners: Vec<(f64, f64)> = (0..10)
        .map(|i| {
            let r = if i % 2 == 0 { r } else { r * 0.47 };
            polar(x, y, r, PI / 5.0 * f64::from(i))
        })
        .collect();
    poly(&corners)
}

/// A twinkle of four tips, `size` mm from tip to tip, its sides curved in.
fn twinkle(u: f64, v: f64, size: f64) -> String {
    let (x, y) = at(u, v);
    let (h, k) = (size / 2.0, size * 0.07);
    format!(
        r#"<path d="M{x} {t} Q{a} {b} {r} {y} Q{a} {e} {x} {bt} Q{c} {e} {l} {y} Q{c} {b} {x} {t} Z"/>"#,
        t = y - h,
        bt = y + h,
        l = x - h,
        r = x + h,
        a = x + k,
        c = x - k,
        b = y - k,
        e = y + k,
    )
}

/// The crescent moon: a circle of 25 mm with another one bitten out of it
/// up and to the right.
fn moon() -> String {
    let (x, y) = at(148.0, 49.0);
    let (big, small) = (24.0, 20.0);
    let (bx, by) = (x + 12.0, y - 7.0);
    let (dx, dy) = (bx - x, by - y);
    let d = dx.hypot(dy);
    let along = (big * big - small * small + d * d) / (2.0 * d);
    let across = (big * big - along * along).sqrt();
    let (mx, my) = (x + dx / d * along, y + dy / d * along);
    let p = (mx + dy / d * across, my - dx / d * across);
    let q = (mx - dy / d * across, my + dx / d * across);
    let angle = |c: (f64, f64), p: (f64, f64)| (p.1 - c.1).atan2(p.0 - c.0);
    let turn = |a: f64| a.rem_euclid(2.0 * PI);
    // The long way round the big circle, from the upper horn to the lower
    // one, and back along the small circle.
    let (a0, a1) = (angle((x, y), p), angle((x, y), q));
    let mut points = arc(x, y, big, a0, a0 - turn(a0 - a1));
    let (b0, b1) = (angle((bx, by), q), angle((bx, by), p));
    let back = arc(bx, by, small, b0, b0 + turn(b1 - b0));
    points.extend(&back[1..back.len() - 1]);
    poly(&points)
}

/// The seven stars of the Big Dipper, from the end of the handle.
const DIPPER: [(f64, f64); 7] = [
    (26.0, 61.0),
    (45.0, 47.0),
    (64.0, 54.5),
    (81.0, 68.0),
    (113.0, 67.0),
    (116.0, 93.0),
    (86.0, 92.0),
];

/// Which stars of [`DIPPER`] a line joins.
const DIPPER_LINES: [(usize, usize); 7] = [(0, 1), (1, 2), (2, 3), (3, 4), (4, 5), (5, 6), (6, 3)];

fn big_dipper() -> String {
    let mut out: String = DIPPER.iter().map(|&(u, v)| star(u, v, 5.2)).collect();
    for (a, b) in DIPPER_LINES {
        let (p, q) = (DIPPER[a], DIPPER[b]);
        let (dx, dy) = (q.0 - p.0, q.1 - p.1);
        let l = dx.hypot(dy);
        // The line ends well before the stars.
        let k = 7.4 / l;
        out.push_str(&line(&format!(
            "M{:.2} {:.2}L{:.2} {:.2}",
            p.0 + dx * k,
            p.1 + dy * k,
            q.0 - dx * k,
            q.1 - dy * k
        )));
    }
    out
}

fn twinkles() -> String {
    [
        (23.0, 25.0, 13.0),
        (71.0, 23.0, 10.0),
        (106.0, 33.0, 14.0),
        (22.0, 93.0, 14.0),
        (54.0, 107.0, 10.0),
        (138.0, 92.0, 10.0),
        (174.0, 91.0, 14.0),
        (116.0, 117.0, 8.0),
        (180.0, 24.0, 8.0),
    ]
    .into_iter()
    .map(|(u, v, size)| twinkle(u, v, size))
    .collect()
}

/// The way round a fir that stands on the ground at `base`, `half` wide to
/// each side and `high`, from its left foot over the tip to its right foot.
/// Two or three tiers of branches.
fn fir(u: f64, base: f64, half: f64, high: f64, tiers: u32) -> Vec<(f64, f64)> {
    let mut left = Vec::new();
    for t in 0..tiers {
        let n = f64::from(tiers);
        let y = base - high * f64::from(t) / n * 0.92;
        let out = half * (1.0 - f64::from(t) / n * 0.55);
        left.push((u - out, y));
        if t + 1 < tiers {
            let next = base - high * f64::from(t + 1) / n * 0.92;
            left.push((u - out * 0.42, next));
        }
    }
    let mut way = left.clone();
    way.push((u, base - high));
    way.extend(left.iter().rev().map(|&(x, y)| (2.0 * u - x, y)));
    way
}

fn to(d: &mut String, points: &[(f64, f64)]) {
    for (x, y) in points {
        let _ = write!(d, "L{x:.2} {y:.2}");
    }
}

/// The far mountains. Their line stops behind the firs.
fn mountains() -> String {
    line("M15 134L30 118L49 134L82 101L113 135L138 113L151 124")
}

/// The two hills with their firs, one line from side to side.
fn hills() -> String {
    let mut d = String::from("M15 164");
    to(&mut d, &fir(27.0, 159.0, 9.0, 27.0, 3));
    to(&mut d, &fir(44.0, 153.0, 6.5, 17.0, 2));
    d.push_str("C55 148 61 146 69 146C86 146.5 100 153 112 161C124 154 134 150 148 150");
    to(&mut d, &fir(160.0, 150.0, 10.0, 33.0, 3));
    to(&mut d, &fir(178.0, 152.0, 7.0, 22.0, 2));
    d.push_str("L185 156");
    line(&d)
}

/// The near ground, which goes up into a tent with an open door.
fn tent() -> String {
    let ground = line("M15 194Q48 180 82 180L100 164L118 180Q152 180 185 194");
    let door = [at(100.0, 170.0), at(105.0, 181.0), at(95.0, 181.0)];
    format!("{ground}{}", poly(&door))
}

/// A line of text in the middle of the panel, its capitals `size` mm high
/// with their middle at `v`.
fn text(s: &Session, words: &str, size: f64, spacing: f64, v: f64) -> u64 {
    let (x, y) = at(WIDE / 2.0, v + size / 2.0);
    run(
        s,
        "object.text",
        json!({
            "text": words,
            "font": { "family": "IBM Plex Sans", "style": "SemiBold" },
            "size_mm": size,
            "letter_spacing_mm": spacing,
            "align": "centre",
            "draw": "outline",
            "at": { "x": x, "y": y },
        }),
    )["id"]
        .as_u64()
        .unwrap()
}

/// Holds the middle of every letter, as the notes say to do it: with the
/// edge hidden, else its weed border would count as one more part to hold.
fn bridges(s: &Session) {
    let edge = id_of(s, EDGE);
    run(
        s,
        "object.set_visible",
        json!({ "ids": [edge], "visible": false }),
    );
    run(s, "object.select", json!({ "ids": [] }));
    run(
        s,
        "object.auto_bridges",
        json!({ "width_mm": BRIDGE, "per_island": 1, "direction": "vertical" }),
    );
    run(
        s,
        "object.set_visible",
        json!({ "ids": [edge], "visible": true }),
    );
}

fn night_sky(s: &Session) {
    run(
        s,
        "job.set_material",
        json!({ "id": "adhesive-vinyl-permanent" }),
    );
    // The edge of the panel, and 5 mm further out the edge of the weed
    // border: peel the strip between them first.
    let panel = rounded_rect(LEFT, TOP, WIDE, HIGH, 6.0);
    let border = rounded_rect(LEFT - 5.0, TOP - 5.0, WIDE + 10.0, HIGH + 10.0, 2.0);
    import(s, EDGE, &format!("{}{}", poly(&border), poly(&panel)));
    import(s, "Frame", &frame());
    import(s, "Moon", &moon());
    import(s, "Big Dipper", &big_dipper());
    import(s, "Stars", &twinkles());
    import(s, "Mountains", &mountains());
    import(s, "Hills with firs", &hills());
    import(s, "Tent", &tent());
    text(s, NAMES, 16.0, 1.5, 209.0);
    text(s, DATE, 10.0, 2.0, 229.5);
    // Every part of the panel is a stencil: what is cut falls away and the
    // sheet stays. So Auto bridges finds the middles of the letters.
    let all: Vec<u64> = s
        .lock()
        .unwrap()
        .doc()
        .document
        .objects
        .iter()
        .map(|o| o.id.0)
        .collect();
    run(
        s,
        "object.set_keep",
        json!({ "ids": all, "keep": "stencil" }),
    );
    bridges(s);
    run(
        s,
        "document.set_notes",
        json!({ "description": DESCRIPTION, "notes": NOTES }),
    );
    run(s, "object.select", json!({ "ids": [] }));
}

const DESCRIPTION: &str = "Two names, a date and a night sky, cut from one piece of vinyl";

const NOTES: &str =
    "A night sky panel of 200 x 250 mm. What I cut out of it lets the light through.
The sky is a drawing with the Big Dipper in it. It is not the real sky of your date.
It needs a 12 x 12 inch mat.

Make it yours
1. Double-click the names and type yours in capital letters.
2. Double-click the date and type yours.
3. In the Objects list, hide Panel edge with its eye button.
4. Click an empty spot on the mat.
5. Click the small arrow next to Bridge.
6. Set Width to 1.3 mm.
7. Set Bridges per island to 1.
8. Set Direction to Vertical.
9. Click OK.
10. Show Panel edge again.

Long names
Make the name text smaller, down to 10 mm high. About 18 letters fit then.
A 5, 6 or 9 has a very fine slit in this font. Weed it gently.
B and G have one too when they are small.

Cut and weed
1. Cut the vinyl with the shiny side up.
2. Peel off the thin border strip around the panel.
3. Weed the shapes and letters with a hook.
4. Leave the small bridges in the letters.
5. Put transfer tape on the whole panel and rub it down.
6. Clean the glass with alcohol and let it dry.
7. Stick the panel on the glass and rub it down.
8. Peel the tape off slowly.
9. Put yellow paper behind the glass and the sky shines.";

/// The object of the open design with the name `name`.
fn id_of(s: &Session, name: &str) -> u64 {
    let st = s.lock().unwrap();
    let doc = &st.doc().document;
    let o = doc.objects.iter().find(|o| o.name == name);
    o.unwrap_or_else(|| panic!("no object {name}")).id.0
}

/// The lines that are not where a panel in one piece has them. The two
/// largest are the edge of the weed border and the edge of the panel; every
/// other one must be a hole right inside the panel. A line inside a hole is
/// the edge of a part that is loose.
fn loose_parts(s: &Session) -> Vec<String> {
    let blade = BladeLines::of(s);
    let size = |points: &[kurbo::Point]| {
        let first = kurbo::Rect::from_points(points[0], points[0]);
        points.iter().fold(first, |r, p| r.union_pt(*p))
    };
    let mut by_size: Vec<usize> = (0..blade.lines.len()).collect();
    let area = |i: usize| size(&blade.lines[i].points).area();
    by_size.sort_by(|&a, &b| area(b).total_cmp(&area(a)));
    let (border, panel) = (by_size[0], by_size[1]);
    let within =
        |line: usize, p: kurbo::Point| inside(std::slice::from_ref(&blade.lines[line].points), p);
    let mut loose = Vec::new();
    for (i, l) in blade.lines.iter().enumerate() {
        assert!(l.points.first() == l.points.last(), "{} is open", l.name);
        let holes_around = (0..blade.lines.len())
            .filter(|&j| j != i && j != border && j != panel && within(j, l.points[0]))
            .count();
        if i != border && i != panel && (holes_around > 0 || !within(panel, l.points[0])) {
            let at = size(&l.points).center();
            loose.push(format!("'{}' at {:.0}, {:.0}", l.name, at.x, at.y));
        }
    }
    loose
}

#[test]
fn the_night_sky_stays_one_piece() {
    let (_dir, s) = open("night-sky-on-glass");
    let loose = loose_parts(&s);
    assert!(loose.is_empty(), "{loose:#?}");
    // The panel is 200 x 250 mm.
    let (x0, y0, x1, y1) = bounds(&s, id_of(&s, EDGE));
    assert!((x1 - x0 - 210.0).abs() < 0.1 && (y1 - y0 - 260.0).abs() < 0.1);
}

/// New names and a new date: Auto bridges holds their middles again, the
/// words stay inside the frame and everything can still be weeded.
#[test]
fn other_names_and_another_date_stay_inside_and_in_one_piece() {
    let (_dir, s) = open("night-sky-on-glass");
    let (names, date) = (id_of(&s, NAMES), id_of(&s, DATE));
    let size_mm = |id: u64| {
        let (x0, _, x1, _) = bounds(&s, id);
        x1 - x0
    };
    for (who, size, when) in [
        ("BARBARA & BOB", 14.0, "3 MARCH 2028"),
        ("CHRISTINA & MARKUS", 10.0, "12 JULY 2031"),
    ] {
        run(
            &s,
            "object.set_text",
            json!({ "id": names, "text": who, "size_mm": size, "letter_spacing_mm": 0.8 }),
        );
        run(&s, "object.set_text", json!({ "id": date, "text": when }));
        bridges(&s);
        for id in [names, date] {
            assert!(
                size_mm(id) <= WIDE - 2.0 * 14.0,
                "{who}: {} wide",
                size_mm(id)
            );
        }
        let blade = BladeLines::of(&s);
        let narrow = narrow_places(&blade);
        assert!(narrow.is_empty(), "{who}: {narrow:#?}");
        let small = small_parts(&blade);
        assert!(small.is_empty(), "{who}: {small:#?}");
        let loose = loose_parts(&s);
        assert!(loose.is_empty(), "{who}: {loose:#?}");
    }
}
