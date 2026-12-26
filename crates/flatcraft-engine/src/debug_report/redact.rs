//! The redactor: the one place every text of a debug report goes through
//! before it is written. It turns the home folder into `~` and replaces
//! serials and the names a person gave their things with placeholders.

use std::path::Path;

/// What a serial number becomes in a report.
pub const SERIAL_MARK: &str = "[serial]";

/// The shortest token needle that is replaced inside a longer text. A
/// shorter one would hit ordinary words; it is still replaced where a
/// whole JSON string equals it.
pub const MIN_TEXT_NEEDLE: usize = 4;

/// Rewrites report text so the home folder, serials and personal names stay
/// out of it.
#[derive(Debug, Clone, Default)]
pub struct Redactor {
    /// The home folder in every form it may appear in, longest first.
    home: Vec<HomeNeedle>,
    /// Token needles and their replacements, longest needle first.
    tokens: Vec<(String, String)>,
    /// The names of tools a report may hold, each with what it becomes.
    tools: Vec<(String, String)>,
}

/// The key of the name of a step's tool, in a design.
const TOOL_NAME: &str = "tool_name";

/// What the name of a tool becomes that no machine has any more: a person
/// may have typed it.
const UNKNOWN_TOOL: &str = "own tool";

/// A character that can be part of a path: a home match must not have one
/// right before it.
fn is_path_char(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '/' | '\\' | '.' | '-' | '_' | '%')
}

/// Whether a home match may end before `rest`: at the end, at a separator,
/// at a dot or a run of dots that ends a sentence (nothing or a non-path
/// character after it), or at any character that cannot be part of a path
/// (a quote, a bracket, a comma, a colon, space). `/Users/jo.bak` and `/Users/joe` are other paths.
fn ends_home(rest: &str) -> bool {
    let mut chars = rest.chars();
    match chars.next() {
        None | Some('/' | '\\') => true,
        // One dot or a run of them ("..."), then the end or a non-path
        // character: `/Users/jo.bak` and `/Users/jo..bak` are other paths.
        Some('.') => chars.find(|&c| c != '.').is_none_or(|c| !is_path_char(c)),
        Some(c) => !is_path_char(c),
    }
}

/// Whether a home match may start after `before`: at the start, after a
/// character that cannot be part of a path, or right after `file://` or
/// `file:///` (a file URL). The input is looked at, not the output, so a
/// home right after a home is inside a longer path. An escape of JSON text
/// (a backslash and a letter, as in `\n`) may stand right before the home.
fn starts_after(before: &str) -> bool {
    let b = before.as_bytes();
    let url =
        |tail: &[u8]| b.len() >= tail.len() && b[b.len() - tail.len()..].eq_ignore_ascii_case(tail);
    match before.chars().next_back() {
        None => true,
        Some(c) if !is_path_char(c) => true,
        Some(c) if c.is_ascii_alphabetic() && json_escape_before(&before[..before.len() - 1]) => {
            true
        }
        Some(_) => url(b"file://") || url(b"file:///"),
    }
}

/// Whether `head` ends in an odd number of backslashes: the last one starts
/// an escape and is not itself escaped.
fn json_escape_before(head: &str) -> bool {
    head.bytes().rev().take_while(|&b| b == b'\\').count() % 2 == 1
}

/// A character that continues a token, so a needle next to it is part of a
/// longer word.
fn is_token_char(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '-' | '_')
}

/// Whether a home is specific enough to redact: two normal parts
/// (`/Users/jo`), or one after a Windows prefix (`D:\ann`,
/// `\\srv\share\ann`). `/`, `/Users`, `C:\` and a bare share are
/// not. The text is split on `/` and `\` on every system, so a Windows
/// home is judged the same way on macOS and Linux.
fn matchable(home: &str) -> bool {
    let unc = home.starts_with("\\\\") || home.starts_with("//");
    let mut parts: Vec<&str> = home.split(['/', '\\']).filter(|p| !p.is_empty()).collect();
    let mut prefix = false;
    if unc {
        // `\\?\` (verbatim) and `\\.\` (device) carry one more part.
        let skip = if matches!(parts.first(), Some(&"?" | &".")) {
            1
        } else {
            0
        };
        parts.drain(..skip.min(parts.len()));
        if parts.first().is_some_and(|p| is_drive(p)) {
            parts.remove(0);
        } else if parts.first() == Some(&"UNC") {
            parts.drain(..3.min(parts.len()));
        } else {
            parts.drain(..2.min(parts.len()));
        }
        prefix = true;
    } else if parts.first().is_some_and(|p| is_drive(p)) {
        parts.remove(0);
        prefix = true;
    }
    parts.len() >= 2 || (prefix && !parts.is_empty())
}

/// A drive like `C:`.
fn is_drive(p: &str) -> bool {
    let b = p.as_bytes();
    b.len() == 2 && b[0].is_ascii_alphabetic() && b[1] == b':'
}

/// A Windows-shaped home (a drive or a backslash): it is matched in any
/// ASCII case and with `/` as well as `\`, as Windows paths are.
fn is_windows_shaped(home: &str) -> bool {
    home.contains('\\') || home.split('/').next().is_some_and(is_drive)
}

/// One form of the home folder to look for.
#[derive(Debug, Clone, PartialEq)]
struct HomeNeedle {
    text: String,
    /// Matched in any ASCII case (a Windows home).
    any_case: bool,
}

impl HomeNeedle {
    /// The byte length of the match of this needle at the start of `rest`.
    fn matches(&self, rest: &str) -> Option<usize> {
        let n = self.text.len();
        let head = rest.as_bytes().get(..n)?;
        let hit = if self.any_case {
            head.eq_ignore_ascii_case(self.text.as_bytes())
        } else {
            head == self.text.as_bytes()
        };
        (hit && rest.is_char_boundary(n)).then_some(n)
    }
}

/// The bytes GLib (and so Inkscape) leaves as they are in a file URL on
/// top of the unreserved ones: `Tom%20&%20Jerry`.
const GLIB_UNESCAPED: &[u8] = b"!$&'()*+,;=@";

/// `path` as a URL writes it: every byte but letters, digits, `-._~`, `/`
/// and `:` (and with `glib` also [`GLIB_UNESCAPED`]) as `%XX`, in upper or
/// lower case hex.
fn percent_encoded(path: &str, upper: bool, glib: bool) -> String {
    let mut out = String::with_capacity(path.len());
    for b in path.bytes() {
        if b.is_ascii_alphanumeric()
            || matches!(b, b'-' | b'.' | b'_' | b'~' | b'/' | b':')
            || (glib && GLIB_UNESCAPED.contains(&b))
        {
            out.push(char::from(b));
        } else if upper {
            out.push_str(&format!("%{b:02X}"));
        } else {
            out.push_str(&format!("%{b:02x}"));
        }
    }
    out
}

/// `text` as XML text writes it: `&`, `<` and `>` always escaped, and the
/// apostrophe and the double quote when `quotes` says so (a writer escapes
/// only the quote that delimits the attribute).
fn xml_escaped(text: &str, (apos, quot): (bool, bool)) -> String {
    let mut out = text
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    if apos {
        out = out.replace('\'', "&apos;");
    }
    if quot {
        out = out.replace('"', "&quot;");
    }
    out
}

/// A path as text without a trailing separator.
fn trimmed(p: &Path) -> String {
    p.to_string_lossy()
        .trim_end_matches(['/', '\\'])
        .to_string()
}

impl Redactor {
    /// A redactor for `home` (the person's home folder). A home that is
    /// too short to be personal (`/`, `/Users`, `C:\`) is ignored, see
    /// [`matchable`]. A Windows home is also found in any ASCII case and
    /// with `/` separators.
    pub fn new(home: Option<&Path>) -> Self {
        let mut needles: Vec<HomeNeedle> = Vec::new();
        if let Some(home) = home.filter(|h| matchable(&h.to_string_lossy())) {
            let mut forms = vec![trimmed(home)];
            if let Ok(canonical) = std::fs::canonicalize(home) {
                forms.push(trimmed(&canonical));
            }
            for form in forms {
                let any_case = is_windows_shaped(&form);
                let mut texts = vec![form.replace('\\', "\\\\"), form.clone()];
                if any_case {
                    texts.push(form.replace('\\', "/"));
                }
                // In a file URL (an SVG's link) the home is percent-encoded,
                // fully or as GLib does it, and in XML text its `&`, quotes and brackets are escaped.
                let slashed = form.replace('\\', "/");
                for glib in [false, true] {
                    texts.push(percent_encoded(&slashed, true, glib));
                    texts.push(percent_encoded(&slashed, false, glib));
                }
                let plain = texts.clone();
                for quotes in [(true, true), (true, false), (false, true), (false, false)] {
                    texts.extend(plain.iter().map(|t| xml_escaped(t, quotes)));
                }
                for text in texts {
                    let needle = HomeNeedle { text, any_case };
                    if !needle.text.is_empty() && !needles.contains(&needle) {
                        needles.push(needle);
                    }
                }
            }
        }
        needles.sort_by_key(|n| std::cmp::Reverse(n.text.len()));
        Self {
            home: needles,
            tokens: Vec::new(),
            tools: Vec::new(),
        }
    }

    /// The tool name `name` stays: FlatCraft gave it.
    pub fn given_tool(&mut self, name: &str) {
        self.typed_tool(name, name);
    }

    /// The tool name `name` becomes `label` in a field that holds the name of
    /// a tool. The first label given counts.
    pub fn typed_tool(&mut self, name: &str, label: &str) {
        if !self.tools.iter().any(|(n, _)| n == name) {
            self.tools.push((name.to_string(), label.to_string()));
        }
    }

    fn tool_name(&self, name: &str) -> String {
        let known = self.tools.iter().find(|(n, _)| n == name);
        known.map_or(UNKNOWN_TOOL, |(_, label)| label).to_string()
    }

    /// Replaces the token `find` with `with` from now on. An empty needle
    /// is ignored; a needle given again takes the new replacement.
    pub fn replace(&mut self, find: &str, with: &str) {
        if find.is_empty() {
            return;
        }
        if let Some(t) = self.tokens.iter_mut().find(|(f, _)| f == find) {
            t.1 = with.to_string();
            return;
        }
        self.tokens.push((find.to_string(), with.to_string()));
        self.tokens
            .sort_by_key(|(f, _)| std::cmp::Reverse(f.chars().count()));
    }

    /// `s` with the home folder as `~` and every token needle of at least
    /// [`MIN_TEXT_NEEDLE`] characters replaced where it stands as a whole
    /// token.
    pub fn text(&self, s: &str) -> String {
        let s = self.home_text(s);
        self.token_text(&s)
    }

    /// Rewrites every string in `v` in place, map keys included. A string
    /// that equals a token needle exactly is replaced whatever its length.
    pub fn value(&self, v: &mut serde_json::Value) {
        use serde_json::Value;
        match v {
            Value::String(s) => *s = self.string(s),
            Value::Array(items) => items.iter_mut().for_each(|i| self.value(i)),
            Value::Object(map) => {
                let old = std::mem::take(map);
                for (k, mut item) in old {
                    match &mut item {
                        Value::String(name) if k == TOOL_NAME && !name.is_empty() => {
                            *name = self.tool_name(name);
                        }
                        other => self.value(other),
                    }
                    map.insert(self.string(&k), item);
                }
            }
            Value::Null | Value::Bool(_) | Value::Number(_) => {}
        }
    }

    /// One JSON string: a whole-value needle match, else [`Self::text`].
    fn string(&self, s: &str) -> String {
        match self.tokens.iter().find(|(f, _)| f == s) {
            Some((_, with)) => with.clone(),
            None => self.text(s),
        }
    }

    fn home_text(&self, s: &str) -> String {
        if self.home.is_empty() {
            return s.to_string();
        }
        let mut out = String::with_capacity(s.len());
        let mut i = 0;
        'scan: while i < s.len() {
            let before = &s[..i];
            if starts_after(before) {
                let rest = &s[i..];
                for n in &self.home {
                    if let Some(len) = n.matches(rest)
                        && ends_home(&rest[len..])
                    {
                        out.push('~');
                        i += len;
                        continue 'scan;
                    }
                }
            }
            let c = s[i..].chars().next().expect("i is on a char boundary");
            out.push(c);
            i += c.len_utf8();
        }
        out
    }

    fn token_text(&self, s: &str) -> String {
        let needles: Vec<&(String, String)> = self
            .tokens
            .iter()
            .filter(|(f, _)| f.chars().count() >= MIN_TEXT_NEEDLE)
            .collect();
        if needles.is_empty() {
            return s.to_string();
        }
        let mut out = String::with_capacity(s.len());
        let mut prev: Option<char> = None;
        let mut i = 0;
        'scan: while i < s.len() {
            let rest = &s[i..];
            if !prev.is_some_and(is_token_char) {
                for (find, with) in &needles {
                    if rest.starts_with(find.as_str())
                        && !rest[find.len()..].chars().next().is_some_and(is_token_char)
                    {
                        out.push_str(with);
                        prev = find.chars().last();
                        i += find.len();
                        continue 'scan;
                    }
                }
            }
            let c = rest.chars().next().expect("i is on a char boundary");
            out.push(c);
            prev = Some(c);
            i += c.len_utf8();
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::path::Path;

    #[test]
    fn home_becomes_a_tilde_on_path_boundaries() {
        let r = Redactor::new(Some(Path::new("/Users/jo")));
        assert_eq!(r.text("/Users/jo/Desktop/a.svg"), "~/Desktop/a.svg");
        assert_eq!(r.text("in /Users/jo"), "in ~");
        assert_eq!(r.text("/Users/jordi/a.svg"), "/Users/jordi/a.svg");
        assert_eq!(r.text("/Users/jo/Users/jo"), "~/Users/jo");
    }

    #[test]
    fn a_windows_home_is_found_escaped_in_json_text() {
        let r = Redactor::new(Some(Path::new(r"C:\Users\ann")));
        assert_eq!(
            r.text(r#"{"p":"C:\\Users\\ann\\x.svg"}"#),
            r#"{"p":"~\\x.svg"}"#
        );
    }

    #[test]
    fn a_home_is_not_found_inside_a_longer_path() {
        let r = Redactor::new(Some(Path::new("/var/home")));
        assert_eq!(r.text("/private/var/home/x"), "/private/var/home/x");
    }

    #[test]
    fn the_canonical_home_is_redacted_too() {
        // On unix the home sits under a symlinked parent, as a macOS
        // tempdir does under /var (canonical /private/var). On Windows the
        // canonical form has the `\\?\` prefix, so it differs anyway.
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(tmp.path().join("real").join("home")).unwrap();
        #[cfg(unix)]
        let home = {
            std::os::unix::fs::symlink(tmp.path().join("real"), tmp.path().join("link")).unwrap();
            tmp.path().join("link").join("home")
        };
        #[cfg(not(unix))]
        let home = tmp.path().join("real").join("home");
        let canonical = std::fs::canonicalize(&home).unwrap();
        assert_ne!(home, canonical);
        let r = Redactor::new(Some(&home));
        let sep = std::path::MAIN_SEPARATOR;
        assert_eq!(
            r.text(&format!("{}{sep}a", home.display())),
            format!("~{sep}a")
        );
        assert_eq!(
            r.text(&format!("{}{sep}a", canonical.display())),
            format!("~{sep}a")
        );
    }

    #[test]
    fn a_root_home_is_ignored() {
        assert_eq!(Redactor::new(Some(Path::new("/"))).text("/etc/x"), "/etc/x");
        assert_eq!(Redactor::new(None).text("/etc/x"), "/etc/x");
    }

    #[test]
    fn serials_and_names_are_replaced_as_whole_tokens() {
        let mut r = Redactor::new(None);
        r.replace("SER-1234", SERIAL_MARK);
        r.replace("Cutty", "machine 2");
        assert_eq!(
            r.text("plotter SER-1234 on Cutty"),
            "plotter [serial] on machine 2"
        );
        assert_eq!(r.text("SER-12345 Cuttyx"), "SER-12345 Cuttyx");
    }

    #[test]
    fn short_needles_are_not_replaced_in_text_but_as_whole_values() {
        let mut r = Redactor::new(None);
        r.replace("Bob", "machine 1");
        assert_eq!(r.text("Bob cut path 1"), "Bob cut path 1");
        let mut v = json!({"machine_name": "Bob", "note": "Bob's"});
        r.value(&mut v);
        assert_eq!(v, json!({"machine_name": "machine 1", "note": "Bob's"}));
    }

    #[test]
    fn value_rewrites_every_string_and_key() {
        let r = Redactor::new(Some(Path::new("/Users/jo")));
        let mut v = json!({"a": ["/Users/jo/x"], "/Users/jo/k": 1});
        r.value(&mut v);
        assert_eq!(v, json!({"a": ["~/x"], "~/k": 1}));
    }

    #[test]
    fn the_longer_needle_wins() {
        let mut r = Redactor::new(None);
        r.replace("Cameo", "machine 1");
        r.replace("Cameo Pro", "machine 2");
        assert_eq!(r.text("Cameo Pro and Cameo"), "machine 2 and machine 1");
    }

    #[test]
    fn a_windows_home_matches_in_any_case_and_with_forward_slashes() {
        let r = Redactor::new(Some(Path::new(r"C:\Users\ann")));
        assert_eq!(r.text(r"c:\users\ann\x.svg"), r"~\x.svg");
        assert_eq!(r.text(r"C:\USERS\ANN\x.svg"), r"~\x.svg");
        assert_eq!(r.text("C:/Users/ann/x.svg"), "~/x.svg");
        assert_eq!(
            r.text(r#"{"p":"c:\\users\\ann\\x.svg"}"#),
            r#"{"p":"~\\x.svg"}"#
        );
    }

    #[test]
    fn a_unix_home_matches_only_in_its_own_case() {
        let r = Redactor::new(Some(Path::new("/Users/jo")));
        assert_eq!(r.text("/users/jo/x"), "/users/jo/x");
    }

    #[test]
    fn a_home_ends_at_anything_but_a_path_character() {
        let r = Redactor::new(Some(Path::new("/Users/jo")));
        assert_eq!(r.text("(/Users/jo)"), "(~)");
        assert_eq!(r.text("'/Users/jo'"), "'~'");
        assert_eq!(r.text("/Users/jo, then"), "~, then");
        assert_eq!(
            r.text("/Users/jo: permission denied"),
            "~: permission denied"
        );
        assert_eq!(r.text("/Users/jo.bak"), "/Users/jo.bak");
        assert_eq!(r.text("/Users/joe"), "/Users/joe");
        let w = Redactor::new(Some(Path::new(r"C:\Users\ann")));
        assert_eq!(w.text(r"C:\Users\ann;"), "~;");
    }

    #[test]
    fn a_sentence_dot_after_the_home_ends_the_match() {
        let r = Redactor::new(Some(Path::new("/Users/jo")));
        assert_eq!(r.text("Saved to /Users/jo."), "Saved to ~.");
        assert_eq!(r.text("Saved to /Users/jo. Done"), "Saved to ~. Done");
        assert_eq!(r.text("/Users/jo.bak"), "/Users/jo.bak");
        assert_eq!(r.text("/Users/jo.b"), "/Users/jo.b");
        assert_eq!(r.text("/Users/jo-old"), "/Users/jo-old");
        assert_eq!(r.text("/Users/jo_old"), "/Users/jo_old");
    }

    #[test]
    fn a_run_of_dots_after_the_home_ends_the_match() {
        let r = Redactor::new(Some(Path::new("/Users/jo")));
        assert_eq!(r.text("/Users/jo..."), "~...");
        assert_eq!(r.text("Saved to /Users/jo... done"), "Saved to ~... done");
        assert_eq!(r.text("(/Users/jo..)"), "(~..)");
        assert_eq!(r.text("/Users/jo.bak"), "/Users/jo.bak");
        assert_eq!(r.text("/Users/jo..bak"), "/Users/jo..bak");
    }

    #[test]
    fn an_escape_before_the_home_in_json_text_does_not_block_it() {
        let r = Redactor::new(Some(Path::new("/Users/jo")));
        assert_eq!(r.text(r"err\n/Users/jo/x"), r"err\n~/x");
        let w = Redactor::new(Some(Path::new(r"C:\Users\ann")));
        assert_eq!(w.text(r"\tC:\\Users\\ann"), r"\t~");
        // A letter after an escaped backslash is a plain letter: part of a path.
        assert_eq!(r.text(r"\\n/Users/jo/x"), r"\\n/Users/jo/x");
    }

    #[test]
    fn a_percent_encoded_home_is_found() {
        let r = Redactor::new(Some(Path::new("/Users/jörg")));
        assert_eq!(r.text("file:///Users/j%C3%B6rg/x.png"), "file://~/x.png");
        assert_eq!(r.text("file:///Users/j%c3%b6rg/x.png"), "file://~/x.png");
        assert_eq!(r.text("/Users/j%C3%B6rgen/x"), "/Users/j%C3%B6rgen/x");
        let w = Redactor::new(Some(Path::new(r"C:\Users\Jordi Böhme")));
        assert_eq!(
            w.text("file:///C:/Users/Jordi%20B%C3%B6hme/a.png"),
            "file:///~/a.png"
        );
    }

    #[test]
    fn a_home_encoded_with_glibs_unescaped_set_is_found() {
        // GLib (and so Inkscape) leaves `!$&'()*+,;=@` as is in a file URL.
        let r = Redactor::new(Some(Path::new("/Users/Tom & Jerry (1)")));
        assert_eq!(
            r.text("file:///Users/Tom%20&%20Jerry%20(1)/x.png"),
            "file://~/x.png"
        );
        assert_eq!(
            r.text("<image href=\"file:///Users/Tom%20&amp;%20Jerry%20(1)/x.png\"/>"),
            "<image href=\"file://~/x.png\"/>"
        );
        // The fully encoded form is still found.
        assert_eq!(
            r.text("file:///Users/Tom%20%26%20Jerry%20%281%29/x.png"),
            "file://~/x.png"
        );
    }

    #[test]
    fn an_xml_escaped_home_is_found() {
        let r = Redactor::new(Some(Path::new("/Users/Tom & Jerry's \"pad\"")));
        assert_eq!(
            r.text(r#"href="/Users/Tom &amp; Jerry&apos;s &quot;pad&quot;/x""#),
            r#"href="~/x""#
        );
        assert_eq!(
            r.text(r#"<a href="/Users/Tom &amp; Jerry's &quot;pad&quot;/x">"#),
            r#"<a href="~/x">"#
        );
    }

    #[test]
    fn a_home_in_a_file_url_is_found() {
        let r = Redactor::new(Some(Path::new("/Users/jo")));
        assert_eq!(r.text("file:///Users/jo/x.svg"), "file://~/x.svg");
        let w = Redactor::new(Some(Path::new(r"C:\Users\ann")));
        assert_eq!(w.text("file:///C:/Users/ann/x.svg"), "file:///~/x.svg");
    }

    #[test]
    fn a_home_needs_two_parts_or_a_drive_and_one() {
        assert!(!matchable("/"));
        assert!(!matchable("/Users"));
        assert!(matchable("/Users/jo"));
        assert!(!matchable(r"C:\"));
        assert!(matchable(r"D:\ann"));
        assert!(!matchable(r"\\srv\share"));
        assert!(matchable(r"\\srv\share\ann"));
        assert!(matchable(r"\\?\C:\Users\ann"));
        assert!(matchable(r"\\?\UNC\srv\share\ann"));
        assert!(!matchable(r"\\?\UNC\srv\share"));
        assert!(!matchable(r"\\.\C:\"));
        let r = Redactor::new(Some(Path::new(r"D:\ann")));
        assert_eq!(r.text(r"D:\ann\x.svg"), r"~\x.svg");
    }
}
