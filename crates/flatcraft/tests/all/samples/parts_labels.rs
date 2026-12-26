//! Labels for parts boxes: 24 labels in one colour of vinyl, a plate with a
//! drawing cut out of it and the name as a text object. Screws are drawn in
//! their true size. Five labels have no name yet. Plates and drawings are the
//! finished ones in `stickers/parts-labels.json`, in mm from the top left
//! corner of each plate.

use serde_json::Value;

use super::*;

pub const DESIGNS: &[Design] =
    &[Design::new("labels-for-parts-boxes", parts_labels).with_narrow_spots(LETTER_SPOTS)];

/// Where a letter of IBM Plex at 8.5 mm is narrower than 1 mm: the ink traps
/// and slits in B, G, A, 3, 5, 6 and 8. The text object and the width in mm.
const LETTER_SPOTS: &[(&str, f64)] = &[
    ("BEARINGS", 0.69),
    ("BLADES", 0.81),
    ("CABLES", 0.81),
    ("M2.5", 0.51),
    ("M3", 0.95),
    ("M5", 0.51),
    ("M6", 0.46),
    ("M8", 0.88),
    ("MAGNETS", 0.69),
];

const DATA: &str = include_str!("stickers/parts-labels.json");

/// The height of the capitals of a name and the extra room after each letter.
const CAP: f64 = 8.5;
const SPACING: f64 = 0.45;

struct Label {
    /// The name of its group, and of its plate with "plate" behind it.
    name: String,
    at: (f64, f64),
    size: (f64, f64),
    /// The words, empty for a label without a name.
    words: String,
    /// Where the words start and their baseline, and the most room for them,
    /// all from the corner of the plate.
    text_at: (f64, f64),
    room: f64,
    /// The plate, the drawing and the dividing line, as path data.
    path: String,
}

fn labels() -> Vec<Label> {
    let data: Vec<Value> = serde_json::from_str(DATA).unwrap();
    let mut empty = 0;
    data.iter()
        .map(|l| {
            let f = |v: &Value| v.as_f64().unwrap();
            let words = l["name"]["text"].as_str().unwrap().to_string();
            let name = match words.as_str() {
                "" => {
                    empty += 1;
                    format!("Empty label {empty}")
                }
                w if w.starts_with('M') && w != "MAGNETS" => format!("{w} label"),
                "LEDS" => "LEDs label".to_string(),
                w => format!("{}{} label", &w[..1], w[1..].to_lowercase()),
            };
            let path = ["plate_d", "icon_d", "line_d"]
                .iter()
                .filter_map(|k| l[*k].as_str())
                .collect::<String>();
            Label {
                name,
                at: (f(&l["x"]), f(&l["y"])),
                size: (f(&l["w"]), f(&l["h"])),
                words,
                text_at: (f(&l["name"]["x"]), f(&l["name"]["baseline_y"])),
                room: f(&l["name"]["max_width"]),
                path,
            }
        })
        .collect()
}

fn parts_labels(s: &Session) {
    run(
        s,
        "job.set_material",
        json!({ "id": "adhesive-vinyl-permanent" }),
    );
    for label in labels() {
        let (x, y) = label.at;
        let plate_name = if label.words.is_empty() {
            label.name.clone()
        } else {
            format!("{} plate", label.name)
        };
        let plate = import(
            s,
            &plate_name,
            &format!(
                r#"<g transform="translate({x} {y})"><path fill-rule="evenodd" d="{}"/></g>"#,
                label.path
            ),
        );
        if label.words.is_empty() {
            continue;
        }
        let text = run(
            s,
            "object.text",
            json!({
                "text": label.words,
                "font": { "family": "IBM Plex Sans", "style": "SemiBold" },
                "size_mm": CAP,
                "letter_spacing_mm": SPACING,
                "align": "left",
                "draw": "outline",
                "at": { "x": x + label.text_at.0, "y": y + label.text_at.1 },
            }),
        )["id"]
            .as_u64()
            .unwrap();
        run(
            s,
            "object.group",
            json!({ "ids": [plate, text], "name": label.name }),
        );
    }
    run(
        s,
        "document.set_notes",
        json!({ "description": DESCRIPTION, "notes": NOTES }),
    );
    run(s, "object.select", json!({ "ids": [] }));
}

const DESCRIPTION: &str = "24 labels for parts boxes, cut from one colour of vinyl";

const NOTES: &str = "24 labels for parts boxes, in one colour of vinyl. The drawing and the name are cut out, so the box shows through.
The screws are drawn in their true size. Hold a screw against its label to be sure.
Five labels have no name yet.
It needs a 12 x 12 inch mat.

Change a name
1. On the mat, double-click the name. The label is a group, so this picks the words.
2. Double-click them again. Now you can type.
3. Press Cmd+A, or Ctrl+A on Windows and Linux, to select all of it.
4. Type your name in capital letters.
5. Press Esc.

How long a name can be
A screw label has room for about four letters or numbers, an empty one and the ones for Nuts, LEDs, Pens and Wire for about five, a long one for about nine.
For a longer name, set Size on the right to 5.5 mm. Then there is room for half as many again.
A very wide name, with several Ws or Ms, may need a smaller Size still. Look at the label before you cut.

Name an empty label
1. Click Text in the ribbon.
2. Click in the empty label, near its left edge, and type the name.
3. Press Esc.
4. On the right, set Size to 8.5 mm and Letter spacing to 0.45 mm. If the font is another one, pick IBM Plex Sans and the style SemiBold.
5. Drag the name to the middle of the label.

Cut and weed
1. Cut vinyl with the shiny side up.
2. Peel off the vinyl around the labels.
3. Weed the drawings, the letters and the thin lines.
4. Leave the loose middles in place, like those in the letters A, B, O and R, in the washers, the nut and the bearing.
5. Wipe the box with alcohol and let it dry.
6. Put transfer tape on a label and rub it down.
7. Stick the label on the box and rub it down.
8. Peel the tape off slowly.
The dot in M2.5 is tiny. Some letters and numbers, like B, G, 3, 5, 6 and 8, have very fine slits. Weed them gently.";

/// The boxes of the named labels: the label and the id of its words.
fn texts(s: &Session) -> Vec<(u64, Label)> {
    let ids: Vec<(u64, String)> = {
        let st = s.lock().unwrap();
        let doc = &st.doc().document;
        doc.objects
            .iter()
            .filter_map(|o| Some((o.id.0, o.text.as_ref()?.string.clone())))
            .collect()
    };
    let mut all = labels();
    ids.into_iter()
        .map(|(id, words)| {
            let i = all.iter().position(|l| l.words == words).unwrap();
            (id, all.remove(i))
        })
        .collect()
}

fn bounds_rect(s: &Session, id: u64) -> kurbo::Rect {
    let (x0, y0, x1, y1) = bounds(s, id);
    kurbo::Rect::new(x0, y0, x1, y1)
}

fn object_names(s: &Session) -> Vec<String> {
    let st = s.lock().unwrap();
    let doc = &st.doc().document;
    doc.objects.iter().map(|o| o.name.clone()).collect()
}

fn id_of(s: &Session, name: &str) -> u64 {
    let st = s.lock().unwrap();
    let doc = &st.doc().document;
    doc.objects.iter().find(|o| o.name == name).unwrap().id.0
}

#[test]
fn the_sheet_holds_24_labels_19_of_them_with_their_names() {
    let (_dir, s) = open("labels-for-parts-boxes");
    let groups: Vec<String> = {
        let st = s.lock().unwrap();
        let doc = &st.doc().document;
        doc.groups.iter().map(|g| g.name.clone()).collect()
    };
    let words = [
        "M2",
        "M2.5",
        "M3",
        "M4",
        "M5",
        "M6",
        "WASHERS",
        "INSERTS",
        "NUTS",
        "NOZZLES",
        "RESISTORS",
        "LEDS",
        "BEARINGS",
        "MAGNETS",
        "PENS",
        "CABLES",
        "BLADES",
        "WIRE",
        "M8",
    ];
    assert_eq!(
        texts(&s).iter().map(|t| &t.1.words).collect::<Vec<_>>(),
        words
    );
    assert_eq!(groups.len(), 19);
    for (group, word) in groups.iter().zip(words) {
        assert!(group.ends_with(" label"), "{group}");
        assert_ne!(group, "Leds label");
        assert_eq!(group.to_uppercase(), format!("{word} LABEL"));
    }
    let empty: Vec<String> = object_names(&s)
        .into_iter()
        .filter(|n| n.starts_with("Empty label"))
        .collect();
    assert_eq!(empty, [1, 2, 3, 4, 5].map(|i| format!("Empty label {i}")));
    assert_eq!(object_names(&s).len(), 19 * 2 + 5);
}

/// Each name is where the finished sheet has it: its ink starts and ends
/// inside the room, and its capitals are 8.5 mm high on the baseline.
#[test]
fn every_name_is_in_its_place() {
    let (_dir, s) = open("labels-for-parts-boxes");
    for (id, l) in texts(&s) {
        let b = bounds_rect(&s, id);
        let (x, y) = l.at;
        assert!(
            (b.y1 - (y + l.text_at.1)).abs() < 0.35,
            "{}: {b:?}",
            l.words
        );
        assert!((b.height() - CAP).abs() < 0.6, "{}: {b:?}", l.words);
        let ink = b.x0 - x - l.text_at.0;
        assert!((0.0..1.5).contains(&ink), "{}: {ink}", l.words);
        assert!(
            b.width() <= l.room,
            "{}: {} > {}",
            l.words,
            b.width(),
            l.room
        );
    }
}

/// The sheet is 289 x 169 mm, and every plate is as large as in the data.
#[test]
fn the_labels_are_as_large_as_the_drawing() {
    let (_dir, s) = open("labels-for-parts-boxes");
    let mut all: Option<kurbo::Rect> = None;
    for l in labels() {
        let name = if l.words.is_empty() {
            l.name.clone()
        } else {
            format!("{} plate", l.name)
        };
        let b = bounds_rect(&s, id_of(&s, &name));
        assert!(
            (b.x0 - l.at.0).abs() < 0.05 && (b.y0 - l.at.1).abs() < 0.05,
            "{name}: {b:?}"
        );
        assert!((b.width() - l.size.0).abs() < 0.05, "{name}: {b:?}");
        assert!((b.height() - l.size.1).abs() < 0.05, "{name}: {b:?}");
        all = Some(all.map_or(b, |a| a.union(b)));
    }
    let all = all.unwrap();
    assert!((all.width() - 289.0).abs() < 0.1, "{all:?}");
    assert!((all.height() - 169.0).abs() < 0.1, "{all:?}");
}

/// Every line of plate, drawing and dividing line is cut.
#[test]
fn every_line_of_every_drawing_is_cut() {
    let (_dir, s) = open("labels-for-parts-boxes");
    let blade = BladeLines::of(&s);
    for l in labels() {
        let name = if l.words.is_empty() {
            l.name.clone()
        } else {
            format!("{} plate", l.name)
        };
        let cut = blade.lines.iter().filter(|b| b.name == name).count();
        assert_eq!(cut, l.path.matches('M').count(), "{name}");
    }
}

/// The narrow places are the named letter spots and no others.
#[test]
fn only_the_named_letters_are_narrow() {
    let (_dir, s) = open("labels-for-parts-boxes");
    let narrow = narrow_places(&BladeLines::of(&s));
    let names: Vec<&str> = narrow.keys().map(String::as_str).collect();
    let spots: Vec<&str> = LETTER_SPOTS.iter().map(|x| x.0).collect();
    assert_eq!(names, spots);
    for (name, width) in LETTER_SPOTS {
        assert!(
            (narrow[*name].0 - width).abs() < 0.015,
            "{name}: {}",
            narrow[*name].0
        );
    }
}

/// The screws are drawn in their true size: head, thread and a length of
/// 12 mm under the head (the smallest ends 0.15 mm longer, its end is square).
#[test]
fn the_screws_have_their_true_size() {
    let (_dir, s) = open("labels-for-parts-boxes");
    let blade = BladeLines::of(&s);
    // (name, thread, head, head height)
    let screws = [
        ("M2", 2.0, 3.8, 2.0),
        ("M2.5", 2.5, 4.5, 2.5),
        ("M3", 3.0, 5.5, 3.0),
        ("M4", 4.0, 7.0, 4.0),
        ("M5", 5.0, 8.5, 5.0),
        ("M6", 6.0, 10.0, 6.0),
        ("M8", 8.0, 13.0, 8.0),
    ];
    for (screw, thread, head, head_high) in screws {
        let name = format!("{screw} label plate");
        // All lines of the plate but the outline around it.
        let mut parts: Vec<kurbo::Rect> = blade
            .lines
            .iter()
            .filter(|l| l.name == name)
            .map(|l| {
                let first = kurbo::Rect::from_points(l.points[0], l.points[0]);
                l.points.iter().fold(first, |r, p| r.union_pt(*p))
            })
            .collect();
        parts.sort_by(|a, b| b.area().total_cmp(&a.area()));
        parts.remove(0);
        let drawing = parts.iter().copied().reduce(|a, b| a.union(b)).unwrap();
        let long = head_high + 12.0 + if screw == "M2" { 0.15 } else { 0.0 };
        // The rounded corners of the head stand out by up to 0.04 mm.
        assert!((drawing.width() - head).abs() < 0.1, "{screw}: {drawing:?}");
        assert!(
            (drawing.height() - long).abs() < 0.03,
            "{screw}: {drawing:?}"
        );
        // The thread is as wide as its number: the piece at the bottom.
        let last = parts.iter().max_by(|a, b| a.y1.total_cmp(&b.y1)).unwrap();
        assert!((last.width() - thread).abs() < 0.03, "{screw}: {last:?}");
    }
}

/// The smallest part of the drawings and letters is 4 mm2, but for one: the
/// dot in the name of the 2.5 mm screw, 3.3 mm2 (Jordi, 2026-12-26).
#[test]
fn every_part_of_a_label_is_4_mm2_or_more_but_the_dot() {
    let (_dir, s) = open("labels-for-parts-boxes");
    let small = smaller_than_4_mm2(&BladeLines::of(&s));
    assert_eq!(small.len(), 1, "{small:#?}");
    let (name, area) = &small[0];
    assert_eq!(name, "M2.5");
    assert!((3.0..3.6).contains(area), "{area}");
}

/// A name half as long again, at the Size the notes give for it, stays on
/// its label.
#[test]
fn a_name_half_as_long_again_stays_on_its_label() {
    let (_dir, s) = open("labels-for-parts-boxes");
    for (id, l) in texts(&s) {
        let more = l.words.chars().count().div_ceil(2);
        let words = format!("{}{}", l.words, &"ELECTRONICS"[..more]);
        run(
            &s,
            "object.set_text",
            json!({ "id": id, "text": words, "size_mm": LONG_CAP }),
        );
        let b = bounds_rect(&s, id);
        let right = l.at.0 + l.size.0;
        assert!(b.x1 <= right - 1.0, "{words}: {} past {right}", b.x1);
    }
}

/// The Size for a long name, as the notes give it.
const LONG_CAP: f64 = 5.5;
