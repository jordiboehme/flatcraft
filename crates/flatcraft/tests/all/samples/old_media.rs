//! What the labels for tapes and the labels for floppy disks share: a label
//! as data, and how it becomes objects.
//!
//! A label is made of a shape (outline and opening), a design (stripes and
//! writing lines) and words, and each of them is an object of its own. In
//! vinyl a label is one group. On paper the pens and the blade are steps, and
//! a group holds objects of one step only, so there a label has its shape in
//! the blade step, and its lines and words in the steps of the pens.

use std::fmt::Write as _;

use kurbo::Rect;

use super::*;

pub type Points = Vec<(f64, f64)>;

/// How far the pen lines beside each other are apart, mm, for a pen of
/// 0.6 mm.
pub const PITCH: f64 = 0.75;
pub const PEN: f64 = 0.6;

/// The two pens: colour of the ink.
const RED: &str = "#e0452c";
const BLUE: &str = "#1f2f73";

/// The three looks of the paper labels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Look {
    Ramp,
    Horizon,
    Slashes,
}

pub const LOOKS: [Look; 3] = [Look::Ramp, Look::Horizon, Look::Slashes];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ink {
    Red,
    Blue,
}

/// How words are made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Set {
    /// Text, cut out of vinyl.
    Cut,
    /// Text, drawn along the middle of its letters.
    Pen,
    /// Handwriting, with the number of its writing in `drawn/hand.txt`.
    Hand(usize),
}

/// Words on a label, an object of their own.
#[derive(Debug, Clone)]
pub struct Text {
    /// Its name in the Objects list.
    pub name: String,
    pub words: String,
    /// Where the baseline starts, from the corner of the label.
    pub at: (f64, f64),
    /// The height of a capital, mm.
    pub cap: f64,
    /// How much room there is from the start of the words on, mm.
    pub room: f64,
    pub set: Set,
}

pub fn text(name: &str, words: &str, at: (f64, f64), cap: f64, room: f64, set: Set) -> Text {
    let (name, words) = (name.into(), words.into());
    Text {
        name,
        words,
        at,
        cap,
        room,
        set,
    }
}

/// A label as it is read, its top left corner at 0,0.
#[derive(Debug, Clone, Default)]
pub struct Label {
    pub name: String,
    pub size: (f64, f64),
    /// The radius of the corners.
    pub radius: f64,
    /// A long opening with round ends: left, top, width, height.
    pub opening: Option<(f64, f64, f64, f64)>,
    /// Lines of the pens.
    pub lines: Vec<(Ink, Points)>,
    /// Stripes cut out of vinyl: the middle line and the width.
    pub stripes: Vec<(Points, f64)>,
    /// Fold lines across the whole width, from the top.
    pub folds: Vec<f64>,
    pub texts: Vec<Text>,
}

/// A label on the mat: where its top left corner lies, and whether it is
/// turned 90 degrees to the left.
#[derive(Debug, Clone)]
pub struct Placed {
    pub label: Label,
    pub at: (f64, f64),
    pub turned: bool,
}

/// Where the corner of a sheet lies on the mat.
pub const CORNER: f64 = 7.4;

impl Placed {
    pub fn new(label: Label, x: f64, y: f64, turned: bool) -> Self {
        let at = (x + CORNER, y + CORNER);
        Self { label, at, turned }
    }

    /// Where a point of the label lies on the mat.
    pub fn on_mat(&self, (u, v): (f64, f64)) -> (f64, f64) {
        let (x, y) = self.at;
        match self.turned {
            true => (x + v, y + self.label.size.0 - u),
            false => (x + u, y + v),
        }
    }

    /// A box of the label, on the mat.
    pub fn rect(&self, x0: f64, y0: f64, x1: f64, y1: f64) -> Rect {
        Rect::from_points(self.on_mat((x0, y0)), self.on_mat((x1, y1)))
    }

    pub fn outline(&self) -> Rect {
        self.rect(0.0, 0.0, self.label.size.0, self.label.size.1)
    }

    fn moved(&self, body: &str) -> String {
        let (x, y) = self.on_mat((0.0, 0.0));
        let turn = if self.turned { " rotate(-90)" } else { "" };
        format!(r#"<g transform="translate({x:.3} {y:.3}){turn}">{body}</g>"#)
    }
}

// ---------------------------------------------------------------- lines

/// The line beside `p`, `d` mm to the left of its way, with sharp corners.
pub fn beside(p: &[(f64, f64)], d: f64) -> Points {
    let normals: Points = p
        .windows(2)
        .map(|w| {
            let (dx, dy) = (w[1].0 - w[0].0, w[1].1 - w[0].1);
            let l = dx.hypot(dy);
            (dy / l, -dx / l)
        })
        .collect();
    (0..p.len())
        .map(|i| {
            let a = normals[i.saturating_sub(1)];
            let b = normals[i.min(normals.len() - 1)];
            let k = d / (1.0 + a.0 * b.0 + a.1 * b.1);
            (p[i].0 + (a.0 + b.0) * k, p[i].1 + (a.1 + b.1) * k)
        })
        .collect()
}

/// Stripes of pen lines: groups of lines side by side, `gap` mm between two
/// groups.
pub fn bundle(p: &[(f64, f64)], groups: &[(usize, Ink)], gap: f64) -> Vec<(Ink, Points)> {
    let (mut d, mut out) = (0.0, Vec::new());
    for &(n, ink) in groups {
        for _ in 0..n {
            out.push((ink, beside(p, d)));
            d += PITCH;
        }
        d += gap - PITCH;
    }
    out
}

/// The room between two groups of stripes.
pub const GAP: f64 = 1.55;
use Ink::{Blue, Red};
pub const BIG: [(usize, Ink); 4] = [(4, Red), (3, Red), (2, Blue), (1, Blue)];
pub const MIDDLE: [(usize, Ink); 3] = [(4, Red), (2, Blue), (1, Blue)];
pub const SMALL: [(usize, Ink); 3] = [(3, Red), (2, Blue), (1, Blue)];

/// Stripes that come down on the left, take a ramp and leave at the right.
pub fn frame(
    (w, h): (f64, f64),
    x: f64,
    bottom: f64,
    bend: f64,
    groups: &[(usize, Ink)],
) -> Vec<(Ink, Points)> {
    let way = [
        (x, -1.0),
        (x, h - bottom - bend),
        (x + bend, h - bottom),
        (w + 1.0, h - bottom),
    ];
    bundle(&way, groups, GAP)
}

/// Heights of lines that start close together at `bottom` and open up
/// towards `top`: the first `reds` are red.
pub fn horizon(bottom: f64, top: f64, grow: f64, most: f64, reds: usize) -> Vec<(Ink, f64)> {
    let (mut y, mut step, mut out) = (bottom, PITCH, Vec::new());
    while y > top {
        out.push((if out.len() < reds { Red } else { Blue }, y));
        y -= step;
        step = most.min(step * grow);
    }
    out
}

/// Lines from edge to edge at these heights.
pub fn across(w: f64, heights: Vec<(Ink, f64)>) -> impl Iterator<Item = (Ink, Points)> {
    heights
        .into_iter()
        .map(move |(ink, y)| (ink, vec![(-1.0, y), (w + 1.0, y)]))
}

/// Groups of slashes from `y1` up to `y0`.
pub fn slashes(
    mut x: f64,
    y0: f64,
    y1: f64,
    groups: &[(usize, Ink)],
    gap: f64,
) -> Vec<(Ink, Points)> {
    let step = PITCH * std::f64::consts::SQRT_2;
    let mut out = Vec::new();
    for &(n, ink) in groups {
        for _ in 0..n {
            out.push((ink, vec![(x, y1), (x + y1 - y0, y0)]));
            x += step;
        }
        x += gap - step + 0.4;
    }
    out
}

/// A line to write on.
pub fn rule(x0: f64, x1: f64, y: f64) -> (Ink, Points) {
    (Blue, vec![(x0, y), (x1, y)])
}

/// The parts of a line up to 1 mm outside a label of the size (w, h): the
/// knife makes the clean edge.
fn clipped(p: &[(f64, f64)], (w, h): (f64, f64)) -> Vec<Points> {
    let mut out: Vec<Points> = Vec::new();
    for s in p.windows(2) {
        let (a, b) = (s[0], s[1]);
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let (mut from, mut to) = (0.0_f64, 1.0_f64);
        for (start, d, most) in [(a.0, dx, w + 1.0), (a.1, dy, h + 1.0)] {
            if d.abs() < 1e-12 {
                if start < -1.0 || start > most {
                    to = -1.0;
                }
                continue;
            }
            let (u, v) = ((-1.0 - start) / d, (most - start) / d);
            from = from.max(u.min(v));
            to = to.min(u.max(v));
        }
        if from >= to {
            continue;
        }
        let at = |t: f64| (a.0 + dx * t, a.1 + dy * t);
        match out.last_mut() {
            Some(line) if near(line[line.len() - 1], at(from)) => line.push(at(to)),
            _ => out.push(vec![at(from), at(to)]),
        }
    }
    let long = |l: &Points| -> f64 {
        l.windows(2)
            .map(|w| (w[1].0 - w[0].0).hypot(w[1].1 - w[0].1))
            .sum()
    };
    out.retain(|l| long(l) > 1.2);
    out
}

fn near(a: (f64, f64), b: (f64, f64)) -> bool {
    (a.0 - b.0).hypot(a.1 - b.1) < 1e-6
}

impl Label {
    /// The lines of one pen, cut off at the edge of the label.
    pub fn drawn(&self, ink: Ink) -> Vec<Points> {
        let lines = self.lines.iter().filter(|l| l.0 == ink);
        lines.flat_map(|l| clipped(&l.1, self.size)).collect()
    }

    /// Outline and opening as path data.
    fn shape(&self) -> String {
        let (w, h) = self.size;
        let mut d = round_box(0.0, 0.0, w, h, self.radius);
        if let Some((x, y, w, h)) = self.opening {
            d += &round_box(x, y, w, h, h / 2.0);
        }
        d
    }
}

fn round_box(x: f64, y: f64, w: f64, h: f64, r: f64) -> String {
    let (x1, y1) = (x + w, y + h);
    if r == 0.0 {
        return format!("M{x} {y}H{x1}V{y1}H{x}Z");
    }
    let arc = format!("A{r} {r} 0 0 1");
    format!(
        "M{} {y}H{}{arc} {x1} {}V{}{arc} {} {y1}H{}{arc} {x} {}V{}{arc} {} {y}Z",
        x + r,
        x1 - r,
        y + r,
        y1 - r,
        x1 - r,
        x + r,
        y1 - r,
        y + r,
        x + r,
    )
}

/// The outline of a stripe with round ends that turns once, to the left.
fn stripe(p: &[(f64, f64)], width: f64) -> String {
    let r = width / 2.0;
    let left = beside(p, r);
    let right: Vec<Points> = p.windows(2).map(|w| beside(w, -r)).collect();
    let at = |(x, y): (f64, f64)| format!("{x:.4} {y:.4}");
    let arc = format!("A{r} {r} 0 0 1 ");
    format!(
        "M{}L{}L{}{arc}{}L{}{arc}{}L{}{arc}{}Z",
        at(left[0]),
        at(left[1]),
        at(left[2]),
        at(right[1][1]),
        at(right[1][0]),
        at(right[0][1]),
        at(right[0][0]),
        at(left[0]),
    )
}

// ---------------------------------------------------------------- objects

/// Makes the words of a label.
fn write_text(s: &Session, placed: &Placed, t: &Text) -> u64 {
    let at = placed.on_mat(t.at);
    let id = match t.set {
        Set::Hand(n) => handwrite(s, &t.words, n, at, t.cap),
        Set::Cut | Set::Pen => {
            let cut = t.set == Set::Cut;
            let made = run(
                s,
                "object.text",
                json!({
                    "text": t.words,
                    "font": {
                        "family": "IBM Plex Sans",
                        "style": if cut { "SemiBold" } else { "Regular" },
                    },
                    "size_mm": t.cap,
                    "letter_spacing_mm": if cut { 0.5 } else { 0.0 },
                    "align": "left",
                    "draw": if cut { "outline" } else { "centre_line" },
                    "at": { "x": at.0, "y": at.1 },
                }),
            );
            made["id"].as_u64().unwrap()
        }
    };
    if placed.turned {
        turn_about(s, id, at, -90.0);
    }
    run(s, "object.rename", json!({ "id": id, "name": t.name }));
    id
}

fn lines(lines: &[Points], colour: &str) -> String {
    let mut d = String::new();
    for l in lines {
        for (i, (x, y)) in l.iter().enumerate() {
            let _ = write!(d, "{}{x:.3} {y:.3}", if i == 0 { "M" } else { "L" });
        }
    }
    format!(r#"<path d="{d}" fill="none" stroke="{colour}" stroke-width="{PEN}"/>"#)
}

fn active(s: &Session, step: u64) {
    run(s, "steps.show", json!({ "id": step, "active": true }));
}

fn group(s: &Session, name: &str, ids: &[u64]) {
    run(s, "object.group", json!({ "ids": ids, "name": name }));
}

/// A label in vinyl: one group with "Shape", "Design" and the words.
pub fn in_vinyl(s: &Session, placed: &Placed) {
    let label = &placed.label;
    let shape = format!(r#"<path fill-rule="evenodd" d="{}"/>"#, label.shape());
    let mut ids = vec![import(s, "Shape", &placed.moved(&shape))];
    let stripes: String = label.stripes.iter().map(|(p, w)| stripe(p, *w)).collect();
    let design = format!(r#"<path d="{stripes}"/>"#);
    ids.push(import(s, "Design", &placed.moved(&design)));
    ids.extend(label.texts.iter().map(|t| write_text(s, placed, t)));
    group(s, &label.name, &ids);
}

/// A sheet of paper or card: the steps for the red pen, the blue pen and the
/// blade.
pub struct Paper {
    pub red: u64,
    pub blue: u64,
    pub cut: u64,
}

/// Adds the steps of a sheet of `material`: red pen, blue pen, blade. The
/// name of each starts with `about`, like "Labels: ", and the first one says
/// to put `sheet` on the mat. The `first` sheet uses the step a new project
/// starts with.
pub fn paper(s: &Session, first: bool, material: &str, about: &str, sheet: &str) -> Paper {
    let step = |first: bool, name: &str, params: serde_json::Value| {
        let id = if first {
            run(s, "job.set_material", json!({ "id": material }));
            1
        } else {
            let last = {
                let st = s.lock().unwrap();
                st.doc().document.job.steps.last().unwrap().id.0
            };
            let made = run(
                s,
                "steps.add",
                json!({ "after": last, "material_id": material, "tool": "blade" }),
            );
            made["id"].as_u64().unwrap()
        };
        let mut all = json!({ "id": id, "name": format!("{about}{name}") });
        let more = params.as_object().unwrap().clone();
        all.as_object_mut().unwrap().extend(more);
        run(s, "steps.set", all);
        id
    };
    let red = step(
        first,
        "red pen",
        json!({ "tool": "pen", "material_colour": RED,
            "note": format!("Put {sheet} on the mat and a red pen in the holder.") }),
    );
    let blue = step(
        false,
        "blue pen",
        json!({ "tool": "pen", "material_colour": BLUE,
            "note": "Put a blue pen in the holder. Leave the mat in the plotter." }),
    );
    let cut = step(
        false,
        "cut",
        json!({ "material_colour": null,
            "note": "Put the blade in the holder. Leave the mat in the plotter." }),
    );
    Paper { red, blue, cut }
}

/// A label on paper. The name of the label is in the name of its group in
/// the blue step, and in front of the names of what stands alone in a step.
pub fn on_paper(s: &Session, placed: &Placed, steps: &Paper) {
    let label = &placed.label;
    let alone = |what: &str| format!("{}: {what}", label.name);
    let red = label.drawn(Red);
    if !red.is_empty() {
        active(s, steps.red);
        import(s, &alone("design"), &placed.moved(&lines(&red, RED)));
    }

    active(s, steps.blue);
    let blue = lines(&label.drawn(Blue), BLUE);
    if label.texts.is_empty() {
        import(s, &alone("design"), &placed.moved(&blue));
    } else {
        let mut ids = vec![import(s, "Design", &placed.moved(&blue))];
        ids.extend(label.texts.iter().map(|t| write_text(s, placed, t)));
        group(s, &label.name, &ids);
    }

    active(s, steps.cut);
    let shape = format!(
        r##"<path fill="none" stroke="#000" stroke-width="0.2" d="{}"/>"##,
        label.shape()
    );
    if label.folds.is_empty() {
        import(s, &alone("shape"), &placed.moved(&shape));
        return;
    }
    let ids = [
        import(s, "Shape", &placed.moved(&shape)),
        import(s, "Fold lines", &{
            let across = |y: &f64| vec![(0.0, *y), (label.size.0, *y)];
            let folds: Vec<Points> = label.folds.iter().map(across).collect();
            placed.moved(&lines(&folds, "#000"))
        }),
    ];
    run(
        s,
        "object.set_line_style",
        json!({ "ids": [ids[1]], "style": "fold" }),
    );
    group(s, &label.name, &ids);
}

/// Notes in, nothing selected, the step `show` active: the one with the words,
/// so a double-click finds them first.
pub fn finish(s: &Session, show: u64, description: &str, notes: &str) {
    active(s, show);
    run(
        s,
        "document.set_notes",
        json!({ "description": description, "notes": notes }),
    );
    run(s, "object.select", json!({ "ids": [] }));
}

// ---------------------------------------------------------------- checks

/// The sheets and the labels each is made of.
fn sheets() -> [(&'static str, Vec<Placed>); 3] {
    [
        (tape_labels::VINYL, tape_labels::vinyl_sheet()),
        (tape_labels::PAPER, tape_labels::paper_sheet()),
        (disk_labels::ID, disk_labels::sheet()),
    ]
}

/// The sizes in mm, by what the name of a label starts and ends with.
/// Numbers from the table of `report.md`, on purpose not the constants the
/// labels are made with.
const TABLE: [(&str, &str, (f64, f64), usize); 12] = [
    ("Cassette ", "", (88.0, 41.0), 6),
    ("VHS ", "face", (77.0, 46.0), 3),
    ("VHS ", "spine", (146.0, 19.0), 3),
    ("Empty VHS spine", "", (146.0, 19.0), 1),
    ("Case ", "card", (101.0, 92.5), 3),
    ("Case ", "front", (100.0, 62.0), 3),
    ("Case ", "spine", (100.0, 12.0), 3),
    ("3.5 inch disk", "", (70.0, 70.0), 6),
    ("Empty 3.5 inch", "", (70.0, 70.0), 3),
    ("5 1/4 inch disk", "", (100.0, 32.0), 6),
    ("Empty 5 1/4 inch", "", (100.0, 32.0), 2),
    ("Tab ", "", (14.0, 20.0), 8),
];

fn rect_of(s: &Session, id: u64) -> Rect {
    let (x0, y0, x1, y1) = bounds(s, id);
    Rect::new(x0, y0, x1, y1)
}

/// An object of a sheet: its label, its own name and its id.
#[derive(Debug, Clone)]
struct Part {
    label: String,
    what: String,
    id: u64,
    /// The words of a text or a handwriting.
    words: Option<String>,
    step: u32,
}

/// Every object, by its group or by the name of the label in front of it.
fn parts(s: &Session) -> Vec<Part> {
    let st = s.lock().unwrap();
    let doc = &st.doc().document;
    let group = |o: &flatcraft_core::document::Object| {
        let g = doc.groups.iter().find(|g| Some(g.id) == o.parent);
        g.map(|g| g.name.clone())
    };
    doc.objects
        .iter()
        .map(|o| {
            let (label, what) = match (group(o), o.name.split_once(": ")) {
                (Some(g), _) => (g, o.name.clone()),
                (None, Some((label, what))) => (label.into(), what.into()),
                _ => panic!("{} belongs to no label", o.name),
            };
            let hand = o.handwriting.as_ref().map(|h| h.words());
            Part {
                label,
                what: what.to_lowercase(),
                id: o.id.0,
                words: o.text.as_ref().map(|t| t.string.clone()).or(hand),
                step: o.step.0,
            }
        })
        .collect()
}

fn part(parts: &[Part], label: &str, what: &str) -> u64 {
    let mut found = parts.iter().filter(|p| p.label == label && p.what == what);
    let one = found.next().unwrap_or_else(|| panic!("{label}: no {what}"));
    assert!(found.next().is_none(), "{label}: two of {what}");
    one.id
}

fn same(a: Rect, b: Rect) -> bool {
    let d = [a.x0 - b.x0, a.y0 - b.y0, a.x1 - b.x1, a.y1 - b.y1];
    d.iter().all(|d| d.abs() < 0.02)
}

/// The boxes of the lines of the object `id`.
fn boxes(drawn: &Drawn, id: u64) -> Vec<Rect> {
    let of_it = |l: &&PenLine| drawn.objects[l.object].id.0 == id;
    let all = drawn.lines.iter().chain(&drawn.strokes);
    all.filter(of_it)
        .map(|l| {
            let first = Rect::from_points(l.points[0], l.points[0]);
            l.points.iter().fold(first, |r, p| r.union_pt(*p))
        })
        .collect()
}

/// Every label has the size of the table, and its opening is where it was:
/// the shape is the outline and the opening and nothing else.
fn check_shapes(s: &Session, shapes: &[(u64, Placed)], when: &str) {
    let drawn = Drawn::of(s);
    let mut counts = [0; TABLE.len()];
    for (id, placed) in shapes {
        let name = &placed.label.name;
        let row = TABLE
            .iter()
            .position(|t| name.starts_with(t.0) && name.ends_with(t.1))
            .unwrap_or_else(|| panic!("{name} is not in the table"));
        counts[row] += 1;
        let (w, h) = TABLE[row].2;
        let on_mat = if placed.turned { (h, w) } else { (w, h) };
        let mut found = boxes(&drawn, *id);
        found.sort_by(|a, b| b.area().total_cmp(&a.area()));
        let outline = found[0];
        assert!(
            (outline.width() - on_mat.0).abs() < 0.02 && (outline.height() - on_mat.1).abs() < 0.02,
            "{when}: {name} is {outline:?}"
        );
        assert!(same(outline, placed.outline()), "{when}: {name}");
        if name.starts_with("Cassette ") {
            // 60 x 17 mm, in the middle, 14.9 mm below the top.
            let at = Rect::new(14.0, 14.9, 74.0, 31.9) + outline.origin().to_vec2();
            assert_eq!(found.len(), 2, "{when}: {name}");
            assert!(same(found[1], at), "{when}: {name}: {:?}", found[1]);
        } else {
            assert_eq!(found.len(), 1, "{when}: {name}: {found:?}");
        }
    }
    for (row, n) in TABLE.iter().zip(counts) {
        assert!(n == 0 || n == row.3, "{when}: {n} of {row:?}");
    }
}

/// The shapes of a sheet: the id and what it should be.
fn shapes(s: &Session, labels: &[Placed]) -> Vec<(u64, Placed)> {
    let parts = parts(s);
    let shapes: Vec<_> = labels
        .iter()
        .map(|l| (part(&parts, &l.label.name, "shape"), l.clone()))
        .collect();
    assert_eq!(
        parts.iter().filter(|p| p.what == "shape").count(),
        labels.len()
    );
    shapes
}

#[test]
fn every_label_has_the_size_of_the_table_and_its_opening() {
    for (id, labels) in sheets() {
        let (_dir, s) = open(id);
        check_shapes(&s, &shapes(&s, &labels), id);
    }
}

/// Nothing but the shape itself is in an opening or nearer than 0.9 mm to
/// it: the hubs and the window stay free.
#[test]
fn the_openings_stay_free() {
    let mut openings = 0;
    for (id, labels) in sheets() {
        let (_dir, s) = open(id);
        let drawn = Drawn::of(&s);
        for l in &labels {
            let Some((x, y, w, h)) = l.label.opening else {
                continue;
            };
            openings += 1;
            // The opening is all within half its height of this line.
            let r = h / 2.0;
            let (a, b) = (l.on_mat((x + r, y + r)), l.on_mat((x + w - r, y + r)));
            let middle = kurbo::Line::new(a, b);
            for line in drawn.lines.iter().chain(&drawn.strokes) {
                let name = &drawn.objects[line.object].name;
                if name.to_lowercase().ends_with("shape") {
                    continue;
                }
                for w in line.points.windows(2) {
                    let gap = between(middle, kurbo::Line::new(w[0], w[1])) - r;
                    assert!(gap >= 0.9, "{id}, {}: {name} at {gap:.2} mm", l.label.name);
                }
            }
        }
    }
    assert_eq!(openings, 12);
}

/// How far two straight lines are from each other.
fn between(a: kurbo::Line, b: kurbo::Line) -> f64 {
    use kurbo::ParamCurveNearest as _;
    let side = |l: kurbo::Line, p: kurbo::Point| (l.p1 - l.p0).cross(p - l.p0);
    if side(a, b.p0) * side(a, b.p1) < 0.0 && side(b, a.p0) * side(b, a.p1) < 0.0 {
        return 0.0;
    }
    let to = |l: kurbo::Line, p| l.nearest(p, 1e-9).distance_sq.sqrt();
    [to(a, b.p0), to(a, b.p1), to(b, a.p0), to(b, a.p1)]
        .into_iter()
        .fold(f64::INFINITY, f64::min)
}

/// All words are text or handwriting objects, each with a name of its own in
/// its label, and what is no text is a shape, a design or the fold lines. A
/// design has only its lines, so no word is hidden in it as outlines, and a
/// shape has no line of a design.
#[test]
fn shape_design_and_words_are_objects_of_their_own() {
    for (id, labels) in sheets() {
        let (_dir, s) = open(id);
        let (parts, drawn) = (parts(&s), Drawn::of(&s));
        let mut seen = 0;
        for l in labels.iter().map(|l| &l.label) {
            let of_label = |p: &&Part| p.label == l.name;
            let words: Vec<_> = parts
                .iter()
                .filter(of_label)
                .filter_map(|p| Some((p.what.clone(), p.words.clone()?)))
                .collect();
            let wanted: Vec<_> = l
                .texts
                .iter()
                .map(|t| (t.name.to_lowercase(), t.words.clone()))
                .collect();
            assert_eq!(words, wanted, "{id}: {}", l.name);
            let mut names: Vec<_> = wanted.iter().map(|w| &w.0).collect();
            names.sort();
            names.dedup();
            assert_eq!(names.len(), wanted.len(), "{id}: {}", l.name);

            let count = |what: &str| -> usize {
                let of_kind = |p: &&Part| p.what == what && p.words.is_none();
                let ids = parts.iter().filter(of_label).filter(of_kind);
                ids.map(|p| boxes(&drawn, p.id).len()).sum()
            };
            let lines = l.drawn(Red).len() + l.drawn(Blue).len();
            assert_eq!(count("design"), l.stripes.len() + lines, "{}", l.name);
            assert_eq!(count("shape"), 1 + usize::from(l.opening.is_some()));
            assert_eq!(count("fold lines"), l.folds.len(), "{}", l.name);
            seen += parts.iter().filter(of_label).count();
        }
        assert_eq!(seen, parts.len(), "{id}: every object is one of these");
        let known = ["shape", "design", "fold lines"];
        for p in &parts {
            assert!(
                p.words.is_some() || known.contains(&&*p.what),
                "{id}: {p:?}"
            );
        }
    }
}

/// Every step that has something to do plans without an error or a warning.
fn plans(s: &Session, when: &str) {
    let st = s.lock().unwrap();
    let doc = &st.doc().document;
    let mut planned = 0;
    for step in &doc.job.steps {
        if !doc.objects.iter().any(|o| o.step == step.id && o.visible) {
            continue;
        }
        let input = flatcraft_engine::job::JobInput::of_step(&st, step.id).unwrap();
        let job = flatcraft_engine::job::build_input(&input)
            .unwrap_or_else(|e| panic!("{when}, {}: {e}", step.name));
        assert!(!job.plan.toolpaths.is_empty(), "{when}, {}", step.name);
        // What is hidden is named, and that is all there is to say.
        let hidden = |w: &&String| w.ends_with("is hidden and will not be cut.");
        let others: Vec<_> = job.warnings.iter().filter(|w| !hidden(w)).collect();
        assert!(others.is_empty(), "{when}: {others:?}");
        planned += 1;
    }
    assert!(planned > 0, "{when}");
}

/// With the words gone, and with designs and words gone, hidden or deleted,
/// every label is whole and is still cut.
#[test]
fn the_shapes_stay_without_designs_and_words() {
    for (id, labels) in sheets() {
        for (what, designs) in [("words", false), ("designs and words", true)] {
            for delete in [false, true] {
                let when = format!("{id}, no {what}, delete {delete}");
                let (_dir, s) = open(id);
                let shapes = shapes(&s, &labels);
                let gone: Vec<u64> = parts(&s)
                    .iter()
                    .filter(|p| p.words.is_some() || (designs && p.what == "design"))
                    .map(|p| p.id)
                    .collect();
                match delete {
                    true => run(&s, "object.delete", json!({ "ids": gone })),
                    false => run(
                        &s,
                        "object.set_visible",
                        json!({ "ids": gone, "visible": false }),
                    ),
                };
                check_shapes(&s, &shapes, &when);
                plans(&s, &when);
                let blade = BladeLines::of(&s);
                let folds: usize = labels.iter().map(|l| l.label.folds.len()).sum();
                let openings = labels.iter().filter(|l| l.label.opening.is_some());
                let wanted = labels.len() + openings.count();
                let solid = blade.lines.iter().filter(|l| l.name != "Fold lines");
                let solid = solid.filter(|l| l.name != "Design").count();
                assert_eq!(solid, wanted, "{when}: lines the blade cuts");
                let folded = blade.lines.iter().any(|l| l.name == "Fold lines");
                assert_eq!(folded, folds > 0, "{when}");
            }
        }
    }
}

/// A title half as long again stays on its label and clear of its opening,
/// its stripes and the other words beside it.
#[test]
fn a_title_half_as_long_again_stays_inside() {
    let mut tried = 0;
    for (id, labels) in sheets() {
        let (_dir, s) = open(id);
        let room = if id == tape_labels::VINYL { 1.0 } else { PEN };
        for p in parts(&s) {
            let Some(words) = p.words.filter(|_| p.what.starts_with("title")) else {
                continue;
            };
            let label = labels.iter().find(|l| l.label.name == p.label).unwrap();
            let short = rect_of(&s, p.id);
            let more = words.chars().count().div_ceil(2);
            let long: String = words.chars().chain(words.chars().take(more)).collect();
            run(&s, "object.set_text", json!({ "id": p.id, "text": long }));
            let b = rect_of(&s, p.id);
            assert!(b.width().max(b.height()) > 1.4 * short.width().max(short.height()));
            let inside = label.outline().inflate(-1.0, -1.0);
            assert_eq!(inside.union(b), inside, "{id}, {}: {long}", p.label);
            // Every line of the label but its outline and its words.
            let drawn = Drawn::of(&s);
            let b = b.inflate(room, room);
            for other in parts(&s).iter().filter(|o| o.label == p.label) {
                if other.id == p.id {
                    continue;
                }
                let of_it = |l: &&PenLine| drawn.objects[l.object].id.0 == other.id;
                let lines = drawn.lines.iter().chain(&drawn.strokes).filter(of_it);
                for w in lines.flat_map(|l| l.points.windows(2)) {
                    assert!(
                        !crosses(b, w[0], w[1]),
                        "{id}, {}: {long} touches {}",
                        p.label,
                        other.what
                    );
                }
            }
            tried += 1;
        }
    }
    assert_eq!(tried, 18 + 18 + 12, "all titles");
}

/// Whether the line from `a` to `b` has a part inside `r`.
fn crosses(r: Rect, a: kurbo::Point, b: kurbo::Point) -> bool {
    let n = (a.distance(b) / 0.1).ceil().max(1.0) as usize;
    (0..=n).any(|i| r.contains(a.lerp(b, i as f64 / n as f64)))
}

/// Handwriting stays in its room, on its writing line: it touches no
/// stripe, no opening, no edge and no other words. The tail of a g may
/// touch the line below, as on paper.
#[test]
fn handwriting_has_room() {
    for (id, labels) in sheets() {
        let (_dir, s) = open(id);
        let drawn = Drawn::of(&s);
        let touching = drawn.touching_words(Room::MAP);
        assert!(touching.is_empty(), "{id}: {touching:#?}");
        for l in &labels {
            for t in &l.label.texts {
                let Set::Hand(_) = t.set else { continue };
                let parts = parts(&s);
                let b = rect_of(&s, part(&parts, &l.label.name, &t.name.to_lowercase()));
                let (x, y) = t.at;
                let field = l.rect(x - 0.5, y - 1.45 * t.cap, x + t.room, y + 0.85 * t.cap);
                assert_eq!(
                    field.union(b),
                    field,
                    "{id}, {}: {} is {:.1} mm long",
                    l.label.name,
                    t.words,
                    b.width().max(b.height())
                );
            }
        }
    }
}

/// Lines beside each other are as far apart as the stripes, so a pen of
/// 0.6 mm does not fill the gaps.
#[test]
fn the_pen_lines_keep_apart() {
    for (id, _) in sheets() {
        if id == tape_labels::VINYL {
            continue;
        }
        let (_dir, s) = open(id);
        let (d, place) = Drawn::of(&s).closest_run(5.0, &[]);
        println!("{id}: {d:.3} mm, {place}");
        assert!(d >= 0.745, "{id}: {d:.3} mm, {place}");
    }
}

/// The labels lie 2.9 mm or more apart, those of one sheet of paper.
#[test]
fn the_labels_lie_apart() {
    for (id, labels) in sheets() {
        for (i, a) in labels.iter().enumerate() {
            for b in &labels[..i] {
                let (p, q) = (a.outline().inflate(2.9, 2.9), b.outline());
                let apart = p.intersect(q).is_zero_area();
                assert!(apart, "{id}: {} and {}", a.label.name, b.label.name);
            }
        }
    }
}

/// The paper version fits on A4 that lies on its side: the labels on a sheet
/// at 0,0 of the grid, the cards on one in the lower left corner of it.
#[test]
fn the_tape_labels_fit_on_two_sheets_of_a4() {
    let (_dir, s) = open(tape_labels::PAPER);
    let drawn = Drawn::of(&s);
    let steps = s.lock().unwrap().doc().document.job.steps.clone();
    for (sheet, top) in [(0, 0.0), (1, 304.8 - 210.0)] {
        let paper = Rect::new(0.0, top, 297.0, top + 210.0).inflate(-3.0, -3.0);
        for l in drawn.lines.iter().chain(&drawn.strokes) {
            let o = &drawn.objects[l.object];
            if steps.iter().position(|x| x.id == o.step).unwrap() / 3 != sheet {
                continue;
            }
            for p in &l.points {
                assert!(paper.contains(*p), "{} at {p:?}", o.name);
            }
        }
    }
}

/// The pens come before the blade on each sheet, and the mat stays in the
/// plotter until the sheet is done.
#[test]
fn pens_first_and_the_blade_last() {
    for (id, sheets) in [(tape_labels::PAPER, 2), (disk_labels::ID, 1)] {
        let (_dir, s) = open(id);
        let doc = s.lock().unwrap().doc().document.clone();
        use flatcraft_core::document::Tool::{Blade, Pen};
        let steps = &doc.job.steps;
        assert_eq!(steps.len(), 3 * sheets, "{id}");
        for (i, sheet) in steps.chunks(3).enumerate() {
            let last = i + 1 == sheets;
            let tools: Vec<_> = sheet.iter().map(|s| s.tool).collect();
            assert_eq!(tools, [Pen, Pen, Blade], "{id}");
            let stays: Vec<_> = sheet.iter().map(|s| s.mat_stays_loaded).collect();
            assert_eq!(stays, [true, true, last], "{id}");
            assert!(sheet.iter().all(|s| s.material_id == sheet[0].material_id));
        }
        for p in parts(&s) {
            let step = steps.iter().find(|x| x.id.0 == p.step).unwrap();
            let cut = ["shape", "fold lines"].contains(&&*p.what);
            assert_eq!(step.tool == Blade, cut, "{id}: {p:?}");
        }
    }
}

/// Paper: the notes say to remove the steps of the pens with what is in
/// them. What is left are the shapes, and they are cut.
#[test]
fn without_the_pen_steps_only_the_shapes_are_left() {
    for (id, labels) in sheets() {
        let (_dir, s) = open(id);
        let doc = s.lock().unwrap().doc().document.clone();
        let steps = doc.job.steps.iter();
        let pens: Vec<_> = steps
            .filter(|x| x.tool == flatcraft_core::document::Tool::Pen)
            .map(|x| x.id.0)
            .collect();
        if pens.is_empty() {
            continue;
        }
        let shapes = shapes(&s, &labels);
        for step in pens {
            run(
                &s,
                "steps.remove",
                json!({ "id": step, "objects": "delete" }),
            );
        }
        let left: Vec<_> = parts(&s).into_iter().map(|p| p.what).collect();
        assert!(left.iter().all(|w| w == "shape" || w == "fold lines"));
        check_shapes(&s, &shapes, id);
        plans(&s, id);
    }
}
