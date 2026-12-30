//! The Journal's bar, right of the workspace tile: a panel as tall as the
//! tile, drawn like the Prepare bar and the Jobs bar (groups with footers,
//! folding through [`collapse::show`]).
//!
//! - Find: the search field over the toggles Recipes and Show removed.
//! - Filter: the time, machine and material combos over how it ended,
//!   rating and kind, a From and a To day while the time is "Dates...",
//!   and Clear filters. Its footer says how many filters are set.
//! - Picked: Remove, or Put back while Show removed is on.
//!
//! Filter gives way first: its combos get narrow, then Picked goes
//! icon-only, then Filter becomes its tile, whose list holds all of it.
//! Find gives way last, and Find and Picked never become tiles.

use egui::{Id, Ui, vec2};
use flatcraft_engine::journal::{EndKind, Kind, RatingKind};

use super::*;
use crate::ui::collapse::{self, Fold, Group, Mode};
use crate::ui::cut_bar::{self, LIST_W, block, label, sized};
use crate::ui::groups::{self, card};
use crate::ui::icons::Icon;
use crate::ui::metrics::{
    self, BUTTON_GAP, COMPACT_HEIGHT, CUT_ROW, CUT_TOOLS_ROW, FIELD_MARGIN, GROUP_GAP, RIBBON_PAD,
};
use crate::ui::settings::set_name;
use crate::ui::theme;

/// The search field, and while Find is folded (docs/design/ui-rules.md).
const SEARCH_W: f32 = 200.0;
const SEARCH_NARROW: f32 = 136.0;
/// The combos' columns: time over how it ended, machine over rating,
/// material over kind; and all of them while Filter is folded.
const FILTER_W: [f32; 3] = [176.0, 128.0, 176.0];
const FILTER_NARROW: f32 = 112.0;
/// A day field.
const DATE_W: f32 = 96.0;

// ---------------------------------------------------------------- groups

/// The groups of the bar, left to right.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum JournalGroup {
    Find,
    Filter,
    Picked,
}

/// The groups in the bar's order.
pub const GROUPS: [JournalGroup; 3] = [
    JournalGroup::Find,
    JournalGroup::Filter,
    JournalGroup::Picked,
];

impl JournalGroup {
    pub fn title(self) -> &'static str {
        match self {
            JournalGroup::Find => "Find",
            JournalGroup::Filter => "Filter",
            JournalGroup::Picked => "Picked",
        }
    }

    pub fn icon(self) -> Icon {
        match self {
            JournalGroup::Find => Icon::Search,
            JournalGroup::Filter => Icon::Filter,
            JournalGroup::Picked => Icon::Delete,
        }
    }

    /// The card of the group's footer and of its tile.
    pub fn card(self) -> &'static str {
        match self {
            JournalGroup::Find => {
                "Finds jobs by their name, material, machine or your notes, and chooses which list you see."
            }
            JournalGroup::Filter => {
                "Shows only some jobs: of a time, a machine, a material, or by how it went."
            }
            JournalGroup::Picked => "What to do with the jobs you picked in the list.",
        }
    }

    /// Its place in the bar's fold order (see the module's text).
    fn fold(self) -> Fold {
        match self {
            JournalGroup::Filter => Fold {
                icons: 1,
                tile: Some(3),
            },
            JournalGroup::Picked => Fold {
                icons: 2,
                tile: None,
            },
            JournalGroup::Find => Fold {
                icons: 4,
                tile: None,
            },
        }
    }

    fn id(self) -> Id {
        Id::unique(("flatcraft-journal-bar-group", self))
    }

    fn draw(self) -> fn(&mut Ui, Mode, &mut BarCx) {
        match self {
            JournalGroup::Find => |ui, m, cx| group(ui, m, JournalGroup::Find, cx),
            JournalGroup::Filter => |ui, m, cx| group(ui, m, JournalGroup::Filter, cx),
            JournalGroup::Picked => |ui, m, cx| group(ui, m, JournalGroup::Picked, cx),
        }
    }
}

/// The id of the bar, for [`collapse::level`].
pub fn bar_id() -> Id {
    Id::unique("flatcraft-journal-bar")
}

/// What the footer or the tile of `g` says, and its accessible name: its
/// title, and at Filter how many of the filters are set, "Filter (2)".
fn title(g: JournalGroup, filters: &Filters) -> String {
    match (g, filters.set()) {
        (JournalGroup::Filter, n @ 1..) => format!("{} ({n})", g.title()),
        _ => g.title().to_string(),
    }
}

// ---------------------------------------------------------------- drawing

/// What the bar draws with and works on.
struct BarCx<'a> {
    t: Tokens,
    filters: &'a mut Filters,
    /// What the Machine and the Material combo list.
    machines: &'a [String],
    materials: &'a [(String, String)],
    /// A listed row is picked.
    picked: bool,
    /// Remove, or Put back, was clicked.
    act: bool,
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
    ui.spacing_mut().item_spacing.x = BUTTON_GAP;
    let st = &mut cx.app.ui.journal;
    let picked = !st.picked().is_empty();
    let was_removed = st.filters.removed;
    let sig = signature(&st.filters);
    let mut bar = BarCx {
        t,
        filters: &mut st.filters,
        machines: &st.machines,
        materials: &st.materials,
        picked,
        act: false,
    };
    ui.scope_builder(
        egui::UiBuilder::new()
            .max_rect(full.shrink2(RIBBON_PAD))
            .layout(egui::Layout::left_to_right(egui::Align::Min)),
        |ui| {
            let groups: Vec<Group<BarCx>> = GROUPS
                .iter()
                .map(|g| Group {
                    title: g.title(),
                    keep: g.fold().tile.is_none(),
                    tile: g
                        .fold()
                        .tile
                        .is_some()
                        .then(|| groups::tile_width(ui, &title(*g, bar.filters))),
                    draw: g.draw(),
                    fold: Some(g.fold()),
                })
                .collect();
            collapse::show(ui, bar_id(), sig, CUT_TOOLS_ROW, &groups, &mut bar);
        },
    );
    if bar.act {
        let picked = st.picked().to_vec();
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

/// What the widths of the groups depend on, besides the window: the day
/// fields, how many filters the footer counts, and Remove or Put back.
fn signature(f: &Filters) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (f.when == WhenPick::Dates, f.set(), f.removed).hash(&mut h);
    h.finish()
}

/// A group: its controls in a row [`CUT_ROW`] tall with its footer under
/// them, or only its tile. The footer and the tile open the same controls
/// as a list.
fn group(ui: &mut Ui, mode: Mode, g: JournalGroup, cx: &mut BarCx) {
    let title = title(g, cx.filters);
    if matches!(mode, Mode::Collapsed | Mode::List) {
        let resp = groups::tile_of(ui, g.id(), g.icon(), &title, CUT_TOOLS_ROW);
        card(&resp, &title, g.card(), None, false);
        list(&resp, g, cx);
        return;
    }
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = GROUP_GAP;
        let top = ui
            .allocate_ui_with_layout(
                vec2(ui.available_width(), CUT_ROW),
                egui::Layout::left_to_right(egui::Align::Min),
                |ui| {
                    ui.set_min_height(CUT_ROW);
                    controls(ui, mode, g, cx);
                },
            )
            .response
            .rect;
        let resp = groups::footer_button(ui, g.id(), &title, top.width());
        card(&resp, &title, g.card(), None, false);
        list(&resp, g, cx);
    });
}

/// The list the footer or the tile `resp` of `g` opens. Find and Filter
/// stay open while the person types and picks there; a click on Remove or
/// Put back does it and closes the list.
fn list(resp: &egui::Response, g: JournalGroup, cx: &mut BarCx) {
    if g == JournalGroup::Picked {
        egui::Popup::menu(resp).style(theme::tight_menu).show(|ui| {
            ui.vertical(|ui| controls(ui, Mode::List, g, cx));
        });
    } else {
        cut_bar::list_popup(resp, |ui| controls(ui, Mode::List, g, cx));
    }
}

fn controls(ui: &mut Ui, mode: Mode, g: JournalGroup, cx: &mut BarCx) {
    ui.spacing_mut().interact_size.y = COMPACT_HEIGHT;
    match g {
        JournalGroup::Find => find(ui, mode, cx),
        JournalGroup::Filter => filter(ui, mode, cx),
        JournalGroup::Picked => act(ui, mode, cx),
    }
}

/// A big button of the bar, or its line in a list; its label goes with
/// `labelled` off.
pub(crate) fn button(
    ui: &mut Ui,
    mode: Mode,
    labelled: bool,
    icon: Icon,
    name: &str,
    on: bool,
) -> egui::Response {
    if mode == Mode::List {
        groups::wide_button(ui, mode, icon, name, on, None)
    } else {
        ui.allocate_ui_with_layout(
            vec2(0.0, CUT_ROW),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                ui.set_min_height(CUT_ROW);
                groups::big_button(ui, icon, name, name, labelled, on, None)
            },
        )
        .inner
    }
}

// ---------------------------------------------------------------- Find

/// A text field `w` wide, as tall as a row of the bar.
pub(crate) fn field(value: &mut String, w: f32) -> egui::TextEdit<'_> {
    egui::TextEdit::singleline(value)
        .margin(egui::Margin::symmetric(
            FIELD_MARGIN.x as i8,
            FIELD_MARGIN.y as i8,
        ))
        .align(egui::Align2::LEFT_CENTER)
        .desired_width(w)
        .min_size(vec2(w, COMPACT_HEIGHT))
}

/// A framed toggle: Recipes, Show removed. It looks pressed while on.
fn toggle(ui: &mut Ui, name: &str, hint: &str, on: &mut bool) {
    let r = ui.add(
        egui::Button::new(name)
            .selected(*on)
            .min_size(vec2(0.0, COMPACT_HEIGHT)),
    );
    card(&r, name, hint, None, false);
    if r.clicked() {
        *on = !*on;
    }
}

/// The search field over the toggles that choose the list.
fn find(ui: &mut Ui, mode: Mode, cx: &mut BarCx) {
    let w = match mode {
        Mode::Full => SEARCH_W,
        Mode::List => ui.available_width(),
        Mode::Icons | Mode::Collapsed => SEARCH_NARROW,
    };
    let f = &mut *cx.filters;
    block(ui, mode, 2, |ui| {
        let r = ui.add(field(&mut f.text, w).hint_text(SEARCH_NAME));
        set_name(ui, &r, SEARCH_NAME);
        card(&r, SEARCH_NAME, SEARCH_CARD, None, false);
        let mut toggles = |ui: &mut Ui| {
            toggle(ui, RECIPES, RECIPES_CARD, &mut f.recipes);
            toggle(ui, REMOVED, REMOVED_CARD, &mut f.removed);
        };
        if mode == Mode::List {
            toggles(ui);
        } else {
            ui.horizontal(toggles);
        }
    });
}

// ---------------------------------------------------------------- Filter

/// The combo `name`, `w` wide: picks one of `choices` into `value`.
fn combo<T: PartialEq + Clone>(
    ui: &mut Ui,
    (name, hint): (&str, &str),
    w: f32,
    value: &mut T,
    choices: &[(T, String)],
) {
    let shown = choices
        .iter()
        .find(|(v, _)| v == value)
        .map_or("", |(_, n)| n.as_str());
    let r = sized(ui, w, |ui| {
        egui::ComboBox::from_id_salt(("flatcraft-journal-filter", name))
            .selected_text(shown)
            .width(w)
            .truncate()
            .show_ui(ui, |ui| {
                for (v, n) in choices {
                    if ui.selectable_label(v == value, n).clicked() {
                        *value = v.clone();
                    }
                }
            })
            .response
    });
    set_name(ui, &r, name);
    card(&r, name, hint, None, false);
}

/// `values` paired with the words that name them.
fn pick<T>(words: &[&str], values: Vec<T>) -> Vec<(T, String)> {
    values
        .into_iter()
        .zip(words.iter().map(|w| (*w).to_string()))
        .collect()
}

/// `any` for no filter, then `values` with their names.
fn or_any<'a>(
    any: &str,
    values: impl Iterator<Item = (&'a String, &'a String)>,
) -> Vec<(Option<String>, String)> {
    std::iter::once((None, any.to_string()))
        .chain(values.map(|(v, n)| (Some(v.clone()), n.clone())))
        .collect()
}

/// The combo of Filter at `i`, in the order of the bar: time, machine,
/// material, how it ended, rating, kind.
fn filter_combo(ui: &mut Ui, i: usize, w: f32, cx: &mut BarCx) {
    let f = &mut *cx.filters;
    let named = NAMES[i];
    match i {
        0 => {
            let values = vec![
                WhenPick::Any,
                WhenPick::Today,
                WhenPick::ThisWeek,
                WhenPick::ThisMonth,
                WhenPick::ThisYear,
                WhenPick::Dates,
            ];
            combo(ui, named, w, &mut f.when, &pick(&WHEN_CHOICES, values));
        }
        1 => {
            let choices = or_any(ANY_MACHINE, cx.machines.iter().map(|m| (m, m)));
            combo(ui, named, w, &mut f.machine, &choices);
        }
        2 => {
            let choices = or_any(ANY_MATERIAL, cx.materials.iter().map(|(id, n)| (id, n)));
            combo(ui, named, w, &mut f.material, &choices);
        }
        3 => {
            let values = vec![
                None,
                Some(EndKind::Done),
                Some(EndKind::Failed),
                Some(EndKind::Stopped),
                Some(EndKind::CancelledAtPlotter),
            ];
            combo(ui, named, w, &mut f.end, &pick(&END_CHOICES, values));
        }
        4 => {
            let values = vec![
                None,
                Some(RatingKind::Rated),
                Some(RatingKind::NotRated),
                Some(RatingKind::Good),
                Some(RatingKind::NotGood),
            ];
            combo(ui, named, w, &mut f.rating, &pick(&RATING_CHOICES, values));
        }
        _ => {
            let values = vec![None, Some(Kind::Designs), Some(Kind::Calibration)];
            combo(ui, named, w, &mut f.kind, &pick(&KIND_CHOICES, values));
        }
    }
}

/// The names and the cards of the combos, in the order of the bar.
const NAMES: [(&str, &str); 6] = [
    (FILTER_WHEN, WHEN_CARD),
    (FILTER_MACHINE, MACHINE_CARD),
    (FILTER_MATERIAL, MATERIAL_CARD),
    (FILTER_END, END_CARD),
    (FILTER_RATING, RATING_CARD),
    (FILTER_KIND, KIND_CARD),
];

/// The day field `name` ("From" or "To") `w` wide, red while its text is
/// not a day.
fn day_field(ui: &mut Ui, t: &Tokens, name: &str, value: &mut String, w: f32) {
    let bad = day(value).is_err();
    let r = ui.add(field(value, w).text_color_opt(bad.then_some(t.danger)));
    if bad {
        ui.painter().rect_stroke(
            r.rect,
            t.radius,
            egui::Stroke::new(metrics::HAIRLINE, t.danger),
            egui::StrokeKind::Outside,
        );
    }
    set_name(ui, &r, name);
    card(&r, name, DATE_CARD, bad.then_some(BAD_DATE_CARD), false);
}

/// A control with its name before it, the names in a column `name_w` wide.
pub(crate) fn named(
    ui: &mut Ui,
    name_w: f32,
    (name, hint): (&str, &str),
    add: impl FnOnce(&mut Ui),
) {
    ui.horizontal(|ui| {
        sized(ui, name_w, |ui| {
            ui.set_min_width(name_w);
            label(ui, name, hint, None);
        });
        add(ui);
    });
}

/// The width of the widest of `names`.
pub(crate) fn widest<'a>(ui: &Ui, names: impl Iterator<Item = &'a str>) -> f32 {
    let font = egui::TextStyle::Body.resolve(ui.style());
    names
        .map(|n| {
            ui.painter()
                .layout_no_wrap(n.to_string(), font.clone(), egui::Color32::PLACEHOLDER)
                .size()
                .x
        })
        .fold(0.0, f32::max)
        .ceil()
}

/// The From and the To day, one per line.
fn days(ui: &mut Ui, name_w: f32, w: f32, cx: &mut BarCx) {
    let t = cx.t;
    let f = &mut *cx.filters;
    for (name, value) in [(FROM, &mut f.from), (TO, &mut f.to)] {
        named(ui, name_w, (name, DATE_CARD), |ui| {
            day_field(ui, &t, name, value, w);
        });
    }
}

/// The six combos in two rows, the day fields and Clear filters; in the
/// list one per line with their names.
fn filter(ui: &mut Ui, mode: Mode, cx: &mut BarCx) {
    let dates = cx.filters.when == WhenPick::Dates;
    if mode == Mode::List {
        let name_w = widest(ui, NAMES.iter().map(|(n, _)| *n));
        let w = LIST_W - name_w - ui.spacing().item_spacing.x;
        block(ui, mode, 1, |ui| {
            for (i, of) in NAMES.into_iter().enumerate() {
                named(ui, name_w, of, |ui| filter_combo(ui, i, w, cx));
                // Under the time they belong to.
                if i == 0 && dates {
                    days(ui, name_w, w, cx);
                }
            }
            clear(ui, mode, cx);
        });
        return;
    }
    let widths = if mode == Mode::Full {
        FILTER_W
    } else {
        [FILTER_NARROW; 3]
    };
    block(ui, mode, 2, |ui| {
        for row in 0..2 {
            ui.horizontal(|ui| {
                for (col, w) in widths.into_iter().enumerate() {
                    filter_combo(ui, row * widths.len() + col, w, cx);
                }
            });
        }
    });
    if dates {
        let name_w = widest(ui, [FROM, TO].into_iter());
        block(ui, mode, 2, |ui| days(ui, name_w, DATE_W, cx));
    }
    clear(ui, mode, cx);
}

/// Clear filters. It keeps its label while the combos are narrow: it is
/// the way back to every job.
fn clear(ui: &mut Ui, mode: Mode, cx: &mut BarCx) {
    let on = cx.filters.hides();
    let r = button(ui, mode, true, Icon::FilterClear, CLEAR_FILTERS, on);
    let why = (!on).then_some(NOTHING_FILTERED);
    card(&r, CLEAR_FILTERS, CLEAR_FILTERS_CARD, why, false);
    if r.clicked() && on {
        cx.filters.clear();
    }
}

// ---------------------------------------------------------------- Picked

/// Remove, or Put back while Show removed is on.
fn act(ui: &mut Ui, mode: Mode, cx: &mut BarCx) {
    let (icon, name, hint) = if cx.filters.removed {
        (Icon::Undo, PUT_BACK, PUT_BACK_CARD)
    } else {
        (Icon::Delete, REMOVE, REMOVE_CARD)
    };
    let r = button(ui, mode, mode == Mode::Full, icon, name, cx.picked);
    let why = (!cx.picked).then_some(NOTHING_PICKED);
    card(&r, name, hint, why, false);
    cx.act |= r.clicked() && cx.picked;
}
