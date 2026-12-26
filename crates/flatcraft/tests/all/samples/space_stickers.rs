//! Space stickers: 24 stickers in one colour of vinyl, pixel aliens of my own
//! and smooth space drawings. Every sticker is one piece; its details are cut
//! out of it and weeded. The sheet is the finished drawing
//! `stickers/space-stickers.svg`, in mat mm, one path per sticker.

use super::*;

pub const DESIGNS: &[Design] =
    &[Design::new("space-stickers", space_stickers).with_narrow_spots(NARROW)];

/// The one place of the finished drawing under 1 mm: vinyl between the smile
/// of the Astronaut and the edge beside it.
const NARROW: &[(&str, f64)] = &[("Astronaut", 0.85)];

/// The finished drawing.
const SHEET: &str = include_str!("stickers/space-stickers.svg");

/// The stickers in the order of the drawing: the id of its path and the name
/// in the Objects list.
const STICKERS: [(&str, &str); 24] = [
    ("watcher", "The Watcher"),
    ("headbanger", "The Headbanger"),
    ("visitor", "The Visitor"),
    ("waver", "The Waver"),
    ("three-eyed-pup", "Three-eyed pup"),
    ("space-snail", "Space snail"),
    ("ufo-pilot", "UFO with pilot"),
    ("ufo-sock", "UFO takes a sock"),
    ("space-cat", "Space cat"),
    ("astronaut", "Astronaut"),
    ("robot", "Robot"),
    ("rocket-launch", "Rocket, full thrust"),
    ("rocket-standing", "Rocket, landed"),
    ("lander", "Moon lander"),
    ("rover", "Moon rover"),
    ("satellite", "Satellite"),
    ("telescope", "Space telescope"),
    ("ringed", "Planet with a ring"),
    ("striped", "Striped planet"),
    ("crescent", "Moon with craters"),
    ("meteorite", "Meteorite"),
    ("comet", "Comet"),
    ("galaxy", "Galaxy"),
    ("star", "Cool star"),
];

/// The path of the sticker `id` as the drawing has it.
fn sticker(id: &str) -> String {
    let at = format!(r#"<path id="{id}" d=""#);
    let from = SHEET.find(&at).unwrap() + at.len();
    let d = &SHEET[from..];
    format!(r#"<path d="{}"/>"#, &d[..d.find('"').unwrap()])
}

fn space_stickers(s: &Session) {
    run(
        s,
        "job.set_material",
        json!({ "id": "adhesive-vinyl-permanent" }),
    );
    for (id, name) in STICKERS {
        import(s, name, &sticker(id));
    }
    run(
        s,
        "document.set_notes",
        json!({ "description": DESCRIPTION, "notes": NOTES }),
    );
    run(s, "object.select", json!({ "ids": [] }));
}

const DESCRIPTION: &str = "24 space stickers, cut from one colour of vinyl";

const NOTES: &str = "24 stickers in one colour of vinyl. Each sticker is one piece, with its details cut out.
The pixel aliens and all other drawings are made for FlatCraft.
It needs a 12 x 12 inch mat.

Cut and weed
1. Cut vinyl with the shiny side up.
2. Peel off the vinyl around the stickers.
3. Weed the eyes, windows and other small pieces inside them.
4. Wipe the surface with alcohol and let it dry.
5. Put transfer tape on a sticker and rub it down.
6. Stick the sticker on the surface and rub it down.
7. Peel the tape off slowly.
A sticker is one piece, so you can also peel it off with your fingers. Tape keeps the thin parts from stretching.

Cut only some of the stickers
1. In the Objects list, point at a sticker you do not need.
2. Click its eye. A hidden sticker is not cut.
To remove a sticker for good, click it on the mat and press Delete. Undo brings it back.

Make a sticker larger or smaller
1. Click the sticker on the mat.
2. Under Position and size, leave the lock beside W and H closed.
3. In Scale, type 150 to make it half as big again, or 90 to make it a little smaller.
4. Press Enter.
Do not make a sticker smaller than 90 percent of the size it comes in. The finest gap, in the Space cat, is about 1.1 mm and would get under 1 mm.
The holes of The Watcher are only 2 mm wide. When you make it smaller, weed them with care.
The Astronaut has one thin strip of vinyl beside the smile, a little under 1 mm. Weed it gently.";

/// The names of the objects, in their order.
fn names(s: &Session) -> Vec<String> {
    let st = s.lock().unwrap();
    let doc = &st.doc().document;
    doc.objects.iter().map(|o| o.name.clone()).collect()
}

fn ids(s: &Session) -> Vec<u64> {
    let st = s.lock().unwrap();
    st.doc().document.objects.iter().map(|o| o.id.0).collect()
}

#[test]
fn the_sheet_holds_24_stickers_each_under_its_name() {
    let (_dir, s) = open("space-stickers");
    assert_eq!(names(&s), STICKERS.map(|(_, name)| name));
}

/// A sticker comes off its backing in one piece, with no loose part.
#[test]
fn every_sticker_is_one_piece() {
    let (_dir, s) = open("space-stickers");
    let blade = BladeLines::of(&s);
    for (_, name) in STICKERS {
        let found = pieces(&blade, name);
        assert_eq!(found.len(), 1, "{name}: pieces at {found:?}");
    }
}

/// No part, sticker or hole, is under 4 mm2.
#[test]
fn every_part_of_a_sticker_is_4_mm2_or_more() {
    let (_dir, s) = open("space-stickers");
    let small = smaller_than_4_mm2(&BladeLines::of(&s));
    assert!(small.is_empty(), "{small:#?}");
}

/// The sheet is 265.0 x 256.2 mm, inside the grid of the mat.
#[test]
fn the_sheet_is_as_large_as_the_drawing() {
    let (_dir, s) = open("space-stickers");
    let all = ids(&s)
        .into_iter()
        .map(|id| {
            let (x0, y0, x1, y1) = bounds(&s, id);
            kurbo::Rect::new(x0, y0, x1, y1)
        })
        .reduce(|a, b| a.union(b))
        .unwrap();
    assert!((all.width() - 265.0).abs() < 0.1, "{all:?}");
    assert!((all.height() - 256.2).abs() < 0.1, "{all:?}");
    assert!(all.x0 > 5.0 && all.y0 > 5.0, "{all:?}");
    assert!(all.x1 < 299.0 && all.y1 < 299.0, "{all:?}");
}

/// Every sticker at `percent` of its size.
fn resized(percent: f64) -> (tempfile::TempDir, Session) {
    let (dir, s) = open("space-stickers");
    for id in ids(&s) {
        run(
            &s,
            "object.scale",
            json!({ "ids": [id], "factor": percent / 100.0 }),
        );
    }
    (dir, s)
}

/// The narrowest place is 1 mm or more, but for the named one.
#[test]
fn the_astronaut_has_the_only_narrow_place() {
    let (_dir, s) = open("space-stickers");
    let narrow = narrow_places(&BladeLines::of(&s));
    assert_eq!(narrow.keys().collect::<Vec<_>>(), ["Astronaut"]);
    let width = narrow["Astronaut"].0;
    assert!((0.84..0.87).contains(&width), "{width}");
}

/// The finest gap, in the Space cat, is 1.13 mm: at 90 % it is still 1 mm, as
/// the notes say, and at 85 % it is not.
#[test]
fn the_stickers_can_be_made_down_to_90_percent() {
    let under = |percent: f64| {
        let (_dir, s) = resized(percent);
        let blade = BladeLines::of(&s);
        let narrow: Vec<String> = narrow_places(&blade).into_keys().collect();
        (narrow, small_parts(&blade))
    };
    let (narrow, small) = under(90.0);
    assert_eq!(narrow, ["Astronaut"]);
    // Only the 2 mm holes of The Watcher get under 2 mm.
    assert!(!small.is_empty());
    assert!(
        small.iter().all(|p| p.starts_with("'The Watcher'")),
        "{small:#?}"
    );
    assert_eq!(under(85.0).0, ["Astronaut", "Space cat"]);
}
