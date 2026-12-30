//! "Has a numbered cap": the person says per blade whether it has a cap with
//! numbers. A blade that says nothing goes by the machine, as before.

use crate::common;

use common::{Dirs, dirs, import_svg, run, session};
use flatcraft_core::document::{Step, StepId};
use flatcraft_device::{ProfileStore, Protocol};
use flatcraft_engine::Preferences;
use flatcraft_engine::machine_tools::{NewTool, ToolChange};
use flatcraft_engine::machines::{FILE_NAME, MachineId, Machines};
use flatcraft_engine::materials::{
    AddedResult, Backing, NO_NUMBERED_CAP, StepAnswer, Through, result_blades,
};
use flatcraft_engine::session::{CommandError, Origin, Session};
use flatcraft_materials::MaterialProfile;
use serde_json::{Value, json};

const GPGL: &str = "file-output-gpgl-cameo2";
const JINKA: &str = "jinka-xl-pro-721";
const RATCHET: &str = "silhouette-ratchet";
const PAPER: &str = "copy-paper";
const SQUARE: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="50mm" height="50mm" viewBox="0 0 50 50"><rect width="50" height="50"/></svg>"#;

/// File Output, a Cameo 2 to the material data, with a square of copy paper.
/// Its ratchet blade cuts that at force 10 with its cap on 2.
fn ready(d: &Dirs) -> (Session, MachineId) {
    let mut s = session(d);
    let m = s.machines.for_profile(GPGL).unwrap().id.clone();
    import_svg(&mut s, "square", SQUARE);
    run(&mut s, "job.set_plotter", json!({ "id": GPGL }));
    run(&mut s, "job.set_material", json!({ "id": PAPER }));
    (s, m)
}

/// Another FlatCraft on the same config dir, with the machines file `text`.
fn with_machines(d: &Dirs, text: &str) -> Session {
    session(d);
    let dir = d.config.path().to_path_buf();
    std::fs::write(dir.join(FILE_NAME), text).unwrap();
    let profiles = ProfileStore::load(&dir).unwrap();
    Session::new(profiles, Preferences::default(), false, dir)
}

/// Adds a blade; the one that is there is the 45° blade then.
fn add(s: &mut Session, m: &MachineId, angle_deg: f64, cap: bool, name: &str) -> String {
    let new = NewTool::Blade {
        angle_deg,
        offset_mm: 0.4,
        numbered_cap: cap,
        name: name.into(),
    };
    s.add_tool(m, new, Some(45.0)).unwrap()
}

fn cap(s: &mut Session, m: &MachineId, tool: &str, on: bool) {
    s.change_tool(m, tool, ToolChange::NumberedCap(on)).unwrap();
}

/// Copy paper cut with the tool `blade`.
fn with(s: &Session, m: &MachineId, blade: &str) -> MaterialProfile {
    let mut step = Step::new(StepId(1), "a", PAPER);
    step.tool_id = Some(blade.into());
    let preset = s.profiles.plotter(GPGL).unwrap();
    s.resolve_material(&step, &preset, Some(m)).unwrap()
}

/// What the file has for the tool `id`.
fn stored(d: &Dirs, m: &MachineId, id: &str) -> Option<bool> {
    let all = Machines::read(d.config.path()).unwrap();
    all.get(m).unwrap().tool(id).unwrap().numbered_cap
}

fn file(d: &Dirs) -> String {
    std::fs::read_to_string(d.config.path().join(FILE_NAME)).unwrap()
}

/// Whether the blade `tool` has a cap for a job of `m`.
fn has(s: &Session, m: &MachineId, tool: Option<&str>) -> bool {
    let mut step = Step::new(StepId(1), "a", PAPER);
    step.tool_id = tool.map(str::to_string);
    let preset = &s.machines.get(m).unwrap().profile_id;
    let preset = s.profiles.plotter(preset).unwrap();
    s.numbered_cap(&step, &preset, Some(m))
}

#[test]
fn only_what_differs_is_written() {
    let d = dirs();
    let (mut s, m) = ready(&d);
    let plain = add(&mut s, &m, 60.0, false, "Plain");
    assert!(!file(&d).contains("numbered_cap"), "{}", file(&d));
    let capped = add(&mut s, &m, 60.0, true, "Capped");
    assert_eq!(stored(&d, &m, &capped), Some(true));
    assert!(!has(&s, &m, Some(&plain)));
    assert!(has(&s, &m, Some(&capped)) && has(&s, &m, Some(RATCHET)));
    cap(&mut s, &m, &capped, false);
    assert_eq!(stored(&d, &m, &capped), None);
    cap(&mut s, &m, RATCHET, false);
    assert_eq!(stored(&d, &m, RATCHET), Some(false));
    assert!(!has(&s, &m, Some(RATCHET)) && !has(&s, &m, Some(&capped)));
    cap(&mut s, &m, RATCHET, true);
    assert!(has(&s, &m, Some(RATCHET)));
    assert!(!file(&d).contains("numbered_cap"), "{}", file(&d));
    // A pen has none.
    let pen = NewTool::Pen {
        name: "Fineliner".into(),
        speed: 5,
        force: 10,
    };
    let pen = s.add_tool(&m, pen, None).unwrap();
    let no = s.change_tool(&m, &pen, ToolChange::NumberedCap(true));
    assert_eq!(
        no.unwrap_err(),
        "Only a blade has a numbered cap of its own."
    );
}

/// A list without the field: the first blade goes by the machine, an added
/// one has no cap. The first blade of a Jinka has none, with a list and
/// without.
#[test]
fn a_saved_machine_without_the_field_means_what_it_meant() {
    let old = |tools: &str| {
        format!(
            "[[machine]]\nid = \"m-1\"\nname = \"File Output\"\nprofile_id = \"{GPGL}\"\n{tools}\n[machine.remembered]\n\n[[machine]]\nid = \"m-2\"\nname = \"Garage\"\nprofile_id = \"{JINKA}\"\n\n[machine.remembered]\n"
        )
    };
    let (one, two) = (MachineId("m-1".into()), MachineId("m-2".into()));
    // 0.1.0 with a folder, 0.4.0 with the blade that is in.
    for text in [
        old("\n[machine.save_to]\nmode = \"remember\"\n"),
        old(&format!("blade = \"{RATCHET}\"\n")),
    ] {
        let d = dirs();
        let s = with_machines(&d, &text);
        assert!(has(&s, &one, None) && !has(&s, &two, None), "{text}");
        s.machines.save(d.config.path()).unwrap();
        assert_eq!(file(&d), text);
    }
    // The list as this branch wrote it before the field.
    let d = dirs();
    let tool = |id: &str, name: &str| {
        format!("\n[[machine.tools]]\nid = \"{id}\"\nkind = \"blade\"\nname = \"{name}\"\n")
    };
    let added = "blade-20261220-100000-a1b2";
    let list = |first: &str| format!("{}{}", tool(first, "First"), tool(added, "Second"));
    let text = format!(
        "[[machine]]\nid = \"m-1\"\nname = \"File Output\"\nprofile_id = \"{GPGL}\"\n{}\n[machine.remembered]\n\n[[machine]]\nid = \"m-2\"\nname = \"Garage\"\nprofile_id = \"{JINKA}\"\n{}\n[machine.remembered]\n",
        list(RATCHET),
        list("first-blade")
    );
    let s = with_machines(&d, &text);
    for (m, first) in [(&one, RATCHET), (&two, "first-blade")] {
        assert_eq!(has(&s, m, Some(first)), first == RATCHET, "{first}");
        assert!(!has(&s, m, Some(added)), "{first}");
    }
}

/// The number of a material is for its angle.
#[test]
fn the_number_of_the_material_is_only_for_the_same_angle() {
    let d = dirs();
    let (mut s, m) = ready(&d);
    let same = add(&mut s, &m, 45.0, true, "Another 45");
    let sixty = add(&mut s, &m, 60.0, true, "60");
    let plain = add(&mut s, &m, 45.0, false, "Plain");
    assert_eq!(with(&s, &m, RATCHET).blade_depth, Some(2));
    let got = with(&s, &m, &same);
    assert_eq!(
        (got.no_cap, got.blade_depth, got.force),
        (false, Some(2), 15)
    );
    let got = with(&s, &m, &sixty);
    assert_eq!((got.no_cap, got.blade_depth), (false, None));
    let got = with(&s, &m, &plain);
    assert_eq!((got.no_cap, got.blade_depth), (true, None));
    // The angle of the first blade is not known: no number is taken over.
    let d = dirs();
    let (mut s, m) = ready(&d);
    let new = NewTool::Blade {
        angle_deg: 45.0,
        offset_mm: 0.4,
        numbered_cap: true,
        name: "45".into(),
    };
    let new = s.add_tool(&m, new, None).unwrap();
    assert_eq!(with(&s, &m, &new).blade_depth, None);
}

#[test]
fn a_step_takes_a_number_for_every_blade_with_a_cap() {
    let d = dirs();
    let (mut s, m) = ready(&d);
    let sixty = add(&mut s, &m, 60.0, true, "60");
    run(&mut s, "steps.set", json!({ "id": 1, "tool_id": sixty }));
    run(&mut s, "steps.set", json!({ "id": 1, "blade_setting": 4 }));
    let depth = |s: &Session| {
        let doc = &s.doc().document;
        s.resolve_step(doc, doc.job.primary()).unwrap().blade_depth
    };
    assert_eq!(depth(&s), Some(4));
    run(&mut s, "job.send", json!({}));
    assert_eq!(
        s.cut_log().entries.last().unwrap().steps[0].blade_depth,
        Some(4)
    );
    // Off: the step keeps its number and nothing uses it.
    cap(&mut s, &m, &sixty, false);
    assert_eq!(depth(&s), None);
    let no = s.execute(
        "steps.set",
        json!({ "id": 1, "blade_setting": 5 }),
        flatcraft_engine::session::Origin::User,
    );
    assert_eq!(
        no.unwrap_err(),
        CommandError::Refused(NO_NUMBERED_CAP.into())
    );
    run(&mut s, "job.send", json!({}));
    assert_eq!(
        s.cut_log().entries.last().unwrap().steps[0].blade_depth,
        None
    );
    cap(&mut s, &m, &sixty, true);
    assert_eq!(depth(&s), Some(4), "it is still there");
}

/// The first blade has no cap any more: its values stay, the number goes.
#[test]
fn the_first_blade_can_lose_its_cap() {
    let d = dirs();
    let (mut s, m) = ready(&d);
    add(&mut s, &m, 60.0, false, "60");
    let before = with(&s, &m, RATCHET);
    cap(&mut s, &m, RATCHET, false);
    let got = with(&s, &m, RATCHET);
    assert_eq!((got.no_cap, got.blade_depth), (true, None));
    assert_eq!(
        (got.speed, got.force, got.passes),
        (before.speed, before.force, before.passes)
    );
    cap(&mut s, &m, RATCHET, true);
    assert_eq!(with(&s, &m, RATCHET), before);
}

/// What the person writes down of a cut has a cap number only for a blade
/// with a cap.
#[test]
fn a_result_has_a_number_only_with_a_cap() {
    let d = dirs();
    let (mut s, m) = ready(&d);
    let capped = add(&mut s, &m, 60.0, true, "Capped");
    let plain = add(&mut s, &m, 60.0, false, "Plain");
    let without: Vec<bool> = result_blades(&s, PAPER, &m)
        .iter()
        .map(|b| b.without_cap)
        .collect();
    assert_eq!(without, [false, false, true]);
    let mut add = |blade: &str, depth: Option<u8>| {
        s.add_result(AddedResult {
            material: PAPER.into(),
            machine: m.clone(),
            blade: Some(blade.into()),
            blade_depth: depth,
            speed: 4,
            force: 18,
            passes: 1,
            through: Through::Yes,
            backing: Some(Backing::No),
            month: "2026-12".into(),
            also_my_setting: true,
        })
    };
    add(&capped, Some(4)).unwrap();
    add(&plain, None).unwrap();
    assert_eq!(
        add(&capped, Some(11)).unwrap_err(),
        "The blade depth must be from 1 to 10 on the Capped."
    );
    assert_eq!(
        add(&plain, Some(4)).unwrap_err(),
        "The Plain has no numbered cap: leave the blade depth out."
    );
    let got = with(&s, &m, &capped);
    assert_eq!((got.force, got.blade_depth), (18, Some(4)));
    assert_eq!(s.cap_range(Some(&m), &capped), Some([1, 10]));
    assert_eq!(s.cap_range(Some(&m), &plain), None);
    assert_eq!(s.cap_range(None, RATCHET), Some([1, 10]));
}

/// The cap number a person corrects after a cut counts for an added blade.
#[test]
fn a_rating_keeps_the_number_of_an_added_blade() {
    let d = dirs();
    let (mut s, m) = ready(&d);
    let capped = add(&mut s, &m, 60.0, true, "Capped");
    run(&mut s, "steps.set", json!({ "id": 1, "tool_id": capped }));
    run(&mut s, "job.send", json!({}));
    let id = s.cut_log().entries.last().unwrap().id.clone();
    let answer = StepAnswer {
        step: 0,
        through: Through::Yes,
        backing: Some(Backing::No),
        something_else: false,
        blade_depth: Some(3),
    };
    s.record_rating(&id, &[answer], "", false).unwrap();
    assert_eq!(with(&s, &m, &capped).blade_depth, Some(3));
}

#[test]
fn an_agent_sees_which_blade_has_a_cap() {
    let d = dirs();
    let (mut s, m) = ready(&d);
    add(&mut s, &m, 60.0, true, "Capped");
    add(&mut s, &m, 60.0, false, "Plain");
    let pen = NewTool::Pen {
        name: "Pen".into(),
        speed: 5,
        force: 10,
    };
    s.add_tool(&m, pen, None).unwrap();
    let list = run(&mut s, "machines.list", json!({}));
    let of = |v: &Value| v["id"] == json!(m.0);
    let machine = list["machines"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| of(v))
        .unwrap();
    let caps: Vec<Value> = machine["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["numbered_cap"].clone())
        .collect();
    assert_eq!(caps, [json!(true), json!(true), json!(false), json!(null)]);
}

/// A plotter that sets the depth of its blade itself: no cap counts there,
/// whatever the list says, as in the window.
#[test]
fn a_plotter_that_sets_the_depth_has_no_cap() {
    let d = dirs();
    let plotters = d.config.path().join("plotters");
    std::fs::create_dir_all(&plotters).unwrap();
    let auto = format!(
        "id = \"auto\"\nname = \"Auto blade\"\ninherits = \"{GPGL}\"\n[capabilities]\ntrack_enhancing = true\nregistration_marks = true\nauto_blade = true\n"
    );
    std::fs::write(plotters.join("auto.toml"), auto).unwrap();
    let added = "blade-20261220-100000-a1b2";
    let text = format!(
        "[[machine]]\nid = \"m-1\"\nname = \"Auto\"\nprofile_id = \"auto\"\n\n[[machine.tools]]\nid = \"{RATCHET}\"\nkind = \"blade\"\nname = \"First\"\n\n[[machine.tools]]\nid = \"{added}\"\nkind = \"blade\"\nname = \"Second\"\nnumbered_cap = true\n\n[machine.remembered]\n"
    );
    let s = with_machines(&d, &text);
    let id = MachineId("m-1".into());
    let m = s.machines.get(&id).unwrap();
    for blade in [RATCHET, added] {
        assert!(!s.has_numbered_cap(m, m.tool(blade).unwrap()), "{blade}");
        assert_eq!(s.cap_range(Some(&id), blade), None, "{blade}");
        assert!(!has(&s, &id, Some(blade)), "{blade}");
    }
}

/// Good cuts at two numbers of the cap, then the cap is off: the newest good
/// cut gives speed and force, whatever number the others had.
#[test]
fn without_the_cap_the_newest_cut_counts() {
    let d = dirs();
    let (mut s, m) = ready(&d);
    add(&mut s, &m, 60.0, false, "60");
    let cut = |s: &mut Session, speed: u8, force: u8, depth: Option<u8>| {
        let mut p = json!({ "id": 1, "tool_id": RATCHET, "speed": speed, "force": force });
        if let Some(n) = depth {
            p["blade_setting"] = json!(n);
        }
        run(s, "steps.set", p);
        run(s, "job.send", json!({}));
        let e = s.cut_log().entries.last().unwrap().clone();
        assert_eq!(e.steps[0].blade_depth, depth);
        let answer = StepAnswer {
            step: 0,
            through: Through::Yes,
            backing: Some(Backing::No),
            something_else: false,
            blade_depth: None,
        };
        s.record_rating(&e.id, &[answer], "", false).unwrap();
    };
    cut(&mut s, 4, 12, Some(3));
    cut(&mut s, 3, 15, Some(5));
    cap(&mut s, &m, RATCHET, false);
    cut(&mut s, 6, 9, None);
    let got = with(&s, &m, RATCHET);
    assert_eq!((got.speed, got.force, got.blade_depth), (6, 9, None));
}

// ------------------------------------------------------- HPGL cutters

/// The numbers are those of Silhouette caps: a blade of an HPGL cutter has
/// none, with a machine and without one, with a list of tools and without.
#[test]
fn no_blade_of_an_hpgl_cutter_has_a_cap() {
    let d = dirs();
    let plotters = d.config.path().join("plotters");
    std::fs::create_dir_all(&plotters).unwrap();
    let own = format!("id = \"mine\"\nname = \"Mine\"\ninherits = \"{JINKA}\"\n");
    std::fs::write(plotters.join("mine.toml"), own).unwrap();
    let mut s = session(&d);
    let mut seen = 0;
    for info in s.profiles.plotters() {
        let preset = s.profiles.plotter(&info.id).unwrap();
        if !matches!(preset.protocol, Protocol::Hpgl { .. }) {
            continue;
        }
        seen += 1;
        let step = Step::new(StepId(1), "a", PAPER);
        assert!(!s.numbered_cap(&step, &preset, None), "{}", info.id);
        let m = s.machines.add(&info, false);
        s.machines.save(d.config.path()).unwrap();
        assert!(!has(&s, &m, None), "{}", info.id);
        add(&mut s, &m, 60.0, false, "60");
        let machine = s.machines.get(&m).unwrap().clone();
        for tool in &machine.tools {
            assert!(!has(&s, &m, Some(&tool.id)), "{} {}", info.id, tool.id);
            assert_eq!(s.cap_range(Some(&m), &tool.id), None, "{}", info.id);
        }
    }
    assert!(seen >= 10, "{seen}");
    let preset = s.profiles.plotter("silhouette-cameo-2").unwrap();
    assert!(s.numbered_cap(&Step::new(StepId(1), "a", PAPER), &preset, None));
}

/// A Jinka with a 60° blade beside the one that was there.
fn jinka(d: &Dirs) -> (Session, MachineId, String) {
    let mut s = session(d);
    let info = s.profiles.plotters().into_iter().find(|p| p.id == JINKA);
    let m = s.machines.add(&info.unwrap(), false);
    s.machines.save(d.config.path()).unwrap();
    import_svg(&mut s, "square", SQUARE);
    run(&mut s, "job.set_plotter", json!({ "id": JINKA }));
    run(&mut s, "job.set_material", json!({ "id": PAPER }));
    add(&mut s, &m, 60.0, false, "60");
    let first = s.machines.get(&m).unwrap().tools[0].id.clone();
    (s, m, first)
}

/// The blade that was there on a cutter: what the person says is written and
/// counts.
#[test]
fn a_cap_the_person_said_counts_on_an_hpgl_cutter() {
    let d = dirs();
    let (mut s, m, first) = jinka(&d);
    cap(&mut s, &m, &first, true);
    assert_eq!(stored(&d, &m, &first), Some(true));
    assert!(has(&s, &m, Some(&first)));
    assert_eq!(s.cap_range(Some(&m), &first), Some([1, 10]));
    cap(&mut s, &m, &first, false);
    assert_eq!(stored(&d, &m, &first), None);
    assert!(!has(&s, &m, Some(&first)));
}

/// The number of a material is one of a Silhouette cap, too.
#[test]
fn a_material_has_no_number_on_an_hpgl_cutter() {
    let d = dirs();
    let (mut s, m, first) = jinka(&d);
    let depth = |s: &Session| {
        let mut step = Step::new(StepId(1), "a", PAPER);
        step.tool_id = Some(first.clone());
        let preset = s.profiles.plotter(JINKA).unwrap();
        let got = s.resolve_material(&step, &preset, Some(&m)).unwrap();
        got.blade_depth
    };
    assert_eq!(depth(&s), None);
    cap(&mut s, &m, &first, true);
    assert_eq!(depth(&s), Some(2));
}

/// An agent sees no cap there, and sets no number.
#[test]
fn an_agent_sees_no_cap_on_an_hpgl_cutter() {
    let d = dirs();
    let (mut s, m, first) = jinka(&d);
    let list = run(&mut s, "machines.list", json!({}));
    let all = list["machines"].as_array().unwrap();
    let machine = all.iter().find(|v| v["id"] == json!(m.0)).unwrap();
    for tool in machine["tools"].as_array().unwrap() {
        assert_eq!(tool["numbered_cap"], json!(false), "{tool}");
    }
    run(&mut s, "steps.set", json!({ "id": 1, "tool_id": first }));
    let p = json!({ "id": 1, "blade_setting": 3 });
    let no = s.execute("steps.set", p, Origin::Agent).unwrap_err();
    assert_eq!(no, CommandError::Refused(NO_NUMBERED_CAP.into()));
}
