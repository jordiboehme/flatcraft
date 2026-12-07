//! How a bridge follows the objects it holds when they move.
//!
//! After every command that changes a document, each bridge is compared
//! with its basis: where its hosts and the bridge itself were at the last
//! record. In document order:
//!
//! - No basis: the basis is recorded and the bridge left as it is.
//! - Hosts that are gone leave its `hosts`.
//! - The bridge is as it was, and every host left moved by the same rigid
//!   motion `D`: the bridge is carried by `D`. Without hosts, or when they
//!   moved apart or not rigidly, it stays where it is, and the cut applies
//!   it again there.
//! - The bridge changed, and it and every host moved by the same
//!   similarity `D` (a group move, a turn or a scale of all of them
//!   together): it keeps `auto` and `hosts`.
//! - The bridge changed in any other way (a change by hand): it is no
//!   longer automatic, and its hosts are found again from its own band.
//!
//! Every step ends by recording the basis, so a change that is not rigid
//! (a scale of the host alone) never stops the bridge from following
//! later moves. A command that changes nothing must leave every bridge
//! exactly as it was, so the motion of a host whose placement is
//! unchanged is exactly the identity, and such a bridge is not written.
//!
//! A bridge's `hosts` are what it holds in the cut, as the cut, the
//! selection send, Auto groups and Auto bridges' Replace read it. They
//! are found again before the record when:
//!
//! - an object under the bridge changed for the cut since `before`
//!   (placed, shown, cut or kept another way, a new shape, added or
//!   deleted), so a bridge that starts to hold a stencil follows it from
//!   then on;
//! - the knife is not the one they were last found with (another plotter,
//!   a preset edit, or just opened).
//!
//! An object that moved by the same motion the bridge made with its hosts
//! (a host, or anything dragged along with them) changes nothing it
//! holds, so a drag finds nothing again. A bridge that moved takes on no
//! new host that did not move with it: dragged across another stencil,
//! it passes over it and stays with its own. So a bridge carried onto or
//! off an object that stayed keeps its hosts. A host that is hidden or skipped
//! stays a host while it lies under the band, since the cut cannot tell
//! what it would hold: a bridge keeps following a stencil that is left
//! out for a test cut. A host that is cut and no longer held, or was
//! deleted, drops out. Finding them never changes `auto`: a change of the
//! host is no change of the bridge by hand.
//!
//! The hosts come from the waste of the cut, which no bridge changes:
//! when every other object is as in the seed geometry, the seed's waste
//! serves and no cut is built; else one cut without the bridges is built
//! for the pass.

use std::collections::BTreeMap;
use std::sync::Arc;

use flatcraft_core::bridge::{Basis, Bridge, Followed};
use flatcraft_core::document::{Document, Object, ObjectId};
use kurbo::{Affine, Point, Rect};

use super::object::{placed_points, points_box};
use super::span::{self, Waste};
use crate::cutgeom::{CutGeometry, Knife};
use crate::job::{JobInput, JobObject};
use crate::offset::follow::{RIGID_EPS, close, rigid};
use crate::offset::object::transform_of;

/// How far a placed point may be from where a common motion puts it and
/// still count as moved alike, mm.
const ALIKE_MM: f64 = 1e-6;

/// What one bridge needs.
enum Step {
    /// Stays where it is, with its `auto` and `hosts`.
    Leave,
    /// Moves with its hosts: its placement becomes this one.
    Carry(Affine),
    /// Was changed by hand: no longer automatic, its hosts found again.
    Rehost,
}

/// Brings every bridge of `doc` up to date with its hosts (see the module
/// documentation). `before` is the document before the command; `knife`
/// cuts what has to be cut to find hosts again; `seed` is an earlier cut
/// whose waste serves while only bridges changed.
pub fn follow(doc: &mut Document, before: &Document, knife: Knife, seed: Option<Arc<CutGeometry>>) {
    if !doc.objects.iter().any(|o| o.bridge.is_some()) {
        return;
    }
    let changed = changed_since(before, doc);
    let knife_mm = [knife.tolerance_mm, knife.min_width_mm];
    // The objects and the waste, worked out once and only when a bridge
    // needs its hosts again. Only bridges change here, so they stay true.
    let mut found: Option<(Vec<JobObject>, Arc<Waste>)> = None;
    for i in 0..doc.objects.len() {
        if doc.objects[i].bridge.is_none() {
            continue;
        }
        let id = doc.objects[i].id;
        let step = {
            let o = &doc.objects[i];
            let b = o.bridge.as_ref().expect("a bridge");
            b.basis.0.as_ref().map(|basis| {
                let left: Vec<ObjectId> = b
                    .hosts
                    .iter()
                    .copied()
                    .filter(|h| doc.get(*h).is_some())
                    .collect();
                let (step, motion) = step(doc, o, b, basis, &left);
                let other_knife = basis.knife_mm != Some(knife_mm);
                (left, step, motion, other_knife)
            })
        };
        if let Some((left, step, motion, other_knife)) = step {
            let o = &mut doc.objects[i];
            if let Some(b) = o.bridge.as_mut()
                && left.len() != b.hosts.len()
            {
                b.hosts.clone_from(&left);
            }
            let rehost = matches!(step, Step::Rehost);
            if let Step::Carry(placement) = step {
                o.transform = transform_of(placement, o.local_bounds);
            }
            if rehost || other_knife || held_may_change(&doc.objects[i], &changed, motion) {
                let (objects, waste) =
                    found.get_or_insert_with(|| objects_and_waste(doc, knife, seed.clone()));
                let live = hosts_now(&doc.objects[i], objects, waste);
                // Carried, it takes on no object that did not move with it:
                // one it passes over stays where it is.
                let carried = motion.filter(|d| *d != Affine::IDENTITY);
                let shared = |h: ObjectId| {
                    carried.is_none_or(|d| {
                        changed
                            .iter()
                            .any(|c| c.id == h && c.moved.is_some_and(|m| close(m, d)))
                    })
                };
                let hosts = kept_hosts(doc, &doc.objects[i], &left, live, objects, &shared);
                // A bridge only holds objects of its own step.
                let hosts = crate::commands::bridge::own_step(doc, doc.objects[i].id, hosts);
                if let Some(b) = doc.objects[i].bridge.as_mut() {
                    if rehost {
                        b.auto = false;
                    }
                    if b.hosts != hosts {
                        b.hosts = hosts;
                    }
                }
            }
        }
        record(doc, id, Some(knife));
    }
}

/// What the bridge `o` (its value `b`, its basis `basis`, its hosts that
/// are still there `hosts`) needs, and the motion it made with all its
/// hosts as one piece, if it did.
fn step(
    doc: &Document,
    o: &Object,
    b: &Bridge,
    basis: &Followed,
    hosts: &[ObjectId],
) -> (Step, Option<Affine>) {
    // The motion of each host since the record; `None` for a host the
    // basis does not know.
    let moves: Option<Vec<Affine>> = hosts
        .iter()
        .map(|h| {
            let (_, at) = basis.hosts.iter().find(|(id, _)| id == h)?;
            let now = doc.get(*h).map(placement)?;
            Some(if now == *at {
                Affine::IDENTITY
            } else {
                now * at.inverse()
            })
        })
        .collect();
    // The one motion every host made, if they all made the same.
    let common = moves.and_then(|m| {
        let d0 = *m.first()?;
        m.iter().all(|d| close(*d, d0)).then_some(d0)
    });
    let unchanged = o.transform == basis.transform
        && b.points_mm == basis.points_mm
        && b.width_mm == basis.width_mm;
    if unchanged {
        return match common {
            Some(d) if d != Affine::IDENTITY && rigid(d) => {
                (Step::Carry(d * o.transform.affine(o.local_bounds)), Some(d))
            }
            _ => (Step::Leave, None),
        };
    }
    // Moved with its hosts, as one piece: placed where the hosts' motion
    // puts it, with the same width.
    let alike = common.filter(|d| similar(*d)).filter(|d| {
        let was = basis_placed(basis);
        let now = placed_points(o);
        b.width_mm == basis.width_mm
            && was.len() == now.len()
            && was.iter().zip(&now).all(|(p, q)| {
                let p = *d * Point::new(p[0], p[1]);
                (p.x - q[0]).abs() <= ALIKE_MM && (p.y - q[1]).abs() <= ALIKE_MM
            })
    });
    match alike {
        Some(d) => (Step::Leave, Some(d)),
        None => (Step::Rehost, None),
    }
}

/// An object that is not a bridge and changed for the cut since the
/// document before the command.
struct Changed {
    id: ObjectId,
    /// Where it was and where it is now, those of the two it has.
    boxes: Vec<Rect>,
    /// Its motion, when nothing but its placement changed.
    moved: Option<Affine>,
}

/// The objects that are not bridges and changed for the cut from
/// `before` to `doc`: added, deleted, or placed, shown, cut or kept
/// another way, or with another shape.
fn changed_since(before: &Document, doc: &Document) -> Vec<Changed> {
    let was: BTreeMap<ObjectId, &Object> = before
        .objects
        .iter()
        .filter(|o| o.bridge.is_none())
        .map(|o| (o.id, o))
        .collect();
    let mut out = Vec::new();
    for o in doc.objects.iter().filter(|o| o.bridge.is_none()) {
        match was.get(&o.id) {
            None => out.push(Changed {
                id: o.id,
                boxes: vec![placed_box(o)],
                moved: None,
            }),
            Some(w) if !same_for_cut(w, o) || w.transform != o.transform => {
                let only_moved = same_for_cut(w, o);
                out.push(Changed {
                    id: o.id,
                    boxes: vec![placed_box(w), placed_box(o)],
                    moved: only_moved.then(|| placement(o) * placement(w).inverse()),
                });
            }
            Some(_) => {}
        }
    }
    for w in was.values() {
        if doc.get(w.id).is_none() {
            out.push(Changed {
                id: w.id,
                boxes: vec![placed_box(w)],
                moved: None,
            });
        }
    }
    out
}

/// True when `a` and `b` give the same cut but for where they are placed.
fn same_for_cut(a: &Object, b: &Object) -> bool {
    a.step == b.step
        && a.visible == b.visible
        && a.cut_enabled == b.cut_enabled
        && a.cut == b.cut
        && a.keep == b.keep
        && a.local_bounds == b.local_bounds
        && a.test_pattern == b.test_pattern
        && (Arc::ptr_eq(&a.geometry, &b.geometry) || a.geometry == b.geometry)
}

/// The box of the band of a bridge with the placed `points` and `width`.
fn band_box(points: &[[f64; 2]], width: f64) -> Option<Rect> {
    points_box(points).map(|r| r.inflate(width / 2.0, width / 2.0))
}

/// True when the boxes `a` and `b` touch.
fn touches(a: &Rect, b: &Rect) -> bool {
    a.x0 <= b.x1 && b.x0 <= a.x1 && a.y0 <= b.y1 && b.y0 <= a.y1
}

/// The hosts of the bridge `o` once they are found again: the stored
/// hosts `stored` that it still holds (`live`, what it holds in the cut
/// now), and those that are not cut now (hidden or skipped, so the cut
/// cannot tell) while their box still touches its band, then the newly
/// held ones that `may_add` allows. A hidden or skipped host thus keeps its bridge following
/// it; a host that is cut and no longer held, or was deleted, drops out.
fn kept_hosts(
    doc: &Document,
    o: &Object,
    stored: &[ObjectId],
    live: Vec<ObjectId>,
    objects: &[JobObject],
    may_add: &dyn Fn(ObjectId) -> bool,
) -> Vec<ObjectId> {
    let band = o
        .bridge
        .as_ref()
        .and_then(|b| band_box(&placed_points(o), b.width_mm));
    let mut out: Vec<ObjectId> = stored
        .iter()
        .copied()
        .filter(|h| {
            live.contains(h)
                || objects.iter().any(|x| x.id == *h && !x.cut_enabled)
                    && doc
                        .get(*h)
                        .zip(band)
                        .is_some_and(|(x, band)| touches(&placed_box(x), &band))
        })
        .collect();
    for h in live {
        if !out.contains(&h) && may_add(h) {
            out.push(h);
        }
    }
    // A bridge only holds objects of its own step.
    out.retain(|h| doc.get(*h).is_some_and(|x| x.step == o.step));
    out
}

/// The box of object `o` on the mat.
fn placed_box(o: &Object) -> Rect {
    placement(o).transform_rect_bbox(o.local_bounds)
}

/// True when what the bridge `o` holds may have changed: an object under
/// its band changed for the cut, unless it only moved by `motion`, the
/// motion the bridge made with its hosts, so that nothing between them
/// changed.
fn held_may_change(o: &Object, changed: &[Changed], motion: Option<Affine>) -> bool {
    if changed.is_empty() {
        return false;
    }
    let Some(b) = &o.bridge else {
        return false;
    };
    let Some(band) = band_box(&placed_points(o), b.width_mm) else {
        return false;
    };
    changed
        .iter()
        .filter(|c| c.boxes.iter().any(|r| touches(r, &band)))
        .any(|c| !matches!((c.moved, motion), (Some(m), Some(d)) if close(m, d)))
}

/// Where object `o` is placed: local mm to mat mm.
fn placement(o: &Object) -> Affine {
    o.transform.affine(o.local_bounds)
}

/// The placed points of the bridge at its basis. A bridge's local box is
/// the box of its points.
fn basis_placed(basis: &Followed) -> Vec<[f64; 2]> {
    let local = points_box(&basis.points_mm).unwrap_or_default();
    let affine = basis.transform.affine(local);
    basis
        .points_mm
        .iter()
        .map(|p| {
            let q = affine * Point::new(p[0], p[1]);
            [q.x, q.y]
        })
        .collect()
}

/// True when the linear part of `d` is a turn and one scale, maybe with
/// a mirror, and no shear or scale apart.
fn similar(d: Affine) -> bool {
    let [a, b, c, dd, _, _] = d.as_coeffs();
    let (x, y) = (a * a + b * b, c * c + dd * dd);
    let eps = RIGID_EPS * x.max(1.0);
    x > 0.0 && (x - y).abs() <= eps && (a * c + b * dd).abs() <= eps
}

/// The objects of `doc` as the cut reads them, and the waste of its cut
/// before any bridge: the seed's while every object but the bridges is as
/// in the seed, else from a cut built with the seed's unchanged objects.
fn objects_and_waste(
    doc: &Document,
    knife: Knife,
    seed: Option<Arc<CutGeometry>>,
) -> (Vec<JobObject>, Arc<Waste>) {
    let objects = JobInput::objects_of(doc);
    if let Some(seed) = seed
        .as_ref()
        .filter(|g| g.same_except_bridges(&objects, knife.tolerance_mm, knife.min_width_mm))
    {
        let waste = seed.waste_now(&objects);
        return (objects, waste);
    }
    #[cfg(test)]
    tests::BUILDS.with(|n| n.set(n.get() + 1));
    // No bridge counts for the waste, so the cut is built without them:
    // no bridge layer, no spans.
    let shapes: Vec<JobObject> = objects
        .iter()
        .filter(|o| o.bridge.is_none())
        .cloned()
        .collect();
    let cut = crate::cutgeom::objects_cut_geometry(
        &shapes,
        knife.tolerance_mm,
        knife.min_width_mm,
        seed.as_ref(),
    );
    let waste = cut.waste_now(&shapes);
    (objects, waste)
}

/// The objects the bridge `o` holds where it is now (see
/// [`span::hosts`]). A bridge that is not cut holds nothing.
fn hosts_now(o: &Object, objects: &[JobObject], waste: &Waste) -> Vec<ObjectId> {
    let Some(b) = &o.bridge else {
        return Vec::new();
    };
    if !objects.iter().any(|x| x.id == o.id && x.cut_enabled) {
        return Vec::new();
    }
    let points = placed_points(o);
    let band = span::band(&points, b.width_mm);
    span::hosts(&span::spans(&points, &band, b.width_mm, waste))
}

/// Records what the bridge `id` is placed against now: the placement of
/// each of its hosts, its transform, points and width. The next pass
/// tells a change from none by it.
pub fn record(doc: &mut Document, id: ObjectId, knife: Option<Knife>) {
    let Some((o, b)) = doc.get(id).and_then(|o| Some((o, o.bridge.as_ref()?))) else {
        return;
    };
    let basis = Followed {
        hosts: b
            .hosts
            .iter()
            .filter_map(|h| doc.get(*h).map(|x| (*h, placement(x))))
            .collect(),
        transform: o.transform,
        points_mm: b.points_mm.clone(),
        width_mm: b.width_mm,
        knife_mm: knife.map(|k| [k.tolerance_mm, k.min_width_mm]),
    };
    if let Some(b) = doc.get_mut(id).and_then(|o| o.bridge.as_mut()) {
        b.basis = Basis(Some(basis));
    }
}

/// Makes each copied bridge among `pairs` (original, copy) hold the
/// copies of its hosts: hosts that were not copied drop out. Its basis is
/// cleared, so the next pass records it where it is.
pub fn remap_copies(doc: &mut Document, pairs: &[(ObjectId, ObjectId)]) {
    let copy_of = |id: &ObjectId| pairs.iter().find(|(o, _)| o == id).map(|(_, c)| *c);
    for (_, copy) in pairs {
        if let Some(b) = doc.get_mut(*copy).and_then(|o| o.bridge.as_mut()) {
            b.hosts = b.hosts.iter().filter_map(copy_of).collect();
            b.basis = Basis(None);
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use serde_json::json;

    use crate::session::{Origin, Session};
    use flatcraft_core::document::ObjectId;

    thread_local! {
        /// How many cuts the follow pass built to find hosts.
        pub(crate) static BUILDS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }

    fn session(dir: &std::path::Path) -> Session {
        let profiles = flatcraft_device::ProfileStore::load(dir).unwrap();
        crate::machines::Machines::seeded(Some(dir.join("output")))
            .save(dir)
            .unwrap();
        Session::new(
            profiles,
            crate::prefs::Preferences::default(),
            false,
            dir.to_path_buf(),
        )
    }

    fn run(s: &mut Session, id: &str, params: serde_json::Value) -> serde_json::Value {
        s.execute(id, params, Origin::User)
            .unwrap_or_else(|e| panic!("{id} failed: {e}"))
    }

    #[test]
    fn a_drag_of_a_bridge_builds_no_cut_geometry() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = session(dir.path());
        let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="20mm" height="20mm" viewBox="0 0 20 20"><path fill-rule="evenodd" d="M0 10A10 10 0 1 0 20 10A10 10 0 1 0 0 10Z M4 10A6 6 0 1 0 16 10A6 6 0 1 0 4 10Z"/></svg>"#;
        let o = run(
            &mut s,
            "object.import_svg",
            json!({ "svg": svg, "name": "o" }),
        )["id"]
            .as_u64()
            .unwrap();
        run(
            &mut s,
            "object.move",
            json!({ "ids": [o], "x_mm": 50.0, "y_mm": 50.0 }),
        );
        run(
            &mut s,
            "object.set_keep",
            json!({ "ids": [o], "keep": "stencil" }),
        );
        let b = run(
            &mut s,
            "object.add_bridge",
            json!({ "points_mm": [[46.0, 60.0], [56.0, 60.0]] }),
        )["id"]
            .as_u64()
            .unwrap();
        s.doc_mut()
            .document
            .get_mut(ObjectId(b))
            .and_then(|o| o.bridge.as_mut())
            .unwrap()
            .auto = true;
        s.cut_geometry().unwrap();
        BUILDS.with(|n| n.set(0));
        for _ in 0..20 {
            run(
                &mut s,
                "object.move",
                json!({ "ids": [b], "dy_mm": 0.1, "coalesce_key": "drag" }),
            );
        }
        assert_eq!(BUILDS.with(std::cell::Cell::get), 0);
        let knife = crate::commands::knife_for(&s.profiles, &s.doc().document.job.plotter_id);
        let want =
            crate::commands::bridge::bridge_hosts(&s.doc().document, knife, None, ObjectId(b));
        let doc = &s.doc().document;
        let have = &doc.get(ObjectId(b)).unwrap().bridge.as_ref().unwrap().hosts;
        assert_eq!(have, &want);
        assert_eq!(want, vec![ObjectId(o)]);
        assert!(
            !doc.get(ObjectId(b)).unwrap().bridge.as_ref().unwrap().auto,
            "found its hosts again, on the seed's waste"
        );
        // Once the stencil changed, the seed no longer serves: one cut.
        run(&mut s, "object.rename", json!({ "id": o, "name": "O" }));
        run(&mut s, "object.move", json!({ "ids": [b], "dy_mm": 0.1 }));
        assert_eq!(BUILDS.with(std::cell::Cell::get), 1);
    }

    #[test]
    fn a_drag_of_a_host_builds_no_cut_geometry() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = session(dir.path());
        let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="20mm" height="20mm" viewBox="0 0 20 20"><path fill-rule="evenodd" d="M0 10A10 10 0 1 0 20 10A10 10 0 1 0 0 10Z M4 10A6 6 0 1 0 16 10A6 6 0 1 0 4 10Z"/></svg>"#;
        let o = run(
            &mut s,
            "object.import_svg",
            json!({ "svg": svg, "name": "o" }),
        )["id"]
            .as_u64()
            .unwrap();
        run(
            &mut s,
            "object.move",
            json!({ "ids": [o], "x_mm": 50.0, "y_mm": 50.0 }),
        );
        run(
            &mut s,
            "object.set_keep",
            json!({ "ids": [o], "keep": "stencil" }),
        );
        let b = run(
            &mut s,
            "object.add_bridge",
            json!({ "points_mm": [[46.0, 60.0], [56.0, 60.0]] }),
        )["id"]
            .as_u64()
            .unwrap();
        let hosts = |s: &Session| {
            s.doc()
                .document
                .get(ObjectId(b))
                .and_then(|o| o.bridge.as_ref())
                .unwrap()
                .hosts
                .clone()
        };
        assert_eq!(hosts(&s), vec![ObjectId(o)]);
        // A guide frame round the O, not cut, that the bridge does not hold.
        let frame = r#"<svg xmlns="http://www.w3.org/2000/svg" width="40mm" height="40mm" viewBox="0 0 40 40"><rect x="1" y="1" width="38" height="38" fill="none" stroke="black" stroke-width="0.5"/></svg>"#;
        let f = run(
            &mut s,
            "object.import_svg",
            json!({ "svg": frame, "name": "frame" }),
        )["id"]
            .as_u64()
            .unwrap();
        run(
            &mut s,
            "object.move",
            json!({ "ids": [f], "x_mm": 40.0, "y_mm": 40.0 }),
        );
        run(
            &mut s,
            "object.set_cut",
            json!({ "ids": [f], "cut": false }),
        );
        assert_eq!(hosts(&s), vec![ObjectId(o)]);
        s.cut_geometry().unwrap();
        BUILDS.with(|n| n.set(0));
        for ids in [vec![o], vec![o, b], vec![o, b, f]] {
            for _ in 0..20 {
                run(
                    &mut s,
                    "object.move",
                    json!({ "ids": ids, "dx_mm": 0.1, "coalesce_key": "drag" }),
                );
            }
        }
        assert_eq!(BUILDS.with(std::cell::Cell::get), 0);
        assert_eq!(hosts(&s), vec![ObjectId(o)]);
    }

    #[test]
    fn a_drag_inside_a_cut_border_builds_no_cut_geometry() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = session(dir.path());
        let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="20mm" height="20mm" viewBox="0 0 20 20"><path fill-rule="evenodd" d="M0 10A10 10 0 1 0 20 10A10 10 0 1 0 0 10Z M4 10A6 6 0 1 0 16 10A6 6 0 1 0 4 10Z"/></svg>"#;
        // A stencil border, 100 mm with a 5 mm stroke, round the O.
        let border = r#"<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="100mm" viewBox="0 0 100 100"><path fill-rule="evenodd" d="M0 0H100V100H0Z M5 5V95H95V5Z"/></svg>"#;
        let mut add = |svg: &str, x: f64, y: f64| {
            let id = run(
                &mut s,
                "object.import_svg",
                json!({ "svg": svg, "name": "x" }),
            )["id"]
                .as_u64()
                .unwrap();
            run(
                &mut s,
                "object.move",
                json!({ "ids": [id], "x_mm": x, "y_mm": y }),
            );
            run(
                &mut s,
                "object.set_keep",
                json!({ "ids": [id], "keep": "stencil" }),
            );
            id
        };
        add(border, 10.0, 10.0);
        let o = add(svg, 50.0, 50.0);
        let b = run(
            &mut s,
            "object.add_bridge",
            json!({ "points_mm": [[46.0, 60.0], [56.0, 60.0]] }),
        )["id"]
            .as_u64()
            .unwrap();
        let hosts = |s: &Session| {
            s.doc()
                .document
                .get(ObjectId(b))
                .and_then(|o| o.bridge.as_ref())
                .unwrap()
                .hosts
                .clone()
        };
        assert_eq!(hosts(&s), vec![ObjectId(o)]);
        s.cut_geometry().unwrap();
        BUILDS.with(|n| n.set(0));
        for _ in 0..20 {
            run(
                &mut s,
                "object.move",
                json!({ "ids": [o], "dx_mm": 0.5, "coalesce_key": "drag" }),
            );
        }
        assert_eq!(BUILDS.with(std::cell::Cell::get), 0);
        assert_eq!(hosts(&s), vec![ObjectId(o)]);
    }
}
