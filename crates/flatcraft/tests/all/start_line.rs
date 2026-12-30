//! Prepare on a roll: the switch "Start at the origin", the distance from
//! the edge, the start line, and that all of the picture lies where the
//! plan cuts.

use crate::common;

use common::RunPlan;
use common::prepare::disabled;
use common::*;
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use flatcraft::ui::cut::{MOVED_CARD, NOT_MOVED_CARD, START_LINE_UNKNOWN, placed_at, start_line};
use flatcraft::ui::cut_bar::{self, BarGroup, START, START_CARD, START_GAP, START_GAP_OFF};
use flatcraft::ui::prepare::{Snapshot, mat_card};
use flatcraft::ui::settings_window::{ROLL_GAP, search};
use flatcraft::ui::{Workspace, jobs::preview};
use flatcraft_engine::prefs::{PanelUser, Preferences};
use flatcraft_engine::session::Origin;
use flatcraft_engine::start::Edge;
use flatcraft_mcp::SharedSession;
use kurbo::{Point, Rect};
use serde_json::{Value, json};

const JINKA: &str = "jinka-xl-pro-1351";
const CAMEO: &str = "silhouette-cameo-2";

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
    run(&s, "job.set_plotter", json!({ "id": JINKA }));
    run(&s, "job.set_media", json!({ "id": "roll" }));
    run(&s, "job.set_roll_width", json!({ "width_mm": 200 }));
    s
}

/// A Cameo 2 with a roll 304.8 mm wide.
fn cameo(dir: &tempfile::TempDir) -> SharedSession {
    let s = session(dir);
    run(&s, "job.set_plotter", json!({ "id": CAMEO }));
    run(&s, "job.set_media", json!({ "id": "no-mat" }));
    s
}

fn window(dir: &tempfile::TempDir, s: &SharedSession, size: [f32; 2]) -> AppHarness {
    s.lock().unwrap().prefs.panel_settings = PanelUser::Open;
    run(s, "object.select", json!({ "ids": [] }));
    let mut h = harness_sized(dir, s.clone(), size, 8, |a| a);
    to_prepare(&mut h);
    h
}

fn prepare(dir: &tempfile::TempDir, s: &SharedSession) -> AppHarness {
    window(dir, s, [1400.0, 900.0])
}

fn to_prepare(h: &mut AppHarness) {
    app_mut(h).ui.workspace = Workspace::Prepare;
    wait_for_workers(h);
}

fn layout(h: &mut AppHarness) {
    to_layout(h);
    wait_for_workers(h);
}

fn snap(h: &mut AppHarness) -> Snapshot {
    let ctx = h.ctx.clone();
    flatcraft::ui::prepare::snapshot_with(app_mut(h), &ctx, true)
}

fn switch(h: &mut AppHarness, s: &SharedSession, params: Value) {
    run(s, "job.set_start_at_origin", params);
    wait_for_workers(h);
}

/// Where Prepare draws the box of object `id`.
fn shown(sn: &Snapshot, id: u64) -> Rect {
    let b = sn.object(id).unwrap().bounds().unwrap();
    placed_at(sn, id).map_or(b, |a| a.transform_rect_bbox(b))
}

fn near(a: Rect, b: Rect) -> bool {
    let d = [a.x0 - b.x0, a.y0 - b.y0, a.x1 - b.x1, a.y1 - b.y1];
    d.iter().all(|d| d.abs() < 0.02)
}

/// The box of the cuts of the plan shown, without the warm-up cut.
fn planned(h: &AppHarness) -> Rect {
    let job = app(h).ui.cut.job().expect("a plan");
    job.plan
        .toolpaths
        .iter()
        .filter(|t| t.kind == flatcraft_path::ToolpathKind::Cut)
        .flat_map(|t| t.points.iter())
        .map(|p| Rect::from_points(*p, *p))
        .reduce(|a, b| a.union(b))
        .unwrap()
}

/// The filled boxes on the canvas as wide as the roll, in mm, without the
/// band at its start.
fn sheets(h: &AppHarness, view: flatcraft::ui::canvas::CanvasView, width: f64) -> Vec<Rect> {
    let band = app(h).tokens.start_band;
    painted(h)
        .iter()
        .filter_map(|s| match s {
            egui::Shape::Rect(r) if r.fill != egui::Color32::TRANSPARENT && r.fill != band => {
                let (a, b) = (view.screen_to_mm(r.rect.min), view.screen_to_mm(r.rect.max));
                Some(Rect::from_points(a, b))
            }
            _ => None,
        })
        .filter(|r| r.x0.abs() < 0.1 && (r.x1 - width).abs() < 0.1)
        .collect()
}

fn line(h: &mut AppHarness) -> (f64, Point) {
    let (line, dot) = start_line(&snap(h)).expect("a start line");
    assert_eq!(line.p0.y, line.p1.y);
    assert_eq!(dot.y, line.p0.y);
    (line.p0.y, dot)
}

fn card_of(h: &mut AppHarness, name: &str, text: &str) -> bool {
    let text = &flatcraft::ui::groups::full(text);
    h.ctx
        .global_style_mut(|st| st.interaction.tooltip_delay = 0.0);
    h.get_by_label(name).hover();
    h.run_plan();
    let found = h.query_all_by_label_contains(text).next().is_some();
    h.event(egui::Event::PointerGone);
    h.run_plan();
    found
}

fn open_list(h: &mut AppHarness) {
    h.get_by_label(&cut_bar::footer_name(BarGroup::Machine))
        .click();
    h.run_plan();
}

fn type_gap(h: &mut AppHarness, name: &str, text: &str) {
    h.get_by_label(name).click();
    h.run_plan();
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.run_plan();
    if text.is_empty() {
        h.key_press(egui::Key::Backspace);
    } else {
        h.get_by_label(name).type_text(text);
    }
    h.run_plan();
    h.key_press(egui::Key::Enter);
    wait_for_workers(h);
}

fn gap(s: &SharedSession) -> Option<f64> {
    s.lock().unwrap().doc().document.job.start_gap_mm
}

#[test]
fn the_switch_shows_only_on_a_roll() {
    let dir = tempfile::tempdir().unwrap();
    let s = cameo(&dir);
    rect_at(&s, 100.0, 100.0, 20.0, 20.0);
    let mut h = prepare(&dir, &s);
    h.get_by_role_and_label(Role::CheckBox, START);
    open_list(&mut h);
    // On the bar, and by its name in the list.
    assert_eq!(h.query_all_by_label(START).count(), 2);
    h.get_by_label(START_GAP);
    // Its label shows whole.
    assert!(painted_texts(&h).iter().any(|t| t == START_GAP));
    run(&s, "job.set_media", json!({ "id": "mat-12x12" }));
    wait_for_workers(&mut h);
    assert!(h.query_by_label(START).is_none());
    assert!(h.query_by_label(START_GAP).is_none());
    assert!(start_line(&snap(&mut h)).is_none());
}

#[test]
fn the_switch_moves_the_job_and_layout_stays() {
    let dir = tempfile::tempdir().unwrap();
    let s = cameo(&dir);
    let id = rect_at(&s, 100.0, 500.0, 20.0, 20.0);
    let mut h = prepare(&dir, &s);
    let at_origin = Rect::new(5.0, 5.0, 25.0, 25.0);
    let in_layout = Rect::new(100.0, 500.0, 120.0, 520.0);
    let sn = snap(&mut h);
    assert!(near(shown(&sn, id), at_origin), "{:?}", shown(&sn, id));
    assert!(planned(&h).inflate(0.6, 0.6).union(at_origin) == planned(&h).inflate(0.6, 0.6));
    let undo = undo_len(&s);
    h.get_by_role_and_label(Role::CheckBox, START).click();
    wait_for_workers(&mut h);
    assert_eq!(undo_len(&s), undo + 1);
    assert!(near(shown(&snap(&mut h), id), in_layout));
    assert!((planned(&h).y0 - 500.0).abs() < 0.6);
    // The view shows all of the roll that is used now.
    let view = app(&h).ui.cut.view;
    let canvas = app(&h).ui.cut.canvas_rect;
    assert!(canvas.contains(view.mm_to_screen(Point::new(110.0, 510.0))));
    h.get_by_role_and_label(Role::CheckBox, START).click();
    wait_for_workers(&mut h);
    assert_eq!(undo_len(&s), undo + 2);
    assert!(near(shown(&snap(&mut h), id), at_origin));
    layout(&mut h);
    let sn = snap(&mut h);
    assert!(placed_at(&sn, id).is_none());
    assert!(near(shown(&sn, id), in_layout));
}

/// Mirrored for iron-on: the objects flip first, then they move, like the
/// plan.
#[test]
fn a_flipped_object_moves_too() {
    let dir = tempfile::tempdir().unwrap();
    let s = jinka(&dir);
    let wide = rect_at(&s, 20.0, 60.0, 40.0, 10.0);
    let small = rect_at(&s, 100.0, 300.0, 10.0, 10.0);
    run(&s, "job.set_mirror", json!({ "mirror": "layout" }));
    let mut h = prepare(&dir, &s);
    let sn = snap(&mut h);
    assert!(sn.place.flip.is_some());
    let input = sn.step_input.clone().unwrap().unwrap();
    for id in [wide, small] {
        let o = input.objects.iter().find(|o| o.id.0 == id).unwrap();
        let cut = o.transform.affine(o.local_bounds);
        let cut = cut.transform_rect_bbox(o.local_bounds);
        assert!(near(shown(&sn, id), cut), "{:?} {cut:?}", shown(&sn, id));
    }
    // The wide one is right of the small one now, at the origin's corner.
    assert!(shown(&sn, wide).x0 > shown(&sn, small).x0);
    let all = shown(&sn, wide).union(shown(&sn, small));
    assert!((all.x1 - 195.0).abs() < 0.02, "{all:?}");
}

#[test]
fn the_line_is_at_the_start_edge() {
    let dir = tempfile::tempdir().unwrap();
    let s = jinka(&dir);
    rect_at(&s, 90.0, 100.0, 20.0, 20.0);
    let mut h = prepare(&dir, &s);
    let (y, dot) = line(&mut h);
    assert!((y - 30.28).abs() < 1e-6, "{y}");
    assert_eq!(dot.x, 200.0);
    // As long as the medium that is sent.
    let sent = |h: &AppHarness| app(h).ui.cut.job().unwrap().media.grid.height_mm;
    assert!((sent(&h) - y).abs() < 1e-9);
    switch(&mut h, &s, json!({ "on": false }));
    let (y, dot) = line(&mut h);
    assert!((y - 135.0).abs() < 1e-6, "{y}");
    assert_eq!(dot.x, 200.0);
    assert!((sent(&h) - y).abs() < 1e-9);

    let dir = tempfile::tempdir().unwrap();
    let s = cameo(&dir);
    rect_at(&s, 90.0, 100.0, 20.0, 20.0);
    let mut h = prepare(&dir, &s);
    for on in [true, false] {
        switch(&mut h, &s, json!({ "on": on }));
        assert_eq!(line(&mut h), (0.0, Point::ZERO));
    }
    // Its words and its dot are on the canvas, beyond the line.
    let words = h.get_by_label(START_LINE_UNKNOWN).rect();
    let canvas = app(&h).ui.cut.canvas_rect;
    assert!(canvas.contains_rect(words), "{words:?} {canvas:?}");
    let origin = app(&h).ui.cut.view.mm_to_screen(Point::ZERO);
    assert!(words.bottom() <= origin.y);
    let t = app(&h).tokens;
    let dot = painted(&h).into_iter().any(|s| {
        matches!(s, egui::Shape::Circle(c)
            if c.fill == t.start_band
                && c.stroke == egui::Stroke::new(2.0, t.start_band_ink)
                && c.radius == 5.0
                && c.center.distance(origin) < 0.1)
    });
    assert!(dot);
    // Layout has none.
    layout(&mut h);
    assert!(start_line(&snap(&mut h)).is_none());
    assert!(h.query_by_label(START_LINE_UNKNOWN).is_none());
}

#[test]
fn the_roll_goes_on_at_the_other_end() {
    let dir = tempfile::tempdir().unwrap();
    let s = jinka(&dir);
    rect_at(&s, 90.0, 100.0, 20.0, 20.0);
    let mut h = prepare(&dir, &s);
    for (on, end) in [(true, 30.28), (false, 135.0)] {
        switch(&mut h, &s, json!({ "on": on }));
        let drawn = sheets(&h, app(&h).ui.cut.view, 200.0);
        let above = drawn.iter().filter(|r| r.y0 < -1.0).count();
        assert_eq!(above, 1, "{on}: {drawn:?}");
        assert!(drawn.iter().all(|r| r.y1 < end + 0.1), "{on}: {drawn:?}");
        assert_eq!(snap(&mut h).roll.unwrap().edge, Edge::Bottom);
    }
    // In Layout below, as before.
    for on in [true, false] {
        run(&s, "job.set_start_at_origin", json!({ "on": on }));
        layout(&mut h);
        let drawn = sheets(&h, app(&h).ui.prepare.view, 200.0);
        assert!(drawn.iter().all(|r| r.y0 > -0.1), "{on}: {drawn:?}");
        assert!(drawn.iter().any(|r| r.y0 > 130.0), "{on}: {drawn:?}");
    }
    // Where the feed is not mirrored it goes on below.
    let dir = tempfile::tempdir().unwrap();
    let s = cameo(&dir);
    rect_at(&s, 90.0, 100.0, 20.0, 20.0);
    let h = prepare(&dir, &s);
    let drawn = sheets(&h, app(&h).ui.cut.view, 304.8);
    assert!(drawn.iter().all(|r| r.y0 > -0.1), "{drawn:?}");
    assert!(drawn.iter().any(|r| r.y0 > 50.0), "{drawn:?}");
}

#[test]
fn the_card_says_why_it_lies_elsewhere() {
    let dir = tempfile::tempdir().unwrap();
    let s = jinka(&dir);
    let id = rect_at(&s, 90.0, 100.0, 20.0, 20.0);
    let mut h = prepare(&dir, &s);
    assert!(card_of(&mut h, START_LINE_UNKNOWN, MOVED_CARD));
    switch(&mut h, &s, json!({ "on": false }));
    assert!(card_of(&mut h, START_LINE_UNKNOWN, START_GAP_OFF));
    assert!(!card_of(&mut h, START_LINE_UNKNOWN, NOT_MOVED_CARD));
    assert!(!card_of(&mut h, START_LINE_UNKNOWN, MOVED_CARD));
    // Nothing is sent yet: then it does not speak of a job.
    switch(&mut h, &s, json!({ "on": true }));
    run(&s, "object.delete", json!({ "ids": [id] }));
    wait_for_workers(&mut h);
    assert!(card_of(
        &mut h,
        START_LINE_UNKNOWN,
        "There is nothing to send yet."
    ));
    assert!(!card_of(&mut h, START_LINE_UNKNOWN, "Your job"));
    assert!(card_of(&mut h, START, "There is nothing to send yet."));
}

#[test]
fn the_distance_moves_the_line_away() {
    let dir = tempfile::tempdir().unwrap();
    let s = jinka(&dir);
    let id = rect_at(&s, 90.0, 100.0, 20.0, 20.0);
    let mut h = prepare(&dir, &s);
    open_list(&mut h);
    let undo = undo_len(&s);
    type_gap(&mut h, START_GAP, "40");
    assert_eq!(gap(&s), Some(40.0));
    assert_eq!(undo_len(&s), undo + 1);
    assert!((line(&mut h).0 - 65.28).abs() < 1e-6);
    let sn = snap(&mut h);
    // Across it keeps the default.
    assert!(near(shown(&sn, id), Rect::new(175.0, 5.28, 195.0, 25.28)));
}

#[test]
fn zero_is_shown_where_it_is_cut() {
    let ahead = "with 0 the design still lies 0.28 mm in.";
    let dir = tempfile::tempdir().unwrap();
    let s = jinka(&dir);
    let id = rect_at(&s, 90.0, 100.0, 20.0, 20.0);
    run(&s, "job.set_start_at_origin", json!({ "distance_mm": 0 }));
    let mut h = prepare(&dir, &s);
    assert!((line(&mut h).0 - 25.56).abs() < 1e-6);
    let at = shown(&snap(&mut h), id);
    assert!(near(at, Rect::new(179.72, 5.28, 199.72, 25.28)), "{at:?}");
    let cut = planned(&h);
    assert!(cut.x1 < 200.0 && cut.y1 < 25.56, "{cut:?}");
    open_list(&mut h);
    let field = format!("{START_GAP} (modified)");
    assert!(card_of(&mut h, &field, ahead));

    let dir = tempfile::tempdir().unwrap();
    let s = cameo(&dir);
    let id = rect_at(&s, 90.0, 100.0, 20.0, 20.0);
    run(&s, "job.set_start_at_origin", json!({ "distance_mm": 0 }));
    let mut h = prepare(&dir, &s);
    assert!(near(
        shown(&snap(&mut h), id),
        Rect::new(0.0, 0.0, 20.0, 20.0)
    ));
    open_list(&mut h);
    assert!(card_of(&mut h, &field, "0 starts right at the origin."));
    assert!(!card_of(&mut h, &field, "still lies"));
}

/// A distance that does not fit gets smaller, and the card says so.
#[test]
fn the_card_says_the_real_distance() {
    let dir = tempfile::tempdir().unwrap();
    let s = jinka(&dir);
    rect_at(&s, 0.0, 100.0, 192.0, 20.0);
    let mut h = prepare(&dir, &s);
    let start = snap(&mut h).place.start.expect("it fits");
    assert!(start.across_mm < 4.9);
    open_list(&mut h);
    let says = cut_bar::start_gap_smaller("5 mm", "5 mm", "2.72 mm");
    assert!(card_of(&mut h, START_GAP, &says), "{start:?}");
    // It names the distance that did not fit, not the one along the feed.
    switch(&mut h, &s, json!({ "distance_mm": 40 }));
    let says = cut_bar::start_gap_smaller("5 mm", "40 mm", "2.72 mm");
    let field = format!("{START_GAP} (modified)");
    assert!(card_of(&mut h, &field, &says));
}

#[test]
fn the_default_comes_from_settings() {
    for word in ["origin", "vinyl"] {
        assert!(search(word).iter().any(|r| r.id == "roll_start_gap_mm"));
    }
    let dir = tempfile::tempdir().unwrap();
    let s = jinka(&dir);
    rect_at(&s, 90.0, 100.0, 20.0, 20.0);
    let mut h = prepare(&dir, &s);
    let set = |h: &mut AppHarness, text: &str| {
        h.get_by_role_and_label(Role::Button, "Settings").click();
        h.run_plan();
        h.get_by_role_and_label(Role::Tab, "Jobs").click();
        h.run_plan();
        type_gap(h, ROLL_GAP, text);
        h.get_by_label("OK").click();
        wait_for_workers(h);
        Preferences::load(dir.path()).roll_start_gap()
    };
    assert_eq!(set(&mut h, "0"), 0.0);
    assert_eq!(set(&mut h, "101"), 0.0);
    assert!((line(&mut h).0 - 25.56).abs() < 1e-6);
    assert_eq!(set(&mut h, "12"), 12.0);
    assert!((line(&mut h).0 - 37.28).abs() < 1e-6);
    // The project's field shows it, dimmed.
    let dim = app(&h).tokens.text_dim;
    let dimmed = |h: &AppHarness, text: &str| {
        let at = h.query_all_by_label_contains(START_GAP).last().unwrap();
        let at = at.rect();
        painted(h).iter().any(|s| match s {
            egui::Shape::Text(t) if t.galley.text() == text && at.contains(t.pos) => {
                t.galley.job.sections[0].format.color == dim
            }
            _ => false,
        })
    };
    open_list(&mut h);
    assert_eq!(field_text(&h, START_GAP), "12");
    assert!(dimmed(&h, "12"));
    // One of its own stays, also when it is the same number.
    type_gap(&mut h, START_GAP, "20");
    assert_eq!(gap(&s), Some(20.0));
    let own = format!("{START_GAP} (modified)");
    assert!(!dimmed(&h, "20"));
    s.lock()
        .unwrap()
        .update_prefs(|p| p.roll_start_gap_mm = 7.0)
        .unwrap();
    wait_for_workers(&mut h);
    assert_eq!(field_text(&h, &own), "20");
    // Empty and the arrow take the default again.
    type_gap(&mut h, &own, "");
    assert_eq!(gap(&s), None);
    assert_eq!(field_text(&h, START_GAP), "7");
    type_gap(&mut h, START_GAP, "20");
    h.get_by_label("Reset distance from the edge").click();
    wait_for_workers(&mut h);
    assert_eq!(gap(&s), None);
    // The number that is shown can be typed: then it is the project's own.
    // Going through the field without typing changes nothing.
    let undo = undo_len(&s);
    h.get_by_label(START_GAP).click();
    h.run_plan();
    h.key_press(egui::Key::Enter);
    h.run_plan();
    assert_eq!((gap(&s), undo_len(&s)), (None, undo));
    for text in ["7", "7.0"] {
        type_gap(&mut h, START_GAP, text);
        assert_eq!(gap(&s), Some(7.0), "{text}");
        assert_eq!(field_text(&h, &own), "7");
        run(
            &s,
            "job.set_start_at_origin",
            json!({ "distance_mm": null }),
        );
        wait_for_workers(&mut h);
    }
    // Nothing to set while the job stays where Layout has it.
    switch(&mut h, &s, json!({ "on": false }));
    assert!(disabled(&h, START_GAP));
    assert!(card_of(&mut h, START_GAP, START_GAP_OFF));
}

#[test]
fn a_job_beside_the_roll_starts_at_the_origin_too() {
    for (x, y) in [(400.0, 20.0), (-90.0, -70.0), (50.0, 9000.0)] {
        let dir = tempfile::tempdir().unwrap();
        let s = jinka(&dir);
        let id = rect_at(&s, x, y, 20.0, 20.0);
        let mut h = prepare(&dir, &s);
        let sn = snap(&mut h);
        let at = Rect::new(175.0, 5.28, 195.0, 25.28);
        assert!(near(shown(&sn, id), at), "{:?}", shown(&sn, id));
        assert!((line(&mut h).0 - 30.28).abs() < 1e-6);
        // The view shows the roll, not the place in Layout.
        let view = app(&h).ui.cut.view;
        assert!(view.px_per_mm > 2.0, "{}", view.px_per_mm);
        assert!(card_of(&mut h, START_LINE_UNKNOWN, MOVED_CARD));
    }
}

/// The refused job is shown as in Layout: no line says where it is cut.
#[test]
fn a_job_that_is_too_large_has_no_start() {
    let dir = tempfile::tempdir().unwrap();
    let s = jinka(&dir);
    rect_at(&s, 20.0, 20.0, 250.0, 20.0);
    let mut h = prepare(&dir, &s);
    let sn = snap(&mut h);
    let why = sn.too_large().unwrap().size.text();
    assert!(start_line(&sn).is_none());
    assert!(h.query_by_label(START_LINE_UNKNOWN).is_none());
    assert!(card_of(&mut h, START, &why));
    // Send stays off, and the switch still works.
    assert!(!disabled(&h, START));
}

#[test]
fn the_mat_card_counts_the_moved_roll() {
    let dir = tempfile::tempdir().unwrap();
    let s = cameo(&dir);
    rect_at(&s, 100.0, 500.0, 20.0, 20.0);
    let mut h = prepare(&dir, &s);
    assert!(mat_card(&snap(&mut h)).contains("Uses 55 mm of the roll."));
    switch(&mut h, &s, json!({ "on": false }));
    assert!(mat_card(&snap(&mut h)).contains("Uses 530 mm of the roll."));
}

/// In a small window the Send of the folded panel lies over the canvas. The
/// band and the words of a job that starts at the lower end stay clear of it,
/// until the person moves the view.
#[test]
fn the_send_card_never_hides_the_start() {
    let dir = tempfile::tempdir().unwrap();
    let s = jinka(&dir);
    rect_at(&s, 60.0, 300.0, 60.0, 40.0);
    let mut h = window(&dir, &s, [900.0, 600.0]);
    h.run_plan();
    let send = app(&h).ui.cut.compact_send_rect.expect("a folded panel");
    let words = h.get_by_label(START_LINE_UNKNOWN).rect();
    assert!(!send.intersects(words), "{send:?} {words:?}");
    let view = app(&h).ui.cut.view;
    let end = view.mm_to_screen(line(&mut h).1);
    assert!(end.y + 12.0 <= send.top(), "{end:?} {send:?}");
    // All of the roll that is used shows too.
    let canvas = app(&h).ui.cut.canvas_rect;
    assert!(canvas.contains(view.mm_to_screen(Point::new(0.0, 0.0))));
    app_mut(&mut h).ui.cut.view.offset.y += 40.0;
    let moved = app(&h).ui.cut.view;
    h.run_plan();
    assert_eq!(app(&h).ui.cut.view, moved);
}

/// The switch takes its room from the Mat, so nothing moves.
#[test]
fn the_machine_group_keeps_its_width() {
    for w in [900.0, 1400.0, 1700.0] {
        let dir = tempfile::tempdir().unwrap();
        let s = cameo(&dir);
        rect_at(&s, 100.0, 100.0, 20.0, 20.0);
        let mut h = window(&dir, &s, [w, 900.0]);
        let footer = |h: &AppHarness| {
            let g = cut_bar::footer_name(BarGroup::Machine);
            h.get_by_label(&g).rect()
        };
        let with = footer(&h);
        let sw = h.get_by_role_and_label(Role::CheckBox, START).rect();
        let machine = h.get_by_role_and_label(Role::ComboBox, "Machine").rect();
        assert!(
            (sw.right() - machine.right()).abs() < 1.0,
            "{w}: {sw:?} {machine:?}"
        );
        assert!(
            sw.left()
                >= h.get_by_role_and_label(Role::ComboBox, "Mat")
                    .rect()
                    .right()
        );
        run(&s, "job.set_media", json!({ "id": "mat-12x12" }));
        wait_for_workers(&mut h);
        h.run_plan();
        assert!((footer(&h).width() - with.width()).abs() < 1.0, "{w}");
    }
}

#[test]
fn the_switch_is_dimmed_on_an_export() {
    let dir = tempfile::tempdir().unwrap();
    let plotters = dir.path().join("profiles").join("plotters");
    std::fs::create_dir_all(&plotters).unwrap();
    // No preset of FlatCraft's exports on a roll, a person's own can.
    std::fs::write(
        plotters.join("export-roll.toml"),
        "id = \"export-roll\"\nname = \"Export on a roll\"\ninherits = \"silhouette-studio-basic-dxf\"\nmedia = [ { id = \"roll\", name = \"Roll\", kind = \"Roll\", width_mm = 300.0, height_mm = 3000.0, calibrated = false, grid = { origin_x_mm = 0.0, origin_y_mm = 0.0, width_mm = 300.0, height_mm = 3000.0 } } ]\n",
    )
    .unwrap();
    let s = session(&dir);
    run(&s, "job.set_plotter", json!({ "id": "export-roll" }));
    run(&s, "job.set_media", json!({ "id": "roll" }));
    rect_at(&s, 100.0, 100.0, 20.0, 20.0);
    let mut h = prepare(&dir, &s);
    assert!(disabled(&h, START));
    let why = "This machine writes a file for another app. Place the design there.";
    assert!(card_of(&mut h, START, why));
    // The other app says where it cuts.
    assert!(start_line(&snap(&mut h)).is_none());
}

/// `job` as it comes back from disk: without the built job.
fn from_disk(job: &flatcraft_engine::jobs::FrozenJob) -> flatcraft_engine::jobs::FrozenJob {
    let mut back = job.clone();
    for step in &mut back.steps {
        let built = step.result.take().unwrap();
        step.stored = Some(std::sync::Arc::new(flatcraft_engine::jobs::StoredPlan {
            toolpaths: built.plan.toolpaths.clone(),
            home: built.plan.home,
            calibration: None,
            media: Some(built.media.clone()),
        }));
    }
    back
}

/// Jobs draws the roll of the job that was sent, live and from disk: its
/// length, where it goes on, and the band at the edges only where the job
/// keeps it free. What is on disk does not say whether it started at the
/// origin: no band at the edges the roll starts at then.
#[test]
fn jobs_draws_the_same_roll() {
    // Distance, switch, length, the part in use live and from disk.
    type Case = (i32, bool, f64, [f64; 4], [f64; 4]);
    let on_jinka: [Case; 4] = [
        (
            5,
            true,
            30.28,
            [5.0, 5.0, 200.0, 30.28],
            [5.0, 5.0, 200.0, 30.28],
        ),
        (
            0,
            true,
            25.56,
            [5.0, 5.0, 200.0, 25.56],
            [5.0, 5.0, 200.0, 25.56],
        ),
        (
            40,
            true,
            65.28,
            [5.0, 5.0, 200.0, 65.28],
            [5.0, 5.0, 200.0, 65.28],
        ),
        (
            5,
            false,
            135.0,
            [5.0, 5.0, 195.0, 130.0],
            [5.0, 5.0, 200.0, 135.0],
        ),
    ];
    let on_cameo: [Case; 3] = [
        (
            5,
            true,
            60.0,
            [0.0, 0.0, 299.8, 55.0],
            [0.0, 0.0, 299.8, 55.0],
        ),
        (
            0,
            true,
            60.0,
            [0.0, 0.0, 299.8, 55.0],
            [0.0, 0.0, 299.8, 55.0],
        ),
        (
            5,
            false,
            135.0,
            [5.0, 5.0, 299.8, 130.0],
            [0.0, 0.0, 299.8, 130.0],
        ),
    ];
    let cases = on_jinka.map(|c| (JINKA, c)).into_iter();
    for (id, (gap, on, length, live, disk)) in cases.chain(on_cameo.map(|c| (CAMEO, c))) {
        let dir = tempfile::tempdir().unwrap();
        let s = if id == JINKA {
            jinka(&dir)
        } else {
            cameo(&dir)
        };
        rect_at(&s, 90.0, 100.0, 20.0, 20.0);
        let params = json!({ "on": on, "distance_mm": gap });
        run(&s, "job.set_start_at_origin", params);
        let g = s.lock().unwrap();
        let machine = flatcraft_engine::machines::Machine {
            profile_id: id.into(),
            ..g.machines.list.first().unwrap().clone()
        };
        let job = flatcraft_engine::jobs::freeze(&g, g.doc().id(), &machine, None, None).unwrap();
        drop(g);
        let edge = if id == JINKA { Edge::Bottom } else { Edge::Top };
        for (job, [x0, y0, x1, y1], what) in
            [(&job, live, "live"), (&from_disk(&job), disk, "disk")]
        {
            let r = preview::roll_of(job).unwrap();
            assert_eq!(r.edge, edge);
            assert!(
                (r.length_mm - length).abs() < 1e-6,
                "{id} {gap} {on} {what}: {r:?}"
            );
            assert!(
                near(r.used, Rect::new(x0, y0, x1, y1)),
                "{id} {gap} {on} {what}: {r:?}"
            );
            let whole = Rect::new(0.0, 0.0, r.width_mm, r.length_mm);
            assert_eq!(preview::media_rect(job), Some(whole));
        }
    }
}

/// A window on Jobs with the job sent to the simulator of `s`'s plotter.
fn jobs_of_a_send(dir: &tempfile::TempDir, s: &SharedSession, machine: &str) -> AppHarness {
    let roll = s.lock().unwrap().doc().document.job.media_id.clone();
    run(
        s,
        "job.set_plotter",
        json!({ "id": format!("simulator:{machine}") }),
    );
    run(s, "job.set_media", json!({ "id": roll }));
    if machine == JINKA {
        run(s, "job.set_roll_width", json!({ "width_mm": 200 }));
    }
    let mut h = prepare(dir, s);
    let send = h
        .query_all_by_label_contains("Send to Simulator")
        .next()
        .unwrap();
    let at = send.rect().center();
    click_at(&mut h, at);
    app_mut(&mut h).ui.workspace = Workspace::Jobs;
    let start = std::time::Instant::now();
    while h.query_all_by_label("20 mm").next().is_none() {
        assert!(start.elapsed() < WORKER_TIMEOUT, "the job does not show");
        h.step();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    h
}

/// In Jobs a roll goes on away from its start too, and the size of the job
/// stays inside the preview: at the origin of a Jinka there is no room for
/// the height on its right.
#[test]
fn jobs_shows_a_job_at_the_origin() {
    for (id, width) in [(JINKA, 200.0), (CAMEO, 304.8)] {
        let dir = tempfile::tempdir().unwrap();
        let s = if id == JINKA {
            jinka(&dir)
        } else {
            cameo(&dir)
        };
        rect_at(&s, 50.0, 100.0, 60.0, 20.0);
        let h = jobs_of_a_send(&dir, &s, id);
        let st = &app(&h).ui.jobs.preview;
        let (view, rect) = (st.view, st.rect.unwrap());
        let drawn = sheets(&h, view, width);
        let on_above = drawn.iter().filter(|r| r.y0 < -1.0).count();
        assert_eq!(on_above, usize::from(id == JINKA), "{id}: {drawn:?}");
        let label = h.get_by_label("20 mm").rect();
        assert!(rect.contains_rect(label), "{id}: {label:?} {rect:?}");
        // Beside the job, on the side with room.
        let job = if id == JINKA {
            (135.0, 195.0)
        } else {
            (5.0, 65.0)
        };
        let x = |mm| view.mm_to_screen(Point::new(mm, 0.0)).x;
        if id == JINKA {
            assert!(label.right() < x(job.0), "{label:?}");
        } else {
            assert!(label.left() > x(job.1), "{label:?}");
        }
    }
}

/// Prepare draws a dashed line where the roll in use ends, away from the
/// start.
#[test]
fn the_end_of_the_roll_is_dashed_at_the_far_end() {
    for (id, width, end) in [(JINKA, 200.0, 5.0), (CAMEO, 304.8, 55.0)] {
        for gap in [5, 0] {
            let dir = tempfile::tempdir().unwrap();
            let s = if id == JINKA {
                jinka(&dir)
            } else {
                cameo(&dir)
            };
            rect_at(&s, 90.0, 100.0, 20.0, 20.0);
            run(&s, "job.set_start_at_origin", json!({ "distance_mm": gap }));
            let h = prepare(&dir, &s);
            let view = app(&h).ui.cut.view;
            let dashes = |y: f64| {
                let on = |p: &egui::Pos2| {
                    let p = view.screen_to_mm(*p);
                    (p.y - y).abs() < 0.05 && p.x > -0.05 && p.x < width + 0.05
                };
                let shapes = painted(&h);
                let lines = shapes.iter().filter(|s| match s {
                    egui::Shape::LineSegment { points, .. } => {
                        points.iter().all(on) && points[0].distance(points[1]) < 8.0
                    }
                    _ => false,
                });
                lines.count()
            };
            assert!(dashes(end) > 20, "{id} {gap}: {}", dashes(end));
        }
    }
}

/// While a slow plan is built, the plan before shows faded only where the
/// job still starts at the same place.
#[test]
fn an_old_plan_never_shows_at_another_start() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let dir = tempfile::tempdir().unwrap();
    let s = cameo(&dir);
    rect_at(&s, 90.0, 100.0, 20.0, 20.0);
    let hold = std::sync::Arc::new(AtomicBool::new(false));
    let held = hold.clone();
    let mut h = harness_with(&dir, s.clone(), move |mut app| {
        app.ui.cut.set_builder(move |input| {
            let start = std::time::Instant::now();
            while held.load(Ordering::SeqCst) && start.elapsed() < WORKER_TIMEOUT {
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
            flatcraft_engine::job::build_classified(input)
        });
        app
    });
    to_prepare(&mut h);
    for (cmd, params, shows) in [
        ("job.set_overrides", json!({ "speed": 3 }), true),
        // The box is as it was, and so is the start.
        ("job.set_mirror", json!({ "mirror": "layout" }), false),
        (
            "job.set_start_at_origin",
            json!({ "distance_mm": 40 }),
            false,
        ),
        ("job.set_start_at_origin", json!({ "on": false }), false),
    ] {
        hold.store(true, Ordering::SeqCst);
        run(&s, cmd, params.clone());
        for _ in 0..4 {
            h.step();
        }
        assert!(app(&h).ui.cut.job().is_none(), "{params}: not built yet");
        assert!(painted_texts(&h).iter().any(|t| t.starts_with("Planning")));
        let mat = snap(&mut h).mat_colour;
        let [r, g, b] = flatcraft_core::colour::contrast_colour(mat);
        let faded = egui::Color32::from_rgb(r, g, b).gamma_multiply(0.35);
        let old = painted(&h).into_iter().any(|s| {
            matches!(s, egui::Shape::Path(p)
                if p.stroke.color == egui::epaint::ColorMode::Solid(faded))
        });
        assert_eq!(old, shows, "{params}");
        hold.store(false, Ordering::SeqCst);
        wait_for_workers(&mut h);
    }
}

/// The picture of what stays is never the one of another place.
#[test]
fn what_stays_is_never_drawn_at_the_old_place() {
    let dir = tempfile::tempdir().unwrap();
    let s = cameo(&dir);
    rect_at(&s, 100.0, 500.0, 20.0, 20.0);
    let mut h = prepare(&dir, &s);
    run(&s, "job.set_start_at_origin", json!({ "on": false }));
    let start = std::time::Instant::now();
    loop {
        h.step();
        let area = snap(&mut h).area.unwrap();
        let cut = &app(&h).ui.cut;
        let (view, kept) = (cut.view, cut.kept.texture_id());
        for shape in painted(&h) {
            let r = match &shape {
                egui::Shape::Rect(r)
                    if r.brush.as_ref().map(|b| b.fill_texture_id) == kept && kept.is_some() =>
                {
                    r.rect
                }
                egui::Shape::Mesh(m) if Some(m.texture_id) == kept => m.calc_bounds(),
                _ => continue,
            };
            let at = Rect::from_points(view.screen_to_mm(r.min), view.screen_to_mm(r.max));
            assert!((at.y1 - area.y1).abs() < 0.5, "{at:?}, not {area:?}");
        }
        if cut.job().is_some() && !cut.kept.pending() && kept.is_some() {
            break;
        }
        assert!(start.elapsed() < WORKER_TIMEOUT);
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
}

/// An object of a too large job lies on the roll and on the canvas beside
/// it: its line reads on both.
#[test]
fn a_too_large_job_reads_beside_the_roll() {
    use flatcraft_engine::prefs::Theme;
    for theme in [Theme::Dark, Theme::Light] {
        for in_layout in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let s = jinka(&dir);
            s.lock().unwrap().prefs.theme = theme;
            let id = rect_at(&s, 20.0, 40.0, 260.0, 30.0);
            let mut h = prepare(&dir, &s);
            if in_layout {
                layout(&mut h);
            }
            let sn = snap(&mut h);
            let b = sn.object(id).unwrap().bounds().unwrap();
            let ui = &app(&h).ui;
            let view = if in_layout {
                ui.prepare.view
            } else {
                ui.cut.view
            };
            let [r, g, bl, _] = app(&h).tokens.bg.to_array();
            let line = painted(&h).into_iter().find_map(|s| match s {
                egui::Shape::Path(p) if p.points.len() > 3 => {
                    let mm = p.points.iter().map(|p| view.screen_to_mm(*p));
                    let all = mm
                        .map(|p| Rect::from_points(p, p))
                        .reduce(|a, b| a.union(b))?;
                    match p.stroke.color {
                        egui::epaint::ColorMode::Solid(c) if (all.x1 - b.x1).abs() < 0.3 => Some(c),
                        _ => None,
                    }
                }
                _ => None,
            });
            let [x, y, z, _] = line.expect("the object's line").to_array();
            for ground in [sn.mat_colour, [r, g, bl]] {
                let c = flatcraft_core::colour::contrast_ratio([x, y, z], ground);
                assert!(
                    c >= 3.0,
                    "{theme:?} layout {in_layout}: {x} {y} {z} on {ground:?}: {c:.2}"
                );
            }
        }
    }
}

/// Only the workers build geometry: a frame of Prepare on a roll does not.
#[test]
fn no_frame_of_prepare_builds_geometry() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let dir = tempfile::tempdir().unwrap();
    let s = jinka(&dir);
    let id = rect_at(&s, 90.0, 100.0, 20.0, 20.0);
    let open = std::sync::Arc::new(AtomicBool::new(false));
    let (a, b) = (open.clone(), open.clone());
    let held = |gate: &AtomicBool| {
        let start = std::time::Instant::now();
        while !gate.load(Ordering::SeqCst) && start.elapsed() < WORKER_TIMEOUT {
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
    };
    let mut h = harness_with(&dir, s.clone(), move |mut app| {
        app.ui.prepare.cut_view.set_builder(move |input, stop| {
            held(&a);
            input.cut_geometry_until(stop)
        });
        app.ui.cut.set_builder(move |input| {
            held(&b);
            flatcraft_engine::job::build_classified(input)
        });
        app
    });
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    run(&s, "object.move", json!({ "ids": [id], "dx_mm": 3.0 }));
    for _ in 0..5 {
        h.step();
        assert!(s.lock().unwrap().current_cut_geometry().is_none());
    }
    // The objects lie at the origin before there is a plan.
    let sn = snap(&mut h);
    assert!(app(&h).ui.cut.job().is_none());
    assert!((shown(&sn, id).x1 - 195.0).abs() < 0.02);
    open.store(true, Ordering::SeqCst);
    wait_for_workers(&mut h);
    assert!(app(&h).ui.cut.job().is_some());
}

fn is_band(r: egui::Rect) -> bool {
    (r.height() - 12.0).abs() < 0.01
}

/// The yellow band on the canvas and its arrows, each as its three points.
fn band(h: &AppHarness) -> (Option<egui::Rect>, Vec<[egui::Pos2; 3]>) {
    let t = app(h).tokens;
    let shapes = painted(h);
    let mut bands = shapes.iter().filter_map(|s| match s {
        // A number on it has a plate of the same yellow.
        egui::Shape::Rect(r) if r.fill == t.start_band && is_band(r.rect) => Some(r.rect),
        _ => None,
    });
    let ink = egui::epaint::ColorMode::Solid(t.start_band_ink);
    let arrows = shapes.iter().filter_map(|s| match s {
        egui::Shape::Path(p) if p.stroke.color == ink => p.points.clone().try_into().ok(),
        _ => None,
    });
    let found = (bands.next(), arrows.collect());
    // A plate may be as high as the band; it lies on it.
    let on_it = |r| {
        found
            .0
            .is_some_and(|b: egui::Rect| b.expand(2.01).contains_rect(r))
    };
    assert!(bands.all(on_it), "one band");
    found
}

/// The band lies outside the roll along its start and points into it, at
/// every zoom as high.
#[test]
fn the_band_lies_outside_the_roll_and_points_into_it() {
    for (id, width) in [(JINKA, 200.0), (CAMEO, 304.8)] {
        for gap in [0, 5, 40] {
            let dir = tempfile::tempdir().unwrap();
            let s = if id == JINKA {
                jinka(&dir)
            } else {
                cameo(&dir)
            };
            rect_at(&s, 90.0, 100.0, 20.0, 20.0);
            run(&s, "job.set_start_at_origin", json!({ "distance_mm": gap }));
            let mut h = prepare(&dir, &s);
            let (y, dot) = line(&mut h);
            let mut on_roll: Option<f64> = None;
            for zoom in [1.0, 0.2, 6.0] {
                let view = &mut app_mut(&mut h).ui.cut.view;
                let at = view.mm_to_screen(dot);
                view.zoom_about(at, zoom);
                h.run_plan();
                let view = app(&h).ui.cut.view;
                let (Some(band), arrows) = band(&h) else {
                    panic!("no band: {id} {gap} {zoom}");
                };
                let edge = view.mm_to_screen(Point::new(0.0, y)).y;
                assert!((band.height() - 12.0).abs() < 0.01, "{band:?}");
                let (inner, tip) = if id == JINKA {
                    (band.top(), -1.0)
                } else {
                    (band.bottom(), 1.0)
                };
                assert!((inner - edge).abs() < 0.01, "{id} {zoom}: {band:?} {edge}");
                let ends = (view.screen_to_mm(band.min).x, view.screen_to_mm(band.max).x);
                assert!(
                    ends.0.abs() < 0.05 && (ends.1 - width).abs() < 0.05,
                    "{ends:?}"
                );
                // Whole arrows inside the band, their tips to the roll.
                assert!(arrows.len() >= 3, "{id} {zoom}: {}", arrows.len());
                for [a, b, c] in &arrows {
                    assert!(
                        [a, b, c].iter().all(|p| band.contains(**p)),
                        "{a:?} {band:?}"
                    );
                    assert!((b.y - a.y) * tip > 2.0 && (b.y - c.y) * tip > 2.0);
                }
                // The nearest to the origin is always as far from it.
                let origin = view.mm_to_screen(dot).x;
                let near = arrows.iter().map(|a| (a[1].x - origin).abs());
                let near = f64::from(near.fold(f32::INFINITY, f32::min));
                assert!((near - on_roll.unwrap_or(near)).abs() < 0.01, "{near}");
                on_roll = Some(near);
                // Only what is in view.
                assert!(arrows.len() < 80, "{}", arrows.len());
                // Of the start only the dot reaches onto the roll.
                let t = app(&h).tokens;
                for shape in painted(&h) {
                    let r = match &shape {
                        egui::Shape::LineSegment { points, stroke }
                            if stroke.color == t.start_band_ink =>
                        {
                            egui::Rect::from_two_pos(points[0], points[1])
                                .expand2(egui::vec2(0.0, stroke.width / 2.0))
                        }
                        _ => continue,
                    };
                    assert!(r.top() >= band.top() - 0.01 && r.bottom() <= band.bottom() + 0.01);
                    assert!((r.width() - band.width()).abs() < 0.1, "the exact edge");
                }
            }
        }
    }
}

/// The arrows stay on the roll while the view moves.
#[test]
fn the_arrows_do_not_slide() {
    let dir = tempfile::tempdir().unwrap();
    let s = jinka(&dir);
    rect_at(&s, 90.0, 100.0, 20.0, 20.0);
    let mut h = prepare(&dir, &s);
    let (_, before) = band(&h);
    app_mut(&mut h).ui.cut.view.offset.x -= 137.0;
    h.run_plan();
    let (_, after) = band(&h);
    assert!(before.len() > 3);
    for a in &before {
        // What left the view on the left is gone.
        if a[0].x - 137.0 > app(&h).ui.cut.canvas_rect.left() + 10.0 {
            let there = a[1] - egui::vec2(137.0, 0.0);
            assert!(
                after.iter().any(|b| b[1].distance(there) < 0.05),
                "{there:?}"
            );
        }
    }
}

/// On a roll too narrow on the screen for three arrows the band stands alone,
/// and rolls of any size cost only what is in view.
#[test]
fn a_narrow_roll_has_the_band_alone() {
    let dir = tempfile::tempdir().unwrap();
    let s = jinka(&dir);
    run(&s, "job.set_roll_width", json!({ "width_mm": 50 }));
    // The roll is 3 m long, the cut is not: Prepare simulates every mm of it.
    rect_at(&s, 10.0, 10.0, 20.0, 20.0);
    rect_at(&s, 10.0, 2890.0, 20.0, 20.0);
    let mut h = prepare(&dir, &s);
    let area = snap(&mut h).area.expect("a roll");
    assert!(area.height() > 2900.0, "{area:?}");
    let (Some(narrow), arrows) = band(&h) else {
        panic!("no band");
    };
    assert!(narrow.width() < 60.0 && arrows.is_empty(), "{narrow:?}");
    // 55 pt wide: there is room for two, and two are none.
    let scale = 55.0 / narrow.width();
    let (_, dot) = line(&mut h);
    let view = &mut app_mut(&mut h).ui.cut.view;
    let at = view.mm_to_screen(dot);
    view.zoom_about(at, scale);
    h.run_plan();
    let (Some(narrow), arrows) = band(&h) else {
        panic!("no band");
    };
    assert!((narrow.width() - 55.0).abs() < 0.1, "{narrow:?}");
    assert!(arrows.is_empty(), "{arrows:?}");
    // Zoomed far into the corner of a 3 m roll.
    let (_, dot) = line(&mut h);
    let view = &mut app_mut(&mut h).ui.cut.view;
    let at = view.mm_to_screen(dot);
    view.zoom_about(at, 5000.0);
    h.run_plan();
    let arrows = band(&h).1.len();
    assert!((3..80).contains(&arrows), "{arrows}");
}

#[test]
fn the_band_has_the_card_and_shows_only_in_prepare() {
    for id in [JINKA, CAMEO] {
        let dir = tempfile::tempdir().unwrap();
        let s = if id == JINKA {
            jinka(&dir)
        } else {
            cameo(&dir)
        };
        let object = rect_at(&s, 90.0, 100.0, 20.0, 20.0);
        let mut h = prepare(&dir, &s);
        h.ctx
            .global_style_mut(|st| st.interaction.tooltip_delay = 0.0);
        let at = band(&h).0.expect("a band").center();
        h.event(egui::Event::PointerMoved(at));
        h.run_plan();
        assert!(
            h.query_by_label_contains(&flatcraft::ui::groups::full(MOVED_CARD))
                .is_some(),
            "{id}"
        );
        switch(&mut h, &s, json!({ "on": false }));
        assert!(band(&h).0.is_some(), "with the switch off too");
        layout(&mut h);
        assert_eq!(band(&h).0, None);
        // A job that is too large has no start.
        run(&s, "job.set_start_at_origin", json!({ "on": true }));
        run(&s, "object.delete", json!({ "ids": [object] }));
        rect_at(&s, 20.0, 20.0, 400.0, 20.0);
        to_prepare(&mut h);
        assert_eq!(band(&h).0, None);
    }
}

/// The words stand beyond the line and never cover it or its dot, also where
/// the view has no room there.
#[test]
fn the_words_never_cover_the_line() {
    for jinka_roll in [true, false] {
        let dir = tempfile::tempdir().unwrap();
        let s = if jinka_roll { jinka(&dir) } else { cameo(&dir) };
        // As high as the canvas when it fits.
        rect_at(&s, 60.0, 20.0, 40.0, 220.0);
        let mut h = prepare(&dir, &s);
        let (y, dot) = line(&mut h);
        let canvas = app(&h).ui.cut.canvas_rect;
        for pushed in [false, true] {
            if pushed {
                // The line near the edge of the canvas.
                let view = &mut app_mut(&mut h).ui.cut.view;
                let at = view.mm_to_screen(Point::new(0.0, y)).y;
                let to = if jinka_roll {
                    canvas.bottom() - 12.0
                } else {
                    canvas.top() + 30.0
                };
                view.offset.y += to - at;
                h.run_plan();
            }
            let at = app(&h).ui.cut.view.mm_to_screen(dot);
            let words = h.get_by_label(START_LINE_UNKNOWN).rect();
            assert!(canvas.contains_rect(words), "{words:?}");
            let (Some(band), _) = band(&h) else {
                panic!("no band");
            };
            assert!(!words.intersects(band), "{words:?} {band:?}");
            assert!((words.center().y - at.y).abs() > 8.0, "{words:?} {at:?}");
            let beyond = (words.center().y > at.y) == jinka_roll;
            assert_eq!(beyond, !pushed, "{words:?} {band:?} {canvas:?}");
        }
        // Out of view it says nothing.
        app_mut(&mut h).ui.cut.view.offset.y += if jinka_roll { 200.0 } else { -200.0 };
        h.run_plan();
        assert!(h.query_by_label(START_LINE_UNKNOWN).is_none());
    }
}

/// The numbers of a test pattern and the material fills lie on the plan.
#[test]
fn numbers_and_fills_move_with_the_job() {
    let dir = tempfile::tempdir().unwrap();
    let s = cameo(&dir);
    let id = rect_at(&s, 100.0, 1500.0, 20.0, 20.0);
    let step = json!({ "id": 1, "material_colour": "#3366cc" });
    run(&s, "steps.set", step);
    let mut h = prepare(&dir, &s);
    let view = app(&h).ui.cut.view;
    let at = shown(&snap(&mut h), id);
    let fill = painted(&h).into_iter().any(|s| match s {
        egui::Shape::Mesh(m) => {
            let b = m.calc_bounds();
            let (a, b) = (view.screen_to_mm(b.min), view.screen_to_mm(b.max));
            near(Rect::from_points(a, b), at)
        }
        _ => false,
    });
    assert!(fill, "{at:?}");

    let dir = tempfile::tempdir().unwrap();
    let s = cameo(&dir);
    let id = run(&s, "tools.test_patterns", json!({}))["id"]
        .as_u64()
        .unwrap();
    run(
        &s,
        "object.move",
        json!({ "ids": [id], "x_mm": 0, "y_mm": 1500 }),
    );
    let mut h = prepare(&dir, &s);
    let sn = snap(&mut h);
    let page = shown(&sn, id).inflate(10.0, 10.0);
    let view = app(&h).ui.cut.view;
    // Larger than the order numbers.
    let number = painted(&h).into_iter().any(|s| match s {
        egui::Shape::Text(t) => {
            t.galley.text() == "1"
                && t.galley.job.sections[0].format.font_id.size > 10.0
                && page.contains(view.screen_to_mm(t.pos))
        }
        _ => false,
    });
    assert!(number, "{page:?}");
}

/// The other step lies on its own plan, beside the active one.
#[test]
fn the_other_step_lies_with_the_active_one() {
    let dir = tempfile::tempdir().unwrap();
    let s = jinka(&dir);
    let a = rect_at(&s, 20.0, 100.0, 20.0, 20.0);
    let b = rect_at(&s, 90.0, 160.0, 30.0, 10.0);
    run(&s, "steps.add", json!({}));
    square_in_step(&mut s.lock().unwrap(), 2);
    let ids: Vec<u64> = s
        .lock()
        .unwrap()
        .doc()
        .document
        .objects
        .iter()
        .map(|o| o.id.0)
        .collect();
    let mut h = prepare(&dir, &s);
    let sn = snap(&mut h);
    assert!(sn.several_steps());
    let by = sn.place.start.unwrap().by;
    for id in ids {
        assert_eq!(placed_at(&sn, id), Some(kurbo::Affine::translate(by)));
    }
    let (y, _) = line(&mut h);
    let job = app(&h).ui.cut.job().unwrap();
    assert!((job.media.grid.height_mm - y).abs() < 1e-9);
    assert_eq!(job.start.unwrap().by, by);
    let all = shown(&sn, a).union(shown(&sn, b));
    assert!(all.x1 <= 195.1 && all.y1 <= y - 5.0 + 0.1, "{all:?} {y}");
}

#[test]
fn the_switch_has_its_card() {
    let dir = tempfile::tempdir().unwrap();
    let s = jinka(&dir);
    rect_at(&s, 90.0, 100.0, 20.0, 20.0);
    let mut h = prepare(&dir, &s);
    let whole = flatcraft::ui::groups::full(START_CARD);
    assert!(card_of(&mut h, START, &whole));
    assert!(whole.contains("so no material is wasted. Your objects in Layout stay"));
    let node = h.get_by_role_and_label(Role::CheckBox, START);
    assert_eq!(
        node.accesskit_node().data().toggled(),
        Some(egui::accesskit::Toggled::True)
    );
}

/// At distance 0 the numbers and the start marks reach over the band: they
/// are drawn after it, and the numbers read on its yellow whatever the
/// material is.
#[test]
fn the_cut_order_reads_on_the_band() {
    for colour in [[0xFF, 0xFF, 0xFF], [0x10, 0x10, 0x10]] {
        let dir = tempfile::tempdir().unwrap();
        let s = cameo(&dir);
        {
            let mut s = s.lock().unwrap();
            s.prefs.mat_color_light = colour;
            s.prefs.mat_color_dark = colour;
        }
        for x in [10.0, 50.0, 90.0] {
            rect_at(&s, x, 100.0, 20.0, 20.0);
        }
        run(&s, "job.set_start_at_origin", json!({ "distance_mm": 0 }));
        let mut h = prepare(&dir, &s);
        assert_eq!(snap(&mut h).mat_colour, colour);
        let t = app(&h).tokens;
        let (Some(yellow), _) = band(&h) else {
            panic!("no band");
        };
        let shapes = painted(&h);
        let at_band = shapes
            .iter()
            .position(|s| matches!(s, egui::Shape::Rect(r) if r.rect == yellow))
            .unwrap();
        let (mut numbers, mut marks) = (0, 0);
        for (i, shape) in shapes.iter().enumerate() {
            match shape {
                egui::Shape::Text(text)
                    if ["1", "2", "3"].contains(&text.galley.text())
                        && yellow.intersects(text.visual_bounding_rect()) =>
                {
                    assert!(i > at_band, "the band hides {}", text.galley.text());
                    assert_eq!(text.override_text_color, Some(t.start_band_ink));
                    // On a plate, so no arrow runs through it.
                    let number = text.visual_bounding_rect();
                    let plate = shapes[at_band + 1..i].iter().any(|s| {
                        matches!(s, egui::Shape::Rect(r)
                            if r.fill == t.start_band && r.rect.contains_rect(number))
                    });
                    assert!(plate, "{number:?}");
                    numbers += 1;
                }
                egui::Shape::Circle(c) if c.radius == 3.0 => {
                    assert!(i > at_band, "the band hides a start mark");
                    marks += usize::from(yellow.expand(1.0).contains(c.center));
                }
                _ => {}
            }
        }
        assert!(numbers > 0 && marks > 0, "{numbers} {marks}");
    }
}

/// Presses the button on the band, `x` mm along it.
fn grab(h: &mut AppHarness, x: f64) -> egui::Pos2 {
    let band = band(h).0.expect("a band");
    let at = app(h).ui.cut.view.mm_to_screen(Point::new(x, 0.0)).x;
    let at = egui::pos2(at, band.center().y);
    h.hover_at(at);
    h.run_plan();
    h.drag_at(at);
    h.run_plan();
    at
}

/// Moves the held pointer `mm` out of the roll from `at`, in steps.
fn pull(h: &mut AppHarness, at: egui::Pos2, mm: f64) -> egui::Pos2 {
    let edge = snap(h).roll.unwrap().edge;
    let out = if edge == Edge::Bottom { 1.0 } else { -1.0 };
    let by = out * (mm as f32) * app(h).ui.cut.view.px_per_mm;
    for part in [0.5, 1.0] {
        h.hover_at(at + egui::vec2(3.0, by * part));
        h.run_plan();
    }
    at + egui::vec2(3.0, by)
}

fn drag_band(h: &mut AppHarness, mm: f64) {
    let at = grab(h, 60.0);
    let to = pull(h, at, mm);
    h.drop_at(to);
    wait_for_workers(h);
}

/// Where the first object is drawn in Prepare, on the screen.
fn on_screen(h: &mut AppHarness, id: u64) -> egui::Rect {
    let at = shown(&snap(h), id);
    app(h).ui.cut.view.rect_to_screen(at)
}

fn close_to(a: egui::Rect, b: egui::Rect) -> bool {
    a.min.distance(b.min) < 0.5 && a.max.distance(b.max) < 0.5
}

/// The band goes with the pointer and says the distance. Nothing else moves
/// and nothing is planned until it is let go.
#[test]
fn dragging_the_band_sets_the_distance() {
    for id in [JINKA, CAMEO] {
        let dir = tempfile::tempdir().unwrap();
        let s = if id == JINKA {
            jinka(&dir)
        } else {
            cameo(&dir)
        };
        let object = rect_at(&s, 90.0, 100.0, 20.0, 40.0);
        let mut h = prepare(&dir, &s);
        open_list(&mut h);
        let undo = undo_len(&s);
        let (view, plans) = (app(&h).ui.cut.view, app(&h).ui.cut.plans_built());
        let (place, there) = (snap(&mut h).place, on_screen(&mut h, object));
        let before = band(&h).0.unwrap();
        let at = grab(&mut h, 60.0);
        let to = pull(&mut h, at, 20.0);
        let now = app(&h).ui.cut.view;
        assert_eq!(now, view, "{id}: the canvas never pans");
        assert_eq!(snap(&mut h).place, place);
        assert_eq!((undo_len(&s), gap(&s)), (undo, None));
        let cut = &app(&h).ui.cut;
        assert!(cut.plans_built() == plans && !cut.planning());
        let held = held_band(&h);
        let by = f64::from((held.center().y - before.center().y).abs() / view.px_per_mm);
        assert!((by - 20.0).abs() < 0.05, "{id}: {by}");
        // The number stands at the band, large, and in the open list too.
        let number = h.get_by_label("25 mm").rect();
        assert!(app(&h).ui.cut.canvas_rect.contains_rect(number));
        assert!(!number.intersects(held) && number.distance_to_pos(to) < 40.0);
        assert!(number.height() > 15.0, "{number:?}");
        assert!(h.query_by_label(START_LINE_UNKNOWN).is_none());
        assert_eq!(field_text(&h, START_GAP), "25");
        h.drop_at(to);
        wait_for_workers(&mut h);
        assert_eq!((gap(&s), undo_len(&s)), (Some(25.0), undo + 1), "{id}");
        assert!(h.query_by_label("25 mm").is_none());
        // Job and band stay where they were on the screen.
        let after = on_screen(&mut h, object);
        assert!(close_to(there, after), "{id}: {there:?} {after:?}");
        let let_go = band(&h).0.unwrap();
        assert!((let_go.center().y - held.center().y).abs() < 0.5, "{id}");
        // Into the roll again.
        drag_band(&mut h, -15.0);
        assert_eq!(gap(&s), Some(10.0), "{id}");
        assert!(close_to(there, on_screen(&mut h, object)), "{id}");
        run(&s, "edit.undo", json!({}));
        wait_for_workers(&mut h);
        assert_eq!(gap(&s), Some(25.0));
    }
}

/// The band while it is held: it is brighter then.
fn held_band(h: &AppHarness) -> egui::Rect {
    let t = app(h).tokens;
    painted(h)
        .iter()
        .find_map(|s| match s {
            egui::Shape::Rect(r)
                if is_band(r.rect)
                    && r.fill != t.start_band
                    && r.fill.r() == 255
                    && r.fill.g() > t.start_band.g()
                    && r.fill.b() > t.start_band.b()
                    && r.fill.b() < 200 =>
            {
                Some(r.rect)
            }
            _ => None,
        })
        .expect("a bright band")
}

/// 1 mm steps from 0 to 1000, and 0 and the default pull: the nearer one.
#[test]
fn it_snaps_to_zero_and_to_the_default() {
    // The default, the project's own, where it is dragged, what is set.
    for (default, own, to, set) in [
        (5.0, None, 1.0, Some(0.0)),
        (5.0, None, -30.0, Some(0.0)),
        (5.0, Some(20.0), 6.0, None),
        (5.0, Some(20.0), 3.0, None),
        (5.0, Some(20.0), 2.0, Some(0.0)),
        (5.0, Some(20.0), 12.4, Some(12.0)),
        (5.0, Some(20.0), 5.0, None),
        (0.0, Some(20.0), 1.0, None),
        (2.0, Some(20.0), 1.0, None),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let s = jinka(&dir);
        s.lock().unwrap().prefs.roll_start_gap_mm = default;
        rect_at(&s, 90.0, 100.0, 20.0, 40.0);
        run(&s, "job.set_start_at_origin", json!({ "distance_mm": own }));
        let mut h = prepare(&dir, &s);
        drag_band(&mut h, to - own.unwrap_or(default));
        assert_eq!(gap(&s), set, "default {default}, {own:?} to {to}");
    }
    // Never more than the largest distance.
    let dir = tempfile::tempdir().unwrap();
    let s = jinka(&dir);
    rect_at(&s, 90.0, 100.0, 20.0, 40.0);
    run(&s, "job.set_start_at_origin", json!({ "distance_mm": 990 }));
    let mut h = prepare(&dir, &s);
    drag_band(&mut h, 100.0);
    assert_eq!(gap(&s), Some(1000.0));
}

#[test]
fn escape_and_a_click_change_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let s = cameo(&dir);
    rect_at(&s, 90.0, 100.0, 20.0, 40.0);
    let mut h = prepare(&dir, &s);
    let (undo, view) = (undo_len(&s), app(&h).ui.cut.view);
    let before = band(&h).0;
    let at = grab(&mut h, 60.0);
    pull(&mut h, at, 20.0);
    h.key_press(egui::Key::Escape);
    h.run_plan();
    // Still held, and moved on: it neither drags nor pans.
    let to = pull(&mut h, at, 30.0);
    assert!(h.query_by_label("35 mm").is_none());
    h.drop_at(to);
    wait_for_workers(&mut h);
    h.event(egui::Event::PointerGone);
    h.run_plan();
    assert_eq!((undo_len(&s), gap(&s)), (undo, None));
    assert_eq!(app(&h).ui.cut.view, view);
    assert_eq!(band(&h).0, before);
    let at = grab(&mut h, 60.0);
    h.drop_at(at);
    wait_for_workers(&mut h);
    assert_eq!((undo_len(&s), gap(&s)), (undo, None));
}

/// With the switch off the band is a mark only: a drag on it pans, as one
/// beside it does. The wheel works over it in any case.
#[test]
fn the_band_does_not_drag_when_off() {
    for on in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let s = jinka(&dir);
        rect_at(&s, 90.0, 100.0, 20.0, 40.0);
        run(&s, "job.set_start_at_origin", json!({ "on": on }));
        let mut h = prepare(&dir, &s);
        let at = band(&h).0.unwrap().center();
        let beside = at + egui::vec2(0.0, if on { -40.0 } else { 0.0 });
        let before = app(&h).ui.cut.view.offset;
        common::prepare::drag(&mut h, beside, beside + egui::vec2(30.0, 20.0));
        let moved = app(&h).ui.cut.view.offset - before;
        assert!((moved - egui::vec2(30.0, 20.0)).length() < 1.0, "{moved:?}");
        assert_eq!(gap(&s), None);
        let at = at + egui::vec2(30.0, 20.0);
        h.hover_at(at);
        h.run_plan();
        let before = app(&h).ui.cut.view;
        h.event(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, -30.0),
            modifiers: egui::Modifiers::NONE,
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Trackpad,
        });
        h.run_plan();
        assert_ne!(app(&h).ui.cut.view, before, "the wheel, {on}");
    }
}

/// A distance the job has no room for: the band goes there, and let go it
/// stands where the cut starts.
#[test]
fn a_band_pulled_too_far_shows_the_real_distance() {
    let dir = tempfile::tempdir().unwrap();
    let s = cameo(&dir);
    rect_at(&s, 90.0, 100.0, 20.0, 2900.0);
    let mut h = prepare(&dir, &s);
    drag_band(&mut h, 300.0);
    let own = gap(&s).unwrap();
    assert!((280.0..320.0).contains(&own), "{own}");
    let real = snap(&mut h).place.start.unwrap().along_mm;
    assert!(real < 100.0, "{real}");
    // The next drag starts from there.
    drag_band(&mut h, -40.0);
    let own = gap(&s).unwrap();
    assert!((own - (real - 40.0)).abs() < 8.0, "{own} from {real}");
}

fn right_click(h: &mut AppHarness, at: egui::Pos2) {
    h.hover_at(at);
    h.run_plan();
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Secondary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
        // One frame: held for longer it is no click.
        h.step();
    }
    h.run_plan();
}

/// The menu of the band: the switch and the default distance, on band,
/// words and dot.
#[test]
fn a_right_click_on_the_band_opens_its_menu() {
    const DEFAULT: &str = "Distance: 5 mm (default)";
    let dir = tempfile::tempdir().unwrap();
    let s = jinka(&dir);
    rect_at(&s, 90.0, 100.0, 20.0, 40.0);
    run(&s, "job.set_start_at_origin", json!({ "distance_mm": 40 }));
    let mut h = prepare(&dir, &s);
    let entry = |h: &AppHarness, name: &str| {
        h.query_by_role_and_label(Role::Button, name)
            .map(|n| (n.rect(), n.accesskit_node().is_disabled()))
    };
    let places = |h: &mut AppHarness| {
        // Off the band: under the pointer it is brighter.
        h.event(egui::Event::PointerGone);
        h.run_plan();
        let dot = line(h).1;
        let dot = app(h).ui.cut.view.mm_to_screen(dot);
        let words = h.get_by_label(START_LINE_UNKNOWN).rect().center();
        [band(h).0.unwrap().center(), words, dot]
    };
    for at in places(&mut h) {
        right_click(&mut h, at);
        assert_eq!(entry(&h, DEFAULT).map(|e| e.1), Some(false), "{at:?}");
        let start = entry(&h, START).expect("the switch").0;
        // Ticked in the magenta of Prepare, as everything that is on there.
        let on = app(&h).tokens.accent_cut.gamma_multiply(0.30);
        assert!(painted(&h).iter().any(|s| matches!(s,
            egui::Shape::Rect(r) if r.fill == on && start.expand(2.0).contains_rect(r.rect))));
        assert!(h.query_by_label_contains("The roll comes").is_none());
        h.key_press(egui::Key::Escape);
        h.run_plan();
        assert!(entry(&h, DEFAULT).is_none());
    }
    // The default, in one step. Then there is nothing to put back.
    let undo = undo_len(&s);
    let at = places(&mut h)[0];
    right_click(&mut h, at);
    let e = entry(&h, DEFAULT).unwrap().0.center();
    click_at(&mut h, e);
    wait_for_workers(&mut h);
    assert_eq!((gap(&s), undo_len(&s)), (None, undo + 1));
    let at = places(&mut h)[0];
    right_click(&mut h, at);
    assert_eq!(entry(&h, DEFAULT).map(|e| e.1), Some(true));
    // The switch, both ways.
    let e = entry(&h, START).unwrap().0.center();
    click_at(&mut h, e);
    wait_for_workers(&mut h);
    let on = |s: &SharedSession| s.lock().unwrap().doc().document.job.start_at_origin;
    assert!(!on(&s));
    let at = places(&mut h)[0];
    right_click(&mut h, at);
    assert_eq!(
        entry(&h, DEFAULT).map(|e| e.1),
        Some(true),
        "off: no distance"
    );
    let e = entry(&h, START).unwrap().0.center();
    click_at(&mut h, e);
    wait_for_workers(&mut h);
    assert!(on(&s));
    // Beside the band there is none.
    let at = places(&mut h)[0] - egui::vec2(0.0, 60.0);
    right_click(&mut h, at);
    assert!(entry(&h, DEFAULT).is_none());
}

/// While the band is held the roll reaches exactly up to it: out of the
/// roll it is plain, the vinyl that is added, and into it the roll ends there.
#[test]
fn the_roll_goes_with_the_held_band() {
    for (id, width) in [(JINKA, 200.0), (CAMEO, 304.8)] {
        for by in [30.0, -25.0] {
            let dir = tempfile::tempdir().unwrap();
            let s = if id == JINKA {
                jinka(&dir)
            } else {
                cameo(&dir)
            };
            rect_at(&s, 90.0, 100.0, 20.0, 20.0);
            run(&s, "job.set_start_at_origin", json!({ "distance_mm": 40 }));
            let mut h = prepare(&dir, &s);
            let (old, _) = line(&mut h);
            let out = if id == JINKA { 1.0 } else { -1.0 };
            let at = grab(&mut h, 60.0);
            pull(&mut h, at, by);
            let view = app(&h).ui.cut.view;
            let edge = old + out * by;
            let held = held_band(&h);
            let inner = if id == JINKA {
                held.top()
            } else {
                held.bottom()
            };
            let inner = view.screen_to_mm(egui::pos2(0.0, inner)).y;
            assert!((inner - edge).abs() < 0.2, "{id} {by}: {inner} {edge}");
            // No sheet beyond the band, and one that ends at it.
            let ends: Vec<f64> = sheets(&h, view, width)
                .iter()
                .filter(|r| (r.height() - 12.0 / f64::from(view.px_per_mm)).abs() > 0.1)
                .map(|r| if id == JINKA { r.y1 } else { -r.y0 })
                .collect();
            let end = ends.iter().copied().fold(f64::NEG_INFINITY, f64::max);
            assert!((end - out * edge).abs() < 0.2, "{id} {by}: {ends:?} {edge}");
            // The hatch of the waste stays out of what is added, and ends at
            // the band too.
            let last = if by > 0.0 { old } else { edge };
            let clip = app(&h).ui.cut.canvas_rect;
            // output: what the last frame painted is the state to read
            for c in &h.output().shapes {
                let egui::Shape::LineSegment { points, .. } = &c.shape else {
                    continue;
                };
                let d = points[1] - points[0];
                let slanted = d.x.abs() > 20.0 && (d.x.abs() - d.y.abs()).abs() < 0.1;
                if !slanted || !clip.contains_rect(c.clip_rect) {
                    continue;
                }
                let r = c.clip_rect;
                let y = if id == JINKA { r.bottom() } else { r.top() };
                let y = view.screen_to_mm(egui::pos2(0.0, y)).y;
                assert!(out * (y - last) < 0.2, "{id} {by}: {y} past {last}");
            }
        }
    }
}

/// A number that only touches the band stays as it is; the plate of one on
/// it is no larger than the band and 2 pt. A number has a rim that keeps
/// it readable on kept material as light as its digits.
#[test]
fn a_number_beside_the_band_has_a_rim_and_no_plate() {
    let mut on = 0;
    let mut beside = 0;
    for gap in [0.0, 2.0, 3.0, 4.0, 5.0, 6.0, 8.0] {
        let dir = tempfile::tempdir().unwrap();
        let s = cameo(&dir);
        s.lock().unwrap().prefs.mat_color_light = [0x10; 3];
        s.lock().unwrap().prefs.mat_color_dark = [0x10; 3];
        for x in [10.0, 50.0, 90.0] {
            rect_at(&s, x, 100.0, 20.0, 20.0);
        }
        let params = json!({ "distance_mm": gap });
        run(&s, "job.set_start_at_origin", params);
        let h = prepare(&dir, &s);
        let t = app(&h).tokens;
        let band = band(&h).0.expect("a band");
        let shapes = painted(&h);
        let numbers: Vec<_> = shapes
            .iter()
            .filter_map(|s| match s {
                egui::Shape::Text(x) if ["1", "2", "3"].contains(&x.galley.text()) => {
                    Some((x, egui::Rect::from_min_size(x.pos, x.galley.size())))
                }
                _ => None,
            })
            .collect();
        for (text, at) in &numbers {
            let part = band.intersect(*at);
            let mostly = part.is_positive() && part.area() * 2.0 > at.area();
            let plate = shapes.iter().find_map(|s| match s {
                egui::Shape::Rect(r)
                    if r.fill == t.start_band && r.rect.contains(at.center()) && r.rect != band =>
                {
                    Some(r.rect)
                }
                _ => None,
            });
            if text.override_text_color == Some(t.start_band_ink) {
                assert!(mostly, "{gap}: {at:?} on {band:?}");
                let plate = plate.expect("a plate");
                assert!(band.expand(2.01).contains_rect(plate), "{plate:?}");
                on += 1;
            } else if text.override_text_color.is_none() && band.expand(40.0).intersects(*at) {
                assert!(!mostly, "{gap}: {at:?} on {band:?}");
                assert_eq!(plate, None);
                let rim = numbers.iter().filter(|(r, by)| {
                    r.override_text_color == Some(egui::Color32::BLACK)
                        && r.galley.text() == text.galley.text()
                        && by.min.distance(at.min) < 1.5
                });
                assert_eq!(rim.count(), 8, "{gap}: the rim of {at:?}");
                beside += 1;
            }
        }
    }
    assert!(on > 0 && beside > 0, "{on} {beside}");
}

/// Holds the button until egui takes the press for a drag, without a move.
fn long_press(h: &mut AppHarness) {
    let mut frames = 0;
    while app(h).ui.cut.start_drag.is_none() {
        assert!(frames < 600, "never a drag");
        frames += 1;
        h.step();
    }
    h.run_plan();
}

fn button(h: &mut AppHarness, at: egui::Pos2, button: egui::PointerButton, pressed: bool) {
    h.event(egui::Event::PointerButton {
        pos: at,
        button,
        pressed,
        modifiers: egui::Modifiers::NONE,
    });
    h.run_plan();
}

/// Only a move along the feed changes the distance: not a long press, not a
/// move to the side, and not a drag there and back.
#[test]
fn a_press_without_a_move_changes_nothing() {
    for (own, tall) in [(3.0, 40.0), (25.4, 40.0), (6.0, 40.0), (300.0, 2900.0)] {
        for (aside, back) in [(0.0, false), (60.0, false), (0.0, true)] {
            let dir = tempfile::tempdir().unwrap();
            let s = cameo(&dir);
            rect_at(&s, 90.0, 100.0, 20.0, tall);
            run(&s, "job.set_start_at_origin", json!({ "distance_mm": own }));
            let mut h = prepare(&dir, &s);
            let undo = undo_len(&s);
            open_list(&mut h);
            let place = |h: &AppHarness| held_or_not(h).center().y;
            let y = place(&h);
            let at = grab(&mut h, 60.0);
            if back {
                // There and back, not quite to the point.
                pull(&mut h, at, 20.0);
                assert!((place(&h) - y).abs() > 2.0, "{own}: it moves");
                h.hover_at(at + egui::vec2(0.0, 3.0));
                h.run_plan();
            } else if aside == 0.0 {
                long_press(&mut h);
            } else {
                h.hover_at(at + egui::vec2(aside, 1.0));
                h.run_plan();
                assert!(app(&h).ui.cut.start_drag.is_some());
            }
            assert!((place(&h) - y).abs() < 0.01, "{own}: the band stays");
            let field = format!("{START_GAP} (modified)");
            assert_eq!(field_text(&h, &field), own.to_string());
            h.drop_at(at + egui::vec2(aside, 0.0));
            wait_for_workers(&mut h);
            assert_eq!((gap(&s), undo_len(&s)), (Some(own), undo), "{aside} {back}");
        }
    }
}

/// The band, bright or not.
fn held_or_not(h: &AppHarness) -> egui::Rect {
    band(h).0.unwrap_or_else(|| held_band(h))
}

/// Only the primary button drags, and only its release sets the distance.
/// The others pan, as beside the band.
#[test]
fn the_other_buttons_never_set_the_distance() {
    use egui::PointerButton::{Middle, Secondary};
    let dir = tempfile::tempdir().unwrap();
    let s = jinka(&dir);
    rect_at(&s, 90.0, 100.0, 20.0, 40.0);
    let mut h = prepare(&dir, &s);
    let undo = undo_len(&s);
    for other in [Middle, Secondary] {
        let at = band(&h).0.unwrap().center();
        let before = app(&h).ui.cut.view.offset;
        h.hover_at(at);
        h.run_plan();
        button(&mut h, at, other, true);
        for part in [0.5, 1.0] {
            h.hover_at(at + egui::vec2(30.0, 40.0) * part);
            h.run_plan();
            assert!(app(&h).ui.cut.start_drag.is_none());
        }
        button(&mut h, at + egui::vec2(30.0, 40.0), other, false);
        let moved = app(&h).ui.cut.view.offset - before;
        assert!((moved - egui::vec2(30.0, 40.0)).length() < 1.0, "{moved:?}");
        h.event(egui::Event::PointerGone);
        h.run_plan();
    }
    assert!(h.query_by_label("Distance: 5 mm (default)").is_none());
    // A right click while the band is held gives up, and opens no menu.
    let at = grab(&mut h, 60.0);
    let to = pull(&mut h, at, 20.0);
    assert!(h.query_by_label("25 mm").is_some());
    button(&mut h, to, Secondary, true);
    button(&mut h, to, Secondary, false);
    assert!(app(&h).ui.cut.start_drag.is_none());
    assert!(h.query_by_label("Distance: 5 mm (default)").is_none());
    h.drop_at(to);
    wait_for_workers(&mut h);
    assert_eq!((gap(&s), undo_len(&s)), (None, undo));
}

/// While the band is held: no wheel moves the view, no travel runs to the
/// origin of before, and a change of the document gives it up.
#[test]
fn nothing_else_happens_while_the_band_is_held() {
    let dir = tempfile::tempdir().unwrap();
    let s = jinka(&dir);
    let id = rect_at(&s, 90.0, 100.0, 20.0, 40.0);
    let mut h = prepare(&dir, &s);
    let dots = |h: &AppHarness| {
        let canvas = app(h).ui.cut.canvas_rect;
        let small = |s: &&egui::Shape| matches!(s, egui::Shape::Circle(c) if c.radius < 1.5 && canvas.contains(c.center));
        painted(h).iter().filter(small).count()
    };
    for simulation in [false, true] {
        app_mut(&mut h).ui.cut.sim_view = simulation;
        wait_for_workers(&mut h);
        assert!(dots(&h) > 5, "{simulation}: {}", dots(&h));
        let at = grab(&mut h, 60.0);
        pull(&mut h, at, 10.0);
        assert_eq!(dots(&h), 0, "{simulation}");
        let view = app(&h).ui.cut.view;
        h.event(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, -30.0),
            modifiers: egui::Modifiers::NONE,
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Trackpad,
        });
        h.event(egui::Event::Zoom(1.5));
        h.run_plan();
        assert_eq!(app(&h).ui.cut.view, view, "{simulation}");
        // Escape gives up the drag and stays in the simulation.
        h.key_press(egui::Key::Escape);
        h.run_plan();
        assert!(app(&h).ui.cut.start_drag.is_none());
        assert_eq!(app(&h).ui.cut.sim_view, simulation);
        h.drop_at(at);
        h.run_plan();
    }
    app_mut(&mut h).ui.cut.sim_view = false;
    h.run_plan();
    let at = grab(&mut h, 60.0);
    let to = pull(&mut h, at, 10.0);
    run(&s, "object.move", json!({ "ids": [id], "dx_mm": 5.0 }));
    h.run_plan();
    assert!(app(&h).ui.cut.start_drag.is_none());
    let undo = undo_len(&s);
    h.drop_at(to);
    wait_for_workers(&mut h);
    assert_eq!((gap(&s), undo_len(&s)), (None, undo));
}
