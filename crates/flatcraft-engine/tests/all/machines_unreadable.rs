//! A machines file that cannot be read: the session says so, never writes
//! over it, keeps a copy of a damaged one and takes it back once readable.

use std::path::Path;

use flatcraft_device::ProfileStore;
use flatcraft_engine::machines::{FILE_NAME, Machines};
use flatcraft_engine::machines_problem::ProblemKind;
use flatcraft_engine::prefs::Preferences;
use flatcraft_engine::session::{Origin, Session};
use serde_json::{Value, json};

const DAMAGED: &str = "[[machine]]\nname = \n";

fn start(dir: &Path) -> Session {
    let profiles = ProfileStore::load(&dir.join("profiles")).unwrap();
    Session::new(profiles, Preferences::default(), false, dir.to_path_buf())
}

/// Two machines of the person's own, written to `dir`; the file's text.
fn two_machines(dir: &Path) -> String {
    let mut m = Machines::seeded(None);
    m.list[0].name = "Desk plotter".into();
    let mut other = Machines::seeded(None).list.remove(0);
    other.name = "Garage plotter".into();
    m.list.push(other);
    m.save(dir).unwrap();
    text(dir)
}

fn text(dir: &Path) -> String {
    std::fs::read_to_string(dir.join(FILE_NAME)).unwrap()
}

fn copy_name(n: u32) -> String {
    let today = jiff::ZonedDateTime::now().date();
    match n {
        1 => format!("machines.damaged-{today}.toml"),
        n => format!("machines.damaged-{today}-{n}.toml"),
    }
}

fn copies(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with("machines.damaged"))
        .collect();
    names.sort();
    names
}

fn names(s: &Session) -> Vec<String> {
    s.machines.list.iter().map(|m| m.name.clone()).collect()
}

fn list(s: &mut Session) -> Value {
    s.execute("machines.list", json!({}), Origin::Agent)
        .unwrap()
}

#[test]
fn a_damaged_file_at_start_is_said_and_a_copy_is_kept() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join(FILE_NAME), DAMAGED).unwrap();
    let s = start(dir.path());
    let p = s.machines_problem().expect("a problem");
    assert_eq!(p.kind, ProblemKind::Damaged);
    assert!(p.defaults);
    assert!(p.reason.contains("line 2, column"), "{}", p.reason);
    assert!(!p.reason.contains('\n'), "{}", p.reason);
    assert_eq!(p.kept.as_deref(), Some(copy_name(1).as_str()));
    assert_eq!(names(&s), ["File Output"]);
    assert_eq!(text(dir.path()), DAMAGED);
    let kept = std::fs::read_to_string(dir.path().join(copy_name(1))).unwrap();
    assert_eq!(kept, DAMAGED);
}

#[test]
fn a_change_never_writes_over_a_damaged_file() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join(FILE_NAME), DAMAGED).unwrap();
    let s = start(dir.path());
    let id = s.machines.list[0].id.clone();
    let mut mine = s.machines.clone();
    let written = mine.set_folder(dir.path(), &id, &dir.path().join("out"));
    assert!(written.is_err());
    assert_eq!(text(dir.path()), DAMAGED);
}

#[test]
fn a_copy_is_made_once_and_never_replaced() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join(FILE_NAME), DAMAGED).unwrap();
    start(dir.path());
    let again = start(dir.path());
    assert_eq!(copies(dir.path()), [copy_name(1)]);
    assert_eq!(again.machines_problem().unwrap().kept, Some(copy_name(1)));
    let other = "not = [toml";
    std::fs::write(dir.path().join(FILE_NAME), other).unwrap();
    let third = start(dir.path());
    assert_eq!(third.machines_problem().unwrap().kept, Some(copy_name(2)));
    let first = std::fs::read_to_string(dir.path().join(copy_name(1))).unwrap();
    assert_eq!(first, DAMAGED);
}

#[test]
fn an_empty_file_is_damaged_and_has_nothing_to_keep() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join(FILE_NAME), "").unwrap();
    let s = start(dir.path());
    let p = s.machines_problem().expect("a problem");
    assert_eq!(p.kind, ProblemKind::Damaged);
    assert_eq!(p.kept, None);
    assert_eq!(names(&s), ["File Output"]);
}

#[test]
fn a_folder_of_that_name_is_not_called_damaged() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join(FILE_NAME)).unwrap();
    let s = start(dir.path());
    let p = s.machines_problem().expect("a problem");
    assert_eq!(p.kind, ProblemKind::Folder);
    assert_eq!(p.kept, None);
    assert!(copies(dir.path()).is_empty());
}

#[cfg(unix)]
#[test]
fn a_file_without_permission_is_not_called_damaged_and_is_noticed_later() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    two_machines(dir.path());
    let path = dir.path().join(FILE_NAME);
    let mode = |m| std::fs::set_permissions(&path, std::fs::Permissions::from_mode(m)).unwrap();
    mode(0o000);
    if std::fs::read(&path).is_ok() {
        return; // root reads it anyway
    }
    let s = start(dir.path());
    let p = s.machines_problem().expect("a problem");
    assert_eq!(p.kind, ProblemKind::NoAccess);
    assert_eq!(p.kept, None);
    // Readable again: only the permissions changed.
    mode(0o600);
    let mut s = s;
    s.follow_tools();
    assert_eq!(s.machines_problem(), None);
    assert_eq!(names(&s), ["Desk plotter", "Garage plotter"]);
    // And gone again while running, long after the file was written.
    std::thread::sleep(std::time::Duration::from_millis(2100));
    list(&mut s);
    mode(0o000);
    list(&mut s);
    assert_eq!(s.machines_problem().unwrap().kind, ProblemKind::NoAccess);
    mode(0o600);
}

#[test]
fn a_missing_file_is_a_new_install() {
    let dir = tempfile::tempdir().unwrap();
    let s = start(dir.path());
    assert_eq!(s.machines_problem(), None);
}

#[test]
fn damage_while_running_keeps_the_machines_and_repair_brings_the_file_back() {
    let dir = tempfile::tempdir().unwrap();
    let good = two_machines(dir.path());
    let mut s = start(dir.path());
    list(&mut s);
    assert_eq!(s.machines_problem(), None);
    std::fs::write(dir.path().join(FILE_NAME), DAMAGED).unwrap();
    list(&mut s);
    let p = s.machines_problem().expect("a problem").clone();
    assert_eq!(p.kind, ProblemKind::Damaged);
    assert!(!p.defaults);
    assert_eq!(p.kept, Some(copy_name(1)));
    assert_eq!(names(&s), ["Desk plotter", "Garage plotter"]);
    // A change only the session has.
    s.machines.list.pop();
    // The very file of before comes back: the machines of the file count.
    std::fs::write(dir.path().join(FILE_NAME), &good).unwrap();
    list(&mut s);
    assert_eq!(s.machines_problem(), None);
    assert_eq!(names(&s), ["Desk plotter", "Garage plotter"]);
    // A new episode has a new number.
    std::fs::write(dir.path().join(FILE_NAME), DAMAGED).unwrap();
    list(&mut s);
    assert_ne!(s.machines_problem().unwrap().episode, p.episode);
}

#[test]
fn a_damaged_file_that_is_moved_away_is_no_problem_any_more() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join(FILE_NAME), DAMAGED).unwrap();
    let mut s = start(dir.path());
    std::fs::remove_file(dir.path().join(FILE_NAME)).unwrap();
    list(&mut s);
    assert_eq!(s.machines_problem(), None);
}

#[test]
fn machines_list_tells_an_agent_about_the_file() {
    let dir = tempfile::tempdir().unwrap();
    let good = two_machines(dir.path());
    let mut s = start(dir.path());
    assert_eq!(list(&mut s).get("file_problem"), None);
    std::fs::write(dir.path().join(FILE_NAME), DAMAGED).unwrap();
    let reply = list(&mut s);
    let said = reply["file_problem"].as_str().expect("file_problem");
    for part in ["damaged", "line 2", "before", copy_name(1).as_str()] {
        assert!(said.contains(part), "{part}: {said}");
    }
    assert_eq!(reply["machines"].as_array().unwrap().len(), 2);
    std::fs::write(dir.path().join(FILE_NAME), good).unwrap();
    assert_eq!(list(&mut s).get("file_problem"), None);
}
