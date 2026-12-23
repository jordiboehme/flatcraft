//! The parts the materials are drawn from: the filters, the list or the
//! graph ([`table_ui`]), the details ([`details_ui`]) and the keys of the
//! list ([`list_keys`]). They only draw from [`Shown`] and collect what the
//! person asked for ([`Do`]).

use egui::{Align, Layout, Rect, RichText, Sense, Ui, Vec2, pos2, vec2};
use flatcraft_engine::materials::{self, Detail, Row};

use super::detail::{self, Panel};
use super::list::{self, Column, Conv, Units};
use super::{Do, Frame, MaterialsWindowState, Shown, View, graph, text};
use crate::ui::groups::card;
use crate::ui::icons::{self, Icon};
use crate::ui::metrics;
use crate::ui::settings::set_name;
use crate::ui::theme::Tokens;

/// The height of a row of the list.
const ROW_H: f32 = metrics::ROW;
/// The filter bar's combos (fixed sizes, see docs/design/ui-rules.md).
const MACHINE_W: f32 = 184.0;
const SEARCH_W: f32 = 240.0;
const TYPE_W: f32 = 168.0;
const BRAND_W: f32 = 120.0;
const SHOWN_W: f32 = 168.0;

/// A cell of `w` points in a row.
/// It never takes more than `w`: what does not fit is cut off, so the
/// columns stay in line.
fn cell<R>(ui: &mut Ui, w: f32, add: impl FnOnce(&mut Ui) -> R) -> R {
    let rect = Rect::from_min_size(ui.cursor().min, vec2(w, ROW_H));
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect)
            .layout(Layout::left_to_right(Align::Center)),
    );
    child.set_clip_rect(rect.intersect(ui.clip_rect()));
    let r = add(&mut child);
    ui.advance_cursor_after_rect(rect);
    r
}

/// A text in a cell, cut short with "..." when it is too long.
fn label(ui: &mut Ui, text: RichText) -> egui::Response {
    ui.add(egui::Label::new(text).truncate().selectable(false))
}

/// A labelled combo of the filter bar: `None` picks `all`.
#[allow(clippy::too_many_arguments)]
fn filter_combo(
    ui: &mut Ui,
    name: &str,
    hint: &str,
    width: f32,
    all: &str,
    choices: &[(String, String)],
    value: &mut Option<String>,
    t: &Tokens,
) {
    let l = ui.label(RichText::new(name).color(t.text_dim));
    card(&l, name, hint, None, false);
    let shown = value
        .as_ref()
        .and_then(|v| choices.iter().find(|(id, _)| id == v))
        .map_or(all, |(_, n)| n.as_str())
        .to_string();
    let r = egui::ComboBox::from_id_salt(("flatcraft-materials-filter", name))
        .selected_text(shown)
        .width(width)
        .truncate()
        .show_ui(ui, |ui| {
            if ui.selectable_label(value.is_none(), all).clicked() {
                *value = None;
            }
            for (id, n) in choices {
                let on = value.as_deref() == Some(id.as_str());
                if ui.selectable_label(on, n).clicked() {
                    *value = Some(id.clone());
                }
            }
        });
    set_name(ui, &r.response, name);
    card(&r.response, name, hint, None, false);
}

fn shown_label(s: materials::Shown) -> (&'static str, &'static str) {
    match s {
        materials::Shown::Everything => (text::EVERYTHING, text::EVERYTHING_HINT),
        materials::Shown::HasMySetting => (text::HAS_MY_SETTING, text::HAS_MY_SETTING_HINT),
        materials::Shown::TriedHere => (text::TRIED_HERE, text::TRIED_HERE_HINT),
        materials::Shown::StartingGuessesOnly => (text::STARTING_ONLY, text::STARTING_ONLY_HINT),
    }
}

/// The filter bar: Machine, search and Units, then Type, Brand and Shown.
pub(super) fn filters(ui: &mut Ui, st: &mut MaterialsWindowState, f: &Frame, t: &Tokens) {
    ui.horizontal_wrapped(|ui| {
        let l = ui.label(RichText::new(text::MACHINE).color(t.text_dim));
        card(&l, text::MACHINE, text::MACHINE_HINT, None, false);
        let r = egui::ComboBox::from_id_salt("flatcraft-materials-machine")
            .selected_text(&f.machine_name)
            .width(MACHINE_W)
            .truncate()
            .show_ui(ui, |ui| {
                for (id, name) in &f.machines {
                    let on = f.machine.as_ref() == Some(id);
                    if ui.selectable_label(on, name).clicked() {
                        st.machine = Some(id.clone());
                    }
                }
            });
        set_name(ui, &r.response, text::MACHINE);
        card(&r.response, text::MACHINE, text::MACHINE_HINT, None, false);
        let r = ui.add(
            egui::TextEdit::singleline(&mut st.query)
                .hint_text(text::SEARCH_PLACEHOLDER)
                .desired_width(SEARCH_W),
        );
        set_name(ui, &r, text::SEARCH);
        card(&r, text::SEARCH, text::SEARCH_HINT, None, false);
        // Units: the machine's numbers or grams and mm/s; an export
        // machine has grams only.
        let why = f.export.then_some(text::UNITS_EXPORT_WHY);
        let l = ui.label(RichText::new(text::UNITS).color(t.text_dim));
        card(&l, text::UNITS, text::UNITS_HINT, why, false);
        let machine_units = st
            .cache
            .conv
            .as_ref()
            .map_or(text::MACHINE_UNITS.to_string(), |c| c.short.clone());
        let units = if f.export { Units::GramsMmS } else { st.units };
        for (u, name) in [
            (Units::Machine, machine_units.as_str()),
            (Units::GramsMmS, text::GRAMS),
        ] {
            let r = ui.add_enabled(why.is_none(), egui::Button::selectable(units == u, name));
            card(&r, text::UNITS, text::UNITS_HINT, why, false);
            if r.clicked() {
                st.units = u;
            }
        }
    });
    ui.horizontal_wrapped(|ui| {
        filter_combo(
            ui,
            text::TYPE,
            text::TYPE_HINT,
            TYPE_W,
            text::ALL_TYPES,
            &f.types,
            &mut st.type_filter,
            t,
        );
        let brands: Vec<(String, String)> =
            f.brands.iter().map(|b| (b.clone(), b.clone())).collect();
        filter_combo(
            ui,
            text::BRAND,
            text::BRAND_HINT,
            BRAND_W,
            text::ALL_BRANDS,
            &brands,
            &mut st.brand_filter,
            t,
        );
        let l = ui.label(RichText::new(text::SHOWN).color(t.text_dim));
        card(&l, text::SHOWN, text::SHOWN_HINT, None, false);
        let r = egui::ComboBox::from_id_salt("flatcraft-materials-shown")
            .selected_text(shown_label(st.shown).0)
            .width(SHOWN_W)
            .show_ui(ui, |ui| {
                for s in [
                    materials::Shown::Everything,
                    materials::Shown::HasMySetting,
                    materials::Shown::TriedHere,
                    materials::Shown::StartingGuessesOnly,
                ] {
                    let (name, hint) = shown_label(s);
                    let r = ui.selectable_label(st.shown == s, name);
                    card(&r, name, hint, None, true);
                    if r.clicked() {
                        st.shown = s;
                    }
                }
            });
        set_name(ui, &r.response, text::SHOWN);
        card(&r.response, text::SHOWN, text::SHOWN_HINT, None, false);
    });
}

/// The column heads: a click sorts, a second click reverses.
fn heads(ui: &mut Ui, st: &mut MaterialsWindowState, cols: &[Column], t: &Tokens) {
    ui.horizontal(|ui| {
        for &c in cols {
            cell(ui, c.width(), |ui| {
                let r = ui.add(
                    egui::Button::new(
                        RichText::new(c.label())
                            .font(metrics::caption())
                            .color(t.text_dim),
                    )
                    .frame(false),
                );
                card(
                    &r,
                    c.label(),
                    &format!("{} {}", c.hint(), text::SORT_HINT),
                    None,
                    false,
                );
                if let Some((by, reverse)) = st.sort
                    && by == c
                {
                    // A small triangle: up while ascending, down reversed.
                    let (rect, _) =
                        ui.allocate_exact_size(Vec2::splat(metrics::ICON_SMALL), Sense::hover());
                    let m = rect.center();
                    let h = metrics::ICON_SMALL / 4.0;
                    let pts = if reverse {
                        vec![
                            pos2(m.x - h, m.y - h),
                            pos2(m.x + h, m.y - h),
                            pos2(m.x, m.y + h),
                        ]
                    } else {
                        vec![
                            pos2(m.x - h, m.y + h),
                            pos2(m.x + h, m.y + h),
                            pos2(m.x, m.y - h),
                        ]
                    };
                    ui.painter().add(egui::Shape::convex_polygon(
                        pts,
                        t.text_dim,
                        egui::Stroke::NONE,
                    ));
                }
                if r.clicked() {
                    // Up, down, then back to the grouped order.
                    st.sort = match st.sort {
                        Some((by, false)) if by == c => Some((c, true)),
                        Some((by, true)) if by == c => None,
                        _ => Some((c, false)),
                    };
                }
            });
        }
    });
}

/// The accessible name of a row: a product with its brand, a type for
/// any brand.
fn row_name(row: &Row) -> String {
    match (&row.product, &row.brand) {
        (Some(p), Some(b)) => format!("{p} by {b}"),
        (Some(p), None) => p.clone(),
        _ => format!("{}, any brand", row.type_name),
    }
}

/// One row: its cells over a click area that selects it.
#[allow(clippy::too_many_arguments)]
fn row_ui(
    ui: &mut Ui,
    row: &Row,
    cols: &[Column],
    units: Units,
    conv: Option<&Conv>,
    selected: bool,
    hint: &'static str,
    export: bool,
    t: &Tokens,
) -> egui::Response {
    let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), ROW_H), Sense::click());
    let name = row_name(row);
    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::ListItem, true, selected, &name));
    let fill = if selected {
        Some(ui.visuals().selection.bg_fill)
    } else if r.hovered() {
        Some(ui.visuals().widgets.hovered.weak_bg_fill)
    } else {
        None
    };
    if let Some(fill) = fill {
        ui.painter().rect_filled(rect, t.radius, fill);
    }
    card(&r, &name, hint, None, false);
    ui.scope_builder(
        egui::UiBuilder::new()
            .max_rect(rect)
            .layout(Layout::left_to_right(Align::Center)),
        |ui| {
            for &c in cols {
                cell(ui, c.width(), |ui| {
                    let ink = match c {
                        Column::Brand | Column::Product | Column::Type => t.text,
                        _ => t.text_dim,
                    };
                    let shown = list::cell(row, c, units, conv);
                    let none = shown == text::NONE;
                    let ink = if none { t.text_dim } else { ink };
                    let badge = match c {
                        Column::Product => row.own && row.product.is_some(),
                        Column::Type => row.own && row.product.is_none(),
                        _ => false,
                    };
                    // The "yours" badge keeps its room: the name is cut
                    // short before it.
                    let room = if badge {
                        let g = ui.painter().layout_no_wrap(
                            text::YOURS.to_string(),
                            metrics::caption(),
                            t.text_dim,
                        );
                        g.size().x + ui.spacing().item_spacing.x
                    } else {
                        0.0
                    };
                    let l = ui
                        .scope(|ui| {
                            ui.set_max_width(ui.available_width() - room);
                            label(ui, RichText::new(shown).color(ink))
                        })
                        .inner;
                    let value = matches!(
                        c,
                        Column::YourSetting | Column::Suggests | Column::Blade | Column::Confidence
                    );
                    if export && none && value {
                        card(&l, c.label(), text::EXPORT_NO_VALUES, None, false);
                    }
                    if badge {
                        let b = ui.add(
                            egui::Label::new(
                                RichText::new(text::YOURS)
                                    .font(metrics::caption())
                                    .color(t.text_dim),
                            )
                            .selectable(false),
                        );
                        card(&b, text::YOURS, text::YOURS_HINT, None, false);
                    }
                    if c == Column::Suggests
                        && let Some(why) = list::clip_text(row, conv)
                    {
                        let tex = icons::texture(ui.ctx(), Icon::Warning, metrics::ICON_SMALL);
                        let w = ui.add(
                            egui::Image::from_texture(egui::load::SizedTexture::new(
                                tex.id(),
                                Vec2::splat(metrics::ICON_SMALL),
                            ))
                            .tint(t.warn)
                            .sense(Sense::hover()),
                        );
                        w.widget_info(|| {
                            egui::WidgetInfo::labeled(egui::Role::Image, true, text::CLIP_TITLE)
                        });
                        card(&w, text::CLIP_TITLE, &why, None, false);
                    }
                });
            }
        },
    );
    r
}

/// The graph view in the rest of `ui`: the selected and the pinned
/// material's marks over every type's envelope. Returns the material a
/// click selected.
fn graph_ui(
    ui: &mut Ui,
    st: &mut MaterialsWindowState,
    f: &Frame,
    t: &Tokens,
    out: &mut Vec<Do>,
) -> Option<String> {
    let searching = !st.query.trim().is_empty()
        || st.type_filter.is_some()
        || st.brand_filter.is_some()
        || st.shown != materials::Shown::Everything;
    let matching = searching.then(|| {
        st.cache
            .rows
            .iter()
            .map(|r| r.type_id.clone())
            .collect::<std::collections::BTreeSet<_>>()
    });
    let mut shown: Vec<&Detail> = Vec::new();
    if let Some(d) = st.cache.detail.as_ref().and_then(|d| d.detail.as_ref()) {
        shown.push(d);
    }
    if let Some((_, Some(d))) = &st.cache.pinned
        && st.pinned.as_deref() == Some(d.material.id.as_str())
    {
        shown.push(d);
    }
    // The envelopes come with the next frame after switching to the
    // graph: fit the view to them, not to the marks alone.
    let Some((_, envelopes)) = st.cache.envelopes.as_ref() else {
        ui.ctx().request_repaint();
        return None;
    };
    let input = graph::Input {
        envelopes,
        type_names: &f.types,
        shown,
        pinned: st.pinned.as_deref(),
        matching,
        conv: st.cache.conv.as_ref(),
        units: if f.export { Units::GramsMmS } else { st.units },
        export: f.export,
        machine: f.machine.as_ref(),
        machine_name: &f.machine_name,
    };
    graph::show(ui, &mut st.graph, &input, t, out)
}

/// The list with its heads, or the graph.
pub(super) fn table_ui(
    ui: &mut Ui,
    st: &mut MaterialsWindowState,
    s: &Shown,
    t: &Tokens,
    out: &mut Vec<Do>,
) {
    let f = &s.frame;
    let home = s.job.is_none();
    let units = if f.export { Units::GramsMmS } else { st.units };
    let stroke = egui::Stroke::new(metrics::HAIRLINE, t.border);
    if st.view == View::Graph {
        if let Some(id) = graph_ui(ui, st, f, t, out) {
            st.selected = Some(id);
        }
        return;
    }
    let cols = list::visible_columns(ui.available_width());
    st.columns = cols.to_vec();
    heads(ui, st, cols, t);
    let line = ui.cursor().top();
    ui.painter().hline(ui.max_rect().x_range(), line, stroke);
    if st.cache.rows.is_empty() {
        ui.add_space(metrics::SPACE_8);
        ui.label(RichText::new(text::NO_ROWS).color(t.text_dim));
        return;
    }
    let mut area = egui::ScrollArea::vertical()
        .id_salt("flatcraft-materials-rows")
        .auto_shrink([false, false]);
    if std::mem::take(&mut st.scroll_to_selected)
        && let Some(i) = st
            .selected
            .as_ref()
            .and_then(|id| st.cache.rows.iter().position(|r| &r.id == id))
        && !st.drawn.contains(&i)
    {
        area = area.vertical_scroll_offset(i as f32 * ROW_H);
    }
    let conv = st.cache.conv.clone();
    let rows = std::mem::take(&mut st.cache.rows);
    // No room between rows, set before `show_rows`: it
    // counts a row as ROW_H plus this spacing, so the
    // rows it draws and the scroll offset above stay on
    // the rows.
    ui.spacing_mut().item_spacing.y = 0.0;
    area.show_rows(ui, ROW_H, rows.len(), |ui, range| {
        st.drawn = range.clone();
        for row in &rows[range] {
            let on = st.selected.as_deref() == Some(row.id.as_str());
            let r = ui
                .push_id(&row.id, |ui| {
                    row_ui(
                        ui,
                        row,
                        cols,
                        units,
                        conv.as_ref(),
                        on,
                        if home {
                            text::row_hint_away(f.workspace)
                        } else {
                            text::ROW_HINT
                        },
                        f.export,
                        t,
                    )
                })
                .inner;
            if r.clicked() {
                st.selected = Some(row.id.clone());
            }
            if r.double_clicked() && !home {
                out.push(Do::Use(row.id.clone()));
            }
        }
    });
    st.cache.rows = rows;
}

/// The details of the selected material, or the line that asks for one.
pub(super) fn details_ui(
    ui: &mut Ui,
    st: &mut MaterialsWindowState,
    s: &Shown,
    t: &Tokens,
    out: &mut Vec<Do>,
) {
    let f = &s.frame;
    let data = st.cache.detail.take();
    match data.as_ref().and_then(|d| Some((d, d.detail.as_ref()?))) {
        None => {
            ui.add(egui::Label::new(RichText::new(text::PICK_ONE).color(t.text_dim)).wrap());
        }
        Some((d, detail)) => {
            let conv = st.cache.conv.clone();
            let p = Panel {
                detail,
                type_name: &d.type_name,
                canonical: &d.canonical,
                narrow: d.narrow,
                linked: &d.linked,
                machine: f.machine.as_ref(),
                machine_name: &f.machine_name,
                export: f.export,
                conv: conv.as_ref(),
                units: if f.export { Units::GramsMmS } else { st.units },
                save_cut_why: &d.save_cut_why,
                offer: d.offer.as_ref(),
                can_link: d.can_link,
                driven: f.driven,
                is_default: f.default_material == detail.material.id,
                force_range: f.force_range,
                job: s.job.as_ref(),
                no_job: text::no_job_why(f.workspace),
                ladder_why: s.ladder_why.as_deref(),
                rooms: s.rooms,
            };
            egui::ScrollArea::vertical()
                .id_salt("flatcraft-materials-detail")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    detail::detail_panel(ui, &p, &mut st.notes, &mut st.pinned, t, out);
                });
        }
    }
    st.cache.detail = data;
}

/// Up and Down move the pick, Enter uses it; only in the list.
pub(super) fn list_keys(
    ctx: &egui::Context,
    st: &mut MaterialsWindowState,
    s: &Shown,
    out: &mut Vec<Do>,
) {
    if st.view != View::List {
        return;
    }
    let at = st
        .selected
        .as_ref()
        .and_then(|id| st.cache.rows.iter().position(|r| &r.id == id));
    let n = st.cache.rows.len();
    let moved = if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown)) {
        Some(at.map_or(0, |i| (i + 1).min(n.saturating_sub(1))))
    } else if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp)) {
        Some(at.map_or(0, |i| i.saturating_sub(1)))
    } else {
        None
    };
    if let Some(i) = moved.filter(|_| n > 0) {
        st.selected = Some(st.cache.rows[i].id.clone());
        st.scroll_to_selected = true;
        ctx.request_repaint();
    }
    if s.job.is_some()
        && let Some(id) = at.map(|i| st.cache.rows[i].id.clone())
        && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Enter))
    {
        out.push(Do::Use(id));
    }
}
