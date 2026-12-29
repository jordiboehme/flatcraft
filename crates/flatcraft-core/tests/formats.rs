//! The page of a PDF and DXF drawings in a project file, and which format
//! version a project needs.

use std::io::Read;
use std::sync::Arc;

use flatcraft_core::document::{Document, JobSettings, ObjectId, Source, TraceSettings};
use flatcraft_core::project::{self, Archive, ProjectError};
use flatcraft_core::units::LengthUnit;
use serde_json::json;

fn bytes(s: &str) -> Arc<[u8]> {
    s.as_bytes().to_vec().into()
}

fn empty() -> Document {
    Document::new(JobSettings::single("cameo2", "cardstock-light", "a4"))
}

fn pdf(page: u32, real_size: bool) -> Source {
    Source::Pdf {
        name: "c.pdf".into(),
        bytes: bytes("%PDF"),
        page,
        real_size,
    }
}

fn dxf(unit: Option<LengthUnit>) -> Source {
    Source::Dxf {
        name: "d.dxf".into(),
        bytes: bytes("0\nSECTION\n0\nENDSEC\n0\nEOF\n"),
        unit,
    }
}

fn with(sources: impl IntoIterator<Item = Source>) -> Document {
    let mut doc = empty();
    for (i, s) in sources.into_iter().enumerate() {
        doc.add(format!("o{i}"), s, vec![]);
    }
    doc
}

fn load(a: Archive) -> Result<Document, ProjectError> {
    project::load_report_bytes(&a.to_bytes().unwrap()).map(|(d, _)| d)
}

fn archive(doc: &Document) -> Archive {
    project::to_archive(doc, None).unwrap()
}

/// The source of the object `i`, as project.json has it.
fn source_json(a: &Archive, i: usize) -> serde_json::Value {
    a.project["objects"][i]["source"].clone()
}

#[test]
fn an_old_pdf_is_page_one() {
    // The 0.1.0 shape: a name and a file, no page.
    let mut a = archive(&with([pdf(0, false)]));
    let file = source_json(&a, 0)["Pdf"]["file"].clone();
    a.project["format_version"] = 1.into();
    a.project["objects"][0]["source"] = json!({ "Pdf": { "name": "c.pdf", "file": file } });
    let doc = load(a).unwrap();
    assert_eq!(doc.objects[0].source, pdf(0, false));
    assert_eq!(doc.format_version, 1);
}

/// What the code before this change wrote for `project.json`.
const VERSION_1: &str = include_str!("fixtures/project-version-1.json");

#[test]
fn a_project_without_the_new_things_stays_version_1() {
    let mut doc = with([
        Source::Svg {
            name: "a.svg".into(),
            bytes: bytes("<svg/>"),
        },
        Source::Raster {
            name: "b.png".into(),
            bytes: bytes("\u{1}png"),
            trace: TraceSettings::default(),
        },
        pdf(0, false),
    ]);
    for (o, name) in doc.objects.iter_mut().zip(["a", "b", "c"]) {
        o.name = name.into();
    }
    assert_eq!(project::format_version_of(&doc), 1);
    let zipped = archive(&doc).to_bytes().unwrap();
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(zipped)).unwrap();
    let mut text = String::new();
    z.by_name("project.json")
        .unwrap()
        .read_to_string(&mut text)
        .unwrap();
    // A Windows checkout may have CRLF line ends.
    assert_eq!(text, VERSION_1.replace("\r\n", "\n"));
}

#[test]
fn a_later_page_or_a_dxf_is_version_2() {
    for (source, fields) in [
        (pdf(1, false), json!({ "page": 1 })),
        (pdf(0, true), json!({ "real_size": true })),
        (dxf(None), json!({})),
        (dxf(Some(LengthUnit::Mm)), json!({ "unit": "mm" })),
        (dxf(Some(LengthUnit::In)), json!({ "unit": "in" })),
    ] {
        // One such object among others is enough.
        let doc = with([pdf(0, false), source.clone()]);
        assert_eq!(project::format_version_of(&doc), 2, "{source:?}");
        let a = archive(&doc);
        assert_eq!(a.project["format_version"], 2, "{source:?}");
        let written = source_json(&a, 1);
        let written = written.as_object().unwrap().values().next().unwrap();
        let mut got = written.as_object().unwrap().clone();
        got.remove("name");
        got.remove("file");
        assert_eq!(serde_json::Value::Object(got), fields, "{source:?}");
    }
}

#[test]
fn version_3_is_refused() {
    let mut a = archive(&with([pdf(1, false)]));
    a.project["format_version"] = 3.into();
    let e = load(a).unwrap_err();
    assert!(
        matches!(
            e,
            ProjectError::NewerFormat {
                found: 3,
                supported: 2
            }
        ),
        "{e:?}"
    );
}

#[test]
fn version_2_loads() {
    let doc = with([
        pdf(0, false),
        pdf(3, true),
        dxf(None),
        dxf(Some(LengthUnit::In)),
    ]);
    let loaded = load(archive(&doc)).unwrap();
    assert_eq!(loaded.format_version, 2);
    for (a, b) in loaded.objects.iter().zip(&doc.objects) {
        assert_eq!(a.source, b.source);
    }
    // And it is written again as it was.
    assert_eq!(archive(&loaded).project, archive(&doc).project);
}

#[test]
fn a_project_is_version_1_again_without_the_new_things() {
    let mut doc = load(archive(&with([pdf(0, false), pdf(1, false)]))).unwrap();
    doc.objects.retain(|o| o.id == ObjectId(1));
    assert_eq!(archive(&doc).project["format_version"], 1);
}

#[test]
fn pages_of_one_file_share_one_entry() {
    let a = archive(&with([pdf(0, false), pdf(1, false), pdf(2, false)]));
    assert_eq!(a.sources.len(), 1);
    let loaded = load(a).unwrap();
    let of = |i: usize| match &loaded.objects[i].source {
        Source::Pdf { bytes, page, .. } => (bytes.clone(), *page),
        other => panic!("{other:?}"),
    };
    assert_eq!([of(0).1, of(1).1, of(2).1], [0, 1, 2]);
    assert!(Arc::ptr_eq(&of(0).0, &of(1).0));
    assert!(Arc::ptr_eq(&of(0).0, &of(2).0));
}

#[test]
fn a_dxf_is_stored_deflated_as_dxf() {
    let zipped = archive(&with([dxf(None)])).to_bytes().unwrap();
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(zipped)).unwrap();
    let name = z
        .file_names()
        .map(|n| n.unwrap().into_owned())
        .find(|n| n.starts_with("sources/"))
        .unwrap();
    assert!(name.ends_with(".dxf"), "{name}");
    assert_eq!(
        z.by_name(&name).unwrap().compression(),
        zip::CompressionMethod::Deflated
    );
}
