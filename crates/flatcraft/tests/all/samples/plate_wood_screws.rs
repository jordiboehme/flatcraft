//! Wood Screws and Wall Plugs, a workshop plate: screws from 3 to 6 mm in
//! true size with their pilot holes and bits, and the plugs for the wall.
//! The lines are in `drawn/`, see `drawn.rs`.

use super::*;

pub const DESIGNS: &[Design] = &[
    Design::new("wood-screws", |s| plate(s, &PLATE, Sheet::Large)),
    Design::new("wood-screws-a4", |s| plate(s, &PLATE, Sheet::A4)),
    Design::new("wood-screws-a4-landscape", |s| {
        plate(s, &PLATE, Sheet::A4Landscape)
    }),
];

const ID: &str = "wood-screws";

const PLATE: Plate = Plate {
    id: ID,
    description: "Wood screws from 3 to 6 mm with their pilot holes and bits, and the right wall plug for them, for the wall of a workshop. Drawn with two pens, nothing is cut.",
    intro: "A sheet for the wall of your workshop: which pilot hole and which bit a wood screw needs, and which plug fits in which wall.",
    true_size: "- The screws and their heads in Fig. 1 are as thick and as wide as real ones. Lay your screw on it and you know which one it is.
- The plugs in Fig. 5 are as wide as real ones, but not as long.
- The length of the screws means nothing. Fig. 2, 3 and 4 only show the idea.",
    limits: "- The sheet is for furniture and shelves. For roofs, stairs, balconies and everything that carries people ask someone who has learned it.
- Makers differ a little. When the packet says something else, the packet wins.
- The pilot holes are good values to start with. Try one screw in a piece of the same wood first.
- The depths of the holes in the wall are for plugs that are 25, 30, 40 and 50 mm long. Longer plugs need deeper holes.
- Look for cables and pipes before you drill.",
};

/// From `second-check.md`, plate 15, with the two pilot holes it changed.
const ROWS: [&[&str]; 8] = [
    &["3", "3.5", "4", "4.5", "5", "6"],
    &["Pilot hole, soft wood", "2", "2", "2.5", "2.5", "3", "4"],
    &["Pilot hole, hard wood", "2", "2.5", "3", "3", "3.5", "4"],
    &["Hole to pass, about", "3.5", "4", "4.5", "5", "5.5", "6.5"],
    &["Core of the thread", "2", "2.2", "2.5", "2.8", "3.2", "3.8"],
    &["Head", "6", "7", "8", "8.8", "9.7", "11.6"],
    &[
        "Torx (TX)",
        "10",
        "10, 15, 20",
        "20",
        "20",
        "20 or 25",
        "30",
    ],
    &["Pozidriv (PZ)", "1", "2", "2", "2", "2", "3"],
];

fn numbers(row: &[&str]) -> Vec<f64> {
    row.iter().map(|t| t.parse().unwrap()).collect()
}

#[test]
fn every_screw_has_its_true_size() {
    let (size, core, head) = (
        numbers(ROWS[0]),
        numbers(&ROWS[4][1..]),
        numbers(&ROWS[5][1..]),
    );
    each_sheet(ID, |sheet, drawn| {
        let check = |group, name, sizes: &[f64]| check_widths(sheet, drawn, group, name, sizes);
        check("Fig. 1", "Heads and shanks", &head);
        check("Fig. 1", "Heads from above", &head);
        check("Fig. 1", "Threads", &size);
        // A line between two turns goes from one side of the core to the
        // other.
        let cores = drawn.lines_of("Fig. 1", "Cores").into_iter().map(line_box);
        for b in cores {
            let near = |c: &&f64| (b.width() - **c).abs() <= 0.02;
            let core = core.iter().find(near);
            let core = core.unwrap_or_else(|| panic!("{sheet:?}: a core of {}", b.width()));
            let size = core_size(b.center().x, drawn);
            let row = numbers(ROWS[0]).iter().position(|s| *s == size).unwrap();
            assert_eq!(*core, numbers(&ROWS[4][1..])[row], "{sheet:?}: {size}");
        }
    });
}

/// The size of the screw in Fig. 1 whose thread stands at `x`.
fn core_size(x: f64, drawn: &Drawn) -> f64 {
    let mut threads: Vec<_> = drawn
        .lines_of("Fig. 1", "Threads")
        .into_iter()
        .map(line_box)
        .collect();
    threads.sort_by(|a, b| a.x0.total_cmp(&b.x0));
    let at = threads.iter().position(|b| b.x0 < x && x < b.x1).unwrap();
    numbers(ROWS[0])[at]
}

#[test]
fn every_plug_is_as_wide_as_its_drill() {
    each_sheet(ID, |sheet, drawn| {
        check_widths(sheet, drawn, "Fig. 5", "Plugs", &[5.0, 6.0, 8.0, 10.0]);
    });
}

/// The threads climb to the right, as on every screw that turns in to the
/// right.
#[test]
fn the_threads_are_right_handed() {
    each_sheet(ID, |sheet, drawn| {
        for l in drawn.lines_of("Fig. 1", "Turns") {
            let (a, b) = (l.points[0], l.points[l.points.len() - 1]);
            let (left, right) = if a.x < b.x { (a, b) } else { (b, a) };
            assert!(right.y < left.y, "{sheet:?}: {left:?} {right:?}");
        }
    });
}

/// Ten times the size is twice as far as five times the size.
#[test]
fn the_arrows_to_the_edges_are_two_to_one() {
    each_sheet(ID, |sheet, drawn| {
        let length = |name| line_box(drawn.lines_of("Fig. 4", name)[0]);
        let (ten, five) = (length("Arrow 10 x"), length("Arrow 5 x"));
        same_size(
            &format!("{sheet:?}: 10 x"),
            ten.width(),
            2.0 * five.height(),
        );
    });
}

#[test]
fn the_table_has_the_checked_numbers() {
    check_table(ID, "Table", &ROWS);
}

/// Plug, screw and depth of the hole.
#[test]
fn the_plugs_have_the_checked_numbers() {
    check_table(
        ID,
        "Fig. 5",
        &[
            &["5", "6", "8", "10"],
            &["Screw", "3 to 4", "4 to 5", "4.5 to 6", "6 to 8"],
            &["Hole, at least", "35", "40", "50", "70"],
        ],
    );
}

#[test]
fn it_says_the_checked_words() {
    check_says(
        ID,
        &["Table"],
        &[
            "Wood Screws and Wall Plugs",
            "Screws and heads are drawn in true size. For furniture and shelves, not for load-bearing work.",
            "Fig. 1.",
            "The screw",
            "Chipboard screw with a countersunk head",
            "Size = outside of the thread",
            "Its head, seen from above",
            "Fig. 2.",
            "The joint",
            "1",
            "Countersink 90°",
            "2",
            "Hole to pass",
            "3",
            "Thread grips only here",
            "4",
            "Pilot hole",
            "Fig. 3.",
            "How long?",
            "about 2.5 x the top board",
            "18",
            "45",
            "At least half in the lower one. The tip must not come out.",
            "Fig. 4.",
            "Away from the edge",
            "10 x",
            "5 x",
            "size of the screw",
            "Soft wood, no pilot hole:",
            "10 x and 5 x.",
            "With a pilot hole:",
            "7 x and 3 x.",
            "Load pulls to the end: more.",
            "Fig. 5.",
            "Wall plugs",
            "5",
            "6",
            "8",
            "10",
            "Drill = number on the plug",
            "(width true, length not)",
            "For plugs 25, 30, 40, 50 long. Longer plug, deeper hole.",
            "Screw",
            "3 to 4",
            "4 to 5",
            "4.5 to 6",
            "6 to 8",
            "Hole, at least",
            "35",
            "40",
            "50",
            "70",
            "Screw length = plug + part + 1 x screw size.",
            "Fig. 6.",
            "Which wall?",
            "Concrete, solid stone Hollow brick Aerated concrete Plasterboard",
            "hammer on",
            "hammer off hammer off hammer off, cavity plug",
            "Before you drill",
            "Look for cables and pipes.",
            "Near an edge: pilot hole.",
            "Hard wood: pilot hole.",
            "Blow the dust out.",
            "Try the bit. It must sit tight.",
            "0",
            "100 mm",
        ],
    );
}

#[test]
fn it_passes_the_checks_of_a_plate() {
    check_plate(ID);
}

#[test]
fn it_opens_without_a_handwriting_model() {
    check_opens_without_a_model(ID, "Pilot hole");
}

#[test]
fn lines_keep_apart() {
    check_lines_keep_apart(ID, &[]);
}
