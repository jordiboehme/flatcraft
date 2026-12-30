//! The roll on the Job card and the canvas.

use crate::common;
use common::RunPlan;

use common::prepare::type_into;
use common::*;
use egui_kittest::kittest::Queryable as _;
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
