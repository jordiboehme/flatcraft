//! Machines: the saved things a person sends jobs to.

use std::path::Path;

use flatcraft_device::{PresetInfo, ProfileStore};
use flatcraft_engine::machines::{
    FILE_NAME, MachineId, MachineKind, Machines, NeedsAsk, SaveTo, kind, save_folder,
};
use flatcraft_engine::prefs::Preferences;

fn preset(id: &str, name: &str) -> PresetInfo {
    PresetInfo {
        id: id.into(),
        name: name.into(),
        system: true,
        inherits: None,
        simulator: false,
        developer: false,
        import_hint: None,
    }
}

#[test]
fn a_new_config_dir_has_file_output_saving_to_its_output_folder() {
    let dir = tempfile::tempdir().unwrap();
    let m = Machines::load(dir.path());
    assert_eq!(m.list.len(), 1);
    let first = &m.list[0];
    assert_eq!(first.name, "File Output");
    assert_eq!(first.profile_id, "file-output-gpgl-cameo2");
    // Library code never looks up the real Documents folder.
    assert_eq!(first.save_to, SaveTo::Folder(dir.path().join("output")));
    assert!(
        first.id.0.starts_with("m-") && first.id.0.len() == 18,
        "{:?}",
        first.id
    );
}

#[test]
fn the_seed_is_written_once_and_its_id_is_stable() {
    let dir = tempfile::tempdir().unwrap();
    let first = Machines::load(dir.path());
    assert!(dir.path().join(FILE_NAME).exists());
    let second = Machines::load(dir.path());
    assert_eq!(first.list[0].id, second.list[0].id);
    assert_eq!(first, second);
    // A seed made with another folder (main's) is kept by later loads.
    let other = tempfile::tempdir().unwrap();
    Machines::seed_if_missing(other.path(), Path::new("/docs/out")).unwrap();
    assert_eq!(
        Machines::load(other.path()).list[0].save_to,
        SaveTo::Folder("/docs/out".into())
    );
}

#[test]
fn machines_round_trip() {
    let dir = tempfile::tempdir().unwrap();
    let mut m = Machines::seeded(dir.path().join("out"));
    let id = m.add(&preset("cricut", "Cricut Design Space"), Path::new("/x"));
    m.list[0].save_to = SaveTo::Ask;
    let r = &mut m.list[1].remembered;
    r.last_used = Some("2026-12-02T10:00:00Z".into());
    r.mat_id = Some("12x12".into());
    r.material_id = Some("copy-paper".into());
    r.tool = Some(flatcraft_core::document::Tool::Pen);
    r.blade = Some("3".into());
    m.save(dir.path()).unwrap();
    let back = Machines::load(dir.path());
    assert_eq!(back, m);
    assert!(back.get(&id).is_some());
}

#[test]
fn rename_refuses_empty_and_duplicate_names() {
    let mut m = Machines::seeded("/x".into());
    let b = m.add(&preset("p", "Plotter"), Path::new("/x"));
    assert!(m.rename(&b, "  ").is_err());
    assert_eq!(
        m.rename(&b, "file output").unwrap_err(),
        "Another machine is already called file output."
    );
    // Its own name, in another case, is fine.
    m.rename(&b, "PLOTTER").unwrap();
    m.rename(&b, "Desk plotter").unwrap();
    assert_eq!(m.get(&b).unwrap().name, "Desk plotter");
    assert!(m.rename(&MachineId("m-gone".into()), "Any").is_err());
}

#[test]
fn add_makes_unique_names() {
    let mut m = Machines::default();
    let p = preset("p", "Cricut Design Space");
    let ids: Vec<_> = (0..3).map(|_| m.add(&p, Path::new("/x"))).collect();
    let names: Vec<_> = m.list.iter().map(|x| x.name.as_str()).collect();
    assert_eq!(
        names,
        [
            "Cricut Design Space",
            "Cricut Design Space 2",
            "Cricut Design Space 3"
        ]
    );
    assert!(ids[0] != ids[1] && ids[1] != ids[2]);
    assert_eq!(m.list[0].save_to, SaveTo::Folder("/x".into()));
    m.remove(&ids[1]);
    assert_eq!(m.list.len(), 2);
}

#[test]
fn a_missing_folder_needs_asking() {
    let dir = tempfile::tempdir().unwrap();
    let mut m = Machines::seeded(dir.path().to_path_buf());
    assert_eq!(save_folder(&m.list[0]), Ok(dir.path().to_path_buf()));
    let gone = dir.path().join("gone");
    m.list[0].save_to = SaveTo::Folder(gone.clone());
    assert_eq!(save_folder(&m.list[0]), Err(NeedsAsk::Missing(gone)));
    // A file is not a folder.
    let file = dir.path().join("file");
    std::fs::write(&file, "x").unwrap();
    m.list[0].save_to = SaveTo::Folder(file.clone());
    assert_eq!(save_folder(&m.list[0]), Err(NeedsAsk::Missing(file)));
}

#[test]
fn always_ask_needs_asking() {
    let mut m = Machines::seeded("/x".into());
    m.list[0].save_to = SaveTo::Ask;
    assert_eq!(save_folder(&m.list[0]), Err(NeedsAsk::AlwaysAsk));
}

#[test]
fn update_keeps_a_change_made_by_another_window() {
    let dir = tempfile::tempdir().unwrap();
    let a = Machines::load(dir.path());
    let b = Machines::load(dir.path());
    let (a, written) = Machines::update(dir.path(), &a, |m| {
        m.add(&preset("p", "From window A"), Path::new("/x"));
    });
    written.unwrap();
    let (b, written) = Machines::update(dir.path(), &b, |m| {
        m.add(&preset("q", "From window B"), Path::new("/x"));
    });
    written.unwrap();
    let names = |m: &Machines| m.list.iter().map(|x| x.name.clone()).collect::<Vec<_>>();
    assert_eq!(names(&b), ["File Output", "From window A", "From window B"]);
    assert_eq!(names(&Machines::load(dir.path())), names(&b));
    assert_eq!(a.list.len(), 2);
}

#[test]
fn the_developer_preference_defaults_off() {
    let dir = tempfile::tempdir().unwrap();
    assert!(!Preferences::default().developer);
    assert!(!Preferences::load(dir.path()).developer);
    std::fs::write(dir.path().join("preferences.toml"), "developer = true\n").unwrap();
    assert!(Preferences::load(dir.path()).developer);
}

#[test]
fn for_profile_prefers_the_machine_used_last() {
    let mut m = Machines::default();
    let p = preset("p", "Plotter");
    let first = m.add(&p, Path::new("/x"));
    let second = m.add(&p, Path::new("/x"));
    assert_eq!(m.for_profile("p").unwrap().id, first);
    m.list[1].remembered.last_used = Some("2026-12-02T10:00:00Z".into());
    assert_eq!(m.for_profile("p").unwrap().id, second);
    assert!(m.for_profile("other").is_none());
}

#[test]
fn kinds_follow_the_profile() {
    let dir = tempfile::tempdir().unwrap();
    let store = ProfileStore::load(dir.path()).unwrap();
    let k = |id: &str| kind(&store.plotter(id).unwrap());
    assert_eq!(k("file-output-gpgl-cameo2"), MachineKind::File);
    assert!(!MachineKind::File.moves_a_knife());
    assert!(!MachineKind::Export.moves_a_knife());
    assert!(MachineKind::Usb.moves_a_knife());
    assert!(MachineKind::Test.moves_a_knife());
}
