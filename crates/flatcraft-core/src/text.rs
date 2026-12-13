//! The data of a text object: its words, font, size and how it is drawn.
//! The geometry is made elsewhere from this.

use std::ops::RangeInclusive;

use serde::{Deserialize, Serialize};

/// The size a text may have: the height of a capital H, in mm.
pub const SIZE_MM: RangeInclusive<f64> = 1.0..=500.0;
/// The line spacing a text may have, as a factor of the font's line height.
pub const LINE_SPACING: RangeInclusive<f64> = 0.5..=3.0;
/// The most characters one text holds.
pub const MAX_CHARS: usize = 2000;
/// How much a centre line's branches may be trimmed, in percent.
pub const TRIM_PERCENT: RangeInclusive<f64> = 1.0..=50.0;

/// Which font face a text uses. Found again by its PostScript name, then
/// by family, style, weight, italic and stretch.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FontId {
    /// Empty for fonts without a PostScript name.
    pub postscript_name: String,
    pub family: String,
    pub style: String,
    pub weight: u16,
    pub italic: bool,
    /// The OS/2 width class: 1 to 9, 5 is normal.
    pub stretch: u16,
    /// The variation axes of a variable font's named style.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub coords: Vec<Coord>,
}

/// One variation axis value of a variable font.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Coord {
    /// The four-letter axis tag, such as `wght`.
    pub axis: String,
    pub value: f32,
}

/// How the lines of a text line up with each other.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Align {
    Left,
    Centre,
    Right,
}

/// Whether a text is cut around its letters or drawn along their middle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Draw {
    Outline,
    CentreLine,
}

/// How much a centre line's short branches are trimmed. In a file it is
/// `"auto"` or the percentage as a number.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(from = "TrimRepr", into = "TrimRepr")]
pub enum Trim {
    Auto,
    Percent(f64),
}

#[derive(Serialize, Deserialize)]
#[serde(untagged)]
enum TrimRepr {
    Word(TrimWord),
    Percent(f64),
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum TrimWord {
    Auto,
}

impl From<TrimRepr> for Trim {
    fn from(r: TrimRepr) -> Self {
        match r {
            TrimRepr::Word(TrimWord::Auto) => Trim::Auto,
            TrimRepr::Percent(v) => Trim::Percent(v),
        }
    }
}

impl From<Trim> for TrimRepr {
    fn from(t: Trim) -> Self {
        match t {
            Trim::Auto => TrimRepr::Word(TrimWord::Auto),
            Trim::Percent(v) => TrimRepr::Percent(v),
        }
    }
}

/// A text object's words and settings. Its geometry and source are made
/// again from it while its font is installed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Text {
    pub string: String,
    pub font: FontId,
    /// The height of a capital H, in mm.
    pub size_mm: f64,
    /// Extra space after every letter, in mm. May be negative.
    pub letter_spacing_mm: f64,
    /// A factor of the font's line height.
    pub line_spacing: f64,
    pub align: Align,
    pub draw: Draw,
    /// Unite touching letters of a line into one shape.
    pub join_letters: bool,
    pub trim: Trim,
    /// The alignment point of the first baseline in the source page, mm.
    pub baseline: [f64; 2],
    /// The characters the font has no letter for, each once, in order of
    /// first use.
    pub missing_chars: Vec<char>,
    /// How many letters are too wide for a centre line.
    pub wide_letters: u32,
    /// True when the font is a single-line pen font.
    pub single_line: bool,
}

impl Text {
    /// Why this text cannot be kept, as the end of a sentence that starts
    /// "the text '{name}' ". Values out of range are refused, never clamped.
    pub fn check(&self) -> Result<(), String> {
        let trim = match self.trim {
            Trim::Auto => 1.0,
            Trim::Percent(v) => v,
        };
        let numbers = [
            self.size_mm,
            self.letter_spacing_mm,
            self.line_spacing,
            trim,
            self.baseline[0],
            self.baseline[1],
        ];
        if !numbers.iter().all(|v| v.is_finite())
            || !self.font.coords.iter().all(|c| c.value.is_finite())
        {
            return Err("has a value that is not a number.".into());
        }
        if !SIZE_MM.contains(&self.size_mm) {
            return Err(format!(
                "has a size of {} mm. It must be 1 to 500 mm.",
                self.size_mm
            ));
        }
        if self.letter_spacing_mm.abs() > self.size_mm {
            return Err(format!(
                "has a letter spacing of {} mm. It must be between minus and plus its size.",
                self.letter_spacing_mm
            ));
        }
        if !LINE_SPACING.contains(&self.line_spacing) {
            return Err(format!(
                "has a line spacing of {}. It must be 0.5 to 3.",
                self.line_spacing
            ));
        }
        let chars = self.string.chars().count();
        if chars > MAX_CHARS {
            return Err(format!(
                "holds {chars} characters. A text holds at most 2000."
            ));
        }
        if self.font.postscript_name.is_empty() && self.font.family.is_empty() {
            return Err("names no font.".into());
        }
        if let Trim::Percent(v) = self.trim
            && !TRIM_PERCENT.contains(&v)
        {
            return Err(format!("trims branches by {v} %. It must be 1 to 50 %."));
        }
        Ok(())
    }
}

/// The most characters of the words a text's name keeps.
const AUTO_NAME_CHARS: usize = 24;

/// The name a text gets from its words: the first line, trimmed, or "Text"
/// when that is empty. A line longer than 24 characters is cut after its
/// last whole word that fits, with "..." ("ONE SMALL CUT FOR A..."), so a
/// name never ends in half a word; one word longer than that is cut at 24
/// characters, with "...".
pub fn auto_name(string: &str) -> String {
    let first = string.split('\n').next().unwrap_or("").trim();
    if first.is_empty() {
        return "Text".into();
    }
    if first.chars().count() <= AUTO_NAME_CHARS {
        return first.into();
    }
    let head: String = first.chars().take(AUTO_NAME_CHARS + 1).collect();
    // The last space within the first 24 characters (or right after them,
    // when the 24th ends a word) ends the last whole word.
    let cut = match head.rfind(char::is_whitespace) {
        Some(i) if !head[..i].trim_end().is_empty() => head[..i].trim_end().to_string(),
        _ => first.chars().take(AUTO_NAME_CHARS).collect(),
    };
    format!("{cut}...")
}

/// The name 0.1 gave a text from its words: the first line's first 24
/// characters, cut anywhere. A text saved with it still has the words'
/// own name, so the name keeps following the words.
pub fn auto_name_0_1(string: &str) -> String {
    let first = string.split('\n').next().unwrap_or("").trim();
    if first.is_empty() {
        "Text".into()
    } else {
        first.chars().take(AUTO_NAME_CHARS).collect()
    }
}

/// Words as a text keeps them: Windows and old Mac line ends become `\n`,
/// a tab becomes a space.
pub fn clean_words(s: &str) -> String {
    s.replace("\r\n", "\n")
        .replace(['\r'], "\n")
        .replace('\t', " ")
}

/// A text with the default settings: no letter spacing, line spacing 1,
/// left aligned, cut as an outline, touching letters joined, branches
/// trimmed automatically, the baseline at the page's origin and no
/// findings yet.
pub fn new_text(string: String, font: FontId, size_mm: f64) -> Text {
    Text {
        string,
        font,
        size_mm,
        letter_spacing_mm: 0.0,
        line_spacing: 1.0,
        align: Align::Left,
        draw: Draw::Outline,
        join_letters: true,
        trim: Trim::Auto,
        baseline: [0.0, 0.0],
        missing_chars: Vec::new(),
        wide_letters: 0,
        single_line: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn font() -> FontId {
        FontId {
            postscript_name: "IBMPlexSans-SmBld".into(),
            family: "IBM Plex Sans".into(),
            style: "SemiBold".into(),
            weight: 600,
            italic: false,
            stretch: 5,
            coords: Vec::new(),
        }
    }

    fn text() -> Text {
        new_text("Hi".into(), font(), 10.0)
    }

    #[test]
    fn a_text_round_trips_through_json() {
        let mut t = Text {
            string: "Hello\nworld".into(),
            font: FontId {
                coords: vec![Coord {
                    axis: "wght".into(),
                    value: 450.0,
                }],
                ..font()
            },
            size_mm: 12.5,
            letter_spacing_mm: -0.5,
            line_spacing: 1.25,
            align: Align::Centre,
            draw: Draw::CentreLine,
            join_letters: false,
            trim: Trim::Percent(12.5),
            baseline: [3.0, 14.25],
            missing_chars: vec!['ש', '€'],
            wide_letters: 2,
            single_line: true,
        };
        let json = serde_json::to_value(&t).unwrap();
        assert_eq!(json["trim"], serde_json::json!(12.5));
        assert_eq!(json["align"], "centre");
        assert_eq!(json["draw"], "centre_line");
        assert_eq!(json["font"]["coords"][0]["axis"], "wght");
        let back: Text = serde_json::from_value(json).unwrap();
        assert_eq!(back, t);

        t.trim = Trim::Auto;
        t.font.coords.clear();
        let json = serde_json::to_value(&t).unwrap();
        assert_eq!(json["trim"], "auto");
        assert!(json["font"].get("coords").is_none(), "{json}");
        let back: Text = serde_json::from_value(json).unwrap();
        assert_eq!(back, t);

        // The findings are always written, and a file needs them (no
        // compatibility before the first release).
        let json = serde_json::to_value(&t).unwrap();
        for key in ["missing_chars", "wide_letters", "single_line"] {
            assert!(json.get(key).is_some(), "{key} in {json}");
            let mut without = json.clone();
            without.as_object_mut().unwrap().remove(key);
            assert!(serde_json::from_value::<Text>(without).is_err(), "{key}");
        }

        assert!(serde_json::from_value::<Trim>(serde_json::json!("none")).is_err());
    }

    #[test]
    fn ranges_are_checked_not_clamped() {
        type Edit = fn(&mut Text);
        let refused: [(Edit, &str); 10] = [
            (
                |t| t.size_mm = 0.99,
                "has a size of 0.99 mm. It must be 1 to 500 mm.",
            ),
            (
                |t| t.size_mm = 500.01,
                "has a size of 500.01 mm. It must be 1 to 500 mm.",
            ),
            (
                |t| t.letter_spacing_mm = -10.01,
                "has a letter spacing of -10.01 mm. It must be between minus and plus its size.",
            ),
            (
                |t| t.line_spacing = 0.49,
                "has a line spacing of 0.49. It must be 0.5 to 3.",
            ),
            (
                |t| t.line_spacing = 3.01,
                "has a line spacing of 3.01. It must be 0.5 to 3.",
            ),
            (
                |t| t.string = "a".repeat(2001),
                "holds 2001 characters. A text holds at most 2000.",
            ),
            (
                |t| {
                    t.font.postscript_name.clear();
                    t.font.family.clear();
                },
                "names no font.",
            ),
            (
                |t| t.trim = Trim::Percent(0.5),
                "trims branches by 0.5 %. It must be 1 to 50 %.",
            ),
            (
                |t| t.size_mm = f64::NAN,
                "has a value that is not a number.",
            ),
            (
                |t| t.baseline[1] = f64::INFINITY,
                "has a value that is not a number.",
            ),
        ];
        for (edit, why) in refused {
            let mut t = text();
            edit(&mut t);
            assert_eq!(t.check(), Err(why.to_string()));
        }

        let fine: [Edit; 9] = [
            |t| t.size_mm = 1.0,
            |t| t.size_mm = 500.0,
            |t| t.letter_spacing_mm = -10.0,
            |t| t.letter_spacing_mm = 10.0,
            |t| t.line_spacing = 0.5,
            |t| t.line_spacing = 3.0,
            |t| t.string = "ש".repeat(2000),
            |t| {
                t.font.postscript_name.clear();
                t.font.family = "Old Font".into();
            },
            |t| t.trim = Trim::Percent(50.0),
        ];
        for edit in fine {
            let mut t = text();
            edit(&mut t);
            assert_eq!(t.check(), Ok(()), "{t:?}");
        }
    }

    #[test]
    fn the_auto_name_is_the_first_line() {
        assert_eq!(
            auto_name("  Happy birthday, dear friend\nline 2"),
            "Happy birthday, dear..."
        );
        assert_eq!(
            auto_name("ONE SMALL CUT FOR A MAKER"),
            "ONE SMALL CUT FOR A..."
        );
        // Exactly 24 characters stay whole.
        assert_eq!(
            auto_name("ONE SMALL CUT FOR A MAKE"),
            "ONE SMALL CUT FOR A MAKE"
        );
        // The 24th character ends a word: that word stays.
        assert_eq!(
            auto_name("ONE SMALL CUT FOR A MAKE IT"),
            "ONE SMALL CUT FOR A MAKE..."
        );
        assert_eq!(
            auto_name("Supercalifragilisticexpialidocious"),
            "Supercalifragilisticexpi..."
        );
        assert_eq!(auto_name(""), "Text");
        assert_eq!(auto_name("\n\nx"), "Text");
        assert_eq!(auto_name("   "), "Text");
        assert_eq!(auto_name("שלום"), "שלום");
    }

    #[test]
    fn the_0_1_name_is_the_first_24_characters() {
        assert_eq!(
            auto_name_0_1("ONE SMALL CUT FOR A MAKER"),
            "ONE SMALL CUT FOR A MAKE"
        );
        assert_eq!(auto_name_0_1(""), "Text");
    }

    #[test]
    fn pasted_words_are_cleaned() {
        assert_eq!(clean_words("a\r\nb\rc\td"), "a\nb\nc d");
    }

    #[test]
    fn a_new_text_has_the_defaults() {
        let t = text();
        assert_eq!(t.string, "Hi");
        assert_eq!(t.size_mm, 10.0);
        assert_eq!(t.letter_spacing_mm, 0.0);
        assert_eq!(t.line_spacing, 1.0);
        assert_eq!(t.align, Align::Left);
        assert_eq!(t.draw, Draw::Outline);
        assert!(t.join_letters);
        assert_eq!(t.trim, Trim::Auto);
        assert_eq!(t.baseline, [0.0, 0.0]);
        assert!(t.missing_chars.is_empty());
        assert_eq!(t.wide_letters, 0);
        assert!(!t.single_line);
        assert_eq!(t.check(), Ok(()));
    }
}
