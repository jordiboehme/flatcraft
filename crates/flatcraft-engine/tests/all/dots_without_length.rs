//! A line without length: SVG draws it as a dot when its ends are round or
//! square, and not at all when they are flat. The box of the object, its
//! outline for packing, the cut and the job all say the same.

use crate::common;

use common::{Dirs, dirs, import_svg, run, session};
use flatcraft_core::document::{ObjectId, StepId};
use flatcraft_engine::cutgeom::{Knife, cut_bounds, cut_outline, loose_object_bounds};
use flatcraft_engine::job;
use flatcraft_engine::report;
use flatcraft_engine::session::Session;
use kurbo::{Rect, Shape as _};
use serde_json::json;

/// All the ways to write it, at 50, 60.
const DOTS: [&str; 5] = [
    "M50 60h0",
    "M50 60z",
    "M50 60L50 60",
    "M50 60C50 60 50 60 50 60",
    "M50 60h0z",
];

/// The modes that cut what a stroke covers.
const MODES: [&str; 3] = ["object_outlines", "merged_outline", "visible_outline"];

const SQUARE: Rect = Rect::new(10.0, 10.0, 20.0, 20.0);

/// A square and the line `d`, `width` mm wide with the ends `cap`.
fn drawing(d: &Dirs, line: &str, cap: &str, width: f64, mode: &str, fill: &str) -> (Session, u64) {
    let mut s = session(d);
    let svg = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="100mm" viewBox="0 0 100 100"><path d="M10 10h10v10h-10z"/><path d="{line}" fill="{fill}" stroke="#000" stroke-width="{width}" stroke-linecap="{cap}"/></svg>"##
    );
    let id = import_svg(&mut s, "drawing", &svg);
    run(
        &mut s,
        "object.set_cut_options",
        json!({ "ids": [id], "mode": mode, "strokes": "outline" }),
    );
    // Back to where the drawing has it, whatever its box is.
    let o = &mut s.doc_mut().document.objects[0];
    let to = o.local_bounds.center();
    o.transform.center_mm = kurbo::Point::new(to.x, to.y);
    (s, id)
}

/// What the parts of FlatCraft say of the object: its box, the box of its
/// outline, of its cut and of the paths of its job.
fn boxes(s: &Session, id: u64) -> [Option<Rect>; 5] {
    let o = s.doc().document.get(ObjectId(id)).unwrap();
    let cut = s.cut_geometry().unwrap();
    let all = |b: &mut dyn Iterator<Item = Rect>| b.reduce(|a, b| a.union(b));
    let traced = cut_outline(o, Knife::default()).unwrap();
    // The quick box is never smaller.
    let (loose, exact) = (loose_object_bounds(o), cut_bounds(o, Knife::default()));
    let (loose, exact) = (loose.unwrap(), exact.unwrap());
    assert_eq!(loose.union(exact), loose, "{exact:?} is not in {loose:?}");
    let points = traced.outline.loops.iter().flat_map(|(points, _)| points);
    let plan = job::build(s).unwrap().plan;
    [
        Some(exact),
        all(&mut points.map(|p| Rect::from_points(*p, *p))),
        cut.bounds[&ObjectId(id)],
        all(&mut cut
            .pieces(ObjectId(id))
            .iter()
            .map(|p| p.path.bounding_box())),
        // What the design asks for, before the blade's offset.
        all(&mut plan
            .toolpaths
            .iter()
            .flat_map(|t| t.points.iter().map(|p| Rect::from_points(*p, *p)))),
    ]
}

#[track_caller]
fn all_are(s: &Session, id: u64, want: Rect, what: &str) {
    for (i, b) in boxes(s, id).into_iter().enumerate() {
        let b = b.unwrap_or_else(|| panic!("{what}: no box {i}"));
        let near = |a: f64, b: f64| (a - b).abs() < 0.05;
        assert!(
            near(b.x0, want.x0)
                && near(b.y0, want.y0)
                && near(b.x1, want.x1)
                && near(b.y1, want.y1),
            "{what}: box {i} is {b:?}, not {want:?}"
        );
    }
}

#[test]
fn a_dot_with_round_or_square_ends_is_cut_as_it_shows() {
    let d = dirs();
    for line in DOTS {
        for cap in ["round", "square"] {
            for mode in MODES {
                for fill in ["none", "#000"] {
                    let what = format!("{line} {cap} {mode} {fill}");
                    let (s, id) = drawing(&d, line, cap, 4.0, mode, fill);
                    all_are(
                        &s,
                        id,
                        SQUARE.union(Rect::new(48.0, 58.0, 52.0, 62.0)),
                        &what,
                    );
                    let cut = s.cut_geometry().unwrap();
                    let dot = &cut.pieces(ObjectId(id))[1].path;
                    let area = if cap == "round" {
                        std::f64::consts::PI * 4.0
                    } else {
                        16.0
                    };
                    assert!(
                        (dot.area().abs() - area).abs() < 0.05,
                        "{what}: {}",
                        dot.area()
                    );
                    assert_eq!(cut.pieces(ObjectId(id)).len(), 2, "{what}");
                }
            }
        }
    }
}

/// The box used to reach to 0,0 of the mat, so the object seemed to stick out
/// of the cutting area.
#[test]
fn a_line_without_length_and_flat_ends_is_nothing() {
    let d = dirs();
    for line in DOTS {
        for mode in MODES {
            for fill in ["none", "#000"] {
                let what = format!("{line} {mode} {fill}");
                let (s, id) = drawing(&d, line, "butt", 4.0, mode, fill);
                all_are(&s, id, SQUARE, &what);
                assert_eq!(
                    s.cut_geometry().unwrap().pieces(ObjectId(id)).len(),
                    1,
                    "{what}"
                );
            }
        }
    }
}

/// A pen draws the middle of every stroke, however wide it is: a dot stays the
/// short line it always was, and is not a ring.
#[test]
fn a_pen_still_draws_a_wide_dot_as_a_dot() {
    let d = dirs();
    for line in DOTS {
        let (mut s, _) = drawing(&d, line, "round", 4.0, "object_outlines", "none");
        run(&mut s, "steps.set", json!({ "id": 1, "tool": "pen" }));
        let step = job::JobInput::of_step(&s, StepId(1)).unwrap();
        let plan = job::build_input(&step).unwrap().plan;
        let dots = plan.toolpaths.iter().filter(|t| t.points[0].x > 30.0);
        let dots: Vec<_> = dots.map(|t| &t.points[..]).collect();
        let [[a, b]] = dots[..] else {
            panic!("{line}: {dots:?}");
        };
        let off = a.midpoint(*b).distance(kurbo::Point::new(50.0, 60.0));
        assert!(off < 1e-3 && a.distance(*b) < 0.2, "{line}: {a} {b}");
    }
}

/// The limits for small details are those of every small shape: a dot and a
/// filled circle of its size get the same words.
#[test]
fn a_small_dot_is_as_small_as_a_circle() {
    let d = dirs();
    let small = |s: &Session| {
        let input = job::JobInput::of_the_design(s).unwrap();
        let issues = report::check(&input, None).issues;
        let small = issues
            .into_iter()
            .filter(|i| i.code == report::Code::BelowMinFeature);
        small.map(|i| i.message).collect::<Vec<_>>()
    };
    for (width, count) in [(0.6, 1), (1.0, 1), (3.0, 0)] {
        let (dot, _) = drawing(&d, "M50 60h0", "round", width, "object_outlines", "none");
        let r = width / 2.0;
        let w = 2.0 * r;
        let circle = format!("M{} 60a{r} {r} 0 1 1 {w} 0a{r} {r} 0 1 1 -{w} 0z", 50.0 - r);
        let (circle, _) = drawing(&d, &circle, "butt", 0.0, "object_outlines", "#000");
        assert_eq!(small(&dot), small(&circle), "{width}");
        assert_eq!(small(&dot).len(), count, "{width}");
    }
}
