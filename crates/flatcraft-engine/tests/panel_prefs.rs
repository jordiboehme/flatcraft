//! The Machines panel's choice in the preferences: older files load with
//! "auto", the choice round-trips.

use flatcraft_engine::prefs::{PanelUser, Preferences};

fn load(toml: &str) -> Preferences {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("preferences.toml"), toml).unwrap();
    Preferences::load(dir.path())
}

#[test]
fn a_0_1_0_preferences_file_loads_with_auto_machines() {
    let p = load(
        "theme = \"Dark\"\npanel_objects = \"collapsed\"\npanel_settings = \"open\"\npanel_cut = \"open\"\nribbon_pins = [\"undo\"]\n",
    );
    assert_eq!(p.panel_machines, PanelUser::None);
    assert_eq!(p.panel_objects, PanelUser::Collapsed);
    assert_eq!(p.panel_settings, PanelUser::Open);
    assert_eq!(p.panel_cut, PanelUser::Open);
}

#[test]
fn a_0_2_0_preferences_file_loads_with_auto_machines() {
    let p = load(
        "theme = \"Light\"\npanel_objects = \"collapsed\"\npanel_settings = \"collapsed\"\npanel_cut = \"open\"\nribbon_pins = [\"undo\"]\nmat_color_dark = \"#010203\"\n\n[snap]\non = false\n",
    );
    assert_eq!(p.panel_machines, PanelUser::None);
    assert_eq!(p.panel_objects, PanelUser::Collapsed);
    assert_eq!(p.panel_settings, PanelUser::Collapsed);
    assert_eq!(p.panel_cut, PanelUser::Open);
    assert_eq!(p.mat_color_dark, [1, 2, 3]);
}

#[test]
fn machines_choice_round_trips() {
    let dir = tempfile::tempdir().unwrap();
    let p = Preferences {
        panel_machines: PanelUser::Open,
        ..Preferences::default()
    };
    p.save(dir.path()).unwrap();
    assert_eq!(
        Preferences::load(dir.path()).panel_machines,
        PanelUser::Open
    );
}
