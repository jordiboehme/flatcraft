//! IBM Plex, built into the binary. egui's default fonts are off.

use std::sync::Arc;

use egui::{FontData, FontDefinitions, FontFamily, FontId};

const SANS_REGULAR: &[u8] = include_bytes!("../../../../assets/fonts/IBMPlexSans-Regular.ttf");
const SANS_MEDIUM: &[u8] = include_bytes!("../../../../assets/fonts/IBMPlexSans-Medium.ttf");
const SANS_SEMIBOLD: &[u8] = include_bytes!("../../../../assets/fonts/IBMPlexSans-SemiBold.ttf");
const MONO_REGULAR: &[u8] = include_bytes!("../../../../assets/fonts/IBMPlexMono-Regular.ttf");
const HEBREW_REGULAR: &[u8] =
    include_bytes!("../../../../assets/fonts/IBMPlexSansHebrew-Regular.ttf");
const ARABIC_REGULAR: &[u8] =
    include_bytes!("../../../../assets/fonts/IBMPlexSansArabic-Regular.ttf");

/// Lucide's "copy" for the clipboard sign, which egui's colour picker writes
/// on its copy button and Plex lacks (see `assets/icons/README.md`).
const COPY_GLYPH: &[u8] = include_bytes!("../../../../assets/icons/copy-glyph.ttf");

/// The fallbacks of every family, after Plex Sans: Hebrew and Arabic
/// letters in the names and notes of texts, and the copy icon. egui has no bidi and no
/// shaping, so Hebrew shows in stored order and Arabic unjoined, but no
/// boxes.
const FALLBACKS: [&str; 3] = [
    "plex-sans-hebrew-regular",
    "plex-sans-arabic-regular",
    "copy-glyph",
];

/// Family name of IBM Plex Sans Medium.
pub const MEDIUM: &str = "Plex Sans Medium";
/// Family name of IBM Plex Sans SemiBold.
pub const SEMIBOLD: &str = "Plex Sans SemiBold";

/// The font definitions: Plex Sans for proportional text, Plex Mono for
/// monospace, and the Medium and SemiBold weights as named families. Each
/// family falls back to Plex Sans Hebrew and Plex Sans Arabic.
pub fn definitions() -> FontDefinitions {
    let mut defs = FontDefinitions::empty();
    for (name, bytes) in [
        ("plex-sans-regular", SANS_REGULAR),
        ("plex-sans-medium", SANS_MEDIUM),
        ("plex-sans-semibold", SANS_SEMIBOLD),
        ("plex-mono-regular", MONO_REGULAR),
        ("plex-sans-hebrew-regular", HEBREW_REGULAR),
        ("plex-sans-arabic-regular", ARABIC_REGULAR),
        ("copy-glyph", COPY_GLYPH),
    ] {
        defs.font_data
            .insert(name.into(), Arc::new(FontData::from_static(bytes)));
    }
    defs.families
        .insert(FontFamily::Proportional, vec!["plex-sans-regular".into()]);
    defs.families.insert(
        FontFamily::Monospace,
        vec!["plex-mono-regular".into(), "plex-sans-regular".into()],
    );
    defs.families.insert(
        FontFamily::Name(MEDIUM.into()),
        vec!["plex-sans-medium".into(), "plex-sans-regular".into()],
    );
    defs.families.insert(
        FontFamily::Name(SEMIBOLD.into()),
        vec!["plex-sans-semibold".into(), "plex-sans-regular".into()],
    );
    for list in defs.families.values_mut() {
        list.extend(FALLBACKS.iter().map(|&f| f.to_owned()));
    }
    defs
}

/// Installs the Plex fonts. Call it before the first frame that shows text.
pub fn install(ctx: &egui::Context) {
    ctx.set_fonts(definitions());
}

pub fn medium(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(MEDIUM.into()))
}

pub fn semibold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(SEMIBOLD.into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn missing(text: &str) -> Vec<char> {
        let ctx = egui::Context::default();
        install(&ctx);
        let mut out = ctx.run_ui(Default::default(), |_| {});
        out.textures_delta.clear();
        ctx.fonts_mut(|f| {
            text.chars()
                .filter(|c| !f.has_glyph(&FontId::proportional(14.0), *c))
                .collect()
        })
    }

    /// Characters egui itself draws as text in the widgets FlatCraft uses:
    /// the ellipsis of elided text, the minus and thin space of drag
    /// values, degrees and the multiplication sign. Arrows, check marks and
    /// menu chevrons are painted shapes, not glyphs. The clipboard is on the
    /// copy button of its colour picker.
    #[test]
    fn plex_covers_the_glyphs_egui_draws() {
        assert_eq!(
            missing("\u{2026}\u{2212}\u{2009}\u{b0}\u{d7}\u{1f4cb}"),
            Vec::<char>::new()
        );
    }

    /// The names and notes of Hebrew and Arabic texts draw real letters.
    #[test]
    fn hebrew_and_arabic_have_letters() {
        assert_eq!(
            missing("\u{5e9}\u{5dc}\u{5d5}\u{5dd} \u{633}\u{644}\u{627}\u{645}"),
            Vec::<char>::new()
        );
    }

    /// Plex has no macOS modifier symbols and no warning sign. egui only
    /// draws them for `Context::format_shortcut` texts and for images that
    /// fail to load. FlatCraft uses neither: shortcut hints are written out
    /// ("Cmd+S") and icons are textures. egui's own fonts would cover them,
    /// but they bring the OFL and Ubuntu font licences, which deny.toml does
    /// not allow. If this test fails, Plex gained them: drop the rule.
    #[test]
    fn plex_lacks_the_modifier_symbols() {
        assert_eq!(
            missing("\u{2318}\u{21e7}\u{2303}\u{2325}\u{26a0}"),
            vec!['\u{2318}', '\u{21e7}', '\u{2303}', '\u{2325}', '\u{26a0}']
        );
    }
}
