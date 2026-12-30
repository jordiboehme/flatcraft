//! A field for a whole number with a minus and a plus: how many of a thing
//! ([`show`]).
//!
//! A click into the field, or Tab, selects the whole number, so typing
//! replaces it. Only digits go in. Enter or leaving the field takes the
//! number, Escape brings the old one back, and an empty field changes
//! nothing. The Up and Down keys count in the field, and holding minus or
//! plus keeps counting. A number outside the range becomes the nearest one
//! in it.
//!
//! The field keeps what is typed by its id. Whoever draws it can take that
//! when the field goes away before it is left ([`finish`]).

use std::ops::RangeInclusive;

use egui::text::{CCursor, CCursorRange};
use egui::{Id, Rect, Response, Role, Ui, vec2};

use super::groups::{card, keep_clicks};
use super::settings::set_name;
use super::theme::Tokens;
use super::{calc, metrics};

/// How long minus or plus is held before it counts on by itself, and how
/// often it counts then, in seconds.
pub const HOLD_AFTER: f64 = 0.4;
pub const HOLD_EVERY: f64 = 0.06;

pub const FIELD_CARD: &str = "A click lets you type a number, and Enter keeps it. Escape brings the old number back. The Up and Down keys count too.";
pub const FEWER_CARD: &str = "One less. Hold it to keep counting down.";
pub const MORE_CARD: &str = "One more. Hold it to keep counting up.";

/// The names of the two buttons of the number `name`, "Number of Rocket".
pub fn fewer_name(name: &str) -> String {
    format!("{name}: one less")
}

pub fn more_name(name: &str) -> String {
    format!("{name}: one more")
}

/// The width of a box: room for three digits between the buttons.
pub const WIDTH: f32 = 2.0 * metrics::ICON_BUTTON + metrics::NUMBER_FIELD;

/// More digits than any range here has, and fewer than overflow.
const MAX_DIGITS: usize = 9;

/// What is typed into a field that was not left yet.
#[derive(Debug, Clone, Default)]
struct Edit {
    text: String,
    /// Something was typed or counted: only then leaving the field takes it.
    changed: bool,
    /// The click that began it still runs, and it selects everything.
    begins: bool,
    pass: u64,
}

/// A button that is held, since when, and how far it counted.
#[derive(Debug, Clone, Copy, Default)]
struct Hold {
    since: f64,
    steps: u32,
}

fn edit_id(id: Id) -> Id {
    id.with("edit")
}

fn read(text: &str, range: &RangeInclusive<u32>) -> Option<u32> {
    let n: u32 = text.parse().ok()?;
    Some(n.clamp(*range.start(), *range.end()))
}

fn edit_of(ctx: &egui::Context, id: Id) -> Option<Edit> {
    ctx.data(|d| d.get_temp(edit_id(id)))
}

/// Whether something is being typed into the box `id`.
pub fn typing(ctx: &egui::Context, id: Id) -> bool {
    edit_of(ctx, id).is_some()
}

/// Whether the box `id`, which was being typed into, was drawn in this pass
/// or the one before.
pub fn drawn(ctx: &egui::Context, id: Id) -> bool {
    edit_of(ctx, id).is_some_and(|e| e.pass + 1 >= ctx.cumulative_pass_nr())
}

/// Ends the typing in the box `id` as leaving the field does, for a field
/// that is not drawn any more: the number it takes, if any.
pub fn finish(ctx: &egui::Context, id: Id, range: RangeInclusive<u32>) -> Option<u32> {
    let edit = edit_of(ctx, id)?;
    ctx.data_mut(|d| d.remove::<Edit>(edit_id(id)));
    ctx.memory_mut(|m| m.surrender_focus(id));
    edit.changed.then(|| read(&edit.text, &range)).flatten()
}

/// Draws the box `id` for `value`, which is called `name` by a screen
/// reader. With `why` it is dimmed and its cards say why. True when the
/// person set the number, also to the one it had: that is when it is typed,
/// stepped or counted, never in the frames between.
pub fn show(
    ui: &mut Ui,
    id: Id,
    name: &str,
    value: &mut u32,
    range: RangeInclusive<u32>,
    why: Option<&str>,
) -> bool {
    let t = Tokens::of(ui.visuals());
    let (rect, _) = ui.allocate_exact_size(vec2(WIDTH, metrics::CONTROL), egui::Sense::hover());
    // Also between two clicks on a button that gets dimmed by the first.
    keep_clicks(ui, rect, id);
    let mut set = None;
    let field = rect.shrink2(vec2(metrics::ICON_BUTTON, 0.0));
    let fades = if why.is_some() {
        ui.visuals().disabled_alpha()
    } else {
        1.0
    };
    let edge = t.field_border.gamma_multiply(fades);
    let line = egui::Stroke::new(metrics::HAIRLINE, edge);
    ui.painter()
        .rect(rect, t.radius, t.surface, line, egui::StrokeKind::Inside);
    for x in [field.left(), field.right()] {
        ui.painter().vline(x, rect.y_range(), line);
    }

    // The field first: a press on a button leaves it, and the button counts
    // on from what was typed.
    if let Some(n) = number_field(ui, id, field, name, *value, &range, why) {
        set = Some(n);
    }
    let now = set.unwrap_or(*value);
    let less = Rect::from_min_max(rect.min, field.left_bottom());
    let more = Rect::from_min_max(field.right_top(), rect.max);
    let lowest = format!("{} is the lowest number.", range.start());
    let highest = format!("{} is the highest number.", range.end());
    let stop = why.or((now <= *range.start()).then_some(lowest.as_str()));
    let n = button(
        ui,
        id.with("less"),
        less,
        "-",
        &fewer_name(name),
        FEWER_CARD,
        stop,
    );
    if n > 0 {
        set = Some(now.saturating_sub(n).max(*range.start()));
    }
    let stop = why.or((now >= *range.end()).then_some(highest.as_str()));
    let n = button(
        ui,
        id.with("more"),
        more,
        "+",
        &more_name(name),
        MORE_CARD,
        stop,
    );
    if n > 0 {
        set = Some(now.saturating_add(n).min(*range.end()));
    }
    if let Some(n) = set {
        *value = n;
    }
    set.is_some()
}

/// One of the two buttons; how many steps it counts in this pass.
fn button(
    ui: &mut Ui,
    id: Id,
    rect: Rect,
    sign: &str,
    name: &str,
    what: &str,
    why: Option<&str>,
) -> u32 {
    let mut builder = egui::UiBuilder::new().max_rect(rect);
    if why.is_some() {
        builder = builder.disabled();
    }
    let ui = &mut ui.new_child(builder);
    let r = ui.interact(rect, id, egui::Sense::click());
    r.widget_info(|| egui::WidgetInfo::labeled(Role::Button, why.is_none(), name));
    if why.is_none() && (r.hovered() || r.has_focus()) {
        let look = ui.style().interact(&r);
        let inside = rect.shrink(metrics::HAIRLINE);
        ui.painter().rect_filled(inside, 0.0, look.weak_bg_fill);
        if r.has_focus() {
            let line = ui.visuals().selection.stroke;
            ui.painter()
                .rect_stroke(inside, 0.0, line, egui::StrokeKind::Inside);
        }
    }
    let ink = ui.visuals().text_color();
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        sign,
        metrics::body(),
        ink,
    );
    card(&r, name, what, why, false);
    counted(ui, &r, id.with("hold"))
}

/// A click counts one when it ends; a button that is held counts by itself
/// after [`HOLD_AFTER`], and its end counts nothing more.
fn counted(ui: &Ui, r: &Response, id: Id) -> u32 {
    let ctx = ui.ctx();
    let held = ctx.data(|d| d.get_temp::<Hold>(id));
    if !r.is_pointer_button_down_on() || !r.enabled() {
        if held.is_some() {
            ctx.data_mut(|d| d.remove::<Hold>(id));
        }
        return u32::from(r.clicked() && held.is_none_or(|h| h.steps == 0));
    }
    let now = ui.input(|i| i.time);
    let mut hold = held.unwrap_or(Hold {
        since: now,
        steps: 0,
    });
    let over = now - hold.since - HOLD_AFTER;
    let due = if over >= 0.0 {
        1 + (over / HOLD_EVERY) as u32
    } else {
        0
    };
    let new = due.saturating_sub(hold.steps);
    hold.steps = due.max(hold.steps);
    ctx.data_mut(|d| d.insert_temp(id, hold));
    let next = if over < 0.0 { -over } else { HOLD_EVERY };
    ctx.request_repaint_after(std::time::Duration::from_secs_f64(next));
    new
}

/// The field between the buttons; the number the person set in this pass.
fn number_field(
    ui: &mut Ui,
    id: Id,
    rect: Rect,
    name: &str,
    value: u32,
    range: &RangeInclusive<u32>,
    why: Option<&str>,
) -> Option<u32> {
    let ctx = ui.ctx().clone();
    let (_, escape) = calc::keys(&ctx);
    let mut edit = edit_of(&ctx, id);
    let mut steps = 0;
    if ctx.memory(|m| m.has_focus(id)) {
        steps = ui.input_mut(|i| {
            only_digits(&mut i.events);
            let up = i.count_and_consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp);
            let down = i.count_and_consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown);
            up as i64 - down as i64
        });
    }
    let mut text = edit
        .as_ref()
        .map_or_else(|| value.to_string(), |e| e.text.clone());
    if steps != 0 {
        let from = i64::from(read(&text, range).unwrap_or(value));
        let to = (from + steps).clamp(i64::from(*range.start()), i64::from(*range.end()));
        text = to.to_string();
    }
    let mut builder = egui::UiBuilder::new().max_rect(rect);
    if why.is_some() {
        builder = builder.disabled();
    }
    let mut child = ui.new_child(builder);
    let out = egui::TextEdit::singleline(&mut text)
        .id(id)
        .frame(egui::Frame::NONE)
        .margin(egui::Margin::symmetric(metrics::FIELD_MARGIN.x as i8, 0))
        .font(metrics::body())
        .align(egui::Align2::CENTER_CENTER)
        .desired_width(rect.width() - 2.0 * metrics::FIELD_MARGIN.x)
        .min_size(rect.size())
        .show(&mut child);
    let r = out.response.response;
    set_name(ui, &r, name);
    card(&r, name, FIELD_CARD, why, false);
    text.retain(|c| c.is_ascii_digit());
    text.truncate(MAX_DIGITS);

    let focus = r.has_focus() && why.is_none();
    if focus {
        let line = ui.visuals().selection.stroke;
        ui.painter()
            .rect_stroke(rect, 0.0, line, egui::StrokeKind::Inside);
        let e = edit.get_or_insert_with(|| Edit {
            begins: true,
            ..Edit::default()
        });
        e.changed |= steps != 0 || r.changed();
        e.text = text;
        e.pass = ctx.cumulative_pass_nr();
        if e.begins || steps != 0 {
            // Not only now: the click that began it would set the cursor.
            let all = CCursorRange::two(CCursor::new(0), CCursor::new(e.text.len()));
            let mut state = out.state;
            state.cursor.set_char_range(Some(all));
            state.store(&ctx, id);
            e.begins = ui.input(|i| i.pointer.any_down());
            ctx.request_repaint();
        }
        let e = e.clone();
        ctx.data_mut(|d| d.insert_temp(edit_id(id), e));
        return None;
    }
    // A screen reader sets the text without going into the field.
    let mut edit = edit.or_else(|| r.changed().then(Edit::default))?;
    ctx.data_mut(|d| d.remove::<Edit>(edit_id(id)));
    // What came in together with the key that left the field.
    edit.changed |= r.changed();
    (edit.changed && !escape)
        .then(|| read(&text, range))
        .flatten()
}

/// Lets nothing but digits into the field: a letter would otherwise take
/// the place of the selected number.
fn only_digits(events: &mut Vec<egui::Event>) {
    events.retain_mut(|e| {
        let (egui::Event::Text(text) | egui::Event::Paste(text)) = e else {
            return true;
        };
        text.retain(|c| c.is_ascii_digit());
        !text.is_empty()
    });
}
