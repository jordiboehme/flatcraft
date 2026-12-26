//! The theme preference: a file without the key follows the system.

use flatcraft_engine::prefs::{Preferences, Theme};

#[test]
fn a_new_install_follows_the_system() {
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(Preferences::load(dir.path()).theme, Theme::System);
    assert_eq!(Preferences::default().theme, Theme::System);
}

#[test]
fn system_round_trips() {
    let dir = tempfile::tempdir().unwrap();
    let p = Preferences {
        theme: Theme::System,
        ..Preferences::default()
    };
    p.save(dir.path()).unwrap();
    let text = std::fs::read_to_string(dir.path().join("preferences.toml")).unwrap();
    assert!(text.contains("theme = \"System\""), "{text}");
    assert_eq!(Preferences::load(dir.path()).theme, Theme::System);
}

#[test]
fn a_file_keeps_its_theme_or_follows_the_system() {
    for (text, want) in [
        ("theme = \"Dark\"\n", Theme::Dark),
        ("theme = \"Light\"\n", Theme::Light),
        ("allow_agent_cuts = true\n", Theme::System),
        ("", Theme::System),
    ] {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("preferences.toml"), text).unwrap();
        assert_eq!(Preferences::load(dir.path()).theme, want, "{text:?}");
    }
}
