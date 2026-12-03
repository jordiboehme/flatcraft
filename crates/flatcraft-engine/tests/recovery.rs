//! Recovery copies: written per window process, found after a crash,
//! opened dirty with their path, flushed by the panic hook.

mod common;

use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::path::Path;
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use common::{dirs, import_svg, run, session};
use flatcraft_core::document::ObjectId;
use flatcraft_engine::Session;
use flatcraft_engine::recovery::{self, Entry, UNTITLED, copies, discard, flush, found, prune};
use flatcraft_engine::unlocked::open_recovered;
use serde_json::json;

const SQUARE: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="100mm" viewBox="0 0 100 100"><rect x="10" y="10" width="20" height="20"/></svg>"#;

/// The names in `dir`, sorted.
fn names(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    v.sort();
    v
}

fn mtime_s(path: &Path) -> u64 {
    fs::metadata(path)
        .unwrap()
        .modified()
        .unwrap()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs()
}

/// Writes every pending copy of `s` into `dir`.
fn write_all(s: &Session, dir: &Path, now: u64) -> usize {
    let pending = copies(s, &HashMap::new(), now);
    for p in &pending {
        p.write(dir).unwrap();
    }
    pending.len()
}

#[test]
fn a_dirty_document_gets_a_copy_and_a_clean_one_does_not() {
    let d = dirs();
    let mut s = session(&d);
    let cfg = d.config.path();
    assert!(
        copies(&s, &HashMap::new(), 100).is_empty(),
        "a pristine document"
    );
    import_svg(&mut s, "square", SQUARE);
    let pending = copies(&s, &HashMap::new(), 100);
    assert_eq!(pending.len(), 1);
    let p = &pending[0];
    assert_eq!(p.doc_id, s.doc().id());
    assert_eq!(p.revision, s.doc().revision());
    assert_eq!(
        p.entry,
        Entry {
            name: UNTITLED.into(),
            original: None,
            saved_unix_s: 100,
            objects: 1,
        }
    );
    let inst = recovery::claim(cfg, 7).unwrap();
    p.write(inst.dir()).unwrap();
    let id = p.doc_id;
    assert_eq!(
        names(inst.dir()),
        vec![
            format!("{id}.flatcraft"),
            format!("{id}.json"),
            "instance.lock".to_string()
        ]
    );
    // One process folder, nothing else in the recovery folder.
    assert_eq!(
        names(&cfg.join(recovery::DIR)),
        vec![format!("7-{}", std::process::id())]
    );
    let sidecar: Entry =
        serde_json::from_slice(&fs::read(inst.dir().join(format!("{id}.json"))).unwrap()).unwrap();
    assert_eq!(sidecar, p.entry);
}

#[test]
fn a_saved_document_is_named_after_its_file_and_a_saved_one_has_no_copy() {
    let d = dirs();
    let mut s = session(&d);
    import_svg(&mut s, "square", SQUARE);
    let path = d.out.path().join("Robot Arm.flatcraft");
    run(&mut s, "project.save", json!({ "path": path }));
    assert!(
        copies(&s, &HashMap::new(), 1).is_empty(),
        "saved: not dirty"
    );
    import_svg(&mut s, "square", SQUARE);
    let pending = copies(&s, &HashMap::new(), 1);
    assert_eq!(pending[0].entry.name, "Robot Arm");
    assert_eq!(pending[0].entry.original.as_deref(), Some(path.as_path()));
}

#[test]
fn an_unchanged_revision_is_not_written_again() {
    let d = dirs();
    let mut s = session(&d);
    import_svg(&mut s, "square", SQUARE);
    let written = HashMap::from([(s.doc().id(), s.doc().revision())]);
    assert!(copies(&s, &written, 100).is_empty());
    import_svg(&mut s, "square", SQUARE);
    assert_eq!(copies(&s, &written, 100).len(), 1, "a new revision");
}

#[test]
fn prune_removes_copies_of_closed_or_saved_documents() {
    let d = dirs();
    let mut s = session(&d);
    import_svg(&mut s, "square", SQUARE);
    let first = s.doc().id();
    run(&mut s, "document.new", json!({}));
    import_svg(&mut s, "square", SQUARE);
    let second = s.doc().id();
    assert_ne!(first, second);
    let inst = recovery::claim(d.config.path(), 1).unwrap();
    assert_eq!(write_all(&s, inst.dir(), 1), 2);
    prune(inst.dir(), &BTreeSet::from([second])).unwrap();
    assert_eq!(
        names(inst.dir()),
        vec![
            format!("{second}.flatcraft"),
            format!("{second}.json"),
            "instance.lock".to_string()
        ]
    );
}

#[test]
fn a_live_instance_is_never_listed_and_a_dead_one_is() {
    let d = dirs();
    let cfg = d.config.path();
    let mut s = session(&d);
    import_svg(&mut s, "square", SQUARE);
    let a = recovery::claim(cfg, 1).unwrap();
    write_all(&s, a.dir(), 50);
    assert!(found(cfg, None).is_empty(), "a holds its lock");
    let a_dir = a.dir().to_path_buf();
    drop(a); // The lock is released, the folder stays: a crashed process.
    let b = recovery::claim(cfg, 2).unwrap();
    write_all(&s, b.dir(), 60);
    let list = found(cfg, Some(b.dir()));
    assert_eq!(list.len(), 1, "only the dead folder's copy");
    assert_eq!(list[0].folder, a_dir);
    assert_eq!(list[0].doc_id, s.doc().id());
    assert_eq!(list[0].entry.saved_unix_s, 50);
    assert!(list[0].archive().is_file());
    // b's own copy is never listed, not even without `own`: it is locked.
    assert_eq!(found(cfg, None).len(), 1);
}

#[test]
fn found_lists_the_newest_first_and_skips_a_broken_sidecar() {
    let d = dirs();
    let cfg = d.config.path();
    let mut s = session(&d);
    import_svg(&mut s, "square", SQUARE);
    for (ms, now) in [(1, 10), (2, 30), (3, 20)] {
        let i = recovery::claim(cfg, ms).unwrap();
        write_all(&s, i.dir(), now);
    }
    let broken = recovery::claim(cfg, 4).unwrap();
    write_all(&s, broken.dir(), 40);
    fs::write(broken.dir().join(format!("{}.json", s.doc().id())), b"{").unwrap();
    drop(broken);
    let times: Vec<u64> = found(cfg, None)
        .iter()
        .map(|r| r.entry.saved_unix_s)
        .collect();
    assert_eq!(times, vec![30, 20, 10]);
}

#[test]
fn an_empty_dead_folder_is_removed() {
    let d = dirs();
    let cfg = d.config.path();
    let a = recovery::claim(cfg, 1).unwrap();
    let dir = a.dir().to_path_buf();
    drop(a);
    assert!(dir.is_dir());
    assert!(found(cfg, None).is_empty());
    assert!(!dir.exists(), "a dead folder with no copy is removed");
}

#[test]
fn a_normal_exit_removes_the_folder() {
    let d = dirs();
    let a = recovery::claim(d.config.path(), 1).unwrap();
    let dir = a.dir().to_path_buf();
    a.remove().unwrap();
    assert!(!dir.exists());
}

#[test]
fn discard_removes_the_copy_and_then_the_folder() {
    let d = dirs();
    let cfg = d.config.path();
    let mut s = session(&d);
    import_svg(&mut s, "square", SQUARE);
    run(&mut s, "document.new", json!({}));
    import_svg(&mut s, "square", SQUARE);
    let a = recovery::claim(cfg, 1).unwrap();
    write_all(&s, a.dir(), 5);
    let dir = a.dir().to_path_buf();
    drop(a);
    let list = found(cfg, None);
    assert_eq!(list.len(), 2);
    discard(&list[0]).unwrap();
    assert!(!list[0].archive().exists());
    assert!(dir.is_dir(), "one copy is left");
    assert_eq!(found(cfg, None), vec![list[1].clone()]);
    discard(&list[1]).unwrap();
    assert!(!dir.exists(), "no copy left: the folder goes");
    discard(&list[1]).unwrap();
}

/// Saves `s`'s document to `p`, changes it, and leaves a dead recovery
/// folder with its copy taken at `saved`. Returns the recovered copy.
fn crashed_with_a_copy(
    d: &common::Dirs,
    p: &Path,
    saved: impl Fn(&Path) -> u64,
) -> recovery::Recovered {
    let cfg = d.config.path();
    let mut s = session(d);
    let id = import_svg(&mut s, "square", SQUARE);
    run(&mut s, "project.save", json!({ "path": p }));
    // A linked file next to the project, relative to its folder.
    let svg = d.out.path().join("square.svg");
    fs::write(&svg, SQUARE).unwrap();
    run(&mut s, "object.import", json!({ "path": svg }));
    // A field of the document like any other: it survives the round trip.
    s.doc_mut()
        .document
        .get_mut(ObjectId(id))
        .unwrap()
        .cut_alone = true;
    let a = recovery::claim(cfg, 1).unwrap();
    write_all(&s, a.dir(), saved(p));
    drop(a);
    let list = found(cfg, None);
    assert_eq!(list.len(), 1);
    list.into_iter().next().unwrap()
}

#[test]
fn open_recovered_is_dirty_with_its_path() {
    let d = dirs();
    let p = d.out.path().join("p.flatcraft");
    let r = crashed_with_a_copy(&d, &p, |p| mtime_s(p) + 1);
    assert_eq!(r.entry.objects, 2);
    let fresh = Mutex::new(session(&d));
    let out = open_recovered(&fresh, &r).unwrap();
    assert_eq!(out["recovered"], json!(true));
    assert_eq!(out["path"], json!(p));
    assert_eq!(out["objects"], json!(2));
    let s = fresh.lock().unwrap();
    assert_eq!(s.docs.len(), 1, "it replaced the pristine document");
    assert!(s.doc().dirty);
    assert_eq!(s.doc().path.as_deref(), Some(p.as_path()));
    assert_eq!(s.doc().document.objects.len(), 2);
    assert!(s.doc().document.objects[0].cut_alone);
    let link = s.doc().document.objects[1].link.as_ref().unwrap();
    assert_eq!(link.anchor_dir.as_deref(), Some(d.out.path()));
    assert!(!r.archive().exists(), "the copy is gone");
    assert!(!r.folder.exists(), "and its folder with it");
    assert!(p.is_file(), "the person's file is untouched");
}

#[test]
fn a_changed_original_opens_without_its_path() {
    let d = dirs();
    let p = d.out.path().join("p.flatcraft");
    let r = crashed_with_a_copy(&d, &p, mtime_s);
    // The original was saved again after the copy was taken.
    let later = SystemTime::now() + Duration::from_secs(60);
    fs::File::options()
        .write(true)
        .open(&p)
        .unwrap()
        .set_modified(later)
        .unwrap();
    let fresh = Mutex::new(session(&d));
    let out = open_recovered(&fresh, &r).unwrap();
    assert_eq!(out["recovered"], json!(true));
    assert!(out.get("path").is_none());
    let s = fresh.lock().unwrap();
    assert!(s.doc().dirty);
    assert_eq!(s.doc().path, None);
    assert!(!r.archive().exists());
}

#[test]
fn a_gone_original_opens_without_its_path() {
    let d = dirs();
    let p = d.out.path().join("p.flatcraft");
    let r = crashed_with_a_copy(&d, &p, |p| mtime_s(p) + 1);
    fs::remove_file(&p).unwrap();
    let fresh = Mutex::new(session(&d));
    let out = open_recovered(&fresh, &r).unwrap();
    assert!(out.get("path").is_none());
    assert!(fresh.lock().unwrap().doc().dirty);
}

#[test]
fn a_copy_another_window_took_is_not_found() {
    let d = dirs();
    let p = d.out.path().join("p.flatcraft");
    let r = crashed_with_a_copy(&d, &p, |p| mtime_s(p) + 1);
    discard(&r).unwrap();
    let fresh = Mutex::new(session(&d));
    assert!(matches!(
        open_recovered(&fresh, &r),
        Err(flatcraft_engine::CommandError::NotFound(_))
    ));
    assert!(fresh.lock().unwrap().doc().is_pristine());
}

#[test]
fn flush_writes_every_dirty_document() {
    let d = dirs();
    let mut s = session(&d);
    import_svg(&mut s, "square", SQUARE);
    run(&mut s, "document.new", json!({}));
    import_svg(&mut s, "square", SQUARE);
    run(&mut s, "document.new", json!({}));
    assert_eq!(s.docs.len(), 3);
    let inst = recovery::claim(d.config.path(), 1).unwrap();
    let shared = Mutex::new(s);
    assert_eq!(flush(&shared, inst.dir(), 1), 2);
    assert_eq!(names(inst.dir()).len(), 5, "two copies and the lock");
}

#[test]
fn flush_does_not_wait_for_a_held_lock() {
    let d = dirs();
    let mut s = session(&d);
    import_svg(&mut s, "square", SQUARE);
    let inst = recovery::claim(d.config.path(), 1).unwrap();
    let shared = Mutex::new(s);
    let _held = shared.lock().unwrap();
    assert_eq!(flush(&shared, inst.dir(), 1), 0); // Returns at once.
}

#[test]
fn flush_takes_a_poisoned_lock() {
    let d = dirs();
    let mut s = session(&d);
    import_svg(&mut s, "square", SQUARE);
    let inst = recovery::claim(d.config.path(), 1).unwrap();
    let shared = Mutex::new(s);
    let _ = std::panic::catch_unwind(|| {
        let _g = shared.lock().unwrap();
        panic!("poison");
    });
    assert!(shared.is_poisoned());
    assert_eq!(flush(&shared, inst.dir(), 1), 1);
}
