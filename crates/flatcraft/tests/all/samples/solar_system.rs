//! The Solar System: a plate as in an old book, eight figures drawn with
//! two pens. The lines are in `drawn/`, see `drawn.rs`.

use kurbo::Point;

use super::*;

pub const DESIGNS: &[Design] = &[
    Design::new("solar-system", |s| plate(s, Sheet::Large)),
    Design::new("solar-system-a4", |s| plate(s, Sheet::A4)),
    Design::new("solar-system-a4-landscape", |s| {
        plate(s, Sheet::A4Landscape)
    }),
];

const ID: &str = "solar-system";

const DESCRIPTION: &str = "The Sun, eight planets, the Moon and two eclipses on one sheet, drawn with two pens. Nothing is cut.";

const NOTES: &str = "A sheet about the Solar System like in an old book, drawn with a blue and a red pen.
Nothing is cut.
{size}

Draw the sheet
1. Take two pens with a thin tip. 0.3 mm looks best. Thicker pens fill the small gaps.
2. Try both pens on a scrap of the same paper first.
3. Stick the paper on the mat with its top left corner at 0,0 of the grid.
4. Put the blue pen in the holder and start the step Blue pen.
5. Leave the mat in the plotter. Put in the red pen and start the step Red pen.
Take your time: this sheet has thousands of small lines. It can take longer than FlatCraft shows: that time is an estimate, without the change of the pens.

What is true to size
- Only Fig. 7 shows true sizes: the Sun and the planets next to each other. Of the Sun you see only the edge.
- All other figures are not to scale. The real distances do not fit on any sheet.

Make it your own
1. Double-click some words on the mat. They are in a group, so this picks only them.
2. On the right, in Handwriting, type your own words, in your language or with your name.
3. Click Apply. FlatCraft writes them by hand.
The first time FlatCraft may ask to load the handwriting for a changed word.
Do you not like how a word looks? Click Write it again for another try.
Longer words can touch the lines around them. Make Size smaller, or move the words a little.
The title is three copies side by side, so it looks bold. Change one, and all three change.
Do you not need a figure? Click it and then its eye in the Objects list. What is hidden is not drawn.
The red part of a figure and some headings, like Fig. 2., have an eye of their own. Click that one too.";

fn plate(s: &Session, sheet: Sheet) {
    draw(
        s,
        ID,
        sheet,
        DESCRIPTION,
        &NOTES.replace("{size}", sheet.paper()),
    );
}

const FIG_1: &str = "Fig. 1 Jupiter";
const FIG_7: &str = "Fig. 7 The planets and the Sun";

/// Radius at the equator, km: NASA planetary fact sheets and the physical
/// parameters of JPL.
const SUN: f64 = 695_700.0;
const PLANETS: [(&str, f64); 8] = [
    ("Mercury", 2440.5),
    ("Venus", 6051.8),
    ("Earth", 6378.1),
    ("Mars", 3396.2),
    ("Jupiter", 71_492.0),
    ("Saturn", 60_268.0),
    ("Uranus", 25_559.0),
    ("Neptune", 24_764.0),
];
const MOONS: [(&str, f64); 4] = [
    ("Io", 1821.5),
    ("Europa", 1560.8),
    ("Ganymede", 2631.2),
    ("Callisto", 2410.3),
];

/// Half of the longest way through the points: a planet is widest at its
/// equator, and all its shading is inside.
fn radius(points: &[Point]) -> f64 {
    let mut most: f64 = 0.0;
    for (i, a) in points.iter().enumerate() {
        for b in &points[i..] {
            most = most.max(a.distance(*b));
        }
    }
    most / 2.0
}

/// The radius of the circle through three points.
fn circle(a: Point, b: Point, c: Point) -> f64 {
    let area = (b - a).cross(c - a).abs() / 2.0;
    a.distance(b) * b.distance(c) * c.distance(a) / (4.0 * area)
}

#[test]
fn the_planets_have_their_true_sizes() {
    for sheet in Sheet::ALL {
        let (_dir, s) = open(&sheet.file(ID));
        let drawn = Drawn::of(&s);
        let size = |name| radius(&drawn.points_of(FIG_7, name));
        let scale = size("Jupiter") / 71_492.0;
        let check = |name: &str, mm: f64, km: f64, scale: f64| {
            let off = mm / (km * scale) - 1.0;
            assert!(
                off.abs() < 0.02,
                "{sheet:?}: {name} is {:.1} % off",
                off * 100.0
            );
        };
        for (name, km) in PLANETS {
            check(name, size(name), km, scale);
        }
        let mut edge = drawn.points_of(FIG_7, "Edge of the Sun");
        edge.sort_by(|a, b| a.y.total_cmp(&b.y));
        let sun = circle(edge[0], edge[edge.len() / 2], edge[edge.len() - 1]);
        check("the Sun", sun, SUN, scale);

        // The moons of Fig. 1, next to the Jupiter there: the one beside
        // each name has the size of that moon.
        let jupiter = radius(&drawn.points_of(FIG_1, "Jupiter")) / 71_492.0;
        let i = drawn.objects.iter().position(|o| o.name == "Four moons");
        let moons: Vec<_> = drawn.lines.iter().filter(|l| Some(l.object) == i).collect();
        assert_eq!(moons.len(), 4, "{sheet:?}");
        for (name, km) in MOONS {
            let words = drawn.objects.iter().find(|o| o.name == name);
            let words = words.unwrap_or_else(|| panic!("{sheet:?}: no {name}"));
            let y = words.transform.center_mm.y;
            let off = |l: &PenLine| (l.points[0].y - y).abs();
            let moon = moons.iter().min_by(|a, b| off(a).total_cmp(&off(b)));
            let moon = moon.unwrap();
            assert!(off(moon) < 2.0, "{sheet:?}: no moon beside {name}");
            check(name, radius(&moon.points), km, jupiter);
        }
    }
}

#[test]
fn names_have_room() {
    check_names_have_room(ID, Room::MAP);
}

#[test]
fn the_plate_opens_without_a_handwriting_model() {
    check_opens_without_a_model(ID, "The Moon");
}

#[test]
fn the_a4_drawings_fit() {
    check_the_a4_drawings_fit(ID);
}

#[test]
fn all_versions_say_the_same() {
    check_all_versions_say_the_same(ID, |_| false);
}

#[test]
fn lines_keep_apart() {
    check_lines_keep_apart(ID, &[]);
}

#[test]
fn the_pen_takes_short_ways() {
    check_the_pen_takes_short_ways(ID);
}
