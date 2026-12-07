//! What the system clipboard holds, and which kinds FlatCraft can paste
//! from it, in the order Paste tries them.

/// The private format FlatCraft's Copy writes next to what other apps get.
/// It holds the copying window's token.
pub const MARKER: &str = "io.github.jordiboehme.flatcraft.objects";

/// The names an SVG goes by on the clipboard.
pub const SVG: &[&str] = &["image/svg+xml", "public.svg-image"];
/// The names a PDF goes by.
pub const PDF: &[&str] = &[
    "com.adobe.pdf",
    "application/pdf",
    "Portable Document Format",
];
/// The names of an encoded PNG.
pub const PNG: &[&str] = &["public.png", "image/png", "PNG"];
/// The names of an encoded TIFF.
pub const TIFF: &[&str] = &["public.tiff", "image/tiff"];
/// The names of an encoded JPEG.
pub const JPEG: &[&str] = &["public.jpeg", "image/jpeg", "JFIF"];
/// The names of rich text.
pub const RTF: &[&str] = &["public.rtf", "text/rtf", "Rich Text Format"];
/// The names of HTML.
pub const HTML: &[&str] = &["public.html", "text/html", "HTML Format"];
/// The names of a copied file (a Finder or Explorer copy).
pub const FILES: &[&str] = &[
    "public.file-url",
    "NSFilenamesPboardType",
    "text/uri-list",
    "CF_HDROP",
];
/// The names of a file's icon, which Finder puts next to a copied file.
pub const FILE_ICON: &[&str] = &["com.apple.icns"];

/// What a look at the clipboard found.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Found {
    /// The names of every format on the clipboard.
    pub formats: Vec<String>,
    /// Plain text is there.
    pub text: bool,
    /// A picture is there (any image the platform gives).
    pub image: bool,
    /// A file link is there.
    pub files: bool,
    /// The local paths the file links point to, as the clipboard gives
    /// them (they may be gone).
    pub paths: Vec<String>,
    /// The bytes of FlatCraft's marker, when it is there.
    pub marker: Option<Vec<u8>>,
}

/// A kind of thing Paste can make from the clipboard.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    /// FlatCraft's own objects, from the object clipboard.
    Objects,
    Svg,
    Pdf,
    /// A picture, traced.
    Picture,
    /// Text with the font facts of RTF or HTML.
    RichText,
    PlainText,
    /// The files the clipboard links to, imported as a drop on the mat.
    Files,
}

/// What [`kinds`] asks only when it matters, because it costs a read of
/// the text or a look at the disk.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Clues {
    /// The plain text is an SVG document.
    pub svg_text: bool,
    /// The plain text only names the linked files (Finder and the file
    /// managers put the names or paths next to a copied file).
    pub text_names_files: bool,
    /// A linked file is there and Import takes it.
    pub importable_file: bool,
}

/// Why nothing on the clipboard can be pasted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unusable {
    /// The clipboard is empty.
    Nothing,
    /// Only links to files Import does not take, or to files that are gone.
    FileLink,
    /// Something FlatCraft cannot read.
    Unknown,
}

/// Every kind on the clipboard, in the order Paste tries them: own
/// objects, SVG, PDF, picture, rich text, plain text, and the linked
/// files only when none of those is there.
///
/// - Own objects count when the marker holds `token` and the object
///   clipboard holds something (`has_objects`), or when the clipboard is
///   empty and the object clipboard is not.
/// - A file link never hides another kind: an app such as Pixelmator Pro
///   puts a link to a file it wrote next to the picture itself.
/// - What Finder and the file managers put next to a copied file is not
///   what was copied: the file's icon ([`FILE_ICON`] with a link) is no
///   picture, and text that only names the linked files
///   ([`Clues::text_names_files`]) is no text.
/// - The linked files ([`Kind::Files`]) count only alone, and only when
///   one of them can be imported ([`Clues::importable_file`]).
/// - Plain text that looks like SVG ([`Clues::svg_text`]) counts as SVG
///   and not as text.
/// - Rich text needs plain text as well.
///
/// The `clues` are asked once, and only with a file link, or with text
/// and no SVG format.
pub fn kinds(
    found: &Found,
    token: &[u8],
    has_objects: bool,
    clues: impl FnOnce() -> Clues,
) -> Vec<Kind> {
    let file = has_file(found);
    let svg_format = first_name(found, SVG).is_some();
    let clues = if file || (found.text && !svg_format) {
        clues()
    } else {
        Clues::default()
    };
    let ours = has_objects && found.marker.as_deref() == Some(token);
    let empty = found.marker.is_none() && unusable(found) == Unusable::Nothing;
    let mut kinds = Vec::new();
    if ours || (has_objects && empty) {
        kinds.push(Kind::Objects);
    }
    kinds.extend(others(found, file, &clues));
    if kinds.is_empty() && file && clues.importable_file {
        kinds.push(Kind::Files);
    }
    kinds
}

/// The kinds other apps put on the clipboard, in order, without what
/// stands for a copied file (`file`).
fn others(found: &Found, file: bool, clues: &Clues) -> Vec<Kind> {
    let mut kinds = Vec::new();
    let svg_format = first_name(found, SVG).is_some();
    let text_is_svg = found.text && !svg_format && clues.svg_text;
    if svg_format || text_is_svg {
        kinds.push(Kind::Svg);
    }
    if first_name(found, PDF).is_some() {
        kinds.push(Kind::Pdf);
    }
    let picture = [PNG, TIFF, JPEG]
        .iter()
        .any(|n| first_name(found, n).is_some());
    let file_icon = file && first_name(found, FILE_ICON).is_some();
    if (found.image || picture) && !file_icon {
        kinds.push(Kind::Picture);
    }
    let file_names = file && clues.text_names_files;
    if found.text && !text_is_svg && !file_names {
        if first_name(found, RTF).is_some() || first_name(found, HTML).is_some() {
            kinds.push(Kind::RichText);
        }
        kinds.push(Kind::PlainText);
    }
    kinds
}

/// Whether a copied file is on the clipboard.
pub fn has_file(found: &Found) -> bool {
    found.files || first_name(found, FILES).is_some()
}

/// Whether `text` only names the linked files (`paths`): each of its
/// lines (one at least) is one of them, as a path, a `file://` URI or a
/// file name.
pub fn names_files(text: &str, paths: &[String]) -> bool {
    let is_one = |line: &str| {
        let path = file_uri_path(line).unwrap_or_else(|| line.to_string());
        paths.iter().any(|p| *p == path || file_name(p) == line)
    };
    // One name per line, the lines ended by `\n`, `\r\n` or `\r`.
    let mut lines = text
        .split(['\n', '\r'])
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .peekable();
    lines.peek().is_some() && lines.all(is_one)
}

/// The last part of `path`, after a `/` or a `\`.
fn file_name(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

/// The local path of a `file://` URI, its `%xx` escapes decoded; `None`
/// for anything else.
pub fn file_uri_path(uri: &str) -> Option<String> {
    let rest = uri.strip_prefix("file://")?;
    // file://localhost/path and file:///path; another host is no local file.
    let rest = rest.strip_prefix("localhost").unwrap_or(rest);
    if !rest.starts_with('/') {
        return None;
    }
    let bytes = rest.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = |b: u8| (b as char).to_digit(16);
        match (bytes[i], bytes.get(i + 1), bytes.get(i + 2)) {
            (b'%', Some(&h), Some(&l)) if hex(h).is_some() && hex(l).is_some() => {
                out.push((hex(h)? * 16 + hex(l)?) as u8);
                i += 3;
            }
            (b, _, _) => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8(out).ok()
}

/// Whether `text` is an SVG document: after blanks it starts with `<svg`,
/// or with `<?xml` and holds `<svg` in its first 4096 characters.
pub fn looks_like_svg(text: &str) -> bool {
    let text = text.trim_start_matches('\u{feff}').trim_start();
    if svg_tag(text) {
        return true;
    }
    if !text.starts_with("<?xml") {
        return false;
    }
    let head: String = text.chars().take(4096).collect();
    head.match_indices("<svg")
        .any(|(at, _)| svg_tag(&head[at..]))
}

/// Whether `text` starts with an `<svg` tag (and not, say, `<svgfont`).
fn svg_tag(text: &str) -> bool {
    text.strip_prefix("<svg").is_some_and(|rest| {
        rest.chars()
            .next()
            .is_none_or(|c| c.is_whitespace() || c == '>' || c == '/')
    })
}

/// The first of `names` that the clipboard holds.
pub fn first_name<'a>(found: &Found, names: &[&'a str]) -> Option<&'a str> {
    names
        .iter()
        .copied()
        .find(|name| found.formats.iter().any(|f| f == name))
}

/// Why the clipboard gives nothing to paste.
pub fn unusable(found: &Found) -> Unusable {
    if has_file(found) {
        Unusable::FileLink
    } else if found.formats.is_empty() && !found.text && !found.image {
        Unusable::Nothing
    } else {
        Unusable::Unknown
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOKEN: &[u8] = b"bb";

    fn found(names: &[&str], text: bool, image: bool) -> Found {
        Found {
            formats: names.iter().map(|n| (*n).to_string()).collect(),
            text,
            image,
            ..Found::default()
        }
    }

    fn ours(mut f: Found) -> Found {
        f.marker = Some(TOKEN.to_vec());
        f
    }

    fn never() -> Clues {
        panic!("the clues must not be asked here")
    }

    fn no() -> Clues {
        Clues::default()
    }

    fn svg_text() -> Clues {
        Clues {
            svg_text: true,
            ..Clues::default()
        }
    }

    #[test]
    fn the_order_is_objects_svg_pdf_picture_text() {
        let f = ours(found(
            &[MARKER, SVG[0], PDF[0], PNG[0], RTF[0], HTML[0]],
            true,
            true,
        ));
        assert_eq!(
            kinds(&f, TOKEN, true, never),
            [
                Kind::Objects,
                Kind::Svg,
                Kind::Pdf,
                Kind::Picture,
                Kind::RichText,
                Kind::PlainText
            ]
        );
    }

    #[test]
    fn each_kind_alone_is_found() {
        for name in SVG {
            assert_eq!(
                kinds(&found(&[name], false, false), TOKEN, false, no),
                [Kind::Svg],
                "{name}"
            );
        }
        for name in PDF {
            assert_eq!(
                kinds(&found(&[name], false, false), TOKEN, false, no),
                [Kind::Pdf],
                "{name}"
            );
        }
        for name in PNG.iter().chain(TIFF).chain(JPEG) {
            assert_eq!(
                kinds(&found(&[name], false, false), TOKEN, false, no),
                [Kind::Picture],
                "{name}"
            );
        }
        assert_eq!(
            kinds(&found(&[], false, true), TOKEN, false, no),
            [Kind::Picture]
        );
        for name in RTF.iter().chain(HTML) {
            assert_eq!(
                kinds(&found(&[name], true, false), TOKEN, false, no),
                [Kind::RichText, Kind::PlainText],
                "{name}"
            );
        }
        assert_eq!(
            kinds(&found(&[], true, false), TOKEN, false, no),
            [Kind::PlainText]
        );
    }

    #[test]
    fn text_only_wins_when_nothing_else_is_there() {
        assert_eq!(
            kinds(&found(&[PDF[0]], true, false), TOKEN, false, no),
            [Kind::Pdf, Kind::PlainText]
        );
        assert_eq!(
            kinds(&found(&[], true, true), TOKEN, false, no),
            [Kind::Picture, Kind::PlainText]
        );
    }

    #[test]
    fn svg_as_text_counts_as_svg_and_not_as_text() {
        let mut asked = 0;
        let k = kinds(&found(&[PDF[0], RTF[0]], true, false), TOKEN, false, || {
            asked += 1;
            svg_text()
        });
        assert_eq!(k, [Kind::Svg, Kind::Pdf]);
        assert_eq!(asked, 1);
        assert_eq!(
            kinds(&found(&[SVG[1]], true, false), TOKEN, false, never),
            [Kind::Svg, Kind::PlainText]
        );
        assert_eq!(
            kinds(&found(&[PDF[0]], false, false), TOKEN, false, never),
            [Kind::Pdf]
        );
    }

    #[test]
    fn a_marker_of_another_process_is_not_ours() {
        let mut f = found(&[MARKER, SVG[0]], false, false);
        f.marker = Some(b"aa".to_vec());
        assert_eq!(kinds(&f, TOKEN, true, never), [Kind::Svg]);
        let f = ours(found(&[MARKER, SVG[0]], false, false));
        assert_eq!(kinds(&f, TOKEN, false, never), [Kind::Svg]);
        assert_eq!(kinds(&f, TOKEN, true, never), [Kind::Objects, Kind::Svg]);
        // A foreign marker alone is not an empty clipboard.
        let mut f = found(&[MARKER], false, false);
        f.marker = Some(b"aa".to_vec());
        assert_eq!(kinds(&f, TOKEN, true, never), []);
    }

    #[test]
    fn an_empty_clipboard_falls_back_to_own_objects() {
        assert_eq!(
            kinds(&Found::default(), TOKEN, true, never),
            [Kind::Objects]
        );
        assert_eq!(kinds(&Found::default(), TOKEN, false, never), []);
        assert_eq!(unusable(&Found::default()), Unusable::Nothing);
    }

    /// A file link (the formats Pixelmator and Finder put) next to `names`.
    fn linked(names: &[&str], text: bool, image: bool) -> Found {
        let mut all = vec![FILES[0], FILES[1]];
        all.extend_from_slice(names);
        let mut f = found(&all, text, image);
        f.files = true;
        f.paths = vec!["/tmp/Gruppe.tiff".into()];
        f
    }

    #[test]
    fn a_file_link_never_hides_a_usable_format() {
        // Pixelmator Pro: a link to the temporary file it wrote, and the
        // picture itself.
        let f = linked(
            &[TIFF[0], "com.pixelmatorteam.pixelmator.layers"],
            false,
            true,
        );
        assert_eq!(kinds(&f, TOKEN, false, no), [Kind::Picture]);
        assert_eq!(kinds(&f, TOKEN, true, no), [Kind::Picture]);
        let f = linked(&[SVG[0], PDF[0]], true, false);
        assert_eq!(
            kinds(&f, TOKEN, false, no),
            [Kind::Svg, Kind::Pdf, Kind::PlainText]
        );
        // Our own marker still wins.
        assert_eq!(
            kinds(
                &ours(linked(&[MARKER, SVG[0]], false, false)),
                TOKEN,
                true,
                no
            ),
            [Kind::Objects, Kind::Svg]
        );
    }

    #[test]
    fn only_a_file_link_gives_the_files_when_one_can_be_imported() {
        let importable = || Clues {
            importable_file: true,
            ..Clues::default()
        };
        let f = linked(&[], false, false);
        assert_eq!(kinds(&f, TOKEN, false, importable), [Kind::Files]);
        assert_eq!(kinds(&f, TOKEN, true, importable), [Kind::Files]);
        assert_eq!(kinds(&f, TOKEN, false, no), []);
        assert_eq!(unusable(&f), Unusable::FileLink);
        // A file name in the formats alone is a file link too.
        let mut f = found(&["CF_HDROP"], false, false);
        f.paths = vec!["C:\\a.svg".into()];
        assert_eq!(kinds(&f, TOKEN, true, importable), [Kind::Files]);
        assert_eq!(kinds(&f, TOKEN, true, no), []);
        assert_eq!(unusable(&f), Unusable::FileLink);
        assert_eq!(
            unusable(&found(&["com.example.private"], false, false)),
            Unusable::Unknown
        );
    }

    #[test]
    fn finder_puts_the_icon_and_the_name_next_to_the_link() {
        // Finder: the link, the file's icon (icns and TIFF) and its name
        // as text. None of those is what was copied.
        let finder = || linked(&[FILE_ICON[0], TIFF[0]], true, true);
        let names = || Clues {
            text_names_files: true,
            importable_file: true,
            ..Clues::default()
        };
        assert_eq!(kinds(&finder(), TOKEN, false, names), [Kind::Files]);
        // A name that is no importable file leaves nothing.
        let names_only = || Clues {
            text_names_files: true,
            ..Clues::default()
        };
        assert_eq!(kinds(&finder(), TOKEN, false, names_only), []);
        assert_eq!(unusable(&finder()), Unusable::FileLink);
        // Words that are not the file's name are words.
        assert_eq!(kinds(&finder(), TOKEN, false, no), [Kind::PlainText]);
        // The icon without a link is a picture.
        assert_eq!(
            kinds(
                &found(&[FILE_ICON[0], TIFF[0]], false, true),
                TOKEN,
                false,
                no
            ),
            [Kind::Picture]
        );
        // The name as text without a link is text, unasked.
        assert_eq!(
            kinds(&found(&[SVG[0]], true, false), TOKEN, false, never),
            [Kind::Svg, Kind::PlainText]
        );
    }

    #[test]
    fn the_text_names_the_files_when_each_line_is_one() {
        let paths = vec![
            "/Users/me/Cut files/heart.svg".to_string(),
            "/Users/me/star.png".to_string(),
        ];
        assert!(names_files("heart.svg", &paths));
        assert!(names_files("heart.svg\rstar.png\n", &paths));
        assert!(names_files("/Users/me/Cut files/heart.svg", &paths));
        assert!(names_files(
            "file:///Users/me/Cut%20files/heart.svg",
            &paths
        ));
        assert!(!names_files("Hello", &paths));
        assert!(!names_files("heart.svg and more", &paths));
        assert!(!names_files("", &paths));
        assert!(!names_files("heart.svg", &[]));
        let windows = vec!["C:\\Users\\me\\heart.svg".to_string()];
        assert!(names_files("heart.svg", &windows));
    }

    #[test]
    fn a_file_uri_gives_its_local_path() {
        assert_eq!(
            file_uri_path("file:///home/me/Cut%20files/h%C3%A9art.svg").as_deref(),
            Some("/home/me/Cut files/h\u{e9}art.svg")
        );
        assert_eq!(
            file_uri_path("file://localhost/a.svg").as_deref(),
            Some("/a.svg")
        );
        assert_eq!(file_uri_path("file:///a%2").as_deref(), Some("/a%2"));
        assert_eq!(file_uri_path("file://server/a.svg"), None);
        assert_eq!(file_uri_path("/a.svg"), None);
        assert_eq!(file_uri_path("https://example.com/a.svg"), None);
    }

    #[test]
    fn rich_text_needs_plain_text() {
        for name in RTF.iter().chain(HTML) {
            assert_eq!(
                kinds(&found(&[name], false, false), TOKEN, false, never),
                [],
                "{name}"
            );
        }
    }

    #[test]
    fn svg_is_spotted_in_text() {
        assert!(looks_like_svg(
            "  <svg xmlns=\"http://www.w3.org/2000/svg\">"
        ));
        assert!(looks_like_svg("<?xml version=\"1.0\"?>\n<svg>"));
        assert!(looks_like_svg("\u{feff}<svg>"));
        assert!(looks_like_svg(include_str!(
            "../../tests/fixtures/square_20mm.svg"
        )));
        assert!(!looks_like_svg("<?xml?><html>"));
        assert!(!looks_like_svg("svg is nice"));
        assert!(!looks_like_svg("<svgfont>"));
        let far = format!("<?xml?>{}<svg>", "é".repeat(5000));
        assert!(!looks_like_svg(&far));
    }

    #[test]
    fn the_first_name_held_is_given() {
        let f = found(&["text/rtf", "public.rtf"], true, false);
        assert_eq!(first_name(&f, RTF), Some("public.rtf"));
        assert_eq!(first_name(&f, HTML), None);
    }
}
