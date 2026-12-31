//! The foot of the Jobs panel, drawn: what is ticked, what does not fit, the
//! gap and the turning, and the buttons.

use egui::{RichText, Ui, vec2};
use flatcraft_core::numexpr::Field;
use flatcraft_engine::cut_list::sheet::GAP_MM;
use flatcraft_engine::earlier::SheetKey;

use super::earlier::{EarlierBox, SHEET, SHEET_CARD};
use super::packing::Made;
use super::{
    Ask, CUT, CUT_MENU, CUT_MENU_CARD, Counts, GAP, GAP_CARD, Go, LAYOUT, LAYOUT_CARD, PLANNING,
    PLANNING_CARD, SHOW_SHEET, SUM_CARD, TURN, TURN_CARD, Together, cut_card, fit_text, size_text,
    sum_text,
};
use crate::ui::earlier::{self as cuts, Place};
use crate::ui::groups::{self, card};
use crate::ui::inspector::blocks;
use crate::ui::jobs::JobsState;
use crate::ui::jobs::panel::child;
use crate::ui::save_file::{CARD as SAVE_CARD, ITEM as SAVE_ITEM, card_of};
use crate::ui::settings::set_name;
use crate::ui::theme::{self, Tokens};
use crate::ui::{FlatCraftApp, calc, fonts, metrics};

/// The most lines of messages the foot shows at once; the rest scrolls.
const MESSAGE_LINES: f32 = 4.0;

/// How high the foot is, with the room above it; 0 without a tick.
pub(in crate::ui::jobs) fn foot_height(st: &JobsState) -> f32 {
    match st.cut.ticks.ticked().is_empty() {
        true => 0.0,
        false => st.together.height.max(metrics::CONTROL) + metrics::SPACE_8,
    }
}

/// Draws the foot into `rect`, [`foot_height`] high.
pub(in crate::ui::jobs) fn foot_ui(ui: &mut Ui, t: &Tokens, st: &mut JobsState, rect: egui::Rect) {
    let mut ui = child(ui, rect, egui::Layout::top_down(egui::Align::Min));
    let line = egui::Stroke::new(metrics::HAIRLINE, t.border);
    ui.painter().hline(rect.x_range(), rect.top(), line);
    ui.add_space(metrics::SPACE_8);
    ui.spacing_mut().item_spacing.y = metrics::SPACE_4;
    let top = ui.cursor().top();
    earlier(&mut ui, t, st);
    sum(&mut ui, t, st);
    planning(&mut ui, t, st);
    messages(&mut ui, t, st);
    settings(&mut ui, st);
    buttons(&mut ui, t, st);
    let height = ui.min_rect().bottom() - top;
    if (height - st.together.height).abs() > 0.5 {
        st.together.height = height;
        // Laid out again at once: the buttons never show in another place.
        ui.ctx()
            .request_discard("the foot of the cut list changed height");
    }
}

/// "Place next to earlier cuts", as Layout has it under Material.
fn earlier(ui: &mut Ui, t: &Tokens, st: &mut JobsState) {
    let tg = &mut st.together;
    let mut asks = Vec::new();
    match &tg.earlier {
        None => return,
        Some(EarlierBox::Dimmed { on, why }) => {
            blocks::switch_row(ui, cuts::TICK, cuts::TICK_CARD, *on, Some(why));
        }
        Some(EarlierBox::Of {
            view,
            place,
            all,
            why,
        }) => {
            let about = cuts::About {
                sheet: view,
                place,
                why: why.as_deref(),
            };
            let mut pick = None;
            let which = |ui: &mut Ui| pick = which_sheet(ui, t, place, all);
            // As close as in Layout.
            ui.scope(|ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                cuts::box_ui(ui, t, &about, &mut asks, which, |_| {});
            });
            if pick.is_some() {
                tg.about = pick;
                ui.ctx().request_repaint();
            }
        }
    }
    tg.asks.extend(asks.into_iter().map(Ask::Earlier));
}

/// Which of the sheets of the ticked designs the box is about: `place`, or
/// another one of `all`.
fn which_sheet(ui: &mut Ui, t: &Tokens, place: &Place, all: &[Place]) -> Option<SheetKey> {
    let mut picked = None;
    cuts::line(ui, |ui| {
        cuts::square(ui, t, &place.key);
        let r = egui::ComboBox::from_id_salt("flatcraft-together-sheet")
            .selected_text(place.sheet())
            .width(ui.available_width())
            .truncate()
            .show_ui(ui, |ui| {
                for one in all {
                    let r = ui.selectable_label(one.key == place.key, one.sheet());
                    if r.clicked() {
                        picked = Some(one.key.clone());
                    }
                }
            })
            .response;
        set_name(ui, &r, SHEET);
        card(&r, SHEET, SHEET_CARD, None, false);
    });
    picked
}

/// How much is ticked and how much room it takes.
fn sum(ui: &mut Ui, t: &Tokens, st: &mut JobsState) {
    let ticks = &st.cut.ticks;
    let pieces = ticks.ticked().iter().map(|row| ticks.wanted(row)).sum();
    let sum = sum_text(ticks.ticked().len(), pieces);
    let tg = &st.together;
    let size = (tg
        .made()
        .filter(|m| tg.error().is_none() && !m.sheet.placed.is_empty()))
    .map(|m| size_text(m.sheet.used_mm, m.roll));
    let fresh = tg.fresh();
    // Under the text, once it is known who has the pointer or the keys.
    let back = ui.painter().add(egui::Shape::Noop);
    let r = ui
        .horizontal_wrapped(|ui| {
            let label = egui::Label::new(
                RichText::new(sum)
                    .font(fonts::semibold(metrics::TEXT_BODY))
                    .color(t.text),
            );
            ui.add(label.selectable(false).extend());
            let Some(size) = size else {
                return;
            };
            let font = metrics::small();
            let w = ui
                .painter()
                .layout_no_wrap(size.clone(), font.clone(), t.text_dim)
                .size()
                .x;
            let rest = ui.available_size_before_wrap().x - w - metrics::SPACE_8;
            if rest > 0.0 {
                ui.add_space(rest);
            }
            if !fresh {
                ui.multiply_opacity(ui.visuals().disabled_alpha());
            }
            let size = RichText::new(size).font(font).color(t.text_dim);
            ui.add(egui::Label::new(size).selectable(false).extend());
        })
        .response;
    let id = ui.scope_id().with("flatcraft-together-sum");
    let r = ui.interact(r.rect, id, egui::Sense::click());
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, SHOW_SHEET));
    if r.hovered() || r.has_focus() {
        let fill = ui.visuals().widgets.hovered.weak_bg_fill;
        ui.painter()
            .set(back, egui::Shape::rect_filled(r.rect, 0.0, fill));
    }
    card(&r, "The packed sheet", SUM_CARD, None, false);
    if r.clicked() {
        st.together.view = true;
        ui.ctx().request_repaint();
    }
}

/// That the cut is still being planned. The line keeps its room when it is
/// empty, so nothing moves when it comes and goes.
fn planning(ui: &mut Ui, t: &Tokens, st: &JobsState) {
    let font = metrics::small();
    let size = vec2(ui.available_width(), metrics::line_height(ui, &font));
    let (rect, r) = ui.allocate_exact_size(size, egui::Sense::hover());
    if !st.together.planning() {
        return;
    }
    let text = ui
        .painter()
        .layout_no_wrap(PLANNING.into(), font, t.text_dim);
    ui.painter().galley(rect.min, text, t.text_dim);
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, PLANNING));
    card(&r, "The plan of the cut", PLANNING_CARD, None, false);
}

/// What does not fit, what is wrong and what to watch out for.
fn lines(tg: &Together) -> Vec<String> {
    if let Some(why) = tg.error() {
        return vec![why.to_string()];
    }
    let (Some(packed), Some(made)) = (&tg.shown, tg.made()) else {
        return Vec::new();
    };
    let sheet = &made.sheet;
    let sum = |all: &Counts| all.iter().map(|(_, n)| n).sum::<u32>();
    let wanted = packed.wants.iter().map(|w| w.count).sum();
    let mut lines = Vec::new();
    let some = !sheet.placed.is_empty() && !sheet.too_large.is_empty();
    if !sheet.left.is_empty() || some {
        lines.push(fit_text(
            sum(&sheet.placed),
            wanted,
            sum(&sheet.left),
            made.roll,
        ));
    }
    for large in &sheet.too_large {
        let want = packed.wants.iter().find(|w| w.row == large.row);
        lines.push(large.text(want.map_or("One design", |w| &w.name)));
    }
    let job = tg.look().map(|look| &look.job);
    // The job has those of the sheet too.
    let warnings = match job {
        Some(Ok(job)) => job.warnings(),
        _ => sheet.warnings.clone(),
    };
    lines.extend(tg.no_room_text());
    let earlier = match job {
        Some(Ok(job)) => job.earlier.said.clone(),
        _ => Vec::new(),
    };
    for warning in warnings.into_iter().chain(earlier) {
        // The box says that one, and for how long.
        if warning != flatcraft_engine::earlier::MOVED && !lines.contains(&warning) {
            lines.push(warning);
        }
    }
    let refused = made.draft.as_ref().err();
    let refused = refused.or_else(|| job?.as_ref().err());
    // The sentences above say it already.
    if let Some(why) = refused.filter(|_| !sheet.placed.is_empty()) {
        lines.push(why.clone());
    }
    lines
}

fn messages(ui: &mut Ui, t: &Tokens, st: &JobsState) {
    let lines = lines(&st.together);
    if lines.is_empty() {
        return;
    }
    let font = metrics::small();
    let most = MESSAGE_LINES * metrics::line_height(ui, &font);
    egui::ScrollArea::vertical()
        .id_salt("flatcraft-together-lines")
        .auto_shrink([false, true])
        .max_height(most)
        .show(ui, |ui| {
            // They speak of the sheet before.
            if !st.together.fresh() && st.together.blocked.is_none() {
                ui.multiply_opacity(ui.visuals().disabled_alpha());
            }
            for line in lines {
                let line = RichText::new(line).font(font.clone()).color(t.warn_text);
                ui.add(egui::Label::new(line).wrap());
            }
        });
}

fn settings(ui: &mut Ui, st: &mut JobsState) {
    let Some((mut gap_mm, mut turn)) = st.together.settings else {
        return;
    };
    let asks = &mut st.together.asks;
    ui.horizontal_wrapped(|ui| {
        ui.add(egui::Label::new(GAP).selectable(false).extend());
        let field = Field::length().range(*GAP_MM.start(), *GAP_MM.end());
        let spec = calc::Number::new(field).unit("mm");
        let (r, changed) = calc::number(ui, "flatcraft-cut-gap", true, &mut gap_mm, &spec);
        set_name(ui, &r, GAP);
        card(&r, GAP, GAP_CARD, None, false);
        if changed {
            asks.push(Ask::Gap(gap_mm));
        }
        let r = ui.checkbox(&mut turn, TURN);
        card(&r, TURN, TURN_CARD, None, false);
        if r.changed() {
            asks.push(Ask::Turn(turn));
        }
    });
}

/// "Edit in Layout" and the split button "Cut together", beside each other
/// where both have room.
fn buttons(ui: &mut Ui, t: &Tokens, st: &mut JobsState) {
    let why = FlatCraftApp::together_why(st);
    let cut_why = FlatCraftApp::go_why(st, Go::Cut);
    let save_why = FlatCraftApp::go_why(st, Go::Save);
    let gap = ui.spacing().item_spacing.x;
    let width = |ui: &Ui, text: &str| {
        let font = egui::TextStyle::Button.resolve(ui.style());
        let ink = egui::Color32::PLACEHOLDER;
        let galley = ui.painter().layout_no_wrap(text.into(), font, ink);
        galley.size().x + 2.0 * ui.spacing().button_padding.x
    };
    let all = ui.available_width() - metrics::SPACE_8;
    let edit = width(ui, LAYOUT);
    let beside = all - edit - gap;
    let fits = beside >= width(ui, CUT) + metrics::SPLIT_CHEVRON;
    let mut asks = Vec::new();
    let layout = |ui: &mut Ui, w: f32| {
        let button = egui::Button::new(LAYOUT).min_size(vec2(w, metrics::CONTROL));
        let r = ui.add_enabled(why.is_none(), button);
        card(&r, LAYOUT, LAYOUT_CARD, why.as_deref(), false);
        r.clicked()
    };
    let made = st.together.made();
    if fits {
        ui.horizontal_top(|ui| {
            if layout(ui, edit) {
                asks.push(Ask::Layout);
            }
            split(ui, t, beside, made, (&cut_why, &save_why), &mut asks);
        });
    } else {
        split(ui, t, all, made, (&cut_why, &save_why), &mut asks);
        // In a row a button has its words in the middle, like the one above.
        if ui.horizontal_top(|ui| layout(ui, all)).inner {
            asks.push(Ask::Layout);
        }
    }
    st.together.asks.extend(asks);
}

/// "Cut together" with the chevron of its menu, `w` wide.
fn split(
    ui: &mut Ui,
    t: &Tokens,
    w: f32,
    made: Option<&Made>,
    (why, save_why): (&Option<String>, &Option<String>),
    asks: &mut Vec<Ask>,
) {
    let machine = made.map_or("your machine", |m| m.machine_name.as_str());
    let ready = why.is_none();
    let (fill, ink) = t.prepare_button();
    let plain = ui.visuals().widgets.inactive;
    ui.horizontal_top(|ui| {
        // The two parts touch: one button to the eye.
        ui.spacing_mut().item_spacing.x = 0.0;
        let size = vec2(w - metrics::SPLIT_CHEVRON, metrics::CONTROL);
        let mut text = RichText::new(CUT);
        if ready {
            text = text.color(ink).strong();
        }
        let mut button = egui::Button::new(text)
            .min_size(size)
            .corner_radius(groups::main_part_corners(ui));
        if ready {
            button = button.fill(fill).stroke(egui::Stroke::NONE);
        }
        let r = ui.add_enabled(ready, button);
        card(&r, CUT, &cut_card(machine), why.as_deref(), false);
        if r.clicked() {
            asks.push(Ask::Go(Go::Cut));
        }
        let frame = match ready {
            true => groups::ChevronFrame {
                fill,
                stroke: egui::Stroke::NONE,
                ink: Some(ink),
                faded: false,
            },
            false => groups::ChevronFrame {
                fill: plain.weak_bg_fill,
                stroke: plain.bg_stroke,
                ink: None,
                faded: true,
            },
        };
        let more = groups::joined_chevron(ui, CUT_MENU, r.rect.height(), frame);
        let line = more.rect.shrink2(vec2(0.0, metrics::SPACE_4));
        let colour = if ready { ink } else { t.border };
        let at = egui::Stroke::new(metrics::HAIRLINE, colour.gamma_multiply(0.5));
        ui.painter().vline(line.left(), line.y_range(), at);
        card(&more, CUT_MENU, CUT_MENU_CARD, None, false);
        egui::Popup::menu(&more)
            .style(theme::tight_menu)
            .show(|ui| {
                let r = ui.add_enabled(save_why.is_none(), egui::Button::new(SAVE_ITEM));
                let plotter = made.and_then(|m| Some(&m.draft.as_ref().ok()?.profile));
                let what = card_of(SAVE_CARD, plotter);
                card(&r, SAVE_ITEM, &what, save_why.as_deref(), true);
                if r.clicked() {
                    asks.push(Ask::Go(Go::Save));
                }
            });
    });
}
