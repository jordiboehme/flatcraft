//! The Machines panel's choice and the jobs list's limit in the
//! preferences: older files load with "auto" and the last 7 jobs, the
//! choices round-trip.

use flatcraft_engine::prefs::{JobsListLimit, PanelUser, Preferences, Theme};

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
fn a_0_1_0_preferences_file_loads_with_the_last_7_jobs() {
    let p = load(
        "theme = \"Dark\"\npanel_objects = \"collapsed\"\npanel_settings = \"open\"\npanel_cut = \"open\"\nribbon_pins = [\"undo\"]\n",
    );
    assert_eq!(p.jobs_list, JobsListLimit::Last(7));
    assert_eq!(p.theme, Theme::Dark);
}

#[test]
fn a_0_2_0_preferences_file_loads_with_the_last_7_jobs() {
    let p = load(
        "theme = \"Light\"\npanel_objects = \"collapsed\"\npanel_settings = \"collapsed\"\npanel_cut = \"open\"\nribbon_pins = [\"undo\"]\nmat_color_dark = \"#010203\"\n\n[snap]\non = false\n",
    );
    assert_eq!(p.jobs_list, JobsListLimit::Last(7));
    assert_eq!(p.mat_color_dark, [1, 2, 3]);
}

#[test]
fn a_bad_jobs_list_value_falls_back_and_the_rest_loads() {
    let p = load("theme = \"Dark\"\njobs_list = { last = 0 }\n");
    assert_eq!(p.jobs_list, JobsListLimit::Last(1));
    assert_eq!(p.theme, Theme::Dark);
    let p = load("theme = \"Dark\"\njobs_list = { days = 9000 }\n");
    assert_eq!(p.jobs_list, JobsListLimit::Days(365));
    let p = load("theme = \"Dark\"\njobs_list = \"x\"\n");
    assert_eq!(p.jobs_list, JobsListLimit::Last(7));
    assert_eq!(p.theme, Theme::Dark);
    let p = load("theme = \"Dark\"\njobs_list = { weeks = 2 }\n");
    assert_eq!(p.jobs_list, JobsListLimit::Last(7));
    assert_eq!(p.theme, Theme::Dark);
}

#[test]
fn the_jobs_list_choice_round_trips() {
    let dir = tempfile::tempdir().unwrap();
    let p = Preferences {
        jobs_list: JobsListLimit::Days(30),
        ..Preferences::default()
    };
    p.save(dir.path()).unwrap();
    assert_eq!(
        Preferences::load(dir.path()).jobs_list,
        JobsListLimit::Days(30)
    );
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

#[test]
fn a_0_3_0_pin_list_with_the_debug_toggle_loads_without_it() {
    let p = load(
        "theme = \"Dark\"\nribbon_pins = [\"zoom.fit\", \"panel.debug\", \"panel.objects\"]\n",
    );
    assert_eq!(p.ribbon_pins, ["zoom.fit", "panel.objects"]);
    let p = load("theme = \"Dark\"\nribbon_pins = [\"panel.debug\"]\n");
    assert!(
        p.ribbon_pins.is_empty(),
        "a retired pin is no unknown pin: no fall back to the defaults"
    );
    assert!(!flatcraft_engine::prefs::default_ribbon_pins().contains(&"panel.debug".to_string()));
}

#[test]
fn a_pin_list_of_an_unknown_id_and_the_debug_toggle_loads_empty() {
    let p = load("theme = \"Dark\"\nribbon_pins = [\"bogus\", \"panel.debug\"]\n");
    assert!(p.ribbon_pins.is_empty());
}
