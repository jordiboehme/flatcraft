//! A bad SVG is refused on every way into the engine: `object.import`,
//! `object.import_svg`, a paste, and the embedded source of a project.
//! Each runs in a child process with a time limit, because a stack
//! overflow ends the process and a busy loop cannot be stopped.

use crate::common;

use std::io::{Read, Write};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use base64::Engine as _;
use common::{Dirs, dirs, run, session};
use flatcraft_core::document::{ObjectId, Source};
use flatcraft_engine::session::{Origin, Session};
use serde_json::{Value, json};

const WAY: &str = "FLATCRAFT_TEST_BAD_SVG_WAY";
const LIMIT: Duration = Duration::from_secs(120);

fn svg(d: &str) -> String {
    format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="50" height="50"><path d="{d}"/></svg>"#
    )
}

/// An arc that would become more curves than a computer can hold.
fn endless() -> String {
    svg("M0 0A1e36 1e36 0 1 1 1e32 0")
}

/// A path closed far too often.
fn closed() -> String {
    svg(&format!("M0 0H9V9{}", "z".repeat(100_000)))
}

fn result(s: &mut Session, id: &str, params: Value) -> String {
    match s.execute(id, params, Origin::User) {
        Ok(v) => format!("ok {v}"),
        Err(e) => format!("error {e}"),
    }
}

/// Opens a project whose one object has `source` embedded, and says how
/// many paths it has then and what the warnings are.
fn open(d: &Dirs, source: &str) -> String {
    let mut s = session(d);
    let r = run(
        &mut s,
        "object.import_svg",
        json!({ "svg": svg("M0 0H9V9z"), "name": "box" }),
    );
    let id = ObjectId(r["id"].as_u64().unwrap());
    let doc = &mut s.doc_mut().document;
    let Source::Svg { bytes, .. } = &mut doc.get_mut(id).unwrap().source else {
        panic!("not an SVG source");
    };
    *bytes = source.as_bytes().to_vec().into();
    let path = d.out.path().join("bad.flatcraft");
    run(&mut s, "project.save", json!({ "path": path }));
    let mut s = session(d);
    let r = run(&mut s, "project.open", json!({ "path": path }));
    let paths: usize = s
        .doc()
        .document
        .objects
        .iter()
        .map(|o| o.geometry.len())
        .sum();
    format!(
        "ok {} objects, {paths} paths {}",
        r["objects"], r["warnings"]
    )
}

/// The child: goes the way the parent names and prints how it went.
/// Without a parent it does nothing.
#[test]
fn child() {
    let Ok(way) = std::env::var(WAY) else {
        return;
    };
    let d = dirs();
    let mut s = session(&d);
    let got = match way.as_str() {
        "import_svg" => result(
            &mut s,
            "object.import_svg",
            json!({ "svg": endless(), "name": "bad" }),
        ),
        "import_svg closed" => result(
            &mut s,
            "object.import_svg",
            json!({ "svg": closed(), "name": "bad" }),
        ),
        "svgz" => {
            let path = d.out.path().join("bad.svgz");
            let file = std::fs::File::create(&path).unwrap();
            let mut gz = flate2::write::GzEncoder::new(file, flate2::Compression::best());
            gz.write_all(endless().as_bytes()).unwrap();
            gz.finish().unwrap();
            result(&mut s, "object.import", json!({ "path": path }))
        }
        "paste" => {
            let data = base64::engine::general_purpose::STANDARD.encode(endless());
            result(
                &mut s,
                "object.paste_data",
                json!({ "kind": "svg", "data": data }),
            )
        }
        "open" => open(&d, &endless()),
        "open closed" => open(&d, &closed()),
        way => panic!("{way}"),
    };
    println!("RESULT {got}");
}

fn outcome(way: &str) -> String {
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["svg_guard::child", "--exact", "--nocapture"])
        .env(WAY, way)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let start = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        if start.elapsed() > LIMIT {
            child.kill().unwrap();
            child.wait().unwrap();
            panic!("{way}: not finished after {LIMIT:?}");
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    assert!(status.success(), "{way}: ended with {status}");
    let mut out = String::new();
    child.stdout.unwrap().read_to_string(&mut out).unwrap();
    out.lines()
        .find_map(|l| l.split_once("RESULT ").map(|(_, r)| r.to_string()))
        .unwrap_or_else(|| panic!("{way}: no result in {out}"))
}

#[test]
fn importing_a_bad_svg_says_what_to_do() {
    for way in ["import_svg", "svgz"] {
        let got = outcome(way);
        assert!(
            got.starts_with("error Failed: ")
                && got.contains("The file has a curve with a radius far too large"),
            "{way}: {got}"
        );
        assert!(got.ends_with("import the file again."), "{way}: {got}");
    }
    let got = outcome("paste");
    assert!(
        got.starts_with("error Failed: The pasted data has a curve"),
        "{got}"
    );
    let got = outcome("import_svg closed");
    assert!(got.starts_with("ok "), "{got}");
}

/// The project opens, the object stays without its shape, and a warning
/// says why.
#[test]
fn a_project_with_a_bad_source_opens() {
    let got = outcome("open");
    assert!(got.starts_with("ok 1 objects, 0 paths"), "{got}");
    assert!(
        got.contains("box: cannot rebuild the shape: the file has a curve"),
        "{got}"
    );
    let got = outcome("open closed");
    assert_eq!(got, "ok 1 objects, 1 paths []");
}
