//! The Jobs bar, right of the workspace tile: a panel as tall as the
//! tile, like the Prepare bar. The groups Job and List come in a later
//! step; the Debug panel switch sits at its right end, as on the Prepare
//! bar.

use egui::Ui;

use crate::ui::collapse::Mode;
use crate::ui::frame::FrameCx;
use crate::ui::icons::Icon;
use crate::ui::metrics::{self, CUT_ROW, RIBBON_PAD};
use crate::ui::theme::{self, Tokens};
use crate::ui::{cut_bar, ribbon};

/// The names of the bar's groups, for the switcher's list.
pub const GROUPS: [&str; 2] = ["Job", "List"];

/// Draws the bar.
pub fn show(ui: &mut Ui, cx: &mut FrameCx<'_>) {
    theme::tight(ui.style_mut());
    let t = Tokens::of(ui.visuals());
    let mut full = ui.available_rect_before_wrap();
    full.set_height(metrics::TILE_HEIGHT);
    ui.painter().rect(
        full,
        t.ribbon_radius,
        t.panel,
        egui::Stroke::new(metrics::HAIRLINE, t.border),
        egui::StrokeKind::Inside,
    );
    let inner = full.shrink2(RIBBON_PAD);
    let row = egui::Rect::from_min_size(inner.min, egui::vec2(inner.width(), CUT_ROW));
    ui.scope_builder(
        egui::UiBuilder::new()
            .max_rect(row)
            .layout(egui::Layout::right_to_left(egui::Align::Center)),
        |ui| {
            ribbon::toggle(
                ui,
                Mode::Icons,
                Icon::Debug,
                "Debug panel",
                cut_bar::DEBUG_CARD,
                &mut cx.app.ui.show_debug,
            );
        },
    );
    ui.advance_cursor_after_rect(full);
}
