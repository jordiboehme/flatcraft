//! The Text tool and typing on the canvas: the tool's cards and hint, how
//! it starts and ends, and what its click on the mat does.

use egui::Pos2;

use super::prepare::PrepareState;
use super::theme::Tokens;

/// The hover card of the Text button.
pub const TEXT_CARD: &str = "Click on the mat and type, in any font on this computer. The words stay editable until you convert them to paths. Cut them out or draw them with a pen.";

/// The one line the canvas shows while the Text tool is on.
pub const TEXT_HINT: &str =
    "Click where the text starts, or click a text to change it. Esc goes back to selecting.";

/// The hover card of the Test pattern button.
pub const TEST_PATTERN_CARD: &str = "Adds the quick-check test pattern to this project, at the first free spot on the mat. Cut it before a real job to check the blade, the force and the size.";

/// The hover card of the Create group.
pub const CREATE_CARD: &str = "Make new things on the mat: text in your own fonts and the test sheet. More shapes join later.";

/// Shown while the fonts of this computer are still loading.
pub const LOOKING: &str = "Looking for your fonts...";

/// Starts the Text tool: the next click on the mat places a text. A
/// waiting frame tool or keep picker ends, so only one tool owns the
/// pointer.
pub fn start_tool(st: &mut PrepareState) {
    st.frame_tool = None;
    st.keep_pick = None;
    st.text_tool = true;
}

/// Leaves the Text tool: the canvas goes back to selecting.
pub fn end_tool(st: &mut PrepareState) {
    st.text_tool = false;
}

/// The pointer while the Text tool is on: the text cursor over the
/// canvas, and a click
/// on the mat, or a drag where it starts, is where the text goes; the
/// tool ends there. Nothing else on the canvas takes the pointer
/// meanwhile.
pub fn tool_pointer(ui: &egui::Ui, resp: &egui::Response, st: &mut PrepareState) {
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Text);
    }
    let at: Option<Pos2> = if resp.drag_started_by(egui::PointerButton::Primary) {
        ui.input(|i| i.pointer.press_origin())
            .or(resp.interact_pointer_pos())
    } else if resp.clicked_by(egui::PointerButton::Primary) {
        resp.interact_pointer_pos()
    } else {
        None
    };
    if at.is_some() {
        end_tool(st);
    }
}

/// The Text tool's hint, at the canvas's top left (where the frame tool
/// shows its prompt).
pub fn draw_hint(painter: &egui::Painter, rect: egui::Rect, t: &Tokens) {
    painter.text(
        rect.left_top() + egui::Vec2::splat(super::canvas::RULER + super::metrics::SPACE_8),
        egui::Align2::LEFT_TOP,
        TEXT_HINT,
        super::fonts::medium(super::metrics::TEXT_SECONDARY),
        t.text,
    );
}
