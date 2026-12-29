//! Start at the origin: on a roll the whole job moves to the corner where
//! the cut starts, so no material is wasted.

use crate::common;

use std::collections::BTreeSet;
use std::sync::Arc;

use common::*;
use flatcraft_core::document::{ObjectId, StepId, Tool};
use flatcraft_device::{JobEnd, KnifeCompensation, PlotterProfile};
use flatcraft_engine::cutgeom::cut_bounds;
use flatcraft_engine::job::{JobInput, JobResult, build_input};
use flatcraft_engine::jobs::freeze::freeze;
use flatcraft_engine::jobs::state::{Bounds, FrozenJob, Payload};
use flatcraft_engine::machines::Machine;
use flatcraft_engine::start::{self, Edge, Start, Stay, TooLarge};
use flatcraft_engine::{CommandError, Origin, Session};
use kurbo::{Rect, Shape, Vec2};
use proptest::prelude::*;
use serde_json::{Value, json};

const JINKA: &str = "jinka-xl-pro-1351";
const CAMEO: &str = "silhouette-cameo-2";

/// A session on `preset` and its `media`.
fn on(d: &Dirs, preset: &str, media: &str) -> Session {
    let mut s = session(d);
    file_output_writes(&mut s, preset);
    run(&mut s, "job.set_plotter", json!({ "id": preset }));
    run(&mut s, "job.set_media", json!({ "id": media }));
    s
}

/// The Jinka XL Pro 1351 with a roll 200 mm wide.
fn jinka(d: &Dirs) -> Session {
    let mut s = on(d, JINKA, "roll");
    width(&mut s, 200.0);
    s
}

fn width(s: &mut Session, mm: f64) {
    run(s, "job.set_roll_width", json!({ "width_mm": mm }));
}

/// The person's own copy of the preset `from`, changed by `edit`, as the
/// plotter of the active document.
fn own_copy(s: &mut Session, from: &str, edit: impl FnOnce(&mut PlotterProfile)) {
    let mut p = s.profiles.plotter(from).unwrap();
    p.id = "own-copy".into();
    p.name = "Own copy".into();
    edit(&mut p);
    s.profiles.save_user_plotter(&p, from).unwrap();
    run(s, "job.set_plotter", json!({ "id": "own-copy" }));
}

/// The person's calibrated copy of the Jinka, its roll 200 mm wide.
fn calibrated_jinka(d: &Dirs) -> Session {
    let mut s = on(d, JINKA, "roll");
    own_copy(&mut s, JINKA, |p| p.media[0].calibrated = true);
    width(&mut s, 200.0);
    s
}

/// A rectangle whose box of what is cut is `x..x+w`, `y..y+h`.
fn rect_at(s: &mut Session, x: f64, y: f64, w: f64, h: f64) -> u64 {
    let id = run(
        s,
        "object.add_basic_shape",
        json!({ "kind": "rectangle", "settings": { "width_mm": w, "height_mm": h },
                "center_mm": [x + w / 2.0, y + h / 2.0] }),
    )["id"]
        .as_u64()
        .unwrap();
    let b = cut_box(s, id);
    assert!(
        near(b.x0, x) && near(b.y0, y) && near(b.x1, x + w) && near(b.y1, y + h),
        "{b:?}"
    );
    id
}

/// A 20 mm square with its top left corner at `x`, `y`.
fn square_at(s: &mut Session, x: f64, y: f64) -> u64 {
    rect_at(s, x, y, 20.0, 20.0)
}

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-6
}

/// The box of what is cut of object `id` in Layout.
fn cut_box(s: &Session, id: u64) -> Rect {
    let doc = &s.doc().document;
    let knife = flatcraft_engine::commands::knife_for(&s.profiles, &doc.job.plotter_id);
    cut_bounds(doc.get(ObjectId(id)).unwrap(), knife).unwrap()
}

/// How the job of the active document starts.
fn placed(s: &Session) -> Result<Start, Stay> {
    let doc = &s.doc().document;
    let plotter = s.profiles.plotter(&doc.job.plotter_id).unwrap();
    let knife = flatcraft_engine::commands::knife_of_plotter(&plotter);
    start::place(doc, &plotter, knife, s.prefs.roll_start_gap(), None)
}

fn set(s: &mut Session, params: Value) -> Value {
    run(s, "job.set_start_at_origin", params)
}

fn weed_box(s: &mut Session, margin: f64) {
    run(
        s,
        "job.set_weeding",
        json!({ "box": true, "margin_mm": margin }),
    );
}

fn moved(s: &mut Session, id: u64, dx: f64, dy: f64) {
    run(
        s,
        "object.move",
        json!({ "ids": [id], "dx_mm": dx, "dy_mm": dy }),
    );
}

/// What a case is, how it is made, then by, area, length, along and across.
type Case = (
    &'static str,
    fn(&Dirs) -> Session,
    [f64; 2],
    [f64; 4],
    f64,
    [f64; 2],
);

#[test]
fn the_move_of_each_roll() {
    fn jinka_square(d: &Dirs, params: Value) -> Session {
        let mut s = jinka(d);
        square_at(&mut s, 90.0, 100.0);
        if !params.is_null() {
            set(&mut s, params);
        }
        s
    }
    fn cameo_square(d: &Dirs) -> Session {
        let mut s = on(d, CAMEO, "no-mat");
        square_at(&mut s, 100.0, 500.0);
        s
    }
    let cases: [Case; 12] = [
        (
            "Jinka 1351, roll 200 wide",
            |d| jinka_square(d, Value::Null),
            [85.0, -94.72],
            [5.0, 5.0, 200.0, 30.28],
            30.28,
            [5.0, 5.0],
        ),
        (
            "the same, project 40",
            |d| jinka_square(d, json!({ "distance_mm": 40 })),
            [85.0, -94.72],
            [5.0, 5.0, 200.0, 65.28],
            65.28,
            [40.0, 5.0],
        ),
        (
            "the same, project 0",
            |d| jinka_square(d, json!({ "distance_mm": 0 })),
            [89.72, -94.72],
            [5.0, 5.0, 200.0, 25.56],
            25.56,
            [0.28, 0.28],
        ),
        (
            "the same, default 0, no project value",
            |d| {
                let mut s = jinka_square(d, Value::Null);
                s.prefs.roll_start_gap_mm = 0.0;
                s
            },
            [89.72, -94.72],
            [5.0, 5.0, 200.0, 25.56],
            25.56,
            [0.28, 0.28],
        ),
        (
            "the same, default 12, project 8",
            |d| {
                let mut s = jinka_square(d, json!({ "distance_mm": 8 }));
                s.prefs.roll_start_gap_mm = 12.0;
                s
            },
            [82.0, -94.72],
            [5.0, 5.0, 200.0, 33.28],
            33.28,
            [8.0, 8.0],
        ),
        (
            "Cameo 2 no-mat",
            |d| cameo_square(d),
            [-95.0, -495.0],
            [0.0, 0.0, 299.8, 55.0],
            60.0,
            [5.0, 5.0],
        ),
        (
            "Cameo 2, project 0",
            |d| {
                let mut s = cameo_square(d);
                set(&mut s, json!({ "distance_mm": 0 }));
                s
            },
            [-100.0, -500.0],
            [0.0, 0.0, 299.8, 55.0],
            60.0,
            [0.0, 0.0],
        ),
        (
            "Cameo 2, weed box, margin 30",
            |d| {
                let mut s = cameo_square(d);
                weed_box(&mut s, 30.0);
                s
            },
            [-65.0, -465.0],
            [0.0, 0.0, 299.8, 95.0],
            100.0,
            [5.0, 5.0],
        ),
        (
            "own copy of the 1351, roll calibrated",
            |d| {
                let mut s = calibrated_jinka(d);
                square_at(&mut s, 90.0, 100.0);
                s
            },
            [85.0, -99.72],
            [0.0, 0.0, 200.0, 25.28],
            25.28,
            [5.0, 5.0],
        ),
        (
            "Jinka 200, 190 x 20",
            |d| {
                let mut s = jinka(d);
                rect_at(&mut s, 5.0, 100.0, 190.0, 20.0);
                s
            },
            [0.28, -94.72],
            [5.0, 5.0, 200.0, 30.28],
            30.28,
            [5.0, 4.72],
        ),
        (
            "Jinka 200, 190 x 20, a weed box that is cut off at both edges",
            |d| {
                let mut s = jinka(d);
                rect_at(&mut s, 5.0, 100.0, 190.0, 20.0);
                weed_box(&mut s, 10.0);
                s
            },
            [2.5, -84.72],
            [5.0, 5.0, 200.0, 50.28],
            50.28,
            [5.0, 0.28],
        ),
        (
            "Jinka 200, 20 x 4990",
            |d| {
                let mut s = jinka(d);
                square_at(&mut s, 90.0, 5.0);
                square_at(&mut s, 90.0, 4975.0);
                s
            },
            [85.0, 0.28],
            [5.0, 5.0, 200.0, 5000.0],
            5000.0,
            [4.72, 5.0],
        ),
    ];
    for (name, make, by, area, length, [along, across]) in cases {
        let d = dirs();
        let m = placed(&make(&d)).unwrap_or_else(|e| panic!("{name}: {e:?}"));
        let got = [
            m.by.x,
            m.by.y,
            m.area.x0,
            m.area.y0,
            m.area.x1,
            m.area.y1,
            m.length_mm,
            m.along_mm,
            m.across_mm,
        ];
        let want = [
            by[0], by[1], area[0], area[1], area[2], area[3], length, along, across,
        ];
        assert!(
            got.iter().zip(&want).all(|(a, b)| near(*a, *b)),
            "{name}: {got:?} is not {want:?}"
        );
    }
}

/// Only the size counts: beside the roll, above it, far below its longest
/// feed and at negative coordinates the job comes to the same place.
#[test]
fn the_place_in_layout_does_not_count() {
    for make in [jinka, calibrated_jinka, |d: &Dirs| on(d, CAMEO, "no-mat")] {
        let d = dirs();
        let mut s = make(&d);
        let a = square_at(&mut s, 60.0, 100.0);
        let b = rect_at(&mut s, 100.0, 150.0, 30.0, 10.0);
        let start = placed(&s).unwrap();
        for (dx, dy) in [
            (-60.0, 0.0),
            (-500.0, -700.0),
            (1500.0, 40.0),
            (0.0, 9_000.0),
            (-90.0, -110.0),
        ] {
            moved(&mut s, a, dx, dy);
            moved(&mut s, b, dx, dy);
            let m = placed(&s).unwrap();
            assert!(near(m.by.x + dx, start.by.x), "{dx} {dy}: {m:?}");
            assert!(near(m.by.y + dy, start.by.y), "{dx} {dy}: {m:?}");
            assert_eq!(m.area, start.area, "{dx} {dy}");
            assert!(near(m.length_mm, start.length_mm), "{dx} {dy}: {m:?}");
            moved(&mut s, a, -dx, -dy);
            moved(&mut s, b, -dx, -dy);
        }
    }
}

fn too_large(s: &Session) -> TooLarge {
    match placed(s) {
        Err(Stay::TooLarge(t)) => t,
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_job_that_is_too_large_says_by_how_much() {
    // Across, the holder needs 0.23 mm at the start edge, and the inset
    // stays at the other one.
    let d = dirs();
    let mut s = jinka(&d);
    rect_at(&mut s, 300.0, -400.0, 194.7, 20.0);
    let m = placed(&s).unwrap();
    assert!((0.23..=0.28).contains(&m.across_mm), "{m:?}");

    let mut s = jinka(&d);
    rect_at(&mut s, 5.0, 100.0, 194.8, 20.0);
    let t = too_large(&s);
    assert!(t.too_wide() && !t.too_long());
    assert_eq!(
        t.text(),
        "The job is 0.1 mm too wide for the roll. It is 194.8 mm x 20 mm, and there is room for up to 194.7 mm across. Make it smaller, turn it by 90 degrees or use a wider roll."
    );
    assert_eq!(Stay::TooLarge(t).why(), Some(t.text()));

    // The box around all steps counts, not each object.
    let mut s = jinka(&d);
    square_at(&mut s, 0.0, 0.0);
    let far = square_at(&mut s, 300.0, 0.0);
    let two = run(&mut s, "steps.add", json!({}))["id"].as_u64().unwrap();
    run(
        &mut s,
        "object.set_step",
        json!({ "ids": [far], "step": two }),
    );
    assert_eq!(too_large(&s).width_mm, 320.0);
    // What is not cut does not count.
    run(
        &mut s,
        "object.set_cut",
        json!({ "ids": [far], "cut": false }),
    );
    assert!(placed(&s).is_ok());

    // Wider than any roll of the machine: a wider one does not help.
    let mut s = jinka(&d);
    rect_at(&mut s, 0.0, 0.0, 1300.0, 20.0);
    assert!(
        too_large(&s)
            .text()
            .ends_with("Make it smaller or turn it by 90 degrees.")
    );
    let mut s = jinka(&d);
    rect_at(&mut s, 0.0, 0.0, 1200.0, 20.0);
    assert!(too_large(&s).text().ends_with(" or use a wider roll."));

    // The widest roll of the machine: no wider one to use. Turned it does
    // not fit either.
    let mut s = on(&d, CAMEO, "no-mat");
    rect_at(&mut s, 0.0, 0.0, 400.0, 20.0);
    rect_at(&mut s, 0.0, 3480.0, 400.0, 20.0);
    assert_eq!(
        too_large(&s).text(),
        "The job is 100.2 mm too wide for the roll and 505 mm too long for the feed. It is 400 mm x 3500 mm, and there is room for up to 299.8 mm across and up to 2995 mm along. Make it smaller."
    );
    let mut s = on(&d, CAMEO, "no-mat");
    rect_at(&mut s, 0.0, 0.0, 200.0, 2995.0);
    assert!(near(placed(&s).unwrap().along_mm, 0.0));
}

#[test]
fn the_edge_follows_the_axes() {
    let d = dirs();
    let s = session(&d);
    let edge = |id: &str| start::edge(&s.profiles.plotter(id).unwrap());
    assert_eq!(edge(JINKA), Edge::Bottom);
    assert_eq!(edge(CAMEO), Edge::Top);
    assert_eq!(edge("vevor-sk-720t"), Edge::Top);
}

#[test]
fn what_does_not_count() {
    let d = dirs();
    let mut s = jinka(&d);
    square_at(&mut s, 90.0, 100.0);
    let alone = placed(&s).unwrap();
    let hidden = square_at(&mut s, 10.0, 300.0);
    assert_ne!(placed(&s).unwrap(), alone, "it counts while it is cut");
    run(
        &mut s,
        "object.set_visible",
        json!({ "ids": [hidden], "visible": false }),
    );
    assert_eq!(placed(&s).unwrap(), alone);
    let skipped = square_at(&mut s, 10.0, 400.0);
    run(
        &mut s,
        "object.set_cut",
        json!({ "ids": [skipped], "cut": false }),
    );
    assert_eq!(placed(&s).unwrap(), alone);

    // One of two does not fit the frame of its group and waits under it.
    let mut s = jinka(&d);
    let a = square_at(&mut s, 90.0, 100.0);
    let b = square_at(&mut s, 120.0, 100.0);
    run(
        &mut s,
        "group.auto_arrange",
        json!({ "ids": [a, b], "frame": { "x": 60.0, "y": 60.0, "w": 24.0, "h": 24.0 } }),
    );
    let waiting = s.doc().document.overflow_leaves();
    assert_eq!(waiting.len(), 1, "{waiting:?}");
    let fits = if waiting.contains_key(&ObjectId(a)) {
        b
    } else {
        a
    };
    let at = cut_box(&s, fits);
    let m = placed(&s).unwrap();
    assert!(near(at.x1 + m.by.x, 195.0), "{m:?} {at:?}");
    assert!(near(m.length_mm, 30.28), "{m:?}");

    // A test pattern cut on its own lies there finished: it counts.
    let mut s = jinka(&d);
    square_at(&mut s, 90.0, 100.0);
    let pattern = pattern_at(&mut s, 100.0, 300.0);
    let both = placed(&s).unwrap();
    s.doc_mut()
        .document
        .get_mut(ObjectId(pattern))
        .unwrap()
        .cut_alone = true;
    assert_eq!(placed(&s).unwrap(), both);
    run(
        &mut s,
        "object.set_visible",
        json!({ "ids": [pattern], "visible": false }),
    );
    assert_ne!(placed(&s).unwrap(), both);
}

/// A small test pattern whose centre is at `x`, `y`.
fn pattern_at(s: &mut Session, x: f64, y: f64) -> u64 {
    let id = run(
        s,
        "tools.test_patterns",
        json!({ "tests": ["peel"], "width_mm": 40 }),
    )["id"]
        .as_u64()
        .unwrap();
    let b = cut_box(s, id);
    moved(s, id, x - b.center().x, y - b.center().y);
    id
}

#[test]
fn the_flip_keeps_the_box() {
    use flatcraft_engine::job::JobInput;
    use flatcraft_engine::mirror::{MirrorFacts, cut_flip, reflect};
    for mirror in ["layout", "each_group"] {
        let d = dirs();
        let mut s = jinka(&d);
        square_at(&mut s, 20.0, 100.0);
        let star = run(
            &mut s,
            "object.add_basic_shape",
            json!({ "kind": "star", "settings": { "width_mm": 50, "height_mm": 30 },
                    "center_mm": [120, 160] }),
        )["id"]
            .as_u64()
            .unwrap();
        run(
            &mut s,
            "object.rotate",
            json!({ "ids": [star], "degrees": 17 }),
        );
        run(&mut s, "job.set_mirror", json!({ "mirror": mirror }));
        let doc = s.doc().document.clone();
        let facts = MirrorFacts::from_session(&doc, &s);
        let input = JobInput::unbuilt(&s).unwrap();
        let flip = cut_flip(&doc, &facts, input.knife()).expect("it flips");
        let mut flipped = doc.clone();
        for o in &mut flipped.objects {
            reflect(&mut o.transform, flip.axes[&o.id]);
        }
        let of = |d: &flatcraft_core::document::Document| {
            start::place(d, &input.plotter, input.knife(), 5.0, None).unwrap()
        };
        let (a, b) = (of(&doc), of(&flipped));
        assert!((a.by - b.by).hypot() < 1e-6, "{mirror}: {a:?} {b:?}");
        assert!(near(a.length_mm, b.length_mm), "{mirror}: {a:?} {b:?}");
    }
}

#[test]
fn each_stay_has_its_reason() {
    let d = dirs();
    let mut s = session(&d);
    square_at(&mut s, 50.0, 50.0);
    assert_eq!(placed(&s), Err(Stay::Mat));
    assert_eq!(Stay::Mat.why(), None);

    let mut s = jinka(&d);
    assert_eq!(placed(&s), Err(Stay::Nothing));
    let why = |stay: Stay| stay.why().unwrap();
    assert_eq!(why(Stay::Nothing), "There is nothing to send yet.");
    square_at(&mut s, 50.0, 50.0);
    set(&mut s, json!({ "on": false }));
    assert_eq!(placed(&s), Err(Stay::Off));
    assert_eq!(Stay::Off.why(), None);

    // An export machine with a roll.
    let export = s.profiles.plotter("cricut-design-space-svg").unwrap();
    let mut roll = s.profiles.plotter(JINKA).unwrap();
    roll.protocol = export.protocol;
    let mut doc = s.doc().document.clone();
    doc.job.start_at_origin = true;
    let knife = flatcraft_engine::commands::knife_of_plotter(&roll);
    assert_eq!(
        start::place(&doc, &roll, knife, 5.0, None),
        Err(Stay::Export)
    );
    assert_eq!(
        why(Stay::Export),
        "This machine writes a file for another app. Place the design there."
    );
}

/// How far the holder runs ahead is asked only of a blade FlatCraft steers.
#[test]
fn only_a_steered_blade_runs_ahead() {
    let d = dirs();
    let mut s = jinka(&d);
    let id = square_at(&mut s, 90.0, 100.0);
    let ahead = |s: &Session| {
        let doc = &s.doc().document;
        start::ahead_mm(doc, &s.profiles.plotter(&doc.job.plotter_id).unwrap())
    };
    assert!(near(ahead(&s), 0.28));
    run(&mut s, "steps.set", json!({ "id": 1, "tool": "pen" }));
    assert_eq!(ahead(&s), 0.0);
    // A blade step without an object is not cut.
    let two = run(&mut s, "steps.add", json!({ "tool": "blade" }))["id"]
        .as_u64()
        .unwrap();
    assert_eq!(ahead(&s), 0.0);
    run(
        &mut s,
        "object.set_step",
        json!({ "ids": [id], "step": two }),
    );
    assert!(near(ahead(&s), 0.28));
    let mut s = on(&d, CAMEO, "no-mat");
    square_at(&mut s, 90.0, 100.0);
    assert_eq!(ahead(&s), 0.0);
}

// ---------------------------------------------------------------- the command

fn refused(s: &mut Session, params: Value) -> CommandError {
    s.execute("job.set_start_at_origin", params, Origin::User)
        .unwrap_err()
}

#[test]
fn the_command_sets_one_undo_step() {
    let d = dirs();
    let mut s = jinka(&d);
    square_at(&mut s, 90.0, 100.0);
    let r = set(&mut s, json!({ "on": true, "distance_mm": 40 }));
    assert_eq!(r["on"], true, "{r}");
    assert_eq!(r["distance_mm"], 40.0, "{r}");
    assert_eq!(r["default_mm"], 5.0, "{r}");
    assert_eq!(r["corner"], "bottom_right", "{r}");
    assert!(near(r["moved_by_mm"]["x"].as_f64().unwrap(), 85.0), "{r}");
    assert!(near(r["moved_by_mm"]["y"].as_f64().unwrap(), -94.72), "{r}");
    assert_eq!(
        r["true_distance_mm"],
        json!({ "along": 40.0, "across": 5.0 })
    );
    assert_eq!(r["why"], Value::Null, "{r}");
    // `document.state` says the same.
    let state = run(&mut s, "document.state", json!({}));
    assert_eq!(state["mat"]["roll"]["start_at_origin"], r);

    // Each value alone leaves the other as it is.
    let r = set(&mut s, json!({ "on": false }));
    assert_eq!((&r["on"], &r["distance_mm"]), (&json!(false), &json!(40.0)));
    assert_eq!(r["moved_by_mm"], Value::Null, "{r}");
    assert_eq!(r["true_distance_mm"], Value::Null, "{r}");
    assert_eq!(r["why"], Value::Null, "{r}");
    run(&mut s, "edit.undo", json!({}));
    assert!(s.doc().document.job.start_at_origin);
    let r = set(&mut s, json!({ "distance_mm": null }));
    assert_eq!((&r["on"], &r["distance_mm"]), (&json!(true), &Value::Null));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc().document.job.start_gap_mm, Some(40.0));
    // Both in one step, and no object moved.
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc().document.job.start_gap_mm, None);
    assert_eq!(s.doc().document.objects.len(), 1);

    assert_eq!(
        refused(&mut s, json!({})),
        CommandError::InvalidParams("give on, distance_mm or both".into())
    );
    for bad in [-0.1, 1000.1, 1e300] {
        // A refusal changes nothing, not even the other value.
        assert_eq!(
            refused(&mut s, json!({ "on": false, "distance_mm": bad })),
            CommandError::Refused("The distance from the edge is 0 to 1000 mm.".into())
        );
        assert!(s.doc().document.job.start_at_origin);
    }
    for good in [0, 1000] {
        set(&mut s, json!({ "distance_mm": good }));
    }
}

#[test]
fn an_agent_may_set_it() {
    let d = dirs();
    let mut s = jinka(&d);
    square_at(&mut s, 90.0, 100.0);
    let before = s.prefs.clone();
    for params in [
        json!({ "distance_mm": 0 }),
        json!({ "on": false }),
        json!({ "on": true, "distance_mm": 30 }),
        json!({ "distance_mm": null }),
    ] {
        s.execute("job.set_start_at_origin", params, Origin::Agent)
            .unwrap();
        // The person's setting is not an agent's to change.
        assert_eq!(s.prefs, before);
        assert!(!d.config.path().join("preferences.toml").exists());
    }
    for c in flatcraft_engine::registry::all() {
        let schema = serde_json::to_string(&c.params_schema()).unwrap();
        assert!(!schema.contains("roll_start_gap"), "{}", c.id());
    }
}

#[test]
fn a_mat_refuses_it() {
    let d = dirs();
    let mut s = session(&d);
    square_at(&mut s, 50.0, 50.0);
    for params in [json!({ "on": false }), json!({ "distance_mm": 3 })] {
        assert_eq!(
            refused(&mut s, params),
            CommandError::Refused(
                "The mat is not a roll. Pick the Roll first (job.set_media).".into()
            )
        );
    }
    let state = run(&mut s, "document.state", json!({}));
    assert_eq!(state["mat"]["roll"], Value::Null);
}

// ---------------------------------------------------------------- the bytes

/// What the bytes of a job cut or draw, read by the test itself: paths of
/// (feed, carriage) in units. Without the warm-up cut before them and the
/// end after them.
fn written(bytes: &[u8], swapped: bool, end: JobEnd) -> Vec<Vec<(i64, i64)>> {
    let mut paths = all_written(bytes, swapped, end);
    // The warm-up cut comes first and is at most 4 mm long here, 40 units per
    // mm and scaled by 1.5 at most. No design of these tests is that short.
    let long = |w: &[(i64, i64)]| ((w[0].0 - w[1].0) as f64).hypot((w[0].1 - w[1].1) as f64);
    let first: f64 = paths[0].windows(2).map(long).sum();
    if !bytes.starts_with(b"\x1b") && first < 250.0 {
        paths.remove(0);
    }
    paths
}

/// [`written`] with the warm-up cut. The job ends at `want`; a GPGL job
/// always ends with `H`.
fn all_written(bytes: &[u8], swapped: bool, want: JobEnd) -> Vec<Vec<(i64, i64)>> {
    let text = String::from_utf8_lossy(bytes).into_owned();
    let numbers = |p: &str| -> Option<Vec<(i64, i64)>> {
        let n: Vec<i64> = p
            .split(',')
            .map(|v| v.trim().parse().ok())
            .collect::<Option<_>>()?;
        (n.len() >= 2 && n.len().is_multiple_of(2))
            .then(|| n.chunks(2).map(|c| (c[0], c[1])).collect())
    };
    let gpgl = bytes.starts_with(b"\x1b");
    let mut paths: Vec<Vec<(i64, i64)>> = Vec::new();
    let mut down = false;
    let end = if gpgl { '\u{3}' } else { ';' };
    for c in text.split(end).map(str::trim) {
        // `PU` and `PD` move the pen, with points of their own or with
        // those of the next `PA`; `M` and `D` are the same in GPGL.
        let (pen, points) = if gpgl {
            match c.split_at_checked(1) {
                Some(("M", p)) => (Some(false), p),
                Some(("D", p)) => (Some(true), p),
                _ => continue,
            }
        } else {
            match c.split_at_checked(2) {
                Some(("PU", p)) => (Some(false), p),
                Some(("PD", p)) => (Some(true), p),
                Some(("PA", p)) => (None, p),
                _ => continue,
            }
        };
        down = pen.unwrap_or(down);
        let Some(points) = numbers(points) else {
            continue;
        };
        if down {
            paths.last_mut().expect("a way there first").extend(points);
        } else {
            paths.push(points);
        }
    }
    let end = if gpgl { None } else { paths.pop() };
    // GPGL writes the feed first, and so does HPGL with the axes swapped.
    if !gpgl && !swapped {
        for p in paths.iter_mut().flatten() {
            *p = (p.1, p.0);
        }
    }
    if let Some(end) = end {
        let end = match end[..] {
            [(a, b)] if swapped => (a, b),
            [(a, b)] => (b, a),
            _ => panic!("{end:?} {text}"),
        };
        let feed = match want {
            JobEnd::Origin => 0,
            JobEnd::BehindLastCut => paths.iter().flatten().map(|p| p.0).max().unwrap(),
        };
        assert_eq!(end, (feed, 0), "{text}");
    } else {
        assert!(bytes.ends_with(b"\x03H\x03"), "{text}");
    }
    paths
}

fn swapped(p: &PlotterProfile) -> bool {
    matches!(
        p.protocol,
        flatcraft_device::Protocol::Hpgl { swap_xy: true, .. }
    )
}

/// The box of what is written: feed from, to, carriage from, to.
fn extent(paths: &[Vec<(i64, i64)>]) -> [i64; 4] {
    let feed = paths.iter().flatten().map(|p| p.0);
    let carriage = paths.iter().flatten().map(|p| p.1);
    [
        feed.clone().min().unwrap(),
        feed.max().unwrap(),
        carriage.clone().min().unwrap(),
        carriage.max().unwrap(),
    ]
}

/// The job of step `step`, as `job.preview` builds it.
fn job_of(s: &Session, step: StepId) -> JobResult {
    let input = JobInput::of_step(s, step).unwrap();
    build_input(&input).unwrap_or_else(|e| panic!("{e}"))
}

fn paths_of(r: &JobResult) -> Vec<Vec<(i64, i64)>> {
    written(&r.job.bytes, swapped(&r.built_for), JobEnd::BehindLastCut)
}

/// [`paths_of`] of a job that goes back to the origin: another cut has to
/// fit it.
fn paths_back(r: &JobResult) -> Vec<Vec<(i64, i64)>> {
    written(&r.job.bytes, swapped(&r.built_for), JobEnd::Origin)
}

fn extent_of(s: &Session) -> [i64; 4] {
    extent(&paths_of(&job_of(s, StepId(1))))
}

fn close(got: [i64; 4], want: [i64; 4], slack: i64) -> bool {
    got.iter().zip(want).all(|(a, b)| (a - b).abs() <= slack)
}

/// The holder runs 0.23 or 0.25 mm ahead of the cut, 40 units per mm.
const SLACK: i64 = 20;

/// The document's own job frozen for a machine on its preset, or only the
/// objects `only` of it.
fn frozen(s: &Session, only: Option<&[u64]>) -> FrozenJob {
    try_frozen(s, None, only).unwrap_or_else(|e| panic!("{e}"))
}

fn try_frozen(
    s: &Session,
    planned: Option<flatcraft_engine::unlocked::Planned>,
    only: Option<&[u64]>,
) -> Result<FrozenJob, CommandError> {
    let preset = s.doc().document.job.plotter_id.clone();
    let knife = flatcraft_engine::commands::knife_for(&s.profiles, &preset);
    let machine = Machine {
        profile_id: preset,
        ..s.machines.list[0].clone()
    };
    let ids: Option<BTreeSet<ObjectId>> =
        only.map(|ids| ids.iter().map(|i| ObjectId(*i)).collect());
    freeze(
        s,
        s.doc().id(),
        &machine,
        planned,
        ids.as_ref().map(|i| (i, knife)),
    )
}

fn result(job: &FrozenJob, step: usize) -> &JobResult {
    job.steps[step].result.as_deref().expect("a built step")
}

fn step_with(s: &mut Session, tool: &str, objects: &[u64]) -> u64 {
    let id = run(s, "steps.add", json!({ "tool": tool }))["id"]
        .as_u64()
        .unwrap();
    run(s, "object.set_step", json!({ "ids": objects, "step": id }));
    id
}

/// The rolls whose blade FlatCraft steers.
const STEERED: [(&str, &str); 6] = [
    (JINKA, "roll"),
    ("jinka-xl-pro-721", "roll"),
    ("vevor-sk-720t", "roll"),
    ("skycut-makercraft", "roll"),
    ("uscutter-mh-mk2", "roll-28in"),
    ("file-output-hpgl", "roll"),
];

#[test]
fn the_bytes_start_at_the_origin() {
    for (preset, media) in STEERED {
        for calibrated in [false, true] {
            let d = dirs();
            let mut s = on(&d, preset, media);
            if calibrated {
                own_copy(&mut s, preset, |p| {
                    for m in &mut p.media {
                        m.calibrated = true;
                    }
                });
            }
            if preset == JINKA {
                width(&mut s, 200.0);
            }
            square_at(&mut s, 100.0, 500.0);
            let got = extent_of(&s);
            assert!(
                close(got, [200, 1000, 200, 1000], SLACK),
                "{preset}: {got:?}"
            );
            if preset == JINKA {
                set(&mut s, json!({ "distance_mm": 40 }));
                let got = extent_of(&s);
                assert!(close(got, [1600, 2400, 200, 1000], SLACK), "{got:?}");
            }
        }
    }
    let d = dirs();
    let mut s = on(&d, CAMEO, "no-mat");
    square_at(&mut s, 100.0, 500.0);
    // With the overcut of 0.5 mm along the first edge.
    let got = extent_of(&s);
    assert!(close(got, [100, 500, 100, 500], 1), "{got:?}");
}

/// Distance 0: the machine's own path starts at 0, never below.
#[test]
fn zero_starts_at_the_origin() {
    let least = |s: &Session, step: u32| {
        let r = job_of(s, StepId(step));
        let all = String::from_utf8_lossy(&r.job.bytes).into_owned();
        assert!(!all.contains('-'), "no number below 0: {all}");
        let [feed, _, carriage, _] = extent(&paths_of(&r));
        [feed, carriage]
    };
    for (preset, media) in STEERED {
        for calibrated in [false, true] {
            let d = dirs();
            let mut s = on(&d, preset, media);
            own_copy(&mut s, preset, |p| {
                for m in &mut p.media {
                    m.calibrated = calibrated;
                }
            });
            set(&mut s, json!({ "distance_mm": 0 }));
            let id = square_at(&mut s, 60.0, 100.0);
            for margin in [None, Some(1.0), Some(30.0)] {
                if let Some(mm) = margin {
                    weed_box(&mut s, mm);
                }
                let got = least(&s, 1);
                // The path of the box itself lies at 0.28 or 0.3 mm. Where
                // the feed bands cut it into open pieces, no corner of it
                // takes the holder nearer.
                let most = if margin == Some(30.0) { 12 } else { 4 };
                assert!(
                    got.iter().all(|v| (0..=most).contains(v)),
                    "{preset} {margin:?}: {got:?}"
                );
                let r = job_of(&s, StepId(1));
                assert_eq!(r.plan.dropped_weed_boxes, 0);
            }
            // A pen draws right at the edge.
            run(
                &mut s,
                "job.set_weeding",
                json!({ "box": false, "margin_mm": 5 }),
            );
            let pen = step_with(&mut s, "pen", &[id]);
            assert_eq!(least(&s, pen as u32), [0, 0], "{preset}");
        }
    }
    // A plotter that steers the blade itself, and one nobody steers.
    let d = dirs();
    let mut s = on(&d, CAMEO, "no-mat");
    square_at(&mut s, 60.0, 100.0);
    set(&mut s, json!({ "distance_mm": 0 }));
    assert_eq!(least(&s, 1), [0, 0]);
    weed_box(&mut s, 30.0);
    assert_eq!(least(&s, 1), [0, 0]);
    let mut s = on(&d, "file-output-hpgl", "roll");
    own_copy(&mut s, "file-output-hpgl", |p| {
        p.knife_compensation = KnifeCompensation::None;
    });
    square_at(&mut s, 60.0, 100.0);
    set(&mut s, json!({ "distance_mm": 0 }));
    assert_eq!(least(&s, 1), [0, 0]);

    // A large blade offset, and a material whose corners overshoot.
    for (preset, media) in STEERED {
        let d = dirs();
        let mut s = on(&d, preset, media);
        own_copy(&mut s, preset, |p| {
            p.blade_offset_mm = 2.0;
            p.knife_compensation = KnifeCompensation::Host {
                offset_mm: 2.0,
                pivot_threshold_deg: 0.0,
            };
        });
        rect_at(&mut s, 60.0, 100.0, 50.0, 50.0);
        set(&mut s, json!({ "distance_mm": 0 }));
        let got = least(&s, 1);
        assert!(got.iter().all(|v| (0..=4).contains(v)), "{preset}: {got:?}");
    }
    let mut s = jinka(&d);
    run(
        &mut s,
        "job.set_material",
        json!({ "id": "cardstock-light" }),
    );
    square_at(&mut s, 60.0, 100.0);
    set(&mut s, json!({ "distance_mm": 0 }));
    let got = least(&s, 1);
    assert!(got.iter().all(|v| (0..=4).contains(v)), "{got:?}");
}

#[test]
fn two_squares_keep_their_places() {
    let d = dirs();
    let mut s = jinka(&d);
    square_at(&mut s, 170.0, 20.0);
    square_at(&mut s, 10.0, 60.0);
    let corners = |s: &Session| {
        let paths = paths_of(&job_of(s, StepId(1)));
        let (near, far): (Vec<_>, Vec<_>) = paths
            .into_iter()
            .partition(|p| p.iter().all(|q| q.1 < 3000));
        (extent(&near), extent(&far))
    };
    let got = extent_of(&s);
    assert!(close(got, [200, 2600, 200, 7400], SLACK), "{got:?}");
    let (a, b) = corners(&s);
    set(&mut s, json!({ "on": false }));
    let (c, e) = corners(&s);
    for i in 0..4 {
        assert!(((a[i] - b[i]) - (c[i] - e[i])).abs() <= 1, "{a:?} {b:?}");
    }
}

/// The four rolls of `the_place_in_layout_makes_no_difference` and of the
/// random jobs.
const FOUR: [(&str, &str); 4] = [
    (JINKA, "roll"),
    ("vevor-sk-720t", "roll"),
    ("file-output-hpgl", "roll"),
    (CAMEO, "no-mat"),
];

#[test]
fn the_place_in_layout_makes_no_difference() {
    for (preset, media) in FOUR {
        let d = dirs();
        let mut s = on(&d, preset, media);
        width(&mut s, 200.0);
        let id = square_at(&mut s, 50.0, 100.0);
        let there = paths_of(&job_of(&s, StepId(1)));
        // On the roll, and beside, above and far below it.
        let xs = [5.0, 100.0, 0.0, -300.0, 2000.0];
        for (x, y) in xs
            .iter()
            .flat_map(|x| [5.0, 2900.0, -400.0, 9000.0].map(|y| (*x, y)))
        {
            moved(&mut s, id, x - 50.0, y - 100.0);
            let r = job_of(&s, StepId(1));
            let here = paths_of(&r);
            let same = here.len() == there.len()
                && here.iter().zip(&there).all(|(a, b)| {
                    a.len() == b.len()
                        && a.iter()
                            .zip(b)
                            .all(|(a, b)| (a.0 - b.0).abs() <= 1 && (a.1 - b.1).abs() <= 1)
                });
            assert!(same, "{preset} at {x}, {y}: {here:?} is not {there:?}");
            // A send cuts the same.
            assert_eq!(result(&frozen(&s, None), 0).job.bytes, r.job.bytes);
            moved(&mut s, id, 50.0 - x, 100.0 - y);
        }
    }
}

/// One step on the roll, one above it, one far beside it: all go to the
/// origin together.
#[test]
fn steps_that_lie_beside_the_roll_fit_each_other() {
    let d = dirs();
    let mut s = jinka(&d);
    let a = square_at(&mut s, -60.0, -300.0);
    let b = square_at(&mut s, 80.0, -280.0);
    let two = step_with(&mut s, "blade", &[b]);
    let [f0, f1, c0, c1] = extent(&paths_back(&job_of(&s, StepId(1))));
    let [g0, g1, e0, e1] = extent(&paths_of(&job_of(&s, StepId(two as u32))));
    // `b` is nearer to the origin both ways, 20 mm along and 140 across.
    assert!(close([g0, g1, e0, e1], [200, 1000, 200, 1000], SLACK));
    assert!(((f0 - g0) - 800).abs() <= 1 && ((f1 - g1) - 800).abs() <= 1);
    assert!(((c0 - e0) - 5600).abs() <= 1 && ((c1 - e1) - 5600).abs() <= 1);
    let whole = frozen(&s, None);
    assert_eq!(whole.steps.len(), 2);
    let one = frozen(&s, Some(&[a]));
    let got = extent(&paths_back(result(&one, 0)));
    assert!(close(got, [f0, f1, c0, c1], 1), "{got:?}");
}

/// Taken from 0.4.0 before Start at the origin was there. Since then only
/// the end of the Jinka job changed: it stops behind the last cut.
#[test]
fn off_cuts_as_before() {
    let jinka_before = "IN;PU502,3476;PD497,3483;PD494,3491;PD495,3500;PD498,3508;PD504,3514;PD511,3519;PD520,3520;PD600,3520;PU609,3600;PD1409,3600;PD1409,3602;PD1409,3603;PD1408,3605;PD1407,3606;PD1406,3607;PD1405,3608;PD1403,3609;PD1402,3609;PD1400,3609;PD1400,4409;PD1398,4409;PD1397,4409;PD1395,4408;PD1394,4407;PD1393,4406;PD1392,4405;PD1391,4403;PD1391,4402;PD1391,4400;PD591,4400;PD591,4398;PD591,4397;PD592,4395;PD593,4394;PD594,4393;PD595,4392;PD597,4391;PD598,4391;PD600,4391;PD600,3591;PD602,3591;PD603,3591;PD605,3592;PD606,3593;PD607,3594;PD608,3595;PD609,3597;PD609,3598;PD609,3600;PD629,3600;PU1409,0;PG;\r\n";
    let cameo_before = "\u{1b}\u{4}!5\u{3}FX10\u{3}FC18\u{3}FY1\u{3}FN0\u{3}TB50,0\u{3}\\0,0\u{3}Z60000,6096\u{3}L0\u{3}FE0,0\u{3}FF0,0,0\u{3}M10000,2000\u{3}D10400,2000,10400,2400,10000,2400,10000,2000,10010,2000\u{3}H\u{3}";
    let d = dirs();
    let mut s = jinka(&d);
    square_at(&mut s, 90.0, 100.0);
    set(&mut s, json!({ "on": false }));
    let bytes = |s: &Session| {
        let r = job_of(s, StepId(1));
        assert_eq!(result(&frozen(s, None), 0).job.bytes, r.job.bytes);
        String::from_utf8(r.job.bytes).unwrap()
    };
    assert_eq!(bytes(&s), jinka_before);
    let mut s = on(&d, CAMEO, "no-mat");
    square_at(&mut s, 100.0, 500.0);
    // The values of then.
    run(
        &mut s,
        "job.set_overrides",
        json!({ "speed": 5, "force": 10 }),
    );
    set(&mut s, json!({ "on": false }));
    assert_eq!(bytes(&s), cameo_before);
}

#[test]
fn a_skipped_object_moves_nothing() {
    let d = dirs();
    let mut s = jinka(&d);
    square_at(&mut s, 90.0, 100.0);
    let alone = job_of(&s, StepId(1)).job.bytes;
    let id = square_at(&mut s, 10.0, 300.0);
    run(
        &mut s,
        "object.set_cut",
        json!({ "ids": [id], "cut": false }),
    );
    assert_eq!(job_of(&s, StepId(1)).job.bytes, alone);
    run(
        &mut s,
        "object.set_visible",
        json!({ "ids": [id], "visible": false }),
    );
    assert_eq!(job_of(&s, StepId(1)).job.bytes, alone);
}

#[test]
fn every_part_gets_the_same_move() {
    for (preset, media) in [(JINKA, "roll"), (CAMEO, "no-mat")] {
        let d = dirs();
        let mut s = on(&d, preset, media);
        width(&mut s, 200.0);
        let a = square_at(&mut s, 20.0, 100.0);
        let b = rect_at(&mut s, 60.0, 300.0, 30.0, 10.0);
        let c = square_at(&mut s, 120.0, 200.0);
        step_with(&mut s, "blade", &[c]);
        let whole = frozen(&s, None);
        let by = result(&whole, 0).start.expect("it moves").by;
        assert_eq!(result(&whole, 1).start.unwrap().by, by);
        for (id, step) in [(a, 0), (b, 0), (c, 1)] {
            let part = frozen(&s, Some(&[id]));
            assert_eq!(part.steps.len(), 1);
            let r = result(&part, 0);
            assert_eq!(r.start.unwrap().by, by, "{preset} {id}");
            // The drawn line of the part is a line of the whole job, on
            // the same medium. Only where it begins may differ.
            let all = result(&whole, step);
            assert_eq!(r.media, all.media, "{preset} {id}");
            let line = |t: &flatcraft_path::Toolpath| {
                let b = Bounds::of_points(&t.points).unwrap();
                [b.x0, b.y0, b.x1, b.y1]
            };
            let cuts = |r: &JobResult| -> Vec<[f64; 4]> {
                let own = |t: &&flatcraft_path::Toolpath| {
                    t.kind == flatcraft_path::ToolpathKind::Cut && t.source.object == ObjectId(id)
                };
                r.plan.toolpaths.iter().filter(own).map(line).collect()
            };
            let (a, b) = (cuts(r), cuts(all));
            assert!(!a.is_empty() && a.len() == b.len(), "{a:?} {b:?}");
            assert!(
                a.iter()
                    .flatten()
                    .zip(b.iter().flatten())
                    .all(|(a, b)| near(*a, *b)),
                "{preset} {id}: {a:?} {b:?}"
            );
        }
    }
    // The runs of a force ladder.
    let d = dirs();
    let mut s = on(&d, CAMEO, "no-mat");
    square_at(&mut s, 20.0, 400.0);
    run(
        &mut s,
        "tools.test_patterns",
        json!({ "tests": ["peel", "force_ladder"], "width_mm": 200 }),
    );
    let job = frozen(&s, None);
    assert!(job.steps.iter().filter(|s| s.ladder.is_some()).count() > 1);
    let by = result(&job, 0).start.unwrap().by;
    for i in 0..job.steps.len() {
        assert_eq!(result(&job, i).start.unwrap().by, by, "run {i}");
    }
}

/// A test pattern is sent alone and cut, then the job: the job does not
/// come down on the finished test.
#[test]
fn a_test_cut_alone_keeps_its_place_free() {
    let d = dirs();
    let mut s = on(&d, "file-output-gpgl-cameo2", "no-mat");
    // The pattern lies nearest to the origin: the job alone would move onto
    // the finished test.
    let pattern = pattern_at(&mut s, 40.0, 40.0);
    square_at(&mut s, 200.0, 300.0);
    let sent = |s: &mut Session, params: Value| {
        let r = run(s, "job.send", params);
        let file = r["files"][0].as_str().expect("a file").to_string();
        extent(&written(
            &std::fs::read(file).unwrap(),
            false,
            JobEnd::Origin,
        ))
    };
    let before = placed(&s).unwrap().by;
    let test = sent(&mut s, json!({ "ids": [pattern] }));
    let o = s.doc().document.get(ObjectId(pattern)).unwrap();
    assert!(o.cut_alone, "it is out of the next job");
    assert_eq!(placed(&s).unwrap().by, before);
    let job = sent(&mut s, json!({}));
    let apart = test[0] > job[1] || job[0] > test[1] || test[2] > job[3] || job[2] > test[3];
    assert!(apart, "{test:?} {job:?}");
}

#[test]
fn mirror_then_move() {
    for mirror in ["layout", "each_group"] {
        for (preset, media, unit) in [(JINKA, "roll", 40), (CAMEO, "no-mat", 20)] {
            let d = dirs();
            let mut s = on(&d, preset, media);
            width(&mut s, 200.0);
            // A triangle without its bottom right corner.
            import_svg(
                &mut s,
                "corner",
                r#"<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="100mm" viewBox="0 0 100 100"><path d="M20 30H50L20 70Z"/></svg>"#,
            );
            let missing = |s: &Session| {
                let paths = paths_of(&job_of(s, StepId(1)));
                let [f0, f1, c0, c1] = extent(&paths);
                assert!((f0 - 5 * unit).abs() <= SLACK, "{f0}");
                assert!((c0 - 5 * unit).abs() <= SLACK, "{c0}");
                let there = |f: i64, c: i64| {
                    paths
                        .iter()
                        .flatten()
                        .any(|p| (p.0 - f).abs() + (p.1 - c).abs() <= 2 * SLACK)
                };
                let corners = [(f0, c0), (f0, c1), (f1, c0), (f1, c1)];
                let gone: Vec<usize> = (0..4)
                    .filter(|i| !there(corners[*i].0, corners[*i].1))
                    .collect();
                assert_eq!(gone.len(), 1, "{paths:?}");
                gone[0]
            };
            let plain = missing(&s);
            run(&mut s, "job.set_mirror", json!({ "mirror": mirror }));
            // Left and right change places: along the carriage.
            assert_eq!(missing(&s), plain ^ 1, "{preset} {mirror}");
            // As far as the send of it.
            let r = job_of(&s, StepId(1));
            assert_eq!(result(&frozen(&s, None), 0).job.bytes, r.job.bytes);
        }
    }
}

#[test]
fn preview_simulator_and_send_cut_the_same() {
    use flatcraft_engine::simulate::{SimGrid, compute, snapshot_step};
    for (preset, media) in FOUR {
        let d = dirs();
        let mut s = on(&d, preset, media);
        width(&mut s, 250.0);
        square_at(&mut s, 20.0, 100.0);
        let star = run(
            &mut s,
            "object.add_basic_shape",
            json!({ "kind": "star", "settings": { "width_mm": 50, "height_mm": 30 },
                    "center_mm": [120, 160] }),
        )["id"]
            .as_u64()
            .unwrap();
        for steps in 1..=2 {
            if steps == 2 {
                step_with(&mut s, "blade", &[star]);
            }
            run(&mut s, "job.set_mirror", json!({ "mirror": "layout" }));
            let job = frozen(&s, None);
            assert_eq!(job.steps.len(), steps);
            for (i, step) in job.steps.iter().enumerate() {
                let id = step.step.id;
                let shown = JobInput::of_step(&s, id).unwrap();
                let played = snapshot_step(&s, None, SimGrid::Device, Some(id)).unwrap();
                assert!(shown.start.is_some());
                if steps == 1 && shown.steers_a_blade() {
                    assert!(played.input == shown, "{preset}");
                }
                assert_eq!(played.input.start, shown.start);
                assert!(played.input.objects == shown.objects, "{preset}");
                let preview = build_input(&shown).unwrap();
                let run = compute(played).unwrap();
                assert_eq!(preview.job.bytes, result(&job, i).job.bytes, "{preset}");
                assert_eq!(run.job.job.bytes, result(&job, i).job.bytes, "{preset}");
                assert_eq!(run.job.start, result(&job, i).start);
            }
        }
    }
}

/// A plan of the design where Layout has it is not the plan of the job.
#[test]
fn an_unmoved_plan_is_never_sent() {
    let d = dirs();
    let mut s = jinka(&d);
    square_at(&mut s, 90.0, 100.0);
    let layout = JobInput::of(&s).unwrap();
    let there = Arc::new(build_input(&layout).unwrap());
    let job = try_frozen(&s, Some((layout, Arc::clone(&there))), None).unwrap();
    assert_ne!(result(&job, 0).job.bytes, there.job.bytes);
    assert!(result(&job, 0).start.is_some());
    // The plan of the job as it is cut is sent as it is.
    let input = JobInput::of_step(&s, StepId(1)).unwrap();
    let here = Arc::new(build_input(&input).unwrap());
    let job = try_frozen(&s, Some((input, Arc::clone(&here))), None).unwrap();
    assert!(Arc::ptr_eq(job.steps[0].result.as_ref().unwrap(), &here));
}

/// The window's Send: it plans again only what is not the job.
#[test]
fn the_windows_send_takes_the_moved_plan() {
    let d = dirs();
    let mut s = on(&d, "file-output-gpgl-cameo2", "no-mat");
    square_at(&mut s, 90.0, 400.0);
    let doc = s.doc().id();
    let layout = JobInput::of(&s).unwrap();
    let there = Arc::new(build_input(&layout).unwrap());
    let input = JobInput::of_step(&s, StepId(1)).unwrap();
    let here = Arc::new(build_input(&input).unwrap());
    let runner = Arc::clone(&s.jobs);
    let s = std::sync::Mutex::new(s);
    for (planned, taken) in [
        ((layout, Arc::clone(&there)), false),
        ((input, Arc::clone(&here)), true),
    ] {
        let id = flatcraft_engine::unlocked::queue_window_send(
            &s,
            doc,
            "file-output-gpgl-cameo2",
            None,
            Some(planned),
        )
        .unwrap();
        runner.wait_finished(id).unwrap();
        let job = runner.frozen(id).unwrap();
        assert_eq!(result(&job, 0).job.bytes, here.job.bytes);
        let same = Arc::ptr_eq(job.steps[0].result.as_ref().unwrap(), &here);
        assert_eq!(same, taken);
    }
}

#[test]
fn nothing_moves_when_it_must_not() {
    let both = |make: &dyn Fn(&Dirs) -> Session| {
        [true, false].map(|on| {
            let d = dirs();
            let mut s = make(&d);
            s.doc_mut().document.job.start_at_origin = on;
            let job = try_frozen(&s, None, None).map_err(|e| e.to_string());
            job.map(|j| {
                assert!(!j.moved);
                j.steps
                    .iter()
                    .map(|st| match &st.payload {
                        Payload::Commands(c) => c.bytes.clone(),
                        Payload::Export(b) => b.clone(),
                        Payload::Simulate(r) => r.job.bytes.clone(),
                    })
                    .collect::<Vec<_>>()
            })
        })
    };
    for (preset, media) in [
        (CAMEO, "mat-12x12"),
        ("cricut-design-space-svg", "mat-12x12"),
        ("silhouette-studio-basic-dxf", "mat-12x12"),
    ] {
        let [a, b] = both(&|d| {
            let mut s = on(d, preset, media);
            square_at(&mut s, 50.0, 60.0);
            s
        });
        assert!(a.is_ok(), "{preset}: {a:?}");
        assert_eq!(a, b, "{preset}");
        // Outside is outside there.
        let [a, b] = both(&|d| {
            let mut s = on(d, preset, media);
            square_at(&mut s, -50.0, 60.0);
            s
        });
        assert_eq!(a, b, "{preset}");
    }
    // With the switch off, a roll refuses what lies outside, as before.
    let d = dirs();
    let mut s = jinka(&d);
    square_at(&mut s, -5.0, 100.0);
    set(&mut s, json!({ "on": false }));
    let e = try_frozen(&s, None, None).unwrap_err().to_string();
    assert!(e.contains("outside the cutting area"), "{e}");
}

/// Too large: refused in the same words by the preview, the simulator and
/// the send.
#[test]
fn a_job_that_is_too_large_is_refused_by_size() {
    let d = dirs();
    let mut s = jinka(&d);
    rect_at(&mut s, 20.0, 100.0, 250.0, 20.0);
    let part = square_at(&mut s, 20.0, 200.0);
    let text = too_large(&s).text();
    let refusal = CommandError::Refused(text.clone());
    assert_eq!(try_frozen(&s, None, None).unwrap_err(), refusal);
    // A part that fits goes on its own.
    assert!(try_frozen(&s, None, Some(&[part])).unwrap().on_its_own);
    let r = run(&mut s, "job.preview", json!({}));
    assert_eq!(r["ready"], false, "{r}");
    assert_eq!(r["reason"], text, "{r}");
    assert_eq!(r["start_at_origin"]["why"], text, "{r}");
    let e = s
        .execute("job.simulate", json!({}), Origin::User)
        .unwrap_err();
    assert_eq!(e, refusal);
    width(&mut s, 300.0);
    assert_eq!(run(&mut s, "job.preview", json!({}))["ready"], true);
}

/// The most a device takes: a scale above 1 stretches the job past the
/// roll it is on.
#[test]
fn a_scale_fits_the_job_on_the_medium() {
    for (preset, media) in FOUR {
        for (scale, long) in [(1.02, 2400.0), (0.98, 2400.0), (1.5, 900.0)] {
            for gap in [0.0, 5.0] {
                let d = dirs();
                let mut s = on(&d, preset, media);
                own_copy(&mut s, preset, |p| {
                    p.scale_x = scale;
                    p.scale_y = scale;
                });
                width(&mut s, 150.0);
                rect_at(&mut s, 20.0, 900.0, 60.0, long);
                set(&mut s, json!({ "distance_mm": gap }));
                let r = job_of(&s, StepId(1));
                let [feed, to, carriage, _] = extent(&paths_of(&r));
                let unit = r.built_for.units_per_mm;
                let at = (gap * scale * unit) as i64;
                assert!((feed - at).abs() <= 2 * SLACK, "{preset} {scale}: {feed}");
                assert!((carriage - at).abs() <= 2 * SLACK, "{preset} {scale}");
                let far = ((gap + long) * scale * unit) as i64;
                assert!((to - far).abs() <= 2 * SLACK, "{preset} {scale}: {to}");
            }
        }
    }
}

/// At distance 0 nothing may stick out of the box a job was measured with:
/// the outline of a wide stroke with a sharp turn, and a bridge over a
/// notch in the edge.
#[test]
fn what_sticks_out_of_the_box_still_starts_at_the_origin() {
    // Turned, each edge gets its turn.
    let turned = |points: &[[f64; 2]], deg: f64| -> Vec<[f64; 2]> {
        let (s, c) = deg.to_radians().sin_cos();
        let one = |p: &[f64; 2]| {
            let (x, y) = (p[0] - 50.0, p[1] - 50.0);
            [50.0 + x * c - y * s, 50.0 + x * s + y * c]
        };
        points.iter().map(one).collect()
    };
    let path = |points: &[[f64; 2]], paint: &str| {
        let d: Vec<String> = points
            .iter()
            .map(|p| format!("{:.6} {:.6}", p[0], p[1]))
            .collect();
        format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="100mm" viewBox="0 0 100 100"><path {paint} d="M{}"/></svg>"#,
            d.join("L")
        )
    };
    let stroke = r#"fill="none" stroke="black" stroke-width="1.4085""#;
    let zigzag = [[30.0, 70.0], [62.0, 32.0], [40.0, 66.0], [52.0, 40.0]];
    let notched = [
        [20.0, 20.0],
        [40.0, 20.0],
        [40.0, 35.0],
        [60.0, 35.0],
        [60.0, 20.0],
        [80.0, 20.0],
        [80.0, 80.0],
        [20.0, 80.0],
        [20.0, 20.0],
    ];
    for (preset, media) in [
        (CAMEO, "no-mat"),
        (JINKA, "roll"),
        ("skycut-makercraft", "roll"),
    ] {
        for turn in (0..360).step_by(30).map(f64::from) {
            for bridged in [false, true] {
                let d = dirs();
                let mut s = on(&d, preset, media);
                let svg = if bridged {
                    path(&turned(&notched, turn), "")
                } else {
                    path(&turned(&zigzag, turn), stroke)
                };
                let id = import_svg(&mut s, "o", &svg);
                run(
                    &mut s,
                    "object.set_cut_options",
                    json!({ "ids": [id], "mode": "merged_outline", "strokes": "outline" }),
                );
                let mut out = 0.0;
                if bridged {
                    // Across the notch, 3 of its 8 mm above the edge.
                    let b = cut_box(&s, id);
                    let at = turned(&notched, turn);
                    let x = at.iter().map(|p| p[0]).fold(f64::MAX, f64::min);
                    let y = at.iter().map(|p| p[1]).fold(f64::MAX, f64::min);
                    let line: Vec<[f64; 2]> = turned(&[[35.0, 21.0], [65.0, 21.0]], turn)
                        .iter()
                        .map(|p| [p[0] - x + b.x0, p[1] - y + b.y0])
                        .collect();
                    run(
                        &mut s,
                        "object.add_bridge",
                        json!({ "points_mm": line, "width_mm": 8.0 }),
                    );
                    let cut = JobInput::of(&s).unwrap().cut_geometry();
                    let pieces = cut.pieces(ObjectId(id)).iter();
                    let real = pieces
                        .map(|p| p.path.bounding_box())
                        .reduce(|a, b| a.union(b))
                        .unwrap();
                    out = (b.x0 - real.x0)
                        .max(b.y0 - real.y0)
                        .max(real.x1 - b.x1)
                        .max(real.y1 - b.y1);
                    if turn % 90.0 == 0.0 {
                        assert!((out - 3.0).abs() < 0.01, "{turn}: {out}");
                    }
                }
                set(&mut s, json!({ "distance_mm": 0 }));
                let r = build_input(&JobInput::of_step(&s, StepId(1)).unwrap())
                    .unwrap_or_else(|e| panic!("{preset} {turn} {bridged}: {e}"));
                let unit = r.built_for.units_per_mm;
                let [feed, _, carriage, _] = extent(&paths_of(&r));
                assert!(feed >= 0 && carriage >= 0);
                // No further from the edge than what sticks out, but for a
                // slanted bridge, where half its width is the rule.
                let most = if bridged { out.max(8.0) } else { 1.0 };
                assert!(
                    feed as f64 <= most * unit && carriage as f64 <= most * unit,
                    "{preset} {turn} {bridged}: {feed} {carriage}"
                );
            }
        }
    }
}

#[test]
fn a_new_default_moves_the_next_plan() {
    for own in [None, Some(8.0)] {
        let d = dirs();
        let mut s = jinka(&d);
        square_at(&mut s, 90.0, 100.0);
        if let Some(mm) = own {
            set(&mut s, json!({ "distance_mm": mm }));
        }
        for gap in [5.0, 20.0] {
            s.prefs.roll_start_gap_mm = gap;
            let along = own.unwrap_or(gap);
            let across = along.min(gap);
            let r = run(&mut s, "job.simulate", json!({}));
            let at = &r["start_at_origin"]["true_distance_mm"];
            assert_eq!(at["along"], along, "{r}");
            assert_eq!(at["across"], across, "{r}");
            // The run kept is of this distance, not of the one before.
            let start = |r: &JobResult| {
                let m = r.start.unwrap();
                (m.along_mm, m.across_mm)
            };
            assert_eq!(start(&s.last_sim().unwrap().job), (along, across));
            assert_eq!(start(&job_of(&s, StepId(1))), (along, across));
            let sent = frozen(&s, None);
            assert_eq!(start(result(&sent, 0)), (along, across));
            let [f, _, c, _] = extent(&paths_of(result(&sent, 0)));
            assert!((f - (along * 40.0) as i64).abs() <= SLACK, "{f}");
            assert!((c - (across * 40.0) as i64).abs() <= SLACK, "{c}");
        }
        // Another distance: the stored run is not this job's any more.
        s.prefs.roll_start_gap_mm = 30.0;
        assert!(s.last_sim().is_none());
    }
}

#[test]
fn the_warm_up_cut_finds_room() {
    use flatcraft_path::{Alignment, ToolpathKind};
    for gap in [5.0, 0.0] {
        for (preset, media) in STEERED {
            let d = dirs();
            let mut s = on(&d, preset, media);
            // At 0 the free spot is on the far side of the design, and it
            // is looked for only near the first corner.
            let side = if gap == 0.0 { 12.0 } else { 20.0 };
            rect_at(&mut s, 60.0, 100.0, side, side);
            set(&mut s, json!({ "distance_mm": gap }));
            let r = job_of(&s, StepId(1));
            assert_eq!(r.plan.alignment, Alignment::Cut, "{preset} {gap}");
            let area = r.start.unwrap().area;
            let first = &r.plan.toolpaths[0];
            assert_eq!(first.kind, ToolpathKind::Alignment);
            assert!(first.points.iter().all(|p| area.contains(*p)), "{preset}");
        }
    }
    // Too far to the other side of a larger one: it is cut all the same.
    let d = dirs();
    let mut s = jinka(&d);
    square_at(&mut s, 60.0, 100.0);
    set(&mut s, json!({ "distance_mm": 0 }));
    let r = job_of(&s, StepId(1));
    assert_eq!(r.plan.alignment, Alignment::NoRoom);
    assert!(
        r.warnings
            .iter()
            .any(|w| w == flatcraft_engine::job::NO_ROOM_TO_ALIGN)
    );
}

/// The row of an offset series lies beside the design where a cut puts it,
/// on the canvas and in the bytes, wherever Layout has the design.
#[test]
fn a_series_lies_beside_the_moved_design() {
    use flatcraft_engine::calibrate::{build, offset_series, prepare};
    for (preset, media) in STEERED {
        for (roll, at) in [
            (200.0, [30.0, 200.0]),
            (190.0, [900.0, -300.0]),
            (150.0, [5.0, 5.0]),
        ] {
            let d = dirs();
            let mut s = on(&d, preset, media);
            width(&mut s, roll);
            rect_at(&mut s, at[0], at[1], 110.0, 40.0);
            let input = prepare(&s, &[0.2, 0.3, 0.4], false, Origin::User).unwrap();
            let row = build(&input).unwrap_or_else(|e| panic!("{preset} {roll}: {e}"));
            let start = row.job.start.expect("it starts at the origin");
            let design = Rect::from_origin_size((at[0], at[1]), (110.0, 40.0)) + start.by;
            for t in &row.tiles {
                let b = t.bounds_mm;
                let clear =
                    b.x1 < design.x0 || b.x0 > design.x1 || b.y1 < design.y0 || b.y0 > design.y1;
                assert!(clear, "{preset} {roll}: {b:?} {design:?}");
            }
            // The job cut after the row does not touch it.
            let r = offset_series(&s, &[0.2, 0.3, 0.4]).unwrap();
            assert_eq!(r.job.bytes, row.job.job.bytes);
            let (a, b) = (extent(&paths_back(&r)), extent_of(&s));
            let apart = a[0] > b[1] || b[0] > a[1] || a[2] > b[3] || b[2] > a[3];
            assert!(apart, "{preset} {roll}: {a:?} {b:?}");
            // Near the origin, not at the other end of the roll.
            assert!(a[0] < 100 * 40, "{preset} {roll}: {a:?}");
        }
    }
}

/// The simulator's what-if for a plotter that steers the blade itself: the
/// holder runs ahead of a cut right at the edge.
#[test]
fn a_cut_at_the_edge_compares_with_flatcrafts_correction() {
    use flatcraft_engine::simulate::{SimGrid, compute, snapshot, with_host_compensation};
    let d = dirs();
    let mut s = on(&d, CAMEO, "no-mat");
    square_at(&mut s, 60.0, 100.0);
    set(&mut s, json!({ "distance_mm": 0 }));
    let input = snapshot(&s, None, SimGrid::Device).unwrap();
    let run = compute(with_host_compensation(input)).unwrap();
    assert!(run.result.is_some());
}

/// A design beside the roll is as good for picking what stays.
#[test]
fn keep_at_takes_a_point_in_a_design_beside_the_roll() {
    let d = dirs();
    let mut s = jinka(&d);
    let id = square_at(&mut s, -300.0, -100.0);
    let r = run(
        &mut s,
        "object.keep_at",
        json!({ "ids": [id], "points": [{ "x_mm": -290.0, "y_mm": -90.0 }] }),
    );
    assert_eq!(r["regions"], json!(["shape"]), "{r}");
}

/// The picture of a job and of its plan is the roll it is cut on.
#[test]
fn the_pictures_show_the_moved_roll() {
    use flatcraft_engine::preview::{PreviewKind, render_png};
    let size = |png: &[u8]| {
        let be = |at: usize| u32::from_be_bytes(png[at..at + 4].try_into().unwrap());
        f64::from(be(16)) / f64::from(be(20))
    };
    for (preset, media) in [(JINKA, "roll"), (CAMEO, "no-mat")] {
        let d = dirs();
        let mut s = on(&d, preset, media);
        width(&mut s, 200.0);
        let id = square_at(&mut s, 90.0, 100.0);
        for (dx, dy) in [(0.0, 0.0), (-700.0, 1200.0)] {
            moved(&mut s, id, dx, dy);
            let m = placed(&s).unwrap();
            let want = 200.0 / m.length_mm;
            let near = |png: &[u8]| (size(png) / want - 1.0).abs() < 0.02;
            let job = frozen(&s, None);
            assert!(near(&job.thumbnail), "{preset}: {}", size(&job.thumbnail));
            for kind in [PreviewKind::Path, PreviewKind::Simulation] {
                let png = render_png(&s, kind, 1000).unwrap();
                assert!(near(&png), "{preset} {kind:?}: {}", size(&png));
            }
        }
        // The lines of the design are on the picture, wherever Layout has
        // it: the same picture as from its first place.
        let far = frozen(&s, None).thumbnail;
        moved(&mut s, id, 700.0, -1200.0);
        assert_eq!(far, frozen(&s, None).thumbnail, "{preset}");
    }
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: 64,
        failure_persistence: None,
        ..ProptestConfig::default()
    })]

    /// Whatever is cut with the switch off is cut with it on, on the roll
    /// and with its weed boxes.
    #[test]
    fn the_move_never_refuses_a_job(
        roll in 0usize..5,
        squares in prop::collection::vec((0.0..1.0f64, 0.0..1.0f64, 5.0..60.0f64), 1..=4),
        margin in prop::option::of(1.0..50.0f64),
        own in prop_oneof![Just(None), Just(Some(0.0)), (0.0..1000.0f64).prop_map(Some)],
        default in 0.0..100.0f64,
        long in prop::bool::ANY,
    ) {
        let d = dirs();
        let mut s = if let Some((preset, media)) = FOUR.get(roll) {
            on(&d, preset, media)
        } else {
            let mut s = on(&d, JINKA, "roll");
            own_copy(&mut s, JINKA, |p| {
                p.media[0].calibrated = true;
                p.blade_offset_mm = 2.0;
                p.knife_compensation = KnifeCompensation::Host {
                    offset_mm: 2.0,
                    pivot_threshold_deg: 0.0,
                };
            });
            s
        };
        width(&mut s, 200.0);
        let plotter = s.profiles.plotter(&s.doc().document.job.plotter_id).unwrap();
        let media = s.doc().document.job.media_id.clone();
        let area = plotter.cutting_area_for(&media, Some(200.0)).unwrap();
        let depth = if long { area.height() } else { 300.0 };
        for (x, y, side) in squares {
            let at = |t: f64, room: f64| t * (room - side);
            rect_at(
                &mut s,
                area.x0 + at(x, area.width()),
                area.y0 + at(y, depth),
                side,
                side,
            );
        }
        if let Some(mm) = margin {
            weed_box(&mut s, mm);
        }
        s.prefs.roll_start_gap_mm = default;
        set(&mut s, json!({ "on": false, "distance_mm": own }));
        let build = |s: &Session| build_input(&JobInput::of_step(s, StepId(1)).unwrap());
        let off = build(&s);
        set(&mut s, json!({ "on": true }));
        let on = build(&s);
        if let Ok(off) = off {
            let on = match on {
                Ok(on) => on,
                Err(e) => return Err(TestCaseError::fail(e.to_string())),
            };
            prop_assert!(on.plan.dropped_weed_boxes <= off.plan.dropped_weed_boxes);
            let paths = paths_of(&on);
            let [f0, f1, c0, c1] = extent(&paths);
            let unit = plotter.units_per_mm;
            prop_assert!(f0 >= 0 && c0 >= 0);
            prop_assert!(c1 as f64 <= 200.0 * unit);
            prop_assert!(f1 as f64 <= (area.y0 + area.y1) * unit);
        }
    }
}

/// Numbers of a random design, the same on every run.
struct Dice(u64);

impl Dice {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn mm(&mut self, from: f64, to: f64) -> f64 {
        from + (to - from) * ((self.next() >> 11) as f64 / (1u64 << 53) as f64)
    }

    fn one<T: Copy>(&mut self, of: &[T]) -> T {
        of[(self.next() >> 20) as usize % of.len()]
    }
}

/// Shapes over each other with mixed keep and cut modes, and a bridge
/// across them.
fn overlapping(s: &mut Session, seed: u64) {
    let mut r = Dice(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
    for _ in 0..r.one(&[2, 3, 4]) {
        let (w, h) = (r.mm(8.0, 40.0), r.mm(8.0, 40.0));
        let kind = r.one(&["rectangle", "ellipse", "star", "heart"]);
        let at = [r.mm(60.0, 100.0), r.mm(100.0, 150.0)];
        let id = run(
            s,
            "object.add_basic_shape",
            json!({ "kind": kind, "settings": { "width_mm": w, "height_mm": h }, "center_mm": at }),
        )["id"]
            .as_u64()
            .unwrap();
        let turn = r.mm(0.0, 360.0);
        run(s, "object.rotate", json!({ "ids": [id], "degrees": turn }));
        let keep = r.one(&["pieces", "stencil", "stencil", "both"]);
        run(s, "object.set_keep", json!({ "ids": [id], "keep": keep }));
        let mode = r.one(&[
            "all_lines",
            "object_outlines",
            "merged_outline",
            "visible_outline",
        ]);
        run(
            s,
            "object.set_cut_options",
            json!({ "ids": [id], "mode": mode }),
        );
    }
    let (a, b) = (
        [r.mm(40.0, 80.0), r.mm(80.0, 170.0)],
        [r.mm(80.0, 120.0), r.mm(80.0, 170.0)],
    );
    let width = r.mm(1.0, 8.0);
    run(
        s,
        "object.add_bridge",
        json!({ "points_mm": [a, b], "width_mm": width }),
    );
}

/// The cut is worked out where Layout has the design and moved as a whole:
/// no weld, no covering and no bridge comes out in another way at the
/// origin.
#[test]
fn a_moved_job_cuts_what_layout_shows() {
    let mut bridged = 0;
    for seed in 1..=250 {
        let d = dirs();
        let mut s = on(&d, JINKA, "roll");
        overlapping(&mut s, seed);
        let layout = JobInput::of(&s).unwrap().cut_geometry();
        let input = JobInput::of_step(&s, StepId(1)).unwrap();
        let by = input.start.expect("it starts at the origin").by;
        // As the window's worker and a send build it, and with nothing to
        // start from.
        for input in [input.clone(), input.with_seed(None)] {
            let cut = input.cut_geometry();
            assert_eq!(cut.merged_into, layout.merged_into, "{seed}");
            assert_eq!(cut.covered, layout.covered, "{seed}");
            for (id, pieces) in &layout.per_object {
                let there = cut.pieces(*id);
                assert_eq!(pieces.len(), there.len(), "design {seed}, {id:?}");
                for (a, b) in pieces.iter().zip(there) {
                    let points = a.path.elements().iter().zip(b.path.elements());
                    assert_eq!(a.path.elements().len(), b.path.elements().len());
                    for (a, b) in points {
                        if let (Some(a), Some(b)) = (a.end_point(), b.end_point()) {
                            assert!((a + by).distance(b) < 1e-9, "design {seed}, {id:?}");
                        }
                    }
                }
            }
            for (id, rings) in &layout.regions {
                assert_eq!(rings.len(), cut.regions[id].len(), "design {seed}");
            }
        }
        let layer = layout.bridges.as_ref().unwrap();
        bridged += usize::from(
            layer
                .per_bridge
                .values()
                .any(|b| b.spans.iter().any(|s| s.used)),
        );
    }
    assert!(bridged > 30, "only {bridged} bridges hold something");
}

/// What a bridge holds follows from the design, not from where it lies: a
/// line of no width between two shapes that share an edge is no waste. Each
/// of these designs came out in another way at one of the places.
#[test]
fn a_bridge_holds_the_same_wherever_the_design_lies() {
    for seed in [106, 287, 682, 974, 1153, 1198, 1436, 1561, 1836] {
        let d = dirs();
        let mut s = on(&d, JINKA, "roll");
        overlapping(&mut s, seed);
        let input = JobInput::of(&s).unwrap();
        let here = input.cut_geometry();
        for by in [
            Vec2::new(-25.17, -210.46),
            Vec2::new(311.3, 77.77),
            Vec2::new(-63.021, 1290.5),
            Vec2::new(-411.77, -90.013),
        ] {
            // As if it was dragged there.
            let mut there = input.clone().with_seed(None);
            for o in &mut there.objects {
                o.transform.center_mm += by;
            }
            let there = there.cut_geometry();
            assert_eq!(here.merged_into, there.merged_into, "{seed} {by:?}");
            for (id, pieces) in &here.per_object {
                let long = |p: &[flatcraft_engine::cutgeom::CutPiece]| -> f64 {
                    p.iter().map(|p| p.path.perimeter(1e-6)).sum()
                };
                let (a, b) = (long(pieces), long(there.pieces(*id)));
                assert_eq!(pieces.len(), there.pieces(*id).len(), "{seed} {by:?}");
                assert!((a - b).abs() < 0.01, "{seed} {by:?}: {a} {b}");
            }
        }
    }
}

/// A pen as the only step is played as it is drawn: without the bridges,
/// the outlines and the weed box of a cut.
#[test]
fn the_simulator_draws_a_lone_pen_step_as_a_send_does() {
    use flatcraft_engine::simulate::{SimGrid, compute, snapshot};
    for (preset, media) in [(JINKA, "roll"), (CAMEO, "mat-12x12")] {
        let d = dirs();
        let mut s = on(&d, preset, media);
        let id = import_svg(
            &mut s,
            "ring",
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="100mm" viewBox="0 0 100 100"><path fill-rule="evenodd" stroke="black" stroke-width="4" d="M20 20H80V80H20Z M40 40V60H60V40Z"/></svg>"#,
        );
        run(
            &mut s,
            "object.set_cut_options",
            json!({ "ids": [id], "mode": "object_outlines", "strokes": "outline" }),
        );
        run(
            &mut s,
            "object.set_keep",
            json!({ "ids": [id], "keep": "stencil" }),
        );
        let b = cut_box(&s, id);
        let y = b.center().y;
        run(
            &mut s,
            "object.add_bridge",
            json!({ "points_mm": [[b.x0 - 5.0, y], [b.x1 + 5.0, y]], "width_mm": 3.0 }),
        );
        weed_box(&mut s, 8.0);
        s.doc_mut().document.job.steps[0].tool = Tool::Pen;
        let played = snapshot(&s, None, SimGrid::Device).unwrap();
        let shown = JobInput::of_step(&s, StepId(1)).unwrap();
        assert!(played.input.objects == shown.objects, "{preset}");
        let sent = frozen(&s, None);
        let run = compute(played).unwrap();
        assert_eq!(run.job.job.bytes, result(&sent, 0).job.bytes, "{preset}");
        assert_eq!(
            build_input(&shown).unwrap().job.bytes,
            result(&sent, 0).job.bytes
        );
    }
}

/// The distance of the first cut to the two start edges, in mm, as the
/// plans of all steps have it.
fn measured(s: &Session) -> (f64, f64) {
    let mut all: Option<Bounds> = None;
    let mut start = None;
    for step in s.doc().document.job.steps.clone() {
        let r = job_of(s, step.id);
        start = r.start;
        let b = Bounds::of_plan(&r.plan).unwrap();
        all = Some(all.map_or(b, |a| Bounds::union(a, b)));
    }
    let (b, start) = (all.unwrap(), start.unwrap());
    let plotter = s.profiles.plotter(&s.doc().document.job.plotter_id);
    let axis = plotter.unwrap().axis;
    let along = if axis.mirror_y {
        start.length_mm - b.y1
    } else {
        b.y0
    };
    // A mirrored roll here is 200 mm wide.
    let across = if axis.mirror_x { 200.0 - b.x1 } else { b.x0 };
    assert!((start.along_mm - along).abs() < 0.01, "{start:?} {along}");
    assert!(
        (start.across_mm - across).abs() < 0.01,
        "{start:?} {across}"
    );
    (along, across)
}

/// The distance is that of the first cut. A weed box counts where it is
/// cut, round the objects of its own step.
#[test]
fn only_a_weed_box_that_is_cut_counts_for_the_distance() {
    let near = |(a, b): (f64, f64), want: f64| (a - want).abs() < 0.01 && (b - want).abs() < 0.01;
    for (preset, media) in [(JINKA, "roll"), (CAMEO, "no-mat")] {
        for gap in [5.0, 0.0] {
            let start = |s: &mut Session| set(s, json!({ "distance_mm": gap }));
            let steered = |pen: bool| {
                let least = if preset == JINKA && !pen { 0.28 } else { 0.0 };
                f64::max(gap, least)
            };
            // An old box on a step that is a pen now.
            let d = dirs();
            let mut s = on(&d, preset, media);
            width(&mut s, 200.0);
            square_at(&mut s, 60.0, 100.0);
            start(&mut s);
            weed_box(&mut s, 30.0);
            assert!(near(measured(&s), steered(false)));
            s.doc_mut().document.job.steps[0].tool = Tool::Pen;
            assert!(near(measured(&s), steered(true)), "{:?}", measured(&s));

            // The box is only round the inner step, and stays inside the
            // outer one; or it goes a bit past it, to one side.
            for (x, margin) in [(80.0, 5.0), (62.0, 10.0), (98.0, 10.0)] {
                for mirror in ["off", "layout", "each_group"] {
                    let d = dirs();
                    let mut s = on(&d, preset, media);
                    width(&mut s, 200.0);
                    rect_at(&mut s, 60.0, 100.0, 60.0, 60.0);
                    let inner = square_at(&mut s, x, 120.0);
                    let two = step_with(&mut s, "blade", &[inner]);
                    run(
                        &mut s,
                        "job.set_weeding",
                        json!({ "box": true, "margin_mm": margin, "step": two }),
                    );
                    run(&mut s, "job.set_mirror", json!({ "mirror": mirror }));
                    start(&mut s);
                    let got = measured(&s);
                    assert!(near(got, steered(false)), "{x} {mirror}: {got:?}");
                }
            }

            // Weed lines reach past the design too, also without a box.
            for lines in ["horizontal", "vertical", "both"] {
                for mirror in ["off", "layout"] {
                    let d = dirs();
                    let mut s = on(&d, preset, media);
                    width(&mut s, 200.0);
                    rect_at(&mut s, 60.0, 100.0, 60.0, 60.0);
                    run(
                        &mut s,
                        "job.set_weeding",
                        json!({ "lines": lines, "margin_mm": 8.0 }),
                    );
                    run(&mut s, "job.set_mirror", json!({ "mirror": mirror }));
                    start(&mut s);
                    let got = measured(&s);
                    assert!(near(got, steered(false)), "{lines} {mirror}: {got:?}");
                }
            }

            // A step that cuts nothing has no box, and none is cut where
            // the sheet stays.
            let mut s = on(&d, preset, media);
            width(&mut s, 200.0);
            let id = square_at(&mut s, 60.0, 100.0);
            run(&mut s, "steps.add", json!({ "tool": "blade" }));
            s.doc_mut().document.job.steps[1].weed.weed_box = true;
            s.doc_mut().document.job.steps[1].weed.margin_mm = 40.0;
            start(&mut s);
            let m = placed(&s).unwrap();
            assert_eq!((m.along_mm, m.across_mm), (steered(false), steered(false)));
            s.doc_mut().document.job.steps.truncate(1);
            run(
                &mut s,
                "object.set_keep",
                json!({ "ids": [id], "keep": "stencil" }),
            );
            weed_box(&mut s, 20.0);
            assert!(near(measured(&s), steered(false)));
            // The reason is what is kept. No room at the edge would be no
            // help here.
            let r = job_of(&s, StepId(1));
            let left_out = (r.plan.blocked_weed_boxes, r.plan.dropped_weed_boxes);
            assert_eq!(left_out, (1, 0), "{:?}", r.warnings);

            // Open lines alone keep no sheet: the box round them is cut.
            let d = dirs();
            let mut s = on(&d, preset, media);
            width(&mut s, 200.0);
            let id = run(
                &mut s,
                "object.add_basic_shape",
                json!({ "kind": "line", "settings": { "length_mm": 40 }, "center_mm": [60, 60] }),
            )["id"]
                .clone();
            // It is a fold line at first.
            run(
                &mut s,
                "object.set_line_style",
                json!({ "ids": [id], "style": "cut" }),
            );
            run(
                &mut s,
                "object.set_keep",
                json!({ "ids": [id], "keep": "stencil" }),
            );
            weed_box(&mut s, 20.0);
            start(&mut s);
            let r = job_of(&s, StepId(1));
            let left_out = (r.plan.blocked_weed_boxes, r.plan.dropped_weed_boxes);
            assert_eq!(left_out, (0, 0), "{:?}", r.warnings);
            assert!(near(measured(&s), steered(false)), "{:?}", measured(&s));
        }
    }
}

/// A pen draws the lines themselves, whatever outline a blade would cut
/// round a wide stroke, and no bridge changes them.
#[test]
fn a_pen_starts_at_the_line_it_draws() {
    for (preset, media) in [(JINKA, "roll"), (CAMEO, "no-mat")] {
        let d = dirs();
        let mut s = on(&d, preset, media);
        width(&mut s, 200.0);
        let id = import_svg(
            &mut s,
            "frame",
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="100mm" viewBox="0 0 100 100"><path fill="none" stroke="black" stroke-width="6" d="M20 20H50V60H20Z"/></svg>"#,
        );
        run(
            &mut s,
            "object.set_cut_options",
            json!({ "ids": [id], "mode": "object_outlines", "strokes": "outline" }),
        );
        let b = cut_box(&s, id);
        run(
            &mut s,
            "object.add_bridge",
            json!({ "points_mm": [[b.x0 - 9.0, b.y0], [b.x1 + 9.0, b.y0]], "width_mm": 18.0 }),
        );
        for gap in [0.0, 5.0] {
            set(&mut s, json!({ "distance_mm": gap }));
            s.doc_mut().document.job.steps[0].tool = Tool::Pen;
            let got = measured(&s);
            assert!(near(got.0, gap) && near(got.1, gap), "{preset}: {got:?}");
        }
    }
}

/// A simulation that was started before the default changed comes too late:
/// it is not kept, and not taken for the job.
#[test]
fn a_late_simulation_of_the_old_default_is_dropped() {
    use flatcraft_engine::simulate::{SimGrid, compute, snapshot, store};
    let d = dirs();
    let mut s = jinka(&d);
    square_at(&mut s, 90.0, 100.0);
    let input = snapshot(&s, None, SimGrid::Device).unwrap();
    s.prefs.roll_start_gap_mm = 20.0;
    let late = Arc::new(compute(input).unwrap());
    assert!(!store(&mut s, Arc::clone(&late)));
    assert!(s.last_sim().is_none());
    let now = snapshot(&s, None, SimGrid::Device).unwrap();
    assert_ne!(now.key, late.key);
}

/// The Simulator plays a job of one step that is built already. It starts
/// at the origin too, and says so.
#[test]
fn a_played_job_says_that_it_moved() {
    use flatcraft_engine::jobs::CheckReason;
    use flatcraft_engine::jobs::check::{STARTS_AT_ORIGIN, build};
    for on_ in [true, false] {
        let d = dirs();
        let mut s = on(&d, &format!("simulator:{JINKA}"), "roll");
        square_at(&mut s, 90.0, 100.0);
        set(&mut s, json!({ "on": on_ }));
        let r = run(&mut s, "job.send", json!({}));
        assert_eq!(r["simulated"], true, "{r}");
        let id = flatcraft_engine::jobs::JobId(r["job_id"].as_u64().unwrap());
        let job = s.jobs.frozen(id).unwrap();
        assert_eq!(job.moved, on_);
        let check = build(CheckReason::Start, &job, "it", true, 0, &Default::default());
        let says = check.info.iter().any(|l| l == STARTS_AT_ORIGIN);
        assert_eq!(says, on_, "{check:?}");
    }
}

/// The picture of a job of two steps shows all of it on its roll.
#[test]
fn the_picture_of_two_steps_is_the_moved_roll() {
    let d = dirs();
    let mut s = jinka(&d);
    let a = square_at(&mut s, 60.0, 100.0);
    let b = square_at(&mut s, 100.0, 180.0);
    step_with(&mut s, "blade", &[b]);
    let here = frozen(&s, None);
    assert_eq!(here.steps.len(), 2);
    let be = |at: usize| u32::from_be_bytes(here.thumbnail[at..at + 4].try_into().unwrap());
    let want = 200.0 / placed(&s).unwrap().length_mm;
    let got = f64::from(be(16)) / f64::from(be(20));
    assert!((got / want - 1.0).abs() < 0.02, "{got} {want}");
    for id in [a, b] {
        moved(&mut s, id, -800.0, 2000.0);
    }
    assert_eq!(frozen(&s, None).thumbnail, here.thumbnail);
    // One of them moved: another picture.
    moved(&mut s, a, 10.0, 0.0);
    assert_ne!(frozen(&s, None).thumbnail, here.thumbnail);
}

/// The largest job that fits is cut, also where a scale keeps the plotter
/// from the far edge, with lead-ins and all.
#[test]
fn the_largest_job_reaches_the_far_edge() {
    for (preset, media) in FOUR {
        for scale in [1.0, 1.04, 0.97] {
            for calibrated in [false, true] {
                let d = dirs();
                let mut s = on(&d, preset, media);
                own_copy(&mut s, preset, |p| {
                    p.scale_x = scale;
                    p.scale_y = scale;
                    for m in &mut p.media {
                        m.calibrated = calibrated;
                        m.grid.height_mm = 400.0;
                        m.height_mm = m.grid.origin_y_mm + 400.0;
                        // The far edge of a plotter that does not mirror
                        // is that of the medium.
                        m.grid.width_mm = 200.0;
                        m.width_mm = m.grid.origin_x_mm + 200.0;
                    }
                });
                rect_at(&mut s, 0.0, 0.0, 900.0, 900.0);
                let t = too_large(&s);
                assert!(t.max_width_mm > 185.0 && t.max_height_mm > 375.0, "{t:?}");
                for kind in ["rectangle", "ellipse"] {
                    let id = s.doc().document.objects.last().unwrap().id.0;
                    run(&mut s, "object.delete", json!({ "ids": [id] }));
                    run(
                        &mut s,
                        "object.add_basic_shape",
                        json!({ "kind": kind, "center_mm": [500, 500], "settings": {
                            "width_mm": t.max_width_mm, "height_mm": t.max_height_mm } }),
                    );
                    for gap in [0.0, 5.0] {
                        set(&mut s, json!({ "distance_mm": gap }));
                        let r = JobInput::of_step(&s, StepId(1)).and_then(|i| build_input(&i));
                        let what = format!("{preset} {scale} {calibrated} {kind}");
                        let r = r.unwrap_or_else(|e| panic!("{what}: {e}"));
                        // The area ends where the plotter does: what is cut
                        // off at its edge, like a weed box, is still sent.
                        let p = &r.built_for;
                        let grid = p.media[0].grid;
                        let area = r.start.unwrap().area;
                        let far = |size: f64, origin: f64, mirrored: bool| {
                            let reached = if mirrored { size } else { origin + size };
                            reached * scale - origin
                        };
                        let x = far(area.width(), grid.origin_x_mm, p.axis.mirror_x);
                        let y = far(area.height(), grid.origin_y_mm, p.axis.mirror_y);
                        assert!(x <= 200.0 + 1e-6 && y <= 400.0 + 1e-6, "{what}: {x} {y}");
                        if calibrated && scale > 1.0 {
                            assert!(x > 199.99, "{what}: {x} is all of it");
                        }
                    }
                }
            }
        }
    }
}

// ------------------------------------------- only the size counts (Task 2b)

/// The codes of an answer's issues.
fn codes(r: &Value) -> Vec<String> {
    let issues = r["issues"].as_array().unwrap_or_else(|| panic!("{r}"));
    let code = |i: &Value| i["code"].as_str().unwrap().to_string();
    issues.iter().map(code).collect()
}

/// Every text of `v` that speaks of the cutting area or its edge.
fn of_the_place(v: &Value) -> Vec<String> {
    match v {
        Value::String(t)
            if ["cutting area", "off the mat", "outside_area", "sticks out"]
                .iter()
                .any(|w| t.contains(w)) =>
        {
            vec![t.clone()]
        }
        Value::Array(a) => a.iter().flat_map(of_the_place).collect(),
        Value::Object(o) => o.values().flat_map(of_the_place).collect(),
        _ => Vec::new(),
    }
}

/// Where a design may lie: left, right, above and far below a roll of
/// 200 mm, and at both edges of it.
const BESIDE: [(f64, f64); 6] = [
    (-60.0, 50.0),
    (400.0, 50.0),
    (50.0, -90.0),
    (50.0, 9000.0),
    (-10.0, 50.0),
    (-700.0, -800.0),
];

#[test]
fn a_design_beside_the_roll_has_no_issue() {
    for (preset, media) in FOUR {
        for (x, y) in BESIDE {
            let d = dirs();
            let mut s = on(&d, preset, media);
            width(&mut s, 200.0);
            square_at(&mut s, x, y);
            let what = format!("{preset} at {x}, {y}");
            let check = run(&mut s, "document.check", json!({}));
            assert_eq!(codes(&check), [""; 0], "{what}");
            let preview = run(&mut s, "job.preview", json!({}));
            assert_eq!(preview["ready"], true, "{what}: {preview}");
            assert_eq!(codes(&preview), [""; 0], "{what}");
            assert_eq!(of_the_place(&preview), [""; 0], "{what}");
            // With the switch off it is the place that counts, as before.
            set(&mut s, json!({ "on": false }));
            for command in ["document.check", "job.preview"] {
                let r = run(&mut s, command, json!({}));
                assert_eq!(codes(&r), ["outside_area"], "{what} {command}");
            }
        }
    }
}

/// Two steps, one left of the roll and one right of it: no word about the
/// place, and they fit each other.
#[test]
fn steps_beside_the_roll_have_no_issue() {
    let d = dirs();
    let mut s = jinka(&d);
    square_at(&mut s, -60.0, 10.0);
    let b = square_at(&mut s, 80.0, -30.0);
    let two = step_with(&mut s, "blade", &[b]);
    assert_eq!(codes(&run(&mut s, "document.check", json!({}))), [""; 0]);
    for step in [1, two] {
        let r = run(&mut s, "job.preview", json!({ "step": step }));
        assert_eq!(r["ready"], true, "{r}");
        assert_eq!(codes(&r), [""; 0]);
    }
}

/// Too wide by 0.1 mm: one issue with the words of the refusal, everywhere.
#[test]
fn too_wide_is_one_issue_with_the_same_words() {
    for (x, y) in BESIDE {
        let d = dirs();
        let mut s = jinka(&d);
        // 200 mm less the inset at the far side and the blade offset.
        let id = rect_at(&mut s, x, y, 194.87, 20.0);
        let text = too_large(&s).text();
        assert!(text.starts_with("The job is 0.1 mm too wide for the roll."));
        let check = run(&mut s, "document.check", json!({}));
        let preview = run(&mut s, "job.preview", json!({}));
        for r in [&check, &preview] {
            assert_eq!(codes(r), ["job_too_large"], "{r}");
            let i = &r["issues"][0];
            assert_eq!(i["message"], text);
            assert_eq!(i["object_ids"], json!([id]));
            assert_eq!(i["severity"], "error");
            assert_eq!(
                i["hint"],
                "It does not matter where it lies in Layout, only how large it is."
            );
        }
        assert_eq!(preview["reason"], text);
        let refusal = CommandError::Refused(text.clone());
        assert_eq!(try_frozen(&s, None, None).unwrap_err(), refusal);
        // Its fix goes by size, wherever it lies.
        let fix = &check["issues"][0]["fixes"][0];
        assert_eq!(fix["label"], "Scale to fit the roll");
        run(
            &mut s,
            fix["command"].as_str().unwrap(),
            fix["args"].clone(),
        );
        assert_eq!(codes(&run(&mut s, "document.check", json!({}))), [""; 0]);
        let r = run(&mut s, "job.preview", json!({}));
        assert_eq!(r["ready"], true, "{r}");
        let b = cut_box(&s, id);
        assert!(b.width() > 194.5 && b.width() < 194.78, "{b:?}");
    }
}

/// Only what is cut counts, and only in the direction that is too large.
#[test]
fn only_the_objects_that_are_too_large_are_named() {
    let d = dirs();
    let mut s = jinka(&d);
    let wide = rect_at(&mut s, 10.0, 10.0, 250.0, 20.0);
    let fits = square_at(&mut s, 10.0, 50.0);
    let skipped = rect_at(&mut s, 10.0, 100.0, 300.0, 20.0);
    run(
        &mut s,
        "object.set_cut",
        json!({ "ids": [skipped], "cut": false }),
    );
    let r = run(&mut s, "job.preview", json!({}));
    assert_eq!(codes(&r), ["job_too_large"]);
    assert_eq!(r["issues"][0]["object_ids"], json!([wide]), "{r}");
    let hint = r["issues"][0]["hint"].as_str().unwrap();
    assert!(hint.contains("is too large on its own. You can still send the others"));
    // Together too wide, each of them fits: both are named, no scaling.
    run(&mut s, "object.delete", json!({ "ids": [wide] }));
    let far = square_at(&mut s, 500.0, 50.0);
    let r = run(&mut s, "job.preview", json!({}));
    assert_eq!(r["issues"][0]["object_ids"], json!([fits, far]), "{r}");
    assert_eq!(r["issues"][0]["fixes"], json!([]));
    let hint = r["issues"][0]["hint"].as_str().unwrap();
    assert!(hint.starts_with("Each object fits, but together"), "{hint}");
    // Too long: an object as long as the roll is wide is not the reason.
    run(&mut s, "object.delete", json!({ "ids": [far] }));
    let long = square_at(&mut s, 10.0, 90_000.0);
    let r = run(&mut s, "job.preview", json!({}));
    assert_eq!(r["issues"][0]["object_ids"], json!([fits, long]), "{r}");
    let text = r["reason"].as_str().unwrap();
    assert!(text.contains("too long for the feed") && !text.contains("too wide"));
}

/// A test pattern is never scaled, and an outline follows its original.
#[test]
fn a_pattern_and_an_outline_get_their_own_hint() {
    let d = dirs();
    let mut s = jinka(&d);
    width(&mut s, 60.0);
    run(&mut s, "tools.test_patterns", json!({}));
    let r = run(&mut s, "document.check", json!({}));
    let of_job = |r: &Value| {
        let issues = r["issues"].as_array().unwrap();
        let mut found = issues.iter().filter(|i| i["code"] == "job_too_large");
        let one = found.next().unwrap_or_else(|| panic!("{r}")).clone();
        assert!(found.next().is_none());
        assert_eq!(one["fixes"], json!([]), "{one}");
        one["hint"].as_str().unwrap().to_string()
    };
    assert!(of_job(&r).ends_with(flatcraft_engine::report::PATTERN_LARGER_HINT));

    let d = dirs();
    let mut s = jinka(&d);
    let id = rect_at(&mut s, 0.0, 0.0, 190.0, 20.0);
    run(
        &mut s,
        "object.offset",
        json!({ "ids": [id], "distance_mm": 5.0 }),
    );
    let r = run(&mut s, "job.preview", json!({}));
    assert!(of_job(&r).ends_with(start::OUTLINE_SIZE_HINT), "{r}");
}

/// The reason may lie in another step than the one that is asked.
#[test]
fn another_step_can_be_too_large() {
    let d = dirs();
    let mut s = jinka(&d);
    square_at(&mut s, 10.0, 10.0);
    let wide = rect_at(&mut s, 10.0, 40.0, 250.0, 20.0);
    step_with(&mut s, "blade", &[wide]);
    let r = run(&mut s, "job.preview", json!({ "step": 1 }));
    assert_eq!(codes(&r), ["job_too_large"], "{r}");
    assert_eq!(r["issues"][0]["object_ids"], json!([wide]));
}

#[test]
fn copies_beside_the_roll_get_no_warning() {
    let d = dirs();
    let mut s = jinka(&d);
    let id = square_at(&mut s, 90.0, 10.0);
    let copies = json!({ "id": id, "count": 4, "layout": "row", "gap_mm": 40.0 });
    for (on, warned) in [(true, 0), (false, 1)] {
        set(&mut s, json!({ "on": on }));
        let r = run(&mut s, "object.copies", copies.clone());
        assert_eq!(r["warnings"].as_array().unwrap().len(), warned, "{r}");
        assert_eq!(r["outside_area"].as_array().unwrap().is_empty(), on, "{r}");
        run(&mut s, "edit.undo", json!({}));
    }
}

/// An import that is too large says so by its size, one beside the roll
/// says nothing.
#[test]
fn an_import_is_judged_by_its_size() {
    let d = dirs();
    let mut s = jinka(&d);
    let svg = |w: f64| {
        format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="{w}mm" height="20mm" viewBox="0 0 {w} 20"><path d="M0 0H{w}V20H0Z"/></svg>"#
        )
    };
    let import = |s: &mut Session, w: f64| {
        run(
            s,
            "object.import_svg",
            json!({ "svg": svg(w), "name": "it" }),
        )
    };
    // The cutting area of Layout is 190 mm wide, a moved job gets more.
    let r = import(&mut s, 193.0);
    assert_eq!(codes(&r["report"]), [""; 0], "{r}");
    assert_eq!(r["warnings"], json!([]), "{r}");
    let id = r["id"].clone();
    run(&mut s, "object.delete", json!({ "ids": [id] }));
    let r = import(&mut s, 250.0);
    assert_eq!(codes(&r["report"]), ["larger_than_area"], "{r}");
    let message = r["report"]["issues"][0]["message"].as_str().unwrap();
    assert!(
        message.contains("larger than the cutting area (194.7 mm x"),
        "{message}"
    );
    assert!(
        r["warnings"][0]
            .as_str()
            .unwrap()
            .ends_with("use a wider roll.")
    );
}

/// What waits under an Auto-arrange group is not cut and counts for nothing.
#[test]
fn waiting_objects_do_not_count() {
    let d = dirs();
    let mut s = jinka(&d);
    let ids: Vec<u64> = (0..3)
        .map(|i| square_at(&mut s, 10.0 + 30.0 * f64::from(i), 10.0))
        .collect();
    run(
        &mut s,
        "group.auto_arrange",
        json!({ "ids": ids, "frame": { "x": -400.0, "y": -100.0, "w": 30.0, "h": 25.0 } }),
    );
    let r = run(&mut s, "document.check", json!({}));
    assert_eq!(codes(&r), ["auto_arrange_overflow"], "{r}");
    let r = run(&mut s, "job.preview", json!({}));
    assert_eq!(r["ready"], true, "{r}");
    let [f0, f1, c0, c1] = extent_of(&s);
    // One square, not three.
    assert!(close([f0, f1, c0, c1], [200, 1000, 200, 1000], SLACK));
}

/// A part of a job that is too large as a whole starts at the origin on its
/// own, and the start check says it.
#[test]
fn a_part_of_a_too_large_job_starts_on_its_own() {
    use flatcraft_engine::jobs::check::{self, PART_OF_A_JOB, STARTS_AT_ORIGIN, STARTS_ON_ITS_OWN};
    use flatcraft_engine::jobs::state::{CheckReason, Setup};
    let info = |job: &FrozenJob| {
        check::build(CheckReason::Start, job, "It", true, 0, &Setup::default()).info
    };
    for (preset, media) in FOUR {
        let d = dirs();
        let mut s = on(&d, preset, media);
        width(&mut s, 200.0);
        let unit = s.profiles.plotter(preset).unwrap().units_per_mm as i64;
        let a = square_at(&mut s, 50.0, 100.0);
        let b = square_at(&mut s, 150.0, 130.0);
        let at_origin = [5, 25, 5, 25].map(|mm| mm * unit);
        let first = frozen(&s, Some(&[a]));
        // The whole fits: one has its place beside the other.
        let [f0, _, c0, _] = extent(&paths_back(result(&first, 0)));
        let second = frozen(&s, Some(&[b]));
        let [g0, _, e0, _] = extent(&paths_back(result(&second, 0)));
        assert!(((f0 - g0).abs() - 30 * unit).abs() <= 1, "{preset}");
        assert!(((c0 - e0).abs() - 100 * unit).abs() <= 1, "{preset}");
        assert!(info(&first).contains(&PART_OF_A_JOB.to_string()));
        assert!(!info(&first).contains(&STARTS_AT_ORIGIN.to_string()));
        // All of it, picked by hand, is no part.
        let all = info(&frozen(&s, Some(&[a, b])));
        assert!(all.contains(&STARTS_AT_ORIGIN.to_string()), "{all:?}");
        moved(&mut s, b, 400.0, 0.0);
        for part in [a, b] {
            let job = frozen(&s, Some(&[part]));
            let got = extent(&paths_of(result(&job, 0)));
            assert!(close(got, at_origin, SLACK), "{preset} {got:?}");
            let lines = info(&job);
            assert!(lines.contains(&STARTS_ON_ITS_OWN.to_string()), "{lines:?}");
            assert!(!lines.contains(&STARTS_AT_ORIGIN.to_string()));
        }
        // The part is too large itself: refused by its size, at the click.
        let wide = rect_at(&mut s, 0.0, 300.0, 250.0, 20.0);
        let e = try_frozen(&s, None, Some(&[wide])).unwrap_err();
        let CommandError::Refused(text) = &e else {
            panic!("{e:?}")
        };
        assert!(text.contains("It is 250 mm x 20 mm"), "{text}");
        s.machines.list[0].profile_id = preset.into();
        // Said at the click: nothing is queued.
        let click = flatcraft_engine::jobs::send::click(
            &s,
            s.doc().id(),
            Some(&s.machines.list[0].id.0),
            None,
            Some([ObjectId(wide)].into()),
            Origin::User,
        );
        assert_eq!(click.err(), Some(e.clone()), "{preset}");
        let sent = s.execute("job.send", json!({ "ids": [wide] }), Origin::User);
        if preset == "file-output-hpgl" {
            assert_eq!(sent.unwrap_err(), e);
        }
    }
}

/// The picture of Layout an agent asks for shows a design beside the roll.
#[test]
fn the_canvas_picture_shows_what_lies_beside_the_roll() {
    use flatcraft_engine::preview::{PreviewKind, render_png};
    let size = |s: &Session| {
        let png = render_png(s, PreviewKind::Canvas, 400).unwrap();
        let i = image::load_from_memory(&png).unwrap();
        (i.width(), i.height())
    };
    let d = dirs();
    let mut s = jinka(&d);
    let id = square_at(&mut s, 50.0, 10.0);
    // As tall as its 50 mm of roll, and as wide as the 200 mm.
    let (w, h) = size(&s);
    assert!(w > 3 * h, "{w} x {h}");
    moved(&mut s, id, 0.0, -200.0);
    let (w, h) = size(&s);
    assert!(h > w, "{w} x {h}");
    set(&mut s, json!({ "on": false }));
    let (w, h) = size(&s);
    assert!(w > 3 * h, "{w} x {h}");
}

/// The first shape lies deep in a sticker, so there is no waste near it: the
/// warm-up cut goes to the strip before the job.
#[test]
fn the_warm_up_cut_has_a_second_place_before_the_job() {
    use flatcraft_path::Alignment;
    for (preset, media) in STEERED {
        for (gap, found) in [(5.0, true), (30.0, true), (0.0, false)] {
            let d = dirs();
            let mut s = on(&d, preset, media);
            rect_at(&mut s, 20.0, 20.0, 120.0, 120.0);
            rect_at(&mut s, 70.0, 70.0, 20.0, 20.0);
            set(&mut s, json!({ "distance_mm": gap }));
            let r = job_of(&s, StepId(1));
            let what = format!("{preset} {gap}");
            if !found {
                assert_eq!(r.plan.alignment, Alignment::NoRoom, "{what}");
                assert!(
                    r.warnings
                        .iter()
                        .any(|w| w == flatcraft_engine::job::NO_ROOM_TO_ALIGN)
                );
                continue;
            }
            assert_eq!(r.plan.alignment, Alignment::Cut, "{what}");
            let start = r.start.unwrap();
            let strip = start.strip(&r.built_for);
            let line = &r.plan.toolpaths[0].points;
            let first = r.plan.toolpaths[1].points[0];
            assert!(line[1].distance(first) > 20.0, "{what}");
            // In the corner where the knife waits.
            let far = line.iter().map(|p| p.distance(strip.corner));
            assert!(far.fold(0.0, f64::max) < 7.0, "{what} {line:?}");
            assert!(line.iter().all(|p| start.area.inset(-1.2).contains(*p)));
            // With the switch off there is none, as before.
            set(&mut s, json!({ "on": false }));
            let r = job_of(&s, StepId(1));
            assert_eq!(r.plan.alignment, Alignment::NoRoom, "{what}");
        }
    }
}

// ------------------------------------------------------- review round 1

/// The first cut's distance to the two start edges, along the feed and
/// across, in mm, read from the bytes of every step of `job`. The warm-up cut
/// lies in the waste and does not count. The last step ends at `last`. One
/// before it goes back when its sheet stays in, or when the last one does.
fn sent_at(job: &FrozenJob, last: JobEnd) -> (f64, f64) {
    let mut first = (f64::INFINITY, f64::INFINITY);
    for i in 0..job.steps.len() {
        let r = result(job, i);
        let warm_up = r.plan.alignment == flatcraft_path::Alignment::Cut;
        let end = if i + 1 < job.steps.len() && job.steps[i].step.mat_stays_loaded {
            JobEnd::Origin
        } else {
            last
        };
        let [f, _, c, _] =
            extent(&all_written(&r.job.bytes, swapped(&r.built_for), end)[usize::from(warm_up)..]);
        let unit = r.built_for.units_per_mm;
        first = (first.0.min(f as f64 / unit), first.1.min(c as f64 / unit));
    }
    first
}

/// The same as the plans have it, on a roll `wide` mm wide.
fn planned_at(job: &FrozenJob, wide: f64) -> (f64, f64) {
    let mut first = (f64::INFINITY, f64::INFINITY);
    for i in 0..job.steps.len() {
        let r = result(job, i);
        let (b, axis) = (Bounds::of_plan(&r.plan).unwrap(), r.built_for.axis);
        let length = r.start.unwrap().length_mm;
        let along = if axis.mirror_y { length - b.y1 } else { b.y0 };
        let across = if axis.mirror_x { wide - b.x1 } else { b.x0 };
        first = (first.0.min(along), first.1.min(across));
    }
    first
}

/// What the reply says of it.
fn said(s: &mut Session) -> (f64, f64) {
    let r = run(s, "document.state", json!({}));
    let at = &r["mat"]["roll"]["start_at_origin"]["true_distance_mm"];
    let mm = |k: &str| at[k].as_f64().unwrap_or_else(|| panic!("{r}"));
    (mm("along"), mm("across"))
}

/// The holder runs up to the blade offset ahead, and a unit of rounding.
const HOLDER_MM: f64 = 0.35;

/// Weed lines lie beside the design in both directions: a horizontal one may
/// be the first cut along the feed.
#[test]
fn the_first_weed_line_keeps_the_distance() {
    for (preset, media) in FOUR {
        for (lines, w, h) in [
            ("horizontal", 60.0, 46.0),
            ("vertical", 46.0, 60.0),
            ("both", 53.0, 47.0),
        ] {
            // The last two have several lines in one margin.
            for (gap, margin, spacing) in [
                (20.0, 15.0, 20.0),
                (7.0, 8.0, 20.0),
                (5.0, 8.0, 20.0),
                (5.0, 40.0, 10.0),
                (30.0, 25.0, 7.0),
            ] {
                for mirror in ["off", "layout"] {
                    let d = dirs();
                    let mut s = on(&d, preset, media);
                    width(&mut s, 280.0);
                    s.prefs.roll_start_gap_mm = gap;
                    rect_at(&mut s, 40.0, 40.0, w, h);
                    run(
                        &mut s,
                        "job.set_weeding",
                        json!({ "lines": lines, "margin_mm": margin, "spacing_mm": spacing }),
                    );
                    run(&mut s, "job.set_mirror", json!({ "mirror": mirror }));
                    let what = format!("{preset} {lines} {gap} {margin} {spacing} {mirror}");
                    let (along, across) = said(&mut s);
                    let (f, c) = sent_at(&frozen(&s, None), JobEnd::BehindLastCut);
                    assert!(
                        (f - along).abs() <= HOLDER_MM,
                        "{what}: along {f}, said {along}"
                    );
                    assert!(
                        (c - across).abs() <= HOLDER_MM,
                        "{what}: across {c}, said {across}"
                    );
                    // As wanted, or a bit more where the edge cuts a margin off.
                    assert!(
                        along >= gap - 1e-6 && across >= gap - 1e-6,
                        "{what}: {along} {across}"
                    );
                }
            }
        }
    }
}

/// A test that was cut on its own does not make a job too large that fits
/// without it. The start check says that both start at the origin.
#[test]
fn a_finished_test_blocks_no_job_that_fits() {
    use flatcraft_engine::jobs::check::{
        self, PART_AFTER_A_TEST, PART_OF_A_JOB, PART_WITH_A_TEST, STARTS_AT_ORIGIN,
        STARTS_ON_A_TEST,
    };
    use flatcraft_engine::jobs::state::{CheckReason, Setup};
    let info = |job: &FrozenJob| {
        check::build(CheckReason::Start, job, "It", true, 0, &Setup::default()).info
    };
    for (x, over) in [(200.0, true), (170.0, false)] {
        let d = dirs();
        let mut s = jinka(&d);
        rect_at(&mut s, 0.0, 0.0, 150.0, 50.0);
        let small = square_at(&mut s, 10.0, 60.0);
        let test = pattern_at(&mut s, x, 0.0);
        s.doc_mut()
            .document
            .get_mut(ObjectId(test))
            .unwrap()
            .cut_alone = true;
        let fits = cut_box(&s, test).x1 <= 194.0;
        assert_eq!(fits, !over, "{:?}", cut_box(&s, test));
        let job = frozen(&s, None);
        let line = if over {
            STARTS_ON_A_TEST
        } else {
            STARTS_AT_ORIGIN
        };
        let lines = info(&job);
        assert!(lines.contains(&line.to_string()), "{lines:?}");
        let preview = run(&mut s, "job.preview", json!({}));
        assert_eq!(preview["ready"], true, "{preview}");
        assert_eq!(
            codes(&run(&mut s, "document.check", json!({})))
                .iter()
                .filter(|c| *c == "job_too_large")
                .count(),
            0
        );
        let (f, c) = sent_at(&job, JobEnd::BehindLastCut);
        if over {
            assert!((f - 5.0).abs() < HOLDER_MM && (c - 5.0).abs() < HOLDER_MM);
        } else {
            // The place of the test stays free.
            assert!(c > 20.0, "{c}");
        }
        // The test again: where it fits, never beside the roll.
        let again = frozen(&s, Some(&[test]));
        assert_eq!(again.on_its_own, over);
        // Only one line says where a job starts, and the right one.
        let lines_of = |job: &FrozenJob| {
            let mut lines = info(job);
            lines.retain(|l| l.contains("spot first") || l.contains("fit together"));
            lines
        };
        let line = if over {
            PART_WITH_A_TEST
        } else {
            PART_OF_A_JOB
        };
        assert_eq!(lines_of(&again), [line]);
        let part = frozen(&s, Some(&[small]));
        let line = if over {
            PART_AFTER_A_TEST
        } else {
            PART_OF_A_JOB
        };
        assert_eq!(lines_of(&part), [line]);
    }
}

/// A stencil keeps the weed box out of the whole job. A part without it has
/// one, and that comes no nearer to the edge than the whole does.
#[test]
fn the_weed_box_of_a_part_keeps_the_distance_of_the_whole() {
    for (preset, media) in FOUR {
        for (margin, lines) in [(9.0, "off"), (3.0, "off"), (12.0, "both")] {
            let d = dirs();
            let mut s = on(&d, preset, media);
            width(&mut s, 200.0);
            set(&mut s, json!({ "distance_mm": 15 }));
            s.prefs.roll_start_gap_mm = 15.0;
            let part = rect_at(&mut s, 30.0, 30.0, 60.0, 60.0);
            let stencil = rect_at(&mut s, 40.0, 40.0, 10.0, 10.0);
            run(
                &mut s,
                "object.set_keep",
                json!({ "ids": [stencil], "keep": "stencil" }),
            );
            run(
                &mut s,
                "job.set_weeding",
                json!({ "box": true, "margin_mm": margin, "lines": lines }),
            );
            let (along, across) = said(&mut s);
            let (f, c) = sent_at(&frozen(&s, Some(&[part])), JobEnd::Origin);
            let what = format!("{preset} {margin} {lines}");
            assert!(
                f >= along - HOLDER_MM && c >= across - HOLDER_MM,
                "{what}: {f} {c}"
            );
        }
    }
}

/// A skipped object is not cut: too large, it is no error.
#[test]
fn a_skipped_object_is_never_too_large() {
    let d = dirs();
    let mut s = jinka(&d);
    square_at(&mut s, 10.0, 50.0);
    let skipped = rect_at(&mut s, 10.0, 100.0, 300.0, 20.0);
    run(
        &mut s,
        "object.set_cut",
        json!({ "ids": [skipped], "cut": false }),
    );
    assert_eq!(codes(&run(&mut s, "document.check", json!({}))), [""; 0]);
    set(&mut s, json!({ "on": false }));
    let r = run(&mut s, "document.check", json!({}));
    assert_eq!(codes(&r), ["larger_than_area"], "{r}");
}

/// Too long along the feed: an object that is only wider than the roll is
/// long is not the reason, and the other way round.
#[test]
fn only_the_direction_that_is_too_large_counts() {
    let t = TooLarge {
        width_mm: 100.0,
        height_mm: 900.0,
        max_width_mm: 200.0,
        max_height_mm: 500.0,
        wider_roll: false,
    };
    let size = kurbo::Size::new;
    assert!(t.is_too_large(size(10.0, 600.0)));
    assert!(!t.is_too_large(size(300.0, 10.0)));
    let t = TooLarge {
        width_mm: 300.0,
        height_mm: 100.0,
        ..t
    };
    assert!(t.is_too_large(size(300.0, 10.0)));
    assert!(!t.is_too_large(size(10.0, 600.0)));
}

/// A part on its own gets its warm-up cut whatever the rest of the document
/// is: a stencil there would keep every sheet.
#[test]
fn the_rest_of_the_document_is_nowhere_near_a_part_on_its_own() {
    use flatcraft_path::Alignment;
    for (x, own) in [(500.0, true), (60.0, false)] {
        let d = dirs();
        let mut s = jinka(&d);
        let part = square_at(&mut s, 10.0, 10.0);
        let line = run(
            &mut s,
            "object.add_basic_shape",
            json!({ "kind": "line", "settings": { "length_mm": 40 }, "center_mm": [x, 20] }),
        )["id"]
            .clone();
        run(
            &mut s,
            "object.set_keep",
            json!({ "ids": [line], "keep": "stencil" }),
        );
        let job = frozen(&s, Some(&[part]));
        assert_eq!(job.on_its_own, own);
        let found = result(&job, 0).plan.alignment == Alignment::Cut;
        assert_eq!(found, own, "{x}");
    }
}

/// Random jobs with weed boxes and lines, whole and in parts: the first cut
/// in the bytes is never nearer to an edge than said. `DISTANCE_DESIGNS=4000`
/// tries more.
#[test]
fn the_first_cut_in_the_bytes_is_where_it_is_said() {
    let designs = std::env::var("DISTANCE_DESIGNS")
        .ok()
        .and_then(|n| n.parse().ok())
        .unwrap_or(120);
    let mut dice = Dice(0x9e37_79b9_7f4a_7c15);
    let mut bad = Vec::new();
    // Per kind of weeding.
    let mut told = std::collections::BTreeMap::<String, [usize; 3]>::new();
    for k in 0..designs {
        let (preset, media) = FOUR[k % 4];
        let d = dirs();
        let mut s = on(&d, preset, media);
        let wide = dice.mm(200.0, 300.0).round();
        width(&mut s, wide);
        s.prefs.roll_start_gap_mm = dice.one(&[0.0, 5.0, 7.0, 20.0, 40.0]);
        let mut ids = Vec::new();
        for _ in 0..1 + dice.next() % 3 {
            let round = |v: f64| if k % 2 == 0 { v.round() } else { v };
            let (x, y) = (round(dice.mm(-300.0, -200.0)), round(dice.mm(50.0, 150.0)));
            let (w, h) = (round(dice.mm(10.0, 80.0)), round(dice.mm(10.0, 80.0)));
            // Half of them as a file gives them, with its rounding.
            ids.push(if dice.one(&[true, false]) {
                rect_at(&mut s, x, y, w, h)
            } else {
                let svg = format!(
                    r#"<svg xmlns="http://www.w3.org/2000/svg" width="{w}mm" height="{h}mm" viewBox="0 0 {w} {h}"><path d="M0 0H{w}V{h}H0Z"/></svg>"#
                );
                let id = import_svg(&mut s, "it", &svg);
                run(
                    &mut s,
                    "object.move",
                    json!({ "ids": [id], "x_mm": x, "y_mm": y }),
                );
                id
            });
        }
        if ids.len() > 1 && dice.one(&[true, false]) {
            let id = ids[ids.len() - 1];
            step_with(&mut s, "blade", &[id]);
        }
        let (boxed, lines) = dice.one(&[
            (true, "off"),
            (false, "horizontal"),
            (false, "vertical"),
            (false, "both"),
            (true, "both"),
            (false, "off"),
        ]);
        for step in s.doc().document.job.steps.clone() {
            let margin = dice.one(&[3.0, 8.0, 10.0, 15.0, 25.0]);
            let spacing = dice.one(&[7.0, 10.0, 20.0]);
            run(
                &mut s,
                "job.set_weeding",
                json!({ "step": step.id.0, "box": boxed, "lines": lines, "margin_mm": margin,
                        "spacing_mm": spacing, "per_object": boxed && k % 3 == 0 }),
            );
        }
        let mirror = dice.one(&["off", "layout", "each_group"]);
        run(&mut s, "job.set_mirror", json!({ "mirror": mirror }));
        // A test that was cut before, near the design, or another object that
        // was, sometimes one that keeps its sheet.
        let before = dice.one(&["no", "no", "test", "cut", "sheet"]);
        let (x, y) = (dice.mm(-320.0, -180.0), dice.mm(20.0, 200.0));
        let done = match before {
            "no" => None,
            "test" => Some(pattern_at(&mut s, x, y)),
            _ => Some(square_at(&mut s, x, y)),
        };
        if let Some(id) = done {
            if before == "sheet" {
                run(
                    &mut s,
                    "object.set_keep",
                    json!({ "ids": [id], "keep": "stencil" }),
                );
            }
            let o = s.doc_mut().document.get_mut(ObjectId(id)).unwrap();
            o.cut_alone = true;
        }
        let job = match try_frozen(&s, None, None) {
            Ok(job) => job,
            Err(CommandError::Refused(t)) if t.starts_with("The job is ") => continue,
            Err(e) => panic!("design {k}: {e}"),
        };
        let (along, across) = said(&mut s);
        let kind = format!(
            "{lines}{}{}",
            if boxed { ", box" } else { "" },
            if done.is_some() { ", after a test" } else { "" }
        );
        let count = told.entry(kind.clone()).or_default();
        count[0] += 1;
        let part = frozen(&s, Some(&ids[..1]));
        // The test once more: what it keeps free, and its weeds with it.
        if let Some(id) = done {
            let again = frozen(&s, Some(&[id]));
            let start = result(&again, 0).start.unwrap();
            let at = (start.along_mm, start.across_mm);
            let (pf, pc) = planned_at(&again, wide);
            if pf < at.0 - 0.01 || pc < at.1 - 0.01 {
                bad.push(format!(
                    "design {k}, {preset}, {kind}, test: {pf} {pc}, not {at:?}"
                ));
            }
        }
        // The only object of a job is no part of it.
        let part_end = if ids.len() == 1 {
            JobEnd::BehindLastCut
        } else {
            JobEnd::Origin
        };
        for (what, job, end) in [
            ("whole", &job, JobEnd::BehindLastCut),
            ("part", &part, part_end),
        ] {
            let (f, c) = sent_at(job, end);
            let (pf, pc) = planned_at(job, wide);
            // A blade that FlatCraft steers may come 4 mm nearer on its way
            // into a cut. The planned line does not.
            let nearer = f64::max(along - f, across - c);
            if nearer > 4.0 + HOLDER_MM || pf < along - 0.01 || pc < across - 0.01 {
                bad.push(format!(
                    "design {k}, {preset}, {kind}, {what}: {f} {c}, planned {pf} {pc}, said {along} {across}"
                ));
            }
            count[2] += usize::from(nearer > HOLDER_MM);
            if what == "whole" {
                count[1] += usize::from(pf < along + 0.01 && pc < across + 0.01);
            }
        }
    }
    println!(
        "{designs} designs, [jobs, planned exactly as said, sent nearer than the holder]: {told:?}"
    );
    assert!(bad.is_empty(), "{} wrong:\n{}", bad.len(), bad.join("\n"));
}

/// A test never flips with the design, so a mirror can make a part wider. The
/// click counts it, as the cut does.
#[test]
fn the_click_judges_a_part_as_it_is_mirrored() {
    let d = dirs();
    let mut s = jinka(&d);
    let a = square_at(&mut s, 0.0, 0.0);
    let test = pattern_at(&mut s, 150.0, 20.0);
    square_at(&mut s, 480.0, 0.0);
    s.machines.list[0].profile_id = JINKA.into();
    let click = |s: &Session| {
        flatcraft_engine::jobs::send::click(
            s,
            s.doc().id(),
            Some(&s.machines.list[0].id.0),
            None,
            Some([ObjectId(a), ObjectId(test)].into()),
            Origin::User,
        )
        .err()
    };
    assert_eq!(click(&s), None);
    run(&mut s, "job.set_mirror", json!({ "mirror": "layout" }));
    let e = try_frozen(&s, None, Some(&[a, test])).unwrap_err();
    assert!(
        matches!(&e, CommandError::Refused(t) if t.contains("too wide")),
        "{e:?}"
    );
    assert_eq!(click(&s), Some(e));
}

/// A finished test keeps its place free, and nothing more: the lines are
/// counted from what is cut now, and its sheet keeps no box out.
#[test]
fn a_finished_test_moves_no_weed_line() {
    for (preset, media) in FOUR {
        for (lines, boxed) in [("horizontal", false), ("vertical", false), ("off", true)] {
            for k in 0..12 {
                for keep in ["pieces", "stencil"] {
                    let d = dirs();
                    let mut s = on(&d, preset, media);
                    width(&mut s, 250.0);
                    s.prefs.roll_start_gap_mm = 7.0;
                    rect_at(&mut s, 100.0, 157.0, 60.0, 46.0);
                    let (x, y) = (90.0 - 6.0 * f64::from(k), 147.0 - 7.0 * f64::from(k));
                    let test = square_at(&mut s, x, y);
                    run(
                        &mut s,
                        "object.set_keep",
                        json!({ "ids": [test], "keep": keep }),
                    );
                    run(
                        &mut s,
                        "job.set_weeding",
                        json!({ "lines": lines, "box": boxed, "margin_mm": 8.0 }),
                    );
                    let o = s.doc_mut().document.get_mut(ObjectId(test)).unwrap();
                    o.cut_alone = true;
                    let (along, across) = said(&mut s);
                    let (f, c) = sent_at(&frozen(&s, None), JobEnd::BehindLastCut);
                    let what = format!(
                        "{preset} {lines} {boxed} {k} {keep}: sent {f} {c}, said {along} {across}"
                    );
                    assert!(f >= along - HOLDER_MM && c >= across - HOLDER_MM, "{what}");
                    assert!(along >= 7.0 && across >= 7.0, "{what}");
                }
            }
        }
    }
}

/// A weed line that falls exactly on the end of the margin: whether it is
/// drawn must not hang on the rounding of a file or of a place.
#[test]
fn a_weed_line_at_the_end_of_the_margin_is_no_surprise() {
    let mut bad = Vec::new();
    for (preset, media) in [(JINKA, "roll"), ("file-output-hpgl", "roll")] {
        for mirror in ["off", "layout", "each_group"] {
            for wide in (200..300).step_by(7) {
                for size in [27, 33, 41] {
                    let d = dirs();
                    let mut s = on(&d, preset, media);
                    width(&mut s, f64::from(wide));
                    s.prefs.roll_start_gap_mm = 20.0;
                    // From a file, so its edges are a millionth off. With the
                    // other one it is 78 mm wide: 84 with the margin, 12
                    // times 7.
                    let svg = format!(
                        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{size}mm" height="70mm" viewBox="0 0 {size} 70"><path d="M0 0H{size}V70H0Z"/></svg>"#
                    );
                    let id = import_svg(&mut s, "it", &svg);
                    run(
                        &mut s,
                        "object.move",
                        json!({ "ids": [id], "x_mm": -265, "y_mm": 78 }),
                    );
                    rect_at(&mut s, -223.0, 74.0, 36.0, 57.0);
                    run(
                        &mut s,
                        "job.set_weeding",
                        json!({ "lines": "vertical", "margin_mm": 3, "spacing_mm": 7 }),
                    );
                    run(&mut s, "job.set_mirror", json!({ "mirror": mirror }));
                    let (along, across) = said(&mut s);
                    let (f, c) = planned_at(&frozen(&s, None), f64::from(wide));
                    if f < along - 0.01 || c < across - 0.01 {
                        bad.push(format!(
                            "{preset} {mirror} {wide} {size}: {f} {c}, said {along} {across}"
                        ));
                    }
                }
            }
        }
    }
    assert!(bad.is_empty(), "{} wrong:\n{}", bad.len(), bad.join("\n"));
}
