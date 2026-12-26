//! Pantry labels.

use std::f64::consts::PI;

use super::*;

pub const DESIGNS: &[Design] = &[Design::new("pantry-labels", pantry_labels)];

/// A pantry label with scooped corners, `w` x `h` mm, its top left corner
/// at (x, y), moved `d` mm inwards.
fn label(x: f64, y: f64, w: f64, h: f64, d: f64) -> Vec<(f64, f64)> {
    let r = 7.0 + d;
    let (x0, y0, x1, y1) = (x + d, y + d, x + w - d, y + h - d);
    let (cx0, cy0, cx1, cy1) = (x, y, x + w, y + h);
    let q = PI / 2.0;
    [
        arc(cx1, cy0, r, 2.0 * q, q),
        arc(cx1, cy1, r, -q, -2.0 * q),
        arc(cx0, cy1, r, 0.0, -q),
        arc(cx0, cy0, r, q, 0.0),
    ]
    .concat()
    .into_iter()
    .map(|(px, py)| (px.clamp(x0, x1), py.clamp(y0, y1)))
    .collect()
}

/// 12 pantry labels: one, then 11 linked copies in 3 columns. Each has a
/// rim, a groove and a blank panel to write on.
fn pantry_labels(s: &Session) {
    let (x, y, w, h) = (15.0, 25.0, 84.0, 52.0);
    let body: String = [0.0, 2.5, 4.0]
        .into_iter()
        .map(|d| poly(&label(x, y, w, h, d)))
        .collect();
    let id = import(s, "Pantry label", &body);
    run(
        s,
        "object.copies",
        json!({ "id": id, "count": 11, "layout": { "grid": { "columns": 3 } }, "gap_x_mm": 9.0, "gap_y_mm": 14.0, "linked": true }),
    );
    run(
        s,
        "job.set_material",
        json!({ "id": "adhesive-vinyl-permanent" }),
    );
    s.lock()
        .unwrap()
        .doc_mut()
        .document
        .job
        .primary_mut()
        .strategy = flatcraft_core::document::CutStrategy::OutlinesLast;
}

#[test]
fn the_labels_cut_every_inner_line_before_the_outlines_on_vinyl() {
    let (_dir, s) = open("pantry-labels");
    let st = s.lock().unwrap();
    let job = &st.doc().document.job;
    assert_eq!(
        job.primary().strategy,
        flatcraft_core::document::CutStrategy::OutlinesLast
    );
    assert_eq!(job.primary().material_id, "adhesive-vinyl-permanent");
    // A rim, a groove and a panel: three lines per label.
    let plan = flatcraft_engine::job::build(&st).unwrap().plan;
    assert_eq!(plan.toolpaths.len(), 12 * 3);
    // The 12 outlines, the largest lines, are cut last.
    let area = |t: &flatcraft_path::Toolpath| {
        t.points
            .iter()
            .fold(
                kurbo::Rect::from_points(t.points[0], t.points[0]),
                |r, p| r.union_pt(*p),
            )
            .area()
    };
    let mut sizes: Vec<f64> = plan.toolpaths.iter().map(area).collect();
    sizes.sort_by(f64::total_cmp);
    let smallest_outline = sizes[sizes.len() - 12];
    for (i, t) in plan.toolpaths.iter().enumerate() {
        assert_eq!(area(t) >= smallest_outline, i >= 24, "toolpath {i}");
    }
}
