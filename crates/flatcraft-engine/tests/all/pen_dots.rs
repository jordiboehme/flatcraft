//! A pen draws a dot where a stroke is too short for the plotter: the dot of
//! an i, a full stop, a line without length with a round end. A blade leaves
//! such a stroke out, as before.

use crate::common;

use std::sync::Arc;

use common::{Dirs, dirs, file_output_writes, import_svg, run, session, text_session};
use flatcraft_engine::handwriting::{Handwriter, LineWriter, Strokes};
use flatcraft_engine::job::{self, JobResult};
use flatcraft_engine::session::Session;
use kurbo::Point;
use serde_json::json;

const CAMEO: &str = "file-output-gpgl-cameo2";
const HPGL: &str = "file-output-hpgl";
const PLOTTERS: [&str; 2] = [CAMEO, HPGL];

/// How long a dot is, mm.
const DOT: f64 = 0.15;

/// A line of 10 mm, so there is always something to draw.
const LINE: &str = r#"<path d="M10 10H20"/>"#;

fn new(d: &Dirs, plotter: &str) -> Session {
    with_plotter(session(d), plotter)
}

fn with_plotter(mut s: Session, plotter: &str) -> Session {
    file_output_writes(&mut s, plotter);
    run(&mut s, "job.set_plotter", json!({ "id": plotter }));
    s
}

fn drawing(s: &mut Session, cap: &str, body: &str) -> u64 {
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="100mm" viewBox="0 0 100 100" fill="none" stroke="black" stroke-width="0.3" stroke-linecap="{cap}">{body}</svg>"#
    );
    import_svg(s, "drawing", &svg)
}

fn pen(s: &mut Session) {
    run(s, "steps.set", json!({ "id": 1, "tool": "pen" }));
}

fn built(s: &Session) -> JobResult {
    job::build(s).unwrap()
}

/// The job of `body` with `cap` drawn with a pen on `plotter`.
fn drawn(plotter: &str, cap: &str, body: &str) -> JobResult {
    let d = dirs();
    let mut s = new(&d, plotter);
    drawing(&mut s, cap, body);
    pen(&mut s);
    built(&s)
}

/// The places the bytes put the pen down at and what they draw from there,
/// in plotter units, x first.
fn in_the_bytes(j: &JobResult) -> Vec<Vec<[i32; 2]>> {
    let text = String::from_utf8(j.job.bytes.clone()).unwrap();
    let pairs = |list: &str| -> Vec<[i32; 2]> {
        let n: Vec<i32> = list.split(',').map(|v| v.parse().unwrap()).collect();
        n.chunks(2).map(|p| [p[0], p[1]]).collect()
    };
    let mut out: Vec<Vec<[i32; 2]>> = Vec::new();
    if text.contains('\u{3}') {
        let swap = |p: Vec<[i32; 2]>| p.into_iter().map(|[y, x]| [x, y]);
        for c in text.split('\u{3}') {
            if let Some(at) = c.strip_prefix('M') {
                out.push(swap(pairs(at)).collect());
            } else if let Some(to) = c.strip_prefix('D') {
                out.last_mut().unwrap().extend(swap(pairs(to)));
            }
        }
        return out;
    }
    let (mut down, mut at) = (false, [0, 0]);
    for c in text.split(';').map(str::trim) {
        let (name, list) = c.split_at(c.len().min(2));
        if name == "PU" || name == "PD" {
            let was = std::mem::replace(&mut down, name == "PD");
            if down && !was {
                out.push(vec![at]);
            }
        }
        if matches!(name, "PU" | "PD" | "PA") && !list.is_empty() {
            for p in pairs(list) {
                at = p;
                if down {
                    out.last_mut().unwrap().push(p);
                }
            }
        }
    }
    out
}

/// Checks that `j` draws `dots` dots of [`DOT`] besides `lines` lines: in the
/// plan, in the bytes and without a word about a path left out.
#[track_caller]
fn has_dots(j: &JobResult, lines: usize, dots: &[(f64, f64)], what: &str) {
    let short: Vec<&[Point]> = j
        .plan
        .toolpaths
        .iter()
        .map(|t| &t.points[..])
        .filter(|p| flatcraft_path::clean::length(p) < 0.5)
        .collect();
    assert_eq!(j.plan.toolpaths.len(), lines + dots.len(), "{what}");
    assert_eq!(short.len(), dots.len(), "{what}");
    for (x, y) in dots {
        let at = Point::new(*x, *y);
        let dot = short
            .iter()
            .find(|p| p[0].midpoint(p[1]).distance(at) < 0.02);
        let dot = dot.unwrap_or_else(|| panic!("{what}: no dot at {at}: {short:?}"));
        assert_eq!(dot.len(), 2, "{what}");
        assert!((dot[0].distance(dot[1]) - DOT).abs() < 1e-9, "{what}");
    }
    let bytes = in_the_bytes(j);
    assert_eq!(bytes.len(), lines + dots.len(), "{what}: {bytes:?}");
    assert!(bytes.iter().all(|l| l.len() >= 2), "{what}: {bytes:?}");
    assert_eq!(j.plan.dropped_short, 0, "{what}");
    assert!(j.job.collapsed.is_empty(), "{what}");
    assert!(
        !j.warnings.iter().any(|w| w.contains("plotter step")),
        "{what}: {:?}",
        j.warnings
    );
}

#[test]
fn a_pen_stroke_too_short_to_draw_becomes_a_dot() {
    for plotter in PLOTTERS {
        for (what, body, at) in [
            ("0.01 mm", r#"<path d="M30 30h0.01"/>"#, (30.005, 30.0)),
            ("0.02 mm", r#"<path d="M30.005 30v0.02"/>"#, (30.005, 30.01)),
            // A scribble of 0.06 mm on one spot.
            (
                "a scribble",
                r#"<path d="M30 30l0.015 0l0 0.015l-0.015 0l0 -0.015"/>"#,
                (30.0075, 30.0075),
            ),
        ] {
            let what = format!("{plotter}, {what}");
            has_dots(
                &drawn(plotter, "butt", &format!("{LINE}{body}")),
                1,
                &[at],
                &what,
            );
            has_dots(&drawn(plotter, "butt", body), 0, &[at], &what);
        }
    }
    // Longer than half a step, but both ends round to one step.
    let j = drawn(CAMEO, "butt", r#"<path d="M30.23 30h0.03"/>"#);
    has_dots(&j, 0, &[(30.245, 30.0)], "0.03 mm");
}

#[test]
fn a_dot_lies_as_its_stroke() {
    let j = drawn(CAMEO, "butt", r#"<path d="M30 30l0.006 0.008"/>"#);
    let p = &j.plan.toolpaths[0].points;
    let along = (p[1] - p[0]) / DOT;
    // The order may turn it round.
    let along = along * along.x.signum();
    assert!((along - kurbo::Vec2::new(0.6, 0.8)).hypot() < 1e-3, "{p:?}");
}

#[test]
fn a_line_without_length_is_a_dot_when_its_ends_are_round() {
    for plotter in PLOTTERS {
        for shape in [
            r#"<path d="M30 30L30 30"/>"#,
            r#"<path d="M30 30h0"/>"#,
            r#"<path d="M30 30z"/>"#,
            r#"<path d="M30 30L30 30z"/>"#,
            r#"<path d="M30 30c0 0 0 0 0 0"/>"#,
            r#"<line x1="30" y1="30" x2="30" y2="30"/>"#,
        ] {
            for cap in ["round", "square"] {
                let what = format!("{plotter}, {cap}, {shape}");
                let j = drawn(plotter, cap, &format!("{LINE}{shape}"));
                has_dots(&j, 1, &[(30.0, 30.0)], &what);
                // A lone move has no box to place the object by.
                if !shape.contains("30 30z") || shape.contains('L') {
                    has_dots(&drawn(plotter, cap, shape), 0, &[(30.0, 30.0)], &what);
                }
            }
            // Such a line draws nothing in SVG.
            let what = format!("{plotter}, butt, {shape}");
            let j = drawn(plotter, "butt", &format!("{LINE}{shape}"));
            has_dots(&j, 1, &[], &what);
        }
        // One of several lines of a path.
        let j = drawn(plotter, "round", r#"<path d="M30 30H40M50 50h0"/>"#);
        has_dots(&j, 1, &[(50.0, 50.0)], plotter);
    }
}

#[test]
fn what_is_left_over_of_a_shape_is_no_dot() {
    for (what, body, lines) in [
        ("at the end of a line", r#"<path d="M10 10H20h0"/>"#, 1),
        (
            "after the end of a line",
            r#"<path d="M10 10H20M20 10h0"/>"#,
            1,
        ),
        (
            "at the start of a ring",
            r#"<path d="M10 10H20V20zm0 0h0"/>"#,
            1,
        ),
        (
            "on a line of another path",
            r#"<path d="M10 10H20"/><path d="M15 10h0"/>"#,
            1,
        ),
        (
            "a short bit that touches a line",
            r#"<path d="M10 10H20"/><path d="M15 10v0.02"/>"#,
            1,
        ),
        ("a move", r#"<path d="M30 30M10 10H20"/>"#, 1),
        ("a move at the end", r#"<path d="M10 10H20M30 30"/>"#, 1),
    ] {
        has_dots(&drawn(CAMEO, "round", body), lines, &[], what);
    }
    // The same dot twice is drawn once.
    let twice = r#"<path d="M30 30h0"/><path d="M30 30h0.005"/><path d="M30 30h0"/>"#;
    has_dots(&drawn(CAMEO, "round", twice), 0, &[(30.0, 30.0)], "twice");
}

/// The writer draws a pen that only touched the paper as 0.03 letter heights
/// across and down.
#[test]
fn the_dots_of_small_handwriting_are_drawn() {
    for plotter in PLOTTERS {
        for x in (0..8).map(|i| 50.0 + f64::from(i) * 0.007) {
            let d = dirs();
            let mut s = new(&d, plotter);
            let writer: LineWriter = Arc::new(|_, _, _, _| {
                Ok(Strokes {
                    paths: Arc::new(vec![
                        vec![[0.0, -0.6], [0.0, 0.0]],
                        vec![[0.0, -0.9], [0.03, -0.87]],
                        vec![[0.5, 0.0], [0.503, 0.0], [0.503, 0.003]],
                    ]),
                    hard_to_read: false,
                })
            });
            s.handwriter = Arc::new(Handwriter::made_up("pen-1", writer));
            run(
                &mut s,
                "object.handwriting",
                json!({ "lines": ["i."], "at": { "x": x, "y": 60.0 }, "size_mm": 1.0 }),
            );
            pen(&mut s);
            let j = built(&s);
            let bytes = in_the_bytes(&j);
            assert_eq!(bytes.len(), 3, "{plotter} at {x}: {bytes:?}");
            assert_eq!((j.plan.dropped_short, j.job.collapsed.len()), (0, 0));
        }
    }
}

/// A stroke that fills a plotter step was drawn before too.
#[test]
fn a_stroke_of_one_step_stays_as_it_is() {
    let j = drawn(CAMEO, "round", r#"<path d="M30.01 30h0.051"/>"#);
    assert_eq!(in_the_bytes(&j), [[[600, 600], [601, 600]]]);
    let j = drawn(HPGL, "round", r#"<path d="M30.01 30h0.026"/>"#);
    let p = &j.plan.toolpaths[0].points;
    assert!((p[0].distance(p[1]) - 0.026).abs() < 1e-5, "{p:?}");
}

/// Text along its middle has a line of its own for each dot, long enough
/// also at the smallest size.
#[test]
fn centre_line_text_keeps_its_own_dots() {
    for plotter in PLOTTERS {
        let d = dirs();
        let mut s = with_plotter(text_session(&d), plotter);
        run(
            &mut s,
            "object.text",
            json!({ "text": ".", "draw": "centre_line", "at": { "x": 50.0, "y": 60.0 }, "size_mm": 1.0 }),
        );
        pen(&mut s);
        let j = built(&s);
        let p = &j.plan.toolpaths[0].points;
        assert!((p[0].distance(p[1]) - 0.1095).abs() < 1e-3, "{p:?}");
        assert_eq!(in_the_bytes(&j).len(), 1);
    }
}

#[test]
fn a_blade_leaves_short_strokes_out_as_before() {
    for plotter in PLOTTERS {
        let build = |body: &str| {
            let d = dirs();
            let mut s = new(&d, plotter);
            let id = drawing(&mut s, "round", body);
            let along = json!({ "ids": [id], "mode": "all_lines", "strokes": "centre_line", "auto_threshold_mm": 1.5 });
            run(&mut s, "object.set_cut_options", along);
            built(&s)
        };
        let alone = build(LINE);
        let with = build(&format!(
            r#"{LINE}<path d="M30 30h0.01"/><path d="M40 30h0"/>"#
        ));
        assert_eq!(with.job.bytes, alone.job.bytes, "{plotter}");
        assert_eq!(with.plan.dropped_short, 1, "{plotter}");
        let left_out = "1 path is shorter than half a plotter step and is not cut.";
        assert!(
            with.warnings.iter().any(|w| w == left_out),
            "{:?}",
            with.warnings
        );
    }
}

/// A dot is longer than its stroke, but it never makes a job reach out of the
/// cutting area.
#[test]
fn a_dot_at_the_edge_stays_in_the_cutting_area() {
    let d = dirs();
    let mut s = new(&d, CAMEO);
    let id = drawing(&mut s, "round", r#"<path d="M30 30h0.02"/>"#);
    pen(&mut s);
    let area = run(&mut s, "document.state", json!({}))["cutting_area_mm"].clone();
    let side = |k: &str| area[k].as_f64().unwrap();
    let (x0, x1) = (side("x0"), side("x1"));
    for x in [x0, x1 - 0.02] {
        run(
            &mut s,
            "object.move",
            json!({ "ids": [id], "x_mm": x, "y_mm": side("y0") }),
        );
        let j = built(&s);
        let p = &j.plan.toolpaths[0].points;
        assert!((p[0].distance(p[1]) - DOT).abs() < 1e-9, "{p:?}");
        let inside = |p: &Point| (x0 - 1e-9..=x1 + 1e-9).contains(&p.x);
        assert!(p.iter().all(inside), "{p:?} in {area}");
    }
    // A stroke outside is refused as before.
    run(
        &mut s,
        "object.move",
        json!({ "ids": [id], "x_mm": x1 + 1.0, "y_mm": side("y0") }),
    );
    let e = job::build(&s).unwrap_err().to_string();
    assert!(e.contains("outside the cutting area"), "{e}");
}

/// The preview, the simulation and the card count what the plotter draws.
#[test]
fn preview_and_simulation_have_the_dots() {
    let d = dirs();
    let mut s = new(&d, CAMEO);
    drawing(
        &mut s,
        "round",
        &format!(r#"{LINE}<path d="M30 30h0"/><path d="M40 30h0.01"/>"#),
    );
    pen(&mut s);
    let r = run(&mut s, "job.preview", json!({}));
    assert_eq!(r["toolpaths"], 3, "{r}");
    let cut = r["cut_mm"].as_f64().unwrap();
    assert!((cut - 10.0 - 2.0 * DOT).abs() < 0.02, "{cut}");
    assert!(!r.to_string().contains("plotter step"), "{r}");
    let sim = run(&mut s, "job.simulate", json!({}));
    assert!(!sim.to_string().contains("plotter step"), "{sim}");
    let j = built(&s);
    assert_eq!(j.cut_toolpaths().count(), 3);
}
