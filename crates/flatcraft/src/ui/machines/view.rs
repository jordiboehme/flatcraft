//! The main view of Machines: the picked machine, its name on top, what it
//! does now (the lines of the Machines panel, with the same buttons and
//! guards) and what it is.

use egui::{RichText, Ui};

use crate::ui::machines_panel;
use crate::ui::manage_machines::{self as manage, Row};
use crate::ui::metrics;
use crate::ui::panel::FrameCx;
use crate::ui::{FlatCraftApp, theme::Tokens};

/// What the view says without a machine.
pub const EMPTY: &str = "No machines yet. Press Add machine in the toolbar.";
/// The row with what the machine does now.
pub const NOW: &str = "Now";
/// The widest the rows get: a button at the right end of a line stays near
/// its text (a fixed size, see docs/design/ui-rules.md).
const WIDTH: f32 = 640.0;

/// Draws the picked machine into the room the panels leave.
pub(crate) fn show(ui: &mut Ui, cx: &mut FrameCx<'_>) {
    let t = cx.app.tokens;
    let frame = egui::Frame::new()
        .fill(t.panel)
        .inner_margin(metrics::WINDOW_PAD);
    let r = egui::CentralPanel::default()
        .frame(frame)
        .show(ui, |ui| machine(ui, cx.app, &t));
    cx.app.ui.manage.rect = Some(r.response.rect);
}

/// The picked machine in a scroll area of its own.
fn machine(ui: &mut Ui, app: &mut FlatCraftApp, t: &Tokens) {
    // Taken for the drawing: the details write into the rest of the state.
    let Some(shown) = app.ui.manage.shown.take() else {
        return;
    };
    match manage::picked(&app.ui.manage, &shown.rows) {
        Some(row) => {
            egui::ScrollArea::vertical()
                .id_salt(("flatcraft-machine", &row.id.0))
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.set_max_width(ui.available_width().min(WIDTH));
                    rows(ui, app, t, row);
                });
        }
        None => {
            ui.label(RichText::new(EMPTY).color(t.text_dim));
        }
    }
    app.ui.manage.shown = Some(shown);
}

/// The name, the "Now" row and the details.
fn rows(ui: &mut Ui, app: &mut FlatCraftApp, t: &Tokens, row: &Row) {
    ui.spacing_mut().item_spacing.y = metrics::ROW_GAP;
    ui.label(
        RichText::new(&row.name)
            .font(metrics::heading())
            .color(t.text),
    );
    ui.add_space(metrics::SPACE_8);
    let jobs = app.ui.machines.jobs();
    if let Some(card) = machines_panel::card_of(app, &jobs, &row.id) {
        let mut asked = Vec::new();
        ui.horizontal_top(|ui| {
            manage::label(ui, t, NOW);
            manage::text_value(ui, |ui| {
                ui.horizontal_top(|ui| {
                    machines_panel::dot(ui, t, card.status);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = metrics::SPACE_4;
                        let exists = &mut app.ui.manage.exists;
                        machines_panel::state_lines(ui, t, exists, &card, &mut asked);
                    });
                });
            });
        });
        app.ui.machines.ask(asked);
    }
    let mut asked = Vec::new();
    manage::details_ui(ui, t, &mut app.ui.manage, row, &mut asked);
    app.ui.manage.asked.extend(asked);
}
