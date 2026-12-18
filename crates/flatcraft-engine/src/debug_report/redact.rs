//! The redactor: the one place every text of a debug report goes through
//! before it is written. It turns the home folder into `~` and replaces
//! serials and the names a person gave their things with placeholders.

use std::path::{Component, Path};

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
    home: Vec<String>,
    /// Token needles and their replacements, longest needle first.
    tokens: Vec<(String, String)>,
}

/// A character that can be part of a path: a home match must not have one
/// right before it.
fn is_path_char(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '/' | '\\' | '.' | '-' | '_')
}

/// A character that ends a home match: a separator, a JSON quote, space.
fn ends_home(c: Option<char>) -> bool {
    match c {
        None => true,
        Some(c) => matches!(c, '/' | '\\' | '"') || c.is_whitespace(),
    }
}

/// A character that continues a token, so a needle next to it is part of a
/// longer word.
fn is_token_char(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '-' | '_')
}

/// The number of normal parts of a home path. Backslashes count as
/// separators on every system, so a Windows home is checked the same way
/// on macOS and Linux.
fn normal_parts(home: &Path) -> usize {
    home.components()
        .filter_map(|c| match c {
            Component::Normal(s) => Some(s.to_string_lossy().into_owned()),
            _ => None,
        })
        .map(|s| s.split('\\').filter(|p| !p.is_empty()).count())
        .sum()
}

/// A path as text without a trailing separator.
fn trimmed(p: &Path) -> String {
    p.to_string_lossy()
        .trim_end_matches(['/', '\\'])
        .to_string()
}

impl Redactor {
    /// A redactor for `home` (the person's home folder). A home with fewer
    /// than two normal parts (`/`, `C:\`) is ignored.
    pub fn new(home: Option<&Path>) -> Self {
        let mut needles = Vec::new();
        if let Some(home) = home.filter(|h| normal_parts(h) >= 2) {
            let mut forms = vec![trimmed(home)];
            if let Ok(canonical) = std::fs::canonicalize(home) {
                forms.push(trimmed(&canonical));
            }
            for form in forms {
                let escaped = form.replace('\\', "\\\\");
                for f in [form, escaped] {
                    if !f.is_empty() && !needles.contains(&f) {
                        needles.push(f);
                    }
                }
            }
        }
        needles.sort_by_key(|n| std::cmp::Reverse(n.len()));
        Self {
            home: needles,
            tokens: Vec::new(),
        }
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
                    self.value(&mut item);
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
        let mut prev: Option<char> = None;
        let mut i = 0;
        'scan: while i < s.len() {
            let rest = &s[i..];
            if !prev.is_some_and(is_path_char) {
                for n in &self.home {
                    if rest.starts_with(n.as_str()) && ends_home(rest[n.len()..].chars().next()) {
                        out.push('~');
                        // The input's last character, so a home right
                        // after it is inside a longer path.
                        prev = n.chars().last();
                        i += n.len();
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
}
