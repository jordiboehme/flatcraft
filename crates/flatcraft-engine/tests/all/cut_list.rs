//! The cut list: `cut-list/<id>.fccut` in the config dir, and putting a
//! design on it.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use flatcraft_core::document::{Document, ObjectId, SourceLink, StepId};
use flatcraft_core::project::{self, Archive};
use flatcraft_engine::cut_list::ticks::{self, Changed, Unsaved};
use flatcraft_engine::cut_list::{self, CutList, Entry, EntryId, out as marks, store, take};
use flatcraft_engine::cutgeom::Knife;
use flatcraft_engine::job::restrict;
use flatcraft_engine::machines::MachineId;
use flatcraft_engine::offset::links::object_is_cut;
use flatcraft_engine::session::{CommandError, Session};
use serde_json::{Value, json};

use crate::common::{Dirs, LETTER_O, dirs, import_svg, run, session, text_session};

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
        plotter_name: "Silhouette Cameo 2".into(),
        media_name: "Mat 12x12".into(),
        job,
        size_mm: (80.5, 50.0),
        count: 8,
        left: Some(2),
        out: Vec::new(),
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
    let session_of = Mutex::new(s);
    let middle = session_of.lock().unwrap().cut_list.entries()[1].id.clone();
    assert!(cut_list::change(&session_of, &middle, |e| e.count = 4).unwrap());
    cut_list::remove(&session_of, &EntryId("a-0".into())).unwrap();
    let s = session_of.into_inner().unwrap();
    assert!(s.cut_list.revision() > before + 1);
    assert_eq!(order(s.cut_list.entries()), ["b-2", "b-1"]);
    assert_eq!(session(&d).cut_list.entries(), s.cut_list.entries());

    // An id that is on the list is not put there again: it is changed.
    let mut s = session(&d);
    let kept = entry("b-2", "2026-12-26T09:00:00.000000000Z");
    let error = s.cut_list.add(kept, &doc, PICTURE).unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::AlreadyExists);

    // An entry that is not on the list is not written by a change.
    let gone = EntryId("a-0".into());
    assert!(!cut_list::change(&Mutex::new(s), &gone, |e| e.count = 4).unwrap());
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
        let session_of = Mutex::new(s);
        let changed = cut_list::change(&session_of, &e.id, |e| e.count = 3);
        let removed = cut_list::remove(&session_of, &e.id);
        mode(0o755);
        let s = session_of.into_inner().unwrap();
        assert!(changed.is_err() && removed.is_err());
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
    let s = session(&d);
    assert_eq!(s.cut_list.not_read(), ["empty.fccut", "newer.fccut"]);
    let session_of = Mutex::new(s);
    for id in ["newer", "empty"] {
        cut_list::remove(&session_of, &EntryId(id.into())).unwrap();
        assert!(file(d.config.path(), id).is_file(), "{id}");
    }
    let s = session_of.into_inner().unwrap();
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
    e.plotter_name = long.clone();
    e.media_name = long.clone();
    e.job.plotter_id = long.clone();
    e.job.media_id = long.clone();
    let step = e.job.primary_mut();
    step.material_id = long.clone();
    step.material_type = long.clone();
    step.material_name = long.clone();
    step.tool_id = Some(long.clone());
    step.values_for = Some(long.clone());
    store::write(d.config.path(), &e, &design(), PICTURE).unwrap();
    let back = store::list(d.config.path()).entries.remove(0);
    let step = back.job.primary();
    for text in [
        &back.machine.as_ref().unwrap().0,
        step.values_for.as_ref().unwrap(),
        &back.plotter_name,
        &back.media_name,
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

// ------------------------------------------------------- putting a design on

/// A `w` x `h` mm rectangle named `name` with its top-left at `x`, `y`.
fn rect(s: &mut Session, name: &str, [x, y, w, h]: [f64; 4]) -> u64 {
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{w}mm" height="{h}mm" viewBox="0 0 {w} {h}"><path d="M0 0H{w}V{h}H0Z"/></svg>"#,
    );
    let id = import_svg(s, name, &svg);
    run(
        s,
        "object.move",
        json!({ "ids": [id], "x_mm": x, "y_mm": y }),
    );
    id
}

fn chosen(list: &[u64]) -> BTreeSet<ObjectId> {
    list.iter().copied().map(ObjectId).collect()
}

fn refusal(why: &str) -> String {
    CommandError::Refused(why.into()).to_string()
}

fn object_ids(doc: &Document) -> BTreeSet<ObjectId> {
    doc.objects.iter().map(|o| o.id).collect()
}

/// Puts `only` of the active design on the list and gives the entry and its
/// design as saved.
fn collect(session: &Mutex<Session>, only: Option<BTreeSet<ObjectId>>) -> (Entry, Document) {
    let taken = {
        let s = session.lock().unwrap();
        take::snapshot(&s, s.doc().id(), only, None).unwrap()
    };
    let entry = take::put(session, taken).unwrap();
    let config = session.lock().unwrap().config_dir.clone();
    let design = store::design(&config, &entry.id).unwrap();
    (entry, design)
}

fn why_not(s: &Session, only: Option<&BTreeSet<ObjectId>>) -> Option<&'static str> {
    take::why_not(s, s.doc().id(), only)
}

/// The machine files `job.send` writes, without the listing and the capture,
/// which has the time of every write.
fn sent(s: &mut Session, params: Value) -> Vec<Vec<u8>> {
    let reply = run(s, "job.send", params);
    let files: Vec<Vec<u8>> = reply["files"]
        .as_array()
        .unwrap_or_else(|| panic!("{reply}"))
        .iter()
        .filter_map(Value::as_str)
        .filter(|f| !f.ends_with(".txt") && !f.ends_with(".jsonl"))
        .map(|f| std::fs::read(f).unwrap())
        .collect();
    assert!(!files.is_empty(), "{reply}");
    files
}

#[test]
fn a_selection_takes_its_bridges_and_outlines() {
    let d = dirs();
    let mut s = session(&d);
    let a = import_svg(&mut s, "a", LETTER_O);
    run(
        &mut s,
        "object.move",
        json!({ "ids": [a], "x_mm": 20.0, "y_mm": 20.0 }),
    );
    let framed = rect(&mut s, "framed", [100.0, 20.0, 20.0, 20.0]);
    rect(&mut s, "other", [150.0, 20.0, 20.0, 20.0]);
    run(
        &mut s,
        "object.set_keep",
        json!({ "ids": [a], "keep": "stencil" }),
    );
    let bridge = run(
        &mut s,
        "object.add_bridge",
        json!({ "points_mm": [[16.0, 30.0], [28.0, 30.0]] }),
    );
    assert_eq!(bridge["hosts"], json!([a]), "{bridge}");
    run(
        &mut s,
        "object.offset",
        json!({ "ids": [framed], "distance_mm": 3, "cut_original": true }),
    );
    let mut expected = s.doc().document.clone();
    restrict(&mut expected, &chosen(&[a, framed]), Knife::default(), None).unwrap();
    assert_eq!(expected.objects.len(), 4, "and the bridge and the outline");

    let (_, design) = collect(&Mutex::new(s), Some(chosen(&[a, framed])));
    assert_eq!(object_ids(&design), object_ids(&expected));
}

#[test]
fn what_is_not_cut_stays_behind() {
    let d = dirs();
    let mut s = session(&d);
    let kept = rect(&mut s, "kept", [10.0, 10.0, 20.0, 20.0]);
    let hidden = rect(&mut s, "hidden", [40.0, 10.0, 20.0, 20.0]);
    let skipped = rect(&mut s, "skipped", [70.0, 10.0, 20.0, 20.0]);
    let greyed = rect(&mut s, "greyed", [10.0, 50.0, 20.0, 20.0]);
    let around = run(
        &mut s,
        "object.offset",
        json!({ "ids": [greyed], "distance_mm": 3 }),
    )["created"][0]
        .as_u64()
        .unwrap();
    // One outline around two, of which one is hidden afterwards.
    let left = rect(&mut s, "left", [60.0, 50.0, 10.0, 10.0]);
    let right = rect(&mut s, "right", [75.0, 50.0, 10.0, 10.0]);
    let both = run(
        &mut s,
        "object.offset",
        json!({ "ids": [left, right], "distance_mm": 3, "one_outline": true, "cut_original": true }),
    )["created"][0]
        .as_u64()
        .unwrap();
    let w = rect(&mut s, "waits", [10.0, 100.0, 10.0, 10.0]);
    let group = run(
        &mut s,
        "group.auto_copy",
        json!({ "id": w, "frame": { "x": 10.0, "y": 100.0, "w": 25.0, "h": 10.5 }, "count": 4 }),
    )["group_id"]
        .as_u64()
        .unwrap();
    let waiting = s.doc().document.overflow_leaves().len();
    assert_eq!(waiting, 2, "two of the four copies fit");
    let bridge = run(
        &mut s,
        "object.add_bridge",
        json!({ "points_mm": [[35.0, 20.0], [45.0, 20.0]] }),
    )["id"]
        .as_u64()
        .unwrap();
    // A bridge that holds only what is not cut.
    let ring = import_svg(&mut s, "ring", LETTER_O);
    run(
        &mut s,
        "object.move",
        json!({ "ids": [ring], "x_mm": 100.0, "y_mm": 50.0 }),
    );
    run(
        &mut s,
        "object.set_keep",
        json!({ "ids": [ring], "keep": "stencil" }),
    );
    let held = run(
        &mut s,
        "object.add_bridge",
        json!({ "points_mm": [[96.0, 60.0], [108.0, 60.0]] }),
    );
    assert_eq!(held["hosts"], json!([ring]), "{held}");
    let idle = held["id"].as_u64().unwrap();
    run(
        &mut s,
        "object.set_visible",
        json!({ "ids": [hidden, right, ring], "visible": false }),
    );
    run(
        &mut s,
        "object.set_cut",
        json!({ "ids": [skipped], "cut": false }),
    );
    let all: Vec<u64> = s.doc().document.objects.iter().map(|o| o.id.0).collect();
    let one_off = sent(&mut s, json!({ "ids": all }));
    run(&mut s, "steps.add", json!({ "tool": "pen" }));
    assert_eq!(s.doc().document.job.steps.len(), 2);

    let (entry, design) = collect(&Mutex::new(s), None);
    let left_behind = chosen(&[hidden, skipped, bridge, ring, idle]);
    assert!(object_ids(&design).is_disjoint(&left_behind));
    let stays = chosen(&[kept, around, left, both, w, greyed, right]);
    assert!(object_ids(&design).is_superset(&stays));
    assert_eq!(design.objects.len(), 7 + 1, "with the second copy");
    assert!(
        design
            .group_node(ObjectId(group))
            .unwrap()
            .auto_arrange
            .is_none()
    );
    assert_eq!(design.job.steps.len(), 1, "the empty step went");
    assert_eq!(entry.job, design.job);

    assert!(cuts_again(&design, kept) == one_off, "the same cuts");
}

#[test]
fn auto_groups_become_plain_where_they_lie() {
    let d = dirs();
    let mut s = session(&d);
    let a = rect(&mut s, "a", [10.0, 10.0, 10.0, 10.0]);
    let group = run(
        &mut s,
        "group.auto_copy",
        json!({ "id": a, "frame": { "x": 10.0, "y": 10.0, "w": 40.5, "h": 40.5 }, "count": 12 }),
    )["group_id"]
        .as_u64()
        .unwrap();
    s.doc_mut().document.description = "about".into();
    s.doc_mut().document.notes = "notes".into();
    let before = s.doc().document.clone();
    let overflow = before.overflow_leaves();
    assert_eq!(overflow.len(), 3);

    let (_, design) = collect(&Mutex::new(s), None);
    assert_eq!(design.objects.len(), 9);
    for o in &design.objects {
        assert!(!overflow.contains_key(&o.id));
        assert_eq!(o.transform, before.get(o.id).unwrap().transform);
    }
    assert!(design.groups.iter().all(|g| g.auto_arrange.is_none()));
    assert!(
        design.group_node(ObjectId(group)).is_some(),
        "still a group"
    );
    assert_eq!(design.description, "");
    assert_eq!(design.notes, "");
}

#[test]
fn a_copy_whose_original_stays_behind_is_plain() {
    let d = dirs();
    let mut s = session(&d);
    let a = rect(&mut s, "a", [10.0, 10.0, 20.0, 20.0]);
    let pen = run(&mut s, "steps.add", json!({ "tool": "pen" }))["id"].clone();
    let copy = run(&mut s, "object.project", json!({ "ids": [a], "step": pen }));
    let copy = copy["projections"][0]
        .as_u64()
        .unwrap_or_else(|| panic!("{copy}"));

    let (_, design) = collect(&Mutex::new(s), Some(chosen(&[copy])));
    assert_eq!(object_ids(&design), chosen(&[copy]));
    assert!(design.objects[0].projection.is_none());
    assert_eq!(design.job.steps.len(), 1);
    assert_eq!(design.step_view.active, design.job.steps[0].id);
}

#[test]
fn the_project_does_not_notice() {
    let d = dirs();
    let mut s = session(&d);
    let a = rect(&mut s, "a", [10.0, 10.0, 20.0, 20.0]);
    rect(&mut s, "b", [50.0, 10.0, 20.0, 20.0]);
    run(&mut s, "object.select", json!({ "ids": [a] }));
    let revision = s.doc().revision();
    let can_undo = s.doc().undo.can_undo();
    let dirty = s.doc().dirty;
    let selection = s.doc().selection.clone();
    let before = saved(&s.doc().document);

    let session = Mutex::new(s);
    let (entry, design) = collect(&session, None);
    let mut s = session.into_inner().unwrap();
    assert_eq!(s.doc().revision(), revision);
    assert_eq!(s.doc().undo.can_undo(), can_undo);
    assert_eq!(s.doc().dirty, dirty);
    assert_eq!(s.doc().selection, selection);
    assert!(saved(&s.doc().document) == before);
    assert!(s.jobs.jobs().is_empty());
    assert_eq!(s.cut_list.entries(), std::slice::from_ref(&entry));
    assert_eq!((entry.count, entry.left), (1, None));
    assert!((entry.size_mm.0 - 60.0).abs() < 0.1, "{entry:?}");
    assert!((entry.size_mm.1 - 20.0).abs() < 0.1, "{entry:?}");
    let picture = store::picture(d.config.path(), &entry.id).unwrap();
    assert!(picture.starts_with(b"\x89PNG"));

    run(&mut s, "object.delete", json!({ "ids": [a] }));
    let kept = store::design(d.config.path(), &entry.id).unwrap();
    assert!(saved(&kept) == saved(&design));
    assert_eq!(kept.objects.len(), 2);
}

#[test]
fn names() {
    let d = dirs();
    let mut s = session(&d);
    let a = rect(&mut s, "Rocket", [10.0, 10.0, 10.0, 10.0]);
    let b = rect(&mut s, "Moon", [30.0, 10.0, 10.0, 10.0]);
    let c = rect(&mut s, "Star", [50.0, 10.0, 10.0, 10.0]);
    let group = run(&mut s, "object.group", json!({ "ids": [a, b] }))["group_id"]
        .as_u64()
        .unwrap();
    run(
        &mut s,
        "object.rename",
        json!({ "id": group, "name": "Sky" }),
    );
    let name = |s: &Session, only: Option<&[u64]>| {
        let taken = take::snapshot(s, s.doc().id(), only.map(chosen), None).unwrap();
        taken.in_tab("Untitled 3").finish().unwrap().0.name
    };
    assert_eq!(name(&s, Some(&[c])), "Star", "one object");
    assert_eq!(name(&s, Some(&[a])), "Rocket", "one object in a group");
    assert_eq!(name(&s, Some(&[group])), "Sky", "one group");
    assert_eq!(name(&s, Some(&[a, b])), "Sky", "its members");
    assert_eq!(name(&s, Some(&[a, c])), "Untitled 3", "loose selection");
    assert_eq!(name(&s, None), "Untitled 3", "whole design, not saved");
    let taken = take::snapshot(&s, s.doc().id(), None, None).unwrap();
    assert_eq!(taken.finish().unwrap().0.name, "Untitled project");

    s.doc_mut().path = Some(d.out.path().join("Space.flatcraft"));
    assert_eq!(name(&s, None), "Space");
    assert_eq!(name(&s, Some(&[a, c])), "Space");
    assert_eq!(name(&s, Some(&[c])), "Star");
}

#[test]
fn the_machine_is_the_named_one_else_the_pick() {
    let d = dirs();
    let mut s = session(&d);
    rect(&mut s, "a", [10.0, 10.0, 10.0, 10.0]);
    let doc = s.doc().id();
    let machine = |s: &Session, named: Option<&str>| {
        let taken = take::snapshot(s, s.doc().id(), None, named).unwrap();
        let entry = taken.finish().unwrap().0;
        (entry.machine, entry.machine_name)
    };
    assert_eq!(machine(&s, None), (None, String::new()));
    let file = s.machines.file_output(&s.profiles).unwrap();
    let (id, name) = (file.id.clone(), file.name.clone());
    let named = machine(&s, Some(&id.0));
    assert_eq!(named, (Some(id.clone()), name.clone()));
    s.pick_machine(doc, Some(id.clone()));
    assert_eq!(machine(&s, None), (Some(id), name));
    let gone = MachineId("nobody".into());
    assert!(take::snapshot(&s, doc, None, Some(&gone.0)).is_err());
}

#[test]
fn the_same_design_twice_is_two_entries() {
    let d = dirs();
    let mut s = session(&d);
    rect(&mut s, "a", [10.0, 10.0, 10.0, 10.0]);
    let session = Mutex::new(s);
    let (first, _) = collect(&session, None);
    let (second, _) = collect(&session, None);
    assert_ne!(first.id, second.id);
    let s = session.into_inner().unwrap();
    assert_eq!(s.cut_list.entries(), [second, first]);
}

/// A session on `d` with `n` entries on its list.
fn session_with_entries(d: &Dirs, n: usize) -> Session {
    let mut s = session(d);
    rect(&mut s, "a", [10.0, 10.0, 10.0, 10.0]);
    let doc = s.doc().document.clone();
    for i in 0..n {
        let e = entry(&format!("e{i}"), "2026-12-01T10:00:00Z");
        store::write(d.config.path(), &e, &doc, b"").unwrap();
    }
    s.cut_list = CutList::load(d.config.path());
    s
}

fn files(d: &Dirs) -> usize {
    std::fs::read_dir(d.config.path().join(store::DIR))
        .unwrap()
        .count()
}

#[test]
fn the_list_is_full_at_200() {
    let d = dirs();
    let s = session_with_entries(&d, take::FULL_AT - 1);
    let taken = take::snapshot(&s, s.doc().id(), None, None).unwrap();
    let late = take::snapshot(&s, s.doc().id(), None, None).unwrap();
    let session = Mutex::new(s);
    let results = std::thread::scope(|scope| {
        let a = scope.spawn(|| take::put(&session, taken));
        let b = scope.spawn(|| take::put(&session, late));
        [a.join().unwrap(), b.join().unwrap()]
    });
    let refused: Vec<String> = results
        .iter()
        .filter_map(|r| r.as_ref().err().map(ToString::to_string))
        .collect();
    assert_eq!(refused, [refusal(take::FULL)], "one of two at once");
    assert_eq!(files(&d), take::FULL_AT);

    let s = session.into_inner().unwrap();
    assert_eq!(s.cut_list.entries().len(), take::FULL_AT);
    assert_eq!(why_not(&s, None), Some(take::FULL));
    let error = take::snapshot(&s, s.doc().id(), None, None).err().unwrap();
    assert_eq!(error.to_string(), refusal(take::FULL));

    // More than that on disk is shown whole.
    let e = entry("more", "2026-12-01T10:00:00Z");
    store::write(d.config.path(), &e, &s.doc().document, b"").unwrap();
    let listed = CutList::load(d.config.path());
    assert_eq!(listed.entries().len(), take::FULL_AT + 1);
}

#[test]
fn test_patterns_stay() {
    let d = dirs();
    let mut s = session(&d);
    let a = rect(&mut s, "a", [10.0, 10.0, 10.0, 10.0]);
    let test = run(
        &mut s,
        "tools.test_patterns",
        json!({ "preset": "peel_test", "place": "free_spot" }),
    )["id"]
        .as_u64()
        .unwrap();
    for only in [Some(chosen(&[test])), Some(chosen(&[a, test])), None] {
        assert_eq!(
            why_not(&s, only.as_ref()),
            Some(take::TESTS_STAY),
            "{only:?}"
        );
        let error = take::snapshot(&s, s.doc().id(), only, None).err().unwrap();
        assert_eq!(error.to_string(), refusal(take::TESTS_STAY));
    }
    assert_eq!(why_not(&s, Some(&chosen(&[a]))), None);
    // One cut on its own already is out of the whole job, so it just stays.
    run(&mut s, "job.send", json!({ "ids": [test] }));
    assert_eq!(why_not(&s, None), None);
    let (_, design) = collect(&Mutex::new(s), None);
    assert_eq!(object_ids(&design), chosen(&[a]));
}

#[test]
fn nothing_cut_is_refused() {
    let d = dirs();
    let mut s = session(&d);
    assert_eq!(why_not(&s, None), Some(take::NOTHING_CUT), "empty");
    let a = rect(&mut s, "a", [10.0, 10.0, 10.0, 10.0]);
    run(
        &mut s,
        "object.set_cut",
        json!({ "ids": [a], "cut": false }),
    );
    for only in [None, Some(chosen(&[a])), Some(chosen(&[99]))] {
        assert_eq!(
            why_not(&s, only.as_ref()),
            Some(take::NOTHING_CUT),
            "{only:?}"
        );
        assert!(take::snapshot(&s, s.doc().id(), only, None).is_err());
    }
}

// ------------------------------------------------- cut as "Send selected only"

/// The machine files of `design` in a session of its own, after an edit,
/// which lets outlines and copies follow. `object` is renamed for it.
fn cuts_again(design: &Document, object: u64) -> Vec<Vec<u8>> {
    let d = dirs();
    let mut other = session(&d);
    let file = d.out.path().join("entry.flatcraft");
    project::save_at(design, &file, None).unwrap();
    run(&mut other, "project.open", json!({ "path": file }));
    run(
        &mut other,
        "object.rename",
        json!({ "id": object, "name": "still" }),
    );
    sent(&mut other, json!({}))
}

/// Sends `only` of the design of `s` (all of it for `None`) as the person
/// would, puts the same on the list and asserts that the entry is cut byte
/// for byte as that send. `object` is one of the entry.
fn cut_as_sent(mut s: Session, only: Option<&[u64]>, object: u64) -> (Entry, Document) {
    let params = only.map_or_else(|| json!({}), |ids| json!({ "ids": ids }));
    let one_off = sent(&mut s, params);
    let (entry, design) = collect(&Mutex::new(s), only.map(chosen));
    assert!(cuts_again(&design, object) == one_off, "the same cuts");
    (entry, design)
}

fn visible_outline(s: &mut Session, id: u64) {
    run(
        s,
        "object.set_cut_options",
        json!({ "ids": [id], "mode": "visible_outline" }),
    );
}

fn skip(s: &mut Session, id: u64) {
    run(s, "object.set_cut", json!({ "ids": [id], "cut": false }));
}

fn outline(s: &mut Session, params: Value) -> u64 {
    run(s, "object.offset", params)["created"][0]
        .as_u64()
        .unwrap()
}

fn assert_uncut(design: &Document, id: u64) {
    let o = design.get(ObjectId(id)).expect("it stays");
    assert!(!object_is_cut(design, o), "{} is cut", o.name);
}

fn assert_size(entry: &Entry, w: f64, h: f64) {
    let (got_w, got_h) = entry.size_mm;
    assert!(
        (got_w - w).abs() < 0.1 && (got_h - h).abs() < 0.1,
        "{entry:?}"
    );
}

/// A back square in Visible outline at 10,10 and a front one over its
/// lower right quarter.
fn covered(s: &mut Session) -> (u64, u64) {
    let back = rect(s, "back", [10.0, 10.0, 20.0, 20.0]);
    let front = rect(s, "front", [20.0, 20.0, 20.0, 20.0]);
    visible_outline(s, back);
    (back, front)
}

#[test]
fn a_skipped_front_still_covers() {
    let d = dirs();
    let mut s = session(&d);
    let (back, front) = covered(&mut s);
    skip(&mut s, front);
    let (entry, design) = cut_as_sent(s, Some(&[back, front]), back);
    assert_uncut(&design, front);
    assert_size(&entry, 20.0, 20.0);
}

#[test]
fn a_greyed_front_still_covers() {
    let d = dirs();
    let mut s = session(&d);
    let (back, front) = covered(&mut s);
    let around = outline(&mut s, json!({ "ids": [front], "distance_mm": 1 }));
    let (_, design) = cut_as_sent(s, Some(&[back, front]), back);
    assert_uncut(&design, front);
    assert!(design.get(ObjectId(around)).unwrap().offset.is_some());
}

#[test]
fn a_hidden_front_covers_nothing_and_goes() {
    let d = dirs();
    let mut s = session(&d);
    let (back, front) = covered(&mut s);
    run(
        &mut s,
        "object.set_visible",
        json!({ "ids": [front], "visible": false }),
    );
    let (_, design) = cut_as_sent(s, Some(&[back, front]), back);
    assert_eq!(object_ids(&design), chosen(&[back]));
}

#[test]
fn a_hidden_source_keeps_the_mirror_of_its_outline() {
    let d = dirs();
    let mut s = session(&d);
    let left = rect(&mut s, "left", [20.0, 20.0, 10.0, 10.0]);
    let right = rect(&mut s, "right", [50.0, 20.0, 20.0, 10.0]);
    let both = outline(
        &mut s,
        json!({ "ids": [left, right], "distance_mm": 3, "one_outline": true, "cut_original": true }),
    );
    run(
        &mut s,
        "object.set_visible",
        json!({ "ids": [right], "visible": false }),
    );
    run(&mut s, "job.set_mirror", json!({ "mirror": "each_group" }));
    let (entry, design) = cut_as_sent(s, None, left);
    assert_eq!(object_ids(&design), chosen(&[left, right, both]));
    assert!(design.get(ObjectId(both)).unwrap().offset.is_some());
    assert_size(&entry, 56.0, 16.0);
}

#[test]
fn an_outline_keeps_its_skipped_original() {
    let d = dirs();
    let mut s = session(&d);
    let a = rect(&mut s, "a", [20.0, 20.0, 10.0, 10.0]);
    let around = outline(
        &mut s,
        json!({ "ids": [a], "distance_mm": 3, "cut_original": true }),
    );
    skip(&mut s, a);
    run(&mut s, "job.set_mirror", json!({ "mirror": "each_group" }));
    let (entry, design) = cut_as_sent(s, None, around);
    assert_uncut(&design, a);
    assert!(design.get(ObjectId(around)).unwrap().offset.is_some());
    assert_size(&entry, 16.0, 16.0);
}

#[test]
fn a_selection_with_a_bridge_own_values_and_a_mirror() {
    let d = dirs();
    let mut s = session(&d);
    let ring = import_svg(&mut s, "ring", LETTER_O);
    run(
        &mut s,
        "object.move",
        json!({ "ids": [ring], "x_mm": 20.0, "y_mm": 20.0 }),
    );
    run(
        &mut s,
        "object.set_keep",
        json!({ "ids": [ring], "keep": "stencil" }),
    );
    let bridge = run(
        &mut s,
        "object.add_bridge",
        json!({ "points_mm": [[16.0, 30.0], [28.0, 30.0]] }),
    );
    assert_eq!(bridge["hosts"], json!([ring]), "{bridge}");
    let square = rect(&mut s, "square", [60.0, 30.0, 10.0, 10.0]);
    rect(&mut s, "not picked", [100.0, 20.0, 10.0, 10.0]);
    let step = s.doc().document.job.primary().id.0;
    run(
        &mut s,
        "steps.set",
        json!({ "id": step, "speed": 3, "force": 12 }),
    );
    // Not "as laid out": a one-off send flips that about the middle of the
    // whole design, and so puts the selection elsewhere than a job of its
    // own.
    run(&mut s, "job.set_mirror", json!({ "mirror": "each_group" }));
    let (entry, design) = cut_as_sent(s, Some(&[ring, square]), square);
    assert_eq!(design.objects.len(), 3);
    assert_eq!(entry.job.primary().speed, Some(3));
    assert_eq!(entry.job.primary().force, Some(12));
}

#[test]
fn a_waiting_copy_still_covers() {
    let d = dirs();
    let mut s = session(&d);
    let back = rect(&mut s, "back", [100.0, 100.0, 20.0, 20.0]);
    visible_outline(&mut s, back);
    let w = rect(&mut s, "waits", [10.0, 10.0, 10.0, 10.0]);
    run(
        &mut s,
        "group.auto_copy",
        json!({ "id": w, "frame": { "x": 10.0, "y": 10.0, "w": 25.0, "h": 10.5 }, "count": 3 }),
    );
    let waiting: Vec<ObjectId> = s.doc().document.overflow_leaves().into_keys().collect();
    assert_eq!(waiting.len(), 1);
    let at = s
        .doc()
        .document
        .get(waiting[0])
        .unwrap()
        .transform
        .center_mm;
    run(
        &mut s,
        "object.move",
        json!({ "ids": [back], "x_mm": at.x, "y_mm": at.y }),
    );
    assert_eq!(s.doc().document.overflow_leaves().len(), 1);
    let (_, design) = cut_as_sent(s, None, back);
    assert_uncut(&design, waiting[0].0);
    assert!(design.groups.iter().all(|g| g.auto_arrange.is_none()));
}

#[test]
fn an_outline_around_a_waiting_object_is_refused() {
    let d = dirs();
    let mut s = session(&d);
    let c = rect(&mut s, "c", [50.0, 10.0, 30.0, 10.0]);
    let a = rect(&mut s, "a", [10.0, 10.0, 10.0, 10.0]);
    let b = rect(&mut s, "b", [30.0, 10.0, 10.0, 10.0]);
    let lone = rect(&mut s, "lone", [120.0, 60.0, 10.0, 10.0]);
    run(
        &mut s,
        "group.auto_arrange",
        json!({ "ids": [a, b, c], "frame": { "x": 10.0, "y": 10.0, "w": 27.0, "h": 11.0 } }),
    );
    let waiting: Vec<ObjectId> = s.doc().document.overflow_leaves().into_keys().collect();
    assert_eq!(waiting, [ObjectId(c)]);
    outline(
        &mut s,
        json!({ "ids": [c, lone], "distance_mm": 2, "one_outline": true, "cut_original": true }),
    );
    run(&mut s, "job.set_mirror", json!({ "mirror": "each_group" }));
    assert_eq!(why_not(&s, None), Some(take::OUTLINE_WAITS));
    let error = take::snapshot(&s, s.doc().id(), None, None).err().unwrap();
    assert_eq!(error.to_string(), refusal(take::OUTLINE_WAITS));
    // Without the outline there is nothing to refuse.
    assert_eq!(why_not(&s, Some(&chosen(&[a, b]))), None);
}

#[test]
fn a_skipped_original_in_another_step_stays_out_of_sight() {
    let d = dirs();
    let mut s = session(&d);
    let a = rect(&mut s, "a", [20.0, 20.0, 10.0, 10.0]);
    let around = outline(
        &mut s,
        json!({ "ids": [a], "distance_mm": 3, "cut_original": true }),
    );
    let pen = run(&mut s, "steps.add", json!({ "tool": "pen" }))["id"].clone();
    // No command takes an original from its outline's step; a file can.
    let pen = StepId(pen.as_u64().unwrap().try_into().unwrap());
    s.doc_mut().document.get_mut(ObjectId(a)).unwrap().step = pen;
    skip(&mut s, a);
    let (_, design) = cut_as_sent(s, None, around);
    assert_eq!(design.job.steps.len(), 1);
    let source = design.get(ObjectId(a)).unwrap();
    assert_eq!(source.step, design.job.steps[0].id);
    assert!(!source.visible);
}

#[test]
fn what_is_skipped_beside_a_visible_outline_stays_uncut() {
    let d = dirs();
    let mut s = session(&d);
    let back = rect(&mut s, "back", [10.0, 10.0, 20.0, 20.0]);
    let inside = rect(&mut s, "inside", [15.0, 15.0, 5.0, 5.0]);
    let beside = rect(&mut s, "beside", [40.0, 10.0, 5.0, 5.0]);
    visible_outline(&mut s, back);
    skip(&mut s, inside);
    skip(&mut s, beside);
    let (_, design) = cut_as_sent(s, None, back);
    assert_eq!(object_ids(&design), chosen(&[back, inside, beside]));
}

#[test]
fn a_front_met_only_after_the_flip_covers() {
    let d = dirs();
    let mut s = session(&d);
    let back = rect(&mut s, "back", [10.0, 10.0, 20.0, 20.0]);
    let c = rect(&mut s, "c", [70.0, 50.0, 20.0, 20.0]);
    let front = rect(&mut s, "front", [80.0, 20.0, 30.0, 20.0]);
    visible_outline(&mut s, back);
    run(&mut s, "object.group", json!({ "ids": [back, c] }));
    skip(&mut s, front);
    run(&mut s, "job.set_mirror", json!({ "mirror": "each_group" }));
    let (_, design) = cut_as_sent(s, Some(&[back, c, front]), back);
    assert_uncut(&design, front);
}

#[test]
fn without_a_visible_outline_a_skipped_object_stays_behind() {
    let d = dirs();
    let mut s = session(&d);
    let a = rect(&mut s, "a", [10.0, 10.0, 20.0, 20.0]);
    let front = rect(&mut s, "front", [20.0, 20.0, 20.0, 20.0]);
    skip(&mut s, front);
    // A Visible outline object in another step changes nothing here.
    let b = rect(&mut s, "b", [60.0, 10.0, 10.0, 10.0]);
    visible_outline(&mut s, b);
    let pen = run(&mut s, "steps.add", json!({ "tool": "pen" }))["id"].clone();
    run(
        &mut s,
        "object.set_step",
        json!({ "ids": [b], "step": pen }),
    );
    let (_, design) = collect(&Mutex::new(s), None);
    assert_eq!(object_ids(&design), chosen(&[a, b]));
}

/// Undo of a removal: the same entry at its old place, its file byte for
/// byte, also when it is asked for twice.
#[test]
fn an_entry_taken_off_comes_back_as_it_was() {
    let d = dirs();
    let all = [
        put(&d, "c", "2026-12-27T12:00:00Z"),
        put(&d, "b", "2026-12-27T11:00:00Z"),
        put(&d, "a", "2026-12-27T10:00:00Z"),
    ];
    let before = std::fs::read(file(d.config.path(), "b")).unwrap();
    let session = Mutex::new(session(&d));
    let removed = cut_list::take_off(&session, &all[1].id).unwrap().unwrap();
    assert_eq!(removed.entry(), &all[1]);
    assert_eq!(ids(d.config.path()), ["c", "a"]);
    assert_eq!(session.lock().unwrap().cut_list.entries().len(), 2);

    for _ in 0..2 {
        cut_list::put_back(&session, &removed).unwrap();
        assert_eq!(session.lock().unwrap().cut_list.entries(), all);
        assert_eq!(store::list(d.config.path()).entries, all);
    }
    assert_eq!(std::fs::read(file(d.config.path(), "b")).unwrap(), before);

    // One that is not on the list, and one whose file is gone already.
    let none = cut_list::take_off(&session, &EntryId("x".into()));
    assert_eq!(none.unwrap(), None);
    std::fs::remove_file(file(d.config.path(), "a")).unwrap();
    assert_eq!(cut_list::take_off(&session, &all[2].id).unwrap(), None);
    let s = session.into_inner().unwrap();
    assert_eq!(s.cut_list.entries(), &all[..2], "gone from the list too");
}

/// Undo is not adding: nothing the person had is lost because the list
/// filled up meanwhile.
#[test]
fn an_entry_comes_back_to_a_full_list() {
    let d = dirs();
    let session = Mutex::new(session_with_entries(&d, take::FULL_AT));
    let id = EntryId("e7".into());
    let removed = cut_list::take_off(&session, &id).unwrap().unwrap();
    let taken = {
        let s = session.lock().unwrap();
        take::snapshot(&s, s.doc().id(), None, None).unwrap()
    };
    take::put(&session, taken).unwrap();
    assert_eq!(files(&d), take::FULL_AT);
    cut_list::put_back(&session, &removed).unwrap();
    assert_eq!(files(&d), take::FULL_AT + 1);
    let s = session.into_inner().unwrap();
    assert!(s.cut_list.entries().iter().any(|e| e.id == id));
}

/// A folder that cannot be written: the entry stays away, and the next try
/// brings it back.
#[cfg(unix)]
#[test]
fn an_undo_that_cannot_write_can_be_tried_again() {
    use std::os::unix::fs::PermissionsExt;
    let d = dirs();
    let e = put(&d, "a", "2026-12-27T10:00:00Z");
    let session = Mutex::new(session(&d));
    let dir = d.config.path().join("cut-list");
    let mode = |m| std::fs::set_permissions(&dir, PermissionsExt::from_mode(m)).unwrap();
    mode(0o555);
    let kept = cut_list::take_off(&session, &e.id);
    mode(0o755);
    assert!(kept.is_err());
    assert_eq!(session.lock().unwrap().cut_list.entries().len(), 1);

    let removed = cut_list::take_off(&session, &e.id).unwrap().unwrap();
    mode(0o555);
    let failed = cut_list::put_back(&session, &removed);
    mode(0o755);
    assert!(failed.is_err());
    assert!(session.lock().unwrap().cut_list.entries().is_empty());
    cut_list::put_back(&session, &removed).unwrap();
    assert_eq!(session.into_inner().unwrap().cut_list.entries(), [e]);
}

// ------------------------------------------------- two FlatCraft processes

/// A list with "a-0" and "b-0", and a second session on the same folder.
fn two_sessions(d: &Dirs) -> [Mutex<Session>; 2] {
    for id in ["a-0", "b-0"] {
        put(d, id, "2026-12-27T10:00:00.000000000Z");
    }
    [session(d), session(d)].map(Mutex::new)
}

fn held(s: &Mutex<Session>, id: &str) -> Option<Entry> {
    let s = s.lock().unwrap();
    s.cut_list.entries().iter().find(|e| e.id.0 == id).cloned()
}

#[test]
fn a_change_starts_from_what_the_file_has() {
    let d = dirs();
    let [one, two] = two_sessions(&d);
    let a = EntryId("a-0".into());
    assert!(cut_list::change(&one, &a, |e| e.name = "Fox".into()).unwrap());
    let set = cut_list::set(&two, &a, None, Some(3)).unwrap().unwrap();
    assert_eq!((set.name.as_str(), set.count), ("Fox", 3));
    let on_disk = store::list(d.config.path()).entries;
    let on_disk = on_disk.iter().find(|e| e.id == a).unwrap();
    assert_eq!((on_disk.name.as_str(), on_disk.count), ("Fox", 3));

    // One that is gone is not made again, and is not held any more.
    cut_list::remove(&one, &a).unwrap();
    assert!(!cut_list::change(&two, &a, |e| e.count = 4).unwrap());
    assert!(held(&two, "a-0").is_none());
    assert_eq!(ids(d.config.path()), ["b-0"]);

    // The Undo of a removal brings what the file had.
    let b = EntryId("b-0".into());
    cut_list::change(&one, &b, |e| e.name = "Owl".into()).unwrap();
    let removed = cut_list::take_off(&two, &b).unwrap().unwrap();
    assert_eq!(removed.entry().name, "Owl");
    cut_list::put_back(&two, &removed).unwrap();
    assert_eq!(held(&two, "b-0").unwrap().name, "Owl");
}

#[test]
fn a_session_follows_the_folder() {
    let d = dirs();
    let [one, two] = two_sessions(&d);
    let revision = || two.lock().unwrap().cut_list.revision();
    assert!(!cut_list::follow(&two) && revision() == 0, "nothing is new");
    cut_list::change(&one, &EntryId("a-0".into()), |e| e.count = 5).unwrap();
    cut_list::remove(&one, &EntryId("b-0".into())).unwrap();
    let c = put(&d, "c-0", "2026-12-28T10:00:00.000000000Z");
    assert!(two.lock().unwrap().cut_list.may_have_changed());
    assert!(cut_list::follow(&two));
    assert_eq!(held(&two, "a-0").unwrap().count, 5);
    assert_eq!((held(&two, "b-0"), held(&two, "c-0")), (None, Some(c)));
    assert_eq!(revision(), 1);

    // A file that cannot be read for a moment takes nothing off the list.
    let file = file(d.config.path(), "a-0");
    let bytes = std::fs::read(&file).unwrap();
    std::fs::write(&file, b"half").unwrap();
    assert!(!cut_list::follow(&two));
    assert_eq!(held(&two, "a-0").unwrap().count, 5);
    std::fs::write(&file, bytes).unwrap();
    let folder = d.config.path().join("cut-list");
    let away = d.config.path().join("away");
    std::fs::rename(&folder, &away).unwrap();
    std::fs::write(&folder, b"").unwrap();
    assert!(!cut_list::follow(&two));
    assert_eq!(two.lock().unwrap().cut_list.entries().len(), 2);
}

// ------------------------------------------------- pieces out in a job

fn out(session: &Mutex<Session>, id: &str, left: Option<u32>, pieces: Option<u32>) {
    let row = Unsaved {
        id: EntryId(id.into()),
        count: 8,
        left,
        changed: Changed::Left,
        out: pieces,
    };
    assert!(ticks::save(session, &[row]).is_empty());
}

#[test]
fn a_head_without_a_mark_is_as_before() {
    let d = dirs();
    let [one, _] = two_sessions(&d);
    let head = |id: &str| {
        let file = std::fs::File::open(file(d.config.path(), id)).unwrap();
        let mut z = zip::ZipArchive::new(file).unwrap();
        let head = z.by_name("head.json").unwrap();
        serde_json::from_reader::<_, serde_json::Value>(head).unwrap()
    };
    assert!(head("a-0").get("out").is_none());
    out(&one, "a-0", Some(2), Some(6));
    let marked = head("a-0");
    assert_eq!(
        (&marked["format_version"], &marked["out"][0]["pieces"]),
        (&json!(1), &json!(6))
    );
    // The job is over.
    out(&one, "a-0", Some(2), None);
    assert!(head("a-0").get("out").is_none());
}

/// Marks of a run that is gone give their pieces back, once; those of one
/// that is still there stay.
#[test]
fn only_a_run_that_is_gone_gives_back() {
    let d = dirs();
    let [one, two] = two_sessions(&d);
    out(&one, "a-0", Some(2), Some(6));
    out(&one, "b-0", None, Some(2));
    cut_list::follow(&two);
    let done = cut_list::give_back(&two);
    assert!(done.names.is_empty() && done.failed.is_none());
    assert!(cut_list::crashed_elsewhere(&two).is_empty());
    assert_eq!(held(&two, "a-0").unwrap().left, Some(2));

    // Its own marks are no crash either.
    assert!(cut_list::give_back(&one).names.is_empty());

    drop(one);
    let mut crashed: Vec<EntryId> = cut_list::crashed_elsewhere(&two).into_iter().collect();
    crashed.sort_by(|a, b| a.0.cmp(&b.0));
    assert_eq!(crashed, [EntryId("a-0".into()), EntryId("b-0".into())]);
    let mut names = cut_list::give_back(&two).names;
    names.sort();
    assert_eq!(names, ["Design a-0", "Design b-0"]);
    let left = |s: &Mutex<Session>, id: &str| held(s, id).unwrap().left;
    assert_eq!((left(&two, "a-0"), left(&two, "b-0")), (None, Some(2)));
    assert!(cut_list::give_back(&two).names.is_empty(), "once");
    let next = Mutex::new(session(&d));
    assert_eq!((left(&next, "a-0"), left(&next, "b-0")), (None, Some(2)));
    assert!(cut_list::give_back(&next).names.is_empty());
}

/// A number that somebody typed after the click counts: nothing is added.
#[test]
fn a_new_number_counts_after_a_crash_too() {
    let d = dirs();
    let [one, two] = two_sessions(&d);
    out(&one, "a-0", Some(2), Some(6));
    cut_list::set(&two, &EntryId("a-0".into()), None, Some(20)).unwrap();
    // The first one does not know that yet when it writes again.
    out(&one, "a-0", Some(1), Some(7));
    drop(one);
    cut_list::follow(&two);
    assert_eq!(cut_list::give_back(&two).names, ["Design a-0"]);
    let e = held(&two, "a-0").unwrap();
    assert_eq!((e.count, e.left), (20, None));
}

/// A mark names a file: one that somebody edited leads nowhere else.
#[test]
fn a_mark_with_a_strange_name_is_a_run_that_is_gone() {
    let d = dirs();
    let e = Entry {
        out: vec![marks::Out {
            run: "../../machines".into(),
            pieces: 9000,
        }],
        ..entry("a-0", "2026-12-27T10:00:00.000000000Z")
    };
    store::write(d.config.path(), &e, &design(), PICTURE).unwrap();
    let s = Mutex::new(session(&d));
    assert_eq!(cut_list::give_back(&s).names.len(), 1);
    assert_eq!(held(&s, "a-0").unwrap().left, None);
}

/// A design that needs format version 2: a later page of a PDF, and a DXF
/// drawing.
#[test]
fn a_design_of_format_version_2_loads() {
    use flatcraft_core::document::Source;
    let d = dirs();
    let mut doc = session(&d).doc().document.clone();
    let pdf: Arc<[u8]> = Arc::from(&b"%PDF"[..]);
    for page in [1, 2] {
        let source = Source::Pdf {
            name: "s.pdf".into(),
            bytes: pdf.clone(),
            page,
            real_size: true,
        };
        doc.add(format!("page {page}"), source, vec![]);
    }
    let dxf = Source::Dxf {
        name: "d.dxf".into(),
        bytes: Arc::from(&b"0\nEOF\n"[..]),
        unit: Some(flatcraft_core::units::LengthUnit::In),
    };
    doc.add("drawing".into(), dxf, vec![]);
    let e = entry("a-0", "2026-12-28T10:00:00.000000000Z");
    store::write(d.config.path(), &e, &doc, PICTURE).unwrap();
    assert_eq!(ids(d.config.path()), ["a-0"]);
    let read = store::design(d.config.path(), &e.id).unwrap();
    assert_eq!(read.format_version, 2);
    assert_eq!(saved(&read), saved(&doc));
}
