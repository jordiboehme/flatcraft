//! The main view of Machines: its tabs, and under them the picked machine,
//! the plotter presets or the mats. The Machine tab has the machine's name
//! on top, what it does now (the lines of the Machines panel, with the same
//! buttons and guards) and what it is.

use egui::{Key, Modifiers, Rect, RichText, Role, Sense, Ui, WidgetInfo, vec2};

use crate::ui::calc;
use crate::ui::groups::card;
use crate::ui::machines::{Tab, uses};
use crate::ui::machines_panel;
use crate::ui::manage_machines::{self as manage, Row};
use crate::ui::metrics;
use crate::ui::panel::FrameCx;
use crate::ui::profiles_window::{self as presets, Fits, Leave};
use crate::ui::{Action, FlatCraftApp, Toast, theme::Tokens};

/// What the view says without a machine.
pub const EMPTY: &str = "No machines yet. Press Add machine in the toolbar.";
/// The row with what the machine does now.
pub const NOW: &str = "Now";
/// The widest the rows get: a button at the right end of a line stays near
/// its text (a fixed size, see docs/design/ui-rules.md).
const WIDTH: f32 = 640.0;

/// Draws the open tab into the room the panels leave.
pub(crate) fn show(ui: &mut Ui, cx: &mut FrameCx<'_>) {
    let t = cx.app.tokens;
    let frame = egui::Frame::new()
        .fill(t.panel)
        .inner_margin(metrics::WINDOW_PAD);
    let r = egui::CentralPanel::default().frame(frame).show(ui, |ui| {
        let app = &mut *cx.app;
        let asked = matches!(app.ui.profiles.leave, Some(Leave::Plotter(_)));
        if !cx.modal {
            escape(ui, &mut app.ui.profiles);
        }
        presets::discard_banner(ui, &mut app.ui.profiles, &t);
        if asked && app.ui.profiles.leave.is_none() {
            app.back_to_changes();
        }
        let tab = app.ui.manage.tab;
        let picked = tabs(ui, &t, tab);
        match tab {
            Tab::Machine => machine(ui, app, &t),
            Tab::Presets | Tab::Mats => preset(ui, app, &t, tab, cx.actions),
        }
        // After the content: a field the click left hands over what
        // was typed when it draws.
        app.ui.manage.tab = picked.unwrap_or(tab);
    });
    cx.app.ui.manage.rect = Some(r.response.rect);
}

/// Escape on "Discard your changes?" over the tabs means Keep editing. A
/// field and an open list have their own Escape.
fn escape(ui: &Ui, st: &mut presets::ProfilesState) {
    let ctx = ui.ctx();
    if matches!(st.leave, Some(Leave::Plotter(_)))
        && ctx.memory(|m| m.focused().is_none())
        && !egui::Popup::is_any_open(ctx)
        && calc::editing(ctx).is_none()
        && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape))
    {
        st.leave = None;
    }
}

/// The tabs on a line, the open one underlined. Returns the tab that was
/// clicked.
fn tabs(ui: &mut Ui, t: &Tokens, open: Tab) -> Option<Tab> {
    let mut picked = None;
    let row = ui
        .horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = metrics::SPACE_4;
            for tab in Tab::ALL {
                let on = tab == open;
                let font = metrics::section_title();
                let text = |ui: &Ui, colour| {
                    ui.painter()
                        .layout_no_wrap(tab.name().to_string(), font.clone(), colour)
                };
                let w = text(ui, t.text).size().x + 2.0 * metrics::SPACE_12;
                let (rect, r) = ui.allocate_exact_size(vec2(w, metrics::ROW), Sense::click());
                r.widget_info(|| WidgetInfo::selected(Role::Tab, true, on, tab.name()));
                let lit = r.hovered() || r.has_focus();
                if lit && !on {
                    ui.painter().rect_filled(rect, t.radius, t.surface);
                }
                if r.has_focus() {
                    ui.painter().rect_stroke(
                        rect,
                        t.radius,
                        ui.visuals().selection.stroke,
                        egui::StrokeKind::Inside,
                    );
                }
                let galley = text(ui, if on || lit { t.text } else { t.text_dim });
                let at = rect.center() - galley.size() / 2.0;
                ui.painter().galley(at, galley, t.text);
                if on {
                    let line = Rect::from_min_max(
                        rect.left_bottom() - vec2(0.0, metrics::SPACE_2),
                        rect.right_bottom(),
                    );
                    ui.painter().rect_filled(line, 0.0, t.accent_machines);
                }
                card(&r, tab.name(), tab.card(), None, false);
                if r.clicked() {
                    picked = Some(tab);
                }
            }
        })
        .response
        .rect;
    let line = egui::Stroke::new(metrics::HAIRLINE, t.border);
    ui.painter()
        .hline(ui.max_rect().x_range(), row.bottom(), line);
    ui.add_space(metrics::SPACE_8);
    picked
}

/// The plotter presets or their mats: the preset list and the form of the
/// open preset, with their dialogs.
fn preset(ui: &mut Ui, app: &mut FlatCraftApp, t: &Tokens, tab: Tab, actions: &mut Vec<Action>) {
    let view = presets::load(app);
    let st = &app.ui.manage;
    let row = st.shown.as_ref().and_then(|s| manage::picked(st, &s.rows));
    let mine = row.map(Row::preset_ids).unwrap_or_default();
    let uses = uses::read(app);
    let mut asked = Vec::new();
    presets::diagnostics(ui, &view, t, actions);
    let st = &mut app.ui.profiles;
    let fits = Fits {
        mine: &mine,
        uses: uses.as_ref(),
        asked: &mut asked,
    };
    match tab {
        Tab::Mats => presets::mats_page(ui, st, &view, fits, t, actions),
        _ => presets::plotters_page(ui, st, &view, fits, t, actions),
    }
    presets::dialogs(ui.ctx(), st, &view, t, actions);
    if let Some(n) = presets::take_notice(st) {
        app.toast(Toast::warning(n));
    }
    app.ui.manage.asked.extend(asked);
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
