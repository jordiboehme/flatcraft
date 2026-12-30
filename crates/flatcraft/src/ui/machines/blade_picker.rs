//! The list to pick a blade from: 45° and 60°, then the blades of the
//! material tree that have a maker, in one foldable group per maker, and
//! "Other blade" below it. It shares its parts with the pickers of the
//! inspector ([`picker`]).
//!
//! Keys: the search has them when the list opens. Enter picks the first
//! match, Down goes into the list; there Up, Down, Home and End go through
//! it, Right and Left unfold and fold a maker, Enter picks, Escape closes
//! the list. A dialog around it sees neither that Enter nor that Escape.

use egui::accesskit::Role;
use egui::{Align, EventFilter, Id, Key, Modifiers, Rect, Response, RichText, Ui, vec2};
use flatcraft_engine::machine_tools::blade_name;
use flatcraft_materials::layers::{fold, text_matches};
use flatcraft_materials::model::Blade;

use super::tools::millimetres;
use crate::ui::inspector::{blocks, picker};
use crate::ui::settings::set_name;
use crate::ui::theme::Tokens;
use crate::ui::{groups, metrics};

// ---------------------------------------------------------------- texts

pub const SEARCH: &str = "Search the blades";
const SEARCH_EMPTY: &str = "Type to find...";
pub const SEARCH_CARD: &str = "Finds a blade by its maker, a number from the packet, an angle or what you cut, for example \"roland 60\".\nEnter takes the first blade of the list.";
/// Beside a blade that is only an angle.
const ANY_MAKER: &str = "any maker";
pub const OTHER: &str = "Other blade";
pub const OTHER_CARD: &str = "For a blade that is not on this list. You type its offset, which stands on the packet or on the page of the maker.";
pub const NOTHING: &str = "No blade here has that. Pick Other blade and type its offset.";
/// The card of the field that opens the list.
pub const FIELD_CARD: &str = "Which blade it is. Pick it by its maker and name, or by its angle, and its offset follows. The name stands on the packet.";

/// The card of a maker, folded or not.
pub fn maker_card(maker: &str, open: bool) -> String {
    match open {
        true => format!("Folds the blades of {maker}."),
        false => format!("Shows the blades of {maker}."),
    }
}

/// What stands beside a blade: its angle, unless its name says it, and what
/// it is for.
pub fn about(b: &Blade) -> String {
    let suits = b.suits.as_deref().unwrap_or_default();
    let angle = b.angle_deg.map(|a| format!("{a}°"));
    match angle.filter(|a| !b.name.contains(a.as_str())) {
        Some(angle) => format!("{angle}, {suits}"),
        None => suits.to_string(),
    }
}

/// The card of a blade with a maker.
pub fn blade_card(b: &Blade) -> String {
    let mut text = format!(
        "Sets the offset to {} mm.",
        millimetres(b.offset_mm.unwrap_or_default())
    );
    if let Some(shank) = b.shank_mm {
        text += &format!(
            " Its shank is {} mm thick, and your holder has to take that.\nThe shank is the round part that goes into the holder.",
            millimetres(shank)
        );
    }
    if let Some(note) = &b.note {
        text = crate::ui::groups::with_more(&text, note);
    }
    text
}

/// The card of a blade that is only an angle.
pub fn angle_card(angle_deg: f64, offset: Option<f64>) -> String {
    match offset {
        Some(mm) => format!(
            "A {angle_deg}° blade of any maker. Sets the offset to {} mm.",
            millimetres(mm)
        ),
        None => format!(
            "A {angle_deg}° blade of any maker. FlatCraft knows no offset for it on this plotter. You find it on the packet."
        ),
    }
}

/// The name of a blade in the group of its maker.
fn short_name(b: &Blade) -> String {
    let maker = b.maker.as_deref().unwrap_or_default();
    let rest = b.name.strip_prefix(maker).unwrap_or(&b.name).trim_start();
    let mut chars = rest.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => b.name.clone(),
    }
}

// ---------------------------------------------------------------- data

/// What the list is drawn from.
#[derive(Debug, Clone, Default)]
pub(crate) struct Blades {
    /// The blades with a maker, one maker after the other.
    pub(crate) named: Vec<Blade>,
    /// The offsets of a 45 and of a 60 degree blade on this plotter.
    pub(crate) at_45: Option<f64>,
    pub(crate) at_60: Option<f64>,
}

impl Blades {
    pub(crate) fn of(s: &flatcraft_engine::session::Session, preset: &str) -> Self {
        Self {
            named: s.materials.data.named_blades().cloned().collect(),
            at_45: s.named_offset(preset, 45.0),
            at_60: s.named_offset(preset, 60.0),
        }
    }

    pub(crate) fn get(&self, id: &str) -> Option<&Blade> {
        self.named.iter().find(|b| b.id == id)
    }

    /// The offset of a blade that is only an angle.
    pub(crate) fn at(&self, angle_deg: f64) -> Option<f64> {
        if angle_deg == 45.0 {
            self.at_45
        } else {
            self.at_60
        }
    }
}

/// What was picked.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Pick {
    Angle(f64),
    /// The id of a blade with a maker.
    Named(String),
    Other,
}

enum Row<'a> {
    Angle(f64),
    /// A maker, how many blades it has, and whether it is unfolded.
    Maker(&'a str, usize, bool),
    Blade(&'a Blade),
}

impl Row<'_> {
    fn id(&self, list: Id) -> Id {
        match self {
            Row::Angle(a) => list.with(("angle", a.to_bits())),
            Row::Maker(m, ..) => list.with(("maker", *m)),
            Row::Blade(b) => list.with(("blade", &b.id)),
        }
    }

    fn pick(&self) -> Option<Pick> {
        match self {
            Row::Angle(a) => Some(Pick::Angle(*a)),
            Row::Maker(..) => None,
            Row::Blade(b) => Some(Pick::Named(b.id.clone())),
        }
    }
}

/// The rows of the list: with a search only what fits it, unfolded.
fn rows<'a>(blades: &'a Blades, look: &Look) -> Vec<Row<'a>> {
    let searches = !fold(&look.query).is_empty();
    let fits = |text: String| text_matches(&fold(&text), &look.query);
    let mut rows: Vec<Row<'a>> = [45.0, 60.0]
        .into_iter()
        .filter(|a| fits(format!("{} {ANY_MAKER}", blade_name(*a))))
        .map(Row::Angle)
        .collect();
    for group in blades.named.chunk_by(|a, b| a.maker == b.maker) {
        let maker = group[0].maker.as_deref().unwrap_or_default();
        let shown: Vec<&Blade> = (group.iter())
            .filter(|b| {
                let note = b.note.as_deref().unwrap_or_default();
                fits(format!("{} {} {note}", b.name, about(b)))
            })
            .collect();
        if shown.is_empty() {
            continue;
        }
        let open = searches || look.open.iter().any(|m| m == maker);
        rows.push(Row::Maker(maker, shown.len(), open));
        if open {
            rows.extend(shown.into_iter().map(Row::Blade));
        }
    }
    rows
}

// ---------------------------------------------------------------- the list

/// How the open list looks, in egui's memory.
#[derive(Debug, Clone, Default)]
struct Look {
    query: String,
    /// The unfolded makers.
    open: Vec<String>,
    /// The pass it was drawn in last, and for how many it is open.
    pass: u64,
    passes: u32,
    /// The row that had the keys.
    at: Option<usize>,
}

/// The button that says `label` and the list under it. `open` opens the
/// list now. `current` is what is picked.
pub(crate) fn show(
    ui: &mut Ui,
    id: Id,
    label: &str,
    blades: &Blades,
    current: Option<&Pick>,
    open: bool,
) -> (Response, Option<Pick>) {
    if open {
        egui::Popup::open_id(ui.ctx(), id);
    }
    let shown = picker::show(ui, id, label, metrics::BLADE_PICKER_W, |ui, _| {
        body(ui, id, blades, current)
    });
    if shown.open {
        // They belong to the list, not to a dialog around it.
        ui.input_mut(|i| {
            i.consume_key(Modifiers::NONE, Key::Enter);
            i.consume_key(Modifiers::NONE, Key::Escape);
        });
        let closed = !egui::Popup::is_id_open(ui.ctx(), id);
        if closed && !ui.input(|i| i.pointer.any_click()) {
            // Closed with a key: the keys go on where they were.
            shown.button.request_focus();
        }
    }
    (shown.button, shown.picked)
}

fn body(ui: &mut Ui, id: Id, blades: &Blades, current: Option<&Pick>) -> Option<Pick> {
    let t = Tokens::of(ui.visuals());
    let look_id = id.with("look");
    let pass = ui.ctx().cumulative_pass_nr();
    let mut look: Look = ui.data(|d| d.get_temp(look_id)).unwrap_or_default();
    if look.pass + 1 < pass || look.passes == 0 {
        // A new look: no search, and only the maker of the picked blade
        // unfolded.
        look = Look::default();
        if let Some(Pick::Named(b)) = current {
            look.open
                .extend(blades.get(b).and_then(|b| b.maker.clone()));
        }
    }
    look.pass = pass;
    look.passes = look.passes.saturating_add(1);
    ui.spacing_mut().item_spacing.y = 0.0;

    let search_id = id.with("search");
    let search = ui.add(
        egui::TextEdit::singleline(&mut look.query)
            .id(search_id)
            .hint_text(SEARCH_EMPTY)
            .desired_width(f32::INFINITY),
    );
    set_name(ui, &search, SEARCH);
    groups::card(&search, SEARCH, SEARCH_CARD, None, true);
    let enter = search.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
    ui.add_space(metrics::SPACE_4);

    let rows = rows(blades, &look);
    let other_id = id.with("other");
    let mut ids: Vec<Id> = rows.iter().map(|r| r.id(id)).collect();
    ids.push(other_id);
    // Before the rows: one that is clicked with a key loses the keys.
    let at = ui.memory(|m| ids.iter().position(|id| m.has_focus(*id)));
    // The list follows the keys, not the wheel.
    let comes = at.filter(|at| Some(*at) != look.at);
    look.at = at;

    let mut picked = None;
    let mut folds: Option<&str> = None;
    // As high whatever is folded, so nothing below it jumps.
    let list = picker::list(id, metrics::FONT_LIST_H).auto_shrink(false);
    // The bar shows without a pointer on it: there are more blades.
    let bar = &mut ui.spacing_mut().scroll;
    bar.dormant_handle_opacity = bar.interact_handle_opacity;
    list.show(ui, |ui| {
        for (i, row) in rows.iter().enumerate() {
            let pick = row.pick();
            let selected = pick.is_some() && pick.as_ref() == current;
            let r = draw(ui, &t, row, blades, ids[i], selected);
            let title = match row {
                Row::Angle(a) => blade_name(*a),
                Row::Maker(m, ..) => m.to_string(),
                Row::Blade(b) => b.name.clone(),
            };
            groups::card(&r, &title, &card(row, blades), None, true);
            if comes == Some(i) {
                let more = vec2(0.0, metrics::ROW / 2.0);
                ui.scroll_to_rect(r.rect.expand2(more), None);
            }
            if r.clicked() {
                match row {
                    Row::Maker(m, ..) => folds = Some(m),
                    _ => picked = row.pick(),
                }
            }
        }
        if rows.is_empty() {
            blocks::note(ui, NOTHING, t.text_dim);
        }
    });
    ui.add_space(metrics::SPACE_4);
    blocks::rule(ui);
    if other_row(ui, other_id).clicked() {
        picked = Some(Pick::Other);
    }

    // The keys, after the rows.
    let pressed = |ui: &Ui, key| ui.input(|i| i.key_pressed(key));
    let mut to = None;
    if let Some(at) = at {
        let (sideways, back) = (pressed(ui, Key::ArrowRight), pressed(ui, Key::ArrowLeft));
        match rows.get(at) {
            Some(Row::Maker(m, _, open)) if *open && back || !*open && sideways => {
                folds = Some(m);
            }
            Some(Row::Blade(_)) if back => {
                to = rows[..at].iter().rposition(|r| matches!(r, Row::Maker(..)));
            }
            _ => {}
        }
        if pressed(ui, Key::ArrowUp) && at == 0 {
            ui.memory_mut(|m| m.request_focus(search_id));
        } else {
            to = to.or(picker::next(ui, at, ids.len()));
        }
    } else if search.has_focus() && pressed(ui, Key::ArrowDown) {
        to = Some(0);
    } else if enter {
        // Nothing typed says nothing about the blade.
        let first = rows.iter().find_map(Row::pick);
        picked = first.filter(|_| !fold(&look.query).is_empty());
        if picked.is_none() {
            search.request_focus();
        }
    } else if look.passes <= 2 || ui.memory(|m| m.focused().is_none()) {
        // Ready to type: the button takes the keys with the click that
        // opened the list, so the field asks again.
        search.request_focus();
    }
    if let Some(id) = to.and_then(|to| ids.get(to)) {
        ui.memory_mut(|m| m.request_focus(*id));
        ui.ctx().request_repaint();
    } else if let Some(at) = at {
        // The arrows belong to the list.
        let filter = EventFilter {
            vertical_arrows: true,
            horizontal_arrows: true,
            ..EventFilter::default()
        };
        ui.memory_mut(|m| m.set_focus_lock_filter(ids[at], filter));
    }
    if let Some(m) = folds.filter(|_| fold(&look.query).is_empty()) {
        if look.open.iter().any(|o| o == m) {
            look.open.retain(|o| o != m);
        } else {
            look.open.push(m.to_string());
        }
        ui.ctx().request_repaint();
    }
    ui.data_mut(|d| d.insert_temp(look_id, look));
    picked
}

/// One row, with its card.
fn draw(
    ui: &mut Ui,
    t: &Tokens,
    row: &Row<'_>,
    blades: &Blades,
    id: Id,
    selected: bool,
) -> Response {
    let (name, right) = match row {
        Row::Angle(a) => (blade_name(*a), ANY_MAKER.to_string()),
        Row::Maker(m, n, _) => (m.to_string(), n.to_string()),
        Row::Blade(b) => (b.name.clone(), about(b)),
    };
    let r = picker::row(ui, id, metrics::ROW, &name, selected);
    if let Row::Maker(m, _, open) = row {
        r.widget_info(|| egui::WidgetInfo::labeled(Role::Button, true, *m));
        ui.ctx().accesskit_node_builder(r.id, |node| {
            node.set_expanded(*open);
        });
    }
    // What shows beside the name, for the screen reader, and the offset.
    let offset = match row {
        Row::Angle(a) => blades.at(*a),
        Row::Maker(..) => None,
        Row::Blade(b) => b.offset_mm,
    };
    let says = match (row, offset) {
        (Row::Maker(_, 1, _), _) => "1 blade".to_string(),
        (Row::Maker(_, n, _), _) => format!("{n} blades"),
        (_, Some(mm)) => format!("{right}, offset {} mm", millimetres(mm)),
        (_, None) => right.clone(),
    };
    ui.ctx()
        .accesskit_node_builder(r.id, |node| node.set_description(says));
    if !ui.is_rect_visible(r.rect) {
        return r;
    }
    let mut left = r.rect.left() + metrics::SPACE_8;
    let (text, font) = match row {
        Row::Angle(_) => (name.clone(), metrics::body()),
        Row::Maker(_, _, open) => {
            let c = egui::pos2(left + metrics::SPACE_4, r.rect.center().y);
            blocks::caret(ui.painter(), c, *open, t.text_dim);
            left += metrics::CARET_SLOT;
            (name.clone(), metrics::section_title())
        }
        Row::Blade(b) => {
            left += metrics::CARET_SLOT;
            (short_name(b), metrics::body())
        }
    };
    let end = r.rect.right() - metrics::SPACE_12;
    let y = r.rect.center().y;
    let one = |text: &str, font, ink, x: f32, width: f32, align| -> Rect {
        blocks::one_line(
            ui.painter(),
            text,
            font,
            ink,
            egui::pos2(x, y),
            width,
            align,
        )
    };
    let shown = one(&text, font, t.text, left, end - left, Align::LEFT);
    let from = shown.right() + metrics::SPACE_12;
    let room = (end - from).max(0.0);
    one(
        &right,
        metrics::secondary(),
        t.text_dim,
        end,
        room,
        Align::RIGHT,
    );
    r
}

/// The card of a row.
fn card(row: &Row<'_>, blades: &Blades) -> String {
    match row {
        Row::Angle(a) => angle_card(*a, blades.at(*a)),
        Row::Maker(m, _, open) => maker_card(m, *open),
        Row::Blade(b) => blade_card(b),
    }
}

/// "Other blade" under the list, always in view.
fn other_row(ui: &mut Ui, id: Id) -> Response {
    let r = picker::row(ui, id, metrics::ROW, OTHER, false);
    groups::card(&r, OTHER, OTHER_CARD, None, true);
    let at = egui::pos2(r.rect.left() + metrics::SPACE_8, r.rect.center().y);
    let ink = ui.visuals().hyperlink_color;
    let width = r.rect.width() - 2.0 * metrics::SPACE_8;
    blocks::one_line(
        ui.painter(),
        OTHER,
        metrics::body(),
        ink,
        at,
        width,
        Align::LEFT,
    );
    r
}

// ---------------------------------------------------------------- the size

/// The line when the size of a blade was typed as its offset.
pub fn size_line(half_mm: f64) -> String {
    format!(
        "That looks like the size of the blade. The offset is half of it: {} mm.",
        millimetres(half_mm)
    )
}

/// The button under it, and its card.
pub fn use_half(half_mm: f64) -> String {
    format!("Use {}", millimetres(half_mm))
}

pub fn use_half_card(half_mm: f64) -> String {
    format!(
        "Puts {} mm into the field above.\n0.9 and 1.5 mm are how thick such blades are. The tip stands half of that off the middle.",
        millimetres(half_mm)
    )
}

/// That line with its button. True when it was clicked.
pub(crate) fn size_hint(ui: &mut Ui, t: &Tokens, half_mm: f64) -> bool {
    let line = RichText::new(size_line(half_mm)).color(t.warn_text);
    ui.add(egui::Label::new(line).wrap());
    let label = use_half(half_mm);
    let r = ui.button(&label);
    groups::card(&r, &label, &use_half_card(half_mm), None, false);
    if r.clicked() {
        // An Enter on it is used up: it does not press a dialog's button.
        ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter));
    }
    r.clicked()
}
