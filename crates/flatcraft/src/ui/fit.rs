//! "Fit": whether objects are packed by the boxes around them or by their real
//! shapes. The one row for it, in the card of Arrange once and in the section
//! of an Arrange group.

use egui::{Response, Ui};
use flatcraft_core::auto_arrange::Fit;

use super::inspector::blocks;
use super::settings_window::segments_with;
use super::theme::Tokens;

/// The hover card of By boxes.
pub const BOXES_CARD: &str =
    "Every object counts as a box around it. Quick, and easy to cut apart with scissors.";

/// The hover card of By shape.
pub const SHAPES_CARD: &str = "Goes by the outlines, so odd shapes move closer together and less material is wasted.\nWeeding takes more patience, because the waste comes off in tangled pieces. With squares and labels nothing is saved.";

/// Why it is dimmed when only test patterns are packed.
pub const PATTERN_ONLY: &str =
    "A test pattern always counts as a box. Select other objects to go by their shape.";

/// The row labelled `label`, with the hover card `card`: both ways next to each
/// other, `now` marked. Dimmed with `why`. The other way when it was picked.
pub fn row(ui: &mut Ui, (label, card): (&str, &str), now: Fit, why: Option<&str>) -> Option<Fit> {
    let mut picked = now;
    blocks::row_dimmed(ui, label, card, why, None, |ui| -> Response {
        let t = Tokens::of(ui.visuals());
        let of = |fit: Fit, card| (fit, fit.label(), card, why);
        let options = [of(Fit::Boxes, BOXES_CARD), of(Fit::Shapes, SHAPES_CARD)];
        segments_with(ui, &t, label, &mut picked, &options).0
    });
    (picked != now && why.is_none()).then_some(picked)
}
