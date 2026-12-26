//! The save offer's preference and the last save folder: older files load
//! with the offer on and no folder, both round-trip.

use flatcraft_engine::prefs::{PanelUser, Preferences};

fn load(toml: &str) -> Preferences {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("preferences.toml"), toml).unwrap();
    Preferences::load(dir.path())
}

#[test]
fn a_0_1_0_preferences_file_offers_to_save() {
    let p = load(
        "theme = \"Dark\"\npanel_objects = \"collapsed\"\npanel_settings = \"open\"\npanel_cut = \"open\"\nribbon_pins = [\"undo\"]\n",
    );
    assert!(p.offer_save);
    assert_eq!(p.last_save_folder, None);
    assert_eq!(p.panel_objects, PanelUser::Collapsed);
}

#[test]
fn a_0_2_0_preferences_file_offers_to_save() {
    let p = load(
        "theme = \"Light\"\npanel_objects = \"collapsed\"\npanel_settings = \"collapsed\"\npanel_cut = \"open\"\nribbon_pins = [\"undo\"]\nmat_color_dark = \"#010203\"\n\n[snap]\non = false\n",
    );
    assert!(p.offer_save);
    assert_eq!(p.last_save_folder, None);
    assert_eq!(p.mat_color_dark, [1, 2, 3]);
}

#[test]
fn offer_and_folder_round_trip() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("Projects");
    Preferences {
        offer_save: false,
        last_save_folder: Some(folder.clone()),
        ..Default::default()
    }
    .save(dir.path())
    .unwrap();
    let p = Preferences::load(dir.path());
    assert!(!p.offer_save);
    assert_eq!(p.last_save_folder, Some(folder));
}
