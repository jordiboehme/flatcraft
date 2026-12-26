//! What the checks of [`super::checks`] find and what they let pass, on small
//! made-up sheets.

use super::*;

const VINYL: &str = "adhesive-vinyl-permanent";
const PAPER: &str = "copy-paper";

/// A session on `material` with what `design` makes.
fn sheet(material: &str, design: impl Fn(&Session)) -> (tempfile::TempDir, Session) {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    run(&s, "job.set_material", json!({ "id": material }));
    design(&s);
    (dir, s)
}

/// The narrowest place of a sheet in mm, `None` when nothing is too narrow.
fn narrowest(material: &str, design: impl Fn(&Session)) -> Option<f64> {
    let (_dir, s) = sheet(material, design);
    narrow_places(&BladeLines::of(&s))
        .values()
        .map(|n| n.0)
        .min_by(f64::total_cmp)
}

/// How many parts of a sheet are too small to weed.
fn small(material: &str, design: impl Fn(&Session)) -> usize {
    let (_dir, s) = sheet(material, design);
    small_parts(&BladeLines::of(&s)).len()
}

fn rect(x: f64, y: f64, w: f64, h: f64) -> String {
    format!(r#"<rect x="{x}" y="{y}" width="{w}" height="{h}"/>"#)
}

/// Two squares of 10 mm with a gap of `gap` mm between them.
fn squares(gap: f64) -> String {
    rect(40.0, 20.0, 10.0, 10.0) + &rect(50.0 + gap, 20.0, 10.0, 10.0)
}

fn near(found: Option<f64>, want: f64) {
    let gap = found.unwrap_or_else(|| panic!("nothing found, {want} mm is there"));
    assert!((gap - want).abs() < 0.05, "{gap} is not {want}");
}

fn text(s: &Session, words: &str, size: f64) -> u64 {
    let font = json!({ "family": "IBM Plex Sans", "style": "SemiBold" });
    run(
        s,
        "object.text",
        json!({ "text": words, "font": font, "size_mm": size, "at": { "x": 50, "y": 100 } }),
    )["id"]
        .as_u64()
        .unwrap()
}

#[test]
fn the_narrowest_place_depends_on_the_material() {
    let gap = |material| {
        narrowest(material, |s| {
            import(s, "Squares", &squares(0.6));
        })
    };
    assert_eq!(gap(PAPER), None);
    near(gap(VINYL), 0.6);
    near(gap("cardstock-light"), 0.6);
    for (id, mm) in [
        (PAPER, 0.5),
        ("kraft-paper", 0.5),
        ("cardstock-light", 0.8),
        ("cardstock-heavy", 0.8),
        (VINYL, 1.0),
        ("orafol-oracal-651-eu", 1.0),
        ("heat-transfer-vinyl", 1.0),
        // It is weeded from a backing like vinyl.
        ("sticker-paper", 1.0),
        ("nobody-knows-it", 1.0),
    ] {
        assert_eq!(limit_mm(id), mm, "{id}");
    }
}

#[test]
fn lines_of_a_pen_have_no_narrowest_place() {
    let lines = |s: &Session| {
        let body =
            r#"<path d="M20,20H80M20,20.3H80" fill="none" stroke="black" stroke-width="0.1"/>"#;
        import(s, "Lines", body);
    };
    near(narrowest(VINYL, lines), 0.3);
    let pen = |s: &Session| {
        lines(s);
        run(s, "steps.set", json!({ "id": 1, "tool": "pen" }));
    };
    assert_eq!(narrowest(VINYL, pen), None);
}

#[test]
fn a_narrow_place_is_found_however_it_was_made() {
    // Turned.
    let turned = |s: &Session| {
        let id = import(s, "Squares", &squares(0.6));
        run(s, "object.rotate", json!({ "ids": [id], "degrees": 37 }));
    };
    near(narrowest(VINYL, turned), 0.6);
    // Drawn with enough room, then made smaller.
    let scaled = |s: &Session| {
        let id = import(s, "Squares", &squares(1.2));
        run(s, "object.scale", json!({ "ids": [id], "factor": 0.5 }));
    };
    near(narrowest(VINYL, scaled), 0.6);
    // Linked copies too close to each other.
    let copies = |s: &Session| {
        let id = import(s, "Square", &rect(40.0, 20.0, 10.0, 10.0));
        run(
            s,
            "object.copies",
            json!({ "id": id, "count": 2, "layout": { "grid": { "columns": 3 } }, "gap_x_mm": 0.6, "gap_y_mm": 5.0, "linked": true }),
        );
    };
    near(narrowest(VINYL, copies), 0.6);
    // A group moved next to another object.
    let grouped = |s: &Session| {
        let a = import(s, "A", &rect(40.0, 20.0, 10.0, 10.0));
        let b = import(s, "B", &rect(40.0, 40.0, 10.0, 10.0));
        import(s, "C", &rect(80.0, 20.0, 10.0, 30.0));
        let group = run(s, "object.group", json!({ "ids": [a, b] }))["group_id"].clone();
        run(s, "object.move", json!({ "ids": [group], "x_mm": 69.4 }));
    };
    near(narrowest(VINYL, grouped), 0.6);
    // The outlines of two shapes that have room themselves.
    let outlines = |s: &Session| {
        for x in [40.0, 56.6] {
            let id = import(s, "Square", &rect(x, 20.0, 10.0, 10.0));
            run(
                s,
                "object.offset",
                json!({ "ids": [id], "distance_mm": 3, "cut_original": true }),
            );
        }
    };
    near(narrowest(VINYL, outlines), 0.6);
    // A bridge that is too thin to hold.
    let bridges = |width: f64| {
        move |s: &Session| {
            let ring = circle(100.0, 100.0, 30.0) + &circle(100.0, 100.0, 15.0);
            let ring = ring.replace("/><circle", r#"/><circle fill="white""#);
            let id = import(s, "Ring", &ring);
            run(
                s,
                "object.set_keep",
                json!({ "ids": [id], "keep": "stencil" }),
            );
            run(
                s,
                "object.auto_bridges",
                json!({ "ids": [id], "width_mm": width }),
            );
        }
    };
    near(narrowest(VINYL, bridges(0.6)), 0.6);
    assert_eq!(narrowest(VINYL, bridges(3.0)), None);
    // Letters of a text too small for vinyl.
    let small_text = |s: &Session| {
        text(s, "HAM", 4.0);
    };
    assert!(narrowest(VINYL, small_text).is_some());
}

#[test]
fn a_line_that_is_not_cut_makes_nothing_narrow() {
    let two = |s: &Session| {
        import(s, "A", &rect(40.0, 20.0, 10.0, 10.0));
        import(s, "B", &rect(50.6, 20.0, 10.0, 10.0))
    };
    let both = |s: &Session| {
        two(s);
    };
    near(narrowest(VINYL, both), 0.6);
    let skipped = |s: &Session| {
        let b = two(s);
        run(s, "object.set_cut", json!({ "ids": [b], "cut": false }));
    };
    assert_eq!(narrowest(VINYL, skipped), None);
}

#[test]
fn steps_share_a_sheet_until_the_mat_comes_out() {
    let steps = |s: &Session, loaded: bool| {
        import(s, "A", &rect(40.0, 20.0, 10.0, 10.0));
        let b = import(s, "B", &rect(50.6, 20.0, 10.0, 10.0));
        run(s, "steps.add", json!({ "ids": [b], "name": "Two" }));
        for (id, colour) in [(1, "#ff0000"), (2, "#0000ff")] {
            run(
                s,
                "steps.set",
                json!({ "id": id, "material_colour": colour, "mat_stays_loaded": loaded }),
            );
        }
    };
    near(narrowest(VINYL, |s| steps(s, true)), 0.6);
    assert_eq!(narrowest(VINYL, |s| steps(s, false)), None);
}

#[test]
fn a_fold_line_may_meet_a_cut_but_not_run_beside_it() {
    let folded = |fold: &'static str| {
        move |s: &Session| {
            import(s, "Leaf", &rect(40.0, 20.0, 40.0, 40.0));
            let line =
                format!(r#"<path d="{fold}" fill="none" stroke="black" stroke-width="0.1"/>"#);
            let id = import(s, "Fold", &line);
            run(
                s,
                "object.set_line_style",
                json!({ "ids": [id], "style": "fold" }),
            );
        }
    };
    for fine in ["M60,20V60", "M40,20L80,60", "M40,20L80,36", "M30,40H90"] {
        assert_eq!(narrowest(PAPER, folded(fine)), None, "{fine}");
    }
    near(narrowest(PAPER, folded("M45,20.3H75")), 0.3);
}

#[test]
fn the_narrow_place_check_tells_a_neck_from_a_point() {
    let narrowest = |body: &str| {
        narrowest(VINYL, |s| {
            import(s, "Shapes", body);
        })
    };
    let wide_bar = rect(80.0, 20.0, 1.2, 30.0);
    assert_eq!(narrowest(&wide_bar), None);
    near(narrowest(&(wide_bar.clone() + &squares(0.9))), 0.9);
    near(narrowest(&(wide_bar + &rect(20.0, 20.0, 0.8, 30.0))), 0.8);
    // Inside one line: a short 0.8 x 1.5 mm spur on a square, and two
    // squares joined by a 0.8 x 3 mm neck.
    let spur = poly(&[
        (20.0, 30.0),
        (20.0, 20.0),
        (24.6, 20.0),
        (24.6, 18.5),
        (25.4, 18.5),
        (25.4, 20.0),
        (30.0, 20.0),
        (30.0, 30.0),
    ]);
    near(narrowest(&spur), 0.8);
    let neck = poly(&[
        (40.0, 20.0),
        (50.0, 20.0),
        (50.0, 24.6),
        (53.0, 24.6),
        (53.0, 20.0),
        (63.0, 20.0),
        (63.0, 30.0),
        (53.0, 30.0),
        (53.0, 25.4),
        (50.0, 25.4),
        (50.0, 30.0),
        (40.0, 30.0),
    ]);
    near(narrowest(&neck), 0.8);
    // A sharp point of 30 degrees and a notch of 30 degrees are fine.
    let point = poly(&[(80.0, 40.0), (74.64, 20.0), (85.36, 20.0)]);
    assert_eq!(narrowest(&point), None);
    let notch = poly(&[
        (100.0, 20.0),
        (104.64, 20.0),
        (110.0, 40.0),
        (115.36, 20.0),
        (120.0, 20.0),
        (120.0, 50.0),
        (100.0, 50.0),
    ]);
    assert_eq!(narrowest(&notch), None);
}

#[test]
fn a_part_too_small_to_weed_is_found() {
    let shapes = |body: String| {
        move |s: &Session| {
            import(s, "Shapes", &body);
        }
    };
    let dot = circle(50.0, 50.0, 0.9);
    assert_eq!(small(VINYL, shapes(dot.clone())), 1);
    assert_eq!(small("heat-transfer-vinyl", shapes(dot.clone())), 1);
    // Paper is not weeded.
    assert_eq!(small(PAPER, shapes(dot)), 0);
    assert_eq!(small(VINYL, shapes(circle(50.0, 50.0, 1.0))), 0);
    // Long and thin is fine: there is something to hold.
    assert_eq!(small(VINYL, shapes(rect(50.0, 50.0, 1.2, 8.0))), 0);
    // A hole is waste, and somebody has to pick it out.
    let hole = r#"<path fill-rule="evenodd" d="M40,40h20v20h-20zM49,49h1.8v1.8h-1.8z"/>"#;
    assert_eq!(small(VINYL, shapes(hole.into())), 1);
    // A square on its corner is 2.7 mm wide and still too small.
    let turned = |s: &Session| {
        let id = import(s, "Square", &rect(50.0, 50.0, 1.9, 1.9));
        run(s, "object.rotate", json!({ "ids": [id], "degrees": 45 }));
    };
    assert_eq!(small(VINYL, turned), 1);
    // Large as drawn, small on the mat; and every linked copy counts.
    let copies = |s: &Session| {
        let id = import(s, "Star", &circle(50.0, 50.0, 3.0));
        run(s, "object.scale", json!({ "ids": [id], "factor": 0.25 }));
        run(
            s,
            "object.copies",
            json!({ "id": id, "count": 2, "layout": { "grid": { "columns": 3 } }, "gap_x_mm": 5.0, "gap_y_mm": 5.0, "linked": true }),
        );
    };
    assert_eq!(small(VINYL, copies), 3);
    // A slip of the drawing: a line that crosses itself in a corner. A
    // filled shape comes apart there, a drawn line is cut as it is.
    let slip = |by: f64| {
        poly(&[
            (40.0, 40.0),
            (60.0 + by, 40.0),
            (60.0, 40.0 - by),
            (60.0, 60.0),
            (40.0, 60.0),
        ])
    };
    let drawn =
        |body: String| body.replace("/>", r#" fill="none" stroke="black" stroke-width="0.1"/>"#);
    assert_eq!(small(VINYL, shapes(slip(1.0))), 1);
    assert_eq!(small(VINYL, shapes(drawn(slip(0.4)))), 1);
}

#[test]
fn only_the_dots_of_letters_may_be_small() {
    let words = |words: &'static str, size: f64| {
        move |s: &Session| {
            text(s, words, size);
        }
    };
    // The dots of a text of this size are under 2 mm, its letters are not.
    let (_dir, s) = sheet(VINYL, words("Mini", 8.0));
    let dots = BladeLines::of(&s);
    assert!(dots.lines.len() > 4, "two dots beside four letters");
    assert_eq!(small_parts(&dots), Vec::<String>::new());
    // The same shapes without their letters are stars nobody can hold.
    let alone = |s: &Session| {
        let id = text(s, "Mini", 8.0);
        run(s, "object.text_to_paths", json!({ "ids": [id] }));
    };
    assert_eq!(small(VINYL, alone), 2);
    // Letters that are small themselves are no dots, nor is the hole of one.
    assert!(small(VINYL, words("lini", 1.4)) > 0);
    assert!(small(VINYL, words("Bee", 4.0)) > 0);
}
