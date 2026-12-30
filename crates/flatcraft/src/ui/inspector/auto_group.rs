//! The sections of the object inspector for an auto group selected
//! whole, above Cut: the Auto-arrange section, and the Auto-copy section,
//! which starts with how many copies the group holds. Both hold the
//! group's shared settings (layout, where the rows sit, spacing, turning,
//! and whether the objects keep clear of the others), then how many do
//! not fit, if any, and end with "Turn into a normal group". Every change
//! is one `group.set_auto_arrange` or `group.set_auto_copy` with only the
//! changed setting, so one step to undo; a value that is already set
//! sends nothing.

use egui::Ui;
use flatcraft_core::auto_arrange::{
    Across, AutoArrange, Down, Layout, MAX_AUTO_COPIES, SPACING_MM,
};
use flatcraft_core::document::ObjectId;
use flatcraft_core::numexpr::Field;
use flatcraft_engine::auto_group::Kind;
use flatcraft_engine::auto_group::copies::{self, LIMIT_NOTE};
use serde_json::{Value, json};

use super::super::auto_group::{MAKE_PLAIN_CARD, MAKE_PLAIN_COPY_CARD, MAKE_PLAIN_LABEL};
use super::super::calc::{self, Number};
use super::super::prepare::Snapshot;
use super::super::settings::set_name;
use super::super::theme::Tokens;
use super::super::{Action, auto_group, fit, groups, offset_preview, tools};
use super::blocks;
use super::tool_card;

/// The section's id (its open state is remembered under it).
pub const SECTION: &str = "object.auto_arrange_section";

/// The section's title, also the accessible name of its header.
pub const TITLE: &str = "Auto-arrange";

/// The section's hover card.
pub const SECTION_CARD: &str = "This group keeps its objects arranged inside its frame. Drag the frame or change a setting here, and they find their new places.";

/// Why Across and Down are dimmed in Pack tight.
pub const PACK_ONLY: &str =
    "Pack tight finds its own places. Switch Layout to Grid to line up rows.";

/// Why Allow turning is dimmed in Grid.
pub const GRID_NO_TURN: &str = "Grid never turns objects: a turned one would make its row taller for nothing. Switch Layout to Pack tight to allow turning.";

/// Why Fit is dimmed in Grid.
pub const GRID_BY_BOXES: &str =
    "Grid puts the boxes in rows. Switch Layout to Pack tight to go by the shape.";

/// Why Fit is dimmed in an Auto-copy group.
pub const COPIES_BY_BOXES: &str = "Auto-copy packs its copies by boxes. Turn this into a normal group and make an Auto-arrange group of it to go by the shape.";

/// The label of the line that says how many objects do not fit.
pub const OVERFLOW_LABEL: &str = "Left out";

/// The hover card of that line.
pub const OVERFLOW_CARD: &str = "These objects wait in a row under the frame and are not cut.\nMake the frame bigger, lower the spacing, or take some objects out of the group.";

/// The hover card of that line in the Auto-copy section.
pub const COPY_OVERFLOW_CARD: &str = "These copies wait in a row under the frame and are not cut.\nMake the frame bigger, lower the spacing, or lower the count if you set one.";

/// The Auto-copy section's id (its open state is remembered under it).
pub const COPY_SECTION: &str = "object.auto_copy_section";

/// The Auto-copy section's title, also the accessible name of its header.
pub const COPY_TITLE: &str = "Auto-copy";

/// The Auto-copy section's hover card.
pub const COPY_SECTION_CARD: &str = "This group fills its frame with linked copies of one object or group. Drag the frame, or set how many here.";

/// The switch between "as many as fit" and a set count.
pub const FIT_LABEL: &str = "As many as fit";

/// The hover card of that switch.
pub const FIT_CARD: &str = "On: the frame decides how many copies there are. Off: you set the number, and copies that do not fit wait under the frame.";

/// The field of the set count.
pub const COUNT_LABEL: &str = "Copies";

/// The hover card of that field.
pub const COUNT_CARD: &str = "How many the group holds, the original included, 1 to 500. Handy when you need exactly 9 stickers.";

/// Why the count field is dimmed while the frame decides.
pub const COUNT_DIMMED: &str = "Switch As many as fit off to set a number.";

/// The label of the line that says the group stopped at the limit.
pub const LIMIT_LABEL: &str = "Limit";

/// The hover card of that line.
pub const LIMIT_CARD: &str = "500 copies is the most one group makes, so the window stays quick. Need more? Make a second group next to this one.";

/// The command whose labels and cards the rows take (the section sends
/// `group.set_auto_arrange`, the same fields).
const COMMAND: &str = "group.auto_arrange";

/// The parameters of the rows, in their order.
const KEYS: [&str; 7] = [
    "layout",
    "across",
    "down",
    "spacing_mm",
    "fit",
    "allow_turning",
    "around_others",
];

/// The label and the whole hover card of the row of `key`: the card of
/// `tools::FIELD_CARDS`, with the range and the calculation hint for the
/// spacing.
fn row_of(key: &str) -> (&'static str, String) {
    let s = tool_card::spec(COMMAND, key)
        .unwrap_or_else(|| panic!("{COMMAND} has no parameter {key} in its schema and labels"));
    (s.label, tool_card::card_text(&s))
}

/// Every row of the section as (accessible name, card), for the card
/// tests. The overflow line shows only when objects do not fit.
pub fn rows() -> Vec<(&'static str, String)> {
    KEYS.iter().map(|k| row_of(k)).collect()
}

/// The section's summary: "Pack tight · 5 mm" or
/// "Grid · Spread · Top · 5 mm".
pub fn summary(a: &AutoArrange) -> String {
    let spacing = format!("{} mm", tools::trim_number(a.spacing_mm));
    match a.layout {
        Layout::Pack => format!("{} · {spacing}", a.layout.label()),
        Layout::Grid => format!(
            "{} · {} · {} · {spacing}",
            a.layout.label(),
            a.across.label(),
            a.down.label()
        ),
    }
}

/// The card of the count field: [`COUNT_CARD`] and the calculation hint.
fn count_card() -> String {
    calc::with_hint(COUNT_CARD, flatcraft_core::numexpr::Kind::Plain)
}

/// Every row of the Auto-copy section as (accessible name, card), for the
/// card tests: the count rows, then the shared rows. The limit line and
/// the overflow line show only when they apply.
pub fn copy_rows() -> Vec<(&'static str, String)> {
    let mut out = vec![
        (FIT_LABEL, FIT_CARD.to_string()),
        (COUNT_LABEL, count_card()),
    ];
    out.extend(rows());
    out
}

/// The Auto-copy section's summary, `members` being how many units the
/// group holds: "As many as fit · Pack tight · 5 mm",
/// "9 copies · Grid · Spread · Top · 5 mm", or at the limit
/// "500 copies, the limit · Pack tight · 5 mm".
pub fn copy_summary(a: &AutoArrange, members: usize) -> String {
    let count = match a.copies.and_then(|c| c.count) {
        Some(1) => "1 copy".to_string(),
        Some(n) => format!("{n} copies"),
        None if copies::filled_to_limit(a, members) => format!("{members} copies, the limit"),
        None => FIT_LABEL.to_string(),
    };
    format!("{count} · {}", summary(a))
}

/// How many units Auto-copy group `group` holds now.
fn members_of(snap: &Snapshot, group: u64) -> usize {
    snap.tree.children(Some(ObjectId(group))).len()
}

/// The section, for the Auto-arrange group `group` selected whole, whose
/// value is `a`.
pub fn section(
    ui: &mut Ui,
    snap: &Snapshot,
    group: u64,
    a: &AutoArrange,
    actions: &mut Vec<Action>,
) {
    blocks::section(
        ui,
        SECTION,
        TITLE,
        SECTION_CARD,
        &summary(a),
        true,
        |ui| {
            let overflow = auto_group::overflow_count(snap, group);
            let mut labels = shared_labels();
            if overflow > 0 {
                labels.push(OVERFLOW_LABEL);
            }
            blocks::labels(ui, &labels);
            shared_rows(ui, snap, group, a, "group.set_auto_arrange", actions);
            overflow_line(ui, a, overflow);
            make_plain_button(ui, snap, group, MAKE_PLAIN_CARD, actions);
        },
        None,
    );
}

/// The Auto-copy section, for the Auto-copy group `group` selected whole,
/// whose value is `a`: how many copies first, then the shared rows, the
/// limit line when "as many as fit" stopped at the limit, the overflow
/// line, and "Turn into a normal group".
pub fn copy_section(
    ui: &mut Ui,
    snap: &Snapshot,
    group: u64,
    a: &AutoArrange,
    actions: &mut Vec<Action>,
) {
    let members = members_of(snap, group);
    blocks::section(
        ui,
        COPY_SECTION,
        COPY_TITLE,
        COPY_SECTION_CARD,
        &copy_summary(a, members),
        true,
        |ui| copy_body(ui, snap, group, a, members, actions),
        None,
    );
}

fn copy_body(
    ui: &mut Ui,
    snap: &Snapshot,
    group: u64,
    a: &AutoArrange,
    members: usize,
    actions: &mut Vec<Action>,
) {
    let doc_id = snap.doc_id;
    let set = |mut params: Value| {
        params["group_id"] = json!(group);
        Action::run(doc_id, "group.set_auto_copy", params)
    };
    let overflow = auto_group::overflow_count(snap, group);
    let limit = copies::filled_to_limit(a, members);
    let mut labels = vec![COUNT_LABEL];
    labels.extend(shared_labels());
    if limit {
        labels.push(LIMIT_LABEL);
    }
    if overflow > 0 {
        labels.push(OVERFLOW_LABEL);
    }
    blocks::labels(ui, &labels);

    // As many as fit, or a set count. Switching it off keeps the count
    // the group holds now; on again, the frame decides.
    let count = a.copies.and_then(|c| c.count);
    let fit = count.is_none();
    if blocks::switch_row(ui, FIT_LABEL, FIT_CARD, fit, None).clicked() {
        let n = u32::try_from(members)
            .unwrap_or(MAX_AUTO_COPIES)
            .clamp(1, MAX_AUTO_COPIES);
        actions.push(set(if fit {
            json!({ "count": n })
        } else {
            json!({ "count": null })
        }));
    }
    // The count: a typed value out of range is refused by the field,
    // never clamped. Its edit is kept per document and group.
    let shown = count.map_or(members as f64, f64::from);
    let mut v = shown;
    let mut typed = false;
    let why = fit.then_some(COUNT_DIMMED);
    let card = count_card();
    blocks::row_dimmed(ui, COUNT_LABEL, &card, why, None, |ui| {
        let spec = Number::new(
            Field::plain()
                .integer()
                .range(1.0, f64::from(MAX_AUTO_COPIES)),
        )
        .width(ui.available_width());
        let (r, t) = calc::number(
            ui,
            ("flatcraft-auto-copy", (doc_id, group), "count"),
            why.is_none(),
            &mut v,
            &spec,
        );
        typed = t;
        r
    });
    if typed && why.is_none() && v != shown {
        actions.push(set(json!({ "count": v.round() as u32 })));
    }

    shared_rows(ui, snap, group, a, "group.set_auto_copy", actions);
    if limit {
        blocks::data_row(ui, LIMIT_LABEL, LIMIT_CARD, LIMIT_NOTE, None);
    }
    overflow_line(ui, a, overflow);
    make_plain_button(ui, snap, group, MAKE_PLAIN_COPY_CARD, actions);
}

/// The labels of the shared rows that sit in the label column (the
/// switches carry their own).
fn shared_labels() -> Vec<&'static str> {
    KEYS[..5].iter().map(|k| row_of(k).0).collect()
}

/// The overflow line, when `overflow` members do not fit, with the card
/// of the group's kind.
fn overflow_line(ui: &mut Ui, a: &AutoArrange, overflow: usize) {
    if overflow == 0 {
        return;
    }
    let kind = Kind::of(a);
    let card = match kind {
        Kind::Copy => COPY_OVERFLOW_CARD,
        Kind::Arrange => OVERFLOW_CARD,
    };
    blocks::data_row(
        ui,
        OVERFLOW_LABEL,
        card,
        &flatcraft_engine::auto_group::overflow_note(kind, overflow),
        None,
    );
}

/// "Turn into a normal group" with `card`: `group.make_plain`.
fn make_plain_button(
    ui: &mut Ui,
    snap: &Snapshot,
    group: u64,
    card: &str,
    actions: &mut Vec<Action>,
) {
    let mut clicked = false;
    blocks::buttons_line(ui, |ui| {
        let r = ui.add(egui::Button::new(MAKE_PLAIN_LABEL));
        set_name(ui, &r, MAKE_PLAIN_LABEL);
        groups::card(&r, MAKE_PLAIN_LABEL, card, None, false);
        clicked = r.clicked();
    });
    if clicked {
        actions.push(Action::run(
            snap.doc_id,
            "group.make_plain",
            json!({ "group_id": group }),
        ));
    }
}

/// The rows both kinds share: layout, across, down, spacing, turning and
/// around others. Each change is one `command` (`group.set_auto_arrange`
/// or `group.set_auto_copy`, which take the same fields) with only the
/// changed value. The caller sets the label column first.
fn shared_rows(
    ui: &mut Ui,
    snap: &Snapshot,
    group: u64,
    a: &AutoArrange,
    command: &'static str,
    actions: &mut Vec<Action>,
) {
    let doc_id = snap.doc_id;
    let set = |mut params: Value| {
        params["group_id"] = json!(group);
        Action::run(doc_id, command, params)
    };
    let [layout, across, down, spacing, fit, turning, around] = KEYS.map(row_of);
    let grid = a.layout == Layout::Grid;
    let rows_why = (!grid).then_some(PACK_ONLY);

    let layouts = [Layout::Pack, Layout::Grid];
    if let Some(l) = choice(
        ui,
        "auto-layout",
        &layout,
        &layouts,
        a.layout,
        None,
        Layout::label,
    ) {
        actions.push(set(json!({ "layout": l.key() })));
    }
    let acrosses = [Across::Left, Across::Centre, Across::Right, Across::Spread];
    if let Some(c) = choice(
        ui,
        "auto-across",
        &across,
        &acrosses,
        a.across,
        rows_why,
        Across::label,
    ) {
        actions.push(set(json!({ "across": c.key() })));
    }
    let downs = [Down::Top, Down::Middle, Down::Bottom, Down::Spread];
    if let Some(d) = choice(
        ui,
        "auto-down",
        &down,
        &downs,
        a.down,
        rows_why,
        Down::label,
    ) {
        actions.push(set(json!({ "down": d.key() })));
    }

    // The spacing: typed values out of range are refused by the field,
    // never clamped. Its edit is kept per document and group, so it never
    // lands on another one.
    let mut v = a.spacing_mm;
    let mut typed = false;
    blocks::row(ui, spacing.0, &spacing.1, None, |ui| {
        let w = ui.available_width() - unit_width(ui, "mm") - ui.spacing().item_spacing.x;
        let spec = Number::new(Field::length().range(*SPACING_MM.start(), *SPACING_MM.end()))
            .decimals(0, 2)
            .unit("mm")
            .width(w);
        let (r, t) = calc::number(
            ui,
            ("flatcraft-auto-arrange", (doc_id, group), "spacing"),
            true,
            &mut v,
            &spec,
        );
        typed = t;
        r
    });
    if typed && v != a.spacing_mm {
        actions.push(set(json!({ "spacing_mm": v })));
    }

    let copies = Kind::of(a) == Kind::Copy;
    let fit_why = match (copies, grid) {
        (true, _) => Some(COPIES_BY_BOXES),
        (false, true) => Some(GRID_BY_BOXES),
        (false, false) => None,
    };
    if let Some(f) = fit::row(ui, (fit.0, &fit.1), a.fit, fit_why) {
        actions.push(set(json!({ "fit": f.key() })));
    }
    if let Some(text) = fit_said(snap, group, a) {
        blocks::note(ui, &text, Tokens::of(ui.visuals()).text_dim);
    }

    let turning_why = grid.then_some(GRID_NO_TURN);
    for ((label, card), key, on, why) in [
        (turning, "allow_turning", a.allow_turning, turning_why),
        (around, "around_others", a.around_others, None),
    ] {
        if blocks::switch_row(ui, label, &card, on, why).clicked() && why.is_none() {
            actions.push(set(json!({ key: !on })));
        }
    }
}

/// What a group by shape saves, or why it is by boxes all the same.
fn fit_said(snap: &Snapshot, group: u64, a: &AutoArrange) -> Option<String> {
    if !a.by_shape() {
        return None;
    }
    if let Some(why) = a.why_boxes {
        return Some(fit::why_boxes(why).to_string());
    }
    let (_, saved) = snap.group_saved.filter(|(of, _)| *of == group)?;
    match saved {
        // The line is there from the start, so that nothing jumps.
        None => Some(offset_preview::WORKING.into()),
        Some(saved) => saved.as_ref().map(fit::saving),
    }
}

/// A combo row of `choices` showing `now`, dimmed with `why`; the picked
/// choice when it differs from `now`.
fn choice<T: Copy + PartialEq>(
    ui: &mut Ui,
    salt: &str,
    (label, card): &(&str, String),
    choices: &[T],
    now: T,
    why: Option<&str>,
    name: fn(T) -> &'static str,
) -> Option<T> {
    let items: Vec<(T, String)> = choices.iter().map(|c| (*c, name(*c).to_string())).collect();
    let mut picked = None;
    blocks::row_dimmed(ui, label, card, why, None, |ui| {
        let (r, p) = super::job::combo(
            ui,
            salt,
            name(now),
            &items,
            &[],
            Some(&now),
            Some(&now),
            why.is_none(),
        );
        picked = p;
        r
    });
    picked
}

/// How wide `unit` is after a field.
fn unit_width(ui: &Ui, unit: &str) -> f32 {
    let font = egui::TextStyle::Body.resolve(ui.style());
    ui.painter()
        .layout_no_wrap(unit.into(), font, egui::Color32::PLACEHOLDER)
        .size()
        .x
        .ceil()
}
