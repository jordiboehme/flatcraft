//! The Journal's bar, right of the workspace tile: a panel as tall as the
//! tile with the search field, the filters, Show removed and Remove.

use egui::Ui;
use flatcraft_engine::journal::{EndKind, Kind, RatingKind};

use super::*;
use crate::ui::groups::card;
use crate::ui::metrics::{self, RIBBON_PAD};
use crate::ui::theme;

/// The names of what it holds, for the switcher's list.
pub const GROUPS: [&str; 2] = ["Find", "Filter"];

/// The tool row (fixed sizes, see docs/design/ui-rules.md): the search
/// field, the combos and the day fields. The row wraps in a small window.
const SEARCH_W: f32 = 200.0;
const WHEN_FILTER_W: f32 = 112.0;
const MACHINE_FILTER_W: f32 = 128.0;
const MATERIAL_FILTER_W: f32 = 128.0;
const END_FILTER_W: f32 = 176.0;
const RATING_FILTER_W: f32 = 104.0;
const KIND_FILTER_W: f32 = 176.0;
const DATE_W: f32 = 96.0;

/// A filter combo named `name`: picks one of `choices` into `value`.
fn combo<T: PartialEq + Clone>(
    ui: &mut Ui,
    name: &str,
    hint: &str,
    width: f32,
    value: &mut T,
    choices: &[(T, String)],
) {
    let shown = choices
        .iter()
        .find(|(v, _)| v == value)
        .map_or("", |(_, n)| n.as_str());
    let r = egui::ComboBox::from_id_salt(("flatcraft-journal-filter", name))
        .selected_text(shown)
        .width(width)
        .truncate()
        .show_ui(ui, |ui| {
            for (v, n) in choices {
                if ui.selectable_label(v == value, n).clicked() {
                    *value = v.clone();
                }
            }
        });
    crate::ui::settings::set_name(ui, &r.response, name);
    card(&r.response, name, hint, None, false);
}

/// A day field named `name` ("From" or "To"), red while its text is not
/// a day.
fn day_field(ui: &mut Ui, t: &Tokens, name: &str, value: &mut String) {
    crate::ui::settings::painted_label(ui, name);
    let bad = day(value).is_err();
    let r = ui.add(
        egui::TextEdit::singleline(value)
            .desired_width(DATE_W)
            .text_color_opt(bad.then_some(t.danger)),
    );
    if bad {
        ui.painter().rect_stroke(
            r.rect,
            t.radius,
            egui::Stroke::new(metrics::HAIRLINE, t.danger),
            egui::StrokeKind::Outside,
        );
    }
    crate::ui::settings::set_name(ui, &r, name);
    card(&r, name, DATE_CARD, bad.then_some(BAD_DATE_CARD), false);
}

/// `values` paired with the words that name them.
fn pick<T>(words: &[&str], values: Vec<T>) -> Vec<(T, String)> {
    values
        .into_iter()
        .zip(words.iter().map(|w| (*w).to_string()))
        .collect()
}

/// The tool row: search, the Recipes toggle, When (and its days),
/// Machine, Material, How it ended, Rating and Kind, the Show removed
/// toggle and Remove (or Put back). It wraps in the bar. `picked` says whether a listed row is picked; returns whether
/// Remove or Put back was clicked.
fn tool_row(
    ui: &mut Ui,
    t: &Tokens,
    f: &mut Filters,
    machines: &[String],
    materials: &[(String, String)],
    picked: bool,
) -> bool {
    let mut act = false;
    ui.horizontal_wrapped(|ui| {
        let r = ui.add(
            egui::TextEdit::singleline(&mut f.text)
                .hint_text(SEARCH_NAME)
                .desired_width(SEARCH_W),
        );
        crate::ui::settings::set_name(ui, &r, SEARCH_NAME);
        card(&r, SEARCH_NAME, SEARCH_CARD, None, false);
        // Framed also while off.
        let r = ui.add(egui::Button::new(RECIPES).selected(f.recipes));
        card(&r, RECIPES, RECIPES_CARD, None, false);
        if r.clicked() {
            f.recipes = !f.recipes;
        }
        let when = pick(
            &WHEN_CHOICES,
            vec![
                WhenPick::Any,
                WhenPick::Today,
                WhenPick::ThisWeek,
                WhenPick::ThisMonth,
                WhenPick::ThisYear,
                WhenPick::Dates,
            ],
        );
        combo(
            ui,
            FILTER_WHEN,
            WHEN_CARD,
            WHEN_FILTER_W,
            &mut f.when,
            &when,
        );
        if f.when == WhenPick::Dates {
            day_field(ui, t, FROM, &mut f.from);
            day_field(ui, t, TO, &mut f.to);
        }
        let machines: Vec<(Option<String>, String)> = std::iter::once((None, ANY_MACHINE.into()))
            .chain(machines.iter().map(|m| (Some(m.clone()), m.clone())))
            .collect();
        combo(
            ui,
            FILTER_MACHINE,
            MACHINE_CARD,
            MACHINE_FILTER_W,
            &mut f.machine,
            &machines,
        );
        let materials: Vec<(Option<String>, String)> = std::iter::once((None, ANY_MATERIAL.into()))
            .chain(
                materials
                    .iter()
                    .map(|(id, n)| (Some(id.clone()), n.clone())),
            )
            .collect();
        combo(
            ui,
            FILTER_MATERIAL,
            MATERIAL_CARD,
            MATERIAL_FILTER_W,
            &mut f.material,
            &materials,
        );
        let ends = pick(
            &END_CHOICES,
            vec![
                None,
                Some(EndKind::Done),
                Some(EndKind::Failed),
                Some(EndKind::Stopped),
                Some(EndKind::CancelledAtPlotter),
            ],
        );
        combo(ui, FILTER_END, END_CARD, END_FILTER_W, &mut f.end, &ends);
        let ratings = pick(
            &RATING_CHOICES,
            vec![
                None,
                Some(RatingKind::Rated),
                Some(RatingKind::NotRated),
                Some(RatingKind::Good),
                Some(RatingKind::NotGood),
            ],
        );
        combo(
            ui,
            FILTER_RATING,
            RATING_CARD,
            RATING_FILTER_W,
            &mut f.rating,
            &ratings,
        );
        let kinds = pick(
            &KIND_CHOICES,
            vec![None, Some(Kind::Designs), Some(Kind::Calibration)],
        );
        combo(
            ui,
            FILTER_KIND,
            KIND_CARD,
            KIND_FILTER_W,
            &mut f.kind,
            &kinds,
        );
        let r = ui.add(egui::Button::new(REMOVED).selected(f.removed));
        card(&r, REMOVED, REMOVED_CARD, None, false);
        if r.clicked() {
            f.removed = !f.removed;
        }
        let (name, hint) = if f.removed {
            (PUT_BACK, PUT_BACK_CARD)
        } else {
            (REMOVE, REMOVE_CARD)
        };
        let r = ui.add_enabled(picked, egui::Button::new(name));
        card(&r, name, hint, (!picked).then_some(NOTHING_PICKED), false);
        act = r.clicked();
    });
    act
}

/// Draws the bar in a frame as tall as the workspace tile. What it changes
/// shows in the table in the same frame ([`before_panels`]); Remove and
/// Put back are done after the frame drew ([`FlatCraftApp::journal_asks`]).
pub fn show(ui: &mut Ui, cx: &mut FrameCx<'_>) {
    theme::tight(ui.style_mut());
    let t = cx.app.tokens;
    let mut full = ui.available_rect_before_wrap();
    full.set_height(metrics::TILE_HEIGHT);
    ui.painter().rect(
        full,
        t.ribbon_radius,
        t.panel,
        egui::Stroke::new(metrics::HAIRLINE, t.border),
        egui::StrokeKind::Inside,
    );
    let st = &mut cx.app.ui.journal;
    let picked = st.picked();
    let was_removed = st.filters.removed;
    let act = ui
        .scope_builder(
            egui::UiBuilder::new()
                .max_rect(full.shrink2(RIBBON_PAD))
                .layout(egui::Layout::top_down(egui::Align::Min)),
            |ui| {
                ui.set_clip_rect(full.intersect(ui.clip_rect()));
                tool_row(
                    ui,
                    &t,
                    &mut st.filters,
                    &st.machines,
                    &st.materials,
                    !picked.is_empty(),
                )
            },
        )
        .inner;
    if act {
        st.asked.push(if was_removed {
            Do::PutBack(picked)
        } else {
            Do::Remove(picked)
        });
    }
    if st.filters.removed != was_removed {
        st.unpick();
    }
    ui.advance_cursor_after_rect(full);
}
