//! The cut list on disk: `cut-list/<id>.fccut` in the config dir.

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use flatcraft_core::document::{Document, SourceLink};
use flatcraft_core::project::{self, Archive};
use flatcraft_engine::cut_list::store;
use flatcraft_engine::cut_list::{Entry, EntryId};
use serde_json::json;

use crate::common::{Dirs, dirs, run, session, text_session};

const PICTURE: &[u8] = b"\x89PNG not decoded here";

/// A design with a handwriting, a text and a linked source.
fn design() -> Document {
    let d = dirs();
    let mut s = text_session(&d);
    let fixture =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/handwriting-kept-box.flatcraft");
    s.doc_mut().set_document(project::load(&fixture).unwrap());
    run(
        &mut s,
        "object.text",
        json!({ "text": "Rocket", "at": { "x": 20.0, "y": 60.0 } }),
    );
    let mut doc = s.doc().document.clone();
    doc.objects.last_mut().unwrap().link = Some(SourceLink {
        path: PathBuf::from("/somewhere/rocket.svg"),
        relative: None,
        sha256: "ab".repeat(32),
        modified: Some("2026-12-01T10:00:00.000000000Z".into()),
        anchor_dir: None,
    });
    assert!(doc.objects.iter().any(|o| o.handwriting.is_some()));
    assert!(doc.objects.iter().any(|o| o.text.is_some()));
    doc
}

/// All of a design that is saved: `Document` itself cannot be compared.
fn saved(doc: &Document) -> Archive {
    project::to_archive(doc, None).unwrap()
}

fn entry(id: &str, date: &str) -> Entry {
    let d = dirs();
    let job = session(&d).doc().document.job.clone();
    Entry {
        id: EntryId(id.into()),
        name: format!("Design {id}"),
        date: date.into(),
        machine: Some(flatcraft_engine::machines::MachineId("m-01".into())),
        machine_name: "Cameo".into(),
        job,
        size_mm: (80.5, 50.0),
        count: 8,
        left: Some(2),
    }
}

fn file(config: &Path, id: &str) -> PathBuf {
    config.join("cut-list").join(format!("{id}.fccut"))
}

fn put(d: &Dirs, id: &str, date: &str) -> Entry {
    let e = entry(id, date);
    store::write(d.config.path(), &e, &design(), PICTURE).unwrap();
    e
}

fn ids(config: &Path) -> Vec<String> {
    let listed = store::list(config);
    listed.entries.into_iter().map(|e| e.id.0).collect()
}

/// Writes the zip at `path` again with entry `name` replaced by `data`.
fn replace(path: &Path, name: &str, data: &[u8]) {
    let mut z = zip::ZipArchive::new(std::fs::File::open(path).unwrap()).unwrap();
    let mut entries = BTreeMap::new();
    let mut order = Vec::new();
    for i in 0..z.len() {
        let mut f = z.by_index(i).unwrap();
        let n = f.name().unwrap().into_owned();
        let mut bytes = Vec::new();
        f.read_to_end(&mut bytes).unwrap();
        order.push(n.clone());
        entries.insert(n, bytes);
    }
    entries.insert(name.to_string(), data.to_vec());
    let mut w = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
    for n in order {
        w.start_file(n.as_str(), zip::write::SimpleFileOptions::default())
            .unwrap();
        w.write_all(&entries[&n]).unwrap();
    }
    w.finish().unwrap();
}

#[test]
fn an_entry_reads_back_equal() {
    let d = dirs();
    let e = entry("18af-0", "2026-12-27T10:00:00.000000000Z");
    let doc = design();
    store::write(d.config.path(), &e, &doc, PICTURE).unwrap();
    let listed = store::list(d.config.path());
    assert_eq!(listed.entries, vec![e.clone()]);
    assert!(listed.not_read.is_empty(), "{:?}", listed.not_read);
    let back = store::design(d.config.path(), &e.id).unwrap();
    assert_eq!(saved(&back), saved(&doc));
    assert_eq!(store::picture(d.config.path(), &e.id).unwrap(), PICTURE);
    assert_eq!(e.wanted(), 2);
    assert_eq!(
        Entry {
            left: None,
            ..e.clone()
        }
        .wanted(),
        8
    );

    // The head alone changes; design and picture stay.
    let changed = Entry {
        name: "Renamed".into(),
        count: 3,
        left: None,
        ..e.clone()
    };
    store::write_head(d.config.path(), &changed).unwrap();
    assert_eq!(store::list(d.config.path()).entries, vec![changed]);
    let kept = store::design(d.config.path(), &e.id).unwrap();
    assert_eq!(saved(&kept), saved(&doc));
    assert_eq!(store::picture(d.config.path(), &e.id).unwrap(), PICTURE);

    store::remove(d.config.path(), &e.id).unwrap();
    store::remove(d.config.path(), &e.id).unwrap();
    assert!(ids(d.config.path()).is_empty());
    assert!(store::design(d.config.path(), &e.id).is_err());
    assert_eq!(store::picture(d.config.path(), &e.id), None);
}

#[test]
fn newest_is_first_and_survives_a_new_session() {
    let d = dirs();
    let mut s = session(&d);
    assert!(s.cut_list.entries().is_empty());
    let doc = design();
    // Added out of order; two share a date.
    for (id, date) in [
        ("b-1", "2026-12-27T11:00:00.000000000Z"),
        ("a-0", "2026-12-26T09:00:00.000000000Z"),
        ("b-2", "2026-12-27T11:00:00.000000000Z"),
    ] {
        let before = s.cut_list.revision();
        s.cut_list.add(entry(id, date), &doc, PICTURE).unwrap();
        assert!(s.cut_list.revision() > before);
    }
    let order = |e: &[Entry]| e.iter().map(|e| e.id.0.clone()).collect::<Vec<_>>();
    assert_eq!(order(s.cut_list.entries()), ["b-2", "b-1", "a-0"]);
    let again = session(&d);
    assert_eq!(again.cut_list.entries(), s.cut_list.entries());
    assert!(again.cut_list.not_read().is_empty());

    let before = s.cut_list.revision();
    let mut middle = s.cut_list.entries()[1].clone();
    middle.count = 4;
    s.cut_list.update(middle.clone()).unwrap();
    s.cut_list.remove(&EntryId("a-0".into())).unwrap();
    assert!(s.cut_list.revision() > before + 1);
    assert_eq!(order(s.cut_list.entries()), ["b-2", "b-1"]);
    assert_eq!(session(&d).cut_list.entries(), s.cut_list.entries());

    // An entry that is not on the list is not written by an update.
    let gone = entry("a-0", "2026-12-26T09:00:00.000000000Z");
    assert!(s.cut_list.update(gone).is_err());
    assert_eq!(ids(d.config.path()), ["b-2", "b-1"]);
}

#[test]
fn numbers_out_of_range_are_brought_back() {
    let d = dirs();
    let e = Entry {
        count: 9000,
        left: Some(0),
        ..entry("a-0", "2026-12-27T10:00:00.000000000Z")
    };
    store::write(d.config.path(), &e, &design(), PICTURE).unwrap();
    let back = store::list(d.config.path()).entries.remove(0);
    assert_eq!((back.count, back.left), (500, Some(1)));
}

#[test]
fn a_head_that_cannot_be_read_back_is_not_written() {
    let d = dirs();
    let doc = design();
    let good = entry("a-0", "2026-12-27T10:00:00.000000000Z");
    let mut no_steps = good.clone();
    no_steps.job.steps.clear();
    let no_size = Entry {
        size_mm: (f64::NAN, 1.0),
        ..good.clone()
    };
    let bad_id = Entry {
        id: EntryId("../a".into()),
        ..good.clone()
    };
    let mut twice = good.clone();
    twice.job.steps.push(twice.job.steps[0].clone());
    for e in [no_steps, no_size, bad_id, twice] {
        assert!(store::write(d.config.path(), &e, &doc, PICTURE).is_err());
    }
    assert!(ids(d.config.path()).is_empty());
}

#[test]
fn a_damaged_entry_hides_only_itself() {
    let d = dirs();
    let date = "2026-12-27T10:00:00.000000000Z";
    for id in ["good", "cut", "empty", "newer", "copy"] {
        put(&d, id, date);
    }
    let cut = file(d.config.path(), "cut");
    let bytes = std::fs::read(&cut).unwrap();
    let at = bytes
        .windows(b"design.flatcraft".len())
        .position(|w| w == b"design.flatcraft")
        .unwrap();
    std::fs::write(&cut, &bytes[..at + 200]).unwrap();
    std::fs::write(file(d.config.path(), "empty"), b"").unwrap();
    let newer = file(d.config.path(), "newer");
    let mut head = serde_json::to_value(entry("newer", date)).unwrap();
    head["kind"] = json!("flatcraft-cut-list-entry");
    head["format_version"] = json!(2);
    replace(&newer, "head.json", &serde_json::to_vec(&head).unwrap());
    // A copy under another name would be a second entry with one id.
    std::fs::copy(
        file(d.config.path(), "copy"),
        file(d.config.path(), "copy-2"),
    )
    .unwrap();

    let listed = store::list(d.config.path());
    let mut good: Vec<&str> = listed.entries.iter().map(|e| e.id.0.as_str()).collect();
    good.sort_unstable();
    assert_eq!(good, ["copy", "good"]);
    assert_eq!(
        listed.not_read,
        ["copy-2.fccut", "cut.fccut", "empty.fccut", "newer.fccut"]
    );
    for id in ["cut", "empty", "newer", "copy-2"] {
        assert!(file(d.config.path(), id).is_file(), "{id}");
    }
    assert_eq!(session(&d).cut_list.not_read(), listed.not_read);

    // A head that reads with a design that does not.
    replace(&file(d.config.path(), "good"), "design.flatcraft", b"junk");
    assert!(store::design(d.config.path(), &EntryId("good".into())).is_err());
}

#[test]
fn a_foreign_file_is_left_alone() {
    let d = dirs();
    put(&d, "a-0", "2026-12-27T10:00:00.000000000Z");
    let dir = d.config.path().join("cut-list");
    let age = |name: &str, hours: u64| {
        let f = std::fs::File::create(dir.join(name)).unwrap();
        f.set_modified(SystemTime::now() - Duration::from_secs(hours * 3600))
            .unwrap();
    };
    age("notes.txt", 5);
    age(".notes.txt.1.0.tmp", 5);
    age(".a-0.fccut.1.0.tmp", 5);
    age(".a-0.fccut.1.1.tmp", 0);
    std::fs::create_dir(dir.join("folder.fccut")).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(dir.join("a-0.fccut"), dir.join("link.fccut")).unwrap();

    let listed = store::list(d.config.path());
    assert_eq!(listed.entries.len(), 1);
    assert!(listed.not_read.is_empty(), "{:?}", listed.not_read);
    assert!(dir.join("notes.txt").is_file());
    assert!(dir.join(".notes.txt.1.0.tmp").is_file());
    assert!(dir.join(".a-0.fccut.1.1.tmp").is_file());
    assert!(
        !dir.join(".a-0.fccut.1.0.tmp").exists(),
        "an old own temp goes"
    );
    assert!(dir.join("folder.fccut").is_dir());
    #[cfg(unix)]
    assert!(dir.join("link.fccut").is_symlink());
}

#[test]
fn a_failed_write_leaves_the_old_entry() {
    let d = dirs();
    let dir = d.config.path().join("cut-list");
    std::fs::write(&dir, b"in the way").unwrap();
    let mut s = session(&d);
    assert_eq!(s.cut_list.not_read(), ["cut-list"]);
    let e = entry("a-0", "2026-12-27T10:00:00.000000000Z");
    let error = s.cut_list.add(e.clone(), &design(), PICTURE).unwrap_err();
    assert!(error.to_string().contains("is not a folder"), "{error}");
    assert!(s.cut_list.entries().is_empty());
    assert_eq!(s.cut_list.revision(), 0);
    std::fs::remove_file(&dir).unwrap();

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        s.cut_list.add(e.clone(), &design(), PICTURE).unwrap();
        let revision = s.cut_list.revision();
        let mode = |m| std::fs::set_permissions(&dir, PermissionsExt::from_mode(m)).unwrap();
        mode(0o555);
        let changed = Entry {
            count: 3,
            ..e.clone()
        };
        let updated = s.cut_list.update(changed);
        let removed = s.cut_list.remove(&e.id);
        mode(0o755);
        assert!(updated.is_err() && removed.is_err());
        assert_eq!(s.cut_list.entries(), std::slice::from_ref(&e));
        assert_eq!(s.cut_list.revision(), revision);
        assert_eq!(store::list(d.config.path()).entries, [e]);
    }
}

/// Gives the entry file of `id` the head of a later format.
fn make_newer(config: &Path, id: &str) {
    let mut head = serde_json::to_value(entry(id, "2026-12-27T10:00:00.000000000Z")).unwrap();
    head["kind"] = json!("flatcraft-cut-list-entry");
    head["format_version"] = json!(2);
    replace(
        &file(config, id),
        "head.json",
        &serde_json::to_vec(&head).unwrap(),
    );
}

#[test]
fn a_file_that_is_no_entry_is_never_removed() {
    let d = dirs();
    let date = "2026-12-27T10:00:00.000000000Z";
    put(&d, "newer", date);
    make_newer(d.config.path(), "newer");
    std::fs::write(file(d.config.path(), "empty"), b"").unwrap();
    let mut s = session(&d);
    assert_eq!(s.cut_list.not_read(), ["empty.fccut", "newer.fccut"]);
    for id in ["newer", "empty"] {
        s.cut_list.remove(&EntryId(id.into())).unwrap();
        assert!(file(d.config.path(), id).is_file(), "{id}");
    }
    assert_eq!(s.cut_list.not_read(), ["empty.fccut", "newer.fccut"]);
    assert_eq!(s.cut_list.revision(), 0);
}

#[test]
fn a_head_is_changed_only_in_an_entry_that_reads() {
    let d = dirs();
    let date = "2026-12-27T10:00:00.000000000Z";
    for id in ["newer", "damaged", "other", "copy"] {
        put(&d, id, date);
    }
    make_newer(d.config.path(), "newer");
    replace(&file(d.config.path(), "damaged"), "head.json", b"{");
    std::fs::copy(
        file(d.config.path(), "other"),
        file(d.config.path(), "copy"),
    )
    .unwrap();
    for (id, why) in [
        ("newer", "newer FlatCraft"),
        ("damaged", "damaged"),
        ("copy", "another design"),
    ] {
        let before = std::fs::read(file(d.config.path(), id)).unwrap();
        let error = store::write_head(d.config.path(), &entry(id, date)).unwrap_err();
        assert!(error.to_string().contains(why), "{id}: {error}");
        assert_eq!(std::fs::read(file(d.config.path(), id)).unwrap(), before);
    }
}

#[cfg(unix)]
#[test]
fn a_file_that_may_not_be_read_is_not_called_damaged() {
    use std::os::unix::fs::PermissionsExt;
    let d = dirs();
    let e = put(&d, "a-0", "2026-12-27T10:00:00.000000000Z");
    let path = file(d.config.path(), "a-0");
    let mode = |m| std::fs::set_permissions(&path, PermissionsExt::from_mode(m)).unwrap();
    mode(0o000);
    let error = store::write_head(d.config.path(), &e);
    mode(0o644);
    let error = error.unwrap_err();
    assert_eq!(
        error.kind(),
        std::io::ErrorKind::PermissionDenied,
        "{error}"
    );
}

#[cfg(unix)]
#[test]
fn a_linked_folder_is_not_written_to() {
    let d = dirs();
    let elsewhere = tempfile::tempdir().unwrap();
    std::os::unix::fs::symlink(elsewhere.path(), d.config.path().join("cut-list")).unwrap();
    let e = entry("a-0", "2026-12-27T10:00:00.000000000Z");
    let error = store::write(d.config.path(), &e, &design(), PICTURE).unwrap_err();
    assert!(error.to_string().contains("is a link"), "{error}");
    assert_eq!(std::fs::read_dir(elsewhere.path()).unwrap().count(), 0);
}

#[test]
fn over_long_names_and_ids_are_cut() {
    let d = dirs();
    let long = "x".repeat(1000);
    let mut e = entry("a-0", "2026-12-27T10:00:00.000000000Z");
    e.machine = Some(flatcraft_engine::machines::MachineId(long.clone()));
    e.job.plotter_id = long.clone();
    e.job.media_id = long.clone();
    let step = e.job.primary_mut();
    step.material_id = long.clone();
    step.material_type = long.clone();
    step.material_name = long.clone();
    step.tool_id = Some(long.clone());
    store::write(d.config.path(), &e, &design(), PICTURE).unwrap();
    let back = store::list(d.config.path()).entries.remove(0);
    let step = back.job.primary();
    for text in [
        &back.machine.as_ref().unwrap().0,
        &back.job.plotter_id,
        &back.job.media_id,
        &step.material_id,
        &step.material_type,
        &step.material_name,
        step.tool_id.as_ref().unwrap(),
    ] {
        assert_eq!(text.len(), 255);
    }
}

/// A project as 0.1.0 and as 0.3.0 wrote it, around one object.
const PROJECT_0_1_0: &str = r#"{"format_version":1,"objects":[OBJECT],"job":{"plotter_id":"cameo2","media_id":"a4","steps":[{"id":1,"name":"Step 1","material_id":"cardstock-light","speed":null,"force":null,"passes":null,"strategy":"quality"}]},"next_id":2}"#;
const PROJECT_0_3_0: &str = r#"{"format_version":1,"objects":[OBJECT],"job":{"plotter_id":"cameo2","media_id":"a4","steps":[{"id":1,"name":"Step 1","tool":"pen","material_id":"cardstock-light","speed":5,"force":10,"passes":null,"strategy":"quality","material_type":"cardstock","material_name":"Light cardstock"},{"id":2,"name":"Cut","tool":"blade","material_id":"cardstock-light","speed":null,"force":null,"passes":2,"strategy":"fast","note":"Put the blade in","mat_stays_loaded":false,"colour":3,"pause_before":true,"blade_setting":4,"material_type":"cardstock","material_name":"Light cardstock"}]},"step_view":{"active":2},"next_id":2}"#;
const OLD_OBJECT: &str = r#"{"id":1,"name":"x","source":{"Svg":{"name":"x.svg","file":"EMPTY_SVG"}},"transform":{"center_mm":{"x":10.0,"y":20.0},"scale_x":1.0,"scale_y":1.0,"rotation_deg":0.0,"mirror":false},"visible":true}"#;

/// The bytes of an old project from its `project.json`.
fn old_project(json: &str) -> Vec<u8> {
    let svg: Arc<[u8]> = Arc::from(&b"<svg/>"[..]);
    let name = project::source_file(&flatcraft_core::document::Source::Svg {
        name: "x.svg".into(),
        bytes: svg.clone(),
    });
    let json = json
        .replace("OBJECT", OLD_OBJECT)
        .replace("EMPTY_SVG", &name);
    Archive {
        project: serde_json::from_str(&json).unwrap(),
        sources: BTreeMap::from([(name, svg)]),
        thumbnail: None,
    }
    .to_bytes()
    .unwrap()
}

#[test]
fn a_design_of_every_older_project_version_loads() {
    let engine = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut old = vec![old_project(PROJECT_0_1_0), old_project(PROJECT_0_3_0)];
    old.push(std::fs::read(engine.join("tests/fixtures/handwriting-kept-box.flatcraft")).unwrap());
    let samples = engine.join("../flatcraft/tests/fixtures/samples-0.4.0");
    for f in std::fs::read_dir(samples).unwrap() {
        old.push(std::fs::read(f.unwrap().path()).unwrap());
    }
    assert!(old.len() >= 9);
    let d = dirs();
    let e = put(&d, "a-0", "2026-12-27T10:00:00.000000000Z");
    for bytes in old {
        replace(&file(d.config.path(), "a-0"), "design.flatcraft", &bytes);
        let doc = store::design(d.config.path(), &e.id).unwrap();
        assert_eq!(
            saved(&doc),
            saved(&project::load_report_bytes(&bytes).unwrap().0)
        );
        assert!(!doc.objects.is_empty());
    }
}
