//! A group of the ribbon, drawn from the table in [`super::tools`].
//!
//! A group shows its pinned actions as buttons (big or small, see
//! [`Style`]) and its inline settings, and under them a group button as
//! wide as the group, with the group's title and a chevron. The group
//! button opens the group's list: every action with its icon, title and
//! shortcut, a pin toggle on hover, and the group's options (what Align
//! lines up with). A group with no pins, or one the ribbon collapsed to
//! save room, is only its tile: the group's icon as a big button with its
//! title and a small chevron, which opens the same list. The group never
//! disappears.
//!
//! Hovering an action or a group button shows its card: the title and
//! the description of the table. An action that cannot run now stays
//! visible but dimmed; its card starts with the reason.

use egui::{Id, RectAlign, Response, RichText, Ui};
use flatcraft_core::basic_shape::BasicKind;

use super::collapse::Mode;
use super::help;
use super::icons::{self, Icon};
use super::prepare::{PrepareState, Snapshot};
use super::settings::set_name;
use super::tools::{Act, AlignTo, GroupDef, GroupId, Section, Style, Tool};
use super::{Action, ICON_SIZE, metrics};

// The ribbon's layout values live in `metrics`.
use super::metrics::{
    BIG_HEIGHT, BIG_MIN_WIDTH, BIG_PAD_X, BIG_PAD_Y, COMPACT_HEIGHT, GROUP_FOOTER, GROUP_GAP,
    ICON_COMPACT as SMALL_ICON, SMALL_PADDING, TOOLS_ROW as ROW_HEIGHT,
};

/// The footer of every list.
pub const FOOTER: &str = "Pinned actions show on the ribbon. Hover a row to pin or unpin it.";
/// The tooltips of the pin toggle.
pub const PIN_TIP: &str = "Add to ribbon";
pub const UNPIN_TIP: &str = "Remove from ribbon";
/// What the pin toggle's card says under its title.
const PIN_CARD: &str =
    "Puts this action on the ribbon as a button of its own, so it is one click away.";
const UNPIN_CARD: &str = "Takes this action's button off the ribbon. It stays in this list.";

/// What the groups draw with and work on.
pub struct Cx<'a> {
    pub st: &'a mut PrepareState,
    pub snap: &'a Snapshot,
    pub actions: &'a mut Vec<Action>,
}

/// The accessible name of the toggle that pins `tool` (or unpins it).
pub fn pin_name(tool: &Tool, pinned: bool) -> String {
    let what = tool.pin_label();
    if pinned {
        format!("Unpin {what}")
    } else {
        format!("Pin {what}")
    }
}

// ---------------------------------------------------------------- cards

/// A line break inside one part of a card's text, see [`kept`].
const KEPT: char = '\u{2028}';
/// Around each note of [`with_note`]. Nobody sees them: [`full`] and the
/// drawing take them out.
const NOTE_STARTS: char = '\u{fdd0}';
const NOTE_ENDS: char = '\u{fdd1}';

/// The short part of a card's text and its rest: the first line break
/// separates them. A text without one has no rest.
pub fn parts(text: &str) -> (&str, Option<&str>) {
    match text.split_once('\n') {
        Some((short, rest)) => (short, Some(rest)),
        None => (text, None),
    }
}

/// The whole text of a card as a person reads it: both parts with a space
/// between. Not for [`card`], which takes the text with its parts.
pub fn full(text: &str) -> String {
    let (short, rest) = parts(text);
    let whole = match rest {
        Some(rest) if rest.starts_with(KEPT) => format!("{short}{rest}"),
        Some(rest) => format!("{short} {rest}"),
        None => short.to_string(),
    };
    kept_shown(&whole)
}

/// `text` as one part, with its line breaks: for lines of facts, a path or
/// words a person wrote, which are no short part and rest.
pub fn kept(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\n', &KEPT.to_string())
}

/// `text` with `note` behind its short part, so the note shows at once. It
/// starts with its own space or line breaks, which stay ([`kept`]). An empty
/// note changes nothing.
pub fn with_note(text: &str, note: &str) -> String {
    if note.is_empty() {
        return text.to_string();
    }
    let (short, rest) = parts(text);
    let note = format!("{NOTE_STARTS}{}{NOTE_ENDS}", kept(note));
    match rest {
        Some(rest) => {
            let rest = rest.trim_start_matches(KEPT);
            format!("{short}{note}\n{KEPT}{KEPT}{rest}")
        }
        None => format!("{short}{note}"),
    }
}

/// `text` as it was before [`with_note`] put its notes in: what a person
/// wrote for the card. Only a test asks for it, to count the words.
#[doc(hidden)]
pub fn without_notes(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some((before, after)) = rest.split_once(NOTE_STARTS) {
        out.push_str(before);
        rest = after.split_once(NOTE_ENDS).map_or("", |(_, r)| r);
    }
    out + rest
}

/// The most words a short part has. A text of so many words has no rest.
pub const SHORT_WORDS: usize = 25;

/// `text` with the sentence `more` at its end: in the rest, or behind a
/// text without one while both together are short.
pub fn with_more(text: &str, more: &str) -> String {
    let words = |t: &str| t.split_whitespace().count();
    let all_short = parts(text).1.is_none() && words(text) + words(more) <= SHORT_WORDS;
    let between = match parts(text).1.is_some() || all_short {
        true => ' ',
        false => '\n',
    };
    format!("{text}{between}{more}")
}

/// A text of the engine as a card shows it. Agents read these texts too, so
/// they have no parts: here the last whole sentence that ends within
/// [`SHORT_WORDS`] ends the short part. A text whose first sentence is longer
/// has no rest. A sentence ends at a full stop, a question mark or an
/// exclamation mark before a capital letter, a digit or a line break; the
/// line break still shows. It is no grammar: "approx. 5" ends one too, and a
/// sentence that starts with a small letter does not start one.
pub fn by_sentence(text: &str) -> String {
    let text = kept(text);
    if text.split_whitespace().count() <= SHORT_WORDS {
        return text;
    }
    match last_sentence(&text, SHORT_WORDS) {
        Some((before, " ", after)) => format!("{before}\n{after}"),
        Some((before, _, after)) => format!("{before}\n{KEPT}{after}"),
        None => text,
    }
}

/// The most words of one note: what [`with_state`] puts into one.
pub const NOTE_WORDS: usize = 20;

/// `text` with the sentences `state` of the engine as notes, each with as
/// many whole sentences as [`NOTE_WORDS`] allow, the first one behind two
/// line breaks.
pub fn with_state(text: &str, state: &str) -> String {
    let state = kept(state.trim());
    let (mut text, mut rest, mut gap) = (text.to_string(), state.as_str(), "\n\n");
    while !rest.is_empty() {
        let fits = rest.split_whitespace().count() <= NOTE_WORDS;
        let (now, later) = match last_sentence(rest, NOTE_WORDS).filter(|_| !fits) {
            Some((before, _, after)) => (before, after),
            None => (rest, ""),
        };
        text = with_note(&text, &format!("{gap}{now}"));
        (rest, gap) = (later, " ");
    }
    text
}

/// `text` split after its last whole sentence that ends within `most` words:
/// what is before the gap, the gap and what is after it.
fn last_sentence(text: &str, most: usize) -> Option<(&str, &str, &str)> {
    // "e.g." and "Rate..." end no sentence, "0.5." and "v0.5.0." do.
    let ends = |word: &str| {
        let word = word.trim_end_matches(['"', '\'', ')']);
        word.strip_suffix(['.', '!', '?'])
            .is_some_and(|w| !w.is_empty() && (!w.contains('.') || w.ends_with(is_digit)))
    };
    let starts = |rest: &str| {
        let rest = rest.trim_start_matches(['"', '\'', '(']);
        rest.starts_with(|c: char| c.is_uppercase() || is_digit(c))
    };
    text.match_indices([' ', KEPT])
        .map(|(at, gap)| (&text[..at], gap, &text[at + gap.len()..]))
        .take_while(|(before, ..)| before.split_whitespace().count() <= most)
        .filter(|(before, gap, after)| {
            // Of several breaks the first one counts, the others stay.
            !before.ends_with(char::is_whitespace)
                && before.split_whitespace().next_back().is_some_and(ends)
                && (!gap.starts_with(' ') || starts(after))
        })
        .last()
}

fn is_digit(c: char) -> bool {
    c.is_ascii_digit()
}

/// Where a card opens.
#[derive(Clone, Copy, PartialEq)]
enum Side {
    /// Under the widget, or where there is room.
    Under,
    /// Next to a list row, so the row below stays free.
    Beside,
    /// Over the widget's own top left corner.
    Inside,
    /// Below the pointer, or above it.
    Pointer { above: bool },
    /// Below the pointer, with more room to it.
    Plot,
}

/// egui's own gap between a widget and its tooltip.
const CARD_GAP: f32 = metrics::SPACE_4;
/// Low in the window a card beside a row grows up.
const BESIDE: [RectAlign; 5] = [
    RectAlign::RIGHT_START,
    RectAlign::LEFT_START,
    RectAlign::RIGHT_END,
    RectAlign::LEFT_END,
    RectAlign::BOTTOM_START,
];
const ABOVE: [RectAlign; 3] = [
    RectAlign::TOP_START,
    RectAlign::TOP_END,
    RectAlign::BOTTOM_START,
];
const INSIDE: [RectAlign; 1] = [RectAlign {
    parent: egui::Align2::LEFT_TOP,
    child: egui::Align2::LEFT_TOP,
}];

impl Side {
    /// The places to try in turn; empty for egui's own ones.
    fn aligns(self) -> &'static [RectAlign] {
        match self {
            Side::Under | Side::Pointer { above: false } | Side::Plot => &[],
            Side::Beside => &BESIDE,
            Side::Inside => &INSIDE,
            Side::Pointer { above: true } => &ABOVE,
        }
    }

    fn gap(self) -> f32 {
        match self {
            Side::Inside => metrics::SPACE_8,
            Side::Plot => metrics::SPACE_12,
            _ => CARD_GAP,
        }
    }

    /// Where a card of `size` for `anchor` stands in `window`: at the first
    /// place with room for all of it. Without one it is moved into the
    /// window, off the anchor if that can be.
    fn place(self, anchor: egui::Rect, size: egui::Vec2, window: egui::Rect) -> egui::Rect {
        let first = [RectAlign::BOTTOM_START];
        let under = first.into_iter().chain(first[0].symmetries());
        let own = self.aligns().iter().copied();
        let tries: Vec<egui::Rect> = match self {
            Side::Under | Side::Pointer { above: false } | Side::Plot => {
                under.chain(RectAlign::MENU_ALIGNS).collect::<Vec<_>>()
            }
            _ => own.chain(RectAlign::MENU_ALIGNS).collect(),
        }
        .into_iter()
        .map(|a| a.align_rect(&anchor, size, self.gap()))
        .collect();
        if let Some(fits) = tries.iter().find(|r| window.contains_rect(**r)) {
            return *fits;
        }
        let moved = |r: &egui::Rect| {
            let at = r.min.min(window.max - size).max(window.min);
            egui::Rect::from_min_size(at, size)
        };
        tries
            .iter()
            .map(moved)
            .find(|r| !r.intersects(anchor))
            .unwrap_or_else(|| moved(&tries[0]))
    }
}

/// How far the open card of a widget is.
#[derive(Clone, Copy)]
struct Opened {
    /// What it explains, for a widget with several cards.
    thing: u64,
    /// When it came, or the pointer came back to the widget.
    since: f64,
    grown: bool,
    /// The pass that drew it last.
    pass: u64,
    /// The size of what follows the text (a button).
    extra: egui::Vec2,
}

impl Opened {
    fn id(resp: &Response) -> Id {
        resp.id.with("flatcraft-card-opened")
    }

    /// The card of `resp` is open in this pass.
    fn follow(resp: &Response, thing: u64) -> Self {
        let ctx = &resp.ctx;
        let pass = ctx.cumulative_pass_nr();
        let now = ctx.input(|i| i.time);
        let mut o = ctx
            .data(|d| d.get_temp::<Self>(Self::id(resp)))
            .filter(|o| o.thing == thing && pass <= o.pass + 1)
            .unwrap_or(Self {
                thing,
                since: now,
                grown: false,
                pass,
                extra: egui::Vec2::ZERO,
            });
        o.pass = pass;
        o
    }

    /// Grows the card when its time is over. While the pointer rests on the
    /// widget this asks for the one frame in which that happens.
    fn wait(&mut self, resp: &Response) {
        if self.grown {
            return;
        }
        let ctx = &resp.ctx;
        let now = ctx.input(|i| i.time);
        // On the way to a button in the card nothing moves. egui also takes
        // a pointer a little outside the widget for one on it.
        if !(resp.hovered() || resp.contains_pointer()) {
            self.since = now;
            return;
        }
        let left = metrics::CARD_GROWS_AFTER_S - (now - self.since);
        self.grown = left <= 0.0;
        if !self.grown {
            ctx.request_repaint_after_secs(left as f32);
        }
    }

    fn store(self, resp: &Response) {
        resp.ctx.data_mut(|d| d.insert_temp(Self::id(resp), self));
    }
}

fn always_full_id() -> Id {
    Id::unique("flatcraft-cards-always-full")
}

/// Whether every card shows its full text at once
/// (`Preferences::hover_cards`). The window says it in every frame.
pub fn set_always_full(ctx: &egui::Context, on: bool) {
    ctx.data_mut(|d| d.insert_temp(always_full_id(), on));
}

/// Every card of the window with its title and its text, the open ones and
/// the others, for the test that counts their words.
#[doc(hidden)]
pub type CardLog = std::sync::Arc<std::sync::Mutex<std::collections::BTreeSet<(String, String)>>>;

fn card_log_id() -> Id {
    Id::unique("flatcraft-cards-log")
}

/// Collects the cards in `log` from now on. Only a test asks for it.
#[doc(hidden)]
pub fn log_cards(ctx: &egui::Context, log: CardLog) {
    ctx.data_mut(|d| d.insert_temp(card_log_id(), log));
}

/// The one way a hover card is drawn. A text with a rest starts with its
/// short part and grows after [`metrics::CARD_GROWS_AFTER_S`]: the full text
/// chooses the place, and the short one starts at the same corner, so nothing
/// moves when it grows. A card that begins above its thing is full from the
/// start: a short one would leave a gap there. So is one that lies on its
/// thing ([`Side::Inside`]).
fn show_card(
    resp: &Response,
    side: Side,
    title: &str,
    text: &str,
    reason: Option<&str>,
    mut extra: impl FnMut(&mut Ui),
) {
    let ctx = &resp.ctx;
    if let Some(log) = ctx.data(|d| d.get_temp::<CardLog>(card_log_id())) {
        let card = (title.to_string(), text.to_string());
        log.lock().unwrap_or_else(|e| e.into_inner()).insert(card);
    }
    let room = |style: &egui::Style| match side {
        // No wider than the tile, with the gap on both sides.
        Side::Inside => {
            let frame = egui::Frame::popup(style).total_margin().sum().x;
            CARD_W.min(resp.rect.width() - 2.0 * side.gap() - frame)
        }
        _ => CARD_W,
    };
    for mut tip in [
        egui::Tooltip::for_enabled(resp),
        egui::Tooltip::for_disabled(resp),
    ] {
        if !tip.popup.is_open() {
            continue;
        }
        let whole = full(text);
        let always = ctx.data(|d| d.get_temp(always_full_id())).unwrap_or(false);
        let rest = parts(text).1.is_some() && !always && side != Side::Inside;
        let at_pointer = matches!(side, Side::Pointer { .. } | Side::Plot);
        if at_pointer {
            tip.popup = tip.popup.at_pointer();
        }
        if !rest {
            if let [first, others @ ..] = side.aligns() {
                tip.popup = tip.popup.align(*first).align_alternatives(others);
            }
            tip.popup = tip.popup.gap(side.gap());
            tip.show(|ui| {
                let room = room(ui.style());
                ui.set_max_width(room);
                card_in(ui, title, &whole, None, reason);
                extra(ui);
            });
            continue;
        }
        let Some(anchor) = tip.popup.get_anchor_rect() else {
            continue;
        };
        // One large widget, and a card for each of its parts.
        let thing = if at_pointer {
            egui::util::hash((title, text))
        } else {
            0
        };
        let mut open = Opened::follow(resp, thing);
        let style = ctx.global_style();
        let content = text_size(ctx, &style, room(&style), title, &whole, reason);
        let content = egui::vec2(content.x.max(open.extra.x), content.y + open.extra.y);
        let size = content + egui::Frame::popup(&style).total_margin().sum();
        let place = side.place(anchor, size, ctx.content_rect());
        if place.top() < anchor.top() {
            open.grown = true;
        }
        open.wait(resp);
        tip.popup = tip
            .popup
            .at_position(place.min)
            .align(RectAlign::BOTTOM_START)
            .align_alternatives(&[])
            .gap(0.0);
        tip.show(|ui| {
            ui.set_max_width(room(ui.style()));
            // As wide as the full card, so only the lower edge moves.
            ui.set_min_width(content.x);
            let short = kept_shown(parts(text).0);
            let shown = if open.grown { &whole } else { &short };
            card_in(ui, title, shown, Some(&whole), reason);
            let above = ui.min_rect();
            extra(ui);
            let all = ui.min_rect();
            open.extra = match all.bottom() > above.bottom() {
                true => egui::vec2(all.width(), all.bottom() - above.bottom()),
                false => egui::Vec2::ZERO,
            };
        });
        open.store(resp);
    }
}

/// One part of a text with its line breaks as they show.
fn kept_shown(part: &str) -> String {
    part.replace(KEPT, "\n")
        .replace([NOTE_STARTS, NOTE_ENDS], "")
}

/// The size of what [`card_in`] draws in `room`.
fn text_size(
    ctx: &egui::Context,
    style: &egui::Style,
    room: f32,
    title: &str,
    text: &str,
    reason: Option<&str>,
) -> egui::Vec2 {
    let font = egui::TextStyle::Body.resolve(style);
    let mut size = egui::Vec2::ZERO;
    for (i, line) in [Some(title), reason, Some(text)]
        .into_iter()
        .flatten()
        .enumerate()
    {
        let galley = ctx.fonts_mut(|f| {
            f.layout(
                line.to_string(),
                font.clone(),
                egui::Color32::PLACEHOLDER,
                room,
            )
        });
        size.x = size.x.max(galley.size().x);
        size.y += galley.size().y;
        if i > 0 {
            size.y += style.spacing.item_spacing.y;
        }
    }
    size.ceil()
}

/// A hover card: the title, then the description. With a `reason` (the
/// thing cannot run now), the reason comes first and the description is
/// dimmed under it. `beside` puts the card next to a list row instead of
/// under the widget. Shows after the normal tooltip delay, on enabled and
/// on dimmed widgets. A description with two [`parts`] shows the short one
/// first and grows.
pub fn card(resp: &Response, title: &str, description: &str, reason: Option<&str>, beside: bool) {
    let side = if beside { Side::Beside } else { Side::Under };
    show_card(resp, side, title, description, reason, |_| {});
}

/// [`card`] under the widget, with more under its text: a button, for
/// example. A card with a button stays open while the pointer moves onto it.
pub fn card_with(resp: &Response, title: &str, description: &str, extra: impl FnMut(&mut Ui)) {
    show_card(resp, Side::Under, title, description, None, extra);
}

/// Keeps clicks in `rect` from what lies under it, a row for example. egui
/// lets a click go through a dimmed control to the widget below. Call it
/// before the controls in `rect` are drawn, or after a dimmed one. It takes
/// no focus and has no name.
pub fn keep_clicks(ui: &egui::Ui, rect: egui::Rect, id: egui::Id) {
    ui.interact(rect, id.with("flatcraft-keeps-clicks"), egui::Sense::CLICK);
}

/// A card laid over the widget's own top-left corner, for a large tile in
/// a grid (Home's samples): a card above or below it would cover its
/// neighbours.
pub fn card_inside(resp: &Response, title: &str, description: &str) {
    show_card(resp, Side::Inside, title, description, None, |_| {});
}

/// The card of a plot: below the pointer, with more room to it, so the
/// points around it stay in sight.
pub fn card_on_plot(resp: &Response, title: &str, description: &str) {
    show_card(resp, Side::Plot, title, description, None, |_| {});
}

/// A card next to the pointer, for a part of a large widget (a handle on
/// the canvas): a card placed by the widget's rect would sit far away.
/// With `above` it opens above the pointer (at a top corner of the
/// selection, so it does not cover it), else below.
pub fn card_at_pointer(
    resp: &Response,
    title: &str,
    description: &str,
    reason: Option<&str>,
    above: bool,
) {
    let side = Side::Pointer { above };
    show_card(resp, side, title, description, reason, |_| {});
}

/// The widest a hover card gets.
const CARD_W: f32 = 280.0;

/// The contents of a card. A screen reader gets `whole` for `text`, if it
/// is given.
fn card_in(ui: &mut Ui, title: &str, text: &str, whole: Option<&str>, reason: Option<&str>) {
    ui.label(RichText::new(title).strong());
    let mut shown = RichText::new(text);
    if let Some(why) = reason {
        ui.label(why);
        shown = shown.weak();
    }
    let r = ui.label(shown);
    if let Some(whole) = whole {
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, whole));
    }
}

/// The card of an action, with the reason when it cannot run now.
pub fn tool_card(resp: &Response, tool: &Tool, snap: &Snapshot, beside: bool) {
    let ids: Vec<u64> = snap.selection.iter().copied().collect();
    // Ungroup names what it will do ("Remove 2 objects from group").
    let title = match tool.act {
        super::tools::Act::Ungroup => tool.live_title(snap, &ids),
        _ => tool.card_title(snap),
    };
    card(
        resp,
        &title,
        tool.live_description(snap, &ids),
        tool.why_text(snap, &ids).as_deref(),
        beside,
    );
}

// ---------------------------------------------------------------- buttons

pub(crate) fn image(ui: &Ui, icon: Icon, size: f32) -> egui::Image<'static> {
    let tex = icons::texture(ui.ctx(), icon, size);
    egui::Image::from_texture(egui::load::SizedTexture::new(
        tex.id(),
        egui::Vec2::splat(size),
    ))
}

/// A big ribbon button: a 24 pt icon above a small label (only the icon
/// when `show_label` is off), [`BIG_HEIGHT`] tall. Its accessible name is
/// `name`. A dimmed one (`enabled` off) does nothing when clicked.
/// `selected` makes it a toggle that shows whether it is on.
pub fn big_button(
    ui: &mut Ui,
    icon: Icon,
    label: &str,
    name: &str,
    show_label: bool,
    enabled: bool,
    selected: Option<bool>,
) -> Response {
    big_button_sensing(
        ui,
        icon,
        label,
        name,
        show_label,
        enabled,
        selected,
        egui::Sense::click(),
    )
}

/// A [`big_button`] that takes `sense`: `Sense::CLICK` alone makes one the
/// keyboard never reaches, so only a click presses it (a start button).
#[allow(clippy::too_many_arguments)]
pub fn big_button_sensing(
    ui: &mut Ui,
    icon: Icon,
    label: &str,
    name: &str,
    show_label: bool,
    enabled: bool,
    selected: Option<bool>,
    sense: egui::Sense,
) -> Response {
    const ICON: f32 = metrics::ICON_BIG;
    ui.add_enabled_ui(enabled, |ui| {
        let font = egui::TextStyle::Small.resolve(ui.style());
        let text = if show_label { label } else { "" };
        let galley =
            ui.painter()
                .layout_no_wrap(text.to_string(), font, egui::Color32::PLACEHOLDER);
        let width = if show_label {
            (galley.size().x + 2.0 * BIG_PAD_X).max(BIG_MIN_WIDTH)
        } else {
            ICON + 2.0 * BIG_PAD_X
        };
        let (rect, resp) = ui.allocate_exact_size(egui::vec2(width, BIG_HEIGHT), sense);
        let on = ui.is_enabled();
        resp.widget_info(|| match selected {
            Some(sel) => egui::WidgetInfo::selected(egui::accesskit::Role::Button, on, sel, name),
            None => egui::WidgetInfo::labeled(egui::accesskit::Role::Button, on, name),
        });
        if ui.is_rect_visible(rect) {
            let visuals = ui.style().interact(&resp);
            paint_state(ui, rect, &resp, selected, on);
            let icon_y = if show_label {
                rect.top() + BIG_PAD_Y + ICON / 2.0
            } else {
                rect.center().y
            };
            let icon_rect = egui::Rect::from_center_size(
                egui::pos2(rect.center().x, icon_y),
                egui::Vec2::splat(ICON),
            );
            // A disabled Ui fades what its painter draws.
            image(ui, icon, ICON).paint_at(ui, icon_rect);
            let at = egui::pos2(
                rect.center().x - galley.size().x / 2.0,
                rect.bottom() - BIG_PAD_Y - galley.size().y,
            );
            ui.painter().galley(at, galley, visuals.text_color());
        }
        resp
    })
    .inner
}

/// The background of a custom ribbon button: the hover fill, and the
/// selection fill of a toggle that is on. A dimmed toggle that is on gets
/// only a faint fill, so it does not look active.
fn paint_state(ui: &Ui, rect: egui::Rect, resp: &Response, selected: Option<bool>, enabled: bool) {
    let visuals = ui.style().interact(resp);
    let sel = &ui.visuals().selection;
    if selected == Some(true) {
        let fill = if enabled {
            sel.bg_fill
        } else {
            sel.bg_fill.gamma_multiply(0.3)
        };
        let stroke = if enabled {
            sel.stroke
        } else {
            egui::Stroke::NONE
        };
        ui.painter().rect(
            rect,
            visuals.corner_radius,
            fill,
            stroke,
            egui::StrokeKind::Inside,
        );
    } else if resp.hovered() || resp.has_focus() {
        ui.painter().rect(
            rect,
            visuals.corner_radius,
            visuals.weak_bg_fill,
            visuals.bg_stroke,
            egui::StrokeKind::Inside,
        );
    }
}

/// The height of one line of `style`.
fn line_height(ui: &Ui, style: egui::TextStyle) -> f32 {
    ui.painter()
        .layout_no_wrap(
            "Ag".into(),
            style.resolve(ui.style()),
            egui::Color32::PLACEHOLDER,
        )
        .size()
        .y
}

/// Where the top of a group footer's text sits in a footer centred on
/// `center_y` (as the group button draws it).
pub fn footer_text_top(ui: &Ui, center_y: f32) -> f32 {
    center_y - line_height(ui, egui::TextStyle::Small) / 2.0
}

/// The width of a [`compact_switch`] without its label.
pub const COMPACT_SWITCH_W: f32 = SMALL_ICON + 2.0 * metrics::SPACE_2;

/// A compact switch ("Each object", "Keep aspect"): a 16 pt icon, with
/// its label at its right when `show_label` is on. It is a checkbox named
/// `name` with its state, so it reads as a switch to a screen reader.
pub fn compact_switch(
    ui: &mut Ui,
    icon: Icon,
    name: &str,
    show_label: bool,
    enabled: bool,
    on: bool,
) -> Response {
    ui.add_enabled_ui(enabled, |ui| {
        let font = egui::TextStyle::Small.resolve(ui.style());
        let text = if show_label { name } else { "" };
        let galley =
            ui.painter()
                .layout_no_wrap(text.to_string(), font, egui::Color32::PLACEHOLDER);
        // An icon-only toggle is as narrow as its icon allows.
        let pad = if show_label { 4.0 } else { 2.0 };
        let width = if show_label {
            pad + SMALL_ICON + pad + galley.size().x + pad + 2.0
        } else {
            COMPACT_SWITCH_W
        };
        let (rect, resp) =
            ui.allocate_exact_size(egui::vec2(width, COMPACT_HEIGHT), egui::Sense::click());
        let live = ui.is_enabled();
        resp.widget_info(|| {
            egui::WidgetInfo::selected(egui::accesskit::Role::CheckBox, live, on, name)
        });
        if ui.is_rect_visible(rect) {
            let visuals = ui.style().interact(&resp);
            paint_state(ui, rect, &resp, Some(on), live);
            let icon_rect = egui::Rect::from_center_size(
                egui::pos2(rect.left() + pad + SMALL_ICON / 2.0, rect.center().y),
                egui::Vec2::splat(SMALL_ICON),
            );
            image(ui, icon, SMALL_ICON).paint_at(ui, icon_rect);
            ui.painter().galley(
                egui::pos2(
                    icon_rect.right() + pad,
                    rect.center().y - galley.size().y / 2.0,
                ),
                galley,
                visuals.text_color(),
            );
        }
        resp
    })
    .inner
}

/// A small icon button for a pinned direction. Its accessible name is
/// `name`.
fn small_button(ui: &mut Ui, icon: Icon, name: &str, enabled: bool) -> Response {
    ui.scope(|ui| {
        ui.spacing_mut().button_padding = SMALL_PADDING;
        ui.add_enabled(
            enabled,
            egui::Button::image(image(ui, icon, SMALL_ICON).alt_text(name)),
        )
    })
    .inner
}

/// A wide button: icon and text, or only the icon (`Mode::Icons`, the
/// text stays its accessible name). `selected` makes it a toggle.
pub fn wide_button(
    ui: &mut Ui,
    mode: Mode,
    icon: Icon,
    text: &str,
    enabled: bool,
    selected: Option<bool>,
) -> Response {
    ui.add_enabled(enabled, wide(ui, mode, icon, text, enabled, selected))
}

/// A [`wide_button`] that takes `sense` (see [`big_button_sensing`]).
pub fn wide_button_sensing(
    ui: &mut Ui,
    mode: Mode,
    icon: Icon,
    text: &str,
    enabled: bool,
    sense: egui::Sense,
) -> Response {
    let b = wide(ui, mode, icon, text, enabled, None).sense(sense);
    ui.add_enabled(enabled, b)
}

fn wide<'a>(
    ui: &Ui,
    mode: Mode,
    icon: Icon,
    text: &'a str,
    enabled: bool,
    selected: Option<bool>,
) -> egui::Button<'a> {
    let img = image(ui, icon, ICON_SIZE);
    let mut b = match mode {
        Mode::Icons | Mode::Collapsed => egui::Button::image(img.alt_text(text)),
        Mode::Full | Mode::List => egui::Button::image_and_text(img, text),
    };
    match selected {
        // A dimmed switch that is on must not look like an active one:
        // only a faint fill says it is on.
        Some(true) if !enabled => {
            b = b.fill(ui.visuals().selection.bg_fill.gamma_multiply(0.3));
        }
        Some(on) => b = b.selected(on),
        None => {}
    }
    b
}

/// The width of a group's tile: the same numbers [`tile`] sizes itself
/// with, so the collapsing ribbon can count on it before it draws one.
pub fn tile_width(ui: &Ui, title: &str) -> f32 {
    let font = egui::TextStyle::Small.resolve(ui.style());
    let galley = ui
        .painter()
        .layout_no_wrap(title.to_string(), font, egui::Color32::PLACEHOLDER);
    (galley.size().x + 2.0 * BIG_PAD_X).max(BIG_MIN_WIDTH)
}

/// The id of a group's button and tile: one id, so the list stays open
/// when the group switches between the two.
fn group_id(group: GroupId) -> Id {
    Id::unique(("flatcraft-group", group))
}

/// A group's tile: its icon, title and a small chevron, [`ROW_HEIGHT`]
/// tall and [`tile_width`] wide.
fn tile(ui: &mut Ui, def: &GroupDef) -> Response {
    tile_of(ui, group_id(def.id), def.icon, def.title, ROW_HEIGHT)
}

/// A tile with the id `id`, `icon` and `title`, `height` tall and
/// [`tile_width`] wide: the ribbon's group tiles and the Prepare bar's.
pub fn tile_of(ui: &mut Ui, id: Id, icon: Icon, title: &str, height: f32) -> Response {
    const ICON: f32 = metrics::ICON_BIG;
    let width = tile_width(ui, title);
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::hover());
    let resp = ui.interact(rect, id, egui::Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::accesskit::Role::Button, true, title));
    if ui.is_rect_visible(rect) {
        let visuals = ui.style().interact(&resp);
        if resp.hovered() || resp.has_focus() {
            ui.painter().rect(
                rect,
                visuals.corner_radius,
                visuals.weak_bg_fill,
                visuals.bg_stroke,
                egui::StrokeKind::Inside,
            );
        }
        let font = egui::TextStyle::Small.resolve(ui.style());
        let galley = ui
            .painter()
            .layout_no_wrap(title.to_string(), font, visuals.text_color());
        // Icon, title and chevron, in the middle of the row.
        let (gap, chevron) = (3.0, 12.0);
        let block = ICON + gap + galley.size().y + chevron;
        let top = rect.center().y - block / 2.0;
        let icon_rect = egui::Rect::from_center_size(
            egui::pos2(rect.center().x, top + ICON / 2.0),
            egui::Vec2::splat(ICON),
        );
        image(ui, icon, ICON).paint_at(ui, icon_rect);
        let text_top = icon_rect.bottom() + gap;
        ui.painter().galley(
            egui::pos2(rect.center().x - galley.size().x / 2.0, text_top),
            galley.clone(),
            visuals.text_color(),
        );
        let c = egui::Rect::from_center_size(
            egui::pos2(rect.center().x, text_top + galley.size().y + chevron / 2.0),
            egui::Vec2::splat(chevron),
        );
        image(ui, Icon::ChevronDown, chevron).paint_at(ui, c);
    }
    resp
}

/// The group button under the pinned buttons: the title and a chevron,
/// `width` wide (at least as wide as its text). A quiet strip at the
/// group's foot on the group's own background; hovered, a light fill
/// shows it is a button.
fn group_button(ui: &mut Ui, def: &GroupDef, width: f32) -> Response {
    footer_button(ui, group_id(def.id), def.title, width)
}

/// A group's footer button with the id `id`: `title` and a chevron,
/// `width` wide (at least as wide as its text). The ribbon's group
/// buttons and the Prepare bar's footers.
pub fn footer_button(ui: &mut Ui, id: Id, title: &str, width: f32) -> Response {
    let font = egui::TextStyle::Small.resolve(ui.style());
    let galley = ui
        .painter()
        .layout_no_wrap(title.to_string(), font, egui::Color32::PLACEHOLDER);
    let chevron = metrics::ICON_SMALL;
    let width = width.max(galley.size().x + chevron + 2.0 * BIG_PAD_X);
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, GROUP_FOOTER), egui::Sense::hover());
    let resp = ui.interact(rect, id, egui::Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::accesskit::Role::Button, true, title));
    if ui.is_rect_visible(rect) {
        let visuals = ui.style().interact(&resp);
        let lit = resp.hovered() || resp.has_focus();
        if lit {
            ui.painter()
                .rect_filled(rect, visuals.corner_radius, visuals.weak_bg_fill);
        }
        // Quiet like the Position and size title until hovered.
        let colour = if lit {
            visuals.text_color()
        } else {
            ui.visuals().weak_text_color()
        };
        let text_w = galley.size().x + 2.0 + chevron;
        let left = rect.center().x - text_w / 2.0;
        let font = egui::TextStyle::Small.resolve(ui.style());
        let galley = ui.painter().layout_no_wrap(title.to_string(), font, colour);
        ui.painter().galley(
            egui::pos2(left, rect.center().y - galley.size().y / 2.0),
            galley.clone(),
            colour,
        );
        let c = egui::Rect::from_center_size(
            egui::pos2(
                left + galley.size().x + 2.0 + chevron / 2.0,
                rect.center().y,
            ),
            egui::Vec2::splat(chevron),
        );
        image(ui, Icon::ChevronDown, chevron).paint_at(ui, c);
    }
    resp
}

// ---------------------------------------------------------------- group

/// What a group adds to the ribbon besides its actions.
#[derive(Clone, Copy, Default)]
pub struct Extras {
    /// Settings drawn after the pinned buttons ("Each object").
    pub inline: Option<fn(&mut Ui, Mode, &mut Cx)>,
    /// The same settings at the top of the list, while the group is a
    /// tile and does not show them.
    pub in_list: Option<fn(&mut Ui, &mut Cx)>,
}

/// Draws a group in `mode`: its pinned actions, its inline settings and
/// its group button, or only its tile (collapsed, or nothing pinned).
pub fn show(ui: &mut Ui, mode: Mode, group: GroupId, extras: Extras, cx: &mut Cx) {
    let def = group.def();
    let pins = super::tools::pinned(cx.snap, group);
    let collapsed = mode == Mode::Collapsed || pins.is_empty();
    let resp = if collapsed {
        tile(ui, def)
    } else {
        let inner = ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = GROUP_GAP;
            let top = pins_row(ui, |ui| {
                pinned_buttons(ui, mode, &pins, cx);
                if let Some(inline) = extras.inline {
                    inline(ui, mode, cx);
                }
            });
            group_button(ui, def, top.width())
        });
        inner.inner
    };
    card(&resp, def.title, def.description, None, false);
    // Search can open the list (`reveal`).
    let open = if cx.st.open_group == Some(group) {
        cx.st.open_group = None;
        Some(egui::SetOpenCommand::Bool(true))
    } else {
        resp.clicked().then_some(egui::SetOpenCommand::Toggle)
    };
    let config = egui::containers::menu::MenuConfig::new()
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside);
    // The list stays open while pinning, so several actions can be pinned
    // in a row; a click on a row runs it and closes the list.
    egui::Popup::menu(&resp)
        .style(super::theme::tight_menu)
        .open_memory(open)
        .close_behavior(config.close_behavior)
        .info(
            egui::UiStackInfo::new(egui::UiKind::Menu)
                .with_tag_value(egui::containers::menu::MenuConfig::MENU_CONFIG_TAG, config),
        )
        .show(|ui| {
            if collapsed && let Some(f) = extras.in_list {
                f(ui, cx);
                ui.separator();
            }
            list(ui, group, cx);
        });
}

/// A row [`BIG_HEIGHT`] tall whose widgets are centred in it, from the
/// left. Returns the rect it used.
pub fn pins_row(ui: &mut Ui, add: impl FnOnce(&mut Ui)) -> egui::Rect {
    let width = ui.available_width();
    let r = ui.allocate_ui_with_layout(
        egui::vec2(width, BIG_HEIGHT),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            ui.set_min_height(BIG_HEIGHT);
            add(ui);
        },
    );
    r.response.rect
}

/// The pinned actions: big buttons, then the small ones in one row, or
/// two when there are more than three. Every action of every tab looks the
/// same way, so a group's pins fill the row's height.
fn pinned_buttons(ui: &mut Ui, mode: Mode, pins: &[&'static Tool], cx: &mut Cx) {
    // A main action with a card on its chevron: one split button,
    // wherever either of the two is pinned.
    let mut split_drawn = [false; SPLITS.len()];
    for t in pins.iter().filter(|t| t.style == Style::Big) {
        if let Some(i) = split_of(t.act) {
            if !split_drawn[i] {
                match SPLITS[i] {
                    (Act::Shapes, _) => split_menu_button(ui, cx),
                    (main, more) => split_button(ui, mode, cx, main, more),
                }
                split_drawn[i] = true;
            }
            continue;
        }
        let on = t.blocked(cx.snap).is_none();
        let sel = t.selected(cx.st);
        let name = t.button_name();
        let label = t.ribbon_label();
        let show_label = mode == Mode::Full && !label.is_empty();
        let r = big_button(ui, t.icon, label, &name, show_label, on, sel);
        tool_card(&r, t, cx.snap, false);
        if r.clicked() {
            t.run(cx.snap, cx.st, cx.actions);
        }
    }
    let small: Vec<&Tool> = pins
        .iter()
        .copied()
        .filter(|t| t.style == Style::Small)
        .collect();
    if small.is_empty() {
        return;
    }
    let rows = if small.len() > 3 { 2 } else { 1 };
    let per_row = small.len().div_ceil(rows);
    // The rows sit in the middle of the row of pins, like the big buttons.
    const GAP: f32 = 4.0;
    let row_height = SMALL_ICON + 2.0 * SMALL_PADDING.y;
    let height = rows as f32 * row_height + (rows - 1) as f32 * GAP;
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = GAP;
        ui.add_space(((BIG_HEIGHT - height) / 2.0).max(0.0));
        for chunk in small.chunks(per_row) {
            ui.horizontal(|ui| {
                for t in chunk {
                    let on = t.blocked(cx.snap).is_none();
                    let r = small_button(ui, t.icon, &t.button_name(), on);
                    tool_card(&r, t, cx.snap, false);
                    if r.clicked() {
                        t.run(cx.snap, cx.st, cx.actions);
                    }
                }
            });
        }
    });
}

/// The split buttons: a main action, and the action of the chevron on its
/// right, which opens its card. Arrange once runs at once with the stored
/// gap, and its chevron opens the Arrange once card; Bridge starts the
/// Bridge tool, and its chevron opens Auto bridges. Shapes starts the
/// shape used last, and its chevron lists the six shapes
/// ([`split_menu_button`]).
pub const SPLITS: [(Act, Act); 3] = [
    (Act::ArrangeOnce, Act::ArrangeOncePanel),
    (Act::Bridge, Act::AutoBridges),
    (Act::Shapes, Act::ShapesMenu),
];

/// The place in [`SPLITS`] of the split button `act` is a part of.
fn split_of(act: Act) -> Option<usize> {
    SPLITS
        .iter()
        .position(|(main, more)| *main == act || *more == act)
}

/// A split button: the main part runs `main`, the chevron part on its
/// right runs `more`. Both keep the names, cards and dimmed reasons of
/// their actions.
fn split_button(ui: &mut Ui, mode: Mode, cx: &mut Cx, main: Act, more: Act) {
    let main = super::tools::by_act(main);
    let more = super::tools::by_act(more);
    // The two parts touch: the main part is laid out without the button
    // gap after it, the chevron part with it.
    let gap = ui.spacing().item_spacing.x;
    ui.spacing_mut().item_spacing.x = 0.0;
    let on = main.blocked(cx.snap).is_none();
    let r = big_button(
        ui,
        main.icon,
        main.ribbon_label(),
        &main.button_name(),
        mode == Mode::Full,
        on,
        None,
    );
    ui.spacing_mut().item_spacing.x = gap;
    tool_card(&r, main, cx.snap, false);
    if r.clicked() {
        main.run(cx.snap, cx.st, cx.actions);
    }
    let on = more.blocked(cx.snap).is_none();
    let r = chevron_part(ui, &more.button_name(), on);
    split_line(ui, &r);
    tool_card(&r, more, cx.snap, false);
    if r.clicked() {
        more.run(cx.snap, cx.st, cx.actions);
    }
}

/// A hairline between the two parts of a split button, on the left of
/// its chevron part `r`, so they read as one button with two halves.
fn split_line(ui: &Ui, r: &Response) {
    let line = r.rect.shrink2(egui::vec2(0.0, metrics::SPACE_8));
    let border = super::theme::Tokens::of(ui.visuals()).border;
    ui.painter().vline(
        line.left(),
        line.y_range(),
        egui::Stroke::new(metrics::HAIRLINE, border),
    );
}

/// The Shapes split button. The main part shows the icon of the shape used
/// last, at every width (the icon is the shape, so it needs no label), and
/// starts its tool; its accessible name is
/// [`super::shape_tool::main_name`] ("Shapes: Rectangle"), so it never
/// clashes with that shape pinned on its own. The chevron, named "Shapes",
/// lists the six shapes with their icons and keys; picking one starts its
/// tool and makes it the main part.
fn split_menu_button(ui: &mut Ui, cx: &mut Cx) {
    let main = super::tools::by_act(Act::Shapes);
    let more = super::tools::by_act(Act::ShapesMenu);
    let last = cx.snap.shapes_last;
    let gap = ui.spacing().item_spacing.x;
    ui.spacing_mut().item_spacing.x = 0.0;
    let on = main.blocked(cx.snap).is_none();
    let r = big_button(
        ui,
        super::shape_tool::icon(last),
        last.name(),
        &super::shape_tool::main_name(last),
        false,
        on,
        None,
    );
    ui.spacing_mut().item_spacing.x = gap;
    tool_card(&r, main, cx.snap, false);
    if r.clicked() {
        main.run(cx.snap, cx.st, cx.actions);
    }
    let r = chevron_part(ui, main.title, more.blocked(cx.snap).is_none());
    split_line(ui, &r);
    card(&r, main.title, more.description, None, false);
    egui::Popup::menu(&r)
        .style(super::theme::tight_menu)
        .show(|ui| {
            for kind in BasicKind::ALL {
                let t = super::tools::by_act(Act::Shape(kind));
                let key = t.shortcut().map(help::hint).unwrap_or_default();
                let b = egui::Button::image_and_text(image(ui, t.icon, ICON_SIZE), t.title)
                    .shortcut_text(key);
                let r = ui.add_enabled(t.blocked(cx.snap).is_none(), b);
                set_name(ui, &r, &t.row_name());
                tool_card(&r, t, cx.snap, true);
                if r.clicked() {
                    t.run(cx.snap, cx.st, cx.actions);
                    ui.close();
                }
            }
        });
}

/// A narrow chevron part beside a compact switch (Snap's "Snap to"),
/// [`COMPACT_HEIGHT`] tall: a button named `name` that opens a popup.
pub fn compact_chevron(ui: &mut Ui, name: &str, enabled: bool) -> Response {
    chevron(ui, name, enabled, COMPACT_HEIGHT)
}

/// The narrow chevron part of a split button, [`BIG_HEIGHT`] tall.
fn chevron_part(ui: &mut Ui, name: &str, enabled: bool) -> Response {
    chevron(ui, name, enabled, BIG_HEIGHT)
}

/// A button [`metrics::SPLIT_CHEVRON`] wide and `height` tall with a
/// chevron in its middle, named `name`: the chevron part of a split
/// button (the ribbon's, and Send's in the Plan panel).
pub fn chevron(ui: &mut Ui, name: &str, enabled: bool, height: f32) -> Response {
    ui.add_enabled_ui(enabled, |ui| {
        let (rect, resp) = ui.allocate_exact_size(
            egui::vec2(metrics::SPLIT_CHEVRON, height),
            egui::Sense::click(),
        );
        let on = ui.is_enabled();
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::accesskit::Role::Button, on, name));
        if ui.is_rect_visible(rect) {
            paint_state(ui, rect, &resp, None, on);
            let size = metrics::ICON_SMALL;
            let at = egui::Rect::from_center_size(rect.center(), egui::Vec2::splat(size));
            image(ui, Icon::ChevronDown, size).paint_at(ui, at);
        }
        resp
    })
    .inner
}

/// How the chevron part of a split button whose main part is an
/// `egui::Button` looks ([`joined_chevron`]): the main part's own frame,
/// so the two read as one button.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ChevronFrame {
    /// The fill, as the main part's.
    pub fill: egui::Color32,
    /// The outline, as the main part's (none for a filled button).
    pub stroke: egui::Stroke,
    /// The chevron's colour: the main part's text colour. `None` draws
    /// the icon in its own colours.
    pub ink: Option<egui::Color32>,
    /// The main part is dimmed: the frame and the icon are faded like it.
    pub faded: bool,
}

/// The corner radius of the main part of a split button whose chevron
/// part ([`joined_chevron`]) sits on its right: square where they meet.
pub fn main_part_corners(ui: &Ui) -> egui::CornerRadius {
    let r = ui.visuals().widgets.inactive.corner_radius;
    egui::CornerRadius { ne: 0, se: 0, ..r }
}

/// A chevron part [`metrics::SPLIT_CHEVRON`] wide and `height` tall that
/// joins the main part on its left: square corners there, the main
/// part's fill and outline (`frame`), and one chevron in its ink. Hover
/// and keyboard focus tint its own fill, so it never turns into another
/// button. Named `name`; always clickable.
pub fn joined_chevron(ui: &mut Ui, name: &str, height: f32, frame: ChevronFrame) -> Response {
    let (rect, resp) = ui.allocate_exact_size(
        egui::vec2(metrics::SPLIT_CHEVRON, height),
        egui::Sense::click(),
    );
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::accesskit::Role::Button, true, name));
    if ui.is_rect_visible(rect) {
        let v = ui.visuals();
        let fade = |c: egui::Color32| if frame.faded { v.disable(c) } else { c };
        let r = v.widgets.inactive.corner_radius;
        let corners = egui::CornerRadius { nw: 0, sw: 0, ..r };
        let mut stroke = frame.stroke;
        stroke.color = fade(stroke.color);
        ui.painter().rect(
            rect,
            corners,
            fade(frame.fill),
            stroke,
            egui::StrokeKind::Inside,
        );
        // Hover and focus: a tint of the ink over the fill.
        if resp.hovered() || resp.has_focus() {
            let tint = frame.ink.unwrap_or(v.widgets.hovered.fg_stroke.color);
            ui.painter()
                .rect_filled(rect, corners, tint.gamma_multiply(HOVER_TINT));
        }
        let size = metrics::ICON_SMALL;
        let at = egui::Rect::from_center_size(rect.center(), egui::Vec2::splat(size));
        let icon = match frame.ink {
            Some(ink) => {
                let tex = icons::texture_colored(ui.ctx(), Icon::ChevronDown, size, fade(ink));
                egui::Image::from_texture(egui::load::SizedTexture::new(
                    tex.id(),
                    egui::Vec2::splat(size),
                ))
            }
            None => image(ui, Icon::ChevronDown, size),
        };
        let icon = if frame.faded {
            icon.tint(v.disable(egui::Color32::WHITE))
        } else {
            icon
        };
        icon.paint_at(ui, at);
    }
    resp
}

/// How strong the hover tint of a [`joined_chevron`] is.
const HOVER_TINT: f32 = 0.18;

/// The heading of a section of the list. Align also asks what to line up
/// with; switching it switches the rows under it at once.
fn heading(ui: &mut Ui, section: Section, st: &mut PrepareState) {
    ui.add_space(metrics::SPACE_2);
    ui.horizontal(|ui| {
        ui.add(image(ui, section.icon(), ICON_SIZE));
        ui.label(RichText::new(section.title()).strong());
    });
    if section == Section::Align {
        ui.indent("flatcraft-align-to", |ui| {
            let to_area = &mut st.fields.align_to_area;
            ui.radio_value(to_area, false, AlignTo::Selection.label());
            ui.radio_value(to_area, true, AlignTo::Area.label());
        });
    }
}

/// Width of a column of a list.
const COLUMN: f32 = 270.0;

/// The rows of a group's list. Each row runs its action; hovering it shows
/// its card beside the list and its pin toggle. Align and Distribute get a
/// column of their own and the other rows a second one, so a long list
/// fits a small window. Another list that is taller than the window has
/// room for stands in two columns too; one that is taller still scrolls.
pub fn list(ui: &mut Ui, group: GroupId, cx: &mut Cx) {
    let to = AlignTo::of(cx.st.fields.align_to_area);
    // Rows with an option show the ones of the option picked above.
    // The chevron of the Shapes split button has no row: the six shapes
    // are its rows.
    let rows: Vec<&'static Tool> = group
        .tools()
        .filter(|t| t.option().is_none_or(|o| o == to) && t.act != Act::ShapesMenu)
        .collect();
    // Align and Distribute, the longest sections, take a column of their
    // own, first as in the table; the other rows go into the second.
    let lines_up = |t: &Tool| matches!(t.section, Some(Section::Align | Section::Distribute));
    let (mut left, mut right): (Vec<&'static Tool>, Vec<&'static Tool>) =
        rows.iter().copied().partition(|t| lines_up(t));
    if left.is_empty() {
        std::mem::swap(&mut left, &mut right);
    }
    let room = ui.ctx().content_rect().bottom() - ui.next_widget_position().y - 48.0;
    let space = ui.spacing();
    let row = ICON_SIZE + 2.0 * space.button_padding.y + space.item_spacing.y;
    let halved = right.is_empty() && left.len() as f32 * row > room;
    if halved {
        right = left.split_off(left.len().div_ceil(2));
    }
    egui::ScrollArea::vertical()
        .max_height(room.max(120.0))
        .show(ui, |ui| {
            ui.horizontal_top(|ui| {
                let top = ui.min_rect().top();
                column(ui, &left, cx);
                if halved {
                    // Two short columns: the line between them is as tall
                    // as they are, not as the room there is.
                    let tall = ui.min_rect().bottom() - top;
                    ui.scope(|ui| {
                        ui.set_max_height(tall);
                        ui.separator();
                    });
                    column(ui, &right, cx);
                } else if !right.is_empty() {
                    ui.separator();
                    column(ui, &right, cx);
                }
            });
        });
    ui.separator();
    ui.label(RichText::new(FOOTER).weak().small());
}

/// One column of a list, with the section headings.
fn column(ui: &mut Ui, rows: &[&'static Tool], cx: &mut Cx) {
    ui.vertical(|ui| {
        ui.set_width(COLUMN);
        let mut last = None;
        for t in rows {
            if t.section != last
                && let Some(s) = t.section
            {
                heading(ui, s, cx.st);
            }
            last = t.section;
            row(ui, t, cx);
        }
    });
}

/// One row: the action's button (dimmed when it cannot run now) and its
/// pin toggle.
fn row(ui: &mut Ui, t: &'static Tool, cx: &mut Cx) {
    let row_id = ui.make_persistent_id(("flatcraft-tool-row", t.id));
    let last: Option<egui::Rect> = ui.data(|d| d.get_temp(row_id));
    let hovered = last.is_some_and(|r| ui.rect_contains_pointer(r));
    // The row or its pin toggle had the keyboard focus last frame: the
    // toggle stays, so Tab reaches it.
    let focus_id = row_id.with("focus");
    let focused: bool = ui.data(|d| d.get_temp(focus_id)).unwrap_or(false);
    // A split button shows when either of its two ids is pinned, so the
    // row of its main action counts both.
    let mut pin_ids: Vec<&'static str> = vec![t.id];
    if let Some((_, more)) = SPLITS.iter().find(|(main, _)| *main == t.act) {
        pin_ids.push(super::tools::by_act(*more).id);
    }
    let is_pinned = cx
        .snap
        .ribbon_pins
        .iter()
        .any(|p| pin_ids.contains(&p.as_str()));
    let indent = t.section.is_some();
    let mut has_focus = false;
    let row = ui.horizontal(|ui| {
        if indent {
            ui.add_space(ICON_SIZE);
        }
        let main_width = ui.available_width() - ICON_SIZE - 3.0 * ui.spacing().item_spacing.x;
        let ids: Vec<u64> = cx.snap.selection.iter().copied().collect();
        let title = t.live_title(cx.snap, &ids);
        let mut b = egui::Button::image_and_text(image(ui, t.icon, ICON_SIZE), title)
            .min_size(egui::vec2(main_width, 0.0));
        // The shortcut at the right; without one, an empty right part keeps
        // the icon and title at the left.
        b = match t.shortcut() {
            Some(key) => b.shortcut_text(help::hint(key)),
            None => b.right_text(""),
        };
        if let Some(on) = t.selected(cx.st) {
            b = b.selected(on);
        }
        let r = ui.add_enabled(t.blocked(cx.snap).is_none(), b);
        set_name(ui, &r, &t.row_name());
        tool_card(&r, t, cx.snap, true);
        if r.clicked() {
            t.run(cx.snap, cx.st, cx.actions);
            ui.close();
        }
        has_focus = r.has_focus();
        // The card of a split button is its chevron: it has no button of
        // its own to pin.
        let pinnable = !SPLITS.iter().any(|(_, more)| *more == t.act);
        if pinnable && (hovered || is_pinned || focused || has_focus) {
            let (icon, tip, card) = match (is_pinned, hovered) {
                (true, true) => (Icon::PinOff, UNPIN_TIP, UNPIN_CARD),
                (true, false) => (Icon::Pin, UNPIN_TIP, UNPIN_CARD),
                (false, _) => (Icon::Pin, PIN_TIP, PIN_CARD),
            };
            // The card is titled with what the toggle does; its name says
            // which action it pins.
            let r = super::icon_button(ui, icon, super::IconLook::Boxed, tip, card, None);
            set_name(ui, &r, &pin_name(t, is_pinned));
            has_focus |= r.has_focus();
            if r.clicked() {
                // Pinning adds the action's own id; unpinning removes every
                // id that shows its button.
                let ids = if is_pinned {
                    &pin_ids[..]
                } else {
                    &pin_ids[..1]
                };
                for &id in ids {
                    cx.actions.push(Action::SetPin {
                        id,
                        pinned: !is_pinned,
                    });
                }
            }
        }
    });
    ui.data_mut(|d| {
        d.insert_temp(row_id, row.response.rect);
        d.insert_temp(focus_id, has_focus);
    });
}
