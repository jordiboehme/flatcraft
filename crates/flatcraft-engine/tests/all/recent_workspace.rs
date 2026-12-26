//! The last workspace of a recent project: old files keep loading.

use flatcraft_engine::prefs::{FILE_NAME, Preferences};

fn load(text: &str) -> Preferences {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join(FILE_NAME), text).unwrap();
    Preferences::load(dir.path())
}

#[test]
fn a_0_1_0_and_a_0_3_0_recent_detail_load_unchanged() {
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
    assert_eq!(p.recent_details.len(), 1);
    assert_eq!(p.recent_details[0].workspace, "Prepare");

    let v030 = r#"
theme = "Dark"
panel_objects = "open"
panel_settings = "open"
panel_cut = "open"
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
    assert_eq!(p.recent_details.len(), 2);
    assert_eq!(p.recent_details[0].workspace, "Prepare");
    assert_eq!(p.recent_details[1].workspace, "Cut");
}

#[test]
fn the_new_keys_are_not_old_values() {
    use flatcraft_engine::prefs::{RECENT_LAYOUT, RECENT_PREPARE};
    for k in [RECENT_LAYOUT, RECENT_PREPARE] {
        assert!(!["Prepare", "Cut", ""].contains(&k));
    }
    assert_ne!(RECENT_LAYOUT, RECENT_PREPARE);
}
