//! The shape tools: Line, Rectangle, Ellipse, Polygon, Star and Heart.
//! The Shapes split button starts the one used last; its chevron lists
//! all six. The last one is kept in the preferences (`tool_cards`, under
//! [`LAST_KEY`]), so the button shows it again after a restart.

use std::collections::BTreeMap;

use flatcraft_core::basic_shape::BasicKind;
use serde_json::json;

use super::Action;
use super::icons::Icon;
use super::inspector::tool_card::Values;
use super::prepare::{PrepareState, Snapshot};

/// The key of the last used shape in `Preferences::tool_cards`.
pub const LAST_KEY: &str = "shapes last";

/// The hover card of the Shapes button.
pub const SHAPES_CARD: &str = "Draw a shape: a line, rectangle, ellipse, polygon, star or heart. The button starts the one you used last, the arrow shows all six. Shapes stay editable: change their size, corners or points any time.";

/// The hover card of the chevron of the Shapes button.
pub const SHAPES_MENU_CARD: &str = "All six shapes, with their keys. Pick one to draw it.";

pub const LINE_CARD: &str = "Draw a straight line, cut once along its length. Shift keeps it in 45 degree steps. Handy for a fold or a score line.";
pub const RECTANGLE_CARD: &str = "Draw a rectangle. Shift makes a square, Alt draws it from the centre. Corner radius rounds it off.";
pub const ELLIPSE_CARD: &str =
    "Draw an ellipse. Shift makes a circle, Alt draws it from the centre.";
pub const POLYGON_CARD: &str = "Draw a polygon with 3 to 12 sides: a triangle, a hexagon, a stop sign. Shift keeps it regular.";
pub const STAR_CARD: &str = "Draw a star with 3 to 20 points. Depth sets how far the points reach in. Shift keeps it regular. Twinkle, twinkle.";
pub const HEART_CARD: &str =
    "Draw a heart. Shift keeps it in a square box. Made with love, cut with a blade.";

/// The icon of a shape kind.
pub const fn icon(kind: BasicKind) -> Icon {
    match kind {
        BasicKind::Line => Icon::Line,
        BasicKind::Rectangle => Icon::Rectangle,
        BasicKind::Ellipse => Icon::Ellipse,
        BasicKind::Polygon => Icon::Polygon,
        BasicKind::Star => Icon::Star,
        BasicKind::Heart => Icon::Heart,
    }
}

/// The accessible name of the main part of the Shapes split button, which
/// shows the shape `last`: "Shapes: Rectangle".
pub fn main_name(last: BasicKind) -> String {
    format!("Shapes: {}", last.name())
}

/// A shape being drawn with a shape tool.
#[derive(Debug, Clone, PartialEq)]
pub struct Drawing {
    /// The document it is drawn in.
    pub doc_id: u64,
    /// The kind of shape the tool draws.
    pub kind: BasicKind,
}

/// The shape used last, as the preferences keep it (JSON text, as every
/// card value); a rectangle when there is none.
pub fn last_kind(cards: &BTreeMap<String, String>) -> BasicKind {
    cards
        .get(LAST_KEY)
        .and_then(|v| serde_json::from_str(v).ok())
        .unwrap_or(BasicKind::Rectangle)
}

/// Starts the tool of `kind` and remembers it as the last used shape. The
/// Text tool, the Bridge tool, a waiting frame tool and the keep picker
/// end, so only one tool owns the pointer.
pub fn start(st: &mut PrepareState, snap: &Snapshot, kind: BasicKind, actions: &mut Vec<Action>) {
    super::text_edit::end_tool(st);
    super::bridge_tool::end(st);
    st.frame_tool = None;
    st.keep_pick = None;
    st.shape_tool = Some(Drawing {
        doc_id: snap.doc_id,
        kind,
    });
    if kind != snap.shapes_last {
        let mut v = Values::new();
        v.insert(LAST_KEY.to_string(), json!(kind.key()));
        actions.push(Action::RememberCards(v));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_last_kind_falls_back_to_the_rectangle() {
        let mut cards = BTreeMap::new();
        assert_eq!(last_kind(&cards), BasicKind::Rectangle);
        cards.insert(LAST_KEY.to_string(), "\"star\"".to_string());
        assert_eq!(last_kind(&cards), BasicKind::Star);
        for broken in ["star", "\"warp drive\"", "42", ""] {
            cards.insert(LAST_KEY.to_string(), broken.to_string());
            assert_eq!(last_kind(&cards), BasicKind::Rectangle, "{broken}");
        }
    }
}
