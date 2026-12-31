//! The speed and force of a step belong to its blade: "Your setting", the
//! suggestion and the values the person typed.

use crate::common;

use common::{Dirs, dirs, import_svg, own_type, run, session};
use flatcraft_core::document::{Step, StepId, ToolLike};
use flatcraft_device::ProfileStore;
use flatcraft_engine::Preferences;
use flatcraft_engine::cutlog::CutEntry;
use flatcraft_engine::jobs::freeze;
use flatcraft_engine::machine_tools::NewTool;
use flatcraft_engine::machines::{MachineId, blade_cut_m};
use flatcraft_engine::materials::{
    Backing, CutValues, NarrowWhy, OTHER_BLADE_GUESS, SaveFrom, StepAnswer, Through,
    job_card_lines, ladder_blade, narrow_ladder,
};
use flatcraft_engine::session::{CommandError, Session};
use flatcraft_engine::test_project::{self, MatTest};
use flatcraft_materials::record::CutResult;
use flatcraft_materials::resolved::NO_DATA;
use flatcraft_materials::setting::SettingState;
use flatcraft_materials::{MaterialProfile, ValueSource};
use serde_json::{Value, json};

const GPGL: &str = "file-output-gpgl-cameo2";
const JINKA: &str = "jinka-xl-pro-721";
const RATCHET: &str = "silhouette-ratchet";
const PAPER: &str = "copy-paper";
const SAME_60: &str = "From your cuts with another 60° blade. Try a small test cut.";
const SQUARE: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="50mm" height="50mm" viewBox="0 0 50 50"><rect width="50" height="50"/></svg>"#;

/// File Output, a Cameo 2 to the material data, and a square of copy paper
/// on it.
fn ready(d: &Dirs) -> (Session, MachineId) {
    let mut s = session(d);
    let m = s.machines.for_profile(GPGL).unwrap().id.clone();
    import_svg(&mut s, "square", SQUARE);
    run(&mut s, "job.set_plotter", json!({ "id": GPGL }));
    run(&mut s, "job.set_material", json!({ "id": PAPER }));
    (s, m)
}

/// Another FlatCraft on the same config dir.
fn again(d: &Dirs) -> Session {
    let dir = d.config.path().to_path_buf();
    let profiles = ProfileStore::load(&dir).unwrap();
    Session::new(profiles, Preferences::default(), false, dir)
}

fn add_blade(s: &mut Session, m: &MachineId, angle_deg: f64, name: &str) -> String {
    let new = NewTool::Blade {
        numbered_cap: false,
        angle_deg,
        offset_mm: 0.4,
        name: name.into(),
    };
    s.add_tool(m, new, None).unwrap()
}

/// The person picks the tool `id` for the step at `i`.
fn pick(s: &mut Session, i: usize, id: &str) {
    s.doc_mut().document.job.steps[i].tool_id = Some(id.into());
}

fn first(s: &Session) -> &Step {
    s.doc().document.job.primary()
}

/// What the first step cuts with.
fn cuts(s: &Session) -> MaterialProfile {
    s.resolve_step(&s.doc().document, first(s)).unwrap()
}

/// Copy paper cut with the tool `blade`.
fn with(s: &Session, m: &MachineId, blade: &str) -> MaterialProfile {
    let mut step = Step::new(StepId(1), "a", PAPER);
    step.tool_id = Some(blade.into());
    let preset = s.profiles.plotter(GPGL).unwrap();
    s.resolve_material(&step, &preset, Some(m)).unwrap()
}

fn set(s: &mut Session, v: Value) {
    run(s, "job.set_overrides", v);
}

/// Cuts the design with the tool `blade` at `force`, and rates it.
fn cut(s: &mut Session, blade: &str, force: u8, through: Through) -> CutEntry {
    pick(s, 0, blade);
    set(s, json!({ "force": force }));
    run(s, "job.send", json!({}));
    let entry = s.cut_log().entries.last().unwrap().clone();
    let answer = StepAnswer {
        step: 0,
        through,
        backing: (through == Through::Yes).then_some(Backing::No),
        something_else: false,
        blade_depth: None,
    };
    s.record_rating(&entry.id, &[answer], "", false).unwrap();
    set(s, json!({ "clear": true }));
    entry
}

#[test]
fn a_new_blade_can_cut_every_shipped_material() {
    let d = dirs();
    let (mut s, m) = ready(&d);
    let sixty = add_blade(&mut s, &m, 60.0, "60");
    let machine = s.machines.get(&m).unwrap().clone();
    let data = &s.materials.data;
    let mut all = data.types();
    all.extend(data.products());
    all.retain(|x| x.start.iter().any(|v| v.machine == "silhouette-cameo-2"));
    assert!(all.len() > 10, "{}", all.len());
    for x in all {
        run(&mut s, "job.set_material", json!({ "id": x.id }));
        pick(&mut s, 0, &sixty);
        let start = (x.start.iter())
            .find(|v| v.machine == "silhouette-cameo-2")
            .unwrap();
        let got = cuts(&s);
        assert_eq!(
            (got.speed, got.force, got.passes, got.source),
            (
                start.speed,
                start.force,
                start.passes,
                ValueSource::Suggestion
            ),
            "{}",
            x.id
        );
        assert_eq!(got.note.as_deref(), Some(OTHER_BLADE_GUESS), "{}", x.id);
        assert_eq!(got.blade_depth, None, "{}: no cap setting", x.id);
        let job = freeze(&s, s.doc().id(), &machine, None, None);
        let job = job.unwrap_or_else(|e| panic!("{}: {e}", x.id));
        assert_eq!(job.steps[0].blade.as_deref(), Some(&*sixty));
        assert_eq!(job.steps[0].force, start.force);
        // With the first blade nothing changes.
        pick(&mut s, 0, RATCHET);
        let ratchet = cuts(&s);
        assert_eq!((ratchet.force, ratchet.note), (start.force, None));
        assert_eq!(ratchet.blade_depth, start.blade_depth);
    }
}

/// A cap setting or passes of the step ask for another pool: it is a first
/// guess all the same.
#[test]
fn a_new_blade_keeps_its_guess_with_values_of_the_step() {
    let d = dirs();
    let (mut s, m) = ready(&d);
    let sixty = add_blade(&mut s, &m, 60.0, "60");
    pick(&mut s, 0, &sixty);
    s.doc_mut().document.job.steps[0].blade_setting = Some(4);
    set(&mut s, json!({ "passes": 2 }));
    let got = cuts(&s);
    assert_eq!((got.force, got.passes), (15, 2));
    assert_eq!(got.source, ValueSource::Suggestion);
    assert_eq!(got.note.as_deref(), Some(OTHER_BLADE_GUESS));
}

#[test]
fn another_angle_never_lends_its_cuts() {
    let d = dirs();
    let (mut s, m) = ready(&d);
    // The same name says nothing about the angle.
    let other = add_blade(&mut s, &m, 45.0, "Flock blade");
    let sixty = add_blade(&mut s, &m, 60.0, "60");
    let before = with(&s, &m, &sixty);
    // The ratchet blade has no angle.
    for blade in [&*other, RATCHET] {
        for (force, through) in [
            (12, Through::No),
            (14, Through::Yes),
            (15, Through::Yes),
            (16, Through::Yes),
        ] {
            cut(&mut s, blade, force, through);
        }
        assert_eq!(with(&s, &m, blade).force, 16);
        assert_eq!(with(&s, &m, &sixty), before, "{blade}");
    }
    s.remove_tool(&m, &other).unwrap();
    assert_eq!(with(&s, &m, &sixty), before);
}

#[test]
fn a_blade_of_the_same_angle_lends_its_cuts() {
    for removed in [false, true] {
        let d = dirs();
        let (mut s, m) = ready(&d);
        let old = add_blade(&mut s, &m, 60.0, "Old");
        cut(&mut s, &old, 12, Through::No);
        cut(&mut s, &old, 14, Through::Yes);
        let new = add_blade(&mut s, &m, 60.0, "New");
        if removed {
            s.remove_tool(&m, &old).unwrap();
            s = again(&d);
            run(&mut s, "job.set_plotter", json!({ "id": GPGL }));
            run(&mut s, "job.set_material", json!({ "id": PAPER }));
            import_svg(&mut s, "square", SQUARE);
        }
        let got = with(&s, &m, &new);
        assert_eq!(
            (got.speed, got.force, got.source),
            (10, 14, ValueSource::Suggestion),
            "{removed}"
        );
        assert_eq!(got.note.as_deref(), Some(SAME_60));
        assert_eq!(got.blade_depth, None);
        // The Job card says the same, and calls it no setting.
        let mut step = Step::new(StepId(1), "a", PAPER);
        step.tool_id = Some(new.clone());
        let preset = s.profiles.plotter(GPGL).unwrap();
        let lines = job_card_lines(&s, &step, &preset, Some(&m));
        assert_eq!(lines.setting, SettingState::None);
        assert_eq!(lines.suggestion.unwrap().force, 14);
        // The knife is new, whatever the other one cut.
        s.put_tool_in(&m, &new).unwrap();
        s.mark_new_blade(&m, Some(&new)).unwrap();
        let metres = blade_cut_m(&s.cut_log(), s.machines.get(&m).unwrap(), None);
        assert_eq!(metres, Some(0.0));
        // From its own first rating on only its own count: 14 is no more.
        cut(&mut s, &new, 20, Through::No);
        let own = with(&s, &m, &new);
        assert_ne!(own.force, 14);
        assert_eq!(own.note, None, "from its own cut");
        cut(&mut s, &new, 25, Through::Yes);
        let own = with(&s, &m, &new);
        assert_eq!((own.force, own.source), (25, ValueSource::Setting));
        if !removed {
            assert_eq!(with(&s, &m, &old).force, 14);
        }
    }
}

/// The ratings alone, without one that makes a setting, count too.
#[test]
fn a_rating_without_a_setting_is_lent_too() {
    let d = dirs();
    let (mut s, m) = ready(&d);
    let old = add_blade(&mut s, &m, 60.0, "Old");
    let new = add_blade(&mut s, &m, 60.0, "New");
    cut(&mut s, &old, 14, Through::No);
    let got = with(&s, &m, &new);
    assert_eq!(got.force, with(&s, &m, &old).force);
    assert!(got.force > 15, "{}", got.force);
    assert_eq!(got.note.as_deref(), Some(SAME_60));
}

/// 0.4.0 wrote no angle: such an entry has that of its blade in the list,
/// and none when the blade is not there.
#[test]
fn an_entry_without_an_angle_has_that_of_its_blade() {
    let d = dirs();
    let (mut s, m) = ready(&d);
    let line = |blade: &str, id: &str| {
        json!({
            "kind": "result",
            "record": {
                "schema": 1, "app": "0.4.0", "type": PAPER,
                "machine": "silhouette-cameo-2", "mapping": "2026-11-30", "blade": blade,
                "blade_depth": 2, "cut_intent": "through", "date": "2026-12",
                "origin": "saved",
                "cut": [{ "speed": 5, "force": 14, "passes": 1, "result": "worked" }],
            },
            "local": {
                "id": id, "machine_id": m.0, "material": PAPER,
                "at": "2026-12-01T10:00:00Z",
            },
        })
    };
    let text = format!("{}\n{}\n", line(RATCHET, "r1"), line("gone", "r2"));
    std::fs::write(d.config.path().join("cut-log.jsonl"), &text).unwrap();
    assert_eq!(s.cut_log().records().len(), 2);
    assert!(s.cut_log().diagnostics.is_empty());
    assert_eq!(cuts(&s).source, ValueSource::Setting);
    // The person knows the angle of the blade that is there.
    let new = NewTool::Blade {
        numbered_cap: false,
        angle_deg: 60.0,
        offset_mm: 0.4,
        name: "New".into(),
    };
    let new = s.add_tool(&m, new, Some(60.0)).unwrap();
    let got = with(&s, &m, &new);
    assert_eq!((got.force, got.note.as_deref()), (14, Some(SAME_60)));
    assert_eq!(got.blade_depth, None, "the cap is one of the ratchet blade");
    let seventy = add_blade(&mut s, &m, 70.0, "70");
    assert_eq!(with(&s, &m, &seventy).force, 15);
}

#[test]
fn ratings_with_an_own_blade_count_for_it() {
    let d = dirs();
    let (mut s, m) = ready(&d);
    let sixty = add_blade(&mut s, &m, 60.0, "60");
    let suggested = |s: &Session| {
        let mut step = Step::new(StepId(1), "a", PAPER);
        step.tool_id = Some(sixty.clone());
        let preset = s.profiles.plotter(GPGL).unwrap();
        let lines = job_card_lines(s, &step, &preset, Some(&m));
        lines.suggestion.unwrap().force
    };
    assert_eq!(suggested(&s), 15);
    let entry = cut(&mut s, &sixty, 14, Through::Yes);
    assert_eq!(entry.steps[0].blade.as_deref(), Some(&*sixty));
    for s in [&s, &again(&d)] {
        assert!(suggested(s) < 15, "{}", suggested(s));
        assert_eq!(with(s, &m, &sixty).force, 14);
        assert_eq!(with(s, &m, RATCHET).force, 15);
        let log = s.cut_log();
        assert_eq!(log.records()[0].record.blade, sixty);
    }
    // The angle is written once, whatever is rated with the blade.
    let angle = angle_line(&m, &sixty, 60.0);
    assert_eq!(angle_lines(&d), [&*angle]);
    cut(&mut s, &sixty, 15, Through::Yes);
    cut(&mut s, RATCHET, 11, Through::Yes);
    assert_eq!(angle_lines(&d), [&*angle]);
}

/// The line that says what angle the blade `blade` of `m` has.
fn angle_line(m: &MachineId, blade: &str, deg: f64) -> String {
    format!(
        r#"{{"kind":"blade_angle","machine_id":"{}","blade":"{blade}","angle_deg":{deg:?}}}"#,
        m.0
    )
}

fn log_text(d: &Dirs) -> String {
    std::fs::read_to_string(d.config.path().join("cut-log.jsonl")).unwrap()
}

fn angle_lines(d: &Dirs) -> Vec<String> {
    let text = log_text(d);
    let angles = text.lines().filter(|l| l.contains("angle_deg"));
    angles.map(str::to_string).collect()
}

/// Adds `line` to the log as another FlatCraft would.
fn write_line(d: &Dirs, line: &str) {
    let text = log_text(d) + line + "\n";
    std::fs::write(d.config.path().join("cut-log.jsonl"), text).unwrap();
}

/// FlatCraft 0.4.0 refuses a result line with a field it does not know, and
/// skips a line of a kind it does not know: it reads every rating.
#[test]
fn an_older_flatcraft_reads_every_rating() {
    let d = dirs();
    let (mut s, m) = ready(&d);
    let blades = [60.0, 45.0].map(|a| add_blade(&mut s, &m, a, &a.to_string()));
    for blade in &blades {
        cut(&mut s, blade, 12, Through::No);
        cut(&mut s, blade, 14, Through::Yes);
    }
    let records = s.cut_log().records().to_vec();
    assert_eq!(records.len(), 4);
    assert_eq!(angle_lines(&d).len(), 2);
    let known = [
        "id",
        "machine_id",
        "material",
        "entry",
        "step",
        "at",
        "note",
        "same_cut_as",
    ];
    for line in log_text(&d).lines() {
        let line: Value = serde_json::from_str(line).unwrap();
        for key in line["local"].as_object().into_iter().flatten() {
            assert!(known.contains(&&**key.0), "{line}");
        }
    }
    // A reader that has no such kind.
    let text = log_text(&d).replace("\"blade_angle\"", "\"kind_of_tomorrow\"");
    std::fs::write(d.config.path().join("cut-log.jsonl"), text).unwrap();
    let log = again(&d).cut_log();
    assert_eq!(log.records(), records);
    let newer = flatcraft_engine::cutlog::newer_lines("cut-log.jsonl", 2);
    assert_eq!(log.plain_diagnostics, [newer]);
}

/// The angle is one of the blade, not of its cuts: when it is corrected all
/// of them have the new one. The last line counts, and before any line the
/// list of the machine.
#[test]
fn a_corrected_angle_counts_for_every_cut_of_the_blade() {
    let d = dirs();
    let (mut s, m) = ready(&d);
    let old = add_blade(&mut s, &m, 60.0, "Old");
    cut(&mut s, &old, 14, Through::Yes);
    let sixty = add_blade(&mut s, &m, 60.0, "60");
    let forty = add_blade(&mut s, &m, 45.0, "45");
    let forces = |s: &Session| [&sixty, &forty].map(|b| with(s, &m, b).force);
    assert_eq!(forces(&s), [14, 15]);
    write_line(&d, &angle_line(&m, &old, 45.0));
    assert_eq!(forces(&s), [14, 15], "the list has the blade");
    // What the list says when the blade goes is the last line.
    s.remove_tool(&m, &old).unwrap();
    assert_eq!(forces(&s), [14, 15]);
    write_line(&d, &angle_line(&m, &old, 45.0));
    assert_eq!(forces(&s), [15, 14]);
    // Another machine's blade of that name is another blade.
    write_line(&d, &angle_line(&MachineId("other".into()), &old, 60.0));
    assert_eq!(forces(&s), [15, 14]);
    write_line(&d, &angle_line(&m, &old, 60.0));
    assert_eq!(forces(&s), [14, 15]);
    assert!(s.cut_log().diagnostics.is_empty());
}

/// Rating a cut again with a blade that is gone does not lose its angle.
#[test]
fn a_removed_blade_keeps_its_angle_when_it_is_rated_again() {
    let d = dirs();
    let (mut s, m) = ready(&d);
    let old = add_blade(&mut s, &m, 60.0, "Old");
    let entry = cut(&mut s, &old, 14, Through::No);
    let new = add_blade(&mut s, &m, 60.0, "New");
    s.remove_tool(&m, &old).unwrap();
    common::rate_all(&mut s, &entry.id, true, "").unwrap();
    assert_eq!(s.cut_log().records().len(), 1);
    let got = with(&s, &m, &new);
    assert_eq!((got.force, got.note.as_deref()), (14, Some(SAME_60)));
}

/// A rating that worked is the setting of its blade: the typed force of a
/// step with that blade goes, whatever blade is in the machine.
#[test]
fn a_rated_force_leaves_the_step_of_its_blade() {
    for (blade_now, left) in [(0, None), (1, Some(14))] {
        let d = dirs();
        let (mut s, m) = ready(&d);
        let blades = [60.0, 45.0].map(|a| add_blade(&mut s, &m, a, &a.to_string()));
        pick(&mut s, 0, &blades[0]);
        set(&mut s, json!({ "force": 14 }));
        let path = d.out.path().join("rated.flatcraft");
        run(&mut s, "project.save", json!({ "path": path }));
        run(&mut s, "job.send", json!({}));
        let entry = s.cut_log().entries.last().unwrap().id.clone();
        pick(&mut s, 0, &blades[blade_now]);
        common::rate_all(&mut s, &entry, true, "").unwrap();
        assert_eq!(first(&s).force, left, "{blade_now}");
        assert_eq!(first(&s).values_for.is_some(), left.is_some());
    }
}

#[test]
fn a_saved_setting_belongs_to_the_blade_of_the_step() {
    let d = dirs();
    let (mut s, m) = ready(&d);
    let sixty = add_blade(&mut s, &m, 60.0, "60");
    let v = CutValues {
        speed: 5,
        force: 17,
        passes: 1,
        blade_depth: None,
    };
    let from = SaveFrom::Job { force_typed: false };
    s.save_step_setting(PAPER, &m, Some(&sixty), v, from)
        .unwrap();
    assert_eq!(with(&s, &m, &sixty).source, ValueSource::Setting);
    assert_eq!(with(&s, &m, &sixty).force, 17);
    assert_eq!(with(&s, &m, RATCHET).force, 15);
    assert_eq!(angle_lines(&d), [angle_line(&m, &sixty, 60.0)]);
}

#[test]
fn no_start_value_is_still_refused() {
    let d = dirs();
    own_type(d.config.path(), PAPER, "own-foil", "Foil", |t| {
        t.split("[[start]]").next().unwrap().to_string()
    });
    let (mut s, m) = ready(&d);
    let sixty = add_blade(&mut s, &m, 60.0, "60");
    run(&mut s, "job.set_material", json!({ "id": "own-foil" }));
    pick(&mut s, 0, &sixty);
    let got = cuts(&s);
    assert_eq!(got.source, ValueSource::NoData);
    assert_eq!(got.note.as_deref(), Some(NO_DATA));
    let machine = s.machines.get(&m).unwrap().clone();
    let error = freeze(&s, s.doc().id(), &machine, None, None).unwrap_err();
    assert_eq!(error, CommandError::Refused(NO_DATA.into()));
}

#[test]
fn a_plotter_without_material_data_keeps_its_values() {
    let d = dirs();
    let (mut s, _) = ready(&d);
    let info = s.profiles.plotters().into_iter().find(|p| p.id == JINKA);
    let m = s.machines.add(&info.unwrap(), false);
    s.machines.save(d.config.path()).unwrap();
    run(&mut s, "job.set_plotter", json!({ "id": JINKA }));
    let mut before = cuts(&s);
    let blades = [45.0, 60.0].map(|a| add_blade(&mut s, &m, a, &a.to_string()));
    // An added blade has no numbered cap.
    (before.no_cap, before.blade_depth) = (true, None);
    for blade in &blades {
        pick(&mut s, 0, blade);
        assert_eq!(cuts(&s), before);
    }
}

/// The same material in both steps: a suggestion kept from one never
/// answers for the other.
#[test]
fn two_steps_two_blades_two_suggestions() {
    let d = dirs();
    let (mut s, m) = ready(&d);
    let sixty = add_blade(&mut s, &m, 60.0, "60");
    cut(&mut s, &sixty, 14, Through::Yes);
    let other = import_svg(&mut s, "other", SQUARE);
    run(&mut s, "steps.add", json!({ "ids": [other] }));
    pick(&mut s, 0, RATCHET);
    pick(&mut s, 1, &sixty);
    for _ in 0..2 {
        let doc = &s.doc().document;
        let force = |i: usize| s.resolve_step(doc, &doc.job.steps[i]).unwrap().force;
        assert_eq!([force(0), force(1)], [15, 14]);
    }
    let machine = s.machines.get(&m).unwrap().clone();
    let job = freeze(&s, s.doc().id(), &machine, None, None).unwrap();
    let got: Vec<_> = (job.steps.iter())
        .map(|x| (x.blade.as_deref(), x.force))
        .collect();
    assert_eq!(got, [(Some(RATCHET), 15), (Some(&*sixty), 14)]);
}

#[test]
fn typed_values_remember_their_blade() {
    let d = dirs();
    let (mut s, m) = ready(&d);
    let file = |s: &Session| serde_json::to_string(first(s)).unwrap();
    set(&mut s, json!({ "force": 14 }));
    assert!(!file(&s).contains("values_for"), "with one blade");
    let sixty = add_blade(&mut s, &m, 60.0, "60");
    let whose = |s: &Session| first(s).values_for.clone();
    assert_eq!(whose(&s), None, "nobody typed anything");
    set(&mut s, json!({ "force": 15 }));
    assert_eq!(whose(&s).as_deref(), Some(RATCHET));
    pick(&mut s, 0, &sixty);
    // The value stays with another blade, and so does whose it is.
    assert_eq!(first(&s).force, Some(15));
    set(&mut s, json!({ "speed": null }));
    assert_eq!(whose(&s).as_deref(), Some(RATCHET));
    // Neither does a typed speed or number of passes take the force over.
    run(&mut s, "steps.set", json!({ "id": 1, "speed": 4 }));
    assert_eq!(whose(&s).as_deref(), Some(RATCHET));
    set(&mut s, json!({ "passes": 2 }));
    assert_eq!(whose(&s).as_deref(), Some(RATCHET));
    set(&mut s, json!({ "passes": null }));
    // A new step takes over the values, and whose they are.
    let new = run(&mut s, "steps.add", json!({}))["id"].as_u64().unwrap();
    let new = s.doc().document.job.step(StepId(new as u32)).unwrap();
    let ratchet = Some(RATCHET.to_string());
    assert_eq!((new.speed, &new.values_for), (Some(4), &ratchet));
    // A force typed now is for the blade of now, and so is a speed when
    // there is no force.
    set(&mut s, json!({ "force": 16 }));
    assert_eq!(whose(&s).as_deref(), Some(&*sixty));
    pick(&mut s, 0, RATCHET);
    set(&mut s, json!({ "force": null, "speed": 5 }));
    assert_eq!(whose(&s).as_deref(), Some(RATCHET));
    set(&mut s, json!({ "force": 16 }));
    set(&mut s, json!({ "speed": null }));
    assert!(whose(&s).is_some(), "the force is still there");
    set(&mut s, json!({ "force": null }));
    assert_eq!(whose(&s), None);
    for clear in [
        ("job.set_overrides", json!({ "clear": true })),
        ("job.set_material", json!({ "id": "cardstock-light" })),
        (
            "steps.set",
            json!({ "id": 1, "speed": null, "force": null, "passes": null }),
        ),
    ] {
        set(&mut s, json!({ "speed": 4, "force": 9, "passes": 2 }));
        assert!(whose(&s).is_some());
        run(&mut s, clear.0, clear.1);
        assert_eq!(whose(&s), None, "{}", clear.0);
        assert!(!file(&s).contains("values_for"));
    }
}

/// A step as 0.1.0 and 0.4.0 write it.
#[test]
fn a_step_of_an_older_flatcraft_loads() {
    let old = r##"{"id":1,"name":"Cut","tool":"blade","material_id":"copy-paper","speed":5,"force":14,"passes":null,"strategy":"quality"}"##;
    let step: Step = serde_json::from_str(old).unwrap();
    assert_eq!((step.force, step.values_for.as_deref()), (Some(14), None));
    let now = serde_json::to_string(&step).unwrap();
    assert_eq!(now, old);
}

#[test]
fn a_blade_of_another_computer() {
    let d = dirs();
    let (mut s, m) = ready(&d);
    let sixty = add_blade(&mut s, &m, 60.0, "60");
    cut(&mut s, &sixty, 14, Through::Yes);
    let step = &mut s.doc_mut().document.job.steps[0];
    step.tool_id = Some("blade-of-another".into());
    step.tool_name = "Theirs".into();
    step.tool_like = Some(ToolLike {
        angle_deg: Some(60.0),
        ..ToolLike::default()
    });
    assert_eq!(cuts(&s), with(&s, &m, &sixty));
    assert_eq!([cuts(&s).force, with(&s, &m, RATCHET).force], [14, 15]);
    let preset = s.profiles.plotter(GPGL).unwrap();
    assert_eq!(s.tool_of(first(&s), &preset, Some(&m)).offset_mm, Some(0.4));
}

/// A blade with a cap has its own start values: cuts of a blade without one
/// say nothing about its cap.
#[test]
fn a_blade_with_a_cap_borrows_nothing_without_a_cap_setting() {
    let d = dirs();
    let (mut s, m) = ready(&d);
    let new = NewTool::Blade {
        numbered_cap: false,
        angle_deg: 60.0,
        offset_mm: 0.4,
        name: "New".into(),
    };
    let new = s.add_tool(&m, new, Some(60.0)).unwrap();
    let before = with(&s, &m, RATCHET);
    assert_eq!((before.force, before.blade_depth), (15, Some(2)));
    cut(&mut s, &new, 17, Through::No);
    cut(&mut s, &new, 20, Through::Yes);
    assert_eq!(with(&s, &m, RATCHET), before);
}

/// A result line of 0.4.0 for copy paper, cut with the ratchet blade.
fn old_line(id: &str, machine: &MachineId, force: u8, result: &str) -> String {
    json!({
        "kind": "result",
        "record": {
            "schema": 1, "app": "0.4.0", "type": PAPER,
            "machine": "silhouette-cameo-2", "mapping": "2026-11-30", "blade": RATCHET,
            "blade_depth": 2, "cut_intent": "through", "date": "2026-12",
            "origin": "saved",
            "cut": [{ "speed": 5, "force": force, "passes": 1, "result": result }],
        },
        "local": {
            "id": id, "machine_id": machine.0, "material": PAPER,
            "at": "2026-12-01T10:00:00Z",
        },
    })
    .to_string()
        + "\n"
}

/// The first blade of two machines has one id: with two known angles they
/// are two blades all the same.
#[test]
fn the_blade_of_another_machine_with_another_angle_does_not_count() {
    // The angle here, the angle there, and whether its cuts count.
    for (here, there, counts) in [
        (Some(60.0), Some(45.0), false),
        (Some(60.0), Some(60.0), true),
        (Some(60.0), None, true),
        (None, Some(45.0), true),
        (None, None, true),
    ] {
        let d = dirs();
        let (mut s, m) = ready(&d);
        let info = s.profiles.plotters().into_iter().find(|p| p.id == GPGL);
        let other = s.machines.add(&info.unwrap(), false);
        s.machines.save(d.config.path()).unwrap();
        for (machine, first) in [(&m, here), (&other, there)] {
            let new = NewTool::Blade {
                numbered_cap: false,
                angle_deg: 30.0,
                offset_mm: 0.4,
                name: "30".into(),
            };
            s.add_tool(machine, new, first).unwrap();
        }
        let before = with(&s, &m, RATCHET);
        let lines: String = [(17, "too_shallow"), (20, "worked"), (21, "worked")]
            .map(|(f, r)| old_line(&format!("r{f}"), &other, f, r))
            .concat();
        std::fs::write(d.config.path().join("cut-log.jsonl"), lines).unwrap();
        let case = format!("{here:?} {there:?}");
        assert_eq!(with(&s, &m, RATCHET) != before, counts, "{case}");
        // The person still sees them among the cuts of the material.
        let got = run(
            &mut s,
            "materials.get",
            json!({ "id": PAPER, "machine": m.0 }),
        );
        let cuts = got["cuts"].as_array().unwrap();
        let theirs: Vec<bool> = (cuts.iter())
            .filter(|c| c["own"] == true)
            .map(|c| c["in_pool"] == true)
            .collect();
        assert_eq!(theirs, [counts; 3], "{case}");
    }
}

/// What agents and the cards read says whose cuts a suggestion is from.
#[test]
fn a_suggestion_says_that_it_is_from_another_blade() {
    let d = dirs();
    let (mut s, m) = ready(&d);
    let old = add_blade(&mut s, &m, 60.0, "Old");
    let forty = add_blade(&mut s, &m, 45.0, "45");
    // None that worked: Materials would show the numbers of that blade.
    cut(&mut s, &old, 12, Through::No);
    cut(&mut s, &old, 14, Through::No);
    let new = add_blade(&mut s, &m, 60.0, "New");
    let first = "From the starting guess.";
    let own = "From 2 cuts: 2 of yours and the starting guess.";
    let lent = "From 2 cuts: 2 of yours with another 60° blade and the starting guess.";
    for (blade, note, based_on) in [
        (&*new, json!(SAME_60), lent),
        (&*forty, json!(OTHER_BLADE_GUESS), first),
        (RATCHET, Value::Null, first),
        (&*old, Value::Null, own),
    ] {
        pick(&mut s, 0, blade);
        s.put_tool_in(&m, blade).unwrap();
        let set = run(&mut s, "job.set_material", json!({ "id": PAPER }));
        let wrong = json!({ "symptom": "not_through" });
        let wrong = run(&mut s, "job.troubleshoot", wrong);
        let get = run(&mut s, "materials.get", json!({ "id": PAPER }));
        let list = run(&mut s, "materials.list", json!({ "type": PAPER }));
        let row = (list["materials"].as_array().unwrap().iter()).find(|r| r["id"] == PAPER);
        for (what, got) in [
            ("job.set_material", &set["suggestion"]),
            ("job.troubleshoot", &wrong["settings"]["suggestion"]),
            ("materials.get", &get["pools"][0]["suggestion"]),
            ("materials.list", &row.unwrap()["suggestion"]),
        ] {
            assert!(got["force"].is_u64(), "{what}: {got}");
            assert_eq!(got["note"], note, "{what} {blade}");
            assert_eq!(got["based_on"], based_on, "{what} {blade}");
            assert_eq!(got.get("note").is_some(), !note.is_null(), "{what}");
        }
    }
    for id in [
        "job.set_material",
        "job.troubleshoot",
        "materials.get",
        "materials.list",
    ] {
        let text = flatcraft_engine::registry::get(id).unwrap().description();
        assert!(text.contains("note"), "{id}");
        assert!(text.contains("another blade"), "{id}");
    }
}

/// The same angle on another machine says nothing: it is another blade in
/// another plotter.
#[test]
fn another_machine_never_lends_its_cuts() {
    let d = dirs();
    let (mut s, m) = ready(&d);
    let info = s.profiles.plotters().into_iter().find(|p| p.id == GPGL);
    let other = s.machines.add(&info.unwrap(), false);
    s.machines.save(d.config.path()).unwrap();
    let theirs = add_blade(&mut s, &other, 60.0, "60");
    let ours = add_blade(&mut s, &m, 60.0, "60");
    let line = old_line("r1", &other, 14, "worked").replace(RATCHET, &theirs);
    let line = line.replace(r#""blade_depth":2,"#, "");
    std::fs::write(d.config.path().join("cut-log.jsonl"), line).unwrap();
    assert_eq!(with(&s, &other, &theirs).force, 14);
    let got = with(&s, &m, &ours);
    assert_eq!(
        (got.force, got.note.as_deref()),
        (15, Some(OTHER_BLADE_GUESS))
    );
}

/// "Something else went wrong" says nothing about the force: it is no cut,
/// neither to lend nor to stop borrowing.
#[test]
fn a_cut_that_went_wrong_otherwise_does_not_count() {
    let d = dirs();
    let (mut s, m) = ready(&d);
    let old = add_blade(&mut s, &m, 60.0, "Old");
    let new = add_blade(&mut s, &m, 60.0, "New");
    let wrong = |s: &mut Session, blade: &str| {
        pick(s, 0, blade);
        run(s, "job.send", json!({}));
        let entry = s.cut_log().entries.last().unwrap().id.clone();
        let answer = StepAnswer {
            step: 0,
            through: Through::Yes,
            backing: Some(Backing::No),
            something_else: true,
            blade_depth: None,
        };
        s.record_rating(&entry, &[answer], "", false).unwrap();
    };
    wrong(&mut s, &old);
    assert_eq!(with(&s, &m, &new).note.as_deref(), Some(OTHER_BLADE_GUESS));
    cut(&mut s, &old, 14, Through::Yes);
    wrong(&mut s, &new);
    let got = with(&s, &m, &new);
    assert_eq!((got.force, got.note.as_deref()), (14, Some(SAME_60)));
}

/// A blade borrows for each material on its own: its cuts of one say
/// nothing about another.
#[test]
fn a_blade_borrows_per_material() {
    const CARD: &str = "cardstock-light";
    let d = dirs();
    let (mut s, m) = ready(&d);
    let old = add_blade(&mut s, &m, 60.0, "Old");
    let new = add_blade(&mut s, &m, 60.0, "New");
    let note = |s: &mut Session, id: &str| {
        run(s, "job.set_material", json!({ "id": id }));
        pick(s, 0, &new);
        cuts(s).note
    };
    cut(&mut s, &old, 14, Through::Yes);
    assert_eq!(note(&mut s, PAPER).as_deref(), Some(SAME_60));
    assert_eq!(note(&mut s, CARD).as_deref(), Some(OTHER_BLADE_GUESS));
    // Its own cut of the card does not end what it borrows for the paper.
    cut(&mut s, &new, 25, Through::Yes);
    assert_eq!(note(&mut s, CARD), None);
    assert_eq!(note(&mut s, PAPER).as_deref(), Some(SAME_60));
}

/// Whose values they are is only a question with several blades: a pen is
/// none, and the values of a pen step are for no blade.
#[test]
fn a_blade_and_a_pen_write_no_blade_for_the_values() {
    let d = dirs();
    let (mut s, m) = ready(&d);
    let pen = NewTool::Pen {
        name: "Pen".into(),
        speed: 5,
        force: 5,
    };
    s.add_tool(&m, pen, None).unwrap();
    set(&mut s, json!({ "force": 14 }));
    assert_eq!(first(&s).values_for, None, "one blade and a pen");
    add_blade(&mut s, &m, 60.0, "60");
    run(&mut s, "steps.set", json!({ "id": 1, "tool": "pen" }));
    set(&mut s, json!({ "force": 9 }));
    assert_eq!((first(&s).force, &first(&s).values_for), (Some(9), &None));
    run(&mut s, "steps.set", json!({ "id": 1, "tool": "blade" }));
    set(&mut s, json!({ "force": 9 }));
    assert_eq!(first(&s).values_for.as_deref(), Some(RATCHET));
}

/// The values a preset change took come back with whose they are: that goes
/// with the force, whatever the person typed since.
#[test]
fn the_design_back_brings_back_whose_the_force_is() {
    // What was typed for the ratchet blade, what for the other one after
    // the change, and whose the values are in the end.
    for (was, since, theirs) in [
        (json!({ "force": 14 }), Value::Null, false),
        (json!({ "force": 14 }), json!({ "speed": 4 }), false),
        (json!({ "force": 14 }), json!({ "force": 9 }), true),
        (json!({ "speed": 3 }), Value::Null, false),
        (json!({ "speed": 3 }), json!({ "speed": 4 }), true),
    ] {
        let d = dirs();
        let (mut s, m) = ready(&d);
        let sixty = add_blade(&mut s, &m, 60.0, "60");
        set(&mut s, was.clone());
        let before = s.doc().document.job.clone();
        set(&mut s, json!({ "clear": true }));
        let after = s.doc().document.job.clone();
        assert_eq!(first(&s).values_for, None);
        if !since.is_null() {
            pick(&mut s, 0, &sixty);
            set(&mut s, since.clone());
            pick(&mut s, 0, RATCHET);
        }
        let doc = s.doc().id();
        s.design_back(doc, &before, &after).unwrap();
        let whose = if theirs { &*sixty } else { RATCHET };
        assert_eq!(
            first(&s).values_for.as_deref(),
            Some(whose),
            "{was} {since}"
        );
    }
}

/// The peel test in a new project cuts with the values of the design, and
/// they stay those of their blade.
#[test]
fn a_test_project_takes_over_whose_the_values_are() {
    use flatcraft_engine::test_project::{MatTest, open};
    let d = dirs();
    let (mut s, m) = ready(&d);
    let sixty = add_blade(&mut s, &m, 60.0, "60");
    pick(&mut s, 0, &sixty);
    set(&mut s, json!({ "force": 14 }));
    open(&mut s, &MatTest::Peel).unwrap();
    assert_eq!(s.docs.len(), 2);
    let step = first(&s);
    assert_eq!(
        (step.force, step.values_for.as_deref()),
        (Some(14), Some(&*sixty))
    );
}

/// A job built before it is frozen, like the offset series, is one of the
/// blade of its step too, whatever blade is in the machine.
#[test]
fn a_built_job_has_the_blade_of_its_step() {
    use flatcraft_engine::jobs::freeze::freeze_built;
    let d = dirs();
    // The offset series needs a preset that steers the knife.
    let dir = d.config.path().join("plotters");
    std::fs::create_dir_all(&dir).unwrap();
    let preset = format!(
        "id = \"mine\"\nname = \"mine\"\ninherits = \"{GPGL}\"\n\
         knife_compensation = {{ Host = {{ offset_mm = 0.45, pivot_threshold_deg = 0.0 }} }}\n"
    );
    std::fs::write(dir.join("mine.toml"), preset).unwrap();
    let (mut s, m) = ready(&d);
    let sixty = add_blade(&mut s, &m, 60.0, "60");
    let list = &mut s.machines.list;
    list.iter_mut().find(|x| x.id == m).unwrap().profile_id = "mine".into();
    let machine = s.machines.get(&m).unwrap().clone();
    run(&mut s, "job.set_plotter", json!({ "id": "mine" }));
    for blade in [&*sixty, RATCHET] {
        pick(&mut s, 0, blade);
        set(&mut s, json!({ "force": 14 }));
        let series = flatcraft_engine::calibrate::offset_series(&s, &[0.3, 0.5]).unwrap();
        let job = freeze_built(&s, s.doc().id(), &machine, series.into(), None).unwrap();
        assert_eq!(job.steps[0].blade.as_deref(), Some(blade));
        assert_eq!(job.steps[0].step.values_for.as_deref(), Some(blade));
        assert_eq!(job.steps[0].force, 14);
    }
}

/// The troubleshooter does not offer the values of another blade.
#[test]
fn the_last_good_cut_of_another_blade_has_no_fix() {
    let d = dirs();
    let (mut s, m) = ready(&d);
    let forty = add_blade(&mut s, &m, 45.0, "Old 45");
    let sixty = add_blade(&mut s, &m, 60.0, "60");
    cut(&mut s, &forty, 25, Through::Yes);
    set(&mut s, json!({ "force": 9 }));
    let ask = |s: &mut Session| {
        let got = run(s, "job.troubleshoot", json!({ "symptom": "not_through" }));
        let items = got["items"].as_array().unwrap();
        let item = items.iter().find(|i| i["check"] == "last_good").unwrap();
        (got["last_good"].clone(), item.clone())
    };
    let values = "Last good cut with this material: force 25, 1 pass, speed 10.";

    pick(&mut s, 0, &sixty);
    let (good, item) = ask(&mut s);
    assert_eq!(
        (&good["force"], &good["blade"]),
        (&json!(25), &json!("Old 45"))
    );
    assert_eq!(item["fixes"], json!([]));
    let why = "The job cut with Old 45, this step cuts with 60. The values of one blade do not fit another.";
    assert_eq!(
        item["blocked"],
        json!([{ "label": "Use these settings", "reason": why }])
    );
    let message = format!("{values} That was with Old 45.");
    assert_eq!(item["message"], message);

    // The same values as the step has now are none of its blade either.
    set(&mut s, json!({ "speed": 10, "force": 25, "passes": 1 }));
    assert_eq!(ask(&mut s).1["blocked"][0]["reason"], why);
    set(&mut s, json!({ "clear": true, "force": 9 }));

    // With its own blade all is as before.
    pick(&mut s, 0, &forty);
    let (good, item) = ask(&mut s);
    assert_eq!(good["blade"], "Old 45");
    assert_eq!(item["message"], values);
    assert_eq!(item["fixes"][0]["args"]["force"], 25);
    assert_eq!(item["blocked"], json!([]));

    pick(&mut s, 0, &sixty);
    s.remove_tool(&m, &forty).unwrap();
    let (good, item) = ask(&mut s);
    assert_eq!(good["blade"], "a blade you removed");
    assert_eq!(item["fixes"], json!([]));
    let text = flatcraft_engine::registry::get("job.troubleshoot").unwrap();
    assert!(text.description().contains("blade (the name of the blade"));
}

/// The person left the cut of the other blade out of the fit, and its
/// setting still gives the values: the note says so.
#[test]
fn a_lent_setting_has_its_note_when_its_cut_is_left_out() {
    use flatcraft_engine::materials::HiddenPoint;
    let d = dirs();
    let (mut s, m) = ready(&d);
    let old = add_blade(&mut s, &m, 60.0, "Old");
    let new = add_blade(&mut s, &m, 60.0, "New");
    cut(&mut s, &old, 14, Through::Yes);
    let record_id = s.cut_log().records()[0].local.id.clone();
    let point = HiddenPoint::Own { record_id, cut: 0 };
    s.set_hidden(point, true).unwrap();
    let got = with(&s, &m, &new);
    assert_eq!((got.force, got.note.as_deref()), (14, Some(SAME_60)));
    pick(&mut s, 0, &new);
    let set = run(&mut s, "job.set_material", json!({ "id": PAPER }));
    assert_eq!(
        set["suggestion"]["based_on"],
        "From your setting with another 60° blade."
    );
}

/// The angle of a blade is written when it goes too: it may have been rated
/// before the angle was in the log, or be rated only later.
#[test]
fn a_removed_blade_leaves_its_angle() {
    let d = dirs();
    let (mut s, m) = ready(&d);
    let old = add_blade(&mut s, &m, 60.0, "Old");
    let line = old_line("r1", &m, 14, "worked").replace(RATCHET, &old);
    let line = line.replace(r#""blade_depth":2,"#, "");
    std::fs::write(d.config.path().join("cut-log.jsonl"), line).unwrap();
    let new = add_blade(&mut s, &m, 60.0, "New");
    assert!(angle_lines(&d).is_empty());
    let gone = s.remove_tool(&m, &old).unwrap();
    let angle = angle_line(&m, &old, 60.0);
    assert_eq!(angle_lines(&d), [&*angle]);
    let got = with(&s, &m, &new);
    assert_eq!((got.force, got.note.as_deref()), (14, Some(SAME_60)));
    // Once is enough.
    s.put_tool_back(&m, gone).unwrap();
    s.remove_tool(&m, &old).unwrap();
    assert_eq!(angle_lines(&d), [&*angle]);
    // Nobody knows the angle of the ratchet blade, and a pen has none.
    let pen = NewTool::Pen {
        name: "Pen".into(),
        speed: 5,
        force: 5,
    };
    let pen = s.add_tool(&m, pen, None).unwrap();
    s.remove_tool(&m, &pen).unwrap();
    s.remove_tool(&m, RATCHET).unwrap();
    assert_eq!(angle_lines(&d), [&*angle]);
}

/// The id of the blade of the last step.
fn last_step(s: &Session) -> Step {
    s.doc().document.job.steps.last().unwrap().clone()
}

fn ladder(s: &mut Session) -> Value {
    run(s, "materials.force_ladder", json!({ "id": PAPER }))
}

/// A force ladder is for the blade the person picked for the active step,
/// not for the one that is in the machine. Without a pick its material leads
/// to the blade, as for any step.
#[test]
fn a_force_ladder_is_for_the_picked_blade() {
    let d = dirs();
    let (mut s, m) = ready(&d);
    let sixty = add_blade(&mut s, &m, 60.0, "60° blade");
    // A cut with the 60 degree blade, far from the shipped value.
    s.put_tool_in(&m, &sixty).unwrap();
    cut(&mut s, &sixty, 20, Through::Yes);
    s.doc_mut().document.job.steps[0].forget_tool();
    let of_sixty = ladder(&mut s)["forces"].clone();
    run(&mut s, "edit.undo", json!({}));
    s.put_tool_in(&m, RATCHET).unwrap();
    assert_eq!(ladder(&mut s)["forces"], of_sixty, "paper worked with it");
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "steps.set", json!({ "id": 1, "tool_id": RATCHET }));
    let of_ratchet = ladder(&mut s)["forces"].clone();
    run(&mut s, "edit.undo", json!({}));
    assert_ne!(of_sixty, of_ratchet);

    run(&mut s, "steps.set", json!({ "id": 1, "tool_id": sixty }));
    let r = ladder(&mut s);
    assert_eq!(r["forces"], of_sixty, "{r}");
    assert_eq!(r["blade"], "60° blade", "{r}");
    let step = last_step(&s);
    assert_eq!(step.tool_id.as_deref(), Some(&*sixty));

    // Cut and rated, the result and "Your setting" are of that blade.
    run(
        &mut s,
        "steps.remove",
        json!({ "id": 1, "objects": "delete" }),
    );
    run(&mut s, "job.send", json!({}));
    let entry = s.cut_log().entries.last().unwrap().clone();
    assert_eq!(entry.steps[0].blade.as_deref(), Some(&*sixty));
    let force = entry.steps[3].force;
    s.record_ladder(&entry.id, 0, &[(force, Some(CutResult::Worked))], "")
        .unwrap();
    let record = s.cut_log().records().last().unwrap().record.clone();
    assert_eq!(record.blade, sixty);
}

/// "Narrow it down" goes by the ladders of the same blade.
#[test]
fn narrow_it_down_is_for_the_picked_blade() {
    let d = dirs();
    let (mut s, m) = ready(&d);
    let sixty = add_blade(&mut s, &m, 60.0, "60° blade");
    run(&mut s, "steps.set", json!({ "id": 1, "tool_id": sixty }));
    ladder(&mut s);
    run(
        &mut s,
        "steps.remove",
        json!({ "id": 1, "objects": "delete" }),
    );
    run(&mut s, "job.send", json!({}));
    let entry = s.cut_log().entries.last().unwrap().clone();
    let answers: Vec<(u8, Option<CutResult>)> = (entry.steps.iter().enumerate())
        .map(|(i, x)| {
            let result = if i < 3 {
                CutResult::TooShallow
            } else {
                CutResult::Worked
            };
            (x.force, Some(result))
        })
        .collect();
    s.record_ladder(&entry.id, 0, &answers, "").unwrap();
    // The send put it into the machine; take it out again.
    s.put_tool_in(&m, RATCHET).unwrap();
    assert!(
        narrow_ladder(&s, PAPER, &m).is_ok(),
        "the step has the blade"
    );
    let id = s.doc().document.job.primary().id.0;
    run(&mut s, "steps.set", json!({ "id": id, "tool_id": null }));
    assert!(
        narrow_ladder(&s, PAPER, &m).is_ok(),
        "a square worked: the material leads to that blade"
    );
    run(&mut s, "steps.set", json!({ "id": id, "tool_id": RATCHET }));
    assert_eq!(
        narrow_ladder(&s, PAPER, &m),
        Err(NarrowWhy::NoRatedLadder),
        "the picked blade has none"
    );
}

/// A pen step has no blade to make a ladder for.
#[test]
fn a_ladder_from_a_pen_step_takes_no_tool() {
    let d = dirs();
    let (mut s, m) = ready(&d);
    let pen = NewTool::Pen {
        name: "Gel".into(),
        speed: 3,
        force: 7,
    };
    let gel = s.add_tool(&m, pen, None).unwrap();
    run(
        &mut s,
        "steps.set",
        json!({ "id": 1, "tool": "pen", "tool_id": gel }),
    );
    ladder(&mut s);
    let step = last_step(&s);
    assert_eq!((step.tool_id.as_deref(), &*step.tool_name), (None, ""));
}

/// A ladder that goes into a project of its own keeps the blade of the
/// design's step.
#[test]
fn a_ladder_project_keeps_the_picked_blade() {
    let d = dirs();
    let (mut s, m) = ready(&d);
    let sixty = add_blade(&mut s, &m, 60.0, "60° blade");
    run(&mut s, "steps.set", json!({ "id": 1, "tool_id": sixty }));
    let test = MatTest::Ladder {
        material: PAPER.into(),
        machine: Some(m),
        narrow: false,
    };
    test_project::open(&mut s, &test).unwrap();
    assert_eq!(s.docs.len(), 2);
    assert_eq!(first(&s).tool_id.as_deref(), Some(&*sixty));
}

/// The first step keeps its cap setting 3 while the blade has no cap, and
/// nothing of the job uses it.
#[test]
fn a_blade_without_a_cap_has_no_cap_setting() {
    let d = dirs();
    let (mut s, m) = ready(&d);
    let sixty = add_blade(&mut s, &m, 60.0, "60° blade");
    run(&mut s, "steps.set", json!({ "id": 1, "blade_setting": 3 }));
    let none = |s: &mut Session, what: &str| {
        assert_eq!(cuts(s).blade_depth, None, "{what}");
        let row = run(s, "steps.list", json!({}))["steps"][0].clone();
        assert_eq!(row["blade_setting"], 3, "the step keeps it: {row}");
        run(s, "job.send", json!({}));
        let log = s.cut_log();
        let step = &log.entries.last().unwrap().steps[0];
        assert_eq!(step.blade_depth, None, "{what}: {step:?}");
        assert!(
            !format!("{:?}", step.tool).contains('3'),
            "{what}: {:?}",
            step.tool
        );
    };
    run(&mut s, "steps.set", json!({ "id": 1, "tool_id": sixty }));
    none(&mut s, "picked");
    // A blade of another computer, like the 60 degree one.
    let step = &mut s.doc_mut().document.job.steps[0];
    step.tool_id = Some("blade-of-another-computer".into());
    step.tool_like = Some(ToolLike {
        angle_deg: Some(60.0),
        ..ToolLike::default()
    });
    none(&mut s, "similar");
    s.put_tool_in(&m, &sixty).unwrap();
    s.doc_mut().document.job.steps[0].forget_tool();
    none(&mut s, "Automatic");
    // The way back.
    run(&mut s, "steps.set", json!({ "id": 1, "tool_id": RATCHET }));
    assert_eq!(cuts(&s).blade_depth, Some(3));
}

#[test]
fn a_left_over_cap_setting_hides_no_cut_of_the_blade() {
    let d = dirs();
    let (mut s, m) = ready(&d);
    let sixty = add_blade(&mut s, &m, 60.0, "60° blade");
    s.put_tool_in(&m, &sixty).unwrap();
    cut(&mut s, &sixty, 17, Through::Yes);
    // Left over from a blade with a cap.
    s.doc_mut().document.job.steps[0].blade_setting = Some(3);
    assert_eq!(cuts(&s).force, 17);
}

#[test]
fn a_left_over_cap_setting_changes_no_suggestion() {
    let d = dirs();
    let (mut s, m) = ready(&d);
    let sixty = add_blade(&mut s, &m, 60.0, "60° blade");
    s.put_tool_in(&m, &sixty).unwrap();
    cut(&mut s, &sixty, 17, Through::No);
    let plain = cuts(&s);
    assert_eq!(plain.source, ValueSource::Suggestion);
    run(&mut s, "steps.set", json!({ "id": 1, "tool_id": RATCHET }));
    run(&mut s, "steps.set", json!({ "id": 1, "blade_setting": 3 }));
    run(&mut s, "steps.set", json!({ "id": 1, "tool_id": sixty }));
    let left = cuts(&s);
    assert_eq!(
        (left.speed, left.force, left.passes, left.note),
        (plain.speed, plain.force, plain.passes, plain.note)
    );
}

/// The pick of the active step is for what that step cuts: a ladder of
/// another material goes by its own.
#[test]
fn a_force_ladder_of_another_material_leaves_the_pick_alone() {
    let d = dirs();
    let (mut s, m) = ready(&d);
    let sixty = add_blade(&mut s, &m, 60.0, "60° blade");
    run(&mut s, "steps.set", json!({ "id": 1, "tool_id": sixty }));
    let other = "vellum";
    assert_eq!(ladder_blade(&s, PAPER, &m).as_deref(), Some(&*sixty));
    assert_eq!(ladder_blade(&s, other, &m).as_deref(), Some(RATCHET));
    let r = run(&mut s, "materials.force_ladder", json!({ "id": other }));
    assert_eq!(r["blade"], "Ratchet blade", "{r}");
    assert_eq!(last_step(&s).tool_id.as_deref(), Some(RATCHET));
    let test = MatTest::Ladder {
        material: other.into(),
        machine: Some(m),
        narrow: false,
    };
    test_project::open(&mut s, &test).unwrap();
    assert_eq!(first(&s).tool_id.as_deref(), Some(RATCHET));
}

/// Without a force, whose the values are goes over to the blade of now only
/// when none typed for another blade stays.
#[test]
fn a_speed_of_one_blade_is_not_said_for_another() {
    for (old, new, both) in [
        ("speed", "passes", json!({ "speed": 4, "passes": 2 })),
        ("passes", "speed", json!({ "passes": 2, "speed": 4 })),
    ] {
        let d = dirs();
        let (mut s, m) = ready(&d);
        let sixty = add_blade(&mut s, &m, 60.0, "60");
        let whose = |s: &Session| first(s).values_for.clone();
        set(&mut s, json!({ old: 3 }));
        assert_eq!(whose(&s).as_deref(), Some(RATCHET));
        pick(&mut s, 0, &sixty);
        set(&mut s, json!({ new: 2 }));
        assert_eq!(whose(&s).as_deref(), Some(RATCHET), "{old} stays");
        set(&mut s, json!({ new: 2, "force": null }));
        assert_eq!(whose(&s).as_deref(), Some(RATCHET), "{old} stays");
        // Nothing of before stays.
        set(&mut s, json!({ new: 2, old: null }));
        assert_eq!(whose(&s).as_deref(), Some(&*sixty), "{old} is gone");
        pick(&mut s, 0, RATCHET);
        set(&mut s, both);
        assert_eq!(whose(&s).as_deref(), Some(RATCHET), "both are new");
        // The force decides.
        pick(&mut s, 0, &sixty);
        set(&mut s, json!({ "force": 14 }));
        assert_eq!(whose(&s).as_deref(), Some(&*sixty));
    }
}
