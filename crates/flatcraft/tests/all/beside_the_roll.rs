//! On a roll with Start at the origin on only the size of a job counts:
//! Layout says nothing about where its objects lie.

use crate::common;

use common::RunPlan;
use common::*;
use egui_kittest::kittest::Queryable as _;
use flatcraft::ui::Workspace;
use flatcraft::ui::cut::{CUT_SELECTED_ALONE, SEND_MENU};
use flatcraft::ui::prepare::Snapshot;
use flatcraft::ui::rails::{Dot, job_dot};
use flatcraft::ui::report::{BESIDE, BESIDE_CARD, BESIDE_CARD_ROLL};
use flatcraft_engine::prefs::PanelUser;
use flatcraft_engine::session::Origin;
use flatcraft_mcp::SharedSession;
use flatcraft_path::Region;
use serde_json::{Value, json};

const JINKA: &str = "jinka-xl-pro-1351";

fn run(s: &SharedSession, id: &str, params: Value) -> Value {
    s.lock().unwrap().execute(id, params, Origin::User).unwrap()
}

fn rect_at(s: &SharedSession, x: f64, y: f64, w: f64, h: f64) -> u64 {
    run(
        s,
        "object.add_basic_shape",
        json!({ "kind": "rectangle", "settings": { "width_mm": w, "height_mm": h },
                "center_mm": [x + w / 2.0, y + h / 2.0] }),
    )["id"]
        .as_u64()
        .unwrap()
}

/// A Jinka with a roll 200 mm wide.
fn jinka(dir: &tempfile::TempDir) -> SharedSession {
    let s = session(dir);
    s.lock().unwrap().prefs.panel_settings = PanelUser::Open;
    run(&s, "job.set_plotter", json!({ "id": JINKA }));
    run(&s, "job.set_media", json!({ "id": "roll" }));
    run(&s, "job.set_roll_width", json!({ "width_mm": 200 }));
    s
}

fn layout(dir: &tempfile::TempDir, s: &SharedSession) -> AppHarness {
    run(s, "object.select", json!({ "ids": [] }));
    let mut h = harness_sized(dir, s.clone(), [1400.0, 900.0], 8, |a| a);
    to_layout(&mut h);
    wait_for_workers(&mut h);
    h
}

fn snap(h: &mut AppHarness) -> Snapshot {
    let ctx = h.ctx.clone();
    flatcraft::ui::prepare::snapshot(app_mut(h), &ctx)
}

fn switch(s: &SharedSession, on: bool) {
    run(s, "job.set_start_at_origin", json!({ "on": on }));
}

#[test]
fn layout_says_nothing_about_a_design_beside_the_roll() {
    let places = [
        (-60.0, 20.0),
        (400.0, 20.0),
        (50.0, -90.0),
        (50.0, 9000.0),
        (-10.0, 20.0),
    ];
    for (x, y) in places {
        let dir = tempfile::tempdir().unwrap();
        let s = jinka(&dir);
        rect_at(&s, x, y, 20.0, 20.0);
        let mut h = layout(&dir, &s);
        assert!(h.query_by_label_contains("cutting area").is_none());
        assert!(h.query_by_label_contains("too wide").is_none());
        let sn = snap(&mut h);
        assert_eq!(sn.outside_area(), 0);
        assert_eq!(job_dot(&sn, None), Dot::Ready, "{x}, {y}");
        // Zoom to fit shows it.
        let shown = sn.view_rect(sn.mat.as_ref().unwrap());
        let b = kurbo::Rect::new(x, y, x + 20.0, y + 20.0);
        assert!(shown.union(b) == shown, "{shown:?}");
        // With the switch off, today's words.
        switch(&s, false);
        h.run_plan();
        h.get_by_label("1 object is outside or sticking out of the cutting area.");
        assert_eq!(job_dot(&snap(&mut h), None), Dot::Warning);
    }
}

#[test]
fn too_wide_says_the_same_in_layout_and_prepare() {
    let dir = tempfile::tempdir().unwrap();
    let s = jinka(&dir);
    rect_at(&s, -500.0, 20.0, 194.87, 20.0);
    let mut h = layout(&dir, &s);
    let sn = snap(&mut h);
    let text = sn.too_large().expect("too wide").size.text();
    assert!(text.starts_with("The job is 0.1 mm too wide for the roll."));
    assert_eq!(h.query_all_by_label(&text).count(), 1);
    // All of it can be read: it wraps inside the canvas.
    let shown = h.get_by_label(&text).rect();
    let canvas = app(&h).ui.prepare.canvas_rect;
    assert!(canvas.contains_rect(shown), "{shown:?} {canvas:?}");
    assert_eq!(job_dot(&sn, None), Dot::Warning);
    h.get_by_label(&text).hover();
    h.run_plan();
    let hint = "It does not matter where it lies in Layout, only how large it is.";
    assert!(h.query_by_label_contains(hint).is_some(), "its card");
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    wait_for_workers(&mut h);
    h.get_by_label_contains(&text);
    assert!(h.query_by_label_contains("cutting area").is_none());
    // Agents read the same.
    let r = run(&s, "document.check", json!({}));
    assert_eq!(r["issues"][0]["message"], text);
}

/// How much of the roll the job uses, wherever Layout has it.
#[test]
fn the_mat_card_says_what_the_moved_job_uses() {
    let dir = tempfile::tempdir().unwrap();
    let s = jinka(&dir);
    rect_at(&s, 50.0, 2000.0, 20.0, 20.0);
    let mut h = layout(&dir, &s);
    // 5 mm, the design, the blade offset and 0.05 mm: not 2 m.
    let card = flatcraft::ui::prepare::mat_card(&snap(&mut h));
    assert!(card.contains("Uses 25 mm of the roll."), "{card}");
    assert!(
        card.contains("only the size of your design counts"),
        "{card}"
    );
    switch(&s, false);
    h.run_plan();
    let card = flatcraft::ui::prepare::mat_card(&snap(&mut h));
    assert!(card.contains("Uses 2030 mm of the roll."), "{card}");
    assert!(card.contains("A roll starts at its top edge"), "{card}");
}

/// The overlay of what stays lies over the objects, wherever they are.
#[test]
fn what_stays_can_be_picked_beside_the_roll() {
    let dir = tempfile::tempdir().unwrap();
    let s = jinka(&dir);
    let id = rect_at(&s, -300.0, -200.0, 40.0, 40.0);
    let mut h = layout(&dir, &s);
    run(&s, "object.select", json!({ "ids": [id] }));
    app_mut(&mut h).ui.prepare.fit_pending = true;
    h.run_plan();
    let sn = snap(&mut h);
    app_mut(&mut h).ui.prepare.keep_pick = flatcraft::ui::keep_pick::KeepPick::start(&sn, &[id]);
    wait_for_workers(&mut h);
    let job = app(&h).ui.cut.job().expect("a plan beside the roll");
    assert!(job.start.is_some());
    let hovered = |h: &mut AppHarness, x: f64, y: f64| {
        let at = app(h).ui.prepare.view.mm_to_screen(kurbo::Point::new(x, y));
        h.event(egui::Event::PointerMoved(at));
        h.run_plan();
        let hit = app(h).ui.prepare.keep_pick.as_ref().unwrap().hover;
        hit.map(|r| r.region)
    };
    let (inside, sheet) = (
        hovered(&mut h, -280.0, -180.0),
        hovered(&mut h, -262.0, -157.0),
    );
    assert_eq!(inside, Some(Region::Shape), "inside the square");
    assert_eq!(sheet, Some(Region::Sheet), "the sheet beside it");
}

/// Send selected only says that a part of a too large job starts on its own.
#[test]
fn the_send_menu_says_that_a_part_starts_on_its_own() {
    for (far, alone) in [(500.0, true), (100.0, false)] {
        let dir = tempfile::tempdir().unwrap();
        let s = jinka(&dir);
        let a = rect_at(&s, 10.0, 20.0, 20.0, 20.0);
        rect_at(&s, far, 20.0, 20.0, 20.0);
        let mut h = layout(&dir, &s);
        run(&s, "object.select", json!({ "ids": [a] }));
        app_mut(&mut h).ui.workspace = Workspace::Prepare;
        wait_for_workers(&mut h);
        h.get_by_role_and_label(egui::accesskit::Role::Button, SEND_MENU)
            .click();
        h.run_plan();
        h.get_by_role_and_label(
            egui::accesskit::Role::Button,
            flatcraft::ui::cut::CUT_SELECTED,
        )
        .hover();
        h.run_plan();
        assert_eq!(
            h.query_by_label_contains(CUT_SELECTED_ALONE).is_some(),
            alone
        );
    }
}

/// An import beside the roll is no reason to move it, one on the design is.
#[test]
fn an_import_beside_the_roll_is_left_there() {
    let dir = tempfile::tempdir().unwrap();
    let s = jinka(&dir);
    rect_at(&s, 0.0, 0.0, 60.0, 60.0);
    let mut h = layout(&dir, &s);
    let file = dir.path().join("sticker.svg");
    std::fs::write(
        &file,
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="100mm" viewBox="0 0 100 100"><rect x="20" y="20" width="20" height="20"/></svg>"#,
    )
    .unwrap();
    let ctx = h.ctx.clone();
    app_mut(&mut h).apply(&ctx, vec![flatcraft::ui::Action::Dropped(vec![file])]);
    wait_for_workers(&mut h);
    let card = app(&h).ui.prepare.report.clone().expect("a card");
    assert!(card.beside && card.anywhere);
    h.get_by_role_and_label(egui::accesskit::Role::Button, BESIDE)
        .hover();
    h.run_plan();
    h.get_by_label(BESIDE_CARD_ROLL);
    assert!(h.query_by_label(BESIDE_CARD).is_none());
    run(
        &s,
        "object.move",
        json!({ "ids": [card.ids[0]], "x_mm": -300, "y_mm": 0 }),
    );
    wait_for_workers(&mut h);
    assert!(app(&h).ui.prepare.report.as_ref().is_none_or(|c| !c.beside));
}
