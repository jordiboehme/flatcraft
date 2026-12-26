//! Drawings for two pens: the lines come from a file in `drawn/`, all words
//! are handwriting objects.
//!
//! A drawing has three versions ([`Sheet`]), each with a file of its own,
//! `drawn/<id>.txt`:
//!
//! ```text
//! sheet 195 260
//! part blue | Island | Rivers
//! m1200 340 12-5 30 8m...
//! words blue | Names | left | 180.5 163 0 | 3.8 1.04 | 1
//!   Port Origin
//! ```
//!
//! - `part`: pen, group and name of an object, then its lines: whole
//!   0.01 mm, every point from the one before, `m` starts a line. It goes
//!   into the project as it is, which keeps the file small.
//! - `words`: pen, group, align, starting point x and y with the turn in
//!   degrees, height of a capital in mm with the line spacing, and for each
//!   line which of its writings in `drawn/hand.txt` it takes. At the end can
//!   stand `bold`: three linked copies side by side, `mirror`: left and right
//!   swapped, and `name` with a name for the object. The lines of words
//!   follow.
//!
//! An empty group is an object on its own. The objects of a group share one
//! pen, so what has two colours is two groups.
//!
//! `drawn/hand.txt` holds the strokes of all lines of words, written by the
//! real model and kept, so the examples look the same everywhere and nothing
//! here needs a model. [`write_the_words`] writes new ones.

use std::collections::{BTreeMap, HashMap};
use std::fmt::Write as _;
use std::sync::{Arc, OnceLock};

use flatcraft_core::document::{Object, StepId};
use flatcraft_core::nodes::GroupNode;
use flatcraft_engine::handwriting::{Handwriter, LineWriter, Strokes};
use flatcraft_engine::session::CommandError;
use kurbo::{Affine, Point, Rect, Vec2};

use super::*;

/// The three versions of a drawing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sheet {
    /// For 12 x 12 inch paper.
    Large,
    /// For A4 and US Letter, and a mat 8 inches wide.
    A4,
    A4Landscape,
}

impl Sheet {
    pub const ALL: [Self; 3] = [Self::Large, Self::A4, Self::A4Landscape];

    /// The size of the drawing, mm.
    pub fn size(self) -> (f64, f64) {
        match self {
            Self::Large => (280.0, 280.0),
            Self::A4 => (195.0, 260.0),
            Self::A4Landscape => (260.0, 195.0),
        }
    }

    /// Where its corner lies on the mat. The A4 one keeps off the edges of
    /// A4, Letter and the narrowest 8 inch plotter (5 to 198 mm).
    fn corner(self) -> (f64, f64) {
        match self {
            Self::Large => (12.4, 12.4),
            Self::A4 => (4.0, 12.0),
            Self::A4Landscape => (12.0, 7.5),
        }
    }

    /// What the notes say about the paper.
    pub fn paper(self) -> &'static str {
        match self {
            Self::Large => {
                "The drawing is 280 x 280 mm. It needs 12 x 12 inch paper and a 12 x 12 inch mat.\nIs your plotter 8 inches wide? Use the A4 version of this example."
            }
            Self::A4 => {
                "The drawing is 195 x 260 mm. It fits on A4 and US Letter paper, also with a plotter that is 8 inches wide."
            }
            Self::A4Landscape => {
                "The drawing is 260 x 195 mm. It fits on A4 and US Letter paper that lies on its side.\nOn a mat that is 8 inches wide it lies turned by 90 degrees: select all, set Angle to 90 and drag it into the corner of the mat."
            }
        }
    }

    /// The name of the sample file of the drawing `id`.
    pub fn file(self, id: &str) -> String {
        match self {
            Self::Large => id.into(),
            Self::A4 => format!("{id}-a4"),
            Self::A4Landscape => format!("{id}-a4-landscape"),
        }
    }
}

/// The two pens: name of the step, colour.
const PENS: [(&str, &str); 2] = [("Blue pen", "#1d2a44"), ("Red pen", "#a5402d")];

/// A thin pen of 0.3 mm, half of it on each side of a line.
pub const PEN_MM: f64 = 0.3;

/// How far the copies of bold words lie from the first one, mm.
const BOLD: [(f64, f64); 2] = [(-0.24, 0.19), (0.24, -0.19)];

pub fn drawn_file(name: &str) -> PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/all/samples/drawn")
        .join(name)
}

fn read(name: &str) -> String {
    let file = drawn_file(name);
    std::fs::read_to_string(&file).unwrap_or_else(|e| panic!("{}: {e}", file.display()))
}

// ---------------------------------------------------------------- the hand

/// One line of words as it was written once.
#[derive(Debug, Clone)]
struct Writing {
    neatness: f64,
    seed: u64,
    words: String,
    /// Whole thousandths of the height of a capital, as in a drawing. `-`
    /// for one that is not written yet.
    strokes: String,
}

/// `drawn/hand.txt`: the name of the model, then two lines for each
/// writing: neatness, seed and words, then the strokes.
struct Hand {
    model: String,
    writings: Vec<Writing>,
}

impl Hand {
    fn parse(text: &str) -> Self {
        let mut lines = text.lines();
        let model = lines.next().unwrap().strip_prefix("model ").unwrap().into();
        let mut writings = Vec::new();
        while let (Some(head), Some(strokes)) = (lines.next(), lines.next()) {
            let mut head = head.splitn(3, ' ');
            let mut next = || head.next().unwrap();
            writings.push(Writing {
                neatness: next().parse().unwrap(),
                seed: next().parse().unwrap(),
                words: next().into(),
                strokes: strokes.into(),
            });
        }
        Self { model, writings }
    }

    fn text(&self) -> String {
        let mut out = format!("model {}\n", self.model);
        for w in &self.writings {
            let _ = writeln!(out, "{} {} {}\n{}", w.neatness, w.seed, w.words, w.strokes);
        }
        out
    }

    /// The writing `n` (from 1) of `words`.
    fn writing(&self, words: &str, n: usize) -> &Writing {
        self.writings
            .iter()
            .filter(|w| w.words == words)
            .nth(n - 1)
            .unwrap_or_else(|| panic!("hand.txt has no writing {n} of {words}"))
    }

    fn get() -> &'static Self {
        static HAND: OnceLock<Hand> = OnceLock::new();
        HAND.get_or_init(|| Self::parse(&read("hand.txt")))
    }
}

/// The points of `m` lines: whole numbers, each from the point before.
fn points(d: &str) -> Vec<Vec<(i64, i64)>> {
    let (mut x, mut y) = (0, 0);
    d.split('m')
        .skip(1)
        .map(|line| {
            let line = line.replace('-', " -");
            let n: Vec<i64> = line
                .split_whitespace()
                .map(|v| v.parse().unwrap())
                .collect();
            n.as_chunks::<2>()
                .0
                .iter()
                .map(|c| {
                    (x, y) = (x + c[0], y + c[1]);
                    (x, y)
                })
                .collect()
        })
        .collect()
}

/// `lines` as [`points`] reads them.
fn packed(lines: &[Vec<(i64, i64)>]) -> String {
    let (mut x, mut y) = (0, 0);
    let mut out = String::new();
    for line in lines {
        out.push('m');
        let mut first = true;
        for p in line {
            for v in [p.0 - x, p.1 - y] {
                let gap = if first || v < 0 { "" } else { " " };
                let _ = write!(out, "{gap}{v}");
                first = false;
            }
            (x, y) = *p;
        }
    }
    out
}

/// The words of the titles: they are large, so their strokes are kept finer.
const LARGE_WORDS: [&str; 8] = [
    "The Isle of Kerf",
    "The Solar System",
    "Screws, Nuts and Holes",
    "Wood Screws and Wall Plugs",
    "3D Printing",
    "The Cutting Plotter",
    "Stitches, Needles and Thread",
    "Electronics for Now and Then",
];

/// The strokes of `words` in whole thousandths, without the points a pen
/// does not show: fiftieths of a capital, about 0.05 mm, for the titles
/// thousandths. The first ones were written in hundredths. A dot
/// becomes a stroke of 0.05, because a plotter leaves out a line shorter
/// than its smallest step.
fn rounded(words: &str, strokes: &[Vec<[f64; 2]>]) -> Vec<Vec<(i64, i64)>> {
    fn keep(p: &[[f64; 2]], tolerance: f64, out: &mut Vec<[f64; 2]>) {
        let (a, b) = (Point::from((p[0][0], p[0][1])), p[p.len() - 1]);
        let along = kurbo::Line::new(a, (b[0], b[1]));
        let far = |q: &[f64; 2]| {
            use kurbo::ParamCurveNearest as _;
            along.nearest((q[0], q[1]).into(), 1e-9).distance_sq.sqrt()
        };
        let most = (1..p.len() - 1).max_by(|&i, &j| far(&p[i]).total_cmp(&far(&p[j])));
        match most.filter(|&i| far(&p[i]) > tolerance) {
            Some(i) => {
                keep(&p[..=i], tolerance, out);
                keep(&p[i..], tolerance, out);
            }
            None => out.push(b),
        }
    }
    let (tolerance, grid) = match LARGE_WORDS.contains(&words) {
        true => (0.006, 1),
        false => (0.020, 20),
    };
    let whole = |v: f64| (v * 1000.0 / grid as f64).round() as i64 * grid;
    strokes
        .iter()
        .filter(|s| !s.is_empty())
        .map(|s| {
            let mut kept = vec![s[0]];
            if s.len() > 1 {
                keep(s, tolerance, &mut kept);
            }
            let mut line: Vec<_> = kept.iter().map(|p| (whole(p[0]), whole(p[1]))).collect();
            line.dedup();
            let (x, y) = (line.iter().map(|p| p.0), line.iter().map(|p| p.1));
            let left = x.clone().min().unwrap();
            let wide = x.max().unwrap() - left;
            let high = y.clone().max().unwrap() - y.min().unwrap();
            if wide.max(high) < 50 {
                let y = line[0].1;
                line = vec![(left - 20, y), (left + 30, y)];
            }
            line
        })
        .collect()
}

/// Writes every line of `drawn/hand.txt` whose strokes are `-`, with the
/// real model, whose file `FLATCRAFT_HANDWRITING_MODEL` names. Without it
/// this changes nothing. For another try change the seed and put a `-` in
/// place of the strokes. The room around the words belongs to the strokes:
/// `names_have_room` in the files of the designs looks.
///
/// ```sh
/// FLATCRAFT_HANDWRITING_MODEL=<file.fchw> cargo nextest run --workspace --locked \
///     -E 'test(/^samples::drawn::write_the_words$/)' --run-ignored only
/// ```
#[test]
#[ignore = "writes drawn/hand.txt with the handwriting model"]
fn write_the_words() {
    let Some(file) = std::env::var_os("FLATCRAFT_HANDWRITING_MODEL") else {
        println!("FLATCRAFT_HANDWRITING_MODEL names no model file: nothing is written");
        return;
    };
    let turn = Arc::new(Handwriter::from_file(file.into()))
        .take(Origin::User)
        .unwrap();
    let (model, writer) = turn.load().unwrap();
    let mut hand = Hand::parse(&read("hand.txt"));
    hand.model = model;
    for w in hand.writings.iter_mut().filter(|w| w.strokes == "-") {
        let line = writer(&w.words, w.neatness, w.seed, &Default::default()).unwrap();
        println!("{} (hard to read: {})", w.words, line.hard_to_read);
        w.strokes = packed(&rounded(&w.words, &line.paths));
    }
    std::fs::write(drawn_file("hand.txt"), hand.text()).unwrap();
}

// ---------------------------------------------------------------- a drawing

/// The object of one pen that lines make.
#[derive(Debug)]
struct Part {
    pen: usize,
    group: String,
    name: String,
    lines: String,
}

/// A handwriting object.
#[derive(Debug)]
struct Words {
    pen: usize,
    group: String,
    align: String,
    at: (f64, f64),
    turn: f64,
    cap: f64,
    spacing: f64,
    writings: Vec<usize>,
    bold: bool,
    mirror: bool,
    name: Option<String>,
    lines: Vec<String>,
}

#[derive(Debug, Default)]
struct Drawing {
    size: (f64, f64),
    parts: Vec<Part>,
    words: Vec<Words>,
}

fn numbers(s: &str) -> Vec<f64> {
    s.split_whitespace().map(|v| v.parse().unwrap()).collect()
}

fn pen(s: &str) -> usize {
    match s {
        "blue" => 0,
        "red" => 1,
        _ => panic!("no pen {s}"),
    }
}

impl Drawing {
    fn parse(text: &str) -> Self {
        let mut out = Self::default();
        for line in text.lines() {
            if let Some(size) = line.strip_prefix("sheet ") {
                let n = numbers(size);
                out.size = (n[0], n[1]);
            } else if let Some(head) = line.strip_prefix("part ") {
                let f: Vec<&str> = head.split(" | ").collect();
                out.parts.push(Part {
                    pen: pen(f[0]),
                    group: f[1].trim().into(),
                    name: f[2].into(),
                    lines: String::new(),
                });
            } else if let Some(head) = line.strip_prefix("words ") {
                let f: Vec<&str> = head.split(" | ").collect();
                let (at, size) = (numbers(f[3]), numbers(f[4]));
                out.words.push(Words {
                    pen: pen(f[0]),
                    group: f[1].trim().into(),
                    align: f[2].into(),
                    at: (at[0], at[1]),
                    turn: at[2],
                    cap: size[0],
                    spacing: size[1],
                    writings: numbers(f[5]).iter().map(|n| *n as usize).collect(),
                    bold: f[6..].contains(&"bold"),
                    mirror: f[6..].contains(&"mirror"),
                    name: f[6..]
                        .iter()
                        .find_map(|x| x.strip_prefix("name "))
                        .map(Into::into),
                    lines: Vec::new(),
                });
            } else if let Some(line) = line.strip_prefix("  ") {
                out.words.last_mut().unwrap().lines.push(line.into());
            } else {
                out.parts.last_mut().unwrap().lines = line.into();
            }
        }
        out
    }
}

/// Makes the drawing `id` for `sheet` in the empty project of `s`.
pub fn draw(s: &Session, id: &str, sheet: Sheet, description: &str, notes: &str) {
    let drawing = Drawing::parse(&read(&format!("{}.txt", sheet.file(id))));
    assert_eq!(drawing.size, sheet.size());
    let (x, y) = sheet.corner();

    run(s, "job.set_material", json!({ "id": "copy-paper" }));
    let [blue, red] = PENS;
    run(
        s,
        "steps.set",
        json!({
            "id": 1, "tool": "pen", "name": blue.0, "material_colour": blue.1,
            "note": "Put a blue pen in the holder.",
        }),
    );
    let second = run(
        s,
        "steps.add",
        json!({ "tool": "pen", "name": red.0, "material_colour": red.1 }),
    )["id"]
        .as_u64()
        .unwrap();
    run(
        s,
        "steps.set",
        json!({ "id": second, "note": "Put a red pen in the holder. Leave the mat in the plotter." }),
    );
    let steps = [1, second];

    let mut groups: BTreeMap<(usize, &str), Vec<u64>> = BTreeMap::new();
    let mut order: Vec<(usize, &str)> = Vec::new();
    let mut add = |pen: usize, group, id| {
        if !order.contains(&(pen, group)) {
            order.push((pen, group));
        }
        groups.entry((pen, group)).or_default().push(id);
    };
    for part in &drawing.parts {
        run(
            s,
            "steps.show",
            json!({ "id": steps[part.pen], "active": true }),
        );
        // The page is that of `svg`, moved so the corner of the drawing lies
        // at 0,0 and the lines land where they belong.
        let corner = |v: f64| (-v * 100.0).round();
        let svg = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="300mm" height="300mm" viewBox="{} {} 30000 30000"><path fill="none" stroke="{}" stroke-width="30" d="{}"/></svg>"#,
            corner(x),
            corner(y),
            PENS[part.pen].1,
            part.lines
        );
        let made = run(
            s,
            "object.import_svg",
            json!({ "svg": svg, "name": part.name }),
        );
        let id = made["id"].as_u64().unwrap();
        add(part.pen, &part.group, id);
    }
    for words in &drawing.words {
        run(
            s,
            "steps.show",
            json!({ "id": steps[words.pen], "active": true }),
        );
        for id in write(s, words, (x, y)) {
            add(words.pen, &words.group, id);
        }
    }
    s.lock().unwrap().set_handwriter(Handwriter::none());
    for key @ (pen, name) in order {
        let ids = &groups[&key];
        if name.is_empty() || ids.len() < 2 {
            continue;
        }
        let both = groups.contains_key(&(1 - pen, name));
        let name = match (pen, both) {
            (1, true) => format!("{name}, red"),
            _ => name.to_string(),
        };
        run(s, "object.group", json!({ "ids": ids, "name": name }));
    }
    run(s, "steps.show", json!({ "id": 1, "active": true }));
    run(
        s,
        "document.set_notes",
        json!({ "description": description, "notes": notes }),
    );
    run(s, "object.select", json!({ "ids": [] }));
}

/// Writes `words` with the strokes of [`Hand`]: the ids of its objects.
fn write(s: &Session, words: &Words, corner: (f64, f64)) -> Vec<u64> {
    let hand = Hand::get();
    assert_eq!(words.lines.len(), words.writings.len(), "{words:?}");
    let written: HashMap<String, Strokes> = words
        .lines
        .iter()
        .zip(&words.writings)
        .map(|(line, n)| {
            let strokes = points(&hand.writing(line, *n).strokes)
                .iter()
                .map(|l| {
                    l.iter()
                        .map(|p| [p.0 as f64 / 1000.0, p.1 as f64 / 1000.0])
                        .collect()
                })
                .collect();
            let strokes = Strokes {
                paths: Arc::new(strokes),
                hard_to_read: false,
            };
            (line.clone(), strokes)
        })
        .collect();
    let writer: LineWriter = Arc::new(move |line, _, _, _| Ok(written[line].clone()));
    s.lock()
        .unwrap()
        .set_handwriter(Handwriter::made_up(&hand.model, writer));
    let (x, y) = (corner.0 + words.at.0, corner.1 + words.at.1);
    let neatness = hand.writing(&words.lines[0], words.writings[0]).neatness;
    let id = run(
        s,
        "object.handwriting",
        json!({
            "lines": words.lines, "at": { "x": x, "y": y }, "size_mm": words.cap,
            "line_spacing": words.spacing, "align": words.align, "neatness": neatness,
        }),
    )["id"]
        .as_u64()
        .unwrap();
    if words.turn != 0.0 {
        turn_about(s, id, (x, y), words.turn);
    }
    if words.mirror {
        run(
            s,
            "object.mirror",
            json!({ "ids": [id], "axis": "horizontal" }),
        );
    }
    if let Some(name) = &words.name {
        run(s, "object.rename", json!({ "id": id, "name": name }));
    }
    let mut ids = vec![id];
    if words.bold {
        for (dx, dy) in BOLD {
            let copy = run(
                s,
                "object.duplicate",
                json!({ "ids": [id], "offset_mm": [dx, dy] }),
            )["ids"][0]
                .clone();
            ids.push(copy.as_u64().unwrap());
        }
        run(s, "object.link", json!({ "ids": ids }));
    }
    ids
}

/// Turns the object `id` around the point `at` of the mat. The app turns an
/// object around its middle, a drawing its words around their starting point.
pub fn turn_about(s: &Session, id: u64, at: (f64, f64), degrees: f64) {
    let (x0, y0, x1, y1) = bounds(s, id);
    let middle = Vec2::new((x0 + x1) / 2.0 - at.0, (y0 + y1) / 2.0 - at.1);
    let turned = Affine::rotate(degrees.to_radians()) * middle.to_point();
    let by = turned.to_vec2() - middle;
    run(
        s,
        "object.rotate",
        json!({ "ids": [id], "degrees": degrees }),
    );
    run(
        s,
        "object.move",
        json!({ "ids": [id], "dx_mm": by.x, "dy_mm": by.y }),
    );
}

/// One line of handwriting that starts at `at` on the mat: the writing
/// `n` of `line` in [`Hand`], its capitals `cap` mm high.
pub fn handwrite(s: &Session, line: &str, n: usize, at: (f64, f64), cap: f64) -> u64 {
    let words = Words {
        pen: 0,
        group: String::new(),
        align: "left".into(),
        at,
        turn: 0.0,
        cap,
        spacing: 1.0,
        writings: vec![n],
        bold: false,
        mirror: false,
        name: None,
        lines: vec![line.into()],
    };
    let id = write(s, &words, (0.0, 0.0))[0];
    s.lock().unwrap().set_handwriter(Handwriter::none());
    id
}

// ---------------------------------------------------------------- checks

/// A line a pen draws in the open project, on the mat.
#[derive(Debug, Clone)]
pub struct PenLine {
    pub object: usize,
    pub points: Vec<Point>,
}

/// How much room words need, mm from the edge of the pen.
#[derive(Debug, Clone, Copy)]
pub struct Room {
    /// Between a name and a line of the drawing.
    pub name: f64,
    /// How much wider a name may become: another try or a corrected word is
    /// not as wide as the first one.
    pub wider: f64,
}

impl Room {
    /// On a map people write names of their own.
    pub const MAP: Self = Self {
        name: 1.5,
        wider: 1.15,
    };
    /// A table has no room for that, its words need as much as a number.
    pub const PLATE: Self = Self {
        name: MARK_ROOM,
        wider: 1.0,
    };
}

/// The room of a number or a single letter.
const MARK_ROOM: f64 = 0.6;

/// What the pens draw.
pub struct Drawn {
    pub objects: Vec<Object>,
    pub groups: Vec<GroupNode>,
    /// The lines that are no words.
    pub lines: Vec<PenLine>,
    /// The strokes of the words.
    pub strokes: Vec<PenLine>,
}

impl Drawn {
    pub fn of(s: &Session) -> Self {
        let doc = s.lock().unwrap().doc().document.clone();
        let (objects, groups) = (doc.objects, doc.groups);
        let (mut lines, mut strokes) = (Vec::new(), Vec::new());
        for (object, o) in objects.iter().enumerate() {
            let to = o.transform.affine(o.local_bounds);
            for cut in o.geometry.iter() {
                for points in open_lines(&(to * cut.path.clone())) {
                    let line = PenLine { object, points };
                    match o.handwriting {
                        Some(_) => strokes.push(line),
                        None => lines.push(line),
                    }
                }
            }
        }
        Self {
            objects,
            groups,
            lines,
            strokes,
        }
    }

    /// The words of each handwriting, its lines joined, without the linked
    /// copies of bold ones, sorted.
    pub fn words(&self) -> Vec<String> {
        self.words_outside(&[])
    }

    /// [`Self::words`] without those in the groups `left_out`.
    pub fn words_outside(&self, left_out: &[&str]) -> Vec<String> {
        let mut seen = Vec::new();
        let mut out: Vec<String> = Vec::new();
        for o in &self.objects {
            let Some(h) = &o.handwriting else { continue };
            let group = self.groups.iter().find(|g| Some(g.id) == o.parent);
            if group.is_some_and(|g| left_out.iter().any(|n| g.name.starts_with(n))) {
                continue;
            }
            if o.link_group.is_some_and(|g| seen.contains(&g)) {
                continue;
            }
            seen.extend(o.link_group);
            out.push(h.words().replace('\n', " "));
        }
        out.sort();
        out
    }

    /// The height of a capital of the smallest words for which `which` is
    /// true.
    pub fn smallest(&self, which: impl Fn(&str) -> bool) -> f64 {
        self.objects
            .iter()
            .filter_map(|o| o.handwriting.as_ref())
            .filter(|h| which(&h.words()))
            .map(|h| h.size_mm)
            .fold(f64::INFINITY, f64::min)
    }

    /// The lines of the object `name` in the group `group`, all pens.
    pub fn lines_of(&self, group: &str, name: &str) -> Vec<&PenLine> {
        let wanted = |o: &Object| {
            let parent = self.groups.iter().find(|g| Some(g.id) == o.parent);
            o.name == name
                && o.handwriting.is_none()
                && parent.is_some_and(|g| g.name.starts_with(group))
        };
        let lines = self.lines.iter();
        let lines: Vec<&PenLine> = lines.filter(|l| wanted(&self.objects[l.object])).collect();
        assert!(!lines.is_empty(), "no {name} in {group}");
        lines
    }

    /// The points of [`Self::lines_of`].
    pub fn points_of(&self, group: &str, name: &str) -> Vec<Point> {
        let lines = self.lines_of(group, name);
        lines.iter().flat_map(|l| l.points.clone()).collect()
    }

    /// The box of everything drawn.
    pub fn bounds(&self) -> Rect {
        let all = self.lines.iter().chain(&self.strokes);
        let mut points = all.flat_map(|l| &l.points);
        let first = *points.next().unwrap();
        points.fold(Rect::from_points(first, first), |b, p| b.union_pt(*p))
    }

    /// The strokes of the words, those of a name written wider.
    fn wide(&self, room: Room) -> Vec<PenLine> {
        self.strokes
            .iter()
            .map(|l| {
                let o = &self.objects[l.object];
                let h = o.handwriting.as_ref().unwrap();
                let start =
                    o.transform.affine(o.local_bounds) * Point::new(h.baseline[0], h.baseline[1]);
                let turn = o.transform.rotation_deg.to_radians();
                let k = if is_mark(&h.words()) { 1.0 } else { room.wider };
                let wider = Affine::translate(start.to_vec2())
                    * Affine::rotate(turn)
                    * Affine::scale_non_uniform(k, 1.0)
                    * Affine::rotate(-turn)
                    * Affine::translate(-start.to_vec2());
                PenLine {
                    object: l.object,
                    points: l.points.iter().map(|p| wider * *p).collect(),
                }
            })
            .collect()
    }

    /// Every word with a line of the drawing too near.
    pub fn crowded_words(&self, room: Room) -> Vec<String> {
        let lines = Near::new(&self.lines);
        let mut nearest: BTreeMap<usize, (f64, usize)> = BTreeMap::new();
        for l in self.wide(room) {
            for p in dense(&l.points, 0.2) {
                if let Some((d, other)) = lines.nearest(p, 3.0, |_| true) {
                    let best = nearest.entry(l.object).or_insert((d, other));
                    if d < best.0 {
                        *best = (d, other);
                    }
                }
            }
        }
        let mut out = Vec::new();
        for (object, (d, other)) in nearest {
            let words = self.objects[object].handwriting.as_ref().unwrap().words();
            let room = if is_mark(&words) {
                MARK_ROOM
            } else {
                room.name
            };
            let gap = d - PEN_MM;
            // A sample every 0.2 mm sees a gap up to 0.01 mm too wide.
            if gap < room - 0.01 {
                let line = &self.objects[self.lines[other].object].name;
                out.push(format!("{words:?}: {gap:.2} mm to {line}"));
            }
        }
        out
    }

    /// Words that come nearer than 0.8 mm to other words, both wider.
    pub fn touching_words(&self, room: Room) -> Vec<String> {
        let wide = self.wide(room);
        let near = Near::new(&wide);
        let mut out: Vec<String> = Vec::new();
        for l in &wide {
            let o = &self.objects[l.object];
            let other = |i: usize| {
                let x = &self.objects[wide[i].object];
                x.id != o.id && (o.link_group.is_none() || x.link_group != o.link_group)
            };
            for p in dense(&l.points, 0.2) {
                if let Some((d, i)) = near.nearest(p, 1.5, other)
                    && d - PEN_MM < 0.79
                {
                    let (a, b) = (&o.name, &self.objects[wide[i].object].name);
                    let text = format!("{a} and {b} at {:.0},{:.0}", p.x, p.y);
                    if !out.iter().any(|t| t.starts_with(&format!("{a} and {b}"))) {
                        out.push(text);
                    }
                }
            }
        }
        out
    }

    /// The smallest distance that two lines keep, or stay under, side by
    /// side for `run` mm, and where. Objects named in `bold` are left out:
    /// their lines are doubled to look bold.
    pub fn closest_run(&self, run: f64, bold: &[&str]) -> (f64, String) {
        const STEP: f64 = 0.25;
        const FAR: f64 = 1.0;
        let of = |i: usize| &self.objects[self.lines[i].object];
        let is_bold = |i: usize| bold.contains(&&*of(i).name);
        let near = Near::new(&self.lines);
        let mut best = (FAR, String::new());
        for (i, l) in self.lines.iter().enumerate() {
            let points = dense(&l.points, STEP);
            let mut distances = Vec::new();
            for (k, p) in points.iter().enumerate() {
                let ahead = points[(k + 1).min(points.len() - 1)];
                let along = (ahead - points[k.saturating_sub(1)]).atan2();
                let d = near.parallel(*p, along, FAR, |j| {
                    j != i && !(is_bold(i) && of(j).id == of(i).id)
                });
                distances.push(d);
            }
            let window = (run / STEP).round() as usize;
            for (k, w) in distances.windows(window).enumerate() {
                let d = w.iter().copied().fold(0.0, f64::max);
                if d < best.0 {
                    let p = points[k + window / 2];
                    best = (d, format!("{} at {:.1},{:.1}", of(i).name, p.x, p.y));
                }
            }
        }
        best
    }
}

/// A number or a letter on its own: it needs less room than a name.
fn is_mark(words: &str) -> bool {
    words.chars().all(|c| c.is_ascii_digit()) || ["A", "B", "N"].contains(&words)
}

fn open_lines(path: &kurbo::BezPath) -> Vec<Vec<Point>> {
    let mut out: Vec<Vec<Point>> = Vec::new();
    kurbo::flatten(path.iter(), 0.005, |el| match el {
        kurbo::PathEl::MoveTo(p) => out.push(vec![p]),
        kurbo::PathEl::LineTo(p) => out.last_mut().unwrap().push(p),
        kurbo::PathEl::ClosePath => {
            let line = out.last_mut().unwrap();
            line.push(line[0]);
        }
        _ => unreachable!("flatten gives lines"),
    });
    out
}

/// Points along a line, at most `step` mm apart, about the same distance
/// each.
fn dense(points: &[Point], step: f64) -> Vec<Point> {
    let mut out = vec![points[0]];
    let mut rest = step;
    for w in points.windows(2) {
        let long = w[0].distance(w[1]);
        let mut at = rest;
        while at <= long {
            out.push(w[0].lerp(w[1], at / long));
            at += step;
        }
        rest = at - long;
    }
    let end = points[points.len() - 1];
    if out[out.len() - 1] != end {
        out.push(end);
    }
    out
}

/// Pieces of lines in a grid of 2 mm cells.
struct Near {
    cells: HashMap<(i64, i64), Vec<(kurbo::Line, usize)>>,
}

const CELL: f64 = 2.0;

impl Near {
    fn new(lines: &[PenLine]) -> Self {
        let mut cells: HashMap<_, Vec<_>> = HashMap::new();
        for (i, l) in lines.iter().enumerate() {
            for w in l.points.windows(2) {
                let long = w[0].distance(w[1]);
                let n = (long / CELL).ceil().max(1.0);
                for k in 0..n as usize {
                    let at = |k: usize| w[0].lerp(w[1], k as f64 / n);
                    let piece = kurbo::Line::new(at(k), at(k + 1));
                    // A piece is at most a cell long, so it is found from
                    // the cell of its middle and the ones around.
                    cells
                        .entry(Self::cell(piece.midpoint()))
                        .or_default()
                        .push((piece, i));
                }
            }
        }
        Self { cells }
    }

    fn cell(p: Point) -> (i64, i64) {
        ((p.x / CELL).floor() as i64, (p.y / CELL).floor() as i64)
    }

    fn around(&self, p: Point, far: f64) -> impl Iterator<Item = &(kurbo::Line, usize)> {
        let r = ((far + CELL / 2.0) / CELL).ceil() as i64;
        let (x, y) = Self::cell(p);
        (x - r..=x + r)
            .flat_map(move |i| (y - r..=y + r).map(move |j| (i, j)))
            .filter_map(|c| self.cells.get(&c))
            .flatten()
    }

    /// The nearest line to `p` within `far` for which `which` is true.
    fn nearest(&self, p: Point, far: f64, which: impl Fn(usize) -> bool) -> Option<(f64, usize)> {
        self.around(p, far)
            .filter(|(_, i)| which(*i))
            .map(|(l, i)| (away(l, p), *i))
            .filter(|(d, _)| *d <= far)
            .min_by(|a, b| a.0.total_cmp(&b.0))
    }

    /// How far the nearest line is that runs in about the direction `along`;
    /// `far` when there is none nearer.
    fn parallel(&self, p: Point, along: f64, far: f64, which: impl Fn(usize) -> bool) -> f64 {
        self.around(p, far)
            .filter(|(l, i)| {
                let a = (l.p1 - l.p0).atan2() - along;
                a.sin().abs() < 0.35 && which(*i)
            })
            .map(|(l, _)| away(l, p))
            .fold(far, f64::min)
    }
}

fn away(l: &kurbo::Line, p: Point) -> f64 {
    use kurbo::ParamCurveNearest as _;
    l.nearest(p, 1e-6).distance_sq.sqrt()
}

/// How the pens go: lines drawn, way in the air, times a pen goes down.
#[derive(Debug, Clone, Copy, Default)]
pub struct Way {
    pub drawn_m: f64,
    pub air_m: f64,
    pub lines: usize,
}

/// The way the plotter goes with the order the job has, all steps.
pub fn way(s: &Session) -> Way {
    let st = s.lock().unwrap();
    let steps: Vec<StepId> = st.doc().document.job.steps.iter().map(|x| x.id).collect();
    let mut out = Way::default();
    for step in steps {
        let input = flatcraft_engine::job::JobInput::of_step(&st, step).unwrap();
        let plan = flatcraft_engine::job::build_input(&input).unwrap().plan;
        let mut at = Point::ZERO;
        for t in &plan.toolpaths {
            out.air_m += at.distance(t.points[0]) / 1000.0;
            out.drawn_m += length(&t.points) / 1000.0;
            out.lines += 1;
            at = t.points[t.points.len() - 1];
        }
    }
    out
}

fn length(points: &[Point]) -> f64 {
    points.windows(2).map(|w| w[0].distance(w[1])).sum()
}

/// The project plans without a warning with `plotter` and `media`.
pub fn plans_on(s: &Session, plotter: &str, media: &str) {
    run(s, "job.set_plotter", json!({ "id": plotter }));
    run(s, "job.set_media", json!({ "id": media }));
    let st = s.lock().unwrap();
    for step in &st.doc().document.job.steps {
        let input = flatcraft_engine::job::JobInput::of_step(&st, step.id).unwrap();
        let job = flatcraft_engine::job::build_input(&input).unwrap();
        assert!(!job.plan.toolpaths.is_empty(), "{plotter}: {}", step.name);
        assert!(job.warnings.is_empty(), "{plotter}: {:?}", job.warnings);
    }
}

// ---------------------------------------------------------------- all versions

/// No line of the drawing near a name, no two words near each other.
pub fn check_names_have_room(id: &str, room: Room) {
    for sheet in Sheet::ALL {
        let (_dir, s) = open(&sheet.file(id));
        let drawn = Drawn::of(&s);
        let crowded = drawn.crowded_words(room);
        assert!(crowded.is_empty(), "{sheet:?}: {crowded:#?}");
        let touching = drawn.touching_words(room);
        assert!(touching.is_empty(), "{sheet:?}: {touching:#?}");
    }
}

/// The project opens as it was made with no model there. A change of a name
/// says what is missing and leaves the name.
pub fn check_file_opens_without_a_model(file: &str, name: &str) {
    let (_dir, s) = open(file);
    s.lock().unwrap().set_handwriter(Handwriter::none());
    let project = || {
        let doc = s.lock().unwrap().doc().document.clone();
        flatcraft_core::project::to_archive(&doc, None).unwrap()
    };
    let as_made = project();
    let before = s.lock().unwrap().doc().document.clone();
    let words = before.objects.iter().filter(|o| o.handwriting.is_some());
    assert!(words.clone().all(|o| !o.geometry.is_empty()));
    let word = words
        .clone()
        .find(|o| o.handwriting.as_ref().unwrap().words() == name)
        .unwrap_or_else(|| panic!("{file} has no {name}"));
    let refused = s
        .lock()
        .unwrap()
        .execute(
            "object.set_handwriting",
            json!({ "id": word.id.0, "lines": ["Another name"] }),
            Origin::User,
        )
        .unwrap_err();
    let missing = CommandError::Refused(flatcraft_engine::handwriting::MISSING.into());
    assert_eq!(refused, missing, "{file}");
    assert!(project() == as_made, "{file}: the project is as before");
}

/// [`check_file_opens_without_a_model`] for all versions of a drawing.
pub fn check_opens_without_a_model(id: &str, name: &str) {
    for sheet in Sheet::ALL {
        check_file_opens_without_a_model(&sheet.file(id), name);
    }
}

/// Nothing is drawn outside the sheet, and the A4 ones lie on A4, Letter
/// and on the narrowest plotter for 8 inches.
pub fn check_the_a4_drawings_fit(id: &str) {
    for sheet in Sheet::ALL {
        let (_dir, s) = open(&sheet.file(id));
        let ink = Drawn::of(&s).bounds().inflate(PEN_MM / 2.0, PEN_MM / 2.0);
        let ((x, y), (w, h)) = (sheet.corner(), sheet.size());
        let page = Rect::new(x, y, x + w, y + h);
        assert_eq!(page.union(ink), page, "{sheet:?}: {ink:?}");
        plans_on(&s, "silhouette-cameo-2", "mat-12x12");
        if sheet == Sheet::Large {
            continue;
        }
        for (w, h) in [(210.0, 297.0), (215.9, 279.4)] {
            let (w, h) = if sheet == Sheet::A4 { (w, h) } else { (h, w) };
            let paper = Rect::new(0.0, 0.0, w, h).inflate(-4.0, -4.0);
            assert_eq!(paper.union(ink), paper, "{sheet:?} on {w} x {h}: {ink:?}");
        }
        if sheet == Sheet::A4Landscape {
            // On a mat 8 inches wide it lies turned, as the notes say.
            let ids: Vec<u64> = {
                let st = s.lock().unwrap();
                st.doc().document.objects.iter().map(|o| o.id.0).collect()
            };
            run(&s, "object.rotate", json!({ "ids": ids, "degrees": 90 }));
            let now = Drawn::of(&s).bounds();
            let by = (5.1 - now.x0, 12.0 - now.y0);
            run(
                &s,
                "object.move",
                json!({ "ids": ids, "dx_mm": by.0, "dy_mm": by.1 }),
            );
        }
        for plotter in [
            "silhouette-portrait-1",
            "silhouette-portrait-3",
            "silhouette-portrait-4",
        ] {
            plans_on(&s, plotter, "no-mat");
        }
    }
}

/// The same words and numbers in all versions, but for the words for which
/// `free` is true, and none smaller than in the large one.
pub fn check_all_versions_say_the_same(id: &str, free: impl Fn(&str) -> bool) {
    let all = Sheet::ALL.map(|sheet| {
        let (_dir, s) = open(&sheet.file(id));
        let drawn = Drawn::of(&s);
        let mut words = drawn.words();
        words.retain(|w| !free(w));
        let sizes = (drawn.smallest(|w| !is_mark(w)), drawn.smallest(is_mark));
        (words, sizes)
    });
    for (words, sizes) in &all[1..] {
        assert_eq!(*words, all[0].0);
        assert!(
            sizes.0 >= all[0].1.0 - 1e-9 && sizes.1 >= all[0].1.1 - 1e-9,
            "{sizes:?}"
        );
    }
}

/// No two pen lines closer than 0.3 mm side by side for more than 5 mm. An
/// A4 drawing has no closer lines than the large one.
pub fn check_lines_keep_apart(id: &str, bold: &[&str]) {
    let closest = Sheet::ALL.map(|sheet| {
        let (_dir, s) = open(&sheet.file(id));
        let (d, place) = Drawn::of(&s).closest_run(5.0, bold);
        println!("{sheet:?}: {d:.3} mm, {place}");
        // The files hold whole 0.01 mm.
        assert!(d >= 0.295, "{sheet:?}: {d:.3} mm, {place}");
        d
    });
    // Whole 0.01 mm in the file, and samples every 0.25 mm.
    assert!(
        closest[1..].iter().all(|d| *d >= closest[0] - 0.03),
        "{closest:?}"
    );
}

/// The pen goes from line to line without crossing the sheet each time.
pub fn check_the_pen_takes_short_ways(id: &str) {
    for sheet in Sheet::ALL {
        let (_dir, s) = open(&sheet.file(id));
        let way = way(&s);
        println!("{sheet:?}: {way:?}");
        let each = way.air_m * 1000.0 / way.lines as f64;
        assert!(each < 5.0, "{sheet:?}: {each:.1} mm to the next line");
        assert!(way.air_m < way.drawn_m, "{sheet:?}: {way:?}");
    }
}
