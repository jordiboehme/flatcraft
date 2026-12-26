//! Stencil.

use super::*;

pub const DESIGNS: &[Design] = &[Design::new("stencil", stencil)];

/// Block letters without closed counters, so each falls out as one piece.
fn letter(c: char, x: f64, y: f64) -> String {
    let p = |pts: &[(f64, f64)]| poly(&pts.iter().map(|(a, b)| (x + a, y + b)).collect::<Vec<_>>());
    match c {
        'C' => p(&[
            (0.0, 0.0),
            (50.0, 0.0),
            (50.0, 14.0),
            (14.0, 14.0),
            (14.0, 50.0),
            (50.0, 50.0),
            (50.0, 64.0),
            (0.0, 64.0),
        ]),
        'U' => p(&[
            (0.0, 0.0),
            (14.0, 0.0),
            (14.0, 50.0),
            (36.0, 50.0),
            (36.0, 0.0),
            (50.0, 0.0),
            (50.0, 64.0),
            (0.0, 64.0),
        ]),
        'T' => p(&[
            (0.0, 0.0),
            (50.0, 0.0),
            (50.0, 14.0),
            (32.0, 14.0),
            (32.0, 64.0),
            (18.0, 64.0),
            (18.0, 14.0),
            (0.0, 14.0),
        ]),
        _ => unreachable!("only C, U and T"),
    }
}

/// "CUT" cut out of the sheet on the mat, keep mode Stencil: the sheet is
/// the stencil and the letters fall out. No frame: with Stencil the whole
/// sheet is kept, and a frame ring would turn the stencil itself into a
/// shape that falls out.
fn stencil(s: &Session) {
    let mut body = String::new();
    for (i, c) in ['C', 'U', 'T'].into_iter().enumerate() {
        body.push_str(&letter(c, 55.0 + i as f64 * 70.0, 120.0));
    }
    let id = import(s, "Stencil", &body);
    run(
        s,
        "object.set_keep",
        json!({ "ids": [id], "keep": "stencil" }),
    );
}

#[test]
fn the_stencil_keeps_the_sheet_and_its_letters_fall_out() {
    let (_dir, s) = open("stencil");
    let st = s.lock().unwrap();
    let doc = &st.doc().document;
    assert_eq!(doc.objects.len(), 1);
    assert_eq!(
        doc.objects[0].keep,
        flatcraft_core::document::KeepMode::Stencil
    );
    let job = flatcraft_engine::job::build(&st).unwrap();
    let kept = &job.plan.kept;
    // Inside a letter is waste: a point on the middle line of each letter
    // that the letter covers. Between and around the letters is the sheet.
    let rings: Vec<Vec<kurbo::Point>> = job
        .plan
        .toolpaths
        .iter()
        .filter(|t| t.closed && t.kind == flatcraft_path::ToolpathKind::Cut)
        .map(|t| t.lap().to_vec())
        .collect();
    let inside: Vec<kurbo::Point> = (0..3)
        .filter_map(|i| {
            let x0 = 55.0 + i as f64 * 70.0;
            (0..60 * 80)
                .map(|k| kurbo::Point::new(x0 + (k % 60) as f64, 120.0 + (k / 60) as f64))
                .find(|&p| inside(&rings, p))
        })
        .collect();
    assert_eq!(inside.len(), 3, "a point in each letter");
    for p in inside {
        assert!(!kept.is_kept(p), "{p:?} is in a letter: waste");
    }
    for p in [
        (40.0, 150.0),
        (150.0, 110.0),
        (150.0, 200.0),
        (280.0, 150.0),
    ] {
        let p = kurbo::Point::new(p.0, p.1);
        assert!(kept.is_kept(p), "{p:?} is the sheet: kept");
    }
}
