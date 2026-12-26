//! The locks between FlatCraft processes: a probe of the sending lock that
//! meets another probe for a moment does not say "sending elsewhere".

use std::fs::OpenOptions;
use std::time::Duration;

use flatcraft_engine::locks::{SendingLock, sending_elsewhere, sending_lock_path};
use flatcraft_engine::machines::MachineId;

fn handle(dir: &std::path::Path, id: &MachineId) -> std::fs::File {
    let path = sending_lock_path(dir, id);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&path)
        .unwrap()
}

#[test]
fn a_probe_that_meets_a_short_hold_says_free() {
    // Another process's probe holds the lock for a moment only.
    let dir = tempfile::tempdir().unwrap();
    let id = MachineId("m-0123456789abcdef".into());
    let other = handle(dir.path(), &id);
    other.lock().unwrap();
    let release = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(2));
        other.unlock().unwrap();
        drop(other);
    });
    assert!(
        !sending_elsewhere(dir.path(), &id),
        "a short hold is a probe, not a job"
    );
    release.join().unwrap();
}

#[test]
fn a_long_hold_is_sending_elsewhere() {
    let dir = tempfile::tempdir().unwrap();
    let id = MachineId("m-0123456789abcdef".into());
    let other = handle(dir.path(), &id);
    other.lock().unwrap();
    assert!(sending_elsewhere(dir.path(), &id));
    other.unlock().unwrap();
    assert!(!sending_elsewhere(dir.path(), &id));
}

#[test]
fn a_released_sending_lock_is_free_at_once() {
    let dir = tempfile::tempdir().unwrap();
    let id = MachineId("m-0123456789abcdef".into());
    let lock = SendingLock::take(dir.path(), &id).unwrap().unwrap();
    let other = handle(dir.path(), &id);
    assert!(other.try_lock().is_err(), "held");
    drop(lock);
    other.try_lock().expect("free once dropped");
}
