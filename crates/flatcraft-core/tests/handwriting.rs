use std::sync::Arc;

use flatcraft_core::document::{Document, GroupId, JobSettings, ObjectId, Source};
use flatcraft_core::geometry::{CutPath, Paint};
use flatcraft_core::handwriting::{HandRef, Handwriting, Line, MAX_LINES};
use flatcraft_core::project::{self, Archive, ProjectError};
use flatcraft_core::text::Align;
use kurbo::{BezPath, Point, Rect};

fn stroke() -> CutPath {
    let mut path = BezPath::new();
    path.move_to(Point::new(0.0, 0.0));
    path.line_to(Point::new(10.0, 8.0));
    CutPath {
        path,
        color: None,
        label: None,
        paint: Paint::default(),
    }
}

fn handwriting() -> Handwriting {
    Handwriting {
        lines: vec![
            Line {
                words: "Liebe Marta,".into(),
                strokes: 14,
                model: "ductus-base".into(),
                hard_to_read: false,
            },
            Line {
                words: "alles Gute!".into(),
                strokes: 11,
                model: "ductus-base".into(),
                hard_to_read: true,
            },
        ],
        size_mm: 8.0,
        line_spacing: 1.0,
        align: Align::Left,
        neatness: 0.5,
        baseline: [0.4, 8.1],
        hand: None,
    }
}

fn doc() -> Document {
    Document::new(JobSettings::single("cameo2", "cardstock-light", "a4"))
}

fn add(doc: &mut Document, name: &str) -> ObjectId {
    let id = doc.add(
        name.into(),
        Source::Svg {
            name: "handwriting.svg".into(),
            bytes: b"<svg/>".to_vec().into(),
        },
        vec![stroke()],
    );
    doc.get_mut(id).unwrap().frame = Rect::new(0.0, 0.0, 60.0, 30.0);
    id
}

fn add_written(doc: &mut Document, name: &str) -> ObjectId {
    let id = add(doc, name);
    doc.get_mut(id).unwrap().handwriting = Some(handwriting());
    id
}

/// Two linked copies with one source, one geometry and the same words.
fn linked() -> (Document, ObjectId, ObjectId) {
    let mut doc = doc();
    let a = add_written(&mut doc, "Card");
    let lead = doc.get(a).unwrap().clone();
    let b = doc.add_shared("Card 2".into(), lead.source.clone(), lead.geometry.clone());
    let o = doc.get_mut(b).unwrap();
    o.frame = lead.frame;
    o.handwriting = lead.handwriting.clone();
    for id in [a, b] {
        doc.get_mut(id).unwrap().link_group = Some(GroupId(1));
    }
    (doc, a, b)
}

fn other_words(h: &mut Option<Handwriting>) {
    h.as_mut().unwrap().lines[1].words = "alles Liebe!".into();
}

fn json(doc: &Document) -> serde_json::Value {
    project::to_archive(doc, None).unwrap().project
}

#[test]
fn a_project_keeps_its_handwriting() {
    let mut doc = doc();
    let id = add_written(&mut doc, "Card");
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("card.flatcraft");
    project::save(&doc, &path).unwrap();
    let loaded = project::load(&path).unwrap();
    let (got, want) = (loaded.get(id).unwrap(), doc.get(id).unwrap());
    assert_eq!(got.handwriting, want.handwriting);
    assert_eq!(got.source, want.source);
    assert_eq!(got.frame, want.frame);
    assert_eq!(
        got.handwriting.as_ref().unwrap().words(),
        "Liebe Marta,\nalles Gute!"
    );
}

#[test]
fn the_file_has_the_agreed_shape() {
    let mut doc = doc();
    add_written(&mut doc, "Card");
    assert_eq!(
        json(&doc)["objects"][0]["handwriting"],
        serde_json::json!({
            "lines": [
                { "words": "Liebe Marta,", "strokes": 14, "model": "ductus-base" },
                { "words": "alles Gute!", "strokes": 11, "model": "ductus-base",
                  "hard_to_read": true }
            ],
            "size_mm": 8.0, "line_spacing": 1.0, "align": "left", "neatness": 0.5,
            "baseline": [0.4, 8.1]
        })
    );
}

/// The hand has its id and name in the file, and nothing else.
#[test]
fn a_project_keeps_the_hand() {
    let mut doc = doc();
    let id = add_written(&mut doc, "Card");
    let hand = HandRef {
        id: "0123456789ab".into(),
        name: "Marta".into(),
    };
    let written = doc.get_mut(id).unwrap().handwriting.as_mut().unwrap();
    written.hand = Some(hand.clone());
    let archive = project::to_archive(&doc, None).unwrap();
    assert_eq!(
        archive.project["objects"][0]["handwriting"]["hand"],
        serde_json::json!({ "id": "0123456789ab", "name": "Marta" })
    );
    let (loaded, _) = project::load_archive(archive).unwrap();
    let read = loaded.get(id).unwrap().handwriting.as_ref().unwrap();
    assert_eq!(read.hand, Some(hand));
}

#[test]
fn an_object_without_handwriting_writes_no_field() {
    let mut doc = doc();
    let id = add(&mut doc, "Plain");
    assert!(doc.get(id).unwrap().handwriting.is_none());
    let value = json(&doc);
    assert!(value["objects"][0].get("handwriting").is_none(), "{value}");
}

/// The object shape of `tests/project.rs`, as 0.1.0 wrote it.
const OLD_OBJECT: &str = r#"{"id":1,"name":"x","source":{"Svg":{"name":"x.svg","file":"EMPTY_SVG"}},"transform":{"center_mm":{"x":10.0,"y":20.0},"scale_x":1.0,"scale_y":1.0,"rotation_deg":0.0,"mirror":false},"visible":true}"#;
const PROJECT_0_1_0: &str = r#"{"format_version":1,"objects":[OBJECT],"job":{"plotter_id":"cameo2","media_id":"a4","steps":[{"id":1,"name":"Step 1","material_id":"cardstock-light","speed":null,"force":null,"passes":null,"strategy":"quality"}]},"next_id":2}"#;

#[test]
fn projects_of_older_versions_load() {
    let file = project::source_file(&Source::Svg {
        name: "x.svg".into(),
        bytes: Vec::new().into(),
    });
    let text = PROJECT_0_1_0
        .replace("OBJECT", OLD_OBJECT)
        .replace("EMPTY_SVG", &file);
    let mut sources = std::collections::BTreeMap::new();
    sources.insert(file, Arc::<[u8]>::from(Vec::new()));
    let (loaded, _) = project::load_archive(Archive {
        project: serde_json::from_str(&text).unwrap(),
        sources,
        thumbnail: None,
    })
    .unwrap();
    assert_eq!(loaded.objects[0].handwriting, None);
    assert_eq!(loaded.format_version, 1);
    let saved = json(&loaded);
    assert_eq!(saved["format_version"], 1);
    assert!(!saved.to_string().contains("handwriting"), "{saved}");
}

#[test]
fn an_unknown_field_inside_handwriting_is_ignored() {
    let mut doc = doc();
    let id = add_written(&mut doc, "Card");
    let mut archive = project::to_archive(&doc, None).unwrap();
    let h = &mut archive.project["objects"][0]["handwriting"];
    h["slant_deg"] = 3.into();
    h["lines"][0]["pen"] = "fine".into();
    let (loaded, _) = project::load_archive(archive).unwrap();
    assert_eq!(loaded.get(id).unwrap().handwriting, Some(handwriting()));
}

#[test]
fn linked_copies_store_it_once() {
    let (doc, a, b) = linked();
    let value = json(&doc);
    let objects = value["objects"].as_array().unwrap();
    assert!(
        objects.iter().all(|o| o.get("handwriting").is_none()),
        "{value}"
    );
    assert_eq!(value["link_groups"][0]["handwriting"]["size_mm"], 8.0);
    assert_eq!(value.to_string().matches("\"handwriting\":").count(), 1);

    let (loaded, unlinked) =
        project::load_archive(project::to_archive(&doc, None).unwrap()).unwrap();
    assert!(unlinked.is_empty(), "{unlinked:?}");
    for id in [a, b] {
        let o = loaded.get(id).unwrap();
        assert_eq!(o.link_group, Some(GroupId(1)), "{}", o.name);
        assert_eq!(o.handwriting, Some(handwriting()), "{}", o.name);
    }
}

#[test]
fn a_changed_copy_no_longer_shares() {
    let (mut doc, a, b) = linked();
    let lead = doc.get(a).unwrap().clone();
    assert!(lead.shares_with(doc.get(b).unwrap()));
    other_words(&mut doc.get_mut(b).unwrap().handwriting);
    assert!(!lead.shares_with(doc.get(b).unwrap()));
}

#[test]
fn a_changed_copy_holds_other_values() {
    let (mut doc, a, b) = linked();
    let lead = doc.get(a).unwrap().clone();
    assert!(lead.shared_values_eq(doc.get(b).unwrap()));
    other_words(&mut doc.get_mut(b).unwrap().handwriting);
    assert!(!lead.shared_values_eq(doc.get(b).unwrap()));
}

#[test]
fn a_copy_takes_the_new_words_of_its_group() {
    let (mut doc, a, b) = linked();
    other_words(&mut doc.get_mut(a).unwrap().handwriting);
    doc.spread_shared(a);
    assert_eq!(
        doc.get(b).unwrap().handwriting,
        doc.get(a).unwrap().handwriting
    );
}

fn broken() -> Vec<(&'static str, Handwriting)> {
    let with = |change: fn(&mut Handwriting)| {
        let mut h = handwriting();
        change(&mut h);
        h
    };
    vec![
        ("has no lines.", with(|h| h.lines.clear())),
        (
            "has 41 lines. It holds at most 40.",
            with(|h| h.lines = vec![h.lines[0].clone(); MAX_LINES + 1]),
        ),
        (
            "has a line break inside a line.",
            with(|h| h.lines[0].words = "a\nb".into()),
        ),
        (
            "has a line break inside a line.",
            with(|h| h.lines[0].words = "a\rb".into()),
        ),
        (
            "has no words.",
            with(|h| {
                for l in &mut h.lines {
                    l.words = "  ".into();
                }
            }),
        ),
        (
            "has a size of 0 mm. It must be more than 0.",
            with(|h| h.size_mm = 0.0),
        ),
        (
            "has a line spacing of 9. It must be 0.5 to 3.",
            with(|h| h.line_spacing = 9.0),
        ),
        (
            "has a neatness of 1.5. It must be 0 to 1.",
            with(|h| h.neatness = 1.5),
        ),
    ]
}

#[test]
fn broken_handwriting_is_refused() {
    for (why, h) in broken() {
        assert_eq!(h.check(), Err(why.to_string()));
        let mut doc = doc();
        let id = add(&mut doc, "Card");
        doc.get_mut(id).unwrap().handwriting = Some(h);
        let err = project::load_archive(project::to_archive(&doc, None).unwrap()).unwrap_err();
        assert!(
            matches!(err, ProjectError::BadHandwriting { .. }),
            "{err:?}"
        );
        assert_eq!(
            err.to_string(),
            format!("The project file is not valid: the handwriting 'Card' {why}")
        );
    }
}

/// A project file cannot hold such a number: JSON has none.
#[test]
fn handwriting_with_a_value_that_is_not_a_number_is_refused() {
    let changes: [fn(&mut Handwriting); 5] = [
        |h| h.size_mm = f64::NAN,
        |h| h.line_spacing = f64::INFINITY,
        |h| h.neatness = f64::NAN,
        |h| h.baseline[0] = f64::NAN,
        |h| h.baseline[1] = f64::INFINITY,
    ];
    for change in changes {
        let mut h = handwriting();
        change(&mut h);
        assert_eq!(
            h.check(),
            Err("has a value that is not a number.".to_string())
        );
    }
}

/// A fitted size may lie outside what a person may ask for, and an empty
/// line between two lines is kept.
#[test]
fn a_fitted_size_and_an_empty_line_are_kept() {
    let mut h = handwriting();
    h.size_mm = 0.4;
    h.lines.insert(
        1,
        Line {
            words: String::new(),
            strokes: 0,
            model: String::new(),
            hard_to_read: false,
        },
    );
    assert_eq!(h.check(), Ok(()));
    h.size_mm = 900.0;
    assert_eq!(h.check(), Ok(()));
}
