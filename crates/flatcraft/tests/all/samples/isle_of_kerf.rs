//! The Isle of Kerf: an old map of an island that does not exist, drawn
//! with two pens. The lines are in `drawn/`, see `drawn.rs`.

use super::*;

pub const DESIGNS: &[Design] = &[
    Design::new("isle-of-kerf", |s| isle(s, Sheet::Large)),
    Design::new("isle-of-kerf-a4", |s| isle(s, Sheet::A4)),
    Design::new("isle-of-kerf-a4-landscape", |s| isle(s, Sheet::A4Landscape)),
];

const ID: &str = "isle-of-kerf";

const DESCRIPTION: &str =
    "A treasure map in two colours, drawn with pens. Nothing is cut, and every name can be yours.";

const NOTES: &str = "A map of an island that does not exist, drawn with a blue and a red pen.
Nothing is cut.
{size}

Draw the map
1. Take two pens with a thin tip. 0.3 mm looks best. Thicker pens fill the small gaps.
2. Try both pens on a scrap of the same paper first.
3. Stick the paper on the mat with its top left corner at 0,0 of the grid.
4. Put the blue pen in the holder and start the step Blue pen.
5. Leave the mat in the plotter. Put in the red pen and start the step Red pen.
Take your time: a map like this has thousands of small lines. It can take longer than FlatCraft shows: that time is an estimate, without the change of the pens.

Change the names
1. Double-click a name on the mat. The names are a group, so this picks only the one.
2. On the right, in Handwriting, type your own words.
3. Click Apply. FlatCraft writes them by hand.
The first time FlatCraft may ask to load the handwriting for a changed word.
Do you not like how a word looks? Click Write it again for another try.
A longer name can touch the lines around it. Make Size smaller, or drag the name to a free place.
The title is three copies side by side, so it looks bold. Change one, and all three change.

Hide your own treasure
1. Click the red X and drag it to your secret place.
2. The dashed way still leads to the old place. Click it and press Delete, or drag it too.";

fn isle(s: &Session, sheet: Sheet) {
    draw(
        s,
        ID,
        sheet,
        DESCRIPTION,
        &NOTES.replace("{size}", sheet.paper()),
    );
}

/// The lines doubled to look bold.
const BOLD: [&str; 3] = ["Coast", "Bold height lines", "Bold outline"];

/// The numbers in the sea and in the frame: how many there are depends on
/// the size of the sheet.
fn free(words: &str) -> bool {
    words.parse::<u32>().is_ok_and(|n| n < 200)
}

#[test]
fn names_have_room() {
    check_names_have_room(ID, Room::MAP);
}

#[test]
fn the_map_opens_without_a_handwriting_model() {
    check_opens_without_a_model(ID, "Cape Burr");
}

#[test]
fn the_a4_drawings_fit() {
    check_the_a4_drawings_fit(ID);
}

#[test]
fn all_versions_say_the_same() {
    check_all_versions_say_the_same(ID, free);
}

#[test]
fn lines_keep_apart() {
    check_lines_keep_apart(ID, &BOLD);
}

#[test]
fn the_pen_takes_short_ways() {
    check_the_pen_takes_short_ways(ID);
}

/// As the notes say: the X and the way to it are objects on their own, and
/// what belongs to the island is in one group.
#[test]
fn the_x_moves_on_its_own() {
    for sheet in Sheet::ALL {
        let (_dir, s) = open(&sheet.file(ID));
        let st = s.lock().unwrap();
        let doc = &st.doc().document;
        for name in ["The X", "The way"] {
            let one: Vec<_> = doc
                .objects
                .iter()
                .filter(|o| o.name == name && o.handwriting.is_none())
                .collect();
            assert_eq!(one.len(), 1, "{sheet:?}: {name}");
            assert!(one[0].parent.is_none(), "{sheet:?}: {name}");
        }
    }
}
