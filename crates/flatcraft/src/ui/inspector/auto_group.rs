//! The Auto-arrange section of the object inspector: one Auto-arrange
//! group selected whole gets it first, above Cut. It holds the group's
//! settings (layout, where the rows sit, spacing, turning, and whether
//! the objects keep clear of the others), then how many objects do not
//! fit, if any. Every change is one `group.set_auto_arrange` with only
//! the changed setting, so one step to undo; a value that is already set
//! sends nothing.

use egui::Ui;
use flatcraft_core::auto_arrange::{Across, AutoArrange, Down, Layout, SPACING_MM};
use flatcraft_core::numexpr::Field;
use serde_json::{Value, json};

use super::super::calc::{self, Number};
use super::super::prepare::Snapshot;
use super::super::{Action, auto_group, tools};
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

/// The label of the line that says how many objects do not fit.
pub const OVERFLOW_LABEL: &str = "Left out";

/// The hover card of that line.
pub const OVERFLOW_CARD: &str = "These objects wait in a row under the frame and are not cut. Make the frame bigger, lower the spacing, or take some objects out of the group.";

/// The command whose labels and cards the rows take (the section sends
/// `group.set_auto_arrange`, the same fields).
const COMMAND: &str = "group.auto_arrange";

/// The parameters of the rows, in their order.
const KEYS: [&str; 6] = [
    "layout",
    "across",
    "down",
    "spacing_mm",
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
        |ui| body(ui, snap, group, a, actions),
        None,
    );
}

fn body(ui: &mut Ui, snap: &Snapshot, group: u64, a: &AutoArrange, actions: &mut Vec<Action>) {
    let doc_id = snap.doc_id;
    let set = |mut params: Value| {
        params["group_id"] = json!(group);
        Action::run(doc_id, "group.set_auto_arrange", params)
    };
    let [layout, across, down, spacing, turning, around] = KEYS.map(row_of);
    let mut labels = vec![layout.0, across.0, down.0, spacing.0];
    let overflow = auto_group::overflow_count(snap, group);
    if overflow > 0 {
        labels.push(OVERFLOW_LABEL);
    }
    blocks::labels(ui, &labels);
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

    let turning_why = grid.then_some(GRID_NO_TURN);
    for ((label, card), key, on, why) in [
        (turning, "allow_turning", a.allow_turning, turning_why),
        (around, "around_others", a.around_others, None),
    ] {
        if blocks::switch_row(ui, label, &card, on, why).clicked() && why.is_none() {
            actions.push(set(json!({ key: !on })));
        }
    }

    if overflow > 0 {
        blocks::data_row(
            ui,
            OVERFLOW_LABEL,
            OVERFLOW_CARD,
            &flatcraft_engine::auto_group::overflow_note(
                flatcraft_engine::auto_group::Kind::of(a),
                overflow,
            ),
            None,
        );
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
