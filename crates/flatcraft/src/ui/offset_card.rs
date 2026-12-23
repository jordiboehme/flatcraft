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
pub const NO_ENDS_FOR_SHAPES: &str = "Filled shapes have no ends. Select a line to use this.";
/// The dimmed lines under the card's title for lines.
pub const LINES_DESCRIPTION: &str =
    "Makes the line a shape with a thickness. The line itself is not cut.";
/// The card of Cut the original too for lines.
pub const CUT_THE_LINE_CARD: &str = "Off: only the thick shape is cut. On: the line is cut too, right through the middle of it. Only useful when a pen draws the line.";

/// What an outline goes around.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Around {
    /// Filled shapes only: a border, without ends.
    #[default]
    Shapes,
    /// Lines only: they get a thickness.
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
}

/// The object of `o` as far as an outline reads it. Its geometry is
/// shared.
pub fn object_of(o: &ObjView) -> Object {
    let mut x = Object::shape_only(o.geometry.clone(), o.local_bounds, o.transform, o.cut);
    x.id = ObjectId(o.id);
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
    start(card, LINES, THICKNESS, START_THICKNESS_MM.into());
    start(card, LINES, "ends", "round".into());
    start(card, LINES, "corners", "round".into());
    start(card, LINES, "one_outline", false.into());
    if card.around == Around::Lines {
        // Loops open and the line not cut, whatever was used last.
        card.set(COMMAND, "fill_holes", false);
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

/// The values the next card starts with: for lines only their own.
pub fn remembered(kind: PanelKind, card: &CardState, mut values: Values) -> Values {
    if kind == PanelKind::Offset && card.around == Around::Lines {
        values.retain(|k, _| k.split(' ').next() == Some(LINES));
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
        if let Some(s) = field(card, path) {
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

/// "Cut the original too": for lines its card warns that the blade would
/// go through the middle.
pub fn draw_cut_original(ui: &mut Ui, card: &mut CardState, _: &Snapshot) {
    if let Some(mut s) = field(card, "cut_original") {
        if card.around == Around::Lines {
            s.card = Some(CUT_THE_LINE_CARD);
        }
        tool_card::field_row(ui, &s, card, None);
    }
}
