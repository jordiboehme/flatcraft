//! The cross-object cut modes (Task 17): merged outline welds overlapping
//! objects into one shape, visible outline leaves out what objects in
//! front cover.

use flatcraft_core::document::{
    CutMode, CutOptions, Document, JobSettings, KeepMode, ObjectId, Source,
};
use flatcraft_core::geometry::{Cap, CutPath, Join, Paint, StrokeInfo};
use flatcraft_device::ProfileStore;
use flatcraft_device::gpgl::check_safe;
use flatcraft_engine::cutgeom::{CutGeometry, document_cut_geometry};
use flatcraft_engine::job::{self, JobInput};
use flatcraft_engine::prefs::Preferences;
use flatcraft_engine::session::{Origin, Session};
use kurbo::{BezPath, ParamCurveArclen, PathEl, Point, Rect, Shape};
use proptest::prelude::*;
use serde_json::{Value, json};

const TOL: f64 = 0.01;

fn min_width() -> f64 {
    flatcraft_engine::report::min_width_mm(0.25)
}

fn job_settings() -> JobSettings {
    JobSettings::single("cameo2", "cardstock-light", "a4")
}

fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> BezPath {
    let mut p = BezPath::new();
    p.move_to((x0, y0));
    p.line_to((x1, y0));
    p.line_to((x1, y1));
    p.line_to((x0, y1));
    p.close_path();
    p
}

fn filled(path: BezPath) -> CutPath {
    CutPath {
        path,
        color: None,
        label: None,
        paint: Paint::default(),
    }
}

/// A thin stroke without fill: cut along its centre line.
fn line(points: &[(f64, f64)]) -> CutPath {
    let mut p = BezPath::new();
    p.move_to(points[0]);
    for q in &points[1..] {
        p.line_to(*q);
    }
    CutPath {
        path: p,
        color: None,
        label: None,
        paint: Paint {
            fill: None,
            stroke: Some(StrokeInfo {
                width_mm: 0.3,
                join: Join::Round,
                cap: Cap::Round,
            }),
        },
    }
}

/// Adds an object whose transform places its paths where they are.
fn add(doc: &mut Document, name: &str, paths: Vec<CutPath>, mode: CutMode) -> ObjectId {
    let id = doc.add(
        name.into(),
        Source::Svg {
            name: format!("{name}.svg"),
            bytes: Vec::new().into(),
        },
        paths,
    );
    let o = doc.get_mut(id).unwrap();
    o.transform.center_mm = o.local_bounds.center();
    o.cut = CutOptions {
        mode,
        ..CutOptions::default()
    };
    id
}

fn geometry(doc: &Document) -> CutGeometry {
    document_cut_geometry(doc, TOL, min_width())
}

fn length(p: &BezPath) -> f64 {
    p.segments().map(|s| s.arclen(1e-9)).sum()
}

fn closed(p: &BezPath) -> bool {
    p.elements().last() == Some(&PathEl::ClosePath)
}

fn vertices(p: &BezPath) -> Vec<Point> {
    p.elements().iter().filter_map(|e| e.end_point()).collect()
}

/// The signed area of every closed subpath of `p`, summed.
fn signed_area(p: &BezPath) -> f64 {
    p.area()
}

fn total_length(g: &CutGeometry, ids: &[ObjectId]) -> f64 {
    ids.iter()
        .flat_map(|id| g.pieces(*id))
        .map(|p| length(&p.path))
        .sum()
}

// ---------------------------------------------------------------- merged

#[test]
fn merged_overlapping_objects_cut_one_ring() {
    let mut doc = Document::new(job_settings());
    let back = add(
        &mut doc,
        "back",
        vec![filled(rect(0.0, 0.0, 20.0, 20.0))],
        CutMode::MergedOutline,
    );
    let front = add(
        &mut doc,
        "front",
        vec![filled(rect(10.0, 10.0, 30.0, 30.0))],
        CutMode::MergedOutline,
    );
    let g = geometry(&doc);
    let pieces = g.pieces(back);
    assert_eq!(pieces.len(), 1, "{pieces:?}");
    assert!(closed(&pieces[0].path));
    assert!(
        (signed_area(&pieces[0].path).abs() - 700.0).abs() < 1e-6,
        "{}",
        signed_area(&pieces[0].path)
    );
    // A weld of several objects names no source path.
    assert_eq!((pieces[0].source, &pieces[0].label), (None, &None));
    assert!(g.pieces(front).is_empty());
    assert_eq!(g.merged_into.get(&front), Some(&back));
    // The backmost object's box holds the whole weld.
    let b = g.bounds(back).unwrap();
    assert!(b.contains(Point::new(29.9, 29.9)), "{b:?}");
}

#[test]
fn merged_keeps_letter_holes() {
    let mut doc = Document::new(job_settings());
    // An "O": a 30 mm square with a 10 mm counter (even-odd).
    let mut o = rect(0.0, 0.0, 30.0, 30.0);
    o.extend(rect(10.0, 10.0, 20.0, 20.0));
    let letter = CutPath {
        paint: Paint {
            fill: Some(flatcraft_core::geometry::FillRule::EvenOdd),
            stroke: None,
        },
        ..filled(o)
    };
    let back = add(&mut doc, "O", vec![letter], CutMode::MergedOutline);
    // A tab over the right edge that does not reach the counter.
    add(
        &mut doc,
        "tab",
        vec![filled(rect(25.0, 5.0, 40.0, 25.0))],
        CutMode::MergedOutline,
    );
    let g = geometry(&doc);
    let pieces = g.pieces(back);
    assert_eq!(pieces.len(), 2, "{pieces:?}");
    let mut areas: Vec<f64> = pieces.iter().map(|p| signed_area(&p.path).abs()).collect();
    areas.sort_by(f64::total_cmp);
    assert!((areas[0] - 100.0).abs() < 1e-6, "{areas:?}");
    // 900 + 15 x 20 - 5 x 20 overlap.
    assert!((areas[1] - 1100.0).abs() < 1e-6, "{areas:?}");
}

#[test]
fn merged_drops_inner_centre_lines() {
    let mut doc = Document::new(job_settings());
    let back = add(
        &mut doc,
        "back",
        vec![filled(rect(0.0, 0.0, 20.0, 20.0))],
        CutMode::MergedOutline,
    );
    // The front object has a stroked line from inside the weld to 20 mm
    // past its edge.
    add(
        &mut doc,
        "front",
        vec![
            filled(rect(10.0, 10.0, 30.0, 30.0)),
            line(&[(5.0, 5.0), (50.0, 5.0)]),
        ],
        CutMode::MergedOutline,
    );
    let g = geometry(&doc);
    let open: Vec<_> = g.pieces(back).iter().filter(|p| !closed(&p.path)).collect();
    assert_eq!(open.len(), 1, "{:?}", g.pieces(back));
    assert!((length(&open[0].path) - 30.0).abs() < 1e-6);
    let xs: Vec<f64> = vertices(&open[0].path).iter().map(|p| p.x).collect();
    assert!(xs.iter().all(|x| *x >= 20.0 - 1e-9), "{xs:?}");
    // The line came from the front object: it has no source in the back.
    assert_eq!(open[0].source, None);
}

#[test]
fn merged_does_not_weld_with_other_modes() {
    let mut doc = Document::new(job_settings());
    let back = add(
        &mut doc,
        "back",
        vec![filled(rect(0.0, 0.0, 20.0, 20.0))],
        CutMode::MergedOutline,
    );
    let front = add(
        &mut doc,
        "front",
        vec![filled(rect(10.0, 10.0, 30.0, 30.0))],
        CutMode::ObjectOutlines,
    );
    let g = geometry(&doc);
    for id in [back, front] {
        let p = g.pieces(id);
        assert_eq!(p.len(), 1);
        assert!((signed_area(&p[0].path).abs() - 400.0).abs() < 1e-6);
    }
    assert!(g.merged_into.is_empty());
}

#[test]
fn merged_only_welds_the_same_keep_mode() {
    let mut doc = Document::new(job_settings());
    let back = add(
        &mut doc,
        "back",
        vec![filled(rect(0.0, 0.0, 20.0, 20.0))],
        CutMode::MergedOutline,
    );
    let front = add(
        &mut doc,
        "front",
        vec![filled(rect(10.0, 10.0, 30.0, 30.0))],
        CutMode::MergedOutline,
    );
    doc.get_mut(front).unwrap().keep = KeepMode::Stencil;
    let g = geometry(&doc);
    assert_eq!(g.pieces(back).len(), 1);
    assert_eq!(g.pieces(front).len(), 1);
    assert!(g.merged_into.is_empty());
}

#[test]
fn merged_welds_transitively_and_skips_hidden_and_skipped_objects() {
    let mut doc = Document::new(job_settings());
    let a = add(
        &mut doc,
        "a",
        vec![filled(rect(0.0, 0.0, 20.0, 20.0))],
        CutMode::MergedOutline,
    );
    // c overlaps b only, b overlaps a: one group of three.
    let c = add(
        &mut doc,
        "c",
        vec![filled(rect(30.0, 0.0, 50.0, 20.0))],
        CutMode::MergedOutline,
    );
    let b = add(
        &mut doc,
        "b",
        vec![filled(rect(15.0, 5.0, 35.0, 15.0))],
        CutMode::MergedOutline,
    );
    let g = geometry(&doc);
    assert_eq!(g.pieces(a).len(), 1);
    assert_eq!(g.merged_into.get(&b), Some(&a));
    assert_eq!(g.merged_into.get(&c), Some(&a));
    // A hidden or skipped bridge splits the group again.
    for hide in [true, false] {
        let mut d = doc.clone();
        if hide {
            d.get_mut(b).unwrap().visible = false;
        } else {
            d.get_mut(b).unwrap().cut_enabled = false;
        }
        let g = geometry(&d);
        assert!(g.merged_into.is_empty(), "hide {hide}");
        for id in [a, b, c] {
            assert_eq!(g.pieces(id).len(), 1, "hide {hide}");
        }
    }
}

/// The flaws of every piece of `ids` (`flatcraft_sim::source::outline_flaws`).
fn flaws(g: &CutGeometry, ids: &[ObjectId]) -> Vec<String> {
    let paths: Vec<BezPath> = ids
        .iter()
        .flat_map(|id| g.pieces(*id))
        .map(|p| p.path.clone())
        .collect();
    flatcraft_sim::source::outline_flaws(&paths)
}

/// The pieces of `ids` in one list.
fn all_pieces(g: &CutGeometry, ids: &[ObjectId]) -> Vec<BezPath> {
    ids.iter()
        .flat_map(|id| g.pieces(*id))
        .map(|p| p.path.clone())
        .collect()
}

/// Two exactly touching squares (20..70 and 70..120 across, imported and
/// moved as a person would, so their shared edge carries the f32 noise of
/// the import: 69.9999989 against 70.0000006) weld into one ring of four
/// corners, not two rings that cut the shared edge twice.
#[test]
fn merged_touching_squares_make_one_ring() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    let a = square(&mut s, 20.0, 20.0, 50.0, "a");
    let c = square(&mut s, 20.0, 20.0, 50.0, "c");
    run(&mut s, "object.move", json!({ "ids": [c], "dx_mm": 50.0 }));
    set_mode(&mut s, &[a, c], "merged_outline");
    let g = s.cut_geometry().unwrap();
    let ids = [ObjectId(a), ObjectId(c)];
    let pieces = all_pieces(&g, &ids);
    assert_eq!(pieces.len(), 1, "{pieces:?}");
    assert!(closed(&pieces[0]));
    assert_eq!(vertices(&pieces[0]).len(), 4, "{pieces:?}");
    assert!((signed_area(&pieces[0]).abs() - 5000.0).abs() < 1e-3);
    assert_eq!(g.merged_into.get(&ObjectId(c)), Some(&ObjectId(a)));
    assert_eq!(flaws(&g, &ids), Vec::<String>::new());
}

/// The Task 20b scene: squares 20..70 and 70..120 touch at x = 70, a
/// third (45..95, 45..95) overlaps both. The weld had a 25 mm slit along
/// x = 70 from y 20 to 45; now it is one ring of eight corners.
#[test]
fn merged_touching_edge_leaves_no_slit() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    let ids = [
        square(&mut s, 20.0, 20.0, 50.0, "a"),
        square(&mut s, 20.0, 20.0, 50.0, "b"),
        square(&mut s, 20.0, 20.0, 50.0, "c"),
    ];
    run(
        &mut s,
        "object.move",
        json!({ "ids": [ids[1]], "dx_mm": 25.0, "dy_mm": 25.0 }),
    );
    run(
        &mut s,
        "object.move",
        json!({ "ids": [ids[2]], "dx_mm": 50.0 }),
    );
    set_mode(&mut s, &ids, "merged_outline");
    let g = s.cut_geometry().unwrap();
    let ids = ids.map(ObjectId);
    let pieces = all_pieces(&g, &ids);
    assert_eq!(pieces.len(), 1, "{pieces:?}");
    assert_eq!(vertices(&pieces[0]).len(), 8, "{pieces:?}");
    assert!((signed_area(&pieces[0]).abs() - 6250.0).abs() < 1e-3);
    assert_eq!(flaws(&g, &ids), Vec::<String>::new());
}

/// Squares 0.005 mm apart (within the join tolerance of 0.01 mm) weld:
/// one ring over both and the gap. 0.02 mm apart they stay two rings.
#[test]
fn merged_near_touching_squares_weld() {
    for (gap, rings) in [(0.005, 1), (0.02, 2)] {
        let mut doc = Document::new(job_settings());
        let a = add(
            &mut doc,
            "a",
            vec![filled(rect(0.0, 0.0, 20.0, 20.0))],
            CutMode::MergedOutline,
        );
        let b = add(
            &mut doc,
            "b",
            vec![filled(rect(20.0 + gap, 0.0, 40.0 + gap, 20.0))],
            CutMode::MergedOutline,
        );
        let g = geometry(&doc);
        let pieces = all_pieces(&g, &[a, b]);
        assert_eq!(pieces.len(), rings, "gap {gap}: {pieces:?}");
        if rings == 1 {
            assert_eq!(vertices(&pieces[0]).len(), 4, "{pieces:?}");
            let want = 20.0 * (40.0 + gap);
            assert!((signed_area(&pieces[0]).abs() - want).abs() < 1e-3);
        } else {
            assert!(g.merged_into.is_empty());
        }
    }
}

/// A stem resting on the middle of a bar's edge (a T, exactly touching,
/// with the import's noise) welds into one ring of eight corners.
#[test]
fn merged_t_junction_makes_one_ring() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    let bar = run(
        &mut s,
        "object.import_svg",
        json!({ "svg": r#"<svg xmlns="http://www.w3.org/2000/svg" width="200mm" height="200mm" viewBox="0 0 200 200"><rect x="20" y="20" width="60" height="10"/></svg>"#, "name": "bar" }),
    )["id"]
        .as_u64()
        .unwrap();
    let stem = square(&mut s, 45.0, 30.0, 10.0, "stem");
    let ids = [bar, stem];
    set_mode(&mut s, &ids, "merged_outline");
    let g = s.cut_geometry().unwrap();
    let ids = ids.map(ObjectId);
    let pieces = all_pieces(&g, &ids);
    assert_eq!(pieces.len(), 1, "{pieces:?}");
    assert_eq!(vertices(&pieces[0]).len(), 8, "{pieces:?}");
    assert!((signed_area(&pieces[0]).abs() - 700.0).abs() < 1e-3);
    assert_eq!(flaws(&g, &ids), Vec::<String>::new());
}

/// Two squares that touch only at a corner do not weld: a person cutting
/// vinyl gets two squares either way (a point holds nothing together),
/// and one ring through that point would make the knife turn round on
/// it. Squares side by side that share 0.2 mm of an edge at a corner weld
/// into one ring. Sharing 0.04 mm they weld too, but the join is a neck
/// narrower than the knife's narrowest feature between two wide parts:
/// not cut, so the weld gives two rings that close across it, and it is
/// counted as a weld neck (an info note), never as a sliver the person
/// drew.
#[test]
fn merged_corner_touching_squares_stay_two_rings() {
    for (dy, rings, necks) in [(20.0, 2, 0), (19.8, 1, 0), (19.96, 2, 1)] {
        let mut doc = Document::new(job_settings());
        let a = add(
            &mut doc,
            "a",
            vec![filled(rect(0.0, 0.0, 20.0, 20.0))],
            CutMode::MergedOutline,
        );
        let b = add(
            &mut doc,
            "b",
            vec![filled(rect(20.0, dy, 40.0, dy + 20.0))],
            CutMode::MergedOutline,
        );
        let g = geometry(&doc);
        let pieces = all_pieces(&g, &[a, b]);
        assert_eq!(pieces.len(), rings, "dy {dy}: {pieces:?}");
        assert_eq!(g.merged_into.is_empty(), dy == 20.0, "dy {dy}");
        assert_eq!(g.facts(a).slivers + g.facts(b).slivers, 0, "dy {dy}");
        assert_eq!(
            g.facts(a).weld_necks + g.facts(b).weld_necks,
            necks,
            "dy {dy}"
        );
        assert_eq!(flaws(&g, &[a, b]), Vec::<String>::new());
    }
}

/// Two squares side by side that share only float noise of an edge at a
/// corner (1e-6 mm, 1e-9 mm, as an import or a move can leave), and two
/// that overlap at a corner by that much: a person sees two squares that
/// touch at a corner, and gets what corner-touching squares give. They do
/// not weld (far below any shared edge or area that welds), so each
/// square is its own full ring, with no note and no sliver: silent, and
/// no neck is looked for. A weld that then left the join uncut would
/// show a note about a strip nobody can see in the drawing.
#[test]
fn a_corner_overlap_of_float_noise_is_cut_as_two_squares() {
    for (eps, across) in [(1e-6, 0.0), (1e-9, 0.0), (1e-6, 1e-6), (1e-9, 1e-9)] {
        let mut doc = Document::new(job_settings());
        let a = add(
            &mut doc,
            "a",
            vec![filled(rect(0.0, 0.0, 20.0, 20.0))],
            CutMode::MergedOutline,
        );
        let b = add(
            &mut doc,
            "b",
            vec![filled(rect(20.0 - across, 20.0 - eps, 40.0, 40.0))],
            CutMode::MergedOutline,
        );
        let g = geometry(&doc);
        let pieces = all_pieces(&g, &[a, b]);
        assert_eq!(pieces.len(), 2, "eps {eps}: {pieces:?}");
        for p in &pieces {
            assert!(closed(p));
            assert!((p.area().abs() - 400.0).abs() < 1e-3, "{}", p.area());
        }
        assert!(g.merged_into.is_empty(), "eps {eps}");
        for id in [a, b] {
            assert_eq!(g.facts(id).slivers, 0, "eps {eps}");
            assert_eq!(g.facts(id).weld_necks, 0, "eps {eps}");
        }
        assert_eq!(flaws(&g, &[a, b]), Vec::<String>::new());
    }
}

#[test]
fn a_thin_corner_pinch_in_a_merged_outline_is_an_info_note() {
    // Two squares side by side that share 0.04 mm of an edge at a corner,
    // merged: the join is too thin to cut, so they are cut as two full
    // squares. The person drew no sliver, so there is no sliver warning,
    // only a note.
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    let a = square(&mut s, 20.0, 20.0, 40.0, "a");
    let b = square(&mut s, 60.0, 59.96, 40.0, "b");
    set_mode(&mut s, &[a, b], "merged_outline");
    let all = issues(&mut s);
    assert!(all.iter().all(|i| i["code"] != "thin_slivers"), "{all:?}");
    let notes: Vec<&Value> = all.iter().filter(|i| i["code"] == "weld_split").collect();
    assert_eq!(notes.len(), 1, "{all:?}");
    let note = notes[0];
    assert_eq!(note["severity"], "info");
    assert_eq!(note["object_ids"], json!([a]));
    assert_eq!(
        note["message"],
        "The merged outline of 'a': two parts meet only along a strip thinner than 0.12 mm, so they are cut as separate pieces."
    );
    for text in [&note["message"], &note["hint"]] {
        assert!(!text.as_str().unwrap().contains('\u{2014}'));
    }
    assert!(note["fixes"].as_array().unwrap().is_empty());
}

/// Corner-touching squares in one weld through a third object (a frame
/// round both): the frame's hole is split at the corner into two holes,
/// with no bridge or spur at the touching point.
#[test]
fn merged_corner_touch_inside_a_weld_leaves_no_bridge() {
    let mut doc = Document::new(job_settings());
    let mut frame = rect(-10.0, -10.0, 50.0, 50.0);
    // The hole runs the other way, so the non-zero fill leaves it out.
    frame.move_to((-5.0, -5.0));
    frame.line_to((-5.0, 45.0));
    frame.line_to((45.0, 45.0));
    frame.line_to((45.0, -5.0));
    frame.close_path();
    let f = add(
        &mut doc,
        "frame",
        vec![filled(frame)],
        CutMode::MergedOutline,
    );
    let a = add(
        &mut doc,
        "a",
        vec![filled(rect(-7.0, -7.0, 20.0, 20.0))],
        CutMode::MergedOutline,
    );
    let c = add(
        &mut doc,
        "c",
        vec![filled(rect(20.0, 20.0, 47.0, 47.0))],
        CutMode::MergedOutline,
    );
    let g = geometry(&doc);
    let pieces = all_pieces(&g, &[f, a, c]);
    // The outer ring, and the hole as one ring through the touching point
    // or two rings that meet there.
    assert!((2..=3).contains(&pieces.len()), "{pieces:?}");
    assert_eq!(flaws(&g, &[f, a, c]), Vec::<String>::new());
    // No bridge: every corner is a corner of the frame, its hole or a
    // square, and every edge runs along one of theirs.
    let on = |v: f64| {
        [-10.0, -5.0, 20.0, 45.0, 50.0]
            .iter()
            .any(|k| (v - k).abs() < 1e-6)
    };
    for p in &pieces {
        for v in vertices(p) {
            assert!(on(v.x) && on(v.y), "{v:?} in {pieces:?}");
        }
    }
    let area: f64 = pieces.iter().map(signed_area).sum::<f64>().abs();
    let want = 60.0 * 60.0 - 50.0 * 50.0 + 25.0 * 25.0 * 2.0;
    assert!((area - want).abs() < 1e-3, "{area} {want}");
}

/// The weld's fine adjustments stay within the algorithm limit of the
/// exact union: sharp tips (3 and 10 deg) and a circle over a square.
#[test]
fn merged_welds_keep_sharp_tips_and_curves() {
    use flatcraft_sim::source::{source_segments, two_sided};
    let tip = |x: f64, deg: f64| {
        let h = 20.0 * (deg.to_radians() / 2.0).tan();
        let mut p = BezPath::new();
        p.move_to((x, 10.0 - h));
        p.line_to((x + 20.0, 10.0));
        p.line_to((x, 10.0 + h));
        p.close_path();
        p
    };
    let mut doc = Document::new(job_settings());
    let base = add(
        &mut doc,
        "base",
        vec![filled(rect(0.0, 0.0, 10.0, 20.0))],
        CutMode::MergedOutline,
    );
    let t3 = add(
        &mut doc,
        "t3",
        vec![filled(tip(5.0, 3.0))],
        CutMode::MergedOutline,
    );
    let t10 = add(
        &mut doc,
        "t10",
        vec![filled({
            let mut p = tip(5.0, 10.0);
            p.apply_affine(kurbo::Affine::translate((0.0, 5.0)));
            p
        })],
        CutMode::MergedOutline,
    );
    let disc = add(
        &mut doc,
        "disc",
        vec![filled(kurbo::Circle::new((0.0, 20.0), 6.0).to_path(1e-4))],
        CutMode::MergedOutline,
    );
    let g = geometry(&doc);
    let ids = [base, t3, t10, disc];
    let pieces = all_pieces(&g, &ids);
    assert_eq!(pieces.len(), 1, "{pieces:?}");
    // The exact union of the same shapes, flattened as the weld is.
    let shapes: Vec<Vec<[f64; 2]>> = doc
        .objects
        .iter()
        .map(|o| {
            let mut pts = Vec::new();
            kurbo::flatten(o.geometry[0].path.iter(), TOL / 2.0, |el| {
                if let PathEl::MoveTo(q) | PathEl::LineTo(q) = el {
                    pts.push([q.x, q.y]);
                }
            });
            pts
        })
        .collect();
    use i_overlay::core::fill_rule::FillRule;
    use i_overlay::core::overlay_rule::OverlayRule;
    use i_overlay::float::single::SingleFloatOverlay;
    let mut exact: Vec<Vec<[f64; 2]>> = vec![shapes[0].clone()];
    for s in &shapes[1..] {
        exact = exact
            .overlay(s, OverlayRule::Union, FillRule::NonZero)
            .into_iter()
            .flatten()
            .collect();
    }
    let exact: Vec<BezPath> = exact
        .iter()
        .map(|c| {
            let mut p = BezPath::new();
            p.move_to((c[0][0], c[0][1]));
            for q in &c[1..] {
                p.line_to((q[0], q[1]));
            }
            p.close_path();
            p
        })
        .collect();
    let (over, under) = two_sided(&source_segments(&exact), &source_segments(&pieces));
    let limit = flatcraft_sim::ALGORITHM_LIMIT_MM;
    assert!(over <= limit && under <= limit, "{over} {under}");
    assert_eq!(flaws(&g, &ids), Vec::<String>::new());
}

/// The corners of the closed polyline `p`: its vertices where it turns by
/// more than 0.1 deg, points closer than 1e-4 mm counted as one.
fn corners(p: &BezPath) -> usize {
    let mut v = vertices(p);
    v.dedup_by(|p, q| p.distance(*q) < 1e-4);
    while v.len() > 1 && v[0].distance(v[v.len() - 1]) < 1e-4 {
        v.pop();
    }
    let n = v.len();
    (0..n)
        .filter(|&i| {
            let (a, b, c) = (v[(i + n - 1) % n], v[i], v[(i + 1) % n]);
            let (d, e) = (b - a, c - b);
            d.cross(e).atan2(d.dot(e)).abs() > 0.1_f64.to_radians()
        })
        .count()
}

/// Squares 0..20 and 20..40 across (the second 5 mm lower) that touch or
/// nearly touch along a 15 mm edge, rotated: when they weld, they are one
/// ring, never two rings that cut the shared edge twice.
#[test]
fn merged_slanted_touching_squares_weld() {
    for deg in [7.0, 30.0, 45.0] {
        for gap in [0.0, 1e-6, 0.005] {
            let rot = kurbo::Affine::rotate_about(f64::to_radians(deg), Point::new(50.0, 50.0));
            let mut doc = Document::new(job_settings());
            let a = add(
                &mut doc,
                "a",
                vec![filled(rot * rect(30.0, 30.0, 50.0, 50.0))],
                CutMode::MergedOutline,
            );
            let b = add(
                &mut doc,
                "b",
                vec![filled(rot * rect(50.0 + gap, 35.0, 70.0 + gap, 55.0))],
                CutMode::MergedOutline,
            );
            let g = geometry(&doc);
            let pieces = all_pieces(&g, &[a, b]);
            let case = format!("{deg} deg, gap {gap}");
            assert_eq!(g.merged_into.get(&b), Some(&a), "{case}");
            assert_eq!(pieces.len(), 1, "{case}: {pieces:?}");
            // Eight corners; where a corner stands off the other square's
            // edge by the noise, the step across counts as part of it.
            assert_eq!(corners(&pieces[0]), 8, "{case}: {pieces:?}");
            let want = 800.0 + 15.0 * gap;
            assert!(
                (signed_area(&pieces[0]).abs() - want).abs() < 1e-3,
                "{case}"
            );
            assert_eq!(flaws(&g, &[a, b]), Vec::<String>::new(), "{case}");
        }
    }
}

#[test]
fn touching_paths_of_one_merged_object_weld_without_a_slit() {
    // One object, two filled paths whose edges touch: exactly, a hair
    // apart (f32 noise) and within the join tolerance. The 20b seam: the
    // shared edge runs only part of the way, so a slit would stay.
    for gap in [0.0, 1e-6, 0.005] {
        let mut doc = Document::new(job_settings());
        let o = add(
            &mut doc,
            "pair",
            vec![
                filled(rect(20.0, 20.0, 70.0, 70.0)),
                filled(rect(70.0 + gap, 45.0, 120.0, 95.0)),
            ],
            CutMode::MergedOutline,
        );
        let g = geometry(&doc);
        let pieces = all_pieces(&g, &[o]);
        assert_eq!(pieces.len(), 1, "gap {gap}: {pieces:?}");
        assert_eq!(flaws(&g, &[o]), Vec::<String>::new(), "gap {gap}");
        // The right square is `gap` narrower; the seam fill adds the gap
        // along the 25 mm the two edges share.
        let want = 5000.0 - 50.0 * gap + 25.0 * gap;
        assert!(
            (signed_area(&pieces[0]).abs() - want).abs() < 1e-3,
            "gap {gap}"
        );
    }
}

#[test]
fn a_stroked_sliver_in_a_merged_outline_is_cut_once() {
    // A square and a line whose 0.1 mm stroke is cut as an outline: its
    // painted band is thinner than the knife's narrowest feature. Object
    // outlines would cut it once along its middle; the weld does too,
    // instead of dropping it.
    let mut doc = Document::new(job_settings());
    let mut thin = line(&[(40.0, 10.0), (70.0, 10.0)]);
    thin.paint.stroke = Some(StrokeInfo {
        width_mm: 0.1,
        join: Join::Miter { limit: 4.0 },
        cap: Cap::Butt,
    });
    let o = add(
        &mut doc,
        "o",
        vec![filled(rect(0.0, 0.0, 20.0, 20.0)), thin],
        CutMode::MergedOutline,
    );
    doc.get_mut(o).unwrap().cut.strokes = flatcraft_core::document::StrokeMode::Outline;
    let g = geometry(&doc);
    let pieces = all_pieces(&g, &[o]);
    assert_eq!(pieces.len(), 2, "{pieces:?}");
    let open: Vec<&BezPath> = pieces.iter().filter(|p| !closed(p)).collect();
    assert_eq!(open.len(), 1, "{pieces:?}");
    assert!((length(open[0]) - 30.0).abs() < 0.1, "{}", length(open[0]));
    assert_eq!(g.facts(o).slivers, 0);
}

/// A 10 mm square at `x0` with a 0.06 mm tail from the middle of one side
/// to `tail_x`: thin, but with one free end, so on its own it stays part
/// of the square's ring.
fn lollipop(x0: f64, tail_x: f64, stroked: bool) -> CutPath {
    let (y0, y1) = (14.97, 15.03);
    let pts: Vec<(f64, f64)> = if tail_x > x0 {
        vec![
            (x0, 10.0),
            (x0 + 10.0, 10.0),
            (x0 + 10.0, y0),
            (tail_x, y0),
            (tail_x, y1),
            (x0 + 10.0, y1),
            (x0 + 10.0, 20.0),
            (x0, 20.0),
        ]
    } else {
        vec![
            (x0, 10.0),
            (x0 + 10.0, 10.0),
            (x0 + 10.0, 20.0),
            (x0, 20.0),
            (x0, y1),
            (tail_x, y1),
            (tail_x, y0),
            (x0, y0),
        ]
    };
    let mut p = BezPath::new();
    p.move_to(pts[0]);
    for q in &pts[1..] {
        p.line_to(*q);
    }
    p.close_path();
    CutPath {
        path: p,
        color: None,
        label: None,
        paint: Paint {
            fill: Some(flatcraft_core::geometry::FillRule::NonZero),
            stroke: stroked.then_some(StrokeInfo {
                width_mm: 0.2,
                join: Join::Miter { limit: 4.0 },
                cap: Cap::Butt,
            }),
        },
    }
}

#[test]
fn a_neck_from_the_weld_union_is_cut_once() {
    // Two squares, each with a thin tail; the tails overlap end to end.
    // Alone each tail is a tip of its square's ring. Welded, the tails are
    // one 20 mm bar between two wide parts: a neck, cut once along its
    // middle when stroked, not cut when fill-only (a weld neck, never a
    // sliver: the person drew none).
    for stroked in [true, false] {
        let mut doc = Document::new(job_settings());
        let a = add(
            &mut doc,
            "a",
            vec![lollipop(10.0, 30.5, stroked)],
            CutMode::MergedOutline,
        );
        let b = add(
            &mut doc,
            "b",
            vec![lollipop(40.0, 29.5, stroked)],
            CutMode::MergedOutline,
        );
        let g = geometry(&doc);
        let pieces = all_pieces(&g, &[a, b]);
        let rings: Vec<&BezPath> = pieces.iter().filter(|p| closed(p)).collect();
        let open: Vec<&BezPath> = pieces.iter().filter(|p| !closed(p)).collect();
        assert_eq!(rings.len(), 2, "stroked {stroked}: {pieces:?}");
        for r in &rings {
            assert!((r.area().abs() - 100.0).abs() < 0.01, "{}", r.area());
        }
        let slivers = g.facts(a).slivers + g.facts(b).slivers;
        let necks = g.facts(a).weld_necks + g.facts(b).weld_necks;
        if stroked {
            assert_eq!(open.len(), 1, "{pieces:?}");
            assert!((length(open[0]) - 20.0).abs() < 0.05, "{}", length(open[0]));
            for i in 0..=100 {
                let p = Point::new(20.0 + 0.2 * f64::from(i), 15.0);
                let d = open[0]
                    .segments()
                    .map(|s| {
                        kurbo::ParamCurveNearest::nearest(&s, p, 1e-9)
                            .distance_sq
                            .sqrt()
                    })
                    .fold(f64::MAX, f64::min);
                assert!(d <= 0.031, "{p:?}: {d}");
            }
            assert_eq!((slivers, necks), (0, 0));
        } else {
            assert!(open.is_empty(), "{pieces:?}");
            assert_eq!((slivers, necks), (0, 1));
        }
    }
}

/// A circle of radius 10 mm as a path, its flattening turned by `phase`
/// degrees so its corners fall at different places.
fn disc(cx: f64, cy: f64, phase: f64) -> BezPath {
    kurbo::Affine::rotate_about(phase.to_radians(), Point::new(cx, cy))
        * kurbo::Circle::new((cx, cy), 10.0).to_path(1e-4)
}

/// The total area of the rings of `ids`.
fn ring_area(g: &CutGeometry, ids: &[ObjectId]) -> f64 {
    all_pieces(g, ids)
        .iter()
        .map(signed_area)
        .sum::<f64>()
        .abs()
}

/// Curves that meet: circles overlapping by 0.01 mm, a circle resting on
/// a square's top edge, and two circles that touch. None gains a spur, a
/// slit or an extra piece, whichever way their flattening falls.
#[test]
fn large_curves_that_rest_on_each_other_leave_no_double_edge() {
    // A disc of radius 200 resting on a square (and on another such
    // disc): near the touch their flattened edges run side by side at
    // well under 2 deg for a long way. Every pair the quality check calls
    // a double edge (parallel within 1 deg, within 0.01 mm, 0.05 mm or
    // longer) faces within the weld's 2 deg and is filled, so none is
    // left in either cross-object mode.
    let big = |cx: f64, cy: f64| kurbo::Circle::new((cx, cy), 200.0).to_path(1e-4);
    for mode in [CutMode::MergedOutline, CutMode::VisibleOutline] {
        for (name, other) in [
            ("on a square", rect(-100.0, 200.0, 100.0, 230.0)),
            ("on a disc", big(0.0, 400.0)),
        ] {
            let mut doc = Document::new(job_settings());
            let a = add(&mut doc, "big", vec![filled(big(0.0, 0.0))], mode);
            let b = add(&mut doc, "other", vec![filled(other)], mode);
            let g = geometry(&doc);
            assert_eq!(flaws(&g, &[a, b]), Vec::<String>::new(), "{name}, {mode:?}");
        }
    }
}

#[test]
fn merged_curves_that_meet_stay_clean() {
    let disc_area = std::f64::consts::PI * 100.0;
    for phase in [0.0, 1.0, 2.5, 4.0, 7.0, 30.0] {
        let mut doc = Document::new(job_settings());
        let a = add(
            &mut doc,
            "a",
            vec![filled(disc(50.0, 50.0, phase))],
            CutMode::MergedOutline,
        );
        let b = add(
            &mut doc,
            "b",
            vec![filled(disc(69.99, 50.0, -phase))],
            CutMode::MergedOutline,
        );
        let g = geometry(&doc);
        let pieces = all_pieces(&g, &[a, b]);
        assert_eq!(pieces.len(), 1, "overlapping, phase {phase}: {pieces:?}");
        assert_eq!(
            flaws(&g, &[a, b]),
            Vec::<String>::new(),
            "overlapping, phase {phase}"
        );

        let mut doc = Document::new(job_settings());
        let a = add(
            &mut doc,
            "sq",
            vec![filled(rect(30.0, 60.0, 70.0, 80.0))],
            CutMode::MergedOutline,
        );
        let b = add(
            &mut doc,
            "disc",
            vec![filled(disc(50.0, 50.0, phase))],
            CutMode::MergedOutline,
        );
        let g = geometry(&doc);
        let pieces = all_pieces(&g, &[a, b]);
        assert!(
            (1..=2).contains(&pieces.len()),
            "resting, phase {phase}: {pieces:?}"
        );
        assert_eq!(
            flaws(&g, &[a, b]),
            Vec::<String>::new(),
            "resting, phase {phase}"
        );
        let area = ring_area(&g, &[a, b]);
        assert!(
            (area - 800.0 - disc_area).abs() < 0.5,
            "resting, phase {phase}: {area}"
        );

        let mut doc = Document::new(job_settings());
        let a = add(
            &mut doc,
            "a",
            vec![filled(disc(50.0, 50.0, phase))],
            CutMode::MergedOutline,
        );
        let b = add(
            &mut doc,
            "b",
            vec![filled(disc(70.0, 50.0, -phase))],
            CutMode::MergedOutline,
        );
        let g = geometry(&doc);
        let pieces = all_pieces(&g, &[a, b]);
        assert!(
            (1..=2).contains(&pieces.len()),
            "tangent, phase {phase}: {pieces:?}"
        );
        assert_eq!(
            flaws(&g, &[a, b]),
            Vec::<String>::new(),
            "tangent, phase {phase}: {:?}",
            pieces
                .iter()
                .map(|p| vertices(p)
                    .into_iter()
                    .filter(|v| v.distance(Point::new(60.0, 50.0)) < 1.5)
                    .collect::<Vec<_>>())
                .collect::<Vec<_>>()
        );
        let area = ring_area(&g, &[a, b]);
        assert!(
            (area - 2.0 * disc_area).abs() < 0.5,
            "tangent, phase {phase}: {area}"
        );
    }
}

// ---------------------------------------------------------------- visible

/// H4: a back square (0..20) with a front square (10..30) over its corner.
fn h4(front_mode: CutMode) -> (Document, ObjectId, ObjectId) {
    let mut doc = Document::new(job_settings());
    let back = add(
        &mut doc,
        "back",
        vec![filled(rect(0.0, 0.0, 20.0, 20.0))],
        CutMode::VisibleOutline,
    );
    let front = add(
        &mut doc,
        "front",
        vec![filled(rect(10.0, 10.0, 30.0, 30.0))],
        front_mode,
    );
    (doc, back, front)
}

fn assert_h4_back(g: &CutGeometry, back: ObjectId) {
    let pieces = g.pieces(back);
    assert_eq!(pieces.len(), 1, "{pieces:?}");
    let p = &pieces[0].path;
    assert!(!closed(p));
    assert!((length(p) - 60.0).abs() < 1e-6, "{}", length(p));
    let mut v = vertices(p);
    if v[0].x > v[0].y {
        v.reverse();
    }
    let want = [
        (10.0, 20.0),
        (0.0, 20.0),
        (0.0, 0.0),
        (20.0, 0.0),
        (20.0, 10.0),
    ];
    assert_eq!(v.len(), want.len(), "{v:?}");
    for (a, b) in v.iter().zip(want) {
        assert!(a.distance(Point::new(b.0, b.1)) < 1e-6, "{v:?}");
    }
}

#[test]
fn visible_front_object_hides_back_corner() {
    let (doc, back, front) = h4(CutMode::VisibleOutline);
    let g = geometry(&doc);
    let f = g.pieces(front);
    assert_eq!(f.len(), 1);
    assert!(closed(&f[0].path), "nothing covers the front ring");
    assert!((length(&f[0].path) - 80.0).abs() < 1e-6);
    assert_h4_back(&g, back);
    assert_eq!(g.pieces(back)[0].source, Some(0));
}

#[test]
fn object_outlines_front_object_still_covers() {
    for mode in [CutMode::ObjectOutlines, CutMode::AllLines] {
        let (doc, back, front) = h4(mode);
        let g = geometry(&doc);
        assert_h4_back(&g, back);
        assert_eq!(g.pieces(front).len(), 1);
    }
}

#[test]
fn coincident_edge_is_cut_once() {
    // Side by side: the shared edge x = 20 is cut by the front square only.
    let mut doc = Document::new(job_settings());
    let back = add(
        &mut doc,
        "back",
        vec![filled(rect(0.0, 0.0, 20.0, 20.0))],
        CutMode::VisibleOutline,
    );
    let front = add(
        &mut doc,
        "front",
        vec![filled(rect(20.0, 0.0, 40.0, 20.0))],
        CutMode::VisibleOutline,
    );
    let g = geometry(&doc);
    assert!((total_length(&g, &[back, front]) - 140.0).abs() < 1e-6);
    for p in g.pieces(back) {
        let v = vertices(&p.path);
        for w in v.windows(2) {
            let on_edge = (w[0].x - 20.0).abs() < 1e-9 && (w[1].x - 20.0).abs() < 1e-9;
            assert!(!on_edge, "the back cuts the shared edge: {v:?}");
        }
    }
    // Overlapping with edges on the same lines: the parts of the back's
    // top and bottom edges along the front are left to the front.
    let mut doc = Document::new(job_settings());
    let back = add(
        &mut doc,
        "back",
        vec![filled(rect(0.0, 0.0, 20.0, 20.0))],
        CutMode::VisibleOutline,
    );
    let front = add(
        &mut doc,
        "front",
        vec![filled(rect(10.0, 0.0, 30.0, 20.0))],
        CutMode::VisibleOutline,
    );
    let g = geometry(&doc);
    assert!((total_length(&g, &[back]) - 40.0).abs() < 1e-6);
    assert!((total_length(&g, &[front]) - 80.0).abs() < 1e-6);
}

#[test]
fn hidden_objects_do_not_cover_and_skipped_ones_do() {
    let (mut doc, back, front) = h4(CutMode::ObjectOutlines);
    doc.get_mut(front).unwrap().visible = false;
    let g = geometry(&doc);
    assert_eq!(g.pieces(back).len(), 1);
    assert!(closed(&g.pieces(back)[0].path));
    let (mut doc, back, front) = h4(CutMode::ObjectOutlines);
    doc.get_mut(front).unwrap().cut_enabled = false;
    assert_h4_back(&geometry(&doc), back);
}

#[test]
fn later_paths_of_one_object_cover_its_earlier_ones() {
    let mut doc = Document::new(job_settings());
    let id = add(
        &mut doc,
        "two",
        vec![
            filled(rect(0.0, 0.0, 20.0, 20.0)),
            filled(rect(10.0, 10.0, 30.0, 30.0)),
        ],
        CutMode::VisibleOutline,
    );
    let g = geometry(&doc);
    let pieces = g.pieces(id);
    assert_eq!(pieces.len(), 2, "{pieces:?}");
    let back = pieces.iter().find(|p| p.source == Some(0)).unwrap();
    assert!((length(&back.path) - 60.0).abs() < 1e-6);
    let front = pieces.iter().find(|p| p.source == Some(1)).unwrap();
    assert!(closed(&front.path));
}

#[test]
fn a_fully_covered_object_is_listed_as_covered() {
    let mut doc = Document::new(job_settings());
    let back = add(
        &mut doc,
        "back",
        vec![filled(rect(10.0, 10.0, 20.0, 20.0))],
        CutMode::VisibleOutline,
    );
    add(
        &mut doc,
        "front",
        vec![filled(rect(0.0, 0.0, 30.0, 30.0))],
        CutMode::ObjectOutlines,
    );
    let g = geometry(&doc);
    assert!(g.pieces(back).is_empty());
    assert!(g.covered.contains(&back));
}

// ---------------------------------------------------------------- cache

/// Objects in visible outline resting exactly on another's edge (with
/// the import's noise): one on the bottom edge, one against the right
/// edge. Every shared edge is cut once, by the shape in front, and
/// nothing turns round on itself.
#[test]
fn visible_resting_on_an_edge_cuts_it_once() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    let back = square(&mut s, 20.0, 20.0, 50.0, "back");
    let below = square(&mut s, 20.0, 20.0, 30.0, "below");
    run(
        &mut s,
        "object.move",
        json!({ "ids": [below], "dx_mm": 10.0, "dy_mm": 50.0 }),
    );
    let right = square(&mut s, 20.0, 20.0, 50.0, "right");
    run(
        &mut s,
        "object.move",
        json!({ "ids": [right], "dx_mm": 50.0 }),
    );
    let ids = [back, below, right];
    set_mode(&mut s, &ids, "visible_outline");
    let g = s.cut_geometry().unwrap();
    let ids = ids.map(ObjectId);
    assert_eq!(flaws(&g, &ids), Vec::<String>::new());
    // The back's cut: its top, its left and its bottom outside the part
    // the square below rests on.
    let back_cut: f64 = g.pieces(ids[0]).iter().map(|p| length(&p.path)).sum();
    assert!((back_cut - 120.0).abs() < 0.1, "{back_cut}");
}

fn objects(doc: &Document) -> Vec<job::JobObject> {
    let tops = doc.tree().top_of_each();
    doc.objects
        .iter()
        .map(|o| job::JobObject {
            id: o.id,
            name: o.name.clone(),
            step: o.step,
            visible: o.visible,
            cut_enabled: o.visible && o.cut_enabled,
            greyed_by: None,
            overflow_of: None,
            overflow_kind: None,
            cut_alone: o.cut_alone,
            transform: o.transform,
            local_bounds: o.local_bounds,
            cut: o.cut,
            keep: o.keep,
            geometry: o.geometry.clone(),
            link_group: o.link_group,
            unit: tops.get(&o.id).copied().unwrap_or(o.id),
            test_pattern: o.test_pattern.clone(),
            outline: None,
            shapes: None,
            hidden_shapes: None,
            text: false,
            handwriting: false,
            basic_shape: false,
            linked: false,
            bridge: None,
            line_styles: None,
            original: o.id,
        })
        .collect()
}

fn build(
    doc: &Document,
    previous: Option<&std::sync::Arc<CutGeometry>>,
) -> std::sync::Arc<CutGeometry> {
    flatcraft_engine::cutgeom::objects_cut_geometry(&objects(doc), TOL, min_width(), previous)
}

#[test]
fn an_edit_to_a_front_object_rebuilds_the_outline_behind_it() {
    let (mut doc, back, front) = h4(CutMode::ObjectOutlines);
    let first = build(&doc, None);
    assert_h4_back(&first, back);
    // Unchanged: the same build.
    let again = build(&doc, Some(&first));
    assert!(std::sync::Arc::ptr_eq(&first, &again));
    // Moved away: the back ring is whole again.
    doc.get_mut(front).unwrap().transform.center_mm.x += 50.0;
    let moved = build(&doc, Some(&first));
    assert_eq!(moved.pieces(back).len(), 1);
    assert!(closed(&moved.pieces(back)[0].path));
    // Hidden: the same, with no change to any shape or cut option.
    let (mut doc, back, front) = h4(CutMode::ObjectOutlines);
    let first = build(&doc, None);
    doc.get_mut(front).unwrap().visible = false;
    let hidden = build(&doc, Some(&first));
    assert!(closed(&hidden.pieces(back)[0].path));
    // Turned around: the old front is behind now and the old back in front.
    let (mut doc, back, front) = h4(CutMode::VisibleOutline);
    let first = build(&doc, None);
    doc.objects.reverse();
    let swapped = build(&doc, Some(&first));
    assert!(closed(&swapped.pieces(back)[0].path));
    assert!(!closed(&swapped.pieces(front)[0].path));
}

#[test]
fn a_keep_change_splits_a_weld_on_the_next_build() {
    let mut doc = Document::new(job_settings());
    let back = add(
        &mut doc,
        "back",
        vec![filled(rect(0.0, 0.0, 20.0, 20.0))],
        CutMode::MergedOutline,
    );
    let front = add(
        &mut doc,
        "front",
        vec![filled(rect(10.0, 10.0, 30.0, 30.0))],
        CutMode::MergedOutline,
    );
    let first = build(&doc, None);
    assert!(first.pieces(front).is_empty());
    doc.get_mut(front).unwrap().keep = KeepMode::Stencil;
    let split = build(&doc, Some(&first));
    assert_eq!(split.pieces(front).len(), 1);
    assert_eq!(split.pieces(back).len(), 1);
}

// ---------------------------------------------------------------- properties

/// The seed of every property run in CI (as `shapes::CI_SEED` in
/// flatcraft-path): CI draws the same cases on every run.
const CI_SEED: u64 = 0x5eed_f1a7_c4af_7016;

fn ci_config(cases: u32) -> ProptestConfig {
    ProptestConfig {
        cases,
        rng_seed: proptest::test_runner::RngSeed::Fixed(CI_SEED),
        ..ProptestConfig::default()
    }
}

/// Rectangles on a half-millimetre grid, so edges often coincide.
fn rects() -> impl Strategy<Value = Vec<(f64, f64, f64, f64)>> {
    proptest::collection::vec((0u32..40, 0u32..40, 2u32..30, 2u32..30), 2..5).prop_map(|v| {
        v.into_iter()
            .map(|(x, y, w, h)| {
                let (x, y, w, h) = (
                    f64::from(x) / 2.0,
                    f64::from(y) / 2.0,
                    f64::from(w) / 2.0,
                    f64::from(h) / 2.0,
                );
                (x, y, x + w, y + h)
            })
            .collect()
    })
}

/// [`rects`], each shifted by 0, 0.004 or 0.008 mm in x and y, so edges
/// also come within the join tolerance of each other without meeting.
fn jittered_rects() -> impl Strategy<Value = Vec<(f64, f64, f64, f64)>> {
    (rects(), proptest::collection::vec((0u8..3, 0u8..3), 4)).prop_map(|(r, j)| {
        r.into_iter()
            .zip(j)
            .map(|((x0, y0, x1, y1), (jx, jy))| {
                let (dx, dy) = (f64::from(jx) * 0.004, f64::from(jy) * 0.004);
                (x0 + dx, y0 + dy, x1 + dx, y1 + dy)
            })
            .collect()
    })
}

fn doc_of(rects: &[(f64, f64, f64, f64)], mode: CutMode) -> (Document, Vec<ObjectId>) {
    let mut doc = Document::new(job_settings());
    let ids = rects
        .iter()
        .enumerate()
        .map(|(k, r)| {
            add(
                &mut doc,
                &format!("r{k}"),
                vec![filled(rect(r.0, r.1, r.2, r.3))],
                mode,
            )
        })
        .collect();
    (doc, ids)
}

/// Every straight segment of every piece.
fn segments(g: &CutGeometry, ids: &[ObjectId]) -> Vec<(Point, Point)> {
    let mut out = Vec::new();
    for p in ids.iter().flat_map(|id| g.pieces(*id)) {
        for s in p.path.segments() {
            if let kurbo::PathSeg::Line(l) = s {
                out.push((l.p0, l.p1));
            }
        }
    }
    out
}

fn check_cut_once(rects: &[(f64, f64, f64, f64)]) {
    let (doc, ids) = doc_of(rects, CutMode::VisibleOutline);
    let g = geometry(&doc);
    let segs = segments(&g, &ids);
    // Nothing seen is left uncut: a point on a rectangle's edge that no
    // rectangle in front covers (inside or on its edge) lies on a cut.
    let near = |p: Point| {
        segs.iter().any(|(a, b)| {
            let d = *b - *a;
            let t = ((p - *a).dot(d) / d.hypot2()).clamp(0.0, 1.0);
            (*a + d * t).distance(p) <= 0.011
        })
    };
    for (k, r) in rects.iter().enumerate() {
        let corners = [(r.0, r.1), (r.2, r.1), (r.2, r.3), (r.0, r.3)];
        for e in 0..4 {
            let (a, b) = (corners[e], corners[(e + 1) % 4]);
            for m in 0..40 {
                let t = (f64::from(m) + 0.5) / 40.0;
                let p = Point::new(a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
                let hidden = rects[k + 1..]
                    .iter()
                    .any(|f| p.x >= f.0 && p.x <= f.2 && p.y >= f.1 && p.y <= f.3);
                assert!(
                    hidden || near(p),
                    "{p:?} of rect {k} is not cut ({rects:?})"
                );
            }
        }
    }
    // No two cuts run along each other, on one line or a hair apart
    // (within the join tolerance); short crossings where a cut meets a
    // front edge do not count.
    for i in 0..segs.len() {
        for j in i + 1..segs.len() {
            let shared = shared_length_within(segs[i], segs[j], 0.011);
            assert!(
                shared < 0.035,
                "cut twice: {:?} and {:?} share {shared} mm ({rects:?})",
                segs[i],
                segs[j]
            );
        }
    }
}

fn check_merged_area(rects: &[(f64, f64, f64, f64)]) {
    let (doc, ids) = doc_of(rects, CutMode::MergedOutline);
    let g = geometry(&doc);
    // The cut area: outer rings minus holes, which run the other way.
    let mut cut = 0.0;
    for p in ids.iter().flat_map(|id| g.pieces(*id)) {
        cut += signed_area(&p.path);
    }
    // The union sampled at the centres of a quarter-millimetre grid: exact
    // for rectangles on the half-millimetre grid.
    let step = 0.25;
    let mut inside = 0usize;
    for i in 0..(40.0 / step) as usize {
        for j in 0..(40.0 / step) as usize {
            let (x, y) = ((i as f64 + 0.5) * step, (j as f64 + 0.5) * step);
            if rects
                .iter()
                .any(|r| x > r.0 && x < r.2 && y > r.1 && y < r.3)
            {
                inside += 1;
            }
        }
    }
    let sampled = inside as f64 * step * step;
    assert!(
        (cut.abs() - sampled).abs() < 1e-6,
        "cut {cut}, sampled {sampled} ({rects:?})"
    );
}

/// No merged outline of `rects` has a slit, a spur or an edge cut twice.
fn check_no_slit(rects: &[(f64, f64, f64, f64)]) {
    let (doc, ids) = doc_of(rects, CutMode::MergedOutline);
    let g = geometry(&doc);
    let f = flaws(&g, &ids);
    assert!(f.is_empty(), "{f:?} ({rects:?})");
}

proptest! {
    #![proptest_config(ci_config(48))]

    #[test]
    fn visible_outline_never_cuts_an_edge_twice(r in jittered_rects()) {
        check_cut_once(&r);
    }

    #[test]
    fn merged_area_matches_sampled_union(r in rects()) {
        check_merged_area(&r);
    }

    #[test]
    fn merged_outline_never_leaves_a_slit(r in jittered_rects()) {
        check_no_slit(&r);
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(512))]

    #[test]
    #[ignore = "random cases; run with --ignored"]
    fn visible_outline_never_cuts_an_edge_twice_full(r in jittered_rects()) {
        check_cut_once(&r);
    }

    #[test]
    #[ignore = "random cases; run with --ignored"]
    fn merged_area_matches_sampled_union_full(r in rects()) {
        check_merged_area(&r);
    }
}

// ---------------------------------------------------------------- session

fn session(dir: &tempfile::TempDir) -> Session {
    let profiles = ProfileStore::load(dir.path()).unwrap();
    // A send never makes the folder: it is there.
    std::fs::create_dir_all(dir.path().join("output")).unwrap();
    flatcraft_engine::machines::Machines::seeded(Some(dir.path().join("output")))
        .save(dir.path())
        .unwrap();
    let prefs = Preferences::default();
    Session::new(profiles, prefs, false, dir.path().to_path_buf())
}

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, params, Origin::User)
        .unwrap_or_else(|e| panic!("{id} failed: {e}"))
}

/// A filled square of side `w` at (`x`, `y`) on a 200 mm page.
fn square(s: &mut Session, x: f64, y: f64, w: f64, name: &str) -> u64 {
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="200mm" height="200mm" viewBox="0 0 200 200"><rect x="{x}" y="{y}" width="{w}" height="{w}"/></svg>"#
    );
    run(s, "object.import_svg", json!({ "svg": svg, "name": name }))["id"]
        .as_u64()
        .unwrap()
}

fn set_mode(s: &mut Session, ids: &[u64], mode: &str) {
    run(
        s,
        "object.set_cut_options",
        json!({ "ids": ids, "mode": mode }),
    );
}

#[test]
fn visible_outline_job_sends() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    let back = square(&mut s, 20.0, 20.0, 40.0, "back");
    let front = square(&mut s, 40.0, 40.0, 40.0, "front");
    set_mode(&mut s, &[back], "visible_outline");
    let input = JobInput::of(&s).unwrap();
    let built = job::build_input(&input).unwrap();
    assert!(
        built.warnings.iter().all(|w| !w.contains("kept")),
        "{:?}",
        built.warnings
    );
    // The back is cut as one open path, the front as a ring.
    let g = s.cut_geometry().unwrap();
    assert_eq!(g.pieces(ObjectId(back)).len(), 1);
    assert!(!closed(&g.pieces(ObjectId(back))[0].path));
    assert!(closed(&g.pieces(ObjectId(front))[0].path));
    let r = run(&mut s, "job.send", json!({ "name": "visible" }));
    let file = r["files"][0].as_str().unwrap().to_string();
    let bytes = std::fs::read(file).unwrap();
    assert!(bytes.ends_with(b"H\x03"));
    check_safe(&bytes).unwrap();
    // 160 mm of front ring and 120 mm of the back's visible edge.
    let cut = s.doc().last_job().unwrap().plan.cut_mm;
    assert!(cut > 279.0, "{cut}");
}

#[test]
fn merged_job_sends_one_ring_with_one_weed_box_per_object() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    let back = square(&mut s, 20.0, 20.0, 40.0, "back");
    let front = square(&mut s, 40.0, 40.0, 40.0, "front");
    set_mode(&mut s, &[back, front], "merged_outline");
    run(
        &mut s,
        "job.set_weeding",
        json!({ "box": true, "per_object": true }),
    );
    let input = JobInput::of(&s).unwrap();
    let built = job::build_input(&input).unwrap();
    let design: Vec<_> = built
        .plan
        .toolpaths
        .iter()
        .filter(|t| t.kind == flatcraft_path::plan::ToolpathKind::Cut)
        .collect();
    assert_eq!(design.len(), 1, "one welded ring");
    assert_eq!(design[0].source.object, ObjectId(back));
    assert!(
        built.warnings.iter().all(|w| !w.contains("front")),
        "nothing about the welded front object: {:?}",
        built.warnings
    );
    let boxes = built
        .plan
        .toolpaths
        .iter()
        .filter(|t| t.source.object == flatcraft_path::weed::WEED_BOX_OBJECT)
        .count();
    assert_eq!(boxes, 1, "one box around the weld");
    let r = run(&mut s, "job.send", json!({ "name": "merged" }));
    let bytes = std::fs::read(r["files"][0].as_str().unwrap()).unwrap();
    check_safe(&bytes).unwrap();
    // The union of two 40 mm squares shifted by 20 in both directions:
    // perimeter 4 x 40 + 4 x 20 = 240 mm, plus the box.
    let cut: f64 = design
        .iter()
        .map(|t| flatcraft_path::clean::length(&t.points))
        .sum();
    assert!((cut - 240.0).abs() < 1.0, "{cut}");
}

#[test]
fn new_cut_modes_round_trip_through_save_and_open() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    let a = square(&mut s, 20.0, 20.0, 40.0, "a");
    let b = square(&mut s, 40.0, 40.0, 40.0, "b");
    set_mode(&mut s, &[a], "merged_outline");
    set_mode(&mut s, &[b], "visible_outline");
    let path = dir.path().join("modes.flatcraft");
    run(&mut s, "project.save", json!({ "path": path }));
    let mut s2 = session(&dir);
    run(&mut s2, "project.open", json!({ "path": path }));
    let doc = &s2.doc().document;
    assert_eq!(doc.format_version, 1);
    assert_eq!(
        doc.get(ObjectId(a)).unwrap().cut.mode,
        CutMode::MergedOutline
    );
    assert_eq!(
        doc.get(ObjectId(b)).unwrap().cut.mode,
        CutMode::VisibleOutline
    );
    let st = run(&mut s2, "document.state", json!({}));
    let modes: Vec<&str> = st["objects"]
        .as_array()
        .unwrap()
        .iter()
        .map(|o| o["cut"]["mode"].as_str().unwrap())
        .collect();
    assert_eq!(modes, ["merged_outline", "visible_outline"]);
}

// ---------------------------------------------------------------- hints

fn issues(s: &mut Session) -> Vec<Value> {
    run(s, "document.check", json!({}))["issues"]
        .as_array()
        .unwrap()
        .clone()
}

fn fix_labels(issue: &Value) -> Vec<String> {
    issue["fixes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["label"].as_str().unwrap().to_string())
        .collect()
}

#[test]
fn the_overlap_hint_offers_merge_and_the_fix_clears_it() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    let a = square(&mut s, 20.0, 20.0, 40.0, "a");
    let b = square(&mut s, 40.0, 40.0, 40.0, "b");
    let all = issues(&mut s);
    let overlap = all
        .iter()
        .find(|i| i["code"] == "objects_overlap")
        .expect("overlap hint");
    assert_eq!(
        fix_labels(overlap),
        ["Merge into one outline", "Ignore for this object pair"]
    );
    let fix = &overlap["fixes"][0];
    assert_eq!(
        fix["args"],
        json!({ "ids": [a, b], "mode": "merged_outline" })
    );
    let before = s.doc().undo.undo_len();
    run(&mut s, "object.set_cut_options", fix["args"].clone());
    assert_eq!(s.doc().undo.undo_len(), before + 1, "one undo step");
    assert_eq!(issues(&mut s), Vec::<Value>::new(), "the hint is gone");
    // Undo brings both modes back, and the hint.
    run(&mut s, "edit.undo", json!({}));
    assert!(
        issues(&mut s)
            .iter()
            .any(|i| i["code"] == "objects_overlap")
    );
}

#[test]
fn merge_is_not_offered_when_it_would_not_weld() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    let a = square(&mut s, 20.0, 20.0, 40.0, "a");
    square(&mut s, 40.0, 40.0, 40.0, "b");
    // Another keep mode: they would not weld.
    run(
        &mut s,
        "object.set_keep",
        json!({ "ids": [a], "keep": "stencil" }),
    );
    let all = issues(&mut s);
    let overlap = all.iter().find(|i| i["code"] == "objects_overlap").unwrap();
    assert_eq!(fix_labels(overlap), ["Ignore for this object pair"]);

    // Only close (0.3 mm apart): merging does not bridge a gap.
    let mut s = session(&dir);
    square(&mut s, 20.0, 20.0, 40.0, "a");
    square(&mut s, 60.3, 20.0, 40.0, "b");
    let all = issues(&mut s);
    let close = all.iter().find(|i| i["code"] == "objects_close").unwrap();
    assert!(
        !fix_labels(close)
            .iter()
            .any(|l| l == "Merge into one outline"),
        "{close}"
    );
}

/// Its open pieces are no open paths, and its cut stops at the front
/// object's edge, so the knife does not cut through both: no hint at all.
#[test]
fn a_visible_outline_behind_raises_no_issue() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    let back = square(&mut s, 20.0, 20.0, 40.0, "back");
    square(&mut s, 40.0, 40.0, 40.0, "front");
    set_mode(&mut s, &[back], "visible_outline");
    assert_eq!(issues(&mut s), Vec::<Value>::new());
}

#[test]
fn merge_is_never_offered_for_a_visible_outline() {
    // The front object is in visible outline: nothing covers it, so both
    // rings are cut through each other, but merging would undo the mode.
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    square(&mut s, 20.0, 20.0, 40.0, "back");
    let front = square(&mut s, 40.0, 40.0, 40.0, "front");
    set_mode(&mut s, &[front], "visible_outline");
    let all = issues(&mut s);
    let overlap = all.iter().find(|i| i["code"] == "objects_overlap").unwrap();
    assert_eq!(fix_labels(overlap), ["Ignore for this object pair"]);
}

#[test]
fn what_is_seen_of_a_visible_outline_is_kept_and_weeded_around() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    let back = square(&mut s, 20.0, 20.0, 40.0, "back");
    square(&mut s, 40.0, 40.0, 40.0, "front");
    set_mode(&mut s, &[back], "visible_outline");
    run(
        &mut s,
        "job.set_weeding",
        json!({ "box": true, "lines": "both", "spacing_mm": 5 }),
    );
    let input = JobInput::of(&s).unwrap();
    let plan = job::build_input(&input).unwrap().plan;
    // The seen part of the back square and the front square are kept,
    // the sheet around them is waste.
    assert!(plan.kept.is_kept(Point::new(25.0, 25.0)));
    assert!(plan.kept.is_kept(Point::new(55.0, 30.0)));
    assert!(plan.kept.is_kept(Point::new(70.0, 70.0)));
    assert!(!plan.kept.is_kept(Point::new(10.0, 10.0)));
    // Weed lines run in the waste only: none crosses the back's seen part.
    let seen = |p: &Point| {
        p.x > 20.0 + 1e-6
            && p.x < 60.0 - 1e-6
            && p.y > 20.0 + 1e-6
            && p.y < 60.0 - 1e-6
            && !(p.x > 40.0 && p.y > 40.0)
    };
    let weeds: Vec<_> = plan
        .toolpaths
        .iter()
        .filter(|t| t.kind == flatcraft_path::plan::ToolpathKind::Weed)
        .collect();
    assert!(!weeds.is_empty());
    for t in weeds {
        for w in t.points.windows(2) {
            for k in 0..=10 {
                let p = w[0].lerp(w[1], f64::from(k) / 10.0);
                assert!(!seen(&p), "a weed line crosses the back at {p:?}");
            }
        }
    }
}

#[test]
fn a_covered_object_keeps_the_box_of_its_outlines() {
    // The box of a cross-object mode is the box of its outlines.
    let mut doc = Document::new(job_settings());
    let back = add(
        &mut doc,
        "back",
        vec![filled(rect(0.0, 0.0, 20.0, 20.0))],
        CutMode::VisibleOutline,
    );
    add(
        &mut doc,
        "front",
        vec![filled(rect(10.0, 10.0, 30.0, 30.0))],
        CutMode::ObjectOutlines,
    );
    let g = geometry(&doc);
    let b = g.bounds(back).unwrap();
    let want = Rect::new(0.0, 0.0, 20.0, 20.0);
    let off = (b.x0 - want.x0).abs()
        + (b.y0 - want.y0).abs()
        + (b.x1 - want.x1).abs()
        + (b.y1 - want.y1).abs();
    assert!(off < 1e-9, "{b:?}");
}

// ---------------------------------------------------------------- order

fn order(s: &Session) -> Vec<u64> {
    s.doc().document.objects.iter().map(|o| o.id.0).collect()
}

fn reorder(s: &mut Session, ids: &[u64], to: &str) -> Value {
    run(s, "object.reorder", json!({ "ids": ids, "to": to }))
}

#[test]
fn reordering_changes_the_visible_outline() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    let back = square(&mut s, 20.0, 20.0, 40.0, "back");
    let front = square(&mut s, 40.0, 40.0, 40.0, "front");
    set_mode(&mut s, &[back, front], "visible_outline");
    let open = |s: &Session, id: u64| {
        let g = s.cut_geometry().unwrap();
        !closed(&g.pieces(ObjectId(id))[0].path)
    };
    assert!(open(&s, back) && !open(&s, front));
    let before = s.doc().undo.undo_len();
    let r = reorder(&mut s, &[back], "front");
    assert_eq!(r["changed"], true);
    assert_eq!(r["order"], json!([front, back]));
    assert_eq!(s.doc().undo.undo_len(), before + 1, "one undo step");
    assert!(
        !open(&s, back) && open(&s, front),
        "the old back is in front now"
    );
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(order(&s), [back, front]);
    assert!(open(&s, back) && !open(&s, front));
}

#[test]
fn reorder_steps_one_object_and_changes_nothing_at_the_end() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    let a = square(&mut s, 10.0, 10.0, 10.0, "a");
    let b = square(&mut s, 30.0, 10.0, 10.0, "b");
    let c = square(&mut s, 50.0, 10.0, 10.0, "c");
    reorder(&mut s, &[a], "forward");
    assert_eq!(order(&s), [b, a, c]);
    reorder(&mut s, &[a], "forward");
    assert_eq!(order(&s), [b, c, a]);
    let before = s.doc().undo.undo_len();
    let r = reorder(&mut s, &[a], "front");
    assert_eq!(r["changed"], false);
    assert_eq!(s.doc().undo.undo_len(), before, "no step for no change");
    reorder(&mut s, &[a], "backward");
    assert_eq!(order(&s), [b, a, c]);
    reorder(&mut s, &[c], "back");
    assert_eq!(order(&s), [c, b, a]);
    // Two picked together keep their order and step together.
    reorder(&mut s, &[c, b], "forward");
    assert_eq!(order(&s), [a, c, b]);
}

#[test]
fn a_group_moves_and_is_passed_as_one_block() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    let a = square(&mut s, 10.0, 10.0, 10.0, "a");
    let c = square(&mut s, 30.0, 10.0, 10.0, "c");
    let b = square(&mut s, 50.0, 10.0, 10.0, "b");
    let d = square(&mut s, 70.0, 10.0, 10.0, "d");
    let g = run(&mut s, "object.group", json!({ "ids": [a, b] }))["group_id"]
        .as_u64()
        .unwrap();
    // The group goes to the front as one block, in its own order.
    reorder(&mut s, &[g], "front");
    assert_eq!(order(&s), [c, d, a, b]);
    // A step forward of d passes the whole group.
    reorder(&mut s, &[d], "forward");
    assert_eq!(order(&s), [c, a, b, d]);
    // A step back of the group passes c.
    reorder(&mut s, &[g], "backward");
    assert_eq!(order(&s), [a, b, c, d]);
    // A member picked on its own moves on its own.
    reorder(&mut s, &[a], "forward");
    assert_eq!(order(&s), [b, a, c, d]);
    let st = run(&mut s, "document.state", json!({}));
    let listed: Vec<u64> = st["objects"]
        .as_array()
        .unwrap()
        .iter()
        .map(|o| o["id"].as_u64().unwrap())
        .collect();
    assert_eq!(listed, order(&s), "document.state lists the stacking order");
}

// ---------------------------------------------------------------- scale

/// `n` squares of 8 mm on a grid, each overlapping its right and lower
/// neighbours by 1 mm, all in `mode`.
fn sheet(n: usize, mode: CutMode) -> Document {
    let mut doc = Document::new(job_settings());
    let side = (n as f64).sqrt().ceil() as usize;
    for k in 0..n {
        let (x, y) = ((k % side) as f64 * 7.0, (k / side) as f64 * 7.0);
        add(
            &mut doc,
            &format!("s{k}"),
            vec![filled(rect(x, y, x + 8.0, y + 8.0))],
            mode,
        );
    }
    doc
}

/// 400 discs of radius 6 mm, centres 0.4 mm apart across and 0.24 mm
/// down: every disc overlaps dozens of others, one weld.
fn dense_discs() -> Document {
    let mut doc = Document::new(job_settings());
    for k in 0..400 {
        let (cx, cy) = (50.0 + (k % 20) as f64 * 0.4, 50.0 + (k / 20) as f64 * 0.24);
        add(
            &mut doc,
            &format!("d{k}"),
            vec![filled(kurbo::Circle::new((cx, cy), 6.0).to_path(1e-3))],
            CutMode::MergedOutline,
        );
    }
    doc
}

/// Timing baseline (test profile, best of 3):
/// - Task 20c (its own scratch version of 400 dense discs, one weld):
///   45.9 ms before the seam fills, 66.8 ms with them.
/// - Task 22, `dense_discs` (rounder discs, flattened to 0.001 mm, so
///   slower; machine under load): 166 ms. Without the seam fills 144 ms
///   (the 22 ms they cost is the facing test of every near pair of
///   edges; no cheap win found). The neck search of thin bands added
///   117 ms here until convex shapes skipped it.
#[test]
#[ignore = "timing table; run with --ignored --nocapture"]
fn cross_object_pass_timing() {
    let doc = dense_discs();
    let best = (0..3)
        .map(|_| {
            let start = std::time::Instant::now();
            let g = build(&doc, None);
            assert!(!g.pieces(doc.objects[0].id).is_empty());
            start.elapsed()
        })
        .min()
        .unwrap();
    eprintln!("TIMING dense discs, one weld: first build {best:?} (best of 3)");
    for mode in [CutMode::MergedOutline, CutMode::VisibleOutline] {
        for n in [100, 200, 400] {
            let doc = sheet(n, mode);
            let start = std::time::Instant::now();
            let first = build(&doc, None);
            eprintln!("TIMING {mode:?} n={n}: first build {:?}", start.elapsed());
            // Move one object: the cross pass runs again on cached solos.
            let mut moved = doc.clone();
            moved.objects[0].transform.center_mm.x += 0.5;
            let start = std::time::Instant::now();
            let again = build(&moved, Some(&first));
            let t = start.elapsed();
            eprintln!(
                "TIMING {mode:?} n={n}: cross pass {t:?} ({} pieces on 0)",
                again.pieces(moved.objects[0].id).len()
            );
        }
    }
}

#[test]
fn a_step_inside_a_group_passes_one_sibling() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    let a = square(&mut s, 10.0, 10.0, 10.0, "a");
    let b = square(&mut s, 30.0, 10.0, 10.0, "b");
    let e = square(&mut s, 50.0, 10.0, 10.0, "e");
    let c = square(&mut s, 70.0, 10.0, 10.0, "c");
    run(&mut s, "object.group", json!({ "ids": [a, b, e] }));
    // One step among the three members, never out of the group.
    reorder(&mut s, &[a], "forward");
    assert_eq!(order(&s), [b, a, e, c]);
    reorder(&mut s, &[a], "forward");
    assert_eq!(order(&s), [b, e, a, c]);
    let r = reorder(&mut s, &[a], "forward");
    assert_eq!(r["changed"], false, "the front of its group");
    reorder(&mut s, &[a], "backward");
    assert_eq!(order(&s), [b, a, e, c]);
}

#[test]
fn a_step_inside_nested_groups_passes_a_sibling_group_as_a_whole() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    let a = square(&mut s, 10.0, 10.0, 10.0, "a");
    let b = square(&mut s, 30.0, 10.0, 10.0, "b");
    let e = square(&mut s, 50.0, 10.0, 10.0, "e");
    let f = square(&mut s, 70.0, 10.0, 10.0, "f");
    let c = square(&mut s, 90.0, 10.0, 10.0, "c");
    // Outer group {a, inner {b, e}, f}.
    let inner = run(&mut s, "object.group", json!({ "ids": [b, e] }))["group_id"]
        .as_u64()
        .unwrap();
    run(&mut s, "object.group", json!({ "ids": [a, inner, f] }));
    // a steps over the inner group as one sibling.
    reorder(&mut s, &[a], "forward");
    assert_eq!(order(&s), [b, e, a, f, c]);
    // b steps inside the inner group only.
    reorder(&mut s, &[b], "forward");
    assert_eq!(order(&s), [e, b, a, f, c]);
    assert_eq!(reorder(&mut s, &[b], "forward")["changed"], false);
    // The inner group is at the back of the outer group already; a step
    // forward passes a, as a whole.
    assert_eq!(reorder(&mut s, &[inner], "backward")["changed"], false);
    reorder(&mut s, &[inner], "forward");
    assert_eq!(order(&s), [a, e, b, f, c]);
    // f steps back over the inner group as a whole.
    reorder(&mut s, &[f], "backward");
    assert_eq!(order(&s), [a, f, e, b, c]);
}

// ---------------------------------------------------------------- review fixes

#[test]
fn a_near_coincident_edge_is_cut_once() {
    // The front square sits 0.004 mm lower than the back's top edge: the
    // back's top edge along it lies just outside the front, within the
    // join tolerance. Only the front cuts it.
    let mut doc = Document::new(job_settings());
    let back = add(
        &mut doc,
        "back",
        vec![filled(rect(0.0, 0.0, 20.0, 20.0))],
        CutMode::VisibleOutline,
    );
    let front = add(
        &mut doc,
        "front",
        vec![filled(rect(10.0, 0.004, 30.0, 20.004))],
        CutMode::ObjectOutlines,
    );
    let g = geometry(&doc);
    let segs = segments(&g, &[back, front]);
    for i in 0..segs.len() {
        for j in i + 1..segs.len() {
            let shared = shared_length_within(segs[i], segs[j], 0.011);
            assert!(
                shared < 0.035,
                "{:?} and {:?} share {shared}",
                segs[i],
                segs[j]
            );
        }
    }
    // The back still meets the front: nothing of its edge outside the
    // band is lost.
    assert!(
        (total_length(&g, &[back]) - 40.0).abs() < 0.05,
        "{}",
        total_length(&g, &[back])
    );
}

/// The length two segments share when they lie on one line, or within
/// `off` of it.
fn shared_length_within(a: (Point, Point), b: (Point, Point), off: f64) -> f64 {
    let d = a.1 - a.0;
    let len = d.hypot();
    if len == 0.0 {
        return 0.0;
    }
    let dist = |p: Point| d.cross(p - a.0).abs() / len;
    if dist(b.0) > off || dist(b.1) > off {
        return 0.0;
    }
    let t = |p: Point| d.dot(p - a.0) / len;
    let (b0, b1) = (t(b.0).min(t(b.1)), t(b.0).max(t(b.1)));
    (b1.min(len) - b0.max(0.0)).max(0.0)
}

#[test]
fn a_front_sliver_that_is_not_cut_covers_nothing() {
    // A filled strip 0.1 mm wide: below half the blade offset, so it is
    // not cut, and it must not cover the back's edge either.
    let mut doc = Document::new(job_settings());
    let back = add(
        &mut doc,
        "back",
        vec![filled(rect(0.0, 0.0, 20.0, 20.0))],
        CutMode::VisibleOutline,
    );
    let sliver = add(
        &mut doc,
        "sliver",
        vec![filled(rect(19.95, -5.0, 20.05, 25.0))],
        CutMode::ObjectOutlines,
    );
    let g = geometry(&doc);
    assert!(g.pieces(sliver).is_empty());
    assert_eq!(g.pieces(back).len(), 1);
    assert!(closed(&g.pieces(back)[0].path), "{:?}", g.pieces(back));
}

#[test]
fn a_seen_sliver_is_dropped_with_the_warning() {
    // The front covers all of the back but a 0.1 mm strip on the right.
    let mut doc = Document::new(job_settings());
    let back = add(
        &mut doc,
        "back",
        vec![filled(rect(0.0, 0.0, 20.0, 20.0))],
        CutMode::VisibleOutline,
    );
    add(
        &mut doc,
        "front",
        vec![filled(rect(-5.0, -5.0, 19.9, 25.0))],
        CutMode::ObjectOutlines,
    );
    let g = geometry(&doc);
    assert!(g.pieces(back).is_empty(), "{:?}", g.pieces(back));
    assert_eq!(g.facts(back).slivers, 1);
    assert!(
        g.warnings.iter().any(|w| w.contains("'back'")),
        "{:?}",
        g.warnings
    );
    assert!(!g.regions.contains_key(&back), "no kept outline for it");
}

#[test]
fn a_stroked_seen_sliver_is_cut_once_along_its_middle() {
    let mut doc = Document::new(job_settings());
    let mut plate = filled(rect(0.0, 0.0, 20.0, 20.0));
    plate.paint.stroke = Some(StrokeInfo {
        width_mm: 0.3,
        join: Join::Round,
        cap: Cap::Round,
    });
    let back = add(&mut doc, "back", vec![plate], CutMode::VisibleOutline);
    add(
        &mut doc,
        "front",
        vec![filled(rect(-5.0, -5.0, 19.9, 25.0))],
        CutMode::ObjectOutlines,
    );
    let g = geometry(&doc);
    let pieces = g.pieces(back);
    assert_eq!(pieces.len(), 1, "{pieces:?}");
    // Along the middle of the strip, x = 19.95 (a blunt end starts at a
    // corner, half the width off the middle).
    let v = vertices(&pieces[0].path);
    for p in &v {
        assert!((p.x - 19.95).abs() <= 0.05 + 1e-6, "{v:?}");
    }
    for p in &v[1..v.len() - 1] {
        assert!((p.x - 19.95).abs() < 1e-3, "{v:?}");
    }
    assert_eq!(g.facts(back).slivers, 0);
}

#[test]
fn a_thin_seen_strip_is_named_in_a_hint() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    let back = square(&mut s, 20.0, 20.0, 40.0, "back");
    // The front leaves a 0.2 mm strip of the back on the right.
    let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="200mm" height="200mm" viewBox="0 0 200 200"><rect x="10" y="10" width="49.8" height="60"/></svg>"#;
    run(
        &mut s,
        "object.import_svg",
        json!({ "svg": svg, "name": "front" }),
    );
    set_mode(&mut s, &[back], "visible_outline");
    let all = issues(&mut s);
    let hint = all
        .iter()
        .find(|i| i["code"] == "objects_close")
        .unwrap_or_else(|| panic!("{all:?}"));
    let msg = hint["message"].as_str().unwrap();
    assert!(
        msg.contains("'front' leaves only a 0.2 mm strip of 'back'"),
        "{msg}"
    );
    assert_eq!(fix_labels(hint), ["Ignore for this object pair"]);
}

#[test]
fn a_front_line_without_area_keeps_the_overlap_hint() {
    // A centre-line stroke covers nothing: the back is cut through it.
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    let back = square(&mut s, 20.0, 20.0, 40.0, "back");
    let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="200mm" height="200mm" viewBox="0 0 200 200"><path d="M10 40 H80" fill="none" stroke="black" stroke-width="0.3"/></svg>"#;
    run(
        &mut s,
        "object.import_svg",
        json!({ "svg": svg, "name": "line" }),
    );
    set_mode(&mut s, &[back], "visible_outline");
    assert!(
        issues(&mut s)
            .iter()
            .any(|i| i["code"] == "objects_overlap"),
        "{:?}",
        issues(&mut s)
    );
}

#[test]
fn the_overlap_hint_names_the_merged_outline() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    let w = square(&mut s, 20.0, 20.0, 40.0, "W");
    let m = square(&mut s, 50.0, 20.0, 40.0, "M");
    set_mode(&mut s, &[w, m], "merged_outline");
    // X overlaps M only.
    square(&mut s, 85.0, 30.0, 20.0, "X");
    let all = issues(&mut s);
    let overlap = all
        .iter()
        .find(|i| i["code"] == "objects_overlap")
        .unwrap_or_else(|| panic!("{all:?}"));
    let msg = overlap["message"].as_str().unwrap();
    assert!(
        msg.starts_with("The merged outline of 'W' and 'X'"),
        "{msg}"
    );
}

#[test]
fn a_cut_that_meets_a_front_edge_at_a_shallow_angle_reaches_it() {
    // The front's top edge crosses the back's top edge at about 8 degrees,
    // at (10, 0). The back's edge must run right up to it.
    let mut doc = Document::new(job_settings());
    let back = add(
        &mut doc,
        "back",
        vec![filled(rect(0.0, 0.0, 20.0, 20.0))],
        CutMode::VisibleOutline,
    );
    let slope = 8f64.to_radians().tan();
    let mut front = BezPath::new();
    front.move_to((0.0, 10.0 * slope));
    front.line_to((30.0, -20.0 * slope));
    front.line_to((30.0, 30.0));
    front.line_to((0.0, 30.0));
    front.close_path();
    add(
        &mut doc,
        "front",
        vec![filled(front)],
        CutMode::ObjectOutlines,
    );
    let g = geometry(&doc);
    let reaches = g
        .pieces(back)
        .iter()
        .flat_map(|p| vertices(&p.path))
        .any(|v| v.distance(Point::new(10.0, 0.0)) < 1e-6);
    assert!(reaches, "{:?}", g.pieces(back));
}
