//! The Jinka cuts the design the right way round on a roll (issue #53,
//! hpgl.md section 2): both axes mirrored across the job's own roll.

use crate::common;

use common::*;
use kurbo::Point;
use serde_json::json;

const JINKA: &str = "jinka-xl-pro-1351";

/// A Jinka XL Pro 1351 session on its roll, 200 mm wide on the Job card.
fn jinka_roll(d: &Dirs) -> flatcraft_engine::Session {
    let mut s = session(d);
    run(&mut s, "job.set_plotter", json!({ "id": JINKA }));
    run(&mut s, "job.set_media", json!({ "id": "roll" }));
    run(&mut s, "job.set_roll_width", json!({ "width_mm": 200 }));
    // Where Layout has it: these tests are about the mirror.
    run(&mut s, "job.set_start_at_origin", json!({ "on": false }));
    s
}

/// A 20 mm square whose box is `x..x+20`, `y..y+20`.
fn square_at(s: &mut flatcraft_engine::Session, x: f64, y: f64) -> u64 {
    run(
        s,
        "object.add_basic_shape",
        json!({ "kind": "rectangle", "settings": { "width_mm": 20, "height_mm": 20 },
                "center_mm": [x + 10.0, y + 10.0] }),
    )["id"]
        .as_u64()
        .unwrap()
}

/// The job of the session, built.
fn job(s: &mut flatcraft_engine::Session) -> flatcraft_engine::job::JobResult {
    let r = run(s, "job.preview", json!({}));
    assert_eq!(r["ready"], true, "{r}");
    s.doc().last_job().expect("a built job").clone()
}

/// The written `PU`/`PD` points of a Jinka job as (first, second) numbers:
/// (feed, carriage) with `swap_xy`. The alignment cut before them and the
/// end behind the last cut are left out.
fn written(bytes: &[u8]) -> Vec<(i64, i64)> {
    let (points, end) = written_to(bytes);
    let far = furthest(bytes);
    assert_eq!(end, (far, 0));
    points
}

/// The furthest feed of a job, its end left out.
fn furthest(bytes: &[u8]) -> i64 {
    let text = String::from_utf8_lossy(bytes);
    let (cut, _) = text.rsplit_once("PU").unwrap();
    let feed = |c: &str| c.get(2..)?.split_once(',')?.0.parse().ok();
    cut.split(';').filter_map(feed).max().unwrap()
}

/// [`written`] for any end, with the point the job ends at.
fn written_to(bytes: &[u8]) -> (Vec<(i64, i64)>, (i64, i64)) {
    let text = String::from_utf8_lossy(bytes);
    let mut runs: Vec<Vec<(i64, i64)>> = Vec::new();
    for c in text.split(';') {
        let up = c.strip_prefix("PU");
        let Some(p) = up.or_else(|| c.strip_prefix("PD")) else {
            continue;
        };
        let Some((a, b)) = p.split_once(',') else {
            continue;
        };
        if up.is_some() {
            runs.push(Vec::new());
        }
        let point = (a.parse().unwrap(), b.parse().unwrap());
        runs.last_mut().expect("a move first").push(point);
    }
    let end = runs.pop().unwrap()[0];
    // The warm-up cut is under 4 mm long, 40 units per mm.
    let long = |w: &[(i64, i64)]| ((w[0].0 - w[1].0) as f64).hypot((w[0].1 - w[1].1) as f64);
    let units: f64 = runs[0].windows(2).map(long).sum();
    assert!((120.0..165.0).contains(&units), "{units} {text}");
    (runs[1..].concat(), end)
}

/// A design on the right of the canvas: a square at the top right and one
/// lower down on the left. Its lowest point is y = 80 mm, so the used
/// roll is 90 mm long, and the mirror rect is 200 x 95 mm (the 5 mm
/// inset of the uncalibrated roll added back).
fn design(s: &mut flatcraft_engine::Session) {
    square_at(s, 170.0, 20.0);
    square_at(s, 10.0, 60.0);
}

/// How far the knife path may lie from the drawn line: the host offset
/// (0.23 mm) and its arcs, in units (40 per mm).
const SLACK: i64 = 20;

#[test]
fn an_object_on_the_right_is_cut_near_the_origin_side() {
    let d = dirs();
    let mut s = jinka_roll(&d);
    square_at(&mut s, 170.0, 20.0);
    let points = written(&job(&mut s).job.bytes);
    let carriage: Vec<i64> = points.iter().map(|p| p.1).collect();
    let (lo, hi) = (
        *carriage.iter().min().unwrap(),
        *carriage.iter().max().unwrap(),
    );
    // (200 - 190) * 40 = 400 and (200 - 170) * 40 = 1200.
    assert!((400 - SLACK..=400 + SLACK).contains(&lo), "{points:?}");
    assert!((1200 - SLACK..=1200 + SLACK).contains(&hi), "{points:?}");
}

#[test]
fn the_top_of_the_design_is_far_down_the_feed_and_its_bottom_is_nearest() {
    let d = dirs();
    let mut s = jinka_roll(&d);
    design(&mut s);
    let points = written(&job(&mut s).job.bytes);
    let feed: Vec<i64> = points.iter().map(|p| p.0).collect();
    let (lo, hi) = (*feed.iter().min().unwrap(), *feed.iter().max().unwrap());
    // The top (y = 20) at (95 - 20) * 40 = 3000, the bottom (y = 80) at
    // (95 - 80) * 40 = 600, nearest the origin at the front.
    assert!((3000 - SLACK..=3000 + SLACK).contains(&hi), "{points:?}");
    assert!((600 - SLACK..=600 + SLACK).contains(&lo), "{points:?}");
    // The square at the top right is far down the feed and on the origin
    // side; the one on the left lower down is near the front and far left.
    let right = points.iter().filter(|p| p.1 < 2000);
    assert!(right.clone().count() > 0 && right.clone().all(|p| p.0 > 2000));
    assert!(points.iter().filter(|p| p.1 > 6000).all(|p| p.0 < 1500));
}

#[test]
fn travel_starts_at_the_front_right_of_the_jobs_roll() {
    let d = dirs();
    let mut s = jinka_roll(&d);
    design(&mut s);
    let job = job(&mut s);
    // Device 0,0 in app mm: the right edge of the 200 mm roll, the front
    // end of its used length.
    let home = job.plan.home;
    assert!(home.distance(Point::new(200.0, 95.0)) < 1e-9, "{home:?}");
}

#[test]
fn the_jobs_roll_is_what_the_emitter_the_preview_and_the_simulator_use() {
    let d = dirs();
    let mut s = jinka_roll(&d);
    design(&mut s);
    let job = job(&mut s);
    let m = &job.media;
    assert_eq!(
        (m.width_mm, m.height_mm, m.grid.width_mm, m.grid.height_mm),
        (200.0, 95.0, 200.0, 95.0)
    );
    // The roll the window shows: the used area with the inset added back.
    let used = &run(&mut s, "document.state", json!({}))["cutting_area_mm"];
    let shown = flatcraft_engine::roll::job_media(
        &job.built_for.media[0],
        kurbo::Rect::new(
            used["x0"].as_f64().unwrap(),
            used["y0"].as_f64().unwrap(),
            used["x1"].as_f64().unwrap(),
            used["y1"].as_f64().unwrap(),
        ),
    );
    assert_eq!(&shown, m);
    // The plan's travel starts where the emitter's `PU0,0` goes.
    let grid = flatcraft_engine::simulate::device_grid(&job.built_for, m);
    assert_eq!(grid.rounded_units(job.plan.home), Point::new(0.0, 0.0));
}

#[test]
fn a_mat_plotter_without_a_mirror_keeps_its_medium() {
    let d = dirs();
    let mut s = session(&d);
    square_at(&mut s, 20.0, 20.0);
    let job = job(&mut s);
    let (media, _) =
        flatcraft_engine::commands::effective_media(&job.built_for, &s.doc().document.job).unwrap();
    assert_eq!(&job.media, media);
}

#[test]
fn every_step_mirrors_across_the_roll_of_the_whole_design() {
    let d = dirs();
    let mut s = jinka_roll(&d);
    square_at(&mut s, 170.0, 20.0);
    let low = square_at(&mut s, 10.0, 60.0);
    let two = run(&mut s, "steps.add", json!({}))["id"].as_u64().unwrap();
    run(
        &mut s,
        "object.set_step",
        json!({ "ids": [low], "step": two }),
    );
    for step in [1, two] {
        let input = flatcraft_engine::job::JobInput::of_step(
            &s,
            flatcraft_core::document::StepId(step.try_into().unwrap()),
        )
        .unwrap();
        let job = flatcraft_engine::job::build_input(&input).unwrap();
        // Step 1 alone ends at y = 40, but it mirrors across the same
        // 95 mm as the whole design, so it lands where the canvas shows it.
        assert_eq!(job.media.height_mm, 95.0, "step {step}");
        assert!(job.plan.home.distance(Point::new(200.0, 95.0)) < 1e-9);
    }
}

#[test]
fn an_offset_series_on_the_roll_is_cut_on_the_jobs_roll_too() {
    let d = dirs();
    let mut s = jinka_roll(&d);
    design(&mut s);
    let input = flatcraft_engine::calibrate::prepare(
        &s,
        &[0.2, 0.25],
        false,
        flatcraft_engine::Origin::User,
    )
    .unwrap();
    let series = flatcraft_engine::calibrate::build(&input).unwrap();
    let job = &series.job;
    // As wide as the Job card's roll, and at least as long as the design.
    assert_eq!(job.media.width_mm, 200.0);
    assert!(job.media.height_mm >= 95.0, "{:?}", job.media);
    let home = Point::new(job.media.width_mm, job.media.height_mm);
    assert!(job.plan.home.distance(home) < 1e-9, "{:?}", job.plan.home);
    let limit = (job.media.height_mm * 40.0).round() as i64;
    // The design still fits beside the row.
    let (points, end) = written_to(&job.job.bytes);
    assert_eq!(end, (0, 0));
    for (feed, carriage) in points {
        assert!((0..=limit).contains(&feed) && (0..=8000).contains(&carriage));
    }
}

/// The paths of a Jinka job: the written points from each `PU` to the
/// next.
fn written_paths(bytes: &[u8]) -> Vec<Vec<(i64, i64)>> {
    let text = String::from_utf8_lossy(bytes);
    let mut paths: Vec<Vec<(i64, i64)>> = Vec::new();
    for c in text.split(';') {
        let (up, p) = match (c.strip_prefix("PU"), c.strip_prefix("PD")) {
            (Some(p), _) => (true, p),
            (_, Some(p)) => (false, p),
            _ => continue,
        };
        let Some((a, b)) = p.split_once(',') else {
            continue;
        };
        let point = (a.parse().unwrap(), b.parse().unwrap());
        if up {
            paths.push(vec![point]);
        } else {
            paths.last_mut().unwrap().push(point);
        }
    }
    let end = paths.pop().unwrap();
    let far = paths.iter().flatten().map(|p| p.0).max().unwrap();
    assert_eq!(end, [(far, 0)], "{text}");
    paths
}

#[test]
fn a_jinka_roll_is_cut_from_the_origin_outward() {
    let d = dirs();
    let mut s = jinka_roll(&d);
    // Three rows, each in its own 50 mm feed band.
    square_at(&mut s, 170.0, 20.0);
    square_at(&mut s, 90.0, 100.0);
    square_at(&mut s, 10.0, 180.0);
    let paths = written_paths(&job(&mut s).job.bytes);
    let min_feed = |p: &Vec<(i64, i64)>| p.iter().map(|q| q.0).min().unwrap();
    let nearest = paths.iter().map(min_feed).min().unwrap();
    // The first cut is the one nearest the origin (the design's bottom).
    assert_eq!(min_feed(&paths[0]), nearest, "{paths:?}");
    // The vinyl only moves one way: along the job the feed number never
    // goes back by more than a band (50 mm) and the tallest path (20 mm),
    // overcut included.
    let feed: Vec<i64> = paths.iter().flatten().map(|p| p.0).collect();
    let mut furthest = 0;
    for f in &feed {
        assert!(*f >= furthest - (50 + 20 + 1) * 40, "{feed:?}");
        furthest = furthest.max(*f);
    }
}
