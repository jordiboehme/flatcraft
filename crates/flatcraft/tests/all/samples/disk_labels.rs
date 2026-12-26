//! Labels for floppy disks: 3.5 inch, 5 1/4 inch and the tabs for the write
//! protection notch, on label paper, drawn with two pens and cut. The sizes
//! are those of the table in
//! `docs/superpowers/specs/assets/2026-12-26-tapes/report.md`.

use super::old_media::*;
use super::*;

pub const DESIGNS: &[Design] = &[Design::new(ID, disk_labels)];

pub const ID: &str = "disk-labels";

/// The label of a 3.5 inch disk goes round the edge: 13.7 mm on the back,
/// 3.3 mm on the edge, 53 mm on the front.
const SMALL_DISK: (f64, f64) = (70.0, 70.0);
const BACK: f64 = 13.7;
const TO_FRONT: f64 = 17.0;
const LARGE_DISK: (f64, f64) = (100.0, 32.0);
const TAB: (f64, f64) = (14.0, 20.0);

use Ink::{Blue, Red};

use Look::{Horizon, Ramp, Slashes};

/// A title and a note with the number of its writing.
type Words = Option<(&'static str, (&'static str, usize))>;

const NOTE_CAP: f64 = 3.4;

/// Two short lines at the edges: fold here. They are drawn, because a cut
/// fold could tear and leave paper in the drive.
fn fold_marks(w: f64, y: f64) -> [(Ink, Points); 2] {
    [rule(0.0, 1.6, y), rule(w - 1.6, w, y)]
}

fn small_disk(look: Look, name: String, words: Words) -> Label {
    let (w, h) = SMALL_DISK;
    let f = TO_FRONT;
    let x = if look == Ramp { 17.0 } else { 5.0 };
    let mut lines: Vec<_> = [fold_marks(w, BACK), fold_marks(w, f)].concat();
    match look {
        Ramp => lines.extend(frame(SMALL_DISK, 3.5, 2.8, 8.0, &BIG)),
        Horizon => {
            lines.extend(across(w, horizon(h - 2.0, f + 33.0, 1.21, 6.0, 5)));
            for i in 0..4 {
                let y = BACK + 0.5 + PITCH * f64::from(i);
                lines.push((Red, vec![(3.0, y), (w - 3.0, y)]));
            }
        }
        Slashes => {
            let fan = [(8, Red), (6, Red), (4, Red), (3, Blue), (2, Blue)];
            lines.extend(slashes(5.0, h - 17.0, h - 3.5, &fan, 2.7));
            lines.extend(slashes(4.0, BACK - 9.5, f - 0.8, &fan, 2.7));
        }
    }
    lines.extend([13.0, 20.5, 28.0].map(|y| rule(x, 65.0, f + y)));
    let cap = if look == Ramp { 4.2 } else { 4.4 };
    let at = [(x + 0.5, f + 10.8), (x + 0.5, f + 18.6)];
    let words = words.map(|w| label_words(w, at, cap, 64.5 - x));
    Label {
        name,
        size: SMALL_DISK,
        radius: 2.5,
        lines,
        texts: words.into_iter().flatten().collect(),
        ..Label::default()
    }
}

fn label_words(
    (title, note): (&str, (&str, usize)),
    at: [(f64, f64); 2],
    cap: f64,
    room: f64,
) -> [Text; 2] {
    [
        text("Title", title, at[0], cap, room, Set::Pen),
        text("Note", note.0, at[1], NOTE_CAP, room, Set::Hand(note.1)),
    ]
}

fn large_disk(look: Look, name: String, words: Words) -> Label {
    let (w, h) = LARGE_DISK;
    let x = if look == Ramp { 15.0 } else { 5.0 };
    let mut second = 19.5;
    let mut lines = Vec::new();
    match look {
        Ramp => lines.extend(frame(LARGE_DISK, 3.0, 2.4, 6.0, &MIDDLE)),
        Horizon => lines.extend(across(w, horizon(h - 1.8, 24.0, 1.21, 6.0, 5))),
        Slashes => {
            let fan = [
                (9, Red),
                (7, Red),
                (5, Red),
                (4, Blue),
                (3, Blue),
                (2, Blue),
                (1, Blue),
            ];
            lines.extend(slashes(5.0, h - 7.0, h - 2.4, &fan, 2.6));
            second = 20.0;
        }
    }
    lines.extend([12.5, second].map(|y| rule(x, 95.0, y)));
    let at = [(x + 0.5, 10.4), (x + 0.5, second - 1.9)];
    let words = words.map(|w| label_words(w, at, 5.2, 94.0 - x));
    Label {
        name,
        size: LARGE_DISK,
        radius: 2.5,
        lines,
        texts: words.into_iter().flatten().collect(),
        ..Label::default()
    }
}

fn tab(name: String) -> Label {
    Label {
        name,
        size: TAB,
        radius: 1.5,
        lines: fold_marks(TAB.0, TAB.1 / 2.0).into(),
        ..Label::default()
    }
}

const SMALL_WORDS: [Words; 9] = [
    Some(("BOOT DISK", ("if all else fails", 1))),
    Some(("BACKUP 1/12", ("disk 7 is missing", 1))),
    Some(("HOMEWORK", ("really", 1))),
    Some(("LETTERS", ("and drafts", 1))),
    Some(("RECIPES", ("mostly cake", 1))),
    Some(("PICTURES", ("16 colours", 1))),
    None,
    None,
    None,
];

const LARGE_WORDS: [Words; 8] = [
    Some(("GAMES", ("turn the disk for side B", 1))),
    Some(("BACKUP 1 OF 12", ("every Friday. Well, most", 1))),
    Some(("DO NOT FORMAT", ("this one has the good stuff", 1))),
    Some(("BOOT DISK", ("start here", 1))),
    Some(("HOMEWORK", ("really", 2))),
    Some(("MY PROGRAMS", ("10 print, 20 goto 10", 1))),
    None,
    None,
];

pub fn sheet() -> Vec<Placed> {
    let mut out = Vec::new();
    // Six labels with words, then the empty ones.
    let name = |kind: &str, i: usize| match i {
        0..6 => format!("{kind} disk {}", i + 1),
        _ => format!("Empty {kind} label {}", i - 5),
    };
    for (i, words) in SMALL_WORDS.into_iter().enumerate() {
        let (col, row) = ((i % 4) as f64, (i / 4) as f64);
        let (x, y) = match i {
            8 => (220.0, 146.0),
            _ => (col * 73.0, row * 73.0),
        };
        let label = small_disk(LOOKS[i % 3], name("3.5 inch", i), words);
        out.push(Placed::new(label, x, y, false));
    }
    for (i, words) in LARGE_WORDS.into_iter().enumerate() {
        let (col, row) = ((i % 2) as f64, (i / 2) as f64);
        let label = large_disk(LOOKS[i % 3], name("5 1/4 inch", i), words);
        out.push(Placed::new(label, col * 103.5, 146.0 + row * 37.2, false));
    }
    for i in 0..8 {
        let (col, row) = ((i % 4) as f64, (i / 4) as f64);
        let tab = tab(format!("Tab {}", i + 1));
        out.push(Placed::new(
            tab,
            211.0 + col * 20.5,
            224.0 + row * 25.0,
            false,
        ));
    }
    out
}

fn disk_labels(s: &Session) {
    let steps = paper(s, true, "sticker-paper", "Labels: ", "the label paper");
    for label in sheet() {
        on_paper(s, &label, &steps);
    }
    finish(s, steps.blue, DESCRIPTION, NOTES);
}

const DESCRIPTION: &str =
    "Labels for 3.5 and 5 1/4 inch floppy disks, drawn with two pens and cut from label paper";

const NOTES: &str = "Labels for floppy disks: nine for 3.5 inch, eight for 5 1/4 inch and eight tabs for the write protection notch. Two pens draw them, then the blade cuts them.
Three of the 3.5 inch and two of the 5 1/4 inch labels are empty.
It needs a 12 x 12 inch mat and a sheet of label paper of that size.
Take paper, not vinyl. It gets warm in a disk drive, and a label that comes loose stays inside.

Draw and cut
1. Take a red and a blue pen with a tip of about 0.5 mm.
2. Try both on a scrap of the same paper first.
3. Stick the label paper on the mat with its top left corner at 0,0 of the grid.
4. Put in the red pen and start the step Labels: red pen.
5. Leave the sheet in the plotter. Put in the blue pen for Labels: blue pen.
6. Leave the sheet in the plotter. Put in the blade for Labels: cut.
7. Cut only the label paper, not the paper behind it.

Stick on a 3.5 inch label
1. Take the old label off. Two labels on top of each other can be too thick for the drive.
2. Hold the disk with the metal slider down and the front to you.
3. Fold the label at the small marks on its left and right edge.
4. Stick the large part on the front, the narrow strip on the top edge and the rest on the back.
5. Rub it down well, most of all at the corners.

Stick on a 5 1/4 inch label
1. Finish all writing before you stick the label on. A hard pen can damage the disk.
2. Hold the disk with the long opening down.
3. Stick the label in the top left corner, a little away from the edges.
4. Do not press on the round window or the long opening.
A tab goes round the edge over the small notch at the side. Then the drive does not write on the disk. Thin paper may let light through, so try it first with a disk you can lose.

Change a title
1. On the mat, double-click a line of the title. The words of a label are a group, so this picks only the title.
2. Double-click it again. Now you can type.
3. Press Cmd+A, or Ctrl+A on Windows and Linux, to select all of it.
4. Type your title.
5. Press Esc.

Change a note
1. Double-click the handwriting on the mat.
2. On the right, in Handwriting, type your own words.
3. Click Apply. FlatCraft writes them by hand.
The first time FlatCraft may ask to load the handwriting for a changed word.
Do you not like how a word looks? Click Write it again for another try.

How long the words can be
A title can be half as long again as the one that is there now. For a longer one, set Size on the right to a smaller number.
A note on a 3.5 inch label has room for about 20 letters, on a 5 1/4 inch label for about 30.

Get an empty label
1. Double-click the words on the mat.
2. Press Delete. The writing lines stay, so you can write on them with a pen of your own.

Cut only the shapes, without designs and words
1. In the Objects list, right-click the heading Labels: red pen.
2. Click Remove step.
3. Click Delete them too.
4. Do the same with Labels: blue pen.
Now only the step of the blade is left. Undo brings the others back.

Leave out a label
1. In the search field above the Objects list, type its name, like 3.5 inch disk 2 or Tab 8.
2. Click the eye of each row that is left. What is hidden is not drawn and not cut.
3. Press Esc in the search field to see all rows again.";
