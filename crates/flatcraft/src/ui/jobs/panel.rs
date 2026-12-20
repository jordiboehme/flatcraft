//! The Jobs panel on the right of Jobs: its header and, for now, the
//! line that says there is no job yet. The tree of Now, Next and Recent
//! draws here in a later step.

use egui::Ui;

use crate::ui::frame::FrameCx;
use crate::ui::metrics;
use crate::ui::rails::{self, Side, SidePanel, Summary};

/// What the panel says while there is no job.
pub const EMPTY: &str = "No jobs yet. Send one from Prepare, and it shows up here.";

/// Draws the panel: the header with its chevron, then the rows.
pub fn content(ui: &mut Ui, cx: &mut FrameCx<'_>) {
    let t = cx.app.tokens;
    let fold = rails::header(ui, SidePanel::Jobs, Side::Right, SidePanel::Jobs.title());
    ui.add_space(metrics::SPACE_8);
    if cx.app.ui.jobs.rows.is_empty() {
        ui.add(
            egui::Label::new(
                egui::RichText::new(EMPTY)
                    .font(metrics::secondary())
                    .color(t.text_dim),
            )
            .wrap(),
        );
    }
    if fold {
        cx.app
            .ui
            .prepare
            .panels
            .set_collapsed(SidePanel::Jobs, true);
    }
}

/// The rail's text: how many jobs the list holds.
pub fn summary(cx: &FrameCx<'_>) -> Summary {
    let n = cx.app.ui.jobs.count();
    Summary {
        parts: vec![format!("{n} {}", if n == 1 { "job" } else { "jobs" })],
        dot: None,
        filter: None,
    }
}
