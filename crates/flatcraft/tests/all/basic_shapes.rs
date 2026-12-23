//! Basic shapes on the canvas: drawing one with a shape tool (a drag, a
//! click, Shift, Alt, snapping), leaving the tool, one tool at a time,
//! and the end handles of a selected line.

use crate::common;
use common::RunPlan;
use common::prepare::*;
use common::*;

use egui::accesskit::Role;
use egui::{Event, Key, Modifiers, Pos2};
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use flatcraft::ui::canvas::{CanvasView, HANDLE};
use flatcraft::ui::prepare::SelectTool;
use flatcraft::ui::shape_tool::{self, box_of, hint, line_of};
use flatcraft_core::basic_shape::{BasicKind, BasicShape};
use flatcraft_engine::session::Origin;
use flatcraft_mcp::SharedSession;
use kurbo::Point;
use serde_json::{Value, json};

fn run(s: &SharedSession, cmd: &str, params: Value) -> Value {
    s.lock()
        .unwrap()
        .execute(cmd, params, Origin::User)
        .unwrap_or_else(|e| panic!("{cmd}: {e:?}"))
}

fn close(a: f64, b: f64, tol: f64) -> bool {
    (a - b).abs() <= tol
}

fn near(a: Point, b: Point, tol: f64) -> bool {
    a.distance(b) <= tol
}

// ---------------------------------------------------------------- pure

#[test]
fn shift_draws_a_regular_hexagon() {
    let r = box_of(
        BasicKind::Polygon,
        Point::new(0.0, 0.0),
        Point::new(40.0, 10.0),
        true,
        false,
    );
    assert!(close(r.x0, 0.0, 1e-9) && close(r.y0, 0.0, 1e-9), "{r:?}");
    assert!(close(r.width(), 40.0, 1e-9), "{r:?}");
    assert!(close(r.height(), 40.0 / 0.866_025_4, 1e-3), "{r:?}");
    assert!(close(r.height(), 46.188, 1e-3), "{r:?}");
}

#[test]
fn shift_draws_a_square_and_a_circle() {
    for kind in [BasicKind::Rectangle, BasicKind::Ellipse, BasicKind::Heart] {
        let r = box_of(kind, Point::ZERO, Point::new(10.0, 30.0), true, false);
        assert!(close(r.width(), 30.0, 1e-9), "{kind:?} {r:?}");
        assert!(close(r.height(), 30.0, 1e-9), "{kind:?} {r:?}");
    }
}

#[test]
fn alt_draws_from_the_centre() {
    let r = box_of(
        BasicKind::Rectangle,
        Point::new(50.0, 50.0),
        Point::new(60.0, 55.0),
        false,
        true,
    );
    assert_eq!(r, kurbo::Rect::new(40.0, 45.0, 60.0, 55.0));
}

#[test]
fn a_drag_up_and_left_still_gives_a_box() {
    let r = box_of(
        BasicKind::Ellipse,
        Point::new(50.0, 50.0),
        Point::new(30.0, 40.0),
        false,
        false,
    );
    assert_eq!(r, kurbo::Rect::new(30.0, 40.0, 50.0, 50.0));
    // Regular, the box stays on the drag's side of the anchor.
    let r = box_of(
        BasicKind::Rectangle,
        Point::new(50.0, 50.0),
        Point::new(30.0, 45.0),
        true,
        false,
    );
    assert_eq!(r, kurbo::Rect::new(30.0, 30.0, 50.0, 50.0));
}

#[test]
fn shift_turns_a_line_in_45_degree_steps() {
    let anchor = Point::new(0.0, 0.0);
    let end = Point::new(10.0, 9.0);
    let (centre, length, rotation) = line_of(anchor, end, true);
    assert!(close(rotation, 45.0, 1e-9), "{rotation}");
    assert!(close(length, end.distance(anchor), 1e-9), "{length}");
    let half = length / 2.0;
    let c = half * std::f64::consts::FRAC_1_SQRT_2;
    assert!(near(centre, Point::new(c, c), 1e-9), "{centre:?}");
    // Without Shift it follows the pointer.
    let (centre, length, rotation) = line_of(anchor, end, false);
    assert!(close(rotation, 9f64.atan2(10.0).to_degrees(), 1e-9));
    assert!(close(length, end.distance(anchor), 1e-9));
    assert!(near(centre, Point::new(5.0, 4.5), 1e-9));
}

#[test]
fn the_hints_name_each_shape() {
    let tail = "Alt: from the centre. A click drops a 50 mm one. Esc: back to selecting.";
    assert_eq!(
        hint(BasicKind::Line),
        "Drag to draw a line. Shift: 45 degree steps. A click drops a 50 mm one. Esc: back to selecting."
    );
    for (kind, start) in [
        (
            BasicKind::Rectangle,
            "Drag to draw a rectangle. Shift: a square.",
        ),
        (
            BasicKind::Ellipse,
            "Drag to draw an ellipse. Shift: a circle.",
        ),
        (
            BasicKind::Polygon,
            "Drag to draw a polygon. Shift: regular.",
        ),
        (BasicKind::Star, "Drag to draw a star. Shift: regular."),
        (
            BasicKind::Heart,
            "Drag to draw a heart. Shift: a square box.",
        ),
    ] {
        assert_eq!(hint(kind), format!("{start} {tail}"), "{kind:?}");
    }
    for k in BasicKind::ALL {
        assert!(!hint(k).contains('\u{2014}'));
    }
}

// ---------------------------------------------------------------- window

/// The centre of the view in the window tests.
const CENTRE: Point = Point::new(60.0, 40.0);

/// Prepare on the Layout tab, 1 mm = 2 pt, `CENTRE` at the canvas centre.
fn rig(dir: &tempfile::TempDir, s: SharedSession) -> (AppHarness, CanvasView) {
    let mut h = harness(dir, s, false);
    to_layout(&mut h);
    h.get_by_role_and_label(Role::Tab, "Layout").click();
    h.run_plan();
    let v = known_view(&mut h, CENTRE);
    h.hover_at(v.mm_to_screen(CENTRE));
    h.run_plan();
    (h, v)
}

fn at(v: &CanvasView, x: f64, y: f64) -> Pos2 {
    v.mm_to_screen(Point::new(x, y))
}

fn cursor(h: &AppHarness) -> egui::CursorIcon {
    // output: the cursor is the last frame's state
    h.output().platform_output.cursor_icon
}

fn tool(h: &AppHarness) -> Option<BasicKind> {
    app(h).ui.prepare.shape_tool.as_ref().map(|d| d.kind)
}

fn hint_shown(h: &AppHarness, kind: BasicKind) -> bool {
    painted_texts(h).iter().any(|t| *t == hint(kind))
}

/// A basic shape of the document: its id, settings, centre, turn and step.
#[derive(Debug, Clone)]
struct Made {
    id: u64,
    shape: BasicShape,
    centre: Point,
    rotation: f64,
    step: u32,
}

impl Made {
    /// The two ends of a line on the mat.
    fn ends(&self) -> [Point; 2] {
        let BasicShape::Line { length_mm } = self.shape else {
            panic!("not a line: {self:?}");
        };
        let d = kurbo::Vec2::from_angle(self.rotation.to_radians()) * (length_mm / 2.0);
        [self.centre - d, self.centre + d]
    }
}

fn made(s: &SharedSession) -> Vec<Made> {
    let g = s.lock().unwrap();
    g.doc()
        .document
        .objects
        .iter()
        .filter_map(|o| {
            Some(Made {
                id: o.id.0,
                shape: o.basic_shape.clone()?,
                centre: o.transform.center_mm,
                rotation: o.transform.rotation_deg,
                step: o.step.0,
            })
        })
        .collect()
}

fn active_step(s: &SharedSession) -> u32 {
    s.lock().unwrap().doc().document.active_step().0
}

/// A whole drag with `modifiers` held from start to end.
fn drag_with(h: &mut AppHarness, from: Pos2, to: Pos2, modifiers: Modifiers) {
    h.event(Event::ModifiersChanged(modifiers));
    drag(h, from, to);
    h.event(Event::ModifiersChanged(Modifiers::NONE));
    h.run_plan();
    wait_until(h, landing);
}

#[test]
fn pressing_r_and_dragging_draws_a_rectangle() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let (mut h, v) = rig(&dir, s.clone());
    assert!(!hint_shown(&h, BasicKind::Rectangle));
    press(&mut h, Modifiers::NONE, Key::R);
    assert_eq!(tool(&h), Some(BasicKind::Rectangle));
    assert!(
        hint_shown(&h, BasicKind::Rectangle),
        "{:?}",
        painted_texts(&h)
    );
    assert_eq!(cursor(&h), egui::CursorIcon::Crosshair);
    drag(&mut h, at(&v, 40.0, 30.0), at(&v, 70.0, 50.0));
    wait_until(&mut h, landing);
    let m = made(&s);
    assert_eq!(m.len(), 1, "{m:?}");
    let BasicShape::Rectangle {
        width_mm,
        height_mm,
        ..
    } = m[0].shape
    else {
        panic!("{m:?}");
    };
    assert!(close(width_mm, 30.0, 0.5), "{width_mm}");
    assert!(close(height_mm, 20.0, 0.5), "{height_mm}");
    assert!(near(m[0].centre, Point::new(55.0, 40.0), 0.5), "{m:?}");
    assert_eq!(selection(&s), vec![m[0].id]);
    assert_eq!(m[0].step, active_step(&s));
}

#[test]
fn n_and_a_drag_draw_a_line() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let (mut h, v) = rig(&dir, s.clone());
    press(&mut h, Modifiers::NONE, Key::N);
    assert_eq!(tool(&h), Some(BasicKind::Line));
    drag(&mut h, at(&v, 40.0, 30.0), at(&v, 70.0, 70.0));
    wait_until(&mut h, landing);
    let m = made(&s);
    assert_eq!(m.len(), 1, "{m:?}");
    let [a, b] = m[0].ends();
    assert!(near(a, Point::new(40.0, 30.0), 0.5), "{a:?}");
    assert!(near(b, Point::new(70.0, 70.0), 0.5), "{b:?}");
}

#[test]
fn a_click_drops_a_50_mm_shape() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let (mut h, v) = rig(&dir, s.clone());
    press(&mut h, Modifiers::NONE, Key::E);
    click_at(&mut h, at(&v, 60.0, 40.0));
    wait_until(&mut h, landing);
    press(&mut h, Modifiers::NONE, Key::P);
    click_at(&mut h, at(&v, 100.0, 40.0));
    wait_until(&mut h, landing);
    let m = made(&s);
    assert_eq!(m.len(), 2, "{m:?}");
    assert_eq!(
        m[0].shape,
        BasicShape::Ellipse {
            width_mm: 50.0,
            height_mm: 50.0
        }
    );
    assert!(near(m[0].centre, Point::new(60.0, 40.0), 0.5), "{m:?}");
    let BasicShape::Polygon {
        width_mm,
        height_mm,
        ..
    } = m[1].shape
    else {
        panic!("{m:?}");
    };
    assert_eq!(width_mm, 50.0);
    assert!(close(height_mm, 57.735, 1e-3), "{height_mm}");
    assert!(near(m[1].centre, Point::new(100.0, 40.0), 0.5), "{m:?}");
}

/// The line segments painted at `x` on screen, top to bottom.
fn segments_at_x(h: &AppHarness, x: f32) -> usize {
    painted(h)
        .iter()
        .filter(|s| match s {
            egui::Shape::LineSegment { points, .. } => {
                (points[0].x - x).abs() < 0.5 && (points[1].x - x).abs() < 0.5
            }
            _ => false,
        })
        .count()
}

#[test]
fn the_corner_snaps_to_an_object_edge() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    run(
        &s,
        "object.add_basic_shape",
        json!({ "kind": "rectangle", "x_mm": 40.0, "y_mm": 0.0,
                "settings": { "width_mm": 20.0, "height_mm": 20.0 } }),
    );
    let (mut h, v) = rig(&dir, s.clone());
    snapping_on(&mut h);
    press(&mut h, Modifiers::NONE, Key::R);
    let from = at(&v, 0.0, 30.0);
    let to = at(&v, 39.8, 50.0);
    let edge = at(&v, 40.0, 0.0).x;
    h.hover_at(to);
    h.run_plan();
    let before = segments_at_x(&h, edge);
    // Held at the end: the guide of the edge shows.
    h.hover_at(from);
    h.run_plan();
    // held: the guide shows while the button is down
    h.drag_at(from);
    h.run_plan();
    h.hover_at(from + (to - from) * 0.5);
    h.run_plan();
    h.hover_at(to);
    h.run_plan();
    assert!(!app(&h).ui.prepare.snap_matches.is_empty(), "no snap");
    assert!(
        segments_at_x(&h, edge) > before,
        "no guide at the object's edge"
    );
    h.drop_at(to);
    h.run_plan();
    wait_until(&mut h, landing);
    let m = made(&s);
    assert_eq!(m.len(), 2, "{m:?}");
    let BasicShape::Rectangle { width_mm, .. } = m[1].shape else {
        panic!("{m:?}");
    };
    assert!(close(width_mm, 40.0, 1e-3), "{width_mm}");
    assert!(app(&h).ui.prepare.snap_matches.is_empty());
}

#[test]
fn one_drawn_shape_is_one_undo_step() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let (mut h, v) = rig(&dir, s.clone());
    press(&mut h, Modifiers::NONE, Key::S);
    let before = undo_len(&s);
    drag(&mut h, at(&v, 40.0, 30.0), at(&v, 70.0, 60.0));
    wait_until(&mut h, landing);
    assert_eq!(made(&s).len(), 1);
    assert_eq!(undo_len(&s), before + 1);
    assert_eq!(tool(&h), Some(BasicKind::Star));
    h.run_plan();
    assert!(hint_shown(&h, BasicKind::Star), "{:?}", painted_texts(&h));
}

#[test]
fn shift_and_alt_draw_a_circle_from_the_centre() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let (mut h, v) = rig(&dir, s.clone());
    press(&mut h, Modifiers::NONE, Key::E);
    drag_with(
        &mut h,
        at(&v, 60.0, 40.0),
        at(&v, 70.0, 45.0),
        Modifiers::SHIFT | Modifiers::ALT,
    );
    let m = made(&s);
    assert_eq!(m.len(), 1, "{m:?}");
    let BasicShape::Ellipse {
        width_mm,
        height_mm,
    } = m[0].shape
    else {
        panic!("{m:?}");
    };
    assert!(close(width_mm, 20.0, 0.5), "{width_mm}");
    assert!(close(height_mm, 20.0, 0.5), "{height_mm}");
    assert!(near(m[0].centre, Point::new(60.0, 40.0), 0.5), "{m:?}");
}

#[test]
fn esc_and_v_leave_the_tool() {
    let dir = tempfile::tempdir().unwrap();
    let (mut h, _) = rig(&dir, session(&dir));
    press(&mut h, Modifiers::NONE, Key::R);
    assert!(tool(&h).is_some());
    press(&mut h, Modifiers::NONE, Key::Escape);
    assert!(tool(&h).is_none());
    assert!(!hint_shown(&h, BasicKind::Rectangle));
    assert_ne!(cursor(&h), egui::CursorIcon::Crosshair);
    press(&mut h, Modifiers::NONE, Key::R);
    press(&mut h, Modifiers::NONE, Key::V);
    assert!(tool(&h).is_none());
    press(&mut h, Modifiers::NONE, Key::R);
    press(&mut h, Modifiers::NONE, Key::L);
    assert!(tool(&h).is_none());
    assert_eq!(app(&h).ui.prepare.select_tool, SelectTool::Lasso);
}

#[test]
fn the_text_tool_ends_the_shape_tool() {
    let dir = tempfile::tempdir().unwrap();
    let (mut h, _) = rig(&dir, session(&dir));
    // T ends a shape tool, and a shape tool ends the Text tool.
    press(&mut h, Modifiers::NONE, Key::R);
    press(&mut h, Modifiers::NONE, Key::T);
    assert!(tool(&h).is_none());
    assert!(app(&h).ui.prepare.text_tool);
    press(&mut h, Modifiers::NONE, Key::H);
    assert_eq!(tool(&h), Some(BasicKind::Heart));
    assert!(!app(&h).ui.prepare.text_tool);
    // The same with the Bridge tool.
    press(&mut h, Modifiers::NONE, Key::B);
    assert!(tool(&h).is_none());
    assert!(app(&h).ui.prepare.bridge_tool.is_some());
    press(&mut h, Modifiers::NONE, Key::E);
    assert_eq!(tool(&h), Some(BasicKind::Ellipse));
    assert!(app(&h).ui.prepare.bridge_tool.is_none());
    // Only one hint shows.
    assert!(hint_shown(&h, BasicKind::Ellipse));
    assert!(
        !painted_texts(&h)
            .iter()
            .any(|t| t == flatcraft::ui::bridge_tool::HINT)
    );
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

/// A 30 mm line from 0,0 to 30,0, selected.
fn a_line(s: &SharedSession) -> u64 {
    let r = run(
        s,
        "object.add_basic_shape",
        json!({ "kind": "line", "center_mm": [15.0, 0.0],
                "settings": { "length_mm": 30.0 } }),
    );
    let id = r["id"].as_u64().unwrap();
    select(s, &[id]);
    id
}

#[test]
fn dragging_a_line_end_changes_length_and_angle() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let id = a_line(&s);
    let (mut h, v) = rig(&dir, s.clone());
    wait_until(&mut h, landing);
    h.run_plan();
    let shown = round_handles(&h);
    assert_eq!(shown.len(), 2, "{shown:?}");
    for (x, y) in [(0.0, 0.0), (30.0, 0.0)] {
        let p = at(&v, x, y);
        assert!(
            shown.iter().any(|c| c.distance(p) < 0.5),
            "no handle at {x},{y}: {shown:?}"
        );
    }
    assert_eq!(square_handles(&h), 0, "no scale handles");
    let before = undo_len(&s);
    drag(&mut h, at(&v, 30.0, 0.0), at(&v, 30.0, -40.0));
    wait_until(&mut h, landing);
    let m = made(&s);
    assert_eq!(m.len(), 1);
    let BasicShape::Line { length_mm } = m[0].shape else {
        panic!("{m:?}");
    };
    assert!(close(length_mm, 50.0, 0.01), "{length_mm}");
    let [a, b] = m[0].ends();
    assert!(near(a, Point::new(0.0, 0.0), 0.01), "{a:?}");
    assert!(near(b, Point::new(30.0, -40.0), 0.01), "{b:?}");
    assert_eq!(undo_len(&s), before + 1);
    assert_eq!(selection(&s), vec![id]);
}

#[test]
fn shift_turns_a_line_end_in_45_degree_steps() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    a_line(&s);
    let (mut h, v) = rig(&dir, s.clone());
    wait_until(&mut h, landing);
    h.run_plan();
    let before = undo_len(&s);
    drag_with(
        &mut h,
        at(&v, 30.0, 0.0),
        at(&v, 25.0, -12.0),
        Modifiers::SHIFT,
    );
    let m = made(&s);
    let [a, b] = m[0].ends();
    assert!(near(a, Point::ZERO, 0.01), "{a:?}");
    let d = b - a;
    assert!(
        close(d.y.atan2(d.x).to_degrees(), -45.0, 1e-6),
        "{}",
        d.y.atan2(d.x).to_degrees()
    );
    assert!(close(d.hypot(), 25f64.hypot(12.0), 0.1), "{}", d.hypot());
    assert_eq!(undo_len(&s), before + 1);
}

#[test]
fn an_end_handle_has_its_card() {
    assert_eq!(shape_tool::END_TITLE, "End handle");
    assert_eq!(
        shape_tool::END_CARD,
        "Drag to move this end of the line. Its length and angle follow. Shift keeps it in 45 degree steps."
    );
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    a_line(&s);
    let (mut h, v) = rig(&dir, s.clone());
    wait_until(&mut h, landing);
    h.hover_at(at(&v, 30.0, 0.0));
    h.run_plan();
    h.run_plan();
    assert!(
        h.query_all_by_label_contains(shape_tool::END_CARD)
            .next()
            .is_some(),
        "no card over the end handle"
    );
}

#[test]
fn the_h_of_a_flat_line_is_dimmed() {
    use flatcraft::ui::prepare::SizeField;
    use flatcraft::ui::ribbon::field_why;
    use flatcraft_engine::basic_shape::LINE_NO_HEIGHT;
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let id = a_line(&s);
    let (mut h, _) = rig(&dir, s.clone());
    wait_until(&mut h, landing);
    let sn = snap(&mut h);
    assert_eq!(field_why(SizeField::Height, &sn), Some(LINE_NO_HEIGHT));
    assert_eq!(field_why(SizeField::Width, &sn), None);
    assert!(disabled(&h, "Height (mm)"));
    let before = h.query_all_by_label_contains(LINE_NO_HEIGHT).count();
    h.get_by_label("Height (mm)").hover();
    h.run_plan();
    h.run_plan();
    assert!(
        h.query_all_by_label_contains(LINE_NO_HEIGHT).count() > before,
        "the card says why"
    );
    h.hover_at(egui::pos2(1.0, 1.0));
    h.run_plan();
    // Standing up, it has no width.
    run(&s, "object.rotate", json!({ "ids": [id], "degrees": 90 }));
    wait_until(&mut h, landing);
    let sn = snap(&mut h);
    assert_eq!(field_why(SizeField::Width, &sn), Some(LINE_NO_HEIGHT));
    assert_eq!(field_why(SizeField::Height, &sn), None);
    // A slanted line takes both.
    run(&s, "object.rotate", json!({ "ids": [id], "degrees": 30 }));
    wait_until(&mut h, landing);
    let sn = snap(&mut h);
    assert_eq!(field_why(SizeField::Width, &sn), None);
    assert_eq!(field_why(SizeField::Height, &sn), None);
}

// ---------------------------------------------------------------- inspector

use flatcraft::ui::context_menu::{self, Item};
use flatcraft::ui::inspector::basic_shape as section;
use flatcraft_core::basic_shape::radius_range;
use flatcraft_engine::basic_shape::{CONVERT_FIRST, LINE_CUT_FIXED};

fn snap(h: &mut AppHarness) -> flatcraft::ui::prepare::Snapshot {
    let ctx = h.ctx.clone();
    flatcraft::ui::prepare::snapshot(app_mut(h), &ctx)
}

fn toasts(h: &AppHarness) -> Vec<String> {
    app(h).ui.toasts.iter().map(|t| t.text.clone()).collect()
}

/// The nodes named `label` in the inspector (right of the canvas, below
/// the ribbon).
fn in_panel<'a>(h: &'a AppHarness, label: &'a str) -> Vec<egui_kittest::Node<'a>> {
    let left = app(h).ui.prepare.canvas_rect.right();
    let top = app(h).ui.prepare.canvas_rect.top();
    h.query_all_by_label(label)
        .filter(|n| n.rect().left() >= left && n.rect().top() >= top)
        .collect()
}

/// The one node named `label` in the inspector, scrolled into view.
fn panel_node<'a>(h: &'a mut AppHarness, label: &'a str) -> egui_kittest::Node<'a> {
    {
        let found = in_panel(h, label);
        assert_eq!(found.len(), 1, "{label} in the panel");
        found[0].scroll_to_me();
    }
    h.run_plan();
    let mut found = in_panel(h, label);
    assert_eq!(found.len(), 1, "{label} in the panel");
    found.remove(0)
}

fn panel_disabled(h: &mut AppHarness, label: &str) -> bool {
    panel_node(h, label).accesskit_node().is_disabled()
}

/// Whether hovering the row `label` of the inspector shows `text`.
fn hover_says(h: &mut AppHarness, label: &str, text: &str) -> bool {
    let before = h.query_all_by_label_contains(text).count();
    panel_node(h, label).hover();
    h.run_plan();
    h.run_plan();
    let shown = h.query_all_by_label_contains(text).count() > before;
    h.hover_at(egui::pos2(1.0, 1.0));
    h.run_plan();
    shown
}

/// Types `value` into the inspector field `label` and presses Enter.
fn type_in_panel(h: &mut AppHarness, label: &str, value: &str) {
    panel_node(h, label).click();
    h.run_plan();
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.run_plan();
    h.event(Event::Text(value.into()));
    h.run_plan();
    h.key_press(Key::Enter);
    h.run_plan();
}

/// A basic shape of `kind` with `settings`, selected.
fn a_shape(s: &SharedSession, kind: &str, settings: Value) -> u64 {
    let r = run(
        s,
        "object.add_basic_shape",
        json!({ "kind": kind, "center_mm": [60.0, 40.0], "settings": settings }),
    );
    let id = r["id"].as_u64().unwrap();
    select(s, &[id]);
    id
}

fn shape_of(s: &SharedSession, id: u64) -> Option<BasicShape> {
    let g = s.lock().unwrap();
    g.doc()
        .document
        .get(flatcraft_core::document::ObjectId(id))
        .and_then(|o| o.basic_shape.clone())
}

#[test]
fn the_section_shows_the_kinds_rows() {
    assert_eq!(
        section::rows(BasicKind::Line),
        ["Length", "Convert to paths"]
    );
    assert_eq!(
        section::rows(BasicKind::Rectangle),
        ["Width", "Height", "Corner radius", "Convert to paths"]
    );
    assert_eq!(
        section::rows(BasicKind::Star),
        [
            "Width",
            "Height",
            "Keep regular",
            "Points",
            "Depth",
            "Convert to paths"
        ]
    );
    for k in BasicKind::ALL {
        assert_eq!(section::name(k), format!("{} section", k.name()));
    }
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let rect = a_shape(&s, "rectangle", json!({}));
    let (mut h, _) = rig(&dir, s.clone());
    settle(&mut h);
    let rect_of = |h: &AppHarness, label: &str| {
        let found = in_panel(h, label);
        assert_eq!(found.len(), 1, "{label} in the panel");
        found[0].rect()
    };
    // The title is the kind's name, right before Cut.
    let head = rect_of(&h, section::name(BasicKind::Rectangle));
    let mut last = head.bottom() - 0.5;
    for label in section::rows(BasicKind::Rectangle) {
        let r = rect_of(&h, label);
        assert!(r.top() >= last, "{label} follows: {r:?} after {last}");
        last = r.top();
    }
    assert!(rect_of(&h, "Lines").top() > last);
    assert!(in_panel(&h, "Points").is_empty());
    // A star: its points and depth.
    let star = a_shape(&s, "star", json!({}));
    settle(&mut h);
    assert!(in_panel(&h, section::name(BasicKind::Rectangle)).is_empty());
    for label in ["Points", "Depth", "Keep regular"] {
        assert_eq!(in_panel(&h, label).len(), 1, "{label}");
    }
    assert!(in_panel(&h, "Corner radius").is_empty());
    // Two kinds at once: no section.
    select(&s, &[rect, star]);
    settle(&mut h);
    for k in BasicKind::ALL {
        assert!(in_panel(&h, section::name(k)).is_empty(), "{k:?}");
    }
}

#[test]
fn typing_sides_changes_the_polygon() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let id = a_shape(&s, "polygon", json!({}));
    let (mut h, _) = rig(&dir, s.clone());
    settle(&mut h);
    let before = undo_len(&s);
    type_in_panel(&mut h, "Sides", "8");
    settle(&mut h);
    let Some(BasicShape::Polygon { sides, .. }) = shape_of(&s, id) else {
        panic!("{:?}", shape_of(&s, id));
    };
    assert_eq!(sides, 8);
    assert_eq!(undo_len(&s), before + 1);
    // 13 sides are refused by the field: nothing changes.
    type_in_panel(&mut h, "Sides", "13");
    settle(&mut h);
    h.key_press(Key::Escape);
    settle(&mut h);
    let Some(BasicShape::Polygon { sides, .. }) = shape_of(&s, id) else {
        panic!();
    };
    assert_eq!(sides, 8);
    assert_eq!(undo_len(&s), before + 1);
}

#[test]
fn keep_regular_sets_the_height() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let id = a_shape(&s, "polygon", json!({}));
    let (mut h, _) = rig(&dir, s.clone());
    settle(&mut h);
    assert!(keep_regular_on(&h), "on at first");
    let before = undo_len(&s);
    type_in_panel(&mut h, "Width", "60");
    settle(&mut h);
    let Some(BasicShape::Polygon {
        width_mm,
        height_mm,
        ..
    }) = shape_of(&s, id)
    else {
        panic!();
    };
    assert!(close(width_mm, 60.0, 1e-9), "{width_mm}");
    assert!(close(height_mm, 69.282, 1e-3), "{height_mm}");
    assert_eq!(undo_len(&s), before + 1);
    // Back: the height sets the width.
    type_in_panel(&mut h, "Height", "34.641");
    settle(&mut h);
    let Some(BasicShape::Polygon { width_mm, .. }) = shape_of(&s, id) else {
        panic!();
    };
    assert!(close(width_mm, 30.0, 1e-3), "{width_mm}");
    // Off: the width changes alone.
    panel_node(&mut h, section::KEEP_REGULAR).click();
    settle(&mut h);
    assert!(!keep_regular_on(&h));
    type_in_panel(&mut h, "Width", "50");
    settle(&mut h);
    let Some(BasicShape::Polygon {
        width_mm,
        height_mm,
        ..
    }) = shape_of(&s, id)
    else {
        panic!();
    };
    assert!(close(width_mm, 50.0, 1e-9), "{width_mm}");
    assert!(close(height_mm, 34.641, 1e-3), "{height_mm}");
}

/// Whether the inspector's Keep regular switch is on.
fn keep_regular_on(h: &AppHarness) -> bool {
    app(h)
        .ui
        .prepare
        .keep_regular
        .as_ref()
        .is_some_and(|k| k.on)
}

#[test]
fn keep_regular_fits_the_height_to_new_sides() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let id = a_shape(
        &s,
        "polygon",
        json!({ "width_mm": 50.0, "height_mm": 57.735 }),
    );
    let (mut h, _) = rig(&dir, s.clone());
    settle(&mut h);
    assert!(keep_regular_on(&h), "a regular hexagon: on");
    let before = undo_len(&s);
    type_in_panel(&mut h, "Sides", "3");
    settle(&mut h);
    let Some(BasicShape::Polygon {
        width_mm,
        height_mm,
        sides,
        ..
    }) = shape_of(&s, id)
    else {
        panic!("{:?}", shape_of(&s, id));
    };
    assert_eq!(sides, 3);
    assert!(close(width_mm, 50.0, 1e-9), "{width_mm}");
    assert!(close(height_mm, 43.301, 0.01), "{height_mm}");
    assert_eq!(undo_len(&s), before + 1);
    // A star's depth too.
    let star = a_shape(&s, "star", json!({}));
    settle(&mut h);
    assert!(keep_regular_on(&h));
    type_in_panel(&mut h, "Depth", "30");
    settle(&mut h);
    let Some(BasicShape::Star {
        width_mm,
        height_mm,
        points,
        depth,
    }) = shape_of(&s, star)
    else {
        panic!();
    };
    let a = flatcraft_core::basic_shape::regular_aspect(BasicKind::Star, points, depth);
    assert!(close(depth, 0.3, 1e-9), "{depth}");
    assert!(
        close(height_mm, width_mm / a, 1e-6),
        "{width_mm} x {height_mm}"
    );
}

#[test]
fn keep_regular_starts_on_only_for_regular_shapes() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let stretched = a_shape(
        &s,
        "polygon",
        json!({ "width_mm": 50.0, "height_mm": 30.0 }),
    );
    let (mut h, _) = rig(&dir, s.clone());
    settle(&mut h);
    assert!(!keep_regular_on(&h), "a stretched polygon: off");
    // Off: the width changes alone.
    type_in_panel(&mut h, "Width", "60");
    settle(&mut h);
    assert_eq!(shape_of(&s, stretched).unwrap().size(), (60.0, 30.0));
    // A regular one and the stretched one together: off.
    let regular = a_shape(&s, "polygon", json!({}));
    select(&s, &[regular, stretched]);
    settle(&mut h);
    assert!(!keep_regular_on(&h), "one of them is stretched: off");
    // The regular one alone: on.
    select(&s, &[regular]);
    settle(&mut h);
    assert!(keep_regular_on(&h), "a regular polygon: on");
}

#[test]
fn a_too_big_radius_shows_the_message() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let id = a_shape(
        &s,
        "rectangle",
        json!({ "width_mm": 40.0, "height_mm": 20.0 }),
    );
    let (mut h, _) = rig(&dir, s.clone());
    settle(&mut h);
    let before = undo_len(&s);
    type_in_panel(&mut h, "Corner radius", "15");
    settle(&mut h);
    assert!(toasts(&h).contains(&radius_range(10.0)), "{:?}", toasts(&h));
    assert_eq!(undo_len(&s), before);
    type_in_panel(&mut h, "Corner radius", "4");
    settle(&mut h);
    let Some(BasicShape::Rectangle {
        corner_radius_mm, ..
    }) = shape_of(&s, id)
    else {
        panic!();
    };
    assert_eq!(corner_radius_mm, 4.0);
}

#[test]
fn a_line_dims_cut_mode_and_strokes() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let line = a_line(&s);
    let (mut h, _) = rig(&dir, s.clone());
    settle(&mut h);
    // The reason sends you to the Line style row, which says Fold.
    assert!(LINE_CUT_FIXED.contains("fold line") && LINE_CUT_FIXED.contains("Line style"));
    for label in ["Line mode", "Strokes"] {
        assert!(panel_disabled(&mut h, label), "{label}");
        assert!(hover_says(&mut h, label, LINE_CUT_FIXED), "{label}");
    }
    // With a rectangle the line is passed by: the rectangle chooses them.
    let rect = a_shape(&s, "rectangle", json!({}));
    select(&s, &[line, rect]);
    settle(&mut h);
    assert!(!panel_disabled(&mut h, "Line mode"));
    assert!(!hover_says(&mut h, "Line mode", LINE_CUT_FIXED));
    // The line alone again: dimmed.
    select(&s, &[line]);
    settle(&mut h);
    assert!(panel_disabled(&mut h, "Line mode"));
    assert!(hover_says(&mut h, "Line mode", LINE_CUT_FIXED));
}

#[test]
fn break_apart_is_dimmed_for_a_shape() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let id = a_shape(&s, "star", json!({}));
    let (mut h, _) = rig(&dir, s.clone());
    settle(&mut h);
    let sn = snap(&mut h);
    assert_eq!(
        flatcraft::ui::inside::break_apart_why(&sn, &[id]).as_deref(),
        Some(CONVERT_FIRST)
    );
    let st = &app(&h).ui.prepare;
    assert!(Item::BreakApart.why(&sn, st, &[id]).is_some());
}

#[test]
fn convert_waits_for_a_shape_in_an_auto_copy_group() {
    use flatcraft_engine::auto_group::copies::LINKS_STAY;
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let star = a_shape(&s, "star", json!({}));
    run(
        &s,
        "group.auto_copy",
        json!({ "id": star, "frame": { "x": 0.0, "y": 0.0, "w": 150.0, "h": 80.0 }, "count": 2 }),
    );
    let (mut h, _) = rig(&dir, s.clone());
    settle(&mut h);
    let sn = snap(&mut h);
    let st = &app(&h).ui.prepare;
    assert_eq!(Item::ConvertToPaths.why(&sn, st, &[star]), Some(LINKS_STAY));
}

#[test]
fn convert_to_paths_works_on_a_shape() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let id = a_shape(&s, "star", json!({}));
    let (mut h, _) = rig(&dir, s.clone());
    settle(&mut h);
    let sn = snap(&mut h);
    let st = &app(&h).ui.prepare;
    let all: Vec<Item> = context_menu::items(&sn, st, &[id])
        .into_iter()
        .flatten()
        .collect();
    assert!(all.contains(&Item::ConvertToPaths));
    assert_eq!(Item::ConvertToPaths.why(&sn, st, &[id]), None);
    assert!(hover_says(&mut h, section::CONVERT, section::CONVERT_CARD));
    panel_node(&mut h, section::CONVERT).click();
    settle(&mut h);
    let info = run(&s, "document.state", json!({}));
    let o = info["objects"]
        .as_array()
        .unwrap()
        .iter()
        .find(|o| o["id"] == id)
        .unwrap()
        .clone();
    assert_eq!(o["kind"], "svg", "{o}");
    assert!(in_panel(&h, section::name(BasicKind::Star)).is_empty());
}

/// Edit shapes goes inside a shape, for the line styles of its lines;
/// its parts stay where its settings put them.
#[test]
fn edit_shapes_goes_inside_a_shape_for_its_line_styles() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let id = a_shape(&s, "heart", json!({}));
    let (mut h, _) = rig(&dir, s.clone());
    settle(&mut h);
    let sn = snap(&mut h);
    let st = &app(&h).ui.prepare;
    assert_eq!(Item::EditShapes.why(&sn, st, &[id]), None);
    assert_eq!(flatcraft::ui::inside::can_enter(&sn, &[id]), Ok(id));
    assert_eq!(
        flatcraft::ui::inside::fixed_why(&sn),
        None,
        "not inside yet"
    );
}

#[test]
fn the_objects_list_names_a_shape_by_its_kind() {
    use flatcraft::ui::icons::Icon;
    use flatcraft::ui::objects::kind_of;
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let star = a_shape(&s, "star", json!({}));
    let line = a_line(&s);
    let (mut h, _) = rig(&dir, s.clone());
    settle(&mut h);
    let sn = snap(&mut h);
    let kind = |id: u64| kind_of(sn.object(id).unwrap());
    assert_eq!(kind(star), (shape_tool::icon(BasicKind::Star), "Star"));
    assert_eq!(kind(line), (shape_tool::icon(BasicKind::Line), "Line"));
    // Converted to paths, it is a drawing like any other.
    run(&s, "object.text_to_paths", json!({ "ids": [star] }));
    settle(&mut h);
    let sn = snap(&mut h);
    assert_eq!(kind_of(sn.object(star).unwrap()), (Icon::SvgFile, "SVG"));
}

#[test]
fn convert_to_paths_is_dimmed_for_a_projection() {
    use flatcraft::ui::tools::{self, Act};
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let id = a_shape(&s, "star", json!({}));
    let step = run(&s, "steps.add", json!({}))["id"].as_u64().unwrap();
    let p = run(&s, "object.project", json!({ "ids": [id], "step": step }))["projections"][0]
        .as_u64()
        .unwrap();
    let (mut h, _) = rig(&dir, s.clone());
    settle(&mut h);
    let sn = snap(&mut h);
    let convert = tools::by_act(Act::ConvertToPaths);
    assert_eq!(
        convert.blocked_for(&sn, &[p]),
        Some(flatcraft_engine::projection::TO_PATHS)
    );
    assert_eq!(convert.blocked_for(&sn, &[id]), None);
}

#[test]
fn reload_says_a_shape_has_no_file() {
    use flatcraft::ui::inspector::object::item_why;
    use flatcraft::ui::tools::{self, Act};
    use flatcraft_engine::commands::basic_shape::SHAPES_HAVE_NO_FILE;
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let id = a_shape(&s, "heart", json!({}));
    let (mut h, _) = rig(&dir, s.clone());
    settle(&mut h);
    let sn = snap(&mut h);
    assert_eq!(
        tools::by_act(Act::Reload).blocked_for(&sn, &[id]),
        Some(SHAPES_HAVE_NO_FILE)
    );
    let st = &app(&h).ui.prepare;
    for item in [Item::Reload, Item::Reconnect, Item::TraceAgain] {
        assert_eq!(
            item_why(item, &sn, st, &[id]),
            Some(SHAPES_HAVE_NO_FILE),
            "{item:?}"
        );
    }
}
