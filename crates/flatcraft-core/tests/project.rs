use flatcraft_core::document::{Document, JobSettings, Source, TraceSettings};
use flatcraft_core::geometry::{CutPath, Paint, bounds};
use flatcraft_core::project::{self, Archive, ProjectError};
use flatcraft_core::undo::UndoStack;
use kurbo::{BezPath, Point, Rect};

fn square(s: f64) -> CutPath {
    let mut path = BezPath::new();
    path.move_to(Point::new(0.0, 0.0));
    path.line_to(Point::new(s, 0.0));
    path.line_to(Point::new(s, s));
    path.line_to(Point::new(0.0, s));
    path.close_path();
    CutPath {
        path,
        color: None,
        label: Some("sq".into()),
        paint: Paint::default(),
    }
}

fn job() -> JobSettings {
    {
        let mut j = JobSettings::single("cameo2", "cardstock-light", "a4");
        j.primary_mut().speed = Some(5);
        j.primary_mut().passes = Some(2);
        j
    }
}

#[test]
fn roundtrip_keeps_sources_and_transforms() {
    let mut doc = Document::new(job());
    let a = doc.add(
        "one".into(),
        Source::Svg {
            name: "one.svg".into(),
            bytes: b"<svg/>".to_vec().into(),
        },
        vec![square(10.0)],
    );
    let b = doc.add(
        "two".into(),
        Source::Raster {
            name: "two.png".into(),
            bytes: vec![0, 1, 2, 255].into(),
            trace: TraceSettings {
                threshold: Some(100),
                ..TraceSettings::default()
            },
        },
        vec![],
    );
    doc.get_mut(a).unwrap().transform.rotation_deg = 33.0;
    doc.get_mut(b).unwrap().transform.center_mm = Point::new(12.0, 34.0);

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("p.flatcraft");
    project::save(&doc, &path).unwrap();
    assert!(!dir.path().join("p.flatcraft.tmp").exists());
    let loaded = project::load(&path).unwrap();

    assert_eq!(loaded.job, doc.job);
    assert_eq!(loaded.objects.len(), 2);
    for (x, y) in loaded.objects.iter().zip(&doc.objects) {
        assert_eq!(x.source, y.source);
        assert_eq!(x.transform, y.transform);
        assert_eq!(x.name, y.name);
        assert!(x.geometry.is_empty());
    }
    assert_eq!(loaded.next_id, doc.next_id);
}

/// The cross-object cut modes are part of format version 1: they are
/// written by name and read back, and the file stays version 1.
#[test]
fn the_cross_object_cut_modes_round_trip_in_version_1() {
    use flatcraft_core::document::CutMode;
    let mut doc = Document::new(job());
    let modes = [
        CutMode::AllLines,
        CutMode::ObjectOutlines,
        CutMode::MergedOutline,
        CutMode::VisibleOutline,
    ];
    let ids: Vec<_> = modes
        .iter()
        .map(|m| {
            let id = doc.add(
                m.key().into(),
                Source::Svg {
                    name: "one.svg".into(),
                    bytes: b"<svg/>".to_vec().into(),
                },
                vec![square(10.0)],
            );
            doc.get_mut(id).unwrap().cut.mode = *m;
            id
        })
        .collect();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("p.flatcraft");
    project::save(&doc, &path).unwrap();
    let text = project_text(&path);
    assert!(text.contains("\"merged_outline\"") && text.contains("\"visible_outline\""));
    let json: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(json["format_version"], 1);
    let loaded = project::load(&path).unwrap();
    assert_eq!(loaded.format_version, 1);
    for (id, m) in ids.iter().zip(modes) {
        assert_eq!(loaded.get(*id).unwrap().cut.mode, m);
    }
}

#[test]
fn newer_format_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("p.flatcraft");
    write_project(&path, r#"{"format_version": 3, "objects": []}"#);
    match project::load(&path) {
        Err(e @ ProjectError::NewerFormat { found, supported }) => {
            assert_eq!((found, supported), (3, 2));
            assert!(e.to_string().contains("newer FlatCraft"), "{e}");
        }
        other => panic!("unexpected {other:?}"),
    }
}

#[test]
fn unknown_fields_are_tolerated() {
    let mut doc = Document::new(job());
    doc.add(
        "x".into(),
        Source::Svg {
            name: "x.svg".into(),
            bytes: Vec::new().into(),
        },
        vec![],
    );
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("p.flatcraft");
    project::save(&doc, &path).unwrap();
    let mut archive = Archive::read(&path).unwrap();
    archive.project["future_field"] = serde_json::json!(1);
    archive.write(&path).unwrap();
    assert_eq!(project::load(&path).unwrap().objects.len(), 1);
}

#[test]
fn undo_redo_cycle() {
    let mut s = UndoStack::new(100);
    s.record("a");
    s.record("b");
    assert_eq!(s.undo("c"), Some("b"));
    assert_eq!(s.undo("b"), Some("a"));
    assert_eq!(s.undo("a"), None);
    assert_eq!(s.redo("a"), Some("b"));
    s.record("x");
    assert!(!s.can_redo());
    assert!(s.can_undo());
}

#[test]
fn undo_len_counts_steps() {
    let mut s = UndoStack::new(2);
    assert_eq!(s.undo_len(), 0);
    s.record(1);
    s.record(2);
    s.record(3);
    assert_eq!(s.undo_len(), 2);
    s.undo(4);
    assert_eq!(s.undo_len(), 1);
}

#[test]
fn undo_limit_drops_oldest() {
    let mut s = UndoStack::new(2);
    s.record(1);
    s.record(2);
    s.record(3);
    assert_eq!(s.undo(4), Some(3));
    assert_eq!(s.undo(3), Some(2));
    assert_eq!(s.undo(2), None);
}

#[test]
fn placed_paths_apply_transform() {
    let mut doc = Document::new(job());
    let id = doc.add(
        "sq".into(),
        Source::Svg {
            name: "sq.svg".into(),
            bytes: Vec::new().into(),
        },
        vec![square(10.0)],
    );
    let obj = doc.get_mut(id).unwrap();
    obj.transform.center_mm = Point::new(50.0, 50.0);
    let placed = obj.placed_paths();
    assert_eq!(bounds(&placed), Some(Rect::new(45.0, 45.0, 55.0, 55.0)));
    assert_eq!(placed[0].label.as_deref(), Some("sq"));
}

#[test]
fn load_clamps_next_id() {
    let mut doc = Document::new(job());
    let svg = || Source::Svg {
        name: "x.svg".into(),
        bytes: Vec::new().into(),
    };
    doc.add("a".into(), svg(), vec![]);
    doc.add("b".into(), svg(), vec![]);
    doc.objects[0].id = flatcraft_core::document::ObjectId(5);
    doc.objects[1].id = flatcraft_core::document::ObjectId(7);
    doc.next_id = 1;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("p.flatcraft");
    project::save(&doc, &path).unwrap();
    let mut loaded = project::load(&path).unwrap();
    assert_eq!(loaded.format_version, project::BASE_FORMAT_VERSION);
    assert_eq!(
        loaded.add("c".into(), svg(), vec![]),
        flatcraft_core::document::ObjectId(8)
    );
}

#[test]
fn ids_stay_unique_after_remove() {
    let mut doc = Document::new(job());
    let svg = || Source::Svg {
        name: "x.svg".into(),
        bytes: Vec::new().into(),
    };
    doc.add("a".into(), svg(), vec![]);
    let second = doc.add("b".into(), svg(), vec![]);
    doc.remove(second);
    let third = doc.add("c".into(), svg(), vec![]);
    assert_eq!(third, flatcraft_core::document::ObjectId(3));
}

#[test]
fn old_project_without_cut_options_loads_defaults() {
    // A format 1 project written before cut options existed.
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("old.flatcraft");
    write_project(&path, &project_with(OLD_OBJECT));
    let doc = project::load(&path).unwrap();
    let cut = doc.objects[0].cut;
    assert_eq!(cut, flatcraft_core::document::CutOptions::default());
    assert_eq!(cut.mode, flatcraft_core::document::CutMode::ObjectOutlines);
    assert_eq!(cut.strokes, flatcraft_core::document::StrokeMode::Auto);
    // The threshold follows the blade of the job's plotter.
    assert_eq!(cut.auto_threshold_mm, None);
}

#[test]
fn old_project_without_strategy_loads_quality_and_strategy_roundtrips() {
    use flatcraft_core::document::CutStrategy;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("old.flatcraft");
    write_project(&path, &project_with(OLD_OBJECT));
    let mut doc = project::load(&path).unwrap();
    assert_eq!(doc.job.primary().strategy, CutStrategy::Quality);
    doc.job.primary_mut().strategy = CutStrategy::OutlinesLast;
    project::save(&doc, &path).unwrap();
    assert!(project_text(&path).contains(r#""outlines_last""#));
    assert_eq!(
        project::load(&path).unwrap().job.primary().strategy,
        CutStrategy::OutlinesLast
    );
}

// ---------------------------------------------------------------- source links

const OLD_OBJECT: &str = r#"{"id":1,"name":"x","source":{"Svg":{"name":"x.svg","file":"EMPTY_SVG"}},"transform":{"center_mm":{"x":10.0,"y":20.0},"scale_x":1.0,"scale_y":1.0,"rotation_deg":0.0,"mirror":false},"visible":true}"#;

/// The file name of an empty SVG source in an archive.
fn empty_svg() -> String {
    project::source_file(&Source::Svg {
        name: "x.svg".into(),
        bytes: Vec::new().into(),
    })
}

/// Writes `json` (with `EMPTY_SVG` standing for [`empty_svg`]) as the
/// project.json of an archive that holds an empty SVG source.
fn write_project(path: &std::path::Path, json: &str) {
    let name = empty_svg();
    let project = serde_json::from_str(&json.replace("EMPTY_SVG", &name)).unwrap();
    let mut sources = std::collections::BTreeMap::new();
    sources.insert(name, std::sync::Arc::<[u8]>::from(Vec::new()));
    Archive {
        project,
        sources,
        thumbnail: None,
    }
    .write(path)
    .unwrap();
}

/// The project.json text of a saved project.
fn project_text(path: &std::path::Path) -> String {
    serde_json::to_string_pretty(&Archive::read(path).unwrap().project).unwrap()
}

fn project_with(object: &str) -> String {
    format!(
        r#"{{"format_version":1,"objects":[{object}],"job":{{"plotter_id":"cameo2","media_id":"a4","steps":[{{"id":1,"name":"Step 1","material_id":"cardstock-light","speed":null,"force":null,"passes":null}}]}},"next_id":2}}"#
    )
}

#[test]
fn old_projects_without_link_still_load() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("old.flatcraft");
    write_project(&path, &project_with(OLD_OBJECT));
    let doc = project::load(&path).unwrap();
    assert_eq!(doc.objects[0].link, None);
    assert_eq!(doc.format_version, 1);
    // Saving an unlinked object writes no link field.
    project::save(&doc, &path).unwrap();
    assert!(!project_text(&path).contains("\"link\""));
}

#[test]
fn link_roundtrips_and_a_broken_link_loads_as_none() {
    use flatcraft_core::document::SourceLink;
    let mut doc = Document::new(job());
    let id = doc.add(
        "one".into(),
        Source::Svg {
            name: "one".into(),
            bytes: b"<svg/>".to_vec().into(),
        },
        vec![square(10.0)],
    );
    let link = SourceLink {
        path: "/tmp/art/one.svg".into(),
        relative: Some("art/one.svg".into()),
        sha256: "ab".repeat(32),
        modified: Some("2026-11-24T10:00:00.000000000Z".into()),
        anchor_dir: None,
    };
    doc.get_mut(id).unwrap().link = Some(link.clone());
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("p.flatcraft");
    project::save(&doc, &path).unwrap();
    assert_eq!(project::load(&path).unwrap().objects[0].link, Some(link));

    // A link of the wrong shape never stops the project from opening.
    let broken = OLD_OBJECT.replace(r#""visible":true"#, r#""visible":true,"link":{"path":7}"#);
    write_project(&path, &project_with(&broken));
    let doc = project::load(&path).unwrap();
    assert_eq!(doc.objects[0].link, None);
}

#[test]
fn anchored_geometry_keeps_the_frame_on_the_mat() {
    let mut doc = Document::new(job());
    let id = doc.add(
        "sq".into(),
        Source::Svg {
            name: "sq".into(),
            bytes: Vec::new().into(),
        },
        vec![square(10.0)],
    );
    let o = doc.get_mut(id).unwrap();
    o.frame = Rect::new(0.0, 0.0, 100.0, 100.0);
    o.transform.center_mm = Point::new(80.0, 60.0);
    o.transform.rotation_deg = 30.0;
    o.transform.scale_x = 1.5;
    o.transform.mirror = true;
    let before = o.transform.affine(o.local_bounds) * Point::new(10.0, 10.0);
    // The same square plus a new shape far away: the local bounds change.
    let mut far = square(5.0);
    far.path
        .apply_affine(kurbo::Affine::translate((90.0, 90.0)));
    o.set_geometry_anchored(vec![square(10.0), far], Rect::new(0.0, 0.0, 100.0, 100.0));
    let after = o.transform.affine(o.local_bounds) * Point::new(10.0, 10.0);
    assert!((after - before).hypot() < 1e-9, "{before:?} {after:?}");
    assert_eq!(
        (
            o.transform.scale_x,
            o.transform.rotation_deg,
            o.transform.mirror
        ),
        (1.5, 30.0, true)
    );
    assert_eq!(o.anchor_frame(), Rect::new(0.0, 0.0, 100.0, 100.0));
    o.frame = Rect::ZERO;
    assert_eq!(o.anchor_frame(), o.local_bounds);
}

#[test]
fn undo_snapshots_share_the_source_bytes() {
    let mut doc = Document::new(job());
    doc.add(
        "big".into(),
        Source::Svg {
            name: "big.svg".into(),
            bytes: vec![7u8; 4096].into(),
        },
        vec![square(10.0)],
    );
    let mut undo = UndoStack::new(10);
    undo.record(doc.clone());
    let snapshot = undo.undo(doc.clone()).unwrap();
    let bytes = |d: &Document| match &d.objects[0].source {
        Source::Svg { bytes, .. }
        | Source::Raster { bytes, .. }
        | Source::Pdf { bytes, .. }
        | Source::Dxf { bytes, .. } => bytes.clone(),
    };
    assert!(std::sync::Arc::ptr_eq(&bytes(&doc), &bytes(&snapshot)));
}

#[test]
fn source_bytes_round_trip_byte_identically() {
    let mut doc = Document::new(job());
    doc.add(
        "one".into(),
        Source::Raster {
            name: "one.png".into(),
            bytes: (0..=255u8).collect::<Vec<_>>().into(),
            trace: TraceSettings::default(),
        },
        vec![],
    );
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("p.flatcraft");
    project::save(&doc, &path).unwrap();
    let first = std::fs::read(&path).unwrap();
    // The bytes are stored as their own file in the archive.
    let archive = Archive::read(&path).unwrap();
    let file = archive.project["objects"][0]["source"]["Raster"]["file"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(
        &archive.sources[&file][..],
        &(0..=255u8).collect::<Vec<_>>()[..]
    );
    let loaded = project::load(&path).unwrap();
    assert_eq!(loaded.objects[0].source, doc.objects[0].source);
    let again = dir.path().join("q.flatcraft");
    project::save(&loaded, &again).unwrap();
    assert_eq!(std::fs::read(&again).unwrap(), first);
}

// ---------------------------------------------------------------- skip cutting

#[test]
fn old_project_loads_as_cut_and_saves_without_the_flag() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("old.flatcraft");
    write_project(&path, &project_with(OLD_OBJECT));
    let mut doc = project::load(&path).unwrap();
    assert!(doc.objects[0].cut_enabled);
    assert_eq!(doc.format_version, 1);
    project::save(&doc, &path).unwrap();
    let text = project_text(&path);
    assert!(!text.contains("cut_enabled"), "{text}");
    assert!(text.contains("\"format_version\": 1"), "{text}");

    // A skipped object keeps its flag through a save, and format 1 stays.
    doc.objects[0].cut_enabled = false;
    project::save(&doc, &path).unwrap();
    let text = project_text(&path);
    assert!(text.contains("\"cut_enabled\": false"), "{text}");
    assert!(text.contains("\"format_version\": 1"), "{text}");
    assert!(!project::load(&path).unwrap().objects[0].cut_enabled);
}

#[test]
fn description_and_notes_round_trip_in_the_project_file() {
    let mut doc = Document::new(job());
    doc.description = "Birthday card for Oma".into();
    doc.notes = "Use the blue mat.\nCardstock face down.".into();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("p.flatcraft");
    project::save(&doc, &path).unwrap();
    let json = Archive::read(&path).unwrap().project;
    assert_eq!(json["description"], "Birthday card for Oma");
    assert_eq!(json["notes"], "Use the blue mat.\nCardstock face down.");
    let loaded = project::load(&path).unwrap();
    assert_eq!(loaded.description, doc.description);
    assert_eq!(loaded.notes, doc.notes);
    assert_eq!(loaded.format_version, project::BASE_FORMAT_VERSION);
}

#[test]
fn empty_notes_are_not_written_and_old_files_load_without_them() {
    let doc = Document::new(job());
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("p.flatcraft");
    project::save(&doc, &path).unwrap();
    let text = project_text(&path);
    assert!(!text.contains("description"), "{text}");
    assert!(!text.contains("notes"), "{text}");

    write_project(
        &path,
        r#"{"format_version":1,"objects":[],"job":{"plotter_id":"cameo2","media_id":"a4","steps":[{"id":1,"name":"Step 1","material_id":"cardstock-light","speed":null,"force":null,"passes":null}]},"next_id":1}"#,
    );
    let loaded = project::load(&path).unwrap();
    assert_eq!(loaded.description, "");
    assert_eq!(loaded.notes, "");
}

#[test]
fn an_older_build_ignores_the_notes() {
    /// The shape of project.json before notes, as an older build reads it.
    #[derive(serde::Deserialize)]
    #[allow(
        dead_code,
        reason = "the fields are only deserialized, as an older build does"
    )]
    struct OldDocument {
        format_version: u32,
        objects: Vec<serde_json::Value>,
        job: JobSettings,
        next_id: u64,
    }
    let mut doc = Document::new(job());
    doc.description = "Labels".into();
    doc.notes = "Weed slowly.".into();
    let value = project::to_value(&doc).unwrap();
    let old: OldDocument = serde_json::from_value(value).unwrap();
    assert_eq!(old.format_version, 1);
    assert_eq!(old.job, doc.job);
}

#[test]
fn the_description_is_read_without_the_sources() {
    let mut doc = Document::new(job());
    doc.description = "Window star for the kitchen".into();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("p.flatcraft");
    project::save(&doc, &path).unwrap();
    assert_eq!(
        project::read_description(&path).unwrap(),
        "Window star for the kitchen"
    );
    project::save(&Document::new(job()), &path).unwrap();
    assert_eq!(project::read_description(&path).unwrap(), "");
    std::fs::write(&path, b"not a zip").unwrap();
    assert!(project::read_description(&path).is_err());
}

/// Floats are read back exactly as they were written: a project round trip
/// of awkward values (full 17-digit mantissas, tiny and large magnitudes)
/// gives the same bits (serde_json's float_roundtrip).
#[test]
fn awkward_floats_round_trip_exactly() {
    let mut doc = Document::new(job());
    let mut values = Vec::new();
    for i in 0..400u32 {
        let id = doc.add(
            format!("o{i}"),
            Source::Svg {
                name: "o.svg".into(),
                bytes: b"<svg/>".to_vec().into(),
            },
            vec![square(10.0)],
        );
        let f = f64::from(i);
        // Full mantissas over many magnitudes, all inside the sane ranges.
        let x = (f * 0.731_058_578_630_004_9).sin() * 10f64.powi(i32::try_from(i % 6).unwrap() - 3);
        let y = (f * std::f64::consts::GOLDEN_RATIO).cos() * 123.456_789_012_345_67;
        let t = &mut doc.get_mut(id).unwrap().transform;
        t.center_mm = Point::new(x * 400.0, y);
        t.rotation_deg = (f * 0.123_456_789_012_345_67).sin() * 179.999_999_999_999_97;
        t.scale_x = 1.0 + (f * std::f64::consts::E).sin() * 0.999_999_999_999;
        t.scale_y = 1.0 / 3.0 + f * 1e-13;
        values.push(*t);
    }
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("floats.flatcraft");
    project::save(&doc, &path).unwrap();
    let loaded = project::load(&path).unwrap();
    for (o, want) in loaded.objects.iter().zip(&values) {
        let got = &o.transform;
        let bits = |t: &flatcraft_core::transform::Transform| {
            [
                t.center_mm.x,
                t.center_mm.y,
                t.rotation_deg,
                t.scale_x,
                t.scale_y,
            ]
            .map(f64::to_bits)
        };
        assert_eq!(bits(got), bits(want), "{}", o.name);
    }
}

fn text_object(doc: &mut Document, name: &str) -> flatcraft_core::document::ObjectId {
    use flatcraft_core::text::{FontId, new_text};
    let id = doc.add(
        name.into(),
        Source::Svg {
            name: "text.svg".into(),
            bytes: b"<svg/>".to_vec().into(),
        },
        vec![square(10.0)],
    );
    let font = FontId {
        postscript_name: "IBMPlexSans-SmBld".into(),
        family: "IBM Plex Sans".into(),
        style: "SemiBold".into(),
        weight: 600,
        italic: false,
        stretch: 5,
        coords: Vec::new(),
    };
    doc.get_mut(id).unwrap().text = Some(new_text("Hi".into(), font, 10.0));
    id
}

#[test]
fn a_broken_text_is_refused_on_open() {
    let mut doc = Document::new(job());
    let id = text_object(&mut doc, "Hi");
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("text.flatcraft");
    project::save(&doc, &path).unwrap();
    project::load(&path).unwrap();

    doc.get_mut(id).unwrap().text.as_mut().unwrap().size_mm = 0.0;
    project::save(&doc, &path).unwrap();
    let err = project::load(&path).unwrap_err();
    assert!(matches!(err, ProjectError::BadText { .. }), "{err:?}");
    assert_eq!(
        err.to_string(),
        "The project file is not valid: the text 'Hi' has a size of 0 mm. It must be 1 to 500 mm."
    );
}

#[test]
fn linked_texts_share_their_text_in_the_file() {
    use flatcraft_core::document::GroupId;
    let mut doc = Document::new(job());
    let a = text_object(&mut doc, "Hi");
    let b = text_object(&mut doc, "Hi 2");
    let source = doc.get(a).unwrap().source.clone();
    for id in [a, b] {
        let o = doc.get_mut(id).unwrap();
        o.source = source.clone();
        o.link_group = Some(GroupId(1));
    }
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("linked.flatcraft");
    project::save(&doc, &path).unwrap();

    let json = Archive::read(&path).unwrap().project;
    let objects = json["objects"].as_array().unwrap();
    assert!(objects.iter().all(|o| o.get("text").is_none()), "{json}");
    assert_eq!(json["link_groups"][0]["text"]["string"], "Hi");
    assert_eq!(project_text(&path).matches("\"text\":").count(), 1);

    let loaded = project::load(&path).unwrap();
    let want = doc.get(a).unwrap().text.clone();
    assert!(want.is_some());
    for id in [a, b] {
        let o = loaded.get(id).unwrap();
        assert_eq!(o.link_group, Some(GroupId(1)), "{}", o.name);
        assert_eq!(o.text, want, "{}", o.name);
    }
}

fn two_step_archive() -> (
    Archive,
    flatcraft_core::document::ObjectId,
    flatcraft_core::document::ObjectId,
) {
    use flatcraft_core::document::{Projection, Step, StepId};
    let mut doc = Document::new(job());
    doc.job
        .steps
        .push(Step::new(StepId(2), "Step 2", "cardstock-light"));
    let a = doc.add(
        "a".into(),
        Source::Svg {
            name: "a.svg".into(),
            bytes: b"<svg/>".to_vec().into(),
        },
        vec![square(10.0)],
    );
    let b = doc.add(
        "b".into(),
        Source::Svg {
            name: "a.svg".into(),
            bytes: b"<svg/>".to_vec().into(),
        },
        vec![square(10.0)],
    );
    doc.get_mut(b).unwrap().step = StepId(2);
    doc.get_mut(b).unwrap().projection = Some(Projection { source: a });
    (project::to_archive(&doc, None).unwrap(), a, b)
}

fn object_json(archive: &mut Archive, index: usize) -> &mut serde_json::Value {
    &mut archive.project["objects"][index]
}

#[test]
fn a_projection_in_its_sources_step_is_refused() {
    let (mut archive, _, _) = two_step_archive();
    object_json(&mut archive, 1)["step"] = serde_json::json!(1);
    let e = project::load_archive(archive).unwrap_err();
    assert_eq!(
        e.to_string(),
        "The project file is not valid: 'b' is a projection in the same step as its original."
    );
}

#[test]
fn a_projected_group_in_its_sources_step_is_refused() {
    use flatcraft_core::document::{Projection, Step, StepId};
    let mut doc = Document::new(job());
    doc.job
        .steps
        .push(Step::new(StepId(2), "Step 2", "cardstock-light"));
    let add = |doc: &mut Document, name: &str| {
        doc.add(
            name.into(),
            Source::Svg {
                name: "a.svg".into(),
                bytes: b"<svg/>".to_vec().into(),
            },
            vec![square(10.0)],
        )
    };
    let a = add(&mut doc, "a");
    let a2 = add(&mut doc, "a2");
    let c = add(&mut doc, "c");
    let c2 = add(&mut doc, "c2");
    let source = doc.group(&[a, a2], "Letters".into());
    let copy = doc.group(&[c, c2], "Copy".into());
    // Its members are plain objects in step 2: only the group is wrong.
    for id in [c, c2] {
        doc.get_mut(id).unwrap().step = StepId(2);
    }
    doc.groups
        .iter_mut()
        .find(|g| g.id == copy)
        .unwrap()
        .projection = Some(Projection { source });
    project::load_archive(project::to_archive(&doc, None).unwrap()).unwrap();
    // The same group in its source's step is refused.
    for id in [c, c2] {
        doc.get_mut(id).unwrap().step = StepId(1);
    }
    let e = project::load_archive(project::to_archive(&doc, None).unwrap()).unwrap_err();
    assert_eq!(
        e.to_string(),
        "The project file is not valid: 'Copy' is a projection in the same step as its original."
    );
}

#[test]
fn a_projection_of_a_missing_object_is_refused() {
    let (mut archive, _, _) = two_step_archive();
    object_json(&mut archive, 1)["projection"]["source"] = serde_json::json!(99);
    let e = project::load_archive(archive).unwrap_err();
    assert_eq!(
        e.to_string(),
        "The project file is not valid: 'b' is a projection of an object that is missing."
    );
}

#[test]
fn an_object_in_a_missing_step_is_refused() {
    let (mut archive, _, _) = two_step_archive();
    object_json(&mut archive, 0)["step"] = serde_json::json!(7);
    let e = project::load_archive(archive).unwrap_err();
    assert_eq!(
        e.to_string(),
        "The project file is not valid: 'a' is in step 7, which does not exist."
    );
}

#[test]
fn ten_steps_are_refused() {
    let (mut archive, _, _) = two_step_archive();
    let steps: Vec<_> = (1..=10)
        .map(|i| {
            let mut s = archive.project["job"]["steps"][0].clone();
            s["id"] = serde_json::json!(i);
            s
        })
        .collect();
    archive.project["job"]["steps"] = serde_json::Value::Array(steps);
    let e = project::load_archive(archive).unwrap_err();
    assert_eq!(
        e.to_string(),
        "The project file is not valid: it has 10 steps, and a project has at most 9."
    );
}

#[test]
fn a_step_listed_twice_is_refused() {
    let (mut archive, _, _) = two_step_archive();
    archive.project["job"]["steps"][1]["id"] = serde_json::json!(1);
    let e = project::load_archive(archive).unwrap_err();
    assert_eq!(
        e.to_string(),
        "The project file is not valid: step 1 is listed twice."
    );
}

#[test]
fn a_group_projection_of_a_missing_group_is_refused() {
    use flatcraft_core::document::{ObjectId, Projection};
    let mut doc = Document::new(job());
    let add = |doc: &mut Document, name: &str| {
        doc.add(
            name.into(),
            Source::Svg {
                name: "a.svg".into(),
                bytes: b"<svg/>".to_vec().into(),
            },
            vec![square(10.0)],
        )
    };
    let a = add(&mut doc, "a");
    let b = add(&mut doc, "b");
    let g = doc.group(&[a, b], "Pair".into());
    doc.group_node_mut(g).unwrap().projection = Some(Projection {
        source: ObjectId(99),
    });
    let archive = project::to_archive(&doc, None).unwrap();
    let e = project::load_archive(archive).unwrap_err();
    assert_eq!(
        e.to_string(),
        "The project file is not valid: 'Pair' is a projection of an object that is missing."
    );
}

#[test]
fn linked_copies_store_the_basic_shape_once() {
    use flatcraft_core::basic_shape::BasicShape;
    use flatcraft_core::document::GroupId;
    let mut doc = Document::new(job());
    let shape = BasicShape::Rectangle {
        width_mm: 40.0,
        height_mm: 20.0,
        corner_radius_mm: 5.0,
    };
    let mut ids = Vec::new();
    for name in ["Rect", "Rect 2"] {
        let id = doc.add(
            name.into(),
            Source::Svg {
                name: "shape.svg".into(),
                bytes: b"<svg/>".to_vec().into(),
            },
            vec![square(10.0)],
        );
        ids.push(id);
    }
    let source = doc.get(ids[0]).unwrap().source.clone();
    for id in &ids {
        let o = doc.get_mut(*id).unwrap();
        o.source = source.clone();
        o.basic_shape = Some(shape.clone());
        o.link_group = Some(GroupId(1));
    }
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("linked.flatcraft");
    project::save(&doc, &path).unwrap();

    let json = Archive::read(&path).unwrap().project;
    let objects = json["objects"].as_array().unwrap();
    assert!(
        objects.iter().all(|o| o.get("basic_shape").is_none()),
        "{json}"
    );
    assert_eq!(json["link_groups"][0]["basic_shape"]["kind"], "rectangle");
    assert_eq!(project_text(&path).matches("\"basic_shape\":").count(), 1);

    let loaded = project::load(&path).unwrap();
    for id in ids {
        assert_eq!(loaded.get(id).unwrap().basic_shape, Some(shape.clone()));
    }
}

#[test]
fn linked_copies_share_line_styles() {
    use flatcraft_core::document::GroupId;
    use flatcraft_core::line_style::{LineStyle, RingId};
    let mut doc = Document::new(job());
    let mut ids = Vec::new();
    for name in ["Box", "Box 2"] {
        ids.push(doc.add(
            name.into(),
            Source::Svg {
                name: "box.svg".into(),
                bytes: b"<svg/>".to_vec().into(),
            },
            vec![square(10.0)],
        ));
    }
    let source = doc.get(ids[0]).unwrap().source.clone();
    for id in &ids {
        let o = doc.get_mut(*id).unwrap();
        o.source = source.clone();
        o.line_style = LineStyle::fold();
        o.line_styles
            .set(RingId::Index(1), Some(LineStyle::None), &LineStyle::fold());
        o.link_group = Some(GroupId(1));
    }
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("linked.flatcraft");
    project::save(&doc, &path).unwrap();

    let json = Archive::read(&path).unwrap().project;
    let objects = json["objects"].as_array().unwrap();
    assert!(
        objects
            .iter()
            .all(|o| o.get("line_style").is_none() && o.get("line_styles").is_none()),
        "{json}"
    );
    assert_eq!(json["link_groups"][0]["line_style"]["kind"], "fold");
    assert_eq!(project_text(&path).matches("\"line_style\":").count(), 1);
    assert_eq!(project_text(&path).matches("\"line_styles\":").count(), 1);

    let loaded = project::load(&path).unwrap();
    for id in ids {
        let o = loaded.get(id).unwrap();
        assert_eq!(o.line_style, LineStyle::fold());
        assert_eq!(o.line_styles.list.len(), 1);
    }
}

#[test]
fn a_line_style_out_of_range_is_refused() {
    use flatcraft_core::line_style::LineStyle;
    let mut doc = Document::new(job());
    let id = doc.add(
        "Box".into(),
        Source::Svg {
            name: "box.svg".into(),
            bytes: b"<svg/>".to_vec().into(),
        },
        vec![square(10.0)],
    );
    doc.get_mut(id).unwrap().line_style = LineStyle::Fold {
        cut_mm: 0.05,
        gap_mm: 2.0,
    };
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("bad.flatcraft");
    project::save(&doc, &path).unwrap();
    let err = project::load(&path).unwrap_err();
    assert!(matches!(err, ProjectError::BadLineStyle { .. }), "{err:?}");
    assert_eq!(
        err.to_string(),
        "The project file is not valid: 'Box' has a line style that is out of range."
    );
}

// ---------------------------------------------------------------- roll

#[test]
fn old_project_on_no_mat_loads_with_the_full_roll_width() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("old.flatcraft");
    let json = project_with(OLD_OBJECT).replace(
        r#""plotter_id":"cameo2","media_id":"a4""#,
        r#""plotter_id":"silhouette-cameo-2","media_id":"no-mat""#,
    );
    write_project(&path, &json);
    let doc = project::load(&path).unwrap();
    assert_eq!(doc.job.media_id, "no-mat");
    assert_eq!(doc.job.roll_width_mm, None);
}

#[test]
fn roll_width_roundtrips_and_is_not_written_while_unset() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("roll.flatcraft");
    write_project(&path, &project_with(OLD_OBJECT));
    let mut doc = project::load(&path).unwrap();
    project::save(&doc, &path).unwrap();
    assert!(!project_text(&path).contains("roll_width_mm"));
    doc.job.roll_width_mm = Some(210.0);
    project::save(&doc, &path).unwrap();
    assert_eq!(project::load(&path).unwrap().job.roll_width_mm, Some(210.0));
}

// ---------------------------------------------------------------- material colour

/// A project as 0.1.0 wrote it: one step with only the fields it had.
const PROJECT_0_1_0: &str = r#"{"format_version":1,"objects":[OBJECT],"job":{"plotter_id":"cameo2","media_id":"a4","steps":[{"id":1,"name":"Step 1","material_id":"cardstock-light","speed":null,"force":null,"passes":null,"strategy":"quality"}]},"next_id":2}"#;

/// A project as 0.3.0 wrote it: two steps with a note, a colour, a blade
/// setting and the material's type and name, and no material colour.
const PROJECT_0_3_0: &str = r#"{"format_version":1,"objects":[OBJECT],"job":{"plotter_id":"cameo2","media_id":"a4","steps":[{"id":1,"name":"Step 1","tool":"pen","material_id":"cardstock-light","speed":5,"force":10,"passes":null,"strategy":"quality","material_type":"cardstock","material_name":"Light cardstock"},{"id":2,"name":"Cut","tool":"blade","material_id":"cardstock-light","speed":null,"force":null,"passes":2,"strategy":"fast","note":"Put the blade in","mat_stays_loaded":false,"colour":3,"pause_before":true,"blade_setting":4,"material_type":"cardstock","material_name":"Light cardstock"}]},"step_view":{"active":2},"next_id":2}"#;

#[test]
fn projects_of_0_1_0_and_0_3_0_load_without_a_material_colour() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("old.flatcraft");
    for (shape, steps) in [(PROJECT_0_1_0, 1), (PROJECT_0_3_0, 2)] {
        write_project(&path, &shape.replace("OBJECT", OLD_OBJECT));
        let doc = project::load(&path).unwrap();
        assert_eq!(doc.job.steps.len(), steps);
        assert!(
            doc.job.steps.iter().all(|s| s.material_colour.is_none()),
            "{:?}",
            doc.job.steps
        );
        // Saved again, no step gets the key.
        project::save(&doc, &path).unwrap();
        assert!(!project_text(&path).contains("material_colour"));
    }
}

#[test]
fn a_material_colour_round_trips_and_is_left_out_when_unset() {
    use flatcraft_core::document::{Step, StepId};
    let mut doc = Document::new(job());
    doc.job.primary_mut().material_colour = Some([0xD6, 0x28, 0x28]);
    doc.job
        .steps
        .push(Step::new(StepId(2), "Step 2", "cardstock-light"));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("p.flatcraft");
    project::save(&doc, &path).unwrap();
    let text = project_text(&path);
    assert!(text.contains(r##""material_colour": "#D62828""##), "{text}");
    assert_eq!(text.matches("material_colour").count(), 1, "{text}");
    let loaded = project::load(&path).unwrap();
    assert_eq!(
        loaded.job.steps[0].material_colour,
        Some([0xD6, 0x28, 0x28])
    );
    assert_eq!(loaded.job.steps[1].material_colour, None);
    assert_eq!(loaded.job, doc.job);
}

#[test]
fn a_broken_material_colour_loads_as_none() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("p.flatcraft");
    for broken in [
        r#""red""#,
        r##""#12""##,
        "7",
        "{}",
        "null",
        r##""#GG0000""##,
    ] {
        let json = project_with(OLD_OBJECT).replace(
            r#""passes":null"#,
            &format!(r#""passes":null,"material_colour":{broken}"#),
        );
        write_project(&path, &json);
        let doc = project::load(&path).unwrap_or_else(|e| panic!("{broken}: {e}"));
        assert_eq!(doc.job.primary().material_colour, None, "{broken}");
        assert_eq!(doc.objects.len(), 1);
    }
    // Lower case reads too, and is written back in capitals.
    let json = project_with(OLD_OBJECT).replace(
        r#""passes":null"#,
        r##""passes":null,"material_colour":"#a8adb4""##,
    );
    write_project(&path, &json);
    let doc = project::load(&path).unwrap();
    assert_eq!(doc.job.primary().material_colour, Some([0xA8, 0xAD, 0xB4]));
}

#[test]
fn an_older_build_reads_a_material_colour_and_drops_it() {
    /// The step as 0.3.0 reads it: no material colour, no
    /// `deny_unknown_fields`.
    #[derive(serde::Deserialize)]
    #[allow(
        dead_code,
        reason = "the fields are only deserialized, as an older build does"
    )]
    struct OldStep {
        id: u32,
        name: String,
        material_id: String,
        speed: Option<u8>,
        force: Option<u8>,
        passes: Option<u32>,
    }
    let mut doc = Document::new(job());
    doc.job.primary_mut().material_colour = Some([0x2A, 0x9D, 0x4B]);
    let value = project::to_value(&doc).unwrap();
    assert_eq!(value["job"]["steps"][0]["material_colour"], "#2A9D4B");
    let old: Vec<OldStep> = serde_json::from_value(value["job"]["steps"].clone()).unwrap();
    assert_eq!(old.len(), 1);
}

// ---------------------------------------------------------------- start at the origin

#[test]
fn start_at_origin_is_on_in_old_projects() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("old.flatcraft");
    for shape in [PROJECT_0_1_0, PROJECT_0_3_0] {
        write_project(&path, &shape.replace("OBJECT", OLD_OBJECT));
        let mut doc = project::load(&path).unwrap();
        assert!(doc.job.start_at_origin);
        assert_eq!(doc.job.start_gap_mm, None);
        // Saved again, neither key is there: an older FlatCraft reads the
        // same file as before.
        project::save(&doc, &path).unwrap();
        let text = project_text(&path);
        assert!(!text.contains("start_at_origin"), "{text}");
        assert!(!text.contains("start_gap_mm"), "{text}");
        for (on, gap) in [
            (false, None),
            (true, Some(0.0)),
            (false, Some(40.0)),
            (true, Some(40.0)),
        ] {
            doc.job.start_at_origin = on;
            doc.job.start_gap_mm = gap;
            project::save(&doc, &path).unwrap();
            let back = project::load(&path).unwrap();
            assert_eq!(back.job.start_at_origin, on);
            assert_eq!(back.job.start_gap_mm, gap);
            assert_eq!(back.job, doc.job);
        }
    }
}

/// Hidden hints are in the file only when there are some, and a file from
/// before (0.1.0 on) loads without any.
#[test]
fn hidden_issues_are_written_only_when_there_are_some() {
    use flatcraft_core::document::{HiddenIssue, ObjectId};
    let mut doc = Document::new(job());
    let a = doc.add(
        "one".into(),
        Source::Svg {
            name: "one.svg".into(),
            bytes: b"<svg/>".to_vec().into(),
        },
        vec![square(10.0)],
    );
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("p.flatcraft");
    project::save(&doc, &path).unwrap();
    assert!(!project_text(&path).contains("hidden_issues"));
    assert!(project::load(&path).unwrap().hidden_issues.is_empty());

    // A code of a newer version stays; an object that is not there goes.
    let kept = [
        HiddenIssue::new("hairline", [a]),
        HiddenIssue::new("of_a_newer_version", [a]),
    ];
    doc.hidden_issues = kept.to_vec();
    doc.hidden_issues
        .push(HiddenIssue::new("open_paths", [ObjectId(99)]));
    project::save(&doc, &path).unwrap();
    assert_eq!(project::load(&path).unwrap().hidden_issues, kept);

    write_project(
        &path,
        r#"{"format_version":1,"objects":[],"job":{"plotter_id":"cameo2","media_id":"a4","steps":[{"id":1,"name":"Step 1","material_id":"cardstock-light","speed":null,"force":null,"passes":null}]},"next_id":1}"#,
    );
    assert!(project::load(&path).unwrap().hidden_issues.is_empty());
}

/// 0.4.0 opens a project with hidden hints and drops them. The pairs and
/// groups it knows itself stay.
#[test]
fn the_reader_of_0_4_0_opens_a_project_with_hidden_issues() {
    use flatcraft_core::document::{HiddenIssue, IgnoredPair, Object, ObjectId, StepView};
    use flatcraft_core::nodes::GroupNode;
    /// `Document` as the tag v0.4.0 reads it.
    #[derive(serde::Deserialize)]
    #[allow(dead_code, reason = "the fields are only read, as 0.4.0 does")]
    struct Document040 {
        format_version: u32,
        #[serde(default)]
        description: String,
        #[serde(default)]
        notes: String,
        objects: Vec<Object>,
        #[serde(default)]
        groups: Vec<GroupNode>,
        job: JobSettings,
        next_id: u64,
        #[serde(default)]
        ignored_pairs: Vec<IgnoredPair>,
        #[serde(default)]
        ignored_groups: Vec<ObjectId>,
        #[serde(default)]
        step_view: Option<StepView>,
    }
    let mut doc = Document::new(job());
    let ids = ["one", "two"].map(|n| {
        doc.add(
            n.into(),
            Source::Svg {
                name: "one.svg".into(),
                bytes: b"<svg/>".to_vec().into(),
            },
            vec![square(10.0)],
        )
    });
    doc.hidden_issues = vec![HiddenIssue::new("hairline", ids)];
    doc.ignored_pairs = vec![IgnoredPair::new("objects_close", ids[0].0, ids[1].0)];
    let value = project::to_value(&doc).unwrap();
    assert!(value.get("hidden_issues").is_some());
    let old: Document040 = serde_json::from_value(value).unwrap();
    assert_eq!(old.format_version, 1);
    assert_eq!(old.objects.len(), 2);
    assert_eq!(old.job, doc.job);
    assert_eq!(old.ignored_pairs, doc.ignored_pairs);
}
