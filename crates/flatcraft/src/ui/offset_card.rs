//! The rows of the Offset card. The command has one set of parameters,
//! but a border around a shape and a thickness for a line are two wishes:
//! with only lines selected the card asks for the Thickness (twice the
//! distance), and what does not apply is dimmed and says why.
//!
//! The card keeps the values of lines under [`LINES`], apart from those
//! of shapes, so a sticker border does not change the next handwriting.
//! [`sync`] fills the command's parameters in from them.

use egui::Ui;
use flatcraft_core::document::{Object, ObjectId};
use flatcraft_core::offset::DISTANCE_MM;
use flatcraft_engine::commands::meta::Unit;
use flatcraft_engine::offset::{has_lines, only_lines};
use serde_json::Value;

use super::arrange::PanelKind;
use super::inspector::tool_card::{self, CardState, FieldKind, FieldSpec, Values};
use super::offset_preview;
use super::prepare::{ObjView, Snapshot};
use super::tools;

/// The command the card runs.
pub const COMMAND: &str = "object.offset";
/// The owner of the values the card keeps for lines.
pub const LINES: &str = "object.offset.lines";
/// The thickness, in mm: twice the distance.
pub const THICKNESS: &str = "thickness_mm";
/// The label of the thickness.
pub const THICKNESS_LABEL: &str = "Thickness";
/// The thickness a line gets first: handwriting of 8 mm keeps most loops
/// open.
const START_THICKNESS_MM: f64 = 1.5;

/// Why Side is dimmed for lines.
pub const NO_SIDE_FOR_LINES: &str = "Lines have no inside, so there is no side to pick.";
/// Why Ends is dimmed for filled shapes.
pub const NO_ENDS_FOR_SHAPES: &str = "Closed shapes have no ends. Select a line to use this.";
/// The dimmed lines under the card's title for lines. At most two lines
/// long: "Working it out..." takes its place, and OK must not jump.
pub const LINES_DESCRIPTION: &str = "Makes the line a shape with a thickness, so you can cut it.";
/// The card of Cut the original too for lines.
pub const CUT_THE_LINE_CARD: &str = "Off: only the thick shape is cut. On: the line is cut too, right through the middle of it. Only useful when a pen draws the line.";

/// The card of Cut the original too for lines beside shapes.
pub const CUT_THE_LINES_CARD: &str = "Off: only the outline is cut, and the originals show greyed out as a guide. On: the originals are cut too, and that cuts the lines right through the middle of their thick shape. Only useful when a pen draws them.";
/// The card of Fill holes for lines.
pub const FILL_LOOPS_CARD: &str = "Off: loops stay open, like the middle of an o. On: loops are filled, so only the outer edge is cut.";

/// What an outline goes around.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Around {
    /// Shapes only, filled or closed contours: a border, without ends.
    #[default]
    Shapes,
    /// Nothing filled and at least one open line: they get a thickness.
    Lines,
    /// Both: a border whose lines have ends.
    Both,
}

impl Around {
    /// What an outline of `sources` goes around. It reads the geometry, so
    /// it is asked once and kept, not every frame.
    pub fn of(sources: &[&ObjView]) -> Self {
        let objects: Vec<Object> = sources
            .iter()
            .filter(|o| o.bridge.is_none())
            .map(|o| object_of(o))
            .collect();
        let objects: Vec<&Object> = objects.iter().collect();
        if only_lines(&objects) {
            Around::Lines
        } else if has_lines(&objects) {
            Around::Both
        } else {
            Around::Shapes
        }
    }

    pub fn no_side(self) -> Option<&'static str> {
        (self == Around::Lines).then_some(NO_SIDE_FOR_LINES)
    }

    pub fn no_ends(self) -> Option<&'static str> {
        (self == Around::Shapes).then_some(NO_ENDS_FOR_SHAPES)
    }

    /// The card of Cut the original too when a line is among the
    /// originals: a blade would go through the middle of it.
    pub fn cut_card(self) -> Option<&'static str> {
        match self {
            Around::Shapes => None,
            Around::Lines => Some(CUT_THE_LINE_CARD),
            Around::Both => Some(CUT_THE_LINES_CARD),
        }
    }

    /// The card of Fill holes for lines: it speaks of their loops.
    pub fn fill_card(self) -> Option<&'static str> {
        (self == Around::Lines).then_some(FILL_LOOPS_CARD)
    }
}

/// The object of `o` as far as an outline and the place of handwriting
/// read it. Its geometry is shared.
pub fn object_of(o: &ObjView) -> Object {
    let mut x = Object::shape_only(o.geometry.clone(), o.local_bounds, o.transform, o.cut);
    x.id = ObjectId(o.id);
    x.handwriting = o.handwriting.clone();
    x.line_style = o.line_style.clone();
    x
}

/// The field of the thickness.
pub fn thickness_spec() -> FieldSpec {
    FieldSpec {
        owner: LINES,
        key: THICKNESS,
        label: THICKNESS_LABEL,
        unit: Unit::Mm,
        kind: FieldKind::Number {
            min: Some(2.0 * DISTANCE_MM.start()),
            max: Some(2.0 * DISTANCE_MM.end()),
        },
        card: tools::field_card(LINES, THICKNESS),
    }
}

/// Settles what the card opened for `snap`'s selection asks, and the
/// values that never come from the last time.
pub fn open(card: &mut CardState, snap: &Snapshot) {
    let sources: Vec<&ObjView> = snap
        .units()
        .into_iter()
        .flat_map(|u| offset_preview::sources_of_unit(snap, u))
        .filter_map(|id| snap.object(id))
        .collect();
    card.around = Around::of(&sources);
    let start = |card: &mut CardState, owner: &str, path: &str, v: Value| {
        if card.get(owner, path).is_none() {
            card.set(owner, path, v);
        }
    };
    start(card, COMMAND, "ends", "round".into());
    start(card, COMMAND, "fill_holes", true.into());
    start(card, LINES, THICKNESS, START_THICKNESS_MM.into());
    start(card, LINES, "ends", "round".into());
    start(card, LINES, "corners", "round".into());
    start(card, LINES, "one_outline", false.into());
    if card.around == Around::Lines {
        card.set(COMMAND, "fill_holes", false);
    }
    if card.around != Around::Shapes {
        // No line is cut because of the last sticker.
        card.set(COMMAND, "cut_original", false);
    }
}

/// Fills the command's parameters in from the values of lines.
pub fn sync(card: &mut CardState, _: &Snapshot) {
    if card.around != Around::Lines {
        return;
    }
    if let Some(t) = card.f64(LINES, THICKNESS) {
        card.set(COMMAND, "distance_mm", t / 2.0);
    }
    card.set(COMMAND, "side", "outside");
    for path in ["ends", "corners", "one_outline"] {
        if let Some(v) = card.get(LINES, path).cloned() {
            card.set(COMMAND, path, v);
        }
    }
}

/// Leaves out of `params` what does not apply: filled shapes have no
/// ends, so their outline is made without the setting.
pub fn trim(around: Around, params: &mut Value) {
    if around == Around::Shapes
        && let Some(p) = params.as_object_mut()
    {
        p.remove("ends");
    }
}

/// The values the next card starts with: for lines only their own. With a
/// line among shapes the switch of the shapes stays as it was.
pub fn remembered(kind: PanelKind, card: &CardState, mut values: Values) -> Values {
    if kind == PanelKind::Offset {
        match card.around {
            Around::Shapes => {}
            Around::Lines => values.retain(|k, _| k.split(' ').next() == Some(LINES)),
            Around::Both => {
                values.remove(&tool_card::key(COMMAND, "cut_original"));
            }
        }
    }
    values
}

/// The field of `path`, kept for lines under their own owner.
fn field(card: &CardState, path: &str) -> Option<FieldSpec> {
    let mut s = tool_card::spec(COMMAND, path)?;
    let own = ["ends", "corners", "one_outline"].contains(&path);
    if own && card.around == Around::Lines {
        s.owner = LINES;
    }
    Some(s)
}

/// Every row down to Fill holes. What does not apply comes last, so the
/// rows that count are together.
pub fn draw_rows(ui: &mut Ui, card: &mut CardState, _: &Snapshot) {
    let around = card.around;
    let order = if around == Around::Lines {
        tool_card::field_row(ui, &thickness_spec(), card, None);
        ["ends", "corners", "fill_holes", "side"].as_slice()
    } else {
        ["distance_mm", "side", "corners", "fill_holes", "ends"].as_slice()
    };
    for path in order {
        let why = match *path {
            "side" => around.no_side(),
            "ends" => around.no_ends(),
            _ => None,
        };
        if let Some(mut s) = field(card, path) {
            if *path == "fill_holes" {
                s.card = around.fill_card().or(s.card);
            }
            tool_card::field_row(ui, &s, card, why);
        }
    }
}

/// "One outline around all": the switch, dimmed for one object (or one
/// whole group), which gets one outline anyway.
pub fn draw_one_outline(ui: &mut Ui, card: &mut CardState, snap: &Snapshot) {
    let why = (snap.units().len() < 2)
        .then_some("Only one object is selected, so it gets one outline anyway.");
    if let Some(s) = field(card, "one_outline") {
        tool_card::field_row(ui, &s, card, why);
    }
}

/// "Cut the original too": with a line its card warns that the blade would
/// go through the middle.
pub fn draw_cut_original(ui: &mut Ui, card: &mut CardState, _: &Snapshot) {
    if let Some(mut s) = field(card, "cut_original") {
        s.card = card.around.cut_card().or(s.card);
        tool_card::field_row(ui, &s, card, None);
    }
}
