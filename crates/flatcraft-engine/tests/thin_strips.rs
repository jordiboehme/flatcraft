//! A thin strip of material between two different paths of one object (a
//! traced design has a path per ring) is reported as `thin_slivers`, like a
//! thin sliver inside one path.

mod common;

use common::{DONKEY, LETTER_O, dirs, import_svg, run, session};
use flatcraft_engine::report::{
    THIN_SLIVERS_AND_STRIPS_HINT, THIN_SLIVERS_HINT, THIN_STRIPS_HINT, THIN_STRIPS_HINT_PLAIN,
};
use flatcraft_engine::session::Session;
use serde_json::{Value, json};

/// A 40 x 30 rectangle and a 10 x 10 square hole whose bottom edge lies
/// `gap` mm above the rectangle's bottom edge, as two separate paths.
fn frame(gap: f64) -> String {
    let bottom = 30.0 - gap;
    let top = bottom - 10.0;
    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="40mm" height="30mm" viewBox="0 0 40 30">
<path d="M0 0H40V30H0Z" fill="#000"/>
<path d="M15 {top}H25V{bottom}H15Z" fill="#000"/>
</svg>"##
    )
}

/// The issues of `document.check` with the code `code`.
fn issues(s: &mut Session, code: &str) -> Vec<Value> {
    run(s, "document.check", json!({}))["issues"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|i| i["code"] == code)
        .cloned()
        .collect()
}

/// The donkey with its belly hole moved down 3.9 mm: its bottom edge comes
/// to 49.9, 0.1 mm above the body's bottom edge at 50.
fn donkey_with_thin_belly(s: &mut Session) -> u64 {
    let id = import_svg(s, "donkey", DONKEY);
    run(
        s,
        "shape.move",
        json!({ "id": id, "shapes": [{ "shape": 1, "hole": 2 }], "dy_mm": 3.9 }),
    );
    id
}

#[test]
fn a_moved_belly_leaves_a_thin_strip_that_is_reported() {
    let d = dirs();
    let mut s = session(&d);
    let id = donkey_with_thin_belly(&mut s);
    let found = issues(&mut s, "thin_slivers");
    assert_eq!(found.len(), 1, "{found:?}");
    let issue = &found[0];
    assert_eq!(issue["severity"], "warning");
    assert_eq!(issue["object_ids"], json!([id]));
    assert_eq!(issue["paths"], 1);
    assert_eq!(
        issue["message"],
        "'donkey': 1 strip between two of its shapes is thinner than 1.5 mm, so it may tear when you cut or weed it."
    );
    assert_eq!(issue["hint"], THIN_STRIPS_HINT);
    assert_eq!(issue["fixes"], json!([]));
    assert!(issues(&mut s, "shapes_cross").is_empty());
}

#[test]
fn the_unedited_donkey_has_no_thin_strip() {
    let d = dirs();
    let mut s = session(&d);
    import_svg(&mut s, "donkey", DONKEY);
    assert!(issues(&mut s, "thin_slivers").is_empty());
}

#[test]
fn a_hole_path_close_to_the_edge_is_reported() {
    let d = dirs();
    let mut s = session(&d);
    import_svg(&mut s, "frame", &frame(0.1));
    let found = issues(&mut s, "thin_slivers");
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0]["paths"], 1);
}

#[test]
fn a_hole_path_far_from_the_edge_is_not_reported() {
    let d = dirs();
    let mut s = session(&d);
    import_svg(&mut s, "frame", &frame(3.0));
    assert!(issues(&mut s, "thin_slivers").is_empty());
}

#[test]
fn all_lines_reports_the_strip_too() {
    let d = dirs();
    let mut s = session(&d);
    let id = import_svg(&mut s, "frame", &frame(0.1));
    run(
        &mut s,
        "object.set_cut_options",
        json!({ "ids": [id], "mode": "all_lines" }),
    );
    let found = issues(&mut s, "thin_slivers");
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0]["paths"], 1);
}

#[test]
fn a_merged_outline_has_no_strip_between_paths() {
    // The weld fills the hole path into the rectangle: there is no hole,
    // so no strip.
    let d = dirs();
    let mut s = session(&d);
    let id = import_svg(&mut s, "frame", &frame(0.1));
    run(
        &mut s,
        "object.set_cut_options",
        json!({ "ids": [id], "mode": "merged_outline" }),
    );
    assert!(issues(&mut s, "thin_slivers").is_empty());
}

#[test]
fn a_sliver_inside_one_path_reads_as_before() {
    let d = dirs();
    let mut s = session(&d);
    let id = import_svg(&mut s, "o", LETTER_O);
    assert!(issues(&mut s, "thin_slivers").is_empty());
    // The hole's bottom edge comes to 19.9: a strip of 0.1 mm inside the
    // one even-odd path.
    run(
        &mut s,
        "shape.move",
        json!({ "id": id, "shapes": [{ "shape": 1, "hole": 1 }], "dy_mm": 4.9 }),
    );
    let found = issues(&mut s, "thin_slivers");
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0]["paths"], 1);
    assert_eq!(
        found[0]["message"],
        "'o': FlatCraft leaves out 1 part thinner than 0.12 mm, because a blade cannot cut around it. That is normal for very fine details."
    );
    assert_eq!(found[0]["hint"], THIN_SLIVERS_HINT);
}

#[test]
fn hiding_the_belly_removes_the_warning() {
    let d = dirs();
    let mut s = session(&d);
    let id = donkey_with_thin_belly(&mut s);
    assert_eq!(issues(&mut s, "thin_slivers").len(), 1);
    run(
        &mut s,
        "shape.hide",
        json!({ "id": id, "shapes": [{ "shape": 1, "hole": 2 }] }),
    );
    assert!(issues(&mut s, "thin_slivers").is_empty());
}

#[test]
fn the_job_preview_names_the_strip_too() {
    let d = dirs();
    let mut s = session(&d);
    donkey_with_thin_belly(&mut s);
    let preview = run(&mut s, "job.preview", json!({}));
    let found: Vec<&Value> = preview["issues"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|i| i["code"] == "thin_slivers")
        .collect();
    assert_eq!(found.len(), 1, "{preview}");
}

#[test]
fn a_sliver_and_a_strip_are_counted_together() {
    // One object: an even-odd path whose hole leaves a 0.1 mm sliver at
    // the bottom (inside one path), and a second path, a square in its
    // material whose right edge lies 0.1 mm from the outer edge.
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="40mm" height="30mm" viewBox="0 0 40 30">
<path fill-rule="evenodd" d="M0 0H40V30H0Z M5 9.9V29.9H15V9.9Z" fill="#000"/>
<path d="M25 5H39.9V15H25Z" fill="#000"/>
</svg>"##;
    let d = dirs();
    let mut s = session(&d);
    import_svg(&mut s, "both", svg);
    let found = issues(&mut s, "thin_slivers");
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0]["paths"], 2);
    assert_eq!(
        found[0]["message"],
        "'both': FlatCraft leaves out 1 part thinner than 0.12 mm, because a blade cannot cut around it. That is normal for very fine details. 1 strip between two of its shapes is thinner than 1.5 mm, so it may tear when you cut or weed it."
    );
    assert_eq!(found[0]["hint"], THIN_SLIVERS_AND_STRIPS_HINT);
}

#[test]
fn thin_waste_and_crossing_paths_are_no_strip() {
    // Two squares 0.1 mm apart: the gap is waste, as between two parts of
    // one path. Two squares that overlap: their lines cross, which is the
    // design.
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="60mm" height="20mm" viewBox="0 0 60 20">
<path d="M0 0H10V10H0Z" fill="#000"/>
<path d="M10.1 0H20V10H10.1Z" fill="#000"/>
<path d="M30 0H45V15H30Z" fill="#000"/>
<path d="M40 5H55V20H40Z" fill="#000"/>
</svg>"##;
    let d = dirs();
    let mut s = session(&d);
    import_svg(&mut s, "pair", svg);
    assert!(issues(&mut s, "thin_slivers").is_empty());
}

#[test]
fn two_strips_are_counted() {
    // Two hole paths, each 0.1 mm from an edge of the rectangle.
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="40mm" height="30mm" viewBox="0 0 40 30">
<path d="M0 0H40V30H0Z" fill="#000"/>
<path d="M5 19.9H15V29.9H5Z" fill="#000"/>
<path d="M25 0.1H35V10H25Z" fill="#000"/>
</svg>"##;
    let d = dirs();
    let mut s = session(&d);
    import_svg(&mut s, "two", svg);
    let found = issues(&mut s, "thin_slivers");
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0]["paths"], 2);
    assert_eq!(
        found[0]["message"],
        "'two': 2 strips between its shapes are thinner than 1.5 mm, so they may tear when you cut or weed them."
    );
}

#[test]
fn a_visible_outline_reports_the_strip_in_the_check_and_the_job() {
    let d = dirs();
    let mut s = session(&d);
    let id = import_svg(&mut s, "frame", &frame(0.1));
    run(
        &mut s,
        "object.set_cut_options",
        json!({ "ids": [id], "mode": "visible_outline" }),
    );
    assert_eq!(issues(&mut s, "thin_slivers").len(), 1);
    let preview = run(&mut s, "job.preview", json!({}));
    let found = preview["issues"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|i| i["code"] == "thin_slivers")
        .count();
    assert_eq!(found, 1, "{preview}");
}

/// A 250 mm square outline drawn with a point every 0.5 mm, as a trace
/// gives, with 289 small square hole paths well inside it and one more
/// hole 0.1 mm above its bottom edge.
fn many_holes() -> String {
    let mut outline = String::from("M0 0");
    for k in 1..=500 {
        outline.push_str(&format!(" L{} 0", k as f64 * 0.5));
    }
    for k in 1..=500 {
        outline.push_str(&format!(" L250 {}", k as f64 * 0.5));
    }
    for k in 1..=500 {
        outline.push_str(&format!(" L{} 250", 250.0 - k as f64 * 0.5));
    }
    for k in 1..500 {
        outline.push_str(&format!(" L0 {}", 250.0 - k as f64 * 0.5));
    }
    outline.push_str(" Z");
    let mut svg = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"250mm\" height=\"250mm\" viewBox=\"0 0 250 250\">\n<path d=\"{outline}\" fill=\"#000\"/>\n"
    );
    for row in 0..17 {
        for col in 0..17 {
            let (x, y) = (10.0 + col as f64 * 12.0, 10.0 + row as f64 * 12.0);
            svg.push_str(&format!(
                "<path d=\"M{x} {y}H{}V{}H{x}Z\" fill=\"#000\"/>\n",
                x + 2.0,
                y + 2.0
            ));
        }
    }
    svg.push_str("<path d=\"M230 239.9H240V249.9H230Z\" fill=\"#000\"/>\n</svg>");
    svg
}

#[test]
fn many_hole_paths_find_the_one_strip() {
    let d = dirs();
    let mut s = session(&d);
    import_svg(&mut s, "many", &many_holes());
    let found = issues(&mut s, "thin_slivers");
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0]["paths"], 1);
}

#[test]
fn the_limit_is_the_minimum_feature_size() {
    // 1 mm is wider than half the blade offset but below the 1.5 mm
    // minimum feature size: the strip may still tear.
    let d = dirs();
    let mut s = session(&d);
    import_svg(&mut s, "frame", &frame(1.0));
    let found = issues(&mut s, "thin_slivers");
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0]["paths"], 1);
    let d = dirs();
    let mut s = session(&d);
    import_svg(&mut s, "frame", &frame(1.6));
    assert!(issues(&mut s, "thin_slivers").is_empty());
}

/// Two squares 0.5 mm apart, as two paths: the strip between them is
/// waste for stickers and the kept sheet for a stencil.
const TWO_LETTERS: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="30mm" height="10mm" viewBox="0 0 30 10">
<path d="M0 0H10V10H0Z" fill="#000"/>
<path d="M10.5 0H20V10H10.5Z" fill="#000"/>
</svg>"##;

/// The `thin_slivers` count of `svg` imported with the keep mode `keep`.
fn strips_kept_as(svg: &str, keep: &str) -> usize {
    let d = dirs();
    let mut s = session(&d);
    let id = import_svg(&mut s, "letters", svg);
    run(
        &mut s,
        "object.set_keep",
        json!({ "ids": [id], "keep": keep }),
    );
    issues(&mut s, "thin_slivers")
        .first()
        .map_or(0, |i| i["paths"].as_u64().unwrap() as usize)
}

#[test]
fn a_stencil_reports_a_thin_bridge_of_its_sheet() {
    assert_eq!(strips_kept_as(TWO_LETTERS, "pieces"), 0);
    assert_eq!(strips_kept_as(TWO_LETTERS, "stencil"), 1);
    // The strip between the frame and its hole falls out of a stencil.
    assert_eq!(strips_kept_as(&frame(0.1), "stencil"), 0);
}

#[test]
fn keeping_both_sides_reports_either_side() {
    assert_eq!(strips_kept_as(TWO_LETTERS, "both"), 1);
    assert_eq!(strips_kept_as(&frame(0.1), "both"), 1);
}

/// A traced halftone: 45 x 45 round dots 1 mm across, each its own path
/// of 32 points, 0.1 mm apart.
fn halftone() -> String {
    let mut svg = String::from(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"50mm\" height=\"50mm\" viewBox=\"0 0 50 50\">\n",
    );
    for row in 0..45 {
        for col in 0..45 {
            let (cx, cy) = (1.0 + col as f64 * 1.1, 1.0 + row as f64 * 1.1);
            let mut d = String::new();
            for k in 0..32 {
                let a = k as f64 / 32.0 * std::f64::consts::TAU;
                let (x, y) = (cx + 0.5 * a.cos(), cy + 0.5 * a.sin());
                d.push_str(&format!("{}{x:.4} {y:.4}", if k == 0 { "M" } else { " L" }));
            }
            svg.push_str(&format!("<path d=\"{d} Z\" fill=\"#000\"/>\n"));
        }
    }
    svg.push_str("</svg>");
    svg
}

/// The thin-sliver check of the halftone, and how long the second run took.
fn check_halftone() -> (Vec<serde_json::Value>, std::time::Duration) {
    let d = dirs();
    let mut s = session(&d);
    import_svg(&mut s, "halftone", &halftone());
    // The first check builds the cut; the second one is the check alone.
    issues(&mut s, "thin_slivers");
    let started = std::time::Instant::now();
    let found = issues(&mut s, "thin_slivers");
    (found, started.elapsed())
}

#[test]
fn a_halftone_of_close_dots_has_no_thin_slivers() {
    let (found, _) = check_halftone();
    // The gaps between the dots are waste.
    assert!(found.is_empty(), "{found:?}");
}

#[test]
#[ignore = "speed test, run by hand: cargo test -p flatcraft-engine --test thin_strips -- --ignored"]
fn a_halftone_of_close_dots_is_checked_quickly() {
    let (found, took) = check_halftone();
    assert!(found.is_empty(), "{found:?}");
    assert!(took < std::time::Duration::from_secs(1), "took {took:?}");
}

/// The hints of a thin strip offer Edit shapes only for an object that can
/// be entered: never for a linked outline.
#[test]
fn an_outline_is_never_told_to_use_edit_shapes() {
    let d = dirs();
    let mut s = session(&d);
    let id = import_svg(&mut s, "frame", &frame(1.0));
    // Both sides at 0.4 mm: two rings 0.8 mm apart, as two paths, with
    // the outline's material between them.
    let r = run(
        &mut s,
        "object.offset",
        json!({ "ids": [id], "distance_mm": 0.4, "side": "both" }),
    );
    let outline = r["created"][0].as_u64().unwrap();
    let mut found = issues(&mut s, "thin_slivers");
    let preview = run(&mut s, "job.preview", json!({}));
    found.extend(
        preview["issues"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|i| i["code"] == "thin_slivers")
            .cloned(),
    );
    let of_outline: Vec<&Value> = found
        .iter()
        .filter(|i| i["object_ids"] == json!([outline]))
        .collect();
    assert!(!of_outline.is_empty(), "{found:?}");
    for issue in of_outline {
        let hint = issue["hint"].as_str().unwrap();
        assert!(!hint.contains("Edit shapes"), "{hint}");
        assert_eq!(hint, THIN_STRIPS_HINT_PLAIN);
    }
    // The frame itself can be entered: its hint offers Edit shapes. (It is
    // greyed by its outline, so only the check names it.)
    let of_frame: Vec<&Value> = found
        .iter()
        .filter(|i| i["object_ids"] == json!([id]))
        .collect();
    assert!(!of_frame.is_empty(), "{found:?}");
    assert!(of_frame.iter().all(|i| i["hint"] == THIN_STRIPS_HINT));
}
