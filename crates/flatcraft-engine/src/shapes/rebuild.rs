//! The one writer of edited shapes: after every command, each object with
//! shape edits gets its geometry built from its base and its edits, when
//! either changed.
//!
//! The geometry an object holds is the base until the first build. After
//! it, the last build remembers what it wrote ([`Built::written`]): a
//! geometry that is not that `Arc` came from elsewhere (a retrace, a
//! reload, a relink, an open) and is the new base, on which the edits are
//! found again. A build keeps the object's page frame where it is on the
//! mat, so nothing that is not edited moves.

use std::sync::Arc;

use flatcraft_core::document::{Document, Object, ObjectId};
use flatcraft_core::geometry::{CutPath, bounds};
use flatcraft_core::shapes::{Built, ShapeEdit, ShapeIndex};
use kurbo::Rect;

use super::apply::apply;
use super::index::index_of;
use super::matching::rematch;

/// The reply key that lists the objects whose edits were not found again.
pub const RESET_KEY: &str = "shape_edits_reset";

/// How many edits of one object were not found again on its new base
/// (`reset`, removed) and how many were (`kept`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reset {
    pub reset: usize,
    pub kept: usize,
}

/// What an object with edits needs.
enum Need {
    /// Nothing changed since the last build.
    Nothing,
    /// The geometry is a new base: the edits are found again on it.
    NewBase,
    /// Only the edits changed.
    Edits,
}

fn need(o: &Object) -> Need {
    let Some(shapes) = o.shapes.as_ref() else {
        return Need::Nothing;
    };
    match shapes.basis.0.as_ref() {
        Some(built) if Arc::ptr_eq(&o.geometry, &built.written) => {
            if shapes.edits == built.edits {
                Need::Nothing
            } else {
                Need::Edits
            }
        }
        _ => Need::NewBase,
    }
}

/// Builds the geometry of `o` from its base and its edits, when either
/// changed since the last build; writes nothing otherwise. Edits that end
/// empty leave the base and no edits (`shapes: None`). `Some` only when
/// the base is new and at least one edit was not found on it.
pub fn rebuild(o: &mut Object) -> Option<Reset> {
    let shapes = o.shapes.as_ref()?;
    match need(o) {
        Need::Nothing => None,
        Need::NewBase if shapes.edits.is_empty() => {
            write_base(o, o.geometry.clone());
            None
        }
        Need::NewBase => {
            let base = o.geometry.clone();
            let index = index_of(&base);
            let matched = rematch(&shapes.edits, &index);
            let reset = (matched.reset > 0).then_some(Reset {
                reset: matched.reset,
                kept: matched.kept,
            });
            write(o, base, index, matched.edits);
            reset
        }
        Need::Edits => {
            let built = shapes.basis.0.as_ref()?;
            let (base, index) = (built.base.clone(), built.index.clone());
            let edits = shapes.edits.clone();
            write(o, base, index, edits);
            None
        }
    }
}

/// Sets a missing frame to the box of `base`. Until the first write the
/// geometry is the base, so that box is where the object is placed from:
/// nothing moves.
fn fix_frame(o: &mut Object, base_bounds: Rect) {
    if o.frame == Rect::ZERO {
        o.frame = base_bounds;
    }
}

/// Puts `base` back into `o`, anchored to its frame, and drops its edits.
fn write_base(o: &mut Object, base: Arc<Vec<CutPath>>) {
    let base_bounds = bounds(&base).unwrap_or(Rect::ZERO);
    fix_frame(o, base_bounds);
    o.share_geometry_anchored(base, base_bounds, o.frame);
    o.shapes = None;
}

/// Writes `edits` on `base` (whose index is `index`) into `o`, anchored to
/// its frame; the base itself and no edits when `edits` is empty.
fn write(o: &mut Object, base: Arc<Vec<CutPath>>, index: Arc<ShapeIndex>, edits: Vec<ShapeEdit>) {
    if edits.is_empty() {
        write_base(o, base);
        return;
    }
    fix_frame(o, bounds(&base).unwrap_or(Rect::ZERO));
    let applied = apply(&base, &index, &edits);
    let edited_bounds = bounds(&applied.paths).unwrap_or(Rect::ZERO);
    o.share_geometry_anchored(Arc::new(applied.paths), edited_bounds, o.frame);
    let written = o.geometry.clone();
    if let Some(shapes) = o.shapes.as_mut() {
        shapes.edits = edits.clone();
        shapes.basis.0 = Some(Built {
            base,
            index,
            edits,
            written,
            ring_map: Arc::new(applied.ring_map),
            hidden: Arc::new(applied.hidden),
            crossing: applied.crossing,
        });
    }
}

/// [`rebuild`] for every object with edits, in document order. Of a group
/// of linked copies only the first member that needs it is built; the
/// others then take its result ([`Document::spread_shared`]), so they hold
/// the same `Arc` and need nothing more. Returns the resets, a reset in a
/// group of linked copies once for every member.
pub fn rebuild_all(doc: &mut Document) -> Vec<(ObjectId, Reset)> {
    let mut resets = Vec::new();
    for i in 0..doc.objects.len() {
        let o = &mut doc.objects[i];
        if matches!(need(o), Need::Nothing) {
            continue;
        }
        let id = o.id;
        let reset = rebuild(o);
        if doc.objects[i].link_group.is_some() {
            doc.spread_shared(id);
        }
        if let Some(reset) = reset {
            resets.extend(for_members(doc, id, reset));
        }
    }
    resets
}

/// `reset` of `id` for every member of its group of linked copies (just
/// `id` when it is not linked): the members share its edits, so they lost
/// the same ones.
pub fn for_members(doc: &Document, id: ObjectId, reset: Reset) -> Vec<(ObjectId, Reset)> {
    doc.members(id).into_iter().map(|m| (m, reset)).collect()
}

/// Adds `resets` to the reply `reply` under [`RESET_KEY`], after the ones
/// it already lists; an object it lists already is not listed again.
/// Nothing when `resets` is empty or the reply is not an object.
pub fn add_to_reply(reply: &mut serde_json::Value, resets: &[(ObjectId, Reset)]) {
    add_under(reply, RESET_KEY, resets);
}

/// [`add_to_reply`] under the key `key`.
pub fn add_under(reply: &mut serde_json::Value, key: &str, resets: &[(ObjectId, Reset)]) {
    let serde_json::Value::Object(reply) = reply else {
        return;
    };
    if resets.is_empty() {
        return;
    }
    let list = reply
        .entry(key)
        .or_insert_with(|| serde_json::Value::Array(Vec::new()));
    let Some(list) = list.as_array_mut() else {
        return;
    };
    for entry in reset_json(resets).as_array().into_iter().flatten() {
        // One entry per object, and the first one wins: the command adds
        // its resets before the end pass does, and its entry counts the
        // edits the object had before the call. A later entry for the same
        // object could only count what was left after that reset.
        if !list.iter().any(|e| e["id"] == entry["id"]) {
            list.push(entry.clone());
        }
    }
}

/// The resets as a reply lists them: `[{id, reset, kept}]`.
pub fn reset_json(resets: &[(ObjectId, Reset)]) -> serde_json::Value {
    resets
        .iter()
        .map(|(id, r)| serde_json::json!({ "id": id.0, "reset": r.reset, "kept": r.kept }))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_reply_lists_each_object_once() {
        let r = |reset| Reset { reset, kept: 0 };
        let mut reply = serde_json::json!({ "id": 1 });
        add_to_reply(&mut reply, &[]);
        assert!(reply.get(RESET_KEY).is_none(), "no key without a reset");
        add_to_reply(&mut reply, &[(ObjectId(1), r(1))]);
        add_to_reply(&mut reply, &[(ObjectId(1), r(2)), (ObjectId(2), r(3))]);
        assert_eq!(
            reply[RESET_KEY],
            serde_json::json!([
                { "id": 1, "reset": 1, "kept": 0 },
                { "id": 2, "reset": 3, "kept": 0 },
            ])
        );
    }
}
