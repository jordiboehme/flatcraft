//! Labels for tapes: audio cassettes, their cases and VHS cassettes, in two
//! versions: vinyl, stripes and words cut out of it, and paper, drawn with
//! two pens and cut. The sizes are those of the table in
//! `docs/superpowers/specs/assets/2026-12-26-tapes/report.md`.

use super::old_media::*;
use super::*;

pub const DESIGNS: &[Design] = &[
    Design::new("tape-labels-vinyl", vinyl).with_narrow_spots(LETTER_SPOTS),
    Design::new("tape-labels-paper", on_label_paper_and_card),
];

pub const VINYL: &str = "tape-labels-vinyl";
pub const PAPER: &str = "tape-labels-paper";

/// The narrowest place in the letters of all titles and side letters: the
/// strip between the two middles of a B or an 8. [`NARROW_LETTERS`] has them
/// one by one.
const LETTER_SPOTS: &[(&str, f64)] = &[("Side letter", 0.79), ("Title", 0.78)];

/// The label of a cassette, and the opening for the hubs and the window.
const AUDIO: (f64, f64) = (88.0, 41.0);
const HUBS: f64 = 23.4;
const OPENING: (f64, f64, f64, f64) = (14.0, HUBS - 8.5, 60.0, 17.0);
/// The labels of a VHS cassette.
const FACE: (f64, f64) = (77.0, 46.0);
const SPINE: (f64, f64) = (146.0, 19.0);
/// The card in the case of a cassette: back flap, spine, front.
const CARD: (f64, f64) = (101.0, 92.5);
const FLAP: f64 = 15.0;
const TO_FRONT: f64 = 27.5;
/// Vinyl on the outside of the case.
const CASE_FRONT: (f64, f64) = (100.0, 62.0);
const CASE_SPINE: (f64, f64) = (100.0, 12.0);

/// The gap between two labels.
const APART: f64 = 3.5;

use Ink::{Blue, Red};
use Look::{Horizon, Ramp, Slashes};

/// Slashes that thin out from red to blue.
const FAN: [(usize, Ink); 8] = [
    (12, Red),
    (9, Red),
    (7, Red),
    (5, Blue),
    (4, Blue),
    (3, Blue),
    (2, Blue),
    (1, Blue),
];

/// Where the labels of cassettes and VHS cassettes lie: six labels, four
/// spines and three faces, the last one turned.
fn placed(audio: Vec<Label>, spines: Vec<Label>, faces: Vec<Label>) -> Vec<Placed> {
    let mut out = Vec::new();
    for (i, l) in audio.into_iter().enumerate() {
        let (col, row) = ((i % 3) as f64, (i / 3) as f64);
        let (x, y) = (col * (AUDIO.0 + APART), row * (AUDIO.1 + APART));
        out.push(Placed::new(l, x, y, false));
    }
    let y = 2.0 * (AUDIO.1 + APART);
    for (i, l) in spines.into_iter().enumerate() {
        let down = i as f64 * (SPINE.1 + APART + 2.6);
        out.push(Placed::new(l, 0.0, y + down, false));
    }
    let x = SPINE.0 + APART;
    let at = [
        (x, y, false),
        (x, y + FACE.1 + APART, false),
        (238.0, y + 9.0, true),
    ];
    for (l, (x, y, turned)) in faces.into_iter().zip(at) {
        out.push(Placed::new(l, x, y, turned));
    }
    out
}

// ---------------------------------------------------------------- vinyl

/// The height of the capitals in vinyl.
const CAP: f64 = 8.2;

/// Stripes one above the other: from the left, then up the ramp. All start
/// at `x` and end at the height `top`; the lowest one turns at `bend`.
fn stripes(
    (x, y): (f64, f64),
    bend: f64,
    top: f64,
    widths: &[f64],
    gap: f64,
) -> Vec<(Points, f64)> {
    let mut d = widths[0] / 2.0;
    let mut out = Vec::new();
    for (i, w) in widths.iter().enumerate() {
        let way = beside(&[(x, y), (bend, y), (bend + 90.0, y - 90.0)], d);
        let (a, b, end) = (way[0], way[1], top + w / 2.0);
        let line = vec![(x + w / 2.0, a.1), b, (b.0 + b.1 - end, end)];
        out.push((line, *w));
        if let Some(next) = widths.get(i + 1) {
            d += w / 2.0 + gap + next / 2.0;
        }
    }
    out
}

pub fn vinyl_sheet() -> Vec<Placed> {
    let title = |words: &str, at, cap, room| text("Title", words, at, cap, room, Set::Cut);
    let mut audio = Vec::new();
    for side in ["A", "B"] {
        for (i, words) in ["MIXTAPE", "DRIVE", "RADIO"].iter().enumerate() {
            audio.push(Label {
                name: format!("Cassette {}, side {side}", i + 1),
                size: AUDIO,
                radius: 3.0,
                opening: Some(OPENING),
                stripes: stripes((4.0, 38.7), 71.0, 24.0, &[1.9, 1.3], 1.7),
                texts: vec![
                    text("Side letter", side, (3.2, HUBS + 4.1), CAP, 8.0, Set::Cut),
                    title(words, (3.7, 11.6), 8.0, 80.8),
                ],
                ..Label::default()
            });
        }
    }
    let spines = ["HOLIDAY 87", "KEEP THIS", "BIRTHDAYS", ""]
        .iter()
        .enumerate()
        .map(|(i, words)| Label {
            name: spine_name(i),
            size: SPINE,
            radius: 2.0,
            stripes: stripes((4.0, 15.8), 17.0, 3.2, &[3.2, 2.2, 1.3], 1.8),
            texts: match *words {
                "" => vec![],
                words => vec![title(words, (32.5, 13.7), 8.4, 110.0)],
            },
            ..Label::default()
        });
    let faces = ["BEACH", "KEEP", "CAKE"]
        .iter()
        .enumerate()
        .map(|(i, words)| Label {
            name: format!("VHS {}, face", i + 1),
            size: FACE,
            radius: 2.0,
            stripes: stripes((4.5, 42.0), 50.0, 17.0, &[4.2, 3.0, 2.0, 1.2], 2.1),
            texts: vec![title(words, (4.5, 12.6), 8.3, 68.5)],
            ..Label::default()
        });
    let mut out = placed(audio, spines.collect(), faces.collect());
    for (i, words) in ["MIXTAPE", "DRIVE", "RADIO"].iter().enumerate() {
        let x = i as f64 * (CASE_FRONT.1 + CASE_SPINE.1 + 10.0);
        let y = 189.5;
        let front = Label {
            name: format!("Case {}, front", i + 1),
            size: CASE_FRONT,
            radius: 3.0,
            stripes: stripes((6.0, 56.5), 57.0, 20.5, &[6.0, 4.6, 3.2, 2.0, 1.2], 2.4),
            texts: vec![title(words, (6.0, 15.0), 8.8, 89.0)],
            ..Label::default()
        };
        let spine = Label {
            name: format!("Case {}, spine", i + 1),
            size: CASE_SPINE,
            radius: 2.0,
            stripes: stripes((3.5, 9.2), 10.5, 2.8, &[2.0, 1.3], 1.5),
            texts: vec![title(words, (17.0, 9.95), 7.9, 80.5)],
            ..Label::default()
        };
        out.push(Placed::new(front, x, y, true));
        out.push(Placed::new(spine, x + CASE_FRONT.1 + 4.0, y, true));
    }
    out
}

fn spine_name(i: usize) -> String {
    match i {
        3 => "Empty VHS spine".into(),
        _ => format!("VHS {}, spine", i + 1),
    }
}

fn vinyl(s: &Session) {
    run(
        s,
        "job.set_material",
        json!({ "id": "adhesive-vinyl-permanent" }),
    );
    for label in vinyl_sheet() {
        in_vinyl(s, &label);
    }
    finish(s, 1, VINYL_DESCRIPTION, VINYL_NOTES);
}

// ---------------------------------------------------------------- paper

fn audio(look: Look, name: String, side: &str, title: &str) -> Label {
    let (w, h) = AUDIO;
    let mut letter_box = rounded_rect(4.0, 3.0, 9.5, 9.5, 1.5);
    letter_box.push(letter_box[0]);
    let mut lines = vec![(Blue, letter_box), rule(17.0, 84.0, 12.5)];
    match look {
        Ramp => {
            let way = [(-1.0, h - 2.2), (71.0, h - 2.2), (90.0, h - 21.2)];
            lines.extend(bundle(&way, &SMALL, 1.5));
        }
        Horizon => {
            // The lines end beside the opening, as far away everywhere.
            let (half, round) = (OPENING.2 / 2.0 - OPENING.3 / 2.0, OPENING.3 / 2.0 + 1.6);
            for (ink, y) in horizon(h - 1.8, 15.5, 1.17, 3.2, 5) {
                let dy = (y - HUBS).abs();
                if dy >= round {
                    lines.push((ink, vec![(-1.0, y), (w + 1.0, y)]));
                } else {
                    let e = half + (round * round - dy * dy).sqrt();
                    lines.push((ink, vec![(-1.0, y), (w / 2.0 - e, y)]));
                    lines.push((ink, vec![(w / 2.0 + e, y), (w + 1.0, y)]));
                }
            }
        }
        Slashes => lines.extend(slashes(4.0, 33.9, 39.1, &FAN, 2.6)),
    }
    Label {
        name,
        size: AUDIO,
        radius: 3.0,
        opening: Some(OPENING),
        lines,
        texts: vec![
            text("Side letter", side, (6.55, 10.3), 5.0, 6.0, Set::Pen),
            text("Title", title, (17.5, 11.0), 5.2, 66.5, Set::Pen),
        ],
        ..Label::default()
    }
}

fn card(look: Look, name: String, title: &str, songs: [(&str, usize); 6]) -> Label {
    let (w, h) = CARD;
    let f = TO_FRONT;
    let x = if look == Ramp { 18.0 } else { 5.0 };
    let mut lines = Vec::new();
    let mut rows = 5;
    // Where the title on the spine starts, and the height of the titles.
    let (spine_x, spine_cap, cap) = match look {
        Ramp => (18.0, 5.2, 6.0),
        Horizon => (18.0, 5.2, 6.4),
        Slashes => (25.0, 5.0, 6.4),
    };
    match look {
        Ramp => lines.extend(frame(CARD, 4.0, 3.0, 9.0, &BIG)),
        Horizon => {
            let all = horizon(h - 2.0, f + 16.0, 1.21, 6.4, 6);
            let low = all.into_iter().filter(|(_, y)| *y > f + 44.0);
            lines.extend(across(w, low.collect()));
            for (ink, y) in horizon(16.0, 0.0, 1.21, 6.4, 6) {
                let x = 19.0 - y;
                if x < 16.0 {
                    lines.push((ink, vec![(x, FLAP), (x, f)]));
                }
            }
            rows = 4;
        }
        Slashes => {
            lines.extend(slashes(5.0, h - 13.0, h - 3.5, &FAN, 2.8));
            let small = [(6, Red), (4, Red), (2, Blue)];
            lines.extend(slashes(-7.0, FLAP, f, &small, 2.4));
        }
    }
    lines.push(rule(x, 96.0, f + 13.5));
    let middle = (x + 96.0) / 2.0;
    let row = |i: usize| f + 21.4 + 6.4 * i as f64;
    for i in 0..rows {
        lines.push(rule(x, middle - 2.0, row(i)));
        lines.push(rule(middle + 2.0, 96.0, row(i)));
    }
    let half = middle - 3.0 - x;
    let letters = row(0) - 1.3;
    let (left, right) = (x + 0.5, middle + 2.5);
    let mut texts = vec![
        text(
            "Title on the spine",
            title,
            (spine_x, FLAP + 8.9),
            spine_cap,
            96.0 - spine_x,
            Set::Pen,
        ),
        text(
            "Title on the front",
            title,
            (left, f + 11.4),
            cap,
            95.5 - x,
            Set::Pen,
        ),
        text("Side letter A", "A", (left, letters), 3.0, 5.0, Set::Pen),
        text("Side letter B", "B", (right, letters), 3.0, 5.0, Set::Pen),
    ];
    for (i, (song, n)) in songs.into_iter().enumerate() {
        let (side, x) = if i < 3 { ("A", left) } else { ("B", right) };
        let at = (x, row(i % 3 + 1) - 1.8);
        let name = format!("Song {side}{}", i % 3 + 1);
        texts.push(text(&name, song, at, SONG_CAP, half, Set::Hand(n)));
    }
    Label {
        name,
        size: CARD,
        lines,
        folds: vec![FLAP, f],
        texts,
        ..Label::default()
    }
}

const SONG_CAP: f64 = 3.1;
const NOTE_CAP: f64 = 3.4;

fn face(look: Look, name: String, title: &str, note: (&str, usize)) -> Label {
    let (w, h) = FACE;
    let x = if look == Ramp { 17.0 } else { 5.0 };
    let mut lines: Vec<_> = [14.0, 21.5, 28.5].map(|y| rule(x, 72.0, y)).into();
    match look {
        Ramp => lines.extend(frame(FACE, 3.5, 2.8, 8.0, &BIG)),
        Horizon => lines.extend(across(w, horizon(h - 2.0, 31.0, 1.21, 6.0, 5))),
        Slashes => {
            let fan = [
                (9, Red),
                (7, Red),
                (5, Red),
                (4, Blue),
                (3, Blue),
                (1, Blue),
            ];
            lines.extend(slashes(5.0, h - 12.5, h - 3.5, &fan, 2.6));
        }
    }
    let x = x + 0.5;
    Label {
        name,
        size: FACE,
        radius: 2.0,
        lines,
        texts: vec![
            text("Title", title, (x, 11.8), 4.4, 72.0 - x, Set::Pen),
            text(
                "Note",
                note.0,
                (x, 19.6),
                NOTE_CAP,
                71.5 - x,
                Set::Hand(note.1),
            ),
        ],
        ..Label::default()
    }
}

fn spine(look: Look, name: String, title: &str) -> Label {
    let h = SPINE.1;
    let mut lines = Vec::new();
    let mut x = 36.0;
    match look {
        Ramp => {
            let way = [(-1.0, h - 3.0), (14.0, h - 3.0), (14.0 + h, -3.0)];
            lines.extend(bundle(&way, &BIG, GAP));
        }
        Horizon => {
            let (mut at, mut step) = (3.0, PITCH);
            for i in 0..12 {
                let ink = if i < 6 { Red } else { Blue };
                lines.push((ink, vec![(at, -1.0), (at, h + 1.0)]));
                at += step;
                step *= 1.21;
            }
        }
        Slashes => {
            let groups = [(8, Red), (6, Red), (4, Blue), (2, Blue)];
            let all = slashes(-14.0, -1.0, h + 1.0, &groups, 2.8);
            lines.extend(all.into_iter().skip(4));
            x = 42.0;
        }
    }
    lines.push(rule(x, 141.0, 14.6));
    let at = (x + 0.5, 12.4);
    Label {
        name,
        size: SPINE,
        radius: 2.0,
        lines,
        texts: match title {
            "" => vec![],
            title => vec![text("Title", title, at, 6.6, 140.5 - x, Set::Pen)],
        },
        ..Label::default()
    }
}

const PAPER_TITLES: [&str; 3] = ["MIXTAPE", "CAR SONGS", "RADIO 1987"];

fn paper_labels() -> Vec<Placed> {
    let mut labels = Vec::new();
    for side in ["A", "B"] {
        for (i, look) in LOOKS.into_iter().enumerate() {
            let name = format!("Cassette {}, side {side}", i + 1);
            labels.push(audio(look, name, side, PAPER_TITLES[i]));
        }
    }
    let spines = [
        (Ramp, "HOLIDAY 1987"),
        (Horizon, "DO NOT ERASE"),
        (Slashes, "BIRTHDAYS"),
        (Ramp, ""),
    ];
    let spines = spines
        .iter()
        .enumerate()
        .map(|(i, (look, title))| spine(*look, spine_name(i), title));
    let faces = [
        ("HOLIDAY", ("sun and one lost shoe", 1)),
        ("DO NOT ERASE", ("yes, I mean you", 1)),
        ("BIRTHDAYS", ("cake at minute 12", 1)),
    ];
    let faces = faces
        .into_iter()
        .enumerate()
        .map(|(i, (title, note))| face(LOOKS[i], format!("VHS {}, face", i + 1), title, note));
    placed(labels, spines.collect(), faces.collect())
}

fn cards() -> Vec<Placed> {
    let songs = [
        [
            ("the loud one", 1),
            ("the slow one", 1),
            ("great drums", 1),
            ("yours", 1),
            ("mine", 1),
            ("ours", 1),
        ],
        [
            ("windows down", 1),
            ("sing along", 1),
            ("traffic jam", 1),
            ("night drive", 1),
            ("nearly home", 1),
            ("one more lap", 1),
        ],
        [
            ("missed the start", 1),
            ("talks over it", 1),
            ("worth the wait", 1),
            ("number one", 1),
            ("number two", 1),
            ("tape ran out", 1),
        ],
    ];
    songs
        .into_iter()
        .enumerate()
        .map(|(i, songs)| {
            let name = format!("Case {}, card", i + 1);
            let card = card(LOOKS[i], name, PAPER_TITLES[i], songs);
            Placed::new(card, i as f64 * (CARD.1 + 4.0), 189.0, true)
        })
        .collect()
}

/// All of the paper version: the labels, then the cards.
pub fn paper_sheet() -> Vec<Placed> {
    [paper_labels(), cards()].concat()
}

/// Two sheets, one after the other: the labels on label paper, then the
/// cards on card. Each has its three steps, so every step is about one
/// material, and the mat comes out only between the two sheets.
fn on_label_paper_and_card(s: &Session) {
    let labels = paper(s, true, "sticker-paper", "Labels: ", "the label paper");
    let card = paper(s, false, "cardstock-light", "Cards: ", "the card");
    run(
        s,
        "steps.set",
        json!({ "id": labels.cut, "mat_stays_loaded": false }),
    );
    run(
        s,
        "steps.set",
        json!({ "id": card.cut, "name": "Cards: fold lines and cut" }),
    );
    for label in paper_labels() {
        on_paper(s, &label, &labels);
    }
    for label in cards() {
        on_paper(s, &label, &card);
    }
    finish(s, labels.blue, PAPER_DESCRIPTION, PAPER_NOTES);
}

const VINYL_DESCRIPTION: &str =
    "Labels for audio cassettes, their cases and VHS tapes, cut from one colour of vinyl";

const VINYL_NOTES: &str = "Labels for three audio cassettes, their cases and three VHS tapes, in one colour of vinyl. Stripes and words are cut out, so the tape shows through.
One more label for a VHS spine is empty.
It needs a 12 x 12 inch mat and a sheet of permanent vinyl of that size.
A tape that lies in a hot car is better off with paper labels. They are the other version of this example.

Change a title
1. On the mat, double-click the title. The label is a group, so this picks the words.
2. Double-click them again. Now you can type.
3. Press Cmd+A, or Ctrl+A on Windows and Linux, to select all of it.
4. Type your title in capital letters.
5. Press Esc.
The title of a cassette is on both sides, on the front and on the spine of the case. Change all four.

How long a title can be
A title can be half as long again as the one that is there now.
For a longer one, set Size on the right to a smaller number. Smaller letters are harder to weed.

Get an empty label
1. On the mat, double-click the title.
2. Press Delete. Now the label has no letters cut out.
3. Do the same with the letter A or B.
4. For a label without stripes, double-click a stripe and press Delete.

Cut only the shapes, without designs and words
1. Press Cmd+A, or Ctrl+A on Windows and Linux, to select all labels.
2. Press Shift+Cmd+G, or Shift+Ctrl+G, to ungroup them.
3. In the search field above the Objects list, type shape.
4. Click the first row in the list.
5. Hold Shift and click the last row.
6. Go to Prepare.
7. Click the small arrow beside the send button.
8. Click Send selected only.

Cut only some of the labels
1. Click a label you do not need.
2. Press Delete. Undo brings it back.

Cut and weed
1. Put the vinyl on the mat with the shiny side up.
2. Cut the vinyl, but not the paper behind it.
3. Peel off the vinyl around the labels.
4. Weed the long openings, the stripes and the letters.
5. Leave the loose middles of letters like A, B, D, O, P and R in place.
6. Put transfer tape on a label and rub it down.
7. Clean the tape or the case and let it dry.
8. Stick the label on. On a cassette the long opening goes over the two hubs and the window.
9. Rub it down and peel the transfer tape off slowly.
Take the old label off first. The labels for the case go on the outside.
The two middles of a B or an 8 lie close together. Weed them gently.";

const PAPER_DESCRIPTION: &str =
    "Labels for audio cassettes and VHS tapes and cards for the cases, drawn with two pens and cut";

const PAPER_NOTES: &str = "Labels for three audio cassettes and three VHS tapes, and three cards for the cases. Two pens draw them, then the blade cuts them.
One more label for a VHS spine is empty.
It needs a 12 x 12 inch mat and two sheets, one after the other:
- Label paper for the labels: A4, lying on its side, or 12 x 12 inch.
- Light card for the cards, 120 to 160 g: the same size.
US Letter is a little too small.

Draw and cut the labels
1. Take a red and a blue pen with a tip of about 0.5 mm.
2. Try both on a scrap of the same paper first.
3. Stick the label paper on the mat with its top left corner at 0,0 of the grid.
4. Put in the red pen and start the step Labels: red pen.
5. Leave the sheet in the plotter. Put in the blue pen for Labels: blue pen.
6. Leave the sheet in the plotter. Put in the blade for Labels: cut.
7. Cut only the label paper, not the paper behind it.

Draw and cut the cards
1. Take the mat out and peel off the label paper.
2. Stick the card on the mat with its lower left corner in the lower left corner of the grid.
3. Draw with the red and the blue pen, then put in the blade. The card stays in the plotter all the time.
4. The last step cuts the fold lines as short dashes, then the cards.
5. Fold a card at both dashed lines, with the drawing outside.
6. Put it in the case with the narrow part in the spine.
Fold one card and try it in your case before you write on all three.

Change a title
1. On the mat, double-click a line of the title. The words of a label are a group, so this picks only the title.
2. Double-click it again. Now you can type.
3. Press Cmd+A, or Ctrl+A on Windows and Linux, to select all of it.
4. Type your title.
5. Press Esc.
The title of a cassette is on both sides and twice on the card. Change all four.

Change a song or a note
1. Double-click the handwriting on the mat.
2. On the right, in Handwriting, type your own words.
3. Click Apply. FlatCraft writes them by hand.
The first time FlatCraft may ask to load the handwriting for a changed word.
Do you not like how a word looks? Click Write it again for another try.

How long the words can be
A title can be half as long again as the one that is there now. For a longer one, set Size on the right to a smaller number.
A song has room for about 16 letters, a note for about 25.

Get an empty label
1. Double-click the words on the mat.
2. Press Delete. The writing lines stay, so you can write on them with a pen of your own.

Cut only the shapes, without designs and words
1. In the Objects list, right-click the heading Labels: red pen.
2. Click Remove step.
3. Click Delete them too.
4. Do the same with Labels: blue pen, Cards: red pen and Cards: blue pen.
Now only the two steps of the blade are left. Undo brings the others back.

Leave out a label
1. In the search field above the Objects list, type its name, like Cassette 3 or Case 2.
2. Click the eye of each row that is left. What is hidden is not drawn and not cut.
3. Press Esc in the search field to see all rows again.";

// ---------------------------------------------------------------- tests

/// The narrowest place in each title and side letter, one by one: label,
/// words and mm. The strips between the two middles of a B or an 8.
const NARROW_LETTERS: &[(&str, &str, f64)] = &[
    ("Cassette 1, side B", "B", 0.79),
    ("Cassette 2, side B", "B", 0.79),
    ("Cassette 3, side B", "B", 0.79),
    ("VHS 1, face", "BEACH", 0.78),
    ("VHS 1, spine", "HOLIDAY 87", 0.87),
    ("VHS 3, spine", "BIRTHDAYS", 0.79),
];

/// No place in vinyl is under 1 mm but in the letters named above, and no
/// part is under 4 mm2 but the middles of letters. Those have 3.4 mm2 or more.
#[test]
fn only_the_named_letters_are_narrow() {
    let (_dir, s) = open(VINYL);
    let texts: Vec<(u64, String, String)> = {
        let st = s.lock().unwrap();
        let doc = &st.doc().document;
        let texts = doc.objects.iter().filter_map(|o| {
            let group = doc.groups.iter().find(|g| Some(g.id) == o.parent)?;
            Some((o.id.0, group.name.clone(), o.text.as_ref()?.string.clone()))
        });
        texts.collect()
    };
    for (id, label, words) in texts {
        let name = format!("{label}: {words}");
        run(&s, "object.rename", json!({ "id": id, "name": name }));
    }
    let blade = BladeLines::of(&s);
    let narrow: Vec<(String, f64)> = narrow_places(&blade)
        .into_iter()
        .map(|(name, (width, _))| (name, (width * 100.0).round() / 100.0))
        .collect();
    let mut named: Vec<(String, f64)> = NARROW_LETTERS
        .iter()
        .map(|(label, words, width)| (format!("{label}: {words}"), *width))
        .collect();
    named.sort_by(|a, b| a.0.cmp(&b.0));
    assert_eq!(narrow, named);
    for (name, area) in smaller_than_4_mm2(&blade) {
        assert!(name.contains(": "), "{name}: {area} mm2");
        assert!(area >= 3.4, "{name}: {area} mm2");
    }
}

/// Both versions have the same labels in the same sizes. What is one card
/// in the case on paper is a front and a spine on the outside in vinyl.
#[test]
fn both_versions_have_the_same_labels() {
    let names = |id: &str| -> Vec<String> {
        let (_dir, s) = open(id);
        let st = s.lock().unwrap();
        let doc = &st.doc().document;
        let mut names: Vec<String> = doc.groups.iter().map(|g| g.name.clone()).collect();
        let alone = doc.objects.iter().filter(|o| o.parent.is_none());
        names.extend(alone.filter_map(|o| Some(o.name.split_once(": ")?.0.to_string())));
        names.sort();
        names.dedup();
        names
    };
    let vinyl = names(VINYL);
    let mut paper = Vec::new();
    for name in names(PAPER) {
        match name.strip_suffix(", card") {
            Some(case) => paper.extend([format!("{case}, front"), format!("{case}, spine")]),
            None => paper.push(name),
        }
    }
    assert_eq!(vinyl, paper);
    // The sizes are those of the table in both, see `old_media.rs`.
    assert_eq!(vinyl.len(), 19);
}

/// Vinyl: what the notes say under "Cut only the shapes", done in the window.
/// All labels are ungrouped, the list is filtered, and a click on the first
/// and a Shift+click on the last row select every shape and nothing else.
#[test]
fn only_the_shapes_can_be_sent() {
    use egui::{Event, Modifiers, PointerButton};
    use flatcraft::ui::cut::{CUT_SELECTED, SEND_MENU};
    use flatcraft::ui::objects::FILTER_NAME;

    let (dir, s) = open(VINYL);
    let shapes: std::collections::BTreeSet<u64> = {
        let st = s.lock().unwrap();
        let shapes = st.doc().document.objects.iter();
        shapes
            .filter(|o| o.name == "Shape")
            .map(|o| o.id.0)
            .collect()
    };
    assert_eq!(shapes.len(), 19);
    let mut h = harness_sized(&dir, s.clone(), [1400.0, 1400.0], 4, |a| a);
    common::to_layout(&mut h);
    h.run_plan();
    h.key_press_modifiers(Modifiers::COMMAND, egui::Key::A);
    h.run_plan();
    h.key_press_modifiers(Modifiers::COMMAND | Modifiers::SHIFT, egui::Key::G);
    h.run_plan();
    assert!(s.lock().unwrap().doc().document.groups.is_empty());
    h.get_by_label(FILTER_NAME).click();
    h.run_plan();
    h.get_by_label(FILTER_NAME).type_text("shape");
    h.run_plan();
    let rows: Vec<egui::Rect> = h
        .get_all_by_role_and_label(Role::Button, "Shape")
        .map(|n| n.rect())
        .collect();
    assert_eq!(rows.len(), 19);
    let top = |a: &&egui::Rect, b: &&egui::Rect| a.top().total_cmp(&b.top());
    let first = rows.iter().min_by(top).unwrap().center();
    let last = rows.iter().max_by(top).unwrap().center();
    common::click_at(&mut h, first);
    let shift = Modifiers::SHIFT;
    h.event(Event::ModifiersChanged(shift));
    h.event(Event::PointerMoved(last));
    h.run_plan();
    for pressed in [true, false] {
        h.event(Event::PointerButton {
            pos: last,
            button: PointerButton::Primary,
            pressed,
            modifiers: shift,
        });
        h.step();
    }
    h.event(Event::ModifiersChanged(Modifiers::NONE));
    h.run_plan();
    let selected: std::collections::BTreeSet<u64> = {
        let st = s.lock().unwrap();
        st.doc().selection.iter().map(|i| i.0).collect()
    };
    assert_eq!(selected, shapes);
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    h.run_plan();
    h.get_by_role_and_label(Role::Button, SEND_MENU).click();
    h.run_plan();
    h.get_by_role_and_label(Role::Button, CUT_SELECTED);
}
