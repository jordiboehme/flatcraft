//! The bridge rows of the inspector: the Bridges part of Cut while
//! bridges are selected (their width and what they do), and the New
//! bridges block above the Job panel while the Bridge tool is on with
//! nothing selected (the width the next bridge gets).

use egui::{RichText, Ui};
use flatcraft_core::bridge::WIDTH_MM;
use flatcraft_core::numexpr::{Field, Kind};
use serde_json::{Value, json};

use super::super::bridge_tool::WIDTH_KEY;
use super::super::calc::{self, Number};
use super::super::prepare::{ObjView, Snapshot};
use super::super::{Action, groups, metrics, tools};
use super::blocks;
use super::object::{BRIDGE_ROWS, STATUS_CARD, WIDTH_CARD};
use super::tool_card::Values;

/// The title of the Bridges part of Cut.
pub const BRIDGES: &str = "Bridges";
/// Its hover card.
pub const BRIDGES_CARD: &str = "The selected bridges: how wide they are and what they hold. A bridge keeps a strip of waste where it crosses a cut, so a part stays joined to the rest.";

/// The New bridges block's id (its open state is remembered under it),
/// title and card.
pub const NEW_BRIDGES_ID: &str = "bridge.new";
pub const NEW_BRIDGES: &str = "New bridges";
pub const NEW_BRIDGES_CARD: &str =
    "The width the next bridge you draw gets. FlatCraft remembers it for the next time.";

/// The Status line without a plotter or a material.
pub const NO_PROFILES: &str = "Pick a plotter and a material to see what it holds.";

/// The Bridges part of Cut: a small heading, the Width of the selected
/// bridges and their Status.
pub fn rows(ui: &mut Ui, snap: &Snapshot, actions: &mut Vec<Action>) {
    let bridges: Vec<&ObjView> = snap.selected().filter(|o| o.is_bridge()).collect();
    if bridges.is_empty() {
        return;
    }
    ui.add_space(metrics::SPACE_4);
    let r = ui.label(
        RichText::new(BRIDGES)
            .font(metrics::subsection_title())
            .color(blocks::tokens(ui).text_dim),
    );
    groups::card(&r, BRIDGES, BRIDGES_CARD, None, false);
    let [width, status] = BRIDGE_ROWS;
    let first = bridges[0].bridge.as_ref().map_or(0.0, |b| b.width_mm);
    let mixed = bridges
        .iter()
        .any(|o| o.bridge.as_ref().is_some_and(|b| b.width_mm != first));
    let ids: Vec<u64> = bridges.iter().map(|o| o.id).collect();
    if let Some(w) = width_row(ui, width, (snap.doc_id, &ids), first, mixed)
        && (w != first || mixed)
    {
        actions.push(Action::run(
            snap.doc_id,
            "object.set_bridge",
            json!({ "ids": ids, "width_mm": w }),
        ));
    }
    blocks::data_row(ui, status, STATUS_CARD, &status_line(snap, &bridges), None);
}

/// The New bridges block, while the Bridge tool is on and nothing is
/// selected: the width for new bridges, kept in the preferences.
pub fn new_bridges(ui: &mut Ui, snap: &Snapshot, actions: &mut Vec<Action>) {
    let now = snap.bridge_width_mm;
    blocks::section(
        ui,
        NEW_BRIDGES_ID,
        NEW_BRIDGES,
        NEW_BRIDGES_CARD,
        &format!("{} mm", tools::trim_number(now)),
        true,
        |ui| {
            blocks::labels(ui, &[BRIDGE_ROWS[0]]);
            if let Some(w) = width_row(ui, BRIDGE_ROWS[0], (snap.doc_id, &[]), now, false)
                && w != now
            {
                let mut v = Values::new();
                v.insert(WIDTH_KEY.to_string(), number(w));
                actions.push(Action::RememberCards(v));
            }
        },
        None,
    );
}

/// A whole number as an integer, so the preferences keep "3", not "3.0".
fn number(v: f64) -> Value {
    if v.fract() == 0.0 && v.abs() < 1e15 {
        json!(v as i64)
    } else {
        json!(v)
    }
}

/// The Width row: a field in mm from 0.5 to 20, empty for a `mixed`
/// value. The typed width, when one was typed.
fn width_row(
    ui: &mut Ui,
    label: &str,
    (doc_id, ids): (u64, &[u64]),
    value: f64,
    mixed: bool,
) -> Option<f64> {
    let card = format!("{WIDTH_CARD} {}", calc::hint(Kind::Length));
    let mut v = value;
    let mut typed = false;
    blocks::row(ui, label, &card, None, |ui| {
        let w = ui.available_width() - unit_width(ui, "mm") - ui.spacing().item_spacing.x;
        let spec = Number::new(Field::new(Kind::Length).range(*WIDTH_MM.start(), *WIDTH_MM.end()))
            .decimals(0, 2)
            .unit("mm")
            .mixed(mixed)
            .width(w);
        // Kept per document and bridges, so an edit never lands on
        // other ones.
        let (r, t) = calc::number(
            ui,
            ("flatcraft-bridge-width", doc_id, ids),
            true,
            &mut v,
            &spec,
        );
        typed = t;
        r
    });
    typed.then_some(v)
}

/// What the selected `bridges` do: the status of one, or how many places
/// several hold together. Only from a cut built for the document as it
/// is now.
fn status_line(snap: &Snapshot, bridges: &[&ObjView]) -> String {
    if snap.plotter.is_none() || snap.material.is_none() {
        return NO_PROFILES.into();
    }
    let Some(layer) = snap
        .cut
        .as_deref()
        .filter(|c| c.is_current(snap.doc_id, snap.doc_rev, snap.profiles_rev))
        .and_then(|c| c.geometry.bridges.clone())
    else {
        return super::object::CHECKING.into();
    };
    let oid = |o: &ObjView| flatcraft_core::document::ObjectId(o.id);
    match bridges {
        [one] => layer.status(oid(one)).line(),
        _ => {
            let held: usize = bridges.iter().map(|o| layer.spans_used(oid(o))).sum();
            let places = if held == 1 { "place" } else { "places" };
            format!("{} bridges hold {held} {places}.", bridges.len())
        }
    }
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
