//! Screws, Nuts and Holes, a workshop plate: screws, heads, nuts and holes
//! in true size, with the drills and keys for them. The lines are in
//! `drawn/`, see `drawn.rs`; the numbers are checked in the facts list.

use super::*;

pub const DESIGNS: &[Design] = &[
    Design::new("screws-nuts-and-holes", |s| plate(s, &PLATE, Sheet::Large)),
    Design::new("screws-nuts-and-holes-a4", |s| plate(s, &PLATE, Sheet::A4)),
    Design::new("screws-nuts-and-holes-a4-landscape", |s| {
        plate(s, &PLATE, Sheet::A4Landscape)
    }),
];

const ID: &str = "screws-nuts-and-holes";

const PLATE: Plate = Plate {
    id: ID,
    description: "Metric screws from M2 to M12 with their nuts, holes, drills and keys, for the wall of a workshop. Drawn with two pens, nothing is cut.",
    intro: "A sheet for the wall of your workshop: metric screws from M2 to M12, and which drill and which key they need.",
    true_size: "- Fig. 1 to 4 show the screws, heads, nuts and holes in true size. Lay your screw on it and you know which one it is.
- The caliper and the nut in Fig. 7 are true size too.
- The length of the screws means nothing. Fig. 5 and Fig. 6 are drawn larger.",
    limits: "- The table is for the normal, coarse thread. A fine thread needs another drill.
- Drill for the thread is for a tap that cuts. A tap that presses the thread into the metal needs a larger hole.
- Hex key is for cap screws like in Fig. 1. Other heads can need a smaller key.
- How deep the thread must go is a rule of thumb. If people can get hurt when a screw breaks, ask someone who calculates such joints.
- Try drill and tap in a piece of the same metal first.",
};

/// From `second-check.md`, plate 12: name, pitch, drill for the thread,
/// drill to pass, hex key and spanner. The heads are from `screws.md`
/// (ISO 4762).
const M: [&str; 9] = ["M2", "M2.5", "M3", "M4", "M5", "M6", "M8", "M10", "M12"];
const SIZE: [f64; 9] = [2.0, 2.5, 3.0, 4.0, 5.0, 6.0, 8.0, 10.0, 12.0];
const HEAD: [f64; 9] = [3.8, 4.5, 5.5, 7.0, 8.5, 10.0, 13.0, 16.0, 18.0];
const ROWS: [&[&str]; 6] = [
    &M,
    &[
        "Drill for the thread",
        "1.6",
        "2.05",
        "2.5",
        "3.3",
        "4.2",
        "5",
        "6.8",
        "8.5",
        "10.2",
    ],
    &[
        "Drill to pass",
        "2.4",
        "2.9",
        "3.4",
        "4.5",
        "5.5",
        "6.6",
        "9",
        "11",
        "13.5",
    ],
    &[
        "Pitch (coarse thread)",
        "0.4",
        "0.45",
        "0.5",
        "0.7",
        "0.8",
        "1",
        "1.25",
        "1.5",
        "1.75",
    ],
    &["Hex key", "1.5", "2", "2.5", "3", "4", "5", "6", "8", "10"],
    &[
        "Spanner", "4", "5", "5.5", "7", "8", "10", "13", "16 / 17", "18 / 19",
    ],
];

/// A row of the table as numbers. Of "16 / 17" it is the first, the ISO
/// size.
fn row(k: usize) -> Vec<f64> {
    let first = |t: &&str| t.split(' ').next().unwrap().parse().unwrap();
    ROWS[k][1..].iter().map(first).collect()
}

#[test]
fn every_screw_has_its_true_size() {
    let (drill, pass, key, nut) = (row(1), row(2), row(4), row(5));
    each_sheet(ID, |sheet, drawn| {
        let check = |group, name, sizes: &[f64]| check_widths(sheet, drawn, group, name, sizes);
        check("Fig. 1", "Screw heads", &HEAD);
        check("Fig. 1", "Threads", &SIZE);
        check("Fig. 2", "Heads", &HEAD);
        check("Fig. 2", "Sockets", &key);
        check("Fig. 3", "Nuts", &nut);
        check("Fig. 3", "Thread, inside", &drill);
        // The smaller ones have no room for a second line.
        check("Fig. 3", "Thread, outside", &SIZE[3..]);
        check("Fig. 4", "Holes to pass", &pass);
        check("Fig. 4", "Holes for the thread", &drill);
    });
}

/// The threads climb to the right, as on every screw that turns in to the
/// right.
#[test]
fn the_threads_are_right_handed() {
    each_sheet(ID, |sheet, drawn| {
        let turns = drawn.lines_of("Fig. 1", "Turns");
        assert!(turns.len() > 9 * 10);
        for l in turns {
            let (a, b) = (l.points[0], l.points[l.points.len() - 1]);
            let (left, right) = if a.x < b.x { (a, b) } else { (b, a) };
            assert!(right.y < left.y, "{sheet:?}: {left:?} {right:?}");
        }
    });
}

/// It holds a nut of M10, 16 mm, and its slider stands there.
#[test]
fn the_caliper_reads_16_mm() {
    each_sheet(ID, |sheet, drawn| {
        let left = |name| {
            let lines = drawn.lines_of("Fig. 7", name).into_iter().map(line_box);
            let mut x: Vec<f64> = lines.map(|b| b.x0).collect();
            x.sort_by(f64::total_cmp);
            x
        };
        let (scale, small) = (left("Scale"), left("Small scale"));
        assert_eq!(scale.len(), 54);
        assert_eq!(small.len(), 11);
        same_size(&format!("{sheet:?}: reading"), small[0] - scale[0], 16.0);
        same_size(
            &format!("{sheet:?}: small scale"),
            small[10] - small[0],
            19.0,
        );
        let jaw = |name| line_box(drawn.lines_of("Fig. 7", name)[0]);
        let gap = jaw("Slider").x0 - jaw("Fixed jaw").x1;
        same_size(&format!("{sheet:?}: jaws"), gap, 16.0);
    });
}

/// The flanks of the thread stand at 60 degrees, and the pitch goes from
/// tip to tip.
#[test]
fn the_thread_has_60_degrees() {
    each_sheet(ID, |sheet, drawn| {
        let cut = &drawn.lines_of("Fig. 6", "The cut")[0].points;
        let steep: Vec<f64> = cut
            .windows(2)
            .map(|w| (w[1].y - w[0].y).abs().atan2((w[1].x - w[0].x).abs()))
            .map(f64::to_degrees)
            .filter(|a| (10.0..80.0).contains(a))
            .collect();
        assert_eq!(steep.len(), 6);
        // Two flanks and the angle between them: 180 = 60 + 60 + 60.
        for a in steep {
            assert!((a - 60.0).abs() < 0.2, "{sheet:?}: {a}");
        }
    });
}

#[test]
fn the_table_has_the_checked_numbers() {
    check_table(ID, "Table", &ROWS);
}

#[test]
fn it_says_the_checked_words() {
    check_says(
        ID,
        &["Table"],
        &[
            "Screws, Nuts and Holes",
            "Diameters, heads, nuts and holes are drawn in true size. Lay your screw on it.",
            "Fig. 1.",
            "Cap screw, with hex socket",
            "Fig. 2.",
            "Its head, for the key",
            "Fig. 3.",
            "Hex nut, for the spanner",
            "Fig. 4.",
            "Holes: to pass,",
            "for the thread",
            "Fig. 5.",
            "The joint",
            "1",
            "Head",
            "2",
            "Hole to pass",
            "3",
            "Thread, at least: once the size in steel, twice in aluminium",
            "4",
            "Leave some room here",
            "Fig. 6.",
            "The thread",
            "pitch",
            "60°",
            "Drill for the thread = about size minus pitch",
            "M6: 6 - 1 = 5 mm",
            "(for a tap that cuts)",
            "Fig. 7.",
            "It reads about 16 mm",
            "1",
            "2",
            "3",
            "4",
            "5",
            "All sizes in mm. Spanner sizes: ISO / older DIN",
            "Righty tighty",
            "Lefty loosey",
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
    check_opens_without_a_model(ID, "Righty tighty");
}

#[test]
fn lines_keep_apart() {
    check_lines_keep_apart(ID, &[]);
}
