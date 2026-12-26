//! What the six workshop plates have in common: the notes and the checks.
//! The lines and words of a plate are in `drawn/`, see `drawn.rs`.
//!
//! A plate shows numbers people work with. The lists in the files of the
//! plates are typed from the facts that were checked, not taken from the
//! drawing, and every number in the drawing is compared with them.

use kurbo::{Point, Rect};

use super::*;

/// What is special about a plate, for its notes.
pub struct Plate {
    pub id: &'static str,
    /// One sentence for the project and the first line of the notes.
    pub description: &'static str,
    pub intro: &'static str,
    /// The lines under "What is true to size", each starts with "- ".
    pub true_size: &'static str,
    /// The lines under "Good to know", each starts with "- ".
    pub limits: &'static str,
}

const PLATES: [&str; 6] = [
    "screws-nuts-and-holes",
    "wood-screws",
    "3d-printing",
    "cutting-plotter",
    "stitches-needles-and-thread",
    "electronics-for-now-and-then",
];

const NOTES: &str = "{intro}
It is drawn with a blue and a red pen. Nothing is cut.
{size}

Draw the sheet
1. Take two pens with a thin tip. 0.3 mm looks best. Thicker pens fill the small gaps.
2. Try both pens on a scrap of the same paper first.
3. Stick the paper on the mat with its top left corner at 0,0 of the grid.
4. Put the blue pen in the holder and start the step Blue pen.
5. Leave the mat in the plotter. Put in the red pen and start the step Red pen.
Take your time: this sheet has hundreds of small lines and words. It can take longer than FlatCraft shows: that time is an estimate, without the change of the pens.

What is true to size
{true_size}
- The line at the bottom is 100 mm long. Measure it when the sheet is done.
- Do not make the drawing larger or smaller, not even a little. Then the sizes on it are wrong.

Good to know
{limits}

Change the words
1. Double-click some words on the mat. They are in a group, so this picks only them.
2. On the right, in Handwriting, type your own words, in your language or with your name.
3. Click Apply. FlatCraft writes them by hand.
The first time FlatCraft may ask to load the handwriting for a changed word.
Do you not like how a word looks? Click Write it again for another try. Look at the numbers again after that.
Longer words can touch the lines around them. Make Size smaller, or move the words a little.
The numbers of a column in a table can be one handwriting, one line for each row.
The title is three copies side by side, so it looks bold. Change one, and all three change.";

pub fn plate(s: &Session, plate: &Plate, sheet: Sheet) {
    let notes = NOTES
        .replace("{intro}", plate.intro)
        .replace("{size}", sheet.paper())
        .replace("{true_size}", plate.true_size)
        .replace("{limits}", plate.limits);
    draw(s, plate.id, sheet, plate.description, &notes);
}

/// The box of a line.
pub fn line_box(l: &PenLine) -> Rect {
    let first = l.points[0];
    let start = Rect::from_points(first, first);
    l.points.iter().fold(start, |b, p| b.union_pt(*p))
}

/// Runs `check` for the three versions of the plate `id`.
pub fn each_sheet(id: &str, mut check: impl FnMut(Sheet, &Drawn)) {
    for sheet in Sheet::ALL {
        let (_dir, s) = open(&sheet.file(id));
        check(sheet, &Drawn::of(&s));
    }
}

/// The two numbers are the same within 0.02 mm.
pub fn same_size(what: &str, drawn: f64, wanted: f64) {
    assert!(
        (drawn - wanted).abs() <= 0.02,
        "{what} is {drawn:.3} mm, not {wanted}"
    );
}

/// The lines of the object `name`, from left to right, are as wide as the
/// sizes say.
pub fn check_widths(sheet: Sheet, drawn: &Drawn, group: &str, name: &str, sizes: &[f64]) {
    let mut lines: Vec<Rect> = drawn
        .lines_of(group, name)
        .into_iter()
        .map(line_box)
        .collect();
    lines.sort_by(|a, b| a.center().x.total_cmp(&b.center().x));
    assert_eq!(lines.len(), sizes.len(), "{sheet:?}: {name}");
    for (l, size) in lines.iter().zip(sizes) {
        same_size(&format!("{sheet:?}: {name} {size}"), l.width(), *size);
    }
}

/// The line at the bottom is 100 mm long.
pub fn check_the_ruler(id: &str) {
    each_sheet(id, |sheet, drawn| {
        check_widths(sheet, drawn, "Ruler", "100 mm", &[100.0]);
        let marks = drawn.lines_of("Ruler", "Marks").into_iter().map(line_box);
        let mut marks: Vec<f64> = marks.map(|b| b.x0).collect();
        marks.sort_by(f64::total_cmp);
        assert_eq!(marks.len(), 21);
        for w in marks.windows(2) {
            same_size(&format!("{sheet:?}: from mark to mark"), w[1] - w[0], 5.0);
        }
    });
}

/// One line of words on the sheet: where its ink is, and its base line.
#[derive(Debug, Clone)]
pub struct WordLine {
    pub words: String,
    pub ink: Rect,
    pub y: f64,
}

/// Every line of words in the group `group`.
pub fn word_lines(drawn: &Drawn, group: &str) -> Vec<WordLine> {
    words_in(drawn, |name| name.is_some_and(|n| n.starts_with(group)))
}

/// Every line of words whose group, if it has one, is `wanted`.
fn words_in(drawn: &Drawn, wanted: impl Fn(Option<&str>) -> bool) -> Vec<WordLine> {
    let mut out = Vec::new();
    for (i, o) in drawn.objects.iter().enumerate() {
        let Some(h) = &o.handwriting else { continue };
        let parent = drawn.groups.iter().find(|g| Some(g.id) == o.parent);
        if !wanted(parent.map(|g| &*g.name)) {
            continue;
        }
        let start = o.transform.affine(o.local_bounds) * Point::new(h.baseline[0], h.baseline[1]);
        let mut strokes = drawn.strokes.iter().filter(|l| l.object == i);
        for (k, line) in h.lines.iter().enumerate() {
            let ink = strokes.by_ref().take(line.strokes).map(line_box);
            out.push(WordLine {
                words: line.words.clone(),
                ink: ink.reduce(|a, b| a.union(b)).unwrap(),
                y: start.y + k as f64 * 2.0 * h.size_mm * h.line_spacing,
            });
        }
    }
    out
}

/// A table as a reader sees it: what stands on one line from left to right
/// is a row, and each cell stands under the head of its column. The first
/// of `rows` holds the heads of the columns, every other row its name first.
pub fn check_table(id: &str, group: &str, rows: &[&[&str]]) {
    each_sheet(id, |sheet, drawn| {
        let words = word_lines(drawn, group);
        let row_of = |name: &str| -> Vec<&WordLine> {
            let first = words
                .iter()
                .find(|w| w.words == name)
                .unwrap_or_else(|| panic!("{sheet:?}: no {name} in the table"));
            let mut row: Vec<_> = words
                .iter()
                .filter(|w| (w.y - first.y).abs() < 1.0)
                .collect();
            row.sort_by(|a, b| a.ink.x0.total_cmp(&b.ink.x0));
            row
        };
        let texts =
            |row: &[&WordLine]| -> Vec<String> { row.iter().map(|w| w.words.clone()).collect() };
        let mut heads = row_of(rows[0][0]);
        // A heading of the figure may stand in the corner.
        heads.retain(|w| rows[0].contains(&&*w.words));
        assert_eq!(texts(&heads), rows[0], "{sheet:?}: the heads");
        for wanted in &rows[1..] {
            let row = row_of(wanted[0]);
            assert_eq!(texts(&row), *wanted, "{sheet:?}");
            for (cell, head) in row[1..].iter().zip(&heads) {
                let off = (cell.ink.center().x - head.ink.center().x).abs();
                assert!(
                    off < 1.0,
                    "{sheet:?}: {} stands {off:.1} mm beside {}",
                    cell.words,
                    head.words
                );
            }
        }
    });
}

/// Every line of words in the group `group`, and every block of several
/// lines as one, with the base line of its first line.
pub fn lines_and_blocks(drawn: &Drawn, group: &str) -> Vec<WordLine> {
    let lines = word_lines(drawn, group);
    let mut out = lines.clone();
    let mut rest = lines.iter();
    for o in &drawn.objects {
        let Some(h) = &o.handwriting else { continue };
        let parent = drawn.groups.iter().find(|g| Some(g.id) == o.parent);
        if !parent.is_some_and(|g| g.name.starts_with(group)) {
            continue;
        }
        let block: Vec<_> = rest.by_ref().take(h.lines.len()).collect();
        if block.len() > 1 {
            let words: Vec<_> = block.iter().map(|w| w.words.as_str()).collect();
            let ink = block.iter().map(|w| w.ink).reduce(|a, b| a.union(b));
            out.push(WordLine {
                words: words.join(" "),
                ink: ink.unwrap(),
                y: block[0].y,
            });
        }
    }
    out
}

/// Like [`check_table`] for tables with cells of several lines: every cell
/// stands beside the name of its row and under the head of its column. The
/// first of `rows` holds the corner and the heads.
pub fn check_cells(id: &str, group: &str, rows: &[&[&str]]) {
    each_sheet(id, |sheet, drawn| {
        let words = lines_and_blocks(drawn, group);
        let find = |text: &str| {
            let found = words.iter().find(|w| w.words == text);
            found.unwrap_or_else(|| panic!("{sheet:?}: no {text}"))
        };
        for row in &rows[1..] {
            let name = find(row[0]).ink.center().y;
            for (cell, head) in row[1..].iter().zip(&rows[0][1..]) {
                let x = find(head).ink.center().x;
                let there = words.iter().any(|w| {
                    let at = w.ink.center();
                    w.words == *cell && (at.x - x).abs() < 2.0 && (at.y - name).abs() < 2.0
                });
                assert!(there, "{sheet:?}: {} of {head} is not {cell}", row[0]);
            }
        }
    });
}

/// The words of each of `stacks` stand below each other, for example a
/// colour, its digit and its zeros.
pub fn check_stacks(id: &str, group: &str, stacks: &[&[&str]]) {
    each_sheet(id, |sheet, drawn| {
        let words = lines_and_blocks(drawn, group);
        let below = |a: &WordLine, b: &WordLine| {
            let (dx, dy) = (a.ink.center().x - b.ink.center().x, b.y - a.y);
            dx.abs() < 2.0 && 0.0 < dy && dy < 8.0
        };
        for stack in stacks {
            let mut at: Vec<_> = words.iter().filter(|w| w.words == stack[0]).collect();
            for text in &stack[1..] {
                let next = words.iter().filter(|w| w.words == *text);
                at = next.filter(|b| at.iter().any(|a| below(a, b))).collect();
            }
            assert!(
                !at.is_empty(),
                "{sheet:?}: {stack:?} do not belong together"
            );
        }
    });
}

/// Every version says these words, complete and word for word, and nothing
/// else. The groups `tables` are left out: [`check_table`] looks at them.
pub fn check_says(id: &str, tables: &[&str], words: &[&str]) {
    let mut wanted: Vec<String> = words.iter().map(|w| w.to_string()).collect();
    wanted.sort();
    each_sheet(id, |sheet, drawn| {
        let found = drawn.words_outside(tables);
        let missing: Vec<_> = wanted.iter().filter(|w| !found.contains(w)).collect();
        let more: Vec<_> = found.iter().filter(|w| !wanted.contains(w)).collect();
        assert!(
            missing.is_empty() && more.is_empty(),
            "{sheet:?}: missing {missing:#?}, not in the list {more:#?}"
        );
        assert_eq!(found, wanted, "{sheet:?}");
    });
}

/// The heading of a figure: its number, where it starts and its title.
#[derive(Debug, Clone)]
struct Heading {
    number: usize,
    at: Point,
    title: String,
}

fn headings(drawn: &Drawn) -> Vec<Heading> {
    let heads = words_in(drawn, |_| true).into_iter().filter_map(|w| {
        let number = w.words.strip_prefix("Fig. ")?.strip_suffix('.')?;
        let start = format!("Fig. {number} ");
        let mut groups = drawn.groups.iter();
        let title = groups.find_map(|g| g.name.strip_prefix(&start));
        Some(Heading {
            number: number.parse().ok()?,
            at: Point::new(w.ink.x0, w.y),
            title: title.unwrap_or_else(|| panic!("no group {start}")).into(),
        })
    });
    heads.collect()
}

/// The headings in the order in which people read them. A line right across
/// the figures cuts the sheet: first what is above it, then what is below.
/// Without such a line one from top to bottom does it: first left, then
/// right. Figures without a line between them stand below each other.
fn as_read(mut heads: Vec<Heading>, cuts: &[(Point, Point)]) -> Vec<Heading> {
    if heads.len() < 2 {
        return heads;
    }
    let of = |v: fn(&Point) -> f64| {
        let all = heads.iter().map(|h| v(&h.at));
        let first = v(&heads[0].at);
        all.fold((first, first), |(a, b), v| (a.min(v), b.max(v)))
    };
    let (left, right) = of(|p| p.x);
    let (top, bottom) = of(|p| p.y);
    let across = cuts.iter().find(|(a, b)| {
        a.y == b.y && top < a.y && a.y < bottom && a.x.min(b.x) < left && right < a.x.max(b.x)
    });
    let down = cuts.iter().find(|(a, b)| {
        a.x == b.x && left < a.x && a.x < right && a.y.min(b.y) < top && bottom < a.y.max(b.y)
    });
    let (first, rest): (Vec<_>, Vec<_>) = match (across, down) {
        (Some((a, _)), _) => heads.into_iter().partition(|h| h.at.y < a.y),
        (None, Some((a, _))) => heads.into_iter().partition(|h| h.at.x < a.x),
        (None, None) => {
            assert!(right - left < 5.0, "side by side, no line: {heads:?}");
            heads.sort_by(|a, b| a.at.y.total_cmp(&b.at.y));
            return heads;
        }
    };
    let mut out = as_read(first, cuts);
    out.extend(as_read(rest, cuts));
    out
}

/// People read from left to right and from top to bottom, and the numbers of
/// the figures follow that. A figure has the same number in every version.
#[test]
fn the_figures_stand_in_the_order_of_their_numbers() {
    let mut wrong = Vec::new();
    for id in PLATES {
        let mut titles: Option<Vec<String>> = None;
        each_sheet(id, |sheet, drawn| {
            let frame = drawn.lines.iter().filter(|l| {
                let o = &drawn.objects[l.object];
                o.name == "Lines" && o.parent.is_none()
            });
            let cuts: Vec<_> = frame
                .flat_map(|l| l.points.windows(2).map(|w| (rounded(w[0]), rounded(w[1]))))
                .collect();
            let read = as_read(headings(drawn), &cuts);
            let numbers: Vec<_> = read.iter().map(|h| h.number).collect();
            if numbers != (1..=read.len()).collect::<Vec<_>>() {
                wrong.push(format!("{id} {sheet:?}: {numbers:?}"));
            }
            let mut heads = read;
            heads.sort_by_key(|h| h.number);
            let found: Vec<_> = heads.into_iter().map(|h| h.title).collect();
            assert!(found.len() >= 4, "{id} {sheet:?}: {found:?}");
            let first = titles.get_or_insert_with(|| found.clone());
            assert_eq!(*first, found, "{id} {sheet:?}: other figures");
        });
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// To the nearest 0.01 mm, so that a straight line is straight.
fn rounded(p: Point) -> Point {
    let near = |v: f64| (v * 100.0).round() / 100.0;
    Point::new(near(p.x), near(p.y))
}

/// The checks every plate has to pass.
pub fn check_plate(id: &str) {
    check_the_ruler(id);
    check_names_have_room(id, Room::PLATE);
    check_the_a4_drawings_fit(id);
    check_all_versions_say_the_same(id, |_| false);
    check_the_pen_takes_short_ways(id);
}

/// The drawings for pens hold every word as lines, so they are the largest
/// samples, and every copy of FlatCraft carries them.
#[test]
fn all_pen_drawings_together_stay_small() {
    let pens = designs().filter(|d| drawn_file(&format!("{}.txt", d.id)).exists());
    let sizes: Vec<(&str, usize)> = pens.map(|d| (d.id, bytes_of(d.id).len())).collect();
    let sum: usize = sizes.iter().map(|(_, n)| n).sum();
    println!("{} files, {sum} bytes", sizes.len());
    assert!(sizes.len() >= 9, "{sizes:?}");
    // Not a hard limit, only here to notice when they grow: the maps and the
    // plates in three versions, with all words as lines, need about 3.5 MB.
    assert!(sum < 3_600_000, "{sum} bytes: {sizes:#?}");
}
