//! The hand picker of the Handwriting section: a button with the name of
//! the hand that opens the list of all hands, each with a sample, and the
//! way to add one. It is the font picker for handwriting and shares its
//! parts ([`picker`]).
//!
//! The samples are the ones of Settings ([`Env::samples`]): each is read or
//! written on a thread when its row shows, and stops when the list closes.
//!
//! Keys: the list opens at the hand it shows; Up, Down, Home and End go
//! through it, Enter picks, Escape closes it.

use egui::{EventFilter, Id, Key, Rect, Response, Sense, Ui, vec2};
use flatcraft_core::handwriting::HandRef;
use flatcraft_engine::handwriting::Ready;
use flatcraft_engine::handwriting::hands::{HandId, HandNow, Hands};

use super::super::settings::set_name;
use super::super::settings_handwriting::samples::{self, Shown};
use super::super::settings_handwriting::{
    ADD, BUILT_IN_BROKEN, BUILT_IN_BROKEN_CARD, Env, OWN_LOST, OWN_LOST_CARD, SAMPLE_WAITS,
    SAMPLE_WRITES,
};
use super::super::theme::Tokens;
use super::super::{groups, metrics};
use super::{blocks, picker};

/// The card of a row.
const ROW_CARD: &str = "Writes with this hand. Nothing changes on the mat before you press Apply.";
/// The card of the way to Settings.
const ADD_CARD: &str = "Opens the page Handwriting in Settings. There you add a hand from a file: your own from Notedown, Gargot or Ductus, or one a friend gave you. Words you typed here stay.";
/// The column of the names.
const NAME_W: f32 = 96.0;

/// What was picked.
pub(super) enum Pick {
    Hand(HandRef),
    /// The way to Settings.
    Add,
}

/// The picker's popup.
fn popup_id() -> Id {
    Id::unique("flatcraft-hand-picker")
}

/// The button of the Hand row, which says `label`, and, while it is open,
/// the list. `current` is the hand it shows, `None` when that is not in the
/// list.
pub(super) fn show(
    ui: &mut Ui,
    hands: &Hands,
    env: &mut Env<'_>,
    label: &str,
    current: Option<&HandRef>,
) -> (Response, Option<Pick>) {
    let id = popup_id();
    let width = metrics::HAND_PICKER_W;
    let shown = picker::show(ui, id, label, width, |ui, just_opened| {
        body(ui, hands, env, current, just_opened)
    });
    let closed = shown.open && !egui::Popup::is_id_open(ui.ctx(), id);
    let to_settings = matches!(shown.picked, Some(Pick::Add));
    if closed && !to_settings && !ui.input(|i| i.pointer.any_click()) {
        // Closed with a key: the keys go on where they were.
        shown.button.request_focus();
    }
    (shown.button, shown.picked)
}

fn body(
    ui: &mut Ui,
    hands: &Hands,
    env: &mut Env<'_>,
    current: Option<&HandRef>,
    just_opened: bool,
) -> Option<Pick> {
    if just_opened {
        env.samples.try_again();
    }
    let t = Tokens::of(ui.visuals());
    let is_current = |h: &HandNow| current.is_some_and(|c| c.id == h.hand.id);
    let row_id = |h: &HandNow| popup_id().with(("hand", &h.hand.id));
    let add_id = popup_id().with("add");
    let mut ids: Vec<Id> = hands.iter().map(row_id).collect();
    ids.push(add_id);
    // Before the rows: one that is clicked with a key loses the keys.
    let at = ui.memory(|m| ids.iter().position(|id| m.has_focus(*id)));

    // The list follows the keys: to a row when they come to it, not on every
    // frame, so the wheel can scroll away from it.
    let seen = popup_id().with("seen");
    let last = ui.data(|d| d.get_temp::<Option<usize>>(seen)).flatten();
    let comes = at.filter(|at| Some(*at) != last);
    ui.data_mut(|d| {
        d.insert_temp(seen, at);
    });

    let mut picked = None;
    let height = (metrics::HAND_ROW * hands.iter().count() as f32).min(metrics::FONT_LIST_H);
    ui.spacing_mut().item_spacing.y = 0.0;
    picker::list(popup_id(), height).show(ui, |ui| {
        for (i, hand) in hands.iter().enumerate() {
            let name = &hand.hand.name;
            let selected = is_current(hand);
            let r = picker::row(ui, row_id(hand), metrics::HAND_ROW, name, selected);
            if comes == Some(i) {
                // Opened: in the middle. Then with a bit of the next row, for
                // the list fades out at its ends.
                match last {
                    None => r.scroll_to_me(Some(egui::Align::Center)),
                    Some(_) => {
                        let more = vec2(0.0, metrics::HAND_ROW / 2.0);
                        ui.scroll_to_rect(r.rect.expand2(more), None);
                    }
                }
            }
            if ui.is_rect_visible(r.rect) {
                let why = inside(ui, env, hand, selected, r.rect, &t);
                groups::card(&r, name, ROW_CARD, why, true);
            }
            if r.clicked() {
                picked = Some(Pick::Hand(hand.hand.clone()));
            }
        }
    });
    ui.add_space(metrics::SPACE_4);
    blocks::rule(ui);
    if add_row(ui, add_id).clicked() {
        picked = Some(Pick::Add);
    }

    // The keys, after the rows: Enter that opened the list picks nothing.
    let to = if just_opened {
        Some(hands.iter().position(is_current).unwrap_or(0))
    } else {
        at.and_then(|at| next(ui, at, ids.len()))
    };
    if let Some(id) = to.and_then(|to| ids.get(to)) {
        ui.memory_mut(|m| m.request_focus(*id));
        ui.ctx().request_repaint();
    } else if let Some(at) = at {
        // Up and Down belong to the list, and there is nothing at its sides.
        let filter = EventFilter {
            vertical_arrows: true,
            horizontal_arrows: true,
            ..EventFilter::default()
        };
        ui.memory_mut(|m| m.set_focus_lock_filter(ids[at], filter));
    }
    picked
}

/// Where a key goes from the row `at` of `n`.
fn next(ui: &Ui, at: usize, n: usize) -> Option<usize> {
    let pressed = |key| ui.input(|i| i.key_pressed(key));
    let to = if pressed(Key::ArrowDown) {
        (at + 1).min(n - 1)
    } else if pressed(Key::ArrowUp) {
        at.saturating_sub(1)
    } else if pressed(Key::Home) {
        0
    } else if pressed(Key::End) {
        n - 1
    } else {
        at
    };
    (to != at).then_some(to)
}

/// The name and the sample of `hand` in its row. They are only painted, so
/// a sample that comes late takes neither a click nor the keys. Gives why
/// nothing can be written with it.
fn inside(
    ui: &Ui,
    env: &mut Env<'_>,
    hand: &HandNow,
    selected: bool,
    row: Rect,
    t: &Tokens,
) -> Option<&'static str> {
    let p = ui.painter().with_clip_rect(row.intersect(ui.clip_rect()));
    let left = row.left() + metrics::SPACE_8;
    let line = |text: &str, font, ink, left: f32, width: f32| {
        let at = egui::pos2(left, row.center().y);
        blocks::one_line(&p, text, font, ink, at, width, egui::Align::LEFT);
    };
    let font = match selected {
        true => metrics::section_title(),
        false => metrics::body(),
    };
    line(&hand.hand.name, font, t.text, left, NAME_W);
    let from = left + NAME_W + metrics::SPACE_12;
    let room = Rect::from_x_y_ranges(
        from..=(row.right() - metrics::SPACE_12).max(from),
        row.shrink(metrics::SPACE_8).y_range(),
    );
    let note = |text: &str, ink| line(text, metrics::secondary(), ink, from, room.width());
    let lost = match hand.ready {
        Ready::Yes { .. } | Ready::NotLoaded => None,
        Ready::Missing | Ready::Broken(_) => Some((BUILT_IN_BROKEN, BUILT_IN_BROKEN_CARD)),
        Ready::OwnBroken(_) => Some((OWN_LOST, OWN_LOST_CARD)),
    };
    if let Some((what, card)) = lost {
        note(what, t.warn_text);
        return Some(card);
    }
    let of = HandId::parse(&hand.hand.id);
    match (env.samples).look(ui.ctx(), env.config_dir, &env.handwriter, of.as_ref()) {
        Shown::Strokes(strokes) => samples::paint(ui, room, strokes, t),
        Shown::Writes => note(SAMPLE_WRITES, t.text_dim),
        Shown::Waits => note(SAMPLE_WAITS, t.text_dim),
        Shown::None(why) => note(why, t.text_dim),
    }
    None
}

/// "Add handwriting..." under the list, always in view.
fn add_row(ui: &mut Ui, id: Id) -> Response {
    let (_, rect) = ui.allocate_space(vec2(ui.available_width(), metrics::ROW));
    let r = ui.interact(rect, id, Sense::click());
    r.widget_info(|| egui::WidgetInfo::labeled(egui::accesskit::Role::Button, true, ADD));
    set_name(ui, &r, ADD);
    groups::card(&r, ADD, ADD_CARD, None, true);
    picker::ground(ui, &r, false);
    let at = egui::pos2(rect.left() + metrics::SPACE_8, rect.center().y);
    let ink = ui.visuals().hyperlink_color;
    let width = rect.width() - 2.0 * metrics::SPACE_8;
    let font = metrics::body();
    blocks::one_line(ui.painter(), ADD, font, ink, at, width, egui::Align::LEFT);
    r
}
