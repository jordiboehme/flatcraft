//! Test pattern sheet and preview rendering.

use flatcraft_core::geometry::{CutPath, bounds};
use flatcraft_device::ProfileStore;
use flatcraft_device::gpgl::quantize::to_device;
use flatcraft_engine::job;
use flatcraft_engine::patterns::{
    self, NUMBER_MM, SHEET_MM, STRIP_MAX_HEIGHT_MM, STRIP_MIN_MM, STRIP_TIP_ANGLES, SheetLayout,
    TIP_ANGLES, sheet, sheet_svg, strip_width,
};
use flatcraft_engine::prefs::Preferences;
use flatcraft_engine::preview::{PreviewKind, render_png};
use flatcraft_engine::registry;
use flatcraft_engine::session::{CommandError, Origin, Session};
use flatcraft_import::svg::import_svg;
use kurbo::{PathEl, Point, Rect, Shape};
use serde_json::{Value, json};

fn session(dir: &tempfile::TempDir) -> Session {
    let profiles = ProfileStore::load(dir.path()).unwrap();
    flatcraft_engine::machines::Machines::seeded(Some(dir.path().join("output")))
        .save(dir.path())
        .unwrap();
    let prefs = Preferences::default();
    Session::new(profiles, prefs, false, dir.path().to_path_buf())
}

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, params, Origin::User)
        .unwrap_or_else(|e| panic!("{id} failed: {e}"))
}

fn paths_of(svg: &str) -> Vec<CutPath> {
    // The sheet's numbers and letters are outlines, so no fonts are needed.
    import_svg(
        svg.as_bytes(),
        std::sync::Arc::new(usvg::fontdb::Database::new()),
    )
    .unwrap()
    .paths
}

fn sheet_paths() -> Vec<CutPath> {
    paths_of(&sheet_svg(SheetLayout::Square, SHEET_MM))
}

fn strip_paths(width: f64) -> Vec<CutPath> {
    paths_of(&sheet_svg(SheetLayout::Strip, width))
}

const P: &str = "flatcraft-sheet-";

fn labelled<'a>(paths: &'a [CutPath], label: &str) -> Vec<&'a CutPath> {
    let full = format!("{P}{label}");
    paths
        .iter()
        .filter(|p| p.label.as_deref() == Some(full.as_str()))
        .collect()
}

fn bounds_of(paths: &[&CutPath]) -> Rect {
    let owned: Vec<CutPath> = paths.iter().map(|p| (*p).clone()).collect();
    bounds(&owned).expect("paths have bounds")
}

/// The box of each test with its number, by test number.
fn test_boxes(paths: &[CutPath]) -> std::collections::BTreeMap<u8, Rect> {
    let mut out: std::collections::BTreeMap<u8, Rect> = Default::default();
    for p in paths {
        let n = patterns::test_number(p.label.as_deref().unwrap()).unwrap();
        let b = p.path.bounding_box();
        out.entry(n).and_modify(|r| *r = r.union(b)).or_insert(b);
    }
    out
}

/// The boxes of the units of the square sheet: each test with its
/// number; the two rulers are one test but two units.
fn units(paths: &[CutPath]) -> Vec<(String, Rect)> {
    let mut out: Vec<(String, Rect)> = Vec::new();
    for (n, b) in test_boxes(paths) {
        if n != 5 {
            out.push((n.to_string(), b));
        }
    }
    let number = bounds_of(&labelled(paths, "5-number"));
    let rx = bounds_of(&labelled(paths, "5-ruler-x"));
    let ry = bounds_of(&labelled(paths, "5-ruler-y"));
    // Each ruler has its own number: the one left of it.
    let numbers = labelled(paths, "5-number");
    assert_eq!(numbers.len(), 2, "both rulers are numbered");
    let _ = number;
    for (name, r) in [("ruler-x", rx), ("ruler-y", ry)] {
        let mut b = r;
        for n in &numbers {
            let nb = n.path.bounding_box();
            if (nb.y0 - r.y0).abs() < 1e-6 {
                b = b.union(nb);
            }
        }
        out.push((name.into(), b));
    }
    out
}

fn gap(a: &Rect, b: &Rect) -> f64 {
    let dx = (a.x0 - b.x1).max(b.x0 - a.x1);
    let dy = (a.y0 - b.y1).max(b.y0 - a.y1);
    dx.max(dy)
}

#[test]
fn sheet_imports_at_true_size() {
    let paths = sheet_paths();
    let rx = bounds_of(&labelled(&paths, "5-ruler-x"));
    assert!((rx.width() - 100.0).abs() < 1e-3, "{rx:?}");
    let ry = bounds_of(&labelled(&paths, "5-ruler-y"));
    assert!((ry.height() - 100.0).abs() < 1e-3, "{ry:?}");
    let f = bounds_of(&labelled(&paths, "4-f"));
    assert!((f.height() - 20.0).abs() < 1e-3, "{f:?}");
    let mut overcut = labelled(&paths, "7-overcut-0");
    overcut.extend(labelled(&paths, "7-overcut-material"));
    assert_eq!(overcut.len(), 2);
    for sq in overcut {
        let b = sq.path.bounding_box();
        assert!((b.width() - 25.0).abs() < 1e-3 && (b.height() - 25.0).abs() < 1e-3);
    }
    let offset = labelled(&paths, "2-offset");
    let mut widths: Vec<f64> = offset
        .iter()
        .map(|p| p.path.bounding_box().width())
        .collect();
    widths.sort_by(f64::total_cmp);
    assert_eq!(widths.len(), 3);
    for (w, want) in widths.iter().zip([25.0, 30.0, 40.0]) {
        assert!((w - want).abs() < 1e-3, "{widths:?}");
    }
    let page = sheet(SheetLayout::Square, 0.0);
    assert_eq!((page.width_mm, page.height_mm), (SHEET_MM, SHEET_MM));
}

#[test]
fn circles_have_the_listed_radii() {
    let paths = sheet_paths();
    let mut diameters: Vec<f64> = labelled(&paths, "8-circles")
        .iter()
        .map(|p| p.path.bounding_box().width())
        .collect();
    diameters.sort_by(f64::total_cmp);
    let want = [1.0, 2.0, 4.0, 10.0, 20.0, 50.0];
    assert_eq!(diameters.len(), want.len());
    for (d, w) in diameters.iter().zip(want) {
        assert!((d - w).abs() < 1e-3, "{d} vs {w}");
    }
}

#[test]
fn square_sheet_keeps_ten_mm_between_tests() {
    let paths = sheet_paths();
    let units = units(&paths);
    assert_eq!(units.len(), 10, "{units:?}");
    for (name, r) in &units {
        assert!(
            r.x0 >= 10.0 - 1e-6
                && r.y0 >= 10.0 - 1e-6
                && r.x1 <= 270.0 + 1e-6
                && r.y1 <= 270.0 + 1e-6,
            "{name} too close to the border: {r:?}"
        );
    }
    for (i, (an, a)) in units.iter().enumerate() {
        for (bn, b) in &units[i + 1..] {
            assert!(
                gap(a, b) >= 10.0 - 1e-3,
                "{an} and {bn} are closer than 10 mm"
            );
        }
    }
}

#[test]
fn every_test_has_its_number() {
    for (layout, paths) in [
        (SheetLayout::Square, sheet_paths()),
        (SheetLayout::Strip, strip_paths(200.0)),
        (SheetLayout::Strip, strip_paths(600.0)),
    ] {
        let tests = patterns::sheet_tests(&paths);
        assert_eq!(
            tests.iter().copied().collect::<Vec<_>>(),
            layout.tests(),
            "{layout:?}"
        );
        for n in layout.tests() {
            let number = labelled(&paths, &format!("{n}-number"));
            assert!(!number.is_empty(), "{layout:?}: test {n} has no number");
            // Small digits, about 4 mm high (the rulers have one each).
            let tallest = number
                .iter()
                .map(|p| p.path.bounding_box().height())
                .fold(0.0, f64::max);
            assert!(
                (tallest - NUMBER_MM).abs() < 0.3,
                "{layout:?} {n}: {tallest}"
            );
            let nb = number[0].path.bounding_box();
            // Next to its test: left of it, within a few mm, at its top.
            let test: Vec<&CutPath> = paths
                .iter()
                .filter(|p| {
                    let l = p.label.as_deref().unwrap();
                    patterns::test_number(l) == Some(*n) && !l.ends_with("-number")
                })
                .collect();
            let tb = bounds_of(&test);
            assert!(
                nb.x1 <= tb.x0 && tb.x0 - nb.x1 < 3.0 && (nb.y0 - tb.y0).abs() < 1e-3 || *n == 5,
                "{layout:?} {n}: number {nb:?}, test {tb:?}"
            );
        }
        // The digits are the right ones: "1" is one ring, "6" has a hole.
        let rings = |label: &str| {
            labelled(&paths, label)
                .iter()
                .flat_map(|p| p.path.elements().iter())
                .filter(|e| matches!(e, PathEl::MoveTo(_)))
                .count()
        };
        assert_eq!(rings("1-number"), 1, "{layout:?}");
        assert_eq!(rings("6-number"), 2, "{layout:?}");
    }
    // The number of every test lies next to that test, and is cut: the
    // sheet carries no SVG text.
    for svg in [
        sheet_svg(SheetLayout::Square, SHEET_MM),
        sheet_svg(SheetLayout::Strip, 300.0),
    ] {
        assert!(!svg.contains("text"), "the sheet must need no fonts");
    }
}

#[test]
fn strip_never_scales_a_test() {
    let narrow = strip_paths(200.0);
    let wide = strip_paths(500.0);
    assert_eq!(narrow.len(), wide.len());
    let size = |paths: &[CutPath], label: &str| {
        let b = bounds_of(
            &paths
                .iter()
                .filter(|p| p.label.as_deref() == Some(label))
                .collect::<Vec<_>>(),
        );
        (b.width(), b.height())
    };
    let mut labels: Vec<String> = narrow.iter().filter_map(|p| p.label.clone()).collect();
    labels.dedup();
    for l in &labels {
        let (a, b) = (size(&narrow, l), size(&wide, l));
        assert!(
            (a.0 - b.0).abs() < 1e-3 && (a.1 - b.1).abs() < 1e-3,
            "{l}: {a:?} vs {b:?}"
        );
    }
    // The same tests as the square sheet keep the same size there too.
    let square = sheet_paths();
    for l in [
        "flatcraft-sheet-1-peel",
        "flatcraft-sheet-2-offset",
        "flatcraft-sheet-4-f",
        "flatcraft-sheet-5-ruler-x",
    ] {
        let (a, b) = (size(&narrow, l), size(&square, l));
        assert!((a.0 - b.0).abs() < 1e-3 && (a.1 - b.1).abs() < 1e-3, "{l}");
    }
    // The room grows: the rightmost test moves with the width.
    let right = |paths: &[CutPath]| bounds(paths).unwrap().x1;
    assert!(right(&wide) > right(&narrow) + 250.0);
    // The strip holds four V tips: 30, 60, 90 and 120 degrees.
    for a in STRIP_TIP_ANGLES {
        assert_eq!(labelled(&narrow, &format!("6-tip-{a}")).len(), 1);
    }
    assert_eq!(labelled(&narrow, "5-ruler-y").len(), 0, "one ruler");
}

#[test]
fn strip_fits_the_material_width_and_is_short() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    let r = run(&mut s, "tools.test_patterns", json!({ "layout": "strip" }));
    let state = run(&mut s, "document.state", json!({}));
    let area = &state["cutting_area_mm"];
    let (ax0, ay0, ax1) = (
        area["x0"].as_f64().unwrap(),
        area["y0"].as_f64().unwrap(),
        area["x1"].as_f64().unwrap(),
    );
    let width = ax1 - ax0;
    assert!(width >= STRIP_MIN_MM);
    assert_eq!(r["width_mm"].as_f64().unwrap(), width, "{r}");
    let h = r["height_mm"].as_f64().unwrap();
    assert!((60.0..=STRIP_MAX_HEIGHT_MM).contains(&h), "{r}");
    let doc = &s.doc().document;
    assert_eq!(doc.objects.len(), 1);
    let o = &doc.objects[0];
    assert_eq!(o.name, "Test strip");
    let b = bounds(&o.placed_paths()).unwrap();
    // Inside the cutting area, spanning it from left to right, at its top.
    assert!(b.x0 >= ax0 && b.x1 <= ax1 && b.y0 >= ay0, "{b:?}");
    assert!(b.x0 - ax0 < 10.0 && ax1 - b.x1 < 10.0, "{b:?} in {width}");
    assert!(b.y1 - ay0 <= STRIP_MAX_HEIGHT_MM, "{b:?}");
    // Its tests keep 5 mm between them.
    let paths = o.placed_paths();
    let boxes = test_boxes(&paths);
    let list: Vec<(u8, Rect)> = boxes.into_iter().collect();
    for (i, (an, a)) in list.iter().enumerate() {
        for (bn, b) in &list[i + 1..] {
            assert!(gap(a, b) >= 5.0 - 1e-3, "{an} and {bn}");
        }
    }
    // A wider cutting area makes a wider strip, a narrow one never
    // narrower than 200 mm.
    assert_eq!(strip_width(150.0), STRIP_MIN_MM);
    assert_eq!(strip_width(400.0), 400.0);
    let wide = sheet(SheetLayout::Strip, 400.0);
    assert_eq!(wide.width_mm, 400.0);
    assert!(wide.height_mm <= STRIP_MAX_HEIGHT_MM);
    let small = sheet(SheetLayout::Strip, 120.0);
    assert_eq!(small.width_mm, STRIP_MIN_MM);
}

/// A session whose plotter is the Cameo 2 with one more medium: a roll
/// fed without a mat, `width` mm wide, selected.
fn narrow_roll_session(dir: &tempfile::TempDir, width: f64) -> Session {
    let plotters = dir.path().join("plotters");
    std::fs::create_dir_all(&plotters).unwrap();
    std::fs::write(
        plotters.join("narrow.toml"),
        format!(
            "id = \"narrow\"\nname = \"Narrow\"\ninherits = \"silhouette-cameo-2\"\n\
             media = [{{ id = \"roll\", name = \"Roll\", kind = \"NoMat\", width_mm = {width:.1}, \
             height_mm = 1000.0, calibrated = false, grid = {{ origin_x_mm = 0.0, \
             origin_y_mm = 0.0, width_mm = {width:.1}, height_mm = 1000.0 }} }}]\n"
        ),
    )
    .unwrap();
    let mut s = session(dir);
    run(&mut s, "job.set_plotter", json!({ "id": "narrow" }));
    run(&mut s, "job.set_media", json!({ "id": "roll" }));
    s
}

#[test]
fn without_a_mat_the_strip_follows_the_cutting_area() {
    // The preset roll without a mat: the strip is as wide as its cutting
    // area.
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    run(&mut s, "job.set_media", json!({ "id": "no-mat" }));
    let state = run(&mut s, "document.state", json!({}));
    assert_eq!(state["mat"]["kind"], "no_mat");
    let area = &state["cutting_area_mm"];
    let width = area["x1"].as_f64().unwrap() - area["x0"].as_f64().unwrap();
    let r = run(&mut s, "tools.test_patterns", json!({ "layout": "strip" }));
    assert_eq!(r["width_mm"].as_f64().unwrap(), width, "{r}");
    // A wider roll, a wider strip.
    let dir = tempfile::tempdir().unwrap();
    let mut s = narrow_roll_session(&dir, 500.0);
    let r = run(&mut s, "tools.test_patterns", json!({ "layout": "strip" }));
    assert_eq!(r["width_mm"].as_f64().unwrap(), 490.0, "{r}");
    // A roll narrower than 200 mm: the strip is never under 200 mm.
    let dir = tempfile::tempdir().unwrap();
    let mut s = narrow_roll_session(&dir, 150.0);
    let r = run(&mut s, "tools.test_patterns", json!({ "layout": "strip" }));
    assert_eq!(r["width_mm"].as_f64().unwrap(), STRIP_MIN_MM, "{r}");
}

#[test]
fn the_strip_says_it_needs_200_mm_of_cutting_width() {
    // The command and the window say it before the strip is made.
    let description = registry::get("tools.test_patterns").unwrap().description();
    assert!(
        description.contains("at least 200 mm of cutting width"),
        "{description}"
    );
    // On a narrower roll the strip keeps its size, and the refusal says
    // why instead of offering to scale the tests.
    let dir = tempfile::tempdir().unwrap();
    let mut s = narrow_roll_session(&dir, 150.0);
    run(&mut s, "tools.test_patterns", json!({ "layout": "strip" }));
    let r = run(&mut s, "job.preview", json!({}));
    assert_eq!(r["ready"], false, "{r}");
    let issue = r["issues"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["code"] == "larger_than_area")
        .unwrap_or_else(|| panic!("{r}"));
    let hint = issue["hint"].as_str().unwrap();
    assert!(
        hint.contains("test strip") && hint.contains("200 mm"),
        "{hint}"
    );
    assert!(issue["fixes"].as_array().unwrap().is_empty(), "{issue}");
}

#[test]
fn tools_test_patterns_takes_a_layout() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    let out = tempfile::tempdir().unwrap();
    for (layout, name) in [("strip", "strip.svg"), ("square", "square.svg")] {
        let path = out.path().join(name);
        let r = run(
            &mut s,
            "tools.test_patterns",
            json!({ "layout": layout, "add_to_document": false, "svg_path": path }),
        );
        assert_eq!(r["layout"], json!(layout));
        let want = match layout {
            "strip" => sheet_svg(SheetLayout::Strip, r["width_mm"].as_f64().unwrap()),
            _ => sheet_svg(SheetLayout::Square, SHEET_MM),
        };
        assert_eq!(std::fs::read_to_string(&path).unwrap(), want);
    }
    // The default is the square sheet.
    let r = run(&mut s, "tools.test_patterns", json!({}));
    assert_eq!(r["layout"], json!("square"));
    assert_eq!(r["width_mm"], json!(SHEET_MM));
    let e = s
        .execute(
            "tools.test_patterns",
            json!({ "layout": "round" }),
            Origin::User,
        )
        .unwrap_err();
    assert!(matches!(e, CommandError::InvalidParams(_)), "{e}");
    // The schema names both layouts.
    let schema = registry::get("tools.test_patterns")
        .unwrap()
        .params_schema();
    let text = serde_json::to_string(&schema).unwrap();
    assert!(text.contains("strip") && text.contains("square"), "{text}");
}

#[test]
fn the_sheet_brings_its_reading_guide_into_the_notes() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    run(
        &mut s,
        "document.append_notes",
        json!({ "text": "Blue vinyl, shiny side up." }),
    );
    run(&mut s, "tools.test_patterns", json!({ "layout": "strip" }));
    let notes = s.doc().document.notes.clone();
    assert!(notes.starts_with("Blue vinyl, shiny side up."), "{notes}");
    assert!(notes.contains(&patterns::guide_text(SheetLayout::Strip.tests())));
    assert!(notes.contains(patterns::GUIDE_TITLE));
    assert!(!notes.contains("Overcut pair"), "the strip has no test 7");
    // Twice the same sheet: the guide is there once.
    run(&mut s, "tools.test_patterns", json!({ "layout": "strip" }));
    assert_eq!(s.doc().document.notes, notes);
    assert!(!notes.contains('\u{2014}'));
}

#[test]
fn each_guide_line_names_a_setting() {
    for t in &patterns::GUIDE {
        assert!(!t.lines.is_empty(), "test {}", t.number);
        for l in t.lines {
            assert!(
                l.fix.to_lowercase().contains(l.setting.name()),
                "test {}: {:?} does not name {}",
                t.number,
                l.fix,
                l.setting.name()
            );
            assert!(!l.fix.contains('\u{2014}') && !l.seen.contains('\u{2014}'));
        }
        assert!(!t.look.contains('\u{2014}'));
    }
    let numbers: Vec<u8> = patterns::GUIDE.iter().map(|t| t.number).collect();
    assert_eq!(numbers, SheetLayout::Square.tests());
    // Force and speed live in the material, offset in the plotter.
    use patterns::GuideSetting as G;
    assert!(G::Force.in_material() && G::Speed.in_material() && G::Overcut.in_material());
    assert!(!G::BladeOffset.in_material() && !G::Scale.in_material());
}

#[test]
fn the_overcut_pair_cuts_one_square_without_overcut() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    let r = run(&mut s, "tools.test_patterns", json!({}));
    let main = r["id"].as_u64().unwrap();
    let zero = r["no_overcut_id"].as_u64().unwrap();
    let doc = &s.doc().document;
    assert_eq!(doc.objects.len(), 2);
    let z = doc.get(flatcraft_core::document::ObjectId(zero)).unwrap();
    assert_eq!(z.name, patterns::NO_OVERCUT_NAME);
    assert_eq!(z.cut.overcut_mm, Some(0.0));
    let m = doc.get(flatcraft_core::document::ObjectId(main)).unwrap();
    assert_eq!(m.cut.overcut_mm, None);
    // Both lie where they lie on the sheet: the pair side by side.
    let zb = bounds(&z.placed_paths()).unwrap();
    let ob = bounds_of(
        &m.placed_paths()
            .iter()
            .filter(|p| p.label.as_deref() == Some("flatcraft-sheet-7-overcut-material"))
            .collect::<Vec<_>>(),
    );
    assert!((ob.x0 - zb.x1 - 10.0).abs() < 1e-3 && (ob.y0 - zb.y0).abs() < 1e-3);
    // The two are one group, and one undo step.
    let group = r["group_id"].as_u64().unwrap();
    assert!(
        doc.tree()
            .is_group(flatcraft_core::document::ObjectId(group))
    );
    run(&mut s, "edit.undo", json!({}));
    assert!(s.doc().document.objects.is_empty());
}

#[test]
fn the_overcut_pair_guide_holds_for_mirrored_material() {
    // A side swaps when the material is cut mirrored: wherever the overcut
    // pair's guide names a side it names the mirrored case too, in the
    // guide (the card and the notes share it) and in the command's
    // description.
    let mirrored = "the right one when your material is cut mirrored";
    let guide = patterns::GUIDE.iter().find(|t| t.number == 7).unwrap();
    assert!(guide.look.contains(mirrored), "{}", guide.look);
    // (The F of test 4 names sides on purpose: it is the mirror check.)
    let texts = std::iter::once(guide.look).chain(guide.lines.iter().map(|l| l.seen));
    for text in texts {
        let sided = text.contains("left") || text.contains("right");
        assert!(!sided || text.contains("mirrored"), "{text}");
    }
    let notes = patterns::guide_text(&[7]);
    assert!(notes.contains(mirrored), "{notes}");
    let description = registry::get("tools.test_patterns").unwrap().description();
    assert!(description.contains("mirrored"), "{description}");
}

#[test]
fn the_test_shape_is_the_peel_test() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    run(&mut s, "tools.test_shape", json!({}));
    let o = &s.doc().document.objects[0];
    assert_eq!(o.name, patterns::TEST_SHAPE_NAME);
    let mut boxes: Vec<Rect> = o.geometry.iter().map(|p| p.path.bounding_box()).collect();
    boxes.sort_by(|a, b| a.x0.total_cmp(&b.x0).then(b.width().total_cmp(&a.width())));
    assert_eq!(boxes.len(), 4, "{boxes:?}");
    let (sq1, tri, sq2, circle) = (boxes[0], boxes[1], boxes[2], boxes[3]);
    for sq in [sq1, sq2] {
        assert!((sq.width() - 20.0).abs() < 1e-3 && (sq.height() - 20.0).abs() < 1e-3);
    }
    assert!((tri.width() - 10.0).abs() < 1e-3 && (tri.height() - 10.0).abs() < 1e-3);
    assert!((circle.width() - 12.0).abs() < 1e-3 && (circle.height() - 12.0).abs() < 1e-3);
    // Each inner shape sits in the middle of its square.
    assert!((tri.center() - sq1.center()).hypot() < 1e-3);
    assert!((circle.center() - sq2.center()).hypot() < 1e-3);
    // The triangle is a closed triangle.
    let tri_path = o
        .geometry
        .iter()
        .find(|p| (p.path.bounding_box().width() - 10.0).abs() < 1e-3)
        .unwrap();
    let corners = tri_path
        .path
        .elements()
        .iter()
        .filter(|e| matches!(e, PathEl::LineTo(_) | PathEl::MoveTo(_)))
        .count();
    assert!((3..=4).contains(&corners));
    // The sheet's peel test is the same shape.
    let peel = bounds_of(&labelled(&sheet_paths(), "1-peel"));
    let shape = bounds(&o.geometry).unwrap();
    assert!(
        (peel.width() - shape.width()).abs() < 1e-3
            && (peel.height() - shape.height()).abs() < 1e-3
    );
    // It is told apart from the sheet: the sheet is no test shape, and the
    // test shape has no sheet tests.
    assert!(patterns::sheet_tests(o.geometry.iter()).is_empty());
}

#[test]
fn rulers_are_twelve_separate_paths_with_10_mm_ticks() {
    let paths = sheet_paths();
    let strip = strip_paths(200.0);
    for (paths, label, along_x) in [
        (&paths, "5-ruler-x", true),
        (&paths, "5-ruler-y", false),
        (&strip, "5-ruler-x", true),
    ] {
        let rs = labelled(paths, label);
        assert_eq!(rs.len(), 12, "{label}: 1 line + 11 ticks");
        for r in &rs {
            let subpaths = r
                .path
                .elements()
                .iter()
                .filter(|e| matches!(e, PathEl::MoveTo(_)))
                .count();
            assert_eq!(subpaths, 1, "{label}: one stroke per path");
        }
        let rects: Vec<Rect> = rs.iter().map(|r| r.path.bounding_box()).collect();
        let long = |r: &Rect| if along_x { r.width() } else { r.height() };
        let (lines, ticks): (Vec<_>, Vec<_>) = rects.iter().partition(|r| long(r) > 50.0);
        assert_eq!(lines.len(), 1);
        assert!((long(lines[0]) - 100.0).abs() < 1e-3);
        assert_eq!(ticks.len(), 11);
        let mut pos: Vec<f64> = ticks
            .iter()
            .map(|r| if along_x { r.x0 } else { r.y0 })
            .collect();
        pos.sort_by(f64::total_cmp);
        for w in pos.windows(2) {
            assert!((w[1] - w[0] - 10.0).abs() < 1e-3, "{label}: tick spacing");
        }
        for t in &ticks {
            assert!((if along_x { t.height() } else { t.width() } - 5.0).abs() < 1e-3);
        }
    }
}

#[test]
fn the_sheet_cuts_inner_shapes_before_their_square() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    run(&mut s, "tools.test_patterns", json!({}));
    let o = &s.doc().document.objects[0];
    let peel: Vec<usize> = o
        .geometry
        .iter()
        .enumerate()
        .filter(|(_, p)| p.label.as_deref() == Some("flatcraft-sheet-1-peel"))
        .map(|(i, _)| i)
        .collect();
    assert_eq!(peel.len(), 4);
    let result = job::build(&s).unwrap();
    // (position in the cut order, width, left) of the peel toolpaths.
    let rings: Vec<(usize, f64, f64)> = result
        .plan
        .toolpaths
        .iter()
        .enumerate()
        .filter(|(_, t)| t.source.object == o.id && peel.contains(&t.source.path_index))
        .map(|(k, t)| {
            let xs = t.points.iter().map(|p| p.x);
            let x0 = xs.clone().fold(f64::MAX, f64::min);
            (k, xs.fold(f64::MIN, f64::max) - x0, x0)
        })
        .collect();
    assert_eq!(rings.len(), 4, "{rings:?}");
    let left = rings.iter().map(|r| r.2).fold(f64::MAX, f64::min);
    for half in [left, left + 25.0] {
        let pair: Vec<_> = rings
            .iter()
            .filter(|r| r.2 >= half - 1.0 && r.2 < half + 21.0)
            .collect();
        assert_eq!(pair.len(), 2, "{rings:?}");
        let inner = pair.iter().min_by(|a, b| a.1.total_cmp(&b.1)).unwrap();
        let outer = pair.iter().max_by(|a, b| a.1.total_cmp(&b.1)).unwrap();
        assert!(
            inner.0 < outer.0,
            "the inner shape must be cut first: {rings:?}"
        );
    }
}

/// Angle at the apex (the point with the smallest y) of a closed triangle, deg.
fn apex_angle(p: &CutPath) -> f64 {
    let pts: Vec<Point> = p
        .path
        .elements()
        .iter()
        .filter_map(|e| match e {
            PathEl::MoveTo(q) | PathEl::LineTo(q) => Some(*q),
            _ => None,
        })
        .collect();
    assert!(
        p.path
            .elements()
            .iter()
            .any(|e| matches!(e, PathEl::ClosePath)),
        "a tip must be closed"
    );
    let mut distinct: Vec<Point> = Vec::new();
    for q in pts {
        if !distinct.iter().any(|d| d.distance(q) < 1e-6) {
            distinct.push(q);
        }
    }
    assert_eq!(distinct.len(), 3, "a tip is a triangle");
    let apex = *distinct.iter().min_by(|a, b| a.y.total_cmp(&b.y)).unwrap();
    let others: Vec<Point> = distinct.into_iter().filter(|q| *q != apex).collect();
    let (a, b) = (others[0] - apex, others[1] - apex);
    assert!((a.hypot() - 20.0).abs() < 1e-3 && (b.hypot() - 20.0).abs() < 1e-3);
    (a.dot(b) / (a.hypot() * b.hypot())).acos().to_degrees()
}

#[test]
fn the_square_sheet_has_eight_tips() {
    let paths = sheet_paths();
    let tips: Vec<&CutPath> = paths
        .iter()
        .filter(|p| {
            p.label
                .as_deref()
                .is_some_and(|l| l.starts_with("flatcraft-sheet-6-tip-"))
        })
        .collect();
    assert_eq!(tips.len(), 8);
    let mut boxes = Vec::new();
    for want in TIP_ANGLES {
        let label = format!("6-tip-{want}");
        let tip = labelled(&paths, &label);
        assert_eq!(tip.len(), 1, "{label}");
        let got = apex_angle(tip[0]);
        assert!((got - f64::from(want)).abs() < 0.01, "{label}: {got}");
        boxes.push(tip[0].path.bounding_box());
    }
    // Neighbours keep 10 mm.
    for (i, a) in boxes.iter().enumerate() {
        for b in &boxes[i + 1..] {
            assert!(gap(a, b) >= 10.0 - 1e-3, "{a:?} {b:?}");
        }
    }
}

/// Builds the sheet job and checks the F in device units: 20 mm tall, stem on
/// the left spanning the full height, a long top arm above a shorter middle
/// arm, both pointing to larger device x.
fn f_check(s: &Session) -> Result<(), String> {
    let result = job::build(s).map_err(|e| e.to_string())?;
    let sheet = &s.doc().document.objects[0];
    let paths = sheet.placed_paths();
    let f_index = paths
        .iter()
        .position(|p| p.label.as_deref() == Some("flatcraft-sheet-4-f"))
        .ok_or("no f-glyph path")?;
    if !result
        .job
        .listing
        .iter()
        .any(|l| l.note.contains("[flatcraft-sheet-4-f]"))
    {
        return Err("no listing note names f-glyph".into());
    }
    let plotter = s
        .profiles
        .plotter(&s.doc().document.job.plotter_id)
        .map_err(|e| e.to_string())?;
    let media = plotter
        .media
        .iter()
        .find(|m| m.id == s.doc().document.job.media_id)
        .ok_or("no media")?;
    let pts: Vec<_> = result
        .plan
        .toolpaths
        .iter()
        .filter(|t| t.source.object == sheet.id && t.source.path_index == f_index)
        .flat_map(|t| t.points.iter().map(|p| to_device(*p, &plotter, media)))
        .collect();
    if pts.len() < 10 {
        return Err("too few F points".into());
    }
    let min_x = pts.iter().map(|p| p.x).min().unwrap();
    let min_y = pts.iter().map(|p| p.y).min().unwrap();
    let max_y = pts.iter().map(|p| p.y).max().unwrap();
    let mm = |v: f64| (v * plotter.units_per_mm).round() as i32;
    if (max_y - min_y - mm(20.0)).abs() > 1 {
        return Err("F is not 20 mm tall".into());
    }
    // Arm tips: the largest x in the band of each arm.
    let band_max_x = |from_mm: f64, to_mm: f64| {
        pts.iter()
            .filter(|p| p.y >= min_y + mm(from_mm) - 1 && p.y <= min_y + mm(to_mm) + 1)
            .map(|p| p.x)
            .max()
            .unwrap()
    };
    let top_arm_x = band_max_x(0.0, 4.0);
    let mid_arm_x = band_max_x(8.0, 12.0);
    let first_y = |x: i32| pts.iter().filter(|p| p.x == x).map(|p| p.y).min().unwrap();
    // Stem on the left, the arms point right.
    if !(min_x < top_arm_x && min_x < mid_arm_x) {
        return Err("stem is not left of the arms".into());
    }
    if top_arm_x - min_x < mm(13.0) {
        return Err("top arm is not 14 mm wide".into());
    }
    if mid_arm_x - min_x < mm(10.0) || mid_arm_x >= top_arm_x {
        return Err("middle arm is not shorter than the top arm".into());
    }
    // The stem spans the full height at the left edge.
    let stem_ys: Vec<i32> = pts
        .iter()
        .filter(|p| p.x <= min_x + 1)
        .map(|p| p.y)
        .collect();
    if !(stem_ys.contains(&min_y) && stem_ys.contains(&max_y)) {
        return Err("stem does not span the full height".into());
    }
    // Top arm above the middle arm.
    if first_y(top_arm_x) >= first_y(mid_arm_x) {
        return Err("top arm is not above the middle arm".into());
    }
    Ok(())
}

#[test]
fn f_glyph_is_not_mirrored_in_device_space() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    run(&mut s, "tools.test_patterns", json!({}));
    f_check(&s).unwrap();
}

/// A session whose plotter is the file output profile with one axis mirrored.
fn mirrored_session(dir: &tempfile::TempDir, axis: &str) -> Session {
    let plotters = dir.path().join("plotters");
    std::fs::create_dir_all(&plotters).unwrap();
    std::fs::write(
        plotters.join("mirrored.toml"),
        format!(
            "id = \"mirrored\"\nname = \"Mirrored\"\ninherits = \"file-output-gpgl-cameo2\"\n[axis]\n{axis} = true\n"
        ),
    )
    .unwrap();
    let mut s = session(dir);
    run(&mut s, "job.set_plotter", json!({ "id": "mirrored" }));
    s
}

#[test]
fn f_glyph_check_fails_when_mirrored() {
    for axis in ["mirror_x", "mirror_y"] {
        let dir = tempfile::tempdir().unwrap();
        let mut s = mirrored_session(&dir, axis);
        let profile = s.profiles.plotter("mirrored").unwrap();
        assert_eq!(
            (profile.axis.mirror_x, profile.axis.mirror_y),
            (axis == "mirror_x", axis == "mirror_y")
        );
        run(&mut s, "tools.test_patterns", json!({}));
        assert!(f_check(&s).is_err(), "{axis}: the check must fail");
    }
}

fn decode_size(png: &[u8]) -> (u32, u32) {
    assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
    let img = image::load_from_memory_with_format(png, image::ImageFormat::Png).unwrap();
    (img.width(), img.height())
}

#[test]
fn preview_png_decodes() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    run(&mut s, "tools.test_patterns", json!({}));
    for (kind, max_px) in [
        (PreviewKind::Canvas, 512),
        (PreviewKind::Path, 512),
        (PreviewKind::Canvas, 64),
        (PreviewKind::Path, 777),
    ] {
        let png = render_png(&s, kind, max_px).unwrap();
        let (w, h) = decode_size(&png);
        assert_eq!(w.max(h), max_px, "{kind:?}");
        assert!(w.min(h) > 0);
    }
}

#[test]
fn preview_canvas_works_on_an_empty_document_and_path_refuses() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let png = render_png(&s, PreviewKind::Canvas, 200).unwrap();
    assert_eq!(decode_size(&png).0.max(decode_size(&png).1), 200);
    assert!(matches!(
        render_png(&s, PreviewKind::Path, 200),
        Err(CommandError::Refused(_))
    ));
}

#[test]
fn canvas_preview_draws_the_object_in_its_colour() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="100mm" viewBox="0 0 100 100"><rect x="10" y="10" width="80" height="80" fill="#ff0000"/></svg>"##;
    run(
        &mut s,
        "object.import_svg",
        json!({ "svg": svg, "name": "red" }),
    );
    let png = render_png(&s, PreviewKind::Canvas, 400).unwrap();
    let img = image::load_from_memory(&png).unwrap().to_rgba8();
    assert!(
        img.pixels()
            .any(|p| p.0[0] > 200 && p.0[1] < 80 && p.0[2] < 80),
        "no red pixel"
    );
}

/// The first travel move starts at the 0,0 of the grid. The path preview
/// marks that point and labels it "H" (home), so the dashed line that
/// leaves it is not a mystery.
#[test]
fn path_preview_labels_the_travel_from_the_origin() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="200mm" height="200mm" viewBox="0 0 200 200"><rect x="150" y="150" width="20" height="20"/></svg>"##;
    run(
        &mut s,
        "object.import_svg",
        json!({ "svg": svg, "name": "far" }),
    );
    let mat = run(&mut s, "document.state", json!({}))["mat"].clone();
    let (w, h) = (
        mat["width_mm"].as_f64().unwrap(),
        mat["height_mm"].as_f64().unwrap(),
    );
    let max_px = 1024;
    let scale = f64::from(max_px) / w.max(h);
    let ox = mat["grid"]["origin_x_mm"].as_f64().unwrap() * scale;
    let oy = mat["grid"]["origin_y_mm"].as_f64().unwrap() * scale;
    let png = render_png(&s, PreviewKind::Path, max_px).unwrap();
    let img = image::load_from_memory(&png).unwrap().to_rgba8();
    // Label pixels (the mat's contrast colour) within 30 px right of and
    // below the origin.
    let hex = mat["color"].as_str().unwrap();
    let byte = |k: usize| u8::from_str_radix(&hex[1 + 2 * k..3 + 2 * k], 16).unwrap();
    let want = flatcraft_core::colour::contrast_colour([byte(0), byte(1), byte(2)]);
    let label = (0..30u32)
        .flat_map(|dy| (0..30u32).map(move |dx| (dx, dy)))
        .filter(|&(dx, dy)| {
            let p = img.get_pixel(ox as u32 + dx, oy as u32 + dy).0;
            (0..3).all(|c| p[c].abs_diff(want[c]) <= 2)
        })
        .count();
    assert!(label > 0, "no label at the origin ({ox}, {oy})");
}

#[test]
fn preview_command_returns_base64_png() {
    use base64::Engine;
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    run(&mut s, "tools.test_patterns", json!({}));
    let r = run(
        &mut s,
        "document.preview",
        json!({ "kind": "canvas", "max_px": 300 }),
    );
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(r["png_base64"].as_str().unwrap())
        .unwrap();
    let (w, h) = decode_size(&bytes);
    assert_eq!(w.max(h), 300);
    assert_eq!(r["width"].as_u64().unwrap(), u64::from(w));
    assert_eq!(r["height"].as_u64().unwrap(), u64::from(h));
    // Default max_px is 1024.
    let r = run(&mut s, "document.preview", json!({ "kind": "path" }));
    assert_eq!(
        r["width"]
            .as_u64()
            .unwrap()
            .max(r["height"].as_u64().unwrap()),
        1024
    );
    assert!(!s.doc().undo.can_redo());
}

#[test]
fn preview_command_checks_max_px() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    for px in [63, 4097, 0] {
        let e = s
            .execute(
                "document.preview",
                json!({ "kind": "canvas", "max_px": px }),
                Origin::User,
            )
            .unwrap_err();
        assert!(matches!(e, CommandError::InvalidParams(_)), "{px}");
    }
    for px in [64, 4096] {
        run(
            &mut s,
            "document.preview",
            json!({ "kind": "canvas", "max_px": px }),
        );
    }
    let e = s
        .execute(
            "document.preview",
            json!({ "kind": "canvas", "bogus": 1 }),
            Origin::User,
        )
        .unwrap_err();
    assert!(matches!(e, CommandError::InvalidParams(_)));
    assert!(
        !registry::get("document.preview")
            .unwrap()
            .mutates_document()
    );
}

#[test]
fn test_patterns_adds_a_centred_object() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    let r = run(&mut s, "tools.test_patterns", json!({}));
    let id = r["id"].as_u64().unwrap();
    assert!(r.get("svg_path").is_none());
    let doc = &s.doc().document;
    // The sheet, and its square cut without overcut.
    assert_eq!(doc.objects.len(), 2);
    let o = &doc.objects[0];
    assert_eq!(o.id.0, id);
    assert_eq!(o.name, "Test patterns");
    // The 280 mm sheet page is centred in the cutting area (5..299.8).
    let b = o.placed_paths();
    let b = bounds(&b).unwrap();
    // Geometry spans 10..270 on the page, so on the mat 10 mm inside the centred page.
    let page_x0 = (5.0 + 299.8) / 2.0 - 140.0;
    assert!((b.x0 - (page_x0 + 10.0)).abs() < 1e-3, "{b:?}");
    assert!((b.y0 - (page_x0 + 10.0)).abs() < 1e-3, "{b:?}");
    assert!(s.doc().undo.can_undo());
}

#[test]
fn test_patterns_writes_the_svg_atomically() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    let out = tempfile::tempdir().unwrap();
    let path = out.path().join("sheet.svg");
    let r = run(
        &mut s,
        "tools.test_patterns",
        json!({ "add_to_document": false, "svg_path": path }),
    );
    assert!(r.get("id").is_none());
    assert_eq!(r["svg_path"].as_str().unwrap(), path.to_str().unwrap());
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        sheet_svg(SheetLayout::Square, SHEET_MM)
    );
    assert!(s.doc().document.objects.is_empty());
    // Only a file was written: the document is unchanged.
    assert!(!s.doc().undo.can_undo());
    assert!(!s.doc().dirty);
    let leftovers: Vec<_> = std::fs::read_dir(out.path()).unwrap().collect();
    assert_eq!(leftovers.len(), 1, "no temp file is left");
}

#[test]
fn test_patterns_refuses_agent_writes_into_the_config_dir() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    let path = dir.path().join("sheet.svg");
    let e = s
        .execute(
            "tools.test_patterns",
            json!({ "add_to_document": false, "svg_path": path }),
            Origin::Agent,
        )
        .unwrap_err();
    assert!(matches!(e, CommandError::Refused(_)), "{e}");
    assert!(!path.exists());
    // The person may.
    run(
        &mut s,
        "tools.test_patterns",
        json!({ "add_to_document": false, "svg_path": path }),
    );
    assert!(path.exists());
}

#[test]
fn test_patterns_needs_something_to_do() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    let e = s
        .execute(
            "tools.test_patterns",
            json!({ "add_to_document": false }),
            Origin::User,
        )
        .unwrap_err();
    assert!(matches!(e, CommandError::InvalidParams(_)));
}

#[test]
fn preview_draws_a_skipped_object_dimmed() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    let r = run(
        &mut s,
        "object.import_svg",
        json!({
            "svg": r##"<svg xmlns="http://www.w3.org/2000/svg" width="40mm" height="40mm" viewBox="0 0 40 40"><rect x="5" y="5" width="30" height="30" fill="none" stroke="#000" stroke-width="1"/></svg>"##,
            "name": "box"
        }),
    );
    let id = r["id"].as_u64().unwrap();
    // The ink of the object: the darkest pixel sum over the image.
    let ink = |s: &Session| -> (u64, Vec<u8>) {
        let png = render_png(s, PreviewKind::Canvas, 600).unwrap();
        let pm = tiny_skia::Pixmap::decode_png(&png).unwrap();
        let dark = pm
            .pixels()
            .iter()
            .map(|p| 3 * 255 - u64::from(p.red()) - u64::from(p.green()) - u64::from(p.blue()))
            .sum::<u64>();
        (dark, png)
    };
    let (cut_ink, cut_png) = ink(&s);
    run(
        &mut s,
        "object.set_cut",
        json!({ "ids": [id], "cut": false }),
    );
    let (skip_ink, skip_png) = ink(&s);
    assert_ne!(cut_png, skip_png);
    // Dimmed and dashed: clearly less ink than the cut object, but still drawn.
    let empty_ink = {
        run(
            &mut s,
            "object.set_visible",
            json!({ "ids": [id], "visible": false }),
        );
        ink(&s).0
    };
    assert!(skip_ink > empty_ink, "{skip_ink} {empty_ink}");
    assert!(
        skip_ink - empty_ink < (cut_ink - empty_ink) * 3 / 4,
        "{cut_ink} {skip_ink} {empty_ink}"
    );
}

#[test]
fn the_square_sheet_as_a_file_needs_no_cutting_area() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    // The plotter is gone: there is no cutting area.
    s.doc_mut().document.job.plotter_id = "gone".into();
    let out = tempfile::tempdir().unwrap();
    let path = out.path().join("sheet.svg");
    run(
        &mut s,
        "tools.test_patterns",
        json!({ "add_to_document": false, "svg_path": path }),
    );
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        sheet_svg(SheetLayout::Square, SHEET_MM)
    );
    // The strip takes its width from the cutting area, so it needs one.
    assert!(
        s.execute(
            "tools.test_patterns",
            json!({ "layout": "strip", "add_to_document": false, "svg_path": path }),
            Origin::User,
        )
        .is_err()
    );
}
