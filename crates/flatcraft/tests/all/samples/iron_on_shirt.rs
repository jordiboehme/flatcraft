//! Iron-on shirt motif.

use super::*;

pub const DESIGNS: &[Design] = &[Design::new("iron-on-shirt", iron_on_shirt)];

/// The name of the shirt motif.
const SHIRT_MOTIF: &str = "Shirt motif";

/// A striped 80s sunset over "BORN TO MAKE" on heat transfer vinyl, which
/// is cut from the back. The design reads right on the canvas; the job's
/// mirror is Whole layout, so the cut is flipped and nothing asks.
fn iron_on_shirt(s: &Session) {
    let (cx, horizon, r) = (150.0, 146.0, 84.0);
    let half = |y: f64| (r * r - (y - horizon).powi(2)).max(0.0).sqrt();
    // Bands of the sun, the gaps between them growing towards the horizon.
    let mut body = String::new();
    let mut top = horizon - r;
    for (gap_at, gap) in [(97.0, 2.5), (114.0, 3.5), (129.0, 4.5), (horizon, 0.0)] {
        let steps = ((gap_at - top) / 0.5).ceil() as usize;
        let ys: Vec<f64> = (0..=steps)
            .map(|i| top + (gap_at - top) * i as f64 / steps as f64)
            .collect();
        let mut pts: Vec<(f64, f64)> = ys.iter().map(|&y| (cx + half(y), y)).collect();
        pts.extend(ys.iter().rev().map(|&y| (cx - half(y), y)));
        pts.dedup_by(|a, b| (a.0 - b.0).hypot(a.1 - b.1) < 1e-6);
        if (pts[0].0 - pts[pts.len() - 1].0).abs() < 1e-6 {
            pts.pop();
        }
        body.push_str(&poly(&pts));
        top = gap_at + gap;
    }
    body.push_str(&words(cx, 172.0, 24.0, 0.0, 4.0, &["BORN TO"]));
    body.push_str(&words(cx, 212.0, 62.0, 0.0, 3.0, &["MAKE"]));
    import(s, SHIRT_MOTIF, &outlined(&body));
    run(
        s,
        "job.set_material",
        json!({ "id": "heat-transfer-vinyl" }),
    );
    run(s, "job.set_mirror", json!({ "mirror": "layout" }));
}

#[test]
fn the_shirt_motif_opens_unmirrored_and_is_cut_mirrored() {
    let (_dir, s) = open("iron-on-shirt");
    let st = s.lock().unwrap();
    let doc = &st.doc().document;
    assert_eq!(doc.job.primary().material_id, "heat-transfer-vinyl");
    assert_eq!(doc.objects.len(), 1);
    let motif = &doc.objects[0];
    assert!(!motif.transform.mirror, "reads right on the canvas");
    assert_eq!(motif.name, SHIRT_MOTIF);
    assert_eq!(
        doc.job.mirror,
        Some(flatcraft_core::document::Mirror::Layout),
        "the cut is flipped as a whole, with no question"
    );
}
