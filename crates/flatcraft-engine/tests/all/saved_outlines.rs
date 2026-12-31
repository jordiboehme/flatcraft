//! `outlines-0.5.0.flatcraft` has strokes that are cut as outlines, with
//! bridges, line styles, an outline that follows its original, an
//! Auto-arrange group, two objects welded into one outline, two of which only
//! the visible edges are cut, and one with a threshold of its own and shapes
//! too thin to cut. It was saved with kurbo 0.13.1, and
//! `outlines-0.5.0.json` is what was cut of it then. Another kurbo makes other
//! points on the same edges: what the person saved has to stay as it was.

use crate::common;

use common::{dirs, run, session};
use flatcraft_engine::session::Session;
use kurbo::{BezPath, Line, ParamCurve as _, ParamCurveNearest as _, Point, Shape as _};
use serde_json::{Value, json};

const FILE: &[u8] = include_bytes!("../fixtures/outlines-0.5.0.flatcraft");
const THEN: &str = include_str!("../fixtures/outlines-0.5.0.json");

/// How far a line may be from where it was, mm: both versions are within
/// 0.01 mm of the same edge.
const NEAR_MM: f64 = 0.02;

/// How far the edge itself may be from where it was, mm.
const EDGE_MM: f64 = 0.01;

/// How much its length may change: fewer points on a curve make it shorter.
const LENGTH: f64 = 0.001;

/// The stroke of the drop ends flat at its tip, at y 110. It was cut 0.022 mm
/// past it.
const DROP_TIP_MM: (f64, f64) = (109.9778, 110.0);
/// These edges had small teeth where they turn tightly, or a flat end cut past
/// its line, which made them longer: what they were, and what the curve gives.
const TOOTHED_MM: [(&str, f64, f64); 5] = [
    ("eight", 130.7444, 130.4005),
    ("two", 93.3199, 93.1042),
    ("weld a", 196.3014, 196.0303),
    ("before", 90.2127, 89.9626),
    ("slivers", 67.4197, 67.2961),
];
/// Lines farther than [`EDGE_MM`] from where they were, by their length then:
/// how far, and why. Measured against the curves themselves.
const ASIDE_MM: [(&str, f64, f64); 5] = [
    // 0.0051 mm off the exact edge then, 0.0084 on its other side now.
    ("blob", 165.1269, 0.0108),
    // 0.0085 then, 0.0081 now.
    ("drop", 135.2986, 0.0107),
    // The flat end past the tip.
    ("drop", 180.0468, 0.0223),
    // 0.0109 then, 0.0081 now.
    ("ring", 208.334, 0.0116),
    // The flat end past the line. 0.0017 now.
    ("slivers", 67.4197, 0.0115),
];

fn numbers(v: &Value) -> Vec<f64> {
    match v {
        Value::Array(all) => all.iter().flat_map(numbers).collect(),
        v => vec![v.as_f64().unwrap()],
    }
}

fn near(a: &[f64], b: &[f64], mm: f64) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| (a - b).abs() <= mm)
}

/// The largest distance from a point along `from` to the line `to`.
fn apart(from: &[f64], to: &[f64]) -> f64 {
    let lines = |all: &[f64]| -> Vec<(Point, Point)> {
        let points: Vec<Point> = all.chunks(2).map(|p| Point::new(p[0], p[1])).collect();
        points.windows(2).map(|w| (w[0], w[1])).collect()
    };
    let to = lines(to);
    let nearest = |p: Point| {
        let off = |&(a, b): &(Point, Point)| Line::new(a, b).nearest(p, 1e-9).distance_sq;
        to.iter().map(off).fold(f64::MAX, f64::min).sqrt()
    };
    let along = |(a, b): (Point, Point)| (0..=4).map(move |i| a.lerp(b, f64::from(i) / 4.0));
    let points = lines(from).into_iter().flat_map(along);
    points.map(nearest).fold(0.0, f64::max)
}

/// The points of a line, one after the other, back to the start of a ring.
fn points_of(path: &BezPath) -> Vec<f64> {
    let ends = path.segments().map(|s| s.end());
    let start = path.segments().next().map(|s| s.start());
    start
        .into_iter()
        .chain(ends)
        .flat_map(|p| [p.x, p.y])
        .collect()
}

/// The design as it is cut now is the one of the file.
#[track_caller]
fn as_it_was(s: &Session) {
    let then: Value = serde_json::from_str(THEN).unwrap();
    let then = then["objects"].as_array().unwrap();
    let cut = s.cut_geometry().unwrap();
    let objects = &s.doc().document.objects;
    assert_eq!(objects.len(), then.len());
    for (o, was) in objects.iter().zip(then) {
        let name = &o.name;
        assert_eq!(was["name"], json!(name));
        let c = o.transform.center_mm;
        assert!(
            near(&[c.x, c.y], &numbers(&was["place"]), 0.001),
            "{name} moved: {c:?}"
        );
        // The bridges are saved as they are, wherever Auto bridges would put
        // them today.
        match &o.bridge {
            None => assert!(was["bridge"].is_null(), "{name}"),
            Some(b) => {
                let hosts: Vec<u64> = b.hosts.iter().map(|h| h.0).collect();
                assert_eq!(
                    (&was["bridge"]["auto"], &was["bridge"]["hosts"]),
                    (&json!(b.auto), &json!(hosts)),
                    "{name}"
                );
                let points = flatcraft_engine::bridge::object::placed_points(o);
                assert!(
                    near(&points.concat(), &numbers(&was["bridge"]["points"]), 0.001),
                    "{name}: {points:?}"
                );
            }
        }
        // The same lines, in any order: solid ones, dashes and gaps, and the
        // gaps the bridges leave.
        let mut left: Vec<&Value> = was["lines"].as_array().unwrap().iter().collect();
        for p in cut.pieces(o.id) {
            let b = p.path.bounding_box();
            let now = [b.x0, b.y0, b.x1, b.y1];
            let length = p.path.perimeter(0.001);
            let closed = p.path.elements().last() == Some(&kurbo::PathEl::ClosePath);
            let same = |l: &&Value| {
                let mut was = l["length"].as_f64().unwrap();
                if let Some(t) = TOOTHED_MM.iter().find(|t| name == t.0 && was == t.1) {
                    was = t.2;
                }
                let mut edge = numbers(&l["box"]);
                if name == "drop" && edge[1] == DROP_TIP_MM.0 {
                    edge[1] = DROP_TIP_MM.1;
                }
                l["dash"] == p.dash
                    && l["closed"] == closed
                    && near(&now, &edge, NEAR_MM)
                    && (length - was).abs() <= NEAR_MM + LENGTH * was
            };
            let i = left.iter().position(same);
            let was = left.remove(i.unwrap_or_else(|| {
                panic!("{name} has a new line: {now:?}, {length} mm long, left {left:?}")
            }));
            // Not only its box: the edge lies where it lay.
            let of_it = |a: &&(&str, f64, f64)| name == a.0 && was["length"] == json!(a.1);
            let most = ASIDE_MM.iter().find(of_it).map_or(EDGE_MM, |a| a.2);
            let (now, mut was) = (points_of(&p.path), numbers(&was["points"]));
            if closed {
                was.extend_from_within(..2);
            }
            let off = apart(&now, &was).max(apart(&was, &now));
            assert!(off <= most, "{name}: a line is {off} mm from where it was");
        }
        assert!(left.is_empty(), "{name} lost {left:?}");
    }
}

#[test]
fn a_project_of_the_old_outlines_is_cut_as_before() {
    let d = dirs();
    let path = d.out.path().join("outlines.flatcraft");
    std::fs::write(&path, FILE).unwrap();
    let mut s = session(&d);
    let r = run(&mut s, "project.open", json!({ "path": path }));
    assert!(r["warnings"].as_array().is_none_or(Vec::is_empty), "{r}");
    as_it_was(&s);
    assert!(!s.doc().dirty);
    // The first command brings every group, outline and bridge up to date.
    let first = &s.doc().document.objects[0];
    let same = json!({ "id": first.id.0, "name": first.name });
    run(&mut s, "object.rename", same);
    as_it_was(&s);
    // And once more from a file of today.
    run(&mut s, "project.save", json!({ "path": path }));
    run(&mut s, "project.open", json!({ "path": path }));
    as_it_was(&s);
}
