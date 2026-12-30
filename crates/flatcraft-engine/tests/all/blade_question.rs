//! "Which blade is in your ...?": when the question is open, what an answer
//! writes, and that it is asked once.

use crate::common;

use common::{Dirs, dirs, import_svg, run, session};
use flatcraft_core::document::Tool;
use flatcraft_device::ProfileStore;
use flatcraft_engine::Preferences;
use flatcraft_engine::jobs::{Again, FrozenJob, Then, freeze};
use flatcraft_engine::machine_tools::{
    ANSWERED, BLADE_TIP, BladeOfJob, FIRST_BLADE, NewTool, PickedBlade, ToolChange,
    half_of_blade_size,
};
use flatcraft_engine::machines::{FILE_NAME, Machine, MachineId, Machines};
use flatcraft_engine::session::{Origin, Session};
use serde_json::{Value, json};

const JINKA: &str = "jinka-xl-pro-721";
const CAMEO: &str = "silhouette-cameo-2";
const VEVOR: &str = "vevor-sk-720t";
const FILE: &str = "file-output-hpgl";

fn garage() -> MachineId {
    MachineId("m-0000000000000721".into())
}

/// A machines file as 0.4.0 and older write a machine without tools, and
/// 0.5.0 too.
fn plain(preset: &str) -> String {
    format!(
        "[[machine]]\nid = \"m-0000000000000721\"\nname = \"Garage\"\nprofile_id = \"{preset}\"\nnew_blade_at = \"2026-12-03T10:00:00Z\"\n\n[machine.remembered]\nlast_used = \"2026-12-04T10:00:00Z\"\n"
    )
}

/// The same with a list of tools, as 0.5.0 writes it. `more` are fields of
/// the first blade.
fn listed(preset: &str, more: &str) -> String {
    format!(
        "[[machine]]\nid = \"m-0000000000000721\"\nname = \"Garage\"\nprofile_id = \"{preset}\"\nblade = \"first-blade\"\n\n[machine.remembered]\nlast_used = \"2026-12-26T10:00:00Z\"\ntool = \"blade\"\ntool_at = \"2026-12-26T10:00:00Z\"\n\n[[machine.tools]]\nid = \"first-blade\"\nkind = \"blade\"\nname = \"First blade\"\n{more}\n[[machine.tools]]\nid = \"pen-1-1\"\nkind = \"pen\"\nname = \"Fineliner\"\nspeed = 5\nforce = 10\n"
    )
}

/// Another FlatCraft on the same config dir.
fn again(d: &Dirs) -> Session {
    let dir = d.config.path().to_path_buf();
    let profiles = ProfileStore::load(&dir).unwrap();
    Session::new(profiles, Preferences::default(), false, dir)
}

fn session_with(d: &Dirs, text: &str) -> Session {
    session(d);
    std::fs::write(d.config.path().join(FILE_NAME), text).unwrap();
    again(d)
}

fn file(d: &Dirs) -> String {
    std::fs::read_to_string(d.config.path().join(FILE_NAME)).unwrap()
}

fn stored(d: &Dirs) -> Machine {
    let all = Machines::read(d.config.path()).unwrap();
    all.get(&garage()).unwrap().clone()
}

fn asks(s: &Session) -> bool {
    s.blade_question(&garage()).is_some()
}

/// A preset "mine" of the person's own. Call it before the session.
fn own_preset(d: &Dirs, from: &str, more: &str) {
    let dir = d.config.path().join("plotters");
    std::fs::create_dir_all(&dir).unwrap();
    let text = format!("id = \"mine\"\nname = \"mine\"\ninherits = \"{from}\"\n{more}");
    std::fs::write(dir.join("mine.toml"), text).unwrap();
}

fn host(mm: f64) -> String {
    format!(
        "knife_compensation = {{ Host = {{ offset_mm = {mm}, pivot_threshold_deg = 0.0 }} }}\nblade_offset_mm = {mm}\ndetail_offset_mm = 0.25\n"
    )
}

/// Points the machine at the preset `id`, as the window does.
fn switch(s: &mut Session, id: &str) {
    let (fresh, written) = Machines::update(&s.config_dir, &s.machines, |all| {
        all.put_profile(&garage(), id);
    });
    written.unwrap();
    s.take_machines(fresh);
}

/// A star for the machine in Garage.
fn with_a_star(s: &mut Session, preset: &str) {
    run(s, "job.set_plotter", json!({ "id": preset }));
    let id = import_svg(s, "star", include_str!("../fixtures/star.svg"));
    let to = json!({ "ids": [id], "x_mm": 20.0, "y_mm": 20.0 });
    run(s, "object.move", to);
    let step = s.doc().document.job.steps[0].id.0;
    let values = json!({ "id": step, "tool": "blade", "speed": 5, "force": 10, "passes": 1 });
    run(s, "steps.set", values);
}

fn frozen(s: &Session) -> FrozenJob {
    let m = s.machines.get(&garage()).unwrap().clone();
    freeze(s, s.doc().id(), &m, None, None).unwrap()
}

fn bytes(s: &Session) -> Vec<u8> {
    let job = frozen(s);
    job.steps[0].result.as_ref().unwrap().job.bytes.clone()
}

/// Whether Prepare asks at the tool of the first step.
fn step_asks(s: &Session) -> bool {
    let to = s.destination(s.doc().id()).unwrap();
    let step = &s.doc().document.job.steps[0];
    s.blade_question_of_step(step, &to.plotter, to.machine_id())
        .is_some()
}

fn known(s: &mut Session) -> Value {
    let all = s
        .execute("machines.list", json!({}), Origin::Agent)
        .unwrap();
    let all = all["machines"].as_array().unwrap().clone();
    let of = |m: &&Value| m["id"] == garage().0;
    all.iter().find(of).unwrap()["blade_known"].clone()
}

#[test]
fn a_jinka_of_0_5_0_is_asked_once() {
    for text in [plain(JINKA), listed(JINKA, "")] {
        let d = dirs();
        let mut s = session_with(&d, &text);
        let q = s.blade_question(&garage()).expect("the question is open");
        assert_eq!((q.name.as_str(), q.offset_mm), ("Garage", 0.23));
        assert_eq!((q.named(45.0), q.named(60.0)), (Some(0.38), Some(0.23)));
        // Nothing of it is in the file yet.
        assert_eq!(file(&d), text);
        s.answer_blade(&garage(), 45.0, None).unwrap();
        assert!(!asks(&s));
        // Another preset of the plotter, another program start: still not.
        switch(&mut s, "jinka-xl-pro-1351");
        assert!(!asks(&s) && !asks(&again(&d)));
        switch(&mut s, JINKA);
        assert!(!asks(&s));
    }
}

/// The fields each version wrote for a machine on USB, one shape after the
/// other: every one loads, is asked, and is written back as it was.
#[test]
fn machines_files_of_every_version_are_asked_and_stay_as_they_are() {
    let of = |fields: &str, remembered: &str, tools: &str| {
        format!(
            "[[machine]]\nid = \"m-0000000000000721\"\nname = \"Garage\"\nprofile_id = \"{JINKA}\"\n{fields}\n[machine.remembered]\nlast_used = \"2026-12-20T10:00:00Z\"\n{remembered}{tools}"
        )
    };
    let mark = "new_blade_at = \"2026-12-03T10:00:00Z\"\n";
    let serial = "serial = \"A1\"\nneeds_reset = true\n";
    let eject = "serial = \"A1\"\neject = \"end_not_seen\"\n";
    let used = "tool = \"blade\"\n";
    let tool = "\n[[machine.tools]]\nid = \"first-blade\"\nkind = \"blade\"\nname = \"First blade\"\nnew_blade_at = \"2026-12-03T10:00:00Z\"\n";
    let earlier = "\n[machine.remembered.earlier]\non = true\ndistance_mm = 8.0\n";
    let shapes = [
        ("0.1.0", of(mark, used, "")),
        ("0.2.0", of(&format!("{mark}{serial}"), used, "")),
        ("0.3.0 and 0.4.0", of(&format!("{mark}{eject}"), used, "")),
        ("0.5.0", of("blade = \"first-blade\"\n", used, tool)),
        (
            "0.6.0 before the question",
            of(
                "blade = \"first-blade\"\n",
                used,
                &format!("{earlier}{tool}"),
            ),
        ),
    ];
    for (version, text) in shapes {
        let d = dirs();
        let mut s = session_with(&d, &text);
        assert!(asks(&s), "{version}");
        let before = stored(&d);
        s.machines.save(d.config.path()).unwrap();
        assert!(!file(&d).contains("blade_answered"), "{version}");
        assert_eq!(stored(&d), before, "{version}");
        s.leave_blade_question(&garage()).unwrap();
        assert!(!asks(&again(&d)), "{version}");
    }
}

#[test]
fn an_answer_gives_the_blade_its_angle_and_the_offset_of_the_file() {
    for (text, first) in [(plain(JINKA), true), (listed(JINKA, ""), false)] {
        for (angle, mm) in [(45.0, 0.38), (60.0, 0.23)] {
            let d = dirs();
            let mut s = session_with(&d, &text);
            let set = s.answer_blade(&garage(), angle, None).unwrap();
            assert_eq!((set.offset_mm, set.was_mm), (mm, 0.23));
            assert!(!set.typed);
            let m = stored(&d);
            assert_eq!(s.machines.get(&garage()), Some(&m));
            let blade = m.blade_tool().unwrap();
            assert_eq!(blade.id, FIRST_BLADE);
            assert_eq!(blade.name, format!("{angle}° blade"));
            assert_eq!((blade.angle_deg, blade.offset_mm), (Some(angle), Some(mm)));
            if first {
                assert_eq!(blade.new_blade_at.as_deref(), Some("2026-12-03T10:00:00Z"));
                assert_eq!(m.new_blade_at, None);
            }
        }
    }
}

#[test]
fn a_typed_offset_is_never_asked() {
    for angle in ["", "angle_deg = 45.0\n"] {
        let d = dirs();
        let s = session_with(&d, &listed(JINKA, &format!("{angle}offset_mm = 0.31\n")));
        assert!(!asks(&s), "{angle}");
    }
    // Typed on the Machine tab while the question is open.
    let d = dirs();
    let mut s = session_with(&d, &plain(JINKA));
    let id = s.list_the_blade(&garage()).unwrap();
    assert!(asks(&s), "opening the blade is no answer");
    s.change_tool(&garage(), &id, ToolChange::Offset(0.31))
        .unwrap();
    assert!(!asks(&s) && !asks(&again(&d)));
}

/// The angle alone sets no offset: a 45 degree blade would go on with the
/// 0.23 mm of the preset, which is the value for 60 degrees.
#[test]
fn an_angle_without_its_offset_is_still_asked() {
    let of = |preset: &str, angle: f64| {
        let d = dirs();
        own_preset(&d, JINKA, &host(0.31));
        let text = listed(preset, &format!("angle_deg = {angle:?}\n"));
        let mut s = session_with(&d, &text);
        (asks(&s), known(&mut s))
    };
    let open = (true, json!(false));
    let said = (false, json!(true));
    // As 0.5.0 stores the angle of the first blade.
    assert_eq!(of(JINKA, 45.0), open);
    assert_eq!(of(JINKA, 60.0), said, "it is steered with that offset");
    assert_eq!(of(JINKA, 30.0), said, "no file names an offset for it");
    assert_eq!(of(VEVOR, 45.0), said, "its preset has that offset");
    assert_eq!(
        of("mine", 45.0),
        said,
        "the person typed 0.31 in the preset"
    );

    // One click answers it, and its Undo keeps the angle.
    let d = dirs();
    let mut s = session_with(&d, &listed(JINKA, "angle_deg = 45.0\n"));
    let set = s.answer_blade(&garage(), 45.0, None).unwrap();
    assert_eq!((set.was_mm, set.offset_mm), (0.23, 0.38));
    assert!(!asks(&s) && !asks(&again(&d)));
    s.take_blade_back(&garage(), &set).unwrap();
    let blade = stored(&d).blade_tool().unwrap().clone();
    assert_eq!((blade.angle_deg, blade.offset_mm), (Some(45.0), None));
    assert!(asks(&s));
    // Put away: the list in Machines still sets it.
    s.leave_blade_question(&garage()).unwrap();
    s.pick_blade(&garage(), &PickedBlade::Angle(45.0)).unwrap();
    assert_eq!(stored(&d).blade_tool().unwrap().offset_mm, Some(0.38));
}

/// "Add tool..." asks for the angle of the blade that is in the machine.
#[test]
fn an_angle_said_in_the_dialog_leaves_the_question_open() {
    for (angle, open) in [(45.0, true), (60.0, false)] {
        let d = dirs();
        let mut s = session_with(&d, &plain(JINKA));
        let new = NewTool::Blade {
            numbered_cap: false,
            angle_deg: 60.0,
            offset_mm: 0.23,
            name: "Second".into(),
        };
        s.add_tool(&garage(), new, Some(angle)).unwrap();
        assert_eq!(stored(&d).tools[0].angle_deg, Some(angle));
        assert_eq!(asks(&s), open, "{angle}");
    }
}

#[test]
fn an_offset_typed_in_the_preset_counts() {
    // (what the preset inherits from, its offset, whether it is typed)
    for (from, mm, typed) in [
        (JINKA, 0.38, true),
        (JINKA, 0.23, false),
        (VEVOR, 0.4, true),
        (VEVOR, 0.25, false),
    ] {
        let d = dirs();
        own_preset(&d, from, &host(mm));
        let s = session_with(&d, &plain("mine"));
        assert_eq!(asks(&s), !typed, "{from} {mm}");
    }
    // A copy with nothing of its own is asked as the preset it comes from.
    let d = dirs();
    own_preset(&d, JINKA, "");
    let mut s = session_with(&d, &plain("mine"));
    assert!(asks(&s));
    let set = s.answer_blade(&garage(), 45.0, None).unwrap();
    assert_eq!(set.offset_mm, 0.38);
}

#[test]
fn firmware_is_never_asked() {
    let d = dirs();
    own_preset(&d, CAMEO, &host(0.45));
    let mut s = session_with(&d, &plain(CAMEO));
    assert!(!asks(&s));
    assert!(s.answer_blade(&garage(), 45.0, Some(0.4)).is_err());
    // FlatCraft steers the blade now, and still never asks: the offset of a
    // Silhouette is known.
    switch(&mut s, "mine");
    assert!(!asks(&s));
    // Nor is a file for such a plotter, or another app.
    for preset in ["file-output-gpgl-cameo2", "cricut-design-space-svg"] {
        let d = dirs();
        assert!(!asks(&session_with(&d, &plain(preset))), "{preset}");
    }
}

/// Every built-in preset whose plotter FlatCraft steers is asked about, on USB
/// and as an HPGL file, and no other one. A preset added later counts by
/// itself.
#[test]
fn every_plotter_that_flatcraft_steers_is_asked() {
    use flatcraft_device::{KnifeCompensation, Protocol, TransportSpec};
    let d = dirs();
    let s = session_with(&d, &plain(JINKA));
    let mut asked = Vec::new();
    let mut steers_itself = 0;
    let presets = s.profiles.plotters();
    for info in presets.iter().filter(|p| !p.simulator) {
        let p = s.profiles.plotter(&info.id).unwrap();
        let steered = matches!(p.knife_compensation, KnifeCompensation::Host { .. });
        let expect = steered
            && match p.transport {
                TransportSpec::Usb { .. } => true,
                TransportSpec::File { .. } => matches!(p.protocol, Protocol::Hpgl { .. }),
                _ => false,
            };
        let d = dirs();
        let one = session_with(&d, &plain(&p.id));
        assert_eq!(asks(&one), expect, "{}", p.id);
        steers_itself += usize::from(matches!(
            p.knife_compensation,
            KnifeCompensation::Firmware { .. }
        ));
        if expect {
            asked.push(p.id);
        }
    }
    for id in [
        JINKA,
        "jinka-xl-pro-1351",
        VEVOR,
        "vevor-eh-720ts",
        "uscutter-mh-mk2",
        "skycut-makercraft",
        FILE,
    ] {
        assert!(asked.iter().any(|a| a == id), "{id}: {asked:?}");
    }
    assert!(steers_itself > 1);
}

/// The file goes to a cutter that FlatCraft steers: the answer is in it.
#[test]
fn an_hpgl_file_is_asked_about_and_gets_the_answer() {
    let d = dirs();
    let mut s = session_with(&d, &plain(FILE));
    with_a_star(&mut s, FILE);
    assert!(asks(&s) && step_asks(&s));
    assert_eq!(known(&mut s), json!(false));
    let before = bytes(&s);
    s.answer_blade(&garage(), 45.0, Some(0.4)).unwrap();
    assert!(!asks(&s) && !step_asks(&s));
    assert_eq!(known(&mut s), json!(true));
    assert_ne!(bytes(&s), before);
}

/// A Silhouette is never asked, also when FlatCraft steers its blade: the
/// 0.45 mm of its preset is right. The list of blades still sets another one.
#[test]
fn no_blade_question_on_a_silhouette() {
    for more in ["", "angle_deg = 45.0\n"] {
        let d = dirs();
        own_preset(&d, CAMEO, &host(0.45));
        let mut s = session_with(&d, &listed("mine", more));
        with_a_star(&mut s, "mine");
        assert!(!asks(&s) && !step_asks(&s));
        assert_eq!(known(&mut s), Value::Null);
        let job = frozen(&s);
        assert_eq!(s.blade_of_job(&job), None);
        assert_eq!(s.unknown_offset_of_job(&job), None);
        s.leave_blade_question(&garage()).unwrap();
        assert!(!s.blade_questions_left());
        assert!(s.answer_blade(&garage(), 45.0, Some(0.3)).is_err());
        // No blade file names an offset for 45 degrees there: that is said.
        let picked = s.pick_blade(&garage(), &named("graphtec-cb09"));
        assert_eq!(picked.is_ok(), more.is_empty(), "{picked:?}");
    }
    // Picked with an offset that differs: a job of before says so.
    let d = dirs();
    own_preset(&d, CAMEO, &host(0.45));
    let mut s = session_with(&d, &plain("mine"));
    with_a_star(&mut s, "mine");
    let job = frozen(&s);
    let picked = PickedBlade::Typed {
        angle_deg: 60.0,
        offset_mm: 0.5,
    };
    s.pick_blade(&garage(), &picked).unwrap();
    let (was_mm, now_mm) = (0.45, 0.5);
    let older = BladeOfJob::Older { was_mm, now_mm };
    assert_eq!(s.blade_of_job(&job), Some(older));
}

/// A file for a Cameo 2 is not asked about, whatever its copy says.
#[test]
fn a_gpgl_file_is_not_asked_about() {
    let d = dirs();
    own_preset(&d, "file-output-gpgl-cameo2", &host(0.45));
    let s = session_with(&d, &plain("mine"));
    assert!(!asks(&s));
}

/// What 45 and 60 degrees give on every built-in preset that is asked. One
/// added later fails here until its values are decided.
#[test]
fn every_asked_plotter_has_a_value_for_45_and_60() {
    let values = [
        (JINKA, 0.38, 0.23),
        ("jinka-xl-pro-1351", 0.38, 0.23),
        ("skycut-makercraft", 0.30, 0.35),
        ("uscutter-mh-mk2", 0.25, 0.25),
        (VEVOR, 0.25, 0.25),
        ("vevor-eh-720ts", 0.25, 0.25),
        (FILE, 0.25, 0.25),
        ("file-output-hpgl-lines", 0.25, 0.25),
        ("file-output-hpgl-pen-select", 0.25, 0.25),
    ];
    let d = dirs();
    let presets = session(&d).profiles.plotters();
    let mut asked = 0;
    for p in presets.iter().filter(|p| !p.simulator) {
        let of = |angle: f64| {
            let d = dirs();
            let mut s = session_with(&d, &plain(&p.id));
            asks(&s).then(|| {
                let set = s.answer_blade(&garage(), angle, None);
                let mm = set
                    .unwrap_or_else(|e| panic!("{} {angle}: {e}", p.id))
                    .offset_mm;
                assert_eq!(stored(&d).blade_tool().unwrap().offset_mm, Some(mm));
                mm
            })
        };
        let Some((at_45, at_60)) = of(45.0).zip(of(60.0)) else {
            continue;
        };
        asked += 1;
        assert!(
            values.contains(&(&*p.id, at_45, at_60)),
            "{} {at_45} {at_60}",
            p.id
        );
    }
    assert_eq!(asked, values.len());
}

/// What a person set before is theirs, whatever the blade files say now.
#[test]
fn a_set_offset_stays_when_the_files_change() {
    for preset in [JINKA, "skycut-makercraft", VEVOR, FILE] {
        for angle in ["", "angle_deg = 45.0\n", "angle_deg = 60.0\n"] {
            let d = dirs();
            let text = listed(preset, &format!("{angle}offset_mm = 0.31\n"));
            let mut s = session_with(&d, &text);
            with_a_star(&mut s, preset);
            assert!(!asks(&s));
            assert_eq!(frozen(&s).steps[0].offset_mm, Some(0.31), "{preset}");
            s.machines.save(d.config.path()).unwrap();
            assert_eq!(
                stored(&d).tools,
                toml::from_str::<Machines>(&text).unwrap().list[0].tools
            );
        }
    }
}

/// An older Skycut nobody answered for cuts as before: with the 0.25 mm of
/// its preset, also when the preset is the person's own copy.
#[test]
fn an_older_skycut_cuts_as_before() {
    const SKYCUT: &str = "skycut-makercraft";
    let today = {
        let d = dirs();
        let mut s = session_with(&d, &listed(SKYCUT, "offset_mm = 0.25\n"));
        with_a_star(&mut s, SKYCUT);
        bytes(&s)
    };
    for (preset, text) in [
        (SKYCUT, plain(SKYCUT)),
        (SKYCUT, listed(SKYCUT, "")),
        ("mine", plain("mine")),
    ] {
        let d = dirs();
        own_preset(&d, SKYCUT, "");
        let mut s = session_with(&d, &text);
        with_a_star(&mut s, preset);
        assert_eq!(s.blade_question(&garage()).unwrap().offset_mm, 0.25);
        assert_eq!(bytes(&s), today, "{preset}");
        // Both runs are of one build, so this says what "before" was.
        assert_eq!(s.unknown_offset_of_job(&frozen(&s)), Some(0.25));
        let sent = String::from_utf8(bytes(&s)).unwrap();
        let first_arc = "IN;PU;PA91,347;PD;PA90,338,93,329,99,321,";
        assert!(sent.starts_with(first_arc), "{sent}");
        assert_eq!(file(&d), text);
    }
}

/// Blade files without an offset for this plotter: nothing is guessed.
#[test]
fn without_a_value_nothing_is_guessed() {
    let d = dirs();
    let mut s = session_with(&d, &plain(JINKA));
    let mut db = (*flatcraft_materials::Database::shipped()).clone();
    for blade in db.blades.values_mut() {
        blade.offsets.clear();
    }
    let own = s.materials.data.own.clone();
    let db = vec![std::sync::Arc::new(db)];
    s.replace_materials(flatcraft_materials::Materials::new(db, own));
    let q = s.blade_question(&garage()).unwrap();
    assert_eq!((q.named(45.0), q.named(60.0)), (None, None));
    let before = file(&d);
    assert!(s.answer_blade(&garage(), 45.0, None).is_err());
    assert_eq!(file(&d), before);
    assert!(asks(&s));
    let set = s.answer_blade(&garage(), 45.0, Some(0.3)).unwrap();
    assert_eq!((set.offset_mm, set.typed), (0.3, true));
    assert_eq!(stored(&d).blade_tool().unwrap().offset_mm, Some(0.3));
}

#[test]
fn answered_stays_away_after_a_restart() {
    for text in [plain(JINKA), listed(JINKA, "")] {
        let d = dirs();
        let mut s = session_with(&d, &text);
        s.leave_blade_question(&garage()).unwrap();
        assert!(!asks(&s) && !asks(&again(&d)));
        // Only the answer is new in the file.
        let kept = stored(&d);
        let mut before: Machines = toml::from_str(&text).unwrap();
        before.list[0].remembered.blade_answered = true;
        assert_eq!(kept, before.list[0]);
        // A new project does not bring it back.
        let mut s = again(&d);
        with_a_star(&mut s, JINKA);
        assert!(!step_asks(&s));
    }
}

#[test]
fn hints_again_ask_only_for_unknown_blades() {
    let d = dirs();
    let mut text = plain(JINKA);
    text += &plain(JINKA)
        .replace("m-0000000000000721", "m-2")
        .replace("Garage", "Shed");
    let mut s = session_with(&d, &text);
    let shed = MachineId("m-2".into());
    assert!(!s.blade_questions_left());
    s.answer_blade(&garage(), 45.0, None).unwrap();
    assert!(!s.blade_questions_left(), "a known blade is no question");
    s.leave_blade_question(&shed).unwrap();
    assert!(s.blade_questions_left());
    s.ask_blades_again().unwrap();
    assert!(s.blade_question(&shed).is_some());
    assert!(!asks(&s) && !asks(&again(&d)));
    assert!(!s.blade_questions_left());
}

/// What could not be written is not in the session either.
#[test]
fn hints_again_that_are_not_saved_leave_no_trace() {
    let d = dirs();
    let mut s = session_with(&d, &plain(JINKA));
    s.leave_blade_question(&garage()).unwrap();
    let before = s.machines.clone();
    std::fs::write(d.config.path().join(FILE_NAME), "garbage [").unwrap();
    assert!(s.ask_blades_again().is_err());
    assert_eq!(s.machines, before);
    assert!(!asks(&s) && s.blade_questions_left());
}

#[test]
fn a_switched_off_hint_asks_nowhere() {
    let d = dirs();
    let mut s = session_with(&d, &plain(JINKA));
    s.prefs.hidden_tips.insert(BLADE_TIP.into());
    with_a_star(&mut s, JINKA);
    assert!(!asks(&s) && !step_asks(&s));
    assert_eq!(s.blade_of_job(&frozen(&s)), None);
    // On again: the question was never answered.
    s.prefs.hidden_tips.clear();
    assert!(asks(&s) && step_asks(&s));
}

#[test]
fn undo_brings_the_old_offset_back() {
    for text in [plain(JINKA), listed(JINKA, "")] {
        let d = dirs();
        let mut s = session_with(&d, &text);
        with_a_star(&mut s, JINKA);
        let old = bytes(&s);
        let set = s.answer_blade(&garage(), 45.0, None).unwrap();
        assert_ne!(bytes(&s), old);
        s.take_blade_back(&garage(), &set).unwrap();
        assert_eq!(bytes(&s), old);
        assert_eq!(
            stored(&d),
            toml::from_str::<Machines>(&text).unwrap().list[0]
        );
        assert!(asks(&s), "the answer is taken back");
        // A second answer is not touched by the first Undo.
        s.answer_blade(&garage(), 60.0, None).unwrap();
        assert!(s.take_blade_back(&garage(), &set).is_err());
        assert_eq!(stored(&d).blade_tool().unwrap().angle_deg, Some(60.0));
    }
}

/// What the person did to the machine since the answer stays.
#[test]
fn undo_keeps_what_came_after() {
    let d = dirs();
    let mut s = session_with(&d, &plain(JINKA));
    let set = s.answer_blade(&garage(), 45.0, None).unwrap();
    let pen = NewTool::Pen {
        name: "Fineliner".into(),
        speed: 5,
        force: 10,
    };
    s.add_tool(&garage(), pen, None).unwrap();
    s.take_blade_back(&garage(), &set).unwrap();
    let m = stored(&d);
    assert_eq!(m.tools.len(), 2);
    let blade = m.blade_tool().unwrap();
    assert_eq!((blade.angle_deg, blade.offset_mm), (None, None));
    assert_eq!(blade.name, "First blade");
}

#[test]
fn an_agent_reads_that_the_blade_is_not_known() {
    let d = dirs();
    let mut s = session_with(&d, &plain(JINKA));
    assert_eq!(known(&mut s), json!(false));
    // Put away is not known either.
    s.leave_blade_question(&garage()).unwrap();
    assert_eq!(known(&mut s), json!(false));
    s.ask_blades_again().unwrap();
    s.answer_blade(&garage(), 45.0, None).unwrap();
    assert_eq!(known(&mut s), json!(true));
    let d = dirs();
    let mut s = session_with(&d, &plain(CAMEO));
    assert_eq!(known(&mut s), Value::Null);
}

#[test]
fn the_bytes_stay_until_a_click() {
    let d = dirs();
    let mut s = session_with(&d, &plain(JINKA));
    with_a_star(&mut s, JINKA);
    let steered = |s: &Session| s.blade_known(s.machines.get(&garage()).unwrap());
    assert_eq!(steered(&s), Some(false));
    // The same machine without a question: the offset is typed in a preset.
    let today = {
        let d = dirs();
        let mut s = session_with(&d, &listed(JINKA, "offset_mm = 0.23\n"));
        with_a_star(&mut s, JINKA);
        bytes(&s)
    };
    assert_eq!(bytes(&s), today);
    s.list_the_blade(&garage()).unwrap();
    assert_eq!(bytes(&s), today, "opened in Machines");
    s.leave_blade_question(&garage()).unwrap();
    assert_eq!(bytes(&s), today, "put away");
    s.ask_blade_again(&garage()).unwrap();
    s.answer_blade(&garage(), 45.0, None).unwrap();
    assert_ne!(bytes(&s), today);
}

#[test]
fn a_pen_is_not_asked_about() {
    let d = dirs();
    let mut s = session_with(&d, &listed(JINKA, ""));
    with_a_star(&mut s, JINKA);
    s.put_tool_in(&garage(), "pen-1-1").unwrap();
    // The page speaks of what is in; the step still cuts with the blade.
    assert!(!asks(&s) && step_asks(&s));
    let step = s.doc().document.job.steps[0].id.0;
    run(&mut s, "steps.set", json!({ "id": step, "tool": "pen" }));
    assert_eq!(s.doc().document.job.steps[0].tool, Tool::Pen);
    assert!(!step_asks(&s));
    assert_eq!(s.blade_of_job(&frozen(&s)), None);
}

#[test]
fn only_the_unknown_one_of_two_blades_is_asked_about() {
    let d = dirs();
    let mut s = session_with(&d, &listed(JINKA, ""));
    with_a_star(&mut s, JINKA);
    let new = NewTool::Blade {
        numbered_cap: false,
        angle_deg: 60.0,
        offset_mm: 0.23,
        name: "60° blade".into(),
    };
    let known = s.add_tool(&garage(), new, None).unwrap();
    assert!(asks(&s) && step_asks(&s));
    // A step with the known one.
    s.doc_mut().document.job.steps[0].tool_id = Some(known.clone());
    assert!(asks(&s) && !step_asks(&s));
    assert_eq!(s.blade_of_job(&frozen(&s)), None);
    s.doc_mut().document.job.steps[0].tool_id = None;
    // The known one goes in, and the other one comes back.
    s.put_tool_in(&garage(), &known).unwrap();
    assert!(!asks(&s) && !step_asks(&s));
    s.put_tool_in(&garage(), FIRST_BLADE).unwrap();
    assert!(asks(&s), "a change of blade is no answer");
    s.answer_blade(&garage(), 45.0, None).unwrap();
    let m = stored(&d);
    assert_eq!(m.tool(FIRST_BLADE).unwrap().offset_mm, Some(0.38));
    assert_eq!(m.tool(&known).unwrap().offset_mm, Some(0.23));
}

#[test]
fn two_windows_answer_once() {
    let d = dirs();
    let mut a = session_with(&d, &plain(JINKA));
    let mut b = again(&d);
    a.answer_blade(&garage(), 45.0, None).unwrap();
    assert!(asks(&b), "it did not look at the file yet");
    let refused = b.answer_blade(&garage(), 60.0, None);
    assert_eq!(refused, Err(ANSWERED.into()));
    assert!(!asks(&b));
    assert_eq!(stored(&d).blade_tool().unwrap().offset_mm, Some(0.38));
}

/// A job that waits was made with the offset of before the answer.
#[test]
fn a_waiting_job_says_that_it_is_older_than_the_answer() {
    let d = dirs();
    let mut s = session_with(&d, &plain(JINKA));
    with_a_star(&mut s, JINKA);
    let job = frozen(&s);
    let name = "Garage".to_string();
    assert_eq!(
        s.blade_of_job(&job),
        Some(BladeOfJob::NotKnown { name, again: false })
    );
    s.answer_blade(&garage(), 45.0, None).unwrap();
    let (was_mm, now_mm) = (0.23, 0.38);
    let older = BladeOfJob::Older { was_mm, now_mm };
    assert_eq!(s.blade_of_job(&job), Some(older));
    assert_eq!(s.blade_of_job(&frozen(&s)), None);
}

/// The notice of a file names what the file was made with, whatever the
/// preset says.
#[test]
fn the_offset_of_a_job_is_the_one_of_its_frozen_step() {
    let d = dirs();
    let mut s = session_with(&d, &plain(FILE));
    with_a_star(&mut s, FILE);
    let mut job = frozen(&s);
    assert_eq!(s.unknown_offset_of_job(&job), Some(0.25));
    job.steps[0].offset_mm = Some(0.31);
    assert_eq!(s.unknown_offset_of_job(&job), Some(0.31));
    s.answer_blade(&garage(), 45.0, None).unwrap();
    assert_eq!(s.unknown_offset_of_job(&job), None);
}

/// Agents read the same words as the person.
#[test]
fn an_agent_reads_what_a_wrong_offset_does() {
    let list = flatcraft_engine::registry::get("machines.list").unwrap();
    let text = list.description();
    assert!(text.contains("With the wrong value small circles do not close."));
    assert!(!text.contains("little tails"));
}

/// A job run again keeps its bytes, so sending it again sets nothing.
#[test]
fn a_repeated_job_says_so_with_its_unknown_blade() {
    let d = dirs();
    let mut s = session_with(&d, &plain(JINKA));
    with_a_star(&mut s, JINKA);
    let mut job = frozen(&s);
    let media = |j: &FrozenJob| {
        let of = j.steps.iter().map(|s| s.result.as_ref());
        of.map(|r| r.map(|r| r.media.clone())).collect()
    };
    job.again = Some(Again {
        of: "18c2f-7".into(),
        unsaved_changes: false,
        then: Then {
            profile: job.profile.clone(),
            media: media(&job),
        },
    });
    let name = "Garage".to_string();
    let said = BladeOfJob::NotKnown { name, again: true };
    assert_eq!(s.blade_of_job(&job), Some(said));
    // It keeps the offset of its first run: no line names the one of now.
    assert_eq!(s.unknown_offset_of_job(&job), None);
    s.answer_blade(&garage(), 45.0, None).unwrap();
    assert_eq!(s.blade_of_job(&job), None);
}

const NOT_KNOWN: &str = "FlatCraft does not know which blade is in your Garage. With the wrong offset small circles do not close. To set it, cancel this job, pick your blade in Machines and send it again.";

/// An agent reads the lines about the blade that the person sees at the
/// start check, in every reply with that check, as they are now.
#[test]
fn an_agent_reads_the_lines_about_the_blade() {
    use flatcraft_engine::unlocked::execute;
    let d = dirs();
    let mut s = session_with(&d, &plain(JINKA));
    with_a_star(&mut s, JINKA);
    let fake = crate::save_file::Fake(Default::default(), None);
    s.use_transports(Box::new(fake));
    s.has_ui = true;
    let s = std::sync::Mutex::new(s);
    let sent = execute(&s, "job.send", json!({}), Origin::Agent).unwrap();
    assert_eq!(sent["state"], "waiting", "{sent}");
    assert_eq!(sent["check"]["info"][0], NOT_KNOWN);
    let id = sent["job_id"].clone();
    let info = || {
        let get = |under_lock: bool| {
            let params = json!({ "id": id });
            if under_lock {
                let mut s = s.lock().unwrap();
                s.execute("jobs.get", params, Origin::Agent).unwrap()
            } else {
                execute(&s, "jobs.get", params, Origin::Agent).unwrap()
            }
        };
        let list = execute(&s, "jobs.list", json!({}), Origin::Agent).unwrap();
        let all = [get(false), get(true), list["queue"][0].clone()];
        let [a, b, c] = all.map(|j| j["check"]["info"].clone());
        assert!(a == b && b == c, "{a} {b} {c}");
        a
    };
    assert_eq!(info()[0], NOT_KNOWN);
    // Said once, however often it is read.
    let lines = info().as_array().unwrap().clone();
    assert_eq!(lines.iter().filter(|l| *l == NOT_KNOWN).count(), 1);
    let answer = |mm| {
        let mut s = s.lock().unwrap();
        s.answer_blade(&garage(), 45.0, mm).unwrap()
    };
    let set = answer(None);
    assert_eq!(
        info()[0],
        "This job was made with a blade offset of 0.23 mm, and your blade has 0.38 mm now. To use that, cancel this job and send it again."
    );
    let left = info().as_array().unwrap().len();
    assert_eq!(left, lines.len(), "one line in place of the other");
    let back = s.lock().unwrap().take_blade_back(&garage(), &set);
    back.unwrap();
    // The same offset as the job has: nothing to say.
    answer(Some(0.23));
    assert_eq!(info().as_array().unwrap().len(), left - 1);
    let gone = execute(&s, "jobs.cancel", json!({ "id": id }), Origin::Agent).unwrap();
    assert!(gone["check"].is_null(), "{gone}");
}

#[test]
fn the_simulator_does_not_ask() {
    let d = dirs();
    let mut s = session_with(&d, &plain(JINKA));
    with_a_star(&mut s, JINKA);
    let sim = s.profiles.plotter(&format!("simulator:{JINKA}")).unwrap();
    let step = s.doc().document.job.steps[0].clone();
    assert!(s.blade_question_of_step(&step, &sim, None).is_none());
}

fn named(id: &str) -> PickedBlade {
    PickedBlade::Named(id.into())
}

/// A blade picked by name answers: its name, its angle and its offset.
#[test]
fn a_blade_picked_by_name_is_the_answer() {
    let d = dirs();
    let mut s = session_with(&d, &plain(JINKA));
    let before = file(&d);
    let set = s.pick_blade(&garage(), &named("roland-zec-u3050")).unwrap();
    assert_eq!((set.angle_deg, set.offset_mm), (Some(60.0), 0.5));
    assert_eq!(set.named.as_deref(), Some("Roland ZEC-U3050"));
    assert!(!asks(&s) && known(&mut s) == json!(true));
    let blade = stored(&d).tools[0].clone();
    assert_eq!(blade.name, "Roland ZEC-U3050");
    assert_eq!((blade.angle_deg, blade.offset_mm), (Some(60.0), Some(0.5)));
    s.take_blade_back(&garage(), &set).unwrap();
    assert_eq!(file(&d), before);
    assert!(asks(&s));
    // Its maker says no angle: then nobody does.
    s.pick_blade(&garage(), &named("graphtec-cb09")).unwrap();
    let blade = stored(&d).tools[0].clone();
    assert_eq!((blade.angle_deg, blade.offset_mm), (None, Some(0.45)));
    assert!(!asks(&s));
    assert_eq!(
        s.pick_blade(&garage(), &PickedBlade::Angle(45.0))
            .unwrap_err(),
        ANSWERED
    );
}

/// A written file closes the question. The blade can still be picked, and
/// the Undo does not ask again.
#[test]
fn a_blade_is_picked_after_the_question_was_put_away() {
    let d = dirs();
    let mut s = session_with(&d, &plain(JINKA));
    s.leave_blade_question(&garage()).unwrap();
    let before = file(&d);
    for picked in [PickedBlade::Angle(45.0), named("siser-45")] {
        let set = s.pick_blade(&garage(), &picked).unwrap();
        assert_eq!(known(&mut s), json!(true));
        s.take_blade_back(&garage(), &set).unwrap();
        assert_eq!(file(&d), before, "{picked:?}");
        assert!(!asks(&s));
    }
    assert!(s.pick_blade(&garage(), &named("no-such-blade")).is_err());
    // Not one that is no blade to pick by name.
    assert!(s.pick_blade(&garage(), &named("blade-45")).is_err());
    assert_eq!(file(&d), before);
}

/// The person's own name for a blade stays.
#[test]
fn a_picked_blade_keeps_a_name_of_the_person() {
    let d = dirs();
    let mut s = session_with(&d, &listed(JINKA, ""));
    let called = ToolChange::Name("Old faithful".into());
    s.change_tool(&garage(), FIRST_BLADE, called).unwrap();
    s.pick_blade(&garage(), &named("gcc-green-cap")).unwrap();
    let blade = stored(&d).tools[0].clone();
    assert_eq!(blade.name, "Old faithful");
    assert_eq!(blade.offset_mm, Some(0.5));
}

/// The tool has the name, the angle and the offset, and no link to the blade
/// files: a later FlatCraft can change or drop the entry.
#[test]
fn a_tool_by_name_stays_when_its_entry_goes() {
    let d = dirs();
    let mut s = session_with(&d, &plain(JINKA));
    let new = NewTool::Named {
        blade: "summa-391-358".into(),
        offset_mm: 0.9,
        numbered_cap: false,
        name: "Summa 391-358".into(),
    };
    let id = s.add_tool(&garage(), new.clone(), None).unwrap();
    let text = file(&d);
    let mut s = again(&d);
    let mut db = (*flatcraft_materials::Database::shipped()).clone();
    assert!(db.blades.remove("summa-391-358").is_some());
    let own = s.materials.data.own.clone();
    let db = vec![std::sync::Arc::new(db)];
    s.replace_materials(flatcraft_materials::Materials::new(db, own));
    let tool = s
        .machines
        .get(&garage())
        .unwrap()
        .tool(&id)
        .unwrap()
        .clone();
    assert_eq!(tool.name, "Summa 391-358");
    assert_eq!((tool.angle_deg, tool.offset_mm), (Some(55.0), Some(0.9)));
    assert_eq!(file(&d), text);
    // An older FlatCraft knows every field of it.
    let table: toml::Table = toml::from_str(&text).unwrap();
    let machine = &table["machine"][0]["tools"];
    let tools = machine.as_array().unwrap();
    let keys: Vec<&String> = tools.last().unwrap().as_table().unwrap().keys().collect();
    for key in keys {
        let known = [
            "id",
            "kind",
            "name",
            "angle_deg",
            "offset_mm",
            "new_blade_at",
        ];
        assert!(known.contains(&key.as_str()), "{key}");
    }
    // The entry is gone: adding it says so.
    let (_, why) = s.new_tool_problem(&garage(), &new, None).unwrap();
    assert!(why.contains("not on the list of blades any more"), "{why}");
}

/// 0.9 and 1.5 are sizes of blades on a Silhouette, and nowhere else.
#[test]
fn the_size_of_a_blade_is_no_offset_on_a_silhouette() {
    let d = dirs();
    own_preset(&d, CAMEO, &host(0.45));
    let s = session_with(&d, &plain("mine"));
    let of = |id: &str, mm| half_of_blade_size(&s.profiles.plotter(id).unwrap(), mm);
    assert_eq!((of("mine", 0.9), of("mine", 1.5)), (Some(0.45), Some(0.75)));
    for mm in [0.45, 0.75, 0.85, 1.0] {
        assert_eq!(of("mine", mm), None, "{mm}");
    }
    // It corrects the corners itself, and a Roland blade can have 1.0.
    for id in [CAMEO, JINKA, VEVOR, FILE] {
        for mm in [0.9, 1.0, 1.5] {
            assert_eq!(of(id, mm), None, "{id} {mm}");
        }
    }
}

/// A blade picked by name really has it.
#[test]
fn a_summa_blade_with_0_9_is_no_size() {
    let d = dirs();
    own_preset(&d, CAMEO, &host(0.45));
    let mut s = session_with(&d, &plain("mine"));
    let blade = |blade: &str, offset_mm: f64, name: &str| NewTool::Named {
        blade: blade.into(),
        offset_mm,
        numbered_cap: false,
        name: name.into(),
    };
    let mut add = |new| s.add_tool(&garage(), new, None).unwrap();
    let summa = add(blade("summa-391-358", 0.9, "Summa 391-358"));
    let typed = add(blade("graphtec-cb09", 0.9, "Graphtec CB09"));
    assert_eq!(s.half_for_tool(&garage(), &summa), None);
    assert_eq!(s.half_for_tool(&garage(), &typed), Some(0.45));
}

/// "Add tool..." does not ask for the angle of a blade that was picked by its
/// name, also when its maker says none.
#[test]
fn a_blade_picked_by_name_is_not_asked_for_its_angle() {
    let new = || NewTool::Blade {
        angle_deg: 60.0,
        offset_mm: 0.23,
        numbered_cap: false,
        name: "Second".into(),
    };
    let there = |text: &str, pick: Option<&str>| {
        let d = dirs();
        let mut s = session_with(&d, text);
        if let Some(id) = pick {
            s.pick_blade(&garage(), &named(id)).unwrap();
        }
        s.add_tool(&garage(), new(), Some(45.0)).unwrap();
        stored(&d).tools[0].angle_deg
    };
    assert_eq!(there(&plain(JINKA), Some("graphtec-cb09")), None);
    // One FlatCraft named itself says nothing, with an own offset too.
    assert_eq!(there(&plain(JINKA), None), Some(45.0));
    let own = listed(JINKA, "offset_mm = 0.31\n");
    assert_eq!(there(&own, None), Some(45.0));
}

/// A job cuts with the offset of the blade that was picked by name, and with
/// two of them each step has its own.
#[test]
fn a_job_has_the_offset_of_each_named_blade() {
    let d = dirs();
    let mut s = session_with(&d, &plain(JINKA));
    with_a_star(&mut s, JINKA);
    let before = bytes(&s);
    s.pick_blade(&garage(), &named("roland-zec-u3050")).unwrap();
    let job = frozen(&s);
    assert_eq!(job.steps[0].offset_mm, Some(0.5));
    let sent = bytes(&s);
    assert_ne!(sent, before);
    // The same bytes as with the offset typed by hand.
    let d = dirs();
    let mut by_hand = session_with(&d, &listed(JINKA, "offset_mm = 0.5\n"));
    with_a_star(&mut by_hand, JINKA);
    assert_eq!(sent, bytes(&by_hand));

    let two = |blades: [NewTool; 2]| {
        let d = dirs();
        let mut s = session_with(&d, &plain(JINKA));
        with_a_star(&mut s, JINKA);
        let [a, b] = blades.map(|new| s.add_tool(&garage(), new, None).unwrap());
        let first = s.doc().document.job.steps[0].id.0;
        run(&mut s, "steps.set", json!({ "id": first, "tool_id": a }));
        let star = import_svg(&mut s, "second", include_str!("../fixtures/star.svg"));
        let to = json!({ "ids": [star], "x_mm": 120.0, "y_mm": 20.0 });
        run(&mut s, "object.move", to);
        let second = run(&mut s, "steps.add", json!({ "tool": "blade" }))["id"].clone();
        let values = json!({ "id": second, "tool_id": b, "speed": 5, "force": 10, "passes": 1 });
        run(&mut s, "steps.set", values);
        let onto = json!({ "ids": [star], "step": second });
        run(&mut s, "object.set_step", onto);
        let steps = frozen(&s).steps;
        let of = |s: &flatcraft_engine::jobs::FrozenStep| {
            let sent = s.result.as_ref().unwrap().job.bytes.clone();
            (s.offset_mm, sent)
        };
        steps.iter().map(of).collect::<Vec<_>>()
    };
    let by_name = |id: &str, offset_mm: f64, name: &str| NewTool::Named {
        blade: id.into(),
        offset_mm,
        numbered_cap: false,
        name: name.into(),
    };
    let typed = |offset_mm: f64, name: &str| NewTool::Blade {
        angle_deg: 60.0,
        offset_mm,
        numbered_cap: false,
        name: name.into(),
    };
    let cuts = two([
        by_name("roland-zec-u3050", 0.5, "Roland ZEC-U3050"),
        by_name("graphtec-cb09", 0.45, "Graphtec CB09"),
    ]);
    let offsets: Vec<_> = cuts.iter().map(|c| c.0).collect();
    assert_eq!(offsets, [Some(0.5), Some(0.45)]);
    assert_eq!(cuts, two([typed(0.5, "A"), typed(0.45, "B")]));
    let turned = two([typed(0.45, "A"), typed(0.5, "B")]);
    assert!(cuts[0].1 != turned[0].1 && cuts[1].1 != turned[1].1);
}
