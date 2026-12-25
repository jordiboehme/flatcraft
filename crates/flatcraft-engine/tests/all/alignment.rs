//! The alignment cut in real jobs: a short cut in the waste that turns a
//! blade FlatCraft steers before the first path of each blade step. It never
//! touches anything the person keeps, whichever step, object or copy of the
//! document that is and whether or not this job cuts it.

use crate::common;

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
        assert_eq!(cut(&r), None, "{style}: no room beside the card");
        assert!(r.warnings.contains(&NO_ROOM_TO_ALIGN.to_string()));

        // Only the text on it in this step.
        let text = draw(&mut s, "text", "M20 20H40V30H20Z");
        step(&mut s, "blade", &[text]);
        let job = frozen(&s, None);
        let plans = plans(&job);
        assert_eq!(plans.len(), 2);
        assert_eq!(cut(plans[0]), None, "{style}: no room beside the card");
        assert_eq!(cut(plans[1]), None, "{style}: only the card is near");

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
    // Near the corner of the sheet there is no room beside the card, and in
    // the middle there is.
    for (c, room) in [(CARD, false), (CARD + kurbo::Vec2::new(60.0, 60.0), true)] {
        for gap in [0.0, 0.5] {
            for (objects, styled) in [(1, false), (1, true), (4, false), (4, true)] {
                let (_d, mut s) = cameo();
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
                    let fold = json!({ "ids": last, "style": "fold" });
                    run(&mut s, "object.set_line_style", fold);
                }
                // One side is scored in a step of its own.
                if objects == 4 {
                    step(&mut s, "blade", &ids[3..]);
                }
                let job = frozen(&s, None);
                let plans = plans(&job);
                for (i, p) in plans.iter().enumerate() {
                    let what = format!(
                        "gap {gap}, {objects} objects, styled {styled}, room {room}, step {i}"
                    );
                    if room {
                        check(&what, p, &plans, &[c]);
                    } else {
                        assert_eq!(cut(p), None, "{what}");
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
                    // The sticker is 15 mm wider all round: the nearest waste
                    // is beyond its outline.
                    check(&what, plans[i], &plans, &[sticker]);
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
        notes.filter(|l| l.note == "warm-up cut").count()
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
    // Only the mat taken out, together with another colour or another
    // material, is certain.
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
        let mut found = Vec::new();
        for r in &plans {
            found.push(cut(r).is_some());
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
            let ends = check(&what, r, &plans, &boxes);
            // A job off the medium is refused before it gets here.
            let g = &r.media.grid;
            for p in ends {
                assert!(p.x > 1.0 && p.x < g.width_mm - 1.0, "{what}: {p:?}");
                assert!(p.y > 1.0 && p.y < g.height_mm - 1.0, "{what}: {p:?}");
            }
        }
        assert_eq!(found, [true, true], "{what}");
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
                found += 1;
                check(&format!("{mirror} {dx} {dy}"), r, &plans, &[]);
            }
        }
    }
    assert_eq!(found, 32);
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
    check("weeds", &r, &[&r], &[]);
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
        check(&format!("ladder run {i}"), r, &steps, &[]);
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

/// Whether `p` lies in the polygon `ring`.
fn inside(p: Point, ring: &[Point]) -> bool {
    let edges = ring.iter().zip(ring.iter().cycle().skip(1));
    let crossed = edges.filter(|(a, b)| {
        (a.y > p.y) != (b.y > p.y) && p.x < a.x + (b.x - a.x) * (p.y - a.y) / (b.y - a.y)
    });
    crossed.count() % 2 == 1
}

fn corners(r: Rect) -> Vec<Point> {
    vec![
        Point::new(r.x0, r.y0),
        Point::new(r.x1, r.y0),
        Point::new(r.x1, r.y1),
        Point::new(r.x0, r.y1),
    ]
}

/// Which steps of a drawing have a cut: each part is the lines of one object,
/// their style and the step they are in. A cut near a line fails, and one in
/// a piece of `keep` goes to `bad`.
fn drawing(
    bad: &mut Vec<String>,
    what: &str,
    parts: &[(&str, &str, usize)],
    keep: &[Vec<Point>],
) -> Vec<bool> {
    let (_d, mut s) = cameo();
    let mut steps: Vec<Vec<u64>> = Vec::new();
    for (lines, style, at) in parts {
        let id = draw(&mut s, "part", lines);
        let line = json!({ "ids": [id], "style": style });
        run(&mut s, "object.set_line_style", line);
        steps.resize(steps.len().max(at + 1), Vec::new());
        steps[*at].push(id);
    }
    for ids in &steps[1..] {
        step(&mut s, "blade", ids);
    }
    let job = frozen(&s, None);
    let plans = plans(&job);
    let found = plans.iter().map(|r| {
        let Some(ends) = cut(r) else {
            return false;
        };
        check(what, r, &plans, &[]);
        let mut along = (0..=80).map(|i| ends[0].lerp(ends[1], f64::from(i) / 80.0));
        if let Some(p) = along.find(|p| keep.iter().any(|k| inside(*p, k))) {
            bad.push(format!("{what}: {p:?}"));
        }
        true
    });
    found.collect()
}

/// Long lines that cross: a card cut out with a ruler, business cards, and
/// lines that end on each other.
#[test]
fn a_card_of_crossing_lines_is_never_cut_into() {
    let mut bad = Vec::new();
    let frame = |c: Rect, over: f64| {
        let (a, b) = ((c.x0 - over).max(0.6), (c.y0 - over).max(0.6));
        let (x, y) = (c.x1 + over, c.y1 + over);
        format!(
            "M{a} {}H{x} M{a} {}H{x} M{} {b}V{y} M{} {b}V{y}",
            c.y0, c.y1, c.x0, c.x1
        )
    };
    for (x, y) in [(5.0, 5.0), (60.0, 60.0)] {
        let c = Rect::new(x, y, x + 85.0, y + 54.0);
        for over in [0.0, 0.5, 0.9, 1.5, 3.0, 10.0] {
            let what = format!("frame at {x}, {over} too long");
            let found = drawing(
                &mut bad,
                &what,
                &[(&frame(c, over), "cut", 0)],
                &[corners(c)],
            );
            // In the middle of the sheet there is room beside it.
            assert!(found[0] || x < 10.0, "{what}");
        }
        let sheet = Rect::new(x, y, x + 170.0, y + 162.0);
        let mut grid = String::new();
        for i in 0..=3 {
            grid += &format!("M{x} {}H{} ", y + 54.0 * f64::from(i), sheet.x1);
        }
        for i in 0..=2 {
            grid += &format!("M{} {y}V{} ", x + 85.0 * f64::from(i), sheet.y1);
        }
        drawing(
            &mut bad,
            &format!("cards at {x}"),
            &[(&grid, "cut", 0)],
            &[corners(sheet)],
        );
        let divided = format!("{}M{} {y}V{}", ring(c), x + 40.0, c.y1);
        drawing(
            &mut bad,
            &format!("divided card at {x}"),
            &[(&divided, "cut", 0)],
            &[corners(c)],
        );
        let ladder = format!(
            "M{x} {y}V{e} M{} {y}V{e} M{x} {y}H{} M{x} {}H{}",
            c.x1,
            c.x1,
            c.y1,
            c.x1,
            e = c.y1 + 20.0
        );
        drawing(
            &mut bad,
            &format!("ladder at {x}"),
            &[(&ladder, "cut", 0)],
            &[corners(c)],
        );
    }
    // Near the corner of the sheet the room beside the card is short.
    let mut cards = 0;
    for x in [2.0, 4.0, 6.0, 8.0, 10.0, 12.0] {
        for y in [2.0, 4.0, 6.0, 8.0, 10.0, 12.0] {
            for over in [2.0, 5.0, 10.0] {
                let c = Rect::new(x, y, x + 85.0, y + 54.0);
                let what = format!("frame at {x}, {y}, {over} too long");
                drawing(
                    &mut bad,
                    &what,
                    &[(&frame(c, over), "cut", 0)],
                    &[corners(c)],
                );
                cards += 1;
            }
        }
    }
    assert_eq!(cards, 108);
    assert!(bad.is_empty(), "{} in a piece: {bad:#?}", bad.len());
}

/// A closed base with flaps that are open lines on its edges.
#[test]
fn an_open_flap_on_a_closed_base_is_never_cut_into() {
    let mut bad = Vec::new();
    for at in [20.0, 45.0, 80.0] {
        let b = Rect::new(at, at, at + 60.0, at + 40.0);
        let f = 14.0;
        let flaps = format!(
            "M{x0} {y0}V{u}H{x1}V{y0} M{x1} {y0}H{r}V{y1}H{x1} M{x1} {y1}V{d}H{x0}V{y1} M{x0} {y1}H{l}V{y0}H{x0}",
            x0 = b.x0,
            y0 = b.y0,
            x1 = b.x1,
            y1 = b.y1,
            u = b.y0 - f,
            r = b.x1 + f,
            d = b.y1 + f,
            l = b.x0 - f,
        );
        let keep = [
            corners(Rect::new(b.x0, b.y0 - f, b.x1, b.y1 + f)),
            corners(Rect::new(b.x0 - f, b.y0, b.x1 + f, b.y1)),
        ];
        for style in ["cut", "fold", "tear_off"] {
            for step in [0, 1] {
                let what = format!("box at {at}, base {style}, flaps in step {step}");
                let base = ring(b);
                let found = drawing(
                    &mut bad,
                    &what,
                    &[(&base, style, 0), (&flaps, "cut", step)],
                    &keep,
                );
                assert_eq!(found.len(), step + 1);
            }
        }
    }
    let card = Rect::new(60.0, 60.0, 145.0, 114.0);
    let tab = Rect::new(60.0, 40.0, 145.0, 60.0);
    let found = drawing(
        &mut bad,
        "a card with a tab",
        &[(&ring(card), "cut", 0), ("M60 60V40H145V60", "cut", 0)],
        &[corners(card), corners(tab)],
    );
    assert_eq!(found, [true]);
    let lasso = Rect::new(60.0, 60.0, 140.0, 110.0);
    let line = "M55 60H140V110H60V50";
    let found = drawing(&mut bad, "a lasso", &[(line, "cut", 0)], &[corners(lasso)]);
    assert_eq!(found, [true]);
    assert!(bad.is_empty(), "{} in a piece: {bad:#?}", bad.len());
}

/// The first path is a window in the card, so the nearest waste is not: the
/// card is all round it.
#[test]
fn a_window_in_such_a_card_is_cut_first() {
    let mut bad = Vec::new();
    let card = [corners(Rect::new(60.0, 60.0, 145.0, 114.0))];
    let sheet = [corners(Rect::new(20.0, 20.0, 230.0, 200.0))];
    let flap = [vec![
        Point::new(62.0, 114.0),
        Point::new(70.0, 60.0),
        Point::new(135.0, 60.0),
        Point::new(143.0, 114.0),
    ]];
    let mut cases = vec![
        (
            "closed",
            ring(Rect::new(60.0, 60.0, 145.0, 114.0)),
            &card[..],
        ),
        (
            "rows and columns",
            "M10 60H230 M10 114H230 M60 10V200 M145 10V200".into(),
            &card,
        ),
        (
            "rows and columns that end on a frame",
            format!(
                "{}M20 60H230 M20 114H230 M60 20V200 M145 20V200",
                ring(Rect::new(20.0, 20.0, 230.0, 200.0))
            ),
            &sheet,
        ),
        (
            "columns that end on rows",
            "M50 60H155 M50 114H155 M60 60V114 M145 60V114".into(),
            &card,
        ),
        (
            "a flap on a closed base",
            "M60 114H145V160H60Z M60 114V60H145V114".into(),
            &card,
        ),
        (
            "a narrow flap on a closed base",
            "M60 114H145V160H60Z M62 114L70 60H135L143 114".into(),
            &flap,
        ),
    ];
    for over in [0.0, 0.9, 1.5, 3.0] {
        let (a, b, x, y) = (60.0 - over, 60.0 - over, 145.0 + over, 114.0 + over);
        let lines = format!("M{a} 60H{x} M{a} 114H{x} M60 {b}V{y} M145 {b}V{y}");
        cases.push(("four long lines", lines, &card));
    }
    for (what, lines, keep) in &cases {
        for step in [0, 1] {
            let what = format!("{what}, window in step {step}");
            let window = ("M90 80H110V95H90Z", "cut", step);
            let found = drawing(&mut bad, &what, &[(lines, "cut", 0), window], keep);
            // Its own step starts at the window, too far in.
            assert!(step == 0 || !found[1], "{what}");
        }
    }
    assert!(bad.is_empty(), "{} in a piece: {bad:#?}", bad.len());
}

/// A line of its own is no outline: its waste stays free.
#[test]
fn a_loose_line_takes_no_room() {
    let mut bad = Vec::new();
    for line in [
        "M60 60L140 66",
        "M60 60H140V110",
        "M60 60C80 40 100 80 140 60",
    ] {
        assert_eq!(drawing(&mut bad, line, &[(line, "cut", 0)], &[]), [true]);
    }
    assert!(bad.is_empty(), "{} in a piece: {bad:#?}", bad.len());
}

/// A step that has nothing to cut is not run, and the mat does not come out
/// for it.
#[test]
fn a_step_that_does_not_run_changes_no_sheet() {
    let big = Rect::new(20.0, 20.0, 120.0, 120.0);
    for (how, want) in [("shown", true), ("hidden", false), ("skipped", false)] {
        let (_d, mut s) = cameo();
        draw(&mut s, "a", &ring(Rect::new(60.0, 60.0, 80.0, 80.0)));
        let b = draw(&mut s, "b", &ring(Rect::new(200.0, 200.0, 220.0, 220.0)));
        let c = draw(&mut s, "c", &ring(big));
        let middle = step(&mut s, "blade", &[b]);
        let last = step(&mut s, "blade", &[c]);
        set(&mut s, middle, json!({ "mat_stays_loaded": false }));
        set(&mut s, last, json!({ "material_id": "cardstock-heavy" }));
        let o = s.doc_mut().document.get_mut(ObjectId(b)).unwrap();
        match how {
            "hidden" => o.visible = false,
            "skipped" => o.cut_enabled = false,
            _ => {}
        }
        let job = frozen(&s, None);
        assert_eq!(cut(plans(&job)[0]).is_some(), want, "middle step {how}");
    }
}

/// A sheet that comes back has its pieces on it, and one nobody knows the
/// colour of may be any of them: whatever the person is told to load, the
/// cut keeps clear of all that may be there.
#[test]
fn a_sheet_in_doubt_is_the_same_sheet() {
    let (small, big) = (
        Rect::new(60.0, 60.0, 80.0, 80.0),
        Rect::new(20.0, 20.0, 120.0, 120.0),
    );
    let (red, blue, green) = ("#D62828", "#2563C9", "#2A9D4B");
    // The first step cuts the small shape, the last the big one round it.
    // Each step: its tool, its colour and whether the mat comes out after it.
    let blade = |colour, out| ("blade", colour, out);
    let cases = [
        (vec![blade(red, true), blade(blue, true)], true),
        (vec![blade(red, false), blade(blue, true)], false),
        (vec![blade("", true), blade(red, true)], false),
        (vec![blade(red, true), blade("", true)], false),
        // Two colours that look the same.
        (vec![blade("#000000", true), blade("#1C1C1C", true)], false),
        (
            vec![blade(red, true), blade(blue, true), blade(green, true)],
            true,
        ),
        // Red again: the first sheet comes back.
        (
            vec![blade(red, true), blade(blue, true), blade(red, true)],
            false,
        ),
        // Blue may lie on the sheet of the middle step, and that one on red.
        (
            vec![blade(red, true), blade("", true), blade(blue, true)],
            false,
        ),
        // The mat stays in after one of them.
        (
            vec![blade(red, true), blade(green, false), blade(blue, true)],
            true,
        ),
        (
            vec![blade(red, false), blade(green, true), blade(blue, true)],
            true,
        ),
        // A pen's colour says nothing about the sheet it draws on.
        (
            vec![blade(red, true), ("pen", green, true), blade(blue, true)],
            false,
        ),
        (vec![blade(red, true), ("pen", blue, true)], false),
    ];
    for (steps, want) in cases {
        let (_d, mut s) = cameo();
        draw(&mut s, "small", &ring(small));
        for (i, (tool, _, _)) in steps.iter().enumerate().skip(1) {
            let id = if i + 1 == steps.len() {
                draw(&mut s, "big", &ring(big))
            } else {
                draw(&mut s, "far", &ring(Rect::new(200.0, 200.0, 220.0, 220.0)))
            };
            step(&mut s, tool, &[id]);
        }
        let list = s.doc().document.job.steps.iter();
        let ids: Vec<u64> = list.map(|x| x.id.0.into()).collect();
        for (id, (_, colour, out)) in ids.iter().zip(&steps) {
            let colour = (!colour.is_empty()).then_some(colour);
            set(
                &mut s,
                *id,
                json!({ "material_colour": colour, "mat_stays_loaded": !out }),
            );
        }
        let job = frozen(&s, None);
        assert_eq!(cut(plans(&job)[0]).is_some(), want, "{steps:?}");
    }
}

/// A material that comes back may be the sheet of before.
#[test]
fn only_a_material_that_is_surely_another_sheet_does_not_count() {
    let (small, big) = (
        Rect::new(60.0, 60.0, 80.0, 80.0),
        Rect::new(20.0, 20.0, 120.0, 120.0),
    );
    let vinyl = Value::Null;
    let card = json!("cardstock-heavy");
    // The materials of three steps, and after which of them the mat comes
    // out. The first cuts the small shape, the last the big one round it.
    for (materials, out, want) in [
        ([&vinyl, &vinyl, &card], [false, true], true),
        ([&vinyl, &vinyl, &card], [true, false], false),
        ([&vinyl, &card, &card], [true, false], true),
        ([&vinyl, &card, &vinyl], [true, true], false),
        ([&vinyl, &card, &card], [false, true], false),
    ] {
        let (_d, mut s) = cameo();
        draw(&mut s, "small", &ring(small));
        let far = draw(&mut s, "far", &ring(Rect::new(200.0, 200.0, 220.0, 220.0)));
        let b = draw(&mut s, "big", &ring(big));
        step(&mut s, "blade", &[far]);
        step(&mut s, "blade", &[b]);
        let ids: Vec<u64> = s
            .doc()
            .document
            .job
            .steps
            .iter()
            .map(|x| x.id.0.into())
            .collect();
        for (i, id) in ids.iter().enumerate() {
            if !materials[i].is_null() {
                set(&mut s, *id, json!({ "material_id": materials[i] }));
            }
            if i < 2 {
                set(&mut s, *id, json!({ "mat_stays_loaded": !out[i] }));
            }
        }
        let job = frozen(&s, None);
        let what = format!("{materials:?}, mat out {out:?}");
        assert_eq!(cut(plans(&job)[0]).is_some(), want, "{what}");
    }
}

/// Open lines of objects the job leaves out make outlines as well.
#[test]
fn a_hidden_card_of_lines_counts() {
    let lines = "M10 30H190 M10 150H190 M30 10V170 M170 10V170";
    for hidden in [1, 4] {
        let (_d, mut s) = cameo();
        draw(&mut s, "text", &ring(Rect::new(90.0, 80.0, 110.0, 95.0)));
        let ids: Vec<u64> = if hidden == 1 {
            vec![draw(&mut s, "card", lines)]
        } else {
            let sides = lines
                .split(" M")
                .map(|l| format!("M{}", l.trim_start_matches('M')));
            sides.map(|l| draw(&mut s, "side", &l)).collect()
        };
        assert_eq!(ids.len(), hidden);
        for id in ids {
            s.doc_mut().document.get_mut(ObjectId(id)).unwrap().visible = false;
        }
        assert_eq!(cut(&built(&s)), None, "{hidden} objects");
    }
}

#[test]
fn a_hidden_shape_counts_like_a_hidden_object() {
    let small = Rect::new(60.0, 60.0, 80.0, 80.0);
    let big = Rect::new(20.0, 20.0, 57.0, 120.0);
    let below = Rect::new(20.0, 83.0, 78.0, 130.0);
    let above = Rect::new(20.0, 20.0, 70.0, 57.0);
    let (_d, mut s) = cameo();
    let all: String = [small, big, below, above].map(ring).concat();
    let o = draw(&mut s, "shapes", &all);
    for shape in 2..=4 {
        run(
            &mut s,
            "shape.hide",
            json!({ "id": o, "shapes": [{ "shape": shape }] }),
        );
    }
    let r = built(&s);
    assert_eq!(r.toolpaths_cut(), 1, "only one shape is left");
    // Only right of them is room.
    check("hidden shapes", &r, &[&r], &[small, big, below, above]);
}

/// A tangle of lines nobody can follow in time: then nothing is free.
#[test]
fn too_much_to_look_at_means_no_cut() {
    let part = ring(Rect::new(200.0, 200.0, 220.0, 220.0));
    for (lines, want) in [(20, true), (4000, false)] {
        let (_d, mut s) = cameo();
        draw(&mut s, "part", &part);
        let star: String = (0..lines)
            .map(|i| {
                let y = 10.0 + f64::from(i) * 0.01;
                format!(
                    r#"<path fill="none" stroke="black" stroke-width="0.1" d="M10 10L60 {y}"/>"#
                )
            })
            .collect();
        let svg = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="300mm" height="300mm" viewBox="0 0 300 300">{star}</svg>"#
        );
        let star = common::import_svg(&mut s, "star", &svg);
        step(&mut s, "blade", &[star]);
        // Only the step with the part: the star itself takes long to plan.
        let first = s.doc().document.job.steps[0].id;
        let r = job::build_input(&JobInput::of_step(&s, first).unwrap()).unwrap();
        assert_eq!(cut(&r).is_some(), want, "{lines} lines");
    }
}

/// What a front shape covers, and shapes welded into one, are pieces for the
/// step beside them, though no line runs round each.
#[test]
fn covered_and_welded_shapes_of_another_step_are_kept() {
    let small = Rect::new(60.0, 60.0, 70.0, 70.0);
    for mode in ["visible_outline", "merged_outline"] {
        let (_d, mut s) = cameo();
        draw(&mut s, "small", &ring(small));
        let filled = |s: &mut Session, r: Rect| {
            let svg = format!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" width="300mm" height="300mm" viewBox="0 0 300 300"><path d="{}"/></svg>"#,
                ring(r)
            );
            common::import_svg(s, "part", &svg)
        };
        // The front one covers the right end of the back one.
        let (back, front) = (
            Rect::new(20.0, 20.0, 125.0, 110.0),
            Rect::new(120.0, 10.0, 160.0, 120.0),
        );
        let ids = [filled(&mut s, back), filled(&mut s, front)];
        run(
            &mut s,
            "object.set_cut_options",
            json!({ "ids": ids, "mode": mode }),
        );
        step(&mut s, "blade", &ids);
        let job = frozen(&s, None);
        let plans = plans(&job);
        assert_eq!(cut(plans[0]), None, "{mode}");
        check(mode, plans[1], &plans, &[back, front]);
    }
}

/// A pen draws the middle of a thick line, not both of its sides: what lies
/// in that closed line is kept.
#[test]
fn a_pen_draws_every_line_as_it_is() {
    for tool in ["pen", "blade"] {
        let (_d, mut s) = cameo();
        draw(&mut s, "small", &ring(Rect::new(60.0, 60.0, 80.0, 80.0)));
        let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="300mm" height="300mm" viewBox="0 0 300 300"><path fill="none" stroke="black" stroke-width="4" d="M20 20H120V120H20Z"/></svg>"#;
        let thick = common::import_svg(&mut s, "thick", svg);
        run(
            &mut s,
            "object.set_cut_options",
            json!({ "ids": [thick], "mode": "object_outlines" }),
        );
        step(&mut s, tool, &[thick]);
        let job = frozen(&s, None);
        let plans = plans(&job);
        // A blade cuts a frame, and what lies in it is waste.
        assert_eq!(cut(plans[0]).is_some(), tool == "blade", "{tool}");
    }
}

/// A selection has a weed box of its own, and so has a pattern without its
/// force ladder: the other runs keep clear of what is really cut.
#[test]
fn the_runs_of_a_job_count_besides_the_document() {
    // The weed box of the selection ends at 102 mm, that of the whole step
    // far to the right.
    for x in [102.0, 103.0, 104.0, 105.0, 106.0, 108.0, 110.0] {
        let (_d, mut s) = cameo();
        let small = draw(&mut s, "small", &ring(Rect::new(x, 60.0, x + 10.0, 70.0)));
        let picked = draw(&mut s, "picked", &ring(Rect::new(60.0, 60.0, 90.0, 90.0)));
        let far = draw(&mut s, "far", &ring(Rect::new(200.0, 200.0, 220.0, 220.0)));
        let two = step(&mut s, "blade", &[picked, far]);
        let weed = json!({ "box": true, "margin_mm": 12.0, "lines": "off" });
        set(&mut s, two, json!({ "weed": weed }));
        let job = frozen(&s, Some(&[small, picked]));
        let plans = plans(&job);
        assert_eq!(plans.len(), 2);
        check(&format!("a selection, {x}"), plans[0], &plans, &[]);
    }
}

/// Step 1 cuts with a wide blade of its own offset. The weed box of step 2
/// is that of its own blade all the same, also for the cut that turns the
/// blade of step 1. The Simulator and the plan of a step show the job.
#[test]
fn the_cut_keeps_clear_of_the_weed_box_of_another_blade() {
    use flatcraft_core::document::StepId;
    use flatcraft_engine::machine_tools::NewTool;
    use flatcraft_engine::simulate::{self, SimGrid};
    let (d, mut s) = cameo();
    s.machines.save(d.config.path()).unwrap();
    let m = s.machines.list[0].id.clone();
    let wide = NewTool::Blade {
        numbered_cap: false,
        angle_deg: 60.0,
        offset_mm: 1.8,
        name: "Wide".into(),
    };
    let wide = s.add_tool(&m, wide, Some(45.0)).unwrap();
    // The room of a wide blade ends inside this shape.
    let near_the_edge = draw(&mut s, "wide", &ring(Rect::new(7.0, 7.0, 90.0, 30.0)));
    let two = step(&mut s, "blade", &[near_the_edge]);
    let weed = json!({ "step": two, "box": true, "margin_mm": 5.0 });
    run(&mut s, "job.set_weeding", weed);
    s.doc_mut().document.job.steps[0].tool_id = Some(wide);
    for x in [12.0, 40.0, 70.0] {
        for y in 0..12 {
            let y = 36.0 + f64::from(y);
            let small = draw(&mut s, "small", &ring(Rect::new(x, y, x + 6.0, y + 6.0)));
            run(
                &mut s,
                "object.set_step",
                json!({ "ids": [small], "step": 1 }),
            );
            let job = frozen(&s, None);
            let plans = plans(&job);
            let what = format!("{x}, {y}");
            let kinds = plans[1].plan.toolpaths.iter().map(|t| t.kind);
            assert!(kinds.filter(|k| *k == ToolpathKind::Weed).count() > 0);
            if cut(plans[0]).is_some() {
                check(&what, plans[0], &plans, &[]);
            }
            for (id, plan) in [1, two].iter().zip(&plans) {
                let step = StepId(*id as u32);
                let input = JobInput::of_step(&s, step).unwrap();
                assert_eq!(job::build_input(&input).unwrap().job.bytes, plan.job.bytes);
                let sim = simulate::snapshot_step(&s, None, SimGrid::Device, Some(step));
                let sim = job::build_input(&sim.unwrap().input).unwrap();
                assert_eq!(sim.job.bytes, plan.job.bytes, "{what}: Simulator");
            }
            run(&mut s, "object.delete", json!({ "ids": [small] }));
        }
    }
}
