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

/// The 0.1.0 and 0.3.0 shapes (as in `recent_workspace.rs`) load with an
/// Auto Jobs panel and every other field as before.
#[test]
fn a_0_3_0_preference_file_gets_an_auto_jobs_panel() {
    let v010 = r#"
theme = "Dark"
panel_objects = "open"
panel_settings = "open"
panel_cut = "open"
recent_projects = ["/tmp/a.flatcraft"]

[[recent_details]]
path = "/tmp/a.flatcraft"
opened_unix_s = 1765000000
workspace = "Prepare"
"#;
    let p = load(v010);
    assert_eq!(p.panel_jobs, PanelUser::None);
    assert_eq!(p.theme, Theme::Dark);
    assert_eq!(
        (
            p.panel_objects,
            p.panel_settings,
            p.panel_cut,
            p.panel_machines
        ),
        (
            PanelUser::Open,
            PanelUser::Open,
            PanelUser::Open,
            PanelUser::None
        )
    );
    assert_eq!(p.recent_details.len(), 1);
    assert_eq!(p.recent_details[0].workspace, "Prepare");

    let v030 = r#"
theme = "Dark"
panel_objects = "open"
panel_settings = "open"
panel_cut = "collapsed"
panel_machines = "collapsed"
jobs_list = 20
ribbon_pins = ["panel.objects"]
recent_projects = ["/tmp/a.flatcraft", "/tmp/b.flatcraft"]

[[recent_details]]
path = "/tmp/a.flatcraft"
opened_unix_s = 1765000000
workspace = "Prepare"

[[recent_details]]
path = "/tmp/b.flatcraft"
opened_unix_s = 1765000100
workspace = "Cut"
"#;
    let p = load(v030);
    assert_eq!(p.panel_jobs, PanelUser::None);
    assert_eq!(
        (
            p.panel_objects,
            p.panel_settings,
            p.panel_cut,
            p.panel_machines
        ),
        (
            PanelUser::Open,
            PanelUser::Open,
            PanelUser::Collapsed,
            PanelUser::Collapsed
        )
    );
    assert_eq!(p.ribbon_pins, ["panel.objects"]);
    assert_eq!(p.recent_details.len(), 2);
    assert_eq!(p.recent_details[1].workspace, "Cut");
}

#[test]
fn the_jobs_panel_choice_round_trips() {
    let dir = tempfile::tempdir().unwrap();
    let p = Preferences {
        panel_jobs: PanelUser::Collapsed,
        ..Preferences::default()
    };
    p.save(dir.path()).unwrap();
    assert_eq!(
        Preferences::load(dir.path()).panel_jobs,
        PanelUser::Collapsed
    );
}

/// The 0.1.0 and 0.3.0 shapes, and a 0.4.0 one from before the Journal
/// was a workspace, load with an Auto Details panel and every other field
/// as before.
#[test]
fn a_0_3_0_preference_file_gets_an_auto_details_panel() {
    let choices = |p: &Preferences| {
        [
            p.panel_objects,
            p.panel_settings,
            p.panel_cut,
            p.panel_machines,
            p.panel_jobs,
            p.panel_journal,
        ]
    };
    use PanelUser::{Collapsed, None as Auto, Open};
    let v010 = r#"
theme = "Dark"
panel_objects = "open"
panel_settings = "open"
panel_cut = "open"
recent_projects = ["/tmp/a.flatcraft"]

[[recent_details]]
path = "/tmp/a.flatcraft"
opened_unix_s = 1765000000
workspace = "Prepare"
"#;
    let p = load(v010);
    assert_eq!(choices(&p), [Open, Open, Open, Auto, Auto, Auto]);
    assert_eq!(p.theme, Theme::Dark);
    assert_eq!(p.recent_details.len(), 1);
    assert_eq!(p.recent_details[0].workspace, "Prepare");

    let v030 = r#"
theme = "Dark"
panel_objects = "open"
panel_settings = "open"
panel_cut = "collapsed"
panel_machines = "collapsed"
jobs_list = 20
ribbon_pins = ["panel.objects"]
recent_projects = ["/tmp/a.flatcraft", "/tmp/b.flatcraft"]

[[recent_details]]
path = "/tmp/a.flatcraft"
opened_unix_s = 1765000000
workspace = "Prepare"

[[recent_details]]
path = "/tmp/b.flatcraft"
opened_unix_s = 1765000100
workspace = "Cut"
"#;
    let p = load(v030);
    assert_eq!(choices(&p), [Open, Open, Collapsed, Collapsed, Auto, Auto]);
    assert_eq!(p.ribbon_pins, ["panel.objects"]);
    assert_eq!(p.recent_details.len(), 2);
    assert_eq!(p.recent_details[1].workspace, "Cut");

    let v040 = v030.replace(
        "jobs_list = 20\n",
        "panel_jobs = \"collapsed\"\njobs_list = 20\n",
    );
    let p = load(&v040);
    assert_eq!(
        choices(&p),
        [Open, Open, Collapsed, Collapsed, Collapsed, Auto]
    );
    assert_eq!(p.recent_details.len(), 2);
}

/// Files of 0.1.0 and 0.3.0 load with an Auto list in Machines, and every
/// other value is as before.
#[test]
fn an_older_file_gets_an_auto_machine_list() {
    use PanelUser::{Collapsed, None as Auto, Open};
    let v010 = r#"
theme = "Dark"
panel_objects = "open"
panel_settings = "open"
panel_cut = "open"
recent_projects = ["/tmp/a.flatcraft"]

[[recent_details]]
path = "/tmp/a.flatcraft"
opened_unix_s = 1765000000
workspace = "Prepare"
"#;
    let p = load(v010);
    assert_eq!(p.panel_machine_list, Auto);
    assert_eq!(
        (p.panel_objects, p.panel_settings, p.panel_cut),
        (Open, Open, Open)
    );
    assert_eq!((p.panel_machines, p.panel_jobs), (Auto, Auto));
    assert_eq!(p.theme, Theme::Dark);
    assert_eq!(p.recent_projects.len(), 1);
    assert_eq!(p.recent_details[0].workspace, "Prepare");

    let v030 = r#"
theme = "Dark"
panel_objects = "open"
panel_settings = "open"
panel_cut = "collapsed"
panel_machines = "collapsed"
jobs_list = 20
ribbon_pins = ["panel.objects"]
recent_projects = ["/tmp/a.flatcraft", "/tmp/b.flatcraft"]

[[recent_details]]
path = "/tmp/a.flatcraft"
opened_unix_s = 1765000000
workspace = "Prepare"

[[recent_details]]
path = "/tmp/b.flatcraft"
opened_unix_s = 1765000100
workspace = "Cut"
"#;
    let p = load(v030);
    assert_eq!(p.panel_machine_list, Auto);
    assert_eq!((p.panel_objects, p.panel_settings), (Open, Open));
    assert_eq!((p.panel_cut, p.panel_machines), (Collapsed, Collapsed));
    assert_eq!((p.panel_jobs, p.panel_journal), (Auto, Auto));
    assert_eq!(p.ribbon_pins, ["panel.objects"]);
    assert_eq!(p.recent_projects.len(), 2);
    assert_eq!(p.recent_details.len(), 2);
    assert_eq!(p.recent_details[1].workspace, "Cut");

    // A choice round-trips.
    let dir = tempfile::tempdir().unwrap();
    let p = Preferences {
        panel_machine_list: Collapsed,
        ..Preferences::default()
    };
    p.save(dir.path()).unwrap();
    let back = Preferences::load(dir.path());
    assert_eq!(back.panel_machine_list, Collapsed);
    assert_eq!(back.panel_journal, Auto);
}

/// Files of 0.1.0 and 0.3.0 load with an Auto details panel in Materials,
/// and every other value is as before.
#[test]
fn an_older_file_gets_an_auto_material_details_panel() {
    use PanelUser::{Collapsed, None as Auto, Open};
    let v010 = r#"
theme = "Dark"
panel_objects = "open"
panel_settings = "open"
panel_cut = "open"
recent_projects = ["/tmp/a.flatcraft"]

[[recent_details]]
path = "/tmp/a.flatcraft"
opened_unix_s = 1765000000
workspace = "Prepare"
"#;
    let p = load(v010);
    assert_eq!(p.panel_material_details, Auto);
    assert_eq!(
        (p.panel_objects, p.panel_settings, p.panel_cut),
        (Open, Open, Open)
    );
    assert_eq!((p.panel_machines, p.panel_jobs), (Auto, Auto));
    assert_eq!(p.theme, Theme::Dark);
    assert_eq!(p.recent_projects.len(), 1);
    assert_eq!(p.recent_details[0].workspace, "Prepare");

    let v030 = r#"
theme = "Dark"
panel_objects = "open"
panel_settings = "open"
panel_cut = "collapsed"
panel_machines = "collapsed"
jobs_list = 20
ribbon_pins = ["panel.objects"]
recent_projects = ["/tmp/a.flatcraft", "/tmp/b.flatcraft"]

[[recent_details]]
path = "/tmp/a.flatcraft"
opened_unix_s = 1765000000
workspace = "Prepare"

[[recent_details]]
path = "/tmp/b.flatcraft"
opened_unix_s = 1765000100
workspace = "Cut"
"#;
    let p = load(v030);
    assert_eq!(p.panel_material_details, Auto);
    assert_eq!((p.panel_objects, p.panel_settings), (Open, Open));
    assert_eq!((p.panel_cut, p.panel_machines), (Collapsed, Collapsed));
    assert_eq!((p.panel_jobs, p.panel_journal), (Auto, Auto));
    assert_eq!(p.panel_machine_list, Auto);
    assert_eq!(p.ribbon_pins, ["panel.objects"]);
    assert_eq!(p.recent_projects.len(), 2);
    assert_eq!(p.recent_details.len(), 2);
    assert_eq!(p.recent_details[1].workspace, "Cut");

    // A choice round-trips.
    let dir = tempfile::tempdir().unwrap();
    let p = Preferences {
        panel_material_details: Collapsed,
        ..Preferences::default()
    };
    p.save(dir.path()).unwrap();
    let back = Preferences::load(dir.path());
    assert_eq!(back.panel_material_details, Collapsed);
    assert_eq!(back.panel_journal, Auto);
}

/// Files of 0.1.0 and 0.3.0 load with an Auto Material card in Prepare,
/// and every other value is as before.
#[test]
fn an_older_file_gets_an_auto_material_card() {
    use PanelUser::{Collapsed, None as Auto, Open};
    let v010 = r#"
theme = "Dark"
panel_objects = "open"
panel_settings = "open"
panel_cut = "open"
recent_projects = ["/tmp/a.flatcraft"]

[[recent_details]]
path = "/tmp/a.flatcraft"
opened_unix_s = 1765000000
workspace = "Prepare"
"#;
    let p = load(v010);
    assert_eq!(p.panel_material, Auto);
    assert_eq!(
        (p.panel_objects, p.panel_settings, p.panel_cut),
        (Open, Open, Open)
    );
    assert_eq!((p.panel_machines, p.panel_jobs), (Auto, Auto));
    assert_eq!(p.theme, Theme::Dark);
    assert_eq!(p.recent_projects.len(), 1);
    assert_eq!(p.recent_details[0].workspace, "Prepare");

    let v030 = r#"
theme = "Dark"
panel_objects = "open"
panel_settings = "open"
panel_cut = "collapsed"
panel_machines = "collapsed"
jobs_list = 20
ribbon_pins = ["panel.objects"]
recent_projects = ["/tmp/a.flatcraft", "/tmp/b.flatcraft"]

[[recent_details]]
path = "/tmp/a.flatcraft"
opened_unix_s = 1765000000
workspace = "Prepare"

[[recent_details]]
path = "/tmp/b.flatcraft"
opened_unix_s = 1765000100
workspace = "Cut"
"#;
    let p = load(v030);
    assert_eq!(p.panel_material, Auto);
    assert_eq!((p.panel_objects, p.panel_settings), (Open, Open));
    assert_eq!((p.panel_cut, p.panel_machines), (Collapsed, Collapsed));
    assert_eq!((p.panel_jobs, p.panel_journal), (Auto, Auto));
    assert_eq!(p.panel_machine_list, Auto);
    assert_eq!(p.panel_material_details, Auto);
    assert_eq!(p.ribbon_pins, ["panel.objects"]);
    assert_eq!(p.recent_projects.len(), 2);
    assert_eq!(p.recent_details.len(), 2);
    assert_eq!(p.recent_details[1].workspace, "Cut");

    // A choice round-trips.
    let dir = tempfile::tempdir().unwrap();
    let p = Preferences {
        panel_material: Collapsed,
        ..Preferences::default()
    };
    p.save(dir.path()).unwrap();
    let back = Preferences::load(dir.path());
    assert_eq!(back.panel_material, Collapsed);
    assert_eq!(back.panel_journal, Auto);
}

#[test]
fn the_details_panel_choice_round_trips() {
    let dir = tempfile::tempdir().unwrap();
    let p = Preferences {
        panel_journal: PanelUser::Collapsed,
        ..Preferences::default()
    };
    p.save(dir.path()).unwrap();
    assert_eq!(
        Preferences::load(dir.path()).panel_journal,
        PanelUser::Collapsed
    );
}

/// Files from before the switch (0.1.0 and 0.3.0) show the material
/// colours, and keep every pin as it was.
#[test]
fn a_0_1_0_and_0_3_0_preferences_file_shows_material_colours() {
    let v010 = load(
        "theme = \"Dark\"\npanel_objects = \"collapsed\"\npanel_settings = \"open\"\npanel_cut = \"open\"\nrotate_each = true\n",
    );
    assert!(v010.show_material_colours);
    assert!(v010.rotate_each);
    assert_eq!(v010.theme, Theme::Dark);
    let v030 = load(
        "theme = \"Light\"\npanel_machines = \"collapsed\"\njobs_list = { last = 20 }\nribbon_pins = [\"zoom.fit\"]\n",
    );
    assert!(v030.show_material_colours);
    assert_eq!(v030.jobs_list, JobsListLimit::Last(20));
    assert_eq!(v030.panel_machines, PanelUser::Collapsed);
}

#[test]
fn the_material_colours_switch_round_trips() {
    let dir = tempfile::tempdir().unwrap();
    let p = Preferences {
        show_material_colours: false,
        ..Preferences::default()
    };
    p.save(dir.path()).unwrap();
    assert!(!Preferences::load(dir.path()).show_material_colours);
}

#[test]
fn a_saved_pin_list_does_not_gain_the_new_pin() {
    let p = load("theme = \"Dark\"\nribbon_pins = [\"zoom.fit\"]\n");
    assert_eq!(p.ribbon_pins, ["zoom.fit"]);
    let pins = flatcraft_engine::prefs::default_ribbon_pins();
    let at = |id: &str| pins.iter().position(|p| p == id);
    assert_eq!(at("view.material_colours"), at("view.kept").map(|i| i + 1));
    assert!(at("view.kept").is_some());
}

/// The 0.1.0 and 0.3.0 shapes get 5 mm as the distance from the edge on a
/// roll, and a broken value resets nothing else.
#[test]
fn old_preferences_get_5_mm_on_a_roll() {
    let v010 = "theme = \"Dark\"\npanel_objects = \"collapsed\"\npanel_settings = \"open\"\npanel_cut = \"open\"\nribbon_pins = [\"zoom.fit\"]\nrecent_projects = [\"/tmp/a.flatcraft\"]\n";
    let v030 = "theme = \"Light\"\npanel_objects = \"collapsed\"\npanel_settings = \"collapsed\"\npanel_cut = \"open\"\npanel_machines = \"collapsed\"\nribbon_pins = [\"panel.objects\"]\nmat_color_dark = \"#010203\"\nkeyboard_start = true\n\n[jobs_list]\ndays = 20\n\n[snap]\non = false\n";
    for old in [v010, v030] {
        let p = load(old);
        assert_eq!(p.roll_start_gap(), 5.0);
        assert_eq!(p.roll_start_gap_mm, 5.0);
        // The value alone changes, whatever is in the file.
        for (value, gap) in [
            ("\"x\"", 5.0),
            ("-3", 0.0),
            ("-3.5", 0.0),
            ("500", 100.0),
            ("0", 0.0),
            ("0.0", 0.0),
            ("12", 12.0),
            ("2.5", 2.5),
            ("nan", 5.0),
            ("inf", 5.0),
            ("true", 5.0),
            ("[1]", 5.0),
        ] {
            let with = load(&format!("roll_start_gap_mm = {value}\n{old}"));
            assert_eq!(with.roll_start_gap(), gap, "{value}");
            let rest = Preferences {
                roll_start_gap_mm: p.roll_start_gap_mm,
                ..with
            };
            assert_eq!(rest, p, "{value}");
        }
    }
    let p = load(v010);
    assert_eq!(p.recent_projects.len(), 1);
    assert_eq!(p.theme, Theme::Dark);
    let p = load(v030);
    assert_eq!(p.jobs_list, JobsListLimit::Days(20));
    assert!(p.keyboard_start && !p.snap.on);
    assert_eq!(p.mat_color_dark, [1, 2, 3]);
}

#[test]
fn the_distance_on_a_roll_round_trips() {
    let dir = tempfile::tempdir().unwrap();
    for gap in [0.0, 2.5, 100.0] {
        let p = Preferences {
            roll_start_gap_mm: gap,
            ..Preferences::default()
        };
        p.save(dir.path()).unwrap();
        assert_eq!(Preferences::load(dir.path()).roll_start_gap(), gap);
    }
}
