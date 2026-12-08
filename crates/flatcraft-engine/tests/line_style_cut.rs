//! Line styles in the cut: fold, tear-off and dashed lines are cut as
//! dashes after the solid pieces, None lines are not cut at all, and the
//! checks that look for what comes apart read dashes as no cut.

mod common;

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
