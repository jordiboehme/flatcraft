//! Line styles in the cut: fold, tear-off and dashed lines are cut as
//! dashes after the solid pieces, None lines are not cut at all, and the
//! checks that look for what comes apart read dashes as no cut.

use crate::common;

use std::sync::Arc;

use common::*;
use flatcraft_core::document::{Object, ObjectId, Source};
use flatcraft_core::line_style::{LineStyle, RingId};
use flatcraft_core::test_pattern::{Ladder, PatternSize, PatternTest, TestPattern};
use flatcraft_engine::cutgeom::{CutGeometry, CutPiece, objects_cut_geometry};
use flatcraft_engine::job::JobInput;
use flatcraft_engine::session::Session;
use kurbo::{BezPath, PathEl, Point};
use serde_json::{Value, json};

/// The hole of `LETTER_O`: ring 1.
const O_HOLE: usize = 1;
/// The outer edge of `LETTER_O`: ring 0.
const O_EDGE: usize = 0;

/// An open line from 10,10 to 70,10 stroked 3 mm wide.
const WIDE_STROKE: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="80mm" height="20mm" viewBox="0 0 80 20"><path d="M10 10H70" fill="none" stroke="#000" stroke-width="3"/></svg>"##;

/// A 30 mm square.
const SQUARE: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="30mm" height="30mm" viewBox="0 0 30 30"><path d="M0 0H30V30H0Z"/></svg>"#;

/// Two filled squares, each a path of its own: a 20 mm one, and inside it
/// one 0.3 mm in from its edge, so a thin strip lies between their edges.
const FRAMED: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="20mm" height="20mm" viewBox="0 0 20 20"><path d="M0 0H20V20H0Z"/><path d="M0.3 0.3H19.7V19.7H0.3Z"/></svg>"#;

fn obj_mut(s: &mut Session, id: u64) -> &mut Object {
    s.doc_mut().document.get_mut(ObjectId(id)).unwrap()
}

/// Sets the style of base ring `ring` of `id` straight in the document.
fn set_ring(s: &mut Session, id: u64, ring: usize, style: LineStyle) {
    let o = obj_mut(s, id);
    let key = flatcraft_engine::shapes::view::index_now(o).rings[ring].key;
    let object = o.line_style.clone();
    o.line_styles.set(RingId::Ring(key), Some(style), &object);
}

/// Sets the style of the whole object `id` straight in the document.
fn set_style(s: &mut Session, id: u64, style: LineStyle) {
    obj_mut(s, id).line_style = style;
}

fn cut(s: &Session) -> Arc<CutGeometry> {
    s.cut_geometry().unwrap()
}

fn pieces(s: &Session, id: u64) -> Vec<CutPiece> {
    cut(s).pieces(ObjectId(id)).to_vec()
}

fn is_closed(p: &BezPath) -> bool {
    p.elements().last() == Some(&PathEl::ClosePath)
}

/// The points of a piece, flattened within 0.001 mm.
fn points(p: &BezPath) -> Vec<Point> {
    let mut out = Vec::new();
    kurbo::flatten(p, 0.001, |el| match el {
        PathEl::MoveTo(q) | PathEl::LineTo(q) => out.push(q),
        _ => {}
    });
    out
}

/// The length of a piece, its closing line included.
fn length(p: &BezPath) -> f64 {
    let mut q = points(p);
    if is_closed(p)
        && let Some(first) = q.first().copied()
    {
        q.push(first);
    }
    q.windows(2).map(|w| w[0].distance(w[1])).sum()
}

/// The distance from `p` to the closed polyline `ring`.
fn to_ring(p: Point, ring: &[Point]) -> f64 {
    (0..ring.len())
        .map(|i| {
            let line = kurbo::Line::new(ring[i], ring[(i + 1) % ring.len()]);
            kurbo::ParamCurveNearest::nearest(&line, p, 1e-9)
                .distance_sq
                .sqrt()
        })
        .fold(f64::INFINITY, f64::min)
}

fn issues(v: &Value) -> Vec<Value> {
    v["issues"].as_array().cloned().unwrap_or_default()
}

fn codes(s: &mut Session) -> Vec<String> {
    issues(&run(s, "document.check", json!({})))
        .iter()
        .map(|i| i["code"].as_str().unwrap().to_string())
        .collect()
}

/// Imports `svg` with its box's top-left at `(x, y)`.
fn place(s: &mut Session, svg: &str, x: f64, y: f64) -> u64 {
    let id = import_svg(s, "shape", svg);
    run(
        s,
        "object.move",
        json!({ "ids": [id], "x_mm": x, "y_mm": y }),
    );
    id
}

#[test]
fn a_fold_hole_is_cut_as_dashes_along_its_edge() {
    let d = dirs();
    let mut s = session(&d);
    let id = place(&mut s, LETTER_O, 20.0, 20.0);
    set_ring(&mut s, id, O_HOLE, LineStyle::fold());
    let hole = &placed_rings(&s, id)[O_HOLE];
    let p = pieces(&s, id);
    assert!(p.len() > 2, "{} pieces", p.len());
    // The outer edge is one closed solid piece, first.
    assert!(!p[0].dash);
    assert!(is_closed(&p[0].path));
    assert!((length(&p[0].path) - 80.0).abs() < 0.01);
    // Every other piece is a dash of the hole, open, on its edge.
    for d in &p[1..] {
        assert!(d.dash);
        assert!(!is_closed(&d.path));
        assert_eq!(d.source, Some(0));
        for q in points(&d.path) {
            assert!(to_ring(q, hole) < 1e-6, "{q:?} is off the hole");
        }
    }
    let cut_len: f64 = p[1..].iter().map(|d| length(&d.path)).sum();
    // A 40 mm hole with 1 mm cuts and 2 mm gaps cuts about a third.
    assert!(cut_len > 10.0 && cut_len < 17.0, "{cut_len}");
}

#[test]
fn a_dashed_stroke_is_dashed_along_its_centre_line() {
    let d = dirs();
    let mut s = session(&d);
    let id = place(&mut s, WIDE_STROKE, 0.0, 0.0);
    run(
        &mut s,
        "object.set_cut_options",
        json!({ "ids": [id], "strokes": "outline" }),
    );
    // Solid, the 3 mm stroke is cut around both its edges.
    let solid = pieces(&s, id);
    assert_eq!(solid.len(), 1);
    assert!(is_closed(&solid[0].path));
    set_style(&mut s, id, LineStyle::dashed());
    let centre = &placed_rings(&s, id)[0];
    let y = centre[0].y;
    let p = pieces(&s, id);
    // 60 mm of 3 mm dashes and 2 mm gaps: 12 dashes.
    assert_eq!(p.len(), 12, "{p:?}");
    for d in &p {
        assert!(d.dash);
        assert!(!is_closed(&d.path));
        for q in points(&d.path) {
            assert!((q.y - y).abs() < 1e-6, "{q:?} is off the centre line");
        }
    }
}

#[test]
fn none_lines_are_not_cut_but_listed() {
    let d = dirs();
    let mut s = session(&d);
    let id = place(&mut s, LETTER_O, 20.0, 20.0);
    set_ring(&mut s, id, O_HOLE, LineStyle::None);
    let hole = placed_rings(&s, id)[O_HOLE].clone();
    let g = cut(&s);
    let p = g.pieces(ObjectId(id));
    assert_eq!(p.len(), 1, "only the outer edge is cut");
    assert!(!p[0].dash);
    assert!(points(&p[0].path).iter().all(|q| to_ring(*q, &hole) > 1.0));
    let uncut = &g.uncut[&ObjectId(id)];
    assert_eq!(uncut.len(), 1);
    assert_eq!(uncut[0].ring, Some(O_HOLE));
    assert_eq!(uncut[0].style, LineStyle::None);
    assert!(
        points(&uncut[0].path)
            .iter()
            .all(|q| to_ring(*q, &hole) < 1e-6)
    );
    // The box is the box of what is cut: the outer edge.
    let b = g.bounds(ObjectId(id)).unwrap();
    assert!((b.width() - 20.0).abs() < 0.01);

    // The whole object None: nothing is cut, every line is listed.
    set_style(&mut s, id, LineStyle::None);
    obj_mut(&mut s, id).line_styles = Default::default();
    let g = cut(&s);
    assert!(g.pieces(ObjectId(id)).is_empty());
    assert_eq!(g.uncut[&ObjectId(id)].len(), 2);
    assert_eq!(g.bounds(ObjectId(id)), None);
}

#[test]
fn fold_rings_hold_the_material() {
    let d = dirs();
    let mut s = session(&d);
    run(&mut s, "job.set_material", json!({ "id": "copy-paper" }));
    // A stencil O: cut solid, its counter falls out.
    let id = place(&mut s, LETTER_O, 20.0, 20.0);
    run(
        &mut s,
        "object.set_keep",
        json!({ "ids": [id], "keep": "stencil" }),
    );
    assert!(codes(&mut s).contains(&"floating_islands".to_string()));
    // In the middle of the O's band, between its edge and its counter.
    let band = Point::new(22.5, 30.0);
    let kept = |s: &Session| {
        flatcraft_engine::job::build(s)
            .unwrap()
            .plan
            .kept
            .is_kept(band)
    };
    assert!(!kept(&s), "the band is the stencil's cut-out");
    // Its outer edge folded: the band stays in the sheet, nothing falls.
    set_ring(&mut s, id, O_EDGE, LineStyle::fold());
    assert!(
        !codes(&mut s).contains(&"floating_islands".to_string()),
        "a fold line holds the material"
    );
    assert!(kept(&s), "the fold line does not cut the band out");
}

#[test]
fn a_folded_counter_stays_joined_to_the_band() {
    let d = dirs();
    let mut s = session(&d);
    run(&mut s, "job.set_material", json!({ "id": "copy-paper" }));
    let id = place(&mut s, LETTER_O, 20.0, 20.0);
    run(
        &mut s,
        "object.set_keep",
        json!({ "ids": [id], "keep": "stencil" }),
    );
    assert!(codes(&mut s).contains(&"floating_islands".to_string()));
    // The counter folded: it is not cut free of the band, so nothing
    // floats on its own.
    set_ring(&mut s, id, O_HOLE, LineStyle::fold());
    let c = codes(&mut s);
    assert!(!c.contains(&"floating_islands".to_string()), "{c:?}");
}

#[test]
fn a_tear_off_line_is_no_neighbour() {
    let d = dirs();
    let mut s = session(&d);
    place(&mut s, SQUARE, 20.0, 20.0);
    let line = run(
        &mut s,
        "object.add_basic_shape",
        json!({ "kind": "line", "center_mm": [35, 35], "settings": { "length_mm": 50 } }),
    )["id"]
        .as_u64()
        .unwrap();
    let pair = |c: &[String]| {
        c.iter()
            .any(|c| c == "objects_close" || c == "objects_overlap")
    };
    // A new line starts as Fold: cut through first.
    set_style(&mut s, line, LineStyle::Cut);
    assert!(
        codes(&mut s).contains(&"objects_overlap".to_string()),
        "a solid line across the square cuts into it"
    );
    set_style(&mut s, line, LineStyle::tear_off());
    let c = codes(&mut s);
    assert!(!pair(&c), "{c:?}");
    let dashes = pieces(&s, line);
    assert!(dashes.iter().all(|p| p.dash));
    // The job cuts each dash as it is: no overcut closes a gap.
    let built = flatcraft_engine::job::build(&s).unwrap();
    let cuts: Vec<f64> = built
        .plan
        .toolpaths
        .iter()
        .filter(|t| t.kind == flatcraft_path::ToolpathKind::Cut && t.source.object.0 == line)
        .map(|t| t.points.windows(2).map(|w| w[0].distance(w[1])).sum())
        .collect();
    let want: Vec<f64> = dashes.iter().map(|d| length(&d.path)).collect();
    assert_eq!(cuts.len(), want.len());
    for (cut, want) in cuts.iter().zip(&want) {
        assert!((cut - want).abs() < 1e-6, "{cut} for a {want} mm dash");
    }
    assert!(built.warnings.is_empty(), "{:?}", built.warnings);
}

#[test]
fn dashes_are_no_open_paths_or_slivers() {
    let d = dirs();
    let mut s = session(&d);
    let id = place(&mut s, FRAMED, 20.0, 20.0);
    let solid = codes(&mut s);
    assert!(solid.contains(&"thin_slivers".to_string()), "{solid:?}");
    set_ring(&mut s, id, 1, LineStyle::fold());
    let c = codes(&mut s);
    assert!(!c.contains(&"thin_slivers".to_string()), "{c:?}");
    assert!(!c.contains(&"open_paths".to_string()), "{c:?}");
    assert!(pieces(&s, id).iter().any(|p| p.dash));

    // A dash of a test pattern's square without overcut gets no overcut
    // of its own: it is an open line.
    let pattern = add_pattern(&mut s);
    set_style(&mut s, pattern, LineStyle::fold());
    let input = JobInput::of(&s).unwrap();
    let p = input.cut_geometry().pieces(ObjectId(pattern)).to_vec();
    assert!(p.iter().any(|p| {
        p.dash && p.label.as_deref() == Some(flatcraft_engine::patterns::NO_OVERCUT_LABEL)
    }));
    for (id, i) in input.piece_overcuts().keys() {
        assert!(!input.cut_geometry().pieces(*id)[*i].dash, "{id:?} {i}");
    }
}

#[test]
fn a_style_change_is_never_served_from_the_cache() {
    let d = dirs();
    let mut s = session(&d);
    let id = place(&mut s, LETTER_O, 20.0, 20.0);
    let input = JobInput::unbuilt(&s).unwrap();
    let (tol, width) = (input.tolerance_mm(), input.min_width_mm());
    let first = objects_cut_geometry(&input.objects, tol, width, None);
    assert_eq!(first.pieces(ObjectId(id)).len(), 2);
    // The same geometry `Arc`, placed the same: only the style changes.
    set_style(&mut s, id, LineStyle::fold());
    let input = JobInput::unbuilt(&s).unwrap();
    let again = objects_cut_geometry(&input.objects, tol, width, Some(&first));
    assert!(!Arc::ptr_eq(&first, &again));
    let p = again.pieces(ObjectId(id));
    assert!(p.len() > 2 && p.iter().all(|p| p.dash), "{p:?}");
    // And back: solid again.
    set_style(&mut s, id, LineStyle::Cut);
    let input = JobInput::unbuilt(&s).unwrap();
    let back = objects_cut_geometry(&input.objects, tol, width, Some(&again));
    assert_eq!(back.pieces(ObjectId(id)), first.pieces(ObjectId(id)));
    // The session's own cache too.
    set_style(&mut s, id, LineStyle::tear_off());
    let p = pieces(&s, id);
    assert!(p.iter().all(|p| p.dash), "{p:?}");
}

/// Adds a test pattern with the square without overcut at 100,100.
fn add_pattern(s: &mut Session) -> u64 {
    let p = TestPattern {
        tests: [PatternTest::OvercutPair].into_iter().collect(),
        size: PatternSize::Width(60.0),
        ladder: Ladder {
            start_force: 12,
            step: 2,
            count: 5,
        },
    };
    let doc = &mut s.doc_mut().document;
    let id = doc.add(
        String::new(),
        Source::Svg {
            name: String::new(),
            bytes: Arc::from(Vec::new()),
        },
        Vec::new(),
    );
    *doc.get_mut(id).unwrap() =
        flatcraft_engine::patterns::object::new_object(id, p, Point::new(100.0, 100.0));
    id.0
}

/// A square frame, 60 mm wide, with a 10 mm stroke.
const FRAME: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="60mm" height="60mm" viewBox="0 0 60 60"><path fill-rule="evenodd" d="M0 0H60V60H0Z M10 10V50H50V10Z"/></svg>"#;

/// An open line from 10,10 to 70,10 stroked 0.7 mm wide: thinner than
/// the blade's smallest shape, wider than a hairline.
const THIN_STROKE: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="80mm" height="20mm" viewBox="0 0 80 20"><path d="M10 10H70" fill="none" stroke="#000" stroke-width="0.7"/></svg>"##;

#[test]
fn the_dashes_of_an_object_welded_by_a_bridge_are_cut() {
    let d = dirs();
    let mut s = session(&d);
    let back = place(&mut s, FRAME, 40.0, 40.0);
    let front = place(&mut s, LETTER_O, 110.0, 60.0);
    run(
        &mut s,
        "object.set_keep",
        json!({ "ids": [back, front], "keep": "pieces" }),
    );
    set_ring(&mut s, front, O_HOLE, LineStyle::fold());
    run(
        &mut s,
        "object.add_bridge",
        json!({ "points_mm": [[95.0, 62.0], [112.0, 62.0]], "width_mm": 2.0 }),
    );
    let g = cut(&s);
    assert_eq!(g.merged_into.get(&ObjectId(front)), Some(&ObjectId(back)));
    assert!(g.pieces(ObjectId(front)).is_empty());
    let dashes: Vec<CutPiece> = g
        .pieces(ObjectId(back))
        .iter()
        .filter(|p| p.dash)
        .cloned()
        .collect();
    assert!(dashes.len() > 2, "{} dashes", dashes.len());
    // After every solid piece of the holder.
    let first_dash = g
        .pieces(ObjectId(back))
        .iter()
        .position(|p| p.dash)
        .unwrap();
    assert!(
        g.pieces(ObjectId(back))[first_dash..]
            .iter()
            .all(|p| p.dash)
    );
    let hole = &placed_rings(&s, front)[O_HOLE];
    for d in &dashes {
        assert_eq!(d.source, None);
        assert!(points(&d.path).iter().all(|q| to_ring(*q, hole) < 1e-6));
    }
    // The job cuts them.
    let on_hole = |pts: &[Point]| pts.iter().all(|q| to_ring(*q, hole) < 1e-3);
    let built = flatcraft_engine::job::build(&s).unwrap();
    let cut_dashes = built
        .plan
        .toolpaths
        .iter()
        .filter(|t| t.kind == flatcraft_path::ToolpathKind::Cut && !t.closed)
        .filter(|t| on_hole(&t.points))
        .count();
    assert_eq!(cut_dashes, dashes.len());
    // And the export writes them.
    let input = JobInput::of(&s).unwrap();
    let doc = flatcraft_engine::export::collect(&input, None, false).unwrap();
    let written = doc
        .objects
        .iter()
        .flat_map(|o| &o.shapes)
        .filter(|sh| !sh.closed && on_hole(&sh.points))
        .count();
    assert_eq!(written, dashes.len());
}

#[test]
fn a_stroke_not_cut_solid_has_no_stroke_hints() {
    let d = dirs();
    let mut s = session(&d);
    let id = place(&mut s, THIN_STROKE, 20.0, 20.0);
    let has = |s: &mut Session, code: &str| codes(s).iter().any(|c| c == code);
    for strokes in ["outline", "auto"] {
        run(
            &mut s,
            "object.set_cut_options",
            json!({ "ids": [id], "strokes": strokes }),
        );
        let code = if strokes == "outline" {
            "hairline"
        } else {
            "strokes_cut_once"
        };
        set_style(&mut s, id, LineStyle::Cut);
        assert!(has(&mut s, code), "solid, {strokes}: {code}");
        for style in [LineStyle::None, LineStyle::fold()] {
            set_style(&mut s, id, style.clone());
            assert!(!has(&mut s, "hairline"), "{style:?}, {strokes}");
            assert!(!has(&mut s, "strokes_cut_once"), "{style:?}, {strokes}");
        }
    }
}

// ------------------------------------------------------------ welds, bridges and every output

/// An open line from 125,5 to 5,5: drawn away from the home corner.
const BACKWARDS: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="130mm" height="10mm" viewBox="0 0 130 10"><path d="M125 5H5" fill="none" stroke="#000" stroke-width="0.2"/></svg>"##;

/// An open vertical line 50 mm long, at x = 5.
const UPRIGHT: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="10mm" height="50mm" viewBox="0 0 10 50"><path d="M5 0V50" fill="none" stroke="#000" stroke-width="0.2"/></svg>"##;

/// An L, 30 x 20 mm: not the same when flipped.
const ELL: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="30mm" height="20mm" viewBox="0 0 30 20"><path d="M0 0H10V10H30V20H0Z"/></svg>"#;

fn set_mode(s: &mut Session, ids: &[u64], mode: &str) {
    run(
        s,
        "object.set_cut_options",
        json!({ "ids": ids, "mode": mode }),
    );
}

/// The cut toolpaths of object `id` in a plan, in cut order.
fn cuts_of(plan: &flatcraft_path::CutPlan, id: u64) -> Vec<&flatcraft_path::Toolpath> {
    plan.toolpaths
        .iter()
        .filter(|t| t.kind == flatcraft_path::ToolpathKind::Cut && t.source.object.0 == id)
        .collect()
}

fn poly_len(pts: &[Point]) -> f64 {
    pts.windows(2).map(|w| w[0].distance(w[1])).sum()
}

/// The ends of a piece.
fn ends(p: &BezPath) -> (Point, Point) {
    let q = points(p);
    (q[0], *q.last().unwrap())
}

/// The square ring with corners `(x0, y0)` and `(x1, y1)`.
fn square_ring(x0: f64, y0: f64, x1: f64, y1: f64) -> Vec<Point> {
    vec![
        Point::new(x0, y0),
        Point::new(x1, y0),
        Point::new(x1, y1),
        Point::new(x0, y1),
    ]
}

fn strictly_inside(q: Point, x0: f64, y0: f64, x1: f64, y1: f64) -> bool {
    q.x > x0 + 1e-6 && q.x < x1 - 1e-6 && q.y > y0 + 1e-6 && q.y < y1 - 1e-6
}

/// A session that steers the blade on the host (an arc at every corner).
fn host_session(d: &Dirs) -> Session {
    let plotters = d.config.path().join("plotters");
    std::fs::create_dir_all(&plotters).unwrap();
    std::fs::write(
        plotters.join("host-steer.toml"),
        "id = \"host-steer\"\nname = \"Host steer\"\ninherits = \"file-output-gpgl-cameo2\"\nknife_compensation = { Host = { offset_mm = 0.25, pivot_threshold_deg = 0.0 } }\n",
    )
    .unwrap();
    let mut s = session(d);
    run(&mut s, "job.set_plotter", json!({ "id": "host-steer" }));
    s
}

fn machine(s: &Session, name: &str) -> flatcraft_engine::machines::Machine {
    s.machines
        .list
        .iter()
        .find(|m| m.name == name)
        .unwrap_or_else(|| panic!("no machine {name}"))
        .clone()
}

fn frozen(s: &Session) -> flatcraft_engine::jobs::FrozenJob {
    flatcraft_engine::jobs::freeze(s, s.doc().id(), &machine(s, "File Output"), None, None)
        .unwrap_or_else(|e| panic!("freeze failed: {e}"))
}

#[test]
fn merged_outline_dashes_the_weld_with_the_backmost_style() {
    let d = dirs();
    let mut s = session(&d);
    let back = place(&mut s, SQUARE, 20.0, 20.0);
    let front = place(&mut s, SQUARE, 35.0, 35.0);
    set_mode(&mut s, &[back, front], "merged_outline");
    let inside = Point::new(40.0, 40.0);
    let kept = |s: &Session| {
        flatcraft_engine::job::build(s)
            .unwrap()
            .plan
            .kept
            .is_kept(inside)
    };
    // The front folded only: the weld is its backmost object's, cut solid.
    set_style(&mut s, front, LineStyle::fold());
    let g = cut(&s);
    assert_eq!(g.merged_into.get(&ObjectId(front)), Some(&ObjectId(back)));
    let p = g.pieces(ObjectId(back));
    assert!(!p.is_empty() && p.iter().all(|p| !p.dash), "{p:?}");
    assert!(kept(&s), "a solid weld is a piece");

    // The back folded: the whole weld outline is dashed.
    set_style(&mut s, front, LineStyle::Cut);
    set_style(&mut s, back, LineStyle::fold());
    let g = cut(&s);
    assert_eq!(g.merged_into.get(&ObjectId(front)), Some(&ObjectId(back)));
    assert!(g.pieces(ObjectId(front)).is_empty());
    let p = g.pieces(ObjectId(back));
    // 180 mm of outline in 1 mm cuts and 2 mm gaps.
    assert!(p.len() > 40, "{} dashes", p.len());
    let a = square_ring(20.0, 20.0, 50.0, 50.0);
    let b = square_ring(35.0, 35.0, 65.0, 65.0);
    for d in p {
        assert!(d.dash && !is_closed(&d.path), "{d:?}");
        for q in points(&d.path) {
            let on_a = to_ring(q, &a) < 1e-6 && !strictly_inside(q, 35.0, 35.0, 65.0, 65.0);
            let on_b = to_ring(q, &b) < 1e-6 && !strictly_inside(q, 20.0, 20.0, 50.0, 50.0);
            assert!(on_a || on_b, "{q:?} is off the weld's outline");
        }
    }
    let cut_len: f64 = p.iter().map(|d| length(&d.path)).sum();
    assert!(cut_len > 50.0 && cut_len < 70.0, "{cut_len}");
    assert!(!g.regions.contains_key(&ObjectId(back)));
    assert!(!g.seen_shapes.contains_key(&ObjectId(back)));
    assert!(!kept(&s), "a dashed weld keeps no material");
}

#[test]
fn per_line_styles_are_unused_in_visible_outline() {
    let d = dirs();
    let mut s = session(&d);
    let id = place(&mut s, LETTER_O, 20.0, 20.0);
    set_mode(&mut s, &[id], "visible_outline");
    set_style(&mut s, id, LineStyle::fold());
    // An exception on the hole: Visible outline reads the object's style.
    set_ring(&mut s, id, O_HOLE, LineStyle::Cut);
    let rings = placed_rings(&s, id);
    let p = pieces(&s, id);
    assert!(p.len() > 8, "{p:?}");
    assert!(p.iter().all(|p| p.dash && !is_closed(&p.path)), "{p:?}");
    let on = |ring: &[Point]| {
        p.iter()
            .filter(|d| points(&d.path).iter().all(|q| to_ring(*q, ring) < 1e-6))
            .count()
    };
    assert!(on(&rings[O_HOLE]) > 2, "the hole is folded too");
    assert!(on(&rings[O_EDGE]) > 2);
    assert_eq!(on(&rings[O_HOLE]) + on(&rings[O_EDGE]), p.len());
    let g = cut(&s);
    assert!(!g.regions.contains_key(&ObjectId(id)));
    assert!(!g.uncut.contains_key(&ObjectId(id)));
}

#[test]
fn a_bridge_never_leaves_a_dash_stub() {
    let d = dirs();
    let mut s = session(&d);
    let back = place(&mut s, FRAME, 40.0, 40.0);
    let front = place(&mut s, LETTER_O, 110.0, 60.0);
    run(
        &mut s,
        "object.set_keep",
        json!({ "ids": [back, front], "keep": "pieces" }),
    );
    let bridge = run(
        &mut s,
        "object.add_bridge",
        json!({ "points_mm": [[95.0, 62.0], [112.0, 62.0]], "width_mm": 2.0 }),
    )["id"]
        .as_u64()
        .unwrap();
    // A fold line straight across the bridge, in the waste between them.
    let line = place(&mut s, UPRIGHT, 105.0, 38.0);
    set_style(&mut s, line, LineStyle::fold());
    let g = cut(&s);
    let layer = g.bridges.as_ref().unwrap();
    assert_eq!(layer.spans_used(ObjectId(bridge)), 1);
    let x = placed_rings(&s, line)[0][0].x;
    assert!(x > 101.0 && x < 109.0, "{x}");
    let p = g.pieces(ObjectId(line));
    assert!(p.len() > 8, "{p:?}");
    for d in p {
        assert!(d.dash);
        assert!(
            length(&d.path) >= 1.0 - 1e-6,
            "a {} mm stub",
            length(&d.path)
        );
        let (a, b) = ends(&d.path);
        let (lo, hi) = (a.y.min(b.y), a.y.max(b.y));
        // The band runs from y 61 to 63.
        assert!(
            hi <= 61.0 || lo >= 63.0,
            "a dash at y {lo}..{hi} in the bridge"
        );
    }
    assert!(p.iter().any(|d| ends(&d.path).0.y < 61.0));
    assert!(p.iter().any(|d| ends(&d.path).0.y > 63.0));
}

#[test]
fn a_perforated_outline_is_no_closed_cut() {
    for host in [false, true] {
        let d = dirs();
        let mut s = if host { host_session(&d) } else { session(&d) };
        let id = place(&mut s, SQUARE, 20.0, 20.0);
        run(
            &mut s,
            "object.set_keep",
            json!({ "ids": [id], "keep": "pieces" }),
        );
        run(
            &mut s,
            "object.set_cut_options",
            json!({ "ids": [id], "overcut_mm": 1.0 }),
        );
        set_style(&mut s, id, LineStyle::tear_off());
        let dashes = pieces(&s, id);
        assert!(dashes.len() > 4 && dashes.iter().all(|p| p.dash));
        let built = flatcraft_engine::job::build(&s).unwrap();
        let cuts = cuts_of(&built.plan, id);
        assert_eq!(cuts.len(), dashes.len(), "host {host}");
        for t in &cuts {
            assert!(!t.closed, "host {host}: a closed toolpath");
            assert_eq!(t.laps, 1);
            // Each toolpath is one dash as it is: no overcut past its end
            // and no lead-in into the piece.
            let len = poly_len(&t.points);
            let (first, last) = (t.points[0], *t.points.last().unwrap());
            let dash = dashes
                .iter()
                .find(|d| {
                    let (a, b) = ends(&d.path);
                    (a.distance(first) < 1e-6 && b.distance(last) < 1e-6)
                        || (b.distance(first) < 1e-6 && a.distance(last) < 1e-6)
                })
                .unwrap_or_else(|| panic!("host {host}: {:?} is no dash", t.points));
            assert!(
                (len - length(&dash.path)).abs() < 1e-6,
                "host {host}: {len}"
            );
        }
        assert!(
            !built.plan.kept.is_kept(Point::new(35.0, 35.0)),
            "a perforated sticker is not cut out"
        );
    }
}

#[test]
fn the_dashes_of_a_run_are_cut_in_order() {
    let d = dirs();
    let mut s = session(&d);
    place(&mut s, SQUARE, 20.0, 40.0);
    let id = place(&mut s, BACKWARDS, 10.0, 10.0);
    set_style(&mut s, id, LineStyle::fold());
    let dashes = pieces(&s, id);
    assert!(dashes.len() > 20);
    // Listed in path order, from the far end back toward the home.
    assert!(ends(&dashes[0].path).0.x > ends(&dashes[1].path).0.x);
    let built = flatcraft_engine::job::build(&s).unwrap();
    let all: Vec<&flatcraft_path::Toolpath> = built
        .plan
        .toolpaths
        .iter()
        .filter(|t| t.kind == flatcraft_path::ToolpathKind::Cut)
        .collect();
    let at: Vec<usize> = all
        .iter()
        .enumerate()
        .filter(|(_, t)| t.source.object.0 == id)
        .map(|(i, _)| i)
        .collect();
    assert_eq!(at.len(), dashes.len());
    // One after the other: nothing else is cut between them.
    assert!(
        at.windows(2).all(|w| w[1] == w[0] + 1),
        "one after the other"
    );
    // Each toolpath is one whole dash, from either of its ends.
    let dash_of = |t: &flatcraft_path::Toolpath| -> usize {
        let (first, last) = (t.points[0], *t.points.last().unwrap());
        dashes
            .iter()
            .position(|d| {
                let (a, b) = ends(&d.path);
                ((a.distance(first) < 1e-6 && b.distance(last) < 1e-6)
                    || (b.distance(first) < 1e-6 && a.distance(last) < 1e-6))
                    && (poly_len(&t.points) - length(&d.path)).abs() < 1e-6
            })
            .unwrap_or_else(|| panic!("{:?} is no whole dash", t.points))
    };
    let order: Vec<usize> = at.iter().map(|&i| dash_of(all[i])).collect();
    // Along the line, from whichever end the planner reaches first.
    let forward: Vec<usize> = (0..dashes.len()).collect();
    let backward: Vec<usize> = (0..dashes.len()).rev().collect();
    assert!(order == forward || order == backward, "{order:?}");
}

#[test]
fn a_pen_step_draws_dashes_and_leaves_none_out() {
    let d = dirs();
    let mut s = session(&d);
    let id = place(&mut s, LETTER_O, 20.0, 20.0);
    set_ring(&mut s, id, O_EDGE, LineStyle::fold());
    set_ring(&mut s, id, O_HOLE, LineStyle::None);
    let pen = run(&mut s, "steps.add", json!({ "tool": "pen" }))["id"]
        .as_u64()
        .unwrap();
    run(
        &mut s,
        "object.set_step",
        json!({ "ids": [id], "step": pen }),
    );
    let rings = placed_rings(&s, id);
    let job = frozen(&s);
    let step = job
        .steps
        .iter()
        .find(|st| st.tool == flatcraft_engine::jobs::ToolLine::Pen { name: None })
        .expect("a pen step");
    let result = step.result.as_ref().unwrap();
    let cuts = cuts_of(&result.plan, id);
    assert!(cuts.len() > 20, "{} paths", cuts.len());
    let mut drawn = 0.0;
    for t in &cuts {
        assert!(!t.closed);
        assert!(t.points.iter().all(|q| to_ring(*q, &rings[O_EDGE]) < 1e-6));
        drawn += poly_len(&t.points);
    }
    // 80 mm of edge in 1 mm dashes and 2 mm gaps.
    assert!(drawn > 22.0 && drawn < 32.0, "{drawn}");
    assert!(
        result
            .plan
            .toolpaths
            .iter()
            .all(|t| t.points.iter().all(|q| to_ring(*q, &rings[O_HOLE]) > 1.0)),
        "the None hole is drawn"
    );
}

#[test]
fn the_cut_from_the_back_has_the_same_dashes() {
    let d = dirs();
    let mut s = session(&d);
    let id = place(&mut s, ELL, 10.0, 10.0);
    set_style(&mut s, id, LineStyle::fold());
    run(
        &mut s,
        "job.set_material",
        json!({ "id": "heat-transfer-vinyl" }),
    );
    let dashes_of = |s: &mut Session, mirror: &str| -> Vec<Vec<Point>> {
        run(s, "job.set_mirror", json!({ "mirror": mirror }));
        let job = frozen(s);
        let r = job.steps[0].result.as_ref().unwrap();
        cuts_of(&r.plan, id)
            .into_iter()
            .map(|t| t.points.clone())
            .collect()
    };
    let off = dashes_of(&mut s, "off");
    let on = dashes_of(&mut s, "layout");
    assert!(off.len() > 20);
    assert_eq!(off.len(), on.len());
    let (x0, x1) = off
        .iter()
        .flatten()
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), q| {
            (a.min(q.x), b.max(q.x))
        });
    let mid = (x0 + x1) / 2.0;
    let mut want: Vec<Vec<Point>> = off
        .iter()
        .map(|d| d.iter().map(|q| Point::new(2.0 * mid - q.x, q.y)).collect())
        .collect();
    for d in &on {
        // The planner may cut an open line from either end.
        let same = |w: &Vec<Point>| {
            w.len() == d.len()
                && (w.iter().zip(d).all(|(a, b)| a.distance(*b) < 1e-6)
                    || w.iter().rev().zip(d).all(|(a, b)| a.distance(*b) < 1e-6))
        };
        let k = want
            .iter()
            .position(same)
            .unwrap_or_else(|| panic!("{d:?} is no reflected dash"));
        want.remove(k);
    }
}

#[test]
fn export_writes_dashes_as_lines_and_leaves_none_out() {
    let d = dirs();
    let mut s = session(&d);
    let id = place(&mut s, LETTER_O, 20.0, 20.0);
    set_ring(&mut s, id, O_EDGE, LineStyle::dashed());
    set_ring(&mut s, id, O_HOLE, LineStyle::None);
    let rings = placed_rings(&s, id);
    let dashes = pieces(&s, id);
    assert!(dashes.len() > 8 && dashes.iter().all(|p| p.dash));
    let input = JobInput::of(&s).unwrap();
    let doc = flatcraft_engine::export::collect(&input, None, false).unwrap();
    let shapes: Vec<_> = doc.objects.iter().flat_map(|o| &o.shapes).collect();
    assert_eq!(shapes.len(), dashes.len());
    for sh in &shapes {
        assert!(!sh.closed);
        assert!(sh.points.iter().all(|q| to_ring(*q, &rings[O_EDGE]) < 1e-6));
    }
    let svg = flatcraft_engine::export::svg::write(&doc);
    assert_eq!(svg.matches("<path ").count(), dashes.len(), "{svg}");
    assert!(!svg.contains('Z'), "a dash is written open: {svg}");
}

#[test]
fn the_simulator_and_file_output_cut_every_dash() {
    let d = dirs();
    let mut s = session(&d);
    let id = place(&mut s, SQUARE, 20.0, 20.0);
    set_style(&mut s, id, LineStyle::fold());
    let dashes = pieces(&s, id).len();
    assert!(dashes > 20);
    let preview = run(&mut s, "job.preview", json!({}));
    let listing = preview["listing"].as_array().unwrap();
    let commands: Vec<&str> = listing
        .iter()
        .map(|l| l["command"].as_str().unwrap())
        .collect();
    assert!(!commands.iter().any(|c| c.starts_with("FB") || *c == "TB72"));
    assert_eq!(commands.last(), Some(&"H"));
    // One blade-down run per dash: a move to its start, then its cut.
    let runs = listing
        .windows(2)
        .filter(|w| {
            let (a, b) = (
                w[0]["command"].as_str().unwrap(),
                w[1]["command"].as_str().unwrap(),
            );
            a.starts_with('M') && b.starts_with('D')
        })
        .count();
    assert_eq!(runs, dashes, "{listing:?}");
    let sim = run(&mut s, "job.simulate", json!({}));
    assert_eq!(sim["metrics"]["lifts"], json!(dashes), "{sim}");
}

/// A dash pattern set by the command is mm on the mat: objects at 100 %
/// and 200 % both cut 3 mm dashes, each keeping it in its own units. The
/// range is checked on the pattern as given.
#[test]
fn a_set_dash_pattern_is_mat_mm_at_any_scale() {
    let d = dirs();
    let mut s = session(&d);
    let a = place(&mut s, WIDE_STROKE, 0.0, 0.0);
    let b = place(&mut s, WIDE_STROKE, 0.0, 40.0);
    run(&mut s, "object.scale", json!({ "ids": [b], "factor": 2 }));
    run(
        &mut s,
        "object.set_line_style",
        json!({ "ids": [a, b], "style": "dashed", "pattern_mm": [3, 2] }),
    );
    let local = |s: &mut Session, id: u64| obj_mut(s, id).line_style.clone();
    assert_eq!(
        local(&mut s, a),
        LineStyle::Dashed {
            pattern_mm: vec![3.0, 2.0],
            offset_mm: 0.0
        }
    );
    assert_eq!(
        local(&mut s, b),
        LineStyle::Dashed {
            pattern_mm: vec![1.5, 1.0],
            offset_mm: 0.0
        }
    );
    for id in [a, b] {
        let p = pieces(&s, id);
        assert!(p.len() > 2, "{id}: {} pieces", p.len());
        // Every dash but the last, which the line may end early, is 3 mm.
        for d in &p[..p.len() - 1] {
            assert!(d.dash);
            assert!(
                (length(&d.path) - 3.0).abs() < 1e-6,
                "{id}: {}",
                length(&d.path)
            );
        }
    }
    // The replies and the state give the pattern as it was given.
    let state = run(&mut s, "document.state", json!({}));
    let objects = state["objects"].as_array().unwrap();
    let of_b = objects.iter().find(|o| o["id"] == json!(b)).unwrap();
    assert_eq!(of_b["line_style"]["pattern_mm"], json!([3.0, 2.0]));
    // 0.1 mm on the mat is fine at 200 %, though it is 0.05 in b's units.
    run(
        &mut s,
        "object.set_line_style",
        json!({ "ids": [b], "style": "dashed", "pattern_mm": [0.1, 2] }),
    );
    assert_eq!(
        local(&mut s, b),
        LineStyle::Dashed {
            pattern_mm: vec![0.05, 1.0],
            offset_mm: 0.0
        }
    );
    // A length left out keeps the one the line has: the pattern stays.
    run(
        &mut s,
        "object.set_line_style",
        json!({ "ids": [a, b], "style": "dashed", "offset_mm": 1.0 }),
    );
    assert_eq!(
        local(&mut s, b),
        LineStyle::Dashed {
            pattern_mm: vec![0.05, 1.0],
            offset_mm: 0.5
        }
    );
    assert_eq!(
        local(&mut s, a),
        LineStyle::Dashed {
            pattern_mm: vec![3.0, 2.0],
            offset_mm: 1.0
        }
    );
}

/// Lines of one style with different lengths: a length given changes only
/// that length on each, the other stays.
#[test]
fn a_given_length_keeps_each_lines_other_length() {
    let d = dirs();
    let mut s = session(&d);
    let a = place(&mut s, SQUARE, 0.0, 0.0);
    let b = place(&mut s, SQUARE, 40.0, 0.0);
    set_style(
        &mut s,
        a,
        LineStyle::Fold {
            cut_mm: 1.0,
            gap_mm: 2.0,
        },
    );
    set_style(
        &mut s,
        b,
        LineStyle::Fold {
            cut_mm: 1.0,
            gap_mm: 4.0,
        },
    );
    run(
        &mut s,
        "object.set_line_style",
        json!({ "ids": [a, b], "style": "fold", "cut_mm": 3.0 }),
    );
    assert_eq!(
        obj_mut(&mut s, a).line_style,
        LineStyle::Fold {
            cut_mm: 3.0,
            gap_mm: 2.0
        }
    );
    assert_eq!(
        obj_mut(&mut s, b).line_style,
        LineStyle::Fold {
            cut_mm: 3.0,
            gap_mm: 4.0
        }
    );
    // Another style takes the presets for what is left out.
    run(
        &mut s,
        "object.set_line_style",
        json!({ "ids": [a], "style": "tear_off", "cut_mm": 3.0 }),
    );
    assert_eq!(
        obj_mut(&mut s, a).line_style,
        LineStyle::TearOff {
            cut_mm: 3.0,
            gap_mm: 0.5
        }
    );
}

/// Two open lines, each a path of its own: ring 0 is 30 mm long, ring 1
/// only 1.5 mm.
const LONG_AND_SHORT: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="40mm" height="20mm" viewBox="0 0 40 20"><path d="M0 5H30" fill="none" stroke="#000" stroke-width="0.3"/><path d="M0 15H1.5" fill="none" stroke="#000" stroke-width="0.3"/></svg>"##;

#[test]
fn a_styled_line_too_short_for_one_dash_is_listed_uncut() {
    let d = dirs();
    let mut s = session(&d);
    let id = place(&mut s, LONG_AND_SHORT, 20.0, 20.0);
    set_style(&mut s, id, LineStyle::fold());
    let g = cut(&s);
    let p = g.pieces(ObjectId(id));
    assert!(!p.is_empty(), "the long line is cut as dashes");
    assert!(p.iter().all(|d| d.dash));
    let uncut = &g.uncut[&ObjectId(id)];
    assert_eq!(uncut.len(), 1, "{uncut:?}");
    assert_eq!(uncut[0].ring, Some(1), "the short line");
    assert_eq!(
        uncut[0].style,
        LineStyle::fold(),
        "too short, not None: it keeps its style"
    );

    // As the object's only line: nothing is cut, the line is listed.
    run(
        &mut s,
        "shape.hide",
        json!({ "id": id, "shapes": [{ "shape": 1 }] }),
    );
    let g = cut(&s);
    assert!(g.pieces(ObjectId(id)).is_empty());
    assert_eq!(g.uncut[&ObjectId(id)].len(), 1);
    assert_eq!(g.uncut[&ObjectId(id)][0].style, LineStyle::fold());
}
