//! CI runs the tests only when a change touches more than documentation
//! (the `changes` job in `.github/workflows/ci.yml`). A test that reads a
//! file the classifier calls documentation would then be skipped when that
//! file changes, and a pull request could merge green and leave main red.
//! This test reads the classifier's patterns from ci.yml and checks every
//! file the code and the tests read outside the crates against them.

use std::path::{Component, Path, PathBuf};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// The patterns of the classifier's `case`, in order, with their verdict.
fn classifier() -> Vec<(Vec<String>, String)> {
    let ci = std::fs::read_to_string(root().join(".github/workflows/ci.yml")).unwrap();
    let start = ci.find("case \"$f\" in").expect("the classifier's case");
    let end = start + ci[start..].find("esac").expect("its esac");
    let mut rules = Vec::new();
    for line in ci[start..end].lines().skip(1) {
        let line = line.trim();
        let Some((patterns, rest)) = line.split_once(')') else {
            continue;
        };
        let Some(verdict) = rest.trim().strip_prefix("verdict=") else {
            continue;
        };
        let verdict = verdict.trim_end_matches(";;").trim().to_string();
        rules.push((patterns.split('|').map(str::to_string).collect(), verdict));
    }
    assert!(rules.len() >= 5, "the classifier was not found: {rules:?}");
    rules
}

/// A `case` pattern match: `*` matches any text, slashes included.
fn glob(pattern: &str, text: &str) -> bool {
    match pattern.split_once('*') {
        None => pattern == text,
        Some((head, tail)) => {
            text.starts_with(head)
                && (0..=text.len() - head.len()).any(|i| {
                    text.is_char_boundary(head.len() + i) && glob(tail, &text[head.len() + i..])
                })
        }
    }
}

fn verdict(rules: &[(Vec<String>, String)], path: &str) -> String {
    rules
        .iter()
        .find(|(patterns, _)| patterns.iter().any(|p| glob(p, path)))
        .map_or_else(|| "none".to_string(), |(_, v)| v.clone())
}

/// `path` without `.` and `..`, relative to the repository root.
fn normal(path: &Path) -> Option<String> {
    let root = std::fs::canonicalize(root()).unwrap();
    let mut out = PathBuf::new();
    for c in path.components() {
        match c {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            other => out.push(other),
        }
    }
    let rel = out.strip_prefix(&root).ok()?;
    Some(rel.to_string_lossy().replace('\\', "/"))
}

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(dir).unwrap().flatten() {
        let p = e.path();
        if p.is_dir() {
            if p.file_name().is_some_and(|n| n != "target") {
                rust_files(&p, out);
            }
        } else if p.extension().is_some_and(|x| x == "rs") {
            out.push(p);
        }
    }
}

/// The string literals of `line`.
fn literals(line: &str) -> Vec<&str> {
    line.split('"').skip(1).step_by(2).collect()
}

/// Every file outside `crates/` and `xtask/` the code reads: the paths of
/// `include_str!` and `include_bytes!`, and the string literals that name
/// a document or a folder of them (a test that reads or scans it at run
/// time). A folder counts as a file in it.
fn read_paths() -> Vec<(String, String)> {
    let root = std::fs::canonicalize(root()).unwrap();
    let mut files = Vec::new();
    rust_files(&root.join("crates"), &mut files);
    rust_files(&root.join("xtask"), &mut files);
    let mut found = Vec::new();
    for f in &files {
        // This file names documents only to test the classifier.
        if f.ends_with("tests/all/ci_paths.rs") {
            continue;
        }
        let text = std::fs::read_to_string(f).unwrap();
        for line in text.lines() {
            let code = line.split("//").next().unwrap_or("");
            for lit in literals(code) {
                let named = if code.contains("include_str!(") || code.contains("include_bytes!(") {
                    normal(&f.parent().unwrap().join(lit))
                } else {
                    let bare = lit.trim_start_matches("../");
                    let doc = ["README.md", "DESIGN.md", "docs", "site", "release-notes"]
                        .iter()
                        .any(|d| bare == *d || bare.starts_with(&format!("{d}/")));
                    doc.then(|| bare.to_string())
                };
                let Some(path) = named else { continue };
                if path.starts_with("crates/") || path.starts_with("xtask/") {
                    continue;
                }
                let path = if root.join(&path).is_dir() {
                    format!("{path}/any.md")
                } else {
                    path
                };
                found.push((path, f.strip_prefix(&root).unwrap().display().to_string()));
            }
        }
    }
    found
}

#[test]
fn the_classifier_reads_as_expected() {
    let rules = classifier();
    for (path, want) in [
        ("crates/flatcraft/src/main.rs", "code"),
        (".github/workflows/ci.yml", "code"),
        ("Cargo.toml", "code"),
        ("CONTRIBUTING.md", "docs"),
        ("release-notes/0.1.0.md", "docs"),
        ("LICENSE", "docs"),
        ("site/index.html", "code"),
        ("site/404.html", "docs"),
    ] {
        assert_eq!(verdict(&rules, path), want, "{path}");
    }
}

#[test]
fn every_file_a_test_reads_runs_the_tests() {
    let rules = classifier();
    let read = read_paths();
    for must in [
        "README.md",
        "DESIGN.md",
        "docs/materials.md",
        "site/assets/css/site.css",
        "site/index.html",
    ] {
        assert!(
            read.iter().any(|(p, _)| p == must),
            "{must} not found in {read:?}"
        );
    }
    let skipped: Vec<_> = read
        .iter()
        .filter(|(p, _)| verdict(&rules, p) != "code")
        .collect();
    assert!(
        skipped.is_empty(),
        "these files are read by the code, but a change to only them skips the tests in CI; add them to the classifier's code patterns in .github/workflows/ci.yml: {skipped:?}"
    );
}

/// The Rust version is written in four places: rust-toolchain.toml (what
/// rustup installs), Cargo.toml's rust-version and the cargo-deny steps of
/// ci.yml and security.yml (their container does not read the toolchain
/// file). They must agree.
#[test]
fn the_rust_version_is_the_same_everywhere() {
    let read = |p: &str| std::fs::read_to_string(root().join(p)).unwrap();
    let value = |text: &str, key: &str| -> Vec<String> {
        text.lines()
            .filter_map(|l| l.trim().strip_prefix(key))
            .map(|v| {
                v.trim()
                    .trim_start_matches('=')
                    .trim()
                    .trim_matches(|c| c == '"' || c == '\'')
                    .to_string()
            })
            .collect()
    };
    let toolchain = value(&read("rust-toolchain.toml"), "channel");
    assert_eq!(toolchain.len(), 1, "{toolchain:?}");
    let want = &toolchain[0];
    for (file, key) in [
        ("Cargo.toml", "rust-version"),
        (".github/workflows/ci.yml", "rust-version:"),
        (".github/workflows/security.yml", "rust-version:"),
    ] {
        let found = value(&read(file), key);
        assert!(!found.is_empty(), "no {key} in {file}");
        for v in found {
            assert_eq!(&v, want, "{file} says {v}, rust-toolchain.toml says {want}");
        }
    }
}

/// No test reaches the real OS clipboard: no file under `crates/*/tests/`
/// names the clipboard crate or the window's real clipboard, and neither
/// do the unit tests of `src/ui/sysclip.rs`. The words are built with
/// `concat!`, so this file does not name them itself.
#[test]
fn no_test_touches_the_real_clipboard() {
    let words = [
        concat!("clipboard", "_rs"),
        concat!("Native", "Clipboard"),
        concat!("Clipboard", "Context"),
    ];
    let root = std::fs::canonicalize(root()).unwrap();
    let mut files = Vec::new();
    for e in std::fs::read_dir(root.join("crates")).unwrap().flatten() {
        let tests = e.path().join("tests");
        if tests.is_dir() {
            rust_files(&tests, &mut files);
        }
    }
    assert!(
        files
            .iter()
            .any(|f| f.ends_with("flatcraft/tests/all/paste.rs")),
        "the window's tests were not found"
    );
    let mut found = Vec::new();
    for f in &files {
        let text = std::fs::read_to_string(f).unwrap();
        for w in words {
            if text.contains(w) {
                found.push(format!("{} names {w}", f.display()));
            }
        }
    }
    let sysclip = std::fs::read_to_string(root.join("crates/flatcraft/src/ui/sysclip.rs")).unwrap();
    let tests = sysclip
        .find("#[cfg(test)]")
        .map(|at| &sysclip[at..])
        .expect("the unit tests of sysclip.rs");
    for w in words {
        if tests.contains(w) {
            found.push(format!("the unit tests of sysclip.rs name {w}"));
        }
    }
    assert!(found.is_empty(), "{found:?}");
}
