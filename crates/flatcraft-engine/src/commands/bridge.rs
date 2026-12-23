//! Bridge commands: draw a bridge across a cut, and change its width or
//! its points. A bridge cuts nothing of its own: it keeps the waste it
//! crosses between kept parts (see [`crate::bridge`]).

use std::sync::Arc;

use flatcraft_core::bridge::{Bridge, DEFAULT_WIDTH_MM, WIDTH_MM};
use flatcraft_core::document::{Document, Object, ObjectId};
use kurbo::Point;
use serde::Deserialize;
use serde_json::{Map, Value, json};

use super::{command, ids_json, knife_of, resolve_ids};
use crate::bridge::auto::{self, Direction};
use crate::bridge::span::Status;
use crate::bridge::{follow, object as bridge_object};
use crate::cutgeom::{CutGeometry, Knife};
use crate::job::JobInput;
use crate::session::{CommandError, Origin, Session};

/// Why a bridge has no cut options, keep mode, shapes, outline or paths.
pub const NO_CUT: &str =
    "A bridge has no cut of its own. It changes the cuts of the shapes under it.";
/// Why a bridge is never reloaded, relinked or traced again.
pub const NO_FILE: &str = "A bridge has no file of its own.";
/// Why a bridge and an object that is not one are never linked.
pub const NO_LINK: &str = "A bridge can only be linked to another bridge.";
/// Why a scale that moves no point of a straight bridge is refused.
pub const NO_HEIGHT: &str = "A straight bridge has no height of its own. Change its width instead.";
/// Why `object.set_bridge` refuses objects that are no bridges.
pub const NOT_A_BRIDGE: &str = "Only bridges have a bridge width. Select a bridge.";
/// Why a bridge is never drawn on a copy of an Auto-copy group.
pub const ON_A_COPY: &str = "Draw the bridge on the first one. Every copy gets it.";
/// Why `object.set_bridge` refuses points for several bridges.
pub const POINTS_FOR_ONE: &str = "Points can be set for one bridge at a time.";

fn two() -> f64 {
    DEFAULT_WIDTH_MM
}

/// Refuses with `why` when one of `ids` is a bridge.
pub(crate) fn refuse_bridges(
    doc: &Document,
    ids: &[ObjectId],
    why: &str,
) -> Result<(), CommandError> {
    if ids
        .iter()
        .any(|id| doc.get(*id).is_some_and(|o| o.bridge.is_some()))
    {
        return Err(CommandError::Refused(why.into()));
    }
    Ok(())
}

/// The objects of `ids` that are not bridges: a command that changes
/// what an object cuts passes bridges by. Refused with `why` when every
/// one of them is a bridge.
pub(crate) fn without_bridges(
    doc: &Document,
    ids: &[ObjectId],
    why: &str,
) -> Result<Vec<ObjectId>, CommandError> {
    let rest: Vec<ObjectId> = ids
        .iter()
        .copied()
        .filter(|id| doc.get(*id).is_none_or(|o| o.bridge.is_none()))
        .collect();
    if rest.is_empty() && !ids.is_empty() {
        return Err(CommandError::Refused(why.into()));
    }
    Ok(rest)
}

/// The placed box of the bridge `o` (its band) and the box of its placed
/// points, mat mm; `None` for an object that is not a bridge.
pub(crate) fn placed_boxes(o: &Object) -> Option<(kurbo::Rect, kurbo::Rect)> {
    let points = bridge_object::placed_points(o);
    let w = o.bridge.as_ref()?.width_mm;
    let band = crate::bridge::span::band_box(&points, w)?;
    let pts = points
        .iter()
        .map(|p| kurbo::Rect::from_points((p[0], p[1]), (p[0], p[1])))
        .reduce(|a, b| a.union(b))?;
    Some((band, pts))
}

/// The factors across and down (on the mat) that give the placed box of
/// the bridge `o` the `width` and `height` asked: the box is the points'
/// box plus a margin the band adds around them, which does not scale. An
/// axis whose points have no extent cannot change; it gives 1, or the
/// other axis's factor with `keep_aspect`. Refused when a size asked is
/// not more than the margin.
pub(crate) fn size_factors(
    o: &Object,
    width: Option<f64>,
    height: Option<f64>,
    keep_aspect: bool,
) -> Result<(f64, f64), CommandError> {
    let Some((band, pts)) = placed_boxes(o) else {
        return Ok((1.0, 1.0));
    };
    let ratio = |target: Option<f64>, have: f64, pts: f64, what: &str| match target {
        None => Ok(None),
        Some(_) if pts <= 1e-12 => Ok(None),
        Some(t) => {
            let margin = have - pts;
            if t - margin <= 1e-9 {
                Err(CommandError::InvalidParams(format!(
                    "the {what} must be more than {margin:.2} mm: the bridge's own width takes that much"
                )))
            } else {
                Ok(Some((t - margin) / pts))
            }
        }
    };
    let rw = ratio(width, band.width(), pts.width(), "width")?;
    let rh = ratio(height, band.height(), pts.height(), "height")?;
    Ok(if keep_aspect {
        let f = match (rw, rh) {
            (Some(a), Some(b)) => a.min(b),
            (Some(a), None) | (None, Some(a)) => a,
            (None, None) => 1.0,
        };
        (f, f)
    } else {
        (rw.unwrap_or(1.0), rh.unwrap_or(1.0))
    })
}

/// True if scaling the points of the bridge `o` by `fx` across and `fy`
/// down (its local axes, about their box centre) moves one of them.
pub(crate) fn scale_moves(o: &Object, fx: f64, fy: f64) -> bool {
    let Some(b) = &o.bridge else {
        return false;
    };
    let (mut lo, mut hi) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
    for p in &b.points_mm {
        for k in 0..2 {
            lo[k] = lo[k].min(p[k]);
            hi[k] = hi[k].max(p[k]);
        }
    }
    // A point moves along an axis by its distance from the centre times
    // the factor less 1: the farthest point is half the extent away.
    let moved = |k: usize, f: f64| (hi[k] - lo[k]) / 2.0 * (f - 1.0).abs() > 1e-9;
    moved(0, fx) || moved(1, fy)
}

/// The key of a bridge status in `document.state`.
pub(crate) fn status_key(status: Status) -> &'static str {
    match status {
        Status::Holds(_) => "holds",
        Status::NoWaste => "no_waste",
        Status::Both => "both",
        Status::VisibleOutline => "visible_outline",
        Status::TestPattern => "test_pattern",
    }
}

/// The cut geometry of `doc` with its bridges applied, cut with `knife`
/// (see [`super::knife_for`]: it needs no usable plotter or material).
/// `seed` is an earlier build whose unchanged objects are taken over.
pub(crate) fn bridged_cut(
    doc: &Document,
    knife: Knife,
    seed: Option<Arc<CutGeometry>>,
) -> Arc<CutGeometry> {
    let objects = JobInput::objects_of(doc);
    crate::cutgeom::objects_cut_geometry(
        &objects,
        knife.tolerance_mm,
        knife.min_width_mm,
        seed.as_ref(),
    )
}

/// The objects of `hosts` in the step of the bridge `id`: a bridge only
/// holds objects of its own step.
pub(crate) fn own_step(doc: &Document, id: ObjectId, mut hosts: Vec<ObjectId>) -> Vec<ObjectId> {
    let step = doc.get(id).map(|o| o.step);
    hosts.retain(|h| doc.get(*h).map(|o| o.step) == step);
    hosts
}

/// The objects the bridge `id` of `doc` holds as it is now: the hosts of
/// its used spans (see [`crate::bridge::span::hosts`]).
pub fn bridge_hosts(
    doc: &Document,
    knife: Knife,
    seed: Option<Arc<CutGeometry>>,
    id: ObjectId,
) -> Vec<ObjectId> {
    let hosts = bridged_cut(doc, knife, seed)
        .bridges
        .as_ref()
        .map_or_else(Vec::new, |l| l.hosts_of(id));
    own_step(doc, id, hosts)
}

/// Puts the new bridge `o` into `doc` in front of everything in its
/// parent: the parent of its first host, the top level without one. A
/// first host that is a member of an Auto-arrange or Auto-copy group on
/// its own is wrapped with the bridge in a new plain group at its place
/// (see [`crate::bridge::units::wrap`]). Returns the bridge's id and that
/// group's.
pub fn place_new_bridge(
    doc: &mut Document,
    mut o: Object,
    hosts: &[ObjectId],
) -> (ObjectId, Option<ObjectId>) {
    let id = o.id;
    let host = hosts.first().copied().filter(|h| doc.get(*h).is_some());
    let parent = host.and_then(|h| doc.get(h)).and_then(|h| h.parent);
    o.parent = parent;
    let at = match parent {
        Some(g) => {
            let leaves = doc.tree().leaves_of(g);
            doc.objects
                .iter()
                .rposition(|x| leaves.contains(&x.id))
                .map_or(doc.objects.len(), |k| k + 1)
        }
        None => doc.objects.len(),
    };
    doc.objects.insert(at, o);
    let in_auto = parent
        .and_then(|g| doc.group_node(g))
        .is_some_and(|n| n.auto_arrange.is_some());
    match host {
        Some(h) if in_auto => (id, Some(crate::bridge::units::wrap(doc, h, &[id]))),
        _ => (id, None),
    }
}

/// True when `id` lies in a copy of an Auto-copy group, not in its
/// source.
pub(crate) fn in_a_copy(doc: &Document, tree: &flatcraft_core::nodes::Tree, id: ObjectId) -> bool {
    tree.auto_copy_of(id)
        .and_then(|g| doc.group_node(g))
        .and_then(|n| n.auto_arrange.as_ref())
        .and_then(|a| a.copies)
        .is_some_and(|c| !tree.within(id, c.source))
}

/// Refuses a bridge whose first host lies in a copy of an Auto-copy
/// group, not in its source: the copies take the source's bridges.
fn refuse_on_a_copy(doc: &Document, hosts: &[ObjectId]) -> Result<(), CommandError> {
    match hosts.first() {
        Some(h) if in_a_copy(doc, &doc.tree(), *h) => Err(CommandError::Refused(ON_A_COPY.into())),
        _ => Ok(()),
    }
}

/// [`Document::spread_shared`] of `id` that keeps every linked bridge and
/// basic shape in its place: a bridge's frame is its band, so a new width
/// or new points change it, and a basic shape's frame is its size; each
/// copy keeps its own placement of its local mm.
pub(crate) fn spread(doc: &mut Document, id: ObjectId) {
    let group = doc.get(id).and_then(|o| o.link_group);
    let placed: Vec<(ObjectId, kurbo::Affine)> = doc
        .objects
        .iter()
        .filter(|o| {
            o.id != id
                && (o.bridge.is_some() || o.basic_shape.is_some())
                && group.is_some()
                && o.link_group == group
        })
        .map(|o| (o.id, o.transform.affine(o.local_bounds)))
        .collect();
    doc.spread_shared(id);
    for (m, affine) in placed {
        if let Some(o) = doc.get_mut(m) {
            o.transform.center_mm = affine * o.local_bounds.center();
        }
    }
}

/// Refuses a bridge value out of range, saying what is out of range.
fn checked(points: &[[f64; 2]], width_mm: f64) -> Result<(), CommandError> {
    Bridge::new(points.to_vec(), width_mm)
        .check()
        .map_err(|e| CommandError::InvalidParams(format!("This bridge {e}")))
}

// ---------------------------------------------------------------- object.add_bridge

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AddBridgeParams {
    /// The points of the bridge's line on the mat, [x, y] in mm each: 2 to 32 of them.
    pub points_mm: Vec<[f64; 2]>,
    /// How wide the bridge is, in mm: 0.5 to 20 (default 2).
    #[serde(default = "two")]
    #[schemars(range(min = 0.5, max = 20))]
    pub width_mm: f64,
}

fn run_add(s: &mut Session, p: AddBridgeParams, _: Origin) -> Result<Value, CommandError> {
    checked(&p.points_mm, p.width_mm)?;
    let knife = knife_of(s);
    let seed = s.doc().cached_cut_geometry();
    let doc = &mut s.doc_mut().document;
    let name = bridge_object::free_name(doc);
    let id = doc.take_id();
    let mut new = bridge_object::new_object(id, name, &p.points_mm, p.width_mm);
    new.step = crate::steps::active(doc);
    doc.objects.push(new);
    let cut = bridged_cut(doc, knife, seed);
    let layer = cut.bridges.as_deref();
    let hosts = own_step(doc, id, layer.map_or_else(Vec::new, |l| l.hosts_of(id)));
    let used = layer.map_or(0, |l| l.spans_used(id));
    let mut o = doc.remove(id).expect("added above");
    refuse_on_a_copy(doc, &hosts)?;
    if let Some(b) = o.bridge.as_mut() {
        b.hosts = hosts.clone();
    }
    let (_, wrapped) = place_new_bridge(doc, o, &hosts);
    follow::record(doc, id, Some(knife));
    let st = s.doc_mut();
    st.selection.clear();
    st.selection.insert(id);
    Ok(json!({
        "id": id.0,
        "hosts": ids_json(&hosts),
        "spans_used": used,
        "wrapped": wrapped.map(|w| w.0),
    }))
}

command!(
    ObjectAddBridge,
    id: "object.add_bridge",
    title: "Bridge",
    mutates: true,
    params: AddBridgeParams,
    run: run_add,
    description: "Draws a bridge: a strip across a cut that keeps the waste it crosses between two kept parts, so they stay joined. It holds a part to the sheet, like the middle of an O in a stencil, or joins cut-out letters into one piece. It only acts where it crosses waste, so it does no harm to draw it a little long. A bridge cuts nothing of its own: it changes the cuts of the shapes under it. Parameters: points_mm (the points of its line on the mat, [x, y] in mm each, 2 to 32 of them; the origin is the 0,0 of the grid printed on the mat, x right, y down) and width_mm (0.5 to 20, default 2). The new object is named \"Bridge 1\", \"Bridge 2\" and so on, put in front of everything in the group of the first object it holds (the top level without one) and selected, in one undo step. When that object is a member of an Auto-arrange or Auto-copy group on its own, it and the bridge are wrapped in a new plain group at its place, so they stay together as one member; on the source of an Auto-copy group every copy then gets a linked copy of the bridge. A bridge on a copy of an Auto-copy group (not its source) is refused with \"Draw the bridge on the first one. Every copy gets it.\" It goes into the active step (see steps.list) and holds only objects of that step. Its hosts are the objects it holds now; it is not made automatically, so Auto bridges never replaces it. Refused: fewer than 2 or more than 32 points, a point that is not a number, and a width out of range. Returns {id, hosts: [id] (the objects it holds), spans_used (how many places it holds: the stretches of waste it crosses from kept material to kept material), wrapped (the id of the new plain group, or null)}.",
);

// ---------------------------------------------------------------- object.set_bridge

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetBridgeParams {
    /// The bridges to change; empty means the current selection.
    #[serde(default)]
    pub ids: Vec<u64>,
    /// A new width in mm, 0.5 to 20.
    #[schemars(range(min = 0.5, max = 20))]
    pub width_mm: Option<f64>,
    /// New points of the line on the mat, [x, y] in mm each, 2 to 32 of them: for one bridge only.
    pub points_mm: Option<Vec<[f64; 2]>>,
}

fn run_set(s: &mut Session, p: SetBridgeParams, _: Origin) -> Result<Value, CommandError> {
    if p.width_mm.is_none() && p.points_mm.is_none() {
        return Err(CommandError::InvalidParams(
            "give width_mm or points_mm".into(),
        ));
    }
    let given = resolve_ids(s, &p.ids)?;
    let knife = knife_of(s);
    let seed = s.doc().cached_cut_geometry();
    let doc = &mut s.doc_mut().document;
    let named: Vec<ObjectId> = given
        .iter()
        .copied()
        .filter(|id| doc.get(*id).is_some_and(|o| o.bridge.is_some()))
        .collect();
    if named.is_empty() {
        return Err(CommandError::Refused(NOT_A_BRIDGE.into()));
    }
    if p.points_mm.is_some() && named.len() > 1 {
        return Err(CommandError::Refused(POINTS_FOR_ONE.into()));
    }
    for id in &named {
        let b = doc
            .get(*id)
            .and_then(|o| o.bridge.as_ref())
            .expect("a bridge");
        let width = p.width_mm.unwrap_or(b.width_mm);
        checked(p.points_mm.as_deref().unwrap_or(&b.points_mm), width)?;
    }
    // Every bridge that changes: the named ones and their linked copies.
    let mut changed: Vec<ObjectId> = Vec::new();
    for id in &named {
        let o = doc.get_mut(*id).expect("a bridge");
        let affine = o.transform.affine(o.local_bounds);
        let b = o.bridge.as_mut().expect("a bridge");
        if let Some(w) = p.width_mm {
            b.width_mm = w;
        }
        if let Some(points) = &p.points_mm {
            // Mat mm to the bridge's local mm, with its placement as it is.
            let back = affine.inverse();
            b.points_mm = points
                .iter()
                .map(|q| {
                    let l = back * Point::new(q[0], q[1]);
                    [l.x, l.y]
                })
                .collect();
        }
        bridge_object::build(o);
        o.transform.center_mm = affine * o.local_bounds.center();
        spread(doc, *id);
        for m in doc.members(*id) {
            if !changed.contains(&m) {
                changed.push(m);
            }
        }
    }
    let cut = bridged_cut(doc, knife, seed);
    let mut hosts = Map::new();
    // The bridges of the copies of an Auto-copy group are made again from
    // its source after the command, with new ids: the reply leaves them out.
    let tree = doc.tree();
    let remade: Vec<ObjectId> = changed
        .iter()
        .copied()
        .filter(|id| in_a_copy(doc, &tree, *id))
        .collect();
    for id in &changed {
        let found = own_step(
            doc,
            *id,
            cut.bridges
                .as_ref()
                .map_or_else(Vec::new, |l| l.hosts_of(*id)),
        );
        if let Some(b) = doc.get_mut(*id).and_then(|o| o.bridge.as_mut()) {
            b.auto = false;
            b.hosts = found.clone();
        }
        follow::record(doc, *id, Some(knife));
        if !remade.contains(id) {
            hosts.insert(id.0.to_string(), ids_json(&found));
        }
    }
    Ok(json!({ "ids": ids_json(&named), "hosts": hosts }))
}

command!(
    ObjectSetBridge,
    id: "object.set_bridge",
    title: "Change bridge",
    mutates: true,
    params: SetBridgeParams,
    run: run_set,
    description: "Changes bridges (see object.add_bridge), in one undo step: width_mm (0.5 to 20) for every bridge in ids, and points_mm (the new points of the line on the mat, [x, y] in mm each, 2 to 32 of them) for one bridge. ids: bridges or groups (a group stands for every object in it); an empty list means the current selection; objects among them that are not bridges are passed by. Linked copies (see object.copies) share the points and the width and change too, each in its own place. On the source of an Auto-copy group (see group.auto_copy), the group makes its copies again from the source, with new ids, so every copy gets the change; the reply leaves out the bridges of those copies. The changed bridges count as made by hand from then on (auto false), so Auto bridges never replaces them, and their hosts are found again. Refused: no bridge among the ids (\"Only bridges have a bridge width. Select a bridge.\"), points for more than one bridge (\"Points can be set for one bridge at a time.\"), fewer than 2 or more than 32 points, a point that is not a number, a width out of range, and neither width_mm nor points_mm given. Returns {ids: [the bridges named], hosts: {id: [id]} (the objects each changed bridge holds now, its linked copies included)}.",
);

// ---------------------------------------------------------------- object.auto_bridges

fn two_u() -> u8 {
    2
}

fn yes() -> bool {
    true
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AutoBridgesParams {
    /// The objects (or groups) whose islands to hold. Empty means the current selection, and with nothing selected every visible object.
    #[serde(default)]
    pub ids: Vec<u64>,
    /// How wide each bridge is, in mm: 0.5 to 20 (default 2).
    #[serde(default = "two")]
    #[schemars(range(min = 0.5, max = 20))]
    pub width_mm: f64,
    /// shortest (default): the shortest way across the waste. horizontal: across, through the middle half of each island. vertical: down, through the middle half.
    #[serde(default)]
    pub direction: Direction,
    /// 1 holds each island once. 2 puts the second bridge on the opposite side. Default 2.
    #[serde(default = "two_u")]
    #[schemars(range(min = 1, max = 2))]
    pub per_island: u8,
    /// Separate pieces count as islands too: every piece but the largest is joined to the rest, so cut-out letters become one piece. Default false.
    #[serde(default)]
    pub join_pieces: bool,
    /// Replace the bridges Auto bridges made before on these objects. Bridges drawn or changed by hand always stay. Default true.
    #[serde(default = "yes")]
    pub replace: bool,
    /// Only work out where the bridges would go: nothing changes. Default false.
    #[serde(default)]
    pub dry_run: bool,
}

/// The objects `object.auto_bridges` works on: `ids` (groups stand for
/// their objects), else the selection, else every visible object. Bridges
/// and the objects of the copies of an Auto-copy group are left out: the
/// copies take the bridges of their source.
fn auto_chosen(s: &Session, ids: &[u64]) -> Result<Vec<ObjectId>, CommandError> {
    let st = s.doc();
    let given: Vec<u64> = if ids.is_empty() {
        st.selection.iter().map(|i| i.0).collect()
    } else {
        ids.to_vec()
    };
    auto_chosen_in(&st.document, &given)
}

/// The objects `object.auto_bridges` works on for the objects (or
/// groups) `given`, with nothing given every visible object: bridges and
/// the objects of the copies of an Auto-copy group are left out. The
/// window's preview asks here too, so it holds the same islands as the
/// command.
pub fn auto_chosen_in(doc: &Document, given: &[u64]) -> Result<Vec<ObjectId>, CommandError> {
    // The new bridges go into the active step and hold its objects only.
    let step = crate::steps::active(doc);
    let all: Vec<ObjectId> = if given.is_empty() {
        doc.objects
            .iter()
            .filter(|o| o.visible && o.step == step)
            .map(|o| o.id)
            .collect()
    } else {
        super::expand_ids(doc, given)?
    };
    if all
        .iter()
        .filter_map(|id| doc.get(*id))
        .any(|o| o.step != step)
    {
        return Err(CommandError::Refused(crate::steps::BRIDGE.into()));
    }
    let tree = doc.tree();
    Ok(all
        .into_iter()
        .filter(|id| {
            doc.get(*id).is_some_and(|o| o.bridge.is_none()) && !in_a_copy(doc, &tree, *id)
        })
        .collect())
}

fn run_auto(s: &mut Session, p: AutoBridgesParams, _: Origin) -> Result<Value, CommandError> {
    // The ranges are the schema's (checked by the registry); this guards
    // a caller that builds the params in code.
    if !WIDTH_MM.contains(&p.width_mm) || !(1..=2).contains(&p.per_island) {
        return Err(CommandError::InvalidParams(
            "width_mm must be 0.5 to 20 and per_island 1 or 2".into(),
        ));
    }
    let chosen = auto_chosen(s, &p.ids)?;
    let input = JobInput::of_the_design(s)?;
    let settings = auto::Settings {
        width_mm: p.width_mm,
        direction: p.direction,
        per_island: p.per_island,
        join_pieces: p.join_pieces,
    };
    let plan = auto::plan(&input, &chosen, &settings, p.replace);
    let mut made: Vec<Option<ObjectId>> = vec![None; plan.bridges.len()];
    if !p.dry_run {
        let knife = knife_of(s);
        let seed = s.doc().cached_cut_geometry();
        let doc = &mut s.doc_mut().document;
        for id in &plan.replaced {
            doc.remove(*id);
        }
        let mut ids = Vec::new();
        for b in &plan.bridges {
            let name = bridge_object::free_name(doc);
            let id = doc.take_id();
            let mut o = bridge_object::new_object(id, name, &b.points_mm, p.width_mm);
            o.step = crate::steps::active(doc);
            if let Some(x) = o.bridge.as_mut() {
                x.auto = true;
            }
            doc.objects.push(o);
            ids.push(id);
        }
        if !ids.is_empty() {
            let cut = bridged_cut(doc, knife, seed);
            for (k, id) in ids.into_iter().enumerate() {
                let hosts = own_step(
                    doc,
                    id,
                    cut.bridges
                        .as_ref()
                        .map_or_else(Vec::new, |l| l.hosts_of(id)),
                );
                let mut o = doc.remove(id).expect("added above");
                if let Some(b) = o.bridge.as_mut() {
                    b.hosts = hosts.clone();
                }
                place_new_bridge(doc, o, &hosts);
                follow::record(doc, id, Some(knife));
                made[k] = Some(id);
            }
        }
    }
    let bridges: Vec<Value> = plan
        .bridges
        .iter()
        .zip(&made)
        .map(|(b, id)| {
            json!({
                "id": id.map(|i| i.0),
                "points_mm": b.points_mm,
                "width_mm": p.width_mm,
                "island": b.island,
            })
        })
        .collect();
    let unreached: Vec<Value> = plan
        .unreached
        .iter()
        .map(|u| json!({ "object_id": u.object.0, "at_mm": u.at_mm }))
        .collect();
    Ok(json!({
        "bridges": bridges,
        "islands": plan.islands,
        "unreached": unreached,
        "replaced": ids_json(&plan.replaced),
    }))
}

command!(
    ObjectAutoBridges,
    id: "object.auto_bridges",
    title: "Auto bridges",
    mutates: true,
    params: AutoBridgesParams,
    run: run_auto,
    description: "Adds bridges (see object.add_bridge) that hold every island of the chosen objects, in one undo step. The bridges go into the active step (see steps.list) and work on its objects only: with nothing chosen, on its visible objects; ids or a selection with objects of another step are refused with \"A bridge only holds objects of its own step.\" An island is a part that falls out when it is cut: the middle of an O in a stencil, a piece inside a hole of another piece (a dot inside a ring), and with join_pieces every separate piece but the largest (so cut-out letters become one piece). It finds islands on any material and reads the cut with the bridges already there, so a part held by a bridge is no island. Each bridge is a straight line from the island across the waste to kept material, at most 50 mm long, running 1 mm into the kept material at each end. Islands are joined one by one to what is already held, the largest first, so a ring in a ring is held through its neighbour and everything ends up joined to the sheet (for pieces only, to the largest piece). Parameters: ids (objects or groups; empty means the current selection, and with nothing selected every visible object; bridges and the copies of an Auto-copy group are left out, since the copies take their source's bridges), width_mm (0.5 to 20, default 2), direction (shortest, default: the shortest way across; horizontal or vertical: along x or y through the middle half of each island), per_island (1 or 2, default 2: 1 holds each island once, 2 puts the second bridge on the opposite side, at least 90 degrees away from the first; when there is no place for it the island gets one), join_pieces (default false), replace (default true: the bridges Auto bridges made before that hold any of these objects are deleted in the same step and the cut is read without them; bridges drawn or changed by hand always stay), dry_run (default false: only work out where the bridges go; nothing changes and no undo step is recorded). New bridges count as made by Auto bridges (auto true), are named like object.add_bridge's and go in front in the group of the first object they hold. Running it twice gives the same bridges. Returns {bridges: [{id (null on a dry run), points_mm: [[x, y], [x, y]] (mat mm), width_mm, island (an index into the islands found)}], islands (how many it found), unreached: [{object_id, at_mm: [x, y]}] (islands no bridge reaches: more than 50 mm of waste away, or no straight way across; move them or draw a bridge by hand), replaced: [id]}.",
);
