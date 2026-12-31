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

use std::collections::HashMap;
use std::sync::{Arc, Mutex, Weak};

use flatcraft_core::document::{CutMode, Document, Object, ObjectId, StepId};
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

/// How the lines of an object are cut, as far as it decides what stays of it:
/// what its material colour covers.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CutAs {
    pub mode: CutMode,
    /// The lines that are not cut through (a fold, a dashed line, a line that
    /// is not cut), each as its path and subpath in the object's geometry.
    pub uncut: Vec<(usize, usize)>,
}

impl CutAs {
    pub fn of(mode: CutMode, styles: Option<&RingStyles>) -> Self {
        let paths = styles
            .into_iter()
            .flat_map(|s| s.per_path.iter().enumerate());
        let uncut = paths
            .flat_map(|(p, subs)| {
                subs.iter()
                    .enumerate()
                    .map(move |(s, (_, style))| (p, s, style))
            })
            .filter(|(.., style)| !style.is_cut())
            .map(|(p, s, _)| (p, s))
            .collect();
        Self { mode, uncut }
    }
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

/// True when `o`'s exceptions count: a text and handwriting have a
/// whole-object style only.
fn has_own(o: &Object) -> bool {
    o.text.is_none() && o.handwriting.is_none() && !o.line_styles.is_empty()
}

/// True when some line of `o` is not cut solid: the job then draws such a line
/// whole, slivers too, so the boxes and outlines count all of it.
pub fn has_any(o: &Object) -> bool {
    !o.line_style.is_cut() || has_own(o)
}

/// What the boxes and outlines read of `o`, with its styles: a cheap copy to
/// place elsewhere.
pub(crate) fn shape_of(o: &Object) -> Object {
    let mut shape = Object::shape_only(o.geometry.clone(), o.local_bounds, o.transform, o.cut);
    shape.frame = o.frame;
    shape.line_style = o.line_style.clone();
    if has_own(o) {
        shape.line_styles = o.line_styles.clone();
    }
    shape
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
/// no exceptions. Read from [`facts`], so an object that did not change
/// is never read again.
pub fn resolve(o: &Object) -> Option<Arc<RingStyles>> {
    if o.line_style.is_cut() && !has_own(o) {
        return None;
    }
    facts(o).resolved.clone()
}

/// What the line styles read of one object, worked out once per state of
/// the object ([`facts`]).
#[derive(Debug)]
struct Facts {
    /// Per base ring: its path and subpath in the base.
    rings: Vec<(usize, usize)>,
    /// Per base ring: where it is written, its path and subpath in
    /// `o.geometry`; `None` for a hidden ring.
    at: Vec<Option<(usize, usize)>>,
    /// Per base ring: its style.
    styles: Vec<LineStyle>,
    /// What [`resolve`] gives: `None` when it is all Cut with no
    /// exceptions.
    resolved: Option<Arc<RingStyles>>,
}

/// The last build's index and ring map, by address.
type BuiltKey = (Weak<ShapeIndex>, Weak<Vec<Vec<usize>>>);

/// The facts kept, by the address of the geometry they were read from.
type FactsCache = HashMap<usize, Vec<(FactsKey, Arc<Facts>)>>;

/// What [`Facts`] depend on. The `Weak`s keep the addresses of the
/// geometry and of the last build's index and ring map from being reused
/// while an entry names them, without keeping their contents alive.
struct FactsKey {
    geometry: Weak<Vec<CutPath>>,
    /// The last build's index and ring map while the geometry is what it
    /// wrote.
    built: Option<BuiltKey>,
    own: bool,
    style: LineStyle,
    list: Vec<LineException>,
}

impl FactsKey {
    fn of(o: &Object) -> Self {
        let built = o
            .shapes
            .as_ref()
            .and_then(|s| s.basis.0.as_ref())
            .filter(|b| Arc::ptr_eq(&b.written, &o.geometry))
            .map(|b| (Arc::downgrade(&b.index), Arc::downgrade(&b.ring_map)));
        Self {
            geometry: Arc::downgrade(&o.geometry),
            built,
            own: has_own(o),
            style: o.line_style.clone(),
            list: o.line_styles.list.clone(),
        }
    }

    /// True when `o` is in the state this key was made of.
    fn fits(&self, o: &Object) -> bool {
        let built = o
            .shapes
            .as_ref()
            .and_then(|s| s.basis.0.as_ref())
            .filter(|b| Arc::ptr_eq(&b.written, &o.geometry));
        let same_built = match (&self.built, built) {
            (None, None) => true,
            (Some((index, map)), Some(b)) => {
                std::ptr::eq(index.as_ptr(), Arc::as_ptr(&b.index))
                    && std::ptr::eq(map.as_ptr(), Arc::as_ptr(&b.ring_map))
            }
            _ => false,
        };
        std::ptr::eq(self.geometry.as_ptr(), Arc::as_ptr(&o.geometry))
            && same_built
            && self.own == has_own(o)
            && self.style == o.line_style
            && self.list == o.line_styles.list
    }
}

/// How many geometries [`FACTS`] keeps facts of before it starts afresh.
const FACTS_LEN: usize = 4096;

/// How many states of one geometry (its styles, exceptions and builds)
/// [`FACTS`] keeps, the oldest going first.
const FACTS_PER_GEOMETRY: usize = 8;

/// The facts of the objects read lately, by the address of their
/// geometry. Shared by every session in the process.
static FACTS: Mutex<Option<FactsCache>> = Mutex::new(None);

#[cfg(feature = "build-counters")]
thread_local! {
    static FACTS_READ: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    static FAMILY_PASSES: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// How many objects' line style facts were worked out on this thread (not
/// taken from the cache). Test instrumentation: only with the
/// `build-counters` feature.
#[cfg(feature = "build-counters")]
pub fn facts_read_here() -> u64 {
    FACTS_READ.with(std::cell::Cell::get)
}

/// How many times a family's members were read on this thread. Test
/// instrumentation: only with the `build-counters` feature.
#[cfg(feature = "build-counters")]
pub fn family_passes_here() -> u64 {
    FAMILY_PASSES.with(std::cell::Cell::get)
}

/// The facts of `o`: from the cache while it is in the same state (the
/// same geometry, last build, styles and exceptions), else worked out and
/// kept. The lock is not held while working them out.
fn facts(o: &Object) -> Arc<Facts> {
    let key = Arc::as_ptr(&o.geometry) as usize;
    {
        let cache = FACTS.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(found) = cache
            .as_ref()
            .and_then(|c| c.get(&key))
            .and_then(|list| list.iter().find(|(k, _)| k.fits(o)))
        {
            return found.1.clone();
        }
    }
    let made = Arc::new(work_out(o));
    #[cfg(feature = "build-counters")]
    FACTS_READ.with(|n| n.set(n.get() + 1));
    let mut cache = FACTS.lock().unwrap_or_else(|e| e.into_inner());
    let map = cache.get_or_insert_with(HashMap::new);
    if map.len() >= FACTS_LEN {
        map.clear();
    }
    let list = map.entry(key).or_default();
    // Another thread may have worked them out meanwhile.
    if let Some((_, found)) = list.iter().find(|(k, _)| k.fits(o)) {
        return found.clone();
    }
    if list.len() >= FACTS_PER_GEOMETRY {
        list.remove(0);
    }
    list.push((FactsKey::of(o), made.clone()));
    made
}

/// What the `lines_cut_nowhere` issues read of one object
/// ([`nowhere_memo`]).
struct NowhereKey {
    id: ObjectId,
    projection: Option<ObjectId>,
    link: Option<flatcraft_core::document::GroupId>,
    name: String,
    /// Bridge, text, handwriting, linked outline, test pattern.
    kinds: [bool; 5],
    /// Its base, which a projection is compared with its original by.
    base: Weak<Vec<CutPath>>,
    facts: FactsKey,
}

impl NowhereKey {
    fn kinds(o: &Object) -> [bool; 5] {
        [
            o.bridge.is_some(),
            o.text.is_some(),
            o.handwriting.is_some(),
            o.offset.is_some(),
            o.test_pattern.is_some(),
        ]
    }

    fn of(o: &Object) -> Self {
        Self {
            id: o.id,
            projection: o.projection.map(|p| p.source),
            link: o.link_group,
            name: o.name.clone(),
            kinds: Self::kinds(o),
            base: Arc::downgrade(&base_now(o)),
            facts: FactsKey::of(o),
        }
    }

    fn fits(&self, o: &Object) -> bool {
        self.id == o.id
            && self.projection == o.projection.map(|p| p.source)
            && self.link == o.link_group
            && self.name == o.name
            && self.kinds == Self::kinds(o)
            && std::ptr::eq(self.base.as_ptr(), Arc::as_ptr(&base_now(o)))
            && self.facts.fits(o)
    }
}

/// How many documents' issues [`NOWHERE`] keeps.
const NOWHERE_LEN: usize = 16;

/// The last `lines_cut_nowhere` issues worked out, the newest first, with
/// what they were read from.
type NowhereCache = Vec<(Vec<NowhereKey>, Vec<crate::report::NowhereIssue>)>;
static NOWHERE: Mutex<NowhereCache> = Mutex::new(Vec::new());

/// The `lines_cut_nowhere` issues of `doc` as `find` works them out:
/// taken from the cache while every object is in the state they were read
/// from (the same objects in the same order, with the same names, kinds,
/// links, projections, geometry, styles and exceptions), so a document
/// that did not change is not read again.
pub(crate) fn nowhere_memo(
    doc: &Document,
    find: fn(&Document) -> Vec<crate::report::NowhereIssue>,
) -> Vec<crate::report::NowhereIssue> {
    let fits = |keys: &[NowhereKey]| {
        keys.len() == doc.objects.len() && keys.iter().zip(&doc.objects).all(|(k, o)| k.fits(o))
    };
    {
        let mut cache = NOWHERE.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(k) = cache.iter().position(|(keys, _)| fits(keys)) {
            let hit = cache.remove(k);
            let found = hit.1.clone();
            cache.insert(0, hit);
            return found;
        }
    }
    let found = find(doc);
    let keys = doc.objects.iter().map(NowhereKey::of).collect();
    let mut cache = NOWHERE.lock().unwrap_or_else(|e| e.into_inner());
    cache.insert(0, (keys, found.clone()));
    cache.truncate(NOWHERE_LEN);
    found
}

/// [`Facts`] of `o`, worked out.
fn work_out(o: &Object) -> Facts {
    let index = index_now(o);
    let styles = styles_of(o, &index);
    let written = written_rings(o, &index);
    let mut at = vec![None; index.rings.len()];
    for (p, subs) in written.iter().enumerate() {
        for (sub, &r) in subs.iter().enumerate() {
            if let Some(slot) = at.get_mut(r) {
                *slot = Some((p, sub));
            }
        }
    }
    let resolved = (!(o.line_style.is_cut() && !has_own(o))).then(|| {
        let per_path = written
            .iter()
            .map(|subs| {
                subs.iter()
                    .map(|&r| {
                        let style = styles.get(r).unwrap_or(&o.line_style).clone();
                        (r, style)
                    })
                    .collect()
            })
            .collect();
        Arc::new(RingStyles {
            object: o.line_style.clone(),
            per_path,
        })
    });
    Facts {
        rings: index.rings.iter().map(|r| (r.path, r.sub)).collect(),
        at,
        styles,
        resolved,
    }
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
    Families::of(doc).family(id)
}

/// The families of a document, read once: where each object is, its
/// original, and the projections of each original in document order. A
/// pass over many objects reads them with one of these instead of a
/// search of the document per object.
pub struct Families {
    /// Each object's place in the document.
    at: HashMap<ObjectId, usize>,
    /// Per original that has any, its projections in document order.
    projections: HashMap<ObjectId, Vec<ObjectId>>,
    /// Per projection, its original; `None` when its chain is broken.
    originals: HashMap<ObjectId, Option<ObjectId>>,
}

impl Families {
    pub fn of(doc: &Document) -> Self {
        let at: HashMap<ObjectId, usize> = doc
            .objects
            .iter()
            .enumerate()
            .map(|(i, o)| (o.id, i))
            .collect();
        let mut originals = HashMap::new();
        let mut projections: HashMap<ObjectId, Vec<ObjectId>> = HashMap::new();
        for o in doc.objects.iter().filter(|o| o.projection.is_some()) {
            // As `projection::original`: a chain through objects that are
            // there, at most as long as the document.
            let mut now = o;
            let mut original = None;
            for _ in 0..=doc.objects.len() {
                match now.projection {
                    Some(p) => match at.get(&p.source) {
                        Some(&i) => now = &doc.objects[i],
                        None => break,
                    },
                    None => {
                        original = Some(now.id);
                        break;
                    }
                }
            }
            originals.insert(o.id, original);
            if let Some(original) = original
                && original != o.id
            {
                projections.entry(original).or_default().push(o.id);
            }
        }
        Self {
            at,
            projections,
            originals,
        }
    }

    /// The object `id` of `doc` (the document these were read from).
    pub fn get<'a>(&self, doc: &'a Document, id: ObjectId) -> Option<&'a Object> {
        doc.objects.get(*self.at.get(&id)?)
    }

    /// The original of `id`: itself when it is no projection. `None` when
    /// it is not there or its chain is broken.
    pub fn original(&self, id: ObjectId) -> Option<ObjectId> {
        if !self.at.contains_key(&id) {
            return None;
        }
        match self.originals.get(&id) {
            Some(original) => *original,
            None => Some(id),
        }
    }

    /// As [`family`].
    pub fn family(&self, id: ObjectId) -> Vec<ObjectId> {
        let Some(original) = self.original(id) else {
            return if self.at.contains_key(&id) {
                vec![id]
            } else {
                Vec::new()
            };
        };
        let mut out = vec![original];
        if let Some(p) = self.projections.get(&original) {
            out.extend(p.iter().copied());
        }
        out
    }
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
    members_in(doc, &Families::of(doc), id)
}

/// [`members`] with the families `fam` of `doc` read already.
fn members_in(doc: &Document, fam: &Families, id: ObjectId) -> Option<Vec<Member>> {
    #[cfg(feature = "build-counters")]
    FAMILY_PASSES.with(|n| n.set(n.get() + 1));
    let ids = fam.family(id);
    let original = fam.get(doc, *ids.first()?)?;
    let o_facts = facts(original);
    let mut out = Vec::with_capacity(ids.len());
    for m in ids {
        let Some(o) = fam.get(doc, m) else { continue };
        let f = if m == original.id {
            o_facts.clone()
        } else {
            facts(o)
        };
        let shown = f.at.iter().map(Option::is_some).collect();
        let of_original = if m == original.id {
            (0..f.rings.len()).map(Some).collect()
        } else if Arc::ptr_eq(&base_now(o), &original.geometry) {
            let place: HashMap<(usize, usize), usize> = f
                .rings
                .iter()
                .enumerate()
                .map(|(r, &ps)| (ps, r))
                .rev()
                .collect();
            o_facts
                .at
                .iter()
                .map(|w| place.get(&(*w)?).copied())
                .collect()
        } else {
            // Not up to date with its original: no line is known there.
            vec![None; o_facts.rings.len()]
        };
        out.push(Member {
            id: m,
            step: o.step,
            of_original,
            styles: f.styles.clone(),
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
    cut_elsewhere_in(doc, &Families::of(doc), id)
}

/// [`cut_elsewhere`] with the families `fam` of `doc` read already.
pub fn cut_elsewhere_in(doc: &Document, fam: &Families, id: ObjectId) -> Vec<(usize, StepId)> {
    let Some(members) = members_in(doc, fam, id) else {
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

/// [`cut_elsewhere`] of every object of `doc` that has any, read with one
/// pass over the families: only an object with a None line in a family of
/// more than one member can have a line cut in another step.
pub fn cut_elsewhere_all(doc: &Document) -> HashMap<ObjectId, Vec<(usize, StepId)>> {
    let fam = Families::of(doc);
    doc.objects
        .iter()
        .filter(|o| {
            o.line_style == LineStyle::None
                || (has_own(o)
                    && o.line_styles
                        .list
                        .iter()
                        .any(|e| e.style == LineStyle::None))
        })
        .filter(|o| fam.family(o.id).len() > 1)
        .filter_map(|o| {
            let found = cut_elsewhere_in(doc, &fam, o.id);
            (!found.is_empty()).then_some((o.id, found))
        })
        .collect()
}

/// The rings of the original of `original` (hidden ones left out) that are
/// None in every member of its family.
pub fn cut_nowhere(doc: &Document, original: ObjectId) -> Vec<usize> {
    cut_nowhere_in(doc, &Families::of(doc), original)
}

/// [`cut_nowhere`] with the families `fam` of `doc` read already.
pub fn cut_nowhere_in(doc: &Document, fam: &Families, original: ObjectId) -> Vec<usize> {
    let Some(members) = members_in(doc, fam, original) else {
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
