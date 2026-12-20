//! The main view of Jobs: the picked job or step, drawn from what the
//! job froze when it was sent. Until something is picked it says how to
//! pick. Jobs has no document, so this never reads a snapshot.

use egui::Ui;

use crate::ui::frame::FrameCx;
use crate::ui::metrics;

/// What the view says while nothing is picked.
pub const EMPTY: &str = "Pick a job or a step on the right to see it here.";

/// Draws the view in the central panel and keeps its rect
/// (`JobsState::preview_rect`), where the notices stand.
pub fn show(ui: &mut Ui, cx: &mut FrameCx<'_>) {
    let app = &mut *cx.app;
    let t = app.tokens;
    let shown = egui::CentralPanel::default()
        .frame(egui::Frame::new().fill(t.bg))
        .show(ui, |ui| {
            ui.centered_and_justified(|ui| {
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(EMPTY)
                            .font(metrics::secondary())
                            .color(t.text_dim),
                    )
                    .wrap(),
                );
            });
        });
    app.ui.jobs.preview_rect = Some(shown.response.rect);
}
