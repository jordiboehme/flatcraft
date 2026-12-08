//! The shapes of one object in the object inspector.
//!
//! - Inside an object, with shapes picked, the Shape section comes first
//!   ([`section`]): it names the pick ("Shape 3", "Hole 1 of shape 3", "3
//!   shapes"), hides or shows it (Hidden) and puts it back as the picture
//!   or file has it (Reset shape).
//! - Outside, an object with more than one shape, or with changed or
//!   hidden shapes, shows a Shapes line at the top of its Cut section
//!   ([`shapes_row`]): how many shapes and what changed, with Edit shapes
//!   and Reset all.
//!
//! Every change is one `shape.*` command, so one step to undo.

use egui::Ui;
use flatcraft_engine::commands::shapes::last_shape;
use serde_json::json;

use super::super::inside::{self, EDIT_SHAPES};
use super::super::prepare::{InsideView, ObjView, PrepareState, ShapeCounts, Snapshot};
use super::super::settings::set_name;
use super::super::tools::Setting;
use super::super::{Action, groups};
use super::blocks;

/// The section's id (its open state is remembered under it).
pub const SHAPE: &str = "object.shape";

/// The section's title, also the accessible name of its header.
pub const TITLE: &str = "Shape";

/// The Hidden switch.
pub const HIDDEN: &str = "Hidden";
pub const HIDDEN_CARD: &str = "Hide this shape: it is not cut, and you see it only while inside the object. Delete does the same. Switch it off to cut the shape again.";

/// The Reset shape button.
pub const RESET: &str = "Reset shape";
pub const RESET_CARD: &str =
    "Put this shape back where, how big and how turned it was in the picture or file.";

/// The Shapes line outside, and its card when shapes were changed or
/// hidden.
pub const SHAPES: &str = "Shapes";
pub const SHAPES_EDITED_CARD: &str = "Some shapes of this object were changed or hidden inside it. Edit shapes goes back in; Reset all puts every shape back as the picture or file has it and shows the hidden ones, in one step.";

/// The Reset all button.
pub const RESET_ALL: &str = "Reset all";
pub const RESET_ALL_CARD: &str = "Put every shape of this object back as the picture or file has it, and show the hidden ones again. One step to undo.";

/// The Shapes line while the shapes of a big object are still read.
pub const READING: &str = "Shapes: still being read";

/// The card of the Shapes line for an object with `n` shapes and no
/// changes.
pub fn shapes_card(n: usize) -> String {
    format!(
        "This object has {n} shapes. Edit shapes goes inside, so you can move, resize, turn or hide one of them."
    )
}

/// The card of the Shape section, inside the object `name`.
pub fn section_card(name: &str) -> String {
    format!(
        "The shape you picked inside '{name}'. Move, resize or turn it with the handles or the Position and size fields."
    )
}

/// Whether every picked shape or hole is hidden: the Hidden switch is on.
pub fn picks_hidden(v: &InsideView) -> bool {
    !v.picked.is_empty()
        && v.picked.iter().all(|r| {
            v.view
                .index
                .ring_of(*r)
                .is_some_and(|ring| v.view.rings[ring].hidden)
        })
}

/// Why the Hidden switch cannot be switched on: hiding the picks would
/// hide every shape still shown, as `shape.hide` refuses it. A hole is no
/// shape, so hiding holes never counts. `None` when it can.
pub fn hidden_why(v: &InsideView) -> Option<String> {
    if picks_hidden(v) {
        return None;
    }
    let hiding = v.view.moving(&v.picked);
    let left = v
        .view
        .index
        .shapes
        .iter()
        .any(|sh| !v.view.rings[sh.outer].hidden && hiding.binary_search(&sh.outer).is_err());
    (!left).then(|| last_shape(&v.name))
}

/// Why Reset shape waits: nothing of the picks was moved, resized or
/// turned.
pub const RESET_NOTHING: &str =
    "This shape is where, how big and how turned the picture or file has it. Nothing to reset.";

/// Why Reset shape cannot change anything: `shape.reset` (without show)
/// puts back the own edit of each picked ring and, for a shape, of its
/// holes; an island keeps its own, and a hidden one stays hidden. `None`
/// when one of those rings was moved, resized or turned.
pub fn reset_why(v: &InsideView) -> Option<&'static str> {
    let index = &v.view.index;
    let changed = v.picked.iter().any(|r| {
        let Some(ring) = index.ring_of(*r) else {
            return false;
        };
        let holes = match r.hole {
            None => r
                .shape
                .checked_sub(1)
                .and_then(|s| index.shapes.get(s))
                .map_or(&[][..], |sh| &sh.holes[..]),
            Some(_) => &[],
        };
        std::iter::once(ring)
            .chain(holes.iter().copied())
            .any(|ring| v.edited.binary_search(&ring).is_ok())
    });
    (!changed).then_some(RESET_NOTHING)
}

/// The Shape section, for the object inside `v` with shapes picked.
pub fn section(ui: &mut Ui, snap: &Snapshot, v: &InsideView, actions: &mut Vec<Action>) {
    let Some(summary) = inside::picks_name(&v.picked) else {
        return;
    };
    blocks::section(
        ui,
        SHAPE,
        TITLE,
        &section_card(&v.name),
        &summary,
        true,
        |ui| body(ui, snap, v, actions),
        None,
    );
}

fn body(ui: &mut Ui, snap: &Snapshot, v: &InsideView, actions: &mut Vec<Action>) {
    let doc_id = snap.doc_id;
    let on = picks_hidden(v);
    // The lines of a basic shape take line styles only.
    let fixed = inside::fixed_why(snap);
    let why = fixed.map(str::to_string).or_else(|| hidden_why(v));
    if blocks::switch_row(ui, HIDDEN, Setting::ShapeHidden.card(), on, why.as_deref()).clicked()
        && why.is_none()
    {
        let command = if on { "shape.show" } else { "shape.hide" };
        actions.push(Action::run(
            doc_id,
            command,
            inside::shape_params(v.id, &v.picked, json!({})),
        ));
    }
    let why = fixed.or_else(|| reset_why(v));
    blocks::buttons_line(ui, |ui| {
        if button(ui, RESET, Setting::ShapeReset.card(), why).clicked() && why.is_none() {
            actions.push(Action::run(
                doc_id,
                "shape.reset",
                inside::shape_params(v.id, &v.picked, json!({})),
            ));
        }
    });
}

/// What the Shapes line says: "Shapes: 5", with changes "Shapes: 5 · 2
/// moved · 1 hidden" (only the parts that are not 0).
pub fn row_text(c: ShapeCounts) -> String {
    let mut parts = vec![format!("{SHAPES}: {}", c.count)];
    if c.edited > 0 {
        parts.push(format!("{} moved", c.edited));
    }
    if c.hidden > 0 {
        parts.push(format!("{} hidden", c.hidden));
    }
    parts.join(" \u{b7} ")
}

/// Whether `o` gets the Shapes line: an object with shapes to edit (no
/// test pattern, no outline) that has more than one shape, or changed or
/// hidden ones, or whose shapes are still being read.
fn has_row(o: &ObjView) -> bool {
    if o.is_pattern() || o.is_outline() {
        return false;
    }
    match o.shapes {
        Some(c) => c.count > 1 || c.edited > 0 || c.hidden > 0,
        None => o.shapes_pending,
    }
}

/// The Shapes line and its buttons, for one object selected on its own,
/// outside: at the top of the Cut section.
pub fn shapes_row(ui: &mut Ui, st: &mut PrepareState, snap: &Snapshot, actions: &mut Vec<Action>) {
    if snap.inside.is_some() {
        return;
    }
    let ids: Vec<u64> = snap.selection.iter().copied().collect();
    let [id] = ids[..] else {
        return;
    };
    let Some(o) = snap.object(id).filter(|o| has_row(o)) else {
        return;
    };
    let counts = o.shapes;
    let changed = counts.is_some_and(|c| c.edited > 0 || c.hidden > 0);
    match counts {
        // Its shapes are still being read: no count to show yet.
        None => blocks::text_line(ui, SHAPES, READING, inside::EDIT_READING),
        Some(c) if changed => {
            blocks::text_line(ui, SHAPES, &row_text(c), Setting::ShapesEdited.card())
        }
        Some(c) => blocks::text_line(ui, SHAPES, &row_text(c), &shapes_card(c.count)),
    };
    let why = inside::can_enter(snap, &ids).err();
    let mut enter = false;
    let mut reset = false;
    blocks::buttons_line(ui, |ui| {
        enter = button(ui, EDIT_SHAPES, inside::edit_shapes_card(snap, &ids), why).clicked();
        if changed {
            reset = button(ui, RESET_ALL, RESET_ALL_CARD, None).clicked();
        }
    });
    if enter && why.is_none() {
        inside::enter(st, snap.doc_id, id, Vec::new());
    }
    if reset {
        actions.push(Action::run(
            snap.doc_id,
            "shape.reset",
            json!({ "id": id, "show": true }),
        ));
    }
}

/// A text button named `name` with its card, dimmed with `why`.
fn button(ui: &mut Ui, name: &str, card: &str, why: Option<&str>) -> egui::Response {
    let r = ui.add_enabled(why.is_none(), egui::Button::new(name));
    set_name(ui, &r, name);
    groups::card(&r, name, card, why, false);
    r
}
