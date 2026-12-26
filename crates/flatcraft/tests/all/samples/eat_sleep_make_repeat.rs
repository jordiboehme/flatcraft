//! Eat, sleep, make, repeat: four lines of block letters of the same width,
//! MAKE cut out of a solid bar, and around them an arrow that runs back to
//! its start. Iron-on for a tote bag or a T-shirt, cut mirrored as a whole.
//! The letters are drawn here as closed outlines, so no font is needed.

use std::f64::consts::PI;
use std::fmt::Write as _;

use super::*;

pub const DESIGNS: &[Design] = &[Design::new("eat-sleep-make-repeat", stack)];

/// Where the design starts on the mat: the left of the frame and the top of
/// the arrow head.
const LEFT: f64 = 35.0;
const TOP: f64 = 30.0;
/// The width of the frame and the thickness of its line.
const WIDE: f64 = 230.0;
const FRAME: f64 = 7.0;
/// How far the lines of letters are inside the frame, on every side.
const MARGIN: f64 = 13.0;
/// The room between two lines of letters.
const GAP: f64 = 9.0;
/// The arrow head: half its height, and where its tip and its back are.
const HEAD: f64 = 11.0;
const TIP: f64 = 105.0;
const BACK: f64 = 127.0;
/// Where the frame line starts, left of the tip.
const START: f64 = 88.0;
/// The height of the outer top of the frame below [`TOP`].
const FRAME_TOP: f64 = HEAD - FRAME / 2.0;

/// The heights of the lines: EAT, SLEEP, the bar of MAKE and REPEAT.
const EAT: f64 = 40.0;
const SLEEP: f64 = 32.0;
const BAR: f64 = 66.0;
const REPEAT: f64 = 32.0;
/// How far MAKE is inside the sides of its bar, and its height.
const INSIDE: f64 = 9.0;
const MAKE: f64 = 50.0;

/// A corner of a letter, and whether it is rounded.
type Corner = (f64, f64, bool);

const fn sharp(x: f64, y: f64) -> Corner {
    (x, y, false)
}

const fn soft(x: f64, y: f64) -> Corner {
    (x, y, true)
}

/// The outlines of the letter `c`, `w` wide and `h` high from 0,0, its
/// upright strokes `t` thick: the border first, then the hole. Outer corners
/// where two strokes join are soft, inner corners and ends are sharp.
fn letter(c: char, w: f64, h: f64, t: f64) -> Vec<Vec<Corner>> {
    // Level strokes a little thinner, so they look as heavy as upright ones.
    let th = 0.92 * t;
    let (cx, m) = (w / 2.0, h / 2.0);
    let bowl = |pb: f64| {
        vec![
            sharp(t, th),
            sharp(w - t, th),
            sharp(w - t, pb - th),
            sharp(t, pb - th),
        ]
    };
    match c {
        'E' => {
            let arm = w - 0.35 * t;
            vec![vec![
                soft(0.0, 0.0),
                sharp(w, 0.0),
                sharp(w, th),
                sharp(t, th),
                sharp(t, m - th / 2.0),
                sharp(arm, m - th / 2.0),
                sharp(arm, m + th / 2.0),
                sharp(t, m + th / 2.0),
                sharp(t, h - th),
                sharp(w, h - th),
                sharp(w, h),
                soft(0.0, h),
            ]]
        }
        'A' => {
            let bar = 0.56 * h;
            vec![
                vec![
                    sharp(0.0, h),
                    soft(0.0, 0.0),
                    soft(w, 0.0),
                    sharp(w, h),
                    sharp(w - t, h),
                    sharp(w - t, bar + th),
                    sharp(t, bar + th),
                    sharp(t, h),
                ],
                vec![
                    sharp(t, th),
                    sharp(w - t, th),
                    sharp(w - t, bar),
                    sharp(t, bar),
                ],
            ]
        }
        'T' => vec![vec![
            sharp(0.0, 0.0),
            sharp(w, 0.0),
            sharp(w, th),
            sharp(cx + t / 2.0, th),
            sharp(cx + t / 2.0, h),
            sharp(cx - t / 2.0, h),
            sharp(cx - t / 2.0, th),
            sharp(0.0, th),
        ]],
        'L' => vec![vec![
            sharp(0.0, 0.0),
            sharp(t, 0.0),
            sharp(t, h - th),
            sharp(w, h - th),
            sharp(w, h),
            soft(0.0, h),
        ]],
        'S' => vec![vec![
            sharp(w, 0.0),
            soft(0.0, 0.0),
            soft(0.0, m + th / 2.0),
            sharp(w - t, m + th / 2.0),
            sharp(w - t, h - th),
            sharp(0.0, h - th),
            sharp(0.0, h),
            soft(w, h),
            soft(w, m - th / 2.0),
            sharp(t, m - th / 2.0),
            sharp(t, th),
            sharp(w, th),
        ]],
        'P' => {
            let pb = 0.63 * h;
            vec![
                vec![
                    sharp(0.0, h),
                    soft(0.0, 0.0),
                    soft(w, 0.0),
                    soft(w, pb),
                    sharp(t, pb),
                    sharp(t, h),
                ],
                bowl(pb),
            ]
        }
        'R' => {
            // The leg: from under the bowl down to the right, as thick
            // across as the other strokes.
            let pb = 0.63 * h;
            let (from, wide) = (1.35 * t, 1.2 * t);
            vec![
                vec![
                    sharp(0.0, h),
                    soft(0.0, 0.0),
                    soft(w, 0.0),
                    soft(w, pb),
                    sharp(from + wide, pb),
                    sharp(w, h),
                    sharp(w - wide, h),
                    sharp(from, pb),
                    sharp(t, pb),
                    sharp(t, h),
                ],
                bowl(pb),
            ]
        }
        'M' => {
            let v = 0.36 * h;
            vec![vec![
                sharp(0.0, h),
                soft(0.0, 0.0),
                sharp(t, 0.0),
                sharp(cx, v),
                sharp(w - t, 0.0),
                soft(w, 0.0),
                sharp(w, h),
                sharp(w - t, h),
                sharp(w - t, 1.35 * t),
                sharp(cx, v + 1.35 * t),
                sharp(t, 1.35 * t),
                sharp(t, h),
            ]]
        }
        'K' => {
            // The arms: a stroke from the top right and one from the bottom
            // right, which meet the stem.
            let (arm, notch) = (0.27 * h, t + 0.3 * (w - t));
            let slope = (m - arm) / (w - notch);
            let down = t * slope.hypot(1.0);
            let end = arm + slope * t - down;
            let joint = arm + slope * (w - t) - down;
            vec![vec![
                sharp(0.0, 0.0),
                sharp(t, 0.0),
                sharp(t, joint),
                sharp(w - t, end),
                sharp(w - t, 0.0),
                sharp(w, 0.0),
                soft(w, arm),
                sharp(notch, m),
                soft(w, h - arm),
                sharp(w, h),
                sharp(w - t, h),
                sharp(w - t, h - end),
                sharp(t, h - joint),
                sharp(t, h),
                sharp(0.0, h),
            ]]
        }
        _ => panic!("no letter {c}"),
    }
}

/// One closed line through `corners` moved to (x, y), each soft corner a
/// round one of radius `r`, as SVG path data.
fn path(corners: &[Corner], x: f64, y: f64, r: f64) -> String {
    let n = corners.len();
    let mut d = String::new();
    for i in 0..n {
        let (px, py, round) = corners[i];
        let p = kurbo::Point::new(x + px, y + py);
        let towards = |k: usize| {
            let q = kurbo::Point::new(x + corners[k].0, y + corners[k].1);
            (q - p).normalize()
        };
        let head = if i == 0 { "M" } else { "L" };
        if round {
            // An arc of radius r that touches both sides.
            let (a, b) = (towards((i + n - 1) % n), towards((i + 1) % n));
            let turn = PI - a.dot(b).clamp(-1.0, 1.0).acos();
            let back = r * (turn / 2.0).tan();
            let handle = r * 4.0 / 3.0 * (turn / 4.0).tan();
            let (from, to) = (p + a * back, p + b * back);
            let (c1, c2) = (from - a * handle, to - b * handle);
            let _ = write!(
                d,
                "{head}{:.3},{:.3}C{:.3},{:.3} {:.3},{:.3} {:.3},{:.3}",
                from.x, from.y, c1.x, c1.y, c2.x, c2.y, to.x, to.y
            );
        } else {
            let _ = write!(d, "{head}{:.3},{:.3}", p.x, p.y);
        }
    }
    d.push('Z');
    d
}

/// The letters of `word` next to each other from (x, y), `width` wide in all
/// with `gap` between two: M is wider than the others, L and E narrower.
fn word(word: &str, x: f64, y: f64, width: f64, h: f64, t: f64, gap: f64) -> String {
    let share = |c: char| match c {
        'M' => 1.22,
        'K' => 1.03,
        'L' => 0.86,
        'E' => 0.9,
        _ => 1.0,
    };
    let count = word.chars().count() as f64;
    let unit = (width - gap * (count - 1.0)) / word.chars().map(share).sum::<f64>();
    let mut d = String::new();
    let mut at = x;
    for c in word.chars() {
        let w = unit * share(c);
        for ring in letter(c, w, h, t) {
            d.push_str(&path(&ring, at, y, 0.5 * t));
        }
        at += w + gap;
    }
    d
}

fn shape(d: &str) -> String {
    format!(r#"<path d="{d}" fill-rule="evenodd"/>"#)
}

/// The frame and its arrow head as one closed line: from the start of the
/// frame line the outer side all the way round to the head, and the inner
/// side back.
fn frame(height: f64) -> String {
    let (top, bottom) = (TOP + FRAME_TOP, TOP + FRAME_TOP + height);
    let (left, right) = (LEFT, LEFT + WIDE);
    let middle = top + FRAME / 2.0;
    let (out, inner) = (18.0, 11.0);
    let corner = |cx: f64, cy: f64, r: f64, from: f64, to: f64| arc(cx, cy, r, from, to);
    let q = PI / 2.0;
    let mut points = vec![(LEFT + START, top)];
    points.extend(corner(left + out, top + out, out, 3.0 * q, 2.0 * q));
    points.extend(corner(left + out, bottom - out, out, 2.0 * q, q));
    points.extend(corner(right - out, bottom - out, out, q, 0.0));
    points.extend(corner(right - out, top + out, out, 0.0, -q));
    points.extend([
        (LEFT + BACK, top),
        (LEFT + BACK, middle - HEAD),
        (LEFT + TIP, middle),
        (LEFT + BACK, middle + HEAD),
        (LEFT + BACK, top + FRAME),
    ]);
    let (l, r, t, b) = (left + FRAME, right - FRAME, top + FRAME, bottom - FRAME);
    points.extend(corner(r - inner, t + inner, inner, -q, 0.0));
    points.extend(corner(r - inner, b - inner, inner, 0.0, q));
    points.extend(corner(l + inner, b - inner, inner, q, 2.0 * q));
    points.extend(corner(l + inner, t + inner, inner, 2.0 * q, 3.0 * q));
    points.push((LEFT + START, t));
    poly(&points)
}

fn stack(s: &Session) {
    run(
        s,
        "job.set_material",
        json!({ "id": "heat-transfer-vinyl" }),
    );
    let edge = FRAME + MARGIN;
    let (x, width) = (LEFT + edge, WIDE - 2.0 * edge);
    let eat = TOP + FRAME_TOP + edge;
    let sleep = eat + EAT + GAP;
    let bar = sleep + SLEEP + GAP;
    let repeat = bar + BAR + GAP;
    let height = repeat + REPEAT + edge - (TOP + FRAME_TOP);

    let mut ids = vec![import(s, "Frame", &frame(height))];
    let line = |name: &str, d: String| import(s, name, &shape(&d));
    ids.push(line("EAT", word("EAT", x, eat, width, EAT, 9.6, 9.0)));
    ids.push(line(
        "SLEEP",
        word("SLEEP", x, sleep, width, SLEEP, 7.6, 8.0),
    ));
    let solid = [
        sharp(0.0, 0.0),
        sharp(width, 0.0),
        sharp(width, BAR),
        sharp(0.0, BAR),
    ];
    let cut = word(
        "MAKE",
        x + INSIDE,
        bar + (BAR - MAKE) / 2.0,
        width - 2.0 * INSIDE,
        MAKE,
        11.5,
        9.0,
    );
    ids.push(line("MAKE", path(&solid, x, bar, 0.0) + &cut));
    ids.push(line(
        "REPEAT",
        word("REPEAT", x, repeat, width, REPEAT, 7.4, 7.0),
    ));
    run(s, "job.set_mirror", json!({ "mirror": "layout" }));
    run(
        s,
        "object.group",
        json!({ "ids": ids, "name": "Eat, sleep, make, repeat" }),
    );
    run(
        s,
        "document.set_notes",
        json!({ "description": DESCRIPTION, "notes": NOTES }),
    );
    run(s, "object.select", json!({ "ids": [] }));
}

const DESCRIPTION: &str = "A maker's day in four lines, in iron-on vinyl";

const NOTES: &str =
    "Eat, sleep, make, repeat: 230 x 245 mm for a tote bag or T-shirt, in iron-on vinyl.
It needs a 12 x 12 inch mat.
The words are drawn shapes, not text, so you can't retype them.
Mirror is set to Whole layout. You see it in the Mirror group of Prepare.
FlatCraft flips the cut for you, so the words read right on the fabric.

Smaller for a child's shirt
1. On the mat, click the design. It is one group.
2. Check that the small lock left of W and H is closed.
3. Type 150 in W and press Enter.

Cut
1. Put the iron-on vinyl on the mat with the shiny side down.
2. Cut it. Do not mirror it yourself.

Weed
1. Peel away the vinyl around the shapes with a hook.
2. Weed the letters of MAKE and the insides of the other letters.
3. Leave the middle of the A in MAKE in place.
4. Leave the shiny carrier film in place.

Iron on
1. Wash the bag or shirt and let it dry.
2. Set your iron or press as the maker of your vinyl says. Turn the steam off.
3. Iron the fabric flat.
4. Lay the design on it with the carrier film up.
5. Cover it with baking paper or a thin cloth.
6. Press down firmly for the time the maker says.
7. Peel the carrier film off, warm or cold as the maker says.
8. Wait a day before you wash it. Wash it inside out.";

const ID: &str = "eat-sleep-make-repeat";
const LINES: [&str; 4] = ["EAT", "SLEEP", "MAKE", "REPEAT"];

/// The boxes of the four lines, from the top.
fn line_boxes(s: &Session) -> [(f64, f64, f64, f64); 4] {
    LINES.map(|n| bounds(s, id_of(s, n)))
}

/// The object of the open design with the name `name`.
fn id_of(s: &Session, name: &str) -> u64 {
    let st = s.lock().unwrap();
    let doc = &st.doc().document;
    let o = doc.objects.iter().find(|o| o.name == name);
    o.unwrap_or_else(|| panic!("no object {name}")).id.0
}

/// Where the lines of the object `name` cross the level line at `y` (across)
/// or the upright line at `x`, from the lowest.
fn crossings(blade: &BladeLines, name: &str, at: f64, level: bool) -> Vec<f64> {
    let turn = |p: kurbo::Point| if level { (p.x, p.y) } else { (p.y, p.x) };
    let mut found = Vec::new();
    for line in blade.lines.iter().filter(|l| l.name == name) {
        for w in line.points.windows(2) {
            let (a, b) = (turn(w[0]), turn(w[1]));
            if (a.1 > at) != (b.1 > at) {
                found.push(a.0 + (b.0 - a.0) * (at - a.1) / (b.1 - a.1));
            }
        }
    }
    found.sort_by(f64::total_cmp);
    found
}

#[test]
fn it_is_about_230_by_245_mm_iron_on_and_mirrored_as_a_whole() {
    let (_dir, s) = open(ID);
    {
        let st = s.lock().unwrap();
        let job = &st.doc().document.job;
        assert_eq!(job.primary().material_id, "heat-transfer-vinyl");
        assert_eq!(job.mirror, Some(flatcraft_core::document::Mirror::Layout));
        assert!(st.doc().document.objects.iter().all(|o| o.text.is_none()));
    }
    let (x0, y0, x1, y1) = bounds(&s, id_of(&s, "Frame"));
    assert!((x1 - x0 - 230.0).abs() < 1.0, "{}", x1 - x0);
    assert!((y1 - y0 - 245.0).abs() < 1.5, "{}", y1 - y0);
}

#[test]
fn the_four_lines_have_the_same_width_and_even_gaps() {
    let (_dir, s) = open(ID);
    let boxes = line_boxes(&s);
    for b in &boxes {
        assert!((b.0 - boxes[0].0).abs() < 0.02, "{boxes:?}");
        assert!((b.2 - boxes[0].2).abs() < 0.02, "{boxes:?}");
    }
    let gaps: Vec<f64> = boxes.windows(2).map(|w| w[1].1 - w[0].3).collect();
    for g in &gaps {
        assert!((g - gaps[0]).abs() < 0.02 && *g > 5.0, "{gaps:?}");
    }
}

/// From the block of the four lines to the frame it is as far on every side.
#[test]
fn the_margins_inside_the_frame_are_equal() {
    let (_dir, s) = open(ID);
    let boxes = line_boxes(&s);
    let (left, top) = (boxes[0].0, boxes[0].1);
    let (right, bottom) = (boxes[0].2, boxes[3].3);
    let blade = BladeLines::of(&s);
    // Away from the arrow head and the rounded corners.
    let level = crossings(&blade, "Frame", (top + bottom) / 2.0, true);
    let upright = crossings(&blade, "Frame", left + 20.0, false);
    assert_eq!(
        (level.len(), upright.len()),
        (4, 4),
        "{level:?} {upright:?}"
    );
    let margins = [
        left - level[1],
        level[2] - right,
        top - upright[1],
        upright[2] - bottom,
    ];
    for m in margins {
        assert!((m - margins[0]).abs() < 0.05 && m > 8.0, "{margins:?}");
    }
}

/// The frame is one piece whose arrow head points back at its start.
#[test]
fn the_frame_is_one_arrow_with_a_clear_gap_at_its_start() {
    let (_dir, s) = open(ID);
    let blade = BladeLines::of(&s);
    assert_eq!(blade.lines.iter().filter(|l| l.name == "Frame").count(), 1);
    let boxes = line_boxes(&s);
    let upright = crossings(&blade, "Frame", boxes[0].0 + 20.0, false);
    // Just off the middle of the top of the frame, where the tip points.
    let level = crossings(&blade, "Frame", (upright[0] + upright[1]) / 2.0 + 0.3, true);
    assert_eq!(level.len(), 4, "{level:?}");
    assert!(level[2] - level[1] >= 12.0, "gap {}", level[2] - level[1]);
}

#[test]
fn the_bar_is_one_piece_apart_from_the_middle_of_the_a() {
    let (_dir, s) = open(ID);
    let blade = BladeLines::of(&s);
    let found = pieces(&blade, "MAKE");
    assert_eq!(found.len(), 2, "{found:?}");
    // The middle of the A lies inside the A: in the bar, the letter and
    // its hole.
    let around = blade
        .lines
        .iter()
        .filter(|l| l.name == "MAKE" && inside(std::slice::from_ref(&l.points), found[1]));
    assert_eq!(around.count(), 3);
}

/// No thin tongue of the bar is left between a letter of MAKE and its edge.
#[test]
fn the_letters_of_make_keep_4_mm_from_the_edge_of_the_bar() {
    let (_dir, s) = open(ID);
    let (x0, y0, x1, y1) = bounds(&s, id_of(&s, "MAKE"));
    let blade = BladeLines::of(&s);
    let mut holes = 0;
    for line in blade.lines.iter().filter(|l| l.name == "MAKE") {
        let edge = line.points.iter().any(|p| (p.x - x0).abs() < 0.01);
        if edge {
            continue;
        }
        holes += 1;
        for p in &line.points {
            let near = (p.x - x0).min(x1 - p.x).min(p.y - y0).min(y1 - p.y);
            assert!(near >= 4.0, "{near} at {p:?}");
        }
    }
    // M, A, its middle, K and E.
    assert_eq!(holes, 5);
}

#[test]
fn no_two_cut_lines_lie_on_or_near_each_other() {
    let (_dir, s) = open(ID);
    let blade = BladeLines::of(&s);
    assert!(shared_corners(&blade).is_empty());
    let apart = |p: kurbo::Point, line: &[kurbo::Point]| {
        line.windows(2)
            .map(|w| {
                let d = w[1] - w[0];
                let t = ((p - w[0]).dot(d) / d.hypot2().max(1e-12)).clamp(0.0, 1.0);
                p.distance(w[0] + d * t)
            })
            .fold(f64::MAX, f64::min)
    };
    for (i, a) in blade.lines.iter().enumerate() {
        for (k, b) in blade.lines.iter().enumerate() {
            if i == k {
                continue;
            }
            for &p in &a.points {
                let d = apart(p, &b.points);
                assert!(d > 1.0, "{} and {}: {d} at {p:?}", a.name, b.name);
            }
        }
    }
}

/// For a child's shirt the notes say to make it 150 mm wide.
#[test]
fn it_can_be_made_150_mm_wide() {
    let (_dir, s) = open(ID);
    let all: Vec<u64> = {
        let st = s.lock().unwrap();
        st.doc().document.objects.iter().map(|o| o.id.0).collect()
    };
    run(
        &s,
        "object.scale",
        json!({ "ids": all, "width_mm": 150.0, "keep_aspect": true, "group": true }),
    );
    let blade = BladeLines::of(&s);
    let narrow = narrow_places(&blade);
    assert!(narrow.is_empty(), "{narrow:#?}");
    let small = small_parts(&blade);
    assert!(small.is_empty(), "{small:#?}");
}
