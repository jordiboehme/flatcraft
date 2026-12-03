//! The person's Cut switch (`Object::cut_enabled`) is read only where the
//! allow-list says. Everything else asks whether an object is cut through
//! `flatcraft_engine::offset::object_is_cut` (or reads a `JobObject`, whose
//! `cut_enabled` is that value), so an original a linked outline greys is
//! left out everywhere alike.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// The source trees the guard walks, under `crates/`.
const TREES: [&str; 2] = ["flatcraft-core/src", "flatcraft-engine/src"];

/// The allow-list: `file | trimmed line | reason`, one per line. The line
/// may hold `|` itself, so the file ends at the first ` | ` and the reason
/// starts after the last one.
fn allowed() -> BTreeSet<(String, String)> {
    let text = include_str!("cut_switch_allow.txt");
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(|l| {
            let parts = l
                .split_once(" | ")
                .and_then(|(file, rest)| Some((file, rest.rsplit_once(" | ")?)));
            let Some((file, (line, reason))) = parts else {
                panic!("allow-list line needs file | line | reason: {l}");
            };
            assert!(reason.len() > 10, "allow-list entry needs a reason: {l}");
            (file.trim().to_string(), line.trim().to_string())
        })
        .collect()
}

fn sources(dir: &Path, out: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        if p.is_dir() {
            sources(&p, out);
        } else if p.extension().is_some_and(|x| x == "rs") {
            out.push(p);
        }
    }
}

/// Every line of the walked trees that names `cut_enabled` outside a
/// comment and a string (a command description only tells of the field),
/// as (file relative to `crates/`, trimmed line).
fn found() -> BTreeSet<(String, String)> {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let mut files = Vec::new();
    for tree in TREES {
        sources(&crates.join(tree), &mut files);
    }
    let mut out = BTreeSet::new();
    for f in files {
        let src = strip_comments(&std::fs::read_to_string(&f).unwrap());
        let rel = f
            .strip_prefix(crates)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        for line in src
            .lines()
            .filter(|l| without_strings(l).contains("cut_enabled"))
        {
            out.insert((rel.clone(), line.trim().to_string()));
        }
    }
    out
}

#[test]
fn only_the_allowed_lines_read_the_cut_switch() {
    let found = found();
    let allowed = allowed();
    let add: Vec<String> = found
        .difference(&allowed)
        .map(|(f, l)| format!("{f} | {l} | <reason>"))
        .collect();
    let remove: Vec<String> = allowed
        .difference(&found)
        .map(|(f, l)| format!("{f} | {l}"))
        .collect();
    assert!(
        add.is_empty() && remove.is_empty(),
        "Read whether an object is cut with flatcraft_engine::offset::object_is_cut \
         (or links::greyed and links::is_cut in a loop), not with cut_enabled.\n\
         Lines not in tests/cut_switch_allow.txt:\n{}\n\
         Allowed lines that are gone:\n{}",
        add.join("\n"),
        remove.join("\n")
    );
}

#[test]
fn the_guard_skips_comments_and_strings() {
    let src = "a.cut_enabled // cut_enabled\n/* cut_enabled\n */ b\n\"cut_enabled\": o.cut_enabled\n\"// cut_enabled \\\" cut_enabled\"";
    let lines: Vec<String> = strip_comments(src)
        .lines()
        .filter(|l| without_strings(l).contains("cut_enabled"))
        .map(|l| l.trim().to_string())
        .collect();
    assert_eq!(
        lines,
        vec!["a.cut_enabled", "\"cut_enabled\": o.cut_enabled"]
    );
}

/// `line` with the text of its string literals left out.
fn without_strings(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut in_str = false;
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' if in_str => {
                chars.next();
            }
            '"' => {
                in_str = !in_str;
                out.push(c);
            }
            _ if in_str => {}
            _ => out.push(c),
        }
    }
    out
}

// Copied from crates/flatcraft/tests/design_rules.rs.

/// The source with its `/* */` comments blanked out, keeping the line
/// count.
fn strip_block_comments(src: &str) -> String {
    let mut out = String::with_capacity(src.len());
    let mut rest = src;
    while let Some(at) = rest.find("/*") {
        out.push_str(&rest[..at]);
        match rest[at..].find("*/") {
            Some(end) => {
                // Keep the line count.
                let gone = &rest[at..at + end + 2];
                out.extend(gone.chars().filter(|c| *c == '\n'));
                rest = &rest[at + end + 2..];
            }
            None => {
                rest = "";
            }
        }
    }
    out.push_str(rest);
    out
}

/// The source with its `//` comments blanked out (strings kept).
fn strip_comments(src: &str) -> String {
    let src = strip_block_comments(src);
    let mut out = String::with_capacity(src.len());
    for line in src.lines() {
        let b = line.as_bytes();
        let mut in_str = false;
        let mut cut = b.len();
        let mut i = 0;
        while i < b.len() {
            match b[i] {
                b'\\' if in_str => i += 1,
                b'"' => in_str = !in_str,
                b'\'' if !in_str && i + 2 < b.len() && b[i + 2] == b'\'' => i += 2,
                b'/' if !in_str && b.get(i + 1) == Some(&b'/') => {
                    cut = i;
                    break;
                }
                _ => {}
            }
            i += 1;
        }
        out.push_str(&line[..cut]);
        out.push('\n');
    }
    out
}
