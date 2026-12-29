//! A list that draws only the rows in sight, for windows that may hold
//! hundreds of entries.

use std::ops::Range;

use egui::{Rect, Ui, pos2, vec2};

use crate::ui::metrics;
use crate::ui::theme::Tokens;

/// The room right of the rows a list that scrolls takes for its bar.
pub const BAR_ROOM: f32 = metrics::SPACE_16;

/// What a list showed.
#[derive(Debug, Clone, PartialEq)]
pub struct Shown {
    /// The rows of which something was in sight.
    pub rows: Range<usize>,
    /// How far it is scrolled.
    pub offset: f32,
    /// The height of what is in sight.
    pub height: f32,
}

impl Default for Shown {
    fn default() -> Self {
        Self {
            rows: 0..0,
            offset: 0.0,
            height: 0.0,
        }
    }
}

/// Where row `i` begins and ends.
pub fn span(heights: &[f32], i: usize) -> [f32; 2] {
    let top: f32 = heights[..i].iter().sum();
    [top, top + heights[i]]
}

impl Shown {
    /// The offset that brings row `i` into sight with the least way.
    pub fn bring(&self, heights: &[f32], i: usize) -> f32 {
        let [top, bottom] = span(heights, i);
        self.offset.max(bottom - self.height).min(top)
    }
}

/// Gives the bar a handle that is easy to see. Returns the look of all other
/// parts, for what is in the list.
fn bar_look(ui: &mut Ui, t: &Tokens) -> egui::Visuals {
    let others = ui.visuals().clone();
    let widgets = &mut ui.visuals_mut().widgets;
    widgets.inactive.bg_fill = t.text_dim;
    widgets.hovered.bg_fill = t.text;
    widgets.active.bg_fill = t.text;
    others
}

/// Draws the rows of `heights` that are in sight, with `row(ui, i)`, in a list
/// at most `max_height` high. With `offset` it scrolls there. A row that is
/// not drawn keeps its room, so nothing moves when one changes.
pub fn show(
    ui: &mut Ui,
    heights: &[f32],
    max_height: f32,
    offset: Option<f32>,
    t: &Tokens,
    mut row: impl FnMut(&mut Ui, usize),
) -> Shown {
    let total: f32 = heights.iter().sum();
    let height = total.min(max_height);
    let mut style = egui::style::ScrollStyle::solid();
    style.bar_width = metrics::SPACE_8;
    style.bar_inner_margin = BAR_ROOM - metrics::SPACE_8;
    ui.spacing_mut().scroll = style;
    let others = bar_look(ui, t);
    let mut area = egui::ScrollArea::vertical()
        .id_salt("flatcraft-long-list")
        .max_height(height)
        .min_scrolled_height(height)
        .auto_shrink([false, true]);
    if let Some(offset) = offset {
        area = area.vertical_scroll_offset(offset.clamp(0.0, total - height));
    }
    let mut rows = 0..0;
    let out = area.show_viewport(ui, |ui, view| {
        *ui.visuals_mut() = others;
        let (all, _) =
            ui.allocate_exact_size(vec2(ui.available_width(), total), egui::Sense::hover());
        let mut top = 0.0;
        for (i, height) in heights.iter().enumerate() {
            let bottom = top + height;
            if bottom > view.top() && top < view.bottom() {
                if rows.is_empty() {
                    rows = i..i;
                }
                rows.end = i + 1;
                let at = Rect::from_min_max(
                    pos2(all.left(), all.top() + top),
                    pos2(all.right(), all.top() + bottom),
                );
                ui.scope_builder(egui::UiBuilder::new().id_salt(i).max_rect(at), |ui| {
                    row(ui, i);
                });
            }
            top = bottom;
        }
    });
    Shown {
        rows,
        offset: out.state.clamped_offset().y,
        height,
    }
}
