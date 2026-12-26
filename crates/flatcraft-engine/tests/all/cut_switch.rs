//! The person's Cut switch (`Object::cut_enabled`) is read only where the
//! allow-list says. Everything else asks whether an object is cut through
//! `flatcraft_engine::offset::object_is_cut` (or reads a `JobObject`, whose
//! `cut_enabled` is that value, or in the window `ObjView::is_cut`), so an
//! original a linked outline greys is left out everywhere alike.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// The source trees the guard walks, under `crates/`.
const TREES: [&str; 5] = [
    "flatcraft-core/src",
    "flatcraft-engine/src",
    "flatcraft-mcp/src",
    "flatcraft-sim/src",
    "flatcraft/src",
];

/// (file relative to `crates/`, trimmed line) with how often it is there.
type Lines = BTreeMap<(String, String), usize>;

/// The allow-list: `file | trimmed line | count | reason`, one per line,
/// where count is how many times the line is in the file. The line may
/// hold `|` itself, so the file ends at the first ` | `, and the reason
/// and the count come after the last two.
fn allowed() -> Lines {
    let text = include_str!("../cut_switch_allow.txt");
    let mut out = Lines::new();
    for l in text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
    {
        let parts = l.split_once(" | ").and_then(|(file, rest)| {
            let (rest, reason) = rest.rsplit_once(" | ")?;
            let (line, count) = rest.rsplit_once(" | ")?;
            Some((file, line, count.trim().parse::<usize>().ok()?, reason))
        });
        let Some((file, line, count, reason)) = parts else {
            panic!("allow-list line needs file | line | count | reason: {l}");
        };
        assert!(count > 0, "allow-list count must be at least 1: {l}");
        assert!(reason.len() > 10, "allow-list entry needs a reason: {l}");
        let key = (file.trim().to_string(), line.trim().to_string());
        assert!(
            out.insert(key, count).is_none(),
            "allow-list line given twice (raise its count instead): {l}"
        );
    }
    out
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

/// The lines of `src` (trimmed, comments left out) that name
/// `cut_enabled` outside comments and strings (a command description only
/// tells of the field).
fn readers(src: &str) -> Vec<String> {
    let (code, bare) = strip(src);
    code.lines()
        .zip(bare.lines())
        .filter(|(_, b)| b.contains("cut_enabled"))
        .map(|(l, _)| l.trim().to_string())
        .collect()
}

/// Every reader line of the walked trees, with how often it is there.
fn found() -> Lines {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let mut files = Vec::new();
    for tree in TREES {
        let dir = crates.join(tree);
        // A tree moved or renamed must not leave the guard walking nothing.
        assert!(dir.is_dir(), "the guard walks {tree}, which is not there");
        sources(&dir, &mut files);
    }
    let mut out = Lines::new();
    for f in files {
        let rel = f
            .strip_prefix(crates)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        for line in readers(&std::fs::read_to_string(&f).unwrap()) {
            *out.entry((rel.clone(), line)).or_default() += 1;
        }
    }
    out
}

#[test]
fn only_the_allowed_lines_read_the_cut_switch() {
    let found = found();
    let allowed = allowed();
    let mut wrong = Vec::new();
    for ((f, l), n) in &found {
        match allowed.get(&(f.clone(), l.clone())) {
            None => wrong.push(format!("not allowed, add: {f} | {l} | {n} | <reason>")),
            Some(m) if m != n => wrong.push(format!(
                "{f} | {l}: found {n} times, allowed {m} (a new reader, or one gone: fix the count only if it reads through object_is_cut's rule)"
            )),
            Some(_) => {}
        }
    }
    for ((f, l), m) in &allowed {
        if !found.contains_key(&(f.clone(), l.clone())) {
            wrong.push(format!("gone, remove: {f} | {l} | {m}"));
        }
    }
    assert!(
        wrong.is_empty(),
        "Read whether an object is cut with flatcraft_engine::offset::object_is_cut \
         (or links::greyed and links::is_cut in a loop, or ObjView::is_cut in the window), \
         not with cut_enabled. \
         tests/cut_switch_allow.txt is off:\n{}",
        wrong.join("\n")
    );
}

#[test]
fn the_guard_skips_comments_and_strings() {
    let src = concat!(
        "a.cut_enabled // cut_enabled\n",
        "/* cut_enabled\n */ b\n",
        "\"cut_enabled\": o.cut_enabled\n",
        "\"// cut_enabled \\\" cut_enabled\"\n",
        "c == '\"' && o.cut_enabled\n",
        "let t = \"one line\n",
        "cut_enabled in a string\n",
        "\"; x.cut_enabled\n",
        "r#\"cut_enabled \" cut_enabled\"#; fn f<'a>(o: &'a O) { o.cut_enabled }\n",
        "'\\'' == q && y.cut_enabled\n",
        "r##\"a=\"http://x\" \"#0\"## + z.cut_enabled // cut_enabled\n",
    );
    assert_eq!(
        readers(src),
        vec![
            "a.cut_enabled",
            "\"cut_enabled\": o.cut_enabled",
            "c == '\"' && o.cut_enabled",
            "\"; x.cut_enabled",
            "r#\"cut_enabled \" cut_enabled\"#; fn f<'a>(o: &'a O) { o.cut_enabled }",
            "'\\'' == q && y.cut_enabled",
            "r##\"a=\"http://x\" \"#0\"## + z.cut_enabled",
        ]
    );
}

/// `src` without its comments, twice: once with its string and char
/// literals as they are, once with their text blanked out. Both keep the
/// line count. Knows raw strings (`r#"..."#`), strings over several lines,
/// escapes, char literals (`'"'`, `'\''`) and lifetimes (`'a`).
fn strip(src: &str) -> (String, String) {
    let c: Vec<char> = src.chars().collect();
    let (mut code, mut bare) = (String::new(), String::new());
    let ident = |ch: char| ch.is_alphanumeric() || ch == '_';
    // Copies c[from..to] to `code`, and only its line breaks to `bare`.
    let literal = |code: &mut String, bare: &mut String, from: usize, to: usize| {
        let to = to.min(c.len());
        code.extend(&c[from..to]);
        bare.extend(c[from..to].iter().filter(|ch| **ch == '\n'));
    };
    let mut i = 0;
    while i < c.len() {
        let next = c.get(i + 1).copied();
        // A raw string: r"..." or r#"..."#.
        if c[i] == 'r' && (i == 0 || !ident(c[i - 1])) {
            let mut j = i + 1;
            while j < c.len() && c[j] == '#' {
                j += 1;
            }
            if j < c.len() && c[j] == '"' {
                let hashes = j - i - 1;
                let mut k = j + 1;
                while k < c.len()
                    && !(c[k] == '"'
                        && c[k + 1..].iter().take_while(|h| **h == '#').count() >= hashes)
                {
                    k += 1;
                }
                let end = k + 1 + hashes;
                literal(&mut code, &mut bare, i, end);
                i = end;
                continue;
            }
        }
        match c[i] {
            '/' if next == Some('/') => {
                while i < c.len() && c[i] != '\n' {
                    i += 1;
                }
            }
            '/' if next == Some('*') => {
                let mut k = i + 2;
                while k + 1 < c.len() && !(c[k] == '*' && c[k + 1] == '/') {
                    if c[k] == '\n' {
                        code.push('\n');
                        bare.push('\n');
                    }
                    k += 1;
                }
                i = k + 2;
            }
            '"' => {
                let mut k = i + 1;
                while k < c.len() && c[k] != '"' {
                    k += if c[k] == '\\' { 2 } else { 1 };
                }
                literal(&mut code, &mut bare, i, k + 1);
                i = k + 1;
            }
            '\'' if next == Some('\\') => {
                let mut k = i + 3;
                while k < c.len() && c[k] != '\'' {
                    k += 1;
                }
                literal(&mut code, &mut bare, i, k + 1);
                i = k + 1;
            }
            '\'' if c.get(i + 2) == Some(&'\'') => {
                literal(&mut code, &mut bare, i, i + 3);
                i += 3;
            }
            ch => {
                code.push(ch);
                bare.push(ch);
                i += 1;
            }
        }
    }
    (code, bare)
}
