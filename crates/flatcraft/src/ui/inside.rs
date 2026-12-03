//! Inside an object: the person works on its shapes one by one, the
//! object stays selected alone. A double-click, Enter or Edit shapes goes
//! in; Escape, another selection, document or workspace, Import, and the
//! object being gone come back out.

use std::sync::Arc;

use flatcraft_core::document::{Document, Object, ObjectId};
use flatcraft_core::geometry::CutPath;
use flatcraft_core::nodes::Tree;
use flatcraft_core::shapes::{RingKey, ShapeEdit, ShapeRef, is_identity};
use flatcraft_engine::commands::shapes::{NOT_TRACED, OUTLINE, PATTERN};
use flatcraft_engine::shapes::apply::{edit_of, hidden_count};
use flatcraft_engine::shapes::matching::find_ring;
use flatcraft_engine::shapes::view::{ShapesView, view_of};

use super::prepare::{Inside, InsideView, PrepareState, Snapshot};

/// The name of the action that goes inside an object.
pub const EDIT_SHAPES: &str = "Edit shapes";

/// Its card.
pub const EDIT_SHAPES_CARD: &str = "Go inside this object and work on its shapes one by one: move, resize, turn or hide a shape, or a single hole. The object stays one object, with its settings and linked copies. Esc brings you back out. Also: double-click the object, or press Enter.";

/// Why Edit shapes waits: not exactly one object selected.
pub const EDIT_SEVERAL: &str = "Select one object to edit its shapes.";

/// Why Edit shapes waits: the object has no lines.
pub const EDIT_NO_LINES: &str = "Select an object with lines to edit its shapes.";

/// The card of Select all inside an object.
pub const SELECT_ALL_INSIDE: &str = "Inside an object: pick every shape.";

/// The shapes view of the object inside and what it was built from. The
/// rings and edits are read again only when the geometry or the edits
/// change; a move, turn or resize of the object only places the points
/// again.
#[derive(Debug, Clone)]
pub struct ViewCache {
    doc_id: u64,
    id: u64,
    /// Held so its address cannot be reused while the cache names it.
    geometry: Arc<Vec<CutPath>>,
    edits: Vec<ShapeEdit>,
    view: Arc<ShapesView>,
    /// Where the moved, resized or turned rings came from, on the mat
    /// (see [`InsideView::ghosts`]).
    ghosts: Ghosts,
    hidden: usize,
    /// The last picks found again: the keys asked for, the ones found and
    /// their references. Finding a key reads every ring, so it is done
    /// once per change of the picks or the rings.
    found: Option<(Vec<RingKey>, Vec<RingKey>, Vec<ShapeRef>)>,
    builds: usize,
}

impl ViewCache {
    /// How many times the view was built from the rings and edits.
    pub fn builds(&self) -> usize {
        self.builds
    }

    /// Same object, geometry and edits: the rings are still right.
    fn fits(&self, doc_id: u64, o: &Object) -> bool {
        self.doc_id == doc_id
            && self.id == o.id.0
            && Arc::ptr_eq(&self.geometry, &o.geometry)
            && self.edits == edits_of(o)
    }
}

/// Lines on the mat, each a list of points in mm.
pub type Ghosts = Arc<Vec<Vec<kurbo::Point>>>;

fn edits_of(o: &Object) -> &[ShapeEdit] {
    o.shapes.as_ref().map_or(&[][..], |s| &s.edits[..])
}

/// The base rings of `view` that have an edit of their own that moves,
/// resizes or turns them, each where the base has it, on the mat.
fn ghosts_of(view: &ShapesView, edits: &[ShapeEdit]) -> Vec<Vec<kurbo::Point>> {
    let index = &view.index;
    let placement = view.placement();
    (0..index.rings.len())
        .filter(|&r| edit_of(index, edits, r).is_some_and(|e| !is_identity(&e.affine)))
        .map(|r| index.rings[r].flat.iter().map(|p| placement * *p).collect())
        .collect()
}

/// The shapes view of `o`, its ghosts and its hidden count, from `cache`
/// when it still fits (placed again when the object moved); `None` when
/// `o` has no shapes to edit.
fn view_for(
    cache: &mut Option<ViewCache>,
    doc_id: u64,
    o: &Object,
) -> Option<(Arc<ShapesView>, Ghosts, usize)> {
    let placement = o.transform.affine(o.local_bounds);
    if let Some(c) = cache.as_mut().filter(|c| c.fits(doc_id, o)) {
        if c.view.placement() != placement {
            c.view = Arc::new(c.view.placed_at(placement));
            c.ghosts = Arc::new(ghosts_of(&c.view, &c.edits));
        }
        return Some((c.view.clone(), c.ghosts.clone(), c.hidden));
    }
    let builds = cache.take().map_or(0, |c| c.builds) + 1;
    let view = Arc::new(view_of(o)?);
    let edits = edits_of(o);
    let hidden = hidden_count(&view.index, edits);
    let ghosts = Arc::new(ghosts_of(&view, edits));
    *cache = Some(ViewCache {
        doc_id,
        id: o.id.0,
        geometry: o.geometry.clone(),
        edits: edits.to_vec(),
        view: view.clone(),
        ghosts: ghosts.clone(),
        hidden,
        found: None,
        builds,
    });
    Some((view, ghosts, hidden))
}

/// Goes inside object `id` of document `doc_id` with `picked` picked. The
/// caller selects the object alone.
pub fn enter(st: &mut PrepareState, doc_id: u64, id: u64, picked: Vec<RingKey>) {
    st.inside = Some(Inside {
        doc_id,
        id,
        picked,
        confirmed: false,
    });
}

/// Goes inside object `id` of `doc` (document `doc_id`) with the shape at
/// `at_mm` on the mat picked, when a line within `reach_mm` or a fill is
/// there (a double-click on it).
pub fn enter_at(
    st: &mut PrepareState,
    doc: &Document,
    doc_id: u64,
    id: u64,
    at_mm: kurbo::Point,
    reach_mm: f64,
) {
    let picked = doc
        .get(ObjectId(id))
        .and_then(|o| view_for(&mut st.inside_view, doc_id, o))
        .and_then(|(view, ..)| {
            let at = view.pick_at(at_mm, reach_mm)?;
            let ring = view.index.ring_of(at)?;
            Some(view.index.rings[ring].key)
        });
    enter(st, doc_id, id, picked.into_iter().collect());
}

/// Comes back out of the object; returns its id (it stays selected).
pub fn leave(st: &mut PrepareState) -> Option<u64> {
    st.inside_view = None;
    st.inside.take().map(|i| i.id)
}

/// Leaves when the snapshot shows another document, the object is gone or
/// has no shapes any more, or the selection is no longer exactly the
/// object. The selection counts once it has been exactly the object
/// (`Inside::confirmed`).
pub fn prune(st: &mut PrepareState, snap: &Snapshot) {
    let Some(inside) = &mut st.inside else {
        return;
    };
    let alone = snap.selection.len() == 1 && snap.selection.contains(&inside.id);
    let shown =
        inside.doc_id == snap.doc_id && snap.inside.as_ref().is_some_and(|v| v.id == inside.id);
    if !shown || (inside.confirmed && !alone) {
        leave(st);
    } else if alone {
        inside.confirmed = true;
    }
}

/// The object inside as the snapshot shows it, when it is in document
/// `doc_id`: its picks are found again by key in its geometry now, and the
/// ones not found are dropped.
pub fn view_now(
    inside: &mut Option<Inside>,
    cache: &mut Option<ViewCache>,
    doc_id: u64,
    doc: &Document,
    tree: &Tree,
) -> Option<InsideView> {
    let Some(i) = inside.as_mut().filter(|i| i.doc_id == doc_id) else {
        *cache = None;
        return None;
    };
    let o = doc.get(ObjectId(i.id))?;
    let (view, ghosts, hidden) = view_for(cache, doc_id, o)?;
    let c = cache.as_mut()?;
    let (kept, picked) = match &c.found {
        Some((asked, kept, refs)) if *asked == i.picked => (kept.clone(), refs.clone()),
        _ => {
            let mut kept = Vec::new();
            let mut refs = Vec::new();
            for key in &i.picked {
                if let Some(ring) = find_ring(key, &view.index) {
                    kept.push(*key);
                    refs.push(view.index.ref_of(ring));
                }
            }
            c.found = Some((i.picked.clone(), kept.clone(), refs.clone()));
            (kept, refs)
        }
    };
    i.picked = kept;
    let mut crumbs: Vec<String> = tree
        .ancestors(o.id)
        .iter()
        .rev()
        .filter_map(|g| tree.group(*g).map(|g| g.name.clone()))
        .collect();
    crumbs.push(o.name.clone());
    Some(InsideView {
        id: i.id,
        name: o.name.clone(),
        breadcrumb: crumbs.join(" > "),
        view,
        picked,
        ghosts,
        hidden,
        linked: o.link_group.is_some(),
    })
}

/// The object Edit shapes goes inside for the selection `ids`, or why it
/// cannot.
pub fn can_enter(snap: &Snapshot, ids: &[u64]) -> Result<u64, &'static str> {
    let [id] = ids else {
        return Err(EDIT_SEVERAL);
    };
    let o = snap.object(*id).ok_or(EDIT_SEVERAL)?;
    if o.is_pattern() {
        Err(PATTERN)
    } else if o.is_outline() {
        Err(OUTLINE)
    } else if o.raster && o.geometry.is_empty() {
        Err(NOT_TRACED)
    } else if o.shapes.is_none() {
        Err(EDIT_NO_LINES)
    } else {
        Ok(*id)
    }
}

/// Select all inside an object: picks every shown shape (its holes and
/// islands come along) and sends nothing. False when not inside: then
/// Select all selects the objects.
pub fn select_all(st: &mut PrepareState, snap: &Snapshot) -> bool {
    let Some(inside) = &mut st.inside else {
        return false;
    };
    if let Some(v) = snap.inside.as_ref().filter(|v| v.id == inside.id) {
        let index = &v.view.index;
        inside.picked = index
            .shapes
            .iter()
            .filter(|sh| !v.view.rings[sh.outer].hidden)
            .map(|sh| index.rings[sh.outer].key)
            .collect();
    }
    true
}

/// Enter was pressed without a modifier (Cmd+Enter sends the job); takes
/// the key.
pub fn enter_pressed(ctx: &egui::Context) -> bool {
    ctx.input_mut(|i| {
        let at = i.events.iter().position(|e| {
            matches!(e, egui::Event::Key { key: egui::Key::Enter, pressed: true, modifiers, .. }
                if modifiers.is_none())
        });
        at.map(|k| i.events.remove(k)).is_some()
    })
}
