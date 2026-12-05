//! The words and size of a pasted text, and the installed face its font
//! facts name.

use flatcraft_core::text::{FontId, MAX_CHARS, clean_words};
use flatcraft_import::text::library::{Family, StyleEntry};

/// Millimetres in a point.
pub const PT_MM: f64 = 25.4 / 72.0;
/// The size of a copied text that names none, in points (RTF's default).
pub const DEFAULT_PT: f64 = 12.0;

/// The size FlatCraft gives a text of `size_pt` points: the height of its
/// capitals in mm, with the font's cap height as a share of its em.
pub fn size_mm_of(size_pt: f64, cap_ratio: f64) -> f64 {
    size_pt * PT_MM * cap_ratio
}

/// Pasted words as a text keeps them: line ends cleaned, blank lines at
/// the start and the end dropped, and at most `MAX_CHARS` characters.
/// `true` when the words were cut.
pub fn pasted_words(s: &str) -> (String, bool) {
    let cleaned = clean_words(s);
    let words = without_blank_ends(&cleaned);
    if words.chars().count() <= MAX_CHARS {
        return (words.to_string(), false);
    }
    let kept: String = words.chars().take(MAX_CHARS).collect();
    (without_blank_ends(&kept).to_string(), true)
}

/// `s` without its blank lines at the start and the end. A line of only
/// spaces counts as blank; the spaces in front of the first words stay.
fn without_blank_ends(s: &str) -> &str {
    let blank = |line: &str| line.trim().is_empty();
    let lines: Vec<&str> = s.split('\n').collect();
    let Some(first) = lines.iter().position(|l| !blank(l)) else {
        return "";
    };
    let last = lines.iter().rposition(|l| !blank(l)).unwrap_or(first);
    let start: usize = lines[..first].iter().map(|l| l.len() + 1).sum();
    let end: usize = start
        + lines[first..=last]
            .iter()
            .map(|l| l.len() + 1)
            .sum::<usize>()
        - 1;
    &s[start..end]
}

/// The face of `families` that a copied text's font names: a family of
/// that name, else the face of that PostScript name. A face found by its
/// PostScript name is kept when it is bold or italic already as asked;
/// else its family is searched again, keeping what the face had. In a
/// family, the style nearest to bold or regular wins, then upright or
/// italic as asked, then normal width. `None` when no font has the name.
pub fn match_face(families: &[Family], family: &str, bold: bool, italic: bool) -> Option<FontId> {
    if let Some(f) = families
        .iter()
        .find(|f| f.name.eq_ignore_ascii_case(family))
    {
        return nearest(f, bold, italic);
    }
    let (f, style) = families.iter().find_map(|f| {
        f.styles
            .iter()
            .find(|s| s.id.postscript_name.eq_ignore_ascii_case(family))
            .map(|s| (f, s))
    })?;
    // macOS RTF names the styled face itself and sets `\b` or `\i` too:
    // a face that has the asked traits already is kept as it is.
    let lacks_bold = bold && style.id.weight < 600;
    let lacks_italic = italic && !style.id.italic;
    if lacks_bold || lacks_italic {
        nearest(f, bold || style.id.weight >= 600, italic || style.id.italic)
    } else {
        Some(style.id.clone())
    }
}

/// The style of `family` nearest to bold (700) or regular (400), then
/// with the italic flag asked, then nearest to normal width (5).
fn nearest(family: &Family, bold: bool, italic: bool) -> Option<FontId> {
    let weight = if bold { 700 } else { 400 };
    let rank = |s: &&StyleEntry| {
        (
            s.id.weight.abs_diff(weight),
            s.id.italic != italic,
            s.id.stretch.abs_diff(5),
        )
    };
    family.styles.iter().min_by_key(rank).map(|s| s.id.clone())
}

#[cfg(test)]
mod tests {
    use super::*;
    use flatcraft_import::text::testing::fixed_library;

    #[test]
    fn points_become_cap_height_mm() {
        assert!((size_mm_of(12.0, 0.7) - 12.0 * 25.4 / 72.0 * 0.7).abs() < 1e-12);
    }

    #[test]
    fn blank_end_lines_go_and_breaks_stay() {
        assert_eq!(
            pasted_words("\r\n\n  \nA\r\n\nB\n \n"),
            ("A\n\nB".into(), false)
        );
        assert_eq!(
            pasted_words("\n  indented\tline\n"),
            ("  indented line".into(), false)
        );
        assert_eq!(pasted_words(" \n\n"), (String::new(), false));
    }

    #[test]
    fn text_is_cut_at_2000_characters() {
        let (s, cut) = pasted_words(&"ab".repeat(1100));
        assert_eq!(s.chars().count(), 2000);
        assert!(cut);
        let (s, cut) = pasted_words(&"é".repeat(2000));
        assert_eq!(s.chars().count(), 2000);
        assert!(!cut);
    }

    #[test]
    fn faces_match_by_family_then_postscript_name() {
        let families = fixed_library().families();
        let ps = |family: &str, bold: bool, italic: bool| {
            match_face(&families, family, bold, italic).map(|f| f.postscript_name)
        };
        assert_eq!(
            ps("ibm plex sans", true, false).as_deref(),
            Some("IBMPlexSans-SmBld")
        );
        assert_eq!(
            ps("IBM Plex Sans", false, false).as_deref(),
            Some("IBMPlexSans")
        );
        assert_eq!(
            ps("IBMPlexSans-Medm", false, false).as_deref(),
            Some("IBMPlexSans-Medm")
        );
        assert_eq!(ps("Futura", false, false), None);
        assert_eq!(
            ps("IBM Plex Mono Var", true, false).as_deref(),
            Some("IBMPlexMonoVar-Bold")
        );
        // A PostScript name with bold picks in its family.
        assert_eq!(
            ps("IBMPlexSans", true, false).as_deref(),
            Some("IBMPlexSans-SmBld")
        );
        assert_eq!(
            ps("ibmplexmonovar-bold", false, false).as_deref(),
            Some("IBMPlexMonoVar-Bold")
        );
    }

    /// A family with upright and italic faces at 400 and 700; the test
    /// fonts have no italic faces.
    fn sans_with_italics() -> Vec<Family> {
        let style = |ps: &str, style: &str, weight: u16, italic: bool| StyleEntry {
            id: FontId {
                postscript_name: ps.into(),
                family: "Sans".into(),
                style: style.into(),
                weight,
                italic,
                stretch: 5,
                coords: Vec::new(),
            },
            file: None,
        };
        vec![Family {
            name: "Sans".into(),
            styles: vec![
                style("Sans-Regular", "Regular", 400, false),
                style("Sans-Oblique", "Oblique", 400, true),
                style("Sans-Bold", "Bold", 700, false),
                style("Sans-BoldOblique", "Bold Oblique", 700, true),
            ],
        }]
    }

    #[test]
    fn a_face_picked_again_keeps_what_it_had() {
        let families = sans_with_italics();
        let ps = |family: &str, bold: bool, italic: bool| {
            match_face(&families, family, bold, italic).map(|f| f.postscript_name)
        };
        assert_eq!(
            ps("Sans-Oblique", true, false).as_deref(),
            Some("Sans-BoldOblique")
        );
        assert_eq!(
            ps("Sans-Bold", false, true).as_deref(),
            Some("Sans-BoldOblique")
        );
        assert_eq!(
            ps("Sans-Oblique", false, true).as_deref(),
            Some("Sans-Oblique")
        );
        assert_eq!(ps("sans", true, true).as_deref(), Some("Sans-BoldOblique"));
    }

    #[test]
    fn a_postscript_face_that_is_bold_already_is_kept() {
        let families = fixed_library().families();
        let ps = |family: &str, bold: bool, italic: bool| {
            match_face(&families, family, bold, italic).map(|f| f.postscript_name)
        };
        // macOS RTF writes the bold face's own name and `\b` as well.
        assert_eq!(
            ps("IBMPlexMonoVar-SmBld", true, false).as_deref(),
            Some("IBMPlexMonoVar-SmBld")
        );
        // A face that is not bold yet is picked again in its family.
        assert_eq!(
            ps("IBMPlexMonoVar-Light", true, false).as_deref(),
            Some("IBMPlexMonoVar-Bold")
        );
    }
}
