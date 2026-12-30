//! The Outline section of the object inspector: one linked outline
//! selected on its own gets it first, above Cut. It holds the outline's
//! settings (distance, side, corners, ends, fill holes and whether the
//! original is cut too), then Select original and Detach. While the
//! original is lines only, the distance shows as the Thickness, as on the
//! Offset card (see `offset_card`). Every change is one
//! `object.set_offset`, so one step to undo; a value that is already set
//! sends nothing.

use egui::Ui;
use flatcraft_core::numexpr::Field;
use flatcraft_core::offset::{Corners, DISTANCE_MM, Ends, Offset, Side};
use serde_json::{Value, json};

use super::super::calc::{self, Number};
use super::super::offset_card::{self, Around};
use super::super::prepare::{ObjView, Snapshot};
use super::super::settings::set_name;
use super::super::{Action, groups, tools};
use super::blocks;
use super::tool_card;

/// The section's id (its open state is remembered under it).
pub const OFFSET: &str = "object.offset_section";

/// The section's title, also the accessible name of its header (the
/// ribbon's Offset button is named "Offset").
pub const TITLE: &str = "Outline";

/// The section's hover card.
pub const SECTION_CARD: &str = "This outline follows its original: move, turn, resize or retrace the original and the outline comes along. Change its distance and options here.";

/// The Select original button and its card.
pub const SELECT: &str = "Select original";
pub const SELECT_CARD: &str = "Selects the object this outline follows.";

/// The Detach button and its card.
pub const DETACH: &str = "Detach";
pub const DETACH_CARD: &str = "Makes this outline a plain shape. It stops following its original and keeps its shape and place.\nWhat is cut stays the same: a greyed original stays skipped, and Include again brings it back. Undo links it again.";

/// Why W, H, % and Keep aspect are dimmed for a linked outline.
pub const OUTLINE_SIZE: &str = "An outline follows its original, so its size comes from the original. Resize the original; the outline keeps its distance.";

/// The command the rows change, and whose labels and cards they take.
const COMMAND: &str = "object.offset";

/// The parameters of the rows, in their order.
const KEYS: [&str; 6] = [
    "distance_mm",
    "side",
    "corners",
    "ends",
    "fill_holes",
    "cut_original",
];

/// The label and the whole hover card of the row of `key`: the Offset
/// card's (`tools::FIELD_CARDS`, with the range and the calculation hint
/// for the distance).
fn row_of(key: &str) -> (&'static str, String) {
    let s = tool_card::spec(COMMAND, key)
        .unwrap_or_else(|| panic!("{COMMAND} has no parameter {key} in its schema and labels"));
    (s.label, tool_card::card_text(&s))
}

/// Every row and button of the section as (accessible name, card).
pub fn rows() -> Vec<(&'static str, String)> {
    let mut out: Vec<_> = KEYS.iter().map(|k| row_of(k)).collect();
    out.push((SELECT, SELECT_CARD.into()));
    out.push((DETACH, DETACH_CARD.into()));
    out
}

/// What the outline `f` of `id` goes around now. Kept until the document
/// changes: it reads the geometry of the originals.
fn around(ui: &Ui, snap: &Snapshot, id: u64, f: &Offset) -> Around {
    let key = egui::Id::unique(("flatcraft-offset-around", snap.doc_id, id));
    let kept: Option<(u64, Around)> = ui.data(|d| d.get_temp(key));
    if let Some((_, a)) = kept.filter(|(rev, _)| *rev == snap.doc_rev) {
        return a;
    }
    let sources: Vec<&ObjView> = f
        .sources
        .iter()
        .filter_map(|s| snap.object(s.object.0))
        .collect();
    let a = Around::of(&sources);
    ui.data_mut(|d| d.insert_temp(key, (snap.doc_rev, a)));
    a
}

/// The section's summary: "3 mm · Outside · Round", for lines
/// "3 mm thick · Round" with their ends.
fn summary(f: &Offset, around: Around) -> String {
    if around == Around::Lines {
        return format!(
            "{} mm thick · {}",
            tools::trim_number(2.0 * f.distance_mm),
            f.ends_shown().label()
        );
    }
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
    let around = around(ui, snap, o.id, f);
    blocks::section(
        ui,
        OFFSET,
        TITLE,
        SECTION_CARD,
        &summary(f, around),
        true,
        |ui| body(ui, snap, o.id, f, around, actions),
        None,
    );
}

fn body(
    ui: &mut Ui,
    snap: &Snapshot,
    id: u64,
    f: &Offset,
    around: Around,
    actions: &mut Vec<Action>,
) {
    let lines = around == Around::Lines;
    let doc_id = snap.doc_id;
    let set = |mut params: Value| {
        params["id"] = json!(id);
        Action::run(doc_id, "object.set_offset", params)
    };
    let [
        mut distance,
        side,
        corners,
        ends,
        mut fill_holes,
        mut cut_original,
    ] = KEYS.map(row_of);
    // Lines show twice the distance: how thick they get.
    let mut times = 1.0;
    if lines {
        let s = offset_card::thickness_spec();
        distance = (s.label, tool_card::card_text(&s));
        times = 2.0;
    }
    if let Some(card) = around.fill_card() {
        fill_holes.1 = card.into();
    }
    if let Some(card) = around.cut_card() {
        cut_original.1 = card.into();
    }
    blocks::labels(ui, &[distance.0, side.0, corners.0, ends.0]);

    // The distance: typed values out of range are refused by the field,
    // never clamped. Its edit is kept per document and outline, so it
    // never lands on another one.
    let mut v = times * f.distance_mm;
    let mut typed = false;
    blocks::row(ui, distance.0, &distance.1, None, |ui| {
        let w = ui.available_width() - unit_width(ui, "mm") - ui.spacing().item_spacing.x;
        let range = (times * DISTANCE_MM.start(), times * DISTANCE_MM.end());
        let spec = Number::new(Field::length().range(range.0, range.1))
            .decimals(0, 2)
            .unit("mm")
            .width(w);
        let (r, t) = calc::number(
            ui,
            ("flatcraft-offset", (doc_id, id), distance.0),
            true,
            &mut v,
            &spec,
        );
        typed = t;
        r
    });
    if typed && v != times * f.distance_mm {
        actions.push(set(json!({ "distance_mm": v / times })));
    }

    // What does not apply comes last, as on the Offset card.
    let order = if lines {
        ["ends", "corners", "fill_holes", "side"]
    } else {
        ["side", "corners", "fill_holes", "ends"]
    };
    for key in order {
        match key {
            "side" => {
                let sides = [Side::Outside, Side::Inside, Side::Both];
                // An inside outline of a line is gone: Side brings it back.
                let why = around.no_side().filter(|_| f.side != Side::Inside);
                if let Some(s) = choice(ui, "offset-side", &side, why, &sides, f.side, Side::label)
                {
                    actions.push(set(json!({ "side": s.key() })));
                }
            }
            "corners" => {
                let kinds = [Corners::Round, Corners::Sharp];
                let salt = "offset-corners";
                if let Some(c) = choice(ui, salt, &corners, None, &kinds, f.corners, Corners::label)
                {
                    let mut p = json!({ "corners": c.key() });
                    if f.ends.is_none() && around != Around::Shapes {
                        // Ends that were never set follow the corners. The
                        // person changes the corners only, so they stay.
                        p["ends"] = json!(f.ends_shown().key());
                    }
                    actions.push(set(p));
                }
            }
            "ends" => {
                let kinds = [Ends::Round, Ends::Square, Ends::Flat];
                let (why, now) = (around.no_ends(), f.ends_shown());
                if let Some(e) = choice(ui, "offset-ends", &ends, why, &kinds, now, Ends::label) {
                    actions.push(set(json!({ "ends": e.key() })));
                }
            }
            _ => {
                let (label, card) = &fill_holes;
                if blocks::switch_row(ui, label, card, f.fill_holes, None).clicked() {
                    actions.push(set(json!({ "fill_holes": !f.fill_holes })));
                }
            }
        }
    }
    let (label, card) = &cut_original;
    if blocks::switch_row(ui, label, card, f.cut_original, None).clicked() {
        actions.push(set(json!({ "cut_original": !f.cut_original })));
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
/// differs from `now`. `why` dims it.
fn choice<T: Copy + PartialEq>(
    ui: &mut Ui,
    salt: &str,
    (label, card): &(&str, String),
    why: Option<&str>,
    choices: &[T],
    now: T,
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
