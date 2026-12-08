//! Which style each ring of an object has, and keeping the per-line
//! exceptions with their rings.
//!
//! An exception names a ring of its object's own base geometry
//! ([`base_now`]): by its key ([`RingId::Ring`]), found again like a shape
//! edit when the base changes, or by its place ([`RingId::Index`]) for a
//! basic shape. A projection's base is its original's written geometry
//! (after the original's shape edits), so its keys name those rings.
//!
//! After every command, [`rematch_all`] finds the keys again on every base
//! that changed since they were last matched (`basis`) and drops the ones
//! it cannot find. A line moved to another step is None in one member and
//! cut in another; when a projection loses such an exception, the family
//! guard turns the line back on in the original, while the original's
//! lines keep their shape (the same subpaths as when the line was last
//! matched). When they changed too, the line can no longer be told and
//! stays None everywhere: `lines_cut_nowhere` reports it. A command that
//! changes nothing writes nothing here.

use std::sync::Arc;

use flatcraft_core::document::{Document, Object, ObjectId, StepId};
use flatcraft_core::geometry::CutPath;
use flatcraft_core::line_style::{LineException, LineStyle, LineStyles, RingId, StyleBasis};
use flatcraft_core::shapes::{RingKey, ShapeIndex};
use flatcraft_import::svg::FileDash;

use crate::session::CommandError;
use crate::shapes::Reset;
use crate::shapes::index::index_of;
use crate::shapes::matching::{RingFinder, rematch_keys};
use crate::shapes::rebuild::for_members;
use crate::shapes::view::{base_now, index_now};

/// How much a dash pattern of an object with `transform` is scaled on the
/// mat: the square root of its area scale (1 for a broken scale). A dash
/// pattern is kept in the object's own units, as a file gives it; fold and
/// tear-off lengths are mat mm.
pub fn pattern_scale(transform: &flatcraft_core::transform::Transform) -> f64 {
    let s = (transform.scale_x * transform.scale_y).abs().sqrt();
    if s.is_finite() && s > 0.0 { s } else { 1.0 }
}

/// `style` with its dash pattern and offset times `by`: `by` is
/// [`pattern_scale`] from the object's units to mat mm ([`unscaled`] is
/// the way back). Other styles stay as they are.
pub fn scaled(style: &LineStyle, by: f64) -> LineStyle {
    match style {
        LineStyle::Dashed {
            pattern_mm,
            offset_mm,
        } => LineStyle::Dashed {
            pattern_mm: pattern_mm.iter().map(|v| v * by).collect(),
            offset_mm: offset_mm * by,
        },
        other => other.clone(),
    }
}

/// `style` in mat mm as its object with [`pattern_scale`] `by` keeps it:
/// its dash pattern and offset divided by `by`, the one way every command
/// takes a typed pattern into the object's units, so a line given the
/// object's own pattern gets a bitwise equal style. Other styles stay as
/// they are.
pub fn unscaled(style: &LineStyle, by: f64) -> LineStyle {
    match style {
        LineStyle::Dashed {
            pattern_mm,
            offset_mm,
        } => LineStyle::Dashed {
            pattern_mm: pattern_mm.iter().map(|v| v / by).collect(),
            offset_mm: offset_mm / by,
        },
        other => other.clone(),
    }
}

/// The reply key that lists the objects whose line styles were reset.
pub const LINE_RESET_KEY: &str = "line_styles_reset";

/// The style of every written line of an object.
#[derive(Debug, Clone, PartialEq)]
pub struct RingStyles {
    /// The object's own style.
    pub object: LineStyle,
    /// For path `p`, subpath `s` of the object's geometry: its base ring
    /// and that ring's style.
    pub per_path: Vec<Vec<(usize, LineStyle)>>,
}

/// The base ring of every subpath of `o.geometry`, per path: the last
/// build's `ring_map` while the geometry is what that build wrote, else
/// the rings of the geometry itself.
fn written_rings(o: &Object, index: &ShapeIndex) -> Vec<Vec<usize>> {
    let built = o
        .shapes
        .as_ref()
        .and_then(|s| s.basis.0.as_ref())
        .filter(|b| Arc::ptr_eq(&b.written, &o.geometry));
    if let Some(b) = built {
        return (*b.ring_map).clone();
    }
    let mut out = vec![Vec::new(); o.geometry.len()];
    // The rings come in path and subpath order.
    for (r, ring) in index.rings.iter().enumerate() {
        if let Some(path) = out.get_mut(ring.path) {
            path.push(r);
        }
    }
    out
}

/// Per base ring, where it is written: its path and subpath in
/// `o.geometry`; `None` for a hidden ring.
fn written_at(o: &Object, index: &ShapeIndex) -> Vec<Option<(usize, usize)>> {
    let mut at = vec![None; index.rings.len()];
    for (p, subs) in written_rings(o, index).iter().enumerate() {
        for (s, &r) in subs.iter().enumerate() {
            if let Some(slot) = at.get_mut(r) {
                *slot = Some((p, s));
            }
        }
    }
    at
}

/// The exception of ring `ring` (whose key is `key`), if it has one.
fn exception<'a>(styles: &'a LineStyles, ring: usize, key: &RingKey) -> Option<&'a LineStyle> {
    styles
        .list
        .iter()
        .find(|e| match e.at {
            RingId::Index(i) => i == ring,
            RingId::Ring(k) => k == *key,
        })
        .map(|e| &e.style)
}

/// True when `o`'s exceptions count: a text has a whole-object style only.
fn has_own(o: &Object) -> bool {
    o.text.is_none() && !o.line_styles.is_empty()
}

/// The style of every base ring of `o` (index `index`).
fn styles_of(o: &Object, index: &ShapeIndex) -> Vec<LineStyle> {
    let own = has_own(o);
    index
        .rings
        .iter()
        .enumerate()
        .map(|(r, ring)| {
            own.then(|| exception(&o.line_styles, r, &ring.key))
                .flatten()
                .unwrap_or(&o.line_style)
                .clone()
        })
        .collect()
}

/// The style of each written line of `o`; `None` when it is all Cut with
/// no exceptions.
pub fn resolve(o: &Object) -> Option<Arc<RingStyles>> {
    if o.line_style.is_cut() && !has_own(o) {
        return None;
    }
    let index = index_now(o);
    let styles = styles_of(o, &index);
    let per_path = written_rings(o, &index)
        .into_iter()
        .map(|subs| {
            subs.into_iter()
                .map(|r| {
                    let style = styles.get(r).unwrap_or(&o.line_style).clone();
                    (r, style)
                })
                .collect()
        })
        .collect();
    Some(Arc::new(RingStyles {
        object: o.line_style.clone(),
        per_path,
    }))
}

/// The style of base ring `ring` of `o` (an index into
/// [`index_now`]`(o).rings`): its exception, else the object's style.
pub fn style_of_ring(o: &Object, ring: usize) -> LineStyle {
    if has_own(o) {
        let index = index_now(o);
        if let Some(style) = index
            .rings
            .get(ring)
            .and_then(|r| exception(&o.line_styles, ring, &r.key))
        {
            return style.clone();
        }
    }
    o.line_style.clone()
}

/// The exceptions `list` found again on the base `index`: a key takes its
/// ring's key, a place past the last ring is dropped. Returns the new list
/// and the lines of the dropped ones.
fn rematched(list: &[LineException], index: &ShapeIndex) -> (Vec<LineException>, Vec<RingId>) {
    let keys: Vec<RingKey> = list
        .iter()
        .filter_map(|e| match e.at {
            RingId::Ring(k) => Some(k),
            RingId::Index(_) => None,
        })
        .collect();
    let mut found = rematch_keys(&keys, index).into_iter();
    let mut dropped = Vec::new();
    let mut out = Vec::with_capacity(list.len());
    for e in list {
        let at = match e.at {
            RingId::Ring(_) => found
                .next()
                .flatten()
                .map(|r| RingId::Ring(index.rings[r].key)),
            RingId::Index(i) => (i < index.rings.len()).then_some(RingId::Index(i)),
        };
        match at {
            Some(at) => out.push(LineException {
                at,
                style: e.style.clone(),
            }),
            None => dropped.push(e.at),
        }
    }
    (out, dropped)
}

/// The rings of `original` that the dropped lines `dropped` of its
/// projection were on, read on the projection's old base `old` (the
/// original's written geometry when they were last matched): the dropped
/// line's ring there, then the original's ring written at the same path
/// and subpath now. Only while the original is written with the same
/// subpaths as that old base; a line not found on it is left out: it can
/// no longer be told which ring it was, so the guard leaves it alone.
fn rings_of_dropped(
    original: &Object,
    old: Option<&Arc<Vec<CutPath>>>,
    dropped: &[RingId],
) -> Vec<usize> {
    let Some(old) = old else {
        return Vec::new();
    };
    let old = index_of(old);
    let now = index_of(&original.geometry);
    let same = old.rings.len() == now.rings.len()
        && old
            .rings
            .iter()
            .zip(&now.rings)
            .all(|(a, b)| a.path == b.path && a.sub == b.sub && a.closed == b.closed);
    if !same {
        return Vec::new();
    }
    let written = written_rings(original, &index_now(original));
    dropped
        .iter()
        .filter_map(|at| {
            let ring = match *at {
                RingId::Ring(k) => old.rings.iter().position(|r| r.key == k)?,
                RingId::Index(i) => (i < old.rings.len()).then_some(i)?,
            };
            let (p, s) = (old.rings[ring].path, old.rings[ring].sub);
            written.get(p)?.get(s).copied()
        })
        .collect()
}

/// Adds `reset` of `id` to `resets`, to an entry it has already.
fn merge(resets: &mut Vec<(ObjectId, Reset)>, id: ObjectId, reset: Reset) {
    match resets.iter_mut().find(|(i, _)| *i == id) {
        Some((_, r)) => {
            r.reset += reset.reset;
            r.kept = reset.kept;
        }
        None => resets.push((id, reset)),
    }
}

/// Finds the exceptions of every object again whose base is not the one
/// they were last matched on (`basis`), each against that object's own
/// base: found keys take their ring's key, the others are dropped and
/// counted. Then the family guard: each line of an original whose
/// exception a projection lost, and that is None in every member now, gets
/// the original's None exception dropped, so it is cut again. Other lines
/// that are None everywhere were set so on purpose and stay. Writes
/// nothing when every base is the one in `basis`; only `basis` when every
/// exception is found as it was. Of a group of linked copies the first
/// member that needs it is matched and the others take its result
/// ([`Document::spread_shared`]). Returns the resets, a reset in a group
/// of linked copies once for every member.
pub fn rematch_all(doc: &mut Document) -> Vec<(ObjectId, Reset)> {
    let mut resets = Vec::new();
    // Per original: its rings whose exception a projection lost.
    let mut guarded: Vec<(ObjectId, Vec<usize>)> = Vec::new();
    for i in 0..doc.objects.len() {
        let o = &doc.objects[i];
        if o.line_styles.is_empty() {
            continue;
        }
        let base = base_now(o);
        if o.line_styles
            .basis
            .0
            .as_ref()
            .is_some_and(|b| Arc::ptr_eq(b, &base))
        {
            continue;
        }
        let (list, dropped) = rematched(&o.line_styles.list, &index_now(o));
        let id = o.id;
        if o.projection.is_some()
            && !dropped.is_empty()
            && let Some(original) = crate::projection::original(doc, id)
            && let Some(src) = doc.get(original)
        {
            let rings = rings_of_dropped(src, o.line_styles.basis.0.as_ref(), &dropped);
            match guarded.iter_mut().find(|(g, _)| *g == original) {
                Some((_, all)) => all.extend(rings),
                None => guarded.push((original, rings)),
            }
        }
        let o = &mut doc.objects[i];
        o.line_styles.basis = StyleBasis(Some(base));
        if list == o.line_styles.list {
            continue;
        }
        let kept = list.len();
        o.line_styles.list = list;
        if o.link_group.is_some() {
            doc.spread_shared(id);
        }
        if !dropped.is_empty() {
            let reset = Reset {
                reset: dropped.len(),
                kept,
            };
            for (m, r) in for_members(doc, id, reset) {
                merge(&mut resets, m, r);
            }
        }
    }
    for (original, rings) in guarded {
        let nowhere = cut_nowhere(doc, original);
        let lines: Vec<usize> = rings.into_iter().filter(|r| nowhere.contains(r)).collect();
        if lines.is_empty() {
            continue;
        }
        let Some(o) = doc.get_mut(original) else {
            continue;
        };
        let index = index_now(o);
        let before = o.line_styles.list.len();
        o.line_styles.list.retain(|e| {
            e.style != LineStyle::None
                || !lines.iter().any(|&r| match e.at {
                    RingId::Index(i) => i == r,
                    RingId::Ring(k) => index.rings.get(r).is_some_and(|ring| k == ring.key),
                })
        });
        let reset = before - o.line_styles.list.len();
        if reset == 0 {
            continue;
        }
        let kept = o.line_styles.list.len();
        if o.link_group.is_some() {
            doc.spread_shared(original);
        }
        for (m, r) in for_members(doc, original, Reset { reset, kept }) {
            merge(&mut resets, m, r);
        }
    }
    resets
}

/// Carries the exceptions of projection `proj` from its old base
/// `old_written` to its new base `new_written`, both written geometries of
/// its original, by ring identity: a ring of the old base is the subpath
/// at the same path and subpath of the new one. For a change of the
/// original's shape edits only, so a moved ring keeps its style however
/// far it moved. When the two do not have the same subpaths (a ring was
/// hidden or shown), or a key is not a ring of the old base, nothing is
/// carried and [`rematch_all`] finds the keys again by place.
pub fn carry(old_written: &Arc<Vec<CutPath>>, new_written: &Arc<Vec<CutPath>>, proj: &mut Object) {
    if proj.line_styles.is_empty() || Arc::ptr_eq(old_written, new_written) {
        return;
    }
    let (old, new) = (index_of(old_written), index_of(new_written));
    let same = old.rings.len() == new.rings.len()
        && old
            .rings
            .iter()
            .zip(&new.rings)
            .all(|(a, b)| a.path == b.path && a.sub == b.sub && a.closed == b.closed);
    if !same {
        return;
    }
    let mut list = Vec::with_capacity(proj.line_styles.list.len());
    for e in &proj.line_styles.list {
        let at = match e.at {
            RingId::Ring(k) => {
                let Some(r) = old.rings.iter().position(|r| r.key == k) else {
                    return;
                };
                RingId::Ring(new.rings[r].key)
            }
            at @ RingId::Index(_) => at,
        };
        list.push(LineException {
            at,
            style: e.style.clone(),
        });
    }
    if list != proj.line_styles.list {
        proj.line_styles.list = list;
    }
    proj.line_styles.basis = StyleBasis(Some(new_written.clone()));
}

/// The exceptions of `src` for a new projection of it, whose base is
/// `src.geometry`: each key names the ring of that geometry its ring is
/// written as. A ring hidden in `src` has no line there and is left out.
pub(crate) fn for_projection(src: &Object) -> LineStyles {
    if src.line_styles.is_empty() {
        return LineStyles::default();
    }
    let index = index_now(src);
    let at = written_at(src, &index);
    let written = index_of(&src.geometry);
    let finder = RingFinder::new(&index);
    let list = src
        .line_styles
        .list
        .iter()
        .filter_map(|e| {
            let at = match e.at {
                RingId::Ring(k) => {
                    let (p, s) = at[finder.find(&k, &index)?]?;
                    let r = written.rings.iter().find(|r| r.path == p && r.sub == s)?;
                    RingId::Ring(r.key)
                }
                at @ RingId::Index(_) => at,
            };
            Some(LineException {
                at,
                style: e.style.clone(),
            })
        })
        .collect();
    LineStyles {
        list,
        basis: StyleBasis(Some(src.geometry.clone())),
    }
}

/// Sets the styles of a new object `o` from the dashes of its file, one
/// per path of its geometry (`dashes`): when every line has the same
/// pattern, that is the object's style; else each dashed line gets an
/// exception and the others stay as they are.
pub fn from_file(o: &mut Object, dashes: &[Option<FileDash>]) {
    if dashes.iter().all(Option::is_none) {
        return;
    }
    let index = index_now(o);
    let styles: Vec<Option<LineStyle>> = index
        .rings
        .iter()
        .map(|r| dashes.get(r.path).cloned().flatten().map(|d| d.style()))
        .collect();
    if let Some(Some(first)) = styles.first()
        && styles.iter().all(|s| s.as_ref() == Some(first))
    {
        o.line_style = first.clone();
        return;
    }
    let object = o.line_style.clone();
    for (ring, style) in index.rings.iter().zip(styles) {
        if style.is_some() {
            o.line_styles.set(RingId::Ring(ring.key), style, &object);
        }
    }
    o.line_styles.basis = StyleBasis(Some(base_now(o)));
}

/// Turns the exceptions of `o` by place ([`RingId::Index`]) into
/// exceptions by key of the same rings, for an object that stops being a
/// basic shape. A place past the last ring is dropped.
pub(crate) fn index_to_ring(o: &mut Object) {
    if !o
        .line_styles
        .list
        .iter()
        .any(|e| matches!(e.at, RingId::Index(_)))
    {
        return;
    }
    let index = index_now(o);
    let base = base_now(o);
    o.line_styles.list.retain_mut(|e| match e.at {
        RingId::Index(i) => match index.rings.get(i) {
            Some(r) => {
                e.at = RingId::Ring(r.key);
                true
            }
            None => false,
        },
        RingId::Ring(_) => true,
    });
    o.line_styles.basis = StyleBasis(Some(base));
}

/// The family of `id`: its original first, then the original's
/// projections in document order. Empty when `id` is not there.
pub fn family(doc: &Document, id: ObjectId) -> Vec<ObjectId> {
    let Some(original) = crate::projection::original(doc, id) else {
        return doc.get(id).map(|o| vec![o.id]).unwrap_or_default();
    };
    let mut out = vec![original];
    out.extend(
        doc.objects
            .iter()
            .filter(|o| o.id != original && o.projection.is_some())
            .filter(|o| crate::projection::original(doc, o.id) == Some(original))
            .map(|o| o.id),
    );
    out
}

/// One member of a family, read once.
struct Member {
    id: ObjectId,
    step: StepId,
    /// Per ring of the original, its ring here; `None` where it has no
    /// line here.
    of_original: Vec<Option<usize>>,
    /// The style of each of its own base rings.
    styles: Vec<LineStyle>,
    /// Per base ring of its own, whether it is written (not hidden).
    shown: Vec<bool>,
}

/// The members of the family of `id`, the original first. `None` when
/// `id` is not there.
fn members(doc: &Document, id: ObjectId) -> Option<Vec<Member>> {
    let ids = family(doc, id);
    let original = doc.get(*ids.first()?)?;
    let o_index = index_now(original);
    let o_at = written_at(original, &o_index);
    let mut out = Vec::with_capacity(ids.len());
    for m in ids {
        let Some(o) = doc.get(m) else { continue };
        let index = index_now(o);
        let at = written_at(o, &index);
        let shown = at.iter().map(Option::is_some).collect();
        let of_original = if m == original.id {
            (0..o_index.rings.len()).map(Some).collect()
        } else if Arc::ptr_eq(&base_now(o), &original.geometry) {
            o_at.iter()
                .map(|w| {
                    let (p, s) = (*w)?;
                    index.rings.iter().position(|r| r.path == p && r.sub == s)
                })
                .collect()
        } else {
            // Not up to date with its original: no line is known there.
            vec![None; o_index.rings.len()]
        };
        out.push(Member {
            id: m,
            step: o.step,
            of_original,
            styles: styles_of(o, &index),
            shown,
        });
    }
    Some(out)
}

/// Base ring `ring` of `from` as a base ring of `to`, both of one family:
/// from an original through the subpath it is written as to the ring of
/// the projection's base there, and back; between two projections the
/// same ring. `None` when it has no line in `to` (hidden in the original),
/// when the two are of different families, or a projection is not up to
/// date with its original.
pub fn ring_in(doc: &Document, from: ObjectId, ring: usize, to: ObjectId) -> Option<usize> {
    let members = members(doc, from)?;
    let a = members.iter().find(|m| m.id == from)?;
    let b = members.iter().find(|m| m.id == to)?;
    let original = a.of_original.iter().position(|r| *r == Some(ring))?;
    b.of_original[original]
}

/// The rings of `id` that are None in it and not None in a member of its
/// family in another step, each with the first such step. Hidden rings
/// are left out.
pub fn cut_elsewhere(doc: &Document, id: ObjectId) -> Vec<(usize, StepId)> {
    let Some(members) = members(doc, id) else {
        return Vec::new();
    };
    let Some(me) = members.iter().find(|m| m.id == id) else {
        return Vec::new();
    };
    let mut out: Vec<(usize, StepId)> = me
        .of_original
        .iter()
        .enumerate()
        .filter_map(|(original, mine)| {
            let mine = (*mine)?;
            if !me.shown[mine] || me.styles[mine] != LineStyle::None {
                return None;
            }
            members
                .iter()
                .filter(|m| m.id != id && m.step != me.step)
                .find(|m| {
                    m.of_original[original]
                        .is_some_and(|r| m.shown[r] && m.styles[r] != LineStyle::None)
                })
                .map(|m| (mine, m.step))
        })
        .collect();
    out.sort_by_key(|(r, _)| *r);
    out
}

/// The rings of the original of `original` (hidden ones left out) that are
/// None in every member of its family.
pub fn cut_nowhere(doc: &Document, original: ObjectId) -> Vec<usize> {
    let Some(members) = members(doc, original) else {
        return Vec::new();
    };
    let Some(first) = members.first() else {
        return Vec::new();
    };
    (0..first.of_original.len())
        .filter(|&r| first.shown[r])
        .filter(|&r| {
            members.iter().all(|m| {
                m.of_original[r].is_none_or(|x| !m.shown[x] || m.styles[x] == LineStyle::None)
            })
        })
        .collect()
}

/// Refused: lines of a group were named.
pub const MOVE_GROUP: &str =
    "Lines move one object at a time. Go inside one object and pick its lines.";
/// Refused: no lines were named.
pub const MOVE_NO_LINES: &str = "Pick lines inside the object first.";
/// Refused: the lines would move into their own step.
pub const MOVE_SAME_STEP: &str = "These lines are in this step already. Pick another step.";
/// Refused: every line named is None or hidden here.
pub const MOVE_NOTHING: &str = "These lines are not cut in this step, so there is nothing to move.";

/// Refused: the linked copies of the object are not all in one step.
pub const MOVE_COPIES_SPLIT: &str = "Linked copies of this object sit in other steps. Move lines works when they are all in one step.";
/// Refused: a moved line would be cut in no step for a linked copy.
pub const MOVE_NOT_PLACED: &str =
    "These lines could not be placed in that step for every linked copy, so nothing was moved.";

/// What [`move_to_step`] did.
#[derive(Debug, Clone, PartialEq)]
pub struct Moved {
    /// The member of the family in the target step that cuts the lines.
    pub member: ObjectId,
    /// The member in the target step of every linked copy whose lines
    /// moved, `member` among them, in the order of the copies.
    pub members: Vec<ObjectId>,
    /// True when `member` is a projection made for them.
    pub created: bool,
    /// The projections removed because no line of theirs is cut any more.
    pub removed: Vec<ObjectId>,
}

/// Sets the style of base ring `ring` of `id` to `style`, against the
/// object's own style, and gives its linked copies the same styles.
fn set_ring(doc: &mut Document, id: ObjectId, ring: usize, style: LineStyle) {
    let Some(o) = doc.get_mut(id) else { return };
    let index = index_now(o);
    let at = crate::commands::line_styles::ring_id(o, &index, ring);
    let object = o.line_style.clone();
    o.line_styles.set(at, Some(style), &object);
    doc.spread_shared(id);
}

/// True when every shown base ring of `o` is None.
fn cuts_nothing(o: &Object) -> bool {
    let index = index_now(o);
    let at = written_at(o, &index);
    styles_of(o, &index)
        .iter()
        .zip(&at)
        .all(|(style, at)| at.is_none() || *style == LineStyle::None)
}

/// Moves the base rings `rings` of object `id` into step `target`: each
/// takes its style here onto the member of its family in `target` (a new
/// projection of the original, cutting nothing else, when there is none)
/// and becomes None here. Linked copies share their styles, so the lines
/// move for every linked copy of the original alike, each in its own
/// family. A ring that is None or hidden here is passed by. A projection
/// left with no line to cut is removed, unless it is a member of a
/// projected group, which would only make it again. Refused when the
/// linked copies are not all in one step, and when a moved line would be
/// cut in no step for some copy. On any error `doc` is left as it was.
pub fn move_to_step(
    doc: &mut Document,
    id: ObjectId,
    rings: &[usize],
    target: StepId,
) -> Result<Moved, CommandError> {
    let mut work = doc.clone();
    let moved = move_in(&mut work, id, rings, target)?;
    *doc = work;
    Ok(moved)
}

/// [`move_to_step`] on `doc`, which an error may leave half changed.
fn move_in(
    doc: &mut Document,
    id: ObjectId,
    rings: &[usize],
    target: StepId,
) -> Result<Moved, CommandError> {
    if doc.group_node(id).is_some() {
        return Err(CommandError::Refused(MOVE_GROUP.into()));
    }
    if rings.is_empty() {
        return Err(CommandError::Refused(MOVE_NO_LINES.into()));
    }
    let o = doc
        .get(id)
        .ok_or_else(|| CommandError::NotFound(format!("no object with id {}", id.0)))?;
    if o.step == target {
        return Err(CommandError::Refused(MOVE_SAME_STEP.into()));
    }
    let here = o.step;
    let nothing = || CommandError::Refused(MOVE_NOTHING.into());
    let family = members(doc, id).ok_or_else(nothing)?;
    let me = family.iter().find(|m| m.id == id).ok_or_else(nothing)?;
    // The picked lines, as rings of the original.
    let mut lines: Vec<usize> = rings
        .iter()
        .copied()
        .filter(|&r| me.shown.get(r) == Some(&true) && me.styles[r] != LineStyle::None)
        .filter_map(|r| me.of_original.iter().position(|x| *x == Some(r)))
        .collect();
    lines.sort_unstable();
    lines.dedup();
    if lines.is_empty() {
        return Err(nothing());
    }
    let original = family[0].id;
    // Linked copies share their styles but not their step.
    let step_of = |c: ObjectId| doc.get(c).map(|o| o.step);
    if doc
        .members(original)
        .iter()
        .any(|&c| step_of(c) != step_of(original))
    {
        return Err(CommandError::Refused(MOVE_COPIES_SPLIT.into()));
    }
    // Every linked copy of the original, with its member here.
    let copies: Vec<(ObjectId, ObjectId)> = doc
        .members(original)
        .into_iter()
        .filter_map(|c| {
            let mine = if c == original {
                id
            } else {
                members(doc, c)?.into_iter().find(|m| m.step == here)?.id
            };
            Some((c, mine))
        })
        .collect();
    // The member of each in `target`, made where there is none.
    let mut created = Vec::new();
    let mut targets = Vec::with_capacity(copies.len());
    for &(c, _) in &copies {
        let found = members(doc, c).and_then(|f| f.into_iter().find(|m| m.step == target));
        let member = match found {
            Some(m) => m.id,
            None => {
                let made = crate::projection::add(doc, c, target, None).ok_or_else(nothing)?;
                if let Some(p) = doc.get_mut(made) {
                    p.line_style = LineStyle::None;
                    p.line_styles = LineStyles::default();
                }
                created.push(made);
                made
            }
        };
        targets.push(member);
    }
    // Each line: its ring there, its ring here and its style here, all
    // read before any change.
    let mut writes: Vec<(ObjectId, usize, LineStyle)> = Vec::new();
    let mut used: Vec<ObjectId> = Vec::new();
    for (&(c, mine), &member) in copies.iter().zip(&targets) {
        let Some(f) = members(doc, c) else { continue };
        let (Some(src), Some(dst)) = (
            f.iter().find(|m| m.id == mine),
            f.iter().find(|m| m.id == member),
        ) else {
            continue;
        };
        for &line in &lines {
            let (Some(r), Some(to)) = (src.of_original[line], dst.of_original[line]) else {
                continue;
            };
            if !src.shown[r] || src.styles[r] == LineStyle::None {
                continue;
            }
            writes.push((member, to, src.styles[r].clone()));
            writes.push((mine, r, LineStyle::None));
            if !used.contains(&member) {
                used.push(member);
            }
        }
    }
    let member = copies
        .iter()
        .zip(&targets)
        .find(|((_, mine), _)| *mine == id)
        .map(|(_, m)| *m)
        .ok_or_else(nothing)?;
    if !used.contains(&member) {
        return Err(nothing());
    }
    for (m, ring, style) in writes {
        set_ring(doc, m, ring, style);
    }
    // The None reaches every linked copy: each must cut the lines in some
    // step, or nothing moves.
    for c in doc.members(original) {
        let nowhere = cut_nowhere(doc, c);
        if lines.iter().any(|l| nowhere.contains(l)) {
            return Err(CommandError::Refused(MOVE_NOT_PLACED.into()));
        }
    }
    let mut removed = Vec::new();
    for &(_, mine) in &copies {
        if let Some(o) = doc.get(mine)
            && o.projection.is_some()
            && o.parent
                .and_then(|g| doc.group_node(g))
                .is_none_or(|g| g.projection.is_none())
            && cuts_nothing(o)
        {
            doc.remove(mine);
            removed.push(mine);
        }
    }
    Ok(Moved {
        member,
        members: targets.into_iter().filter(|t| used.contains(t)).collect(),
        created: created.contains(&member),
        removed,
    })
}

/// Gives every linked copy this command made (its id is not in `before`)
/// a projection in each step where a linked copy that was there before
/// has one, with that projection's styles: linked copies share their
/// styles, so a line moved to another step would else be None in the new
/// copy and cut in no step. The copies share their geometry, so the
/// rings map by index. A projection inside a projected group is left to
/// the follow pass, and a step where the new copy has a member already is
/// passed by. Objects that were there before are never touched, so a
/// projection the person deleted is not made again. True when it made
/// any; the caller lets them follow their originals.
pub fn project_new_copies(doc: &mut Document, before: &Document) -> bool {
    let new: Vec<ObjectId> = doc
        .objects
        .iter()
        .filter(|o| o.link_group.is_some() && o.projection.is_none())
        .filter(|o| before.get(o.id).is_none())
        .map(|o| o.id)
        .collect();
    let mut made_any = false;
    for n in new {
        let Some(sibling) = doc
            .members(n)
            .into_iter()
            .find(|&m| m != n && before.get(m).is_some() && family(doc, m).len() > 1)
        else {
            continue;
        };
        let Some(theirs) = members(doc, sibling) else {
            continue;
        };
        let Some(step) = doc.get(n).map(|o| o.step) else {
            continue;
        };
        for p in theirs.iter().skip(1) {
            let Some(po) = doc.get(p.id) else { continue };
            let in_projected_group = po
                .parent
                .and_then(|g| doc.group_node(g))
                .is_some_and(|g| g.projection.is_some());
            if in_projected_group || p.step == step {
                continue;
            }
            if members(doc, n).is_some_and(|f| f.iter().any(|m| m.step == p.step)) {
                continue;
            }
            let object = po.line_style.clone();
            let Some(made) = crate::projection::add(doc, n, p.step, None) else {
                continue;
            };
            if let Some(o) = doc.get_mut(made) {
                o.line_style = object.clone();
                o.line_styles = LineStyles::default();
            }
            made_any = true;
            let Some(mine) = members(doc, n).and_then(|f| f.into_iter().find(|m| m.id == made))
            else {
                continue;
            };
            for (k, r) in p.of_original.iter().enumerate() {
                let (Some(r), Some(to)) = (*r, mine.of_original.get(k).copied().flatten()) else {
                    continue;
                };
                if p.styles[r] != object {
                    set_ring(doc, made, to, p.styles[r].clone());
                }
            }
        }
    }
    made_any
}

/// Gives the lines that projection `proj` cuts back to its original
/// `original`, for a projection that lands in its original's step (the
/// step it was in was removed, or the original moved there): a member
/// made by Move lines (object style None) would else become a plain
/// object that cuts its lines over the original and leaves the
/// original's lines None. Each line `proj` cuts takes its style there in
/// the original, where the original has it None. True when that was
/// done; the caller then removes `proj`. False, and nothing changes, when
/// `proj` is no such member, is not up to date with its original, or
/// cuts a line the original cuts in another style or hides.
pub(crate) fn fold_back(doc: &mut Document, proj: ObjectId, original: ObjectId) -> bool {
    if doc
        .get(proj)
        .is_none_or(|p| p.line_style != LineStyle::None)
    {
        return false;
    }
    let Some(family) = members(doc, original) else {
        return false;
    };
    let (Some(first), Some(member)) = (family.first(), family.iter().find(|m| m.id == proj)) else {
        return false;
    };
    if first.id != original {
        return false;
    }
    let mut writes: Vec<(usize, LineStyle)> = Vec::new();
    for (k, mine) in member.of_original.iter().enumerate() {
        let Some(r) = *mine else { continue };
        if !member.shown[r] || member.styles[r] == LineStyle::None {
            continue;
        }
        if !first.shown[k] {
            return false;
        }
        let here = &first.styles[k];
        if *here == LineStyle::None {
            writes.push((k, member.styles[r].clone()));
        } else if *here != member.styles[r] {
            return false;
        }
    }
    // A member not up to date with its original knows no line.
    if writes.is_empty() && member.of_original.iter().all(Option::is_none) {
        return false;
    }
    for (k, style) in writes {
        set_ring(doc, original, k, style);
    }
    true
}

/// Adds `resets` to the reply `reply` under [`LINE_RESET_KEY`], as
/// [`crate::shapes::rebuild::add_to_reply`] does under its own key.
pub fn add_to_reply(reply: &mut serde_json::Value, resets: &[(ObjectId, Reset)]) {
    crate::shapes::rebuild::add_under(reply, LINE_RESET_KEY, resets);
}
