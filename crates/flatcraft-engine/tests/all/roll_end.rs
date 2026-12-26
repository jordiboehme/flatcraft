//! A job on a roll ends behind its last cut (hpgl.md section 5, "The end of
//! a job on a roll"), and goes back to the origin when the next cut has to
//! fit this one.

use crate::common;

use std::collections::BTreeSet;

use common::*;
use flatcraft_core::document::{ObjectId, StepId};
use flatcraft_device::Protocol;
use flatcraft_engine::Session;
use flatcraft_engine::job::{JobInput, build_input};
use flatcraft_engine::jobs::freeze::freeze;
use flatcraft_engine::jobs::state::FrozenJob;
use flatcraft_engine::machines::Machine;
use serde_json::json;

const JINKA: &str = "jinka-xl-pro-1351";
const CAMEO: &str = "silhouette-cameo-2";
/// A roll of every HPGL form a preset uses, `swap_xy` on and off.
const ROLLS: [(&str, &str); 6] = [
    (JINKA, "roll"),
    ("jinka-xl-pro-721", "roll"),
    ("vevor-sk-720t", "roll"),
    ("skycut-makercraft", "roll"),
    ("uscutter-mh-mk2", "roll-28in"),
    ("file-output-hpgl", "roll"),
];

fn on(d: &Dirs, preset: &str, media: &str) -> Session {
    let mut s = session(d);
    file_output_writes(&mut s, preset);
    run(&mut s, "job.set_plotter", json!({ "id": preset }));
    run(&mut s, "job.set_media", json!({ "id": media }));
    s
}

fn square_at(s: &mut Session, x: f64, y: f64) -> u64 {
    run(
        s,
        "object.add_basic_shape",
        json!({ "kind": "rectangle", "settings": { "width_mm": 20, "height_mm": 20 },
                "center_mm": [x + 10.0, y + 10.0] }),
    )["id"]
        .as_u64()
        .unwrap()
}

/// A second step with `object` in it.
fn step_with(s: &mut Session, object: u64) -> u64 {
    let id = run(s, "steps.add", json!({}))["id"].as_u64().unwrap();
    run(s, "object.set_step", json!({ "ids": [object], "step": id }));
    id
}

fn frozen(s: &Session, only: Option<&[u64]>) -> FrozenJob {
    let preset = s.doc().document.job.plotter_id.clone();
    let knife = flatcraft_engine::commands::knife_for(&s.profiles, &preset);
    let machine = Machine {
        profile_id: preset,
        ..s.machines.list[0].clone()
    };
    let ids: Option<BTreeSet<ObjectId>> =
        only.map(|ids| ids.iter().map(|i| ObjectId(*i)).collect());
    let only = ids.as_ref().map(|i| (i, knife));
    freeze(s, s.doc().id(), &machine, None, only).unwrap_or_else(|e| panic!("{e}"))
}

fn bytes(job: &FrozenJob, step: usize) -> &[u8] {
    &job.steps[step].result.as_deref().unwrap().job.bytes
}

/// How a job ends: back at the origin, or at the side at the largest feed
/// it wrote. Anything else is a panic.
#[derive(Debug, Clone, Copy, PartialEq)]
enum End {
    Origin,
    Behind,
}
use End::{Behind, Origin as Home};

fn end_of(s: &Session, bytes: &[u8]) -> End {
    let id = &s.doc().document.job.plotter_id;
    let swapped = matches!(
        s.profiles.plotter(id).unwrap().protocol,
        Protocol::Hpgl { swap_xy: true, .. }
    );
    let text = String::from_utf8_lossy(bytes);
    let mut points: Vec<(i64, i64)> = Vec::new();
    for c in text.split(';').map(str::trim) {
        let Some(list) = ["PU", "PD", "PA"].iter().find_map(|p| c.strip_prefix(p)) else {
            continue;
        };
        let n: Vec<i64> = list.split(',').filter_map(|v| v.parse().ok()).collect();
        for p in n.as_chunks::<2>().0 {
            // (feed, carriage)
            points.push(if swapped { (p[0], p[1]) } else { (p[1], p[0]) });
        }
    }
    let end = points.pop().unwrap();
    let far = points.iter().map(|p| p.0).max().unwrap();
    assert!(far > 0);
    match end {
        (0, 0) => Home,
        (feed, 0) if feed == far => Behind,
        other => panic!("{other:?}, the furthest feed is {far}: {text}"),
    }
}

fn ends(s: &Session, job: &FrozenJob) -> Vec<End> {
    (0..job.steps.len())
        .map(|i| end_of(s, bytes(job, i)))
        .collect()
}

fn preview(s: &Session, step: u64) -> End {
    let input = JobInput::of_step(s, StepId(step as u32)).unwrap();
    end_of(s, &build_input(&input).unwrap().job.bytes)
}

/// Where a whole job on a roll of an HPGL cutter ends: behind the cut, but
/// back at the origin when the person placed it by hand (Start at the
/// origin off) and the feed is not mirrored.
fn whole(s: &Session) -> End {
    let job = &s.doc().document.job;
    let plotter = s.profiles.plotter(&job.plotter_id).unwrap();
    if !job.start_at_origin && !plotter.axis.mirror_y {
        Home
    } else {
        Behind
    }
}

fn start_at_origin(s: &mut Session, on: bool) {
    run(s, "job.set_start_at_origin", json!({ "on": on }));
}

/// A session on the person's own copy of `preset` with its feed mirrored
/// or not.
fn on_edge(d: &Dirs, preset: &str, media: &str, mirrored: bool) -> Session {
    let mut s = on(d, preset, media);
    let mut p = s.profiles.plotter(preset).unwrap();
    p.id = "own-copy".into();
    p.name = "Own copy".into();
    p.axis.mirror_y = mirrored;
    s.profiles.save_user_plotter(&p, preset).unwrap();
    run(&mut s, "job.set_plotter", json!({ "id": "own-copy" }));
    s
}

/// How often the start check of `job` says that the head goes back, step by
/// step.
fn says_goes_back(job: &FrozenJob) -> Vec<usize> {
    use flatcraft_engine::jobs::check::{GOES_BACK, build};
    use flatcraft_engine::jobs::state::CheckReason;
    (0..job.steps.len())
        .map(|i| {
            let check = build(CheckReason::Start, job, "Own copy", true, i, &job.previous);
            check.info.iter().filter(|l| *l == GOES_BACK).count()
        })
        .collect()
}

/// The last command `job.preview` lists that moves the head.
fn listed_end(s: &mut Session) -> String {
    let r = run(s, "job.preview", json!({ "step": 1 }));
    let lines = r["listing"].as_array().unwrap();
    assert_eq!(r["listing_total"], lines.len());
    let moves = |c: &&str| c.starts_with("PU") || c.starts_with("PA");
    let mut commands = lines.iter().map(|l| l["command"].as_str().unwrap());
    commands.rfind(moves).unwrap().to_string()
}

/// Start at the origin off: the person placed the whole job by hand, so the
/// next one starts from the same origin, as long as the feed is not
/// mirrored.
#[test]
fn a_job_placed_by_hand_goes_back_where_the_feed_is_not_mirrored() {
    for (preset, media) in ROLLS {
        for mirrored in [false, true] {
            for start in [true, false] {
                let what = format!("{preset} {mirrored} {start}");
                let d = dirs();
                let mut s = on_edge(&d, preset, media, mirrored);
                start_at_origin(&mut s, start);
                let a = square_at(&mut s, 30.0, 40.0);
                let b = square_at(&mut s, 60.0, 80.0);
                let back = !start && !mirrored;
                let want = if back { Home } else { Behind };
                assert_eq!(want, whole(&s), "{what}");
                let says = usize::from(back);

                let job = frozen(&s, None);
                assert_eq!(ends(&s, &job), [want], "{what}");
                assert_eq!(says_goes_back(&job), [says], "{what}");
                assert_eq!(preview(&s, 1), want, "{what}");
                let listed = listed_end(&mut s);
                assert_eq!(
                    listed.trim_end_matches(';') == "PU0,0",
                    back,
                    "{what}: {listed}"
                );
                // A part has to fit the others. All of it is no part.
                let part = frozen(&s, Some(&[a]));
                assert_eq!(ends(&s, &part), [Home], "{what}");
                assert_eq!(says_goes_back(&part), [0], "{what}");
                let all = frozen(&s, Some(&[a, b]));
                assert_eq!(ends(&s, &all), [want], "{what}");
                assert_eq!(says_goes_back(&all), [says], "{what}");

                // Several steps, the sheet kept between them and not.
                let two = step_with(&mut s, b);
                for kept in [true, false] {
                    run(
                        &mut s,
                        "steps.set",
                        json!({ "id": 1, "mat_stays_loaded": kept }),
                    );
                    let first = if kept || back { Home } else { Behind };
                    let job = frozen(&s, None);
                    assert_eq!(ends(&s, &job), [first, want], "{what} {kept}");
                    assert_eq!((preview(&s, 1), preview(&s, two)), (first, want));
                    // Said once, before the first step.
                    assert_eq!(says_goes_back(&job), [says, 0], "{what} {kept}");
                }
            }
        }
    }
}

/// The head of a Silhouette goes back on every roll. On a mat it always
/// does, and nothing is said.
#[test]
fn the_line_about_going_back_is_only_for_a_roll_placed_by_hand() {
    use flatcraft_engine::jobs::check::GOES_BACK;
    let d = dirs();
    let mut s = on(&d, CAMEO, "no-mat");
    square_at(&mut s, 30.0, 40.0);
    assert_eq!(says_goes_back(&frozen(&s, None)), [0]);
    start_at_origin(&mut s, false);
    assert_eq!(says_goes_back(&frozen(&s, None)), [1]);
    run(&mut s, "job.set_media", json!({ "id": "mat-12x12" }));
    assert!(!s.doc().document.job.start_at_origin);
    assert_eq!(says_goes_back(&frozen(&s, None)), [0]);
    assert!(!GOES_BACK.contains('\u{2014}'));
}

/// An offset series without a design ends like any other job.
#[test]
fn an_offset_series_placed_by_hand_goes_back_too() {
    for mirrored in [false, true] {
        for start in [true, false] {
            let d = dirs();
            let mut s = on_edge(&d, JINKA, "roll", mirrored);
            start_at_origin(&mut s, start);
            let r = flatcraft_engine::calibrate::offset_series(&s, &[0.2, 0.25]).unwrap();
            assert_eq!(end_of(&s, &r.job.bytes), whole(&s), "{mirrored} {start}");
        }
    }
}

#[test]
fn one_step_ends_behind_the_last_cut() {
    for (preset, media) in ROLLS {
        for start_at_origin in [true, false] {
            let d = dirs();
            let mut s = on(&d, preset, media);
            run(
                &mut s,
                "job.set_start_at_origin",
                json!({ "on": start_at_origin }),
            );
            square_at(&mut s, 30.0, 40.0);
            square_at(&mut s, 90.0, 80.0);
            let job = frozen(&s, None);
            let want = whole(&s);
            assert_eq!(ends(&s, &job), [want], "{preset}");
            // The preview shows the bytes that are sent.
            assert_eq!(preview(&s, 1), want, "{preset}");
            let input = JobInput::of_step(&s, StepId(1)).unwrap();
            assert_eq!(build_input(&input).unwrap().job.bytes, bytes(&job, 0));
        }
    }
}

#[test]
fn a_mat_and_a_silhouette_roll_end_as_before() {
    let d = dirs();
    let mut s = session(&d);
    square_at(&mut s, 40.0, 40.0);
    // No built-in HPGL preset has a mat, but the person's own copy may.
    let mat = s.profiles.plotter(CAMEO).unwrap().media[0].clone();
    assert!(!mat.is_roll());
    for (preset, _) in ROLLS {
        let mut p = s.profiles.plotter(preset).unwrap();
        p.id = format!("own-{preset}");
        p.name = p.id.clone();
        p.media = vec![mat.clone()];
        s.profiles.save_user_plotter(&p, preset).unwrap();
        run(&mut s, "job.set_plotter", json!({ "id": p.id }));
        run(&mut s, "job.set_media", json!({ "id": mat.id }));
        assert_eq!(ends(&s, &frozen(&s, None)), [Home], "{preset}");
        assert_eq!(preview(&s, 1), Home, "{preset}");
    }
    file_output_writes(&mut s, CAMEO);
    run(&mut s, "job.set_plotter", json!({ "id": CAMEO }));
    for media in ["no-mat", "mat-12x12"] {
        run(&mut s, "job.set_media", json!({ "id": media }));
        let job = frozen(&s, None);
        let b = bytes(&job, 0);
        assert!(b.ends_with(b"\x03H\x03"), "{media}");
        assert!(!b.windows(3).any(|w| w == b"SO0"), "{media}");
    }
}

#[test]
fn a_step_goes_back_when_the_next_one_is_cut_on_the_same_sheet() {
    for (preset, media) in ROLLS {
        let d = dirs();
        let mut s = on(&d, preset, media);
        square_at(&mut s, 30.0, 40.0);
        let b = square_at(&mut s, 60.0, 80.0);
        let two = step_with(&mut s, b);
        assert_eq!(ends(&s, &frozen(&s, None)), [Home, Behind], "{preset}");
        assert_eq!((preview(&s, 1), preview(&s, two)), (Home, Behind));

        // The sheet comes out between them.
        let set = |s: &mut Session, id: u64, mut v: serde_json::Value| {
            v["id"] = json!(id);
            run(s, "steps.set", v);
        };
        set(&mut s, 1, json!({ "mat_stays_loaded": false }));
        assert_eq!(ends(&s, &frozen(&s, None)), [Behind, Behind], "{preset}");
        assert_eq!(preview(&s, 1), Behind);
        set(&mut s, 1, json!({ "mat_stays_loaded": true }));
        assert_eq!(ends(&s, &frozen(&s, None)), [Home, Behind], "{preset}");

        // Another colour changes nothing while the sheet stays in: the
        // person is told to leave it in the machine.
        set(&mut s, 1, json!({ "material_colour": "#FF0000" }));
        set(&mut s, two, json!({ "material_colour": "#0000FF" }));
        assert_eq!(ends(&s, &frozen(&s, None)), [Home, Behind], "{preset}");
        assert_eq!(preview(&s, 1), Home, "{preset}");
        // Neither does another material.
        set(
            &mut s,
            two,
            json!({ "material_id": "cardstock-heavy", "speed": 5, "force": 10, "passes": 1 }),
        );
        assert_eq!(ends(&s, &frozen(&s, None)), [Home, Behind], "{preset}");
        assert_eq!(preview(&s, 1), Home, "{preset}");
    }
}

#[test]
fn a_next_step_with_nothing_to_cut_does_not_count() {
    let d = dirs();
    let mut s = on(&d, JINKA, "roll");
    square_at(&mut s, 30.0, 40.0);
    let b = square_at(&mut s, 60.0, 80.0);
    step_with(&mut s, b);
    run(
        &mut s,
        "object.set_visible",
        json!({ "ids": [b], "visible": false }),
    );
    assert_eq!(ends(&s, &frozen(&s, None)), [Behind]);
    assert_eq!(preview(&s, 1), Behind);
}

#[test]
fn a_part_of_a_job_goes_back_and_the_whole_does_not() {
    for (preset, media) in ROLLS {
        for start_at_origin in [true, false] {
            let d = dirs();
            let mut s = on(&d, preset, media);
            run(
                &mut s,
                "job.set_start_at_origin",
                json!({ "on": start_at_origin }),
            );
            let a = square_at(&mut s, 30.0, 40.0);
            let b = square_at(&mut s, 60.0, 80.0);
            for part in [a, b] {
                assert_eq!(ends(&s, &frozen(&s, Some(&[part]))), [Home], "{preset}");
            }
            // All of it, picked by hand, is no part.
            assert_eq!(
                ends(&s, &frozen(&s, Some(&[a, b]))),
                [whole(&s)],
                "{preset}"
            );
        }
    }
}

#[test]
fn a_part_of_a_job_that_is_too_large_ends_behind_its_cut() {
    let d = dirs();
    let mut s = on(&d, JINKA, "roll");
    run(&mut s, "job.set_roll_width", json!({ "width_mm": 200 }));
    let a = square_at(&mut s, 30.0, 40.0);
    square_at(&mut s, 500.0, 80.0);
    let job = frozen(&s, Some(&[a]));
    assert!(job.on_its_own);
    assert_eq!(ends(&s, &job), [Behind]);
}

/// The runs of a force ladder are cut on one sheet: only the last one ends
/// behind the cut.
#[test]
fn a_force_ladder_goes_back_until_its_last_run() {
    let d = dirs();
    let mut s = on(&d, "vevor-sk-720t", "roll");
    run(
        &mut s,
        "tools.test_patterns",
        json!({ "tests": ["peel", "force_ladder"] }),
    );
    let job = frozen(&s, None);
    assert!(job.steps.len() > 2, "{}", job.steps.len());
    let ends = ends(&s, &job);
    let (last, before) = ends.split_last().unwrap();
    assert_eq!(*last, Behind);
    assert!(before.iter().all(|e| *e == Home), "{ends:?}");
}

/// The series lies beside the design, so the design still fits after it.
/// Without a design nothing has to fit it.
#[test]
fn an_offset_series_goes_back_when_the_document_has_something_to_cut() {
    let series = |s: &Session| {
        let r = flatcraft_engine::calibrate::offset_series(s, &[0.2, 0.25]).unwrap();
        end_of(s, &r.job.bytes)
    };
    for start_at_origin in [true, false] {
        let d = dirs();
        let mut s = on(&d, JINKA, "roll");
        run(
            &mut s,
            "job.set_start_at_origin",
            json!({ "on": start_at_origin }),
        );
        assert_eq!(series(&s), Behind);
        let a = square_at(&mut s, 30.0, 40.0);
        assert_eq!(series(&s), Home);
        // Also when only a later step has something to cut.
        step_with(&mut s, a);
        assert_eq!(series(&s), Home);
        run(
            &mut s,
            "object.set_visible",
            json!({ "ids": [a], "visible": false }),
        );
        assert_eq!(series(&s), Behind);
    }
}

/// Each colour is another sheet: every step ends in front.
#[test]
fn split_by_colour_ends_behind_every_cut() {
    let d = dirs();
    let mut s = on(&d, JINKA, "roll");
    let id = import_svg(
        &mut s,
        "squares",
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="60mm" height="20mm" viewBox="0 0 60 20"><path d="M0 0h20v20h-20Z" fill="#FF0000"/><path d="M40 0h20v20h-20Z" fill="#0000FF"/></svg>"##,
    );
    run(&mut s, "object.split_by_colour", json!({ "ids": [id] }));
    let steps = &s.doc().document.job.steps;
    assert!(steps.len() >= 2 && !steps[0].mat_stays_loaded, "{steps:?}");
    let ends = ends(&s, &frozen(&s, None));
    assert_eq!(ends, [Behind, Behind]);
}

/// Everything that changes what is written: a scale, a pen, passes and weed
/// lines. `end_of` finds the furthest feed in the bytes.
#[test]
fn a_scale_a_pen_passes_and_weed_lines_end_behind_the_furthest_cut() {
    for (preset, media) in ROLLS {
        for scale in [0.98, 1.02, 1.5] {
            let d = dirs();
            let mut s = on(&d, preset, media);
            let mut p = s.profiles.plotter(preset).unwrap();
            p.id = "own-copy".into();
            p.name = "Own copy".into();
            (p.scale_x, p.scale_y) = (scale, scale);
            s.profiles.save_user_plotter(&p, preset).unwrap();
            run(&mut s, "job.set_plotter", json!({ "id": "own-copy" }));
            square_at(&mut s, 30.0, 40.0);
            assert_eq!(ends(&s, &frozen(&s, None)), [Behind], "{preset} {scale}");
        }
        let d = dirs();
        let mut s = on(&d, preset, media);
        square_at(&mut s, 30.0, 40.0);
        let plain = bytes(&frozen(&s, None), 0).len();
        run(&mut s, "job.set_overrides", json!({ "passes": 3 }));
        let job = frozen(&s, None);
        assert!(bytes(&job, 0).len() > 2 * plain, "{preset}");
        assert_eq!(ends(&s, &job), [Behind], "{preset}: passes");
        run(&mut s, "job.set_overrides", json!({ "passes": 1 }));
        run(
            &mut s,
            "job.set_weeding",
            json!({ "box": false, "margin_mm": 8, "lines": "both", "spacing_mm": 10 }),
        );
        let job = frozen(&s, None);
        let kinds = &job.steps[0].result.as_ref().unwrap().plan.toolpaths;
        let lines = kinds
            .iter()
            .filter(|t| t.kind == flatcraft_path::ToolpathKind::Weed);
        assert!(lines.count() > 0, "{preset}");
        assert_eq!(ends(&s, &job), [Behind], "{preset}: weed lines");

        let d = dirs();
        let mut s = on(&d, preset, media);
        square_at(&mut s, 30.0, 40.0);
        run(&mut s, "steps.set", json!({ "id": 1, "tool": "pen" }));
        assert_eq!(ends(&s, &frozen(&s, None)), [Behind], "{preset}: a pen");
    }
}

/// With the feed block switched on a Silhouette job on a roll passes the
/// check a send makes, and on a mat nothing changes.
#[test]
fn a_silhouette_job_with_the_switch_on_ends_with_the_feed_block() {
    use flatcraft_device::JobEnd;
    use flatcraft_device::gpgl::CheckedJob;
    for (media, block) in [("no-mat", true), ("mat-12x12", false)] {
        let d = dirs();
        let mut s = on(&d, CAMEO, media);
        square_at(&mut s, 40.0, 40.0);
        let input = JobInput::of_step(&s, StepId(1)).unwrap();
        assert_eq!(input.end, JobEnd::Origin, "switched off");
        let before = build_input(&input).unwrap().job;
        let after = build_input(&input.ending(JobEnd::BehindLastCut))
            .unwrap()
            .job;
        assert_eq!(after != before, block, "{media}");
        let facts = |job| CheckedJob::check(job).unwrap().facts(false).unwrap();
        let [_, far] = facts(before.clone()).y;
        if block {
            let body = before.bytes.strip_suffix(b"H\x03").unwrap();
            let end = format!("L0\x03\\0,0\x03M{far},0\x03SO0\x03FN0\x03TB50,0\x03");
            assert_eq!(after.bytes, [body, end.as_bytes()].concat());
        }
        assert_eq!(facts(after), facts(before));
    }
}
