//! A speed, a force and a number of passes hold for the machine, the blade
//! and the material they were in use with: Undo and Redo bring them back
//! only there, for the window and for an agent.

use crate::common;

use common::*;
use flatcraft_device::PresetInfo;
use flatcraft_engine::Origin;
use flatcraft_engine::Session;
use flatcraft_engine::machine_tools::NewTool;
use flatcraft_engine::machines::MachineId;
use serde_json::{Value, json};

const CAMEO: &str = "silhouette-cameo-2";
const JINKA: &str = "jinka-xl-pro-1351";
const BLADES: [&str; 2] = ["silhouette-ratchet", "silhouette-premium"];

fn add(s: &mut Session, preset: &str, name: &str) -> MachineId {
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

/// Kitchen and Garage, two Cameo 2 with different blades, and a design for
/// Kitchen, which the person picked.
fn two(d: &Dirs) -> (Session, u64, [MachineId; 2]) {
    let mut s = session(d);
    let ids = ["Kitchen", "Garage"].map(|n| add(&mut s, CAMEO, n));
    for (id, blade) in ids.iter().zip(BLADES) {
        let m = s.machines.list.iter_mut().find(|m| &m.id == id);
        blade_in(m.unwrap(), blade);
    }
    run(&mut s, "job.set_plotter", json!({ "id": CAMEO }));
    run(&mut s, "job.set_media", json!({ "id": "no-mat" }));
    run(
        &mut s,
        "job.set_material",
        json!({ "id": "cardstock-light" }),
    );
    let doc = s.doc().id();
    s.pick_machine(doc, Some(ids[0].clone()));
    (s, doc, ids)
}

fn agent(s: &mut Session, id: &str) -> Value {
    s.execute(id, json!({}), Origin::Agent).unwrap()
}

fn set(s: &mut Session, v: Value) {
    run(s, "job.set_overrides", v);
}

/// Speed, force and passes of the first step.
fn values(s: &Session) -> (Option<u8>, Option<u8>, Option<u32>) {
    let step = &s.doc().document.job.steps[0];
    (step.speed, step.force, step.passes)
}

/// The preset stays the same, and still a force for the blade in Kitchen
/// never comes back on Garage.
#[test]
fn a_force_never_comes_back_on_another_machine() {
    let d = dirs();
    let (mut s, doc, ids) = two(&d);
    set(&mut s, json!({ "force": 19 }));
    set(&mut s, json!({ "force": 5 }));
    s.pick_machine(doc, Some(ids[1].clone()));
    let reply = agent(&mut s, "edit.undo");
    assert_eq!(values(&s).1, None, "19 was for the blade in Kitchen");
    assert_eq!(reply["cleared_overrides"], json!(["force"]));
    // It was in use there with 5.
    let reply = agent(&mut s, "edit.redo");
    assert_eq!(values(&s).1, Some(5));
    assert_eq!(reply["cleared_overrides"], Value::Null);
}

/// A Redo is no other way in.
#[test]
fn a_redo_brings_no_force_to_another_machine() {
    let d = dirs();
    let (mut s, doc, ids) = two(&d);
    set(&mut s, json!({ "force": 5 }));
    set(&mut s, json!({ "force": 19 }));
    agent(&mut s, "edit.undo");
    s.pick_machine(doc, Some(ids[1].clone()));
    let reply = agent(&mut s, "edit.redo");
    assert_eq!(values(&s).1, None);
    assert_eq!(reply["cleared_overrides"], json!(["force"]));
}

/// The same machine with another blade is another place, and with the old
/// blade in it again the old value holds again.
#[test]
fn a_force_comes_back_with_its_blade() {
    for (again, back) in [(false, None), (true, Some(19))] {
        let d = dirs();
        let (mut s, _, ids) = two(&d);
        set(&mut s, json!({ "force": 19 }));
        set(&mut s, json!({ "force": 5 }));
        let put = |s: &mut Session, blade: &str| {
            let m = s.machines.list.iter_mut().find(|m| m.id == ids[0]);
            blade_in(m.unwrap(), blade);
        };
        put(&mut s, BLADES[1]);
        if again {
            put(&mut s, BLADES[0]);
        }
        agent(&mut s, "edit.undo");
        assert_eq!(values(&s).1, back, "{again}");
    }
}

/// A step with a blade of its own: what is in the machine does not matter,
/// and once its blade is gone the value was for another one.
#[test]
fn undo_brings_a_force_back_only_with_its_blade() {
    for (gone, back) in [(false, Some(19)), (true, None)] {
        let d = dirs();
        let (mut s, _, ids) = two(&d);
        s.machines.save(d.config.path()).unwrap();
        let mut add = |angle_deg: f64| {
            let new = NewTool::Blade {
                numbered_cap: false,
                angle_deg,
                offset_mm: 0.4,
                name: angle_deg.to_string(),
            };
            s.add_tool(&ids[0], new, None).unwrap()
        };
        let [mine, other] = [60.0, 45.0].map(&mut add);
        s.doc_mut().document.job.steps[0].tool_id = Some(mine.clone());
        set(&mut s, json!({ "force": 19 }));
        set(&mut s, json!({ "force": 5 }));
        s.put_tool_in(&ids[0], &other).unwrap();
        if gone {
            s.remove_tool(&ids[0], &mine).unwrap();
        }
        let reply = agent(&mut s, "edit.undo");
        assert_eq!(values(&s).1, back, "{gone}");
        assert_eq!(reply["cleared_overrides"] == json!(["force"]), gone);
        let whose = s.doc().document.job.steps[0].values_for.clone();
        assert_eq!(whose, back.map(|_| mine));
    }
}

/// What was in use on this machine too comes back, each value on its own.
#[test]
fn each_value_is_looked_at_on_its_own() {
    let d = dirs();
    let (mut s, doc, ids) = two(&d);
    set(&mut s, json!({ "speed": 2, "force": 19 }));
    // Garage cuts with the speed 2 and the force 19 too, then with 3.
    s.pick_machine(doc, Some(ids[1].clone()));
    set(&mut s, json!({ "speed": 3 }));
    s.pick_machine(doc, Some(ids[0].clone()));
    set(&mut s, json!({ "force": 7, "passes": 2 }));
    set(&mut s, json!({ "speed": 4, "force": 8, "passes": 3 }));
    s.pick_machine(doc, Some(ids[1].clone()));
    let reply = agent(&mut s, "edit.undo");
    assert_eq!(values(&s), (Some(3), None, None));
    assert_eq!(reply["cleared_overrides"], json!(["force", "passes"]));
    agent(&mut s, "edit.undo");
    assert_eq!(values(&s), (Some(3), Some(19), None));
}

/// What an Undo leaves out is not lost: a Redo and an Undo later it is back
/// where it was in use.
#[test]
fn going_back_and_forth_loses_nothing() {
    let d = dirs();
    let (mut s, doc, ids) = two(&d);
    set(&mut s, json!({ "force": 19 }));
    let before = s.doc().document.job.clone();
    set(&mut s, json!({ "force": 5 }));
    s.pick_machine(doc, Some(ids[1].clone()));
    agent(&mut s, "edit.undo");
    assert_eq!(values(&s).1, None);
    agent(&mut s, "edit.redo");
    s.pick_machine(doc, Some(ids[0].clone()));
    agent(&mut s, "edit.undo");
    assert_eq!(s.doc().document.job, before);
}

/// A copy was made for the machine and is gone again: neither Undo nor Redo
/// brings the design back to a preset that does not exist any more. One that
/// was never on this computer comes back as it was.
#[test]
fn undo_never_brings_a_deleted_preset() {
    let d = dirs();
    let (mut s, _, _) = two(&d);
    let mut p = s.profiles.plotter(CAMEO).unwrap();
    p.id = "own".into();
    s.profiles.save_user_plotter(&p, CAMEO).unwrap();
    run(&mut s, "job.set_plotter", json!({ "id": "own" }));
    run(&mut s, "job.set_media", json!({ "id": "mat-12x12" }));
    run(&mut s, "job.set_plotter", json!({ "id": CAMEO }));
    s.profiles.delete_user_plotter("own").unwrap();
    for cmd in [
        "edit.undo",
        "edit.undo",
        "edit.redo",
        "edit.undo",
        "edit.undo",
    ] {
        agent(&mut s, cmd);
        assert_eq!(s.doc().document.job.plotter_id, CAMEO, "{cmd}");
        assert!(s.plan_plotter().is_ok());
    }
    let mut s = session(&d);
    s.doc_mut().document.job.plotter_id = "elsewhere".into();
    run(&mut s, "job.set_plotter", json!({ "id": CAMEO }));
    agent(&mut s, "edit.undo");
    assert_eq!(s.doc().document.job.plotter_id, "elsewhere");
}

/// To the Format HPGL and back: a preset without a blade is no other blade.
#[test]
fn a_file_without_a_blade_is_no_other_blade() {
    let d = dirs();
    let mut s = session(&d);
    let file = s.machines.file_output(&s.profiles).unwrap().id.clone();
    let format = |s: &mut Session, id: &str| {
        s.machines.put_profile(&file, id);
        run(s, "job.set_plotter", json!({ "id": id }));
    };
    format(&mut s, "file-output-gpgl-cameo2");
    set(&mut s, json!({ "force": 19 }));
    set(&mut s, json!({ "force": 5 }));
    format(&mut s, "file-output-hpgl");
    agent(&mut s, "edit.undo");
    agent(&mut s, "edit.undo");
    assert_eq!(values(&s).1, Some(19));
}

/// A force that was in use on Kitchen, and then on a preset without a
/// machine, is still not one for Garage.
#[test]
fn a_way_without_a_machine_is_no_way_to_another_one() {
    let d = dirs();
    let (mut s, doc, ids) = two(&d);
    set(&mut s, json!({ "force": 19 }));
    run(&mut s, "job.set_plotter", json!({ "id": JINKA }));
    set(&mut s, json!({ "force": 5 }));
    s.pick_machine(doc, Some(ids[1].clone()));
    agent(&mut s, "edit.undo");
    agent(&mut s, "edit.undo");
    assert_eq!(s.goes_to(doc).machine.as_ref(), Some(&ids[1]));
    assert_eq!(values(&s).1, None);
}

/// A pick of Garage, whose preset allows less, comes with that preset. The
/// force of Kitchen is never in use on Garage in between.
#[test]
fn a_pick_and_its_preset_are_one_move() {
    let d = dirs();
    let (mut s, doc, ids) = two(&d);
    let mut p = s.profiles.plotter(CAMEO).unwrap();
    p.id = "less".into();
    p.force_range = [1, 12];
    s.profiles.save_user_plotter(&p, CAMEO).unwrap();
    s.machines.put_profile(&ids[1], "less");
    set(&mut s, json!({ "force": 19 }));
    s.pick_machine(doc, Some(ids[1].clone()));
    s.on_the_way(doc);
    run(&mut s, "job.set_plotter", json!({ "id": "less" }));
    assert_eq!(values(&s).1, None);
    agent(&mut s, "edit.undo");
    assert_eq!(s.goes_to(doc).machine.as_ref(), Some(&ids[1]));
    assert_eq!(values(&s).1, None);
}

/// The machine is gone, and an agent undoes and reads the preview at once:
/// no window looked in between.
#[test]
fn an_agent_gets_the_same_when_the_machine_is_gone() {
    let d = dirs();
    let (mut s, _, ids) = two(&d);
    set(&mut s, json!({ "force": 19 }));
    run(&mut s, "job.set_plotter", json!({ "id": JINKA }));
    set(&mut s, json!({ "force": 5 }));
    s.machines.list.retain(|m| m.id != ids[0]);
    s.forget_machine(&ids[0]);
    agent(&mut s, "edit.undo");
    agent(&mut s, "edit.undo");
    assert_eq!(
        s.destination(s.doc().id()).unwrap().machine.unwrap().name,
        "Garage"
    );
    assert_eq!(values(&s).1, None);
}

/// The force 19 was in use on Garage too, but there for another material.
#[test]
fn a_force_never_comes_back_for_another_material() {
    let d = dirs();
    let (mut s, doc, ids) = two(&d);
    set(&mut s, json!({ "force": 19 }));
    run(
        &mut s,
        "job.set_material",
        json!({ "id": "adhesive-vinyl-permanent" }),
    );
    set(&mut s, json!({ "force": 19 }));
    s.pick_machine(doc, Some(ids[1].clone()));
    agent(&mut s, "edit.undo");
    assert_eq!(values(&s).1, None, "the vinyl had none");
    agent(&mut s, "edit.redo");
    assert_eq!(values(&s).1, Some(19), "in use there for the vinyl");
    agent(&mut s, "edit.undo");
    agent(&mut s, "edit.undo");
    let material = &s.doc().document.job.steps[0].material_id;
    assert_eq!(material, "cardstock-light");
    assert_eq!(values(&s).1, None, "19 for the card was Kitchen's");
}

/// The window kept the design on Garage without a pick, then on the Jinka.
/// An Undo takes it back to Garage with its force before any window looks.
#[test]
fn undo_takes_the_machine_back_before_the_window_looks() {
    let d = dirs();
    let (mut s, doc, ids) = two(&d);
    let shed = add(&mut s, JINKA, "Shed");
    s.pick_machine(doc, None);
    s.keep_on(doc, ids[1].clone());
    s.went_to(doc, &ids[1]);
    set(&mut s, json!({ "force": 19 }));
    run(&mut s, "job.set_plotter", json!({ "id": JINKA }));
    s.keep_on(doc, shed.clone());
    s.went_to(doc, &shed);
    agent(&mut s, "edit.undo");
    assert_eq!(s.goes_to(doc).machine.as_ref(), Some(&ids[1]));
    assert_eq!(values(&s).1, Some(19));
    assert_eq!(s.machine_pick(doc), None);
}

/// A pick of another model counts once the design has its preset. Until
/// then the design stays where it is and never passes over a third machine.
#[test]
fn a_pick_that_does_not_fit_yet_moves_nothing() {
    let d = dirs();
    let (mut s, doc, ids) = two(&d);
    let jinkas = ["Shed", "Attic"].map(|n| add(&mut s, JINKA, n));
    run(&mut s, "job.set_plotter", json!({ "id": JINKA }));
    for jinka in &jinkas {
        s.pick_machine(doc, Some(jinka.clone()));
        s.pick_machine(doc, Some(ids[1].clone()));
        assert_eq!(s.goes_to(doc).machine.as_ref(), Some(jinka));
    }
    run(&mut s, "job.set_plotter", json!({ "id": CAMEO }));
    assert_eq!(s.goes_to(doc).machine.as_ref(), Some(&ids[1]));
}

/// The preset of Kitchen changes in place and allows less. What was in use
/// there before does not come back then, and does when it is allowed again.
#[test]
fn a_force_the_preset_no_longer_allows_stays_out() {
    let d = dirs();
    let (mut s, doc, ids) = two(&d);
    let mut own = s.profiles.plotter(CAMEO).unwrap();
    own.id = "own".into();
    let allow = |s: &mut Session, own: &flatcraft_device::PlotterProfile, hi: u8| {
        s.note_in_use();
        let mut p = own.clone();
        p.force_range = [1, hi];
        s.profiles.save_user_plotter(&p, CAMEO).unwrap();
    };
    allow(&mut s, &own, 33);
    let m = s.machines.list.iter_mut().find(|m| m.id == ids[0]);
    m.unwrap().profile_id = "own".into();
    assert_eq!(s.goes_to(doc).preset, "own");
    set(&mut s, json!({ "force": 19 }));
    set(&mut s, json!({ "force": 5 }));
    let before = s.goes_to(doc);
    allow(&mut s, &own, 12);
    assert_ne!(s.goes_to(doc), before, "part of every key");
    let reply = agent(&mut s, "edit.undo");
    assert_eq!(values(&s).1, None);
    assert_eq!(reply["cleared_overrides"], json!(["force"]));
    let left = s.take_left_out();
    assert!(left[0].1.not_allowed);
    assert_eq!(left[0].1.from.as_deref(), Some("Kitchen"));
    // Set while it was allowed, still there when it no longer was.
    allow(&mut s, &own, 33);
    set(&mut s, json!({ "force": 19 }));
    allow(&mut s, &own, 12);
    set(&mut s, json!({ "force": 5 }));
    agent(&mut s, "edit.undo");
    assert_eq!(values(&s).1, None);
    agent(&mut s, "edit.redo");
    assert_eq!(values(&s).1, Some(5));
}

/// A person with one machine gets every state back exactly, whatever they do
/// and in any order: with a new blade of the same kind on the way, with the
/// first machine added on the way, with no machine, for a file and on a
/// simulator.
#[test]
fn undo_is_as_it_always_was_on_one_machine() {
    // The preset, the machine there is, and whether the first one comes on
    // the way.
    let places = [
        (CAMEO, Some(CAMEO), false),
        (CAMEO, None, false),
        (CAMEO, None, true),
        ("file-output-gpgl-cameo2", None, false),
        ("simulator:silhouette-cameo-2", Some(CAMEO), false),
        ("simulator:silhouette-cameo-2", None, true),
    ];
    let mut seed = 11u64;
    let mut next = |n: u64| {
        seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (seed >> 33) % n
    };
    for (plotter, machine, first) in places {
        for _ in 0..25 {
            let d = dirs();
            let mut s = session(&d);
            if let Some(m) = machine {
                add(&mut s, m, "Mine");
                s.machines.save(d.config.path()).unwrap();
            }
            run(&mut s, "job.set_plotter", json!({ "id": plotter }));
            // Every state in order, and where the design is in them.
            let mut states = vec![s.doc().document.job.clone()];
            let mut at = 0;
            for _ in 0..40 {
                if next(6) == 0 {
                    match s.machines.for_profile(CAMEO).map(|m| m.id.clone()) {
                        Some(id) => s.mark_new_blade(&id, None).unwrap(),
                        None if first => {
                            add(&mut s, CAMEO, "First");
                            s.machines.save(d.config.path()).unwrap();
                        }
                        None => {}
                    }
                }
                match next(8) {
                    k @ 0..=2 => {
                        let cmd = if k < 2 { "edit.undo" } else { "edit.redo" };
                        let can = if k < 2 { at > 0 } else { at + 1 < states.len() };
                        if !can {
                            continue;
                        }
                        let reply = agent(&mut s, cmd);
                        assert_eq!(reply["cleared_overrides"], Value::Null);
                        at = if k < 2 { at - 1 } else { at + 1 };
                        assert_eq!(s.doc().document.job, states[at], "{plotter}: {cmd}");
                        continue;
                    }
                    3 => {
                        let m = ["cardstock-light", "adhesive-vinyl-permanent", "copy-paper"];
                        let id = m[next(3) as usize];
                        run(&mut s, "job.set_material", json!({ "id": id }));
                    }
                    4 if s.doc().document.job.steps.len() < 9 => {
                        run(&mut s, "steps.add", json!({}));
                    }
                    5 => set(&mut s, json!({ "clear": true })),
                    _ => {
                        let v = json!({ "speed": 1 + next(9), "force": 1 + next(30),
                                        "passes": 1 + next(3) });
                        set(&mut s, v);
                    }
                }
                let job = s.doc().document.job.clone();
                if job != states[at] {
                    states.truncate(at + 1);
                    states.push(job);
                    at += 1;
                }
            }
        }
    }
}

/// The pen "Gel" (speed 3, force 7) of Kitchen, picked for the step.
fn gel_on_the_step(s: &mut Session, kitchen: &MachineId) -> String {
    let pen = NewTool::Pen {
        name: "Gel".into(),
        speed: 3,
        force: 7,
    };
    // A tool is added to the machines file.
    let dir = s.config_dir.clone();
    s.machines.save(&dir).unwrap();
    let gel = s.add_tool(kitchen, pen, None).unwrap();
    run(
        s,
        "steps.set",
        json!({ "id": 1, "tool": "pen", "tool_id": gel }),
    );
    gel
}

/// Which blade is in has nothing to do with what a pen draws with.
#[test]
fn another_blade_takes_no_value_from_a_pen() {
    let d = dirs();
    let (mut s, _, ids) = two(&d);
    gel_on_the_step(&mut s, &ids[0]);
    set(&mut s, json!({ "speed": 2, "force": 15 }));
    set(&mut s, json!({ "force": 16 }));
    let sixty = NewTool::Blade {
        numbered_cap: false,
        angle_deg: 60.0,
        offset_mm: 0.4,
        name: "60° blade".into(),
    };
    let sixty = s.add_tool(&ids[0], sixty, Some(45.0)).unwrap();
    s.put_tool_in(&ids[0], &sixty).unwrap();
    let reply = agent(&mut s, "edit.undo");
    assert_eq!((values(&s).0, values(&s).1), (Some(2), Some(15)), "{reply}");
}

/// A value that is left out and comes back as the pen's own, the same, was
/// not left out.
#[test]
fn a_pen_value_that_comes_back_the_same_is_not_said_to_be_left_out() {
    let d = dirs();
    let (mut s, doc, ids) = two(&d);
    gel_on_the_step(&mut s, &ids[0]);
    set(&mut s, json!({ "force": 19 }));
    s.pick_machine(doc, Some(ids[1].clone()));
    // Back to the pen's 7, which was only in use in Kitchen.
    let reply = agent(&mut s, "edit.undo");
    assert_eq!(values(&s).1, Some(7), "{reply}");
    assert_eq!(reply["cleared_overrides"], Value::Null, "{reply}");
    assert!(s.take_left_out().is_empty());
}

/// Kitchen with a preset of its own made from `base`, a design for it, and
/// the pen "Marker" (speed 8, force 17) picked for the step.
fn marker_on_an_own_preset(d: &Dirs, base: &str) -> (Session, u64) {
    let mut s = session(d);
    allow(&mut s, base, 10, 33);
    let kitchen = add(&mut s, base, "Kitchen");
    let m = s.machines.list.iter_mut().find(|m| m.id == kitchen);
    m.unwrap().profile_id = "own".into();
    s.machines.save(d.config.path()).unwrap();
    run(&mut s, "job.set_plotter", json!({ "id": "own" }));
    let doc = s.doc().id();
    s.pick_machine(doc, Some(kitchen.clone()));
    let square = r#"<svg xmlns="http://www.w3.org/2000/svg" width="20mm" height="20mm" viewBox="0 0 20 20"><path d="M0 0H20V20H0Z"/></svg>"#;
    run(
        &mut s,
        "object.import_svg",
        json!({ "svg": square, "name": "square" }),
    );
    let marker = NewTool::Pen {
        name: "Marker".into(),
        speed: 8,
        force: 17,
    };
    let marker = s.add_tool(&kitchen, marker, None).unwrap();
    run(
        &mut s,
        "steps.set",
        json!({ "id": 1, "tool": "pen", "tool_id": marker }),
    );
    assert_eq!((values(&s).0, values(&s).1), (Some(8), Some(17)));
    (s, doc)
}

/// The preset "own", made from `base`, takes these values at most.
fn allow(s: &mut Session, base: &str, speed: u8, force: u8) {
    s.note_in_use();
    let mut p = s.profiles.plotter(base).unwrap();
    p.id = "own".into();
    p.speed_range = [1, speed];
    p.force_range = [1, force];
    s.profiles.save_user_plotter(&p, base).unwrap();
}

/// The pen's own values come back only as far as the preset allows them now,
/// and the job goes through, on a Silhouette and on an HPGL cutter.
#[test]
fn undo_brings_the_values_of_a_pen_back_inside_the_ranges() {
    for base in [JINKA, CAMEO] {
        let d = dirs();
        let (mut s, _) = marker_on_an_own_preset(&d, base);
        set(&mut s, json!({ "speed": 2, "force": 5 }));
        allow(&mut s, base, 6, 12);
        let reply = agent(&mut s, "edit.undo");
        let job = s.execute("job.preview", json!({}), Origin::User);
        assert_eq!(
            (values(&s).0, values(&s).1),
            (Some(6), Some(12)),
            "{base}: {reply}, {job:?}"
        );
        assert_eq!(reply["cleared_overrides"], json!(["speed", "force"]));
        let left = s.take_left_out();
        assert!(left[0].1.not_allowed);
        let job = job.unwrap();
        assert_eq!(job["settings"]["speed"], 6, "{base}");
        assert_eq!(job["settings"]["force"], 12, "{base}");
        // Nothing is lost: with the old ranges the pen's own hold again.
        agent(&mut s, "edit.redo");
        assert_eq!((values(&s).0, values(&s).1), (Some(2), Some(5)), "{base}");
        allow(&mut s, base, 10, 33);
        agent(&mut s, "edit.undo");
        assert_eq!((values(&s).0, values(&s).1), (Some(8), Some(17)), "{base}");
    }
}

/// The same when the person takes the typed values away.
#[test]
fn a_cleared_override_brings_the_values_of_a_pen_back_inside_the_ranges() {
    for clear in [
        json!({ "clear": true }),
        json!({ "speed": null, "force": null }),
    ] {
        let d = dirs();
        let (mut s, _) = marker_on_an_own_preset(&d, CAMEO);
        set(&mut s, json!({ "speed": 2, "force": 5 }));
        allow(&mut s, CAMEO, 6, 12);
        set(&mut s, clear.clone());
        assert_eq!((values(&s).0, values(&s).1), (Some(6), Some(12)), "{clear}");
    }
}
