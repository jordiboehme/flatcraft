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
}

/// Why nothing on the clipboard can be pasted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unusable {
    /// The clipboard is empty.
    Nothing,
    /// A copied file: Import takes it, Paste does not.
    FileLink,
    /// Something FlatCraft cannot read.
    Unknown,
}

/// Every kind on the clipboard, in the order Paste tries them: own
/// objects, SVG, PDF, picture, rich text, plain text.
///
/// - Own objects count when the marker holds `token` and the object
///   clipboard holds something (`has_objects`), or when the clipboard is
///   empty and the object clipboard is not.
/// - A file link leaves only own objects.
/// - Plain text that looks like SVG (`svg_text`, asked only when there is
///   text and no SVG format) counts as SVG and not as text.
/// - Rich text needs plain text as well.
pub fn kinds(
    found: &Found,
    token: &[u8],
    has_objects: bool,
    svg_text: impl FnOnce() -> bool,
) -> Vec<Kind> {
    let ours = has_objects && found.marker.as_deref() == Some(token);
    let empty = found.marker.is_none() && unusable(found) == Unusable::Nothing;
    if ours || (has_objects && empty) {
        let mut kinds = vec![Kind::Objects];
        if !has_file(found) {
            kinds.extend(others(found, svg_text));
        }
        return kinds;
    }
    if has_file(found) {
        return Vec::new();
    }
    others(found, svg_text)
}

/// The kinds other apps put on the clipboard, in order.
fn others(found: &Found, svg_text: impl FnOnce() -> bool) -> Vec<Kind> {
    let mut kinds = Vec::new();
    let svg_format = first_name(found, SVG).is_some();
    let text_is_svg = found.text && !svg_format && svg_text();
    if svg_format || text_is_svg {
        kinds.push(Kind::Svg);
    }
    if first_name(found, PDF).is_some() {
        kinds.push(Kind::Pdf);
    }
    let picture = [PNG, TIFF, JPEG]
        .iter()
        .any(|n| first_name(found, n).is_some());
    if found.image || picture {
        kinds.push(Kind::Picture);
    }
    if found.text && !text_is_svg {
        if first_name(found, RTF).is_some() || first_name(found, HTML).is_some() {
            kinds.push(Kind::RichText);
        }
        kinds.push(Kind::PlainText);
    }
    kinds
}

/// Whether a copied file is on the clipboard.
fn has_file(found: &Found) -> bool {
    found.files || first_name(found, FILES).is_some()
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

    fn never() -> bool {
        panic!("svg_text must not be asked here")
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
        let no = || false;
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
        let no = || false;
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
            true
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

    #[test]
    fn a_file_link_leaves_only_own_objects() {
        let mut f = found(&[FILES[0], PNG[0]], true, true);
        f.files = true;
        assert_eq!(kinds(&f, TOKEN, true, never), []);
        assert_eq!(unusable(&f), Unusable::FileLink);
        assert_eq!(kinds(&ours(f), TOKEN, true, never), [Kind::Objects]);
        // A file name in the formats alone is a file link too.
        let f = found(&["CF_HDROP"], true, false);
        assert_eq!(kinds(&f, TOKEN, true, never), []);
        assert_eq!(unusable(&f), Unusable::FileLink);
        assert_eq!(
            unusable(&found(&["com.example.private"], false, false)),
            Unusable::Unknown
        );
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
