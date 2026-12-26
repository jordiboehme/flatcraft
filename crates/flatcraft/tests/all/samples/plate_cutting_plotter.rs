//! The Cutting Plotter, a workshop plate: the drag knife, its offset, the
//! three blades and the way of a job. The lines are in `drawn/`, see
//! `drawn.rs`.

use super::*;

pub const DESIGNS: &[Design] = &[
    Design::new("cutting-plotter", |s| plate(s, &PLATE, Sheet::Large)),
    Design::new("cutting-plotter-a4", |s| plate(s, &PLATE, Sheet::A4)),
    Design::new("cutting-plotter-a4-landscape", |s| {
        plate(s, &PLATE, Sheet::A4Landscape)
    }),
];

const ID: &str = "cutting-plotter";

const PLATE: Plate = Plate {
    id: ID,
    description: "How the knife of a cutting plotter works, which blade fits, what a good test cut looks like and how a job goes, for the wall of a workshop. Drawn with two pens, nothing is cut.",
    intro: "A sheet for the wall beside your plotter: how the small knife works, what a good test cut looks like, and what comes after what.",
    true_size: "- The angles of the blades in Fig. 3 are right.
- All other figures are drawn much larger than the real thing. A real knife is offset by less than 1 mm.",
    limits: "- There is no number for force, speed or offset on the sheet. They belong to your blade, your material and your machine, so make a test cut.
- Some makers count the angle of a blade from the material, others from the shaft. The same blade can be called 60° or 30°.
- The test cut in Fig. 4 is for film on a backing. Paper and card on a mat have no backing, there the knife must go through.
- Many programs mirror iron-on film on their own. Look at the preview, or it is mirrored two times.
- Read the packet of iron-on film before you press it, for the heat, the time and the side that goes up.",
};

/// The angle in degrees that a line from `tip` to `p` has over the ground.
fn angle(tip: kurbo::Point, p: kurbo::Point) -> f64 {
    (tip.y - p.y).atan2(p.x - tip.x).to_degrees()
}

fn assert_angle(what: &str, drawn: f64, wanted: f64) {
    let off = (drawn - wanted).abs();
    assert!(off < 0.2, "{what} is {drawn:.2} degrees, not {wanted}");
}

/// The cutting edge, the red arc and the number agree. The steep blade has
/// a second arc, between the upright shaft and the edge.
#[test]
fn every_blade_has_its_angle() {
    each_sheet(ID, |sheet, drawn| {
        for wanted in [30.0, 45.0, 60.0] {
            let one = |name: &str| -> Vec<kurbo::Point> {
                let lines = drawn.lines_of("Fig. 3", name);
                assert_eq!(lines.len(), 1, "{sheet:?}: {name}");
                lines[0].points.clone()
            };
            let what = format!("{sheet:?}: blade {wanted}");
            let blade = one(&format!("Blade {wanted}"));
            let tip = *blade.iter().max_by(|a, b| a.y.total_cmp(&b.y)).unwrap();
            // The upright line of the shaft and the edge start at the tip.
            let angles = blade.iter().filter(|p| p.distance(tip) > 0.1);
            let lowest = angles.map(|p| angle(tip, *p)).fold(90.0, f64::min);
            assert_angle(&what, lowest, wanted);
            let ends = |name: &str| {
                let arc = one(name);
                let (a, b) = (angle(tip, arc[0]), angle(tip, arc[arc.len() - 1]));
                (a.min(b), a.max(b))
            };
            let (from, to) = ends(&format!("Angle {wanted} from the material"));
            assert_angle(&what, from, 0.0);
            assert_angle(&what, to, wanted);
            if wanted == 60.0 {
                let (from, to) = ends("Angle 30 from the shaft");
                assert_angle(&what, from, 60.0);
                assert_angle(&what, to, 90.0);
            }
        }
    });
}

/// The knife goes through the film and the glue and only touches the
/// backing; not deep enough and too deep are what their names say.
#[test]
fn every_test_cut_is_as_deep_as_it_says() {
    each_sheet(ID, |sheet, drawn| {
        let mut layers: Vec<f64> = drawn
            .points_of("Fig. 4", "Film, glue, backing")
            .iter()
            .map(|p| p.y)
            .collect();
        layers.sort_by(f64::total_cmp);
        layers.dedup_by(|a, b| (*a - *b).abs() < 0.05);
        let [top, glue, backing, end] = layers[..] else {
            panic!("{sheet:?}: {layers:?}");
        };
        assert!(top < glue);
        let mut cuts: Vec<_> = drawn
            .lines_of("Fig. 4", "Knife cuts")
            .into_iter()
            .map(line_box)
            .collect();
        cuts.sort_by(|a, b| a.x0.total_cmp(&b.x0));
        assert_eq!(cuts.len(), 6, "{sheet:?}");
        for (k, cut) in cuts.iter().enumerate() {
            let depth = cut.y1;
            match k / 2 {
                0 => assert!(
                    depth > backing && depth < backing + 0.3 * (end - backing),
                    "{sheet:?}: good {depth}"
                ),
                1 => assert!(depth < glue, "{sheet:?}: not deep enough {depth}"),
                _ => same_size(&format!("{sheet:?}: too deep"), depth, end),
            }
        }
    });
}

#[test]
fn every_figure_has_its_words() {
    check_stacks(
        ID,
        "Fig. 2",
        &[
            &["Right", "corners are sharp"],
            &["Too small", "corners are round"],
            &["Too large", "corners have horns"],
        ],
    );
    check_stacks(
        ID,
        "Fig. 4",
        &[
            &["Good", "film comes off, only a light trace on the backing"],
            &["Not deep enough", "film tears or stays"],
            &["Too deep", "the backing is cut and falls apart"],
        ],
    );
    check_stacks(
        ID,
        "Fig. 5",
        &[
            &["Test", "small shape"],
            &["Cut", "film up"],
            &["Weed", "pull the rest off"],
            &["Tape", "over the design"],
            &["Rub, turn", "peel the backing"],
            &["Stick", "and rub again"],
            &["Peel", "the tape, flat"],
        ],
    );
}

/// The letters beside the arrow are the same ones, seen in a mirror.
#[test]
fn the_second_letters_are_mirrored() {
    each_sheet(ID, |sheet, drawn| {
        let letters = drawn.objects.iter().filter(|o| o.name == "ABC");
        let mut letters: Vec<_> = letters.map(|o| &o.transform).collect();
        letters.sort_by(|a, b| a.center_mm.x.total_cmp(&b.center_mm.x));
        let mirrored: Vec<bool> = letters.iter().map(|t| t.mirror).collect();
        assert_eq!(mirrored, [false, true], "{sheet:?}");
    });
}

#[test]
fn it_says_the_checked_words() {
    check_says(
        ID,
        &[],
        &[
            "The Cutting Plotter",
            "How a small knife that drags behind makes sharp corners.",
            "Fig. 1.",
            "The drag knife",
            "1",
            "The shaft turns freely",
            "2",
            "Middle of the shaft",
            "3",
            "Tip: a little behind it",
            "offset",
            "moves",
            "Fig. 2.",
            "Offset set right?",
            "Right",
            "corners are sharp",
            "Too small",
            "corners are round",
            "Too large",
            "corners have horns",
            "The offset belongs to the blade. The packet or the shop names it.",
            "Fig. 3.",
            "Which blade?",
            "30°",
            "thin film",
            "45°",
            "most jobs",
            "60°",
            "30°",
            "thick material",
            "One blade, two names: 60° from the material, 30° from the shaft. Ask the shop which one it means.",
            "Fig. 4.",
            "The test cut, seen from the side",
            "Good",
            "film comes off, only a light trace on the backing",
            "Not deep enough",
            "film tears or stays",
            "Too deep",
            "the backing is cut and falls apart",
            "Glue and backing are the two layers under the film.",
            "New material, new blade: cut a small test first.",
            "Fig. 5.",
            "One job, step by step",
            "1",
            "Test",
            "small shape",
            "2",
            "Cut",
            "film up",
            "3",
            "Weed",
            "pull the rest off",
            "4",
            "Tape",
            "over the design",
            "5",
            "Rub, turn",
            "peel the backing",
            "6",
            "Stick",
            "and rub again",
            "7",
            "Peel",
            "the tape, flat",
            "Most iron-on film needs no tape: it brings its own carrier.",
            "Fig. 6.",
            "Overcut",
            "start",
            "The knife goes a little past the start, about 0.5 to 1 mm. Then the shape comes out clean.",
            "Fig. 7.",
            "Iron-on film",
            "ABC",
            "ABC",
            "Mirror the design. Printed film: read the packet.",
            "To cut: shiny side down.",
            "Cut, weed, press.",
            "To press: shiny side up.",
            "Cut a test piece first.",
            "Mirror it once, not twice.",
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
    check_opens_without_a_model(ID, "Which blade?");
}

#[test]
fn lines_keep_apart() {
    check_lines_keep_apart(ID, &[]);
}
