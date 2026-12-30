//! Bridges in the window: the Create group's Bridge split button, the
//! Bridge tool (B) and its preview of where a bridge holds.

use crate::common;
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
    to_layout(&mut h);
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
    assert_eq!(
        ids,
        [
            "text",
            "handwriting",
            "shapes",
            "shapes.menu",
            "shape.line",
            "shape.rectangle",
            "shape.ellipse",
            "shape.polygon",
            "shape.star",
            "shape.heart",
            "test_pattern",
            "bridge",
            "bridge.auto"
        ]
    );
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
    let fill = t.accent_layout.gamma_multiply(0.35);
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

// ---------------------------------------------------------------- editing a drawn bridge

use flatcraft::ui::canvas::HANDLE;
use flatcraft::ui::inspector::object::{BRIDGE_ROWS, STATUS_CARD, WIDTH_CARD};
use flatcraft_engine::commands::bridge::{NO_CUT, NO_FILE, NO_HEIGHT};

/// A bridge through `points` (mat mm), `width` wide, made as the window
/// makes it; its id.
fn add_bridge(s: &SharedSession, points: &[(f64, f64)], width: f64) -> u64 {
    let points: Vec<[f64; 2]> = points.iter().map(|(x, y)| [*x, *y]).collect();
    run(
        s,
        "object.add_bridge",
        json!({ "points_mm": points, "width_mm": width }),
    )["id"]
        .as_u64()
        .unwrap()
}

/// The local points of bridge `id`, as stored.
fn local_points(s: &SharedSession, id: u64) -> Vec<[f64; 2]> {
    let g = s.lock().unwrap();
    g.doc()
        .document
        .get(flatcraft_core::document::ObjectId(id))
        .and_then(|o| o.bridge.as_ref())
        .map(|b| b.points_mm.clone())
        .unwrap()
}

fn snap(h: &mut AppHarness) -> flatcraft::ui::prepare::Snapshot {
    let ctx = h.ctx.clone();
    flatcraft::ui::prepare::snapshot(app_mut(h), &ctx)
}

/// The round handles painted on the canvas, by their centres on screen.
fn round_handles(h: &AppHarness) -> Vec<Pos2> {
    let canvas = app(h).ui.prepare.canvas_rect;
    painted(h)
        .iter()
        .filter_map(|s| match s {
            egui::Shape::Circle(c) if (c.radius - HANDLE).abs() < 1e-3 => Some(c.center),
            _ => None,
        })
        .filter(|c| canvas.contains(*c))
        .collect()
}

/// The square scale handles painted.
fn square_handles(h: &AppHarness) -> usize {
    painted(h)
        .iter()
        .filter(|s| match s {
            egui::Shape::Rect(r) => (r.rect.width() - 2.0 * HANDLE).abs() < 1e-3,
            _ => false,
        })
        .count()
}

/// Hovers `label` and tells whether a card with `text` shows.
fn hover_shows(h: &mut AppHarness, label: &str, text: &str) -> bool {
    let text = &flatcraft::ui::groups::full(text);
    let before = h.query_all_by_label_contains(text).count();
    h.get_by_label(label).hover();
    h.run_plan();
    h.run_plan();
    let shown = h.query_all_by_label_contains(text).count() > before;
    h.hover_at(egui::pos2(1.0, 1.0));
    h.run_plan();
    shown
}

/// The view at `px` points per mm with `mm` at the canvas centre.
fn zoomed(h: &mut AppHarness, mm: Point, px: f32) -> CanvasView {
    let rect = app(h).ui.prepare.canvas_rect;
    let v = CanvasView {
        offset: rect.center().to_vec2() - Vec2::new(mm.x as f32, mm.y as f32) * px,
        px_per_mm: px,
    };
    let p = &mut app_mut(h).ui.prepare;
    p.view = v;
    p.fit_pending = false;
    h.run_plan();
    v
}

/// A bent bridge of three points across the O's left side.
const BENT: [(f64, f64); 3] = [(42.0, 60.0), (52.0, 56.0), (58.0, 60.0)];

#[test]
fn a_selected_bridge_has_point_handles() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    o_ring(&dir, &s, "stencil");
    let b = add_bridge(&s, &BENT, 2.0);
    select(&s, &[b]);
    let (mut h, v) = rig(&dir, s);
    wait_until(&mut h, landing);
    let shown = round_handles(&h);
    assert_eq!(shown.len(), 3, "{shown:?}");
    for (x, y) in BENT {
        let p = at(&v, x, y);
        assert!(
            shown.iter().any(|c| c.distance(p) < 0.5),
            "no handle at {x},{y}: {shown:?}"
        );
    }
    assert_eq!(square_handles(&h), 0, "no scale handles");
}

#[test]
fn dragging_a_point_handle_moves_that_point() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    o_ring(&dir, &s, "stencil");
    let b = add_bridge(&s, &BENT, 2.0);
    select(&s, &[b]);
    let (mut h, v) = rig(&dir, s.clone());
    wait_until(&mut h, landing);
    let before = undo_len(&s);
    let (x, y) = BENT[1];
    drag(&mut h, at(&v, x, y), at(&v, x, y + 5.0));
    wait_until(&mut h, landing);
    let made = bridges(&s);
    assert_eq!(made.len(), 1);
    let points = &made[0].1;
    assert!(near(points[0], Point::new(42.0, 60.0), 1e-3), "{points:?}");
    assert!(near(points[1], Point::new(52.0, 61.0), 1e-3), "{points:?}");
    assert!(near(points[2], Point::new(58.0, 60.0), 1e-3), "{points:?}");
    assert_eq!(undo_len(&s), before + 1);
    assert_eq!(selection(&s), vec![b]);
}

#[test]
fn the_cut_section_shows_width_and_status() {
    assert_eq!(BRIDGE_ROWS, ["Width", "Status"]);
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    o_ring(&dir, &s, "stencil");
    let b = add_bridge(&s, &[(45.0, 60.0), (58.0, 60.0)], 2.0);
    select(&s, &[b]);
    let (mut h, _) = rig(&dir, s);
    wait_until(&mut h, landing);
    h.get_by_label("Bridges");
    assert_eq!(field_text(&h, "Width"), "2");
    assert!(
        h.query_by_label_contains("Holds 1 place.").is_some(),
        "no status line"
    );
    assert!(hover_shows(&mut h, "Width", WIDTH_CARD));
    assert!(hover_shows(&mut h, "Status", STATUS_CARD));
    for label in ["Line mode", "Keep", "Strokes", "Overcut"] {
        assert!(disabled(&h, label), "{label}");
        assert!(hover_shows(&mut h, label, NO_CUT), "{label}");
    }
}

#[test]
fn a_mixed_selection_keeps_its_cut_rows() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let o = o_ring(&dir, &s, "stencil");
    let b = add_bridge(&s, &[(45.0, 60.0), (58.0, 60.0)], 2.0);
    select(&s, &[o]);
    let (mut h, _) = rig(&dir, s.clone());
    wait_until(&mut h, landing);
    let alone = flatcraft::ui::inspector::object::cut_summary(&snap(&mut h));
    select(&s, &[o, b]);
    h.run_plan();
    wait_until(&mut h, landing);
    for label in ["Line mode", "Keep", "Overcut"] {
        assert!(!disabled(&h, label), "{label}");
    }
    // The bridge's own keep is no value of the O's: the O's shows.
    assert_eq!(
        flatcraft::ui::inspector::object::cut_summary(&snap(&mut h)),
        alone
    );
    h.get_by_label("Bridges");
}

#[test]
fn typing_a_width_is_one_step() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    o_ring(&dir, &s, "stencil");
    let b = add_bridge(&s, &[(45.0, 60.0), (58.0, 60.0)], 2.0);
    select(&s, &[b]);
    let (mut h, _) = rig(&dir, s.clone());
    wait_until(&mut h, landing);
    let before = undo_len(&s);
    type_into(&mut h, "Width", "3");
    wait_until(&mut h, landing);
    assert_eq!(bridges(&s)[0].2, 3.0);
    assert_eq!(undo_len(&s), before + 1);
}

#[test]
fn an_unused_bridge_says_so() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    o_ring(&dir, &s, "stencil");
    let b = add_bridge(&s, &[(100.0, 100.0), (115.0, 100.0)], 2.0);
    select(&s, &[b]);
    let (mut h, _) = rig(&dir, s);
    wait_until(&mut h, landing);
    assert!(
        h.query_by_label_contains("Crosses no waste, so it does nothing. Draw it across a cut.")
            .is_some(),
        "no status line"
    );
}

#[test]
fn the_width_for_new_bridges_is_remembered() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    o_ring(&dir, &s, "stencil");
    select_none(&s);
    let (mut h, v) = rig(&dir, s.clone());
    assert!(h.query_by_label("New bridges").is_none());
    press_b(&mut h, &v);
    h.get_by_label("New bridges");
    assert_eq!(field_text(&h, "Width"), "2");
    type_into(&mut h, "Width", "3");
    wait_until(&mut h, landing);
    let stored = Preferences::load(&app(&h).config_dir).tool_cards;
    assert_eq!(
        stored
            .get(flatcraft::ui::bridge_tool::WIDTH_KEY)
            .map(String::as_str),
        Some("3")
    );
    assert!(tool(&h).is_some(), "the tool stays on");
    drag(&mut h, at(&v, 45.0, 60.0), at(&v, 58.0, 60.0));
    wait_until(&mut h, landing);
    let made = bridges(&s);
    assert_eq!(made.len(), 1, "{made:?}");
    assert_eq!(made[0].2, 3.0);
}

#[test]
fn a_bridge_has_its_icon_and_name_in_the_layers() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    o_ring(&dir, &s, "stencil");
    add_bridge(&s, &[(45.0, 60.0), (58.0, 60.0)], 2.0);
    let (mut h, _) = rig(&dir, s);
    settle(&mut h);
    let left = app(&h).ui.prepare.canvas_rect.left();
    assert!(
        h.query_all_by_label("Bridge 1")
            .any(|n| n.rect().right() <= left),
        "no row named Bridge 1"
    );
    let images = |name: &str| {
        h.query_all_by_role(Role::Image)
            .filter(|n| n.accesskit_node().label().as_deref() == Some(name))
            .count()
    };
    assert_eq!(images("Bridge"), 1);
    assert_eq!(images("SVG"), 1, "only the O");
    let sn = snap(&mut h);
    let o = sn.objects.iter().find(|o| o.bridge.is_some()).unwrap();
    assert_eq!(
        flatcraft::ui::objects::kind_of(o),
        (flatcraft::ui::icons::Icon::Bridge, "Bridge")
    );
}

#[test]
fn clicking_on_the_band_picks_the_bridge() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    o_ring(&dir, &s, "stencil");
    let b = add_bridge(&s, &[(100.0, 100.0), (115.0, 100.0)], 2.0);
    select_none(&s);
    let (mut h, _) = rig(&dir, s.clone());
    // 20 pt to the mm: 2 pt are 0.1 mm, and the line pick reaches 0.2 mm.
    let v = zoomed(&mut h, Point::new(107.0, 100.0), 20.0);
    // Past half the width and 2 pt: nothing.
    click_at(&mut h, at(&v, 107.0, 101.2));
    assert!(selection(&s).is_empty(), "{:?}", selection(&s));
    // 0.8 mm beside the centre line, inside the band.
    click_at(&mut h, at(&v, 107.0, 100.8));
    assert_eq!(selection(&s), vec![b]);
}

#[test]
fn bridge_actions_that_do_not_apply_are_dimmed() {
    use flatcraft::ui::context_menu::Item;
    use flatcraft::ui::inspector::object::item_why;
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    o_ring(&dir, &s, "stencil");
    let b = add_bridge(&s, &[(45.0, 60.0), (58.0, 60.0)], 2.0);
    select(&s, &[b]);
    let (mut h, _) = rig(&dir, s);
    wait_until(&mut h, landing);
    let sn = snap(&mut h);
    for act in [
        tools::Act::EditShapes,
        tools::Act::BreakApart,
        tools::Act::Offset,
        tools::Act::ConvertToPaths,
    ] {
        assert_eq!(tools::by_act(act).blocked(&sn), Some(NO_CUT), "{act:?}");
    }
    for act in [tools::Act::Trace, tools::Act::Reload] {
        assert_eq!(tools::by_act(act).blocked(&sn), Some(NO_FILE), "{act:?}");
    }
    let st = &app(&h).ui.prepare;
    for item in [Item::TraceAgain, Item::Reload, Item::Reconnect] {
        assert_eq!(item_why(item, &sn, st, &[b]), Some(NO_FILE), "{item:?}");
    }
    assert_eq!(flatcraft::ui::keep_pick::why_not(&sn, &[b]), Some(NO_CUT));
}

#[test]
fn the_h_of_a_straight_bridge_is_dimmed() {
    use flatcraft::ui::prepare::SizeField;
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    o_ring(&dir, &s, "stencil");
    let b = add_bridge(&s, &[(45.0, 60.0), (58.0, 60.0)], 2.0);
    select(&s, &[b]);
    let (mut h, _) = rig(&dir, s.clone());
    wait_until(&mut h, landing);
    let sn = snap(&mut h);
    assert_eq!(
        flatcraft::ui::ribbon::field_why(SizeField::Height, &sn),
        Some(NO_HEIGHT)
    );
    assert_eq!(
        flatcraft::ui::ribbon::field_why(SizeField::Width, &sn),
        None
    );
    assert!(disabled(&h, "Height (mm)"));
    assert!(hover_shows(&mut h, "Height (mm)", NO_HEIGHT));
    // The box is the band's, as the engine sizes it: H is the width.
    let mm = |h: &AppHarness, l: &str| field_text(h, l).parse::<f64>().unwrap();
    assert_eq!(mm(&h, "Height (mm)"), 2.0);
    assert_eq!(mm(&h, "Width (mm)"), 15.0);
    // A slanted one has both.
    let c = add_bridge(&s, &[(45.0, 40.0), (58.0, 45.0)], 2.0);
    select(&s, &[c]);
    h.run_plan();
    wait_until(&mut h, landing);
    let sn = snap(&mut h);
    assert_eq!(
        flatcraft::ui::ribbon::field_why(SizeField::Height, &sn),
        None
    );
    // A typed W lands as typed, in one step.
    let before = undo_len(&s);
    type_into(&mut h, "Width (mm)", "20");
    wait_until(&mut h, landing);
    assert_eq!(undo_len(&s), before + 1);
    assert_eq!(mm(&h, "Width (mm)"), 20.0);
}

#[test]
fn a_point_drag_on_a_rotated_bridge_and_on_a_linked_copy() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    o_ring(&dir, &s, "stencil");
    let b = add_bridge(&s, &BENT, 2.0);
    run(
        &s,
        "object.rotate",
        json!({ "ids": [b], "angle_deg": 30.0 }),
    );
    select(&s, &[b]);
    let (mut h, v) = rig(&dir, s.clone());
    wait_until(&mut h, landing);
    let placed = bridges(&s)[0].1.clone();
    let shown = round_handles(&h);
    for p in &placed {
        let q = at(&v, p.x, p.y);
        assert!(
            shown.iter().any(|c| c.distance(q) < 0.5),
            "{p:?}: {shown:?}"
        );
    }
    // The middle point to where the pointer lets go.
    let to = Point::new(placed[1].x + 3.0, placed[1].y + 4.0);
    drag(&mut h, at(&v, placed[1].x, placed[1].y), at(&v, to.x, to.y));
    wait_until(&mut h, landing);
    let now = bridges(&s)[0].1.clone();
    assert!(near(now[1], to, 1e-2), "{now:?} {to:?}");
    assert!(near(now[0], placed[0], 1e-6), "{now:?}");
    assert!(near(now[2], placed[2], 1e-6), "{now:?}");

    // On a linked copy: both copies change, each in its place.
    let ids = linked_copies(&s, b, 1);
    select(&s, &[ids[0]]);
    h.run_plan();
    wait_until(&mut h, landing);
    let placed = bridges(&s)[0].1.clone();
    let to = Point::new(placed[0].x - 2.0, placed[0].y);
    drag(&mut h, at(&v, placed[0].x, placed[0].y), at(&v, to.x, to.y));
    wait_until(&mut h, landing);
    assert!(near(bridges(&s)[0].1[0], to, 1e-2), "{:?}", bridges(&s));
    assert_eq!(local_points(&s, ids[0]), local_points(&s, ids[1]));
}

#[test]
fn enter_on_a_selected_bridge_does_not_go_inside() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    o_ring(&dir, &s, "stencil");
    let (mut h, v) = rig(&dir, s.clone());
    press_b(&mut h, &v);
    drag(&mut h, at(&v, 45.0, 60.0), at(&v, 58.0, 60.0));
    wait_until(&mut h, landing);
    assert_eq!(bridges(&s).len(), 1);
    // The new bridge is selected and no line is in progress: Enter does
    // nothing, a bridge has no shapes to edit.
    press(&mut h, Modifiers::NONE, Key::Enter);
    assert!(app(&h).ui.prepare.inside.is_none());
    assert!(tool(&h).is_some());
    // Without the tool, too.
    press(&mut h, Modifiers::NONE, Key::Escape);
    assert!(tool(&h).is_none());
    press(&mut h, Modifiers::NONE, Key::Enter);
    assert!(app(&h).ui.prepare.inside.is_none());
    // A double-click on it does not go inside either.
    double_click(&mut h, at(&v, 50.0, 60.0));
    assert!(app(&h).ui.prepare.inside.is_none());
}

#[test]
fn a_shown_bridge_draws_its_band_and_a_hidden_one_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    o_ring(&dir, &s, "stencil");
    let b = add_bridge(&s, &[(45.0, 60.0), (58.0, 60.0)], 2.0);
    select_none(&s);
    let (mut h, v) = rig(&dir, s.clone());
    wait_until(&mut h, landing);
    let t = app(&h).tokens;
    let fill = t.accent_layout.gamma_multiply(0.35);
    let mm = |p: Pos2| v.screen_to_mm(p);
    let filled = |h: &AppHarness| -> Vec<kurbo::Point> {
        painted(h)
            .iter()
            .filter_map(|s| match s {
                egui::Shape::Mesh(m) if m.vertices.iter().all(|x| x.color == fill) => {
                    Some(m.vertices.iter().map(|x| mm(x.pos)).collect::<Vec<_>>())
                }
                _ => None,
            })
            .flatten()
            .collect()
    };
    let used = filled(&h);
    assert!(!used.is_empty(), "no span filled");
    // The held place is the O's left stroke, the waste it crosses.
    for p in &used {
        let r = p.distance(CENTRE);
        assert!((5.9..=10.1).contains(&r), "{r} at {p:?}");
    }
    let dashed = |h: &AppHarness| {
        painted(h).iter().any(|s| match s {
            egui::Shape::LineSegment { stroke, points } => {
                stroke.color == t.text_dim
                    && points.iter().all(|p| {
                        let q = mm(*p);
                        (q.y - 60.0).abs() <= 1.1 && (44.0..=59.0).contains(&q.x)
                    })
            }
            _ => false,
        })
    };
    assert!(dashed(&h), "no dashed outline");
    run(
        &s,
        "object.set_visible",
        json!({ "ids": [b], "visible": false }),
    );
    h.run_plan();
    wait_until(&mut h, landing);
    assert!(filled(&h).is_empty());
    assert!(!dashed(&h), "a hidden bridge draws no outline");
}

// ---------------------------------------------------------------- Auto bridges

use egui::accesskit::Toggled;
use flatcraft::ui::arrange::PanelKind;
use flatcraft::ui::offset_preview::WORKING;

/// "BOOK" from plain paths, 69 x 20 mm, letters 20 mm tall with 3 mm
/// strokes: the B has two counters and each O one, so 4 islands. The
/// engine's bridge tests use the same file.
const BOOK: &str = include_str!("../../../flatcraft-engine/tests/fixtures/book.svg");

/// BOOK on copy paper (no backing sheet), its box's top-left at 20,20,
/// kept as `keep` (none: as imported).
fn book(dir: &tempfile::TempDir, s: &SharedSession, keep: Option<&str>) -> u64 {
    run(s, "job.set_material", json!({ "id": "copy-paper" }));
    let path = dir.path().join("book.svg");
    std::fs::write(&path, BOOK).unwrap();
    let id = import_file(s, &path);
    run(
        s,
        "object.move",
        json!({ "ids": [id], "x_mm": 20.0, "y_mm": 20.0 }),
    );
    if let Some(keep) = keep {
        run(s, "object.set_keep", json!({ "ids": [id], "keep": keep }));
    }
    id
}

/// BOOK kept as a stencil and selected, in the rig.
fn book_rig(dir: &tempfile::TempDir) -> (SharedSession, AppHarness, u64) {
    let s = session(dir);
    let b = book(dir, &s, Some("stencil"));
    select(&s, &[b]);
    let (mut h, _) = rig(dir, s.clone());
    wait_until(&mut h, landing);
    (s, h, b)
}

/// A click on the chevron of the Bridge split button, then the preview.
fn open_auto(h: &mut AppHarness) {
    h.get_by_role_and_label(Role::Button, "Auto bridges")
        .click();
    h.run_plan();
    wait_until(h, landing);
}

/// The bands the preview paints: one mesh each, filled in the accent.
fn accent_bands(h: &AppHarness) -> usize {
    let accent = app(h).tokens.accent_layout;
    painted(h)
        .iter()
        .filter(|s| match s {
            egui::Shape::Mesh(m) => {
                !m.vertices.is_empty() && m.vertices.iter().all(|x| x.color == accent)
            }
            _ => false,
        })
        .count()
}

fn says(h: &AppHarness, text: &str) -> bool {
    painted_texts(h).iter().any(|t| t == text)
}

fn auto_open(h: &AppHarness) -> bool {
    app(h)
        .ui
        .prepare
        .panel
        .as_ref()
        .is_some_and(|p| p.kind == PanelKind::AutoBridges)
}

#[test]
fn the_chevron_opens_auto_bridges_with_a_preview() {
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h, _) = book_rig(&dir);
    open_auto(&mut h);
    assert!(auto_open(&h));
    for label in [
        "Width",
        "Direction",
        "Bridges per island",
        "Join separate pieces",
    ] {
        h.get_by_label(label);
    }
    assert_eq!(accent_bands(&h), 8);
    assert!(says(&h, "Holds 4 islands with 8 bridges."));
    assert!(bridges(&s).is_empty(), "a preview changes nothing");
}

#[test]
fn one_per_island_changes_the_preview() {
    let dir = tempfile::tempdir().unwrap();
    let (_s, mut h, _) = book_rig(&dir);
    open_auto(&mut h);
    values(&mut h).set("object.auto_bridges", "per_island", 1);
    h.run_plan();
    wait_until(&mut h, landing);
    assert_eq!(accent_bands(&h), 4);
    assert!(says(&h, "Holds 4 islands with 4 bridges."));
}

#[test]
fn ok_adds_the_bridges_in_one_step() {
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h, _) = book_rig(&dir);
    open_auto(&mut h);
    let before = undo_len(&s);
    click_ok(&mut h);
    let made = bridges(&s);
    assert_eq!(made.len(), 8, "{made:?}");
    let g = s.lock().unwrap();
    for (id, _, _) in &made {
        let o = g
            .doc()
            .document
            .get(flatcraft_core::document::ObjectId(*id));
        assert!(o.and_then(|o| o.bridge.as_ref()).unwrap().auto, "{id}");
    }
    drop(g);
    assert_eq!(undo_len(&s), before + 1);
    assert!(app(&h).ui.prepare.panel.is_none(), "OK closes the card");
}

#[test]
fn replace_shows_only_when_there_are_auto_bridges() {
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h, b) = book_rig(&dir);
    open_auto(&mut h);
    assert!(h.query_by_label_contains("Replace the").is_none());
    click_ok(&mut h);
    select(&s, &[b]);
    h.run_plan();
    open_auto(&mut h);
    let row = h.get_by_label("Replace the 8 bridges Auto bridges made before");
    assert_eq!(row.accesskit_node().toggled(), Some(Toggled::True));
    // The preview puts the 8 new ones where the 8 old ones go.
    assert!(says(&h, "Holds 4 islands with 8 bridges."));
}

#[test]
fn join_separate_pieces_starts_on_for_pieces() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let path = dir.path().join("o.svg");
    std::fs::write(&path, O_RING).unwrap();
    let ids: Vec<u64> = (0..3)
        .map(|k| {
            let id = import_file(&s, &path);
            let x = 30.0 + 25.0 * f64::from(k);
            run(
                &s,
                "object.move",
                json!({ "ids": [id], "x_mm": x, "y_mm": 50.0 }),
            );
            run(
                &s,
                "object.set_keep",
                json!({ "ids": [id], "keep": "pieces" }),
            );
            id
        })
        .collect();
    select(&s, &ids);
    let (mut h, _) = rig(&dir, s.clone());
    open_auto(&mut h);
    let join = |h: &AppHarness| {
        app(h)
            .ui
            .prepare
            .panel
            .as_ref()
            .unwrap()
            .card
            .bool("object.auto_bridges", "join_pieces")
    };
    assert_eq!(join(&h), Some(true), "Pieces: on");
    h.get_by_role_and_label(Role::Button, &cancel_name())
        .click();
    h.run_plan();
    run(
        &s,
        "object.set_keep",
        json!({ "ids": [ids[0]], "keep": "stencil" }),
    );
    select(&s, &[ids[0]]);
    h.run_plan();
    open_auto(&mut h);
    assert_eq!(join(&h), Some(false), "a Stencil: off");
}

#[test]
fn the_preview_never_builds_in_a_frame() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    let dir = tempfile::tempdir().unwrap();
    let (_s, mut h, _) = book_rig(&dir);
    let go = Arc::new(AtomicBool::new(false));
    let gate = go.clone();
    app_mut(&mut h)
        .ui
        .prepare
        .bridge_preview
        .set_planner(move |input, ids, settings, replace| {
            while !gate.load(Ordering::SeqCst) {
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            flatcraft_engine::bridge::auto::plan(input, ids, settings, replace)
        });
    // `run_plan` waits for the preview: frames are stepped by hand here.
    h.get_by_role_and_label(Role::Button, "Auto bridges")
        .click();
    for _ in 0..3 {
        h.step();
    }
    assert!(auto_open(&h));
    assert!(app(&h).ui.prepare.bridge_preview.busy());
    assert!(says(&h, WORKING), "{:?}", painted_texts(&h));
    assert_eq!(accent_bands(&h), 0, "nothing to show yet");
    let ok = h.get_by_role_and_label(Role::Button, "OK");
    assert!(
        ok.accesskit_node().is_disabled(),
        "OK waits for the preview"
    );
    go.store(true, Ordering::SeqCst);
    wait_until(&mut h, landing);
    assert!(!says(&h, WORKING));
    assert_eq!(accent_bands(&h), 8);
}

#[test]
fn the_stencil_card_offers_add_bridges_and_auto_bridges() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let b = book(&dir, &s, None);
    select(&s, &[b]);
    let (mut h, _) = rig(&dir, s.clone());
    h.get_by_role_and_label(Role::ComboBox, "Keep").click();
    h.run_plan();
    h.get_by_label("Stencil").click();
    h.run_plan();
    wait_until(&mut h, landing);
    let card = app(&h).ui.prepare.report.as_ref().expect("the hint card");
    assert_eq!(card.header, "Parts that fall out");
    assert!(
        card.all()
            .iter()
            .any(|i| i.code == flatcraft_engine::report::Code::FloatingIslands)
    );
    // "Auto bridges..." selects BOOK and opens the card on it.
    select_none(&s);
    h.run_plan();
    assert!(
        !hover_shows(&mut h, "Auto bridges...", "Nothing selected"),
        "its card speaks of this object, not the whole project"
    );
    assert!(hover_shows(
        &mut h,
        "Auto bridges...",
        flatcraft::ui::bridge_tool::HINT_AUTO_BRIDGES_CARD
    ));
    h.get_by_role_and_label(Role::Button, "Auto bridges...")
        .click();
    h.run_plan();
    wait_until(&mut h, landing);
    assert!(auto_open(&h));
    assert_eq!(
        app(&h).ui.prepare.panel.as_ref().unwrap().selection,
        [b].into()
    );
    h.get_by_role_and_label(Role::Button, &cancel_name())
        .click();
    h.run_plan();
    // "Add bridges" runs object.auto_bridges.
    h.get_by_role_and_label(Role::Button, "Add bridges").click();
    h.run_plan();
    wait_until(&mut h, landing);
    assert_eq!(bridges(&s).len(), 8);
}

/// The bridges' accent fill on the canvas, counted in vertices.
fn bridge_fill(h: &AppHarness) -> usize {
    let fill = app(h).tokens.accent_layout.gamma_multiply(0.35);
    painted(h)
        .iter()
        .filter_map(|s| match s {
            egui::Shape::Mesh(m) if m.vertices.iter().all(|x| x.color == fill) => {
                Some(m.vertices.len())
            }
            _ => None,
        })
        .sum()
}

/// A hidden step hides its bridges like its other objects: no band, no
/// point handles. Hiding the bridge's group did that already.
#[test]
fn a_hidden_step_hides_its_bridges() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    o_ring(&dir, &s, "stencil");
    let b = add_bridge(&s, &BENT, 2.0);
    select(&s, &[b]);
    let (mut h, _v) = rig(&dir, s.clone());
    wait_until(&mut h, landing);
    assert!(bridge_fill(&h) > 0, "the bridge is drawn");
    assert_eq!(round_handles(&h).len(), 3);
    run(&s, "steps.show", json!({ "id": 1, "hidden": true }));
    h.run_plan();
    assert_eq!(bridge_fill(&h), 0, "a bridge of a hidden step is drawn");
    assert!(round_handles(&h).is_empty(), "a hidden bridge has handles");
    run(&s, "steps.show", json!({ "id": 1, "hidden": false }));
    h.run_plan();
    assert!(bridge_fill(&h) > 0, "shown again");
}
