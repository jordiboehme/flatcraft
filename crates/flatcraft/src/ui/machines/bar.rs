//! The Machines bar, right of the workspace tile, drawn like the Jobs bar:
//! one group, Machine, with "Add machine" (a menu of what can be added) and
//! "Remove", and the Debug panel switch at the right end. The group goes
//! icon-only when the window is narrow and never becomes a tile. Remove
//! stays in place, dimmed, and its card says why.

use egui::{Id, Ui};

use crate::ui::collapse::{self, Fold, Group, Mode};
use crate::ui::frame::FrameCx;
use crate::ui::groups::{self, card};
use crate::ui::icons::Icon;
use crate::ui::jobs::bar as jobs_bar;
use crate::ui::manage_machines::{self as manage, ADD, ADD_HINT, Do, REMOVE, REMOVE_HINT};
use crate::ui::metrics::{self, BUTTON_GAP, CUT_ROW, CUT_TOOLS_ROW, GROUP_GAP};
use crate::ui::settings::set_name;
use crate::ui::theme::{self, Tokens};

/// The bar's one group.
pub const GROUP: &str = "Machine";
/// Its card.
pub const GROUP_CARD: &str = "Adds a machine to your list, or takes the picked one out.";

/// The accessible name of the group's footer button.
pub fn footer_name() -> String {
    format!("{GROUP} actions")
}

/// The id of the bar, for [`collapse::level`].
pub fn bar_id() -> Id {
    Id::unique("flatcraft-machines-bar")
}

/// What the group draws with.
struct BarCx<'a> {
    st: &'a manage::ManageState,
    t: Tokens,
    asked: Vec<Do>,
}

/// Draws the bar: a panel as tall as the workspace tile.
pub fn show(ui: &mut Ui, cx: &mut FrameCx<'_>) {
    theme::tight(ui.style_mut());
    let t = cx.app.tokens;
    let (full, rest) = jobs_bar::panel(ui, &t, &mut cx.app.ui.show_debug);
    let mut bar = BarCx {
        st: &cx.app.ui.manage,
        t,
        asked: Vec::new(),
    };
    ui.scope_builder(
        egui::UiBuilder::new()
            .max_rect(rest)
            .layout(egui::Layout::left_to_right(egui::Align::Min)),
        |ui| {
            let groups: [Group<BarCx>; 1] = [Group {
                title: GROUP,
                keep: true,
                tile: None,
                draw: |ui, mode, cx| group(ui, mode, cx),
                fold: Some(Fold {
                    icons: 1,
                    tile: None,
                }),
            }];
            collapse::show(ui, bar_id(), 0, CUT_TOOLS_ROW, &groups, &mut bar);
        },
    );
    let asked = bar.asked;
    cx.app.ui.manage.asked.extend(asked);
    ui.advance_cursor_after_rect(full);
}

/// The group: its buttons with its footer under them. The footer opens
/// the buttons with their names.
fn group(ui: &mut Ui, mode: Mode, cx: &mut BarCx) {
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = GROUP_GAP;
        let top = ui
            .allocate_ui_with_layout(
                egui::vec2(ui.available_width(), CUT_ROW),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    ui.set_min_height(CUT_ROW);
                    ui.spacing_mut().item_spacing.x = BUTTON_GAP;
                    buttons(ui, mode, cx);
                },
            )
            .response
            .rect;
        let id = Id::unique("flatcraft-machines-bar-group");
        let r = groups::footer_button(ui, id, GROUP, top.width());
        set_name(ui, &r, &footer_name());
        card(&r, GROUP, GROUP_CARD, None, false);
        jobs_bar::list_popup(&r, |ui| buttons(ui, Mode::List, cx));
    });
}

/// "Add machine" with its menu, and "Remove".
fn buttons(ui: &mut Ui, mode: Mode, cx: &mut BarCx) {
    let Some(shown) = &cx.st.shown else {
        return;
    };
    let t = cx.t;
    let asked = &mut cx.asked;
    let list = matches!(mode, Mode::List | Mode::Collapsed);
    let named = mode == Mode::Full;
    let add = if list {
        // A submenu of the footer's list.
        let icon = groups::image(ui, Icon::Plus, metrics::ICON_COMPACT);
        ui.menu_image_text_button(icon, ADD, |ui| manage::add_items(ui, &t, shown, asked))
            .response
    } else {
        let r = groups::big_button(ui, Icon::Plus, ADD, ADD, named, true, None);
        egui::Popup::menu(&r).show(|ui| manage::add_items(ui, &t, shown, asked));
        r
    };
    card(&add, ADD, ADD_HINT, None, false);
    let row = manage::picked(cx.st, &shown.rows);
    let why = manage::remove_why(row, &shown.rows);
    let on = why.is_none();
    let r = if list {
        groups::wide_button(ui, Mode::List, Icon::Delete, REMOVE, on, None)
    } else {
        groups::big_button(ui, Icon::Delete, REMOVE, REMOVE, named, on, None)
    };
    card(&r, REMOVE, REMOVE_HINT, why, false);
    if r.clicked()
        && let Some(row) = row
        && on
    {
        asked.push(Do::Remove(row.id.clone()));
    }
}
