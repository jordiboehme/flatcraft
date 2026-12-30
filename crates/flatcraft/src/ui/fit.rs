//! "Fit": whether objects are packed by the boxes around them or by their real
//! shapes. The one row for it, in the card of Arrange once and in the section
//! of an Arrange group, and what both say about the result.

use egui::{Response, Ui};
use flatcraft_core::auto_arrange::{Fit, WhyBoxes};
use flatcraft_engine::by_shape::Saved;
use flatcraft_engine::unlocked::ArrangePreview;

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

/// What the card says about a result: what it saves, or why it is by boxes.
pub fn said(shown: &ArrangePreview) -> Option<String> {
    match (shown.saved(), shown.why_boxes()) {
        (Some(saved), _) => Some(saving(&saved)),
        (None, Some(why)) => Some(why_boxes(why).to_string()),
        (None, None) => None,
    }
}

/// What by shape saves, in a short sentence.
pub fn saving(saved: &Saved) -> String {
    match (saved.more, saved.percent()) {
        (1, _) => "1 more fits than by boxes.".into(),
        (0, 0) => "By shape saves almost nothing here.".into(),
        (0, percent) => format!("{percent} % shorter than by boxes."),
        (more, _) => format!("{more} more fit than by boxes."),
    }
}

/// Why it is by boxes although by shape was picked, in a short sentence.
pub fn why_boxes(why: WhyBoxes) -> &'static str {
    match why {
        WhyBoxes::NotBetter => "By shape saves nothing here.",
        WhyBoxes::TooMuchWork => "Too many shapes to do this by shape. Arranged by boxes.",
        WhyBoxes::Stopped => "By shape was stopped. Arranged by boxes.",
        WhyBoxes::AsOne => {
            "Mirror is set to Whole layout, so next to earlier cuts this goes by boxes."
        }
        WhyBoxes::NearEarlierCuts => {
            "By shape comes too near to an earlier cut. Arranged by boxes."
        }
        WhyBoxes::WeedingNearEarlierCuts => {
            "By shape the weeding lines come too near to an earlier cut. Arranged by boxes."
        }
    }
}
