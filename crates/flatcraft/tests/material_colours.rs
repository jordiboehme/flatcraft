//! Material colours on the Layout and Prepare canvases: the closed shapes
//! of a step with a material colour are filled in it, under every line,
//! and one saved switch shows and hides the fills in both workspaces.

mod common;

use common::prepare::{known_view, object_paths, screen_bounds, select};
use common::{
    AppHarness, RunPlan, app, app_mut, harness, harness_sized, import_square, painted, session,
    to_layout, wait_for_workers, wait_until,
};
use egui::accesskit::{Role, Toggled};
use egui::{Color32, Pos2};
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use flatcraft::ui::{Workspace, cut_bar, tools};
use flatcraft_engine::prefs::Preferences;
use flatcraft_engine::session::Origin;
use flatcraft_mcp::SharedSession;
use serde_json::{Value, json};

const RED: Color32 = Color32::from_rgb(0xD6, 0x28, 0x28);
const GOLD: Color32 = Color32::from_rgb(0xF4, 0xC4, 0x30);
const WHITE: Color32 = Color32::WHITE;

fn run(s: &SharedSession, cmd: &str, params: Value) -> Value {
    s.lock()
        .unwrap()
        .execute(cmd, params, Origin::User)
        .unwrap()
}

fn colour(s: &SharedSession, step: u32, hex: &str) {
    run(
        s,
        "steps.set",
        json!({ "id": step, "material_colour": hex }),
    );
}

fn import(s: &SharedSession, body: &str) -> u64 {
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="200mm" height="200mm" viewBox="0 0 200 200">{body}</svg>"#
    );
    run(s, "object.import_svg", json!({ "svg": svg, "name": "it" }))["id"]
        .as_u64()
        .unwrap()
}

/// Two overlapping 50 mm squares: `a` at 20-70 in step 1 and `b` at 45-95
/// in a new step 2, which is active. Nothing selected.
fn two_steps(s: &SharedSession) -> (u64, u64) {
    let a = import_square(s);
    let b = import_square(s);
    run(
        s,
        "object.move",
        json!({ "ids": [b], "dx_mm": 25.0, "dy_mm": 25.0 }),
    );
    run(s, "steps.add", json!({}));
    run(s, "object.set_step", json!({ "ids": [b], "step": 2 }));
    run(s, "steps.show", json!({ "id": 2, "active": true }));
    select(s, &[]);
    (a, b)
}

/// Layout with 1 mm = 2 points and the squares in view.
fn layout(dir: &tempfile::TempDir, s: &SharedSession) -> AppHarness {
    let mut h = harness(dir, s.clone(), false);
    to_layout(&mut h);
    wait_for_workers(&mut h);
    known_view(&mut h, kurbo::Point::new(57.5, 57.5));
    wait_for_workers(&mut h);
    h
}

fn prepare(h: &mut AppHarness) {
    app_mut(h).ui.workspace = Workspace::Prepare;
    h.run_plan();
    wait_for_workers(h);
}

/// The fills painted in `colour`, each with its place in the paint order.
fn fills(h: &AppHarness, colour: Color32) -> Vec<(usize, egui::Mesh)> {
    painted(h)
        .into_iter()
        .enumerate()
        .filter_map(|(i, s)| match s {
            egui::Shape::Mesh(m)
                if !m.vertices.is_empty() && m.vertices.iter().all(|v| v.color == colour) =>
            {
                Some((i, (*m).clone()))
            }
            _ => None,
        })
        .collect()
}

/// How many triangles of `m` cover `p`.
fn covers(m: &egui::Mesh, p: Pos2) -> usize {
    m.indices
        .chunks(3)
        .filter(|t| {
            let [a, b, c] = [0, 1, 2].map(|k| m.vertices[t[k] as usize].pos);
            let side = |a: Pos2, b: Pos2| (b - a).x * (p - a).y - (b - a).y * (p - a).x;
            let d = [side(a, b), side(b, c), side(c, a)];
            d.iter().all(|v| *v > 0.0) || d.iter().all(|v| *v < 0.0)
        })
        .count()
}

fn mm(h: &AppHarness, x: f64, y: f64) -> Pos2 {
    app(h).ui.prepare.view.mm_to_screen(kurbo::Point::new(x, y))
}

fn box_of(m: &egui::Mesh) -> egui::Rect {
    egui::Rect::from_points(&m.vertices.iter().map(|v| v.pos).collect::<Vec<_>>())
}

/// The fills painted in any colour and strength of `colour`.
fn strengths(h: &AppHarness, colour: Color32) -> Vec<f32> {
    let mut out = Vec::new();
    for k in [1.0, app(h).tokens.other_step_alpha, 0.35] {
        out.extend(fills(h, colour.gamma_multiply(k)).iter().map(|_| k));
    }
    out
}

/// Whether two boxes on screen are the same to a tenth of a point.
fn same(a: egui::Rect, b: egui::Rect) -> bool {
    (a.min - b.min).length() < 0.1 && (a.max - b.max).length() < 0.1
}

fn stored(dir: &tempfile::TempDir) -> bool {
    Preferences::load(dir.path()).show_material_colours
}

/// The place in the paint order of the outline of object `id`.
fn outline_at(h: &AppHarness, s: &SharedSession, id: u64) -> usize {
    let paths = object_paths(h, screen_bounds(h, s, id));
    let path = paths.first().expect("its outline");
    painted(h)
        .iter()
        .position(|p| matches!(p, egui::Shape::Path(q) if q == path))
        .unwrap()
}

#[test]
fn layout_fills_a_coloured_steps_shapes_under_its_lines() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let (a, b) = two_steps(&s);
    colour(&s, 2, "#D62828");
    select(&s, &[b]);
    let h = layout(&dir, &s);
    let red = fills(&h, RED);
    assert_eq!(red.len(), 1, "one object, one fill");
    let (at, mesh) = &red[0];
    assert!(same(box_of(mesh), screen_bounds(&h, &s, b)));
    assert_eq!(covers(mesh, mm(&h, 80.3, 81.1)), 1, "square 2 is filled");
    assert_eq!(covers(mesh, mm(&h, 30.3, 31.1)), 0, "square 1 is not");
    // Under its outline, square 1's outline, and the selection's.
    assert!(*at < outline_at(&h, &s, b));
    assert!(*at < outline_at(&h, &s, a));
    let shapes = painted(&h);
    let corner = screen_bounds(&h, &s, b).min;
    let handle = shapes.iter().position(|p| match p {
        egui::Shape::Rect(r) => (r.rect.center() - corner).length() < 0.5 && r.rect.width() < 12.0,
        _ => false,
    });
    assert!(handle.is_some_and(|i| i > *at), "under the handles");
}

#[test]
fn later_steps_lie_on_top_whichever_step_is_active() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    two_steps(&s);
    colour(&s, 1, "#FFFFFF");
    colour(&s, 2, "#F4C430");
    let mut h = layout(&dir, &s);
    app_mut(&mut h).ui.prepare.all_steps_shown = true;
    let over = mm(&h, 57.3, 58.1);
    for active in [2, 1] {
        run(&s, "steps.show", json!({ "id": active, "active": true }));
        h.run_plan();
        let on = |c| -> usize {
            fills(&h, c)
                .into_iter()
                .find(|(_, m)| covers(m, over) == 1)
                .expect("a fill")
                .0
        };
        assert!(on(GOLD) > on(WHITE), "step {active} is active");
    }
}

#[test]
fn the_other_steps_are_dimmed_and_a_hidden_step_is_left_out() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    two_steps(&s);
    colour(&s, 1, "#D62828");
    let mut h = layout(&dir, &s);
    let dim = RED.gamma_multiply(app(&h).tokens.other_step_alpha);
    assert_eq!((fills(&h, RED).len(), fills(&h, dim).len()), (0, 1));
    app_mut(&mut h).ui.prepare.all_steps_shown = true;
    h.run_plan();
    assert_eq!((fills(&h, RED).len(), fills(&h, dim).len()), (1, 0));
    run(&s, "steps.show", json!({ "id": 1, "hidden": true }));
    h.run_plan();
    assert_eq!((fills(&h, RED).len(), fills(&h, dim).len()), (0, 0));
    // Prepare fills it all the same: a hidden step is still cut.
    prepare(&mut h);
    assert_eq!(fills(&h, RED).len(), 1);
}

#[test]
fn a_skipped_object_has_no_fill() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let id = import_square(&s);
    colour(&s, 1, "#D62828");
    run(&s, "object.set_cut", json!({ "ids": [id], "cut": false }));
    let h = layout(&dir, &s);
    assert!(fills(&h, RED).is_empty());
}

#[test]
fn a_ring_inside_a_ring_is_a_hole_and_open_lines_stay_empty() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    // A frame drawn as strokes only (no fill rule), and an open line.
    import(
        &s,
        r#"<path fill="none" stroke="black" stroke-width="0.1" d="M20 20H80V80H20Z M40 40H60V60H40Z"/><path fill="none" stroke="black" stroke-width="0.1" d="M90 20 L120 20 L120 60"/>"#,
    );
    colour(&s, 1, "#D62828");
    let h = layout(&dir, &s);
    let red = fills(&h, RED);
    assert_eq!(red.len(), 1);
    let m = &red[0].1;
    assert_eq!(covers(m, mm(&h, 30.3, 31.1)), 1, "the frame");
    assert_eq!(covers(m, mm(&h, 50.3, 51.1)), 0, "its hole");
    assert_eq!(covers(m, mm(&h, 115.3, 25.1)), 0, "the open line");
}

/// A filled shape on a filled shape, the way letters may overlap, and
/// two rings the same way round in one non-zero path: all filled.
const OVERLAPS: &str = r#"<path d="M20 20H60V60H20Z"/><path d="M50 20H90V60H50Z"/><path d="M20 70H60V110H20Z M30 80H50V100H30Z"/>"#;

#[test]
fn two_overlapping_paths_of_one_object_do_not_cut_holes_in_each_other() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import(&s, OVERLAPS);
    colour(&s, 1, "#D62828");
    let h = layout(&dir, &s);
    let red = fills(&h, RED);
    let m = &red[0].1;
    for (x, y) in [(30.3, 31.1), (55.3, 41.1), (80.3, 31.1), (40.3, 91.1)] {
        assert!(covers(m, mm(&h, x, y)) >= 1, "{x},{y} is filled");
    }
}

#[test]
fn the_jobs_preview_fills_the_same_shapes_as_layout() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import(&s, OVERLAPS);
    colour(&s, 1, "#D62828");
    let machine = s.lock().unwrap().machines.list[0].clone();
    let frozen = {
        let g = s.lock().unwrap();
        flatcraft_engine::jobs::freeze(&g, g.doc().id(), &machine, None, None).unwrap()
    };
    let fills = flatcraft::ui::jobs::preview::material_fills(&frozen, None);
    assert_eq!(fills.len(), 1, "one object, one fill");
    let m = &fills[0].mesh;
    let at = |x: f64, y: f64| {
        let p = fills[0].place.inverse() * kurbo::Point::new(x, y);
        covers(m, egui::pos2(p.x as f32, p.y as f32))
    };
    for (x, y) in [(30.3, 31.1), (55.3, 41.1), (80.3, 31.1), (40.3, 91.1)] {
        assert!(at(x, y) >= 1, "{x},{y} is filled");
    }
    assert_eq!(at(70.3, 91.1), 0);
}

#[test]
fn the_fill_lies_over_the_kept_and_waste_overlay() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    colour(&s, 1, "#D62828");
    let mut h = layout(&dir, &s);
    let overlay = |h: &AppHarness| {
        let id = app(h).ui.cut.kept.texture_id()?;
        painted(h)
            .iter()
            .position(|p| matches!(p, egui::Shape::Mesh(m) if m.texture_id == id))
    };
    app_mut(&mut h).ui.prepare.show_kept_waste = true;
    h.run_plan();
    wait_until(&mut h, |a| a.ui.cut.kept.pending());
    let below = overlay(&h).expect("the overlay in Layout");
    assert!(fills(&h, RED)[0].0 > below);
    prepare(&mut h);
    wait_until(&mut h, |a| a.ui.cut.kept.pending());
    let below = overlay(&h).expect("the overlay in Prepare");
    assert!(fills(&h, RED)[0].0 > below);
}

#[test]
fn the_fill_follows_a_drag_without_a_new_mesh() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let (_, b) = two_steps(&s);
    colour(&s, 2, "#D62828");
    select(&s, &[b]);
    let mut h = layout(&dir, &s);
    app_mut(&mut h).ui.prepare.snapping.on = false;
    let before = box_of(&fills(&h, RED)[0].1);
    let built = app(&h).ui.prepare.fills.built();
    let from = mm(&h, 80.0, 45.0);
    h.hover_at(from);
    h.run_plan();
    h.drag_at(from);
    h.run_plan();
    for x in [5.0, 10.0, 20.0] {
        h.hover_at(from + egui::vec2(x, 0.0));
        h.run_plan();
    }
    let now = box_of(&fills(&h, RED)[0].1);
    assert!(app(&h).ui.prepare.drag.is_some(), "still dragging");
    let moved = before.translate(egui::vec2(20.0, 0.0));
    assert!(same(now, moved), "{now:?} is not 10 mm right of {before:?}");
    h.drop_at(from + egui::vec2(20.0, 0.0));
    h.run_plan();
    wait_for_workers(&mut h);
    assert!(same(box_of(&fills(&h, RED)[0].1), moved), "and lands there");
    assert_eq!(app(&h).ui.prepare.fills.built(), built, "no new mesh");
}

/// The mesh follows the shape: an object whose shape changes (or lands
/// late from its worker) is filled as it is now.
#[test]
fn a_changed_shape_gets_a_new_fill() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let id = import_square(&s);
    colour(&s, 1, "#D62828");
    let mut h = layout(&dir, &s);
    run(&s, "object.rotate", json!({ "ids": [id], "degrees": 45.0 }));
    h.run_plan();
    wait_for_workers(&mut h);
    let red = fills(&h, RED);
    assert!(same(box_of(&red[0].1), screen_bounds(&h, &s, id)));
}

#[test]
fn an_object_outside_the_view_is_not_painted() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    colour(&s, 1, "#D62828");
    let mut h = layout(&dir, &s);
    assert_eq!(fills(&h, RED).len(), 1);
    known_view(&mut h, kurbo::Point::new(5000.0, 5000.0));
    assert!(fills(&h, RED).is_empty());
    known_view(&mut h, kurbo::Point::new(57.5, 57.5));
    assert_eq!(fills(&h, RED).len(), 1);
}

#[test]
fn the_material_colours_toggle_hides_the_fills_and_is_saved() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    colour(&s, 1, "#D62828");
    let mut h = harness_sized(&dir, s.clone(), [1400.0, 900.0], 8, |a| a);
    to_layout(&mut h);
    wait_for_workers(&mut h);
    h.get_by_role_and_label(Role::Tab, "View").click();
    h.run_plan();
    assert_eq!(fills(&h, RED).len(), 1, "on by default");
    for on in [false, true] {
        h.get_by_role_and_label(Role::Button, "Material colours")
            .click();
        h.run_plan();
        assert_eq!(!fills(&h, RED).is_empty(), on);
        assert_eq!(stored(&dir), on, "saved");
    }
    // The next start has it as it was.
    s.lock()
        .unwrap()
        .update_prefs(|p| p.show_material_colours = false)
        .unwrap();
    drop(h);
    let mut h = harness(&dir, s, false);
    to_layout(&mut h);
    wait_for_workers(&mut h);
    assert!(!app(&h).ui.prepare.show_material_colours);
    assert!(fills(&h, RED).is_empty());
}

#[test]
fn prepare_fills_the_same_and_follows_the_same_switch() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    // An L: not the same when mirrored.
    import(&s, r#"<path d="M40 30H50V40H70V50H40Z"/>"#);
    run(
        &s,
        "job.set_material",
        json!({ "id": "heat-transfer-vinyl" }),
    );
    colour(&s, 1, "#D62828");
    let mut h = harness_sized(&dir, s.clone(), [1400.0, 1000.0], 8, |a| a);
    let filled = |h: &AppHarness, x: f64, y: f64| {
        let red = fills(h, RED);
        assert_eq!(red.len(), 1);
        let at = app(h).ui.cut.view.mm_to_screen(kurbo::Point::new(x, y));
        covers(&red[0].1, at) == 1
    };
    run(&s, "job.set_mirror", json!({ "mirror": "off" }));
    prepare(&mut h);
    assert!(filled(&h, 42.3, 33.1) && !filled(&h, 67.3, 33.1));
    run(&s, "job.set_mirror", json!({ "mirror": "layout" }));
    h.run_plan();
    wait_for_workers(&mut h);
    assert!(
        !filled(&h, 42.3, 33.1) && filled(&h, 67.3, 33.1),
        "mirrored with the job"
    );
    // And so is the fill of the job as it is sent.
    let machine = s.lock().unwrap().machines.list[0].clone();
    let frozen = {
        let g = s.lock().unwrap();
        flatcraft_engine::jobs::freeze(&g, g.doc().id(), &machine, None, None).unwrap()
    };
    let sent = flatcraft::ui::jobs::preview::material_fills(&frozen, None);
    assert_eq!(covers(&sent[0].mesh, egui::pos2(42.3, 33.1)), 0);
    assert_eq!(covers(&sent[0].mesh, egui::pos2(67.3, 33.1)), 1);
    // One switch for both workspaces, saved.
    let switch = |h: &AppHarness| {
        h.get_by_role_and_label(Role::CheckBox, "Material colours")
            .accesskit_node()
            .toggled()
    };
    assert_eq!(switch(&h), Some(Toggled::True));
    h.get_by_role_and_label(Role::CheckBox, "Material colours")
        .click();
    h.run_plan();
    assert_eq!(switch(&h), Some(Toggled::False));
    assert!(fills(&h, RED).is_empty());
    assert!(!stored(&dir));
    to_layout(&mut h);
    wait_for_workers(&mut h);
    assert!(fills(&h, RED).is_empty(), "Layout follows");
}

#[test]
fn without_material_colours_the_canvas_paints_the_same() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    two_steps(&s);
    let mut h = layout(&dir, &s);
    for workspace in [Workspace::Layout, Workspace::Prepare] {
        app_mut(&mut h).ui.workspace = workspace;
        h.run_plan();
        wait_for_workers(&mut h);
        wait_until(&mut h, |a| a.ui.cut.kept.pending());
        // Only the canvas: Prepare's switch itself shows on or off.
        let area = match workspace {
            Workspace::Layout => app(&h).ui.prepare.canvas_rect,
            _ => app(&h).ui.cut.canvas_rect,
        };
        let on = common::painted_in(&h, area);
        assert!(!on.is_empty());
        app_mut(&mut h).ui.prepare.show_material_colours = false;
        h.run_plan();
        assert_eq!(common::painted_in(&h, area), on, "{workspace:?}");
        app_mut(&mut h).ui.prepare.show_material_colours = true;
    }
}

#[test]
fn the_jobs_preview_fills_whatever_the_switch_says() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    colour(&s, 1, "#D62828");
    common::jobs::test_machine(&s);
    s.lock()
        .unwrap()
        .update_prefs(|p| p.show_material_colours = false)
        .unwrap();
    let (mut h, _clock) = common::jobs::harness_with_clock(&dir, s.clone());
    common::jobs::send_to(&mut h, "Workbench test");
    common::jobs::step_until(&mut h, "the start check", |h| {
        !app(h).ui.start_check.cards.is_empty()
    });
    assert!(fills(&h, RED).is_empty(), "Prepare follows the switch");
    app_mut(&mut h).ui.workspace = Workspace::Jobs;
    h.run_plan();
    common::jobs::step_until(&mut h, "the fill in Jobs", |h| fills(h, RED).len() == 1);
    let runner = s.lock().unwrap().jobs.clone();
    for j in runner.jobs() {
        runner.cancel(j.id);
    }
}

/// The settings row writes the same value as the switches, and the canvas
/// follows at once.
#[test]
fn the_settings_row_sets_both_canvases() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    colour(&s, 1, "#D62828");
    let mut h = layout(&dir, &s);
    let ctx = h.ctx.clone();
    {
        let prefs = s.lock().unwrap().prefs.clone();
        let st = &mut app_mut(&mut h).ui.settings;
        st.base = Some(prefs.clone());
        st.draft = Some(Preferences {
            show_material_colours: false,
            ..prefs
        });
    }
    flatcraft::ui::settings_window::apply_staged(app_mut(&mut h), &ctx);
    h.run_plan();
    assert!(!stored(&dir));
    assert!(fills(&h, RED).is_empty());
}

/// Hovers the switch named "Material colours" until its card says `why`.
fn card_says(h: &mut AppHarness, role: Role, why: &str) {
    h.ctx
        .global_style_mut(|st| st.interaction.tooltip_delay = 0.0);
    let at = h
        .get_by_role_and_label(role, "Material colours")
        .rect()
        .center();
    h.hover_at(at);
    common::jobs::step_until(h, "the reason in the card", |h| {
        h.query_by_label_contains(why).is_some()
    });
}

fn dimmed(h: &AppHarness, role: Role) -> bool {
    h.get_by_role_and_label(role, "Material colours")
        .accesskit_node()
        .is_disabled()
}

/// The keep picker shows which part stays: no fill hides it, and the
/// switch says so.
#[test]
fn pick_what_stays_hides_the_fills_and_dims_the_switch() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let id = import_square(&s);
    colour(&s, 1, "#D62828");
    select(&s, &[id]);
    let mut h = harness_sized(&dir, s.clone(), [1400.0, 900.0], 8, |a| a);
    to_layout(&mut h);
    wait_for_workers(&mut h);
    h.get_by_role_and_label(Role::Tab, "View").click();
    h.run_plan();
    assert_eq!(fills(&h, RED).len(), 1);
    assert!(!dimmed(&h, Role::Button));
    h.get_by_label(flatcraft::ui::keep_pick::BUTTON).click();
    h.run_plan();
    assert!(app(&h).ui.prepare.keep_pick.is_some(), "picking");
    assert!(fills(&h, RED).is_empty());
    assert!(dimmed(&h, Role::Button));
    card_says(&mut h, Role::Button, tools::COLOURS_WHILE_PICKING);
    assert!(app(&h).ui.prepare.keep_pick.is_some(), "still picking");
    assert!(app(&h).ui.prepare.show_material_colours && stored(&dir));
    h.key_press(egui::Key::Escape);
    h.run_plan();
    assert!(app(&h).ui.prepare.keep_pick.is_none());
    assert_eq!(fills(&h, RED).len(), 1, "back afterwards");
    assert!(!dimmed(&h, Role::Button));
}

/// The simulation always shows what is kept and what is waste, so it has
/// no fills either.
#[test]
fn the_simulation_hides_the_fills_and_dims_the_switch() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    colour(&s, 1, "#D62828");
    let mut h = harness_sized(&dir, s.clone(), [1400.0, 1000.0], 8, |a| a);
    prepare(&mut h);
    assert_eq!(fills(&h, RED).len(), 1);
    assert!(!dimmed(&h, Role::CheckBox));
    let ctx = h.ctx.clone();
    app_mut(&mut h).apply(&ctx, vec![flatcraft::ui::Action::ShowSimulation]);
    h.run_plan();
    assert!(app(&h).ui.cut.sim_view);
    assert!(fills(&h, RED).is_empty());
    assert!(dimmed(&h, Role::CheckBox));
    let switch = h.get_by_role_and_label(Role::CheckBox, "Material colours");
    assert_eq!(switch.accesskit_node().toggled(), Some(Toggled::True));
    card_says(&mut h, Role::CheckBox, cut_bar::COLOURS_IN_SIMULATION);
    assert!(app(&h).ui.prepare.show_material_colours && stored(&dir));
    h.get_by_role_and_label(Role::Button, flatcraft::ui::cut::BACK_TO_JOB)
        .click();
    h.run_plan();
    assert_eq!(fills(&h, RED).len(), 1, "back afterwards");
    assert!(!dimmed(&h, Role::CheckBox));
}

/// The Offset card draws the originals it leaves uncut faint: their fill
/// is as faint, and full again once the card is closed.
#[test]
fn an_original_the_offset_card_leaves_uncut_has_a_faint_fill() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let id = import_square(&s);
    colour(&s, 1, "#D62828");
    select(&s, &[id]);
    let mut h = layout(&dir, &s);
    assert_eq!(strengths(&h, RED), [1.0]);
    h.get_by_role_and_label(Role::Button, "Offset").click();
    h.run_plan();
    wait_until(&mut h, |a| a.ui.prepare.offset_preview.busy());
    h.run_plan();
    assert_eq!(app(&h).ui.prepare.canvas_drawn.faint, 1, "drawn faint");
    assert_eq!(strengths(&h, RED), [0.35]);
    h.key_press(egui::Key::Escape);
    h.run_plan();
    assert_eq!(strengths(&h, RED), [1.0]);
}

/// While one object is edited from the inside, the others wait faint,
/// lines and fill.
#[test]
fn objects_outside_the_edited_one_have_a_faint_fill() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let (a, _) = two_steps(&s);
    colour(&s, 1, "#D62828");
    colour(&s, 2, "#F4C430");
    let mut h = layout(&dir, &s);
    app_mut(&mut h).ui.prepare.all_steps_shown = true;
    let doc = s.lock().unwrap().doc().id();
    flatcraft::ui::inside::enter(&mut app_mut(&mut h).ui.prepare, doc, a, Vec::new());
    h.run_plan();
    assert_eq!(app(&h).ui.prepare.canvas_drawn.faint, 1, "drawn faint");
    assert_eq!(strengths(&h, RED), [1.0], "the edited one");
    assert_eq!(strengths(&h, GOLD), [0.35], "the other one");
    flatcraft::ui::inside::leave(&mut app_mut(&mut h).ui.prepare);
    h.run_plan();
    assert_eq!(strengths(&h, GOLD), [1.0]);
}

/// A send of one step to the simulator freezes the plan it just played:
/// its job is filled where the mirrored cut puts the shape.
#[test]
fn a_mirrored_simulator_send_is_filled_where_it_is_cut() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import(&s, r#"<path d="M40 30H50V40H70V50H40Z"/>"#);
    colour(&s, 1, "#D62828");
    run(
        &s,
        "job.set_plotter",
        json!({ "id": "simulator:silhouette-cameo-2" }),
    );
    run(&s, "job.set_mirror", json!({ "mirror": "layout" }));
    let sent = run(&s, "job.send", json!({}));
    assert_eq!(sent["simulated"], json!(true), "{sent}");
    let runner = s.lock().unwrap().jobs.clone();
    let job = runner.jobs().last().expect("the job").id;
    let frozen = runner.frozen(job).expect("its frozen job");
    assert_eq!(frozen.steps.len(), 1);
    assert_eq!(frozen.steps[0].shapes.len(), 1, "one object");
    let fills = flatcraft::ui::jobs::preview::material_fills(&frozen, None);
    assert_eq!(fills.len(), 1);
    assert_eq!(fills[0].rgb, [0xD6, 0x28, 0x28]);
    let at = |x: f64, y: f64| {
        let p = fills[0].place.inverse() * kurbo::Point::new(x, y);
        covers(&fills[0].mesh, egui::pos2(p.x as f32, p.y as f32))
    };
    // The L's foot points left now.
    assert_eq!((at(42.3, 33.1), at(67.3, 33.1)), (0, 1));
}
