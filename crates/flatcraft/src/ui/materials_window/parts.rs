//! The parts Materials is drawn from: the main view ([`view`]) with the
//! list or the graph ([`table_ui`]) and the line at its foot, the details
//! ([`details_ui`]) and the keys of the list ([`list_keys`]). They only
//! draw from [`Shown`] and collect what the person asked for ([`Do`]).

use egui::{Align, Layout, Rect, RichText, Sense, Ui, Vec2, pos2, vec2};
use flatcraft_engine::materials::{self, Detail, Row};

use super::detail::{self, Panel};
use super::list::{self, Column, Conv, Units};
use super::{Do, Frame, MaterialsWindowState, Shown, View, graph, text};
use crate::ui::Workspace;
use crate::ui::frame::FrameCx;
use crate::ui::groups::card;
use crate::ui::icons::{self, Icon};
use crate::ui::metrics;
use crate::ui::theme::Tokens;

/// The height of a row of the list.
const ROW_H: f32 = metrics::ROW;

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

/// A text in a cell, cut short with "..." when it is too long. The cell has a
/// card with all of it then ([`too_long`]), so egui's own hover text stays
/// away: it would hide the card.
fn label(ui: &mut Ui, text: RichText) -> egui::Response {
    ui.add(
        egui::Label::new(text)
            .truncate()
            .show_tooltip_when_elided(false)
            .selectable(false),
    )
}

/// Whether [`label`] cuts `text` short in the room `ui` has.
fn too_long(ui: &Ui, text: &str) -> bool {
    let font = egui::TextStyle::Body.resolve(ui.style());
    let all = (ui.painter()).layout_no_wrap(text.to_string(), font, ui.visuals().text_color());
    all.size().x > ui.available_width()
}

/// The column heads: a click sorts, a second click reverses.
fn heads(ui: &mut Ui, st: &mut MaterialsWindowState, cols: &[Column], t: &Tokens) {
    let width = ui.available_width();
    ui.horizontal(|ui| {
        for &c in cols {
            cell(ui, list::column_width(c, cols, width), |ui| {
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
                    &crate::ui::groups::with_more(c.hint(), text::SORT_HINT),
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
    ui.scope_builder(
        egui::UiBuilder::new()
            .max_rect(rect)
            .layout(Layout::left_to_right(Align::Center)),
        |ui| {
            for &c in cols {
                cell(ui, list::column_width(c, cols, rect.width()), |ui| {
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
                    let (l, cut) = ui
                        .scope(|ui| {
                            ui.set_max_width(ui.available_width() - room);
                            let cut = too_long(ui, &shown);
                            (label(ui, RichText::new(&shown).color(ink)), cut)
                        })
                        .inner;
                    let value = matches!(
                        c,
                        Column::YourSetting | Column::Suggests | Column::Blade | Column::Confidence
                    );
                    if export && none && value {
                        card(&l, c.label(), text::EXPORT_NO_VALUES, None, false);
                    }
                    if let Some(name) = &row.blade
                        && !none
                        && value
                    {
                        card(
                            &l,
                            &text::for_blade(name),
                            text::FOR_BLADE_HINT,
                            None,
                            false,
                        );
                    }
                    if cut {
                        card(&l, &shown, hint, None, false);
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
    // After the cells: only the first card of a place shows, and a cell knows
    // more than its row.
    card(&r, &name, hint, None, false);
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
    if let Some(d) = st.cache.detail.as_ref().and_then(|d| d.detail.as_deref()) {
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
        type_names: &f.lists.types,
        shown,
        pinned: st.pinned.as_deref(),
        matching,
        conv: st.cache.conv.as_ref(),
        units: f.units(st.units),
        export: f.export,
        machine: f.machine.as_ref(),
        machine_name: &f.machine_name,
    };
    graph::show(ui, &mut st.graph, &input, t, out)
}

/// The way back to `place`, and beside it what a material goes on
/// (`target`), or that the person only looks around.
fn target_ui(ui: &mut Ui, place: Workspace, target: Option<&str>, t: &Tokens, out: &mut Vec<Do>) {
    ui.spacing_mut().item_spacing.x = metrics::SPACE_12;
    let back = text::back(place);
    let r = ui.button(&back);
    card(&r, &back, text::back_hint(place), None, false);
    if r.clicked() {
        out.push(Do::Back);
    }
    let (line, ink, hint) = match target {
        Some(target) => (text::target_line(target), t.text, text::TARGET_HINT),
        None => (text::LOOKING.to_string(), t.text_dim, text::LOOKING_HINT),
    };
    // Its card has the whole line, so egui's own hover text stays away.
    let r = ui.add(
        egui::Label::new(RichText::new(&line).color(ink))
            .truncate()
            .show_tooltip_when_elided(false)
            .selectable(false),
    );
    card(&r, &line, hint, None, false);
}

/// The main view: what a material goes on and the way back, the list or the
/// graph, and at its foot what the database holds.
pub(crate) fn view(ui: &mut Ui, cx: &mut FrameCx<'_>) {
    let t = cx.app.tokens;
    let place = cx.app.ui.place;
    let st = &mut cx.app.ui.materials;
    let frame = egui::Frame::new()
        .fill(t.panel)
        .inner_margin(egui::Margin::symmetric(
            metrics::WINDOW_PAD as i8,
            metrics::SPACE_8 as i8,
        ));
    let drawn = egui::CentralPanel::default().frame(frame).show(ui, |ui| {
        // Taken for the drawing: the parts write into the rest of the state.
        let Some(now) = st.drawn_from.take() else {
            return;
        };
        let room = ui.max_rect();
        let head = Rect::from_min_size(room.min, vec2(room.width(), metrics::ROW));
        let foot = Rect::from_min_max(pos2(room.left(), room.bottom() - metrics::ROW), room.max);
        let table = Rect::from_min_max(
            pos2(room.left(), head.bottom() + metrics::SPACE_4),
            pos2(room.right(), foot.top()),
        );
        let mut asked = Vec::new();
        ui.scope_builder(
            egui::UiBuilder::new()
                .max_rect(head)
                .layout(Layout::left_to_right(Align::Center)),
            |ui| target_ui(ui, place, now.0.target.as_deref(), &t, &mut asked),
        );
        ui.scope_builder(
            egui::UiBuilder::new()
                .max_rect(table)
                .layout(Layout::top_down(Align::Min)),
            |ui| {
                ui.set_clip_rect(table.intersect(ui.clip_rect()));
                table_ui(ui, st, &now.0, &t, &mut asked);
            },
        );
        let line = egui::Stroke::new(metrics::HAIRLINE, t.border);
        ui.painter().hline(foot.x_range(), foot.top(), line);
        ui.scope_builder(
            egui::UiBuilder::new()
                .max_rect(foot)
                .layout(Layout::left_to_right(Align::Center)),
            |ui| {
                let (types, products, reports, own) = now.0.frame.lists.counts;
                let line = text::footer(types, products, reports, own);
                let r = label(ui, RichText::new(line).color(t.text_dim));
                card(&r, text::TITLE, text::FOOTER_HINT, None, false);
            },
        );
        st.asked.extend(asked);
        st.drawn_from = Some(now);
    });
    st.rect = Some(drawn.response.rect);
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
    let hint = match (&s.job, &s.target) {
        (Some(_), _) => text::ROW_HINT,
        (None, Some(_)) => text::ROW_HINT_NO_MACHINE,
        (None, None) => text::ROW_HINT_HOME,
    };
    let units = f.units(st.units);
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
    {
        // Whole in view, it stays where it is; else it goes to the top.
        let top = i as f32 * ROW_H;
        let end = st.scrolled + ui.available_height();
        if top < st.scrolled || top + ROW_H > end {
            area = area.vertical_scroll_offset(top);
        }
    }
    let conv = st.cache.conv.clone();
    let rows = std::mem::take(&mut st.cache.rows);
    // No room between rows, set before `show_rows`: it
    // counts a row as ROW_H plus this spacing, so the
    // rows it draws and the scroll offset above stay on
    // the rows.
    ui.spacing_mut().item_spacing.y = 0.0;
    let area = area.show_rows(ui, ROW_H, rows.len(), |ui, range| {
        for row in &rows[range] {
            let on = st.selected.as_deref() == Some(row.id.as_str());
            let r = ui
                .push_id(&row.id, |ui| {
                    row_ui(ui, row, cols, units, conv.as_ref(), on, hint, f.export, t)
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
    st.scrolled = area.state.clamped_offset().y;
    st.cache.rows = rows;
}

/// The details of the selected material, or the line that says why there are
/// none. A click of the mouse on a button in a row of a cut or a linked copy
/// acts on the one that showed at the press, by its id. The second click of a
/// double-click does nothing on these buttons and on those of the job.
pub(super) fn details_ui(
    ui: &mut Ui,
    st: &mut MaterialsWindowState,
    s: &Shown,
    t: &Tokens,
    out: &mut Vec<Do>,
) {
    let f = &s.frame;
    // What the person pressed on is a button the last frame drew, as egui
    // finds it (a little outside of a button counts, too).
    let ctx = ui.ctx().clone();
    let (pressed, released, clicked, again) = ctx.input(|i| {
        let p = &i.pointer;
        let left = egui::PointerButton::Primary;
        // The second click of a double-click, unless the first one is in this
        // very frame.
        let down = |e: &&egui::Event| {
            matches!(e, egui::Event::PointerButton { button, pressed: true, .. } if *button == left)
        };
        let again = (p.button_double_clicked(left) || p.button_triple_clicked(left))
            && i.events.iter().filter(down).count() < 2;
        (p.primary_pressed(), p.primary_released(), p.primary_clicked(), again)
    });
    if pressed {
        let spots = &st.spots;
        let hit = |s: &egui::InteractionSnapshot| {
            spots.iter().find(|x| s.hovered.contains(&x.id)).cloned()
        };
        st.pressed = ctx.interaction_snapshot(hit);
    }
    st.spots.clear();
    let before = out.len();
    let say = st.no_detail();
    let data = st.cache.detail.take();
    match data.as_ref().and_then(|d| Some((d, d.detail.as_deref()?))) {
        None => {
            ui.add(egui::Label::new(RichText::new(say).color(t.text_dim)).wrap());
        }
        Some((d, detail)) => {
            let conv = st.cache.conv.clone();
            let p = Panel {
                detail,
                type_name: &d.type_name,
                canonical: &d.canonical,
                narrow: d.narrow,
                ladder_blade: d.ladder_blade.as_deref(),
                linked: &d.linked,
                machine: f.machine.as_ref(),
                machine_name: &f.machine_name,
                export: f.export,
                conv: conv.as_ref(),
                units: f.units(st.units),
                save_cut_why: &d.save_cut_why,
                offer: d.offer.as_ref(),
                can_link: d.can_link,
                driven: f.driven,
                is_default: f.default_material == detail.material.id,
                force_range: f.force_range,
                job: s.job.as_ref(),
                no_job: s.no_job(),
                ladder_why: s.ladder_why.as_deref(),
                rooms: s.rooms,
                spots: std::cell::RefCell::default(),
            };
            egui::ScrollArea::vertical()
                .id_salt("flatcraft-materials-detail")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    let notes = (&mut st.notes, &mut st.unsaved_notes);
                    detail::detail_panel(ui, &p, notes, &mut st.pinned, t, out);
                });
            st.spots = p.spots.into_inner();
        }
    }
    st.cache.detail = data;
    if !released {
        return;
    }
    let spot = st.pressed.take();
    if again {
        // The first click counted, and what it changed may have put another
        // button under the pointer.
        let asked = out.split_off(before);
        out.extend(asked.into_iter().filter(|a| !a.reads_the_job()));
        return;
    }
    let Some(spot) = spot.filter(|_| clicked) else {
        return;
    };
    if spot.ask.names_its_thing() {
        // It is done when the thing is still there with the same button,
        // wherever that stands now.
        let there = st.spots.iter().any(|s| s.ask == spot.ask);
        out.push(if there { spot.ask } else { Do::Missed });
    } else if !out[before..].iter().any(Do::reads_the_job) {
        // The button went away or dim under the pointer.
        out.push(Do::Missed);
    }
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
