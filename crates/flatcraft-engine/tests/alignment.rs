//! The alignment cut in real jobs: a short cut in the waste that turns a
//! blade FlatCraft steers before the first path of each blade step. It never
//! touches anything the person keeps, whichever step, object or copy of the
//! document that is and whether or not this job cuts it.

mod common;

use std::collections::BTreeSet;

use common::{dirs, run, session};
use flatcraft_core::document::ObjectId;
use flatcraft_engine::job::{self, JobInput, JobResult, NO_ROOM_TO_ALIGN};
use flatcraft_engine::jobs::{FrozenJob, freeze};
use flatcraft_engine::session::Session;
use flatcraft_path::{Alignment, ToolpathKind};
use kurbo::{Point, Rect};
use serde_json::{Value, json};

const D: f64 = 0.45;

fn host(from: &str, more: &str) -> (common::Dirs, Session) {
    let d = dirs();
    let dir = d.config.path().join("plotters");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("mine.toml"),
        format!("id = \"mine\"\nname = \"mine\"\ninherits = \"{from}\"\nknife_compensation = {{ Host = {{ offset_mm = {D}, pivot_threshold_deg = 0.0 }} }}\nblade_offset_mm = {D}\n{more}"),
    )
    .unwrap();
    let mut s = session(&d);
    run(&mut s, "job.set_plotter", json!({ "id": "mine" }));
    s.machines.list[0].profile_id = "mine".into();
    (d, s)
}

fn cameo() -> (common::Dirs, Session) {
    host("file-output-gpgl-cameo2", "")
}

/// The lines `path` in mat mm as an object.
fn draw(s: &mut Session, name: &str, path: &str) -> u64 {
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="300mm" height="300mm" viewBox="0 0 300 300"><path fill="none" stroke="black" stroke-width="0.1" d="{path}"/></svg>"#
    );
    common::import_svg(s, name, &svg)
}

fn ring(r: Rect) -> String {
    format!("M{} {}H{}V{}H{}Z", r.x0, r.y0, r.x1, r.y1, r.x0)
}

/// Puts `objects` into a new last step.
fn step(s: &mut Session, tool: &str, objects: &[u64]) -> u64 {
    let last = s.doc().document.job.steps.last().unwrap().id.0;
    let id = run(s, "steps.add", json!({ "tool": tool, "after": last }))["id"]
        .as_u64()
        .unwrap();
    run(s, "object.set_step", json!({ "ids": objects, "step": id }));
    id
}

fn set(s: &mut Session, step: u64, mut what: Value) {
    what["id"] = json!(step);
    run(s, "steps.set", what);
}

fn frozen(s: &Session, only: Option<&[u64]>) -> FrozenJob {
    let ids: Option<BTreeSet<ObjectId>> =
        only.map(|ids| ids.iter().map(|i| ObjectId(*i)).collect());
    let m = s.machines.list[0].clone();
    let knife = flatcraft_engine::commands::knife_for(&s.profiles, &m.profile_id);
    freeze(s, s.doc().id(), &m, None, ids.as_ref().map(|i| (i, knife)))
        .unwrap_or_else(|e| panic!("freeze failed: {e}"))
}

fn plans(job: &FrozenJob) -> Vec<&JobResult> {
    job.steps
        .iter()
        .map(|s| s.result.as_deref().expect("a built step"))
        .collect()
}

/// The alignment cut of `r`, which must be its first path and its only one.
fn cut(r: &JobResult) -> Option<[Point; 2]> {
    let of = |t: &&flatcraft_path::Toolpath| t.kind == ToolpathKind::Alignment;
    let n = r.plan.toolpaths.iter().filter(of).count();
    assert_eq!(n, usize::from(r.plan.alignment == Alignment::Cut));
    let first = r.plan.toolpaths.first().filter(of)?;
    Some([first.points[0], first.points[1]])
}

/// How near the cut comes to `other`, mm.
fn apart([a, b]: [Point; 2], other: &[Point]) -> f64 {
    use kurbo::{Line, ParamCurveNearest};
    let lines: Vec<Line> = other.windows(2).map(|w| Line::new(w[0], w[1])).collect();
    (0..=80)
        .map(|k| a.lerp(b, f64::from(k) / 80.0))
        .flat_map(|p| lines.iter().map(move |l| l.nearest(p, 0.0).distance_sq))
        .fold(f64::INFINITY, f64::min)
        .sqrt()
}

/// The cut of `r` stays clear of all lines of `plans` and out of `keep`.
fn check(what: &str, r: &JobResult, plans: &[&JobResult], keep: &[Rect]) -> [Point; 2] {
    let ends = cut(r).unwrap_or_else(|| panic!("{what}: no cut"));
    for p in plans {
        for t in &p.plan.toolpaths {
            if t.kind != ToolpathKind::Alignment {
                let mm = apart(ends, &t.points);
                assert!(mm >= 1.0 + D, "{what}: {mm} mm from {:?}", t.source);
            }
        }
    }
    for k in keep {
        for i in 0..=80 {
            let p = ends[0].lerp(ends[1], f64::from(i) / 80.0);
            let beside = (k.x0 - p.x).max(p.x - k.x1).max(0.0);
            let above = (k.y0 - p.y).max(p.y - k.y1).max(0.0);
            assert!(beside.hypot(above) >= 1.0 + D, "{what}: {p:?} at {k:?}");
        }
    }
    ends
}

fn built(s: &Session) -> JobResult {
    job::build_input(&JobInput::of(s).unwrap()).unwrap()
}

/// A card near the corner of the sheet: the waste beside it is too narrow
/// for the cut on two sides, so a wrong answer lies inside it.
const CARD: Rect = Rect::new(5.0, 5.0, 90.0, 59.0);

#[test]
fn a_dashed_outline_holds_its_card() {
    for style in ["cut", "tear_off", "dashed", "fold"] {
        // The card and its outline in the same step.
        let (_d, mut s) = cameo();
        let card = draw(&mut s, "card", &ring(CARD));
        run(
            &mut s,
            "object.set_line_style",
            json!({ "ids": [card], "style": style }),
        );
        let r = built(&s);
        if cut(&r).is_some() {
            check(style, &r, &[&r], &[CARD]);
        } else {
            assert!(r.warnings.contains(&NO_ROOM_TO_ALIGN.to_string()));
        }

        // Only the text on it in this step.
        let text = draw(&mut s, "text", "M20 20H40V30H20Z");
        step(&mut s, "blade", &[text]);
        let job = frozen(&s, None);
        let plans = plans(&job);
        assert_eq!(plans.len(), 2);
        assert_eq!(cut(plans[1]), None, "{style}: only the card is near");
        if cut(plans[0]).is_some() {
            check(style, plans[0], &plans, &[CARD]);
        }

        // With room beside it there is a cut, outside the card.
        let (_d, mut s) = cameo();
        let far = CARD + kurbo::Vec2::new(60.0, 60.0);
        let card = draw(&mut s, "card", &ring(far));
        run(
            &mut s,
            "object.set_line_style",
            json!({ "ids": [card], "style": style }),
        );
        let r = built(&s);
        check(style, &r, &[&r], &[far]);
    }
}

#[test]
fn an_outline_of_four_lines_holds_its_card() {
    for gap in [0.0, 0.5] {
        for objects in [1, 4] {
            for styled in [false, true] {
                let (_d, mut s) = cameo();
                let c = CARD;
                let sides = [
                    format!("M{} {}H{}", c.x0, c.y0, c.x1 - gap),
                    format!("M{} {}V{}", c.x1, c.y0, c.y1 - gap),
                    format!("M{} {}H{}", c.x1, c.y1, c.x0 + gap),
                    format!("M{} {}V{}", c.x0, c.y1, c.y0 + gap),
                ];
                let ids: Vec<u64> = if objects == 1 {
                    vec![draw(&mut s, "card", &sides.concat())]
                } else {
                    sides.iter().map(|l| draw(&mut s, "side", l)).collect()
                };
                if styled {
                    let last = [ids[ids.len() - 1]];
                    run(
                        &mut s,
                        "object.set_line_style",
                        json!({ "ids": last, "style": "fold" }),
                    );
                }
                let what = format!("gap {gap}, {objects} objects, styled {styled}");
                let r = built(&s);
                if cut(&r).is_some() {
                    check(&what, &r, &[&r], &[CARD]);
                }
                // One side is scored in a step of its own.
                if objects == 4 {
                    step(&mut s, "blade", &ids[3..]);
                    let job = frozen(&s, None);
                    let plans = plans(&job);
                    for p in &plans {
                        if cut(p).is_some() {
                            check(&what, p, &plans, &[CARD]);
                        }
                    }
                }
            }
        }
    }
}

/// A sticker's inner lines are cut lightly, its outline deep, in both
/// orders: neither step scratches the sticker.
#[test]
fn no_step_scratches_the_piece_of_another() {
    let sticker = Rect::new(60.0, 60.0, 100.0, 100.0);
    let inner = Rect::new(75.0, 75.0, 85.0, 85.0);
    for (first, second) in [(inner, sticker), (sticker, inner)] {
        for tools in [["blade", "blade"], ["pen", "blade"], ["blade", "pen"]] {
            let (_d, mut s) = cameo();
            draw(&mut s, "one", &ring(first));
            let two = draw(&mut s, "two", &ring(second));
            step(&mut s, tools[1], &[two]);
            if tools[0] == "pen" {
                let id = s.doc().document.job.steps[0].id.0;
                set(&mut s, id.into(), json!({ "tool": "pen" }));
            }
            let job = frozen(&s, None);
            let plans = plans(&job);
            for (i, tool) in tools.iter().enumerate() {
                let what = format!("{first:?} {tools:?} step {i}");
                let own = [first, second][i];
                if *tool == "pen" {
                    assert_eq!(cut(plans[i]), None, "{what}");
                    assert_eq!(plans[i].plan.alignment, Alignment::NotAsked);
                } else if own == inner {
                    // The sticker is 15 mm wider all round: the nearest
                    // waste is out of reach, or beyond its outline.
                    if cut(plans[i]).is_some() {
                        check(&what, plans[i], &plans, &[sticker]);
                    }
                } else {
                    check(&what, plans[i], &plans, &[sticker]);
                }
            }
        }
    }
}

#[test]
fn every_blade_step_turns_the_blade() {
    let (_d, mut s) = cameo();
    draw(&mut s, "a", &ring(Rect::new(40.0, 40.0, 60.0, 60.0)));
    let b = draw(&mut s, "b", &ring(Rect::new(140.0, 40.0, 160.0, 60.0)));
    let pen = draw(&mut s, "c", &ring(Rect::new(40.0, 140.0, 60.0, 160.0)));
    step(&mut s, "blade", &[b]);
    step(&mut s, "pen", &[pen]);
    let job = frozen(&s, None);
    let plans = plans(&job);
    let listed = |r: &JobResult| {
        let notes = r.job.listing.iter();
        notes.filter(|l| l.note == "alignment stroke").count()
    };
    for (i, r) in plans.iter().enumerate() {
        assert_eq!(cut(r).is_some(), i < 2, "step {i}");
        assert_eq!(listed(r) > 0, i < 2, "step {i}");
        assert_eq!(
            r.toolpaths_cut(),
            1,
            "step {i}: a cut in the waste is no path"
        );
    }
    // The preview shows each step as it is sent.
    for (i, id) in s.doc().document.job.steps.clone().iter().enumerate() {
        let shown = job::build_input(&JobInput::of_step(&s, id.id).unwrap()).unwrap();
        assert_eq!(shown.job.bytes, plans[i].job.bytes, "step {i}");
        assert_eq!(shown.plan.toolpaths, plans[i].plan.toolpaths, "step {i}");
    }
}

/// Two red and blue layers of one picture lie over each other in the
/// document, and on sheets of their own on the mat.
#[test]
fn another_sheet_is_not_counted() {
    let red = Rect::new(60.0, 60.0, 80.0, 80.0);
    // Everything near the red shape is blue.
    let blue = Rect::new(20.0, 20.0, 120.0, 120.0);
    let mut seen = Vec::new();
    for (mat_out, colours, material) in [
        (false, None, None),
        (true, None, None),
        (false, Some(("#ff0000", "#0000ff")), None),
        (true, Some(("#ff0000", "#0000ff")), None),
        (true, Some(("#ff0000", "#ff0000")), None),
        (false, None, Some("cardstock-heavy")),
        (true, None, Some("cardstock-heavy")),
    ] {
        let (_d, mut s) = cameo();
        draw(&mut s, "red", &ring(red));
        let b = draw(&mut s, "blue", &ring(blue));
        let two = step(&mut s, "blade", &[b]);
        let one = u64::from(s.doc().document.job.steps[0].id.0);
        set(&mut s, one, json!({ "mat_stays_loaded": !mat_out }));
        if let Some((x, y)) = colours {
            set(&mut s, one, json!({ "material_colour": x }));
            set(&mut s, two, json!({ "material_colour": y }));
        }
        if let Some(m) = material {
            set(&mut s, two, json!({ "material_id": m }));
        }
        let job = frozen(&s, None);
        let plans = plans(&job);
        seen.push(cut(plans[0]).is_some());
        assert_eq!(
            plans[0].warnings.contains(&NO_ROOM_TO_ALIGN.to_string()),
            !seen[seen.len() - 1]
        );
    }
    // Only another sheet and the mat taken out together are certain.
    assert_eq!(seen, [false, false, false, true, false, false, true]);
}

/// What a job leaves out may be cut already.
#[test]
fn what_the_job_leaves_out_counts() {
    let small = Rect::new(60.0, 60.0, 80.0, 80.0);
    let big = Rect::new(20.0, 20.0, 120.0, 120.0);
    let leave = |s: &mut Session, id: u64, how: &str| {
        let o = s.doc_mut().document.get_mut(ObjectId(id)).unwrap();
        match how {
            "hidden" => o.visible = false,
            "skipped" => o.cut_enabled = false,
            "cut alone" => o.cut_alone = true,
            _ => {}
        }
    };
    for how in ["hidden", "skipped", "cut alone", "not selected"] {
        for own_step in [false, true] {
            let what = format!("{how}, in a step of its own {own_step}");
            let (_d, mut s) = cameo();
            let a = draw(&mut s, "small", &ring(small));
            let b = draw(&mut s, "big", &ring(big));
            if own_step {
                step(&mut s, "blade", &[b]);
            }
            leave(&mut s, b, how);
            let job = frozen(&s, (how == "not selected").then_some(&[a][..]));
            let plans = plans(&job);
            assert_eq!(plans.len(), 1, "{what}");
            assert_eq!(cut(plans[0]), None, "{what}");
            assert!(
                plans[0].warnings.contains(&NO_ROOM_TO_ALIGN.to_string()),
                "{what}"
            );
            // Farther away it only moves the cut.
            let (_d, mut s) = cameo();
            let a = draw(&mut s, "small", &ring(small));
            let free = cut(&built(&s)).unwrap();
            let there = Rect::from_points(free[0], free[1]).inflate(3.0, 3.0);
            let b = draw(&mut s, "in the way", &ring(there));
            if own_step {
                step(&mut s, "blade", &[b]);
            }
            leave(&mut s, b, how);
            let job = frozen(&s, (how == "not selected").then_some(&[a][..]));
            let r = job.steps[0].result.as_deref().unwrap();
            check(&what, r, &[r], &[there, small]);
        }
    }
}

#[test]
fn no_room_says_so_once() {
    let (_d, mut s) = cameo();
    draw(&mut s, "part", &ring(Rect::new(60.0, 60.0, 80.0, 80.0)));
    let around = draw(&mut s, "around", &ring(Rect::new(1.0, 1.0, 299.0, 299.0)));
    s.doc_mut()
        .document
        .get_mut(ObjectId(around))
        .unwrap()
        .visible = false;
    let r = built(&s);
    assert_eq!(r.plan.alignment, Alignment::NoRoom);
    assert_eq!(cut(&r), None);
    let said = r.warnings.iter().filter(|w| *w == NO_ROOM_TO_ALIGN);
    assert_eq!(said.count(), 1, "{:?}", r.warnings);
    // Nothing is wrong with the job: only the hidden object is worth a word.
    assert_eq!((r.warnings.len(), r.choice_warnings), (2, 1));
    assert_eq!(r.problem_warnings(), 0);
    let quiet: Vec<bool> = (0..=2).map(|i| r.is_quiet(i)).collect();
    assert_eq!(quiet, [false, true, false]);

    // The rest of the job is the one with a cut, without that cut.
    s.doc_mut().document.objects.pop();
    let with = built(&s);
    assert!(cut(&with).is_some());
    assert!(!with.warnings.contains(&NO_ROOM_TO_ALIGN.to_string()));
    assert_eq!(with.toolpaths_cut(), r.toolpaths_cut());
    let points = |r: &JobResult| -> Vec<Vec<Point>> {
        let design = r.plan.toolpaths.iter();
        design
            .filter(|t| t.kind == ToolpathKind::Cut)
            .map(|t| t.points.clone())
            .collect()
    };
    assert_eq!(points(&with), points(&r));
}

/// A mirrored cut, a scaled preset and rolls: the cut lies beside the shapes
/// where they are really cut, and on the medium.
#[test]
fn the_cut_stays_on_the_medium() {
    let near_edge = Rect::new(8.0, 13.0, 18.0, 23.0);
    let other = Rect::new(28.0, 13.0, 38.0, 23.0);
    for (from, more, media, mirror) in [
        ("file-output-gpgl-cameo2", "", None, "layout"),
        ("file-output-gpgl-cameo2", "", None, "each_group"),
        (
            "file-output-gpgl-cameo2",
            "scale_x = 1.02\nscale_y = 0.97\naxis = { mirror_x = true, mirror_y = false }\n",
            None,
            "off",
        ),
        ("file-output-gpgl-cameo2", "", Some("no-mat"), "off"),
        ("jinka-xl-pro-1351", "", Some("roll"), "off"),
        ("file-output-hpgl", "", None, "layout"),
    ] {
        let what = format!("{from} {more} {media:?} {mirror}");
        let (_d, mut s) = host(from, more);
        if let Some(m) = media {
            run(&mut s, "job.set_media", json!({ "id": m }));
        }
        draw(&mut s, "a", &ring(near_edge));
        let b = draw(&mut s, "b", &ring(other));
        step(&mut s, "blade", &[b]);
        run(&mut s, "job.set_mirror", json!({ "mirror": mirror }));
        let job = frozen(&s, None);
        let plans = plans(&job);
        let mut found = 0;
        for r in &plans {
            let boxes: Vec<Rect> = plans
                .iter()
                .map(|p| {
                    let b = flatcraft_engine::jobs::Bounds::of_plan(&p.plan).unwrap();
                    Rect::new(b.x0, b.y0, b.x1, b.y1)
                })
                .collect();
            if cut(r).is_none() {
                continue;
            }
            found += 1;
            let ends = check(&what, r, &plans, &boxes);
            // A job off the medium is refused before it gets here.
            let g = &r.media.grid;
            for p in ends {
                assert!(p.x > 1.0 && p.x < g.width_mm - 1.0, "{what}: {p:?}");
                assert!(p.y > 1.0 && p.y < g.height_mm - 1.0, "{what}: {p:?}");
            }
        }
        assert!(found > 0, "{what}: no cut at all");
    }
}

/// The other steps count where the mirrored cut puts them, not where the
/// document shows them.
#[test]
fn a_mirrored_cut_sees_the_other_steps_mirrored() {
    let mut found = 0;
    for mirror in ["layout", "each_group"] {
        for (dx, dy) in [
            (-8, 0),
            (-8, -8),
            (0, -8),
            (12, -8),
            (12, 0),
            (12, 12),
            (0, 12),
            (-8, 12),
        ] {
            let (_d, mut s) = cameo();
            let a = Rect::new(60.0, 60.0, 70.0, 70.0);
            draw(&mut s, "a", &ring(a));
            // Not symmetric, so its mirror image lies elsewhere.
            let at = Point::new(60.0 + f64::from(dx), 60.0 + f64::from(dy));
            let b = format!("M{} {}h2v6h4v0.5h-6Z M{} 30h30v5h-30Z", at.x, at.y, at.x);
            let b = draw(&mut s, "b", &b);
            step(&mut s, "blade", &[b]);
            run(&mut s, "job.set_mirror", json!({ "mirror": mirror }));
            let job = frozen(&s, None);
            let plans = plans(&job);
            for r in &plans {
                assert!(r.cut_mirror.is_some());
                if cut(r).is_some() {
                    found += 1;
                    check(&format!("{mirror} {dx} {dy}"), r, &plans, &[]);
                }
            }
        }
    }
    assert!(found > 16, "{found}");
}

/// Passes, a weed box and a force ladder: one cut per run, clear of all.
#[test]
fn passes_weeds_and_ladders_have_one_cut_each() {
    let (_d, mut s) = cameo();
    draw(&mut s, "a", &ring(Rect::new(60.0, 60.0, 80.0, 80.0)));
    run(&mut s, "job.set_overrides", json!({ "passes": 3 }));
    run(
        &mut s,
        "job.set_weeding",
        json!({ "box": true, "margin_mm": 8.0, "lines": "both", "spacing_mm": 10.0 }),
    );
    let r = built(&s);
    if cut(&r).is_some() {
        check("weeds", &r, &[&r], &[]);
    }
    // The weeds of another step count too.
    let b = draw(&mut s, "b", &ring(Rect::new(120.0, 60.0, 140.0, 80.0)));
    let two = step(&mut s, "blade", &[b]);
    set(
        &mut s,
        two,
        json!({ "weed": { "box": false, "lines": "off" } }),
    );
    let job = frozen(&s, None);
    let steps = plans(&job);
    assert!(
        steps[0]
            .plan
            .toolpaths
            .iter()
            .any(|t| t.kind == ToolpathKind::Weed)
    );
    check("the step beside the weeds", steps[1], &steps, &[]);

    let (_d, mut s) = cameo();
    run(
        &mut s,
        "tools.test_patterns",
        json!({ "tests": ["peel", "force_ladder"] }),
    );
    let job = frozen(&s, None);
    let steps = plans(&job);
    assert!(steps.len() > 2, "{}", steps.len());
    for (i, r) in steps.iter().enumerate() {
        if cut(r).is_some() {
            check(&format!("ladder run {i}"), r, &steps, &[]);
        }
    }
}

/// Firmware, no compensation and a pen: nothing of this, whatever lies on
/// the sheet.
#[test]
fn only_a_steered_blade_gets_a_cut() {
    for knife in ["{ Firmware = { fc = 18 } }", "\"None\""] {
        let d = dirs();
        let dir = d.config.path().join("plotters");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("mine.toml"),
            format!("id = \"mine\"\nname = \"mine\"\ninherits = \"file-output-gpgl-cameo2\"\nknife_compensation = {knife}\n"),
        )
        .unwrap();
        let mut s = session(&d);
        run(&mut s, "job.set_plotter", json!({ "id": "mine" }));
        draw(&mut s, "a", &ring(CARD));
        let r = built(&s);
        assert_eq!(r.plan.alignment, Alignment::NotAsked, "{knife}");
        assert_eq!(cut(&r), None);
        assert!(!r.warnings.contains(&NO_ROOM_TO_ALIGN.to_string()));
    }
}
