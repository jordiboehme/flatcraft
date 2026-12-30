//! `outlines-0.5.0.flatcraft` has strokes that are cut as outlines, with
//! bridges, line styles, an outline that follows its original and an
//! Auto-arrange group. It was saved with kurbo 0.13.1, and
//! `outlines-0.5.0.json` is what was cut of it then. Another kurbo makes other
//! points on the same edges: what the person saved has to stay as it was.

use crate::common;

use common::{dirs, run, session};
use flatcraft_engine::session::Session;
use kurbo::Shape as _;
use serde_json::{Value, json};

const FILE: &[u8] = include_bytes!("../fixtures/outlines-0.5.0.flatcraft");
const THEN: &str = include_str!("../fixtures/outlines-0.5.0.json");

/// How far a line may be from where it was, mm: both versions are within
/// 0.01 mm of the same edge.
const NEAR_MM: f64 = 0.02;

/// How much its length may change: fewer points on a curve make it shorter.
const LENGTH: f64 = 0.001;

/// Three lines were wrong then. The stroke of the drop ends flat at its tip,
/// at y 110, and was cut 0.022 mm past it.
const DROP_TIP_MM: (f64, f64) = (109.9778, 110.0);
/// The edges of the eight and of one ring had small teeth where they turn
/// tightly, which made them longer: what they were, and what the curve gives.
const TOOTHED_MM: [(&str, f64, f64); 2] =
    [("eight", 130.7444, 130.4005), ("two", 93.3199, 93.1042)];

fn numbers(v: &Value) -> Vec<f64> {
    match v {
        Value::Array(all) => all.iter().flat_map(numbers).collect(),
        v => vec![v.as_f64().unwrap()],
    }
}

fn near(a: &[f64], b: &[f64], mm: f64) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| (a - b).abs() <= mm)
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
            left.remove(i.unwrap_or_else(|| {
                panic!("{name} has a new line: {now:?}, {length} mm long, left {left:?}")
            }));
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
