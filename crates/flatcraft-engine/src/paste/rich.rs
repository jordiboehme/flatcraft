//! The font facts of copied rich text: the family, size, bold and italic
//! of its first letters, read from RTF or HTML by two small scanners.

use serde::{Deserialize, Serialize};

/// The font of the first letters of a copied text.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct FontFacts {
    /// The font's family name, such as IBM Plex Sans, or its PostScript
    /// name, such as IBMPlexSans-SmBld (macOS RTF writes those).
    pub family: String,
    /// The size in points (the em size). Without it, 12 pt.
    pub size_pt: Option<f64>,
    /// The letters are bold.
    #[serde(default)]
    pub bold: bool,
    /// The letters are italic.
    #[serde(default)]
    pub italic: bool,
    /// Some parts of the text used other fonts.
    #[serde(default)]
    pub mixed: bool,
}

/// The font facts of RTF: the font table's name, `\fs`, `\b` and `\i` of
/// the first letters. `None` for anything that is not RTF with a font
/// table and letters.
pub fn rtf_facts(rtf: &str) -> Option<FontFacts> {
    let rtf = rtf.trim_start_matches('\u{feff}').trim_start();
    if !rtf.starts_with("{\\rtf") {
        return None;
    }
    let mut fonts: Vec<(i32, String)> = Vec::new();
    let mut default_font = None;
    let mut first: Option<FontFacts> = None;
    let mut used: Vec<String> = Vec::new();
    let mut stack: Vec<Run> = Vec::new();
    let mut run = Run::default();
    // The font table entry being read: its number and name.
    let mut entry: (Option<i32>, String) = (None, String::new());
    // `{` was just read: the next token says what the group is.
    let mut group_start = false;
    let mut unicode_skip = 0usize;
    let mut uc = 1usize;
    for token in RtfTokens::new(rtf) {
        let starts = std::mem::take(&mut group_start);
        match token {
            RtfToken::Open => {
                stack.push(run.clone());
                run.place = match run.place {
                    Place::Body => Place::Body,
                    Place::Table => Place::TableEntry,
                    _ => Place::Skip,
                };
                group_start = true;
                unicode_skip = 0;
            }
            RtfToken::Close => {
                let Some(outer) = stack.pop() else { break };
                let inner = std::mem::replace(&mut run, outer);
                if inner.place == Place::Table || inner.place == Place::TableEntry {
                    finish_entry(&mut entry, &mut fonts);
                }
                if stack.is_empty() {
                    break;
                }
                unicode_skip = 0;
            }
            RtfToken::Star if starts => run.place = Place::Skip,
            RtfToken::Word(word, param) => {
                if starts && run.place == Place::Body && DESTINATIONS.contains(&word) {
                    run.place = if word == "fonttbl" {
                        Place::Table
                    } else {
                        Place::Skip
                    };
                    continue;
                }
                match (run.place, word) {
                    (Place::Table | Place::TableEntry, "f") => {
                        finish_entry(&mut entry, &mut fonts);
                        entry.0 = param;
                    }
                    (Place::Body, "deff") if default_font.is_none() => default_font = param,
                    (Place::Body, "f") => run.font = param,
                    (Place::Body, "fs") => run.half_points = param,
                    (Place::Body, "b") => run.bold = param != Some(0),
                    (Place::Body, "i") => run.italic = param != Some(0),
                    (Place::Body, "plain") => {
                        run.font = None;
                        run.half_points = None;
                        run.bold = false;
                        run.italic = false;
                    }
                    (_, "uc") => uc = param.map_or(1, |n| n.max(0) as usize),
                    (_, "u") => {
                        let c = param.map(|n| if n < 0 { n + 65536 } else { n });
                        let c = c.and_then(|n| char::from_u32(n as u32));
                        if let Some(c) = c {
                            text(c, &run, &mut entry, &mut |c, run| {
                                letter(c, run, &fonts, default_font, &mut first, &mut used)
                            });
                        }
                        unicode_skip = uc;
                        continue;
                    }
                    _ => {}
                }
                unicode_skip = 0;
            }
            RtfToken::Text(c) => {
                if unicode_skip > 0 {
                    unicode_skip -= 1;
                    continue;
                }
                text(c, &run, &mut entry, &mut |c, run| {
                    letter(c, run, &fonts, default_font, &mut first, &mut used)
                });
            }
            RtfToken::Star => {}
        }
    }
    let mut facts = first?;
    facts.mixed = used.len() > 1;
    Some(facts)
}

/// Groups whose words are not text: tables, metadata, pictures and the
/// parts of the page that are not the body.
const DESTINATIONS: &[&str] = &[
    "fonttbl",
    "colortbl",
    "stylesheet",
    "info",
    "listtable",
    "listoverridetable",
    "revtbl",
    "rsidtbl",
    "filetbl",
    "pict",
    "listtext",
    "pntext",
    "object",
    "header",
    "headerl",
    "headerr",
    "headerf",
    "footer",
    "footerl",
    "footerr",
    "footerf",
    "footnote",
    "fldinst",
    "xmlnstbl",
    "latentstyles",
    "themedata",
    "colorschememapping",
    "datastore",
    "pgdsctbl",
];

/// Where in an RTF document a group is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Place {
    #[default]
    Body,
    /// The font table itself.
    Table,
    /// A braced entry of the font table.
    TableEntry,
    /// A group whose words are not text.
    Skip,
}

/// The character settings of a group.
#[derive(Debug, Clone, Default)]
struct Run {
    place: Place,
    font: Option<i32>,
    half_points: Option<i32>,
    bold: bool,
    italic: bool,
}

/// Takes one text character: into the font table entry, or as a letter of
/// the body.
fn text(c: char, run: &Run, entry: &mut (Option<i32>, String), body: &mut dyn FnMut(char, &Run)) {
    match run.place {
        // The name ends at `;`, which `finish_entry` looks for.
        Place::Table | Place::TableEntry => entry.1.push(c),
        Place::Body => body(c, run),
        Place::Skip => {}
    }
}

/// Ends the font table entry being read, if it has a number and a name.
fn finish_entry(entry: &mut (Option<i32>, String), fonts: &mut Vec<(i32, String)>) {
    let (number, name) = std::mem::take(entry);
    let name = name.split(';').next().unwrap_or("").trim().to_string();
    if let Some(n) = number
        && !name.is_empty()
        && !fonts.iter().any(|(m, _)| *m == n)
    {
        fonts.push((n, name));
    }
}

/// Notes one letter of the body: the first gives the facts, every one
/// notes its font for `mixed`. Blanks are not letters.
fn letter(
    c: char,
    run: &Run,
    fonts: &[(i32, String)],
    default_font: Option<i32>,
    first: &mut Option<FontFacts>,
    used: &mut Vec<String>,
) {
    if c.is_whitespace() {
        return;
    }
    let number = run.font.or(default_font).unwrap_or(0);
    let Some((_, name)) = fonts.iter().find(|(n, _)| *n == number) else {
        return;
    };
    if !used.iter().any(|u| u.eq_ignore_ascii_case(name)) {
        used.push(name.clone());
    }
    if first.is_none() {
        *first = Some(FontFacts {
            family: name.clone(),
            size_pt: run
                .half_points
                .filter(|h| *h > 0)
                .map(|h| f64::from(h) / 2.0),
            bold: run.bold,
            italic: run.italic,
            mixed: false,
        });
    }
}

/// One piece of RTF.
#[derive(Debug, Clone, Copy, PartialEq)]
enum RtfToken<'a> {
    Open,
    Close,
    /// `\*`: the group may be skipped by a reader that does not know it.
    Star,
    /// A control word and its number.
    Word(&'a str, Option<i32>),
    Text(char),
}

/// The pieces of an RTF text, in order.
struct RtfTokens<'a> {
    rest: &'a str,
}

impl<'a> RtfTokens<'a> {
    fn new(rtf: &'a str) -> Self {
        Self { rest: rtf }
    }
}

impl<'a> Iterator for RtfTokens<'a> {
    type Item = RtfToken<'a>;

    fn next(&mut self) -> Option<RtfToken<'a>> {
        loop {
            let mut chars = self.rest.chars();
            let c = chars.next()?;
            let after = chars.as_str();
            match c {
                '{' => {
                    self.rest = after;
                    return Some(RtfToken::Open);
                }
                '}' => {
                    self.rest = after;
                    return Some(RtfToken::Close);
                }
                // Line ends in the source are not text.
                '\r' | '\n' => self.rest = after,
                '\\' => return Some(self.control(after)),
                c => {
                    self.rest = after;
                    return Some(RtfToken::Text(c));
                }
            }
        }
    }
}

impl<'a> RtfTokens<'a> {
    /// The control word or symbol after a backslash.
    fn control(&mut self, after: &'a str) -> RtfToken<'a> {
        let letters = after
            .find(|c: char| !c.is_ascii_alphabetic())
            .unwrap_or(after.len());
        if letters == 0 {
            let mut chars = after.chars();
            let Some(c) = chars.next() else {
                self.rest = after;
                return RtfToken::Text('\\');
            };
            self.rest = chars.as_str();
            return match c {
                '*' => RtfToken::Star,
                '\'' => {
                    let hex = self
                        .rest
                        .get(..2)
                        .and_then(|h| u8::from_str_radix(h, 16).ok());
                    match hex {
                        Some(b) => {
                            self.rest = &self.rest[2..];
                            RtfToken::Text(char::from(b))
                        }
                        None => RtfToken::Text('?'),
                    }
                }
                '~' => RtfToken::Text('\u{a0}'),
                // A line end after a backslash is a paragraph break.
                '\r' | '\n' => RtfToken::Text('\n'),
                '\\' | '{' | '}' => RtfToken::Text(c),
                _ => RtfToken::Word("", None),
            };
        }
        let word = &after[..letters];
        let rest = &after[letters..];
        let sign = usize::from(rest.starts_with('-'));
        let digits = rest[sign..]
            .find(|c: char| !c.is_ascii_digit())
            .unwrap_or(rest.len() - sign);
        let param = (digits > 0)
            .then(|| rest[..sign + digits].parse::<i32>().ok())
            .flatten();
        let rest = &rest[sign + digits..];
        self.rest = rest.strip_prefix(' ').unwrap_or(rest);
        RtfToken::Word(word, param)
    }
}

/// The font facts of HTML (also the Windows "HTML Format", whose header
/// is skipped): the inline `font-family`, `font-size`, `font-weight` and
/// `font-style`, or `<font face size>`, around the first letters. `None`
/// when they name no family, or only a generic one such as `serif`.
pub fn html_facts(html: &str) -> Option<FontFacts> {
    let mut rest = &html[html.find('<')?..];
    let mut stack: Vec<Element> = Vec::new();
    let mut first: Option<FontFacts> = None;
    let mut used: Vec<String> = Vec::new();
    while !rest.is_empty() {
        if let Some(after) = rest.strip_prefix("<!--") {
            rest = after.find("-->").map_or("", |at| &after[at + 3..]);
        } else if rest.starts_with("<!") || rest.starts_with("<?") {
            rest = rest.find('>').map_or("", |at| &rest[at + 1..]);
        } else if let Some(after) = rest.strip_prefix("</") {
            let end = after.find('>').unwrap_or(after.len());
            let name = after[..end].trim().to_ascii_lowercase();
            if let Some(at) = stack.iter().rposition(|e| e.name == name) {
                stack.truncate(at);
            }
            rest = after.get(end + 1..).unwrap_or("");
        } else if let Some(after) = rest.strip_prefix('<')
            && after.starts_with(|c: char| c.is_ascii_alphabetic())
        {
            let (tag, after) = read_tag(after);
            rest = after;
            if tag.element.name == "body" {
                stack.retain(|e| e.name != "head");
            }
            if RAW.contains(&tag.element.name.as_str()) {
                rest = skip_raw(rest, &tag.element.name);
            } else if !tag.closed && !VOID.contains(&tag.element.name.as_str()) {
                stack.push(tag.element);
            }
        } else {
            // Text up to the next tag; a `<` that starts no tag is text.
            let skip = rest.chars().next().map_or(0, char::len_utf8);
            let end = rest[skip..].find('<').map_or(rest.len(), |at| at + skip);
            let words = &rest[..end];
            rest = &rest[end..];
            if !has_letters(words) || stack.iter().any(|e| e.name == "head") {
                continue;
            }
            let family = stack.iter().rev().find_map(|e| e.family.clone());
            if first.is_none() {
                let family = family.clone().filter(|f| !generic(f))?;
                first = Some(FontFacts {
                    family,
                    size_pt: stack.iter().rev().find_map(|e| e.size_pt).flatten(),
                    bold: stack.iter().rev().find_map(|e| e.bold).unwrap_or(false),
                    italic: stack.iter().rev().find_map(|e| e.italic).unwrap_or(false),
                    mixed: false,
                });
            }
            if let Some(f) = family
                && !used.iter().any(|u| u.eq_ignore_ascii_case(&f))
            {
                used.push(f);
            }
        }
    }
    let mut facts = first?;
    facts.mixed = used.len() > 1;
    Some(facts)
}

/// Elements whose content is not text and may hold `<`.
const RAW: &[&str] = &["style", "script", "title", "textarea"];

/// Elements that have no end tag.
const VOID: &[&str] = &[
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "source", "track",
    "wbr",
];

/// Family names that name no font, only a kind of font.
const GENERIC: &[&str] = &[
    "serif",
    "sans-serif",
    "monospace",
    "system-ui",
    "-apple-system",
    "cursive",
    "fantasy",
    "math",
    "emoji",
    "fangsong",
];

/// Whether `family` names a kind of font and not a font.
fn generic(family: &str) -> bool {
    let f = family.to_ascii_lowercase();
    GENERIC.contains(&f.as_str()) || f.starts_with("ui-") || f.starts_with("-webkit-")
}

/// An open element and the font facts it sets.
#[derive(Debug, Clone, Default)]
struct Element {
    name: String,
    family: Option<String>,
    /// `Some(None)` for a size that cannot be read, such as `1.2em`.
    size_pt: Option<Option<f64>>,
    bold: Option<bool>,
    italic: Option<bool>,
}

/// A start tag.
struct Tag {
    element: Element,
    /// Ends with `/>`.
    closed: bool,
}

/// Reads a start tag from just after its `<`; gives the tag and the rest.
fn read_tag(s: &str) -> (Tag, &str) {
    let name_end = s
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == ':' || c == '-'))
        .unwrap_or(s.len());
    let mut element = Element {
        name: s[..name_end].to_ascii_lowercase(),
        ..Element::default()
    };
    match element.name.as_str() {
        "b" | "strong" => element.bold = Some(true),
        "i" | "em" => element.italic = Some(true),
        _ => {}
    }
    let mut style = None;
    let mut rest = &s[name_end..];
    let mut closed = false;
    loop {
        rest = rest.trim_start();
        if rest.is_empty() {
            break;
        }
        if let Some(after) = rest.strip_prefix('>') {
            rest = after;
            break;
        }
        if let Some(after) = rest.strip_prefix("/>") {
            rest = after;
            closed = true;
            break;
        }
        let name_end = rest
            .find(|c: char| c.is_whitespace() || c == '=' || c == '>' || c == '/')
            .unwrap_or(rest.len());
        let name = rest[..name_end].to_ascii_lowercase();
        rest = rest[name_end..].trim_start();
        if name.is_empty() {
            // A stray `/` or `=`.
            rest = &rest[1..];
            continue;
        }
        let mut value = String::new();
        if let Some(after) = rest.strip_prefix('=') {
            let after = after.trim_start();
            let (raw, left) = match after.chars().next() {
                Some(q @ ('"' | '\'')) => {
                    let inner = &after[1..];
                    let end = inner.find(q).unwrap_or(inner.len());
                    (&inner[..end], inner.get(end + 1..).unwrap_or(""))
                }
                _ => {
                    let end = after
                        .find(|c: char| c.is_whitespace() || c == '>')
                        .unwrap_or(after.len());
                    (&after[..end], &after[end..])
                }
            };
            value = decode(raw);
            rest = left;
        }
        match (element.name.as_str(), name.as_str()) {
            (_, "style") => style = Some(value),
            ("font", "face") => element.family = first_family(&value),
            ("font", "size") => element.size_pt = Some(font_tag_size(&value)),
            _ => {}
        }
    }
    if let Some(style) = style {
        for (property, value) in declarations(&style) {
            if matches!(value.as_str(), "inherit" | "initial" | "unset" | "revert") {
                continue;
            }
            match property.as_str() {
                "font-family" => element.family = first_family(&value),
                "font-size" => element.size_pt = Some(css_size(&value)),
                "font-weight" => element.bold = Some(css_bold(&value)),
                "font-style" => {
                    element.italic = Some(value == "italic" || value.starts_with("oblique"));
                }
                _ => {}
            }
        }
    }
    (Tag { element, closed }, rest)
}

/// The rest after the end tag of a raw element such as `<style>`.
/// `name` is in lower case; the end tag may be in any case.
fn skip_raw<'a>(s: &'a str, name: &str) -> &'a str {
    let ends = s.match_indices("</").map(|(at, _)| at).find(|&at| {
        s.as_bytes()
            .get(at + 2..at + 2 + name.len())
            .is_some_and(|n| n.eq_ignore_ascii_case(name.as_bytes()))
    });
    match ends {
        Some(at) => s[at..].find('>').map_or("", |gt| &s[at + gt + 1..]),
        None => "",
    }
}

/// The `property: value` pairs of a style attribute, the property in
/// lower case and the value without `!important`.
fn declarations(style: &str) -> Vec<(String, String)> {
    split_outside_quotes(style, ';')
        .into_iter()
        .filter_map(|d| {
            let (property, value) = d.split_once(':')?;
            let value = value.trim();
            let value = match value.to_ascii_lowercase().rfind("!important") {
                Some(at) => value[..at].trim_end(),
                None => value,
            };
            Some((property.trim().to_ascii_lowercase(), value.to_string()))
        })
        .collect()
}

/// The first entry of a font family list, without quotes.
fn first_family(list: &str) -> Option<String> {
    let first = split_outside_quotes(list, ',').into_iter().next()?;
    let name = first.trim().trim_matches(['"', '\'']).trim();
    (!name.is_empty()).then(|| name.to_string())
}

/// `s` split at `sep`, but not inside quotes.
fn split_outside_quotes(s: &str, sep: char) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut quote = None;
    let mut start = 0;
    for (at, c) in s.char_indices() {
        match (quote, c) {
            (None, '"' | '\'') => quote = Some(c),
            (Some(q), c) if c == q => quote = None,
            (None, c) if c == sep => {
                parts.push(&s[start..at]);
                start = at + c.len_utf8();
            }
            _ => {}
        }
    }
    parts.push(&s[start..]);
    parts
}

/// A CSS font size in points: `px` x 0.75 or `pt`. `None` for any other
/// unit.
fn css_size(value: &str) -> Option<f64> {
    let v = value.trim().to_ascii_lowercase();
    let (number, factor) = if let Some(n) = v.strip_suffix("px") {
        (n, 0.75)
    } else {
        (v.strip_suffix("pt")?, 1.0)
    };
    let n: f64 = number.trim().parse().ok()?;
    (n.is_finite() && n > 0.0).then_some(n * factor)
}

/// The points of `<font size>` 1 to 7. `None` for any other size.
fn font_tag_size(value: &str) -> Option<f64> {
    const POINTS: [f64; 7] = [7.5, 10.0, 12.0, 13.5, 18.0, 24.0, 36.0];
    let n: usize = value.trim().parse().ok()?;
    POINTS.get(n.checked_sub(1)?).copied()
}

/// Whether a CSS font weight is bold: `bold`, `bolder` or 600 and more.
fn css_bold(value: &str) -> bool {
    let v = value.to_ascii_lowercase();
    v == "bold" || v == "bolder" || v.parse::<f64>().is_ok_and(|w| w >= 600.0)
}

/// Whether text between tags holds a letter: something other than blanks
/// and no-break spaces.
fn has_letters(words: &str) -> bool {
    decode(words).chars().any(|c| !c.is_whitespace())
}

/// `s` with its character references (`&quot;`, `&#39;`, `&#x27;`) read.
/// Unknown ones stay as they are.
fn decode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        // `;` is one byte, so its place is a char boundary.
        let end = rest.bytes().take(12).position(|b| b == b';');
        let c = end.and_then(|end| {
            let name = &rest[1..end];
            match name {
                "quot" => Some('"'),
                "apos" => Some('\''),
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "nbsp" => Some('\u{a0}'),
                _ => {
                    let n = match name.strip_prefix("#x").or_else(|| name.strip_prefix("#X")) {
                        Some(hex) => u32::from_str_radix(hex, 16).ok(),
                        None => name.strip_prefix('#').and_then(|d| d.parse().ok()),
                    };
                    n.and_then(char::from_u32)
                }
            }
        });
        match (c, end) {
            (Some(c), Some(end)) => {
                out.push(c);
                rest = &rest[end + 1..];
            }
            _ => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn facts(family: &str, size_pt: Option<f64>, bold: bool, italic: bool) -> FontFacts {
        FontFacts {
            family: family.into(),
            size_pt,
            bold,
            italic,
            mixed: false,
        }
    }

    #[test]
    fn textedit_rtf_gives_family_size_and_bold() {
        assert_eq!(
            rtf_facts(include_str!("../../tests/fixtures/words.rtf")),
            Some(facts("IBMPlexMonoVar-Bold", Some(24.0), true, false))
        );
        assert_eq!(
            rtf_facts(include_str!("../../tests/fixtures/missing_font.rtf")),
            Some(facts("Futura-Medium", Some(18.0), false, false))
        );
    }

    #[test]
    fn several_fonts_are_mixed() {
        let f = rtf_facts(include_str!("../../tests/fixtures/mixed_fonts.rtf")).unwrap();
        assert_eq!(
            f,
            FontFacts {
                mixed: true,
                ..facts("IBMPlexMonoVar-Bold", Some(24.0), true, false)
            }
        );
    }

    #[test]
    fn word_rtf_skips_its_tables_and_groups() {
        let rtf = r"{\rtf1\ansi\deff0{\fonttbl{\f0\froman\fcharset0\fprq2{\*\panose 02020603050405020304}Times New Roman;}{\f1\fswiss\fcharset0 Arial{\*\falt Helv};}}
{\colortbl;\red0\green0\blue0;}{\stylesheet{\ql \f1\fs20 Normal;}{\s1 \f0\fs40 heading 1;}}
{\*\generator Word;}{\info{\title A title}}\pard\plain {\listtext\f0 1.\tab}\f1\fs22{\insrsid1 \i\b0 Hi}{\f0 there}}";
        assert_eq!(
            rtf_facts(rtf),
            Some(FontFacts {
                mixed: true,
                ..facts("Arial", Some(11.0), false, true)
            })
        );
        // Without \f the default font is used, without \fs there is no size.
        assert_eq!(
            rtf_facts(r"{\rtf1\deff1{\fonttbl\f0 A;\f1 B;}\bin x}"),
            Some(facts("B", None, false, false))
        );
    }

    #[test]
    fn safari_html_gives_its_first_family() {
        let want = facts("IBM Plex Mono", Some(18.0), true, true);
        assert_eq!(
            html_facts(include_str!("../../tests/fixtures/words.html")),
            Some(want.clone())
        );
        assert_eq!(
            html_facts(include_str!("../../tests/fixtures/windows.html")),
            Some(want)
        );
    }

    #[test]
    fn a_font_tag_is_read() {
        assert_eq!(
            html_facts(include_str!("../../tests/fixtures/font_tag.html")),
            Some(facts("Georgia", Some(18.0), false, false))
        );
    }

    #[test]
    fn word_html_inherits_and_skips_its_head() {
        let html = "<html><head><STYLE>p { font-family: Wingdings; } a</b></Style><title>t</title></head>\
            <body><p class=MsoNormal><o:p>&nbsp;</o:p></p><b><span style='font-size:12.0pt;font-family:\"Futura\",sans-serif !important'>Hi</span></b>\
            <span style='font-family:Arial'>you</span></body></html>";
        assert_eq!(
            html_facts(html),
            Some(FontFacts {
                mixed: true,
                ..facts("Futura", Some(12.0), true, false)
            })
        );
        // An em size gives no size; oblique is italic; 500 is not bold.
        assert_eq!(
            html_facts(
                "<div style=\"font-size: 20px\"><span style=\"font-family: 'A B'; font-size: 1.2em; font-weight: 500; font-style: oblique\">x</span></div>"
            ),
            Some(facts("A B", None, false, true))
        );
    }

    #[test]
    fn what_cannot_be_read_gives_none() {
        assert_eq!(rtf_facts("hello"), None);
        assert_eq!(rtf_facts("{\\rtf1 no table}"), None);
        assert_eq!(html_facts("<p style=\"font-family: serif\">x</p>"), None);
        assert_eq!(html_facts("hello"), None);
        assert_eq!(html_facts("<p>no family</p>"), None);
    }

    #[test]
    fn cut_off_input_is_no_trouble() {
        for s in [
            "<",
            "<p",
            "<p style=\"",
            "&",
            "&#xD800;",
            "<p>&#999999999;é</p>",
            "{\\rtf",
            "{\\rtf1{\\fonttbl\\f0 é",
            "{\\rtf1\\'",
            "{\\rtf1\\'é",
            "{\\rtf1\\u-",
            "{\\rtf1}}}",
            "\\",
            "<p style=\"font-size: 12é\">",
        ] {
            let _ = (rtf_facts(s), html_facts(s));
        }
    }

    const CI_SEED: u64 = 0x5eed_f1a7_c4af_7016;

    fn ci_config(cases: u32) -> proptest::test_runner::Config {
        proptest::test_runner::Config {
            cases,
            rng_seed: proptest::test_runner::RngSeed::Fixed(CI_SEED),
            ..proptest::test_runner::Config::default()
        }
    }

    proptest::proptest! {
        #![proptest_config(ci_config(512))]

        #[test]
        fn any_text_reads_without_a_panic(s in "[{}\\\\<>/=;:'\"&#a-z0-9 é\n-]{0,80}") {
            let _ = (rtf_facts(&s), html_facts(&s), crate::paste::offer::looks_like_svg(&s));
            let _ = (rtf_facts(&format!("{{\\rtf1{{\\fonttbl\\f0 A;}}{s}")), html_facts(&format!("<p style='{s}'>{s}")));
        }
    }
}
