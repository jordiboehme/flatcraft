//! Name and number: a sign with a double frame for the door, two name plates
//! for the letterbox and three numbers for the bins, in one vinyl. The two
//! plates are linked copies and so are the three numbers.

use super::*;

pub const DESIGNS: &[Design] = &[Design::new("name-and-number", name_and_number)];

/// What the example says.
const NAME: &str = "BERG";
const NUMBER: &str = "42";

/// The sign for the door: top left corner, size and middle on the mat, mm.
const DOOR: (f64, f64, f64, f64) = (55.0, 10.0, 190.0, 156.0);
const MIDDLE: f64 = DOOR.0 + DOOR.2 / 2.0;

/// The name plates: size, and their top edge.
const PLATE: (f64, f64) = (138.0, 32.0);
const PLATES_Y: f64 = 177.0;

/// The bin numbers: the height of the digits, their top edge and the
/// middles of the three.
const BIN_CAP: f64 = 40.0;
const BINS_Y: f64 = 222.0;
const BINS_X: [f64; 3] = [53.0, 150.0, 247.0];

/// A rectangle with round corners, moved `d` mm inwards.
fn rect(x: f64, y: f64, w: f64, h: f64, r: f64, d: f64) -> String {
    poly(&rounded_rect(x + d, y + d, w - 2.0 * d, h - 2.0 * d, r - d))
}

/// A twinkle of four tips, `size` mm from tip to tip, its sides curved in.
fn twinkle(x: f64, y: f64, size: f64) -> String {
    let (h, k) = (size / 2.0, size * 0.09);
    format!(
        r#"<path d="M{x} {t} Q{a} {b} {r} {y} Q{a} {e} {x} {bt} Q{c} {e} {l} {y} Q{c} {b} {x} {t} Z"/>"#,
        t = y - h,
        bt = y + h,
        l = x - h,
        r = x + h,
        a = x + k,
        c = x - k,
        b = y - k,
        e = y + k,
    )
}

/// The double frame of the door sign: a band of 4 mm and a fine line inside.
fn frame() -> String {
    let (x, y, w, h) = DOOR;
    [
        rect(x, y, w, h, 13.0, 0.0),
        rect(x, y, w, h, 13.0, 4.0),
        rect(x, y, w, h, 13.0, 8.5),
        rect(x, y, w, h, 13.0, 10.3),
    ]
    .concat()
}

/// The line between number and name, with a twinkle in its middle.
fn divider() -> String {
    let y = DOOR.1 + 105.0;
    let bar = |x0: f64, x1: f64| poly(&rounded_rect(x0, y - 1.0, x1 - x0, 2.0, 1.0));
    [
        bar(MIDDLE - 68.0, MIDDLE - 11.0),
        twinkle(MIDDLE, y, 12.0),
        bar(MIDDLE + 11.0, MIDDLE + 68.0),
    ]
    .concat()
}

/// A text with its capitals from `top` down, `cap` mm high, in the middle of
/// `x`.
fn text(s: &Session, words: &str, cap: f64, spacing: f64, x: f64, top: f64) -> u64 {
    let id = run(
        s,
        "object.text",
        json!({
            "text": words,
            "font": { "family": "IBM Plex Sans", "style": "SemiBold" },
            "size_mm": cap,
            "letter_spacing_mm": spacing,
            "align": "centre",
            "draw": "outline",
            "at": { "x": x, "y": top + cap },
        }),
    )["id"]
        .as_u64()
        .unwrap();
    // The room after the last letter counts for the alignment: take it out.
    let (x0, _, x1, _) = bounds(s, id);
    run(
        s,
        "object.move",
        json!({ "ids": [id], "dx_mm": x - (x0 + x1) / 2.0 }),
    );
    id
}

fn group(s: &Session, name: &str, ids: &[u64]) -> u64 {
    run(s, "object.group", json!({ "ids": ids, "name": name }))["group_id"]
        .as_u64()
        .unwrap()
}

/// The sign for the door: frame, number, line and name.
fn door(s: &Session) {
    let (_, y, _, _) = DOOR;
    let parts = [
        import(s, "Frame", &frame()),
        text(s, NUMBER, 66.0, 3.0, MIDDLE, y + 24.0),
        import(s, "Divider", &divider()),
        text(s, NAME, 20.0, 5.0, MIDDLE, y + 117.0),
    ];
    group(s, "Door sign", &parts);
}

/// A name plate for the letterbox and its linked copy beside it.
fn plates(s: &Session) {
    let (w, h) = PLATE;
    let gap = 9.0;
    let x = (300.0 - 2.0 * w - gap) / 2.0;
    let (cx, cy) = (x + w / 2.0, PLATES_Y + h / 2.0);
    let parts = [
        import(s, "Plate", &rect(x, PLATES_Y, w, h, 6.0, 0.0)),
        text(s, NAME, 16.0, 4.0, cx, cy - 8.0),
        import(
            s,
            "Stars",
            &format!(
                "{}{}",
                twinkle(cx - 49.0, cy, 9.0),
                twinkle(cx + 49.0, cy, 9.0)
            ),
        ),
    ];
    let plate = group(s, "Letterbox plate", &parts);
    run(
        s,
        "object.copies",
        json!({ "id": plate, "count": 1, "gap_x_mm": gap, "linked": true }),
    );
}

/// The number for one bin and two linked copies of it.
fn bins(s: &Session) {
    let first = text(s, NUMBER, BIN_CAP, 3.0, BINS_X[0], BINS_Y);
    let (x0, _, x1, _) = bounds(s, first);
    let gap = BINS_X[1] - BINS_X[0] - (x1 - x0);
    run(
        s,
        "object.copies",
        json!({ "id": first, "count": 2, "gap_x_mm": gap, "linked": true }),
    );
}

fn name_and_number(s: &Session) {
    run(
        s,
        "job.set_material",
        json!({ "id": "adhesive-vinyl-permanent" }),
    );
    door(s);
    plates(s);
    bins(s);
    run(
        s,
        "document.set_notes",
        json!({ "description": DESCRIPTION, "notes": NOTES }),
    );
    run(s, "object.select", json!({ "ids": [] }));
}

const DESCRIPTION: &str =
    "One sign for the door, two plates for the letterbox, three numbers for the bins";

const NOTES: &str = "One sign for the door, two name plates for the letterbox and three numbers for the bins.
The two plates are linked copies, and so are the three bin numbers. Change one and the others change too.
It needs a 12 x 12 inch mat.

Make it yours
1. On the mat, double-click BERG on the door. The sign is a group, so this picks the name.
2. Double-click it again and type your name in capital letters.
3. Do the same with BERG on one plate. The other plate follows.
4. Do the same with 42 on the door and type your house number.
5. Double-click one of the bin numbers and type it again. The other two follow.

A long name
1. Double-click the name once. Its settings show on the right.
2. Set Letter spacing to 0.5 mm.
3. Set Size to 11 mm on the door, or to 8.5 mm on a plate.
4. In the Objects list, open Letterbox plate with its small arrow.
5. Point at Stars and click the eye. Do this for both plates.
A G has a very fine slit in this font below 13 mm, and a B below 11 mm. Weed it gently.

A long number
Make its Size smaller until it fits.

Cut and weed
1. Cut the vinyl with the shiny side up.
2. Peel off the vinyl around the pieces.
3. Weed inside the frame and the letters.
4. On the plates, weed the letters and the stars.
5. Leave the small middles of B and R in place.
6. Put transfer tape on each piece and rub it down.
7. Clean the door, the letterbox or the bin with alcohol and let it dry.
8. Stick the piece on and rub it down.
9. Peel the tape off slowly.";

/// Every text object with these words: (id, box).
fn texts(s: &Session, words: &str) -> Vec<(u64, kurbo::Rect)> {
    let ids: Vec<u64> = {
        let st = s.lock().unwrap();
        st.doc()
            .document
            .objects
            .iter()
            .filter(|o| o.text.as_ref().is_some_and(|t| t.string == words))
            .map(|o| o.id.0)
            .collect()
    };
    ids.into_iter()
        .map(|id| {
            let (x0, y0, x1, y1) = bounds(s, id);
            (id, kurbo::Rect::new(x0, y0, x1, y1))
        })
        .collect()
}

/// The box of the object named `name`, the first of that name.
fn box_of(s: &Session, name: &str) -> Vec<kurbo::Rect> {
    let ids: Vec<u64> = {
        let st = s.lock().unwrap();
        st.doc()
            .document
            .objects
            .iter()
            .filter(|o| o.name == name)
            .map(|o| o.id.0)
            .collect()
    };
    ids.into_iter()
        .map(|id| {
            let (x0, y0, x1, y1) = bounds(s, id);
            kurbo::Rect::new(x0, y0, x1, y1)
        })
        .collect()
}

#[test]
fn six_pieces_with_linked_plates_and_linked_bin_numbers() {
    let (_dir, s) = open("name-and-number");
    // Door, two plates, three bin numbers; the number is also on the door.
    assert_eq!(texts(&s, NAME).len(), 3);
    assert_eq!(texts(&s, NUMBER).len(), 4);
    assert_eq!(box_of(&s, "Plate").len(), 2);
    let st = s.lock().unwrap();
    let group = |words: &str| {
        let mut groups: Vec<_> = st
            .doc()
            .document
            .objects
            .iter()
            .filter(|o| o.text.as_ref().is_some_and(|t| t.string == words))
            .filter_map(|o| o.link_group)
            .collect();
        groups.sort();
        groups
    };
    // The plates share one group of names, the bins one group of numbers.
    let names = group(NAME);
    assert_eq!(names.len(), 2, "{names:?}");
    assert_eq!(names[0], names[1]);
    let numbers = group(NUMBER);
    assert_eq!(numbers.len(), 3, "{numbers:?}");
    assert!(numbers.iter().all(|g| *g == numbers[0]));
}

/// A longer name and number, set as the notes say: the copies follow, and
/// all stays inside its sign, apart and easy to weed.
#[test]
fn a_longer_name_and_number_follow_the_copies_and_stay_inside() {
    let (_dir, s) = open("name-and-number");
    let name_ids: Vec<u64> = texts(&s, NAME).iter().map(|t| t.0).collect();
    let number_ids: Vec<u64> = texts(&s, NUMBER).iter().map(|t| t.0).collect();
    let (door_name, plate_name) = (name_ids[0], name_ids[1]);
    let (door_number, bin_number) = (number_ids[0], number_ids[1]);
    let set = |id: u64, words: &str, cap: f64, spacing: f64| {
        run(
            &s,
            "object.set_text",
            json!({ "id": id, "text": words, "size_mm": cap, "letter_spacing_mm": spacing }),
        );
    };
    set(door_name, "SCHMIDT-ROTTLUFF", 11.0, 0.5);
    set(plate_name, "SCHMIDT-ROTTLUFF", 8.5, 0.5);
    set(door_number, "128", 56.0, 3.0);
    set(bin_number, "128", 36.0, 2.0);
    let stars: Vec<u64> = {
        let st = s.lock().unwrap();
        let doc = &st.doc().document;
        let stars = doc.objects.iter().filter(|o| o.name == "Stars");
        stars.map(|o| o.id.0).collect()
    };
    run(
        &s,
        "object.set_visible",
        json!({ "ids": stars, "visible": false }),
    );
    let longer = texts(&s, "SCHMIDT-ROTTLUFF");
    assert_eq!(longer.len(), 3, "both plates follow");
    let numbers = texts(&s, "128");
    assert_eq!(numbers.len(), 4, "all bins follow");
    let (x, y, w, h) = DOOR;
    let inside_frame = kurbo::Rect::new(x + 13.0, y + 13.0, x + w - 13.0, y + h - 13.0);
    for (id, b) in longer.iter().chain(&numbers) {
        if *id == door_name || *id == door_number {
            assert_eq!(inside_frame.union(*b), inside_frame, "{b:?}");
        }
    }
    let plates = box_of(&s, "Plate");
    for (id, b) in &longer {
        if *id != door_name {
            assert!(
                plates
                    .iter()
                    .any(|p| p.inflate(-4.0, -4.0).union(*b) == p.inflate(-4.0, -4.0)),
                "{b:?} {plates:?}"
            );
        }
    }
    let blade = BladeLines::of(&s);
    let narrow = narrow_places(&blade);
    assert!(narrow.is_empty(), "{narrow:#?}");
    let small = small_parts(&blade);
    assert!(small.is_empty(), "{small:#?}");
}
