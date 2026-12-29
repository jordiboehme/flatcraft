//! The list of the Handwriting page: a row for each hand with its name, the
//! result of its check and its sample, and the buttons to rename and remove
//! it. Only the draft changes here.

use egui::text::{CCursor, CCursorRange};
use egui::{Align, Key, Layout, Rect, Response, RichText, Sense, Ui, UiBuilder, pos2, vec2};
use flatcraft_engine::handwriting::Ready;
use flatcraft_engine::handwriting::hands::{Hand, HandId, MAX_HANDS, MAX_NAME_CHARS};
use flatcraft_engine::prefs::{HandwritingPrefs, Preferences};

use super::samples::{self, Shown};
use super::{
    BUILT_IN, BUILT_IN_BROKEN, BUILT_IN_BROKEN_CARD, BUILT_IN_CARD, BUILT_IN_LINE, Env,
    HandwritingPage, NAME_CARD, NAME_CARD_TITLE, OWN_LOST, OWN_LOST_CARD, OWN_LOST_FULL_CARD,
    REMOVE, REMOVE_CARD, REMOVE_HINT, RENAME, RENAME_CARD, RENAME_DONE, RENAME_DONE_CARD,
    RENAME_EMPTY, RENAME_FIELD, RESULT_CARD, RESULT_TITLE, SAMPLE, SAMPLE_CARD, SAMPLE_WAITS,
    SAMPLE_WRITES, remove_title, result,
};
use crate::ui::dialog::{Answer, Dialog, Kind};
use crate::ui::settings::set_name;
use crate::ui::theme::Tokens;
use crate::ui::{groups, metrics};

/// The height of a row: it stays the same whatever the row shows.
pub(super) const ROW_H: f32 = metrics::WINDOW_BAR + metrics::SPACE_12;
/// The column of the names (a fixed size, see docs/design/ui-rules.md).
const NAME_W: f32 = 200.0;
/// The list shows at least so many rows. Then the whole page scrolls.
const MIN_ROWS: f32 = 2.0;

/// The name of a hand being typed. No `Debug`: names are nobody's business
/// in a log.
pub(super) struct Rename {
    pub(super) id: HandId,
    text: String,
    /// The name it had.
    was: String,
    /// The field is not drawn yet: it takes the keyboard.
    begins: bool,
    /// The field had the keyboard when it was drawn last.
    pub(super) typing: bool,
}

/// The list, at most `room` high.
pub(super) fn show(
    ui: &mut Ui,
    page: &mut HandwritingPage,
    d: &mut Preferences,
    env: &mut Env<'_>,
    t: &Tokens,
    room: f32,
) -> Response {
    let line = egui::Stroke::new(metrics::HAIRLINE, t.border);
    let frame = egui::Frame::new()
        .stroke(line)
        .corner_radius(t.ribbon_radius);
    let list = frame.show(ui, |ui| {
        egui::ScrollArea::vertical()
            .id_salt("flatcraft-settings-hands")
            .max_height(room.max(MIN_ROWS * ROW_H))
            .auto_shrink([false, true])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                built_in_row(ui, env, t);
                for hand in d.handwriting.hands.clone() {
                    let rect = own_row(ui, page, &hand, &mut d.handwriting, env, t);
                    ui.painter().hline(rect.x_range(), rect.top(), line);
                }
            });
    });
    list.response
}

/// Where the parts of a row are.
struct Places {
    row: Rect,
    name: Rect,
    /// The line under the name.
    note: Rect,
    sample: Rect,
    buttons: Rect,
    /// How wide the first button is, whatever it says.
    first: f32,
}

impl Places {
    /// Room for the parts of the hand `of`. The list goes on under the row,
    /// not under the part that was drawn last. The id is that of the hand:
    /// what has the keyboard keeps it when a row above goes.
    fn inside(&self, ui: &mut Ui, of: Option<&HandId>) -> Ui {
        let id = egui::Id::unique(("flatcraft-hand-row", of));
        ui.new_child(UiBuilder::new().scope_id(id).max_rect(self.row))
    }
}

fn places(ui: &mut Ui) -> Places {
    let size = vec2(ui.available_width(), ROW_H);
    let (row, _) = ui.allocate_exact_size(size, Sense::hover());
    let left = row.left() + metrics::SPACE_16;
    let line = |middle: f32| {
        let at = pos2(left, row.center().y + middle - metrics::CONTROL / 2.0);
        Rect::from_min_size(at, vec2(NAME_W, metrics::CONTROL))
    };
    let (name, note) = (line(-metrics::SPACE_8), line(metrics::SPACE_12));
    let font = egui::TextStyle::Button.resolve(ui.style());
    let pad = 2.0 * ui.spacing().button_padding.x;
    let wide = |text: &str| {
        let text = (ui.painter()).layout_no_wrap(text.into(), font.clone(), egui::Color32::WHITE);
        text.size().x + pad
    };
    let right = row.right() - metrics::SPACE_16;
    let first = wide(RENAME).max(wide(RENAME_DONE)).ceil();
    let buttons = first + metrics::SPACE_4 + wide(REMOVE);
    let buttons = Rect::from_x_y_ranges((right - buttons.ceil())..=right, row.y_range());
    let from = name.right() + metrics::SPACE_12;
    let to = (buttons.left() - metrics::SPACE_12).max(from);
    let sample = Rect::from_x_y_ranges(from..=to, row.shrink(metrics::SPACE_8).y_range());
    Places {
        row,
        name,
        note,
        sample,
        buttons,
        first,
    }
}

/// One line of text in `rect`, cut short when it is longer.
fn text(ui: &mut Ui, rect: Rect, text: RichText) -> Response {
    let place = UiBuilder::new()
        .max_rect(rect)
        .layout(Layout::left_to_right(Align::Center));
    let label = egui::Label::new(text)
        .truncate()
        .show_tooltip_when_elided(false)
        .sense(Sense::hover());
    ui.scope_builder(place, |ui| ui.add(label)).inner
}

fn name_text(name: &str, t: &Tokens) -> RichText {
    RichText::new(name)
        .font(metrics::section_title())
        .color(t.text)
}

fn note_text(note: &str, ink: egui::Color32) -> RichText {
    RichText::new(note).font(metrics::secondary()).color(ink)
}

fn built_in_row(ui: &mut Ui, env: &mut Env<'_>, t: &Tokens) {
    let at = places(ui);
    let ui = &mut at.inside(ui, None);
    let broken = matches!(
        env.handwriter.ready_with(None),
        Ready::Missing | Ready::Broken(_)
    );
    let name = text(ui, at.name, name_text(BUILT_IN, t));
    groups::card(&name, BUILT_IN, BUILT_IN_CARD, None, true);
    let (line, card, ink) = match broken {
        true => (BUILT_IN_BROKEN, BUILT_IN_BROKEN_CARD, t.warn_text),
        false => (BUILT_IN_LINE, BUILT_IN_CARD, t.text_dim),
    };
    let note = text(ui, at.note, note_text(line, ink));
    groups::card(&note, BUILT_IN, card, None, true);
    sample(ui, env, None, BUILT_IN, broken, at.sample, t);
}

fn own_row(
    ui: &mut Ui,
    page: &mut HandwritingPage,
    hand: &Hand,
    list: &mut HandwritingPrefs,
    env: &mut Env<'_>,
    t: &Tokens,
) -> Rect {
    let at = places(ui);
    if page.marked.as_ref() == Some(&hand.id) {
        let fill = t.accent_layout.gamma_multiply(0.12);
        ui.painter().rect_filled(at.row, 0.0, fill);
    }
    if page.scroll_to.take_if(|id| *id == hand.id).is_some() {
        ui.scroll_to_rect(at.row, None);
    }
    let ui = &mut at.inside(ui, Some(&hand.id));
    let renamed = page.rename.take_if(|r| r.id == hand.id);
    let mut empty = false;
    match renamed {
        Some(rename) => {
            page.rename = name_field(ui, rename, list, at.name, &mut page.focus);
            empty = (page.rename.as_ref()).is_some_and(|r| r.is_empty());
        }
        None => {
            let name = text(ui, at.name, name_text(&hand.name, t));
            groups::card(
                &name,
                NAME_CARD_TITLE,
                &NAME_CARD.replace("{name}", &hand.name),
                None,
                true,
            );
        }
    }
    let lost = matches!(
        env.handwriter.ready_with(Some(&hand.id)),
        Ready::OwnBroken(_)
    );
    if empty {
        text(ui, at.note, note_text(RENAME_EMPTY, t.warn_text));
    } else if lost {
        let note = text(ui, at.note, note_text(OWN_LOST, t.warn_text));
        let card = match list.hands.len() >= MAX_HANDS {
            true => OWN_LOST_FULL_CARD,
            false => OWN_LOST_CARD,
        };
        groups::card(&note, OWN_LOST, card, None, true);
    } else {
        let note = text(ui, at.note, note_text(&result(hand), t.text_dim));
        groups::card(&note, RESULT_TITLE, RESULT_CARD, None, true);
    }
    sample(ui, env, Some(&hand.id), &hand.name, lost, at.sample, t);
    buttons(ui, page, hand, empty, &at);
    at.row
}

impl Rename {
    fn new(hand: &Hand) -> Self {
        Self {
            id: hand.id.clone(),
            text: hand.name.clone(),
            was: hand.name.clone(),
            begins: true,
            typing: false,
        }
    }

    /// There is nothing to see in the field. The hand keeps its name.
    fn is_empty(&self) -> bool {
        let mut one = HandwritingPrefs::default();
        one.hands.push(Hand {
            id: self.id.clone(),
            name: String::new(),
            passed: 0,
            tries: 0,
            sample: None,
            letters_from: String::new(),
            model: None,
        });
        !one.rename(&self.id, &self.text)
    }
}

/// The field for the name, `None` once it is done. What is typed counts at
/// once, so Apply and OK take it.
fn name_field(
    ui: &mut Ui,
    mut rename: Rename,
    list: &mut HandwritingPrefs,
    rect: Rect,
    focus: &mut Option<HandId>,
) -> Option<Rename> {
    let place = UiBuilder::new()
        .max_rect(rect)
        .layout(Layout::left_to_right(Align::Center));
    let out = ui
        .scope_builder(place, |ui| {
            egui::TextEdit::singleline(&mut rename.text)
                .id_salt("flatcraft-hand-name")
                .char_limit(MAX_NAME_CHARS)
                .desired_width(f32::INFINITY)
                .show(ui)
        })
        .inner;
    let r = out.response.response;
    set_name(ui, &r, RENAME_FIELD);
    groups::card(&r, RENAME_FIELD, RENAME_CARD, None, false);
    if std::mem::take(&mut rename.begins) {
        r.request_focus();
        let all = CCursorRange::two(CCursor::new(0), CCursor::new(rename.text.chars().count()));
        let mut state = out.state;
        state.cursor.set_char_range(Some(all));
        state.store(ui.ctx(), r.id);
    }
    let back = |list: &mut HandwritingPrefs| {
        if let Some(hand) = list.hands.iter_mut().find(|h| h.id == rename.id) {
            hand.name.clone_from(&rename.was);
        }
    };
    if r.changed() && (rename.text == rename.was || !list.rename(&rename.id, &rename.text)) {
        back(list);
    }
    let pressed = |key| ui.input(|i| i.key_pressed(key));
    if r.lost_focus() && pressed(Key::Escape) {
        back(list);
        *focus = Some(rename.id);
        return None;
    }
    if r.lost_focus() && pressed(Key::Enter) {
        if !rename.is_empty() {
            *focus = Some(rename.id);
            return None;
        }
        r.request_focus();
    }
    rename.typing = r.has_focus();
    Some(rename)
}

fn buttons(ui: &mut Ui, page: &mut HandwritingPage, hand: &Hand, empty: bool, at: &Places) {
    // Of their own id: a sample that arrives has other parts than the note
    // before it, and a click or the keyboard would be lost.
    let place = UiBuilder::new()
        .scope_id(egui::Id::unique(("flatcraft-hand-buttons", &hand.id)))
        .max_rect(at.buttons)
        .layout(Layout::left_to_right(Align::Center));
    ui.scope_builder(place, |ui| {
        ui.spacing_mut().item_spacing.x = metrics::SPACE_4;
        let named = page.rename.as_ref().is_some_and(|r| r.id == hand.id);
        let first = match named {
            true => {
                let why = empty.then_some(RENAME_EMPTY);
                let done = egui::Button::new(RENAME_DONE).min_size(vec2(at.first, 0.0));
                let r = ui.add_enabled(!empty, done);
                groups::card(&r, RENAME_DONE, RENAME_DONE_CARD, why, false);
                if r.clicked() {
                    page.rename = None;
                }
                r
            }
            false => {
                let r = ui.add(egui::Button::new(RENAME).min_size(vec2(at.first, 0.0)));
                set_name(ui, &r, &format!("{RENAME} {}", hand.name));
                groups::card(&r, RENAME, RENAME_CARD, None, false);
                if page.focus.take_if(|id| *id == hand.id).is_some() {
                    r.request_focus();
                }
                if r.clicked() {
                    page.rename = Some(Rename::new(hand));
                }
                r
            }
        };
        let r = ui.button(REMOVE);
        set_name(ui, &r, &format!("{REMOVE} {}", hand.name));
        groups::card(&r, REMOVE, REMOVE_CARD, None, false);
        if r.clicked() {
            page.remove = Some(hand.id.clone());
        }
        for r in [first, r] {
            if r.gained_focus() {
                r.scroll_to_me(None);
            }
        }
    });
}

/// The sample of the hand `of`. One that is `broken` shows only what is
/// there already.
fn sample(
    ui: &mut Ui,
    env: &mut Env<'_>,
    of: Option<&HandId>,
    name: &str,
    broken: bool,
    rect: Rect,
    t: &Tokens,
) {
    // Drawn on first sight only.
    if !ui.is_rect_visible(rect) {
        return;
    }
    let shown = match broken {
        true => match env.samples.strokes(of) {
            Some(strokes) => Shown::Strokes(strokes),
            None => return,
        },
        false => (env.samples).look(ui.ctx(), env.config_dir, &env.handwriter, of),
    };
    let r = match shown {
        Shown::Strokes(strokes) => {
            samples::paint(ui, rect, strokes, t);
            let id = egui::Id::unique(("flatcraft-hand-sample", of));
            let r = ui.interact(rect, id, Sense::hover());
            let name = format!("{SAMPLE}: {name}");
            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, &name));
            r
        }
        Shown::Writes => text(ui, rect, note_text(SAMPLE_WRITES, t.text_dim)),
        Shown::Waits => text(ui, rect, note_text(SAMPLE_WAITS, t.text_dim)),
        Shown::None(why) => {
            let r = text(ui, rect, note_text(why, t.text_dim));
            groups::card(&r, SAMPLE, SAMPLE_CARD, Some(why), true);
            return;
        }
    };
    groups::card(&r, SAMPLE, SAMPLE_CARD, None, true);
}

/// The question of Remove, over the window. `true` when the hand is gone
/// from `d`.
pub(super) fn question(
    ctx: &egui::Context,
    page: &mut HandwritingPage,
    d: &mut Preferences,
    stored: &HandwritingPrefs,
    t: &Tokens,
) -> Option<HandId> {
    let id = page.remove.clone()?;
    let Some(hand) = d.handwriting.find(&id) else {
        page.remove = None;
        return None;
    };
    let mut ask = Dialog::new(
        "flatcraft-remove-hand",
        Kind::Warning,
        remove_title(&hand.name),
    );
    let new = page.picked.iter().any(|p| p.hand.id == id) && stored.find(&id).is_none();
    let (body, hint) = match new {
        true => (super::REMOVE_NEW_BODY, super::REMOVE_NEW_HINT),
        false => (super::REMOVE_BODY, REMOVE_HINT),
    };
    for line in body {
        ask = ask.body(line);
    }
    if d.handwriting.last.as_ref() == Some(&id) {
        ask = ask.body(super::REMOVE_LAST);
    }
    let answer = ask
        .safe_default()
        .primary(REMOVE)
        .primary_hint(hint)
        .cancel(super::KEEP)
        .cancel_hint(super::KEEP_HINT)
        .show(ctx, t, |_| {})?;
    page.remove = None;
    ctx.request_repaint();
    (answer == Answer::Primary).then(|| {
        d.handwriting.remove(&id);
        id
    })
}
