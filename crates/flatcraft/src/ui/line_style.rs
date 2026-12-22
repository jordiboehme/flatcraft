//! Line styles in the window: how the lines of the selected objects, or of
//! the lines picked inside one object, are cut. The inspector's Line style
//! row with its lengths and the context menu's Line style and Move lines
//! to step submenus share the words, the reasons and the commands here.
//!
//! - Outside an object the choice sets the style of whole objects
//!   (`object.set_line_style`); bridges and test patterns are passed by.
//! - Inside an object with lines picked it sets those lines only
//!   (`shape.set_line_style`); "Use the object's style" takes them back.
//!
//! Every change is one command, so one step to undo.

use flatcraft_core::document::CutMode;
use flatcraft_core::line_style::LineStyle;
use flatcraft_core::shapes::ShapeRef;
use serde_json::{Value, json};

use super::Action;
use super::prepare::{ObjView, Snapshot};

/// The row of the inspector and the submenu of the context menu.
pub const ROW: &str = "Line style";
pub const ROW_CARD: &str = "How the lines are cut. Inside an object it sets the picked lines only; the others keep the object's style.";

/// The card of the context menu's submenu.
pub const MENU_CARD: &str = "Pick how the lines are cut.";

/// What the row shows when the lines differ.
pub const MIXED: &str = "Mixed";

/// The sixth choice, inside an object with picked lines that have a style
/// of their own.
pub const OBJECT_STYLE: &str = "Use the object's style";
pub const OBJECT_STYLE_CARD: &str = "The picked lines follow the object's line style again.";

/// The cards of the five styles.
pub const CUT_CARD: &str = "The whole line, without gaps. The usual.";
pub const FOLD_CARD: &str = "Short cuts with long gaps, so the paper bends right there. The ends keep material, so nothing tears off. For cards and boxes.";
pub const TEAR_OFF_CARD: &str = "Long cuts with short gaps: a line that tears off clean. Every corner gets a cut through it. For tickets and coupons.";
pub const DASHED_CARD: &str = "Dashes as drawn: the pattern runs along the line, round the corners. For looks, or what the file said.";
pub const NONE_CARD: &str = "Not cut in this step. It stays on the canvas, faint and dotted, so you know it is there. Move lines to step cuts it in another one.";

/// Why the row waits inside an object whose line mode makes new outlines.
pub const PER_LINE_UNUSED: &str = "Per-line styles work with Object outlines and All lines.";

/// The rows of the lengths, in the Lines section's Advanced part.
pub const CUT_LENGTH: &str = "Cut length";
pub const CUT_LENGTH_CARD: &str = "How long each cut is, in mm. FlatCraft fits the cuts to each line so the ends come out even. A cut shorter than the blade can make cleanly (1 mm for the usual blade) is made that long.";
pub const GAP_LENGTH: &str = "Gap length";
pub const GAP_LENGTH_CARD: &str = "How much material stays between two cuts, in mm. Longer gaps hold better, shorter ones fold or tear easier.";
pub const DASH_PATTERN: &str = "Dash pattern";
pub const DASH_PATTERN_CARD: &str =
    "Dash, gap, dash, gap, in mm. It runs along the line as it is, round the corners.";

/// Why the length rows wait.
pub const NO_LENGTHS: &str = "Solid and None have no lengths.";
pub const OTHER_LENGTHS: &str = "Fold and Tear-off have a cut and a gap; Dashed has a pattern.";
pub const MIXED_LENGTHS: &str =
    "These lines have different line styles. Pick one style first, then set its lengths.";

/// The submenu of the context menu inside an object with lines picked.
pub const MOVE_LINES: &str = "Move lines to step";
pub const MOVE_LINES_CARD: &str = "Sends the picked lines to another step, say for a light force or a pen, and sets them to None here. Moving them back turns them on again. One step to undo.";
/// Its row that makes a new step.
pub const NEW_STEP: &str = "New step...";
pub const NEW_STEP_CARD: &str = "A new step after this one with the same tool and material, and the lines in it. Then set its force.";
/// The card of a step row of Move lines to step.
pub const MOVE_TO_CARD: &str = "Sends the picked lines to this step: they are cut there, in its turn, with its tool and settings, and set to None here. One step to undo.";

/// The title of the hover card over a None line on the canvas.
pub const NONE_LINE_TITLE: &str = "Line style: None";
/// What that card says of a None line no step cuts.
pub const CUT_NOWHERE: &str = "Not cut in any step. Pick a line style to cut it.";

/// The title of the hover card over a fold, tear-off or dashed line too
/// short for one dash (drawn dotted, as it is not cut).
pub const TOO_SHORT_TITLE: &str = "Too short for one dash";
/// What that card says.
pub const TOO_SHORT_CARD: &str = "This line is shorter than one dash, so it is not cut. Make it longer, pick shorter dashes, or set it to Solid.";

/// What that card says of a None line that a step cuts: `n` is the
/// step's place in the cut order, `name` its name.
pub fn cut_in_step(n: usize, name: &str) -> String {
    format!("Cut in step {n} ({name})")
}

/// A choice of the row and of the submenu.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Choice {
    Cut,
    Fold,
    TearOff,
    Dashed,
    None,
    /// The picked lines lose their own style.
    Object,
}

/// The five styles, in the order the row and the menu list them.
pub const STYLES: [Choice; 5] = [
    Choice::Cut,
    Choice::Fold,
    Choice::TearOff,
    Choice::Dashed,
    Choice::None,
];

impl Choice {
    /// The choice of `style`.
    pub fn of(style: &LineStyle) -> Self {
        match style {
            LineStyle::Cut => Self::Cut,
            LineStyle::Fold { .. } => Self::Fold,
            LineStyle::TearOff { .. } => Self::TearOff,
            LineStyle::Dashed { .. } => Self::Dashed,
            LineStyle::None => Self::None,
        }
    }

    /// Its name, as the row and the menu show it.
    pub fn name(self) -> &'static str {
        match self {
            Self::Cut => "Solid",
            Self::Fold => "Fold",
            Self::TearOff => "Tear-off",
            Self::Dashed => "Dashed",
            Self::None => "None",
            Self::Object => OBJECT_STYLE,
        }
    }

    /// Its hover card.
    pub fn card(self) -> &'static str {
        match self {
            Self::Cut => CUT_CARD,
            Self::Fold => FOLD_CARD,
            Self::TearOff => TEAR_OFF_CARD,
            Self::Dashed => DASHED_CARD,
            Self::None => NONE_CARD,
            Self::Object => OBJECT_STYLE_CARD,
        }
    }

    /// Its key in the commands.
    pub fn key(self) -> &'static str {
        match self {
            Self::Cut => "cut",
            Self::Fold => "fold",
            Self::TearOff => "tear_off",
            Self::Dashed => "dashed",
            Self::None => "none",
            Self::Object => "object",
        }
    }
}

/// What a line style change works on.
#[derive(Debug, Clone, PartialEq)]
pub enum Target {
    /// Whole objects (bridges and test patterns among them are passed by).
    Objects(Vec<u64>),
    /// Lines picked inside object `id`.
    Lines { id: u64, refs: Vec<ShapeRef> },
}

/// What a change works on: the lines picked inside an object, else the
/// objects `ids`.
pub fn target(snap: &Snapshot, ids: &[u64]) -> Target {
    match super::inside::picks(snap) {
        Some((v, refs)) => Target::Lines {
            id: v.id,
            refs: refs.to_vec(),
        },
        None => Target::Objects(ids.to_vec()),
    }
}

/// The objects of `ids` whose style counts: not bridges or test patterns
/// (the engine passes them by), or all of them when there are only such.
fn styled<'a>(snap: &'a Snapshot, ids: &[u64]) -> Vec<&'a ObjView> {
    let objs: Vec<&ObjView> = ids.iter().filter_map(|id| snap.object(*id)).collect();
    let own: Vec<&ObjView> = objs
        .iter()
        .copied()
        .filter(|o| !o.is_bridge() && !o.is_pattern())
        .collect();
    if own.is_empty() { objs } else { own }
}

/// The style of base ring `ring` of `o`: its own, else the object's.
pub fn ring_style(o: &ObjView, ring: usize) -> LineStyle {
    o.line_styles
        .as_ref()
        .and_then(|rs| {
            rs.per_path
                .iter()
                .flatten()
                .find(|(r, _)| *r == ring)
                .map(|(_, s)| s.clone())
        })
        .unwrap_or_else(|| o.line_style.clone())
}

/// `style` of `o` in mm on the mat: a dash pattern is kept in the
/// object's own units.
fn on_mat(o: &ObjView, style: &LineStyle) -> LineStyle {
    use flatcraft_engine::line_styles::{pattern_scale, scaled};
    scaled(style, pattern_scale(&o.transform))
}

/// The styles the target has now, in mm on the mat: one per object, or
/// one per picked line.
pub fn styles(snap: &Snapshot, target: &Target) -> Vec<LineStyle> {
    match target {
        Target::Objects(ids) => styled(snap, ids)
            .into_iter()
            .map(|o| on_mat(o, &o.line_style))
            .collect(),
        Target::Lines { id, refs } => {
            let (Some(o), Some(v)) = (snap.object(*id), snap.inside.as_ref()) else {
                return Vec::new();
            };
            refs.iter()
                .filter_map(|r| v.view.index.ring_of(*r))
                .map(|ring| on_mat(o, &ring_style(o, ring)))
                .collect()
        }
    }
}

/// The choice all of `styles` share; `None` when they differ.
pub fn common(styles: &[LineStyle]) -> Option<Choice> {
    let first = Choice::of(styles.first()?);
    styles
        .iter()
        .all(|s| Choice::of(s) == first)
        .then_some(first)
}

/// Whether a picked line has a style of its own: the engine keeps none
/// equal to the object's, so one that differs is one.
pub fn has_own(snap: &Snapshot, target: &Target) -> bool {
    let Target::Lines { id, .. } = target else {
        return false;
    };
    let Some(o) = snap.object(*id) else {
        return false;
    };
    let object = on_mat(o, &o.line_style);
    styles(snap, target).iter().any(|s| *s != object)
}

/// The choices of the row and of the submenu for `target`: the five, and
/// "Use the object's style" for picked lines with a style of their own.
pub fn choices(snap: &Snapshot, target: &Target) -> Vec<Choice> {
    let mut out = STYLES.to_vec();
    if has_own(snap, target) {
        out.push(Choice::Object);
    }
    out
}

/// Why a line style cannot be set on `target` now; `None` when it can.
/// Only bridges, or only test patterns: their reason. Lines inside an
/// object in Merged or Visible outline: those modes use the object's own
/// style only.
pub fn why(snap: &Snapshot, target: &Target) -> Option<&'static str> {
    match target {
        Target::Lines { id, .. } => snap
            .object(*id)
            .filter(|o| matches!(o.cut.mode, CutMode::MergedOutline | CutMode::VisibleOutline))
            .map(|_| PER_LINE_UNUSED),
        Target::Objects(ids) => {
            let objs: Vec<&ObjView> = ids.iter().filter_map(|id| snap.object(*id)).collect();
            if objs.is_empty() || objs.iter().any(|o| !o.is_bridge() && !o.is_pattern()) {
                None
            } else if objs.iter().all(|o| o.is_bridge()) {
                Some(flatcraft_engine::commands::bridge::NO_CUT)
            } else {
                Some(flatcraft_engine::commands::line_styles::PATTERN_STYLE)
            }
        }
    }
}

/// The command that gives `target` the style `choice` with the lengths
/// `lengths` (`{cut_mm: 2}` and so on, mm on the mat). A line that has
/// the style already keeps the lengths left out; another takes the
/// style's presets for them.
pub fn action(snap: &Snapshot, target: &Target, choice: Choice, lengths: Value) -> Action {
    let mut params = if lengths.is_object() {
        lengths
    } else {
        json!({})
    };
    params["style"] = json!(choice.key());
    match target {
        Target::Objects(ids) => {
            params["ids"] = json!(ids);
            Action::run(snap.doc_id, "object.set_line_style", params)
        }
        Target::Lines { id, refs } => Action::run(
            snap.doc_id,
            "shape.set_line_style",
            super::inside::shape_params(*id, refs, params),
        ),
    }
}

/// The command a pick of `choice` sends for `target`: lines that have the
/// style already keep their lengths, the others take the presets.
pub fn pick_action(snap: &Snapshot, target: &Target, choice: Choice) -> Action {
    action(snap, target, choice, json!({}))
}

/// "3, 2": a dash pattern in mm on the mat.
pub fn pattern_text(pattern_mm: &[f64]) -> String {
    pattern_mm
        .iter()
        .map(|v| super::tools::trim_number((v * 1000.0).round() / 1000.0))
        .collect::<Vec<_>>()
        .join(", ")
}

/// Reads a typed dash pattern ("3, 2", "3 2" or "3; 2") in mm on the mat;
/// `None` when a part is not a number.
pub fn read_pattern(text: &str) -> Option<Vec<f64>> {
    text.split([',', ';', ' '])
        .filter(|p| !p.trim().is_empty())
        .map(|p| p.trim().parse::<f64>().ok())
        .collect()
}
