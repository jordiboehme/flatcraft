//! What the pickers share (fonts, hands, blades): a button that
//! looks like the panel's combo boxes, the popup under it with a list that
//! scrolls, and the rows of the list.

use egui::accesskit::Role;
use egui::{Id, Key, Response, Sense, Ui, vec2};

use super::super::metrics;
use super::super::settings::set_name;
use super::blocks;

/// The down arrow of the button, as a share of its icon box.
const ARROW: (f32, f32) = (0.7, 0.45);

/// What a picker did in this frame.
pub(crate) struct Shown<R> {
    /// The button.
    pub button: Response,
    /// The list shows, or does from the next frame on.
    pub open: bool,
    pub picked: Option<R>,
}

/// The button that says `label` and, while it is open, the popup `id`
/// under it, `width` wide. `body` draws what is in it and hears whether it
/// opened in this frame; what it gives back is picked and closes the popup.
pub(crate) fn show<R>(
    ui: &mut Ui,
    id: Id,
    label: &str,
    width: f32,
    body: impl FnOnce(&mut Ui, bool) -> Option<R>,
) -> Shown<R> {
    let was_open = egui::Popup::is_id_open(ui.ctx(), id);
    let button = button(ui, label, was_open);
    let just_opened = button.clicked() && !was_open;
    let mut picked = None;
    egui::Popup::from_toggle_button_response(&button)
        .id(id)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .width(width)
        .show(|ui| {
            ui.set_width(width);
            picked = body(ui, just_opened);
            if picked.is_some() {
                egui::Popup::close_id(ui.ctx(), id);
            }
        });
    Shown {
        button,
        open: was_open || just_opened,
        picked,
    }
}

/// A button that looks like the panel's combo boxes.
fn button(ui: &mut Ui, label: &str, open: bool) -> Response {
    let (rect, r) =
        ui.allocate_exact_size(vec2(ui.available_width(), metrics::CONTROL), Sense::click());
    let enabled = ui.is_enabled();
    r.widget_info(|| {
        let mut info = egui::WidgetInfo::new(Role::ComboBox);
        info.enabled = enabled;
        info.current_text_value = Some(label.to_string());
        info
    });
    if ui.is_rect_visible(rect) {
        let v = if open {
            ui.visuals().widgets.open
        } else {
            *ui.style().interact(&r)
        };
        let p = ui.painter();
        p.rect(
            rect.expand(v.expansion),
            v.corner_radius,
            v.weak_bg_fill,
            v.bg_stroke,
            egui::StrokeKind::Inside,
        );
        let pad = ui.spacing().button_padding.x;
        let icon = ui.spacing().icon_width;
        let arrow = egui::Rect::from_center_size(
            egui::pos2(rect.right() - pad - icon / 2.0, rect.center().y),
            vec2(icon * ARROW.0, icon * ARROW.1),
        );
        p.add(egui::Shape::rotated_triangle(arrow, 0.0, v.fg_stroke.color));
        blocks::one_line(
            p,
            label,
            metrics::body(),
            v.fg_stroke.color,
            egui::pos2(rect.left() + pad, rect.center().y),
            (arrow.left() - rect.left() - 2.0 * pad).max(0.0),
            egui::Align::LEFT,
        );
    }
    r
}

/// The scroll area of the list in the popup `id`, `height` high.
pub(crate) fn list(id: Id, height: f32) -> egui::ScrollArea {
    egui::ScrollArea::vertical()
        .id_salt(id.with("list"))
        .max_height(height)
        // A popup keeps its last size: the list takes its own height, also
        // when it grows.
        .min_scrolled_height(height)
        .auto_shrink([false, true])
}

/// The row `id` of a list, `height` high, with its ground: `name` is for
/// the screen reader, what shows is drawn by the caller. The id belongs to
/// what the row is for, so a click and the keys stay with it whatever else
/// comes or goes.
pub(crate) fn row(ui: &mut Ui, id: Id, height: f32, name: &str, selected: bool) -> Response {
    let (_, rect) = ui.allocate_space(vec2(ui.available_width(), height));
    let r = ui.interact(rect, id, Sense::click());
    r.widget_info(|| egui::WidgetInfo::selected(Role::ListBoxOption, true, selected, name));
    set_name(ui, &r, name);
    ground(ui, &r, selected);
    r
}

/// What is under a row: the picked one, the one under the pointer and the
/// one that has the keys look different.
pub(crate) fn ground(ui: &Ui, r: &Response, selected: bool) {
    if !ui.is_rect_visible(r.rect) {
        return;
    }
    let v = &ui.visuals().widgets;
    let fill = match (selected, r.hovered() || r.has_focus()) {
        (true, _) => Some(ui.visuals().selection.bg_fill),
        (_, true) => Some(v.hovered.weak_bg_fill),
        _ => None,
    };
    let round = v.hovered.corner_radius;
    if let Some(fill) = fill {
        (ui.painter()).rect_filled(r.rect, round, fill);
    }
    if r.has_focus() {
        let line = ui.visuals().selection.stroke;
        let inside = egui::StrokeKind::Inside;
        (ui.painter()).rect_stroke(r.rect, round, line, inside);
    }
}

/// Where a key goes from the row `at` of `n`.
pub(crate) fn next(ui: &Ui, at: usize, n: usize) -> Option<usize> {
    let pressed = |key| ui.input(|i| i.key_pressed(key));
    let to = if pressed(Key::ArrowDown) {
        (at + 1).min(n - 1)
    } else if pressed(Key::ArrowUp) {
        at.saturating_sub(1)
    } else if pressed(Key::Home) {
        0
    } else if pressed(Key::End) {
        n - 1
    } else {
        at
    };
    (to != at).then_some(to)
}
