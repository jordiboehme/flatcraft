//! 3D Printing, a workshop plate: holes for threaded inserts in true size,
//! gaps, walls and materials for a 0.4 mm nozzle. The lines are in
//! `drawn/`, see `drawn.rs`.

use super::*;

pub const DESIGNS: &[Design] = &[
    Design::new("3d-printing", |s| plate(s, &PLATE, Sheet::Large)),
    Design::new("3d-printing-a4", |s| plate(s, &PLATE, Sheet::A4)),
    Design::new("3d-printing-a4-landscape", |s| {
        plate(s, &PLATE, Sheet::A4Landscape)
    }),
];

const ID: &str = "3d-printing";

const PLATE: Plate = Plate {
    id: ID,
    description: "Holes for threaded inserts, gaps, walls and temperatures for a 3D printer with a 0.4 mm nozzle, for the wall of a workshop. Drawn with two pens, nothing is cut.",
    intro: "A sheet for the wall beside your 3D printer: how large a hole must be, how much gap two parts need, and how hot which material is printed.",
    true_size: "- The inserts, their holes and the smallest walls in Fig. 1 are drawn in true size. Lay your insert on it.
- All other figures only show the idea. The gaps in Fig. 2 are drawn much larger than they are.",
    limits: "- All numbers are good values to start with, for a nozzle of 0.4 mm. Every printer is a little different, so print a small test piece first.
- The table names finished holes. A printed hole comes out a little smaller, so measure it.
- Inserts with the same thread can need another hole. The sheet of the maker wins.
- The gaps in Fig. 2 are for one side. A hole needs the gap two times.
- The temperatures are for the plastic of many makers. The numbers on your spool are better.
- Over 240 °C a hot end with a PTFE tube gives off toxic fumes. Look up which hot end you have before you print that hot.
- Gets soft means that the part bends then. Stay well below it.",
};

/// From `second-check.md`, plate 16; length and width of the inserts from
/// `3d-printing.md`.
const HOLE: [f64; 5] = [3.2, 4.0, 4.0, 5.7, 6.5];
const WALL: [f64; 5] = [1.3, 1.6, 1.6, 2.1, 2.6];
const LONG: [f64; 5] = [3.0, 4.0, 5.7, 8.1, 9.5];
const WIDE: [f64; 5] = [3.6, 4.6, 4.6, 6.3, 7.1];

#[test]
fn every_hole_and_wall_has_its_true_size() {
    let outside: Vec<f64> = HOLE.iter().zip(WALL).map(|(h, w)| h + 2.0 * w).collect();
    each_sheet(ID, |sheet, drawn| {
        check_widths(sheet, drawn, "Fig. 1", "Holes", &HOLE);
        check_widths(sheet, drawn, "Fig. 1", "Outside of the walls", &outside);
    });
}

/// An insert is drawn as two rings, one above the other.
#[test]
fn every_insert_has_its_true_size() {
    each_sheet(ID, |sheet, drawn| {
        let rings = drawn.lines_of("Fig. 1", "Inserts");
        let mut rings: Vec<_> = rings.into_iter().map(line_box).collect();
        rings.sort_by(|a, b| a.x0.total_cmp(&b.x0));
        assert_eq!(rings.len(), 10, "{sheet:?}");
        for (k, two) in rings.chunks(2).enumerate() {
            let whole = two[0].union(two[1]);
            same_size(&format!("{sheet:?}: insert {k}"), whole.width(), WIDE[k]);
            same_size(&format!("{sheet:?}: insert {k}"), whole.height(), LONG[k]);
        }
    });
}

#[test]
fn the_wall_leans_at_45_degrees() {
    each_sheet(ID, |sheet, drawn| {
        let b = line_box(drawn.lines_of("Fig. 4", "Leaning line")[0]);
        same_size(&format!("{sheet:?}: across and up"), b.width(), b.height());
    });
}

#[test]
fn the_inserts_have_the_checked_numbers() {
    check_table(
        ID,
        "Fig. 1",
        &[
            &["M2", "M2.5", "M3", "M4", "M5"],
            &["Hole, finished", "3.2", "4", "4", "5.7", "6.5"],
            &["Wall, at least", "1.3", "1.6", "1.6", "2.1", "2.6"],
        ],
    );
}

#[test]
fn the_materials_have_the_checked_numbers() {
    check_cells(
        ID,
        "Fig. 5",
        &[
            &["", "PLA", "PETG", "ABS / ASA", "TPU 95A"],
            &[
                "Nozzle °C",
                "190 to 230",
                "220 to 270",
                "230 to 280",
                "210 to 245",
            ],
            &["Bed °C", "35 to 65", "60 to 90", "80 to 110", "30 to 75"],
            &["Gets soft at °C", "about 55", "about 70", "85 to 100", "-"],
            &[
                "Good for",
                "models, easy to print",
                "tough parts",
                "warm places, ASA outdoors",
                "soft, flexible parts",
            ],
            &[
                "Watch out",
                "hot cars",
                "strings",
                "warps; fumes: fresh air",
                "print it slowly",
            ],
            &[
                "Dry it, °C",
                "45 to 55, 6 to 8 h",
                "55 to 65, 6 to 8 h",
                "80, 4 to 8 h",
                "60 to 70, 4 to 8 h",
            ],
        ],
    );
}

#[test]
fn every_gap_has_its_name() {
    check_stacks(
        ID,
        "Fig. 2",
        &[
            &["Press", "about 0.1"],
            &["Snug", "0.1 to 0.2"],
            &["Slides", "0.2 to 0.3"],
            &["Turns", "0.3 to 0.5"],
        ],
    );
}

#[test]
fn it_says_the_checked_words() {
    check_says(
        ID,
        &[],
        &[
            "3D Printing",
            "For a 0.4 mm nozzle. Good values to start with: print a test piece.",
            "Fig. 1.",
            "Holes for threaded inserts",
            "M2",
            "M2.5",
            "M3",
            "M4",
            "M5",
            "Insert, true size",
            "Hole and smallest wall, true size",
            "Hole, finished",
            "3.2",
            "4",
            "4",
            "5.7",
            "6.5",
            "Wall, at least",
            "1.3",
            "1.6",
            "1.6",
            "2.1",
            "2.6",
            "By maker: 5.6 or 5.7 for M4, 6.4 or 6.5 for M5. Make the hole 1 mm deeper.",
            "Fig. 2.",
            "How much gap? On each side",
            "Press",
            "about 0.1",
            "Snug",
            "0.1 to 0.2",
            "Slides",
            "0.2 to 0.3",
            "Turns",
            "0.3 to 0.5",
            "Pin 8 mm, gap 0.2 mm: draw the hole 8.4 mm.",
            "Every printer is different: test it once.",
            "Fig. 3.",
            "Holes come out small",
            "Red: as drawn",
            "Blue: as printed",
            "Draw it about 0.2 mm larger. The gaps in Fig. 2 already have that.",
            "Then measure.",
            "Fig. 4.",
            "Without support",
            "45°",
            "overhang to 45°",
            "10 mm",
            "bridge, usually fine",
            "Fig. 5.",
            "Materials",
            "PLA",
            "PETG",
            "ABS / ASA",
            "TPU 95A",
            "Nozzle °C Bed °C",
            "Gets soft at °C",
            "Good for",
            "Watch out",
            "Dry it, °C",
            "190 to 230 35 to 65",
            "220 to 270 60 to 90",
            "230 to 280 80 to 110",
            "210 to 245 30 to 75",
            "about 55",
            "about 70",
            "85 to 100",
            "-",
            "models, easy to print",
            "tough parts",
            "warm places, ASA outdoors",
            "soft, flexible parts",
            "hot cars",
            "strings",
            "warps; fumes: fresh air",
            "print it slowly",
            "45 to 55, 6 to 8 h",
            "55 to 65, 6 to 8 h",
            "80, 4 to 8 h",
            "60 to 70, 4 to 8 h",
            "Over 240 °C only with an all-metal hot end. A PTFE tube in it gives off toxic fumes.",
            "Your spool says something else? The spool wins.",
            "Fig. 6.",
            "Walls and layers",
            "2 lines at least, 4 for strong parts",
            "0.45",
            "0.9",
            "1.35",
            "1.8",
            "Layer 0.1 to 0.3 mm, normal 0.2 mm",
            "Fig. 7.",
            "The nozzle",
            "layers",
            "warm bed",
            "Before you print",
            "Print a small test piece first.",
            "Bottom edge: a 45° chamfer keeps it in size.",
            "Stronger part? More walls.",
            "Must a hole be exact? Print it smaller and drill it.",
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
    check_opens_without_a_model(ID, "Without support");
}

#[test]
fn lines_keep_apart() {
    check_lines_keep_apart(ID, &[]);
}
