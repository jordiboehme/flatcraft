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
const LIMIT: Duration = Duration::from_secs(120);
/// The most memory a child may take, where `ps` can tell.
const LIMIT_KB: u64 = 2_000_000;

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

/// The memory the process `pid` holds, in KB; 0 where `ps` cannot tell.
fn memory_kb(pid: u32) -> u64 {
    let ps = Command::new("ps")
        .args(["-o", "rss=", "-p", &pid.to_string()])
        .output();
    ps.ok()
        .and_then(|o| String::from_utf8_lossy(&o.stdout).trim().parse().ok())
        .unwrap_or(0)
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
        let kb = memory_kb(child.id());
        if start.elapsed() > LIMIT || kb > LIMIT_KB {
            child.kill().unwrap();
            child.wait().unwrap();
            panic!("{what}: stopped after {:?} with {kb} KB", start.elapsed());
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
    let picture = "error A picture in the file is too large or too detailed";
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
        let text = if what.starts_with("picture") {
            picture
        } else {
            text
        };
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
    assert!(got.starts_with("error A picture in the file"), "{got}");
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

/// `n` circles inside `open` and `close`.
fn circles(open: &str, circle: &str, n: usize) -> String {
    svg(&format!("{open}{}</g>", circle.repeat(n)))
}

/// A radius in the size of the font is as large as the font, wherever its
/// size is set.
#[test]
fn a_radius_in_a_huge_font_is_refused() {
    let em = r#"<circle r="1em"/>"#;
    let sheet = |css: &str| format!("<style>{css}</style><g>");
    for (open, circle) in [
        (r#"<g font-size="1e38">"#.to_string(), em),
        (r#"<g style="fill:red;font-size:1e38px">"#.into(), em),
        (r#"<g style="font:1e38px a">"#.into(), em),
        (sheet("g{font-size:1e38px}"), em),
        (sheet("g{font-size:/*;*/1e38px}"), em),
        (r#"<g font-size="1e38">"#.into(), r#"<circle r="2ex"/>"#),
    ] {
        let s = circles(&open, circle, 300);
        let got = outcome(&open, s.as_bytes());
        assert!(
            got.starts_with("error The file has a curve"),
            "{open}: {got}"
        );
    }
    let grown = r#"<g font-size="1e19em">"#;
    let s = circles(&grown.repeat(2), em, 300).replace("</g>", "</g></g>");
    let got = outcome("grown", s.as_bytes());
    assert!(got.starts_with("error The file has a curve"), "{got}");
    // Plain sizes, in fonts and in a page of percentages.
    for open in [
        r##"<g font-size="2em" style="fill:#1e90ff;line-height:125%">"##,
        r#"<g font-size="larger">"#,
        "<style>g{font-size:16px;stroke:#1e38aa}</style><g>",
    ] {
        let i = import(&circles(open, em, 2)).unwrap();
        assert_eq!(i.paths.len(), 2, "{open}");
    }
}

/// Percentages of percentages grow without a large number in the file.
#[test]
fn a_radius_of_a_grown_viewport_is_refused() {
    let page = r#"<svg width="1e19%" height="1e19%">"#;
    let s = svg(&format!(r#"{page}{page}<circle r="50%"/></svg></svg>"#));
    assert!(matches!(import(&s), Err(ImportError::CurveTooLarge)));
}

/// usvg skips attributes of a foreign namespace, so they hide nothing and
/// harm nothing.
#[test]
fn attributes_of_other_apps_do_not_count() {
    let with = |body: &str| svg(&format!(r#"<g xmlns:x="urn:x">{body}</g>"#));
    let bad = with(&r#"<circle x:r="1" r="1e38"/>"#.repeat(300));
    let got = outcome("circle", bad.as_bytes());
    assert!(got.starts_with("error The file has a curve"), "{got}");
    let line = "1 2 3 4 ".repeat(20_000);
    let bad = with(&format!(
        r##"<polyline id="p" x:points="1 2" points="{line}"/>{}"##,
        r##"<use href="#p"/>"##.repeat(2000)
    ));
    let got = outcome("points", bad.as_bytes());
    assert!(got.starts_with("error The file draws more"), "{got}");
    let fine = with(&format!(
        r#"<circle x:r="1e38" r="1"/><path x:d="{ENDLESS_ARC}" d="M0 0H9V9"/>"#
    ));
    assert_eq!(import(&fine).unwrap().paths.len(), 2);
}

/// Letters become outlines, so copies of a text count like copies of a
/// path.
#[test]
fn copies_of_text_count() {
    let text = |n: usize| {
        format!(
            r#"<text id="t" font-family="IBM Plex Sans">{}</text>"#,
            "a".repeat(n)
        )
    };
    let uses = r##"<use href="#t"/>"##;
    let refs = r##"<text><tref xlink:href="#t"/></text>"##;
    let inner = text(300_000).replace(
        "</text>",
        &format!("{}</text>", r##"<tref xlink:href="#t"/>"##.repeat(3000)),
    );
    for (what, body) in [
        ("use", text(10_000) + &uses.repeat(300)),
        ("tref", text(1_000_000) + &refs.repeat(3000)),
        ("tref in its own text", inner),
        (
            "tref to no text",
            format!(
                r#"<desc id="t">{}</desc>{}"#,
                "a".repeat(1_000_000),
                refs.repeat(3000)
            ),
        ),
    ] {
        let got = outcome(what, svg(&body).as_bytes());
        assert!(
            got.starts_with("error The file draws more"),
            "{what}: {got}"
        );
    }
    let i = import(&svg(&(text(500) + &uses.repeat(3) + refs))).unwrap();
    assert!(!i.paths.is_empty());
}

/// A marker is drawn on every point of a line.
#[test]
fn markers_count_on_every_point() {
    let marker = |id: &str, n: usize, more: &str| {
        format!(
            r#"<marker id="{id}" overflow="visible"><path {more} d="M0 0{}"/></marker>"#,
            "h1".repeat(n)
        )
    };
    let line = |more: &str, n: usize| format!(r#"<path {more} d="M0 0{}"/>"#, "h1".repeat(n));
    let mid = r##"marker-mid="url(#m)""##;
    let style = r##"style="marker : url(#m)""##;
    let m = marker("m", 3000, "");
    let nested = marker("n", 100, "")
        + &marker("m", 100, r##"marker-mid="url(#n)""##)
        + &marker("o", 100, mid);
    for (what, body) in [
        ("attribute", format!("{m}{}", line(mid, 30_000))),
        ("style", format!("{m}{}", line(style, 30_000))),
        ("group", format!("{m}<g {mid}>{}</g>", line("", 30_000))),
        (
            "sheet",
            format!(
                "<style>path{{marker-mid:url(#m)}}</style>{m}{}",
                line("", 30_000)
            ),
        ),
        (
            "nested",
            format!(r##"{nested}{}"##, line(r##"marker-mid="url(#o)""##, 100)),
        ),
        (
            "ends",
            format!(
                r##"{m}<g marker-end="url(#m)">{}</g>"##,
                line("", 1).repeat(30_000)
            ),
        ),
    ] {
        let got = outcome(what, svg(&body).as_bytes());
        assert!(
            got.starts_with("error The file draws more"),
            "{what}: {got}"
        );
    }
    // An arrow at the end of a long line is drawn once.
    let arrow = r##"marker-end="url(#m)""##;
    let i = import(&svg(&format!("{m}{}", line(arrow, 30_000)))).unwrap();
    assert_eq!(i.paths.len(), 2);
}

/// The same picture placed often is read once.
#[test]
fn a_picture_placed_often_counts_once() {
    let big = format!("{HEAD}{}</svg>", " ".repeat(5 * 1024 * 1024));
    let image =
        data_uri("image/svg+xml", &gz(big.as_bytes())).replacen("<image", r#"<image id="i""#, 1);
    let s = svg(&format!("{image}{}", r##"<use href="#i"/>"##.repeat(20)));
    let i = import(&s).unwrap();
    assert!(
        i.warnings
            .contains(&ImportWarning::ImagesSkipped { count: 21 }),
        "{:?}",
        i.warnings
    );
}
