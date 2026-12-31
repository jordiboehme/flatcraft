//! Which designs of the cut list can be cut together, and what the others
//! are told.

use crate::common;

use common::{Dirs, dirs, own_type, run, session};
use flatcraft_core::document::{
    CutStrategy, JobSettings, Mirror, Step, StepColour, Tool, ToolLike, WeedLines, WeedSettings,
};
use flatcraft_device::{PresetInfo, ProfileStore};
use flatcraft_engine::Preferences;
use flatcraft_engine::cut_list::fits::{self, NO_MACHINE};
use flatcraft_engine::cut_list::{Entry, store, take};
use flatcraft_engine::cutlog;
use flatcraft_engine::machine_tools::NewTool;
use flatcraft_engine::machines::MachineId;
use flatcraft_engine::mirror::MirrorFacts;
use flatcraft_engine::session::Session;
use serde_json::json;

const CAMEO: &str = "silhouette-cameo-2";
const VINYL: &str = "adhesive-vinyl-permanent";
const PAPER: &str = "copy-paper";
const IRON_ON: &str = "heat-transfer-vinyl";
const OWN: &str = "own-sparkle-0001";

fn add_machine(s: &mut Session, preset: &str, name: &str) -> MachineId {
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

fn square(s: &mut Session, x: f64) -> u64 {
    let square = json!({ "kind": "rectangle", "center_mm": [x, 40.0],
        "settings": { "width_mm": 20, "height_mm": 20 } });
    run(s, "object.add_basic_shape", square)["id"]
        .as_u64()
        .unwrap()
}

/// A design on the roll of the Cameo 2 "Kitchen".
fn ready(d: &Dirs) -> (Session, MachineId) {
    let mut s = session(d);
    let kitchen = add_machine(&mut s, CAMEO, "Kitchen");
    s.machines.save(d.config.path()).unwrap();
    run(&mut s, "job.set_plotter", json!({ "id": CAMEO }));
    run(&mut s, "job.set_media", json!({ "id": "no-mat" }));
    run(&mut s, "job.set_material", json!({ "id": VINYL }));
    square(&mut s, 40.0);
    (s, kitchen)
}

/// The open design as it goes on the list for `machine`.
fn entry(s: &Session, machine: &MachineId) -> Entry {
    let taken = take::snapshot(s, s.doc().id(), None, Some(&machine.0)).unwrap();
    taken.finish().unwrap().0
}

/// The open design with a second step.
fn two_steps(s: &mut Session, machine: &MachineId) -> Entry {
    let step = run(s, "steps.add", json!({}))["id"].clone();
    let id = square(s, 90.0);
    run(s, "object.set_step", json!({ "ids": [id], "step": step }));
    let e = entry(s, machine);
    assert_eq!(e.job.steps.len(), 2);
    e
}

fn with(e: &Entry, change: impl FnOnce(&mut JobSettings)) -> Entry {
    let mut e = e.clone();
    change(&mut e.job);
    e
}

fn step(e: &Entry, change: impl FnOnce(&mut Step)) -> Entry {
    with(e, |job| change(job.steps.last_mut().unwrap()))
}

/// What the row of `other` says while `first` is the first ticked one.
fn says(s: &Session, first: &Entry, other: &Entry) -> Option<String> {
    let facts = |e| fits::facts(s, e).unwrap_or_else(|why| panic!("dimmed by itself: {why}"));
    fits::differs(&facts(first), &facts(other))
}

fn dimmed(s: &Session, e: &Entry) -> String {
    fits::facts(s, e).expect_err("not dimmed")
}

fn material(s: &Session, step: &mut Step, id: &str) {
    let m = s.materials.data.material_ref(id).unwrap();
    step.material_id = id.into();
    step.material_type.clone_from(&m.type_id);
    step.material_name = m.display_name();
}

fn blade(s: &mut Session, m: &MachineId, name: &str) -> String {
    let new = NewTool::Blade {
        angle_deg: 60.0,
        offset_mm: 0.4,
        numbered_cap: false,
        name: name.into(),
    };
    s.add_tool(m, new, None).unwrap()
}

#[test]
fn every_setting_that_must_match_says_what_differs() {
    let d = dirs();
    let (mut s, kitchen) = ready(&d);
    let garage = add_machine(&mut s, CAMEO, "Garage");
    s.machines.save(d.config.path()).unwrap();
    let deep = blade(&mut s, &kitchen, "Deep blade");
    let base = entry(&s, &kitchen);
    let base = step(&base, |st| {
        (st.speed, st.force, st.passes) = (Some(5), Some(10), Some(1));
        st.blade_setting = Some(2);
    });
    assert_eq!(says(&s, &base, &base), None);

    let other = Entry {
        machine: Some(garage),
        ..base.clone()
    };
    let mat = |id: &str| {
        let id = id.to_string();
        with(&base, |job| job.media_id = id)
    };
    let weed = |w: WeedSettings| step(&base, |st| st.weed = w);
    let boxed = WeedSettings {
        weed_box: true,
        ..WeedSettings::default()
    };
    let lined = WeedSettings {
        lines: WeedLines::Horizontal,
        ..WeedSettings::default()
    };
    let off = with(&base, |job| job.start_at_origin = false);
    for (first, other, text) in [
        (&base, other, "Other machine: Garage."),
        (&base, mat("mat-12x24"), "Other mat: Mat 12x24."),
        (
            &base,
            with(&base, |job| job.roll_width_mm = Some(200.0)),
            "Other roll width: 200 mm instead of 304.8 mm.",
        ),
        (
            &base,
            with(&base, |job| {
                (job.mirror, job.mirror_for_plain) = (Some(Mirror::Layout), true);
            }),
            "Other mirror: Whole layout instead of Off.",
        ),
        (
            &base,
            with(&base, |job| {
                (job.mirror, job.mirror_for_plain) = (Some(Mirror::EachGroup), true);
            }),
            "Other mirror: Each group in place instead of Off.",
        ),
        (
            &base,
            off.clone(),
            "Start at the origin is off instead of on.",
        ),
        (
            &base,
            with(&base, |job| job.start_gap_mm = Some(12.5)),
            "Other distance from the edge: 12.5 mm instead of 5 mm.",
        ),
        (
            &base,
            step(&base, |st| st.tool_id = Some(deep.clone())),
            "Other tool: Deep blade.",
        ),
        (
            &base,
            step(&base, |st| st.tool = Tool::Pen),
            "Other tool: Pen.",
        ),
        (
            &base,
            step(&base, |st| material(&s, st, PAPER)),
            "Other material: Copy paper.",
        ),
        (
            &base,
            step(&base, |st| st.speed = Some(8)),
            "Other speed: 8 instead of 5.",
        ),
        (
            &base,
            step(&base, |st| st.force = Some(11)),
            "Other force: 11 instead of 10.",
        ),
        (
            &base,
            step(&base, |st| st.passes = Some(2)),
            "Other passes: 2 instead of 1.",
        ),
        (
            &base,
            step(&base, |st| st.blade_setting = Some(3)),
            "Other blade setting: 3 instead of 2.",
        ),
        (
            &base,
            step(&base, |st| st.strategy = CutStrategy::OutlinesLast),
            "Other strategy: Outlines last instead of Quality.",
        ),
        (&base, weed(boxed), "Weed box is on instead of off."),
        (
            &base,
            weed(lined),
            "Other weed lines: Horizontal instead of Off.",
        ),
        (
            &weed(boxed),
            weed(WeedSettings {
                margin_mm: 4.5,
                ..boxed
            }),
            "Other box margin: 4.5 mm instead of 3 mm.",
        ),
        (
            &weed(boxed),
            weed(WeedSettings {
                per_object: true,
                ..boxed
            }),
            "One box per object is on instead of off.",
        ),
        (
            &weed(lined),
            weed(WeedSettings {
                spacing_mm: 30.0,
                ..lined
            }),
            "Other line spacing: 30 mm instead of 20 mm.",
        ),
    ] {
        assert_eq!(says(&s, first, &other).as_deref(), Some(text));
        assert!(says(&s, &other, first).is_some(), "the other way: {text}");
    }

    // Several things at once: the first in the order of the list.
    let much = step(&off, |st| (st.speed, st.force) = (Some(8), Some(11)));
    assert_eq!(
        says(&s, &base, &much).unwrap(),
        "Start at the origin is off instead of on."
    );
}

#[test]
fn the_steps_say_their_name() {
    let d = dirs();
    let (mut s, kitchen) = ready(&d);
    let one = entry(&s, &kitchen);
    let two = two_steps(&mut s, &kitchen);
    assert_eq!(
        says(&s, &one, &two).unwrap(),
        "Other number of steps: 2 instead of 1."
    );
    let red = step(&two, |st| {
        st.name = "Red".into();
        st.strategy = CutStrategy::Fast;
    });
    assert_eq!(
        says(&s, &two, &red).unwrap(),
        "Red: Other strategy: Fast instead of Quality."
    );
    let first = |change: fn(&mut Step)| with(&two, |job| change(&mut job.steps[0]));
    assert_eq!(
        says(&s, &two, &first(|st| st.mat_stays_loaded = false)).unwrap(),
        "Step 1: Mat stays loaded after this step is off instead of on."
    );
    assert_eq!(
        says(&s, &two, &step(&two, |st| st.pause_before = false)).unwrap(),
        "Step 2: Pause before this step is off instead of on."
    );
    // Two settings that do nothing where they are.
    assert_eq!(
        says(&s, &two, &first(|st| st.pause_before = false)),
        None,
        "nothing comes before the first step"
    );
    assert_eq!(
        says(&s, &two, &step(&two, |st| st.mat_stays_loaded = false)),
        None,
        "nothing comes after the last step"
    );
}

#[test]
fn another_preset_of_the_same_machine() {
    let d = dirs();
    let (mut s, _) = ready(&d);
    let shipped = "file-output-gpgl-cameo2";
    let mut p = s.profiles.plotter(shipped).unwrap();
    (p.id, p.name) = ("slow-file".into(), "Slow file".into());
    s.profiles.save_user_plotter(&p, shipped).unwrap();
    let file = s.machines.file_output(&s.profiles).unwrap().id.clone();
    run(&mut s, "job.set_plotter", json!({ "id": shipped }));
    let first = entry(&s, &file);
    run(&mut s, "job.set_plotter", json!({ "id": "slow-file" }));
    let other = entry(&s, &file);
    assert_eq!(
        says(&s, &first, &other).unwrap(),
        "Other plotter preset: Slow file."
    );
}

#[test]
fn names_notes_and_colours_may_differ() {
    let d = dirs();
    let (mut s, kitchen) = ready(&d);
    let first = two_steps(&mut s, &kitchen);
    let mut other = step(&first, |st| {
        st.name = "Red".into();
        st.note = "Mind the corner".into();
        st.colour = StepColour(5);
        st.material_colour = Some([200, 0, 0]);
    });
    other.name = "Moon".into();
    other.count = 7;
    other.size_mm = (10.0, 10.0);
    assert_eq!(says(&s, &first, &other), None);
}

#[test]
fn settings_that_do_nothing_may_differ() {
    let d = dirs();
    let (s, kitchen) = ready(&d);
    let roll = entry(&s, &kitchen);
    let mat = with(&roll, |job| job.media_id = "mat-12x12".into());
    let on_mat = with(&mat, |job| {
        (job.roll_width_mm, job.start_gap_mm) = (Some(200.0), Some(9.0));
        job.start_at_origin = false;
    });
    assert_eq!(says(&s, &mat, &on_mat), None, "only a roll has them");
    let wide = with(&roll, |job| job.roll_width_mm = Some(2000.0));
    assert_eq!(says(&s, &roll, &wide), None, "wider than the machine takes");
    let default = with(&roll, |job| job.start_gap_mm = Some(5.0));
    assert_eq!(says(&s, &roll, &default), None, "typed like the default");

    let weed = step(&roll, |st| {
        (st.weed.margin_mm, st.weed.spacing_mm) = (9.0, 50.0);
        st.weed.per_object = true;
    });
    assert_eq!(says(&s, &roll, &weed), None, "weeding is off");
    let pen = step(&roll, |st| st.tool = Tool::Pen);
    let same_pen = step(&pen, |st| {
        (st.passes, st.blade_setting) = (Some(3), Some(4));
        st.weed.weed_box = true;
    });
    assert_eq!(says(&s, &pen, &same_pen), None, "a pen has none of these");
}

#[test]
fn a_typed_value_equals_the_same_from_the_material() {
    let d = dirs();
    let (s, kitchen) = ready(&d);
    let untyped = entry(&s, &kitchen);
    let m = common::resolved(&s, VINYL);
    let typed = step(&untyped, |st| {
        (st.speed, st.force) = (Some(m.speed), Some(m.force));
        st.passes = Some(m.passes);
        st.blade_setting = m.blade_depth;
    });
    assert_ne!(untyped.job, typed.job);
    assert_eq!(says(&s, &untyped, &typed), None);
}

/// Every start value of the own type has `force`.
fn own_with_force(d: &Dirs, force: u8) {
    own_type(d.config.path(), VINYL, OWN, "Sparkle vinyl", |t| {
        let lines = t.lines().map(|l| match l.starts_with("force = ") {
            true => format!("force = {force}"),
            false => l.to_string(),
        });
        lines.collect::<Vec<_>>().join("\n")
    });
}

#[test]
fn a_changed_material_changes_both() {
    let d = dirs();
    own_with_force(&d, 9);
    let (mut s, kitchen) = ready(&d);
    run(&mut s, "job.set_material", json!({ "id": OWN }));
    let untyped = entry(&s, &kitchen);
    let twin = entry(&s, &kitchen);
    let typed = step(&untyped, |st| st.force = Some(9));
    assert_eq!(says(&s, &untyped, &typed), None);

    own_with_force(&d, 14);
    s.reload_materials();
    assert_eq!(says(&s, &untyped, &twin), None);
    assert_eq!(
        says(&s, &untyped, &typed).unwrap(),
        "Other force: 9 instead of 14."
    );
}

#[test]
fn a_force_nobody_knows_equals_no_typed_one() {
    let d = dirs();
    let (mut s, kitchen) = ready(&d);
    // A material without a start value, and no cuts yet.
    own_type(d.config.path(), VINYL, OWN, "Sparkle vinyl", |t| {
        t.split("[[start]]").next().unwrap().to_string()
    });
    s.reload_materials();
    run(&mut s, "job.set_material", json!({ "id": OWN }));
    let m = common::resolved(&s, OWN);
    assert_eq!(m.source, flatcraft_materials::ValueSource::NoData);
    let unknown = entry(&s, &kitchen);
    let typed = step(&unknown, |st| st.force = Some(m.force));
    assert_eq!(says(&s, &unknown, &unknown), None);
    assert_eq!(
        says(&s, &typed, &unknown).unwrap(),
        format!("Other force: not known instead of {}.", m.force)
    );
}

#[test]
fn gone() {
    let d = dirs();
    own_with_force(&d, 9);
    let (mut s, kitchen) = ready(&d);
    let base = entry(&s, &kitchen);
    let nobody = Entry {
        machine: None,
        machine_name: String::new(),
        ..base.clone()
    };
    assert!(NO_MACHINE.starts_with("No machine picked."));
    assert_eq!(dimmed(&s, &nobody), NO_MACHINE);

    // A tool that is taken off the list; one like it stays.
    let deep = blade(&mut s, &kitchen, "Deep blade");
    blade(&mut s, &kitchen, "Spare blade");
    run(
        &mut s,
        "steps.set",
        json!({ "id": 1, "tool_id": deep.clone() }),
    );
    let picked = entry(&s, &kitchen);
    assert_eq!(says(&s, &picked, &picked), None);
    s.remove_tool(&kitchen, &deep).unwrap();
    assert_eq!(
        dimmed(&s, &picked),
        "The tool Deep blade is not on Kitchen. Pick another one in Prepare and put the design on the cut list again."
    );
    run(&mut s, "steps.set", json!({ "id": 1, "tool_id": null }));

    // An own material, also with its type still here.
    run(&mut s, "job.set_material", json!({ "id": OWN }));
    let sparkle = entry(&s, &kitchen);
    let two = two_steps(&mut s, &kitchen);
    assert_eq!(says(&s, &sparkle, &sparkle), None);
    std::fs::remove_dir_all(d.config.path().join(flatcraft_materials::own::OWN_DIR)).unwrap();
    s.reload_materials();
    let gone = "The material Sparkle vinyl is not on this computer. Pick another one in Prepare and put the design on the cut list again.";
    assert_eq!(dimmed(&s, &sparkle), gone);
    assert_eq!(dimmed(&s, &two), format!("Step 1: {gone}"));
    let typed_here = step(&sparkle, |st| st.material_type = VINYL.into());
    assert_eq!(dimmed(&s, &typed_here), gone, "never its type");

    let no_mat = Entry {
        media_name: "Grandma's mat".into(),
        ..with(&base, |job| job.media_id = "grandma".into())
    };
    assert_eq!(
        dimmed(&s, &no_mat),
        "The mat Grandma's mat is not available on Kitchen. Pick another one in Prepare and put the design on the cut list again."
    );

    s.machines.remove(&kitchen);
    assert_eq!(
        dimmed(&s, &base),
        "The machine Kitchen is gone. Pick another one in Prepare and put the design on the cut list again."
    );
}

#[test]
fn a_preset_that_is_gone_or_changed() {
    let d = dirs();
    let (mut s, kitchen) = ready(&d);
    let mut p = s.profiles.plotter(CAMEO).unwrap();
    (p.id, p.name) = ("thick".into(), "Thick stuff".into());
    p.force_range = [1, 6];
    s.profiles.save_user_plotter(&p, CAMEO).unwrap();
    let shipped = entry(&s, &kitchen);
    s.machines.put_profile(&kitchen, "thick");
    run(&mut s, "job.set_plotter", json!({ "id": "thick" }));
    run(&mut s, "job.set_media", json!({ "id": "no-mat" }));
    let own = entry(&s, &kitchen);
    assert_eq!(own.plotter_name, "Thick stuff");
    assert_eq!(own.media_name, shipped.media_name);
    assert!(!own.media_name.is_empty());
    // The machine works with one preset, so both are cut with that one.
    assert_eq!(says(&s, &own, &shipped), None);

    s.machines.put_profile(&kitchen, CAMEO);
    s.profiles.delete_user_plotter("thick").unwrap();
    assert_eq!(
        dimmed(&s, &own),
        "The plotter preset Thick stuff is gone. Pick another one in Prepare and put the design on the cut list again."
    );
    // Another model: never cut with the values of that one.
    s.machines.put_profile(&kitchen, "jinka-xl-pro-721");
    assert_eq!(
        dimmed(&s, &shipped),
        "Kitchen has another plotter preset now, and this design is not made for it. Pick the machine again in Prepare and put the design on the cut list again."
    );
    // The preset the machine works with is the one that is gone.
    s.machines.put_profile(&kitchen, "thick");
    assert_eq!(
        dimmed(&s, &shipped),
        "The plotter preset of Kitchen is missing. Pick another one for it in Machines."
    );
}

#[test]
fn a_machine_that_is_no_place_for_the_design_says_why() {
    let d = dirs();
    let (mut s, kitchen) = ready(&d);
    let bench = add_machine(&mut s, "test-machine", "Bench");
    let base = entry(&s, &kitchen);
    let on_bench = Entry {
        machine: Some(bench),
        machine_name: "Bench".into(),
        ..with(&base, |job| job.plotter_id = "test-machine".into())
    };
    assert!(!s.prefs.developer);
    assert_eq!(
        dimmed(&s, &on_bench),
        "Bench is a test machine, and test machines are switched off. Turn on Show developer machines in Settings, or pick another machine in Prepare and put the design on the cut list again."
    );
    s.prefs.developer = true;
    let on = fits::facts(&s, &on_bench);
    assert!(!on.is_err_and(|why| why.contains("test machine")));

    let simulated = with(&base, |job| job.plotter_id = format!("simulator:{CAMEO}"));
    assert_eq!(
        dimmed(&s, &simulated),
        "This design is set to a simulator, and that cuts nothing. Pick a machine in Prepare and put the design on the cut list again."
    );
}

/// Such a machine has one blade and nothing to pick, so the pick of the
/// design comes from another machine. It still says what the design is for.
#[test]
fn picked_tools_count_on_a_machine_without_a_list() {
    let d = dirs();
    let (s, kitchen) = ready(&d);
    assert!(s.machines.get(&kitchen).unwrap().tools.is_empty());
    let none = entry(&s, &kitchen);
    let picked = |id: &str, name: &str| {
        step(&none, |st| {
            (st.tool_id, st.tool_name) = (Some(id.into()), name.into());
        })
    };
    let deep = picked("blade-a-1", "Deep blade 60°");
    let fine = picked("blade-b-2", "Fine blade 45°");
    let other = |name: &str| Some(format!("Other tool: {name}."));
    assert_eq!(says(&s, &deep, &fine), other("Fine blade 45°"));
    assert_eq!(says(&s, &fine, &deep), other("Deep blade 60°"));
    assert_eq!(says(&s, &none, &deep), other("Deep blade 60°"));
    assert_eq!(says(&s, &deep, &none), other("Blade"));
    assert_eq!(says(&s, &deep, &deep.clone()), None);
    assert_eq!(says(&s, &none, &none), None);

    // Two tools of one name: the text says what sets them apart.
    let like = |e: &Entry, angle: f64, offset: f64| {
        step(e, |st| {
            st.tool_like = Some(ToolLike {
                angle_deg: Some(angle),
                offset_mm: Some(offset),
                ..ToolLike::default()
            });
        })
    };
    let same_name = picked("blade-c-3", "Deep blade 60°");
    let (a, b) = (like(&deep, 60.0, 0.45), like(&same_name, 45.0, 0.45));
    assert_eq!(
        says(&s, &a, &b),
        other("Deep blade 60°, 45° instead of 60°")
    );
    let b = like(&same_name, 60.0, 0.9);
    assert_eq!(
        says(&s, &a, &b),
        other("Deep blade 60°, 0.9 mm offset instead of 0.45 mm offset")
    );
    let another = other("another one with the name Deep blade 60°");
    assert_eq!(says(&s, &a, &like(&same_name, 60.0, 0.45)), another);
    assert_eq!(says(&s, &deep, &same_name), another);
    let pen_of_that_name = step(&deep, |st| st.tool = Tool::Pen);
    assert_eq!(
        says(&s, &deep, &pen_of_that_name),
        other("Deep blade 60°, a pen instead of a blade")
    );

    let pen = |e: &Entry| step(e, |st| st.tool = Tool::Pen);
    assert_eq!(says(&s, &pen(&deep), &pen(&fine)), other("Fine blade 45°"));
    assert_eq!(says(&s, &pen(&none), &pen(&none)), None);
}

#[test]
fn an_open_mirror_question_fits_only_with_open_ones() {
    let d = dirs();
    let (mut s, kitchen) = ready(&d);
    run(&mut s, "job.set_material", json!({ "id": IRON_ON }));
    let doc = s.doc().document.clone();
    assert!(MirrorFacts::from_session(&doc, &s).asks());
    let open = entry(&s, &kitchen);
    let answered = |m| with(&open, |job| job.mirror = Some(m));
    let (off, layout) = (answered(Mirror::Off), answered(Mirror::Layout));
    assert_eq!(says(&s, &open, &open), None);
    assert_eq!(says(&s, &layout, &layout), None);
    assert_eq!(
        says(&s, &off, &open).unwrap(),
        "Other mirror: not chosen yet instead of Off."
    );
    assert_eq!(
        says(&s, &open, &layout).unwrap(),
        "Other mirror: Whole layout instead of not chosen yet."
    );

    // Nothing to mirror is the same as do not mirror. An answer that was
    // given for iron-on flips no other material.
    let vinyl = step(&open, |st| material(&s, st, VINYL));
    let no = with(&vinyl, |job| job.mirror = Some(Mirror::Off));
    let left_over = with(&vinyl, |job| job.mirror = Some(Mirror::Layout));
    assert_eq!(says(&s, &vinyl, &no), None);
    assert_eq!(says(&s, &vinyl, &left_over), None);
    // A pen draws on iron-on the right way round.
    let pen = step(&open, |st| st.tool = Tool::Pen);
    let pen_off = with(&pen, |job| job.mirror = Some(Mirror::Off));
    assert_eq!(says(&s, &pen, &pen_off), None);
}

/// The values the row goes by are those of the job itself.
#[test]
fn the_values_are_those_a_job_gets() {
    let d = dirs();
    let (s, kitchen) = ready(&d);
    let untyped = entry(&s, &kitchen);
    let machine = s.machines.get(&kitchen).unwrap().clone();
    let job = flatcraft_engine::jobs::freeze(&s, s.doc().id(), &machine, None, None).unwrap();
    let cut = &job.steps[0];
    let typed = step(&untyped, |st| {
        (st.speed, st.force) = (Some(cut.speed), Some(cut.force));
        (st.passes, st.blade_setting) = (Some(cut.passes), cut.blade_depth);
    });
    assert_eq!(says(&s, &untyped, &typed), None);
}

#[test]
fn an_entry_without_the_new_names_reads_and_a_nameless_material_gets_one() {
    let d = dirs();
    let (mut s, kitchen) = ready(&d);
    let st = s.doc_mut().document.job.primary_mut();
    (st.material_name, st.material_type) = (String::new(), String::new());
    let e = entry(&s, &kitchen);
    assert_eq!(e.job.primary().material_name, "Adhesive vinyl (permanent)");
    assert_eq!(e.job.primary().material_type, VINYL);

    let mut head = serde_json::to_value(&e).unwrap();
    let fields = head.as_object_mut().unwrap();
    assert!(fields.remove("plotter_name").is_some());
    assert!(fields.remove("media_name").is_some());
    let old: Entry = serde_json::from_value(head).unwrap();
    assert_eq!(
        (old.plotter_name.as_str(), old.media_name.as_str()),
        ("", "")
    );
    let gone = with(&old, |job| job.media_id = "grandma".into());
    assert!(dimmed(&s, &gone).starts_with("The mat grandma is not available"));

    // The facts come from the head alone: no file is asked.
    let doc = s.doc().document.clone();
    store::write(d.config.path(), &e, &doc, b"").unwrap();
    let again = Session::new(
        ProfileStore::load(d.config.path()).unwrap(),
        Preferences::default(),
        false,
        d.config.path().to_path_buf(),
    );
    let read = again.cut_list.entries()[0].clone();
    store::remove(d.config.path(), &e.id).unwrap();
    assert_eq!(says(&again, &e, &read), None);
}

/// Whatever facts depend on ends the basis, and a private copy of the
/// session gives the same facts.
#[test]
fn a_basis_ends_with_what_facts_depend_on() {
    let d = dirs();
    let (mut s, kitchen) = ready(&d);
    let e = entry(&s, &kitchen);
    assert_eq!(fits::facts(&fits::apart(&s), &e), fits::facts(&s, &e));
    let mut wrong = Vec::new();
    type Change = fn(&mut Session, &MachineId);
    let changes: [(&str, Change); 9] = [
        ("cut log", |s, _| {
            let date = "2026-12-20T10:00:00Z";
            let line = json!({ "kind": "cut", "id": "one", "date": date, "document": "One" });
            let log = s.config_dir.join(cutlog::FILE);
            std::fs::write(log, format!("{line}\n")).unwrap();
        }),
        ("removed from the cut log", |s, _| {
            s.remove_cut_entries(&["one".into()]).unwrap();
        }),
        ("materials", |s, _| {
            own_type(&s.config_dir, VINYL, OWN, "Sparkle", |t| t);
            s.reload_materials();
        }),
        ("presets", |s, _| s.profiles.reload().unwrap()),
        ("default material", |s, _| {
            s.prefs.default_material = IRON_ON.into();
        }),
        ("gap", |s, _| s.prefs.roll_start_gap_mm += 3.0),
        ("developer", |s, _| s.prefs.developer = !s.prefs.developer),
        ("tool", |s, m| {
            blade(s, m, "Deep blade");
        }),
        ("machine", |s, m| s.machines.list.retain(|x| x.id != *m)),
    ];
    for (name, change) in changes {
        let basis = fits::Basis::of(&s);
        if !basis.holds(&s) {
            wrong.push(format!("{name}: ends by itself"));
        }
        change(&mut s, &kitchen);
        if basis.holds(&s) {
            wrong.push(format!("{name}: stays"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:?}");
}
