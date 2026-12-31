//! The roll on the Job card and the canvas.

use crate::common;
use common::RunPlan;

use common::prepare::type_into;
use common::reach::{hatched_mm, on_a_roll, plotter_at, rect_at, window as reach_window};
use common::*;
use egui_kittest::kittest::Queryable as _;
use flatcraft::ui::Workspace;
use flatcraft::ui::inspector::job;
use flatcraft_engine::prefs::PanelUser;
use flatcraft_engine::session::Origin;
use flatcraft_mcp::SharedSession;
use serde_json::{Value, json};

fn run(s: &SharedSession, id: &str, params: Value) -> Value {
    s.lock().unwrap().execute(id, params, Origin::User).unwrap()
}

/// A Prepare window on `media`, with a 20 mm square whose bottom is at
/// y 412 mm.
fn window(dir: &tempfile::TempDir, media: &str) -> (SharedSession, AppHarness) {
    let s = session(dir);
    s.lock().unwrap().prefs.panel_settings = PanelUser::Open;
    run(&s, "job.set_media", json!({ "id": media }));
    if media != "mat-12x12" {
        // The roll as it is cut where Layout has it. With the switch on it
        // is only a guide: `beside_the_roll.rs`.
        run(&s, "job.set_start_at_origin", json!({ "on": false }));
    }
    run(
        &s,
        "object.add_basic_shape",
        json!({ "kind": "rectangle", "settings": { "width_mm": 20, "height_mm": 20 },
                "center_mm": [20.0, 402.0] }),
    );
    run(&s, "object.select", json!({ "ids": [] }));
    let mut h = harness_sized(dir, s.clone(), [1400.0, 900.0], 8, |a| a);
    to_layout(&mut h);
    wait_for_workers(&mut h);
    (s, h)
}

fn roll_width(s: &SharedSession) -> Option<f64> {
    s.lock().unwrap().doc().document.job.roll_width_mm
}

#[test]
fn the_roll_width_row_shows_only_on_a_roll() {
    let dir = tempfile::tempdir().unwrap();
    let (_s, h) = window(&dir, "mat-12x12");
    assert!(h.query_by_label(job::ROLL_WIDTH).is_none());
    let dir = tempfile::tempdir().unwrap();
    let (_s, mut h) = window(&dir, "no-mat");
    h.get_by_label(job::ROLL_WIDTH).hover();
    h.run_plan();
    let card = job::roll_width_card(304.8);
    assert!(
        h.query_by_label_contains(&flatcraft::ui::groups::full(&card))
            .is_some(),
        "{card}"
    );
}

#[test]
fn typing_a_roll_width_sets_it() {
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h) = window(&dir, "no-mat");
    type_into(&mut h, job::ROLL_WIDTH, "210");
    wait_for_workers(&mut h);
    assert_eq!(roll_width(&s), Some(210.0));
}

#[test]
fn a_too_wide_roll_width_is_not_taken() {
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h) = window(&dir, "no-mat");
    type_into(&mut h, job::ROLL_WIDTH, "400");
    wait_for_workers(&mut h);
    assert_eq!(roll_width(&s), None);
}

#[test]
fn the_mat_card_says_how_much_roll_is_used() {
    let dir = tempfile::tempdir().unwrap();
    let (_s, mut h) = window(&dir, "no-mat");
    h.get_by_label("Mat").hover();
    h.run_plan();
    let line = "Uses 422 mm of the roll.";
    assert!(h.query_by_label_contains(line).is_some(), "{line}");
}

/// The horizontal line segments painted at screen height `y` inside the
/// roll's width (`x0..x1` on screen), so the rulers beside it do not count.
fn segments_at(h: &AppHarness, y: f32, x0: f32, x1: f32) -> usize {
    painted(h)
        .iter()
        .filter(|s| match s {
            egui::Shape::LineSegment { points, .. } => points
                .iter()
                .all(|p| (p.y - y).abs() < 0.5 && p.x >= x0 - 0.5 && p.x <= x1 + 0.5),
            _ => false,
        })
        .count()
}

#[test]
fn a_roll_draws_an_end_line_and_no_grid() {
    let dir = tempfile::tempdir().unwrap();
    let (_s, mut h) = window(&dir, "no-mat");
    app_mut(&mut h).ui.prepare.show_grid = true;
    h.run_plan();
    let view = app(&h).ui.prepare.view;
    let (x0, x1) = (
        view.mm_to_screen(kurbo::Point::new(0.0, 0.0)).x,
        view.mm_to_screen(kurbo::Point::new(304.8, 0.0)).x,
    );
    let end = view.mm_to_screen(kurbo::Point::new(0.0, 422.0)).y;
    assert!(
        segments_at(&h, end, x0, x1) > 3,
        "a dashed line at the end of the design"
    );
    // No grid line: nothing at y 100 mm, where a mat has a major line.
    let at_100 = view.mm_to_screen(kurbo::Point::new(0.0, 100.0)).y;
    assert_eq!(segments_at(&h, at_100, x0, x1), 0);
}

fn snap(h: &mut AppHarness) -> flatcraft::ui::prepare::Snapshot {
    let ctx = h.ctx.clone();
    flatcraft::ui::prepare::snapshot(app_mut(h), &ctx)
}

#[test]
fn arranging_on_a_roll_may_use_the_whole_roll() {
    let dir = tempfile::tempdir().unwrap();
    let (_s, mut h) = window(&dir, "no-mat");
    let sn = snap(&mut h);
    assert!((sn.placement_area().unwrap().y1 - 2995.0).abs() < 1e-6);
    assert!((sn.area.unwrap().y1 - 422.0).abs() < 1e-6);
}

#[test]
fn fit_shows_the_used_roll() {
    let dir = tempfile::tempdir().unwrap();
    let (_s, mut h) = window(&dir, "no-mat");
    let sn = snap(&mut h);
    let r = sn.view_rect(sn.mat.as_ref().unwrap());
    assert!((r.y1 - 427.0).abs() < 1e-6, "{r:?}");
    let dir = tempfile::tempdir().unwrap();
    let (_s, mut h) = window(&dir, "mat-12x12");
    let sn = snap(&mut h);
    let m = sn.mat.clone().unwrap();
    assert_eq!(sn.view_rect(&m), sn.mat_rect(&m));
}

#[test]
fn the_mat_card_names_the_roll() {
    assert!(job::MAT_CARD.contains("roll"), "{}", job::MAT_CARD);
    assert!(!job::MAT_CARD.contains("no mat"), "{}", job::MAT_CARD);
}

// ------------------------------------------------ what the blade cannot reach

/// A roll 300 mm wide on a Cameo 2 whose zero lies 14 mm in.
fn strip_window(
    dir: &tempfile::TempDir,
    at_origin: bool,
    width: f64,
) -> (SharedSession, AppHarness) {
    let s = session(dir);
    let m = common::reach::cameo(&s);
    on_a_roll(&s, 300.0, at_origin);
    rect_at(&s, 5.0, 20.0, width, 40.0);
    plotter_at(&s, &m, [14.0, 14.8]);
    let h = reach_window(dir, &s);
    (s, h)
}

#[test]
fn a_roll_is_drawn_with_its_strip() {
    for at_origin in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let (_s, mut h) = strip_window(&dir, at_origin, 100.0);
        for prepare in [false, true] {
            let (canvas, view) = if prepare {
                app_mut(&mut h).ui.workspace = Workspace::Prepare;
                wait_for_workers(&mut h);
                (app(&h).ui.cut.canvas_rect, app(&h).ui.cut.view)
            } else {
                to_layout(&mut h);
                wait_for_workers(&mut h);
                (app(&h).ui.prepare.canvas_rect, app(&h).ui.prepare.view)
            };
            let lines = hatched_mm(&h, canvas, &view);
            assert!(!lines.is_empty(), "{at_origin} {prepare}");
            for l in &lines {
                assert!(l.x0 > -14.1 && l.x1 < 0.1, "{l:?}");
            }
            // The typed width is in the view, from edge to edge.
            let (left, right) = (
                view.mm_to_screen(kurbo::Point::new(-14.0, 0.0)).x,
                view.mm_to_screen(kurbo::Point::new(286.0, 0.0)).x,
            );
            assert!(canvas.left() < left && right < canvas.right());
            // The material ends there: no fill of the sheet goes on.
            let fills = painted(&h).into_iter().filter_map(|s| match s {
                egui::Shape::Rect(r) if r.fill.a() > 0 => Some(r.rect),
                _ => None,
            });
            let sheets: Vec<_> = fills.filter(|r| (r.left() - left).abs() < 0.1).collect();
            assert!(sheets.iter().any(|r| (r.right() - right).abs() < 0.1));
        }
    }
}

#[test]
fn the_strip_of_a_roll_says_how_much_can_be_cut() {
    let dir = tempfile::tempdir().unwrap();
    let (_s, mut h) = strip_window(&dir, true, 100.0);
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    wait_for_workers(&mut h);
    let view = app(&h).ui.cut.view;
    h.hover_at(view.mm_to_screen(kurbo::Point::new(-7.0, 20.0)));
    h.run_plan();
    let says = "The plotter cannot get here. It starts 14 mm in from the left, so 286 mm of the 300 mm can be used.";
    assert!(h.query_by_label_contains(says).is_some());
    let how = "This counts for a roll that lies at the same mark as a mat.";
    assert!(h.query_by_label_contains(how).is_some());
}

/// In the Plan panel, and Send is as free as without it.
#[test]
fn prepare_names_a_cut_past_the_edge_and_sends_all_the_same() {
    let note = "This goes 9 mm past the edge of the roll. The plotter starts 14 mm in from the left, so 286 mm of the 300 mm can be used.";
    for (width, says) in [(290.0, true), (270.0, false)] {
        let dir = tempfile::tempdir().unwrap();
        let (_s, mut h) = strip_window(&dir, true, width);
        app_mut(&mut h).ui.workspace = Workspace::Prepare;
        wait_for_workers(&mut h);
        assert_eq!(h.query_by_label_contains(note).is_some(), says, "{width}");
        assert!(!common::prepare::disabled(&h, "Send to Workbench Cameo"));
    }
}

/// The band and the outline of the area end with the material, at both kinds
/// of plotters, and the dot stays at the origin.
#[test]
fn the_band_and_the_area_end_with_the_roll() {
    use flatcraft::ui::cut::start_line;
    for (preset, value, from, to, dot) in [
        ("silhouette-cameo-2", Some(11.0), 0.0, 289.0, 0.0),
        ("silhouette-cameo-2", None, 0.0, 300.0, 0.0),
        ("jinka-xl-pro-721", Some(11.0), 11.0, 300.0, 300.0),
        ("jinka-xl-pro-721", None, 0.0, 300.0, 300.0),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let s = session(&dir);
        let m = common::reach::machine(&s, preset, "Workbench");
        on_a_roll(&s, 300.0, true);
        // Over both edges, as far as the area goes.
        rect_at(&s, 5.0, 20.0, 290.0, 40.0);
        if let Some(at) = value {
            plotter_at(&s, &m, [at, 14.8]);
        }
        let mut h = reach_window(&dir, &s);
        app_mut(&mut h).ui.workspace = Workspace::Prepare;
        wait_for_workers(&mut h);
        let ctx = h.ctx.clone();
        let snap = flatcraft::ui::prepare::snapshot_with(app_mut(&mut h), &ctx, true);
        assert_eq!(start_line(&snap).unwrap().1.x, dot);
        let view = app(&h).ui.cut.view;
        let t = app(&h).tokens;
        let rects: Vec<_> = painted(&h)
            .into_iter()
            .filter_map(|s| match s {
                egui::Shape::Rect(r) => Some(r),
                _ => None,
            })
            .collect();
        let mm = |r: egui::Rect| (view.screen_to_mm(r.min).x, view.screen_to_mm(r.max).x);
        let near =
            |(a, b): (f64, f64), to: (f64, f64)| (a - to.0).abs() < 0.1 && (b - to.1).abs() < 0.1;
        let bands = rects
            .iter()
            .filter(|r| r.fill == t.start_band && (r.rect.height() - 12.0).abs() < 0.01);
        let band = mm(bands
            .max_by(|a, b| a.rect.width().total_cmp(&b.rect.width()))
            .unwrap()
            .rect);
        assert!(near(band, (from, to)), "{preset} {value:?}: {band:?}");
        // The area of the job is 0 to 295 where it starts at the left.
        let area = snap.area.unwrap();
        let want = (area.x0.max(from), area.x1.min(to));
        let outline = rects
            .iter()
            .filter(|r| r.fill.a() == 0 && r.stroke.width == 1.0)
            .map(|r| mm(r.rect));
        let outline: Vec<_> = outline.collect();
        assert!(
            outline.iter().any(|r| near(*r, want)),
            "{outline:?} {want:?}"
        );
        if value.is_some() {
            assert!(!outline.iter().any(|r| near(*r, (area.x0, area.x1))));
        }
    }
}

/// Beside the roll there is nothing to throw away.
#[test]
fn kept_and_waste_end_with_the_roll() {
    for prepare in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let (_s, mut h) = strip_window(&dir, false, 290.0);
        app_mut(&mut h).ui.prepare.show_kept_waste = true;
        let view = if prepare {
            app_mut(&mut h).ui.workspace = Workspace::Prepare;
            wait_for_workers(&mut h);
            app(&h).ui.cut.view
        } else {
            to_layout(&mut h);
            wait_for_workers(&mut h);
            app(&h).ui.prepare.view
        };
        // The lines of the waste rise. The swatch of the legend is not on
        // the canvas.
        let mut clips = Vec::new();
        // output: painted again in every frame.
        for c in &h.output().shapes {
            if let egui::Shape::LineSegment { points: [a, b], .. } = &c.shape {
                let d = *b - *a;
                if d.y < -40.0 && (d.x + d.y).abs() < 0.1 {
                    clips.push(c.clip_rect);
                }
            }
        }
        assert!(!clips.is_empty(), "{prepare}");
        let edge = view.mm_to_screen(kurbo::Point::new(286.0, 0.0)).x;
        assert!(clips.iter().all(|c| c.right() < edge + 0.1), "{prepare}");
    }
}

/// On the strip an object still lies on the roll, so its line has the colour
/// it has in the middle. Past the far edge it has to read on the canvas too.
#[test]
fn a_line_on_the_strip_reads_on_the_roll() {
    let colour = |x: f64| {
        let dir = tempfile::tempdir().unwrap();
        let s = session(&dir);
        s.lock().unwrap().prefs.theme = flatcraft_engine::prefs::Theme::Dark;
        let m = common::reach::cameo(&s);
        on_a_roll(&s, 300.0, true);
        rect_at(&s, x, 20.0, 8.0, 40.0);
        plotter_at(&s, &m, [14.0, 14.8]);
        let mut h = reach_window(&dir, &s);
        to_layout(&mut h);
        wait_for_workers(&mut h);
        let view = app(&h).ui.prepare.view;
        let at = view.rect_to_screen(kurbo::Rect::new(x, 20.0, x + 8.0, 60.0));
        let lines = painted(&h).into_iter().filter_map(|s| match s {
            egui::Shape::Path(p) => {
                let r = egui::Rect::from_points(&p.points);
                let is = (r.min - at.min).length() < 1.0 && (r.max - at.max).length() < 1.0;
                (is && p.stroke.width > 0.0).then_some(format!("{:?}", p.stroke.color))
            }
            _ => None,
        });
        let lines: Vec<_> = lines.collect();
        assert!(!lines.is_empty(), "{x}");
        lines
    };
    let middle = colour(100.0);
    assert_eq!(colour(-12.0), middle);
    assert_ne!(colour(282.0), middle);
}
