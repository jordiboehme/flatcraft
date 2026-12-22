//! Start at the origin: on a roll the whole job moves to the corner where
//! the cut starts, so no material is wasted.

mod common;

use common::*;
use flatcraft_core::document::ObjectId;
use flatcraft_device::PlotterProfile;
use flatcraft_engine::cutgeom::cut_bounds;
use flatcraft_engine::start::{self, Edge, Start, Stay, TooLarge};
use flatcraft_engine::{CommandError, Origin, Session};
use kurbo::Rect;
use serde_json::{Value, json};

const JINKA: &str = "jinka-xl-pro-1351";
const CAMEO: &str = "silhouette-cameo-2";

/// A session on `preset` and its `media`.
fn on(d: &Dirs, preset: &str, media: &str) -> Session {
    let mut s = session(d);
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
    start::place(doc, &plotter, knife, s.prefs.roll_start_gap())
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
            start::place(d, &input.plotter, input.knife(), 5.0).unwrap()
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
    assert_eq!(why(Stay::Nothing), "There is nothing to cut yet.");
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
    assert_eq!(start::place(&doc, &roll, knife, 5.0), Err(Stay::Export));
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
