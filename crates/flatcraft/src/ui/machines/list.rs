//! The list on the left of Machines: each machine with its status dot, its
//! name and its kind line. A click picks one.

use egui::Ui;

use crate::ui::manage_machines as manage;
use crate::ui::metrics;
use crate::ui::panel::FrameCx;
use crate::ui::rails::{self, Side, SidePanel, Summary};

/// The panel's title.
pub const TITLE: &str = "Your machines";

/// The rail: the picked machine's name.
pub(crate) fn summary(cx: &FrameCx<'_>) -> Summary {
    let st = &cx.app.ui.manage;
    let row = st.shown.as_ref().and_then(|s| manage::picked(st, &s.rows));
    Summary {
        parts: vec![row.map_or(TITLE, |r| &r.name).to_string()],
        dot: None,
        filter: None,
    }
}

/// The open panel: its header with the fold button, then the machines.
pub(crate) fn content(ui: &mut Ui, cx: &mut FrameCx<'_>) {
    let t = cx.app.tokens;
    let fold = rails::header(ui, SidePanel::MachineList, Side::Left, TITLE);
    ui.add_space(metrics::SPACE_4);
    let st = &cx.app.ui.manage;
    let mut asked = Vec::new();
    let mut drawn = false;
    if let Some(shown) = &st.shown {
        egui::ScrollArea::vertical()
            .id_salt("flatcraft-machine-list-rows")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                // Room for the fill of the first row.
                ui.add_space(metrics::SPACE_4);
                manage::list_ui(ui, &t, st, &shown.rows, &mut asked);
            });
        drawn = true;
    }
    cx.app.ui.manage.scroll_to_pick &= !drawn;
    cx.app.ui.manage.asked.extend(asked);
    if fold {
        let panels = &mut cx.app.ui.prepare.panels;
        panels.set_collapsed(SidePanel::MachineList, true);
    }
}
