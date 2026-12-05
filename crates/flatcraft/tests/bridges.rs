//! Bridges in the window: the Create group's Bridge split button, the
//! Bridge tool (B) and its preview of where a bridge holds.

mod common;
use common::RunPlan;

use common::prepare::*;
use common::*;
use egui::accesskit::Role;
use egui::{Event, Key, Modifiers, Pos2, Vec2};
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use flatcraft::ui::bridge_tool::{Drawing, HINT};
use flatcraft::ui::canvas::{CanvasView, PX_PER_MM_100};
use flatcraft::ui::tools::{self, GroupId};
use flatcraft_engine::prefs::Preferences;
use flatcraft_engine::session::Origin;
use flatcraft_mcp::SharedSession;
use kurbo::Point;
use serde_json::{Value, json};

/// An O, 20 mm wide: a 4 mm stroke round a 12 mm counter, one even-odd
/// path of two circles.
const O_RING: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="20mm" height="20mm" viewBox="0 0 20 20"><path fill-rule="evenodd" d="M0 10A10 10 0 1 0 20 10A10 10 0 1 0 0 10Z M4 10A6 6 0 1 0 16 10A6 6 0 1 0 4 10Z"/></svg>"#;

/// The centre of the O of [`o_ring`].
const CENTRE: Point = Point::new(60.0, 60.0);

fn run(s: &SharedSession, cmd: &str, params: Value) -> Value {
    s.lock()
        .unwrap()
        .execute(cmd, params, Origin::User)
        .unwrap_or_else(|e| panic!("{cmd}: {e:?}"))
}

/// One O at 50,50 (centre 60,60, stroke from radius 6 to 10), kept as
/// `keep`.
fn o_ring(dir: &tempfile::TempDir, s: &SharedSession, keep: &str) -> u64 {
    let path = dir.path().join("o.svg");
    std::fs::write(&path, O_RING).unwrap();
    let id = import_file(s, &path);
    run(
        s,
        "object.move",
        json!({ "ids": [id], "x_mm": 50.0, "y_mm": 50.0 }),
    );
    run(s, "object.set_keep", json!({ "ids": [id], "keep": keep }));
    id
}

/// Prepare on the Layout tab, 1 mm = 2 pt, the O's centre at the canvas
/// centre.
fn rig(dir: &tempfile::TempDir, s: SharedSession) -> (AppHarness, CanvasView) {
    let mut h = harness(dir, s, false);
    to_prepare(&mut h);
    h.get_by_role_and_label(Role::Tab, "Layout").click();
    h.run_plan();
    let v = known_view(&mut h, CENTRE);
    (h, v)
}

fn cursor(h: &AppHarness) -> egui::CursorIcon {
    // output: the cursor is the last frame's state
    h.output().platform_output.cursor_icon
}

fn hint_shown(h: &AppHarness) -> bool {
    painted_texts(h).iter().any(|t| t == HINT)
}

fn tool(h: &AppHarness) -> Option<&Drawing> {
    app(h).ui.prepare.bridge_tool.as_ref()
}

fn at(v: &CanvasView, x: f64, y: f64) -> Pos2 {
    v.mm_to_screen(Point::new(x, y))
}

/// The bridges of the document with their ids and their points on the
/// mat, in document order.
fn bridges(s: &SharedSession) -> Vec<(u64, Vec<Point>, f64)> {
    let g = s.lock().unwrap();
    g.doc()
        .document
        .objects
        .iter()
        .filter_map(|o| {
            let b = o.bridge.as_ref()?;
            let points = flatcraft_engine::bridge::object::placed_points(o)
                .into_iter()
                .map(|p| Point::new(p[0], p[1]))
                .collect();
            Some((o.id.0, points, b.width_mm))
        })
        .collect()
}

fn near(a: Point, b: Point, tol: f64) -> bool {
    a.distance(b) < tol
}

/// Starts the tool with B, with the pointer over the canvas, and waits
/// for its preview worker.
fn press_b(h: &mut AppHarness, v: &CanvasView) {
    h.hover_at(at(v, CENTRE.x, CENTRE.y));
    h.run_plan();
    press(h, Modifiers::NONE, Key::B);
    wait_until(h, landing);
}

/// A double-click at `at`. A test frame lasts longer than a real
/// double-click may take, so the delay is longer; the clicks before are
/// long past, so this is no triple click.
fn double_click(h: &mut AppHarness, at: Pos2) {
    h.hover_at(at);
    h.run_plan();
    h.ctx
        .options_mut(|o| o.input_options.max_double_click_delay = 2.0);
    for _ in 0..8 {
        h.step();
    }
    double_click_at(h, at);
    wait_until(h, landing);
}

/// A whole drag with `modifiers` held from start to end.
fn drag_with(h: &mut AppHarness, from: Pos2, to: Pos2, modifiers: Modifiers) {
    h.event(Event::ModifiersChanged(modifiers));
    drag(h, from, to);
    h.event(Event::ModifiersChanged(Modifiers::NONE));
    wait_until(h, landing);
}

/// Undo, as the person gives it: the menu bar has the key on macOS, the
/// key handler elsewhere.
fn undo(h: &mut AppHarness) {
    if cfg!(target_os = "macos") {
        let ctx = h.ctx.clone();
        app_mut(h).apply(
            &ctx,
            vec![flatcraft::ui::Action::Menu(
                flatcraft::ui::menu_model::Cmd::Undo,
            )],
        );
        h.run_plan();
    } else {
        press(h, Modifiers::COMMAND, Key::Z);
    }
}

#[test]
fn the_create_group_has_the_bridge_split_button() {
    let ids: Vec<&str> = GroupId::Create.tools().map(|t| t.id).collect();
    assert_eq!(ids, ["text", "test_pattern", "bridge", "bridge.auto"]);
    let pins = flatcraft_engine::prefs::default_ribbon_pins();
    assert!(pins.iter().any(|p| p == "bridge"));
    assert!(!pins.iter().any(|p| p == "bridge.auto"));
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    o_ring(&dir, &s, "stencil");
    let (h, _) = rig(&dir, s);
    let group = h.get_by_role_and_label(Role::Button, "Create").rect();
    for name in ["Bridge", "Auto bridges"] {
        let b = h.get_by_role_and_label(Role::Button, name);
        assert!(!b.accesskit_node().is_disabled(), "{name}");
        assert!(b.rect().left() >= group.left() - 0.5, "{name}");
        assert!(b.rect().right() <= group.right() + 0.5, "{name}");
    }
    // The chevron sits right of the main part, touching it.
    let main = h.get_by_role_and_label(Role::Button, "Bridge").rect();
    let more = h.get_by_role_and_label(Role::Button, "Auto bridges").rect();
    assert!(
        (more.left() - main.right()).abs() < 0.5,
        "{main:?} {more:?}"
    );
}

#[test]
fn b_starts_the_tool_with_its_hint_and_cursor() {
    let dir = tempfile::tempdir().unwrap();
    let (mut h, v) = rig(&dir, session(&dir));
    h.hover_at(at(&v, CENTRE.x, CENTRE.y));
    h.run_plan();
    assert!(!hint_shown(&h));
    press(&mut h, Modifiers::NONE, Key::B);
    assert!(tool(&h).is_some());
    assert!(hint_shown(&h), "{:?}", painted_texts(&h));
    assert_eq!(cursor(&h), egui::CursorIcon::Crosshair);
    press(&mut h, Modifiers::NONE, Key::Escape);
    assert!(tool(&h).is_none());
    assert!(!hint_shown(&h));
    assert_ne!(cursor(&h), egui::CursorIcon::Crosshair);
}

#[test]
fn b_in_a_field_types_a_b() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = import_square(&s);
    select(&s, &[a]);
    let (mut h, _) = rig(&dir, s);
    h.get_by_label("X (mm)").click();
    h.run_plan();
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.run_plan();
    for pressed in [true, false] {
        h.event(Event::Key {
            key: Key::B,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: Modifiers::NONE,
        });
        if pressed {
            h.event(Event::Text("B".into()));
        }
    }
    h.run_plan();
    assert!(tool(&h).is_none());
    assert!(!hint_shown(&h));
    assert!(
        h.ctx.egui_wants_keyboard_input(),
        "the field keeps the keys"
    );
    assert_eq!(field_text(&h, "X (mm)"), "B");
}

#[test]
fn a_drag_draws_one_straight_bridge() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    o_ring(&dir, &s, "stencil");
    let (mut h, v) = rig(&dir, s.clone());
    press_b(&mut h, &v);
    let before = undo_len(&s);
    // From the sheet across the O's left side into its counter.
    drag(&mut h, at(&v, 45.0, 60.0), at(&v, 58.0, 60.0));
    wait_until(&mut h, landing);
    let made = bridges(&s);
    assert_eq!(made.len(), 1, "{made:?}");
    let (id, points, width) = &made[0];
    assert_eq!(points.len(), 2, "{points:?}");
    assert!(near(points[0], Point::new(45.0, 60.0), 1e-3), "{points:?}");
    assert!(near(points[1], Point::new(58.0, 60.0), 1e-3), "{points:?}");
    assert_eq!(*width, 2.0);
    assert_eq!(selection(&s), vec![*id]);
    assert!(tool(&h).is_some_and(|d| d.points.is_empty()));
    assert!(hint_shown(&h));
    assert_eq!(undo_len(&s), before + 1);
}

#[test]
fn clicks_and_enter_draw_a_bent_bridge() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    o_ring(&dir, &s, "stencil");
    let (mut h, v) = rig(&dir, s.clone());
    press_b(&mut h, &v);
    let corners = [(45.0, 60.0), (55.0, 55.0), (58.0, 62.0)];
    for (x, y) in corners {
        click_at(&mut h, at(&v, x, y));
    }
    assert_eq!(tool(&h).unwrap().points.len(), 3);
    assert!(bridges(&s).is_empty(), "no bridge before Enter");
    press(&mut h, Modifiers::NONE, Key::Enter);
    wait_until(&mut h, landing);
    let made = bridges(&s);
    assert_eq!(made.len(), 1, "{made:?}");
    assert_eq!(made[0].1.len(), 3);
    for (p, (x, y)) in made[0].1.iter().zip(corners) {
        assert!(near(*p, Point::new(x, y), 1e-3), "{p:?}");
    }
    // A double-click as the third point ends the line too.
    click_at(&mut h, at(&v, 75.0, 60.0));
    click_at(&mut h, at(&v, 68.0, 64.0));
    double_click(&mut h, at(&v, 62.0, 60.0));
    let made = bridges(&s);
    assert_eq!(made.len(), 2, "{made:?}");
    assert_eq!(made[1].1.len(), 3, "{:?}", made[1].1);
    assert!(tool(&h).is_some_and(|d| d.points.is_empty()));
}

#[test]
fn shift_gives_15_degree_steps_and_ctrl_stops_snapping() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    o_ring(&dir, &s, "stencil");
    let (mut h, v) = rig(&dir, s.clone());
    press_b(&mut h, &v);
    // A drag at 50 degrees lands at 45.
    let from = Point::new(40.0, 45.0);
    let to = from + Vec2Mm::from_angle(50f64.to_radians()) * 20.0;
    drag_with(
        &mut h,
        at(&v, from.x, from.y),
        at(&v, to.x, to.y),
        Modifiers::SHIFT,
    );
    let made = bridges(&s);
    assert_eq!(made.len(), 1, "{made:?}");
    let d = made[0].1[1] - made[0].1[0];
    assert!(
        (d.atan2().to_degrees() - 45.0).abs() < 1e-9,
        "{}",
        d.atan2().to_degrees()
    );
    // With snapping on, an end 0.3 mm from the O's centre lands on it.
    snapping_on(&mut h);
    let end = Point::new(60.3, 60.2);
    drag_with(
        &mut h,
        at(&v, 45.0, 60.0),
        at(&v, end.x, end.y),
        Modifiers::NONE,
    );
    let made = bridges(&s);
    assert_eq!(made.len(), 2, "{made:?}");
    assert!(near(made[1].1[1], CENTRE, 1e-6), "{:?}", made[1].1);
    // Holding Ctrl places it where the pointer is.
    drag_with(&mut h, at(&v, 45.0, 60.0), at(&v, end.x, end.y), suspend());
    let made = bridges(&s);
    assert_eq!(made.len(), 3, "{made:?}");
    assert!(near(made[2].1[1], end, 1e-3), "{:?}", made[2].1);
}

type Vec2Mm = kurbo::Vec2;

/// The key that places freely: Control on macOS, Ctrl elsewhere.
fn suspend() -> Modifiers {
    if cfg!(target_os = "macos") {
        Modifiers::CTRL
    } else {
        Modifiers::CTRL | Modifiers::COMMAND
    }
}

#[test]
fn esc_drops_the_line_then_leaves_the_tool() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    o_ring(&dir, &s, "stencil");
    let (mut h, v) = rig(&dir, s.clone());
    press_b(&mut h, &v);
    let before = undo_len(&s);
    click_at(&mut h, at(&v, 45.0, 60.0));
    click_at(&mut h, at(&v, 58.0, 60.0));
    assert_eq!(tool(&h).unwrap().points.len(), 2);
    press(&mut h, Modifiers::NONE, Key::Escape);
    assert!(tool(&h).is_some_and(|d| d.points.is_empty()));
    assert!(hint_shown(&h));
    assert!(bridges(&s).is_empty());
    assert_eq!(undo_len(&s), before);
    press(&mut h, Modifiers::NONE, Key::Escape);
    assert!(tool(&h).is_none());
    assert!(!hint_shown(&h));
}

#[test]
fn the_preview_shows_used_spans_in_the_accent_colour() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    o_ring(&dir, &s, "stencil");
    let (mut h, v) = rig(&dir, s.clone());
    press_b(&mut h, &v);
    let (doc, rev) = {
        let g = s.lock().unwrap();
        (g.doc().id(), g.doc().revision())
    };
    assert!(app(&h).ui.prepare.bridge_preview.waste(doc, rev).is_some());
    // Pressed at the left of the O and held across it.
    let from = at(&v, 45.0, 60.0);
    let to = at(&v, 66.0, 60.0);
    h.hover_at(from);
    h.run_plan();
    // held: the line is drawn while the button is down
    h.drag_at(from);
    h.run_plan();
    h.hover_at(to);
    h.run_plan();
    let t = app(&h).tokens;
    let fill = t.accent_prepare.gamma_multiply(0.35);
    let mm = |p: Pos2| v.screen_to_mm(p);
    let shapes = painted(&h);
    let used: Vec<&egui::Mesh> = shapes
        .iter()
        .filter_map(|s| match s {
            egui::Shape::Mesh(m) if m.vertices.iter().all(|x| x.color == fill) => Some(&**m),
            _ => None,
        })
        .filter(|m| !m.vertices.is_empty())
        .collect();
    assert!(!used.is_empty(), "no span filled");
    // Every filled point lies in the O's stroke, the waste it crosses.
    for m in &used {
        for x in &m.vertices {
            let r = mm(x.pos).distance(CENTRE);
            assert!((5.9..=10.1).contains(&r), "{r} at {:?}", mm(x.pos));
        }
    }
    // The part over the counter (kept) is outlined dashed.
    let dashed_in_counter = shapes.iter().any(|s| match s {
        egui::Shape::LineSegment { points, stroke } => {
            stroke.color == t.text_dim && points.iter().all(|p| mm(*p).distance(CENTRE) < 5.0)
        }
        _ => false,
    });
    assert!(dashed_in_counter, "no dashed outline over the counter");
    h.drop_at(to);
    wait_until(&mut h, landing);
}

#[test]
fn auto_bridges_has_no_pin_toggle_of_its_own() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    o_ring(&dir, &s, "stencil");
    // Only the chevron's id is pinned: the split button shows, and the
    // Bridge row counts it as pinned.
    s.lock()
        .unwrap()
        .update_prefs(|p| p.ribbon_pins = vec!["bridge.auto".into()])
        .unwrap();
    let (mut h, _) = rig(&dir, s);
    h.get_by_role_and_label(Role::Button, "Bridge");
    h.get_by_role_and_label(Role::Button, "Auto bridges");
    h.get_by_role_and_label(Role::Button, "Create").click();
    h.run_plan();
    let row = h
        .get_by_label(&tools::by_act(tools::Act::AutoBridges).row_name())
        .rect()
        .center();
    h.hover_at(row);
    h.run_plan();
    h.run_plan();
    for name in ["Pin Auto bridges", "Unpin Auto bridges"] {
        assert!(h.query_by_label(name).is_none(), "{name}");
    }
    // Unpinning Bridge takes both ids away.
    h.get_by_label("Unpin Bridge").click();
    h.run_plan();
    let stored = Preferences::load(&app(&h).config_dir).ribbon_pins;
    assert!(
        !stored.iter().any(|p| p == "bridge" || p == "bridge.auto"),
        "{stored:?}"
    );
}

#[test]
fn the_tool_draws_right_on_a_panned_and_zoomed_view() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    o_ring(&dir, &s, "stencil");
    let (mut h, _) = rig(&dir, s.clone());
    // 300 %, the O's centre 40 pt left and 25 pt up of the canvas centre.
    let rect = app(&h).ui.prepare.canvas_rect;
    let px = PX_PER_MM_100 * 3.0;
    let v = CanvasView {
        offset: rect.center().to_vec2()
            - Vec2::new(40.0, 25.0)
            - Vec2::new(CENTRE.x as f32, CENTRE.y as f32) * px,
        px_per_mm: px,
    };
    {
        let p = &mut app_mut(&mut h).ui.prepare;
        p.view = v;
        p.fit_pending = false;
    }
    h.run_plan();
    press_b(&mut h, &v);
    drag(&mut h, at(&v, 47.0, 58.0), at(&v, 57.0, 61.0));
    wait_until(&mut h, landing);
    let made = bridges(&s);
    assert_eq!(made.len(), 1, "{made:?}");
    assert!(near(made[0].1[0], Point::new(47.0, 58.0), 1e-3), "{made:?}");
    assert!(near(made[0].1[1], Point::new(57.0, 61.0), 1e-3), "{made:?}");
}

#[test]
fn undo_with_a_line_in_progress_drops_a_point() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    o_ring(&dir, &s, "stencil");
    let (mut h, v) = rig(&dir, s.clone());
    press_b(&mut h, &v);
    let before = undo_len(&s);
    for (x, y) in [(45.0, 60.0), (55.0, 55.0), (58.0, 62.0)] {
        click_at(&mut h, at(&v, x, y));
    }
    undo(&mut h);
    assert_eq!(tool(&h).unwrap().points.len(), 2);
    assert_eq!(undo_len(&s), before);
    undo(&mut h);
    undo(&mut h);
    assert!(tool(&h).is_some_and(|d| d.points.is_empty()));
    assert_eq!(undo_len(&s), before);
    assert_eq!(objects(&s), 1, "the O is still there");
}

fn objects(s: &SharedSession) -> usize {
    s.lock().unwrap().doc().document.objects.len()
}
