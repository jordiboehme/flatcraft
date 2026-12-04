//! Test fonts, for the tests of every crate. Only built with the `testing`
//! feature, which only dev-dependencies turn on.

use super::library::FontLibrary;

/// The folder of the test fonts, `tests/fixtures/fonts/` in the repository.
const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fixtures/fonts/");

/// The four test fonts: Plex Sans Arabic and Hebrew, Plex Mono Var and
/// Relief SingleLine CAD.
const ALL: [&str; 4] = [
    "IBMPlexSansArabic-Regular.ttf",
    "IBMPlexSansHebrew-Regular.ttf",
    "IBMPlexMonoVar-Roman.ttf",
    "ReliefSingleLineCAD-Regular.ttf",
];

/// The bytes of the test font `name`, such as `IBMPlexSansHebrew-Regular.ttf`.
pub fn fixture_font(name: &str) -> Vec<u8> {
    let path = format!("{FIXTURES}{name}");
    std::fs::read(&path).unwrap_or_else(|e| panic!("{path}: {e}"))
}

/// The shipped faces plus all four test fonts, ready at once.
pub fn fixed_library() -> FontLibrary {
    FontLibrary::fixed(ALL.iter().map(|name| fixture_font(name)).collect())
}
