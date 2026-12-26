//! Electronics for Now and Then, a workshop plate: the LED and its
//! resistor, the colours of resistors, the breadboard and the meter. The
//! lines are in `drawn/`, see `drawn.rs`.

use super::*;

pub const DESIGNS: &[Design] = &[
    Design::new("electronics-for-now-and-then", |s| {
        plate(s, &PLATE, Sheet::Large)
    }),
    Design::new("electronics-for-now-and-then-a4", |s| {
        plate(s, &PLATE, Sheet::A4)
    }),
    Design::new("electronics-for-now-and-then-a4-landscape", |s| {
        plate(s, &PLATE, Sheet::A4Landscape)
    }),
];

const ID: &str = "electronics-for-now-and-then";

const PLATE: Plate = Plate {
    id: ID,
    description: "The LED and its resistor, the colours on a resistor, the breadboard and the meter, for everybody who builds a small circuit now and then. Drawn with two pens, nothing is cut.",
    intro: "A sheet for the wall of your workshop: which way round an LED goes, which resistor it needs, and how to measure without breaking the meter.",
    true_size: "- The holes of the breadboard in Fig. 5 have the true distance, 2.54 mm. Lay a chip or a pin header on it.
- The two long rows at the top can sit at another place on your board.
- All other figures only show the idea.",
    limits: "- The sheet is for batteries and small supplies up to 12 V. Never use it for mains power.
- The resistors are for normal small LEDs with about 10 mA. LEDs with much light need another way.
- The voltage of an LED is about 2 V or 3 V. The data sheet of your LED is better.
- The colours under Good to have are for resistors with 4 bands. With 5 bands the same value has other colours.
- ohm is the unit that is often written with a Greek letter. 1 k ohm is 1000 ohm.
- After you measured amps, put the red plug back at once. This mistake breaks many meters.",
};

/// The distance from hole to hole, and over the middle.
const PITCH: f64 = 2.54;
const MIDDLE: f64 = 7.62;

#[test]
fn the_breadboard_has_its_true_size() {
    each_sheet(ID, |sheet, drawn| {
        let holes = drawn.lines_of("Fig. 5", "Holes").into_iter().map(line_box);
        let holes: Vec<_> = holes.map(|b| b.center()).collect();
        let steps = |mut at: Vec<f64>| -> Vec<f64> {
            at.sort_by(f64::total_cmp);
            at.dedup_by(|a, b| (*a - *b).abs() < 0.1);
            at.windows(2).map(|w| w[1] - w[0]).collect()
        };
        let across = steps(holes.iter().map(|p| p.x).collect());
        assert_eq!(across.len(), 25, "{sheet:?}");
        for d in across {
            same_size(&format!("{sheet:?}: hole to hole"), d, PITCH);
        }
        // Two long rows at the top, then five rows, the middle, five rows.
        let down = steps(holes.iter().map(|p| p.y).collect());
        assert_eq!(down.len(), 11, "{sheet:?}");
        for (k, d) in down[2..].iter().enumerate() {
            let wanted = if k == 4 { MIDDLE } else { PITCH };
            same_size(&format!("{sheet:?}: row to row"), *d, wanted);
        }
    });
}

/// "Five holes in a frame are one wire."
#[test]
fn every_frame_holds_five_holes() {
    each_sheet(ID, |sheet, drawn| {
        let holes = drawn.lines_of("Fig. 5", "Holes").into_iter().map(line_box);
        let holes: Vec<_> = holes.map(|b| b.center()).collect();
        let frames = drawn.lines_of("Fig. 5", "Five holes");
        assert_eq!(frames.len(), 8, "{sheet:?}");
        for frame in frames.into_iter().map(line_box) {
            let inside: Vec<_> = holes.iter().filter(|p| frame.contains(**p)).collect();
            assert_eq!(inside.len(), 5, "{sheet:?}: {frame:?}");
            assert!(inside.iter().all(|p| (p.x - inside[0].x).abs() < 0.02));
        }
    });
}

/// The plus sign stands at the long line of the battery, and the LED points
/// away from it.
#[test]
fn the_long_line_of_the_battery_is_plus() {
    each_sheet(ID, |sheet, drawn| {
        let one = |name: &str| {
            let boxes = drawn.lines_of("Fig. 2", name).into_iter().map(line_box);
            boxes.reduce(|a, b| a.union(b)).unwrap()
        };
        let (long, short) = (one("Battery, plus"), one("Battery, minus"));
        assert!(long.width() > 1.5 * short.width(), "{sheet:?}");
        let sign = one("Plus sign").center();
        let far = |b: kurbo::Rect| (b.center().y - sign.y).abs();
        assert!(far(long) < far(short), "{sheet:?}");
        // Plus is at the top of the loop, so the LED points down.
        let led = drawn.points_of("Fig. 2", "LED");
        let low = led.iter().map(|p| p.y).fold(f64::MIN, f64::max);
        let mut tips: Vec<_> = led.iter().filter(|p| (p.y - low).abs() < 0.02).collect();
        tips.dedup();
        assert_eq!(tips.len(), 1, "{sheet:?}: {tips:?}");
        assert!(long.center().y < short.center().y, "{sheet:?}");
    });
}

/// From `second-check.md` and `electronics.md`, plate 14.
#[test]
fn the_resistors_have_the_checked_values() {
    check_cells(
        ID,
        "Fig. 3",
        &[
            &["Supply", "red, orange, yellow", "blue, white, bright green"],
            &["3.3 V", "150 ohm", "not reliable"],
            &["5 V", "330 ohm", "220 ohm"],
            &["9 V", "820 ohm", "680 ohm"],
            &["12 V", "1 k ohm", "1 k ohm"],
        ],
    );
}

/// The colour code, the example and the values that are good to have.
#[test]
fn the_colours_have_the_checked_digits() {
    check_stacks(
        ID,
        "Fig. 4",
        &[
            &["black", "0", "x 1"],
            &["brown", "1", "x 10"],
            &["red", "2", "x 100"],
            &["orange", "3", "x 1 k"],
            &["yellow", "4", "x 10 k"],
            &["green", "5", "x 100 k"],
            &["blue", "6", "x 1 M"],
            &["violet", "7"],
            &["grey", "8"],
            &["white", "9"],
            &["3", "orange"],
            &["x 10", "brown"],
            &["5 %", "gold"],
            &["220 ohm", "red red brown"],
            &["330 ohm", "orange orange brown"],
            &["1 k ohm", "brown black red"],
            &["10 k ohm", "brown black orange"],
        ],
    );
}

#[test]
fn it_says_the_checked_words() {
    check_says(
        ID,
        &[],
        &[
            "Electronics for Now and Then",
            "Just enough to make it light up, and not go up in smoke. For batteries and small supplies up to 12 V.",
            "Fig. 1.",
            "The LED",
            "1",
            "Flat side: minus (-)",
            "2",
            "Short leg: minus (-)",
            "3",
            "Long leg: plus (+)",
            "Wrong way round it stays dark. At 9 or 12 V it can break.",
            "Fig. 2.",
            "Always with a resistor",
            "5 V",
            "330 ohm",
            "LED",
            "about 9 mA all the way round",
            "resistor = (supply - LED) / current",
            "(5 V - 2 V) / 0.01 A = 300 ohm",
            "Not in the box? Take the next larger one: 330 ohm.",
            "The resistor works on either side of the LED.",
            "Fig. 3.",
            "Which resistor?",
            "Supply",
            "red, orange, yellow",
            "blue, white, bright green",
            "3.3 V",
            "150 ohm",
            "not reliable",
            "5 V",
            "330 ohm",
            "220 ohm",
            "9 V",
            "820 ohm",
            "680 ohm",
            "12 V",
            "1 k ohm",
            "1 k ohm",
            "For about 10 mA. The LED takes about 2 V (red) or 3 V (blue, white).",
            "LEDs side by side: one resistor each.",
            "Larger value = less light, never harm.",
            "Fig. 4.",
            "Read a resistor",
            "3",
            "orange",
            "3",
            "orange",
            "x 10",
            "brown",
            "5 %",
            "gold",
            "33 x 10 = 330 ohm",
            "black",
            "0",
            "x 1",
            "brown",
            "1",
            "x 10",
            "red",
            "2",
            "x 100",
            "orange",
            "3",
            "x 1 k",
            "yellow",
            "4",
            "x 10 k",
            "green",
            "5",
            "x 100 k",
            "blue",
            "6",
            "x 1 M",
            "violet",
            "7",
            "grey",
            "8",
            "white",
            "9",
            "4 bands: two digits, zeros, how exact.",
            "5 bands: three digits, zeros, how exact.",
            "Good to have (4 bands)",
            "220 ohm",
            "red red brown",
            "330 ohm",
            "orange orange brown",
            "1 k ohm",
            "brown black red",
            "10 k ohm",
            "brown black orange",
            "Fig. 5.",
            "The breadboard, holes in true size",
            "Five holes in a frame are one wire.",
            "Each top row is its own long wire. On long boards it can stop in the middle.",
            "Fig. 6.",
            "Measure it",
            "V",
            "A",
            "Volts: beside the part",
            "power on",
            "Amps: in the line",
            "off, open the line, meter in, on",
            "Ohms: the part alone",
            "power off",
            "After amps: red plug back to V. Volts with the plug in the A hole: short circuit!",
            "Before you switch on",
            "Plus to plus, minus to minus.",
            "All parts share one minus (GND).",
            "A 3.3 V board takes no 5 V on its signal pins.",
            "Motors, relays, LED strips: never power them from a pin. Motor, relay: driver and diode.",
            "Smoke? Cut the power first, plug or battery. Then think.",
            "Mains power: leave it to someone who has learned it.",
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
    check_opens_without_a_model(ID, "Measure it");
}

#[test]
fn lines_keep_apart() {
    check_lines_keep_apart(ID, &["Battery, minus"]);
}
