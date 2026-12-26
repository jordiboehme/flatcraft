//! Workshop warning signs: nine signs in one colour of vinyl, best on a dark
//! surface. The pictures and words are cut out, so the surface shows
//! through. All drawings are made for FlatCraft; none is taken from a
//! standard.

use std::f64::consts::{PI, TAU};
use std::fmt::Write as _;

use super::*;

pub const DESIGNS: &[Design] = &[Design::new("workshop-warning-signs", warning_signs)];

/// A triangle sign: its width in mm and the radius of its corners.
const WIDE: f64 = 92.0;
const CORNER: f64 = 6.0;
/// How far inside the edge the middle of the groove runs, how wide it is,
/// and how far it is open in the middle of each side, to each way. There the
/// field with the picture holds on to the rim.
const GROOVE: f64 = 5.0;
const GROOVE_LINE: f64 = 1.8;
const OPEN: f64 = 3.2;
/// The radius of a round sign.
const ROUND: f64 = 42.0;
/// A sign with words: its width and height, and the radius of its corners.
const WORDS: (f64, f64) = (98.0, 108.0);
const WORDS_CORNER: f64 = 7.0;
/// The capitals of its large and its small words, and the way from one
/// line to the next.
const LARGE: (f64, f64) = (13.0, 17.0);
const SMALL: (f64, f64) = (8.0, 11.5);
/// The extra room after each letter.
const SPACING: f64 = 0.3;
/// The first baseline of the large and the small words, from the top.
const LARGE_AT: f64 = 59.0;
const SMALL_AT: f64 = 89.5;

type Picture = fn() -> String;

/// The shape of a sign, and where it is on the mat.
#[derive(Clone, Copy)]
enum Shape {
    /// Around the middle of the triangle.
    Triangle,
    /// Around the middle of the circle.
    Circle,
    /// From the middle of the top edge, with its large and small words.
    Words(&'static str, &'static str),
}
use Shape::{Circle, Triangle, Words};

struct Sign {
    name: &'static str,
    at: (f64, f64),
    shape: Shape,
    picture: Picture,
}

const fn sign(name: &'static str, at: (f64, f64), shape: Shape, picture: Picture) -> Sign {
    Sign {
        name,
        at,
        shape,
        picture,
    }
}

const PRINT: (&str, &str) = ("PRINT\nRUNNING", "DO NOT\nSWITCH OFF");
const CAMERA: (&str, &str) = ("CAMERA\nIN USE", "YOUR NAME,\nPHONE");

/// The signs, row by row.
const SIGNS: [Sign; 9] = [
    sign("Hot surface", (56.0, 60.2), Triangle, hot_surface),
    sign("Sharp blade", (152.4, 60.2), Triangle, sharp_blade),
    sign("Laser", (248.8, 60.2), Triangle, laser),
    sign("High voltage", (56.0, 148.2), Triangle, high_voltage),
    sign("Safety glasses", (152.4, 138.0), Circle, safety_glasses),
    sign("Moving parts", (248.8, 148.2), Triangle, moving_parts),
    sign(
        "Print running",
        (56.0, 187.0),
        Words(PRINT.0, PRINT.1),
        printer,
    ),
    sign("Ear protection", (152.4, 241.0), Circle, ear_protection),
    sign(
        "Camera in use",
        (248.8, 187.0),
        Words(CAMERA.0, CAMERA.1),
        camera,
    ),
];

fn path(d: &str) -> String {
    format!(r#"<path d="{d}"/>"#)
}

fn stroke(d: &str, width: f64) -> String {
    format!(
        r##"<path d="{d}" fill="none" stroke="#000" stroke-width="{width}" stroke-linejoin="round" stroke-linecap="round"/>"##
    )
}

fn placed(transform: &str, body: &str) -> String {
    format!(r#"<g transform="{transform}">{body}</g>"#)
}

/// From the middle of a triangle sign to its sides.
fn to_side() -> f64 {
    (WIDE - 2.0 * CORNER) / (2.0 * 3f64.sqrt()) + CORNER
}

/// The outline of a triangle sign around 0,0, moved `d` mm inwards.
fn triangle(d: f64) -> Vec<(f64, f64)> {
    let k = to_side() - d;
    let half = k * 3f64.sqrt();
    round_corners(
        &[(0.0, -2.0 * k), (half, k), (-half, k)],
        (CORNER - d).max(1.2),
    )
}

/// The groove inside a triangle: three lines around its corners, open in
/// the middle of each side.
fn groove() -> String {
    let mut ring = triangle(GROOVE);
    ring.push(ring[0]);
    let mut fine = Vec::new();
    for w in ring.windows(2) {
        let (a, b) = (w[0], w[1]);
        let n = ((a.0 - b.0).hypot(a.1 - b.1) / 0.25).ceil().max(1.0) as usize;
        for i in 0..n {
            let t = i as f64 / n as f64;
            fine.push((a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t));
        }
    }
    let k = to_side() - GROOVE;
    let middles = [
        (0.0, k),
        (k * 3f64.sqrt() / 2.0, -k / 2.0),
        (-k * 3f64.sqrt() / 2.0, -k / 2.0),
    ];
    let open = |p: &(f64, f64)| middles.iter().any(|m| (p.0 - m.0).hypot(p.1 - m.1) < OPEN);
    let start = fine.iter().position(open).unwrap();
    fine.rotate_left(start);
    let mut out = String::new();
    for part in fine.split(open).filter(|p| p.len() > 1) {
        let mut d = String::new();
        for (i, (x, y)) in part.iter().enumerate() {
            let _ = write!(d, "{}{x:.3} {y:.3}", if i == 0 { "M" } else { "L" });
        }
        out.push_str(&stroke(&d, GROOVE_LINE));
    }
    out
}

/// A thick plate with three threads of heat, the middle one higher.
fn hot_surface() -> String {
    let thread = |x: f64, top: f64| {
        let (foot, bend) = (7.0, (7.0 - top) * 0.36);
        stroke(
            &format!(
                "M{x} {foot}C{} {:.2} {} {:.2} {x} {top}",
                x - 7.0,
                foot - bend,
                x + 7.0,
                top + bend
            ),
            4.6,
        )
    };
    [
        thread(-14.0, -9.0),
        thread(0.0, -20.0),
        thread(14.0, -9.0),
        poly(&rounded_rect(-26.0, 12.5, 52.0, 6.5, 2.0)),
    ]
    .concat()
}

/// A knife that has just cut through a strip.
fn sharp_blade() -> String {
    let part = |corners: &[(f64, f64)], r: f64| poly(&round_corners(corners, r));
    // The knife lies along x, its tip at the left, its edge below.
    let handle = [(1.2, -7.2), (24.0, -7.2), (24.0, 7.2), (1.2, 7.2)];
    let blade = [(-32.0, 5.4), (-19.5, -5.4), (-1.3, -5.4), (-1.3, 5.4)];
    let knife = part(&handle, 2.4) + &part(&blade, 0.5);
    let left = [(-29.0, 14.6), (-22.8, 14.6), (-22.8, 19.4), (-29.0, 19.4)];
    let right = [(-13.6, 14.6), (29.0, 14.6), (29.0, 19.4), (-17.4, 19.4)];
    placed("translate(1.2 -1) scale(0.83) rotate(-31)", &knife)
        + &part(&left, 0.8)
        + &part(&right, 0.8)
}

/// The head of a laser cutter, its beam and the burst where it hits.
fn laser() -> String {
    let head = [
        (-6.6, -30.0),
        (6.6, -30.0),
        (6.6, -23.5),
        (3.0, -17.5),
        (-3.0, -17.5),
        (-6.6, -23.5),
    ];
    // The beam takes the place of the ray that points up.
    let mut burst = vec![(-1.8, -15.0), (1.8, -15.0)];
    burst.extend((1..24).map(|i| {
        let r = if i % 2 == 0 { 15.0 } else { 7.2 };
        polar(0.0, 6.0, r, PI / 12.0 * f64::from(i))
    }));
    poly(&round_corners(&head, 0.9)) + &poly(&burst)
}

/// A bold bolt, without the arrow tip of the official sign.
fn high_voltage() -> String {
    let bolt = [
        (6.5, -29.0),
        (-14.5, 3.0),
        (-2.5, 3.0),
        (-7.5, 21.0),
        (14.5, -7.5),
        (2.5, -7.5),
    ];
    poly(&round_corners(&bolt, 0.8))
}

/// A gear of `n` teeth around `at`, one of them towards `angle`: the radius
/// of its tips, of its valleys and of the hole in its middle.
fn gear(at: (f64, f64), n: u32, (tip, valley, hole): (f64, f64, f64), angle: f64) -> String {
    let (x, y) = at;
    let step = TAU / f64::from(n);
    let mut points = Vec::new();
    for i in 0..n {
        let a = angle + step * f64::from(i);
        points.extend([-0.19, 0.19].map(|w| {
            (
                x + tip * (a + w * step).cos(),
                y + tip * (a + w * step).sin(),
            )
        }));
        points.extend(arc(x, y, valley, a + 0.29 * step, a + 0.71 * step));
    }
    poly(&points) + &circle(x, y, hole)
}

/// Two gears, a tooth of the small one in a valley of the large one.
fn moving_parts() -> String {
    let (large, small) = ((-9.0, 6.4), (6.8, -11.2));
    let to_small = f64::atan2(small.1 - large.1, small.0 - large.0);
    gear(large, 8, (14.4, 10.8, 4.6), to_small + PI / 8.0)
        + &gear(small, 6, (9.4, 6.3, 2.9), to_small + PI)
}

/// A moustache and a beard in one, `half` wide to each side and `high`.
fn beard(y: f64, half: f64, high: f64) -> String {
    // The way from the left corner to the middle, and back below.
    let side = |s: f64| {
        [
            (s * half, y - 3.0),
            (s * half * 0.9, y + 1.0),
            (s * half * 0.7, y + 1.6),
            (s * half * 0.5, y),
            (s * half * 0.3, y - 2.8),
            (s * 3.0, y - 2.8),
            (0.0, y + 0.6),
        ]
    };
    let to = |p: &[(f64, f64)]| {
        let mut d = String::from("C");
        for (x, y) in p {
            let _ = write!(d, "{x:.2} {y:.2} ");
        }
        d
    };
    let (l, mut r) = (side(-1.0), side(1.0));
    r.reverse();
    let (cheek, chin) = (y + high * 0.55, y + high);
    path(&format!(
        "M{:.2} {:.2}{}{}{}{}{}{}Z",
        l[0].0,
        l[0].1,
        to(&l[1..4]),
        to(&l[4..7]),
        to(&r[1..4]),
        to(&r[4..7]),
        to(&[(half + 3.0, cheek), (half * 0.6, chin), (0.0, chin)]),
        to(&[(-half * 0.6, chin), (-half - 3.0, cheek), l[0]]),
    ))
}

/// Someone with a cap, a beard and large glasses, a glint in each lens.
fn safety_glasses() -> String {
    let cap = path("M-21 -20.5C-21 -40 21 -40 21 -20.5Z");
    let brim = poly(&rounded_rect(-24.0, -18.0, 48.0, 7.0, 3.0));
    // A glint is a notch from the top edge, so no part of a lens is loose.
    let glint = |x: f64| {
        [
            (x + 0.65, -7.5),
            (x - 2.95, 5.2),
            (x - 0.25, 5.2),
            (x + 3.35, -7.5),
        ]
    };
    let lens = [
        (28.5, -1.5),
        (24.0, -1.5),
        (22.0, 10.5),
        (6.8, 10.5),
        (3.2, 0.0),
    ];
    let mut glasses = vec![(-28.5, -7.5)];
    glasses.extend(glint(-15.2));
    glasses.extend(glint(13.6));
    glasses.push((28.5, -7.5));
    glasses.extend(lens);
    glasses.extend(lens.iter().rev().map(|&(x, y)| (-x, y)));
    [
        cap,
        brim,
        poly(&round_corners(&glasses, 1.2)),
        beard(18.0, 17.5, 16.5),
    ]
    .concat()
}

/// The same face with ear muffs.
fn ear_protection() -> String {
    let mut band = arc(0.0, -5.0, 32.0, PI, TAU);
    band.extend(arc(0.0, -5.0, 26.6, TAU, PI));
    [
        poly(&band),
        poly(&rounded_rect(-34.0, -2.6, 12.0, 22.0, 5.0)),
        poly(&rounded_rect(22.0, -2.6, 12.0, 22.0, 5.0)),
        path("M-20 -12.5C-20 -30 20 -30 20 -12.5Z"),
        circle(-8.5, -1.5, 2.9),
        circle(8.5, -1.5, 2.9),
        beard(13.0, 14.5, 19.0),
    ]
    .concat()
}

/// A 3D printer with a print of two layers. The frame does not touch the
/// base, so the field inside it holds on to the sign.
fn printer() -> String {
    let frame = [
        (-24.0, 30.0),
        (-24.0, 0.0),
        (24.0, 0.0),
        (24.0, 30.0),
        (19.5, 30.0),
        (19.5, 4.5),
        (-19.5, 4.5),
        (-19.5, 30.0),
    ];
    let head = [
        (-16.5, 8.0),
        (16.5, 8.0),
        (16.5, 11.5),
        (6.0, 11.5),
        (6.0, 15.5),
        (1.6, 20.0),
        (-1.6, 20.0),
        (-6.0, 15.5),
        (-6.0, 11.5),
        (-16.5, 11.5),
    ];
    [
        poly(&round_corners(&frame, 0.7)),
        poly(&round_corners(&head, 0.6)),
        poly(&rounded_rect(-7.5, 22.6, 15.0, 2.7, 0.8)),
        poly(&rounded_rect(-10.0, 27.2, 20.0, 2.8, 0.8)),
        poly(&rounded_rect(-26.0, 32.4, 52.0, 3.6, 1.6)),
    ]
    .concat()
}

/// A camera on its arm, looking down to the left.
fn camera() -> String {
    let body = poly(&rounded_rect(-17.0, -7.5, 37.0, 15.0, 2.0))
        + &poly(&rounded_rect(-27.0, -5.5, 7.6, 11.0, 1.4));
    let arm = [
        (8.0, 19.5),
        (13.5, 18.0),
        (13.5, 24.5),
        (24.0, 24.5),
        (24.0, 17.0),
        (29.0, 17.0),
        (29.0, 37.0),
        (24.0, 37.0),
        (24.0, 30.0),
        (8.0, 30.0),
    ];
    placed("translate(-3 11) rotate(-14)", &body) + &poly(&round_corners(&arm, 0.8))
}

/// Lines of capitals, centred on `x`, the first baseline at `y`.
fn text(s: &Session, words: &str, (cap, step): (f64, f64), x: f64, y: f64) -> u64 {
    run(
        s,
        "object.text",
        json!({
            "text": words,
            "font": { "family": "IBM Plex Sans", "style": "SemiBold" },
            "size_mm": cap,
            "letter_spacing_mm": SPACING,
            // A factor of the line height of the font, 1.862 of a capital.
            "line_spacing": step / (cap * 1300.0 / 698.0),
            "align": "centre",
            "draw": "outline",
            "at": { "x": x + SPACING / 2.0, "y": y },
        }),
    )["id"]
        .as_u64()
        .unwrap()
}

fn warning_signs(s: &Session) {
    run(
        s,
        "job.set_material",
        json!({ "id": "adhesive-vinyl-permanent" }),
    );
    for sign in &SIGNS {
        let (x, y) = sign.at;
        let edge = match sign.shape {
            Triangle => poly(&triangle(0.0)) + &groove(),
            Circle => circle(0.0, 0.0, ROUND),
            Words(..) => {
                let (w, h) = WORDS;
                poly(&rounded_rect(-w / 2.0, 0.0, w, h, WORDS_CORNER))
            }
        };
        let to = format!("translate({x} {y})");
        let inner = match sign.shape {
            Words(..) => " translate(0 7.5) scale(0.92)",
            _ => "",
        };
        let mut ids = vec![
            import(s, &format!("{} edge", sign.name), &placed(&to, &edge)),
            import(
                s,
                &format!("{} picture", sign.name),
                &placed(&(to + inner), &(sign.picture)()),
            ),
        ];
        if let Words(large, small) = sign.shape {
            ids.push(text(s, large, LARGE, x, y + LARGE_AT));
            ids.push(text(s, small, SMALL, x, y + SMALL_AT));
        }
        run(s, "object.group", json!({ "ids": ids, "name": sign.name }));
    }
    run(
        s,
        "document.set_notes",
        json!({ "description": DESCRIPTION, "notes": NOTES }),
    );
    run(s, "object.select", json!({ "ids": [] }));
}

const DESCRIPTION: &str = "Nine warning signs for a home workshop, cut from one colour of vinyl";

const NOTES: &str = "Nine signs for your workshop, cut from one colour of vinyl.
They look best on a dark surface, which shows through the pictures.
They are for a home workshop, not in place of the certified signs a company needs.
The pictures are made for FlatCraft. They are not the official ones.
It needs a 12 x 12 inch mat.

Put your name on the camera sign
1. On the mat, double-click YOUR NAME, PHONE. The sign is a group, so this picks the words.
2. Double-click them again. Now you can type.
3. Press Cmd+A, or Ctrl+A on Windows and Linux, to select all of it.
4. Type your name in capital letters.
5. Press Enter and type your phone number.
6. Press Esc.
About 10 letters or 11 digits fit in a line. For a few more, set Size on the right to 7 mm.
Letters and digits this small have very fine slits, most of all 5, 6, 9, B and G. Weed them gently.
A real camera needs more information than this sign has. Look up the rules where you live.

Cut only some of the signs
1. In the Objects list, point at a sign you do not need.
2. Click its eye. A hidden sign is not cut.

Cut and weed
1. Cut yellow vinyl with the shiny side up.
2. Peel off the vinyl around the signs.
3. Weed the pictures, the letters and the thin lines.
4. Leave the middles of the letters and of the two gears in place.
5. Wipe the surface with alcohol and let it dry.
6. Put transfer tape on a sign and rub it down.
7. Stick the sign on the surface and rub it down.
8. Peel the tape off slowly.

Do not stick a sign on a part that gets hot. Put it beside it.";

/// The words of the open design, one text object each, in their order.
fn texts(s: &Session) -> Vec<(u64, String)> {
    let st = s.lock().unwrap();
    let doc = &st.doc().document;
    doc.objects
        .iter()
        .filter_map(|o| Some((o.id.0, o.text.as_ref()?.string.clone())))
        .collect()
}

/// The words of the two signs, word for word, as text objects, and the name
/// of each sign in the Objects list.
#[test]
fn the_signs_say_what_they_should() {
    let (_dir, s) = open("workshop-warning-signs");
    let groups: Vec<String> = {
        let st = s.lock().unwrap();
        let doc = &st.doc().document;
        doc.groups.iter().map(|g| g.name.clone()).collect()
    };
    assert_eq!(
        groups,
        [
            "Hot surface",
            "Sharp blade",
            "Laser",
            "High voltage",
            "Safety glasses",
            "Moving parts",
            "Print running",
            "Ear protection",
            "Camera in use",
        ]
    );
    let words: Vec<String> = texts(&s)
        .iter()
        .map(|(_, t)| t.split_whitespace().collect::<Vec<_>>().join(" "))
        .collect();
    assert_eq!(
        words,
        [
            "PRINT RUNNING",
            "DO NOT SWITCH OFF",
            "CAMERA IN USE",
            "YOUR NAME, PHONE",
        ]
    );
    // Every object says which sign it belongs to, except the words, which
    // are named after themselves.
    let st = s.lock().unwrap();
    for o in st
        .doc()
        .document
        .objects
        .iter()
        .filter(|o| o.text.is_none())
    {
        assert!(groups.iter().any(|g| o.name.starts_with(g)), "{}", o.name);
    }
}

/// Nobody takes these for the certified signs, and a real camera needs more.
#[test]
fn the_notes_say_what_the_signs_are_not() {
    let (_dir, s) = open("workshop-warning-signs");
    let notes = s.lock().unwrap().doc().document.notes.clone();
    for line in [
        "They are for a home workshop, not in place of the certified signs a company needs.",
        "A real camera needs more information than this sign has.",
    ] {
        assert!(notes.contains(line), "{line}: {notes}");
    }
}

/// Each sign comes off its backing as one piece. Only the middles of the
/// letters and of the two gears are loose, and transfer tape carries them.
#[test]
fn a_sign_is_one_piece_apart_from_the_middles() {
    let (_dir, s) = open("workshop-warning-signs");
    let blade = BladeLines::of(&s);
    let lines: Vec<Vec<kurbo::Point>> = blade.lines.iter().map(|l| l.points.clone()).collect();
    // No two lines touch (another test), so a piece of vinyl starts at each
    // line that has none or an even number of lines around it.
    let mut loose: std::collections::BTreeMap<&str, usize> = std::collections::BTreeMap::new();
    let mut signs = 0;
    for (i, line) in blade.lines.iter().enumerate() {
        assert_eq!(
            line.points.first(),
            line.points.last(),
            "a line of '{}' goes round nothing",
            line.name
        );
        let around = (0..lines.len())
            .filter(|&j| j != i && inside(&lines[j..=j], line.points[0]))
            .count();
        match around {
            0 => signs += 1,
            n if n % 2 == 0 => *loose.entry(&line.name).or_default() += 1,
            _ => {}
        }
    }
    assert_eq!(signs, 9);
    let loose: Vec<(&str, usize)> = loose.into_iter().collect();
    assert_eq!(
        loose,
        [
            // A, R and A.
            ("CAMERA", 3),
            // D, O and O, and the O of OFF.
            ("DO NOT", 4),
            ("Moving parts picture", 2),
            // P and R, and the R of RUNNING.
            ("PRINT", 3),
            // O, R and A, and P and O of PHONE.
            ("YOUR NAME,", 5),
        ]
    );
}

/// A name and a phone number of their own stay inside the sign, as the
/// notes say.
#[test]
fn a_name_and_a_number_fit_on_the_camera_sign() {
    let (_dir, s) = open("workshop-warning-signs");
    let (id, _) = texts(&s).pop().unwrap();
    let (x, y) = SIGNS[8].at;
    let sign = kurbo::Rect::new(x - WORDS.0 / 2.0, y, x + WORDS.0 / 2.0, y + WORDS.1);
    let inner = sign.inflate(-4.0, -4.0);
    let set = |words: &str, cap: f64| {
        run(
            &s,
            "object.set_text",
            json!({ "id": id, "text": words, "size_mm": cap }),
        );
        let (x0, y0, x1, y1) = bounds(&s, id);
        let b = kurbo::Rect::new(x0, y0, x1, y1);
        assert_eq!(inner.union(b), inner, "{words}: {b:?} in {inner:?}");
    };
    set("MARIA BERG,\n0171 2345678", 8.0);
    set("JONAS KELLER,\n+41 71 234 56 78", 7.0);
    // Without the characters whose slits the notes name, it is as easy to
    // weed as the example.
    set("ANNA HOLM,\n0171 204 7210", 8.0);
    let blade = BladeLines::of(&s);
    let narrow = narrow_places(&blade);
    assert!(narrow.is_empty(), "{narrow:#?}");
    let small = small_parts(&blade);
    assert!(small.is_empty(), "{small:#?}");
}
