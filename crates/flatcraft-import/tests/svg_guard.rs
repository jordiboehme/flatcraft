//! A bad SVG never hangs or ends FlatCraft. A stack overflow ends the
//! whole process and a busy loop cannot be stopped, so the bad files are
//! imported in a child process with a time limit.

use std::io::{Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use base64::Engine as _;
use flatcraft_import::fonts::plex_fonts;
use flatcraft_import::svg::{SvgImport, import_svg};
use flatcraft_import::{ImportError, ImportWarning};

const HEAD: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" xmlns:s="http://www.w3.org/2000/svg" viewBox="0 0 100 100" width="100" height="100">"#;
const FILE: &str = "FLATCRAFT_TEST_BAD_SVG";
const LIMIT: Duration = Duration::from_secs(20);

/// An arc that would become more curves than a computer can hold.
const ENDLESS_ARC: &str = "M0 0A1e36 1e36 0 1 1 1e32 0";

fn svg(body: &str) -> String {
    format!("{HEAD}{body}</svg>")
}

/// A square corner whose path is closed `n` times too often.
fn closed(n: usize) -> String {
    format!("M0 0H9V9{}", "z".repeat(n + 1))
}

fn gz(bytes: &[u8]) -> Vec<u8> {
    let mut e = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::best());
    e.write_all(bytes).unwrap();
    e.finish().unwrap()
}

fn data_uri(mime: &str, bytes: &[u8]) -> String {
    let data = base64::engine::general_purpose::STANDARD.encode(bytes);
    format!(r#"<image width="9" height="9" xlink:href="data:{mime};base64,{data}"/>"#)
}

fn import(svg: &str) -> Result<SvgImport, ImportError> {
    import_svg(svg.as_bytes(), plex_fonts())
}

/// The child: imports the file named by the parent and prints how it
/// went. Without a parent it does nothing.
#[test]
fn child() {
    let Some(file) = std::env::var_os(FILE) else {
        return;
    };
    let bytes = std::fs::read(Path::new(&file)).unwrap();
    match import_svg(&bytes, plex_fonts()) {
        Ok(i) => println!("RESULT ok {} {:?}", i.paths.len(), i.warnings),
        Err(e) => println!("RESULT error {e}"),
    }
}

/// How the import of `bytes` went in a process of its own: "ok <paths>
/// <warnings>" or "error <text>". Fails when it crashes or takes too long.
fn outcome(what: &str, bytes: &[u8]) -> String {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("bad.svg");
    std::fs::write(&file, bytes).unwrap();
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["child", "--exact", "--nocapture"])
        .env(FILE, &file)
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
            panic!("{what}: not finished after {LIMIT:?}");
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    assert!(status.success(), "{what}: the import ended with {status}");
    let mut out = String::new();
    child.stdout.unwrap().read_to_string(&mut out).unwrap();
    out.lines()
        .find_map(|l| l.split_once("RESULT ").map(|(_, r)| r.to_string()))
        .unwrap_or_else(|| panic!("{what}: no result in {out}"))
}

#[test]
fn an_arc_without_end_is_refused() {
    let text = "error The file has a curve with a radius";
    let arc = format!(r#"<path d="{ENDLESS_ARC}"/>"#);
    let nested = data_uri("image/svg+xml", svg(&arc).as_bytes());
    let cases = [
        ("path", svg(&arc)),
        ("prefix", svg(&format!(r#"<s:path s:d="{ENDLESS_ARC}"/>"#))),
        (
            "text on a path",
            svg(&format!(
                r#"<text><textPath path="{ENDLESS_ARC}">a</textPath></text>"#
            )),
        ),
        (
            "entity",
            format!(
                r#"<!DOCTYPE svg [<!ENTITY a "{ENDLESS_ARC}">]>{}"#,
                svg(r#"<path d="&a;"/>"#)
            ),
        ),
        ("picture", svg(&nested)),
        (
            "picture in a picture",
            svg(&data_uri("text/plain", &gz(svg(&nested).as_bytes()))),
        ),
    ];
    for (what, s) in &cases {
        let got = outcome(what, s.as_bytes());
        assert!(got.starts_with(text), "{what}: {got}");
    }
    let got = outcome("svgz", &gz(cases[0].1.as_bytes()));
    assert!(got.starts_with(text), "svgz: {got}");
}

#[test]
fn a_path_closed_too_often_is_drawn_as_closed_once() {
    let bad = closed(100_000);
    for (what, s) in [
        ("path", svg(&format!(r#"<path d="{bad}"/>"#))),
        (
            "entity in a path",
            format!(
                r#"<!DOCTYPE svg [<!ENTITY z "{}">]>{}"#,
                "z ".repeat(50_000),
                svg(r#"<path d="M0 0H9V9&z;&z;"/>"#)
            ),
        ),
        (
            "path in an entity",
            format!(
                r#"<!DOCTYPE svg [<!ENTITY p '<path d="{bad}"/>'>]>{}"#,
                svg("&p;")
            ),
        ),
    ] {
        assert_eq!(outcome(what, s.as_bytes()), "ok 1 []", "{what}");
        let got = import(&s).unwrap();
        let once = import(&svg(&format!(r#"<path d="{}"/>"#, closed(0)))).unwrap();
        assert_eq!(got.paths, once.paths, "{what}");
    }
    let nested = data_uri(
        "image/svg+xml",
        svg(&format!(r#"<path d="{bad}"/>"#)).as_bytes(),
    );
    let got = outcome("picture", svg(&nested).as_bytes());
    assert!(got.starts_with("ok 0 [ImagesSkipped"), "{got}");
}

/// The path goes on after the closes, and a break in the data stops it
/// where it always did.
#[test]
fn only_the_extra_closes_go() {
    let many = "z Z\n".repeat(200);
    let path = |z: &str, tail: &str| {
        import(&svg(&format!(r#"<path d="M1 1H9V9{z}{tail}"/>"#)))
            .unwrap()
            .paths
    };
    for tail in ["", "h4v4z", "m3 3h4v4zz", "M20 20h4 oops zz h9", "h4&lt;h9"] {
        assert_eq!(path(&many, tail), path("z", tail), "{tail}");
    }
}

#[test]
fn a_few_closes_too_many_import_like_one() {
    let few = import(&svg(r#"<path d="M0 0H9V9z z Zzh3v4zz"/>"#)).unwrap();
    let one = import(&svg(r#"<path d="M0 0H9V9zh3v4z"/>"#)).unwrap();
    assert_eq!(few.paths, one.paths);
}

/// A nearly straight arc from a CAD app: a huge radius, one curve.
#[test]
fn a_nearly_straight_arc_imports() {
    for r in ["1e4", "1e6", "1e9", "1e12"] {
        let i = import(&svg(&format!(r#"<path d="M0 50A{r} {r} 0 0 1 100 50"/>"#))).unwrap();
        assert_eq!(i.paths[0].path.elements().len(), 2, "{r}");
    }
    // Most of the turn on a radius of 1e9 px is still a drawing.
    let i = import(&svg(r#"<path d="M0 50A1e9 1e9 0 1 1 100 50"/>"#)).unwrap();
    assert!((40..60).contains(&i.paths[0].path.elements().len()));
}

/// A radius so large that the turn rounds to nothing draws no curve.
/// svgtypes calls itself for each such arc.
#[test]
fn arcs_that_draw_nothing_are_refused_when_there_are_many() {
    let arcs = |n: usize| {
        let a = "a1e20 1e20 0 0 1 1 0".repeat(n);
        svg(&format!(r#"<path d="M0 0H9{a}H8"/>"#))
    };
    let got = outcome("arcs", arcs(200_000).as_bytes());
    assert!(got.starts_with("error The file has a curve"), "{got}");
    assert_eq!(import(&arcs(3)).unwrap().paths[0].path.elements().len(), 3);
}

/// Circles, ellipses and round corners become curves the same way.
#[test]
fn round_shapes_without_end_are_refused() {
    for shape in [
        r#"<circle r="1e30"/>"#,
        r#"<circle r="1e28in"/>"#,
        r#"<ellipse rx="1" ry="1e30"/>"#,
        r#"<rect width="1e30" height="1e30" rx="1e30"/>"#,
    ] {
        let e = import(&svg(shape)).unwrap_err();
        assert!(matches!(e, ImportError::CurveTooLarge), "{shape}: {e:?}");
    }
    let page = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1e30 1e30" width="9" height="9"><circle r="50%"/></svg>"#;
    assert!(matches!(import(page), Err(ImportError::CurveTooLarge)));
    // A corner radius is cut to half of its side, so this is a plain one.
    for shape in [
        r#"<rect width="9" height="9" rx="1e30"/>"#,
        r#"<circle r="1e9"/>"#,
        r#"<circle r="50%"/>"#,
        r#"<ellipse rx="2em" ry="4"/>"#,
    ] {
        assert_eq!(import(&svg(shape)).unwrap().paths.len(), 1, "{shape}");
    }
}

/// A small file can draw one long path thousands of times.
#[test]
fn copies_count_as_paths_of_their_own() {
    let path = format!(r#"<path id="p" d="M0 0{}"/>"#, "h1".repeat(10_000));
    let uses = |n: usize| svg(&format!("{path}{}", r##"<use href="#p"/>"##.repeat(n)));
    let got = outcome("copies", uses(10_000).as_bytes());
    assert!(
        got.starts_with("error The file draws more than 5 million"),
        "{got}"
    );
    assert_eq!(import(&uses(20)).unwrap().paths.len(), 21);
    // Copies of copies.
    let mut chain = format!(r#"<g id="g0">{path}</g>"#);
    for i in 1..4 {
        let u = format!(r##"<use href="#g{}"/>"##, i - 1).repeat(10);
        chain.push_str(&format!(r#"<g id="g{i}">{u}</g>"#));
    }
    let got = outcome("copies of copies", svg(&chain).as_bytes());
    assert!(got.starts_with("error The file draws more than"), "{got}");
}

/// Copies that point at each other end, as before.
#[test]
fn copies_in_a_circle_end() {
    let s = svg(
        r##"<g id="a"><path d="M0 0L5 5z"/><use href="#b"/></g><g id="b"><use href="#c"/></g><g id="c"><use href="#a"/></g>"##,
    );
    let got = outcome("circle", s.as_bytes());
    assert!(got.contains("nodes limit reached"), "{got}");
}

/// Depth usvg allows must not run out of stack, and more is refused.
#[test]
fn deep_nesting_does_not_end_the_app() {
    let nest = |open: &str, close: &str, inner: &str, n: usize| {
        svg(&format!("{}{inner}{}", open.repeat(n), close.repeat(n)))
    };
    let rect = r#"<rect width="5" height="5"/>"#;
    let s = nest(r#"<svg width="9" height="9">"#, "</svg>", rect, 1000);
    assert!(outcome("svg", s.as_bytes()).starts_with("ok 1"));
    let s = nest("<g>", "</g>", rect, 100_000);
    assert!(outcome("g", s.as_bytes()).contains("nodes limit reached"));
    for (n, want) in [(1000, "ok 0"), (100_000, "error ")] {
        let text = nest("<tspan>", "</tspan>", "a", n);
        let text = text.replacen("<tspan>", "<text>", 1);
        let text = text.replace("</tspan></svg>", "</text></svg>");
        let got = outcome("text", text.as_bytes());
        assert!(got.starts_with(want), "{n}: {got}");
    }
    // Clips that are clipped by the next one.
    let mut s = String::new();
    for i in 0..10_000 {
        s.push_str(&format!(
            r##"<clipPath id="c{i}" clip-path="url(#c{})">{rect}</clipPath>"##,
            i + 1
        ));
    }
    s.push_str(&format!(r##"<g clip-path="url(#c0)">{rect}</g>"##));
    assert!(outcome("clips", svg(&s).as_bytes()).starts_with("ok 1"));
}

/// Pictures in the file share one limit for what they unpack to.
#[test]
fn a_picture_that_unpacks_to_too_much_is_refused() {
    let big = format!("{HEAD}{}</svg>", " ".repeat(60 * 1024 * 1024));
    let s = svg(&data_uri("image/svg+xml", &gz(big.as_bytes())));
    let got = outcome("picture", s.as_bytes());
    assert!(got.contains("more than 50 MB"), "{got}");
}

/// A picture that is no SVG, or a broken one, is as before.
#[test]
fn pictures_are_counted_as_before() {
    let good = svg(r#"<circle r="9"/>"#);
    let marked = format!("\u{feff}{good}");
    for (mime, bytes, counted) in [
        ("image/svg+xml", good.as_bytes().to_vec(), true),
        ("text/plain", good.as_bytes().to_vec(), true),
        ("text/plain", marked.as_bytes().to_vec(), true),
        ("text/plain", gz(good.as_bytes()), true),
        ("text/plain", b"GIF89a\x01\0\x01\0\0\0\0".to_vec(), true),
        ("text/plain", b"hello".to_vec(), false),
        ("image/svg+xml", b"<svg".to_vec(), false),
    ] {
        let i = import(&svg(&data_uri(mime, &bytes))).unwrap();
        let has = i
            .warnings
            .contains(&ImportWarning::ImagesSkipped { count: 1 });
        assert_eq!(has, counted, "{mime} {:?}", i.warnings);
    }
}
