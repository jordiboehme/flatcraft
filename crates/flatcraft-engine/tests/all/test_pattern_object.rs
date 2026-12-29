//! The test pattern object: built from its tests and size, rebuilt when a
//! project opens, and its square without overcut cut without overcut.

use std::collections::BTreeSet;

use flatcraft_core::document::{CutMode, ObjectId, Source, StrokeMode};
use flatcraft_core::test_pattern::{
    LADDER_AVAILABLE, Ladder, PatternSize, PatternTest, Preset, TestPattern,
};
use flatcraft_device::ProfileStore;
use flatcraft_engine::job::{self, JobInput};
use flatcraft_engine::patterns::{self, NO_OVERCUT_LABEL, SHEET_LABEL_PREFIX, frontier};
use flatcraft_engine::prefs::Preferences;
use flatcraft_engine::session::{Origin, Session};
use kurbo::{Point, Vec2};
use serde_json::{Value, json};

fn session(dir: &tempfile::TempDir) -> Session {
    let profiles = ProfileStore::load(dir.path()).unwrap();
    flatcraft_engine::machines::Machines::seeded(Some(dir.path().join("output")))
        .save(dir.path())
        .unwrap();
    Session::new(
        profiles,
        Preferences::default(),
        false,
        dir.path().to_path_buf(),
    )
}

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, params, Origin::User)
        .unwrap_or_else(|e| panic!("{id} failed: {e}"))
}

const LADDER: Ladder = Ladder {
    start_force: 12,
    step: 2,
    count: 5,
};

fn pattern(tests: impl IntoIterator<Item = PatternTest>, size: PatternSize) -> TestPattern {
    TestPattern {
        tests: tests.into_iter().collect(),
        size,
        ladder: LADDER,
    }
}

fn everything() -> BTreeSet<PatternTest> {
    Preset::Everything.tests(LADDER_AVAILABLE)
}

/// Adds the pattern `p` with its page's top-left at `top_left`.
fn add_pattern(s: &mut Session, p: TestPattern, top_left: Point) -> u64 {
    let doc = &mut s.doc_mut().document;
    let id = doc.add(
        String::new(),
        Source::Svg {
            name: String::new(),
            bytes: std::sync::Arc::from(Vec::new()),
        },
        Vec::new(),
    );
    *doc.get_mut(id).unwrap() = patterns::object::new_object(id, p, top_left);
    id.0
}

/// The top-left of the page of object `id` on the mat.
fn page_top_left(s: &Session, id: u64) -> Point {
    let o = s.doc().document.get(ObjectId(id)).unwrap();
    o.transform.affine(o.local_bounds) * o.frame.origin()
}

/// Uses an own material like the current one (an own copy of its type)
/// with an overcut of `overcut` mm.
fn material_overcut(s: &mut Session, overcut: f64) {
    let doc = &s.doc().document;
    let m = s.resolve_step(doc, doc.job.primary()).unwrap();
    let shipped = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../materials/types")
        .join(format!("{}.toml", m.type_id));
    let text: String = std::fs::read_to_string(shipped)
        .unwrap()
        .lines()
        .map(|l| {
            if l.starts_with("id = ") {
                "id = \"own-overcut-test-0001\"".to_string()
            } else if l.starts_with("name = ") {
                "name = \"Overcut test\"".to_string()
            } else if l.starts_with("overcut_mm = ") {
                format!("overcut_mm = {overcut:?}")
            } else {
                l.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join("\n");
    let dir = s
        .config_dir
        .join(flatcraft_materials::own::OWN_DIR)
        .join("types");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("own-overcut-test-0001.toml"), text).unwrap();
    s.reload_materials();
    run(
        s,
        "job.set_material",
        json!({ "id": "own-overcut-test-0001" }),
    );
}

/// The blade-down length of the cut of the pieces of object `id` labelled
/// `label`, mm (as `tests/all/object_overcut.rs` measures).
fn cut_length(s: &Session, id: u64, label: &str) -> f64 {
    let input = JobInput::of(s).unwrap();
    let pieces = input.cut_geometry().per_object[&ObjectId(id)].clone();
    let wanted: BTreeSet<usize> = pieces
        .iter()
        .enumerate()
        .filter(|(_, p)| p.label.as_deref() == Some(label))
        .map(|(i, _)| i)
        .collect();
    assert!(!wanted.is_empty(), "no piece labelled {label}");
    let result = job::build(s).unwrap();
    result
        .plan
        .toolpaths
        .iter()
        .filter(|t| t.source.object == ObjectId(id) && wanted.contains(&t.source.path_index))
        .flat_map(|t| t.runs())
        .map(|r| {
            r.points
                .windows(2)
                .map(|w| w[0].distance(w[1]))
                .sum::<f64>()
        })
        .sum()
}

const MATERIAL_LABEL: &str = "flatcraft-sheet-7-overcut-material";

#[test]
fn the_no_overcut_square_is_cut_without_overcut() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    material_overcut(&mut s, 1.0);
    let id = add_pattern(
        &mut s,
        pattern([PatternTest::OvercutPair], PatternSize::Width(100.0)),
        Point::new(20.0, 20.0),
    );
    let zero = cut_length(&s, id, NO_OVERCUT_LABEL);
    assert!((zero - 100.0).abs() < 0.05, "{zero}");
    let with = cut_length(&s, id, MATERIAL_LABEL);
    assert!((with - 101.0).abs() < 0.05, "{with}");
}

#[test]
fn the_object_overcut_does_not_reach_the_no_overcut_square() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    material_overcut(&mut s, 1.0);
    let id = add_pattern(
        &mut s,
        pattern([PatternTest::OvercutPair], PatternSize::Width(100.0)),
        Point::new(20.0, 20.0),
    );
    run(
        &mut s,
        "object.set_cut_options",
        json!({ "ids": [id], "overcut_mm": 2.0 }),
    );
    let zero = cut_length(&s, id, NO_OVERCUT_LABEL);
    assert!((zero - 100.0).abs() < 0.05, "{zero}");
    let with = cut_length(&s, id, MATERIAL_LABEL);
    assert!((with - 102.0).abs() < 0.05, "{with}");
}

#[test]
fn open_rebuilds_from_the_pattern_not_the_bytes() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    let p = pattern(
        [PatternTest::Peel, PatternTest::OvercutPair],
        PatternSize::Width(150.0),
    );
    let id = add_pattern(&mut s, p.clone(), Point::new(30.0, 40.0));
    let path = dir.path().join("out").join("p.flatcraft");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    run(&mut s, "project.save", json!({ "path": path }));

    let other = Source::Svg {
        name: "test-pattern.svg".into(),
        bytes: std::sync::Arc::from(
            br#"<svg xmlns="http://www.w3.org/2000/svg" width="50mm" height="50mm" viewBox="0 0 50 50"><rect x="5" y="5" width="10" height="10"/></svg>"#
                .to_vec(),
        ),
    };
    flatcraft_core::project::Archive::edit(&path, |a| {
        let old = a.project["objects"][0]["source"]["Svg"]["file"]
            .as_str()
            .unwrap()
            .to_string();
        a.sources.remove(&old);
        let file = a.add_source(&other);
        assert_ne!(file, old);
        a.project["objects"][0]["source"]["Svg"]["file"] = json!(file);
    })
    .unwrap();

    let mut s2 = session(&dir);
    let r = run(&mut s2, "project.open", json!({ "path": path }));
    assert_eq!(r["warnings"], json!([]), "{r}");
    let o = s2.doc().document.get(ObjectId(id)).unwrap();
    let built = patterns::object::new_object(ObjectId(id), p.clone(), Point::ZERO);
    assert_eq!(*o.geometry, *built.geometry);
    assert_eq!(o.local_bounds, built.local_bounds);
    assert_eq!(o.frame, built.frame);
    let (svg, _) = patterns::pattern_svg(&p);
    match &o.source {
        Source::Svg { name, bytes } => {
            assert_eq!(name, "test-pattern.svg");
            assert_eq!(&bytes[..], svg.as_bytes());
        }
        Source::Raster { .. } | Source::Pdf { .. } | Source::Dxf { .. } => {
            panic!("a pattern is an SVG")
        }
    }
    let at = page_top_left(&s2, id);
    assert!((at - Point::new(30.0, 40.0)).hypot() < 1e-9, "{at:?}");
}

#[test]
fn a_saved_pattern_round_trips() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    let p = pattern(everything(), PatternSize::Height(120.0));
    let id = add_pattern(&mut s, p.clone(), Point::new(12.5, 7.25));
    let before = page_top_left(&s, id);
    let path = dir.path().join("out").join("p.flatcraft");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    run(&mut s, "project.save", json!({ "path": path }));
    let archive = flatcraft_core::project::Archive::read(&path).unwrap();
    assert_eq!(archive.project["format_version"], json!(1));

    let mut s2 = session(&dir);
    let r = run(&mut s2, "project.open", json!({ "path": path }));
    assert_eq!(r["warnings"], json!([]), "{r}");
    let o = s2.doc().document.get(ObjectId(id)).unwrap();
    assert_eq!(o.test_pattern, Some(p));
    assert_eq!(s2.doc().document.format_version, 1);
    let after = page_top_left(&s2, id);
    assert!((after - before).hypot() < 1e-9, "{before:?} {after:?}");
}

#[test]
fn build_keeps_the_top_left() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    let id = add_pattern(
        &mut s,
        pattern(everything(), PatternSize::Width(294.8)),
        Point::new(10.0, 10.0),
    );
    run(
        &mut s,
        "object.move",
        json!({ "ids": [id], "dx_mm": 17.5, "dy_mm": 3.25 }),
    );
    let before = page_top_left(&s, id);
    assert!(
        (before - Point::new(27.5, 13.25)).hypot() < 1e-9,
        "{before:?}"
    );
    let o = s.doc_mut().document.get_mut(ObjectId(id)).unwrap();
    let l = patterns::object::build(o, pattern(everything(), PatternSize::Width(150.0)));
    assert_eq!(l.page.x, 150.0);
    let o = s.doc().document.get(ObjectId(id)).unwrap();
    assert_eq!(o.frame.size().to_vec2(), l.page);
    let after = page_top_left(&s, id);
    assert!((after - before).hypot() < 1e-9, "{before:?} {after:?}");
}

#[test]
fn build_fixes_the_cut_and_the_placement() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    let id = add_pattern(
        &mut s,
        pattern([PatternTest::Peel], PatternSize::Width(80.0)),
        Point::new(10.0, 10.0),
    );
    let o = s.doc_mut().document.get_mut(ObjectId(id)).unwrap();
    assert_eq!(o.name, patterns::PATTERN_NAME);
    o.cut.mode = CutMode::MergedOutline;
    o.cut.strokes = StrokeMode::Outline;
    o.cut.auto_threshold_mm = Some(1.0);
    o.cut.overcut_mm = Some(1.5);
    o.transform.scale_x = 2.0;
    o.transform.scale_y = 0.5;
    o.transform.rotation_deg = 30.0;
    o.transform.mirror = true;
    o.link_group = Some(flatcraft_core::document::GroupId(4));
    patterns::object::build(o, pattern([PatternTest::Peel], PatternSize::Width(80.0)));
    assert_eq!(o.cut.mode, CutMode::AllLines);
    assert_eq!(o.cut.strokes, StrokeMode::Auto);
    assert_eq!(o.cut.auto_threshold_mm, None);
    // The overcut stays the person's.
    assert_eq!(o.cut.overcut_mm, Some(1.5));
    assert_eq!(
        (
            o.transform.scale_x,
            o.transform.scale_y,
            o.transform.rotation_deg,
            o.transform.mirror
        ),
        (1.0, 1.0, 0.0, false)
    );
    assert_eq!(o.link_group, None);
}

#[test]
fn switching_tests_keeps_the_side_that_was_set() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    let id = add_pattern(
        &mut s,
        pattern(everything(), PatternSize::Height(120.0)),
        Point::new(10.0, 10.0),
    );
    let o = s.doc_mut().document.get_mut(ObjectId(id)).unwrap();
    let peel = pattern([PatternTest::Peel], PatternSize::Height(120.0));
    let l = patterns::object::build(o, peel.clone());
    assert_eq!(
        o.test_pattern.as_ref().unwrap().size,
        PatternSize::Height(120.0)
    );
    let f = frontier(&peel.tests, &peel.ladder);
    assert_eq!(l.page.x, f.for_height(120.0).page.x);
    assert_eq!(o.frame.width(), l.page.x);

    let l = patterns::object::build(o, pattern([PatternTest::Peel], PatternSize::Height(5.0)));
    assert_eq!(l.page.y, f.min_height());
    assert_eq!(o.frame.height(), f.min_height());
}

#[test]
fn all_lines_keeps_every_label() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    let id = add_pattern(
        &mut s,
        pattern(everything(), PatternSize::Width(294.8)),
        Point::new(10.0, 10.0),
    );
    let input = JobInput::of(&s).unwrap();
    let pieces = input.cut_geometry().per_object[&ObjectId(id)].clone();
    assert!(!pieces.is_empty());
    for p in pieces.iter() {
        assert!(p.source.is_some(), "{:?}", p.label);
        assert!(
            p.label
                .as_deref()
                .is_some_and(|l| l.starts_with(SHEET_LABEL_PREFIX)),
            "{:?}",
            p.label
        );
    }
}

#[test]
fn document_state_lists_a_pattern() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    let p = pattern([PatternTest::Peel], PatternSize::Width(80.0));
    let id = add_pattern(&mut s, p.clone(), Point::new(10.0, 10.0));
    let state = run(&mut s, "document.state", json!({}));
    let o = state["objects"]
        .as_array()
        .unwrap()
        .iter()
        .find(|o| o["id"] == json!(id))
        .unwrap()
        .clone();
    assert_eq!(o["kind"], json!("test_pattern"));
    let f = frontier(&p.tests, &p.ladder);
    let page: Vec2 = patterns::layout(&p).page;
    assert_eq!(
        o["test_pattern"],
        json!({
            "tests": ["peel"],
            "size": { "width_mm": 80.0 },
            "width_mm": page.x,
            "height_mm": page.y,
            "min_width_mm": f.min_width(),
            "min_height_mm": f.min_height(),
            "ladder": { "start_force": 12, "step": 2, "count": 5 },
        })
    );
}

#[test]
fn open_puts_back_what_a_pattern_always_is() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    material_overcut(&mut s, 1.0);
    let id = add_pattern(
        &mut s,
        pattern([PatternTest::OvercutPair], PatternSize::Width(100.0)),
        Point::new(20.0, 20.0),
    );
    {
        let o = s.doc_mut().document.get_mut(ObjectId(id)).unwrap();
        o.cut.mode = CutMode::MergedOutline;
        o.cut.strokes = StrokeMode::Outline;
        o.cut.auto_threshold_mm = Some(1.0);
        o.transform.scale_x = 1.5;
        o.transform.scale_y = 0.75;
        o.transform.rotation_deg = 30.0;
        o.transform.mirror = true;
        o.link_group = Some(flatcraft_core::document::GroupId(7));
    }
    let path = dir.path().join("out").join("p.flatcraft");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    run(&mut s, "project.save", json!({ "path": path }));

    let mut s2 = session(&dir);
    material_overcut(&mut s2, 1.0);
    run(&mut s2, "project.open", json!({ "path": path }));
    run(
        &mut s2,
        "job.set_material",
        json!({ "id": "own-overcut-test-0001" }),
    );
    let o = s2.doc().document.get(ObjectId(id)).unwrap();
    assert_eq!(o.cut.mode, CutMode::AllLines);
    assert_eq!(o.cut.strokes, StrokeMode::Auto);
    assert_eq!(o.cut.auto_threshold_mm, None);
    assert_eq!(
        (
            o.transform.scale_x,
            o.transform.scale_y,
            o.transform.rotation_deg,
            o.transform.mirror
        ),
        (1.0, 1.0, 0.0, false)
    );
    assert_eq!(o.link_group, None);
    assert!(o.placement_is_valid());
    let zero = cut_length(&s2, id, NO_OVERCUT_LABEL);
    assert!((zero - 100.0).abs() < 0.05, "{zero}");
    let with = cut_length(&s2, id, MATERIAL_LABEL);
    assert!((with - 101.0).abs() < 0.05, "{with}");
}

#[test]
fn a_document_without_a_pattern_has_no_piece_overcuts() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="200mm" height="200mm" viewBox="0 0 200 200"><g id="flatcraft-sheet-7-overcut-0"><rect x="20" y="20" width="25" height="25"/></g></svg>"#;
    run(
        &mut s,
        "object.import_svg",
        json!({ "svg": svg, "name": "a" }),
    );
    let input = JobInput::of(&s).unwrap();
    assert!(input.piece_overcuts().is_empty());
}

#[test]
fn a_pattern_later_in_a_link_group_is_rebuilt_on_open() {
    // A hand-edited file: a plain object first in link group 7, then a
    // pattern in the same group with the plain object's source. The
    // pattern is rebuilt from its tests and never takes the group's
    // geometry.
    // The guard in `rebuild_loaded` is defensive: `test_pattern` is a
    // shared field, so `unlink_mismatched` already splits the pattern from
    // the group on load, and this test passes without the guard too.
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="50mm" height="50mm" viewBox="0 0 50 50"><rect x="5" y="5" width="10" height="10"/></svg>"#;
    let plain = run(
        &mut s,
        "object.import_svg",
        json!({ "svg": svg, "name": "plain" }),
    )["id"]
        .as_u64()
        .unwrap();
    let p = pattern(
        [PatternTest::Peel, PatternTest::Mirror],
        PatternSize::Width(150.0),
    );
    let id = add_pattern(&mut s, p.clone(), Point::new(30.0, 120.0));
    let shared = s.doc().document.get(ObjectId(plain)).unwrap().clone();
    {
        let doc = &mut s.doc_mut().document;
        doc.get_mut(ObjectId(plain)).unwrap().link_group =
            Some(flatcraft_core::document::GroupId(7));
        let o = doc.get_mut(ObjectId(id)).unwrap();
        o.link_group = Some(flatcraft_core::document::GroupId(7));
        // The group's shared fields, as a linked copy has them, and its
        // own turn.
        o.take_shared(&shared);
        o.transform.rotation_deg = 30.0;
    }
    let path = dir.path().join("out").join("p.flatcraft");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    run(&mut s, "project.save", json!({ "path": path }));
    // Then the hand edit makes the second member a pattern.
    flatcraft_core::project::Archive::edit(&path, |a| {
        let objects = a.project["objects"].as_array_mut().unwrap();
        let o = objects.iter_mut().find(|o| o["id"] == json!(id)).unwrap();
        assert_eq!(o["link_group"], json!(7));
        o["test_pattern"] = serde_json::to_value(&p).unwrap();
    })
    .unwrap();

    let mut s2 = session(&dir);
    run(&mut s2, "project.open", json!({ "path": path }));
    let o = s2.doc().document.get(ObjectId(id)).unwrap();
    let built = patterns::object::new_object(ObjectId(id), p.clone(), Point::ZERO);
    assert_eq!(*o.geometry, *built.geometry);
    assert_eq!(o.frame, built.frame);
    assert_eq!(o.test_pattern, Some(p));
    assert_eq!(o.cut.mode, CutMode::AllLines);
    assert_eq!(o.transform.rotation_deg, 0.0);
    assert_eq!(o.link_group, None);
    // The plain object keeps its own shape.
    let plain_o = s2.doc().document.get(ObjectId(plain)).unwrap();
    assert_eq!(*plain_o.geometry, *shared.geometry);
}
