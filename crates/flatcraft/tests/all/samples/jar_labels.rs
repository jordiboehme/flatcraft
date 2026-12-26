//! Kitchen jar labels: nine labels of 88 x 62 mm in vinyl, each with a
//! picture and a name of its own. Picture and name are cut out of the label,
//! so the jar shows through.

use std::f64::consts::{PI, TAU};
use std::fmt::Write as _;

use super::*;

pub const DESIGNS: &[Design] = &[Design::new("kitchen-jar-labels", jar_labels)];

/// The size of a label, mm.
const WIDE: f64 = 88.0;
const HIGH: f64 = 62.0;
/// The gaps between the labels on the mat, and the top left corner of the
/// first one.
const GAP: (f64, f64) = (6.0, 9.0);
const FIRST: (f64, f64) = (12.0, 48.0);
/// The height of the capitals of the names, and the extra room after each
/// letter.
const CAP: f64 = 8.0;
const SPACING: f64 = 0.3;
/// The top of the capitals, from the top of the label.
const NAME_TOP: f64 = 41.0;
/// The width of the groove, and of the thinnest lines of the pictures
/// before they are scaled, mm. Both stay above the width under which a line
/// is cut as one slit (1.5 mm with the usual blade).
const GROOVE_LINE: f64 = 1.6;
const LINE: f64 = 1.8;
/// How large the pictures are drawn, of their drawing in this file.
const ART: f64 = 0.9;
/// How far inside the edge the groove runs, mm.
const GROOVE: f64 = 3.6;

/// The nine names and their pictures, in the order on the mat. A picture is
/// drawn around 0,0, the middle of its place on the label.
/// Draws a picture around 0,0.
type Picture = fn() -> String;

const LABELS: [(&str, Picture); 9] = [
    ("COFFEE", cup),
    ("FLOUR", wheat),
    ("PASTA", farfalle),
    ("RICE", bowl),
    ("HONEY", honeycomb),
    ("TEA", leaf),
    ("SALT", shaker),
    ("OATS", oats),
    ("NUTS", acorn),
];

/// A label with scooped corners, its top left corner at 0,0, moved `d` mm
/// inwards.
fn label(d: f64) -> Vec<(f64, f64)> {
    let r = 7.0 + d;
    let (x0, y0, x1, y1) = (d, d, WIDE - d, HIGH - d);
    let q = PI / 2.0;
    let mut points: Vec<(f64, f64)> = [
        arc(WIDE, 0.0, r, 2.0 * q, q),
        arc(WIDE, HIGH, r, -q, -2.0 * q),
        arc(0.0, HIGH, r, 0.0, -q),
        arc(0.0, 0.0, r, q, 0.0),
    ]
    .concat()
    .into_iter()
    .map(|(x, y)| (x.clamp(x0, x1), y.clamp(y0, y1)))
    .collect();
    points.dedup_by(|a, b| (a.0 - b.0).hypot(a.1 - b.1) < 1e-6);
    points
}

/// A cut line of [`LINE`] mm, `width` to change it, along `d`.
fn stroke(d: &str, width: f64) -> String {
    format!(
        r##"<path d="{d}" fill="none" stroke="#000" stroke-width="{width}" stroke-linejoin="round" stroke-linecap="round"/>"##
    )
}

/// The outline of the label and the groove inside it, open in the middle of
/// the top and the bottom, where the inner field holds on to the rim.
fn frame() -> String {
    let mut groove = label(GROOVE);
    groove.push(groove[0]);
    // The points along the groove, close together, without those in the
    // openings; what is left are two halves.
    let mut fine = Vec::new();
    for w in groove.windows(2) {
        let (a, b) = (w[0], w[1]);
        let n = ((a.0 - b.0).hypot(a.1 - b.1) / 0.5).ceil().max(1.0) as usize;
        for k in 0..n {
            let t = k as f64 / n as f64;
            fine.push((a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t));
        }
    }
    let open = |p: &(f64, f64)| (p.0 - WIDE / 2.0).abs() < 4.0;
    let start = fine.iter().position(open).unwrap();
    fine.rotate_left(start);
    let mut out = poly(&label(0.0));
    for half in fine.split(open).filter(|h| h.len() > 1) {
        let mut d = String::new();
        for (i, (x, y)) in half.iter().enumerate() {
            let _ = write!(d, "{}{x:.3} {y:.3}", if i == 0 { "M" } else { "L" });
        }
        out.push_str(&stroke(&d, GROOVE_LINE));
    }
    out
}

fn path(d: &str) -> String {
    format!(r#"<path d="{d}"/>"#)
}

/// A cup on its saucer with two threads of steam. The handle is open at the
/// bottom, so nothing is cut loose inside it.
fn cup() -> String {
    let mut body = vec![(-11.0, -3.0), (6.0, -3.0)];
    // The handle: out and round, then back along its inside.
    body.extend(arc(6.0, 4.0, 7.2, -1.45, 1.15));
    body.extend(arc(6.0, 4.0, 4.0, 1.15, -1.3));
    body.push((6.0, 0.1));
    body.push((6.0, 4.0));
    body.extend(arc(-2.5, 4.0, 8.5, 0.0, PI / 2.0));
    body.extend(arc(-2.5, 4.0, 8.5, PI / 2.0, PI));
    body.dedup_by(|a, b| (a.0 - b.0).hypot(a.1 - b.1) < 1e-6);
    let saucer = rounded_rect(-13.0, 14.0, 24.0, 2.6, 1.3);
    format!(
        "{}{}{}{}",
        poly(&body),
        poly(&saucer),
        stroke("M-6 -6C-8 -8.5 -4 -10 -6 -13", LINE),
        stroke("M1 -6C-1 -8.5 3 -10 1 -13", LINE),
    )
}

/// A grain: an almond from `a` to `b`, `w` mm wide.
fn grain(a: (f64, f64), b: (f64, f64), w: f64) -> String {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let l = dx.hypot(dy);
    let (nx, ny) = (-dy / l * w, dx / l * w);
    let (mx, my) = ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0);
    path(&format!(
        "M{:.2} {:.2}Q{:.2} {:.2} {:.2} {:.2}Q{:.2} {:.2} {:.2} {:.2}Z",
        a.0,
        a.1,
        mx + nx,
        my + ny,
        b.0,
        b.1,
        mx - nx,
        my - ny,
        a.0,
        a.1
    ))
}

/// An ear of wheat: a stem, three grains on each side and one on top.
fn wheat() -> String {
    let mut out = grain((0.0, -15.0), (0.0, -6.0), 5.2);
    for (i, y) in [-4.5, 3.0, 10.5].into_iter().enumerate() {
        let spread = 1.0 + 0.05 * i as f64;
        for side in [-1.0, 1.0] {
            out.push_str(&grain(
                (side * 2.6, y + 1.5),
                (side * 9.2 * spread, y - 5.0),
                4.0,
            ));
        }
    }
    out.push_str(&stroke("M0 -3.5L0 16", 1.8));
    out
}

/// A bow of pasta: two wings with pinked edges and the knot between them.
fn farfalle() -> String {
    let wing = |s: f64| {
        let pts = [
            (3.6, -3.6),
            (14.5, -10.0),
            (13.2, -6.6),
            (15.0, -3.3),
            (13.2, 0.0),
            (15.0, 3.3),
            (13.2, 6.6),
            (14.5, 10.0),
            (3.6, 3.6),
        ];
        poly(&round_corners(&pts.map(|(x, y)| (s * x, y)), 0.5))
    };
    let knot = rounded_rect(-2.0, -5.0, 4.0, 10.0, 1.5);
    format!("{}{}{}", wing(-1.0), poly(&knot), wing(1.0))
}

/// A bowl of rice with a pair of chopsticks.
fn bowl() -> String {
    let mut body = vec![(-13.0, 3.0)];
    body.extend([(13.0, 3.0)]);
    body.extend(
        arc(0.0, 3.0, 13.0, 0.0, PI)
            .into_iter()
            .map(|(x, y)| (x, 3.0 + (y - 3.0) * 0.82))
            .skip(1),
    );
    body.pop();
    let foot = rounded_rect(-5.5, 15.2, 11.0, 2.4, 1.0);
    let mut rice = vec![(-12.0, 0.8)];
    rice.extend(
        arc(0.0, 0.8, 12.0, PI, TAU)
            .into_iter()
            .map(|(x, y)| (x, 0.8 + (y - 0.8) * 0.62)),
    );
    rice.push((12.0, 0.8));
    rice.dedup_by(|a, b| (a.0 - b.0).hypot(a.1 - b.1) < 1e-6);
    format!(
        "{}{}{}{}{}",
        poly(&body),
        poly(&foot),
        poly(&rice),
        stroke("M3 -10.2L13 -15", LINE),
        stroke("M7 -8L16.5 -11.5", LINE),
    )
}

/// Three cells of a honeycomb and a drop of honey below them.
fn honeycomb() -> String {
    let cell = |x: f64, y: f64| {
        let corners: Vec<(f64, f64)> = (0..6)
            .map(|i| polar(x, y, 7.4, PI / 3.0 * f64::from(i)))
            .collect();
        poly(&round_corners(&corners, 0.8))
    };
    // The cells stand 1.8 mm apart.
    let r = 7.4 * (PI / 6.0).cos();
    let step = 2.0 * r + 1.8;
    format!(
        "{}{}{}",
        cell(0.0, -7.0),
        cell(-step / 2.0, -7.0 + step * (PI / 3.0).sin()),
        cell(step / 2.0, -7.0 + step * (PI / 3.0).sin()),
    )
}

/// A tea leaf, its middle rib left standing from the stalk to the tip.
fn leaf() -> String {
    // Both halves, drawn upright, then turned.
    let turn = |d: &str| format!(r#"<path d="{d}" transform="rotate(42)"/>"#);
    format!(
        "{}{}{}",
        turn("M-0.9 -14.5C-9 -9 -13 1 -8 8C-6 10.5 -3.5 11.5 -0.9 11.5Z"),
        turn("M0.9 -14.5C9 -9 13 1 8 8C6 10.5 3.5 11.5 0.9 11.5Z"),
        format_args!(
            r##"<path d="M0 14L0 18" transform="rotate(42)" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round"/>"##
        ),
    )
}

/// A salt shaker with its cap and three grains falling into it.
fn shaker() -> String {
    let body = [(-6.5, -1.0), (6.5, -1.0), (9.5, 17.0), (-9.5, 17.0)];
    let mut cap = vec![(-7.0, -3.2)];
    cap.extend(
        arc(0.0, -3.2, 7.0, PI, TAU)
            .into_iter()
            .map(|(x, y)| (x, -3.2 + (y + 3.2) * 0.8))
            .skip(1),
    );
    cap.dedup_by(|a, b| (a.0 - b.0).hypot(a.1 - b.1) < 1e-6);
    let dots: String = [(-5.0, -13.0), (0.0, -15.0), (5.0, -13.0)]
        .into_iter()
        .map(|(x, y)| circle(x, y, 1.5))
        .collect();
    format!("{}{}{dots}", poly(&round_corners(&body, 1.5)), poly(&cap))
}

/// Three oat flakes, each with its crease, fanned out above a short stalk.
fn oats() -> String {
    let flake = |x: f64, y: f64, turn: f64| {
        format!(
            r#"<g transform="translate({x} {y}) rotate({turn})"><path d="M-0.7 -9C-4 -7 -6 -3 -6 1C-6 5 -4 8 -0.7 9C-1.8 3 -1.8 -3 -0.7 -9Z"/><path d="M0.7 -9C4 -7 6 -3 6 1C6 5 4 8 0.7 9C1.8 3 1.8 -3 0.7 -9Z"/></g>"#
        )
    };
    format!(
        "{}{}{}{}",
        flake(0.0, -7.5, 0.0),
        flake(-12.0, 3.5, -40.0),
        flake(12.0, 3.5, 40.0),
        stroke("M0 5L0 15", 2.0),
    )
}

/// An acorn: cup, stalk and nut.
fn acorn() -> String {
    let cup = path("M-12 -2C-12 -13 12 -13 12 -2Q12 0 10 0L-10 0Q-12 0 -12 -2Z");
    let nut = path("M-9.5 2L9.5 2C9.5 10 4 14 0 17C-4 14 -9.5 10 -9.5 2Z");
    format!(
        "{cup}{nut}{}",
        stroke("M0 -12.8C0 -14.2 1 -15 2.5 -15.4", 2.0)
    )
}

/// The top left corner of label `i`.
fn place(i: usize) -> (f64, f64) {
    let (col, row) = ((i % 3) as f64, (i / 3) as f64);
    (
        FIRST.0 + col * (WIDE + GAP.0),
        FIRST.1 + row * (HIGH + GAP.1),
    )
}

fn moved(x: f64, y: f64, body: &str) -> String {
    format!(r#"<g transform="translate({x} {y})">{body}</g>"#)
}

/// "Coffee" for COFFEE: the names of the groups and the pictures.
fn titled(name: &str) -> String {
    let mut chars = name.chars();
    let first: String = chars.by_ref().take(1).collect();
    first + &chars.as_str().to_lowercase()
}

fn jar_labels(s: &Session) {
    run(
        s,
        "job.set_material",
        json!({ "id": "adhesive-vinyl-permanent" }),
    );
    for (i, (name, picture)) in LABELS.into_iter().enumerate() {
        let (x, y) = place(i);
        let what = titled(name);
        let rim = import(s, &format!("{what} label"), &moved(x, y, &frame()));
        let art = import(
            s,
            &format!("{what} picture"),
            &moved(
                x + WIDE / 2.0,
                y + 22.3,
                &format!(r#"<g transform="scale({ART})">{}</g>"#, picture()),
            ),
        );
        let text = run(
            s,
            "object.text",
            json!({
                "text": name,
                "font": { "family": "IBM Plex Sans", "style": "SemiBold" },
                "size_mm": CAP,
                "letter_spacing_mm": SPACING,
                "align": "centre",
                "draw": "outline",
                "at": { "x": x + WIDE / 2.0 + SPACING / 2.0, "y": y + NAME_TOP + CAP },
            }),
        )["id"]
            .as_u64()
            .unwrap();
        run(
            s,
            "object.group",
            json!({ "ids": [rim, art, text], "name": format!("{what} jar") }),
        );
    }
    run(
        s,
        "document.set_notes",
        json!({ "description": DESCRIPTION, "notes": NOTES }),
    );
    run(s, "object.select", json!({ "ids": [] }));
}

const DESCRIPTION: &str = "Nine labels for kitchen jars, with a picture and a name each";

const NOTES: &str = "Nine labels of 88 x 62 mm for kitchen jars, each with a picture and a name.
Change the names to what is in your jars.
It needs a 12 x 12 inch mat.

Change a name
1. On the mat, double-click the name. The label is a group, so this picks the name.
2. Double-click it again. Now you can type.
3. Press Cmd+A, or Ctrl+A on Windows and Linux, to select all of it.
4. Type your name in capital letters.
5. Press Esc.

Ten letters fit. For a wide name with two Ws or Ms, set its Size on the right down to 7 mm.
B and G have a very fine slit in this font at this size. Weed them gently.

Cut and weed
1. Cut white vinyl with the shiny side up.
2. Peel off the vinyl around the labels.
3. Weed the pictures, the letters and the thin line.
4. Leave the small middles of letters like O and A in place.
5. Wash the jar and let it dry.
6. Put transfer tape on a label and rub it down.
7. Stick the label on the jar and rub it down.
8. Peel the tape off slowly.";

/// The names on the labels, their objects and boxes.
fn names(s: &Session) -> Vec<(u64, kurbo::Rect)> {
    let ids: Vec<u64> = {
        let st = s.lock().unwrap();
        let doc = &st.doc().document;
        let texts = doc.objects.iter().filter(|o| o.text.is_some());
        texts.map(|o| o.id.0).collect()
    };
    ids.into_iter()
        .map(|id| {
            let (x0, y0, x1, y1) = bounds(s, id);
            (id, kurbo::Rect::new(x0, y0, x1, y1))
        })
        .collect()
}

/// Nine labels of 88 x 62 mm, and every name can be ten letters long: it
/// stays inside the groove, and the label stays easy to weed.
#[test]
fn a_name_of_ten_letters_stays_inside_every_label() {
    let (_dir, s) = open("kitchen-jar-labels");
    let labels: Vec<kurbo::Rect> = (0..9)
        .map(|i| {
            let (x, y) = place(i);
            kurbo::Rect::new(x, y, x + WIDE, y + HIGH)
        })
        .collect();
    let at: Vec<u64> = names(&s).iter().map(|n| n.0).collect();
    assert_eq!(at.len(), 9);
    // Two Ws or Ms want the letters a little smaller, as the notes say.
    for (words, cap) in [
        ("PEPPERCORN", CAP),
        ("CORNFLAKES", CAP),
        ("MARSHMALLO", 7.0),
        ("WHOLEWHEAT", 7.0),
    ] {
        for &id in &at {
            run(
                &s,
                "object.set_text",
                json!({ "id": id, "text": words, "size_mm": cap }),
            );
        }
        for (i, (_, b)) in names(&s).iter().enumerate() {
            // The groove is 5 mm inside the edge, and a letter keeps 1 mm
            // from it.
            let inner = labels[i].inflate(-6.0, -6.0);
            assert_eq!(inner.union(*b), inner, "{words}: {b:?} in {inner:?}");
        }
        let blade = BladeLines::of(&s);
        let narrow = narrow_places(&blade);
        assert!(narrow.is_empty(), "{words}: {narrow:#?}");
        let small = small_parts(&blade);
        assert!(small.is_empty(), "{words}: {small:#?}");
    }
}

/// A drawn line that is too thin is cut as one slit, which cannot be weeded.
/// So every line of the labels goes round an area.
#[test]
fn every_line_of_the_labels_goes_round_something() {
    let (_dir, s) = open("kitchen-jar-labels");
    let open: Vec<String> = BladeLines::of(&s)
        .lines
        .iter()
        .filter(|l| l.points.first() != l.points.last())
        .map(|l| l.name.clone())
        .collect();
    assert!(open.is_empty(), "{open:?}");
}
