//! Where the job of a design goes: `job.preview`, `job.simulate` and
//! `job.send` without a machine plan for the same machine and preset.

use crate::common;

use common::*;
use flatcraft_device::PresetInfo;
use flatcraft_engine::Session;
use flatcraft_engine::jobs::send::click;
use flatcraft_engine::machines::MachineId;
use flatcraft_engine::{CommandError, Origin};
use serde_json::{Value, json};

const JINKA: &str = "jinka-xl-pro-1351";
const COPY: &str = "own-jinka";

/// A copy of the Jinka's preset that mirrors no axis: its origin is the
/// other corner.
fn copy(s: &mut Session) {
    let mut p = s.profiles.plotter(JINKA).unwrap();
    p.id = COPY.into();
    p.name = "Own Jinka".into();
    p.axis.mirror_x = false;
    p.axis.mirror_y = false;
    s.profiles.save_user_plotter(&p, JINKA).unwrap();
}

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

/// A session with the design on the built-in preset, on a roll.
fn design(d: &Dirs) -> Session {
    let mut s = session(d);
    copy(&mut s);
    run(&mut s, "job.set_plotter", json!({ "id": JINKA }));
    run(&mut s, "job.set_media", json!({ "id": "roll" }));
    run(&mut s, "job.set_roll_width", json!({ "width_mm": 200 }));
    run(
        &mut s,
        "object.add_basic_shape",
        json!({ "kind": "rectangle", "settings": { "width_mm": 20.0, "height_mm": 10.0 },
                "center_mm": [100.0, 400.0] }),
    );
    s
}

/// The preset and the corner of each reply, and those of a send.
fn same_answer(s: &mut Session, machine: &MachineId, preset: &str, corner: &str) {
    let of = |v: &Value| {
        (
            v["machine_id"].clone(),
            v["plotter_id"].clone(),
            v["start_at_origin"]["corner"].clone(),
        )
    };
    let name = json!(s.machines.get(machine).unwrap().name);
    let want = (json!(machine.0), json!(preset), json!(corner));
    let preview = run(s, "job.preview", json!({}));
    assert_eq!(of(&preview), want, "{preview}");
    assert_eq!(preview["machine"], name);
    let bytes = s.doc().last_job().unwrap().job.bytes.clone();
    assert_eq!(of(&run(s, "job.simulate", json!({}))), want);
    let compared = run(s, "job.compare_strategies", json!({}));
    assert_eq!(compared["plotter_id"], want.1);
    assert_eq!(compared["machine_id"], want.0);
    let state = run(s, "document.state", json!({}));
    assert_eq!(state["mat"]["roll"]["start_at_origin"]["corner"], want.2);
    let sent = click(s, s.doc().id(), None, None, None, Origin::User).unwrap();
    assert_eq!(&sent.machine().id, machine);
    assert_eq!(sent.profile().id, preset);
    let to = (sent.machine().clone(), s.doc().id());
    let frozen = flatcraft_engine::jobs::freeze::freeze(s, to.1, &to.0, None, None).unwrap();
    let flatcraft_engine::jobs::state::Payload::Commands(job) = &frozen.steps[0].payload else {
        panic!("no commands")
    };
    assert!(job.bytes == bytes, "the preview has the bytes of the send");
}

#[test]
fn a_preview_plans_with_the_preset_of_the_machine() {
    let d = dirs();
    let mut s = design(&d);
    let id = add(&mut s, JINKA, "Shed");
    same_answer(&mut s, &id, JINKA, "bottom_right");
    s.machines.put_profile(&id, COPY);
    same_answer(&mut s, &id, COPY, "top_left");
    // The design stays on its own preset.
    assert_eq!(s.doc().document.job.plotter_id, JINKA);
}

#[test]
fn of_two_machines_the_preview_is_for_the_one_a_send_takes() {
    let d = dirs();
    let mut s = design(&d);
    let shed = add(&mut s, JINKA, "Shed");
    let attic = add(&mut s, COPY, "Attic");
    // Without a pick: the machine on the design's very preset.
    same_answer(&mut s, &shed, JINKA, "bottom_right");
    let doc = s.doc().id();
    s.pick_machine(doc, Some(attic.clone()));
    same_answer(&mut s, &attic, COPY, "top_left");
    // A pick that does not fit the design any more does not count.
    s.machines.list.retain(|m| m.id != attic);
    same_answer(&mut s, &shed, JINKA, "bottom_right");
}

#[test]
fn a_preview_that_cannot_be_cut_names_the_preset_too() {
    let d = dirs();
    let mut s = design(&d);
    let id = add(&mut s, COPY, "Attic");
    run(&mut s, "job.set_roll_width", json!({ "width_mm": 15 }));
    let v = run(&mut s, "job.preview", json!({}));
    assert_eq!(v["ready"], false);
    assert_eq!(
        (&v["plotter_id"], &v["machine_id"]),
        (&json!(COPY), &json!(id.0))
    );
}

/// The limits of the preset the job is planned with count, not those of the
/// design's.
#[test]
fn a_value_is_checked_against_the_machines_preset() {
    let d = dirs();
    let mut s = session(&d);
    let mut p = s.profiles.plotter("silhouette-cameo-2").unwrap();
    p.id = "thick".into();
    p.force_range = [1, 20];
    s.profiles
        .save_user_plotter(&p, "silhouette-cameo-2")
        .unwrap();
    run(
        &mut s,
        "job.set_plotter",
        json!({ "id": "silhouette-cameo-2" }),
    );
    add(&mut s, "thick", "Garage");
    let e = s.execute("job.set_overrides", json!({ "force": 30 }), Origin::Agent);
    assert!(matches!(e, Err(CommandError::InvalidParams(_))), "{e:?}");
    run(&mut s, "job.set_overrides", json!({ "force": 20 }));
}

/// Only the window picks. No command does it, and nothing an agent does
/// changes it on the way.
#[test]
fn no_agent_reaches_the_persons_pick() {
    let d = dirs();
    let mut s = design(&d);
    let shed = add(&mut s, JINKA, "Shed");
    let attic = add(&mut s, JINKA, "Attic");
    let doc = s.doc().id();
    s.pick_machine(doc, Some(attic.clone()));
    let path = d.out.path().join("other.flatcraft");
    let agent = |s: &mut Session, id: &str, params: Value| s.execute(id, params, Origin::Agent);
    let steps: [(&str, Value); 10] = [
        // Refused or queued, it is a job of Shed and no pick.
        ("job.send", json!({ "machine_id": shed.0 })),
        ("job.send", json!({})),
        ("job.set_plotter", json!({ "id": "silhouette-cameo-2" })),
        ("job.set_plotter", json!({ "id": JINKA })),
        ("edit.undo", json!({})),
        ("edit.redo", json!({})),
        ("project.save", json!({ "path": path })),
        ("document.new", json!({})),
        ("project.open", json!({ "path": path })),
        ("document.switch", json!({ "doc_id": doc })),
    ];
    for (id, params) in steps {
        let done = agent(&mut s, id, params);
        assert!(done.is_ok() || id == "job.send", "{id}: {done:?}");
        assert_eq!(s.machine_pick(doc), Some(&attic), "{id}");
        assert_eq!(s.machine_picks().len(), 1, "{id}: no other design got one");
    }
    // A job on Shed makes it the one used last; the pick stands.
    s.machines
        .list
        .iter_mut()
        .find(|m| m.id == shed)
        .unwrap()
        .remembered
        .last_used = Some("2026-12-23T08:00:00Z".into());
    assert_eq!(s.goes_to(doc).machine, Some(attic));
    // And no command of the engine calls for a pick.
    let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut dirs = vec![src];
    let mut calls = Vec::new();
    while let Some(dir) = dirs.pop() {
        for e in std::fs::read_dir(dir).unwrap() {
            let path = e.unwrap().path();
            if path.is_dir() {
                dirs.push(path);
            } else if !path.ends_with("destination.rs") {
                let text = std::fs::read_to_string(&path).unwrap();
                if ["pick_machine(", "keep_on(", "machine_picks."]
                    .iter()
                    .any(|c| text.contains(c))
                {
                    calls.push(path);
                }
            }
        }
    }
    // The copy of a session a job is planned on takes the picks along.
    assert!(calls.iter().all(|p| p.ends_with("session.rs")), "{calls:?}");
}

/// Without a pick, and so always without a window, a job goes where it went
/// before there were picks: the machine on the design's very preset, the one
/// used last first, else the one of the model used last, else for a file the
/// File Output machine.
#[test]
fn without_a_pick_the_old_rule_holds() {
    let d = dirs();
    let mut seed = 7u64;
    let mut next = |n: usize| {
        seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (seed >> 33) as usize % n
    };
    let presets = [
        JINKA,
        COPY,
        "silhouette-cameo-2",
        "file-output-gpgl-cameo2",
        "file-output-hpgl",
        "simulator:silhouette-cameo-2",
    ];
    let (mut found, mut none) = (0, 0);
    for _ in 0..300 {
        let mut s = session(&d);
        if s.profiles.plotter(COPY).is_err() {
            copy(&mut s);
        }
        for k in 0..next(5) {
            let id = add(&mut s, presets[next(3)], &format!("M{k}"));
            let m = s.machines.list.iter_mut().find(|m| m.id == id).unwrap();
            m.remembered.last_used =
                (next(3) > 0).then(|| format!("2026-12-2{}T08:00:00Z", next(4)));
        }
        let plotter = presets[next(presets.len())];
        run(&mut s, "job.set_plotter", json!({ "id": plotter }));
        let exact = s.machines.for_plotter(&s.profiles, plotter);
        let file = plotter.starts_with("file-output");
        let want = exact.or_else(|| s.machines.file_output(&s.profiles).filter(|_| file));
        let to = s.destination(s.doc().id()).unwrap();
        assert_eq!(to.machine.as_ref().map(|m| &m.id), want.map(|m| &m.id));
        let preset = want.map_or(plotter, |m| m.profile_id.as_str());
        assert_eq!(to.plotter.id, preset);
        match want {
            Some(_) => found += 1,
            None => none += 1,
        }
    }
    assert!(found > 100 && none > 20, "{found} {none}");
}

#[test]
fn the_reply_of_a_send_names_the_machine() {
    let d = dirs();
    let mut s = session(&d);
    run(
        &mut s,
        "object.add_basic_shape",
        json!({ "kind": "rectangle", "settings": { "width_mm": 20.0, "height_mm": 10.0 },
                "center_mm": [100.0, 100.0] }),
    );
    let sent = run(&mut s, "job.send", json!({}));
    let file = s.machines.file_output(&s.profiles).unwrap();
    assert_eq!(sent["machine_id"], json!(file.id.0));
    assert_eq!(sent["machine"], json!(file.name));
    let preview = run(&mut s, "job.preview", json!({}));
    for key in ["machine_id", "machine", "plotter_id"] {
        assert_eq!(preview[key], sent[key], "{key}");
    }
    let text = |id: &str| {
        flatcraft_engine::registry::get(id)
            .unwrap()
            .description()
            .to_string()
    };
    let send = text("job.send");
    assert!(send.contains("where the Send button in Prepare says"));
    assert!(send.contains("An agent cannot change that pick"));
    for id in ["job.preview", "job.simulate"] {
        assert!(
            text(id).contains("the same ones job.send uses without a machine_id"),
            "{id}"
        );
    }
}

/// Naming a preset can move the design to another machine, so the reply
/// says where it goes and what it is planned with, and a refused value
/// names whose range it left.
#[test]
fn a_plotter_and_a_refused_value_name_the_machine() {
    let d = dirs();
    let mut s = session(&d);
    let mut p = s.profiles.plotter("silhouette-cameo-2").unwrap();
    p.id = "thick".into();
    p.force_range = [1, 20];
    p.speed_range = [1, 6];
    p.passes_range = [1, 3];
    s.profiles
        .save_user_plotter(&p, "silhouette-cameo-2")
        .unwrap();
    let garage = add(&mut s, "thick", "Garage");
    let r = run(
        &mut s,
        "job.set_plotter",
        json!({ "id": "silhouette-cameo-2" }),
    );
    assert_eq!(r["plotter_id"], "silhouette-cameo-2");
    assert_eq!(r["planned_plotter_id"], "thick");
    assert_eq!(r["machine_id"], json!(garage.0));
    assert_eq!(r["machine"], "Garage");
    for (what, v, range) in [
        ("speed", 9, "1 to 6"),
        ("force", 26, "1 to 20"),
        ("passes", 5, "1 to 3"),
    ] {
        let e = s
            .execute("job.set_overrides", json!({ what: v }), Origin::Agent)
            .unwrap_err()
            .to_string();
        let want = format!(
            "{what} {v} is outside the range {range} of Garage's plotter preset \"{}\"",
            p.name
        );
        assert!(e.contains(&want), "{e}");
    }
    let r = run(
        &mut s,
        "job.set_plotter",
        json!({ "id": "simulator:silhouette-cameo-2" }),
    );
    assert_eq!(r["machine"], Value::Null);
    let d = flatcraft_engine::registry::get("job.set_plotter")
        .unwrap()
        .description();
    assert!(d.contains("can move the design to that machine"), "{d}");
}

/// A simulator is no machine, but it plays with the blade and the settings
/// of one: another one, or another blade in it, is another simulation.
#[test]
fn a_simulation_ends_with_the_machine_whose_values_it_played() {
    let d = dirs();
    let mut s = session(&d);
    let ids = ["Kitchen", "Garage"].map(|n| add(&mut s, "silhouette-cameo-2", n));
    run(
        &mut s,
        "job.set_plotter",
        json!({ "id": "simulator:silhouette-cameo-2" }),
    );
    run(
        &mut s,
        "object.add_basic_shape",
        json!({ "kind": "rectangle", "settings": { "width_mm": 20.0, "height_mm": 10.0 },
                "center_mm": [100.0, 100.0] }),
    );
    let doc = s.doc().id();
    let used = |s: &mut Session, id: &MachineId, day: u8| {
        let m = s.machines.list.iter_mut().find(|m| &m.id == id).unwrap();
        m.remembered.last_used = Some(format!("2026-12-{day}T08:00:00Z"));
    };
    used(&mut s, &ids[0], 20);
    run(&mut s, "job.simulate", json!({}));
    assert!(s.last_sim().is_some());
    let before = s.goes_to(doc);
    used(&mut s, &ids[1], 21);
    assert_eq!(s.values_machine(doc).as_ref(), Some(&ids[1]));
    assert_ne!(s.goes_to(doc), before);
    assert!(s.last_sim().is_none(), "it played Kitchen's values");
    run(&mut s, "job.simulate", json!({}));
    assert!(s.last_sim().is_some());
    let m = s.machines.list.iter_mut().find(|m| m.id == ids[1]).unwrap();
    m.new_blade_at = Some("2026-12-22T08:00:00Z".into());
    assert!(s.last_sim().is_none(), "another blade is in Garage");
}
