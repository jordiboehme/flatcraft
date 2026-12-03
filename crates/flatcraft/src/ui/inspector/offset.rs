//! The Offset section of the object inspector: one linked outline
//! selected on its own gets it first, above Cut. It holds the outline's
//! settings (distance, side, corners, fill holes and whether the original
//! is cut too), then Select original and Detach. Every change is one
//! `object.set_offset`, so one step to undo; a value that is already set
//! sends nothing.

use egui::Ui;
use flatcraft_core::numexpr::Field;
use flatcraft_core::offset::{Corners, DISTANCE_MM, Offset, Side};
use serde_json::{Value, json};

use super::super::calc::{self, Number};
use super::super::prepare::{ObjView, Snapshot};
use super::super::settings::set_name;
use super::super::{Action, groups, tools};
use super::blocks;
use super::tool_card;

/// The section's id (its open state is remembered under it).
pub const OFFSET: &str = "object.offset_section";

/// The section's title.
pub const TITLE: &str = "Offset";

/// The accessible name of the section's header: the ribbon's Offset
/// button has the title as its name.
pub const NAME: &str = "Offset section";

/// The section's hover card.
pub const SECTION_CARD: &str = "This outline follows its original: move, turn, resize or retrace the original and the outline comes along. Change its distance and options here.";

/// The Select original button and its card.
pub const SELECT: &str = "Select original";
pub const SELECT_CARD: &str = "Select the object this outline follows.";

/// The Detach button and its card.
pub const DETACH: &str = "Detach";
pub const DETACH_CARD: &str = "Make this outline a plain shape. It stops following its original and keeps its shape and place. What is cut stays the same: a greyed original stays skipped, and its Cut switch brings it back. Undo links it again.";

/// Why W, H, % and Keep aspect are dimmed for a linked outline.
pub const OUTLINE_SIZE: &str = "An outline follows its original, so its size comes from the original. Resize the original; the outline keeps its distance.";

/// The command the rows change, and whose labels and cards they take.
const COMMAND: &str = "object.offset";

/// The parameters of the rows, in their order.
const KEYS: [&str; 5] = [
    "distance_mm",
    "side",
    "corners",
    "fill_holes",
    "cut_original",
];

/// The label and the whole hover card of the row of `key`: the Offset
/// card's (`tools::FIELD_CARDS`, with the range and the calculation hint
/// for the distance).
fn row_of(key: &str) -> (&'static str, String) {
    tool_card::spec(COMMAND, key)
        .map_or(("", String::new()), |s| (s.label, tool_card::card_text(&s)))
}

/// Every row and button of the section as (accessible name, card).
pub fn rows() -> Vec<(&'static str, String)> {
    let mut out: Vec<_> = KEYS.iter().map(|k| row_of(k)).collect();
    out.push((SELECT, SELECT_CARD.into()));
    out.push((DETACH, DETACH_CARD.into()));
    out
}

/// The section's summary: "3 mm · Outside · Round".
pub fn summary(f: &Offset) -> String {
    format!(
        "{} mm · {} · {}",
        tools::trim_number(f.distance_mm),
        f.side.label(),
        f.corners.label()
    )
}

/// The section, for the linked outline `o` selected on its own.
pub fn section(ui: &mut Ui, snap: &Snapshot, o: &ObjView, actions: &mut Vec<Action>) {
    let Some(f) = o.offset.as_ref() else {
        return;
    };
    blocks::section_named(
        ui,
        OFFSET,
        TITLE,
        NAME,
        SECTION_CARD,
        &summary(f),
        true,
        |ui| body(ui, snap, o.id, f, actions),
        None,
    );
}

fn body(ui: &mut Ui, snap: &Snapshot, id: u64, f: &Offset, actions: &mut Vec<Action>) {
    let doc_id = snap.doc_id;
    let set = |mut params: Value| {
        params["id"] = json!(id);
        Action::run(doc_id, "object.set_offset", params)
    };
    let [distance, side, corners, fill_holes, cut_original] = KEYS.map(row_of);
    blocks::labels(ui, &[distance.0, side.0, corners.0]);

    // The distance: typed values out of range are refused by the field,
    // never clamped. Its edit is kept per document and outline, so it
    // never lands on another one.
    let mut v = f.distance_mm;
    let mut typed = false;
    blocks::row(ui, distance.0, &distance.1, None, |ui| {
        let w = ui.available_width() - unit_width(ui, "mm") - ui.spacing().item_spacing.x;
        let spec = Number::new(Field::length().range(*DISTANCE_MM.start(), *DISTANCE_MM.end()))
            .decimals(0, 2)
            .unit("mm")
            .width(w);
        let (r, t) = calc::number(
            ui,
            ("flatcraft-offset", (doc_id, id), "distance"),
            true,
            &mut v,
            &spec,
        );
        typed = t;
        r
    });
    if typed && v != f.distance_mm {
        actions.push(set(json!({ "distance_mm": v })));
    }

    let sides = [Side::Outside, Side::Inside, Side::Both];
    if let Some(s) = choice(ui, "offset-side", &side, &sides, f.side, Side::label) {
        actions.push(set(json!({ "side": s.key() })));
    }
    let kinds = [Corners::Round, Corners::Sharp];
    if let Some(c) = choice(
        ui,
        "offset-corners",
        &corners,
        &kinds,
        f.corners,
        Corners::label,
    ) {
        actions.push(set(json!({ "corners": c.key() })));
    }

    for ((label, card), key, on) in [
        (fill_holes, "fill_holes", f.fill_holes),
        (cut_original, "cut_original", f.cut_original),
    ] {
        if blocks::switch_row(ui, label, &card, on, None).clicked() {
            actions.push(set(json!({ key: !on })));
        }
    }

    let sources: Vec<u64> = f
        .sources
        .iter()
        .map(|s| s.object.0)
        .filter(|s| snap.object(*s).is_some())
        .collect();
    blocks::actions_row(ui, "", SECTION_CARD, |ui| {
        if button(ui, SELECT, SELECT_CARD).clicked() {
            actions.push(Action::run(
                doc_id,
                "object.select",
                json!({ "ids": sources }),
            ));
        }
        if button(ui, DETACH, DETACH_CARD).clicked() {
            actions.push(Action::run(
                doc_id,
                "object.detach_offset",
                json!({ "ids": [id] }),
            ));
        }
    });
}

/// A combo row of `choices` showing `now`; the picked choice when it
/// differs from `now`.
fn choice<T: Copy + PartialEq>(
    ui: &mut Ui,
    salt: &str,
    (label, card): &(&str, String),
    choices: &[T],
    now: T,
    name: fn(T) -> &'static str,
) -> Option<T> {
    let items: Vec<(T, String)> = choices.iter().map(|c| (*c, name(*c).to_string())).collect();
    let mut picked = None;
    blocks::row(ui, label, card, None, |ui| {
        let (r, p) = super::job::combo(
            ui,
            salt,
            name(now),
            &items,
            &[],
            Some(&now),
            Some(&now),
            true,
        );
        picked = p;
        r
    });
    picked
}

/// A text button named `name` with its card.
fn button(ui: &mut Ui, name: &str, card: &str) -> egui::Response {
    let r = ui.add(egui::Button::new(name));
    set_name(ui, &r, name);
    groups::card(&r, name, card, None, false);
    r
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
