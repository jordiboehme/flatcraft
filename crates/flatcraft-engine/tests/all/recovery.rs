//! Recovery copies: written per window process, found after a crash,
//! claimed by one window, opened dirty with their path, flushed by the
//! panic hook.

use crate::common;

use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use common::{dirs, import_svg, run, session};
use flatcraft_core::document::ObjectId;
use flatcraft_engine::Session;
use flatcraft_engine::recovery::{
    self, CLAIM_BIT, Entry, UNTITLED, copies, discard, flush, found, prune,
};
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

fn set_mtime(path: &Path, t: SystemTime) {
    fs::File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(t)
        .unwrap();
}

/// Writes every pending copy of `s` into `dir`.
fn write_all(s: &Session, dir: &Path, now: u64) -> usize {
    let pending = copies(s, &HashMap::new(), now);
    for p in &pending {
        p.write(dir).unwrap();
    }
    pending.len()
}

fn pair(id: u64) -> Vec<String> {
    vec![format!("{id}.flatcraft"), format!("{id}.json")]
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
    assert_eq!(names(inst.dir()), pair(id));
    // One process folder and its lock beside it, nothing else.
    let folder = format!("7-{}", std::process::id());
    assert_eq!(
        names(&cfg.join(recovery::DIR)),
        vec![folder.clone(), format!("{folder}.lock")]
    );
    let sidecar: Entry =
        serde_json::from_slice(&fs::read(inst.dir().join(format!("{id}.json"))).unwrap()).unwrap();
    assert_eq!(sidecar, p.entry);
}

#[test]
fn a_saved_document_is_named_after_its_file_and_a_clean_one_has_no_copy() {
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
    // A claimed copy (one being opened) stays.
    let claimed = CLAIM_BIT | 3;
    fs::write(inst.dir().join(format!("{claimed}.flatcraft")), b"x").unwrap();
    fs::write(inst.dir().join(format!("{claimed}.json")), b"{}").unwrap();
    prune(inst.dir(), &BTreeSet::from([second])).unwrap();
    let mut want = pair(second);
    want.extend(pair(claimed));
    want.sort();
    assert_eq!(names(inst.dir()), want);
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
fn a_folder_without_its_lock_file_is_dead() {
    let d = dirs();
    let cfg = d.config.path();
    let mut s = session(&d);
    import_svg(&mut s, "square", SQUARE);
    let dead = cfg.join(recovery::DIR).join("5-1");
    fs::create_dir_all(&dead).unwrap();
    write_all(&s, &dead, 5);
    assert_eq!(found(cfg, None).len(), 1);
}

#[test]
fn an_old_lock_file_without_its_folder_is_removed() {
    let d = dirs();
    let cfg = d.config.path();
    let root = cfg.join(recovery::DIR);
    fs::create_dir_all(&root).unwrap();
    let old = root.join("1-1.lock");
    let new = root.join("2-1.lock");
    fs::write(&old, b"").unwrap();
    fs::write(&new, b"").unwrap();
    set_mtime(&old, SystemTime::now() - Duration::from_secs(3600));
    assert!(found(cfg, None).is_empty());
    assert!(!old.exists(), "a crash before the folder was made");
    assert!(new.exists(), "a process may be making its folder right now");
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
    assert!(names(&cfg.join(recovery::DIR)).is_empty(), "and its lock");
}

#[test]
fn a_normal_exit_removes_the_folder_and_its_lock() {
    let d = dirs();
    let cfg = d.config.path();
    let a = recovery::claim(cfg, 1).unwrap();
    let dir = a.dir().to_path_buf();
    a.remove().unwrap();
    assert!(!dir.exists());
    assert!(names(&cfg.join(recovery::DIR)).is_empty());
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
    assert!(names(&cfg.join(recovery::DIR)).is_empty(), "and its lock");
    // Another window threw it away first: no error.
    discard(&list[1]).unwrap();
}

/// Saves a document to `p`, changes it, and leaves a dead recovery folder
/// with its copy. Returns the recovered copy.
fn crashed_with_a_copy(d: &common::Dirs, p: &Path) -> recovery::Recovered {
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
    write_all(&s, a.dir(), 1000);
    drop(a);
    let list = found(cfg, None);
    assert_eq!(list.len(), 1);
    list.into_iter().next().unwrap()
}

/// A window: its session and its own recovery folder.
fn window(d: &common::Dirs, ms: u64) -> (Mutex<Session>, recovery::Instance) {
    (
        Mutex::new(session(d)),
        recovery::claim(d.config.path(), ms).unwrap(),
    )
}

#[test]
fn open_recovered_is_dirty_with_its_path() {
    let d = dirs();
    let p = d.out.path().join("p.flatcraft");
    let r = crashed_with_a_copy(&d, &p);
    assert_eq!(r.entry.objects, 2);
    let (fresh, own) = window(&d, 2);
    let out = open_recovered(&fresh, &own, &r).unwrap();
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
    assert!(!r.archive().exists(), "the copy left its old folder");
    assert!(!r.folder.exists(), "and the folder with it");
    assert!(p.is_file(), "the person's file is untouched");
    // The copy is the opened document's copy in this window's folder now.
    let id = s.doc().id();
    assert_eq!(names(own.dir()), pair(id));
    let entry: Entry =
        serde_json::from_slice(&fs::read(own.dir().join(format!("{id}.json"))).unwrap()).unwrap();
    assert_eq!(entry.original.as_deref(), Some(p.as_path()));
    assert_eq!(entry.objects, 2);
}

#[test]
fn a_crash_right_after_the_open_loses_nothing() {
    let d = dirs();
    let p = d.out.path().join("p.flatcraft");
    let r = crashed_with_a_copy(&d, &p);
    let (fresh, own) = window(&d, 2);
    open_recovered(&fresh, &own, &r).unwrap();
    drop(own); // A second crash before the first autosave.
    let list = found(d.config.path(), None);
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].entry.objects, 2);
    assert_eq!(list[0].entry.name, "p");
}

#[test]
fn two_windows_never_open_the_same_copy() {
    let d = dirs();
    let p = d.out.path().join("p.flatcraft");
    let r = crashed_with_a_copy(&d, &p);
    let (first, first_own) = window(&d, 2);
    let (second, second_own) = window(&d, 3);
    open_recovered(&first, &first_own, &r).unwrap();
    assert!(matches!(
        open_recovered(&second, &second_own, &r),
        Err(flatcraft_engine::CommandError::NotFound(_))
    ));
    assert!(second.lock().unwrap().doc().is_pristine());
    assert!(names(second_own.dir()).is_empty(), "nothing was claimed");
    // And a discard after the open finds nothing to throw away.
    discard(&r).unwrap();
    assert_eq!(names(first_own.dir()).len(), 2, "the open copy stays");
}

#[test]
fn a_changed_original_opens_without_its_path() {
    let d = dirs();
    let p = d.out.path().join("p.flatcraft");
    let r = crashed_with_a_copy(&d, &p);
    // The original was saved again after the copy was written.
    set_mtime(&p, SystemTime::now() + Duration::from_secs(60));
    let (fresh, own) = window(&d, 2);
    let out = open_recovered(&fresh, &own, &r).unwrap();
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
    let r = crashed_with_a_copy(&d, &p);
    fs::remove_file(&p).unwrap();
    let (fresh, own) = window(&d, 2);
    let out = open_recovered(&fresh, &own, &r).unwrap();
    assert!(out.get("path").is_none());
    assert!(fresh.lock().unwrap().doc().dirty);
}

#[test]
fn an_original_open_in_another_tab_opens_without_its_path() {
    let d = dirs();
    let p = d.out.path().join("p.flatcraft");
    let r = crashed_with_a_copy(&d, &p);
    let (fresh, own) = window(&d, 2);
    run(
        &mut fresh.lock().unwrap(),
        "project.open",
        json!({ "path": p }),
    );
    let out = open_recovered(&fresh, &own, &r).unwrap();
    assert!(out.get("path").is_none());
    let s = fresh.lock().unwrap();
    assert_eq!(s.docs.len(), 2);
    assert_eq!(s.docs[0].path.as_deref(), Some(p.as_path()));
    assert!(!s.docs[0].dirty, "the open tab is untouched");
    assert!(s.doc().dirty);
    assert_eq!(s.doc().path, None);
    let link = s.doc().document.objects[1].link.as_ref().unwrap();
    assert_eq!(
        link.anchor_dir.as_deref(),
        Some(d.out.path()),
        "links still point to the original folder"
    );
    let id = s.doc().id();
    let entry: Entry =
        serde_json::from_slice(&fs::read(own.dir().join(format!("{id}.json"))).unwrap()).unwrap();
    assert_eq!(entry.original, None);
}

#[test]
fn a_copy_another_window_threw_away_is_not_found() {
    let d = dirs();
    let p = d.out.path().join("p.flatcraft");
    let r = crashed_with_a_copy(&d, &p);
    discard(&r).unwrap();
    let (fresh, own) = window(&d, 2);
    assert!(matches!(
        open_recovered(&fresh, &own, &r),
        Err(flatcraft_engine::CommandError::NotFound(_))
    ));
    assert!(fresh.lock().unwrap().doc().is_pristine());
    assert!(names(own.dir()).is_empty());
}

#[test]
fn a_failed_open_puts_the_copy_back() {
    let d = dirs();
    let p = d.out.path().join("p.flatcraft");
    let r = crashed_with_a_copy(&d, &p);
    fs::write(r.archive(), b"not a project").unwrap();
    let (fresh, own) = window(&d, 2);
    assert!(open_recovered(&fresh, &own, &r).is_err());
    assert!(fresh.lock().unwrap().doc().is_pristine());
    assert!(names(own.dir()).is_empty(), "nothing stays in this window");
    assert_eq!(found(d.config.path(), Some(own.dir())), vec![r]);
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
    assert_eq!(names(inst.dir()).len(), 4, "two copies");
}

/// While arrow keys move something beside a group by shape the group waits, and
/// no copy is taken of that. A crash cannot wait: it writes what there is.
#[test]
fn a_design_that_waits_is_copied_later_but_not_lost_in_a_crash() {
    let (mut shop, _, wall) = crate::by_shape_work::with_wall();
    let copies = |s: &Session| recovery::copies(s, &Default::default(), 1).len();
    assert_eq!(copies(&shop.s), 1);
    crate::by_shape_work::nudge(
        &mut shop,
        wall,
        60.0,
        flatcraft_engine::session::Origin::User,
    );
    assert_eq!(copies(&shop.s), 0);
    let dir = shop.d.out.path().join("copies");
    fs::create_dir_all(&dir).unwrap();
    let shared = Mutex::new(shop.s);
    assert_eq!(flush(&shared, &dir, 1), 1);
    assert_eq!(names(&dir).len(), 2);
    let mut s = shared.into_inner().unwrap();
    assert!(s.settle_moves(), "the crash hook settles nothing");
    assert_eq!(copies(&s), 1);
}

#[test]
fn flush_does_not_wait_for_a_held_lock() {
    let d = dirs();
    let mut s = session(&d);
    import_svg(&mut s, "square", SQUARE);
    let inst = recovery::claim(d.config.path(), 1).unwrap();
    let dir: PathBuf = inst.dir().to_path_buf();
    let shared = Arc::new(Mutex::new(s));
    let held = shared.lock().unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    let other = Arc::clone(&shared);
    std::thread::spawn(move || {
        let _ = tx.send(flush(&other, &dir, 1));
    });
    let written = rx
        .recv_timeout(Duration::from_secs(10))
        .expect("flush returns at once");
    assert_eq!(written, 0);
    drop(held);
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

/// A copy whose sidecar cannot be read is not offered, but it is the only
/// one of that work: its folder stays, also after its other copies are gone.
#[test]
fn a_copy_with_an_unreadable_sidecar_is_never_deleted() {
    let d = dirs();
    let cfg = d.config.path();
    let mut s = session(&d);
    import_svg(&mut s, "square", SQUARE);
    let dead = cfg.join(recovery::DIR).join("5-1");
    fs::create_dir_all(&dead).unwrap();
    write_all(&s, &dead, 5);
    let id = found(cfg, None)[0].doc_id;
    let damaged = dead.join(format!("{}.json", id + 1));
    fs::write(&damaged, b"{ not json").unwrap();
    let archive = dead.join(format!("{}.flatcraft", id + 1));
    fs::copy(dead.join(format!("{id}.flatcraft")), &archive).unwrap();
    let all = found(cfg, None);
    assert_eq!(all.len(), 1);
    discard(&all[0]).unwrap();
    assert!(found(cfg, None).is_empty());
    assert!(archive.is_file() && damaged.is_file());
}
