//! What FlatCraft promises for the designs on Home, each on a small design of
//! its own. So an example can go or change and no promise loses its test.
//! Every design here is saved and opened again first, as a sample is.

use flatcraft_core::document::{CutStrategy, KeepMode, Mirror};
use kurbo::{Point, Rect};

use super::*;

/// What `design` makes, saved as a project file and opened again.
fn opened(design: impl Fn(&Session)) -> (tempfile::TempDir, Session) {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    design(&s);
    let doc = s.lock().unwrap().doc().document.clone();
    let bytes = flatcraft_core::project::to_archive(&doc, None)
        .unwrap()
        .to_bytes()
        .unwrap();
    open_file(&bytes, "Rule")
}

/// The boxes of the lines in the order they are cut.
fn cut_boxes(s: &Session) -> Vec<Rect> {
    let job = flatcraft_engine::job::build(&s.lock().unwrap()).unwrap();
    job.plan
        .toolpaths
        .iter()
        .map(|t| {
            let first = Rect::from_points(t.points[0], t.points[0]);
            t.points.iter().fold(first, |r, p| r.union_pt(*p))
        })
        .collect()
}

fn square(x: f64, y: f64, side: f64) -> String {
    poly(&[(x, y), (x + side, y), (x + side, y + side), (x, y + side)])
}

/// A tag of 40 x 40 mm with a hole in it.
fn tag(s: &Session) -> u64 {
    let body = format!("{}{}", square(130.0, 30.0, 40.0), circle(150.0, 40.0, 3.5));
    import(s, "Tag", &body)
}

fn six_tags_in_a_circle(s: &Session) {
    let id = tag(s);
    run(
        s,
        "object.circular_copies",
        json!({ "ids": [id], "count": 6, "center_mm": [150.0, 150.0], "linked": true }),
    );
}

fn six_tags_in_a_grid(s: &Session) {
    let id = tag(s);
    run(
        s,
        "object.move",
        json!({ "ids": [id], "x_mm": 20, "y_mm": 20 }),
    );
    run(
        s,
        "object.copies",
        json!({ "id": id, "count": 5, "layout": { "grid": { "columns": 3 } }, "gap_x_mm": 9.0, "gap_y_mm": 14.0, "linked": true }),
    );
}

#[test]
fn a_hole_is_cut_before_its_outline() {
    let (_dir, s) = opened(six_tags_in_a_circle);
    let boxes = cut_boxes(&s);
    assert_eq!(boxes.len(), 12);
    let (holes, tags): (Vec<usize>, Vec<usize>) =
        (0..boxes.len()).partition(|&i| boxes[i].width() < 10.0);
    assert_eq!(holes.len(), 6, "one hole per tag");
    for h in holes {
        let tag = tags
            .iter()
            .find(|&&t| boxes[t].contains(boxes[h].center()))
            .unwrap_or_else(|| panic!("hole {h} is in no tag"));
        assert!(h < *tag, "hole {h} is cut after its tag {tag}");
    }
}

#[test]
fn inner_shapes_are_cut_before_the_shape_around_them() {
    let (_dir, s) = opened(|s| {
        let mut body = square(50.0, 50.0, 200.0);
        for i in 0..5 {
            for k in 0..5 {
                let (x, y) = (70.0 + 40.0 * f64::from(i), 70.0 + 40.0 * f64::from(k));
                body.push_str(&circle(x, y, 8.0));
            }
        }
        import(s, "Lace", &body);
    });
    let boxes = cut_boxes(&s);
    assert_eq!(boxes.len(), 26);
    let largest = (0..26).max_by(|&a, &b| boxes[a].area().total_cmp(&boxes[b].area()));
    assert_eq!(largest, Some(25), "the outline is cut last");
}

#[test]
fn outlines_last_cuts_every_inner_line_of_the_sheet_first() {
    let (_dir, s) = opened(|s| {
        six_tags_in_a_grid(s);
        run(
            s,
            "job.set_strategy",
            json!({ "strategy": "outlines_last" }),
        );
    });
    let strategy = s.lock().unwrap().doc().document.job.primary().strategy;
    assert_eq!(strategy, CutStrategy::OutlinesLast);
    let boxes = cut_boxes(&s);
    assert_eq!(boxes.len(), 12);
    for (i, b) in boxes.iter().enumerate() {
        assert_eq!(b.width() > 10.0, i >= 6, "line {i}");
    }
}

#[test]
fn copies_stay_linked_in_a_grid_and_in_a_circle() {
    for design in [six_tags_in_a_grid, six_tags_in_a_circle] {
        let (_dir, s) = opened(design);
        let st = s.lock().unwrap();
        let objects = &st.doc().document.objects;
        assert_eq!(objects.len(), 6);
        let group = objects[0].link_group;
        assert!(group.is_some());
        assert!(objects.iter().all(|o| o.link_group == group));
    }
}

#[test]
fn a_stencil_keeps_the_sheet_and_its_shapes_fall_out() {
    let (_dir, s) = opened(|s| {
        let body = format!(
            "{}{}",
            square(60.0, 120.0, 50.0),
            square(180.0, 120.0, 50.0)
        );
        let id = import(s, "Holes", &body);
        run(
            s,
            "object.set_keep",
            json!({ "ids": [id], "keep": "stencil" }),
        );
    });
    let st = s.lock().unwrap();
    assert_eq!(st.doc().document.objects[0].keep, KeepMode::Stencil);
    let kept = flatcraft_engine::job::build(&st).unwrap().plan.kept;
    for x in [85.0, 205.0] {
        assert!(!kept.is_kept(Point::new(x, 145.0)), "{x}: falls out");
    }
    for (x, y) in [
        (40.0, 145.0),
        (145.0, 145.0),
        (150.0, 100.0),
        (280.0, 145.0),
    ] {
        assert!(kept.is_kept(Point::new(x, y)), "{x}, {y}: the sheet stays");
    }
}

#[test]
fn a_mirrored_layout_reads_right_and_is_cut_flipped() {
    let (_dir, s) = opened(|s| {
        // An L: its foot points to the right.
        let l = [
            (100.0, 100.0),
            (120.0, 100.0),
            (120.0, 160.0),
            (160.0, 160.0),
            (160.0, 180.0),
            (100.0, 180.0),
        ];
        import(s, "L", &poly(&l));
        run(
            s,
            "job.set_material",
            json!({ "id": "heat-transfer-vinyl" }),
        );
        run(s, "job.set_mirror", json!({ "mirror": "layout" }));
    });
    let st = s.lock().unwrap();
    let doc = &st.doc().document;
    assert!(
        !doc.objects[0].transform.mirror,
        "reads right on the canvas"
    );
    assert_eq!(doc.job.mirror, Some(Mirror::Layout));
    // The upright is on the left of the drawing and on the right of the cut.
    let input = flatcraft_engine::job::JobInput::of_step(&st, doc.job.primary().id).unwrap();
    let plan = flatcraft_engine::job::build_input(&input).unwrap().plan;
    let top: Vec<f64> = plan.toolpaths[0]
        .lap()
        .iter()
        .filter(|p| p.y < 130.0)
        .map(|p| p.x)
        .collect();
    let all: Vec<f64> = plan.toolpaths[0].lap().iter().map(|p| p.x).collect();
    let middle = |xs: &[f64]| {
        let lo = xs.iter().copied().fold(f64::MAX, f64::min);
        (lo + xs.iter().copied().fold(f64::MIN, f64::max)) / 2.0
    };
    assert!(middle(&top) > middle(&all), "the cut is flipped");
}

/// A panel with a slot and an O in it, and a ring whose middle falls out.
fn panel_with_letters(s: &Session, ring: bool) {
    let panel = [(40.0, 40.0), (200.0, 40.0), (200.0, 120.0), (40.0, 120.0)];
    import(s, "Panel", &poly(&panel));
    let slot = [(50.0, 50.0), (190.0, 50.0), (190.0, 53.0), (50.0, 53.0)];
    import(s, "Slot", &poly(&slot));
    if ring {
        let body = format!("{}{}", circle(70.0, 90.0, 15.0), circle(70.0, 90.0, 8.0));
        import(s, "Ring", &body);
    }
    run(
        s,
        "object.text",
        json!({
            "text": "O",
            "font": { "family": "IBM Plex Sans", "style": "SemiBold" },
            "size_mm": 30.0,
            "align": "centre",
            "draw": "outline",
            "at": { "x": 140.0, "y": 100.0 },
        }),
    );
}

/// What stays in one piece: the panel. Only closed middles are pieces of
/// their own, like that of an O, which transfer tape carries along, and the
/// check sees any other piece that would come loose.
#[test]
fn a_panel_stays_one_piece_apart_from_closed_middles() {
    for ring in [false, true] {
        let (_dir, s) = opened(|s| panel_with_letters(s, ring));
        let found = pieces(&BladeLines::of(&s), "Panel");
        assert_eq!(found.len(), if ring { 3 } else { 2 }, "{found:?}");
    }
}

/// Words changed in one of two linked groups change in the other too, and
/// each stays where its group is.
#[test]
fn a_text_in_linked_copies_of_a_group_follows() {
    let (_dir, s) = opened(|s| {
        let rim = [(20.0, 20.0), (140.0, 20.0), (140.0, 60.0), (20.0, 60.0)];
        let rim = import(s, "Rim", &poly(&rim));
        let text = run(
            s,
            "object.text",
            json!({
                "text": "BERG",
                "font": { "family": "IBM Plex Sans", "style": "SemiBold" },
                "size_mm": 16.0,
                "align": "centre",
                "draw": "outline",
                "at": { "x": 80.0, "y": 48.0 },
            }),
        )["id"]
            .as_u64()
            .unwrap();
        let group = run(s, "object.group", json!({ "ids": [rim, text] }))["group_id"]
            .as_u64()
            .unwrap();
        run(
            s,
            "object.copies",
            json!({ "id": group, "count": 1, "gap_x_mm": 10.0, "linked": true }),
        );
    });
    let texts = || -> Vec<(u64, String, f64)> {
        let st = s.lock().unwrap();
        let objects = &st.doc().document.objects;
        objects
            .iter()
            .filter_map(|o| {
                let t = o.text.as_ref()?;
                Some((o.id.0, t.string.clone(), o.transform.center_mm.x))
            })
            .collect()
    };
    let before = texts();
    assert_eq!(before.len(), 2);
    run(
        &s,
        "object.set_text",
        json!({ "id": before[0].0, "text": "TAL" }),
    );
    let after = texts();
    for (b, a) in before.iter().zip(&after) {
        assert_eq!(a.1, "TAL");
        assert!((a.2 - b.2).abs() < 0.5, "{} moved to {}", b.2, a.2);
    }
}

/// A pixel picture is cut around its pixels that touch, not one square each,
/// so no two cut lines lie on each other and no corner is passed twice.
#[test]
fn pixels_that_touch_are_cut_as_one_outline() {
    let (_dir, s) = opened(|s| {
        let rows = ["###.", "#.#.", "###.", "...#"];
        // The last pixel meets the others only at a corner: left out.
        import(s, "Pixels", &pixel_outline(&rows[..3], (50.0, 50.0), 10.0));
    });
    let blade = BladeLines::of(&s);
    // The border and the hole.
    assert_eq!(blade.lines.len(), 2);
    assert!(shared_corners(&blade).is_empty());
    // Two squares drawn alone, corner to corner, are found.
    let (_dir, s) = opened(|s| {
        import(
            s,
            "Corner",
            &format!("{}{}", square(50.0, 50.0, 10.0), square(60.0, 60.0, 10.0)),
        );
    });
    assert_eq!(shared_corners(&BladeLines::of(&s)), [(60.0, 60.0)]);
}
