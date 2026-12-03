//! Helpers shared by the Prepare window tests (prepare.rs,
//! prepare_arrange.rs and prepare_selection.rs).

#![allow(
    dead_code,
    reason = "each test binary that includes this module uses only some of it"
)]

use std::path::Path;

use egui::accesskit::Role;
use egui::{Event, Modifiers, Pos2, Shape, Vec2};
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use flatcraft::ui::canvas::CanvasView;
use flatcraft_core::document::ObjectId;
use flatcraft_engine::session::Origin;
use flatcraft_mcp::SharedSession;
use serde_json::{Value, json};

use super::{AppHarness, RunPlan, app, app_mut, import_square, painted, wait_for_workers};

pub fn state(s: &SharedSession) -> Value {
    s.lock()
        .unwrap()
        .execute("document.state", json!({}), Origin::User)
        .unwrap()
}

pub fn bounds(s: &SharedSession, id: u64) -> Value {
    let st = state(s);
    st["objects"]
        .as_array()
        .unwrap()
        .iter()
        .find(|o| o["id"] == id)
        .unwrap()["bounds_mm"]
        .clone()
}

/// A view where 1 mm is 2 points and `mm` sits at the canvas centre.
pub fn known_view(h: &mut AppHarness, mm: kurbo::Point) -> CanvasView {
    let rect = app(h).ui.prepare.canvas_rect;
    let view = CanvasView {
        offset: rect.center().to_vec2() - Vec2::new(mm.x as f32, mm.y as f32) * 2.0,
        px_per_mm: 2.0,
    };
    let p = &mut app_mut(h).ui.prepare;
    p.view = view;
    p.fit_pending = false;
    h.run_plan();
    view
}

/// Presses at `from`, moves in steps to `to` and releases, one frame each.
pub fn drag(h: &mut AppHarness, from: Pos2, to: Pos2) {
    h.hover_at(from);
    h.run_plan();
    h.drag_at(from);
    h.run_plan();
    for t in [0.25, 0.5, 0.75, 1.0] {
        h.hover_at(from + (to - from) * t);
        h.run_plan();
    }
    h.drop_at(to);
    h.run_plan();
}

pub fn type_into(h: &mut AppHarness, label: &str, text: &str) {
    h.get_by_label(label).click();
    h.run_plan();
    h.key_press_modifiers(Modifiers::COMMAND, egui::Key::A);
    h.run_plan();
    h.get_by_label(label).type_text(text);
    h.run_plan();
    h.key_press(egui::Key::Enter);
    h.run_plan();
}

/// Focuses the window, which starts a source check, and waits until the
/// check is done.
pub fn focus_window(h: &mut AppHarness) {
    h.event(Event::WindowFocused(false));
    h.run_plan();
    h.event(Event::WindowFocused(true));
    wait_for_workers(h);
}

/// An SVG file with one `size` mm square at 10,10.
pub fn write_square(path: &Path, size: f64) {
    std::fs::write(
        path,
        format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="200mm" height="200mm" viewBox="0 0 200 200"><rect x="10" y="10" width="{size}" height="{size}"/></svg>"#
        ),
    )
    .unwrap();
}

pub fn import_file(s: &SharedSession, path: &Path) -> u64 {
    s.lock()
        .unwrap()
        .execute("object.import", json!({ "path": path }), Origin::User)
        .unwrap()["id"]
        .as_u64()
        .unwrap()
}

pub fn width(s: &SharedSession, id: u64) -> f64 {
    let b = bounds(s, id);
    b["x1"].as_f64().unwrap() - b["x0"].as_f64().unwrap()
}

pub fn object_centre(s: &SharedSession, id: u64) -> kurbo::Point {
    s.lock()
        .unwrap()
        .doc()
        .document
        .get(ObjectId(id))
        .unwrap()
        .transform
        .center_mm
}

pub fn object_paths(h: &AppHarness, screen: egui::Rect) -> Vec<egui::epaint::PathShape> {
    painted(h)
        .into_iter()
        .filter_map(|s| match s {
            Shape::Path(p) => Some(p),
            _ => None,
        })
        .filter(|p| {
            let r = egui::Rect::from_points(&p.points);
            (r.min - screen.min).length() < 2.0 && (r.max - screen.max).length() < 2.0
        })
        .collect()
}

pub fn screen_bounds(h: &AppHarness, s: &SharedSession, id: u64) -> egui::Rect {
    let b = bounds(s, id);
    let r = kurbo::Rect::new(
        b["x0"].as_f64().unwrap(),
        b["y0"].as_f64().unwrap(),
        b["x1"].as_f64().unwrap(),
        b["y1"].as_f64().unwrap(),
    );
    app(h).ui.prepare.view.rect_to_screen(r)
}

pub fn select(s: &SharedSession, ids: &[u64]) {
    s.lock()
        .unwrap()
        .execute("object.select", json!({ "ids": ids }), Origin::User)
        .unwrap();
}

/// Imports the square and moves it right by `dx` mm.
pub fn square_at(s: &SharedSession, dx: f64) -> u64 {
    let id = import_square(s);
    s.lock()
        .unwrap()
        .execute(
            "object.move",
            json!({ "ids": [id], "dx_mm": dx }),
            Origin::User,
        )
        .unwrap();
    id
}

pub fn disabled(h: &AppHarness, label: &str) -> bool {
    h.get_by_label(label).accesskit_node().is_disabled()
}

/// Opens the panel of `label` ("Rotate...") from the list of its group
/// (Transform, Edit or Arrange).
pub fn open_panel(h: &mut AppHarness, label: &str) {
    h.get_by_role_and_label(Role::Tab, "Layout").click();
    h.run_plan();
    let tool = flatcraft::ui::tools::TOOLS
        .iter()
        .find(|t| t.title == label)
        .unwrap_or_else(|| panic!("no action {label}"));
    h.get_by_role_and_label(Role::Button, tool.group.def().title)
        .click();
    h.run_plan();
    h.get_by_label(&tool.row_name()).click();
    h.run_plan();
}

pub fn values(h: &mut AppHarness) -> &mut flatcraft::ui::inspector::tool_card::CardState {
    &mut app_mut(h).ui.prepare.panel.as_mut().unwrap().card
}

/// The accessible name of the panels' Cancel button, with its key hint.
pub fn cancel_name() -> String {
    let hint = flatcraft::ui::help::hint(flatcraft::ui::help::PrepareKey::ClearSelection);
    format!("Cancel {hint}")
}

pub fn click_ok(h: &mut AppHarness) {
    h.get_by_role_and_label(Role::Button, "OK").click();
    h.run_plan();
    wait_for_workers(h);
}

/// The active document as the project file stores it, plus the
/// selection: what Cancel must leave exactly as it was.
pub fn document_bytes(s: &SharedSession) -> (String, Vec<u64>) {
    let g = s.lock().unwrap();
    let doc = flatcraft_core::project::to_value(&g.doc().document).unwrap();
    let sel = g.doc().selection.iter().map(|i| i.0).collect();
    (serde_json::to_string(&doc).unwrap(), sel)
}

/// `count` linked copies of `id`; the original first, then the copies.
pub fn linked_copies(s: &SharedSession, id: u64, count: u32) -> Vec<u64> {
    let r = s
        .lock()
        .unwrap()
        .execute(
            "object.copies",
            json!({ "id": id, "count": count, "linked": true }),
            Origin::User,
        )
        .unwrap();
    let mut out = vec![id];
    out.extend(
        r["ids"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_u64().unwrap()),
    );
    out
}

pub fn selection(s: &SharedSession) -> Vec<u64> {
    s.lock()
        .unwrap()
        .doc()
        .selection
        .iter()
        .map(|i| i.0)
        .collect()
}

pub fn press(h: &mut AppHarness, modifiers: Modifiers, key: egui::Key) {
    h.key_press_modifiers(modifiers, key);
    h.run_plan();
}

/// A donkey: a body with two holes (the eye at 5,5 with an island in it,
/// and the belly at 30,40), and an open line. Shapes 1 (the body with
/// both holes), 2 (the island) and 3 (the line), as the engine tests'
/// donkey.
pub const DONKEY: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="60mm" viewBox="0 0 100 60">
<path d="M0 0H80V50H0Z" fill="#000"/>
<path d="M5 5H25V25H5Z" fill="#000"/>
<path d="M10 10H20V20H10Z" fill="#000"/>
<path d="M30 40H50V46H30Z" fill="#000"/>
<path d="M60 10L75 10" fill="none" stroke="#000" stroke-width="0.5"/>
</svg>"##;

/// Imports [`DONKEY`] as "donkey" and returns its id.
pub fn import_donkey(s: &SharedSession) -> u64 {
    s.lock()
        .unwrap()
        .execute(
            "object.import_svg",
            json!({ "svg": DONKEY, "name": "donkey" }),
            Origin::User,
        )
        .unwrap()["id"]
        .as_u64()
        .unwrap()
}

/// Where the point `x`, `y` of an object's own drawing (for the donkey,
/// its SVG units) lies on the mat.
pub fn on_mat(s: &SharedSession, id: u64, x: f64, y: f64) -> kurbo::Point {
    let g = s.lock().unwrap();
    let o = g.doc().document.get(ObjectId(id)).unwrap();
    o.transform.affine(o.local_bounds) * kurbo::Point::new(x, y)
}

/// Pixels per mm of [`picture_png`] (a PNG without a dpi is traced at
/// 300 dpi).
pub const PICTURE_PX_PER_MM: f64 = 300.0 / 25.4;

/// The donkey drawn as a 500 x 320 px picture, as the engine tests draw it
/// (x, y, w, h in px, black or white): a body with a window hole, an
/// island in the window and a belly hole, and a speck of 25 x 25 px (about
/// 4.5 mm²) beside it, which a despeckle of 8 mm² removes.
pub const PICTURE: [(u32, u32, u32, u32, bool); 5] = [
    (25, 25, 400, 250, true),
    (50, 50, 100, 100, false),
    (75, 75, 50, 50, true),
    (175, 225, 100, 30, false),
    (450, 50, 25, 25, true),
];

/// Writes [`PICTURE`] as a PNG to `path`.
pub fn picture_png(path: &Path) {
    let mut px = tiny_skia::Pixmap::new(500, 320).unwrap();
    px.fill(tiny_skia::Color::WHITE);
    let mut paint = tiny_skia::Paint::default();
    for (x, y, w, h, black) in PICTURE {
        paint.set_color(if black {
            tiny_skia::Color::BLACK
        } else {
            tiny_skia::Color::WHITE
        });
        let r = tiny_skia::Rect::from_xywh(x as f32, y as f32, w as f32, h as f32).unwrap();
        px.fill_rect(r, &paint, tiny_skia::Transform::identity(), None);
    }
    px.save_png(path).unwrap();
}
