//! What the blade cannot reach: where a mat and a roll lie around the way of
//! the plotter, and the note of a cut past the edge of a roll. Nothing of it
//! changes a job. Every number is made up.

use crate::common;

use common::untouched::{self, Nothing, shipped, star};
use common::{Dirs, dirs, import_svg, run, session};
use flatcraft_device::{
    MatField, Media, OwnValue, PlotterProfile, PlotterZero, ProfileStore, ValueFrom,
};
use flatcraft_engine::job::JobInput;
use flatcraft_engine::jobs::freeze;
use flatcraft_engine::jobs::state::{Check, JobState};
use flatcraft_engine::machines::MachineId;
use flatcraft_engine::preview::{PreviewKind, render_png};
use flatcraft_engine::reach::{self, Unreached};
use flatcraft_engine::roll::RollExtent;
use flatcraft_engine::session::Session;
use kurbo::Rect;
use serde_json::{Value, json};

const CAMEO: &str = "silhouette-cameo-2";
const CAMEO_1: &str = "silhouette-cameo-1";
const JINKA: &str = "jinka-xl-pro-721";
const MAT: &str = "mat-12x12";
const MAT_AT: [f64; 2] = [12.0, 14.5];
/// No mat is as large as this.
const OUTLINE: [f64; 2] = [400.0, 500.0];

fn typed(at: [f64; 2]) -> OwnValue {
    OwnValue {
        at: Some(at),
        from: ValueFrom::Typed,
        on: String::new(),
    }
}

/// A session with a machine of the preset `id`. Nothing reaches a plotter.
fn on(d: &Dirs, id: &str) -> (Session, MachineId) {
    let mut s = session(d);
    s.use_transports(Box::new(Nothing::default()));
    let all = s.profiles.plotters();
    let info = all.into_iter().find(|p| p.id == id).unwrap();
    let m = s.machines.add(&info, false);
    s.machines.save(d.config.path()).unwrap();
    run(&mut s, "job.set_plotter", json!({ "id": id }));
    (s, m)
}

fn zero(s: &mut Session, m: &MachineId, at: [f64; 2]) {
    let own = Some(typed(at));
    let zero = PlotterZero { own, check: None };
    s.set_plotter_zero(m, zero).unwrap();
}

fn mat_value(s: &mut Session, field: MatField, at: [f64; 2]) {
    let id = s.doc().document.job.plotter_id.clone();
    let p = s.profiles.plotter(&id).unwrap();
    let mat = p.media.iter().find(|m| m.id == MAT).unwrap();
    s.profiles
        .set_mat_value(mat, field, Some(typed(at)))
        .unwrap();
}

/// The roll of the preset, `width_mm` wide.
fn roll(s: &mut Session, width_mm: f64, at_origin: bool) {
    let id = s.doc().document.job.plotter_id.clone();
    let p = s.profiles.plotter(&id).unwrap();
    let roll = p.media.iter().find(|m| m.is_roll()).unwrap().id.clone();
    run(s, "job.set_media", json!({ "id": roll }));
    let to = json!({ "width_mm": width_mm });
    run(s, "job.set_roll_width", to);
    let to = json!({ "on": at_origin });
    run(s, "job.set_start_at_origin", to);
}

/// A rectangle with its top left corner at `x`, `y`.
fn shape(s: &mut Session, x: f64, y: f64, w: f64, h: f64) -> Value {
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{w}mm" height="{h}mm" viewBox="0 0 {w} {h}"><path d="M0 0H{w}V{h}H0Z"/></svg>"#
    );
    let id = import_svg(s, "shape", &svg);
    let to = json!({ "ids": [id], "x_mm": x, "y_mm": y });
    run(s, "object.move", to);
    let what = json!({ "id": 1, "speed": 5, "force": 10, "passes": 1 });
    run(s, "steps.set", what);
    json!(id)
}

/// The preset and the medium of the job, and its roll.
fn now(s: &mut Session) -> (PlotterProfile, Media, Option<RollExtent>) {
    let p = s.plan_plotter().unwrap();
    let id = s.doc().document.job.media_id.clone();
    let m = p.media.iter().find(|m| m.id == id).unwrap().clone();
    let roll = flatcraft_engine::roll::extent(s, &p);
    (p, m, roll)
}

fn lies(s: &mut Session) -> Option<Unreached> {
    let (p, m, roll) = now(s);
    reach::of(&p, &m, roll.as_ref())
}

#[track_caller]
fn near(is: Rect, want: Rect) {
    let d = [
        is.x0 - want.x0,
        is.y0 - want.y0,
        is.x1 - want.x1,
        is.y1 - want.y1,
    ];
    assert!(d.iter().all(|d| d.abs() < 1e-6), "{is:?} is not {want:?}");
}

fn check(s: &Session, m: &MachineId) -> Check {
    let machine = s.machines.get(m).unwrap().clone();
    let job = freeze(s, s.doc().id(), &machine, None, None).unwrap();
    let id = s.jobs.submit(job);
    let JobState::Waiting(check) = s.jobs.wait_settled(id).unwrap().state else {
        panic!("no start check");
    };
    s.jobs.cancel(id);
    check
}

#[test]
fn all_four_sides_of_a_mat_are_marked() {
    let d = dirs();
    let (mut s, m) = on(&d, CAMEO);
    mat_value(&mut s, MatField::Zero, MAT_AT);
    mat_value(&mut s, MatField::Outline, OUTLINE);
    // It starts further in than the printed zero: 2.0 and 0.3 mm are lost.
    zero(&mut s, &m, [14.0, 14.8]);
    let further = lies(&mut s).unwrap();
    near(further.body, Rect::new(-12.0, -14.5, 388.0, 485.5));
    near(further.reached, Rect::new(2.0, 0.3, 306.8, 330.5));
    // And before it: nothing of the grid is lost there.
    zero(&mut s, &m, [11.4, 14.0]);
    let before = lies(&mut s).unwrap();
    near(before.body, further.body);
    near(before.reached, Rect::new(-0.6, -0.5, 304.2, 329.7));
    for (at, u) in [([14.0, 14.8], further), ([11.4, 14.0], before)] {
        // The cut never goes where the picture says it cannot.
        zero(&mut s, &m, at);
        let (p, mat, _) = now(&mut s);
        let area = p.cutting_area(&mat.id).unwrap();
        assert_eq!(area.intersect(u.reached), area, "{at:?}");
        let strips = u.strips();
        assert_eq!(strips.len(), 4, "{strips:?}");
        let sum: f64 = strips.iter().map(Rect::area).sum();
        assert!((sum - (u.body.area() - u.reached.area())).abs() < 1e-6);
        for (i, r) in strips.iter().enumerate() {
            assert!(r.intersect(u.reached).area() < 1e-9, "{r:?}");
            assert!(
                strips[i + 1..]
                    .iter()
                    .all(|o| r.intersect(*o).area() < 1e-9)
            );
        }
    }
}

#[test]
fn a_plotter_that_starts_beside_the_mat_loses_nothing_there() {
    let d = dirs();
    let (mut s, m) = on(&d, CAMEO);
    mat_value(&mut s, MatField::Zero, MAT_AT);
    zero(&mut s, &m, [-14.0, -14.0]);
    let u = lies(&mut s).unwrap();
    assert_eq!((u.reached.x0, u.reached.y0), (-12.0, -14.5));
    // It ends sooner at the other two sides.
    assert_eq!(u.strips().len(), 2, "{u:?}");
}

#[test]
fn the_mat_ends_at_its_outline_or_at_the_grid() {
    let d = dirs();
    let (mut s, m) = on(&d, CAMEO);
    mat_value(&mut s, MatField::Zero, MAT_AT);
    zero(&mut s, &m, [11.4, 14.8]);
    // Nobody measured the outline: the farther of the grid (304.8 each way)
    // and the reach (304.2 and 330.5).
    let u = lies(&mut s).unwrap();
    near(u.body, Rect::new(-12.0, -14.5, 304.8, 330.5));
    mat_value(&mut s, MatField::Outline, OUTLINE);
    let u = lies(&mut s).unwrap();
    near(u.body, Rect::new(-12.0, -14.5, 388.0, 485.5));
}

/// The mat lies where it was measured, and nobody can say what the plotter
/// does not reach.
#[test]
fn a_mat_value_alone_marks_nothing() {
    let d = dirs();
    let (mut s, _) = on(&d, CAMEO);
    mat_value(&mut s, MatField::Zero, MAT_AT);
    let u = lies(&mut s).unwrap();
    near(u.body, Rect::new(-12.0, -14.5, 304.8, 330.2));
    assert_eq!(u.body, u.reached);
    assert!(u.strips().is_empty());
}

#[test]
fn the_strip_and_the_rest_are_the_typed_width() {
    // The Cameo 1 has a start of its own on the roll, 9 mm further in.
    for (preset, typed_mm, strip) in [(CAMEO, 300.0, 14.0), (CAMEO_1, 280.0, 23.0)] {
        for at_origin in [true, false] {
            let d = dirs();
            let (mut s, m) = on(&d, preset);
            roll(&mut s, typed_mm, at_origin);
            shape(&mut s, 50.0, 60.0, 20.0, 20.0);
            zero(&mut s, &m, [14.0, 14.8]);
            let (_, _, r) = now(&mut s);
            let r = r.unwrap();
            let u = lies(&mut s).unwrap();
            near(
                u.body,
                Rect::new(-strip, 0.0, typed_mm - strip, r.length_mm),
            );
            near(
                u.reached,
                Rect::new(0.0, 0.0, typed_mm - strip, r.length_mm),
            );
            assert!((u.body.width() - typed_mm).abs() < 1e-9);
            assert_eq!(u.strips().len(), 1);
            assert_eq!(
                u.across().unwrap(),
                format!(
                    "{strip} mm in from the left, so {} mm of the {typed_mm} mm can be used",
                    typed_mm - strip
                )
            );
        }
    }
}

#[test]
fn a_mirrored_roll_has_the_strip_at_the_other_edge() {
    let d = dirs();
    let (mut s, m) = on(&d, JINKA);
    roll(&mut s, 300.0, true);
    shape(&mut s, 50.0, 60.0, 20.0, 20.0);
    zero(&mut s, &m, [14.0, 14.8]);
    let u = lies(&mut s).unwrap();
    let length = u.body.y1;
    near(u.body, Rect::new(14.0, 0.0, 314.0, length));
    near(u.reached, Rect::new(14.0, 0.0, 300.0, length));
    assert!(u.across().unwrap().starts_with("14 mm in from the right,"));
    // Over the left edge now.
    let past = reach::beside(Rect::new(5.0, 5.0, 295.0, 50.0), &u).unwrap();
    assert!(past.starts_with("This goes 9 mm past the edge"), "{past}");
    assert_eq!(reach::beside(Rect::new(14.0, 5.0, 300.0, 50.0), &u), None);
}

#[test]
fn a_plotter_that_starts_beside_the_roll_draws_no_strip() {
    let d = dirs();
    let (mut s, m) = on(&d, CAMEO);
    roll(&mut s, 300.0, true);
    zero(&mut s, &m, [-14.0, 14.8]);
    assert_eq!(lies(&mut s), None);
    zero(&mut s, &m, [0.0, 14.8]);
    assert_eq!(lies(&mut s), None);
}

#[test]
fn no_strip_in_the_feed_direction() {
    for preset in [CAMEO, JINKA] {
        let d = dirs();
        let (mut s, m) = on(&d, preset);
        roll(&mut s, 300.0, true);
        zero(&mut s, &m, [14.0, 14.8]);
        let u = lies(&mut s).unwrap();
        assert_eq!((u.body.y0, u.body.y1), (u.reached.y0, u.reached.y1));
        // Neither with a value for the feed alone.
        zero(&mut s, &m, [0.0, 14.8]);
        assert_eq!(lies(&mut s), None, "{preset}");
    }
}

#[test]
fn without_a_value_nothing_is_known() {
    let mut rolls = 0;
    for p in shipped() {
        let d = dirs();
        let (mut s, _) = on(&d, &p.id);
        for m in s.plan_plotter().unwrap().media {
            run(&mut s, "job.set_media", json!({ "id": m.id }));
            let (plotter, media, roll) = now(&mut s);
            assert_eq!((media.id.as_str(), roll.is_some()), (&*m.id, m.is_roll()));
            assert_eq!(lies(&mut s), None, "{} {}", p.id, m.id);
            assert_eq!(reach::of(&plotter, &media, None), None);
            rolls += usize::from(m.is_roll());
        }
    }
    assert!(rolls > 10, "{rolls}");
}

/// The place, the area, the bytes and all the start check says of the job on
/// every shipped roll, as 0.6.0 made it, whatever the plotter has for a zero.
#[test]
fn a_project_of_0_6_0_keeps_width_area_and_bytes() {
    let was: Value =
        serde_json::from_str(include_str!("../fixtures/untouched-0.6.0.json")).unwrap();
    let mut seen = 0;
    for p in shipped() {
        let plain = ProfileStore::system().plotter(&p.id).unwrap();
        // A new project lies on a mat if it can.
        let was = &was[&p.id]["fresh"]["blade"];
        let roll = plain
            .media
            .iter()
            .find(|m| m.is_roll() && was["mat"] == m.id.as_str());
        if roll.is_none() {
            assert!(was["mat"].as_str().unwrap().starts_with("mat-"), "{}", p.id);
            continue;
        }
        let config = tempfile::tempdir().unwrap();
        untouched::settings(config.path(), &p, false);
        let store = ProfileStore::load(config.path()).unwrap();
        let (mut s, m) = star(config.path(), store, "blade");
        let width = s.doc().document.job.roll_width_mm;
        let own = Some(typed([14.0, 14.8]));
        let zero = PlotterZero { own, check: None };
        s.set_plotter_zero(&m, zero).unwrap();
        assert_eq!(untouched::job(&s, &m), *was, "{}", p.id);
        assert_eq!(s.doc().document.job.roll_width_mm, width);
        seen += 1;
    }
    assert_eq!(seen, 12);
    // A saved width stays the one the person typed.
    let d = dirs();
    let (mut s, m) = on(&d, CAMEO);
    roll(&mut s, 300.0, true);
    shape(&mut s, 5.0, 60.0, 290.0, 20.0);
    let before = JobInput::of(&s).unwrap();
    let job = flatcraft_engine::job::build_input(&before).unwrap();
    zero(&mut s, &m, [14.0, 14.8]);
    let after = JobInput::of(&s).unwrap();
    let with = flatcraft_engine::job::build_input(&after).unwrap();
    assert_eq!(with.job.bytes, job.job.bytes);
    assert_eq!(with.start, job.start);
    assert_eq!(s.doc().document.job.roll_width_mm, Some(300.0));
    assert_eq!(now(&mut s).2.unwrap().width_mm, 300.0);
    // Only the note is new.
    assert_eq!(with.warnings.len(), job.warnings.len() + 1);
}

/// The words of the plan.
#[test]
fn the_note_has_its_words() {
    let u = Unreached {
        body: Rect::new(-11.0, 0.0, 289.0, 100.0),
        reached: Rect::new(0.0, 0.0, 289.0, 100.0),
    };
    let past = |x1| reach::beside(Rect::new(5.0, 5.0, x1, 50.0), &u);
    assert_eq!(
        past(295.0).as_deref(),
        Some(
            "This goes 6 mm past the edge of the roll. The plotter starts 11 mm in from the left, so 289 mm of the 300 mm can be used."
        )
    );
    assert_eq!(past(289.0), None);
    assert_eq!(past(289.01), None, "noise");
    // Never "0 mm", and rounded up.
    assert!(past(289.12).unwrap().starts_with("This goes 0.2 mm past"));
}

#[test]
fn a_cut_past_the_edge_of_the_roll_is_named_before_the_job() {
    let note = "This goes 9 mm past the edge of the roll. The plotter starts 14 mm in from the left, so 286 mm of the 300 mm can be used.";
    for at_origin in [true, false] {
        let d = dirs();
        let (mut s, m) = on(&d, CAMEO);
        roll(&mut s, 300.0, at_origin);
        // As wide as the cutting area: from 5 to 295 mm.
        shape(&mut s, 5.0, 20.0, 290.0, 20.0);
        let said = |s: &mut Session| {
            let r = run(s, "job.preview", json!({}));
            let c = check(s, &m);
            let says = |v: &[String]| v.iter().filter(|w| w.contains("past the edge")).count();
            let warnings: Vec<String> = serde_json::from_value(r["warnings"].clone()).unwrap();
            (says(&warnings), says(&c.info), warnings, c)
        };
        assert_eq!((said(&mut s).0, said(&mut s).1), (0, 0));
        zero(&mut s, &m, [14.0, 14.8]);
        let (plan, start, warnings, c) = said(&mut s);
        assert_eq!(
            (plan, start),
            (1, 1),
            "{at_origin} {warnings:?} {:?}",
            c.info
        );
        assert!(warnings.iter().any(|w| w == note), "{warnings:?}");
        // Easy to notice, and nothing to do or to tick.
        let at = c.info.iter().position(|l| l == note).unwrap();
        assert!(at < c.tool_notes, "{:?}", c.info);
        assert!(c.hand_actions.is_empty() && c.blocked.is_none());
    }
}

/// The place is that of the cut: a design at the right edge of Layout moves
/// to the origin and fits.
#[test]
fn a_cut_that_moves_to_the_origin_is_measured_there() {
    for (at_origin, notes) in [(true, 0), (false, 1)] {
        let d = dirs();
        let (mut s, m) = on(&d, CAMEO);
        roll(&mut s, 300.0, at_origin);
        shape(&mut s, 270.0, 20.0, 25.0, 20.0);
        zero(&mut s, &m, [14.0, 14.8]);
        let c = check(&s, &m);
        let said = c.info.iter().filter(|w| w.contains("past the edge"));
        assert_eq!(said.count(), notes, "{at_origin}: {:?}", c.info);
    }
}

#[test]
fn a_mat_never_gets_the_note_of_a_roll() {
    let d = dirs();
    let (mut s, m) = on(&d, CAMEO);
    mat_value(&mut s, MatField::Zero, MAT_AT);
    mat_value(&mut s, MatField::Outline, OUTLINE);
    zero(&mut s, &m, [14.0, 14.8]);
    shape(&mut s, 5.0, 20.0, 290.0, 20.0);
    let r = run(&mut s, "job.preview", json!({}));
    assert!(!r["warnings"].to_string().contains("past the edge"), "{r}");
    assert!(
        !check(&s, &m)
            .info
            .iter()
            .any(|w| w.contains("past the edge"))
    );
}

/// The pictures of the start check and of an agent: the strip is hatched
/// there too, and a cut past the edge of the roll shows beside it.
#[test]
fn a_picture_shows_the_strip() {
    let hatched = |s: &Session, sheet: Rect, strip: Rect| {
        let png = render_png(s, PreviewKind::Canvas, 800).unwrap();
        let pm = tiny_skia::Pixmap::decode_png(&png).unwrap();
        let size = sheet.width() / sheet.height();
        let is = f64::from(pm.width()) / f64::from(pm.height());
        assert!((is / size - 1.0).abs() < 0.01, "{is} is not {size}");
        let scale = f64::from(pm.width()) / sheet.width();
        let px = |mm: f64| (mm * scale) as u32;
        let (x0, x1) = (px(strip.x0 - sheet.x0), px(strip.x1 - sheet.x0));
        let (y0, y1) = (px(strip.y0 - sheet.y0), px(strip.y1 - sheet.y0));
        let at = |x, y| pm.pixel(x, y).unwrap();
        let first = at(x0, y0);
        (y0..y1).any(|y| (x0..x1).any(|x| at(x, y) != first))
    };
    let d = dirs();
    let (mut s, m) = on(&d, CAMEO);
    shape(&mut s, 50.0, 60.0, 40.0, 40.0);
    mat_value(&mut s, MatField::Zero, MAT_AT);
    mat_value(&mut s, MatField::Outline, OUTLINE);
    let mat = Rect::new(-12.0, -14.5, 388.0, 485.5);
    let left = Rect::new(-11.0, 50.0, -1.0, 250.0);
    assert!(!hatched(&s, mat, left));
    zero(&mut s, &m, [14.0, 14.8]);
    assert!(hatched(&s, mat, left));
    // From 306.8 on nothing gets there, and before it is plain.
    assert!(hatched(&s, mat, Rect::new(308.0, 50.0, 380.0, 250.0)));
    assert!(!hatched(&s, mat, Rect::new(305.5, 51.0, 306.0, 250.0)));

    roll(&mut s, 300.0, false);
    let length = now(&mut s).2.unwrap().length_mm;
    // The roll from edge to edge, though its cutting area ends at 295.
    let sheet = Rect::new(-14.0, 0.0, 286.0, length);
    let down = (10.0, length - 10.0);
    assert!(hatched(&s, sheet, Rect::new(-13.0, down.0, -1.0, down.1)));
    // Between two lines of the grid.
    assert!(!hatched(&s, sheet, Rect::new(1.0, 51.5, 4.0, 58.5)));
    // Nothing hangs over its edge but a cut that goes there: from 5 to 295.
    shape(&mut s, 5.0, 110.0, 290.0, 20.0);
    let length = now(&mut s).2.unwrap().length_mm;
    let all = Rect::new(-14.0, 0.0, 295.0, length);
    let beside = Rect::new(287.5, 1.0, 294.0, 108.0);
    assert!(!hatched(&s, all, beside), "the outline or the grid");
    assert!(hatched(&s, all, Rect::new(287.5, 108.0, 293.0, 112.0)));
}

/// The grid of a mirrored roll starts at its edge, at 14, and a cut at 5
/// lies over nothing.
#[test]
fn a_picture_of_a_mirrored_roll_has_no_grid_beside_it() {
    let d = dirs();
    let (mut s, m) = on(&d, JINKA);
    roll(&mut s, 300.0, false);
    shape(&mut s, 5.0, 60.0, 30.0, 20.0);
    zero(&mut s, &m, [14.0, 14.8]);
    let png = render_png(&s, PreviewKind::Canvas, 800).unwrap();
    let pm = tiny_skia::Pixmap::decode_png(&png).unwrap();
    let length = now(&mut s).2.unwrap().length_mm;
    let scale = f64::from(pm.width().max(pm.height())) / length.max(314.0 - 5.0);
    let to = |mm: f64| (mm * scale) as u32;
    let at = |x, y| pm.pixel(x, y).unwrap();
    // From 5.5 to 13.5 on the roll, above the cut.
    let first = at(to(0.5), to(5.0));
    for y in to(5.0)..to(55.0) {
        for x in to(0.5)..to(8.5) {
            assert_eq!(at(x, y), first, "{x} {y}");
        }
    }
}

/// What is left is worked out from the strip as it is said.
#[test]
fn the_numbers_of_a_sentence_agree() {
    let on = |strip: f64, width: f64| Unreached {
        body: Rect::new(-strip, 0.0, width - strip, 100.0),
        reached: Rect::new(strip.min(width) - strip, 0.0, width - strip, 100.0),
    };
    for (strip, says) in [
        (
            14.04,
            "14 mm in from the left, so 286 mm of the 300 mm can be used",
        ),
        (
            14.06,
            "14.1 mm in from the left, so 285.9 mm of the 300 mm can be used",
        ),
        (
            320.0,
            "320 mm in from the left, so nothing of the roll can be used",
        ),
        (
            300.0,
            "300 mm in from the left, so nothing of the roll can be used",
        ),
    ] {
        assert_eq!(on(strip, 300.0).across().as_deref(), Some(says));
    }
}

/// A mirrored plotter turns the job across the roll, so the start of the
/// grid of its preset takes nothing more from it.
#[test]
fn a_mirrored_roll_with_an_origin_keeps_its_strip() {
    let d = dirs();
    let (mut s, m) = on(&d, JINKA);
    roll(&mut s, 300.0, true);
    zero(&mut s, &m, [14.0, 14.8]);
    let (p, mut media, r) = now(&mut s);
    let plain = reach::of(&p, &media, r.as_ref());
    assert!(plain.is_some());
    media.grid.origin_x_mm = 9.0;
    assert_eq!(reach::of(&p, &media, r.as_ref()), plain);
}

/// It lies from 50 to 340 in Layout and from 5 to 295 where it is cut.
#[test]
fn a_cut_past_the_edge_is_named_where_it_moved_to() {
    let d = dirs();
    let (mut s, m) = on(&d, CAMEO);
    roll(&mut s, 300.0, true);
    shape(&mut s, 50.0, 20.0, 290.0, 20.0);
    zero(&mut s, &m, [14.0, 14.8]);
    let info = check(&s, &m).info;
    let says = |w: &String| w.starts_with("This goes 9 mm past the edge");
    assert!(info.iter().any(says), "{info:?}");
}

/// Each step has its own cuts, so the note names it, and steps that say the
/// same share one.
#[test]
fn a_job_of_several_steps_names_them_at_the_note() {
    for (widths, says) in [
        (
            [290.0, 284.0],
            vec!["First: This goes 9 mm past", "Second: This goes 3 mm past"],
        ),
        ([290.0, 290.0], vec!["First, Second: This goes 9 mm past"]),
        ([290.0, 50.0], vec!["First: This goes 9 mm past"]),
    ] {
        let d = dirs();
        let (mut s, m) = on(&d, CAMEO);
        roll(&mut s, 300.0, false);
        shape(&mut s, 5.0, 20.0, widths[0], 20.0);
        let step = run(&mut s, "steps.add", json!({}))["id"].clone();
        let what = json!({ "id": step, "name": "Second", "speed": 5, "force": 10, "passes": 1 });
        run(&mut s, "steps.set", what);
        run(&mut s, "steps.set", json!({ "id": 1, "name": "First" }));
        let second = shape(&mut s, 5.0, 60.0, widths[1], 20.0);
        let to = json!({ "ids": [second], "step": step });
        run(&mut s, "object.set_step", to);
        zero(&mut s, &m, [14.0, 14.8]);
        let machine = s.machines.get(&m).unwrap().clone();
        let job = freeze(&s, s.doc().id(), &machine, None, None).unwrap();
        assert_eq!(job.steps.len(), 2);
        let mine = |v: &[String]| -> Vec<String> {
            let mine = v.iter().filter(|w| w.contains("past the edge"));
            mine.cloned().collect()
        };
        let told = mine(&job.warnings());
        assert_eq!(told.len(), says.len(), "{told:?}");
        for (is, start) in told.iter().zip(&says) {
            assert!(is.starts_with(start), "{is}");
        }
        assert_eq!(mine(&check(&s, &m).info), told);
    }
}

/// The third tile of the row lies from 65 to 90 mm.
#[test]
fn an_offset_series_names_a_tile_past_the_edge() {
    let d = dirs();
    let config = d.config.path();
    crate::calibrate::host_plotter(config, "usb-host", CAMEO, 0.3, 0.3);
    let (mut s, m) = on(&d, "usb-host");
    roll(&mut s, 100.0, false);
    let said = |s: &Session| {
        let r = flatcraft_engine::calibrate::offset_series(s, &[0.2, 0.25, 0.3]).unwrap();
        let mine = r.warnings.iter().filter(|w| w.contains("past the edge"));
        mine.cloned().collect::<Vec<_>>()
    };
    assert!(said(&s).is_empty());
    zero(&mut s, &m, [20.0, 14.8]);
    let is = said(&s);
    assert_eq!(is.len(), 1, "{is:?}");
    assert!(
        is[0].ends_with("so 80 mm of the 100 mm can be used."),
        "{is:?}"
    );
}
