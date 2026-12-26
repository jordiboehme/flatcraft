//! Cactus for a tote bag: a pixel plant in iron-on vinyl, 130 x 250 mm of
//! square pixels. Pixels that touch are cut as one outline, never one
//! square each, and the cut is mirrored as a whole.

use std::collections::BTreeMap;

use super::*;

pub const DESIGNS: &[Design] = &[Design::new("cactus-for-a-tote-bag", cactus)];

/// The side of a pixel, mm.
const PIXEL: f64 = 10.0;
/// The top left corner of the picture on the mat.
const LEFT: f64 = 85.0;
const TOP: f64 = 25.0;

/// The picture: 13 x 25 pixels, in three parts from top to bottom: the
/// cactus with its flower and spines, the rim of the pot and the pot with its face.
const PLANT: [&str; 14] = [
    "....##.##....",
    "....#####....",
    ".....###.....",
    "....#####....",
    "...##.####...",
    "##.#######.##",
    "##.####.##.##",
    "##.#######.##",
    "#####.#######",
    "#############",
    "...####.##...",
    "...#######...",
    "...##.####...",
    "...#######...",
];
const RIM: [&str; 2] = [".###########.", ".###########."];
const POT: [&str; 7] = [
    "..#########..",
    "..##.###.##..",
    "..#########..",
    "..##.###.##..",
    "..##.....##..",
    "..#########..",
    "...#######...",
];
/// Where the rim and the pot start, in pixels from the top: a free row lies
/// between the parts.
const RIM_AT: usize = 15;
const POT_AT: usize = 18;

/// The pixels of `rows`, the first of them `down` pixels from the top, as
/// the outlines around them: one closed line per border, holes too. No two
/// pixels of `rows` may touch at a corner only.
fn outline(rows: &[&str], down: usize) -> String {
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
    let mut next: BTreeMap<(i32, i32), (i32, i32)> = BTreeMap::new();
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
    let mm = |(c, r): (i32, i32)| {
        (
            LEFT + PIXEL * f64::from(c),
            TOP + PIXEL * (f64::from(r) + down as f64),
        )
    };
    let mut out = String::new();
    while let Some((&start, _)) = next.iter().next() {
        let mut corners = vec![start];
        let mut at = next.remove(&start).unwrap();
        while at != start {
            corners.push(at);
            at = next.remove(&at).unwrap();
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

fn cactus(s: &Session) {
    run(
        s,
        "job.set_material",
        json!({ "id": "heat-transfer-vinyl" }),
    );
    import(s, "Cactus", &outline(&PLANT, 0));
    import(s, "Rim of the pot", &outline(&RIM, RIM_AT));
    import(s, "Pot", &outline(&POT, POT_AT));
    run(s, "job.set_mirror", json!({ "mirror": "layout" }));
    run(
        s,
        "document.set_notes",
        json!({ "description": DESCRIPTION, "notes": NOTES }),
    );
    run(s, "object.select", json!({ "ids": [] }));
}

const DESCRIPTION: &str = "A pixel cactus in iron-on vinyl for a tote bag";

const NOTES: &str = "A pixel cactus of 130 x 250 mm for a cotton tote bag, in iron-on vinyl.
It needs a 12 x 12 inch mat.
Mirror is set to Whole layout. You see it in the Mirror group of Prepare.
FlatCraft flips the cut for you, so the cactus reads right on the bag.

Cut
1. Put the iron-on vinyl on the mat with the shiny side down.
2. Cut it. Do not mirror it yourself.

Weed
1. Peel away the vinyl around the shapes with a hook.
2. Weed the small squares inside too.
3. Leave the shiny carrier film in place.

Iron on
1. Wash the bag and let it dry.
2. Set your iron or press as the maker of your vinyl says. Turn the steam off.
3. Iron the bag flat.
4. Lay the cactus on the bag with the carrier film up.
5. Cover it with baking paper or a thin cloth.
6. Press down firmly for the time the maker says.
7. Peel the carrier film off, warm or cold as the maker says.
8. Wait a day before you wash the bag. Wash it inside out.";

#[test]
fn the_cactus_is_joined_pixels_of_130_x_250_mm_mirrored_as_a_whole() {
    let (_dir, s) = open("cactus-for-a-tote-bag");
    {
        let st = s.lock().unwrap();
        let job = &st.doc().document.job;
        assert_eq!(job.primary().material_id, "heat-transfer-vinyl");
        assert_eq!(job.mirror, Some(flatcraft_core::document::Mirror::Layout));
    }
    let blade = BladeLines::of(&s);
    let points = blade.lines.iter().flat_map(|l| l.points.iter());
    let first = blade.lines[0].points[0];
    let all = points.fold(kurbo::Rect::from_points(first, first), |r, p| {
        r.union_pt(*p)
    });
    assert!(
        (all.width() - 130.0).abs() < 0.01 && (all.height() - 250.0).abs() < 0.01,
        "{all:?}"
    );
}

/// Pixels that touch are one shape: no cut line lies on another one.
#[test]
fn no_two_cut_lines_of_the_cactus_lie_on_each_other() {
    let (_dir, s) = open("cactus-for-a-tote-bag");
    // Every side, as (along x, where, from, to).
    let mut sides: Vec<(bool, f64, f64, f64)> = Vec::new();
    for line in &BladeLines::of(&s).lines {
        for w in line.points.windows(2) {
            let (a, b) = (w[0], w[1]);
            let across = (a.x - b.x).abs() < 1e-6;
            assert!(across || (a.y - b.y).abs() < 1e-6, "a slanted side");
            let (at, p, q) = if across {
                (a.x, a.y, b.y)
            } else {
                (a.y, a.x, b.x)
            };
            sides.push((across, at, p.min(q), p.max(q)));
        }
    }
    for (i, a) in sides.iter().enumerate() {
        for b in &sides[i + 1..] {
            let shared = a.3.min(b.3) - a.2.max(b.2);
            assert!(
                a.0 != b.0 || (a.1 - b.1).abs() > 1e-6 || shared < 1e-6,
                "{a:?} and {b:?}"
            );
        }
    }
}

/// The picture is the approved one, pixel for pixel: a pixel is vinyl when
/// its middle lies inside an odd number of cut lines.
#[test]
fn the_cactus_is_the_approved_picture_pixel_for_pixel() {
    const APPROVED: [&str; 25] = [
        "....##.##....",
        "....#####....",
        ".....###.....",
        "....#####....",
        "...##.####...",
        "##.#######.##",
        "##.####.##.##",
        "##.#######.##",
        "#####.#######",
        "#############",
        "...####.##...",
        "...#######...",
        "...##.####...",
        "...#######...",
        ".............",
        ".###########.",
        ".###########.",
        ".............",
        "..#########..",
        "..##.###.##..",
        "..#########..",
        "..##.###.##..",
        "..##.....##..",
        "..#########..",
        "...#######...",
    ];
    let (_dir, s) = open("cactus-for-a-tote-bag");
    let blade = BladeLines::of(&s);
    let shown: Vec<String> = (0..APPROVED.len())
        .map(|r| {
            (0..13)
                .map(|c| {
                    let p = kurbo::Point::new(
                        LEFT + PIXEL * (c as f64 + 0.5),
                        TOP + PIXEL * (r as f64 + 0.5),
                    );
                    let around = blade
                        .lines
                        .iter()
                        .filter(|l| inside(std::slice::from_ref(&l.points), p))
                        .count();
                    if around % 2 == 1 { '#' } else { '.' }
                })
                .collect()
        })
        .collect();
    assert_eq!(shown, APPROVED, "{shown:#?}");
}

/// Two squares that meet only at a corner leave a point of 0 mm. So no
/// corner of the cut is passed twice.
#[test]
fn no_two_squares_of_the_cactus_meet_only_at_a_corner() {
    let (_dir, s) = open("cactus-for-a-tote-bag");
    let mut corners: Vec<(i64, i64)> = Vec::new();
    for line in &BladeLines::of(&s).lines {
        // Only where the line turns, rounded to a tenth of a millimetre.
        let mut p = line.points.clone();
        p.dedup_by(|a, b| a.distance(*b) < 0.05);
        if p.len() > 1 && p[0].distance(p[p.len() - 1]) < 0.05 {
            p.pop();
        }
        let n = p.len();
        for i in 0..n {
            let (a, b, c) = (p[(i + n - 1) % n], p[i], p[(i + 1) % n]);
            if (b - a).cross(c - b).abs() > 0.01 {
                corners.push(((b.x * 10.0).round() as i64, (b.y * 10.0).round() as i64));
            }
        }
    }
    let all = corners.len();
    corners.sort_unstable();
    corners.dedup();
    assert_eq!(corners.len(), all);
}
