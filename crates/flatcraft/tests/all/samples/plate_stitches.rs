//! Stitches, Needles and Thread, a workshop plate: eleven stitches and six
//! needles in true size, the tension of the thread and embroidery. The
//! lines are in `drawn/`, see `drawn.rs`.

use super::*;

pub const DESIGNS: &[Design] = &[
    Design::new("stitches-needles-and-thread", |s| {
        plate(s, &PLATE, Sheet::Large)
    }),
    Design::new("stitches-needles-and-thread-a4", |s| {
        plate(s, &PLATE, Sheet::A4)
    }),
    Design::new("stitches-needles-and-thread-a4-landscape", |s| {
        plate(s, &PLATE, Sheet::A4Landscape)
    }),
];

const ID: &str = "stitches-needles-and-thread";

const PLATE: Plate = Plate {
    id: ID,
    description: "Eleven stitches of a sewing machine in true size, the right needle for the cloth and the tension of the thread, for the wall of a sewing room. Drawn with two pens, nothing is cut.",
    intro: "A sheet for the wall beside your sewing machine: which stitch is for what, which needle fits the cloth, and how the thread must lie.",
    true_size: "- The stitches in the list are drawn in true size. Hold your seam beside them.
- The circles in Fig. 2 are as thick as the needles. The pen adds its own line around them.
- The needle in Fig. 1, the threads in Fig. 3 and the stitches in Fig. 4 are drawn larger.",
    limits: "- The numbers are good values to start with. Another machine can have other ones, so look into its manual too.
- Sew a test on a piece of the same cloth first.
- The kind of needle is as important as its size. Jeans need a jeans needle, jersey needs a round point.
- The overlock stitch does not cut the edge. Cut it before you sew.
- Bad stitches often come from a wrong thread path. Thread the machine again before you turn the tension.",
};

/// From `second-check.md`, plate 13: name, wide, long and what stands on the
/// plate. A stitch without a number there has none here.
struct Stitch {
    name: &'static str,
    wide: Option<f64>,
    long: Option<f64>,
    says: &'static str,
    used_for: &'static str,
}

const fn stitch(
    name: &'static str,
    wide: Option<f64>,
    long: Option<f64>,
    says: &'static str,
    used_for: &'static str,
) -> Stitch {
    Stitch {
        name,
        wide,
        long,
        says,
        used_for,
    }
}

const STITCHES: [Stitch; 11] = [
    stitch(
        "Straight",
        None,
        Some(2.5),
        "2.5 long",
        "Seams in woven cloth",
    ),
    stitch(
        "Basting",
        None,
        Some(5.0),
        "5 long",
        "Holds for a while, easy to pull out",
    ),
    stitch(
        "Zigzag",
        Some(4.0),
        Some(1.5),
        "4 wide, 1.5 long",
        "Raw edges, elastic, patches",
    ),
    stitch(
        "Satin",
        Some(4.0),
        Some(0.4),
        "4 wide, 0.4 long",
        "Appliqué, buttonholes",
    ),
    stitch(
        "Three-step zigzag",
        Some(6.0),
        Some(1.5),
        "6 wide, 1.5 long",
        "Keeps edges flat. Stretch cloth, elastic",
    ),
    stitch(
        "Stretch",
        Some(1.0),
        Some(2.5),
        "1 wide, 2.5 long",
        "Seams in jersey",
    ),
    stitch(
        "Overlock",
        Some(5.0),
        None,
        "5 wide",
        "Seam and edge in one go, cut the edge first",
    ),
    stitch(
        "Blind hem",
        None,
        None,
        "width by the cloth",
        "Hems you do not see",
    ),
    stitch(
        "Honeycomb",
        Some(6.0),
        None,
        "6 wide",
        "Smocking, elastic hems",
    ),
    stitch(
        "Feather",
        Some(6.0),
        None,
        "6 wide",
        "Decoration, joining with a gap",
    ),
    stitch("Scallop", Some(5.0), None, "5 wide", "A pretty edge"),
];

const LIST: &str = "The stitches";

/// The box around all lines of a stitch.
fn seam(drawn: &Drawn, name: &str) -> kurbo::Rect {
    let boxes = drawn.lines_of(LIST, name).into_iter().map(line_box);
    boxes.reduce(|a, b| a.union(b)).unwrap()
}

#[test]
fn every_stitch_has_its_true_width() {
    each_sheet(ID, |sheet, drawn| {
        for s in &STITCHES {
            let Some(wide) = s.wide else { continue };
            let what = format!("{sheet:?}: {} across", s.name);
            same_size(&what, seam(drawn, s.name).height(), wide);
        }
    });
}

/// From one hole of the needle to the next, along the seam. The stretch
/// stitch steps back in between, so its long steps count.
#[test]
fn every_stitch_has_its_true_length() {
    each_sheet(ID, |sheet, drawn| {
        for s in &STITCHES {
            let Some(long) = s.long else { continue };
            let lines = drawn.lines_of(LIST, s.name);
            let mut at: Vec<f64> = match s.name {
                "Straight" | "Basting" => lines.iter().map(|l| line_box(l).x0).collect(),
                "Stretch" => {
                    let low = seam(drawn, s.name).y1;
                    let points = lines.iter().flat_map(|l| &l.points);
                    let low = points.filter(|p| (p.y - low).abs() < 0.02);
                    // Two of the three holes of a stitch are on this side.
                    let mut x: Vec<f64> = low.map(|p| p.x).collect();
                    x.sort_by(f64::total_cmp);
                    x.into_iter().step_by(2).collect()
                }
                _ => lines.iter().flat_map(|l| &l.points).map(|p| p.x).collect(),
            };
            at.sort_by(f64::total_cmp);
            assert!(at.len() > 10, "{sheet:?}: {}", s.name);
            for w in at.windows(2) {
                same_size(&format!("{sheet:?}: {} along", s.name), w[1] - w[0], long);
            }
        }
    });
}

/// Name and numbers stand beside the drawn stitch, the use below it.
#[test]
fn every_stitch_has_its_words() {
    each_sheet(ID, |sheet, drawn| {
        let words = word_lines(drawn, LIST);
        for s in &STITCHES {
            let lines = seam(drawn, s.name);
            let has = |text: &str, beside: bool| {
                words.iter().any(|w| {
                    let dy = w.y - lines.center().y;
                    let left = w.ink.x1 < lines.x0;
                    let below = w.ink.x0 < lines.x0 + 1.0;
                    w.words == text
                        && (-1.0..8.0).contains(&dy)
                        && if beside { left } else { below }
                })
            };
            assert!(has(s.name, true), "{sheet:?}: name of {}", s.name);
            assert!(has(s.says, true), "{sheet:?}: numbers of {}", s.name);
            assert!(has(s.used_for, false), "{sheet:?}: use of {}", s.name);
        }
    });
}

const NEEDLES: [(&str, f64, &str); 6] = [
    ("60 / 8", 0.6, "Silk, chiffon"),
    ("70 / 10", 0.7, "Thin cotton, taffeta"),
    ("80 / 12", 0.8, "Cotton, linen"),
    ("90 / 14", 0.9, "Canvas, thin denim"),
    ("100 / 16", 1.0, "Jeans, with a jeans needle"),
    ("110 / 18", 1.1, "Thick cloth, many layers"),
];

/// Size, circle and cloth stand on one line.
#[test]
fn every_needle_has_its_true_size_and_its_cloth() {
    each_sheet(ID, |sheet, drawn| {
        let circles = drawn.lines_of("Fig. 2", "Needles");
        let mut circles: Vec<_> = circles.into_iter().map(line_box).collect();
        circles.sort_by(|a, b| a.y0.total_cmp(&b.y0));
        assert_eq!(circles.len(), 6, "{sheet:?}");
        let words = lines_and_blocks(drawn, "Fig. 2");
        for ((size, wide, cloth), circle) in NEEDLES.iter().zip(circles) {
            same_size(&format!("{sheet:?}: {size}"), circle.width(), *wide);
            for text in [size, cloth] {
                let there = words
                    .iter()
                    .any(|w| w.words == *text && (w.y - circle.center().y).abs() < 2.0);
                assert!(there, "{sheet:?}: {text} is not at {wide} mm");
            }
        }
    });
}

#[test]
fn every_picture_has_its_words() {
    check_stacks(
        ID,
        "Fig. 3",
        &[
            &["Just right", "the threads meet inside"],
            &["Too tight above", "turn the tension down"],
            &["Too loose above", "turn the tension up"],
        ],
    );
    check_stacks(
        ID,
        "Fig. 4",
        &[
            &["1. Underlay", "holds the cloth"],
            &["2. Fill", "for large areas"],
            &["or satin", "up to about 7 mm wide"],
            &["Running stitch", "for lines"],
        ],
    );
}

#[test]
fn it_says_the_checked_words() {
    let mut words: Vec<&str> = STITCHES
        .iter()
        .flat_map(|s| [s.name, s.says, s.used_for])
        .collect();
    words.extend(NEEDLES.iter().flat_map(|(size, _, cloth)| [*size, *cloth]));
    words.extend([
        "Stitches, Needles and Thread",
        "The stitches in the list are drawn in true size. Hold your seam beside them.",
        "Fig. 1.",
        "The needle",
        "front",
        "side",
        "1",
        "Flat side: to the back on most home machines",
        "2",
        "Groove: to the front, the thread lies in it",
        "3",
        "Hollow above the eye: back",
        "4",
        "Point: universal for most, sharp for fine woven cloth, round for jersey",
        "A new needle about every 8 hours.",
        "Fig. 2.",
        "Which needle?",
        "60 means about 0.6 mm thick. The circle is true size.",
        "Fig. 3.",
        "Thread tension, cut through the cloth",
        "Just right",
        "the threads meet inside",
        "Too tight above",
        "turn the tension down",
        "Too loose above",
        "turn the tension up",
        "Red: thread from above",
        "Blue: thread from the bobbin",
        "First thread it again, then turn.",
        "Fig. 4.",
        "Embroidery: first the underlay, then the fill",
        "1. Underlay",
        "holds the cloth",
        "2. Fill",
        "for large areas",
        "or satin",
        "up to about 7 mm wide",
        "Running stitch",
        "for lines",
        "Measure twice, cut once, press always.",
        "0",
        "100 mm",
    ]);
    check_says(ID, &[], &words);
}

#[test]
fn it_passes_the_checks_of_a_plate() {
    check_plate(ID);
}

#[test]
fn it_opens_without_a_handwriting_model() {
    check_opens_without_a_model(ID, "Which needle?");
}

/// The threads in Fig. 3 are drawn two times side by side, so they look
/// like thread.
#[test]
fn lines_keep_apart() {
    check_lines_keep_apart(ID, &["Thread from above", "Thread from the bobbin"]);
}
