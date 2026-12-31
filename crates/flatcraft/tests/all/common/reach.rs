//! What the blade cannot reach, in the pictures of the window: the values of
//! a mat and of the plotter, and how the hatch is found. Every number is made
//! up.

use flatcraft_device::{MatField, OwnValue, PlotterZero, ValueFrom};
use flatcraft_engine::machines::MachineId;
use flatcraft_engine::prefs::PanelUser;
use flatcraft_mcp::SharedSession;
use kurbo::Rect;
use serde_json::json;

use super::held::{Hold, HoldAll, add_machine, run};
use super::{AppHarness, harness_sized, painted};

pub const MAT_AT: [f64; 2] = [12.0, 14.5];

fn typed(at: [f64; 2]) -> OwnValue {
    OwnValue {
        at: Some(at),
        from: ValueFrom::Typed,
        on: String::new(),
    }
}

/// The machine "Workbench Cameo", a Cameo 2 whose jobs only wait, picked for
/// the document with cardstock. A test machine has no zero, so it has no such
/// values.
pub fn cameo(s: &SharedSession) -> MachineId {
    machine(s, "silhouette-cameo-2", "Workbench Cameo")
}

/// [`cameo`] of the preset `preset`, named `name`.
pub fn machine(s: &SharedSession, preset: &str, name: &str) -> MachineId {
    let hold = Box::new(HoldAll(Hold::default()));
    s.lock().unwrap().use_transports(hold);
    let id = add_machine(s, preset, name, None);
    run(s, "job.set_plotter", json!({ "id": preset }));
    run(s, "job.set_material", json!({ "id": "cardstock-light" }));
    id
}

/// A person types where the zero of the plotter of `m` lands.
pub fn plotter_at(s: &SharedSession, m: &MachineId, at: [f64; 2]) {
    let own = Some(typed(at));
    let zero = PlotterZero { own, check: None };
    s.lock().unwrap().set_plotter_zero(m, zero).unwrap();
}

/// A person types a value of the plain mat 12x12.
pub fn mat_at(s: &SharedSession, field: MatField, at: [f64; 2]) {
    let mut g = s.lock().unwrap();
    let id = g.doc().document.job.plotter_id.clone();
    let p = g.profiles.plotter(&id).unwrap();
    let mat = p.media.iter().find(|m| m.id == "mat-12x12").unwrap();
    g.profiles
        .set_mat_value(mat, field, Some(typed(at)))
        .unwrap();
}

/// The roll of the preset, `width_mm` wide.
pub fn on_a_roll(s: &SharedSession, width_mm: f64, at_origin: bool) {
    let id = {
        let g = s.lock().unwrap();
        let p = g.plan_plotter().unwrap();
        p.media.iter().find(|m| m.is_roll()).unwrap().id.clone()
    };
    run(s, "job.set_media", json!({ "id": id }));
    run(s, "job.set_roll_width", json!({ "width_mm": width_mm }));
    run(s, "job.set_start_at_origin", json!({ "on": at_origin }));
}

/// A rectangle with its top left corner at `x`, `y`, and nothing selected.
pub fn rect_at(s: &SharedSession, x: f64, y: f64, w: f64, h: f64) {
    run(
        s,
        "object.add_basic_shape",
        json!({ "kind": "rectangle", "settings": { "width_mm": w, "height_mm": h },
                "center_mm": [x + w / 2.0, y + h / 2.0] }),
    );
    run(s, "object.select", json!({ "ids": [] }));
}

pub fn window(dir: &tempfile::TempDir, s: &SharedSession) -> AppHarness {
    s.lock().unwrap().prefs.panel_settings = PanelUser::Open;
    harness_sized(dir, s.clone(), [1400.0, 900.0], 8, |a| a)
}

/// The lines of the hatch of what cannot be reached. They fall to the right;
/// those of the waste rise.
pub fn hatched(h: &AppHarness) -> Vec<[egui::Pos2; 2]> {
    let falls = |[a, b]: &[egui::Pos2; 2]| {
        let d = *b - *a;
        d.x.abs() > 0.1 && (d.x - d.y).abs() < 0.01
    };
    painted(h)
        .into_iter()
        .filter_map(|s| match s {
            egui::Shape::LineSegment { points, .. } => Some(points),
            _ => None,
        })
        .filter(falls)
        .collect()
}

/// The hatch on the canvas `canvas`, without its rulers, in mm of `view`.
pub fn hatched_mm(
    h: &AppHarness,
    canvas: egui::Rect,
    view: &flatcraft::ui::canvas::CanvasView,
) -> Vec<Rect> {
    let inner = egui::Rect::from_min_max(
        canvas.min + egui::Vec2::splat(flatcraft::ui::canvas::RULER),
        canvas.max,
    );
    hatched(h)
        .into_iter()
        .filter(|l| l.iter().all(|p| inner.contains(*p)))
        .map(|[a, b]| Rect::from_points(view.screen_to_mm(a), view.screen_to_mm(b)))
        .collect()
}
