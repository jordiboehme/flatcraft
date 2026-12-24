//! The tools of a machine: the blades and pens of its list, which one is
//! in, and what the machines file keeps of them.

use crate::common;

use std::path::Path;

use common::{Dirs, dirs, session};
use flatcraft_device::ProfileStore;
use flatcraft_engine::Preferences;
use flatcraft_engine::machine_tools::{FIRST_BLADE, MachineTool, NewTool, ToolChange};
use flatcraft_engine::machines::{FILE_NAME, Machine, MachineId, Machines};
use flatcraft_engine::session::Session;

const RATCHET: &str = "silhouette-ratchet";
const CAMEO: &str = "silhouette-cameo-2";
const JINKA: &str = "jinka-xl-pro-721";
const MARK: &str = "2026-12-03T10:00:00Z";

/// The machines file as 0.4.0 writes it: a Cameo 2 with its blade and the
/// day it was new, and a Jinka.
const FILE_0_4_0: &str = r#"[[machine]]
id = "m-00000000000000c2"
name = "Kitchen"
profile_id = "silhouette-cameo-2"
blade = "silhouette-ratchet"
new_blade_at = "2026-12-03T10:00:00Z"
serial = "C2-1"

[machine.remembered]
last_used = "2026-12-04T10:00:00Z"
blade = "silhouette-ratchet"

[[machine]]
id = "m-0000000000000721"
name = "Garage"
profile_id = "jinka-xl-pro-721"
new_blade_at = "2026-12-03T10:00:00Z"

[machine.remembered]
"#;

fn cameo() -> MachineId {
    MachineId("m-00000000000000c2".into())
}

fn jinka() -> MachineId {
    MachineId("m-0000000000000721".into())
}

/// A session on a config dir with the machines file `text`.
fn session_with(d: &Dirs, text: &str) -> Session {
    session(d);
    std::fs::write(d.config.path().join(FILE_NAME), text).unwrap();
    again(d)
}

/// Another FlatCraft on the same config dir.
fn again(d: &Dirs) -> Session {
    let dir = d.config.path().to_path_buf();
    let profiles = ProfileStore::load(&dir).unwrap();
    Session::new(profiles, Preferences::default(), false, dir)
}

fn ready(d: &Dirs) -> Session {
    session_with(d, FILE_0_4_0)
}

fn file(dir: &Path) -> String {
    std::fs::read_to_string(dir.join(FILE_NAME)).unwrap()
}

/// The machine as the file has it.
fn stored(d: &Dirs, id: &MachineId) -> Machine {
    let all = Machines::read(d.config.path()).unwrap();
    all.get(id).unwrap().clone()
}

fn blade(angle_deg: f64, offset_mm: f64, name: &str) -> NewTool {
    NewTool::Blade {
        angle_deg,
        offset_mm,
        name: name.into(),
    }
}

fn pen(name: &str) -> NewTool {
    NewTool::Pen {
        name: name.into(),
        speed: 5,
        force: 10,
    }
}

fn ids(m: &Machine) -> Vec<&str> {
    m.tools.iter().map(|t| t.id.as_str()).collect()
}

/// The id of the tool that is in.
fn in_it(m: &Machine) -> &str {
    &m.tool_in().unwrap().id
}

#[test]
fn a_machine_without_tools_is_written_as_before() {
    let d = dirs();
    let s = ready(&d);
    let m = s.machines.get(&cameo()).unwrap();
    assert_eq!(m.blade.as_deref(), Some(RATCHET));
    assert_eq!(m.new_blade_mark(), Some(MARK));
    assert!(m.tools.is_empty() && m.pen_in.is_none() && m.tool_in().is_none());
    s.machines.save(d.config.path()).unwrap();
    assert_eq!(file(d.config.path()), FILE_0_4_0);
}

/// 0.1.0 knew no serial and no marks.
#[test]
fn a_machines_file_of_0_1_0_loads_and_takes_a_tool() {
    let d = dirs();
    let text = "[[machine]]\nid = \"m-1\"\nname = \"File Output\"\nprofile_id = \"file-output-gpgl-cameo2\"\n\n[machine.save_to]\nmode = \"remember\"\n\n[machine.remembered]\n";
    let mut s = session_with(&d, text);
    s.machines.save(d.config.path()).unwrap();
    assert_eq!(file(d.config.path()), text);
    let m = MachineId("m-1".into());
    let pen = s.add_tool(&m, pen("Fineliner"), None).unwrap();
    assert_eq!(ids(&stored(&d, &m)), [RATCHET, &pen]);
}

#[test]
fn the_first_added_tool_brings_the_blade_that_is_there() {
    let d = dirs();
    let mut s = ready(&d);
    for (m, first) in [(cameo(), RATCHET), (jinka(), FIRST_BLADE)] {
        let pen = s.add_tool(&m, pen("Fineliner 0.4"), None).unwrap();
        let got = stored(&d, &m);
        assert_eq!(s.machines.get(&m), Some(&got));
        assert_eq!(ids(&got), [first, &pen]);
        let [blade, pen] = &got.tools[..] else {
            panic!("{got:?}")
        };
        assert!(blade.is_blade() && pen.is_pen());
        assert_eq!((blade.offset_mm, blade.angle_deg), (None, None));
        assert_eq!(blade.new_blade_at.as_deref(), Some(MARK));
        assert_eq!(got.new_blade_at, None, "the blade has it now");
        assert_eq!(got.new_blade_mark(), Some(MARK));
        assert_eq!((pen.speed, pen.force), (Some(5), Some(10)));
        assert_eq!(pen.name, "Fineliner 0.4");
        // The second tool brings nothing.
        s.add_tool(&m, blade_60(), None).unwrap();
        assert_eq!(stored(&d, &m).tools.len(), 3);
    }
    assert_eq!(s.machine_blade(&cameo()).as_deref(), Some(RATCHET));
}

fn blade_60() -> NewTool {
    blade(60.0, 0.23, "60° blade")
}

#[test]
fn a_first_blade_gets_its_angle_only_when_told() {
    for (m, unknown) in [(cameo(), "Ratchet blade"), (jinka(), "First blade")] {
        for (angle, name) in [(Some(45.0), "45° blade"), (None, unknown)] {
            let d = dirs();
            let mut s = ready(&d);
            s.add_tool(&m, blade_60(), angle).unwrap();
            let first = &stored(&d, &m).tools[0];
            assert_eq!((first.name.as_str(), first.angle_deg), (name, angle));
            assert_eq!(first.offset_mm, None, "it follows the preset");
        }
    }
}

#[test]
fn blade_ids_go_by_angle() {
    let d = dirs();
    let mut s = ready(&d);
    let mut add = |deg, name: &str| s.add_tool(&jinka(), blade(deg, 0.3, name), None).unwrap();
    assert_eq!(add(60.0, "A"), "blade-60");
    assert_eq!(add(60.0, "B"), "blade-60-2");
    assert_eq!(add(52.5, "C"), "blade-52.5");
    // A pen's id is never used again: a project could mean the old pen.
    let one = s.add_tool(&jinka(), pen("P"), None).unwrap();
    s.remove_tool(&jinka(), &one).unwrap();
    assert_ne!(s.add_tool(&jinka(), pen("P"), None).unwrap(), one);
}

#[test]
fn a_new_tool_is_not_in_the_machine() {
    let d = dirs();
    let mut s = ready(&d);
    for (m, was, first) in [
        (cameo(), Some(RATCHET), RATCHET),
        (jinka(), None, FIRST_BLADE),
    ] {
        for new in [blade_60(), pen("Fineliner")] {
            s.add_tool(&m, new, None).unwrap();
            let got = stored(&d, &m);
            assert_eq!((got.blade.as_deref(), &got.pen_in), (was, &None));
            assert_eq!(in_it(&got), first);
        }
    }
}

#[test]
fn only_one_tool_is_in() {
    let d = dirs();
    let mut s = ready(&d);
    let m = jinka();
    let sixty = s.add_tool(&m, blade_60(), None).unwrap();
    let pen = s.add_tool(&m, pen("Fineliner"), None).unwrap();
    s.put_tool_in(&m, &sixty).unwrap();
    assert_eq!(in_it(&stored(&d, &m)), sixty);
    s.put_tool_in(&m, &pen).unwrap();
    let got = stored(&d, &m);
    assert_eq!(got.blade.as_deref(), Some(&*sixty), "last in");
    assert_eq!(got.pen_in.as_deref(), Some(&*pen));
    assert_eq!(in_it(&got), pen);
    s.put_tool_in(&m, FIRST_BLADE).unwrap();
    let got = stored(&d, &m);
    assert_eq!((in_it(&got), &got.pen_in), (FIRST_BLADE, &None));
    assert!(s.put_tool_in(&m, "blade-45").is_err());
    assert_eq!(stored(&d, &m), got);
}

#[test]
fn a_new_blade_mark_goes_to_its_blade() {
    let d = dirs();
    let mut s = ready(&d);
    let m = cameo();
    s.mark_new_blade(&m, Some(RATCHET)).unwrap();
    let day = stored(&d, &m).new_blade_at.unwrap();
    assert_ne!(day, MARK);
    assert!(s.mark_new_blade(&m, Some("blade-60")).is_err());
    let sixty = s.add_tool(&m, blade_60(), None).unwrap();
    let pen = s.add_tool(&m, pen("Fineliner"), None).unwrap();
    s.mark_new_blade(&m, Some(&sixty)).unwrap();
    let got = stored(&d, &m);
    assert_eq!(got.new_blade_mark(), Some(&*day), "the one that is in");
    assert!(got.tool(&sixty).unwrap().new_blade_at.is_some());
    // Without a name it is the blade that was last in, also behind a pen.
    s.put_tool_in(&m, &pen).unwrap();
    s.mark_new_blade(&m, None).unwrap();
    let got = stored(&d, &m);
    assert_ne!(got.new_blade_mark(), Some(&*day));
    assert_eq!(got.new_blade_at, None);
    assert!(s.mark_new_blade(&m, Some(&pen)).is_err());
}

#[test]
fn wrong_values_are_refused() {
    let d = dirs();
    let mut s = ready(&d);
    let m = jinka();
    let new_pen = |name: &str, speed, force| NewTool::Pen {
        name: name.into(),
        speed,
        force,
    };
    let bad = || {
        vec![
            blade(60.0, 0.0, "B"),
            blade(60.0, 2.1, "B"),
            blade(60.0, f64::NAN, "B"),
            blade(0.0, 0.3, "B"),
            blade(f64::NAN, 0.3, "B"),
            blade(60.0, 0.3, "  "),
            new_pen("P", 0, 10),
            new_pen("P", 11, 10),
            new_pen("P", 5, 0),
            new_pen("P", 5, 34),
            new_pen("", 5, 10),
            new_pen("first BLADE", 5, 10),
        ]
    };
    let before = file(d.config.path());
    for new in bad() {
        let why = s.add_tool(&m, new.clone(), None).unwrap_err();
        assert!(!why.is_empty(), "{new:?}");
    }
    assert!(s.add_tool(&m, blade_60(), Some(-1.0)).is_err());
    assert!(
        s.add_tool(&MachineId("m-x".into()), blade_60(), None)
            .is_err()
    );
    assert_eq!(file(d.config.path()), before);

    let sixty = s.add_tool(&m, blade_60(), None).unwrap();
    let pen = s.add_tool(&m, pen("Fineliner"), None).unwrap();
    let before = file(d.config.path());
    for new in bad() {
        s.add_tool(&m, new, None).unwrap_err();
    }
    use ToolChange::{Force, Name, Offset, Speed};
    for (tool, change) in [
        (&sixty, Offset(0.0)),
        (&sixty, Offset(2.1)),
        (&sixty, Offset(f64::NAN)),
        (&sixty, Speed(5)),
        (&sixty, Name(" ".into())),
        (&sixty, Name("FINELINER".into())),
        (&pen, Speed(11)),
        (&pen, Force(0)),
        (&pen, Force(34)),
        (&pen, Offset(0.3)),
        (&"gone".to_string(), Speed(5)),
    ] {
        let why = s.change_tool(&m, tool, change.clone()).unwrap_err();
        assert!(!why.is_empty(), "{change:?}");
    }
    assert_eq!(file(d.config.path()), before);

    // The right ones are stored.
    s.change_tool(&m, &sixty, Offset(2.0)).unwrap();
    s.change_tool(&m, &sixty, Name(" 60° BLADE ".into()))
        .unwrap();
    s.change_tool(&m, FIRST_BLADE, Offset(0.38)).unwrap();
    s.change_tool(&m, &pen, Speed(3)).unwrap();
    s.change_tool(&m, &pen, Force(33)).unwrap();
    let got = stored(&d, &m);
    let tool = |id: &str| got.tool(id).unwrap();
    assert_eq!(tool(&sixty).offset_mm, Some(2.0));
    assert_eq!(tool(&sixty).name, "60° BLADE");
    assert_eq!(tool(FIRST_BLADE).offset_mm, Some(0.38));
    assert_eq!((tool(&pen).speed, tool(&pen).force), (Some(3), Some(33)));
}

#[test]
fn an_export_machine_has_no_tools() {
    let d = dirs();
    let text = FILE_0_4_0.replace(JINKA, "cricut-design-space-svg");
    let mut s = session_with(&d, &text);
    assert!(s.add_tool(&jinka(), pen("Fineliner"), None).is_err());
    assert!(stored(&d, &jinka()).tools.is_empty());
}

#[test]
fn the_last_blade_stays() {
    let d = dirs();
    let mut s = ready(&d);
    let m = jinka();
    let pen = s.add_tool(&m, pen("Fineliner"), None).unwrap();
    assert!(s.remove_tool(&m, FIRST_BLADE).is_err());
    assert_eq!(stored(&d, &m).tools.len(), 2);

    let sixty = s.add_tool(&m, blade_60(), None).unwrap();
    s.add_tool(&m, blade(45.0, 0.38, "45° blade"), None)
        .unwrap();
    s.mark_new_blade(&m, Some(&sixty)).unwrap();
    // The blade that is in, the pen that is in, the first blade, and one
    // that is not in: each comes back as it was.
    for (gone, inside, then) in [
        (sixty.as_str(), sixty.as_str(), FIRST_BLADE),
        (&pen, &pen, FIRST_BLADE),
        (FIRST_BLADE, FIRST_BLADE, &sixty),
        ("blade-45", &sixty, &sixty),
    ] {
        s.put_tool_in(&m, inside).unwrap();
        let before = stored(&d, &m);
        let was = s.remove_tool(&m, gone).unwrap();
        assert_eq!(was.tool.id, gone);
        let after = stored(&d, &m);
        assert!(after.tool(gone).is_none());
        assert_eq!(in_it(&after), then, "without {gone}");
        s.put_tool_back(&m, was).unwrap();
        assert_eq!(stored(&d, &m), before, "{gone} is back");
    }

    // Another tool went in meanwhile: it stays in.
    s.put_tool_in(&m, &sixty).unwrap();
    let was = s.remove_tool(&m, &sixty).unwrap();
    s.put_tool_in(&m, &pen).unwrap();
    s.put_tool_back(&m, was.clone()).unwrap();
    assert_eq!(in_it(&stored(&d, &m)), pen);
    // Back twice, or with its name taken: refused.
    assert!(s.put_tool_back(&m, was).is_err());
    let was = s.remove_tool(&m, &sixty).unwrap();
    s.change_tool(&m, "blade-45", ToolChange::Name("60° Blade".into()))
        .unwrap();
    assert!(s.put_tool_back(&m, was).is_err());
}

#[test]
fn an_unknown_kind_survives() {
    // Its `speed` is no speed of ours, and its table is kept too.
    const ROLLER: &str = r#"
[[machine.tools]]
id = "roller-1"
kind = "roller"
name = "Creaser"
radius_mm = 1.5
speed = 300.5
force = "soft"

[machine.tools.wheel]
teeth = 12
"#;
    let d = dirs();
    let mut s = session_with(&d, &format!("{FILE_0_4_0}{ROLLER}"));
    let m = jinka();
    s.add_tool(&m, blade_60(), None).unwrap();
    let check = |t: &MachineTool| {
        assert_eq!((t.kind.as_str(), t.name.as_str()), ("roller", "Creaser"));
        assert!(!t.is_known());
        assert_eq!(t.rest["radius_mm"].as_float(), Some(1.5));
        assert_eq!(t.rest["speed"].as_float(), Some(300.5));
        assert_eq!(t.rest["force"].as_str(), Some("soft"));
        assert_eq!(t.rest["wheel"]["teeth"].as_integer(), Some(12));
    };
    let got = stored(&d, &m);
    assert_eq!(ids(&got), [FIRST_BLADE, "roller-1", "blade-60"]);
    check(got.tool("roller-1").unwrap());
    assert!(file(d.config.path()).contains("radius_mm = 1.5"));
    // It is never used.
    assert!(s.put_tool_in(&m, "roller-1").is_err());
    let name = ToolChange::Name("Mine".into());
    assert!(s.change_tool(&m, "roller-1", name).is_err());
    assert!(s.remove_tool(&m, "roller-1").is_err());
    check(stored(&d, &m).tool("roller-1").unwrap());

    // A field of a newer FlatCraft on a kind we know stays as well.
    let text = file(d.config.path()).replace("angle_deg = 60.0", "angle_deg = 60.0\ncoated = true");
    std::fs::write(d.config.path().join(FILE_NAME), text).unwrap();
    s.change_tool(&m, "blade-60", ToolChange::Offset(0.3))
        .unwrap();
    let got = stored(&d, &m);
    assert_eq!(
        got.tool("blade-60").unwrap().rest["coated"].as_bool(),
        Some(true)
    );
}

#[test]
fn two_windows_lose_nothing() {
    let d = dirs();
    let mut a = ready(&d);
    let mut b = again(&d);
    let m = cameo();
    let pen = a.add_tool(&m, pen("Fineliner"), None).unwrap();
    let sixty = b.add_tool(&m, blade_60(), None).unwrap();
    assert_eq!(ids(&stored(&d, &m)), [RATCHET, &pen, &sixty]);
    // The name the other window took is taken here too.
    assert!(a.add_tool(&m, blade_60(), None).is_err());
    a.put_tool_in(&m, &pen).unwrap();
    b.change_tool(&m, &sixty, ToolChange::Offset(0.3)).unwrap();
    let got = stored(&d, &m);
    assert_eq!(in_it(&got), pen);
    assert_eq!(got.tool(&sixty).unwrap().offset_mm, Some(0.3));
}

#[test]
fn offsets_are_named_only_with_a_source() {
    let d = dirs();
    let mut s = ready(&d);
    // A copy of the preset is the same plotter.
    let mut copy = s.profiles.plotter(JINKA).unwrap();
    copy.id = "own-jinka".into();
    copy.name = "Own Jinka".into();
    s.profiles.save_user_plotter(&copy, JINKA).unwrap();
    for preset in [
        JINKA,
        "jinka-xl-pro-1351",
        "simulator:jinka-xl-pro-721",
        "own-jinka",
    ] {
        let sixty = s.named_offset(preset, 60.0).unwrap();
        assert_eq!(sixty.offset_mm, 0.23);
        assert_eq!(sixty.source, "From the manual of the Jinka XL Pro.");
        let older = s.named_offset(preset, 45.0).unwrap();
        assert_eq!(older.offset_mm, 0.38);
        assert_eq!(
            older.source,
            "From the manual of the older Jinka XL and JK. Check it with a small test cut."
        );
        assert_eq!(s.named_offset(preset, 52.5), None);
    }
    for deg in [45.0, 60.0] {
        assert_eq!(s.named_offset(CAMEO, deg), None);
        assert_eq!(s.named_offset("no-such-preset", deg), None);
    }
}
