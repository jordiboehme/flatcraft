//! Inside an object: the person works on its shapes one by one, the
//! object stays selected alone. A double-click, Enter or Edit shapes goes
//! in; Escape, another selection, document or workspace, Import, and the
//! object being gone come back out.

use std::collections::HashSet;
use std::sync::Arc;

use flatcraft_core::document::{Document, Object, ObjectId};
use flatcraft_core::geometry::CutPath;
use flatcraft_core::nodes::Tree;
use flatcraft_core::shapes::{RingKey, ShapeEdit, ShapeIndex, ShapeRef, is_identity};
use flatcraft_engine::commands::shapes::{
    BREAK_OUTLINE, NOT_TRACED, OUTLINE, PATTERN, break_single, no_lines,
};
use flatcraft_engine::shapes::apply::{RingEdits, hidden_count};
use flatcraft_engine::shapes::matching::RingFinder;
use flatcraft_engine::shapes::view::{ShapesView, view_of};
use kurbo::Affine;

use serde_json::json;

use super::canvas::CanvasView;
use super::groups::card;
use super::prepare::{Drag, Inside, InsideView, ObjView, PrepareState, SizeField, Snapshot};
use super::theme::Tokens;
use super::tools::Act;
use super::{Action, metrics};

/// The name of the action that goes inside an object.
pub const EDIT_SHAPES: &str = "Edit shapes";

/// Its card for a basic shape.
pub const EDIT_SHAPES_BASIC_CARD: &str = "Go inside this shape and work on its lines one by one: set a line style, or move lines to another step. Its lines stay where its settings put them; Convert to paths unlocks moving, resizing, turning and hiding single lines. Esc brings you back out. Also: double-click the shape, or press Enter.";

/// The card of Edit shapes for `ids`: [`EDIT_SHAPES_BASIC_CARD`] for one
/// basic shape, else [`EDIT_SHAPES_CARD`].
pub fn edit_shapes_card(snap: &Snapshot, ids: &[u64]) -> &'static str {
    match ids {
        [id] if snap.object(*id).is_some_and(|o| o.basic_shape.is_some()) => EDIT_SHAPES_BASIC_CARD,
        _ => EDIT_SHAPES_CARD,
    }
}

/// The card of Edit shapes for an object that is not a basic shape.
pub const EDIT_SHAPES_CARD: &str = "Go inside this object and work on its shapes one by one: move, resize, turn or hide a shape, or a single hole. The object stays one object, with its settings and linked copies. Esc brings you back out. Also: double-click the object, or press Enter.";

/// Why Edit shapes waits: not exactly one object selected.
pub const EDIT_SEVERAL: &str = "Select one object to edit its shapes.";

/// Why Edit shapes waits: the object has no lines.
pub const EDIT_NO_LINES: &str = "Select an object with lines to edit its shapes.";

/// Why Edit shapes waits: the shapes of a big object are still being read
/// (built off the window's thread).
pub const EDIT_READING: &str =
    "FlatCraft is still reading the shapes of this big design. Give it a moment, then try again.";

/// Why Edit shapes and Enter wait inside an object.
pub const EDIT_INSIDE: &str =
    "You are already inside this object. Done or Esc brings you back out.";

/// The name of Break apart, and its card.
pub const BREAK_APART: &str = "Break apart";
pub const BREAK_APART_CARD: &str = "Split this design into separate objects, one per shape, kept together in a new group. Holes stay with their shape, so the cut does not change. The parts are plain shapes: they no longer follow the picture or file. Hidden shapes are left out. Divide and conquer!";

/// Why Break apart is dimmed when no reason with a name fits (the cards
/// show [`break_apart_why`]).
pub const BREAK_NOTHING: &str = "Nothing here can be broken apart.";

/// Why Break apart waits with nothing selected.
pub const BREAK_SELECT: &str = "Select the objects to break apart first.";

/// The name of Split by colour, and its card.
pub const SPLIT_BY_COLOUR: &str = "Split by colour";
pub const SPLIT_BY_COLOUR_CARD: &str = "Makes one step per colour of an imported design, so you load one sheet or pen after the other. Each step keeps the settings you have now and knows its colour. A shape under another colour stays whole, like stickers on top of each other. The parts no longer follow the file.";

/// Why Split by colour waits with nothing selected.
pub const SPLIT_SELECT: &str = "Select the design to split by colour first.";

/// Why Split by colour is dimmed where no reason with a name fits (the
/// cards show [`split_by_colour_why`]).
pub const SPLIT_NOTHING: &str = "Nothing here can be split by colour.";

/// Why Ungroup is dimmed on one object with more than one shape.
pub const UNGROUP_SHAPES: &str = "This is one object, not a group. Double-click it (Edit shapes) to move or hide one shape, or use Break apart for separate objects.";

// Why the actions on whole objects wait inside an object.

/// Duplicate, Copies and the patterns.
pub const COPIES_INSIDE: &str = "Copies are made of whole objects. Leave the object (Esc) first.";
/// Break apart.
pub const BREAK_INSIDE: &str = "Leave the object (Esc) first, then break it apart.";
/// Split by colour.
pub const SPLIT_INSIDE: &str = "Leave the object (Esc) first, then split it by colour.";
/// Mirror.
pub const MIRROR_INSIDE: &str = "Inside an object you move, resize and turn shapes. To mirror, leave the object (Esc) and mirror all of it.";
/// Offset.
pub const OFFSET_INSIDE: &str = "Outlines go around whole objects. Leave the object (Esc), or break it apart and outline the part.";
/// Align, Distribute and Arrange once.
pub const ALIGN_INSIDE: &str = "These line up whole objects. Leave the object (Esc) first.";
/// Group, Ungroup and the stacking order.
pub const GROUP_INSIDE: &str =
    "Shapes stay in their object. Leave it (Esc) to group or reorder objects.";
/// The keep picker.
pub const KEEP_INSIDE: &str = "Keep belongs to the whole object. Leave it (Esc) first.";
/// The Move / Copy card.
pub const MOVE_COPY_INSIDE: &str = "The Move / Copy card moves whole objects. Inside an object, nudge with the arrow keys or type X and Y in Position and size.";

/// The card of Done on the banner.
pub const DONE_CARD: &str = "Back to the whole object. Esc does the same.";

/// The card over a hidden shape inside the object.
pub const HIDDEN_HOVER: &str =
    "Hidden: this shape is not cut. Pick it and switch Hidden off to bring it back.";

/// The card of Select all inside an object.
pub const SELECT_ALL_INSIDE: &str = "Inside an object: pick every shape.";

/// Why the Snap switch is dimmed inside an object.
pub const DIM_SNAP: &str =
    "Inside an object, nudge with the arrow keys or type a position for exact moves.";

/// Why H is dimmed for a picked flat line lying across: `shape.scale`
/// refuses a height for it.
pub const FLAT_HEIGHT: &str = "This shape is a flat line, so it has no height to set.";

/// Why W is dimmed for a picked flat line standing up.
pub const FLAT_WIDTH: &str = "This shape is a flat line, so it has no width to set.";

/// Why the Position and size fields, Keep aspect and Rotate -90/+90 wait
/// inside an object with nothing picked.
pub const PICK_FIRST: &str =
    "Inside an object, these work on the picked shapes. Click a shape to pick it first.";

/// The card of Delete inside an object.
pub const DELETE_INSIDE: &str = "Inside an object: hide the picked shapes. They are not cut, and Show all on the banner brings them back.";

/// The card of Rotate -90 inside an object.
pub const ROTATE_LEFT_INSIDE: &str = "Inside an object: a quarter turn anticlockwise of the picked shapes, about the middle of their box. With Each object on, every shape turns about its own centre.";

/// The card of Rotate +90 inside an object.
pub const ROTATE_RIGHT_INSIDE: &str = "Inside an object: a quarter turn clockwise of the picked shapes, about the middle of their box. With Each object on, every shape turns about its own centre.";

/// Why Each object waits inside an object with one shape picked.
pub const EACH_ONE_SHAPE: &str =
    "Pick 2 or more shapes first (Shift-click). One shape always turns about its own centre.";

/// Why the Rotate card waits inside an object.
pub const ROTATE_CARD_INSIDE: &str = "The Rotate card turns whole objects. Inside an object, type the angle in the Angle field, or use Rotate -90 and +90.";

/// Why Delete waits inside an object with nothing picked.
pub const DELETE_PICK_FIRST: &str =
    "Inside an object, Delete hides the picked shapes. Click a shape to pick it first.";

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
    /// See [`InsideView::edited`].
    edited: Arc<Vec<usize>>,
    hidden: usize,
    /// Finds the picks' rings by key in [`Self::view`]'s rings.
    finder: Arc<RingFinder>,
    /// The last picks found again: the keys of the rings found (the
    /// picks hold these from then on) and their references. Kept while
    /// the base rings stay the same, as after a shape edit; found again
    /// when the picks or the rings change.
    found: Option<(Vec<RingKey>, Vec<ShapeRef>)>,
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

/// The base rings of `index` that have an edit of their own that moves,
/// resizes or turns them, in base order.
fn edited_rings(index: &ShapeIndex, edits: &[ShapeEdit]) -> Vec<usize> {
    let edits = RingEdits::new(index, edits);
    (0..index.rings.len())
        .filter(|&r| edits.own(r).is_some_and(|e| !is_identity(&e.affine)))
        .collect()
}

/// The base rings of `view` that have an edit of their own that moves,
/// resizes or turns them, each where the base has it, on the mat.
fn ghosts_of(view: &ShapesView, edits: &[ShapeEdit]) -> Vec<Vec<kurbo::Point>> {
    let index = &view.index;
    let placement = view.placement();
    edited_rings(index, edits)
        .into_iter()
        .map(|r| index.rings[r].flat.iter().map(|p| placement * *p).collect())
        .collect()
}

/// What [`view_for`] gives: the view, its ghosts, its edited rings and
/// its hidden count.
type ViewParts = (Arc<ShapesView>, Ghosts, Arc<Vec<usize>>, usize);

/// The shapes view of `o`, its ghosts, edited rings and hidden count, from
/// `cache` when it still fits (placed again when the object moved);
/// `None` when `o` has no shapes to edit.
fn view_for(cache: &mut Option<ViewCache>, doc_id: u64, o: &Object) -> Option<ViewParts> {
    let placement = o.transform.affine(o.local_bounds);
    if let Some(c) = cache.as_mut().filter(|c| c.fits(doc_id, o)) {
        if c.view.placement() != placement {
            c.view = Arc::new(c.view.placed_at(placement));
            c.ghosts = Arc::new(ghosts_of(&c.view, &c.edits));
        }
        return Some((c.view.clone(), c.ghosts.clone(), c.edited.clone(), c.hidden));
    }
    let old = cache.take();
    let builds = old.as_ref().map_or(0, |c| c.builds) + 1;
    let view = Arc::new(view_of(o)?);
    // The same base rings (a shape edit): the picks found stay found.
    let (finder, found) = match old {
        Some(c)
            if c.doc_id == doc_id && c.id == o.id.0 && Arc::ptr_eq(&c.view.index, &view.index) =>
        {
            (c.finder, c.found)
        }
        _ => (Arc::new(RingFinder::new(&view.index)), None),
    };
    let edits = edits_of(o);
    let hidden = hidden_count(&view.index, edits);
    let ghosts = Arc::new(ghosts_of(&view, edits));
    let edited = Arc::new(edited_rings(&view.index, edits));
    *cache = Some(ViewCache {
        doc_id,
        id: o.id.0,
        geometry: o.geometry.clone(),
        edits: edits.to_vec(),
        view: view.clone(),
        ghosts: ghosts.clone(),
        edited: edited.clone(),
        hidden,
        finder,
        found,
        builds,
    });
    Some((view, ghosts, edited, hidden))
}

/// Goes inside object `id` of document `doc_id` with `picked` picked. The
/// caller selects the object alone. An open tool card closes, and the
/// keep picker stops: they work on whole objects.
pub fn enter(st: &mut PrepareState, doc_id: u64, id: u64, picked: Vec<RingKey>) {
    st.panel = None;
    st.keep_pick = None;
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
    let (view, ghosts, edited, hidden) = view_for(cache, doc_id, o)?;
    let c = cache.as_mut()?;
    let picked = match &c.found {
        Some((keys, refs)) if *keys == i.picked => refs.clone(),
        _ => {
            let mut kept = Vec::new();
            let mut refs = Vec::new();
            for key in &i.picked {
                if let Some(ring) = c.finder.find(key, &view.index) {
                    // The found ring's own key: a later change is measured
                    // from where the ring is now, so small shifts do not
                    // add up.
                    kept.push(view.index.rings[ring].key);
                    refs.push(view.index.ref_of(ring));
                }
            }
            i.picked = kept.clone();
            c.found = Some((kept, refs.clone()));
            refs
        }
    };
    let groups: Vec<(u64, String)> = tree
        .ancestors(o.id)
        .iter()
        .rev()
        .filter_map(|g| tree.group(*g).map(|n| (g.0, n.name.clone())))
        .collect();
    let mut crumbs: Vec<String> = groups.iter().map(|(_, n)| n.clone()).collect();
    crumbs.push(o.name.clone());
    Some(InsideView {
        id: i.id,
        name: o.name.clone(),
        breadcrumb: crumbs.join(" > "),
        groups,
        view,
        picked,
        ghosts,
        edited,
        hidden,
        linked: o.link_group.is_some(),
    })
}

/// The object Edit shapes goes inside for the selection `ids`, or why it
/// cannot.
pub fn can_enter(snap: &Snapshot, ids: &[u64]) -> Result<u64, &'static str> {
    if snap.inside.is_some() {
        return Err(EDIT_INSIDE);
    }
    let [id] = ids else {
        return Err(EDIT_SEVERAL);
    };
    let o = snap.object(*id).ok_or(EDIT_SEVERAL)?;
    // A basic shape lets you in for the line styles of its lines; its
    // paths are made from its settings, so they stay where they are
    // ([`fixed_why`]).
    if o.text.is_some() {
        Err(flatcraft_engine::text::TEXT_NO_SHAPES)
    } else if o.handwriting.is_some() {
        Err(flatcraft_engine::handwriting::NO_SHAPES)
    } else if o.is_bridge() {
        Err(flatcraft_engine::commands::bridge::NO_CUT)
    } else if o.is_pattern() {
        Err(PATTERN)
    } else if o.is_outline() {
        Err(OUTLINE)
    } else if o.raster() && o.geometry.is_empty() {
        Err(NOT_TRACED)
    } else if o.shapes.is_none() && o.shapes_pending {
        // Its shape is still built off the window's thread.
        Err(EDIT_READING)
    } else if o.shapes.is_none() {
        Err(EDIT_NO_LINES)
    } else {
        Ok(*id)
    }
}

/// Why the picked lines inside an object cannot be moved, resized, turned
/// or hidden: the object is a basic shape, whose paths are made from its
/// settings (its lines take line styles only). `None` inside any other
/// object, and outside.
pub fn fixed_why(snap: &Snapshot) -> Option<&'static str> {
    let v = snap.inside.as_ref()?;
    snap.object(v.id)?
        .basic_shape
        .is_some()
        .then_some(flatcraft_engine::basic_shape::CONVERT_FIRST)
}

/// Why the action `act` waits inside an object, as the person reads it:
/// the actions on whole objects (copies, mirror, outlines, lining up,
/// groups and the stacking order, Break apart, Split by colour, Edit
/// shapes itself, the clipboard). `None` for the ones that work inside (on the picked shapes
/// or the object).
pub fn inside_blocked(act: Act) -> Option<&'static str> {
    Some(match act {
        Act::Duplicate | Act::Copies | Act::RectangularPattern | Act::CircularPattern => {
            COPIES_INSIDE
        }
        Act::MoveCopy => MOVE_COPY_INSIDE,
        Act::BreakApart => BREAK_INSIDE,
        Act::SplitByColour => SPLIT_INSIDE,
        Act::EditShapes => EDIT_INSIDE,
        Act::MirrorHorizontal | Act::MirrorVertical => MIRROR_INSIDE,
        Act::Offset => OFFSET_INSIDE,
        Act::Align(..)
        | Act::DistributeHorizontal
        | Act::DistributeVertical
        | Act::ArrangeOnce
        | Act::ArrangeOncePanel => ALIGN_INSIDE,
        Act::Group
        | Act::Ungroup
        | Act::AutoArrangeGroup
        | Act::AutoCopyGroup
        | Act::MakePlainGroup
        | Act::Order(_) => GROUP_INSIDE,
        Act::CutToClipboard
        | Act::CopyToClipboard
        | Act::Paste
        | Act::PasteInPlace
        | Act::PasteHere => super::clipboard::INSIDE,
        _ => return None,
    })
}

/// Whether `ids` is one object with more than one shape: Ungroup then
/// says how to work on its shapes.
pub fn shapely(snap: &Snapshot, ids: &[u64]) -> bool {
    matches!(ids, [id] if snap.object(*id).and_then(|o| o.shapes).is_some_and(|c| c.count > 1))
}

/// Why Break apart cannot split anything of `ids` (objects, or groups for
/// all the objects in them), as the engine says it: `None` when one of
/// them can be split. Several objects wait only when none can be split,
/// with the first one's reason. Read from the cached shape counts, so it
/// is cheap every frame; the engine stays the judge of what it cannot
/// see here (overlapping outer lines of one path are one part, and more
/// than 500 parts), and of shapes still being read.
pub fn break_apart_why(snap: &Snapshot, ids: &[u64]) -> Option<String> {
    if snap.inside.is_some() {
        return Some(BREAK_INSIDE.to_string());
    }
    let mut first: Option<String> = None;
    let mut any = false;
    for id in ids {
        for leaf in snap.leaves_of(*id) {
            let Some(o) = snap.object(leaf) else { continue };
            any = true;
            let why = if o.basic_shape.is_some() {
                // Its paths are made from its settings.
                flatcraft_engine::basic_shape::CONVERT_FIRST.to_string()
            } else if o.is_pattern() {
                PATTERN.to_string()
            } else if o.is_outline() {
                BREAK_OUTLINE.to_string()
            } else if o.raster() && o.geometry.is_empty() {
                NOT_TRACED.to_string()
            } else if o.projection.is_some()
                || snap.objects.iter().any(|x| x.projection == Some(o.id))
            {
                // The parts could not follow a projection.
                flatcraft_engine::commands::shapes::BREAK_PROJECTED.to_string()
            } else if o.shapes_pending {
                return None;
            } else {
                match o.shapes {
                    None => no_lines(&o.name),
                    Some(c) if c.shown <= 1 => break_single(&o.name),
                    Some(_) => return None,
                }
            };
            first.get_or_insert(why);
        }
    }
    if any {
        first
    } else {
        Some(BREAK_SELECT.to_string())
    }
}

thread_local! {
    static LOOKED: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// How many objects [`split_by_colour_why`] looked at on this thread, for
/// the test that it stays cheap: the menu bar asks on every frame.
pub fn looked_here() -> u64 {
    LOOKED.with(std::cell::Cell::get)
}

fn look(objects: usize) {
    LOOKED.with(|n| n.set(n.get() + objects as u64));
}

/// Whether `o` does not come from a file with colours.
pub fn without_file_colours(o: &ObjView) -> bool {
    o.is_pattern()
        || o.is_bridge()
        || o.basic_shape.is_some()
        || o.text.is_some()
        || o.handwriting.is_some()
        || o.raster()
        || o.is_outline()
}

/// Why Split by colour cannot split `ids` (objects, or groups for all the
/// objects in them), as the engine says it and in its order: `None` when
/// it can. Read from the colours each built shape holds, and each object
/// is looked at a few times whatever is picked, so it is cheap every
/// frame; the engine stays the judge of what is not seen here (free steps,
/// bridges), and of shapes still being read.
pub fn split_by_colour_why(snap: &Snapshot, ids: &[u64]) -> Option<String> {
    use flatcraft_engine::colours::{
        FOLLOWED, IN_GROUP, NO_COLOURS, ONE_COLOUR, ONLY_MIXED, SEVERAL_STEPS, TOO_MANY_COLOURS,
        leaders_of,
    };
    if snap.inside.is_some() {
        return Some(SPLIT_INSIDE.to_string());
    }
    let leaves: Vec<u64> = ids.iter().flat_map(|id| snap.leaves_of(*id)).collect();
    if leaves.is_empty() {
        return Some(SPLIT_SELECT.to_string());
    }
    look(snap.objects.len());
    let projected: HashSet<u64> = snap.objects.iter().filter_map(|o| o.projection).collect();
    // As the engine's `colours::why_not`.
    let passes_by = |o: &ObjView| -> Option<String> {
        if without_file_colours(o) {
            Some(NO_COLOURS.into())
        } else if o.geometry.is_empty() {
            Some(no_lines(&o.name))
        } else if o.parent.is_some() {
            Some(IN_GROUP.into())
        } else if o.projection.is_some()
            || snap.links.by_source.contains_key(&o.id)
            || projected.contains(&o.id)
        {
            Some(FOLLOWED.into())
        } else {
            None
        }
    };
    let wanted: HashSet<u64> = leaves.iter().copied().collect();
    look(snap.objects.len());
    let (picked, passed): (Vec<&ObjView>, Vec<&ObjView>) = snap
        .objects
        .iter()
        .filter(|o| wanted.contains(&o.id))
        .partition(|o| passes_by(o).is_none());
    if picked.is_empty() {
        // The first one's reason, in the order they are named.
        let first = leaves
            .iter()
            .find_map(|id| passed.iter().find(|o| o.id == *id));
        return Some(
            first
                .and_then(|o| passes_by(o))
                .unwrap_or_else(|| SPLIT_SELECT.to_string()),
        );
    }
    if picked.iter().any(|o| o.step != picked[0].step) {
        return Some(SEVERAL_STEPS.to_string());
    }
    if picked.iter().any(|o| o.shapes_pending) {
        return None;
    }
    let mut all: Vec<Option<[u8; 3]>> = Vec::new();
    for o in &picked {
        match &o.colours {
            Some(c) => all.extend(c.iter()),
            None => return Some(TOO_MANY_COLOURS.to_string()),
        }
    }
    match leaders_of(all.iter().copied()) {
        Err(()) => Some(TOO_MANY_COLOURS.to_string()),
        // Reds of two files that look the same: a shade between them may
        // still count as a second colour, which only the engine sees.
        Ok(l) if l.len() < 2 && all.iter().any(|c| *c != all[0]) => None,
        Ok(l) if l.len() < 2 => {
            let why = if l.first() == Some(&None) {
                ONLY_MIXED
            } else {
                ONE_COLOUR
            };
            Some(why.to_string())
        }
        Ok(_) => None,
    }
}

/// The notice after a retrace (`from_file` false), a reload or a relink
/// that reset `n` shape edits.
pub fn reset_notice(n: usize, from_file: bool) -> String {
    let (back, them) = if n == 1 {
        ("it is", "it")
    } else {
        ("they are", "them")
    };
    if from_file {
        format!(
            "FlatCraft could not find {n} of your changed shapes in the new file, so {back} back as in the file. Undo brings {them} back."
        )
    } else {
        format!(
            "FlatCraft could not find {n} of your changed shapes in the new trace, so {back} back as traced. Undo brings {them} back."
        )
    }
}

/// The notice after a command that reset `n` line styles: their lines
/// could not be found again, so they take the object's style.
pub fn line_reset_notice(n: usize) -> String {
    if n == 1 {
        "1 line style was reset; Undo brings it back.".into()
    } else {
        format!("{n} line styles were reset; Undo brings them back.")
    }
}

/// The info line in the Hints of an object whose `n` shape edits the last
/// retrace (`from_file` false), reload or relink reset.
pub fn reset_hint(n: usize, from_file: bool) -> String {
    let (shapes, were, are, them) = if n == 1 {
        ("shape", "was", "is", "it")
    } else {
        ("shapes", "were", "are", "them")
    };
    if from_file {
        format!(
            "{n} changed {shapes} {were} not found in the new file and {are} back as in the file. Undo brings {them} back."
        )
    } else {
        format!(
            "{n} changed {shapes} {were} not found in the last trace and {are} back as traced. Undo brings {them} back."
        )
    }
}

/// The notice after Break apart, from the reply of `object.break_apart`
/// (`{broken: [{group, parts}], skipped}`) and the name of the group of
/// the first object broken.
pub fn break_notice(reply: &serde_json::Value, first_group: &str) -> String {
    let broken = reply["broken"].as_array().map_or(&[][..], Vec::as_slice);
    let parts: usize = broken
        .iter()
        .map(|b| b["parts"].as_array().map_or(0, Vec::len))
        .sum();
    let mut text = if broken.len() == 1 {
        format!(
            "Split into {parts} parts, kept together in the group '{first_group}'. Click a part to move it alone."
        )
    } else {
        format!(
            "Split {} objects into {parts} parts, each kept together in a group named after it. Click a part to move it alone.",
            broken.len()
        )
    };
    let skipped = reply["skipped"].as_array().map_or(0, Vec::len);
    if skipped == 1 {
        text.push_str(" 1 could not be split and stays as it is.");
    } else if skipped > 1 {
        text.push_str(&format!(
            " {skipped} could not be split and stay as they are."
        ));
    }
    text
}

/// The notice after Split by colour, from the reply of
/// `object.split_by_colour` (`{steps, colours_found, skipped, dropped_hidden}`).
pub fn split_notice(reply: &serde_json::Value) -> String {
    let steps = reply["steps"].as_array().map_or(0, Vec::len);
    let colours = reply["colours_found"].as_u64().unwrap_or_default() as usize;
    let mut text = if steps < colours {
        format!("{colours} colours, {steps} steps. The closest colours share one.")
    } else {
        format!("{colours} colours, {steps} steps. Assemble the team!")
    };
    match reply["skipped"].as_array().map_or(0, Vec::len) {
        0 => {}
        1 => text.push_str(" 1 could not be split and stays as it is."),
        n => text.push_str(&format!(" {n} could not be split and stay as they are.")),
    }
    match reply["dropped_hidden"].as_u64().unwrap_or_default() {
        0 => {}
        1 => text.push_str(" 1 hidden shape was left out."),
        n => text.push_str(&format!(" {n} hidden shapes were left out.")),
    }
    text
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

// ---------------------------------------------------------------- picking

/// What a click inside an object does at a point of the canvas.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Under {
    /// Picks this shape or hole of the object inside.
    Shape(ShapeRef),
    /// Leaves and picks another object: `leaf` is the object under the
    /// pointer, `unit` what a click picks (it, or its group).
    Other { leaf: u64, unit: u64 },
    /// Clears the pick.
    Mat,
}

/// The banner's second line: what a click on `under` does.
pub fn hover_line(snap: &Snapshot, under: Under) -> String {
    match under {
        Under::Shape(ShapeRef { shape, hole: None }) => format!("Click: shape {shape}"),
        Under::Shape(ShapeRef {
            shape,
            hole: Some(h),
        }) => format!("Click: hole {h} of shape {shape}"),
        Under::Other { unit, .. } => format!(
            "Click: leave and pick '{}'",
            snap.name_of(unit).unwrap_or_default()
        ),
        Under::Mat => "Click: clear the pick".to_string(),
    }
}

/// The name of the picks, the banner's last segment: "Shape 3", "Hole 1
/// of shape 3" or "3 shapes"; `None` without a pick.
pub fn picks_name(picked: &[ShapeRef]) -> Option<String> {
    match picked {
        [] => None,
        [ShapeRef { shape, hole: None }] => Some(format!("Shape {shape}")),
        [
            ShapeRef {
                shape,
                hole: Some(h),
            },
        ] => Some(format!("Hole {h} of shape {shape}")),
        more => Some(format!("{} shapes", more.len())),
    }
}

/// The base rings a pick of `r` outlines: a hole alone, a shape with its
/// holes.
pub fn outlined(index: &ShapeIndex, r: ShapeRef) -> Vec<usize> {
    match (
        r.hole,
        r.shape.checked_sub(1).and_then(|s| index.shapes.get(s)),
    ) {
        (None, Some(sh)) => std::iter::once(sh.outer)
            .chain(sh.holes.iter().copied())
            .collect(),
        _ => index.ring_of(r).into_iter().collect(),
    }
}

/// A click inside the object on its shape `r`: picks it alone, or with
/// `toggle` (Shift) adds it to the pick or takes it out.
pub fn click_shape(st: &mut PrepareState, snap: &Snapshot, r: ShapeRef, toggle: bool) {
    let (Some(inside), Some(v)) = (&mut st.inside, snap.inside.as_ref()) else {
        return;
    };
    let Some(ring) = v.view.index.ring_of(r) else {
        return;
    };
    let key = v.view.index.rings[ring].key;
    if !toggle {
        inside.picked = vec![key];
    } else if let Some(at) = inside.picked.iter().position(|k| *k == key) {
        inside.picked.remove(at);
    } else {
        inside.picked.push(key);
    }
}

/// Clears the pick and stays inside.
pub fn clear_pick(st: &mut PrepareState) {
    if let Some(i) = &mut st.inside {
        i.picked.clear();
    }
}

// ---------------------------------------------------------------- drawing

/// How the rings a click would pick are outlined.
pub fn hover_stroke(t: &Tokens) -> egui::Stroke {
    egui::Stroke::new(super::canvas::SELECTION_STROKE, t.accent_layout)
}

/// How much of its colour a faint line keeps: other objects, hidden
/// shapes and ghosts inside an object.
const FAINT: f32 = 0.35;

fn screen(view: &CanvasView, points: &[kurbo::Point], closed: bool) -> Vec<egui::Pos2> {
    let mut pts: Vec<egui::Pos2> = points.iter().map(|p| view.mm_to_screen(*p)).collect();
    if closed && let Some(first) = pts.first().copied() {
        pts.push(first);
    }
    pts
}

/// Where the moved, resized or turned shapes came from: thin, faint and
/// dashed, drawn under the objects.
pub(crate) fn draw_ghosts(
    painter: &egui::Painter,
    view: &CanvasView,
    snap: &Snapshot,
    mat: [u8; 3],
) {
    let Some(v) = &snap.inside else { return };
    let stroke = egui::Stroke::new(1.0, super::canvas::ghost_colour(mat).gamma_multiply(FAINT));
    for ring in v.ghosts.iter() {
        painter.extend(egui::Shape::dashed_line(
            &screen(view, ring, true),
            stroke,
            4.0,
            3.0,
        ));
    }
}

/// Over the objects: the hidden shapes of the object inside, faint and
/// dashed without fill; its picked shapes in the selection colour; and
/// what a click under the pointer would pick, in the hover colour. During
/// a drag of picked shapes (`moving`, see [`shape_drag_preview`]) their
/// rings are drawn where the drag has them.
#[allow(
    clippy::too_many_arguments,
    reason = "each is one input of the drawing"
)]
pub(crate) fn draw(
    painter: &egui::Painter,
    view: &CanvasView,
    snap: &Snapshot,
    under: Option<Under>,
    moving: Option<&(Vec<usize>, Affine)>,
    mat: [u8; 3],
    t: &Tokens,
) {
    let Some(v) = &snap.inside else { return };
    // A ring's points, moved by the drag when it moves.
    let placed = |ring: usize, closed: bool| -> Vec<egui::Pos2> {
        let points = &v.view.rings[ring].points;
        match moving.filter(|(rings, _)| rings.binary_search(&ring).is_ok()) {
            Some((_, a)) => {
                let moved: Vec<kurbo::Point> = points.iter().map(|p| *a * *p).collect();
                screen(view, &moved, closed)
            }
            None => screen(view, points, closed),
        }
    };
    let faint =
        super::canvas::rgb(flatcraft_core::colour::object_colour(None, mat)).gamma_multiply(FAINT);
    for r in v.view.rings.iter().filter(|r| r.hidden) {
        painter.extend(egui::Shape::dashed_line(
            &placed(r.ring, r.closed),
            egui::Stroke::new(1.25, faint),
            5.0,
            4.0,
        ));
    }
    let outline = |rings: Vec<usize>, stroke: egui::Stroke| {
        for ring in rings {
            let r = &v.view.rings[ring];
            let pts = placed(ring, false);
            painter.add(super::lines::line(pts, r.closed, stroke));
        }
    };
    let pick = super::canvas::rgb(flatcraft_core::colour::selection_colour(mat));
    for r in &v.picked {
        outline(
            outlined(&v.view.index, *r),
            egui::Stroke::new(super::canvas::SELECTION_STROKE, pick),
        );
    }
    if let Some(Under::Shape(r)) = under {
        outline(outlined(&v.view.index, r), hover_stroke(t));
    }
}

// ---------------------------------------------------------------- banner

/// The card of the banner's path.
pub fn banner_card(name: &str) -> String {
    let name = crate::ui::groups::kept(name);
    format!(
        "You are inside '{name}'. Click a shape to pick it, or click in a hole to pick just the hole. Everything else waits outside."
    )
}

/// Show all on the banner, and its card.
pub const SHOW_ALL: &str = "Show all";
pub const SHOW_ALL_CARD: &str = "Bring back every hidden shape of this object.";

/// The banner's note on an object with linked copies, and its card.
pub const LINKED: &str = "Linked copies change too";
pub const LINKED_CARD: &str = "This object has linked copies. They share their shapes, so every change here shows on all of them.";

/// Done on the banner.
pub const DONE: &str = "Done";

/// The card of a group's name in the banner's path.
pub const GROUP_CRUMB_CARD: &str = "Leave the object and pick this whole group.";

/// The card of the object's name in the banner's path.
pub const OBJECT_CRUMB_CARD: &str = "Clear the pick and stay inside.";

/// The banner over the top of the canvas `rect` while inside an object,
/// only as wide as its content and centred: the path (its groups, the
/// object and the picks), the hidden shapes with Show all, the linked
/// note and Done; below them what a click under the pointer does. Nothing
/// on the canvas moves for it. Sets `st.banner_rect`.
pub fn banner(
    ui: &mut egui::Ui,
    rect: egui::Rect,
    snap: &Snapshot,
    st: &mut PrepareState,
    t: &Tokens,
    actions: &mut Vec<Action>,
) {
    // While the pointer rests on the banner it does not shrink under it
    // (it has no hover line then, and it is centred).
    let rests = st
        .banner_rect
        .filter(|r| ui.ctx().pointer_hover_pos().is_some_and(|p| r.contains(p)));
    st.banner_rect = None;
    let (Some(v), Some(_)) = (snap.inside.as_ref(), st.inside.as_ref()) else {
        return;
    };
    let doc_id = snap.doc_id;
    let under = st.under;
    let mut leave_to: Option<u64> = None;
    let mut clear = false;
    let mut done = false;
    let frame = egui::Frame::new()
        .fill(t.surface)
        .stroke(egui::Stroke::new(1.0, t.accent_layout))
        .corner_radius(t.radius)
        .inner_margin(metrics::CARD_PAD);
    let shown = egui::Area::new(egui::Id::unique("flatcraft-inside-banner"))
        .order(egui::Order::Middle)
        .pivot(egui::Align2::CENTER_TOP)
        .fixed_pos(egui::pos2(
            rect.center().x,
            rect.top() + super::canvas::RULER + metrics::SPACE_8,
        ))
        .constrain_to(rect)
        .show(ui.ctx(), |ui| {
            ui.style_mut().override_font_id = Some(metrics::body());
            frame
                .show(ui, |ui| {
                    ui.set_max_width(rect.width() - 2.0 * metrics::SPACE_8);
                    // Last frame's outer rect, less the frame's padding
                    // and line on both sides: the same content width.
                    if let Some(r) = rests {
                        ui.set_min_width(r.width() - frame.total_margin().sum().x);
                    }
                    ui.horizontal(|ui| {
                        for (id, name) in &v.groups {
                            let b = ui.add(egui::Button::new(name).frame(false));
                            card(&b, name, GROUP_CRUMB_CARD, None, false);
                            if b.clicked() {
                                leave_to = Some(*id);
                            }
                            ui.label(">");
                        }
                        let last = picks_name(&v.picked);
                        let crumb = if let Some(last) = &last {
                            let b = ui.add(egui::Button::new(&v.name).frame(false));
                            card(&b, &v.name, OBJECT_CRUMB_CARD, None, false);
                            clear |= b.clicked();
                            ui.label(">");
                            last.as_str()
                        } else {
                            v.name.as_str()
                        };
                        let r = ui.add(
                            egui::Label::new(egui::RichText::new(crumb).color(t.text))
                                .selectable(false)
                                .sense(egui::Sense::hover()),
                        );
                        card(&r, crumb, &banner_card(&v.name), None, false);
                        if v.hidden > 0 {
                            ui.add_space(metrics::SPACE_8);
                            ui.label(format!("Hidden: {}", v.hidden));
                            ui.label("\u{b7}");
                            let b = ui.button(SHOW_ALL);
                            card(&b, SHOW_ALL, SHOW_ALL_CARD, None, false);
                            if b.clicked() {
                                actions.push(Action::run(
                                    doc_id,
                                    "shape.show",
                                    json!({ "id": v.id }),
                                ));
                            }
                        }
                        if v.linked {
                            ui.add_space(metrics::SPACE_8);
                            let r = ui.add(
                                egui::Label::new(LINKED)
                                    .selectable(false)
                                    .sense(egui::Sense::hover()),
                            );
                            card(&r, LINKED, LINKED_CARD, None, false);
                        }
                        ui.add_space(metrics::SPACE_8);
                        let b = ui.button(DONE);
                        card(&b, DONE, DONE_CARD, None, false);
                        done = b.clicked();
                    });
                    if let Some(under) = under {
                        ui.label(egui::RichText::new(hover_line(snap, under)).color(t.text_dim));
                    }
                })
                .response
                .rect
        });
    st.banner_rect = Some(shown.inner);
    if let Some(g) = leave_to {
        leave(st);
        st.entered = snap.tree.parent(ObjectId(g)).map(|p| (doc_id, p.0));
        actions.push(Action::run(
            doc_id,
            "object.select",
            json!({ "ids": snap.leaves_of(g) }),
        ));
    } else if done {
        leave(st);
    } else if clear {
        clear_pick(st);
    }
}

// ---------------------------------------------------------------- changing

/// The object inside and its picked shapes, when shapes are picked: the
/// selection box, its handles, the Position and size fields, the arrow
/// keys and Delete then work on them.
pub fn picks(snap: &Snapshot) -> Option<(&InsideView, &[ShapeRef])> {
    snap.inside
        .as_ref()
        .filter(|v| !v.picked.is_empty())
        .map(|v| (v, v.picked.as_slice()))
}

/// The picked shapes, kept with a drag or a field edit when it starts.
pub fn picks_now(snap: &Snapshot) -> Option<Vec<ShapeRef>> {
    picks(snap).map(|(_, p)| p.to_vec())
}

/// Why the Position and size field `field` is dimmed for the picked
/// shapes: W or H of a flat line, whose box has no width or height to
/// scale from. `None` when it takes a value.
pub fn field_why(field: SizeField, snap: &Snapshot) -> Option<&'static str> {
    let (v, refs) = picks(snap)?;
    if let Some(why) = fixed_why(snap) {
        return Some(why);
    }
    let b = v.view.box_of(refs)?;
    match field {
        SizeField::Height if b.height() <= FLAT_MM => Some(FLAT_HEIGHT),
        SizeField::Width if b.width() <= FLAT_MM => Some(FLAT_WIDTH),
        _ => None,
    }
}

/// A box side this short or shorter, in mm, has no size to set.
const FLAT_MM: f64 = 1e-9;

/// The params of a `shape.*` command on the shapes `refs` of object `id`,
/// with the other params of `more` (an object).
pub fn shape_params(id: u64, refs: &[ShapeRef], more: serde_json::Value) -> serde_json::Value {
    let mut p = json!({ "id": id, "shapes": refs });
    if let (Some(p), serde_json::Value::Object(more)) = (p.as_object_mut(), more) {
        p.extend(more);
    }
    p
}

/// The object and the shapes a drag of picked shapes changes; `None` for
/// any other drag.
pub fn drag_shapes(d: &Drag) -> Option<(u64, &[ShapeRef])> {
    match d {
        Drag::Move {
            ids,
            shapes: Some(refs),
            ..
        }
        | Drag::Scale {
            ids,
            shapes: Some(refs),
            ..
        }
        | Drag::Rotate {
            ids,
            shapes: Some(refs),
            ..
        } => Some((*ids.first()?, refs.as_slice())),
        _ => None,
    }
}

/// Where a drag of picked shapes has them so far, on the mat.
fn drag_affine(d: &Drag) -> Option<Affine> {
    match d {
        Drag::Move {
            start,
            current,
            offset,
            ..
        } => Some(Affine::translate(*current - *start + *offset)),
        Drag::Scale { .. } => super::canvas::drag_stretch(d).map(|s| s.affine()),
        Drag::Rotate { .. } => super::canvas::drag_turn(d),
        _ => None,
    }
}

/// How a drag of picked shapes is shown before it is sent: the base rings
/// it moves (`ShapesView::moving` of the shapes picked when it began, in
/// base order) and the drag's affine on the mat. Only these lines of the
/// object inside take it, at draw time; the object's other lines, its
/// cached shape and its outlines stay as they are until the release.
/// `None` for any other drag, or when the object is no longer inside.
pub fn shape_drag_preview(drag: Option<&Drag>, snap: &Snapshot) -> Option<(Vec<usize>, Affine)> {
    let d = drag?;
    let (id, refs) = drag_shapes(d)?;
    let v = snap.inside.as_ref().filter(|v| v.id == id)?;
    Some((v.view.moving(refs), drag_affine(d)?))
}

/// The box of the shapes a drag of picked shapes changes, where the drag
/// has them so far: what the selection box and the fields show.
pub fn drag_box(snap: &Snapshot, d: &Drag) -> Option<kurbo::Rect> {
    let (id, refs) = drag_shapes(d)?;
    let v = snap.inside.as_ref().filter(|v| v.id == id)?;
    let a = drag_affine(d)?;
    refs.iter()
        .filter_map(|r| v.view.index.ring_of(*r))
        .flat_map(|ring| &v.view.rings[ring].points)
        .map(|p| a * *p)
        .fold(None, |b: Option<kurbo::Rect>, p| {
            Some(b.map_or(kurbo::Rect::from_points(p, p), |b| b.union_pt(p)))
        })
}

/// What the release of a drag of picked shapes sends: one `shape.move`,
/// `shape.scale` or `shape.rotate` with the shapes picked when it began,
/// the same numbers a drag of objects sends for that box. `None` for any
/// other drag, and for one that changed nothing.
pub fn release_action(d: &Drag) -> Option<Action> {
    let (id, refs) = drag_shapes(d)?;
    let (doc_id, command, more) = match d {
        Drag::Move {
            doc_id,
            start,
            current,
            offset,
            ..
        } => {
            let by = *current - *start + *offset;
            if by.hypot() <= 1e-9 {
                return None;
            }
            (
                *doc_id,
                "shape.move",
                json!({ "dx_mm": by.x, "dy_mm": by.y }),
            )
        }
        Drag::Scale { doc_id, start, .. } => {
            let s = super::canvas::drag_stretch(d)?;
            if (s.fx - 1.0).abs() <= 1e-9 && (s.fy - 1.0).abs() <= 1e-9 {
                return None;
            }
            let more = if s.uniform() {
                json!({ "factor": s.fx, "anchor": s.anchor_name })
            } else {
                let mut p = json!({ "keep_aspect": false, "anchor": s.anchor_name });
                if (s.fx - 1.0).abs() > 1e-9 {
                    p["width_mm"] = json!(start.width() * s.fx);
                }
                if (s.fy - 1.0).abs() > 1e-9 {
                    p["height_mm"] = json!(start.height() * s.fy);
                }
                p
            };
            (*doc_id, "shape.scale", more)
        }
        Drag::Rotate { doc_id, base, .. } => {
            let deg = super::canvas::rotate_delta_of(d)?;
            if deg.abs() <= 1e-9 {
                return None;
            }
            let more = match base {
                Some(b) => json!({ "angle_deg": super::canvas::normalise_deg(b + deg) }),
                None => json!({ "degrees": deg }),
            };
            (*doc_id, "shape.rotate", more)
        }
        _ => return None,
    };
    Some(Action::run(doc_id, command, shape_params(id, refs, more)))
}

/// Rotate left or right inside an object: turns the picked shapes by
/// `degrees` (`shape.rotate`), as one about their common box, or each
/// about its own with `each`. `None` with nothing picked: then they turn
/// the object.
pub fn rotate_action(snap: &Snapshot, degrees: f64, each: bool) -> Option<Action> {
    let (v, refs) = picks(snap)?;
    let about = if each { "each" } else { "group" };
    Some(Action::run(
        snap.doc_id,
        "shape.rotate",
        shape_params(v.id, refs, json!({ "degrees": degrees, "about": about })),
    ))
}

/// Delete inside an object: hides the picked shapes (`shape.hide`).
/// `None` with nothing picked; inside a basic shape it says why not.
pub fn hide_action(snap: &Snapshot) -> Option<Action> {
    let (v, refs) = picks(snap)?;
    if let Some(why) = fixed_why(snap) {
        return Some(Action::Error(why.into()));
    }
    Some(Action::run(
        snap.doc_id,
        "shape.hide",
        shape_params(v.id, refs, json!({})),
    ))
}
