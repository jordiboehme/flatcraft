//! The bundled third-party licence list (`assets/licenses/THIRD-PARTY.txt`,
//! shown by About > Licenses) matches `cargo tree`: every crate the app
//! links on any platform, with its version and licence.
//!
//! After a dependency change, rewrite the file with
//! `FLATCRAFT_BLESS_LICENSES=1 cargo test -p flatcraft --test all licenses::`.

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::process::Command;

const HEADER: &str = "\
FlatCraft is free software under the MPL-2.0. It stands on the shoulders of
these works. Thank you, makers.

Fonts
  IBM Plex Sans, IBM Plex Sans Hebrew, IBM Plex Sans Arabic and IBM Plex Mono
  - OFL-1.1 (assets/fonts/OFL.txt)

Icons
  Lucide 1.96.0 - ISC (assets/icons/LICENSE)

Rust crates (every platform, from cargo tree)
";

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// The list as it should be: the crates `cargo tree` gives for the
/// `flatcraft` package through normal dependencies on every target (build
/// and dev dependencies are not shipped), without the workspace's own
/// crates. `cargo tree` resolves the features of the app alone, as it is
/// built and as `cargo deny` checks it; the `resolve` of `cargo metadata`
/// unifies them over the whole workspace and listed crates the app does
/// not link (arboard, clipboard-win, error-code).
fn expected() -> String {
    let cargo = option_env!("CARGO").unwrap_or("cargo");
    let out = Command::new(cargo)
        .args([
            "tree",
            "--locked",
            "--package",
            "flatcraft",
            "--edges",
            "normal",
            "--target",
            "all",
            "--prefix",
            "none",
            "--format",
            "{p}|{l}",
            // Plain text whatever the environment says: CI sets
            // CARGO_TERM_COLOR=always, and the coloured " (*)" of a crate
            // seen before then no longer matched its plain form.
            "--color",
            "never",
            "--manifest-path",
        ])
        .arg(root().join("Cargo.toml"))
        .output()
        .expect("cargo runs");
    assert!(
        out.status.success(),
        "cargo tree failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let mut rows = BTreeSet::new();
    for line in String::from_utf8(out.stdout)
        .expect("cargo tree prints UTF-8")
        .lines()
    {
        let line = line.trim_end_matches(" (*)");
        let Some((package, license)) = line.split_once('|') else {
            continue;
        };
        // A proc macro says so: "serde_derive v1.0.229 (proc-macro)". It
        // runs at build time, but the code it writes is in the app, so it
        // is listed too.
        let package = package.trim_end_matches(" (proc-macro)");
        // A workspace crate names its path: "flatcraft-core v0.1.0 (/...)".
        if package.contains(" (") {
            continue;
        }
        let Some((name, version)) = package.split_once(" v") else {
            continue;
        };
        let license = if license.is_empty() {
            "custom licence file"
        } else {
            license
        };
        rows.insert((name.to_string(), version.to_string(), license.to_string()));
    }
    assert!(
        rows.len() > 100,
        "cargo tree listed only {} crates",
        rows.len()
    );
    let mut out = HEADER.to_string();
    for (name, version, license) in rows {
        out.push_str(&format!("  {name} {version} - {license}\n"));
    }
    out
}

#[test]
fn bundled_licence_list_matches_cargo_tree() {
    let want = expected();
    let path = root().join("assets/licenses/THIRD-PARTY.txt");
    if std::env::var_os("FLATCRAFT_BLESS_LICENSES").is_some() {
        std::fs::write(&path, &want).unwrap();
    }
    let have = std::fs::read_to_string(&path)
        .unwrap_or_default()
        .replace("\r\n", "\n");
    if have != want {
        // The lines only one side has, so a failure on CI shows its cause.
        let have_lines: BTreeSet<&str> = have.lines().collect();
        let want_lines: BTreeSet<&str> = want.lines().collect();
        let only = |a: &BTreeSet<&str>, b: &BTreeSet<&str>| {
            a.difference(b)
                .take(10)
                .map(|l| format!("  {l:?}"))
                .collect::<Vec<_>>()
                .join("\n")
        };
        panic!(
            "assets/licenses/THIRD-PARTY.txt is out of date. Run \
             FLATCRAFT_BLESS_LICENSES=1 cargo test -p flatcraft --test all licenses::\n\
             only in the file (first 10):\n{}\nonly in cargo tree (first 10):\n{}",
            only(&have_lines, &want_lines),
            only(&want_lines, &have_lines)
        );
    }
    assert_eq!(
        flatcraft::ui::about::THIRD_PARTY.replace("\r\n", "\n"),
        want
    );
    assert!(!want.contains('\u{2014}'));
}
