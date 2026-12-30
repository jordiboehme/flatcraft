//! Cut geometry per cut mode and stroke treatment.

use flatcraft_core::document::{
    CutMode, CutOptions, Document, JobSettings, Object, Source, StrokeMode,
};
use flatcraft_core::geometry::{Cap, CutPath, FillRule, Join, Paint, StrokeInfo};
use flatcraft_device::ProfileStore;
use flatcraft_engine::cutgeom::cut_paths;
use flatcraft_engine::prefs::Preferences;
use flatcraft_engine::session::{Origin, Session};
use kurbo::{BezPath, ParamCurveArclen, ParamCurveNearest, PathEl, Point, Rect, Shape};
use serde_json::{Value, json};

const TOL: f64 = 0.01;

fn job() -> JobSettings {
    JobSettings::single("cameo2", "cardstock-light", "a4")
}

fn polyline(points: &[(f64, f64)], closed: bool) -> BezPath {
    let mut p = BezPath::new();
    p.move_to(points[0]);
    for q in &points[1..] {
        p.line_to(*q);
    }
    if closed {
        p.close_path();
    }
    p
}

fn stroke(width_mm: f64, join: Join, cap: Cap) -> Option<StrokeInfo> {
    Some(StrokeInfo {
        width_mm,
        join,
        cap,
    })
}

const MITER: Join = Join::Miter { limit: 4.0 };

/// An object with one path whose transform places the path where it is.
fn object(path: BezPath, paint: Paint, cut: CutOptions) -> Object {
    let mut doc = Document::new(job());
    let id = doc.add(
        "t".into(),
        Source::Svg {
            name: "t.svg".into(),
            bytes: Vec::new().into(),
        },
        vec![CutPath {
            path,
            color: None,
            label: None,
            paint,
        }],
    );
    let o = doc.get_mut(id).unwrap();
    o.transform.center_mm = o.local_bounds.center();
    o.cut = cut;
    o.clone()
}

fn cut(o: &Object) -> Vec<BezPath> {
    cut_paths(
        o,
        o.transform.affine(o.local_bounds),
        TOL,
        flatcraft_engine::report::min_width_mm(0.25),
    )
}

/// Every subpath of `paths` as its own path, with whether it is closed.
fn subpaths(paths: &[BezPath]) -> Vec<(BezPath, bool)> {
    let mut out = Vec::new();
    for p in paths {
        let mut cur = BezPath::new();
        let mut closed = false;
        for el in p.elements() {
            if let PathEl::MoveTo(_) = el
                && !cur.elements().is_empty()
            {
                out.push((std::mem::take(&mut cur), closed));
                closed = false;
            }
            if let PathEl::ClosePath = el {
                closed = true;
            }
            cur.push(*el);
        }
        if !cur.elements().is_empty() {
            out.push((cur, closed));
        }
    }
    out
}

fn length(p: &BezPath) -> f64 {
    p.segments().map(|s| s.arclen(1e-6)).sum()
}

fn vertices(p: &BezPath) -> Vec<Point> {
    p.elements().iter().filter_map(|e| e.end_point()).collect()
}

fn has_vertex(p: &BezPath, at: Point, eps: f64) -> bool {
    vertices(p).iter().any(|v| v.distance(at) < eps)
}

fn assert_size(r: Rect, w: f64, h: f64, eps: f64) {
    assert!(
        (r.width() - w).abs() < eps && (r.height() - h).abs() < eps,
        "{r:?} is not {w} x {h}"
    );
}

/// True if two non-adjacent segments of the closed ring cross.
fn self_intersects(p: &BezPath) -> bool {
    let mut pts = Vec::new();
    kurbo::flatten(p.iter(), 1e-3, |el| {
        if let Some(q) = el.end_point() {
            pts.push(q);
        }
    });
    if pts.first() == pts.last() {
        pts.pop();
    }
    let n = pts.len();
    let seg = |i: usize| kurbo::Line::new(pts[i], pts[(i + 1) % n]);
    for i in 0..n {
        for j in i + 2..n {
            if i == 0 && j == n - 1 {
                continue;
            }
            let (a, b) = (seg(i), seg(j));
            let d = |l: kurbo::Line, q: Point| (l.p1 - l.p0).cross(q - l.p0);
            let (d1, d2) = (d(a, b.p0), d(a, b.p1));
            let (d3, d4) = (d(b, a.p0), d(b, a.p1));
            if d1 * d2 < -1e-12 && d3 * d4 < -1e-12 {
                return true;
            }
        }
    }
    false
}

fn line_paint(width: f64, join: Join, cap: Cap) -> Paint {
    Paint {
        fill: None,
        stroke: stroke(width, join, cap),
    }
}

fn hline() -> BezPath {
    polyline(&[(10.0, 20.0), (60.0, 20.0)], false)
}

#[test]
fn thick_line_becomes_a_strip() {
    let o = object(
        hline(),
        line_paint(3.0, MITER, Cap::Butt),
        CutOptions::default(),
    );
    let subs = subpaths(&cut(&o));
    assert_eq!(subs.len(), 1, "{subs:?}");
    let (ring, closed) = &subs[0];
    assert!(closed);
    assert_size(ring.bounding_box(), 50.0, 3.0, 1e-6);
    assert!((length(ring) - 106.0).abs() < 0.05, "{}", length(ring));
}

#[test]
fn thin_line_stays_a_centre_line() {
    let o = object(
        hline(),
        line_paint(0.2, MITER, Cap::Butt),
        CutOptions::default(),
    );
    let subs = subpaths(&cut(&o));
    assert_eq!(subs.len(), 1);
    assert!(!subs[0].1);
    assert!((length(&subs[0].0) - 50.0).abs() < 1e-9);
}

fn ell() -> BezPath {
    polyline(&[(0.0, 0.0), (20.0, 0.0), (20.0, 20.0)], false)
}

#[test]
fn miter_corner_stays_sharp() {
    let o = object(
        ell(),
        line_paint(2.0, MITER, Cap::Butt),
        CutOptions::default(),
    );
    let subs = subpaths(&cut(&o));
    assert_eq!(subs.len(), 1);
    // The outer miter point of the corner at (20, 0): y points down, so
    // the turn is clockwise on screen and the outer side is up-right.
    assert!(
        has_vertex(&subs[0].0, Point::new(21.0, -1.0), 1e-6),
        "{:?}",
        vertices(&subs[0].0)
    );
}

#[test]
fn inner_corner_has_no_loop() {
    let o = object(
        ell(),
        line_paint(2.0, MITER, Cap::Butt),
        CutOptions::default(),
    );
    let subs = subpaths(&cut(&o));
    assert_eq!(subs.len(), 1);
    let ring = &subs[0].0;
    assert!(!self_intersects(ring), "{:?}", vertices(ring));
    assert!(
        has_vertex(ring, Point::new(19.0, 1.0), 1e-6),
        "{:?}",
        vertices(ring)
    );
    // No vertex at the centre line's corner.
    assert!(!has_vertex(ring, Point::new(20.0, 0.0), 1e-6));
}

#[test]
fn round_cap_extends_the_strip() {
    let o = object(
        hline(),
        line_paint(3.0, MITER, Cap::Round),
        CutOptions::default(),
    );
    let subs = subpaths(&cut(&o));
    assert_eq!(subs.len(), 1);
    assert_size(subs[0].0.bounding_box(), 53.0, 3.0, 2.0 * TOL);
}

#[test]
fn all_lines_ignores_strokes() {
    let o = object(
        hline(),
        line_paint(3.0, MITER, Cap::Butt),
        CutOptions {
            mode: CutMode::AllLines,
            ..CutOptions::default()
        },
    );
    let subs = subpaths(&cut(&o));
    assert_eq!(subs.len(), 1);
    assert!(!subs[0].1);
    assert!((length(&subs[0].0) - 50.0).abs() < 1e-9);
}

#[test]
fn fill_and_thick_stroke_cuts_outer_ring_only() {
    let square = polyline(
        &[(10.0, 10.0), (30.0, 10.0), (30.0, 30.0), (10.0, 30.0)],
        true,
    );
    let paint = Paint {
        fill: Some(FillRule::NonZero),
        stroke: stroke(2.0, MITER, Cap::Butt),
    };
    let o = object(square, paint, CutOptions::default());
    let subs = subpaths(&cut(&o));
    assert_eq!(subs.len(), 1, "{subs:?}");
    assert!(subs[0].1);
    let b = subs[0].0.bounding_box();
    assert_size(b, 22.0, 22.0, 1e-6);
    assert!(
        (b.x0 - 9.0).abs() < 1e-6 && (b.y0 - 9.0).abs() < 1e-6,
        "{b:?}"
    );
}

#[test]
fn fill_and_thin_stroke_cuts_the_path_once() {
    let square = polyline(
        &[(10.0, 10.0), (30.0, 10.0), (30.0, 30.0), (10.0, 30.0)],
        true,
    );
    let paint = Paint {
        fill: Some(FillRule::NonZero),
        stroke: stroke(0.1, MITER, Cap::Butt),
    };
    let o = object(square, paint, CutOptions::default());
    let subs = subpaths(&cut(&o));
    assert_eq!(subs.len(), 1);
    assert_size(subs[0].0.bounding_box(), 20.0, 20.0, 1e-9);
}

fn letter_o() -> BezPath {
    let mut p = polyline(&[(0.0, 0.0), (30.0, 0.0), (30.0, 30.0), (0.0, 30.0)], true);
    p.extend(polyline(
        &[(10.0, 10.0), (20.0, 10.0), (20.0, 20.0), (10.0, 20.0)],
        true,
    ));
    p
}

#[test]
fn evenodd_hole_stays_a_hole() {
    let fill_only = Paint {
        fill: Some(FillRule::EvenOdd),
        stroke: None,
    };
    let o = object(letter_o(), fill_only, CutOptions::default());
    let subs = subpaths(&cut(&o));
    assert_eq!(subs.len(), 2);
    assert!(subs.iter().all(|(_, closed)| *closed));

    // With a thick stroke the hole is cut along the stroke's inner edge,
    // the border between paint and the empty hole.
    let stroked = Paint {
        fill: Some(FillRule::EvenOdd),
        stroke: stroke(2.0, MITER, Cap::Butt),
    };
    let o = object(letter_o(), stroked, CutOptions::default());
    let subs = subpaths(&cut(&o));
    assert_eq!(subs.len(), 2, "{subs:?}");
    assert!(subs.iter().all(|(_, closed)| *closed));
    let mut sizes: Vec<f64> = subs.iter().map(|(p, _)| p.bounding_box().width()).collect();
    sizes.sort_by(f64::total_cmp);
    assert!((sizes[0] - 8.0).abs() < 1e-6, "{sizes:?}");
    assert!((sizes[1] - 32.0).abs() < 1e-6, "{sizes:?}");
}

#[test]
fn stroke_only_closed_path_cuts_both_rings() {
    let square = polyline(
        &[(10.0, 10.0), (30.0, 10.0), (30.0, 30.0), (10.0, 30.0)],
        true,
    );
    let o = object(
        square,
        line_paint(2.0, MITER, Cap::Butt),
        CutOptions::default(),
    );
    let subs = subpaths(&cut(&o));
    assert_eq!(subs.len(), 2, "{subs:?}");
    let mut sizes: Vec<f64> = subs.iter().map(|(p, _)| p.bounding_box().width()).collect();
    sizes.sort_by(f64::total_cmp);
    assert!((sizes[0] - 18.0).abs() < 1e-6, "{sizes:?}");
    assert!((sizes[1] - 22.0).abs() < 1e-6, "{sizes:?}");
    for (p, _) in &subs {
        assert!(!self_intersects(p), "{:?}", vertices(p));
    }
}

#[test]
fn object_scale_scales_the_stroke() {
    let mut o = object(
        hline(),
        line_paint(3.0, MITER, Cap::Butt),
        CutOptions::default(),
    );
    o.transform.scale_x = 2.0;
    o.transform.scale_y = 2.0;
    let subs = subpaths(&cut(&o));
    assert_eq!(subs.len(), 1);
    assert_size(subs[0].0.bounding_box(), 100.0, 6.0, 1e-6);

    // A 0.3 mm stroke scaled by 2 is 0.6 mm wide and crosses an auto
    // threshold of 0.5 mm.
    let mut thin = object(
        hline(),
        line_paint(0.3, MITER, Cap::Butt),
        CutOptions {
            auto_threshold_mm: Some(0.5),
            ..CutOptions::default()
        },
    );
    assert!(!subpaths(&cut(&thin))[0].1);
    thin.transform.scale_x = 2.0;
    thin.transform.scale_y = 2.0;
    assert!(subpaths(&cut(&thin))[0].1);
}

// ---------------------------------------------------------------- session

fn session(dir: &tempfile::TempDir) -> Session {
    let profiles = ProfileStore::load(dir.path()).unwrap();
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

const STROKED_LINE: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="200mm" height="200mm" viewBox="0 0 200 200"><path d="M50 50 H100" fill="none" stroke="black" stroke-width="3"/></svg>"#;

fn import_line(s: &mut Session) -> u64 {
    run(
        s,
        "object.import_svg",
        json!({ "svg": STROKED_LINE, "name": "line" }),
    )["id"]
        .as_u64()
        .unwrap()
}

fn state_cut(s: &mut Session, id: u64) -> Value {
    let st = run(s, "document.state", json!({}));
    st["objects"]
        .as_array()
        .unwrap()
        .iter()
        .find(|o| o["id"] == id)
        .unwrap()["cut"]
        .clone()
}

#[test]
fn cut_options_roundtrip_and_undo() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    let id = import_line(&mut s);
    assert_eq!(
        state_cut(&mut s, id),
        json!({ "mode": "object_outlines", "strokes": "auto", "auto_threshold_mm": "blade", "overcut_mm": "material" })
    );
    run(
        &mut s,
        "object.set_cut_options",
        json!({ "ids": [id], "mode": "all_lines", "strokes": "centre_line", "auto_threshold_mm": 1.0 }),
    );
    let set = json!({ "mode": "all_lines", "strokes": "centre_line", "auto_threshold_mm": 1.0, "overcut_mm": "material" });
    assert_eq!(state_cut(&mut s, id), set);

    // Only the given fields change.
    run(
        &mut s,
        "object.set_cut_options",
        json!({ "ids": [id], "strokes": "outline" }),
    );
    let set = json!({ "mode": "all_lines", "strokes": "outline", "auto_threshold_mm": 1.0, "overcut_mm": "material" });
    assert_eq!(state_cut(&mut s, id), set);

    let path = dir.path().join("p.flatcraft");
    run(&mut s, "project.save", json!({ "path": path }));
    let mut s2 = session(&dir);
    run(&mut s2, "project.open", json!({ "path": path }));
    assert_eq!(state_cut(&mut s2, id), set);

    run(&mut s, "edit.undo", json!({}));
    assert_eq!(
        state_cut(&mut s, id),
        json!({ "mode": "all_lines", "strokes": "centre_line", "auto_threshold_mm": 1.0, "overcut_mm": "material" })
    );
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(
        state_cut(&mut s, id),
        json!({ "mode": "object_outlines", "strokes": "auto", "auto_threshold_mm": "blade", "overcut_mm": "material" })
    );
}

#[test]
fn set_cut_options_refuses_bad_input() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    let id = import_line(&mut s);
    for params in [
        json!({ "ids": [id], "auto_threshold_mm": 0.01 }),
        json!({ "ids": [id], "auto_threshold_mm": 11.0 }),
        json!({ "ids": [id], "mode": "welded_outline" }),
        json!({ "ids": [id], "strokes": "hairline" }),
        json!({ "ids": [id], "colour": "red" }),
        json!({ "ids": [id] }),
        json!({ "ids": [999], "mode": "all_lines" }),
    ] {
        assert!(
            s.execute("object.set_cut_options", params.clone(), Origin::Agent)
                .is_err(),
            "{params}"
        );
    }
    assert_eq!(
        state_cut(&mut s, id),
        json!({ "mode": "object_outlines", "strokes": "auto", "auto_threshold_mm": "blade", "overcut_mm": "material" })
    );
}

#[test]
fn job_uses_cut_geometry() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    let id = import_line(&mut s);
    run(&mut s, "job.preview", json!({}));
    let plan = &s.doc().last_job().unwrap().plan;
    assert_eq!(plan.toolpaths.len(), 1, "{:?}", plan.toolpaths);
    let t = &plan.toolpaths[0];
    assert!(t.closed);
    assert_eq!(t.source.object.0, id);
    assert_eq!(t.source.path_index, 0);
    let b = t
        .points
        .iter()
        .fold(Rect::from_points(t.points[0], t.points[0]), |r, p| {
            r.union_pt(*p)
        });
    assert_size(b, 50.0, 3.0, 1e-3);

    // All lines cuts the centre line again.
    run(
        &mut s,
        "object.set_cut_options",
        json!({ "ids": [id], "mode": "all_lines" }),
    );
    run(&mut s, "job.preview", json!({}));
    let plan = &s.doc().last_job().unwrap().plan;
    assert_eq!(plan.toolpaths.len(), 1);
    assert!(!plan.toolpaths[0].closed);
}

#[test]
fn curves_and_zigzags_give_clean_rings() {
    let circle = kurbo::Circle::new((50.0, 50.0), 5.0).to_path(1e-6);
    let o = object(
        circle,
        line_paint(2.0, Join::Round, Cap::Butt),
        CutOptions::default(),
    );
    let subs = subpaths(&cut(&o));
    assert_eq!(subs.len(), 2, "{subs:?}");
    let mut sizes: Vec<f64> = subs.iter().map(|(p, _)| p.bounding_box().width()).collect();
    sizes.sort_by(f64::total_cmp);
    assert!(
        (sizes[0] - 8.0).abs() < 0.02 && (sizes[1] - 12.0).abs() < 0.02,
        "{sizes:?}"
    );

    let zigzag = polyline(
        &[
            (0.0, 0.0),
            (5.0, 10.0),
            (10.0, 0.0),
            (15.0, 10.0),
            (20.0, 0.0),
        ],
        false,
    );
    for join in [MITER, Join::Round, Join::Bevel] {
        let o = object(
            zigzag.clone(),
            line_paint(1.5, join, Cap::Round),
            CutOptions::default(),
        );
        let subs = subpaths(&cut(&o));
        assert_eq!(subs.len(), 1, "{join:?}");
        assert!(subs[0].1);
        assert!(
            !self_intersects(&subs[0].0),
            "{join:?}: {:?}",
            vertices(&subs[0].0)
        );
    }
}

// ---------------------------------------------------------------- booleans (fix round 1)

/// Distance from `q` to the nearest point of `path`.
fn dist(path: &BezPath, q: Point) -> f64 {
    path.segments()
        .map(|s| s.nearest(q, 1e-7).distance_sq.sqrt())
        .fold(f64::MAX, f64::min)
}

/// Number of cut samples that lie inside the stroke paint (closer than
/// w/2 - 0.02 to the centre line). Butt caps cross the ends of an open
/// centre line, so samples near its ends do not count.
fn cuts_inside_stroke(out: &[BezPath], centre: &BezPath, w: f64) -> usize {
    let ends: Vec<Point> = match centre.elements().last() {
        Some(PathEl::ClosePath) => Vec::new(),
        _ => vec![vertices(centre)[0], *vertices(centre).last().unwrap()],
    };
    let mut count = 0;
    for r in out {
        let mut pts = Vec::new();
        kurbo::flatten(r.iter(), 1e-4, |e| {
            if let Some(p) = e.end_point() {
                pts.push(p);
            }
        });
        let n = pts.len();
        for i in 0..n {
            for k in 0..8 {
                let q = pts[i].lerp(pts[(i + 1) % n], f64::from(k) / 8.0);
                let near_end = ends.iter().any(|e| e.distance(q) <= w / 2.0 + 1e-6);
                if dist(centre, q) < w / 2.0 - 0.02 && !near_end {
                    count += 1;
                }
            }
        }
    }
    count
}

fn pentagram(rad: f64) -> BezPath {
    let mut p = BezPath::new();
    for k in 0..5 {
        let a = -std::f64::consts::FRAC_PI_2 + f64::from(k) * 4.0 * std::f64::consts::PI / 5.0;
        let q = (20.0 + rad * a.cos(), 20.0 + rad * a.sin());
        if k == 0 {
            p.move_to(q);
        } else {
            p.line_to(q);
        }
    }
    p.close_path();
    p
}

#[test]
fn stroked_pentagram_keeps_all_counters() {
    let star = pentagram(15.0);
    let o = object(
        star.clone(),
        line_paint(2.0, MITER, Cap::Butt),
        CutOptions::default(),
    );
    let out = cut(&o);
    // The outer edge, the centre pentagon and the five point triangles.
    assert_eq!(subpaths(&out).len(), 7, "{out:?}");
    assert_eq!(cuts_inside_stroke(&out, &star, 2.0), 0);
}

#[test]
fn x_eye_polyline_keeps_eye_and_tip() {
    for short in [10.0, 6.0] {
        let p = polyline(
            &[(0.0, 0.0), (30.0, 20.0), (30.0, 20.0 - short), (0.0, 30.0)],
            false,
        );
        let o = object(
            p.clone(),
            line_paint(1.0, MITER, Cap::Butt),
            CutOptions {
                strokes: StrokeMode::Outline,
                ..CutOptions::default()
            },
        );
        let out = cut(&o);
        assert_eq!(subpaths(&out).len(), 2, "short edge {short}: {out:?}");
        assert_eq!(cuts_inside_stroke(&out, &p, 1.0), 0, "short edge {short}");
        let b = out
            .iter()
            .map(Shape::bounding_box)
            .reduce(|a, b| a.union(b))
            .unwrap();
        assert!(b.x1 > 30.4, "short edge {short}: tip not cut, {b:?}");
    }
}

#[test]
fn small_dot_is_one_ring() {
    let dot = kurbo::Circle::new((20.0, 20.0), 0.5).to_path(1e-6);
    let o = object(
        dot,
        line_paint(2.0, Join::Round, Cap::Butt),
        CutOptions::default(),
    );
    let out = cut(&o);
    let subs = subpaths(&out);
    assert_eq!(subs.len(), 1, "{subs:?}");
    assert_size(subs[0].0.bounding_box(), 3.0, 3.0, 0.02);
}

fn fill_stroke(rule: FillRule) -> Paint {
    Paint {
        fill: Some(rule),
        stroke: stroke(2.0, MITER, Cap::Butt),
    }
}

#[test]
fn fill_and_stroke_square_without_close_is_one_ring() {
    let square = polyline(
        &[
            (10.0, 10.0),
            (30.0, 10.0),
            (30.0, 30.0),
            (10.0, 30.0),
            (10.0, 10.0),
        ],
        false,
    );
    let o = object(
        square,
        fill_stroke(FillRule::NonZero),
        CutOptions::default(),
    );
    let subs = subpaths(&cut(&o));
    assert_eq!(subs.len(), 1, "{subs:?}");
    assert_size(subs[0].0.bounding_box(), 22.0, 22.0, 1e-6);
    // The whole 22 x 22 area, not a 22 x 22 strip around the open path
    // (whose area would be 160).
    let area = subs[0].0.area().abs();
    assert!((area - 484.0).abs() < 1e-3, "{area}");
}

#[test]
fn open_filled_triangle_with_stroke_frees_the_fill() {
    let tri = polyline(&[(10.0, 10.0), (30.0, 10.0), (20.0, 30.0)], false);
    let o = object(tri, fill_stroke(FillRule::NonZero), CutOptions::default());
    let out = cut(&o);
    let subs = subpaths(&out);
    assert_eq!(subs.len(), 1, "{subs:?}");
    assert!(subs[0].1);
    // The ring goes around the fill, not just around the stroke.
    assert_ne!(subs[0].0.winding(Point::new(20.0, 16.0)), 0);
}

fn square(x: f64, s: f64, reverse: bool) -> BezPath {
    let mut pts = vec![(x, x), (x + s, x), (x + s, x + s), (x, x + s)];
    if reverse {
        pts.reverse();
    }
    polyline(&pts, true)
}

#[test]
fn nested_nonzero_same_direction_is_one_ring() {
    let mut p = square(0.0, 30.0, false);
    p.extend(square(10.0, 10.0, false));
    let o = object(p, fill_stroke(FillRule::NonZero), CutOptions::default());
    let subs = subpaths(&cut(&o));
    assert_eq!(subs.len(), 1, "{subs:?}");
    assert_size(subs[0].0.bounding_box(), 32.0, 32.0, 1e-6);
}

#[test]
fn nonzero_o_with_opposite_inner_keeps_its_hole() {
    let mut p = square(0.0, 30.0, false);
    p.extend(square(10.0, 10.0, true));
    let o = object(p, fill_stroke(FillRule::NonZero), CutOptions::default());
    let subs = subpaths(&cut(&o));
    assert_eq!(subs.len(), 2, "{subs:?}");
    let mut sizes: Vec<f64> = subs.iter().map(|(p, _)| p.bounding_box().width()).collect();
    sizes.sort_by(f64::total_cmp);
    assert!(
        (sizes[0] - 8.0).abs() < 1e-6 && (sizes[1] - 32.0).abs() < 1e-6,
        "{sizes:?}"
    );
}

#[test]
fn square_caps_extend_the_strip() {
    let o = object(
        hline(),
        line_paint(3.0, MITER, Cap::Square),
        CutOptions::default(),
    );
    let subs = subpaths(&cut(&o));
    assert_eq!(subs.len(), 1);
    assert_size(subs[0].0.bounding_box(), 53.0, 3.0, 1e-6);
}

#[test]
fn state_bounds_follow_the_cut_geometry() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    let id = import_line(&mut s);
    let st = run(&mut s, "document.state", json!({}));
    let b = &st["objects"]
        .as_array()
        .unwrap()
        .iter()
        .find(|o| o["id"] == id)
        .unwrap()["bounds_mm"];
    let h = b["y1"].as_f64().unwrap() - b["y0"].as_f64().unwrap();
    let w = b["x1"].as_f64().unwrap() - b["x0"].as_f64().unwrap();
    assert!((w - 50.0).abs() < 1e-3 && (h - 3.0).abs() < 1e-3, "{b}");
}

#[test]
fn set_cut_options_schema_has_threshold_range() {
    let c = flatcraft_engine::registry::get("object.set_cut_options").unwrap();
    let schema = serde_json::to_value(c.params_schema()).unwrap();
    let text = schema.to_string();
    assert!(text.contains("\"minimum\":0.05"), "{text}");
    assert!(text.contains("\"maximum\":10.0"), "{text}");
}

#[test]
fn project_open_repairs_bad_cut_options() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    let id = import_line(&mut s);
    let path = dir.path().join("p.flatcraft");
    run(&mut s, "project.save", json!({ "path": path }));
    flatcraft_core::project::Archive::edit(&path, |a| {
        a.project["objects"][0]["cut"]["auto_threshold_mm"] = json!(99.0);
    })
    .unwrap();
    let mut s2 = session(&dir);
    let r = run(&mut s2, "project.open", json!({ "path": path }));
    assert!(
        r["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|w| w.as_str().unwrap().contains("cut options")),
        "{r}"
    );
    assert_eq!(
        state_cut(&mut s2, id),
        json!({ "mode": "object_outlines", "strokes": "auto", "auto_threshold_mm": "blade", "overcut_mm": "material" })
    );
}

#[test]
fn cheap_bounds_match_the_cut_paths() {
    use flatcraft_engine::cutgeom::cut_bounds;
    let mut o_letter = letter_o();
    o_letter.extend(pentagram(15.0));
    let cases = [
        object(
            hline(),
            line_paint(3.0, MITER, Cap::Round),
            CutOptions::default(),
        ),
        object(
            hline(),
            line_paint(0.2, MITER, Cap::Butt),
            CutOptions::default(),
        ),
        object(
            ell(),
            line_paint(2.0, MITER, Cap::Square),
            CutOptions::default(),
        ),
        object(
            pentagram(15.0),
            line_paint(2.0, MITER, Cap::Butt),
            CutOptions::default(),
        ),
        object(
            kurbo::Circle::new((20.0, 20.0), 0.5).to_path(1e-6),
            line_paint(2.0, Join::Round, Cap::Butt),
            CutOptions::default(),
        ),
        object(
            o_letter,
            fill_stroke(FillRule::EvenOdd),
            CutOptions::default(),
        ),
        object(
            hline(),
            line_paint(3.0, MITER, Cap::Butt),
            CutOptions {
                mode: CutMode::AllLines,
                ..CutOptions::default()
            },
        ),
    ];
    for o in &cases {
        let exact = cut(o)
            .iter()
            .map(Shape::bounding_box)
            .reduce(|a, b| a.union(b))
            .unwrap();
        let cheap = cut_bounds(o, Default::default()).unwrap();
        for (a, b) in [
            (exact.x0, cheap.x0),
            (exact.y0, cheap.y0),
            (exact.x1, cheap.x1),
            (exact.y1, cheap.y1),
        ] {
            assert!((a - b).abs() < 2.0 * TOL, "{exact:?} vs {cheap:?}");
        }
    }
}

// ---------------------------------------------------------------- fill with a thin stroke (fix round 2)

fn fill_thin_stroke() -> Paint {
    Paint {
        fill: Some(FillRule::NonZero),
        stroke: stroke(0.2, MITER, Cap::Butt),
    }
}

#[test]
fn open_filled_triangle_with_thin_stroke_frees_the_fill() {
    let tri = polyline(&[(10.0, 10.0), (30.0, 10.0), (20.0, 30.0)], false);
    let o = object(tri, fill_thin_stroke(), CutOptions::default());
    let subs = subpaths(&cut(&o));
    assert_eq!(subs.len(), 1, "{subs:?}");
    assert!(subs[0].1, "the ring must be closed");
    assert!((subs[0].0.area().abs() - 200.0).abs() < 1e-3);
}

#[test]
fn nested_nonzero_same_direction_with_thin_stroke_is_one_ring() {
    let mut p = square(0.0, 30.0, false);
    p.extend(square(10.0, 10.0, false));
    let o = object(p, fill_thin_stroke(), CutOptions::default());
    let subs = subpaths(&cut(&o));
    assert_eq!(subs.len(), 1, "{subs:?}");
    assert_size(subs[0].0.bounding_box(), 30.0, 30.0, 1e-6);
}

#[test]
fn job_counts_fills_without_area() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="200mm" height="200mm" viewBox="0 0 200 200"><path d="M50 50 H100"/><rect x="50" y="60" width="10" height="10"/></svg>"#;
    run(
        &mut s,
        "object.import_svg",
        json!({ "svg": svg, "name": "mixed" }),
    );
    let r = run(&mut s, "job.preview", json!({}));
    assert_eq!(r["toolpaths"], 1, "{r}");
    let warnings = r["warnings"].to_string();
    assert!(warnings.contains("1 filled path has no area"), "{warnings}");
}

// ---------------------------------------------------------------- thin lines on default fills (fix round 3)

/// Toolpaths of the job for one imported SVG, as (closed, length) pairs.
fn job_toolpaths(svg: &str) -> Vec<(bool, f64)> {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    run(
        &mut s,
        "object.import_svg",
        json!({ "svg": svg, "name": "t" }),
    );
    run(&mut s, "job.preview", json!({}));
    let plan = &s.doc().last_job().unwrap().plan;
    let mut out: Vec<(bool, f64)> = plan
        .toolpaths
        .iter()
        .map(|t| {
            let len: f64 = t.points.windows(2).map(|w| w[0].distance(w[1])).sum();
            (t.closed, len)
        })
        .collect();
    out.sort_by(|a, b| a.1.total_cmp(&b.1));
    out
}

fn svg200(body: &str) -> String {
    format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="200mm" height="200mm" viewBox="0 0 200 200">{body}</svg>"#
    )
}

#[test]
fn thin_line_with_default_fill_is_cut() {
    let t = job_toolpaths(&svg200(
        r#"<path d="M50 50 H100" stroke="black" stroke-width="0.2"/>"#,
    ));
    assert_eq!(t.len(), 1, "{t:?}");
    assert!(!t[0].0 && (t[0].1 - 50.0).abs() < 1e-3, "{t:?}");
}

#[test]
fn thin_t_with_default_fill_is_two_lines() {
    let t = job_toolpaths(&svg200(
        r#"<path d="M50 50 H100 M75 50 V90" stroke="black" stroke-width="0.2"/>"#,
    ));
    assert_eq!(t.len(), 2, "{t:?}");
    assert!(t.iter().all(|(closed, _)| !closed), "{t:?}");
    assert!(
        (t[0].1 - 40.0).abs() < 1e-3 && (t[1].1 - 50.0).abs() < 1e-3,
        "{t:?}"
    );
}

#[test]
fn square_and_thin_line_subpath_are_both_cut() {
    let t = job_toolpaths(&svg200(
        r#"<path d="M50 50 H70 V70 H50 Z M80 50 H120" stroke="black" stroke-width="0.2"/>"#,
    ));
    assert_eq!(t.len(), 2, "{t:?}");
    assert!(!t[0].0 && (t[0].1 - 40.0).abs() < 1e-3, "{t:?}");
    // The closed square, 80 mm plus the overcut.
    assert!(t[1].0 && (t[1].1 - 80.0).abs() < 1.0, "{t:?}");
}

// ---------------------------------------------------------------- lines hidden under their stroke (fix round 4)

#[test]
fn jittered_thin_line_with_default_fill_is_one_line() {
    // A hand-drawn line: 50 mm long, every 0.5 mm a point 0.03 mm above or
    // below. Its default fill is a row of slivers under the 0.2 mm stroke.
    let mut d = String::from("M50 50");
    for i in 1..=100 {
        let y = if i % 2 == 0 { 50.03 } else { 49.97 };
        d.push_str(&format!(" L{} {y}", 50.0 + f64::from(i) * 0.5));
    }
    let t = job_toolpaths(&svg200(&format!(
        r#"<path d="{d}" stroke="black" stroke-width="0.2"/>"#
    )));
    assert_eq!(t.len(), 1, "{t:?}");
    assert!(!t[0].0, "the line must stay open: {t:?}");
    assert!((t[0].1 - 50.0).abs() < 1.0, "{t:?}");
}

#[test]
fn kinked_thin_line_with_default_fill_is_one_line() {
    // One 0.05 mm kink: the fill is a 50 mm sliver under the stroke. Cut
    // as a ring the knife would run over the same line twice.
    let t = job_toolpaths(&svg200(
        r#"<path d="M50 50 L75 50.05 L100 50" stroke="black" stroke-width="0.2"/>"#,
    ));
    assert_eq!(t.len(), 1, "{t:?}");
    assert!(!t[0].0, "the line must stay open: {t:?}");
    assert!((t[0].1 - 50.0).abs() < 0.01, "no double cut: {t:?}");
}

#[test]
fn fill_only_sliver_below_tolerance_is_dropped() {
    // A 50 x 0.008 mm fill has a mean width below the 0.01 mm tolerance.
    let sliver = polyline(
        &[(10.0, 10.0), (60.0, 10.0), (60.0, 10.008), (10.0, 10.008)],
        true,
    );
    let o = object(sliver, Paint::default(), CutOptions::default());
    assert!(cut(&o).is_empty(), "{:?}", cut(&o));

    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    let svg = svg200(
        r#"<path d="M50 50 H100 V50.008 H50 Z"/><rect x="50" y="60" width="10" height="10"/>"#,
    );
    run(
        &mut s,
        "object.import_svg",
        json!({ "svg": svg, "name": "sliver" }),
    );
    let r = run(&mut s, "job.preview", json!({}));
    assert_eq!(r["toolpaths"], 1, "{r}");
    let warnings = r["warnings"].to_string();
    assert!(
        warnings.contains(
            "'sliver': 1 filled path has no area or is thinner than the cut tolerance (0.01 mm) and is not cut."
        ),
        "{warnings}"
    );
}

#[test]
fn closed_hairline_is_cut_once() {
    // The same kinked line, ended with Z: the close runs back along the
    // line, so cut as drawn the knife would pass twice.
    let t = job_toolpaths(&svg200(
        r#"<path d="M50 50 L75 50.05 L100 50 Z" stroke="black" stroke-width="0.2"/>"#,
    ));
    assert_eq!(t.len(), 1, "{t:?}");
    assert!(!t[0].0, "the line must be open: {t:?}");
    assert!((t[0].1 - 50.0).abs() < 0.01, "{t:?}");
}

/// An open arc over a 30 mm chord with the given sagitta, filled, with a
/// 3 mm stroke forced to a centre line.
fn open_arc(sagitta: f64) -> Object {
    let mut arc = BezPath::new();
    arc.move_to((10.0, 50.0));
    arc.quad_to((25.0, 50.0 - 2.0 * sagitta), (40.0, 50.0));
    let cut = CutOptions {
        strokes: flatcraft_core::document::StrokeMode::CentreLine,
        ..CutOptions::default()
    };
    let paint = Paint {
        fill: Some(FillRule::NonZero),
        stroke: stroke(3.0, MITER, Cap::Butt),
    };
    object(arc, paint, cut)
}

#[test]
fn open_filled_arc_with_wide_centre_line_stroke_frees_the_fill() {
    // The implicit closing chord of an open subpath has no stroke, so the
    // fill counts as hidden only below half the stroke width. Mean width
    // here is about 2 mm: between 1.5 and 3.
    let subs = subpaths(&cut(&open_arc(3.0)));
    assert_eq!(subs.len(), 1, "{subs:?}");
    assert!(subs[0].1, "the ring must be closed: {subs:?}");
    assert!((subs[0].0.area().abs() - 60.0).abs() < 0.2, "{subs:?}");
}

#[test]
fn open_filled_arc_thinner_than_half_the_stroke_stays_a_line() {
    // Sagitta 2 mm: mean width about 1.3 mm, below half of the 3 mm
    // stroke, so the fill is hidden and the arc is cut as drawn.
    let subs = subpaths(&cut(&open_arc(2.0)));
    assert_eq!(subs.len(), 1, "{subs:?}");
    assert!(!subs[0].1, "{subs:?}");
}

// ---------------------------------------------------------------- closed hairlines and thin slots

#[test]
fn thin_closed_slot_stays_a_ring() {
    // 20 x 0.3 mm under a 0.4 mm stroke: hidden under the stroke, but
    // wide enough to be a real slot, so both sides are cut. Started on a
    // short side, so the close is a long side.
    let slot = polyline(
        &[(10.0, 10.3), (10.0, 10.0), (30.0, 10.0), (30.0, 10.3)],
        true,
    );
    let paint = Paint {
        fill: Some(FillRule::NonZero),
        stroke: stroke(0.4, MITER, Cap::Butt),
    };
    let subs = subpaths(&cut(&object(slot, paint, CutOptions::default())));
    assert_eq!(subs.len(), 1, "{subs:?}");
    assert!(subs[0].1, "the slot must stay closed: {subs:?}");
    assert!((length(&subs[0].0) - 40.6).abs() < 1e-6, "{subs:?}");
}

#[test]
fn hairline_spine_does_not_depend_on_start() {
    // A closed hairline, at most 0.07 mm wide.
    let ring = [
        (10.0, 10.0),
        (35.0, 10.05),
        (60.0, 10.0),
        (40.0, 9.98),
        (20.0, 9.98),
    ];
    let spine = |start: usize| {
        let mut pts = ring.to_vec();
        pts.rotate_left(start);
        let subs = subpaths(&cut(&object(
            polyline(&pts, true),
            fill_thin_stroke(),
            CutOptions::default(),
        )));
        assert_eq!(subs.len(), 1, "start {start}: {subs:?}");
        assert!(!subs[0].1, "start {start}: the spine must be open");
        vertices(&subs[0].0)
    };
    let first = spine(0);
    assert_eq!(first.first(), Some(&Point::new(10.0, 10.0)));
    assert_eq!(first.last(), Some(&Point::new(60.0, 10.0)));
    // Between the two sides: below the kink, above the lower side.
    assert!(
        first[1..first.len() - 1]
            .iter()
            .all(|p| p.y > 9.98 && p.y < 10.05),
        "{first:?}"
    );
    for start in 1..ring.len() {
        let other = spine(start);
        assert_eq!(other.len(), first.len(), "start {start}: {other:?}");
        for (a, b) in first.iter().zip(&other) {
            assert!(a.distance(*b) < TOL, "start {start}: {other:?}");
        }
    }
}

/// A closed wavy hairline over 50 mm, `width` wide, with `n` vertices on
/// its upper side and fewer on its lower side, and its centre line.
fn wavy_hairline(n: usize, width: f64) -> (BezPath, BezPath) {
    let centre = |x: f64| Point::new(10.0 + x, 50.0 + 2.0 * (x / 8.0).sin());
    let side = |count: usize, off: f64| -> Vec<Point> {
        (1..count)
            .map(|i| centre(50.0 * i as f64 / count as f64) + kurbo::Vec2::new(0.0, off))
            .collect()
    };
    let mut ring = BezPath::new();
    ring.move_to(centre(0.0));
    for p in side(n, -width / 2.0) {
        ring.line_to(p);
    }
    ring.line_to(centre(50.0));
    for p in side(n * 7 / 10, width / 2.0).into_iter().rev() {
        ring.line_to(p);
    }
    ring.close_path();
    let mut mid = BezPath::new();
    mid.move_to(centre(0.0));
    for i in 1..=4 * n {
        mid.line_to(centre(50.0 * i as f64 / (4 * n) as f64));
    }
    (ring, mid)
}

#[test]
fn hairline_spine_follows_the_middle() {
    let (ring, centre) = wavy_hairline(100, 0.08);
    let subs = subpaths(&cut(&object(
        ring,
        fill_thin_stroke(),
        CutOptions::default(),
    )));
    assert_eq!(subs.len(), 1, "{subs:?}");
    assert!(!subs[0].1, "the spine must be open");
    let spine = &subs[0].0;
    assert!((length(spine) - length(&centre)).abs() < 0.05);
    let worst = vertices(spine)
        .iter()
        .map(|p| dist(&centre, *p))
        .fold(0.0, f64::max);
    assert!(worst < 0.01, "spine is {worst} mm off the centre line");
}

#[test]
fn a_long_hairline_gives_one_open_spine() {
    // About 20000 vertices. No clock: comparing every pair (2e8 pairs) would be far
    // too slow and nextest stops the test; the speed is `long_hairline_spine_is_fast`.
    let (ring, _) = wavy_hairline(11_765, 0.08);
    assert!(ring.elements().len() > 20_000);
    let o = object(ring, fill_thin_stroke(), CutOptions::default());
    let subs = subpaths(&cut(&o));
    assert_eq!(subs.len(), 1);
    assert!(!subs[0].1);
}

#[test]
#[ignore = "speed test, run by hand: cargo test -p flatcraft-engine --test all cutgeom:: -- --ignored"]
fn long_hairline_spine_is_fast() {
    // About 20000 vertices: the hull takes a few milliseconds, comparing
    // every pair (2e8 pairs) takes far longer. There is no step counter
    // here, so the limit is generous: it only catches that quadratic
    // blow-up, not normal timing noise of a busy machine.
    let (ring, _) = wavy_hairline(11_765, 0.08);
    assert!(ring.elements().len() > 20_000);
    let o = object(ring, fill_thin_stroke(), CutOptions::default());
    let t0 = std::time::Instant::now();
    let subs = subpaths(&cut(&o));
    let took = t0.elapsed();
    assert_eq!(subs.len(), 1);
    assert!(!subs[0].1);
    assert!(took < std::time::Duration::from_secs(10), "{took:?}");
}

// ---------------------------------------------------------------- hairline ends at turning points

/// A closed there-and-back arc around (50, 50): out along radius 10, back
/// along radius 10 - `gap`, starting `start` vertices into the ring. Also
/// the arc itself, finely drawn.
fn there_and_back_arc(degrees: f64, gap: f64, start: usize) -> (BezPath, BezPath) {
    let n = 120;
    let at = |r: f64, k: usize| {
        let a = degrees.to_radians() * k as f64 / n as f64;
        (50.0 + r * a.cos(), 50.0 + r * a.sin())
    };
    let mut pts: Vec<(f64, f64)> = (0..=n).map(|k| at(10.0, k)).collect();
    pts.extend((0..n).rev().map(|k| at(10.0 - gap, k)));
    if gap == 0.0 {
        // The last point is the first one again.
        pts.pop();
    }
    pts.rotate_left(start);
    let arc: Vec<(f64, f64)> = (0..=8 * n)
        .map(|k| {
            let a = degrees.to_radians() * k as f64 / (8 * n) as f64;
            (50.0 + 10.0 * a.cos(), 50.0 + 10.0 * a.sin())
        })
        .collect();
    (polyline(&pts, true), polyline(&arc, false))
}

#[test]
fn there_and_back_arcs_are_cut_once_along_the_arc() {
    // Single-stroke letters ("C", "O", "S") saved as outlines that return
    // along themselves. The cut must follow the arc, never a chord.
    for (degrees, gap) in [(300.0, 0.0), (300.0, 0.05), (200.0, 0.0), (200.0, 0.05)] {
        let (ring, arc) = there_and_back_arc(degrees, gap, 0);
        let subs = subpaths(&cut(&object(
            ring,
            fill_thin_stroke(),
            CutOptions::default(),
        )));
        let case = format!("{degrees} deg, gap {gap}");
        assert_eq!(subs.len(), 1, "{case}: {subs:?}");
        assert!(!subs[0].1, "{case}: one open cut");
        let spine = &subs[0].0;
        let pts = vertices(spine);
        let worst = pts
            .windows(2)
            .flat_map(|w| [w[0], w[0].midpoint(w[1]), w[1]])
            .map(|p| dist(&arc, p))
            .fold(0.0, f64::max);
        assert!(worst < 0.05, "{case}: {worst} mm off the arc");
        let true_length = 10.0 * degrees.to_radians();
        assert!(
            (length(spine) - true_length).abs() < 0.3,
            "{case}: {} instead of {true_length}",
            length(spine)
        );
    }
}

#[test]
fn arc_spine_does_not_depend_on_start() {
    for gap in [0.0, 0.05] {
        let spine = |start: usize| {
            let (ring, _) = there_and_back_arc(300.0, gap, start);
            let subs = subpaths(&cut(&object(
                ring,
                fill_thin_stroke(),
                CutOptions::default(),
            )));
            assert_eq!(subs.len(), 1, "gap {gap}, start {start}");
            vertices(&subs[0].0)
        };
        let first = spine(0);
        for start in [1, 37, 120, 121, 200] {
            let other = spine(start);
            assert_eq!(other.len(), first.len(), "gap {gap}, start {start}");
            for (a, b) in first.iter().zip(&other) {
                assert!(a.distance(*b) < TOL, "gap {gap}, start {start}");
            }
        }
    }
}

// ---------------------------------------------------------------- hairline arms are never left uncut

#[test]
fn narrow_v_hairline_is_fully_covered() {
    // A closed V sliver: two 20 mm arms that meet at 8 degrees, 0.05 mm
    // wide, butt ends. Its apex turns as sharply as an end.
    let half = 4.0_f64.to_radians();
    let (c, s) = (half.cos(), half.sin());
    let g = 0.025;
    let k = g / s;
    let tip1 = (50.0 - 20.0 * c, 50.0 - 20.0 * s);
    let tip2 = (50.0 - 20.0 * c, 50.0 + 20.0 * s);
    let ring = [
        (tip1.0 - g * s, tip1.1 + g * c),
        (tip1.0 + g * s, tip1.1 - g * c),
        (50.0 + k, 50.0),
        (tip2.0 + g * s, tip2.1 + g * c),
        (tip2.0 - g * s, tip2.1 - g * c),
        (50.0 - k, 50.0),
    ];
    for start in 0..ring.len() {
        let mut pts = ring.to_vec();
        pts.rotate_left(start);
        let out = cut(&object(
            polyline(&pts, true),
            fill_thin_stroke(),
            CutOptions::default(),
        ));
        assert!(!out.is_empty(), "start {start}");
        for tip in [tip1, tip2] {
            for i in 0..=200 {
                let t = f64::from(i) / 200.0;
                let p = Point::new(50.0 + (tip.0 - 50.0) * t, 50.0 + (tip.1 - 50.0) * t);
                let d = out.iter().map(|r| dist(r, p)).fold(f64::MAX, f64::min);
                assert!(
                    d < 0.05,
                    "start {start}: arm point {p:?} is {d} mm from a cut: {out:?}"
                );
            }
        }
    }
}

// ---------------------------------------------------------------- bands thin along part of their length

/// Two 10 mm squares joined by a 20 mm bar `bar` mm wide: wide on
/// average, thin along the bar.
fn dumbbell(bar: f64) -> BezPath {
    let (y0, y1) = (15.0 - bar / 2.0, 15.0 + bar / 2.0);
    polyline(
        &[
            (10.0, 10.0),
            (20.0, 10.0),
            (20.0, y0),
            (40.0, y0),
            (40.0, 10.0),
            (50.0, 10.0),
            (50.0, 20.0),
            (40.0, 20.0),
            (40.0, y1),
            (20.0, y1),
            (20.0, 20.0),
            (10.0, 20.0),
        ],
        true,
    )
}

#[test]
fn a_stroked_dumbbell_cuts_its_bar_once_and_its_ends_as_rings() {
    // The bar (0.06 mm) is narrower than half the blade offset: its two
    // edges cannot both be cut. It is cut once along its middle, and the
    // two squares are cut as rings that close across the bar's ends.
    let out = cut(&object(
        dumbbell(0.06),
        fill_thin_stroke(),
        CutOptions::default(),
    ));
    let subs = subpaths(&out);
    let rings: Vec<&BezPath> = subs.iter().filter(|s| s.1).map(|s| &s.0).collect();
    let lines: Vec<&BezPath> = subs.iter().filter(|s| !s.1).map(|s| &s.0).collect();
    assert_eq!(rings.len(), 2, "{subs:?}");
    for r in &rings {
        assert!((r.area().abs() - 100.0).abs() < 0.01, "{}", r.area());
    }
    assert_eq!(lines.len(), 1, "{subs:?}");
    // A blunt end starts the spine at a corner, half a bar width off.
    assert!(
        (length(lines[0]) - 20.0).abs() < 0.05,
        "{}",
        length(lines[0])
    );
    // Along the middle of the bar, never on its edges twice.
    for i in 0..=100 {
        let p = Point::new(20.0 + 0.2 * f64::from(i), 15.0);
        assert!(dist(lines[0], p) <= 0.031, "{p:?}");
    }
    // The line meets both rings, so nothing between them is left uncut.
    for end in [Point::new(20.0, 15.0), Point::new(40.0, 15.0)] {
        let d = rings.iter().map(|r| dist(r, end)).fold(f64::MAX, f64::min);
        assert!(d <= 0.031, "{end:?}: {d}");
        assert!(dist(lines[0], end) <= 0.031, "{end:?}");
    }
}

#[test]
fn a_fill_only_dumbbell_drops_its_bar_as_a_sliver() {
    let o = object(dumbbell(0.06), fill_only(), CutOptions::default());
    let (paths, left) = flatcraft_engine::cutgeom::cut_path_counted(
        &o.geometry[0],
        &o.cut,
        o.transform.affine(o.local_bounds),
        TOL,
        flatcraft_engine::report::min_width_mm(0.25),
    );
    let subs = subpaths(&paths);
    assert_eq!(subs.len(), 2, "{subs:?}");
    assert!(
        subs.iter()
            .all(|s| s.1 && (s.0.area().abs() - 100.0).abs() < 0.01)
    );
    assert_eq!(left.slivers, 1);
}

#[test]
fn a_wide_bar_and_sharp_tips_stay_one_ring() {
    // A 0.3 mm bar is wider than the blade's narrowest feature: the
    // dumbbell is one ring, as before.
    let subs = subpaths(&cut(&object(
        dumbbell(0.3),
        fill_thin_stroke(),
        CutOptions::default(),
    )));
    assert_eq!(subs.len(), 1, "{subs:?}");
    assert!(subs[0].1);
    // A 10 deg tip is thin near its point, but it meets the rest of the
    // shape once: a tip, not a bar. It stays part of the ring.
    let half = 30.0 * (5.0f64).to_radians().tan();
    let tip = polyline(
        &[(10.0, 50.0), (40.0, 50.0 - half), (40.0, 50.0 + half)],
        true,
    );
    let subs = subpaths(&cut(&object(
        tip,
        fill_thin_stroke(),
        CutOptions::default(),
    )));
    assert_eq!(subs.len(), 1, "{subs:?}");
    assert!(subs[0].1);
}

#[test]
fn a_frame_thin_on_one_side_cuts_that_side_once() {
    // A 20 mm square frame, 3 mm wide, but only 0.05 mm on its right side
    // (an even-odd hole): the thin side is a bar between two wide ends.
    let mut p = polyline(
        &[(10.0, 10.0), (30.0, 10.0), (30.0, 30.0), (10.0, 30.0)],
        true,
    );
    p.extend(polyline(
        &[(13.0, 13.0), (29.95, 13.0), (29.95, 27.0), (13.0, 27.0)],
        true,
    ));
    let paint = Paint {
        fill: Some(FillRule::EvenOdd),
        stroke: stroke(0.2, MITER, Cap::Butt),
    };
    let subs = subpaths(&cut(&object(p, paint, CutOptions::default())));
    let rings: Vec<&BezPath> = subs.iter().filter(|s| s.1).map(|s| &s.0).collect();
    let lines: Vec<&BezPath> = subs.iter().filter(|s| !s.1).map(|s| &s.0).collect();
    // The rest of the frame is one "C" ring, the thin side one line.
    assert_eq!(rings.len(), 1, "{subs:?}");
    assert_eq!(lines.len(), 1, "{subs:?}");
    assert!(
        (length(lines[0]) - 14.0).abs() < 0.2,
        "{}",
        length(lines[0])
    );
    assert!(dist(lines[0], Point::new(29.975, 20.0)) < 0.03);
    // Nothing of the frame's edge is left uncut.
    for i in 0..=200 {
        let t = f64::from(i) / 200.0;
        for q in [
            Point::new(10.0 + 20.0 * t, 10.0),
            Point::new(10.0, 10.0 + 20.0 * t),
            Point::new(13.0 + 16.95 * t, 13.0),
        ] {
            let d = subs.iter().map(|s| dist(&s.0, q)).fold(f64::MAX, f64::min);
            assert!(d < 0.03, "{q:?}: {d}");
        }
    }
}

/// The distance from `p` to the nearest of the straight `axes`.
fn axes_dist(axes: &[(Point, Point)], p: Point) -> f64 {
    axes.iter()
        .map(|(a, b)| kurbo::Line::new(*a, *b).nearest(p, 1e-9).distance_sq.sqrt())
        .fold(f64::MAX, f64::min)
}

/// Checks that `out` cuts a branched hairline `ring` with the middle
/// lines `axes` once: `lines` open paths, together as long as the axes,
/// every cut on an axis, and every point of the hairline's edge near a
/// cut.
fn assert_cut_once_along(out: &[BezPath], ring: &BezPath, axes: &[(Point, Point)], lines: usize) {
    let subs = subpaths(out);
    assert_eq!(subs.len(), lines, "{subs:?}");
    assert!(subs.iter().all(|s| !s.1), "{subs:?}");
    let total: f64 = subs.iter().map(|s| length(&s.0)).sum();
    let want: f64 = axes.iter().map(|(a, b)| a.distance(*b)).sum();
    // Never out and back along an arm: one cut per arm.
    assert!((total - want).abs() < 0.3, "{total} vs {want}");
    for (s, _) in &subs {
        for seg in s.segments() {
            for i in 0..=20 {
                let p = kurbo::ParamCurve::eval(&seg, f64::from(i) / 20.0);
                assert!(axes_dist(axes, p) < 0.04, "{p:?} is off the middle");
            }
        }
    }
    for seg in ring.segments() {
        for i in 0..=50 {
            let p = kurbo::ParamCurve::eval(&seg, f64::from(i) / 50.0);
            let d = subs.iter().map(|s| dist(&s.0, p)).fold(f64::MAX, f64::min);
            assert!(d < 0.12, "{p:?} is {d} mm from a cut");
        }
    }
}

#[test]
fn a_y_hairline_is_cut_once_along_its_skeleton() {
    // A closed "Y" hairline 0.06 mm wide: three arms meet in the middle.
    // It is cut once along each arm: the two arms that run on
    // straightest as one line, the third as another. Never along both
    // edges, never out and back.
    let w = 0.03;
    let (s, c) = (60f64.to_radians().sin(), 60f64.to_radians().cos());
    let ring = polyline(
        &[
            (50.0 - w, 30.0),
            (50.0 + w, 30.0),
            (50.0 + w, 50.0 - w),
            (50.0 + 20.0 * s, 50.0 + 20.0 * c - 2.0 * w),
            (50.0 + 20.0 * s, 50.0 + 20.0 * c + 2.0 * w),
            (50.0, 50.0 + 2.0 * w),
            (50.0 - 20.0 * s, 50.0 + 20.0 * c + 2.0 * w),
            (50.0 - 20.0 * s, 50.0 + 20.0 * c - 2.0 * w),
            (50.0 - w, 50.0 - w),
        ],
        true,
    );
    let out = cut(&object(
        ring.clone(),
        fill_thin_stroke(),
        CutOptions::default(),
    ));
    let centre = Point::new(50.0, 50.0);
    let axes = [
        (Point::new(50.0, 30.0), centre),
        (centre, Point::new(50.0 + 20.0 * s, 50.0 + 20.0 * c)),
        (centre, Point::new(50.0 - 20.0 * s, 50.0 + 20.0 * c)),
    ];
    assert_cut_once_along(&out, &ring, &axes, 2);
}

#[test]
fn a_t_and_an_x_hairline_are_cut_once() {
    let h = 0.03;
    // A "T": a 20 mm bar with a 10 mm stem from its middle.
    let t = polyline(
        &[
            (40.0, 50.0 - h),
            (60.0, 50.0 - h),
            (60.0, 50.0 + h),
            (50.0 + h, 50.0 + h),
            (50.0 + h, 60.0),
            (50.0 - h, 60.0),
            (50.0 - h, 50.0 + h),
            (40.0, 50.0 + h),
        ],
        true,
    );
    let out = cut(&object(
        t.clone(),
        fill_thin_stroke(),
        CutOptions::default(),
    ));
    let centre = Point::new(50.0, 50.0);
    let axes = [
        (Point::new(40.0, 50.0), Point::new(60.0, 50.0)),
        (centre, Point::new(50.0, 60.0)),
    ];
    assert_cut_once_along(&out, &t, &axes, 2);
    // The bar is one line through the junction.
    assert!(
        subpaths(&out)
            .iter()
            .any(|s| (length(&s.0) - 20.0).abs() < 0.1),
        "{out:?}"
    );
    // An "X": two 20 mm bars that cross.
    let x = polyline(
        &[
            (40.0, 50.0 - h),
            (50.0 - h, 50.0 - h),
            (50.0 - h, 40.0),
            (50.0 + h, 40.0),
            (50.0 + h, 50.0 - h),
            (60.0, 50.0 - h),
            (60.0, 50.0 + h),
            (50.0 + h, 50.0 + h),
            (50.0 + h, 60.0),
            (50.0 - h, 60.0),
            (50.0 - h, 50.0 + h),
            (40.0, 50.0 + h),
        ],
        true,
    );
    let out = cut(&object(
        x.clone(),
        fill_thin_stroke(),
        CutOptions::default(),
    ));
    let axes = [
        (Point::new(40.0, 50.0), Point::new(60.0, 50.0)),
        (Point::new(50.0, 40.0), Point::new(50.0, 60.0)),
    ];
    assert_cut_once_along(&out, &x, &axes, 2);
    for (s, _) in subpaths(&out) {
        assert!((length(&s) - 20.0).abs() < 0.1, "{}", length(&s));
    }
}

#[test]
fn three_wide_parts_joined_by_thin_bars_keep_their_rings() {
    // Three 10 mm squares joined by 0.06 mm bars that meet in a "T": the
    // thin part meets the wide rest in three places. The squares stay
    // rings that close across the bars' ends; the bars are cut once,
    // along their middle, and meet the rings.
    let h = 0.03;
    let shape = polyline(
        &[
            (20.0, 45.0),
            (30.0, 45.0),
            (30.0, 50.0 - h),
            (70.0, 50.0 - h),
            (70.0, 45.0),
            (80.0, 45.0),
            (80.0, 55.0),
            (70.0, 55.0),
            (70.0, 50.0 + h),
            (50.0 + h, 50.0 + h),
            (50.0 + h, 70.0),
            (55.0, 70.0),
            (55.0, 80.0),
            (45.0, 80.0),
            (45.0, 70.0),
            (50.0 - h, 70.0),
            (50.0 - h, 50.0 + h),
            (30.0, 50.0 + h),
            (30.0, 55.0),
            (20.0, 55.0),
        ],
        true,
    );
    let out = cut(&object(shape, fill_thin_stroke(), CutOptions::default()));
    let subs = subpaths(&out);
    let rings: Vec<&BezPath> = subs.iter().filter(|s| s.1).map(|s| &s.0).collect();
    let lines: Vec<&BezPath> = subs.iter().filter(|s| !s.1).map(|s| &s.0).collect();
    assert_eq!(rings.len(), 3, "{subs:?}");
    for r in &rings {
        assert!((r.area().abs() - 100.0).abs() < 0.01, "{}", r.area());
    }
    assert_eq!(lines.len(), 2, "{subs:?}");
    let total: f64 = lines.iter().map(|l| length(l)).sum();
    assert!((total - 60.0).abs() < 0.1, "{total}");
    let axes = [
        (Point::new(30.0, 50.0), Point::new(70.0, 50.0)),
        (Point::new(50.0, 50.0), Point::new(50.0, 70.0)),
    ];
    for l in &lines {
        for seg in l.segments() {
            for i in 0..=20 {
                let p = kurbo::ParamCurve::eval(&seg, f64::from(i) / 20.0);
                assert!(axes_dist(&axes, p) < 0.031, "{p:?}");
            }
        }
    }
    // Each bar reaches its square, so nothing between them is uncut.
    for end in [
        Point::new(30.0, 50.0),
        Point::new(70.0, 50.0),
        Point::new(50.0, 70.0),
    ] {
        let d = rings.iter().map(|r| dist(r, end)).fold(f64::MAX, f64::min);
        assert!(d <= 0.031, "{end:?}: {d}");
        let d = lines.iter().map(|l| dist(l, end)).fold(f64::MAX, f64::min);
        assert!(d <= 0.031, "{end:?}: {d}");
    }
}

fn fill_only() -> Paint {
    Paint {
        fill: Some(FillRule::NonZero),
        stroke: None,
    }
}

#[test]
fn a_dropped_bar_is_named_in_the_sliver_hint() {
    // A fill-only dumbbell: its 0.06 mm bar is dropped, so the shape comes
    // out as two pieces. The hint says that can happen.
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    let svg = svg200(r#"<path d="M10 10 H20 V14.97 H40 V10 H50 V20 H40 V15.03 H20 V20 H10 Z"/>"#);
    run(
        &mut s,
        "object.import_svg",
        json!({ "svg": svg, "name": "bell" }),
    );
    let c = run(&mut s, "document.check", json!({}));
    let issue = c["issues"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["code"] == "thin_slivers")
        .unwrap_or_else(|| panic!("{c}"));
    let hint = issue["hint"].as_str().unwrap();
    assert!(
        hint.contains("narrow bridge between two wide parts"),
        "{hint}"
    );
    assert!(
        hint.contains("so the shape may come out as several pieces"),
        "{hint}"
    );
    assert!(!hint.contains('\u{2014}'), "{hint}");
}

/// What is left out can be the bridge that holds a shape together: the
/// short text says that it comes out as several pieces, in the check, the
/// preview and the warning, and only then.
#[test]
fn a_shape_that_falls_apart_says_so() {
    const APART: &str = "It is a narrow bridge, so the shape may come out as several pieces.";
    let bell = r#"<path d="M10 10 H20 V14.97 H40 V10 H50 V20 H40 V15.03 H20 V20 H10 Z"/>"#;
    // A frame that is thin along a part of one side: without that part it
    // is open, but still one piece.
    let frame = r#"<path fill-rule="evenodd" d="M10 10 H50 V40 H10 Z M15 10.06 H45 V35 H15 Z"/>"#;
    let square = r#"<rect x="70" y="70" width="10" height="10"/><rect x="20" y="70" width="40" height="0.06"/>"#;
    for mode in ["object_outlines", "merged_outline", "visible_outline"] {
        for (svg, apart) in [(bell, true), (frame, false), (square, false)] {
            let dir = tempfile::tempdir().unwrap();
            let mut s = session(&dir);
            let params = json!({ "svg": svg200(svg), "name": "bell" });
            run(&mut s, "object.import_svg", params);
            let params = json!({ "ids": [], "mode": mode });
            run(&mut s, "object.set_cut_options", params);
            let c = run(&mut s, "document.check", json!({}));
            let p = run(&mut s, "job.preview", json!({}));
            for (what, v) in [
                ("check", &c["issues"]),
                ("preview", &p["issues"]),
                ("warnings", &p["warnings"]),
            ] {
                let said = v.to_string();
                assert!(said.contains("leaves out 1 part"), "{mode} {what}: {said}");
                assert_eq!(said.contains(APART), apart, "{mode} {what} {svg}: {said}");
            }
        }
    }
}

/// The cut of a job that starts at the origin is the cut of Layout,
/// moved, whether it was there already or not.
#[test]
fn a_moved_seed_gives_the_moved_cut() {
    use flatcraft_engine::cutgeom::CutGeometry;
    use flatcraft_engine::job::JobInput;
    use flatcraft_engine::start::Start;
    use kurbo::Vec2;
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    let mut add = |shape: &str| {
        let svg = format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="300mm" height="300mm" viewBox="0 0 300 300">{shape}</svg>"##
        );
        run(
            &mut s,
            "object.import_svg",
            json!({ "svg": svg, "name": "o" }),
        )["id"]
            .as_u64()
            .unwrap()
    };
    let welded = [
        add(r#"<circle cx="40" cy="40" r="13"/>"#),
        add(r#"<rect x="45" y="30" width="30" height="17"/>"#),
    ];
    let seen = [
        add(r#"<circle cx="120" cy="40" r="15"/>"#),
        add(r#"<rect x="125" y="30" width="30" height="17"/>"#),
    ];
    let hidden = add(r#"<rect x="130" y="34" width="4" height="4"/>"#);
    let ring = add(r#"<path fill-rule="evenodd" d="M30 90H90V150H30Z M45 105V135H75V105Z"/>"#);
    let dashed = add(
        r#"<path d="M110 90C150 80 160 130 120 150Z" fill="none" stroke="black" stroke-width="3"/>"#,
    );
    let mode = |s: &mut Session, ids: &[u64], mode: &str| {
        run(
            s,
            "object.set_cut_options",
            json!({ "ids": ids, "mode": mode }),
        );
    };
    mode(&mut s, &welded, "merged_outline");
    mode(&mut s, &seen, "visible_outline");
    mode(&mut s, &[hidden], "visible_outline");
    run(
        &mut s,
        "object.reorder",
        json!({ "ids": [hidden], "to": "back" }),
    );
    run(
        &mut s,
        "object.add_bridge",
        json!({ "points_mm": [[60.0, 80.0], [60.0, 160.0]], "width_mm": 3.0 }),
    );
    run(
        &mut s,
        "object.set_line_style",
        json!({ "ids": [dashed], "style": "dashed" }),
    );
    let input = JobInput::of(&s).unwrap();
    let here = input.cut_geometry();
    assert!(!here.merged_into.is_empty() && !here.covered.is_empty());
    assert!(here.bridges.is_some());
    assert!(
        here.pieces(flatcraft_core::document::ObjectId(dashed))
            .len()
            > 10
    );
    let _ = ring;

    let close = |a: &CutGeometry, b: &CutGeometry, by: Vec2| {
        assert!(a.per_object.keys().eq(b.per_object.keys()));
        assert_eq!(a.merged_into, b.merged_into);
        assert_eq!(a.covered, b.covered);
        assert_eq!(a.facts, b.facts);
        for (id, pieces) in &a.per_object {
            let other = b.pieces(*id);
            assert_eq!(pieces.len(), other.len(), "{id:?}");
            for (p, q) in pieces.iter().zip(other) {
                assert_eq!((p.source, &p.label, p.dash), (q.source, &q.label, q.dash));
                let (p, q) = (p.path.elements(), q.path.elements());
                assert_eq!(p.len(), q.len(), "{id:?}");
                for (p, q) in p.iter().zip(q) {
                    let d = p
                        .end_point()
                        .zip(q.end_point())
                        .map_or(0.0, |(p, q)| (p + by).distance(q));
                    assert!(d < 1e-9, "{id:?}: {p:?} {q:?}");
                }
            }
            let (x, y) = (a.bounds(*id).unwrap() + by, b.bounds(*id).unwrap());
            assert!((x.origin() - y.origin()).hypot() < 1e-9);
        }
    };
    for by in [Vec2::new(-37.3, 112.91), Vec2::new(-900.123, -400.7)] {
        let start = Start {
            by,
            area: Rect::new(0.0, 0.0, 300.0, 300.0),
            length_mm: 300.0,
            along_mm: 5.0,
            across_mm: 5.0,
            ahead_mm: 0.0,
            weed_area: None,
            without_a_test: false,
        };
        let seeded = input.clone().moved(&start);
        // A frame gets nothing, and works nothing out.
        assert!(seeded.cut_geometry_if_ready().is_none());
        let seeded = seeded.cut_geometry();
        let fresh = input.clone().with_seed(None).moved(&start).cut_geometry();
        close(&seeded, &fresh, Vec2::ZERO);
        close(&here, &seeded, by);
    }
}

/// Curves whose middle is straight to the last bits: the flattening of kurbo
/// answers them with a point that is no number.
#[test]
fn a_drawing_of_even_curves_is_imported_and_cut() {
    let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="54.13494244230278mm" height="54.13494244230278mm" viewBox="-5 -5 54.13494244230278 54.13494244230278"><path d="M0 11.033735610575695C22.06747122115139 -6.620241366345417 0 22.06747122115139 22.06747122115139 11.033735610575695C11.033735610575695 22.06747122115139 11.033735610575695 0 0 11.033735610575695Z"/></svg>"#;
    let dirs = crate::common::dirs();
    let mut s = crate::common::session(&dirs);
    let id = crate::common::import_svg(&mut s, "even", svg);
    for mode in [
        "all_lines",
        "object_outlines",
        "merged_outline",
        "visible_outline",
    ] {
        crate::common::run(
            &mut s,
            "object.set_cut_options",
            json!({ "ids": [id], "mode": mode }),
        );
        let said = crate::common::run(&mut s, "document.check", json!({}));
        // Where it crosses itself a part is too thin to cut, and that is all.
        let issues = said["issues"].as_array().unwrap();
        let known = issues.iter().all(|i| i["code"] == "thin_slivers");
        assert!(known, "{mode}: {said}");
        assert!(!crate::common::cut_lines(&s).is_empty(), "{mode}");
    }
}
