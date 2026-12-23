//! The last good cut of a material on the machine a job goes to
//! (`Session::last_good_cut`): what stays one of this machine when its preset
//! or the list of machines changes, and what the troubleshooter offers.

use std::path::Path;

use flatcraft_device::{PresetInfo, ProfileStore};
use flatcraft_engine::cutlog;
use flatcraft_engine::machines::{MachineId, Machines};
use flatcraft_engine::prefs::Preferences;
use flatcraft_engine::session::{Origin, Session};
use serde_json::{Value, json};

const CAMEO: &str = "silhouette-cameo-2";
const JINKA: &str = "jinka-xl-pro-1351";
const OWN: &str = "user-kitchen";
const CARD: &str = "cardstock-light";

/// A session with an own preset [`OWN`] of the Cameo 2 (`more` in its file)
/// and no machine yet; its design is in cardstock.
fn session(dir: &Path, more: &str) -> Session {
    let store = dir.join("profiles");
    std::fs::create_dir_all(store.join("plotters")).unwrap();
    let own = format!("id = \"{OWN}\"\nname = \"Kitchen\"\ninherits = \"{CAMEO}\"\n{more}");
    std::fs::write(store.join("plotters").join(format!("{OWN}.toml")), own).unwrap();
    Machines::default().save(dir).unwrap();
    let profiles = ProfileStore::load(&store).unwrap();
    let mut s = Session::new(profiles, Preferences::default(), false, dir.to_path_buf());
    s.machines = Machines::default();
    run(
        &mut s,
        "object.add_basic_shape",
        json!({ "kind": "rectangle", "settings": { "width_mm": 20, "height_mm": 20 }, "center_mm": [50, 50] }),
    );
    run(&mut s, "job.set_material", json!({ "id": CARD }));
    s
}

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, params, Origin::User)
        .unwrap_or_else(|e| panic!("{id}: {e}"))
}

fn machine(s: &mut Session, preset: &str, name: &str) -> MachineId {
    let info = PresetInfo {
        id: preset.into(),
        name: name.into(),
        system: true,
        inherits: None,
        simulator: false,
        developer: false,
        import_hint: None,
    };
    s.machines.add(&info, false)
}

/// The active design goes to `machine` on its preset.
fn goes_to(s: &mut Session, preset: &str, machine: &MachineId) {
    run(s, "job.set_plotter", json!({ "id": preset }));
    s.pick_machine(s.doc().id(), Some(machine.clone()));
}

/// A cut of cardstock on `machine` with `preset` that worked at `force` with
/// two passes, as FlatCraft writes it.
fn worked(dir: &Path, id: &str, (preset, machine): (&str, Option<&MachineId>), force: u8) {
    let hpgl = preset == JINKA;
    let mut cut = json!({
        "kind": "cut", "id": id, "date": "2026-12-03T10:00:00Z", "document": "Fox",
        "plotter_id": preset, "plotter": "Plotter", "material_id": CARD, "material": "Card",
        "mat_id": "m", "mat": "Mat", "speed": 3, "force": force, "passes": 2,
        "strategy": "quality",
        "size": { "bytes": 1, "toolpaths": 1, "cut_mm": 1.0, "travel_mm": 1.0 },
        "target": { "kind": "usb" }, "end": { "state": "done" },
    });
    if let Some(m) = machine {
        cut["machine_id"] = json!(m.0);
    }
    if hpgl {
        cut["language"] = json!("hpgl");
    }
    let result = json!({
        "kind": "result",
        "record": {
            "schema": 1, "app": "0.3.0", "type": CARD, "machine": if hpgl { "" } else { CAMEO },
            "blade": "silhouette-ratchet", "cut_intent": "through", "date": "2026-12",
            "origin": "send",
            "cut": [{ "speed": 3, "force": force, "passes": 2, "result": "worked" }],
        },
        "local": {
            "id": format!("r-{id}"), "machine_id": "", "material": CARD,
            "at": "2026-12-03T10:00:00Z", "entry": id, "step": 0,
        },
    });
    use std::io::Write as _;
    let path = cutlog::path(dir);
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .unwrap();
    writeln!(f, "{cut}\n{result}").unwrap();
    let log = cutlog::read(dir);
    assert!(log.diagnostics.is_empty(), "{:?}", log.diagnostics);
}

/// The id of the last good cut where the active design goes, which is what
/// the troubleshooter of an agent names, too.
fn good(s: &mut Session) -> Option<String> {
    let id = s.doc().id();
    let found = s.last_good_cut(id).map(|e| e.id);
    let list = run(s, "job.troubleshoot", json!({ "symptom": "not_through" }));
    assert_eq!(list["last_good"]["entry"].as_str(), found.as_deref());
    found
}

/// "Save for ..." gives the machine a preset of its own: its good cuts stay
/// its own, and so they do when that preset is gone again.
#[test]
fn an_own_preset_keeps_the_good_cuts_of_the_machine() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(dir.path(), "");
    let kitchen = machine(&mut s, CAMEO, "Kitchen");
    goes_to(&mut s, CAMEO, &kitchen);
    worked(dir.path(), "before", (CAMEO, Some(&kitchen)), 14);
    assert_eq!(good(&mut s).as_deref(), Some("before"));
    s.machines.list[0].profile_id = OWN.into();
    assert_eq!(s.destination(s.doc().id()).unwrap().plotter.id, OWN);
    assert_eq!(good(&mut s).as_deref(), Some("before"));

    worked(dir.path(), "with-own", (OWN, Some(&kitchen)), 15);
    s.machines.list[0].profile_id = CAMEO.into();
    std::fs::remove_file(dir.path().join(format!("profiles/plotters/{OWN}.toml"))).unwrap();
    s.profiles.reload().unwrap();
    assert_eq!(good(&mut s).as_deref(), Some("with-own"));
}

/// A machine that was removed and added again has a new id: its cuts count
/// by the model. A cut of a machine that is still in the list does not.
#[test]
fn a_machine_added_again_finds_its_good_cuts() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(dir.path(), "");
    let first = machine(&mut s, CAMEO, "Kitchen");
    worked(dir.path(), "first", (CAMEO, Some(&first)), 14);
    let other = machine(&mut s, CAMEO, "Garage");
    goes_to(&mut s, CAMEO, &other);
    assert_eq!(good(&mut s), None, "the Kitchen's, which is in the list");
    s.machines.remove(&first);
    assert_eq!(good(&mut s).as_deref(), Some("first"));

    let jinka = machine(&mut s, JINKA, "Shed");
    goes_to(&mut s, JINKA, &jinka);
    assert_eq!(good(&mut s), None, "another model");
}

/// What the machine's preset does not take now is not offered.
#[test]
fn a_good_cut_the_preset_does_not_take_is_not_offered() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(dir.path(), "force_range = [1, 20]\n");
    let kitchen = machine(&mut s, CAMEO, "Kitchen");
    goes_to(&mut s, CAMEO, &kitchen);
    worked(dir.path(), "gentle", (CAMEO, Some(&kitchen)), 14);
    worked(dir.path(), "firm", (CAMEO, Some(&kitchen)), 30);
    assert_eq!(good(&mut s).as_deref(), Some("firm"));
    s.machines.list[0].profile_id = OWN.into();
    assert_eq!(good(&mut s).as_deref(), Some("gentle"));
}

/// The troubleshooter never sets the force of another machine.
#[test]
fn the_troubleshooter_takes_no_cut_of_another_machine() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(dir.path(), "");
    let kitchen = machine(&mut s, CAMEO, "Kitchen");
    let garage = machine(&mut s, CAMEO, "Garage");
    worked(dir.path(), "kitchen", (CAMEO, Some(&kitchen)), 14);
    worked(dir.path(), "garage", (CAMEO, Some(&garage)), 30);
    for (m, force) in [(&kitchen, 14), (&garage, 30)] {
        goes_to(&mut s, CAMEO, m);
        let list = run(
            &mut s,
            "job.troubleshoot",
            json!({ "symptom": "not_through" }),
        );
        let item = &list["items"][0];
        assert_eq!(item["check"], "last_good");
        assert_eq!(item["fixes"][0]["args"]["force"], force);
        assert!(list["last_good"].get("language").is_none());
    }
}

/// An HPGL cutter gets no force and no speed: the troubleshooter names and
/// puts back the passes only.
#[test]
fn the_troubleshooter_names_no_force_on_an_hpgl_cutter() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(dir.path(), "");
    let shed = machine(&mut s, JINKA, "Shed");
    goes_to(&mut s, JINKA, &shed);
    worked(dir.path(), "shed", (JINKA, Some(&shed)), 14);
    let list = run(
        &mut s,
        "job.troubleshoot",
        json!({ "symptom": "not_through" }),
    );
    let item = &list["items"][0];
    assert_eq!(item["check"], "last_good", "{list}");
    assert_eq!(
        item["message"],
        "Last good cut with this material: 2 passes."
    );
    let fix = &item["fixes"][0];
    let step = s.doc().document.active_step().0;
    assert_eq!(fix["args"], json!({ "passes": 2, "step": step }));
    let what = fix["description"].as_str().unwrap();
    assert!(
        what.starts_with("Sets this job to 2 passes, as in"),
        "{what}"
    );
    assert_eq!(list["last_good"]["language"], "hpgl");
}

/// The Kitchen's later cut never takes the place of the Garage's own one, not
/// even once the Kitchen is removed.
#[test]
fn a_removed_machine_never_beats_the_own_cut() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(dir.path(), "");
    let garage = machine(&mut s, CAMEO, "Garage");
    let kitchen = machine(&mut s, CAMEO, "Kitchen");
    worked(dir.path(), "garage", (CAMEO, Some(&garage)), 30);
    worked(dir.path(), "kitchen", (CAMEO, Some(&kitchen)), 14);
    goes_to(&mut s, CAMEO, &garage);
    assert_eq!(good(&mut s).as_deref(), Some("garage"));
    s.machines.remove(&kitchen);
    assert_eq!(good(&mut s).as_deref(), Some("garage"));
    // Added again it has no cut of its own yet: the one of before counts.
    let again = machine(&mut s, CAMEO, "Kitchen");
    goes_to(&mut s, CAMEO, &again);
    assert_eq!(good(&mut s).as_deref(), Some("kitchen"));
}

/// An entry that names no machine counts while there is one machine of its
/// model, also when that one has a preset of its own, and for none of two.
#[test]
fn an_entry_without_a_machine_counts_only_for_the_one_there() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(dir.path(), "");
    let kitchen = machine(&mut s, CAMEO, "Kitchen");
    machine(&mut s, JINKA, "Shed");
    s.machines.list[0].profile_id = OWN.into();
    worked(dir.path(), "unnamed", (CAMEO, None), 14);
    goes_to(&mut s, CAMEO, &kitchen);
    assert_eq!(good(&mut s).as_deref(), Some("unnamed"));
    let garage = machine(&mut s, CAMEO, "Garage");
    assert_eq!(good(&mut s), None);
    goes_to(&mut s, CAMEO, &garage);
    assert_eq!(good(&mut s), None);
}

/// A pen step gets no blade's values, whichever step is the first: "Use these
/// settings" changes the active one.
#[test]
fn a_pen_step_is_offered_no_good_cut() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(dir.path(), "");
    let kitchen = machine(&mut s, CAMEO, "Kitchen");
    goes_to(&mut s, CAMEO, &kitchen);
    worked(dir.path(), "good", (CAMEO, Some(&kitchen)), 30);
    let blade = s.doc().document.active_step().0;
    run(&mut s, "steps.add", json!({}));
    let pen = s.doc().document.job.steps[1].id.0;
    run(
        &mut s,
        "job.set_material",
        json!({ "id": CARD, "step": pen }),
    );
    run(&mut s, "steps.set", json!({ "id": pen, "tool": "pen" }));
    run(&mut s, "steps.show", json!({ "id": pen, "active": true }));
    assert_eq!(good(&mut s), None);
    let list = run(
        &mut s,
        "job.troubleshoot",
        json!({ "symptom": "not_through" }),
    );
    assert_ne!(list["items"][0]["check"], "last_good");
    run(&mut s, "steps.show", json!({ "id": blade, "active": true }));
    assert_eq!(good(&mut s).as_deref(), Some("good"));
}
