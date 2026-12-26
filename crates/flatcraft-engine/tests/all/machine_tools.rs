//! The tools of a machine: the blades and pens of its list, which one is
//! in, and what the machines file keeps of them.

use crate::common;

use std::collections::BTreeMap;
use std::path::Path;

use common::{Dirs, dirs, run, session};
use flatcraft_device::ProfileStore;
use flatcraft_engine::Preferences;
use flatcraft_engine::machine_tools::{FIRST_BLADE, MachineTool, NewTool, ToolChange, ToolField};
use flatcraft_engine::machines::{FILE_NAME, Machine, MachineId, Machines};
use flatcraft_engine::session::Session;
use serde_json::json;

const RATCHET: &str = "silhouette-ratchet";
const CAMEO: &str = "silhouette-cameo-2";
const JINKA: &str = "jinka-xl-pro-721";
const PAPER: &str = "cardstock-light";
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
        numbered_cap: false,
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

/// An id is never used again: a project or a cut could mean the old tool.
#[test]
fn every_added_blade_has_its_own_id() {
    let d = dirs();
    let mut s = ready(&d);
    let m = jinka();
    let one = s.add_tool(&m, blade(60.0, 0.3, "A"), None).unwrap();
    let two = s.add_tool(&m, blade(60.0, 0.3, "B"), None).unwrap();
    assert_ne!(one, two);
    let was = s.remove_tool(&m, &one).unwrap();
    let three = s.add_tool(&m, blade(60.0, 0.3, "C"), None).unwrap();
    assert!(three != one && three != two);
    // The Undo brings the old one back, with its id.
    s.put_tool_back(&m, was).unwrap();
    assert_eq!(ids(&stored(&d, &m)), [FIRST_BLADE, &one, &two, &three]);
    let pen_1 = s.add_tool(&m, pen("P"), None).unwrap();
    s.remove_tool(&m, &pen_1).unwrap();
    assert_ne!(s.add_tool(&m, pen("P"), None).unwrap(), pen_1);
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
    let forty = s
        .add_tool(&m, blade(45.0, 0.38, "45° blade"), None)
        .unwrap();
    s.mark_new_blade(&m, Some(&sixty)).unwrap();
    // The blade that is in, the pen that is in, the first blade, and one
    // that is not in: each comes back as it was.
    for (gone, inside, then) in [
        (sixty.as_str(), sixty.as_str(), FIRST_BLADE),
        (&pen, &pen, FIRST_BLADE),
        (FIRST_BLADE, FIRST_BLADE, &sixty),
        (&forty, &sixty, &sixty),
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
    s.change_tool(&m, &forty, ToolChange::Name("60° Blade".into()))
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
    let sixty = s.add_tool(&m, blade_60(), None).unwrap();
    let check = |t: &MachineTool| {
        assert_eq!((t.kind.as_str(), t.name.as_str()), ("roller", "Creaser"));
        assert!(!t.is_known());
        assert_eq!(t.rest["radius_mm"].as_float(), Some(1.5));
        assert_eq!(t.rest["speed"].as_float(), Some(300.5));
        assert_eq!(t.rest["force"].as_str(), Some("soft"));
        assert_eq!(t.rest["wheel"]["teeth"].as_integer(), Some(12));
    };
    let got = stored(&d, &m);
    assert_eq!(ids(&got), [FIRST_BLADE, "roller-1", &sixty]);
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
    s.change_tool(&m, &sixty, ToolChange::Offset(0.3)).unwrap();
    let got = stored(&d, &m);
    assert_eq!(
        got.tool(&sixty).unwrap().rest["coated"].as_bool(),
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

    // Each window works on what the other one stored, never on its own
    // older copy.
    let c = a.add_tool(&m, blade(45.0, 0.38, "C"), None).unwrap();
    let was = b.remove_tool(&m, &sixty).unwrap();
    a.mark_new_blade(&m, Some(&c)).unwrap();
    assert!(a.mark_new_blade(&m, Some(&sixty)).is_err(), "it is gone");
    let got = stored(&d, &m);
    assert_eq!(ids(&got), [RATCHET, &pen, &c]);
    let mark = got.tool(&c).unwrap().new_blade_at.clone();
    assert!(mark.is_some());
    a.change_tool(&m, &pen, ToolChange::Speed(3)).unwrap();
    b.put_tool_back(&m, was).unwrap();
    let got = stored(&d, &m);
    assert_eq!(ids(&got), [RATCHET, &pen, &sixty, &c]);
    assert_eq!(got.tool(&c).unwrap().new_blade_at, mark);
    assert_eq!(got.tool(&pen).unwrap().speed, Some(3));
    assert_eq!(got.tool(&sixty).unwrap().offset_mm, Some(0.3));
    let was = a.remove_tool(&m, &pen).unwrap();
    b.mark_new_blade(&m, None).unwrap();
    a.put_tool_back(&m, was).unwrap();
    let got = stored(&d, &m);
    assert_eq!(in_it(&got), pen);
    assert_ne!(got.new_blade_mark(), Some(MARK), "the mark of b stays");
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

/// The fields of every tool of machine `i` in the file, as TOML text.
fn raw_tools(d: &Dirs, i: usize) -> Vec<BTreeMap<String, String>> {
    let all: toml::Table = file(d.config.path()).parse().unwrap();
    let tools = all["machine"][i]["tools"].as_array().unwrap();
    tools.iter().map(|t| raw(t.as_table().unwrap())).collect()
}

fn raw(t: &toml::Table) -> BTreeMap<String, String> {
    t.iter().map(|(k, v)| (k.clone(), v.to_string())).collect()
}

/// The machines of 0.4.0 with one tool of the fields `fields` on the Jinka.
fn with_tool(fields: &str) -> String {
    format!("{FILE_0_4_0}\n[[machine.tools]]\n{fields}\n")
}

/// Loads a file with the tool `fields`, looks at it, changes other things
/// and finds the entry in the file as it was.
fn survives(fields: &str, look: impl Fn(&MachineTool)) {
    let d = dirs();
    let mut s = session_with(&d, &with_tool(fields));
    assert_eq!(s.machines.list.len(), 2, "{fields}");
    assert_eq!(s.machines.get(&cameo()).unwrap().name, "Kitchen");
    look(&s.machines.get(&jinka()).unwrap().tools[0]);
    let was = raw(&fields.parse::<toml::Table>().unwrap());
    s.add_tool(&jinka(), pen("Another"), None).unwrap();
    s.mark_new_blade(&cameo(), None).unwrap();
    let now = raw_tools(&d, 1);
    assert!(now.contains(&was), "{was:?} is not in {now:?}");
    assert!(
        stored(&d, &jinka())
            .tools
            .iter()
            .any(|t| t.name == "Another")
    );
}

#[test]
fn a_damaged_value_counts_as_not_set_and_stays() {
    let blade = "id = \"b\"\nkind = \"blade\"\nname = \"B\"";
    let pen = "id = \"p\"\nkind = \"pen\"\nname = \"P\"";
    for bad in [
        "offset_mm = \"0.23\"",
        "offset_mm = nan",
        "offset_mm = 50",
        "offset_mm = 0.0",
        "angle_deg = 400.0",
        "angle_deg = [45]",
        "new_blade_at = true",
        "new_blade_at = \"new blade, yay\"",
    ] {
        survives(&format!("{blade}\n{bad}"), |t| {
            assert!(t.is_blade(), "{bad}");
            assert_eq!((t.offset_mm, t.angle_deg), (None, None), "{bad}");
            assert_eq!(t.new_blade_at, None, "{bad}");
        });
    }
    for bad in ["speed = 300", "speed = 0", "force = \"hard\"", "force = -1"] {
        survives(&format!("{pen}\n{bad}"), |t| {
            assert!(t.is_pen(), "{bad}");
            assert_eq!((t.speed, t.force), (None, None), "{bad}");
        });
    }
}

#[test]
fn a_damaged_tool_is_kept_and_never_used() {
    for bad in [
        "id = 7\nkind = \"blade\"\nname = \"B\"\noffset_mm = 0.3",
        "id = 7\nkind = \"roller\"\nname = \"R\"",
        "id = \"\"\nkind = \"blade\"\nname = \"B\"",
        "kind = \"pen\"\nname = \"P\"",
        "id = \"x\"\nkind = \"blade\"",
        "id = \"x\"\nkind = \"pen\"\nname = \" \"",
        "id = \"x\"\nkind = \"blade\"\nname = 5",
        "id = \"x\"\nname = \"B\"",
        "id = \"x\"\nkind = 5\nname = \"B\"",
    ] {
        survives(bad, |t| {
            assert!(!t.is_blade() && !t.is_pen() && !t.is_known(), "{bad}");
        });
        let d = dirs();
        let mut s = session_with(&d, &with_tool(bad));
        assert_eq!(s.machines.get(&jinka()).unwrap().tool_in(), None);
        for id in ["", "7", "x"] {
            let m = jinka();
            assert!(s.put_tool_in(&m, id).is_err(), "{bad}");
            let name = ToolChange::Name("N".into());
            assert!(s.change_tool(&m, id, name).is_err(), "{bad}");
            assert!(s.remove_tool(&m, id).is_err(), "{bad}");
            assert!(s.mark_new_blade(&m, Some(id)).is_err(), "{bad}");
        }
    }
}

/// A right value takes the place of the damaged one: never both.
#[test]
fn a_damaged_value_can_be_set_again() {
    let d = dirs();
    let blade = "id = \"b\"\nkind = \"blade\"\nname = \"B\"\noffset_mm = 50\nnew_blade_at = 3\n";
    let pen =
        "\n[[machine.tools]]\nid = \"p\"\nkind = \"pen\"\nname = \"P\"\nspeed = 300\nforce = 0\n";
    let mut s = session_with(&d, &format!("{}{pen}", with_tool(blade)));
    let m = jinka();
    s.change_tool(&m, "b", ToolChange::Offset(0.3)).unwrap();
    s.mark_new_blade(&m, Some("b")).unwrap();
    s.change_tool(&m, "p", ToolChange::Speed(4)).unwrap();
    s.change_tool(&m, "p", ToolChange::Force(9)).unwrap();
    let got = stored(&d, &m);
    let (b, p) = (got.tool("b").unwrap(), got.tool("p").unwrap());
    assert_eq!(b.offset_mm, Some(0.3));
    assert!(b.new_blade_at.is_some());
    assert_eq!((p.speed, p.force), (Some(4), Some(9)));
    assert!(b.rest.is_empty() && p.rest.is_empty());
}

/// The limits of a pen are those of the preset, which the file does not know.
#[test]
fn a_pen_gives_only_values_its_preset_allows() {
    let d = dirs();
    let pen = "id = \"p\"\nkind = \"pen\"\nname = \"P\"\nspeed = 20\nforce = 33";
    let s = session_with(&d, &with_tool(pen));
    let preset = s.profiles.plotter(JINKA).unwrap();
    let pen = s.machines.get(&jinka()).unwrap().tool("p").unwrap();
    assert_eq!(pen.pen_values(&preset), (None, Some(33)));
}

/// 0.4.0 does not know the list and drops it at its next write, but it
/// keeps `blade`. The blade it names is then no blade of the machine.
#[test]
fn a_blade_without_its_list_counts_as_unset() {
    let text = FILE_0_4_0
        .replace(
            "blade = \"silhouette-ratchet\"\nnew_blade_at",
            "blade = \"blade-18f41ef32b938588-2\"\nnew_blade_at",
        )
        .replace(
            "profile_id = \"jinka-xl-pro-721\"\n",
            "profile_id = \"jinka-xl-pro-721\"\nblade = \"blade-18f41ef32b938588-2\"\n",
        );
    assert_eq!(
        text.matches("blade = \"blade-18f41ef32b938588-2\"").count(),
        2
    );
    for (m, first) in [(cameo(), RATCHET), (jinka(), FIRST_BLADE)] {
        for new in [pen("Fineliner"), blade_60()] {
            let d = dirs();
            let mut s = session_with(&d, &text);
            assert_eq!(s.machine_blade(&cameo()).as_deref(), Some(RATCHET));
            assert_ne!(
                s.blade_in(&m).unwrap().id.as_deref(),
                Some("blade-18f41ef32b938588-2")
            );
            let id = s.add_tool(&m, new, None).unwrap();
            let got = stored(&d, &m);
            assert_eq!(ids(&got), [first, &id]);
            assert_eq!((got.blade.as_deref(), in_it(&got)), (None, first));
        }
    }
}

#[test]
fn an_undo_brings_back_no_tool_that_is_gone() {
    let d = dirs();
    let mut a = ready(&d);
    let m = jinka();
    let sixty = a.add_tool(&m, blade_60(), None).unwrap();
    let pen = a.add_tool(&m, pen("Fineliner"), None).unwrap();
    a.put_tool_in(&m, &sixty).unwrap();
    a.put_tool_in(&m, &pen).unwrap();
    let mut b = again(&d);
    let was = a.remove_tool(&m, &pen).unwrap();
    b.remove_tool(&m, &sixty).unwrap();
    a.put_tool_back(&m, was).unwrap();
    let got = stored(&d, &m);
    assert_eq!(in_it(&got), pen);
    assert_eq!(got.blade.as_deref(), Some(FIRST_BLADE));
    a.add_tool(&m, blade_60(), None).unwrap();
    let got = stored(&d, &m);
    assert_eq!(got.blade_tool().unwrap().id, FIRST_BLADE);
}

#[test]
fn a_refused_change_writes_nothing() {
    let d = dirs();
    let text = format!(
        "# My two plotters.\n{}",
        with_tool("id = \"b\"\nkind = \"blade\"\nname = \"B\"")
    );
    let mut s = session_with(&d, &text);
    let m = jinka();
    let before = s.materials.revision;
    assert!(s.add_tool(&m, blade(60.0, 0.0, "C"), None).is_err());
    assert!(s.add_tool(&m, pen("b"), None).is_err());
    assert!(s.change_tool(&m, "b", ToolChange::Offset(9.0)).is_err());
    assert!(s.remove_tool(&m, "b").is_err());
    assert!(s.put_tool_in(&m, "gone").is_err());
    assert!(s.mark_new_blade(&m, Some("gone")).is_err());
    assert_eq!(file(d.config.path()), text);
    assert_eq!(s.materials.revision, before);
    // One that is taken does both.
    s.put_tool_in(&m, "b").unwrap();
    assert!(!file(d.config.path()).contains('#'));
    assert!(s.materials.revision > before);
}

#[test]
fn the_blade_in_the_list_is_the_blade_of_the_job() {
    let d = dirs();
    let mut s = ready(&d);
    let m = cameo();
    let sixty = s.add_tool(&m, blade_60(), None).unwrap();
    assert_eq!(s.machine_blade(&m).as_deref(), Some(RATCHET));
    s.put_tool_in(&m, &sixty).unwrap();
    assert_eq!(s.machine_blade(&m), Some(sixty.clone()));
    let preset = s.profiles.plotter(CAMEO).unwrap();
    assert_eq!(s.blade_for(&preset, Some(&m)), Some(sixty));
}

/// The list keeps `first-blade` when File Output writes another format from
/// now on: there it is the first blade of the machine file.
#[test]
fn the_first_blade_is_that_of_the_new_format() {
    let d = dirs();
    let mut s = session(&d);
    let m = s.machines.file_output(&s.profiles).unwrap().id.clone();
    s.machines.put_profile(&m, "file-output-hpgl");
    s.machines.save(d.config.path()).unwrap();
    s.add_tool(&m, pen("Fineliner"), None).unwrap();
    assert_eq!(in_it(s.machines.get(&m).unwrap()), FIRST_BLADE);
    assert_eq!(s.machine_blade(&m), None);
    let gpgl = "file-output-gpgl-cameo2";
    s.machines.put_profile(&m, gpgl);
    run(&mut s, "job.set_plotter", json!({ "id": gpgl }));
    run(&mut s, "job.set_material", json!({ "id": PAPER }));
    assert_eq!(s.machine_blade(&m).as_deref(), Some(RATCHET));
    let doc = &s.doc().document;
    let cuts = s.resolve_step(doc, doc.job.primary()).unwrap();
    assert_eq!(cuts.source, flatcraft_materials::ValueSource::Suggestion);
    // The tool itself stays the same one.
    assert_eq!(in_it(s.machines.get(&m).unwrap()), FIRST_BLADE);
}

/// A force belongs to the blade that was in when it was typed, also when
/// nothing else happened before the blade was changed.
#[test]
fn another_blade_remembers_the_values_of_the_one_before() {
    let d = dirs();
    let mut s = ready(&d);
    let m = cameo();
    let sixty = s.add_tool(&m, blade_60(), None).unwrap();
    run(&mut s, "job.set_plotter", json!({ "id": CAMEO }));
    run(&mut s, "job.set_material", json!({ "id": PAPER }));
    let force = |s: &Session| s.doc().document.job.steps[0].force;
    run(&mut s, "job.set_overrides", json!({ "force": 19 }));
    s.put_tool_in(&m, &sixty).unwrap();
    run(&mut s, "job.set_overrides", json!({ "force": 5 }));
    s.put_tool_in(&m, RATCHET).unwrap();
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(force(&s), Some(19), "19 was in use with the ratchet blade");
}

/// Window B removes a blade that window A still lists. The refusal shows A
/// what the file has, without writing it.
#[test]
fn a_refusal_shows_what_another_window_changed() {
    let d = dirs();
    let mut a = ready(&d);
    let m = jinka();
    let sixty = a.add_tool(&m, blade_60(), None).unwrap();
    let mut b = again(&d);
    b.remove_tool(&m, &sixty).unwrap();
    // A comment a write would drop.
    let text = format!("# Mine.\n{}", file(d.config.path()));
    std::fs::write(d.config.path().join(FILE_NAME), &text).unwrap();
    let before = a.materials.revision;
    let offset = || ToolChange::Offset(0.3);
    let error = a.change_tool(&m, &sixty, offset()).unwrap_err();
    assert_eq!(error, "That tool is gone.");
    assert_eq!(a.machines, b.machines, "A has the list of the file now");
    assert!(a.materials.revision > before);
    assert_eq!(file(d.config.path()), text, "nothing is written");
    // Nothing new in the file: nothing to work out again.
    let before = a.materials.revision;
    a.change_tool(&m, &sixty, offset()).unwrap_err();
    assert_eq!(a.materials.revision, before);
}

/// The window says different things about the two.
#[test]
fn a_damaged_tool_is_told_apart_from_one_of_a_newer_flatcraft() {
    let d = dirs();
    for (entry, damaged, newer) in [
        ("id = \"r\"\nkind = \"roller\"\nname = \"R\"", false, true),
        ("id = 7\nkind = \"roller\"\nname = \"R\"", true, false),
        ("id = \"b\"\nkind = \"blade\"", true, false),
        ("id = \"b\"\nkind = \"blade\"\nname = \"B\"", false, false),
    ] {
        let s = session_with(&d, &with_tool(entry));
        let t = &s.machines.get(&jinka()).unwrap().tools[0];
        let got = (t.is_damaged(), t.needs_newer(), t.is_known());
        assert_eq!(got, (damaged, newer, !damaged && !newer), "{entry}");
    }
}

/// The question about the blade that is there comes with the first added
/// blade, also when a pen brought that blade into the list.
#[test]
fn the_first_blade_is_named_also_after_a_pen() {
    for (m, unknown) in [(cameo(), "Ratchet blade"), (jinka(), "First blade")] {
        let d = dirs();
        let mut s = ready(&d);
        s.add_tool(&m, pen("Fineliner"), None).unwrap();
        assert!(stored(&d, &m).asks_first_blade());
        assert_eq!(stored(&d, &m).tools[0].name, unknown);
        s.add_tool(&m, blade_60(), Some(45.0)).unwrap();
        let there = &stored(&d, &m).tools[0];
        assert_eq!(there.name, "45° blade");
        assert_eq!((there.angle_deg, there.offset_mm), (Some(45.0), None));
        assert!(!stored(&d, &m).asks_first_blade(), "asked once");
        // A later angle of that blade changes nothing.
        s.add_tool(&m, blade(30.0, 0.2, "30° blade"), Some(60.0))
            .unwrap();
        assert_eq!(stored(&d, &m).tools[0].angle_deg, Some(45.0));
    }
    // A name the person typed stays.
    let d = dirs();
    let mut s = ready(&d);
    let m = cameo();
    s.add_tool(&m, pen("Fineliner"), None).unwrap();
    s.change_tool(&m, RATCHET, ToolChange::Name("Old one".into()))
        .unwrap();
    s.add_tool(&m, blade_60(), Some(45.0)).unwrap();
    let there = &stored(&d, &m).tools[0];
    assert_eq!(
        (there.name.as_str(), there.angle_deg),
        ("Old one", Some(45.0))
    );
}

/// What a dialog asks before it adds: the same rules, nothing written.
#[test]
fn a_new_tool_is_checked_without_adding_it() {
    let d = dirs();
    let mut s = ready(&d);
    let m = cameo();
    s.add_tool(&m, blade_60(), None).unwrap();
    let before = file(d.config.path());
    let problem = |s: &Session, new: NewTool, first| s.new_tool_problem(&m, &new, first);
    assert_eq!(problem(&s, blade(45.0, 0.3, "45° blade"), None), None);
    assert_eq!(
        problem(&s, blade(60.0, 0.3, "60° blade"), None),
        Some((
            ToolField::Name,
            "Another tool is already called 60° blade.".into()
        ))
    );
    assert_eq!(
        problem(&s, blade(95.0, 0.3, "A"), None).map(|p| p.0),
        Some(ToolField::Angle)
    );
    assert_eq!(
        problem(&s, blade(45.0, 0.0, "A"), None).map(|p| p.0),
        Some(ToolField::Offset)
    );
    let fast = NewTool::Pen {
        name: "P".into(),
        speed: 40,
        force: 99,
    };
    assert_eq!(problem(&s, fast, None).map(|p| p.0), Some(ToolField::Speed));
    assert_eq!(file(d.config.path()), before);
    assert_eq!(s.free_tool_name(&m, "60° blade", true, None), "60° blade 2");
    assert_eq!(s.free_tool_name(&m, "Pen", false, None), "Pen");
    // The blade that is there takes its name first.
    let j = jinka();
    assert_eq!(
        s.free_tool_name(&j, "60° blade", true, Some(60.0)),
        "60° blade 2"
    );
    assert_eq!(
        s.free_tool_name(&j, "First blade", false, None),
        "First blade 2"
    );
}

#[test]
fn a_preset_offset_is_unused_only_when_every_blade_has_its_own() {
    let d = dirs();
    let mut s = ready(&d);
    let m = cameo();
    assert!(!s.preset_offset_unused(CAMEO));
    s.add_tool(&m, blade_60(), None).unwrap();
    assert!(!s.preset_offset_unused(CAMEO), "the first blade follows it");
    s.change_tool(&m, RATCHET, ToolChange::Offset(0.4)).unwrap();
    assert!(s.preset_offset_unused(CAMEO));
    assert!(!s.preset_offset_unused(JINKA), "the Jinka has no list");
    assert!(
        !s.preset_offset_unused("silhouette-cameo"),
        "no machine on it"
    );
}

/// Once the blade that was there is on the list, only the first added
/// blade asks for its angle: one that comes with a pen is ignored.
#[test]
fn a_later_pen_takes_no_angle_of_the_blade_there() {
    let d = dirs();
    let mut s = ready(&d);
    let m = cameo();
    s.add_tool(&m, pen("Fineliner"), None).unwrap();
    s.add_tool(&m, pen("Brush"), Some(60.0)).unwrap();
    let there = &stored(&d, &m).tools[0];
    assert_eq!(
        (there.name.as_str(), there.angle_deg),
        ("Ratchet blade", None)
    );
}

/// A change that could not be written is not in the session either.
#[test]
fn a_change_that_is_not_saved_leaves_no_trace() {
    let d = dirs();
    let mut s = ready(&d);
    let m = cameo();
    let sixty = s.add_tool(&m, blade_60(), None).unwrap();
    let before = s.machines.clone();
    std::fs::write(d.config.path().join(FILE_NAME), "garbage [").unwrap();
    let unsaved =
        |why: String| assert!(why.starts_with("The machines could not be saved"), "{why}");
    unsaved(s.add_tool(&m, pen("Fineliner"), None).unwrap_err());
    unsaved(s.remove_tool(&m, &sixty).unwrap_err());
    unsaved(s.put_tool_in(&m, &sixty).unwrap_err());
    unsaved(
        s.change_tool(&m, &sixty, ToolChange::Offset(0.3))
            .unwrap_err(),
    );
    assert_eq!(s.machines, before);
}
