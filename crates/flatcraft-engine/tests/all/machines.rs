//! Machines: the saved things a person sends jobs to.

use crate::common;

use flatcraft_device::{PresetInfo, ProfileStore};
use flatcraft_engine::machines::{
    FILE_NAME, MachineId, MachineKind, Machines, NeedsAsk, SEED_PROFILE, SaveTo, kind, save_folder,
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
fn a_new_config_dir_has_file_output_with_no_folder_yet() {
    let dir = tempfile::tempdir().unwrap();
    let m = Machines::load(dir.path());
    assert_eq!(m.list.len(), 1);
    let first = &m.list[0];
    assert_eq!(first.name, "File Output");
    assert_eq!(first.profile_id, "file-output-gpgl-cameo2");
    // FlatCraft makes no folder on its own: the first send picks one.
    assert_eq!(first.saving(), SaveTo::Remember(None));
    assert_eq!(save_folder(first), Err(NeedsAsk::NoFolderYet));
    // Only machines.toml, and the lock file its writes take.
    let mut names: Vec<String> = std::fs::read_dir(dir.path())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    assert_eq!(
        names,
        ["machines.toml", flatcraft_engine::locks::MACHINES_LOCK],
        "no folder"
    );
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
    // A folder remembered meanwhile is kept by a later seed and load.
    let other = tempfile::tempdir().unwrap();
    Machines::seed_if_missing(other.path()).unwrap();
    let mut m = Machines::load(other.path());
    let id = m.list[0].id.clone();
    m.set_folder(other.path(), &id, std::path::Path::new("/docs/out"))
        .unwrap();
    Machines::seed_if_missing(other.path()).unwrap();
    assert_eq!(
        Machines::load(other.path()).list[0].saving(),
        SaveTo::Remember(Some("/docs/out".into()))
    );
}

#[test]
fn machines_round_trip() {
    let dir = tempfile::tempdir().unwrap();
    let mut m = Machines::seeded(Some(dir.path().join("out")));
    let id = m.add(&preset("cricut", "Cricut Design Space"), true);
    m.list[0].save_to = Some(SaveTo::Ask);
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
    let mut m = Machines::seeded(Some("/x".into()));
    let b = m.add(&preset("p", "Plotter"), true);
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
    let ids: Vec<_> = (0..3).map(|_| m.add(&p, true)).collect();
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
    // A new machine has no folder yet.
    assert_eq!(m.list[0].saving(), SaveTo::Remember(None));
    m.remove(&ids[1]);
    assert_eq!(m.list.len(), 2);
}

#[test]
fn a_missing_folder_needs_asking() {
    let dir = tempfile::tempdir().unwrap();
    let mut m = Machines::seeded(Some(dir.path().to_path_buf()));
    assert_eq!(save_folder(&m.list[0]), Ok(dir.path().to_path_buf()));
    let gone = dir.path().join("gone");
    m.list[0].save_to = Some(SaveTo::Remember(Some(gone.clone())));
    assert_eq!(save_folder(&m.list[0]), Err(NeedsAsk::Missing(gone)));
    assert!(flatcraft_engine::machines::needs_a_pick(&m.list[0]));
    // A file is not a folder: it cannot be saved into, but nobody is
    // asked either; the write fails with its reason (one predicate for
    // the Send line, machines.list and the runner).
    let file = dir.path().join("file");
    std::fs::write(&file, "x").unwrap();
    m.list[0].save_to = Some(SaveTo::Remember(Some(file.clone())));
    assert_eq!(
        save_folder(&m.list[0]),
        Err(NeedsAsk::NotAFolder(file.clone()))
    );
    assert!(!flatcraft_engine::machines::needs_a_pick(&m.list[0]));
    assert!(!flatcraft_engine::machines::folder_gone(&file));
    // No folder yet.
    m.list[0].save_to = Some(SaveTo::Remember(None));
    assert_eq!(save_folder(&m.list[0]), Err(NeedsAsk::NoFolderYet));
    assert!(flatcraft_engine::machines::needs_a_pick(&m.list[0]));
}

#[test]
fn set_folder_switches_an_ask_machine_to_remember() {
    let dir = tempfile::tempdir().unwrap();
    let mut m = Machines::seeded(None);
    m.list[0].save_to = Some(SaveTo::Ask);
    let id = m.list[0].id.clone();
    m.set_folder(dir.path(), &id, std::path::Path::new("/picked"))
        .unwrap();
    assert_eq!(m.list[0].saving(), SaveTo::Remember(Some("/picked".into())));
    assert_eq!(Machines::read(dir.path()).unwrap(), m);
}

#[test]
fn always_ask_needs_asking() {
    let mut m = Machines::seeded(Some("/x".into()));
    m.list[0].save_to = Some(SaveTo::Ask);
    assert_eq!(save_folder(&m.list[0]), Err(NeedsAsk::AlwaysAsk));
}

#[test]
fn update_keeps_a_change_made_by_another_window() {
    let dir = tempfile::tempdir().unwrap();
    let a = Machines::load(dir.path());
    let b = Machines::load(dir.path());
    let (a, written) = Machines::update(dir.path(), &a, |m| {
        m.add(&preset("p", "From window A"), true);
    });
    written.unwrap();
    let (b, written) = Machines::update(dir.path(), &b, |m| {
        m.add(&preset("q", "From window B"), true);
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
    let first = m.add(&p, true);
    let second = m.add(&p, true);
    assert_eq!(m.for_profile("p").unwrap().id, first);
    m.list[1].remembered.last_used = Some("2026-12-02T10:00:00Z".into());
    assert_eq!(m.for_profile("p").unwrap().id, second);
    assert!(m.for_profile("other").is_none());
}

#[test]
fn file_output_falls_back_to_the_first_file_machine_in_list_order() {
    let dir = tempfile::tempdir().unwrap();
    let store = ProfileStore::load(dir.path()).unwrap();
    let mut m = Machines::default();
    // An export machine first: it never takes the place of File Output.
    m.add(&preset("cricut-design-space-svg", "Cricut"), true);
    let first = m.add(&preset("file-output-hpgl-lines", "HPGL lines"), true);
    m.add(&preset("file-output-hpgl", "HPGL"), true);
    // The later one was used last: list order still decides.
    m.list[2].remembered.last_used = Some("2026-12-02T10:00:00Z".into());
    assert_eq!(m.file_output(&store).unwrap().id, first);
    // A machine on the seed preset wins over list order.
    let seed = m.add(&preset(SEED_PROFILE, "File Output"), true);
    assert_eq!(m.file_output(&store).unwrap().id, seed);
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

/// The window adds a machine while the runner remembers a folder: both
/// read-modify-write machines.toml, and neither change is lost.
#[test]
fn concurrent_machine_writes_keep_both_changes() {
    for round in 0..40 {
        let dir = tempfile::tempdir().unwrap();
        let seeded = Machines::seeded(None);
        seeded.save(dir.path()).unwrap();
        let first = seeded.list[0].id.clone();
        let folder = dir.path().join("out");
        let barrier = std::sync::Arc::new(std::sync::Barrier::new(2));
        let (d1, b1, s1) = (dir.path().to_path_buf(), barrier.clone(), seeded.clone());
        let add = std::thread::spawn(move || {
            b1.wait();
            let (_, w) = Machines::update(&d1, &s1, |m| {
                m.add(&preset("cricut", "Cricut"), true);
            });
            w.unwrap();
        });
        let (d2, f2) = (dir.path().to_path_buf(), folder.clone());
        let set = std::thread::spawn(move || {
            barrier.wait();
            let mut m = seeded;
            m.set_folder(&d2, &first, &f2).unwrap();
        });
        add.join().unwrap();
        set.join().unwrap();
        let stored = Machines::read(dir.path()).unwrap();
        assert!(
            stored.list.iter().any(|m| m.profile_id == "cricut"),
            "round {round}: the added machine was lost"
        );
        assert_eq!(
            stored.list[0].saving(),
            SaveTo::Remember(Some(folder)),
            "round {round}: the folder was lost"
        );
    }
}

/// Only a machine that saves files stores where it saves: a USB plotter
/// and the test machine have no save_to in machines.toml.
#[test]
fn only_file_machines_store_where_they_save() {
    let dir = tempfile::tempdir().unwrap();
    let mut m = Machines::seeded(None);
    let bench = m.add(&preset("test-machine", "Bench"), false);
    let cricut = m.add(&preset("cricut", "Cricut"), true);
    m.save(dir.path()).unwrap();
    let text =
        std::fs::read_to_string(dir.path().join(flatcraft_engine::machines::FILE_NAME)).unwrap();
    assert_eq!(text.matches("mode =").count(), 2, "{text}");
    let read = Machines::read(dir.path()).unwrap();
    assert_eq!(read.get(&bench).unwrap().save_to, None);
    assert_eq!(
        read.get(&cricut).unwrap().save_to,
        Some(SaveTo::Remember(None))
    );
}

#[test]
fn blade_defaults_to_the_first_blade_of_the_machine_file() {
    use flatcraft_materials::model::MachineFile;
    let dir = tempfile::tempdir().unwrap();
    let mut machine = Machines::load(dir.path()).list[0].clone();
    let file = MachineFile {
        id: "silhouette-cameo-2".into(),
        name: "Silhouette Cameo 2".into(),
        brand: "Silhouette".into(),
        profiles: vec![],
        blades: vec!["silhouette-ratchet".into(), "silhouette-premium".into()],
        mapping: "m1".into(),
        starts_like: None,
        starts_from: None,
        force: None,
        speed: None,
    };
    assert_eq!(machine.blade_of(&file), "silhouette-ratchet");
    machine.blade = Some("silhouette-premium".into());
    assert_eq!(machine.blade_of(&file), "silhouette-premium");
}

#[test]
fn blade_cut_m_sums_sends_since_the_new_blade_mark() {
    use flatcraft_engine::cutlog;
    use flatcraft_materials::record::BladeAge;
    let dir = tempfile::tempdir().unwrap();
    let mut machine = Machines::load(dir.path()).list[0].clone();
    let strategy = serde_json::to_value(flatcraft_core::document::CutStrategy::default()).unwrap();
    let line = |id: &str, date: &str, machine_id: &str, target: &str| {
        serde_json::json!({
            "kind": "cut", "id": id, "date": date, "document": "d",
            "plotter_id": "p", "plotter": "P", "material_id": "adhesive-vinyl-permanent", "material": "V",
            "mat_id": "m", "mat": "M", "speed": 5, "force": 5, "passes": 1,
            "strategy": strategy, "machine_id": machine_id,
            "size": { "bytes": 1, "toolpaths": 1, "cut_mm": 4000.0, "travel_mm": 1.0 },
            "target": { "kind": target },
        })
    };
    let me = machine.id.0.clone();
    let lines = [
        line("a", "2026-12-01T10:00:00Z", &me, "usb"),
        line("b", "2026-12-03T10:00:00Z", &me, "usb"),
        line("c", "2026-12-04T10:00:00Z", &me, "usb"),
        line("t", "2026-12-04T11:00:00Z", &me, "test"),
        line("o", "2026-12-04T12:00:00Z", "m-other", "usb"),
    ];
    let text: String = lines.iter().map(|l| format!("{l}\n")).collect();
    std::fs::write(dir.path().join(cutlog::FILE), text).unwrap();
    let log = cutlog::read(dir.path());
    assert_eq!(log.diagnostics, Vec::<String>::new());
    assert_eq!(
        flatcraft_engine::machines::blade_cut_m(&log, &machine, None),
        None
    );
    machine.new_blade_at = Some("2026-12-02T00:00:00Z".into());
    let m = flatcraft_engine::machines::blade_cut_m(&log, &machine, None);
    assert_eq!(m, Some(8.0));
    assert_eq!(BladeAge::from_metres(m), BladeAge::Under10);
    // A mark with an offset is the same moment: compared as a time, not
    // as text (one hour east of UTC is 23:00 UTC the day before).
    machine.new_blade_at = Some("2026-12-03T10:30:00+01:00".into());
    let m = flatcraft_engine::machines::blade_cut_m(&log, &machine, None);
    assert_eq!(m, Some(8.0));
    // A mark a hand edit broke says nothing: the blade's age is not known,
    // never "new" (as text it would sort after every date).
    machine.new_blade_at = Some("new blade, yay".into());
    let m = flatcraft_engine::machines::blade_cut_m(&log, &machine, None);
    assert_eq!(m, None);
    assert_eq!(BladeAge::from_metres(m), BladeAge::Unknown);
}

#[test]
fn machines_list_names_the_tools() {
    let d = common::dirs();
    let mut s = common::session(&d);
    let m = s
        .machines
        .for_profile("file-output-gpgl-cameo2")
        .unwrap()
        .id
        .clone();
    let row = |s: &mut flatcraft_engine::Session| {
        let r = common::run(s, "machines.list", serde_json::json!({}));
        r["machines"][0].clone()
    };
    assert_eq!(row(&mut s)["tools"], serde_json::json!([]), "no list");
    use flatcraft_engine::machine_tools::NewTool;
    let pen = NewTool::Pen {
        name: "Gel".into(),
        speed: 3,
        force: 7,
    };
    let gel = s.add_tool(&m, pen, Some(45.0)).unwrap();
    let new = NewTool::Blade {
        numbered_cap: false,
        angle_deg: 60.0,
        offset_mm: 0.25,
        name: "60° blade".into(),
    };
    let sixty = s.add_tool(&m, new, None).unwrap();
    s.put_tool_in(&m, &gel).unwrap();
    let tool = |id: &str,
                kind: &str,
                name: &str,
                values: [serde_json::Value; 4],
                is_in: bool,
                takes: bool,
                cap: bool| {
        let [angle_deg, offset_mm, speed, force] = values;
        serde_json::json!({
            "id": id, "kind": kind, "name": name, "angle_deg": angle_deg,
            "offset_mm": offset_mm, "speed": speed, "force": force,
            "in_machine": is_in, "for_unpicked_step": takes,
            "numbered_cap": (kind == "blade").then_some(cap),
        })
    };
    use serde_json::{Value, json};
    let none = Value::Null;
    assert_eq!(
        row(&mut s)["tools"],
        json!([
            tool(
                "silhouette-ratchet",
                "blade",
                "45° blade",
                [json!(45.0), none.clone(), none.clone(), none.clone()],
                false,
                true,
                true,
            ),
            tool(
                &gel,
                "pen",
                "Gel",
                [none.clone(), none.clone(), json!(3), json!(7)],
                true,
                false,
                false,
            ),
            tool(
                &sixty,
                "blade",
                "60° blade",
                [json!(60.0), json!(0.25), none.clone(), none.clone()],
                false,
                false,
                false,
            ),
        ])
    );
}
