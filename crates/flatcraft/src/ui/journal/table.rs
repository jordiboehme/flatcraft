//! The table of the Journal: the column heads, the rows with their
//! pictures, and the lines that say why there are none.

use std::path::Path;
use std::sync::Arc;

use egui::{Align, Layout, Rect, RichText, Sense, Ui, Vec2, pos2, vec2};
use flatcraft_engine::cutlog::{self, CutEntry};
use flatcraft_engine::journal::{self as log_view, Sort, SortBy};

use super::detail::{design_name, job_name, not_rated_why};
use super::{
    COL_DOCUMENT, COL_END, COL_MACHINE, COL_MATERIAL, COL_RATING, COL_WHEN, EMPTY, FAILED_READ,
    JournalState, LOADING, NO_REMOVED, NONE_MATCH, PARTLY_READ, PARTLY_READ_LEAD, ROW_H, SORT_CARD,
    SORTED_DOWN, SORTED_UP, end_of, listed, recipe_line, table_id,
};
use crate::ui::frame::FrameCx;
use crate::ui::groups::card;
use crate::ui::icons::{self, Icon};
use crate::ui::job_picture::{self, OnePicture, Picture};
use crate::ui::jobs::tree::CUT_AGAIN_MARK;
use crate::ui::picks::{Picks, pickable_row_with};
use crate::ui::theme::Tokens;
use crate::ui::{Workspace, jobs, metrics, outcome};

/// The columns (fixed sizes, see docs/design/ui-rules.md). Each holds the
/// room before its text ([`GAP`]).
const WHEN_W: f32 = 128.0;
const DOC_W: f32 = 176.0;
const MACHINE_W: f32 = 128.0;
const MATERIAL_W: f32 = 144.0;
const END_W: f32 = 136.0;
const RATING_W: f32 = 88.0;
/// The thumbnail, a square.
const THUMB: f32 = metrics::ROW;
/// The room before a column's text.
const GAP: f32 = metrics::SPACE_8;

/// The narrowest the table gets beside the Details panel: every column
/// but Machine and Material, whole.
pub const MIN_W: f32 = THUMB + WHEN_W + DOC_W + END_W + RATING_W + 2.0 * metrics::WINDOW_PAD;

/// The widths of the columns that change with the room: Document takes
/// what the others leave; Material, then Machine, give way when Document
/// would get less than [`DOC_W`].
#[derive(Debug, Clone, Copy, PartialEq)]
struct Cols {
    doc: f32,
    machine: Option<f32>,
    material: Option<f32>,
}

fn columns(width: f32) -> Cols {
    let fixed = THUMB + WHEN_W + END_W + RATING_W;
    // Half a point of slack for a table drawn at exactly that width.
    let fits = |others: f32| width - fixed - others + 0.5 >= DOC_W;
    let material = fits(MACHINE_W + MATERIAL_W);
    let machine = material || fits(MACHINE_W);
    let others = if material { MATERIAL_W } else { 0.0 } + if machine { MACHINE_W } else { 0.0 };
    Cols {
        doc: (width - fixed - others).max(0.0),
        machine: machine.then_some(MACHINE_W),
        material: material.then_some(MATERIAL_W),
    }
}

/// The local date and time of a cut log time in the list, like "18 Dec
/// 2026, 14:05" ([`sent_text`] without the weekday); a text that is not
/// a time shows as it is.
pub fn list_when(date: &str, tz: &jiff::tz::TimeZone) -> String {
    date.parse::<jiff::Timestamp>().map_or_else(
        |_| date.to_string(),
        |ts| tz.to_datetime(ts).strftime("%-d %b %Y, %H:%M").to_string(),
    )
}

/// A cell of `w` points in a row: it keeps its whole width whatever its
/// content, so the heads and the cells of every row line up. Its content starts [`GAP`] in.
fn cell<R>(ui: &mut Ui, w: f32, add: impl FnOnce(&mut Ui) -> R) -> R {
    ui.allocate_ui_with_layout(vec2(w, ROW_H), Layout::left_to_right(Align::Center), |ui| {
        ui.set_width(w);
        ui.set_clip_rect(ui.max_rect().intersect(ui.clip_rect()));
        ui.add_space(GAP);
        add(ui)
    })
    .inner
}

/// A text in a cell, cut short with "..." when it is too long.
fn text(ui: &mut Ui, text: RichText) -> egui::Response {
    // Not selectable: a click goes to the row and picks it.
    ui.add(egui::Label::new(text).selectable(false).truncate())
}

/// The column heads: a click sorts by the column, a second click turns
/// the order around. The sorted column shows a chevron, down (newest or
/// Z first) or the same chevron upside down (ascending).
fn heads(ui: &mut Ui, t: &Tokens, cols: Cols, sort: &mut Sort) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        let (_, _) = ui.allocate_exact_size(vec2(THUMB, ROW_H), Sense::hover());
        let mut add = |ui: &mut Ui, head: &str, by: SortBy, w: f32| {
            cell(ui, w, |ui| {
                let caption = |s: &str| RichText::new(s).font(metrics::caption()).color(t.text_dim);
                let r = ui.add(egui::Button::new(caption(head)).frame(false));
                card(&r, head, SORT_CARD, None, false);
                if sort.by == by {
                    ui.add_space(metrics::SPACE_4);
                    sort_mark(ui, t, sort.descending);
                }
                if r.clicked() {
                    *sort = if sort.by == by {
                        Sort {
                            by,
                            descending: !sort.descending,
                        }
                    } else {
                        // Newest first, A to Z, and the rest from the top.
                        Sort {
                            by,
                            descending: by == SortBy::When,
                        }
                    };
                }
            });
        };
        add(ui, COL_WHEN, SortBy::When, WHEN_W);
        add(ui, COL_DOCUMENT, SortBy::Document, cols.doc);
        if let Some(w) = cols.machine {
            add(ui, COL_MACHINE, SortBy::Machine, w);
        }
        if let Some(w) = cols.material {
            add(ui, COL_MATERIAL, SortBy::Material, w);
        }
        add(ui, COL_END, SortBy::End, END_W);
        add(ui, COL_RATING, SortBy::Rating, RATING_W);
    });
}

/// The chevron of the sorted column: Lucide's chevron-down, small and
/// dimmed, drawn upside down for ascending.
fn sort_mark(ui: &mut Ui, t: &Tokens, descending: bool) {
    let tex = icons::texture_colored(ui.ctx(), Icon::ChevronDown, metrics::ICON_SMALL, t.text_dim);
    let uv = if descending {
        Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0))
    } else {
        Rect::from_min_max(pos2(0.0, 1.0), pos2(1.0, 0.0))
    };
    let name = if descending { SORTED_DOWN } else { SORTED_UP };
    let r = ui.add(
        egui::Image::from_texture(egui::load::SizedTexture::new(
            tex.id(),
            Vec2::splat(metrics::ICON_SMALL),
        ))
        .uv(uv),
    );
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, name));
}

/// One row of the list. A `picked` row stands on the selection fill:
/// its dimmed and amber texts draw in `text` there, so they keep 4.5:1.
/// The mouse on its `picture` shows it large, read into `large`.
#[expect(clippy::too_many_arguments, reason = "the parts of a row")]
fn row_ui(
    ui: &mut Ui,
    t: &Tokens,
    (picture, large): (Option<Picture>, &mut OnePicture),
    config_dir: &Path,
    e: &CutEntry,
    cols: Cols,
    tz: &jiff::tz::TimeZone,
    picked: bool,
) {
    let dim = if picked { t.text } else { t.text_dim };
    let design = design_name(e);
    // Drawn into the row's own left-to-right space (`pickable_row`).
    {
        ui.spacing_mut().item_spacing.x = 0.0;
        ui.allocate_ui_with_layout(
            vec2(THUMB, ROW_H),
            Layout::left_to_right(Align::Center),
            |ui| {
                let r = jobs::picture(ui, t, picture.as_ref(), &design);
                if let (Some(small), Some(file)) = (&picture, cutlog::thumbnail_path(config_dir, e))
                {
                    let row = Rect::from_center_size(r.rect.center(), vec2(THUMB, ROW_H));
                    let key = file.to_string_lossy().into_owned();
                    let source = || job_picture::Source::File(file);
                    let large = (large, key.as_str());
                    job_picture::hover_card(&r, row, large, small, source, &design, t);
                }
            },
        );
        cell(ui, WHEN_W, |ui| {
            text(ui, RichText::new(list_when(&e.date, tz)).color(dim));
        });
        cell(ui, cols.doc, |ui| match under(e) {
            Some(second) => two_lines(
                ui,
                t,
                &job_name(e),
                &second,
                e.again_of.is_some() && !e.is_saved_file(),
                dim,
            ),
            None => {
                text(ui, RichText::new(&design).color(t.text).strong());
            }
        });
        if let Some(w) = cols.machine {
            cell(ui, w, |ui| {
                text(ui, RichText::new(log_view::machine_name(e)).color(dim));
            });
        }
        if let Some(w) = cols.material {
            cell(ui, w, |ui| {
                text(ui, RichText::new(&e.material).color(dim));
            });
        }
        cell(ui, END_W, |ui| {
            let (word, ink, what) = end_of(e, t);
            let ink = if picked { t.text } else { ink };
            let r = text(ui, RichText::new(word).color(ink));
            if let Some(what) = what {
                card(&r, word, &what, None, false);
            }
        });
        cell(ui, RATING_W, |ui| match outcome::rating_word(e) {
            Some(word) => {
                let r = text(ui, RichText::new(word).color(t.text));
                card(&r, word, &outcome::rating_card(e), None, false);
            }
            None => {
                let r = text(ui, RichText::new(jobs::NOT_RATED).color(dim));
                // An entry without its end (0.1.0) shows Done: its card
                // says why 0.1.0 jobs are not rated, not that it did not
                // finish.
                if let Some(why) = not_rated_why(e) {
                    let why = crate::ui::groups::by_sentence(why);
                    card(&r, jobs::NOT_RATED, &why, None, false);
                }
            }
        });
    }
}

/// The line under the job's name in its row: "Recipe of Fox" for a recipe,
/// "run again" for a repeated job, or both.
fn under(e: &CutEntry) -> Option<String> {
    let recipe = e
        .recipe
        .as_ref()
        .map(|name| recipe_line(name, &design_name(e)));
    let again = e.again_of.as_ref().filter(|_| !e.is_saved_file());
    let again = again.map(|_| CUT_AGAIN_MARK.to_string());
    match (recipe, again) {
        (Some(recipe), Some(again)) => Some(format!("{recipe}, {again}")),
        (recipe, again) => recipe.or(again),
    }
}

/// The name of the row of `e` for a screen reader: what the row says of the
/// job, when it was sent and how it ended.
fn row_name(t: &Tokens, e: &CutEntry, tz: &jiff::tz::TimeZone) -> String {
    let mut parts = vec![job_name(e)];
    parts.extend(under(e));
    parts.push(list_when(&e.date, tz));
    parts.push(end_of(e, t).0.to_string());
    parts.join(", ")
}

/// `line` with its name cut short so that "run again" at its end still fits
/// into `room`, at least while a letter of the name does.
fn short_name(ui: &Ui, line: &str, room: f32) -> String {
    let width = |text: String| {
        let ink = egui::Color32::PLACEHOLDER;
        let galley = ui.painter().layout_no_wrap(text, metrics::caption(), ink);
        galley.size().x
    };
    let mark = format!(", {CUT_AGAIN_MARK}");
    let Some(name) = line.strip_suffix(&mark) else {
        return line.to_string();
    };
    if width(line.to_string()) <= room {
        return line.to_string();
    }
    let room = room - width(format!("\u{2026}{mark}"));
    let mut end = 0;
    for (at, c) in name.char_indices() {
        let next = at + c.len_utf8();
        if width(name[..next].to_string()) > room {
            break;
        }
        end = next;
    }
    format!("{}\u{2026}{mark}", name[..end].trim_end())
}

/// A Document cell of two lines, centred in the row: the job's name, and
/// `second` under it, small and in `dim`. Of a repeated job (`again`) the
/// second line keeps its end.
fn two_lines(ui: &mut Ui, t: &Tokens, first: &str, second: &str, again: bool, dim: egui::Color32) {
    let lines =
        metrics::line_height(ui, &metrics::body()) + metrics::line_height(ui, &metrics::caption());
    let room = ((ui.available_height() - lines) / 2.0).max(0.0);
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        ui.add_space(room);
        text(ui, RichText::new(first).color(t.text).strong());
        let small = |s: &str| RichText::new(s).font(metrics::caption()).color(dim);
        let shown = if again {
            short_name(ui, second, ui.available_width())
        } else {
            second.to_string()
        };
        let r = text(ui, small(&shown));
        if shown != second {
            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, second));
            r.on_hover_text(second);
        }
    });
}

/// The main view of the Journal: the table on the `panel` fill, and above
/// it a line when some of the journal was skipped.
pub fn view(ui: &mut Ui, cx: &mut FrameCx<'_>) {
    let t = cx.app.tokens;
    let st = &mut cx.app.ui.journal;
    let frame = egui::Frame::new()
        .fill(t.panel)
        .inner_margin(egui::Margin::symmetric(
            metrics::WINDOW_PAD as i8,
            metrics::SPACE_8 as i8,
        ));
    let drawn = egui::CentralPanel::default().frame(frame).show(ui, |ui| {
        let skipped = st.log.as_ref().map(|l| l.plain_diagnostics.as_slice());
        if let Some(skipped) = skipped.filter(|s| !s.is_empty()) {
            let r = ui.label(RichText::new(PARTLY_READ).color(t.text_dim));
            let what = format!("{PARTLY_READ_LEAD}\n{}", skipped.join("\n"));
            card(
                &r,
                PARTLY_READ,
                &crate::ui::groups::kept(&what),
                None,
                false,
            );
        }
        show(ui, &t, st, &jiff::tz::TimeZone::system());
    });
    st.rect = Some(drawn.response.rect);
}

/// The table: the column heads, then the rows, or the line that says why
/// there are none.
fn show(ui: &mut Ui, t: &Tokens, st: &mut JournalState, tz: &jiff::tz::TimeZone) {
    let room = ui.max_rect();
    let cols = columns(room.width());
    let stroke = egui::Stroke::new(metrics::HAIRLINE, t.border);
    heads(ui, t, cols, &mut st.filters.sort);
    let line = ui.cursor().top();
    ui.painter().hline(room.x_range(), line, stroke);
    let Some(log) = st.log.clone() else {
        let say = if st.failed { FAILED_READ } else { LOADING };
        ui.add_space(metrics::SPACE_8);
        ui.label(RichText::new(say).color(t.text_dim));
        return;
    };
    if st.shown.is_empty() {
        let say = match (st.listable, st.filters.removed) {
            (0, true) => NO_REMOVED,
            (0, false) => EMPTY,
            _ => NONE_MATCH,
        };
        ui.add_space(metrics::SPACE_8);
        ui.label(RichText::new(say).color(t.text_dim));
        return;
    }
    // No room between rows, set before `show_rows`: it
    // counts a row as ROW_H plus this spacing.
    ui.spacing_mut().item_spacing.y = 0.0;
    let shown = Arc::clone(&st.shown);
    // The list the rows were built from: the toggle may
    // have changed above, and the rows follow next frame.
    let built_removed = st.built.as_ref().is_some_and(|b| b.2.removed);
    let list = listed(&log, built_removed);
    // One control for Tab: with the focus the arrows are the table's.
    let rows = ui.available_rect_before_wrap();
    let focus = ui.interact(rows, table_id(), Sense::focusable_noninteractive());
    focus.widget_info(|| {
        egui::WidgetInfo::labeled(egui::Role::ListBox, true, Workspace::Journal.name())
    });
    if focus.has_focus() {
        let arrows = egui::EventFilter {
            vertical_arrows: true,
            ..Default::default()
        };
        ui.memory_mut(|m| m.set_focus_lock_filter(focus.id, arrows));
    }
    let ids = Arc::clone(&st.ids);
    let order = || ids.to_vec();
    let mut clicked = false;
    let mut area = egui::ScrollArea::vertical()
        .id_salt("flatcraft-journal-rows")
        .auto_shrink([false, false]);
    if st.view.is_some_and(|(.., rows)| rows != shown.len()) {
        // egui springs back from an offset beyond the rows it drew last: with
        // others the table scrolls in the next frame.
        if st.scroll_to.is_some() {
            ui.ctx().request_repaint();
        }
    } else if let Some(offset) = st.scroll_to.take().and_then(|to| st.offset_for(&to)) {
        area = area.vertical_scroll_offset(offset);
    }
    let shown_area = area.show_rows(ui, ROW_H, shown.len(), |ui, range| {
        for &i in &shown[range.clone()] {
            let e = &list[i];
            let dir = &st.config_dir;
            let small = st.thumbs.get(&e.id, || cutlog::thumbnail_path(dir, e));
            let pictures = (small, &mut st.large);
            let mut picks = Picks {
                selected: &mut st.picked,
                anchor: &mut st.anchor,
            };
            let name = row_name(t, e, tz);
            let row = ui.push_id(&e.id, |ui| {
                pickable_row_with(
                    ui,
                    ROW_H,
                    e.id.clone(),
                    &name,
                    &mut picks,
                    &order,
                    None,
                    |ui, on| row_ui(ui, t, pictures, dir, e, cols, tz, on),
                )
            });
            clicked |= row.inner;
        }
        st.thumbs.ask(ui.ctx());
        st.keep_thumbs_near(range);
    });
    if focus.has_focus() {
        let ring = ui.visuals().selection.stroke;
        ui.painter()
            .rect_stroke(rows, t.radius, ring, egui::StrokeKind::Inside);
    }
    if clicked {
        st.list_picks();
        st.look_again();
        ui.ctx().request_repaint();
    }
    st.view = Some((
        shown_area.state.clamped_offset().y,
        shown_area.inner_rect.height(),
        shown.len(),
    ));
}
