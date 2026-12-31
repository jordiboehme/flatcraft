//! Where the program looks for the handwriting model.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// The model for a program that knows where it is.
fn handwriting_model(exe: &Path, env: Option<OsString>) -> PathBuf {
    flatcraft::handwriting_model::handwriting_model(Some(exe), env).unwrap()
}

const NAME: &str = "handwriting/ductus-base-1.fchw";

fn touch(path: PathBuf) -> PathBuf {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, "").unwrap();
    path
}

/// A program as it is installed on this system, in `dir`, and its model.
fn installed(dir: &Path) -> (PathBuf, PathBuf) {
    if cfg!(target_os = "macos") {
        let app = dir.join("FlatCraft.app/Contents");
        let exe = touch(app.join("MacOS/flatcraft"));
        (exe, app.join("Resources").join(NAME))
    } else {
        (touch(dir.join("flatcraft")), dir.join(NAME))
    }
}

#[test]
fn the_model_is_found() {
    let dir = tempfile::tempdir().unwrap();
    // As the system names it: a temporary folder may be a link itself.
    let dir = std::fs::canonicalize(dir.path()).unwrap();
    let (exe, model) = installed(&dir);
    touch(model.clone());
    assert_eq!(handwriting_model(&exe, None), model);
    // An empty variable names nothing.
    assert_eq!(handwriting_model(&exe, Some(OsString::new())), model);
    // The variable goes first, also when its file is not there.
    let other = dir.join("other.fchw");
    assert_eq!(handwriting_model(&exe, Some(other.clone().into())), other);
}

#[cfg(unix)]
#[test]
fn a_linked_program_finds_its_model() {
    let dir = tempfile::tempdir().unwrap();
    let dir = std::fs::canonicalize(dir.path()).unwrap();
    let (exe, model) = installed(&dir);
    touch(model.clone());
    let bin = dir.join("elsewhere/bin");
    std::fs::create_dir_all(&bin).unwrap();
    std::os::unix::fs::symlink(&exe, bin.join("flatcraft")).unwrap();
    assert_eq!(handwriting_model(&bin.join("flatcraft"), None), model);
}

#[test]
fn a_debug_build_looks_in_the_repository_at_last() {
    let dir = tempfile::tempdir().unwrap();
    let dir = std::fs::canonicalize(dir.path()).unwrap();
    let (exe, model) = installed(&dir);
    let found = handwriting_model(&exe, None);
    if cfg!(debug_assertions) {
        assert!(found.ends_with(Path::new("target").join(NAME)), "{found:?}");
        assert!(!found.starts_with(&dir));
    } else {
        assert_eq!(found, model);
    }
}

#[test]
fn a_program_that_does_not_know_its_place_has_no_model() {
    use flatcraft::handwriting_model::handwriting_model;
    for exe in [None, Some(""), Some("flatcraft"), Some("bin/flatcraft")] {
        let exe = exe.map(Path::new);
        assert_eq!(handwriting_model(exe, None), None, "{exe:?}");
        // The variable still names one.
        let named = handwriting_model(exe, Some("/some/model.fchw".into()));
        assert_eq!(named, Some("/some/model.fchw".into()));
    }
}

/// The script that fetches the model, the two packaging scripts and the
/// program agree on the file's name.
#[test]
fn the_packages_ship_the_file_the_app_looks_for() {
    let fetch = include_str!("../../../../.github/scripts/handwriting-model.sh");
    let file = NAME.strip_prefix("handwriting/").unwrap();
    // By line: a checkout on Windows has CRLF line ends.
    assert!(fetch.lines().any(|l| l == format!("name={file}")), "{file}");
    for script in [
        include_str!("../../../../.github/scripts/pack.sh"),
        include_str!("../../../../.github/scripts/macos-app.sh"),
    ] {
        assert!(script.contains(file), "{file}");
    }
}

/// The lines of old projects have only the name inside the model file, and a
/// computer without that file must still know it. The names in `hand.txt`
/// and the sum belong to this file: a new model changes the sum. Then look
/// at step 5 of "To take a new model" in docs/release.md.
#[test]
fn the_name_inside_the_model_is_known_without_it() {
    let fetch = include_str!("../../../../.github/scripts/handwriting-model.sh");
    let sum = "sha256=8809b1fd281e7d27ce2fc771a75adbcb2a80c820534e70a6ad7c8cc655a4ffb7";
    assert!(fetch.lines().any(|l| l == sum), "another model");
    let written = include_str!("samples/drawn/hand.txt");
    let name = written.lines().next().unwrap().strip_prefix("model ");
    let without = flatcraft_engine::handwriting::Handwriter::none();
    assert_eq!(Some(without.built_in_name()), name);
}
