//! A `hidden.toml` that cannot be read is never written over.

use crate::common;

use std::path::PathBuf;

use common::{Dirs, dirs, run, session};
use flatcraft_engine::materials::{CutValues, HiddenPoint, SaveFrom};
use flatcraft_engine::session::Session;
use flatcraft_materials::OwnLayer;
use flatcraft_materials::own::OWN_DIR;
use serde_json::json;

const PAPER: &str = "copy-paper";
const DAMAGED: &str = "[[own]]\nid = \n";

fn file(d: &Dirs) -> PathBuf {
    d.config.path().join(OWN_DIR).join("hidden.toml")
}

/// A session with one cut of the person's own, and its point.
fn ready(d: &Dirs) -> (Session, HiddenPoint) {
    let mut s = session(d);
    run(
        &mut s,
        "job.set_plotter",
        json!({ "id": "file-output-gpgl-cameo2" }),
    );
    let machine = s
        .machines
        .for_profile("file-output-gpgl-cameo2")
        .unwrap()
        .id
        .clone();
    let values = CutValues {
        speed: 5,
        force: 11,
        passes: 1,
        blade_depth: Some(2),
    };
    let record_id = s
        .save_as_my_setting(
            PAPER,
            &machine,
            values,
            SaveFrom::Job { force_typed: false },
        )
        .unwrap();
    (s, HiddenPoint::Own { record_id, cut: 0 })
}

/// Hiding and showing `point` are refused and leave the file as it is.
fn refused(d: &Dirs, s: &mut Session, point: &HiddenPoint, bytes: &[u8]) {
    for hidden in [true, false] {
        let said = s.set_hidden(point.clone(), hidden).unwrap_err();
        assert!(
            said.starts_with(
                "Your hidden points file could not be read, so FlatCraft leaves it alone. Repair it or put back a copy, then try again. materials/own/hidden.toml: "
            ),
            "{said}"
        );
    }
    assert_eq!(std::fs::read(file(d)).unwrap(), bytes);
}

#[test]
fn a_damaged_hidden_file_at_start_is_not_written_over() {
    let d = dirs();
    let (mut s, point) = ready(&d);
    std::fs::create_dir_all(file(&d).parent().unwrap()).unwrap();
    std::fs::write(file(&d), DAMAGED).unwrap();
    s.reload_materials();
    refused(&d, &mut s, &point, DAMAGED.as_bytes());
}

#[test]
fn a_hidden_file_damaged_while_running_is_not_written_over() {
    let d = dirs();
    let (mut s, point) = ready(&d);
    s.set_hidden(point.clone(), true).unwrap();
    std::fs::write(file(&d), DAMAGED).unwrap();
    refused(&d, &mut s, &point, DAMAGED.as_bytes());
    // Readable again, it takes changes again.
    std::fs::write(file(&d), "").unwrap();
    s.set_hidden(point.clone(), true).unwrap();
    assert_eq!(OwnLayer::load(d.config.path()).hidden.own.len(), 1);
}

#[cfg(unix)]
#[test]
fn a_hidden_file_without_permission_is_not_written_over() {
    use std::os::unix::fs::PermissionsExt;
    let d = dirs();
    let (mut s, point) = ready(&d);
    s.set_hidden(point.clone(), true).unwrap();
    let bytes = std::fs::read(file(&d)).unwrap();
    let mode = |m| std::fs::set_permissions(file(&d), std::fs::Permissions::from_mode(m)).unwrap();
    mode(0o000);
    if std::fs::read(file(&d)).is_ok() {
        return; // root reads it anyway
    }
    s.reload_materials();
    for hidden in [true, false] {
        assert!(s.set_hidden(point.clone(), hidden).is_err());
    }
    mode(0o600);
    assert_eq!(std::fs::read(file(&d)).unwrap(), bytes);
}
