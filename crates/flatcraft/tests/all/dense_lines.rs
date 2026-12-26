//! A design with rough edges of many points far smaller than a pixel, in
//! Layout and Prepare: what the window draws of it stays on the design,
//! at every zoom and on both kinds of screen.

use crate::common;

use common::prepare::{import_file, object_centre, screen_bounds, select};
use common::{
    AppHarness, RunPlan, app, app_mut, harness, painted, session, to_layout, wait_for_workers,
};
use egui::{Rect, Shape, Vec2};
use flatcraft::ui::Workspace;
use flatcraft::ui::canvas::CanvasView;

/// A made-up brush stroke, 120 x 30 mm: an oval whose edge is torn into
/// 900 bristles, most far narrower than the knife can cut, each a thin
/// notch that goes in and comes back beside itself.
fn brush() -> String {
    let mut seed = 0x9e37_79b9_u32;
    let mut random = || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        f64::from(seed % 10_000) / 10_000.0
    };
    let mut d = String::new();
    let n = 900;
    for i in 0..n {
        let at = |t: f64, r: f64| {
            let a = t / f64::from(n) * std::f64::consts::TAU;
            (100.0 + 60.0 * r * a.cos(), 100.0 + 15.0 * r * a.sin())
        };
        let i = f64::from(i);
        let deep = 1.0 - 0.3 * random();
        let thin = 0.02 + 0.4 * random();
        for (t, r) in [(i, 1.0), (i + 0.5, deep), (i + 0.5 + thin, 1.0)] {
            let (x, y) = at(t, r);
            let c = if d.is_empty() { 'M' } else { 'L' };
            d.push_str(&format!("{c}{x:.4} {y:.4}"));
        }
    }
    format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="200mm" height="200mm" viewBox="0 0 200 200"><path d="{d}Z"/></svg>"#
    )
}

/// The lines on screen inside `on`, as egui turns them into triangles: how
/// many points they have. Fails when one leaves its own points by more
/// than its width and a pixel, or a corner is not a number.
fn points_drawn(h: &AppHarness, on: Rect, what: &str) -> usize {
    let scale = h.ctx.pixels_per_point();
    let mut points = 0;
    for shape in painted(h) {
        let Shape::Path(p) = &shape else { continue };
        let own = Rect::from_points(&p.points);
        if p.points.len() < 3 || !on.expand(1.0).contains_rect(own) {
            continue;
        }
        points += p.points.len();
        let reach = own.expand(p.stroke.width + 1.5 / scale);
        let mut mesh = egui::Mesh::default();
        let mut t = egui::epaint::Tessellator::new(scale, Default::default(), [1, 1], Vec::new());
        t.tessellate_shape(shape.clone(), &mut mesh);
        for v in &mesh.vertices {
            assert!(
                reach.contains(v.pos),
                "{what}: a line of {} points in {own:?} is drawn at {:?}",
                p.points.len(),
                v.pos
            );
        }
    }
    points
}

#[test]
fn a_rough_edge_draws_nothing_outside_the_design() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("brush.svg");
    std::fs::write(&file, brush()).unwrap();
    let s = session(&dir);
    let id = import_file(&s, &file);
    let mut h = harness(&dir, s.clone(), false);
    let centre = object_centre(&s, id);
    select(&s, &[]);
    for scale in [1.0, 2.0] {
        h.set_pixels_per_point(scale);
        for workspace in [Workspace::Layout, Workspace::Prepare] {
            if workspace == Workspace::Layout {
                to_layout(&mut h);
            } else {
                app_mut(&mut h).ui.workspace = workspace;
                h.run_plan();
            }
            wait_for_workers(&mut h);
            for px_per_mm in [0.35, 2.0, 20.0] {
                let middle = app(&h).ui.prepare.canvas_rect.center().to_vec2();
                let view = CanvasView {
                    offset: middle - Vec2::new(centre.x as f32, centre.y as f32) * px_per_mm,
                    px_per_mm,
                };
                let ui = &mut app_mut(&mut h).ui;
                ui.prepare.view = view;
                ui.prepare.fit_pending = false;
                ui.cut.view = view;
                h.run_plan();
                wait_for_workers(&mut h);
                let what = format!("{workspace:?} at {px_per_mm} pt per mm, scale {scale}");
                let on = screen_bounds(&h, &s, id);
                let points = points_drawn(&h, on, &what);
                assert!(points > 1000, "{what}: only {points} points drawn");
            }
        }
    }
}
