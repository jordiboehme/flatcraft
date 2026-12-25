//! The material leads to the blade: a step with no blade picked takes the
//! one its material was last cut well with on this machine.

use crate::common;

use common::{Dirs, dirs, import_svg, own_type, run, session};
use flatcraft_core::document::{Step, StepId, Tool, ToolLike};
use flatcraft_device::ProfileStore;
use flatcraft_engine::Preferences;
use flatcraft_engine::cutlog::{self, CutEntry, CutLanguage};
use flatcraft_engine::jobs::{FrozenJob, freeze};
use flatcraft_engine::machine_tools::{FIRST_BLADE, NewTool, ToolChange};
use flatcraft_engine::machines::MachineId;
use flatcraft_engine::materials::{
    AddedResult, Backing, CutValues, NewMaterial, SaveFrom, StepAnswer, Through, ladder_blade,
};
use flatcraft_engine::session::Session;
use flatcraft_engine::step_tools::{StepTool, ToolWhy};
use flatcraft_materials::model::FactsOverride;
use flatcraft_materials::record::CutResult;
use jiff::tz::TimeZone;
use serde_json::{Value, json};

const GPGL: &str = "file-output-gpgl-cameo2";
const JINKA: &str = "jinka-xl-pro-721";
const RATCHET: &str = "silhouette-ratchet";
const FLOCK: &str = "heat-transfer-vinyl-flock";
const FLOCK_NAME: &str = "Heat transfer vinyl (flock)";
const PAPER: &str = "copy-paper";
const SQUARE: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="20mm" height="20mm" viewBox="0 0 20 20"><rect width="20" height="20"/></svg>"#;

struct Bench {
    d: Dirs,
    s: Session,
    m: MachineId,
    preset: &'static str,
}

/// File Output, a Cameo 2 to the material data, with a square of flock.
fn bench() -> Bench {
    let d = dirs();
    let mut s = session(&d);
    let m = s.machines.for_profile(GPGL).unwrap().id.clone();
    import_svg(&mut s, "square", SQUARE);
    run(&mut s, "job.set_plotter", json!({ "id": GPGL }));
    run(&mut s, "job.set_material", json!({ "id": FLOCK }));
    run(&mut s, "job.set_mirror", json!({ "mirror": "off" }));
    Bench {
        d,
        s,
        m,
        preset: GPGL,
    }
}

impl Bench {
    /// Another FlatCraft window on the same files.
    fn window(&self) -> Session {
        let dir = self.d.config.path().to_path_buf();
        let profiles = ProfileStore::load(&dir).unwrap();
        Session::new(profiles, Preferences::default(), false, dir)
    }

    /// Adds a blade; the one that is there is the 45° blade then.
    fn blade(&mut self, angle_deg: f64, name: &str) -> String {
        let new = NewTool::Blade {
            numbered_cap: false,
            angle_deg,
            offset_mm: 0.4,
            name: name.into(),
        };
        self.s.add_tool(&self.m, new, Some(45.0)).unwrap()
    }

    fn remove(&mut self, id: &str) {
        self.s.remove_tool(&self.m.clone(), id).unwrap();
    }

    fn first(&self) -> String {
        self.s.machines.get(&self.m).unwrap().tools[0].id.clone()
    }

    fn step(&mut self) -> &mut Step {
        &mut self.s.doc_mut().document.job.steps[0]
    }

    /// Cuts the design with the blade `id` and picks none again. The first
    /// blade is in the machine afterwards.
    fn cut(&mut self, id: &str) -> CutEntry {
        self.step().tool_id = Some(id.into());
        run(&mut self.s, "job.set_overrides", json!({ "force": 22 }));
        let entry = self.send();
        run(&mut self.s, "job.set_overrides", json!({ "clear": true }));
        self.step().forget_tool();
        let (m, first) = (self.m.clone(), self.first());
        self.s.put_tool_in(&m, &first).unwrap();
        entry
    }

    fn send(&mut self) -> CutEntry {
        run(&mut self.s, "job.send", json!({}));
        self.s.cut_log().entries.last().unwrap().clone()
    }

    fn worked(&mut self, id: &str) -> CutEntry {
        let e = self.cut(id);
        rate(&mut self.s, &e, 0, Through::Yes, Backing::No);
        e
    }

    /// The tool the step uses.
    fn uses(&self) -> StepTool {
        self.uses_for(&self.s.doc().document.job.steps[0])
    }

    fn uses_for(&self, step: &Step) -> StepTool {
        let preset = self.s.profiles.plotter(self.preset).unwrap();
        self.s.tool_of(step, &preset, Some(&self.m))
    }

    fn note(&self) -> String {
        let preset = self.s.profiles.plotter(self.preset).unwrap();
        let step = &self.s.doc().document.job.steps[0];
        let note = self.s.tool_note(step, &preset, Some(&self.m));
        note.unwrap_or_default()
    }

    fn frozen(&self) -> FrozenJob {
        let machine = self.s.machines.get(&self.m).unwrap();
        freeze(&self.s, self.s.doc().id(), machine, None, None).unwrap()
    }

    /// Changes the cut line of `entry` in the log, as another program would.
    fn edit(&self, entry: &CutEntry, change: impl Fn(&mut Value)) {
        let path = cutlog::path(self.d.config.path());
        let text = std::fs::read_to_string(&path).unwrap();
        let lines = text.lines().map(|l| {
            let mut v: Value = serde_json::from_str(l).unwrap();
            if v["kind"] == "cut" && v["id"] == json!(entry.id) {
                change(&mut v);
            }
            v.to_string() + "\n"
        });
        let text: String = lines.collect();
        std::fs::write(path, text).unwrap();
    }

    /// Logs a copy of `like` as `change` makes it and rates it "Worked".
    fn log(&mut self, like: &CutEntry, change: impl Fn(&mut CutEntry)) -> CutEntry {
        let mut e = like.clone();
        e.id = cutlog::new_id();
        change(&mut e);
        cutlog::append(self.d.config.path(), &e).unwrap();
        rate(&mut self.s, &e, 0, Through::Yes, Backing::No);
        e
    }
}

fn rate(s: &mut Session, e: &CutEntry, step: u32, through: Through, backing: Backing) {
    let answer = StepAnswer {
        step,
        through,
        backing: (through == Through::Yes).then_some(backing),
        something_else: false,
        blade_depth: None,
    };
    s.record_rating(&e.id, &[answer], "", false).unwrap();
}

/// The day of `e` as a sentence has it.
fn day(e: &CutEntry) -> String {
    let at: jiff::Timestamp = e.date.parse().unwrap();
    TimeZone::system()
        .to_datetime(at)
        .strftime("%-d %b")
        .to_string()
}

#[track_caller]
fn worked(tool: &StepTool, id: &str) {
    assert_eq!(tool.id.as_deref(), Some(id), "{tool:?}");
    assert!(matches!(tool.why, ToolWhy::Worked { .. }), "{tool:?}");
}

#[track_caller]
fn in_machine(tool: &StepTool, id: &str) {
    assert_eq!(tool.id.as_deref(), Some(id), "{tool:?}");
    assert_eq!(tool.why, ToolWhy::InMachine);
}

#[test]
fn flock_asks_for_the_blade_that_worked() {
    let mut b = bench();
    let sixty = b.blade(60.0, "60° blade");
    let first = b.first();
    in_machine(&b.uses(), &first);
    let e = b.worked(&sixty);
    let used = b.uses();
    worked(&used, &sixty);
    assert_eq!(used.offset_mm, Some(0.4), "with its offset");
    let ToolWhy::Worked { day: on, .. } = &used.why else {
        unreachable!()
    };
    assert_eq!(*on, day(&e));
    let note = format!("{FLOCK_NAME} worked with the 60° blade on {}.", day(&e));
    assert_eq!(b.note(), note);
    // The job is made with it, and agents are told.
    let job = b.frozen();
    assert_eq!(job.steps[0].tool_id.as_deref(), Some(&*sixty));
    assert_eq!(job.steps[0].offset_mm, Some(0.4));
    let row = run(&mut b.s, "steps.list", json!({}))["steps"][0].clone();
    assert_eq!(row["uses_tool_id"], json!(sixty), "{row}");
    assert!(row["tool_note"].as_str().unwrap().starts_with(&note));
    // Another material still takes the blade that is in.
    run(&mut b.s, "job.set_material", json!({ "id": PAPER }));
    in_machine(&b.uses(), &first);
}

#[test]
fn only_worked_counts() {
    let mut b = bench();
    let sixty = b.blade(60.0, "60° blade");
    let first = b.first();
    b.worked(&sixty);
    let e = b.cut(&first);
    worked(&b.uses(), &sixty);
    rate(&mut b.s, &e, 0, Through::Yes, Backing::Yes);
    let result = b.s.cut_log().records().last().unwrap().record.cut[0].result;
    assert_eq!(result, CutResult::TooDeep);
    worked(&b.uses(), &sixty);
    // A rating that is changed counts as it is now, both ways.
    rate(&mut b.s, &e, 0, Through::Yes, Backing::No);
    worked(&b.uses(), &first);
    rate(&mut b.s, &e, 0, Through::No, Backing::No);
    worked(&b.uses(), &sixty);
}

/// A cut the person took out of the journal says nothing any more, until it
/// is put back.
#[test]
fn a_cut_out_of_the_journal_does_not_count() {
    let mut b = bench();
    let sixty = b.blade(60.0, "60° blade");
    let first = b.first();
    let e = b.worked(&sixty);
    b.s.remove_cut_entries(std::slice::from_ref(&e.id)).unwrap();
    in_machine(&b.uses(), &first);
    b.s.restore_cut_entries(&[e.id]).unwrap();
    worked(&b.uses(), &sixty);
}

#[test]
fn the_pick_of_the_person_wins() {
    let mut b = bench();
    let sixty = b.blade(60.0, "60° blade");
    let first = b.first();
    run(&mut b.s, "steps.set", json!({ "id": 1, "tool_id": first }));
    let picked = b.s.doc().document.job.steps[0].clone();
    b.worked(&sixty);
    let used = b.uses_for(&picked);
    assert_eq!(
        (used.id.as_deref(), &used.why),
        (Some(&*first), &ToolWhy::Picked)
    );
    // A picked blade that nothing here is like: then the order counts, and
    // the line says both.
    let mut gone = picked;
    gone.tool_id = Some("blade-gone".into());
    gone.tool_name = "Kraft blade".into();
    gone.tool_like = None;
    worked(&b.uses_for(&gone), &sixty);
    *b.step() = gone;
    let note = b.note();
    let start = "This project used Kraft blade. This machine has no blade like it, so the step cuts with the 60° blade. Heat transfer vinyl (flock) worked with the 60° blade on ";
    assert!(note.starts_with(start), "{note}");
}

#[test]
fn a_removed_blade_leads_to_a_similar_one() {
    let mut b = bench();
    let gone = b.blade(60.0, "60° blade");
    let first = b.first();
    let e = b.worked(&gone);
    b.remove(&gone);
    // One blade is left: nothing to choose from.
    let used = b.uses();
    assert_eq!(
        (used.id.as_deref(), &used.why),
        (Some(&*first), &ToolWhy::OnlyOne)
    );
    b.blade(30.0, "30° blade");
    in_machine(&b.uses(), &first);
    let other = b.blade(60.0, "Sharp one");
    worked(&b.uses(), &other);
    assert_eq!(
        b.note(),
        format!(
            "{FLOCK_NAME} worked with another 60° blade on {}. The Sharp one is the closest one here.",
            day(&e)
        )
    );
    // One of the same name goes first, and nothing needs saying then.
    let same = b.blade(60.0, "60° blade");
    worked(&b.uses(), &same);
    assert_eq!(
        b.note(),
        format!("{FLOCK_NAME} worked with the 60° blade on {}.", day(&e))
    );
}

/// The same name on a blade of another angle is another blade.
#[test]
fn a_name_never_leads_to_another_angle() {
    let mut b = bench();
    let gone = b.blade(60.0, "Flock blade");
    b.worked(&gone);
    b.remove(&gone);
    b.blade(30.0, "Flock blade");
    let first = b.first();
    in_machine(&b.uses(), &first);
    let sixty = b.blade(60.0, "60° blade");
    worked(&b.uses(), &sixty);
}

/// The cut is rated only after its blade is gone: the log has the name and
/// the angle from the cut itself.
#[test]
fn a_blade_removed_before_its_first_rating_is_known() {
    let mut b = bench();
    let gone = b.blade(60.0, "Flock blade");
    let e = b.cut(&gone);
    b.remove(&gone);
    let like = b.blade(60.0, "60° blade");
    let named = b.blade(60.0, "flock  Blade");
    rate(&mut b.s, &e, 0, Through::Yes, Backing::No);
    worked(&b.uses(), &named);
    b.remove(&named);
    worked(&b.uses(), &like);
}

/// The name of a blade is logged with the step. A line without it loads, and
/// a machine without a list writes none.
#[test]
fn the_name_of_the_blade_is_logged() {
    let mut b = bench();
    let step = |b: &Bench| {
        let text = std::fs::read_to_string(cutlog::path(b.d.config.path())).unwrap();
        let mut cuts = text.lines().filter(|l| l.contains(r#""kind":"cut""#));
        let line: Value = serde_json::from_str(cuts.next_back().unwrap()).unwrap();
        line["steps"][0].clone()
    };
    b.send();
    assert!(step(&b).get("blade_name").is_none(), "{}", step(&b));
    let sixty = b.blade(60.0, "60° blade");
    let e = b.worked(&sixty);
    assert_eq!(step(&b)["blade_name"], "60° blade");
    b.edit(&e, |v| {
        v["steps"][0].as_object_mut().unwrap().remove("blade_name");
    });
    let log = b.s.cut_log();
    assert_eq!(log.diagnostics, Vec::<String>::new());
    assert_eq!(log.entries.len(), 2);
    worked(&b.uses(), &sixty);
    // A pen has no blade.
    let gel = NewTool::Pen {
        name: "Gel".into(),
        speed: 5,
        force: 10,
    };
    let m = b.m.clone();
    let gel = b.s.add_tool(&m, gel, None).unwrap();
    let before = b.step().clone();
    let pen = json!({ "id": 1, "tool": "pen", "tool_id": gel });
    run(&mut b.s, "steps.set", pen);
    b.send();
    assert_eq!(step(&b)["tool"], "pen");
    assert!(step(&b).get("blade_name").is_none(), "{}", step(&b));
    *b.step() = before;
    // Without the name the angle still finds one like it.
    b.remove(&sixty);
    b.blade(30.0, "30° blade");
    let other = b.blade(60.0, "60° blade");
    worked(&b.uses(), &other);
}

/// The text has the name the blade has now.
#[test]
fn a_renamed_blade_goes_by_its_name_of_now() {
    let mut b = bench();
    let sixty = b.blade(60.0, "60° blade");
    let e = b.worked(&sixty);
    let m = b.m.clone();
    b.s.change_tool(&m, &sixty, ToolChange::Name("Flock blade".into()))
        .unwrap();
    worked(&b.uses(), &sixty);
    assert_eq!(
        b.note(),
        format!("{FLOCK_NAME} worked with the Flock blade on {}.", day(&e))
    );
}

#[test]
fn another_machine_does_not_count() {
    let mut b = bench();
    let sixty = b.blade(60.0, "60° blade");
    let first = b.first();
    let e = b.cut(&first);
    // A cut that names no machine is of this one while it is the only one of
    // its model, and may be the other one's once there are two.
    b.log(&e, |e| {
        e.machine_id = None;
        e.steps[0].blade = Some(sixty.clone());
    });
    worked(&b.uses(), &sixty);
    let preset = b.s.profiles.plotters().into_iter().find(|p| p.id == GPGL);
    let twin = b.s.machines.add(&preset.unwrap(), false);
    b.s.machines.save(b.d.config.path()).unwrap();
    in_machine(&b.uses(), &first);
    b.log(&e, |e| {
        e.machine_id = Some(twin.clone());
        e.steps[0].blade = Some(sixty.clone());
    });
    in_machine(&b.uses(), &first);
}

/// The first blade has one id on every machine of a model. Of a machine that
/// is gone it counts only while its angle is not known to be another one.
#[test]
fn the_first_blade_of_a_machine_that_is_gone_needs_the_same_angle() {
    for (there, counts) in [(None, true), (Some(45.0), true), (Some(60.0), false)] {
        let mut b = bench();
        b.blade(30.0, "30° blade");
        let first = b.first();
        assert_eq!(first, RATCHET);
        let e = b.cut(&first);
        b.log(&e, |e| e.machine_id = Some(MachineId("gone".into())));
        if let Some(deg) = there {
            let path = cutlog::path(b.d.config.path());
            let line = json!({ "kind": "blade_angle", "machine_id": "gone", "blade": RATCHET, "angle_deg": deg });
            let text = std::fs::read_to_string(&path).unwrap() + &line.to_string() + "\n";
            std::fs::write(path, text).unwrap();
        }
        let used = b.uses();
        assert_eq!(used.id.as_deref(), Some(RATCHET));
        let says = matches!(used.why, ToolWhy::Worked { .. });
        assert_eq!(says, counts, "{there:?}: {used:?}");
    }
}

#[test]
fn it_works_without_material_data() {
    let mut b = bench();
    let like = b.send();
    b.preset = JINKA;
    let jinka = b.s.profiles.plotters().into_iter().find(|p| p.id == JINKA);
    b.m = b.s.machines.add(&jinka.unwrap(), false);
    b.s.machines.save(b.d.config.path()).unwrap();
    let sixty = b.blade(60.0, "60° blade");
    let first = b.first();
    assert_eq!(first, FIRST_BLADE);
    let m = b.m.clone();
    b.s.put_tool_in(&m, &sixty).unwrap();
    in_machine(&b.uses(), &sixty);
    let on_jinka = |e: &mut CutEntry, blade: Option<&str>| {
        e.plotter_id = JINKA.into();
        e.machine_id = Some(m.clone());
        e.language = CutLanguage::Hpgl;
        e.blade = blade.map(str::to_string);
        e.steps[0].blade.clone_from(&e.blade);
    };
    // An entry from before the list has no blade: it is of the first one.
    b.log(&like, |e| on_jinka(e, None));
    worked(&b.uses(), &first);
    b.log(&like, |e| on_jinka(e, Some(&sixty)));
    worked(&b.uses(), &sixty);
    let record = b.s.cut_log().records().last().unwrap().record.clone();
    assert_eq!(record.machine, "", "from the journal alone");
}

/// A pen step takes no tool from the journal, and a machine with one blade or
/// without a list goes on as before.
#[test]
fn with_one_blade_or_a_pen_nothing_changes() {
    let mut b = bench();
    let e = b.send();
    rate(&mut b.s, &e, 0, Through::Yes, Backing::No);
    let used = b.uses();
    assert_eq!((used.id.as_deref(), &used.why), (None, &ToolWhy::OnlyOne));
    assert_eq!(b.note(), "");
    let pen = NewTool::Pen {
        name: "Gel".into(),
        speed: 5,
        force: 10,
    };
    let m = b.m.clone();
    b.s.add_tool(&m, pen, None).unwrap();
    let used = b.uses();
    assert_eq!(
        (used.id.as_deref(), &used.why),
        (Some(RATCHET), &ToolWhy::OnlyOne)
    );
    assert_eq!(b.note(), "");
    let sixty = b.blade(60.0, "60° blade");
    b.worked(&sixty);
    b.step().tool = Tool::Pen;
    let used = b.uses();
    assert_eq!((used.id.as_deref(), &used.why), (None, &ToolWhy::OnlyOne));
}

/// Cuts a force ladder of flock with the blade `id` and nothing else. The
/// design and the blade in the machine are as before afterwards.
fn send_ladder(b: &mut Bench, id: &str) -> CutEntry {
    let before = b.s.doc().document.clone();
    b.step().tool_id = Some(id.into());
    run(&mut b.s, "materials.force_ladder", json!({ "id": FLOCK }));
    run(
        &mut b.s,
        "steps.remove",
        json!({ "id": 1, "objects": "delete" }),
    );
    let e = b.send();
    b.s.doc_mut().document = before;
    let (m, first) = (b.m.clone(), b.first());
    b.s.put_tool_in(&m, &first).unwrap();
    e
}

/// Rates the squares of the ladder `e` from the second one on.
fn rate_squares(b: &mut Bench, e: &CutEntry, results: &[CutResult]) {
    let squares: Vec<_> = (e.steps[1..].iter().zip(results))
        .map(|(s, r)| (s.force, Some(*r)))
        .collect();
    b.s.record_ladder(&e.id, 0, &squares, "").unwrap();
}

/// A force ladder with a square that worked leads to the blade it was cut
/// with, on the day it was cut.
#[test]
fn a_force_ladder_with_a_good_square_leads_to_its_blade() {
    use CutResult::{TooDeep, TooShallow, Worked};
    let mut b = bench();
    let sixty = b.blade(60.0, "60° blade");
    let first = b.first();
    let e = send_ladder(&mut b, &sixty);
    in_machine(&b.uses(), &first);
    rate_squares(&mut b, &e, &[TooShallow, TooDeep]);
    in_machine(&b.uses(), &first);
    rate_squares(&mut b, &e, &[TooShallow, Worked, TooDeep]);
    worked(&b.uses(), &sixty);
    b.edit(&e, |v| v["date"] = json!("2019-06-15T12:00:00Z"));
    assert_eq!(
        b.note(),
        format!("{FLOCK_NAME} worked with the 60° blade on 15 Jun 2019.")
    );
    // The rating is taken back.
    rate_squares(&mut b, &e, &[TooShallow, TooDeep, TooDeep]);
    in_machine(&b.uses(), &first);
    // A ladder on the test machine cut nothing.
    rate_squares(&mut b, &e, &[Worked]);
    worked(&b.uses(), &sixty);
    b.edit(&e, |v| v["target"] = json!({ "kind": "test" }));
    in_machine(&b.uses(), &first);
}

/// A ladder that names no blade was cut with the first one, and a ladder of
/// another machine leads to nothing.
#[test]
fn a_ladder_counts_for_its_blade_and_its_machine() {
    let mut b = bench();
    let sixty = b.blade(60.0, "60° blade");
    let first = b.first();
    let e = send_ladder(&mut b, &first);
    rate_squares(&mut b, &e, &[CutResult::Worked]);
    b.edit(&e, |v| {
        for run in v["steps"].as_array_mut().unwrap() {
            let run = run.as_object_mut().unwrap();
            run.remove("blade");
            run.remove("blade_name");
        }
    });
    let m = b.m.clone();
    b.s.put_tool_in(&m, &sixty).unwrap();
    assert!(b.s.cut_log().entries[0].steps[0].blade.is_none());
    worked(&b.uses(), &first);
    b.s.put_tool_in(&m, &first).unwrap();
    let e = send_ladder(&mut b, &sixty);
    rate_squares(&mut b, &e, &[CutResult::Worked]);
    worked(&b.uses(), &sixty);
    let preset = b.s.profiles.plotters().into_iter().find(|p| p.id == GPGL);
    let twin = b.s.machines.add(&preset.unwrap(), false);
    b.s.machines.save(b.d.config.path()).unwrap();
    worked(&b.uses(), &sixty);
    b.edit(&e, |v| v["machine_id"] = json!(twin.0));
    worked(&b.uses(), &first);
}

/// Of a ladder and a cut of the design the one that was cut last counts,
/// whichever was rated last.
#[test]
fn a_ladder_and_a_cut_count_by_their_day() {
    let mut b = bench();
    let sixty = b.blade(60.0, "60° blade");
    let first = b.first();
    let older = send_ladder(&mut b, &sixty);
    let cut = b.worked(&first);
    rate_squares(&mut b, &older, &[CutResult::Worked]);
    worked(&b.uses(), &first);
    let newer = send_ladder(&mut b, &sixty);
    worked(&b.uses(), &first);
    rate_squares(&mut b, &newer, &[CutResult::Worked]);
    worked(&b.uses(), &sixty);
    rate(&mut b.s, &cut, 0, Through::Yes, Backing::No);
    worked(&b.uses(), &sixty);
}

/// A ladder in the design keeps its blade when another ladder is rated, and
/// the next step follows that rating.
#[test]
fn the_next_step_follows_a_rated_ladder_and_a_ladder_does_not() {
    let mut b = bench();
    let sixty = b.blade(60.0, "60° blade");
    let first = b.first();
    let e = send_ladder(&mut b, &sixty);
    run(&mut b.s, "materials.force_ladder", json!({ "id": FLOCK }));
    let ladder = b.s.doc().document.job.steps.last().unwrap().clone();
    rate_squares(&mut b, &e, &[CutResult::Worked]);
    assert_eq!(b.uses_for(&ladder).id.as_deref(), Some(&*first));
    worked(&b.uses(), &sixty);
}

/// A test cut of the design leads to its blade; a result that was typed in
/// and a run on the test machine cut nothing here.
#[test]
fn only_what_was_cut_here_counts() {
    let mut b = bench();
    let sixty = b.blade(60.0, "60° blade");
    let e = b.cut(&sixty);
    let test = b.log(&e, |e| e.test_cut = true);
    worked(&b.uses(), &sixty);
    // A run on the test machine cut nothing.
    let first = b.first();
    b.edit(&test, |v| v["target"] = json!({ "kind": "test" }));
    in_machine(&b.uses(), &first);
    let result = AddedResult {
        material: FLOCK.into(),
        machine: b.m.clone(),
        blade: Some(sixty),
        blade_depth: None,
        speed: 4,
        force: 18,
        passes: 1,
        through: Through::Yes,
        backing: Some(Backing::No),
        month: "2026-12".into(),
        also_my_setting: true,
    };
    b.s.add_result(result).unwrap();
    in_machine(&b.uses(), &first);
}

/// Each step of a job counts for its own material and blade; of two that both
/// cut the material well the later one.
#[test]
fn every_step_of_a_job_counts() {
    let mut b = bench();
    let sixty = b.blade(60.0, "60° blade");
    let first = b.first();
    let e = b.cut(&first);
    let two = |e: &mut CutEntry, id: &str| {
        e.id = cutlog::new_id();
        let mut second = e.steps[0].clone();
        second.blade = Some(id.into());
        second.step_id = Some(2);
        e.steps.push(second);
    };
    // Paper with the first blade, then flock with the other one.
    let mut job = e.clone();
    two(&mut job, &sixty);
    job.material_id = PAPER.into();
    job.steps[0].material_id = PAPER.into();
    cutlog::append(b.d.config.path(), &job).unwrap();
    rate(&mut b.s, &job, 0, Through::Yes, Backing::No);
    in_machine(&b.uses(), &first);
    rate(&mut b.s, &job, 1, Through::Yes, Backing::No);
    worked(&b.uses(), &sixty);
    let paper = Step::new(StepId(1), "a", PAPER);
    worked(&b.uses_for(&paper), &first);
    // Flock with both in one job.
    let mut job = e.clone();
    two(&mut job, &sixty);
    job.steps.swap(0, 1);
    cutlog::append(b.d.config.path(), &job).unwrap();
    rate(&mut b.s, &job, 1, Through::Yes, Backing::No);
    rate(&mut b.s, &job, 0, Through::Yes, Backing::No);
    worked(&b.uses(), &first);
}

/// The material counts by its id: another one of the same name has its own
/// memory, a new name changes nothing, and a deleted one keeps its blade.
#[test]
fn the_material_counts_and_not_its_name() {
    let mut b = bench();
    own_type(b.d.config.path(), FLOCK, "own-flock", FLOCK_NAME, |t| t);
    b.s.reload_materials();
    let sixty = b.blade(60.0, "60° blade");
    let first = b.first();
    b.worked(&sixty);
    run(&mut b.s, "job.set_material", json!({ "id": "own-flock" }));
    in_machine(&b.uses(), &first);
    b.worked(&sixty);
    own_type(b.d.config.path(), FLOCK, "own-flock", "Fluffy", |t| t);
    b.s.reload_materials();
    worked(&b.uses(), &sixty);
    assert!(b.note().starts_with("Fluffy worked with the 60° blade"));
    b.s.delete_material("own-flock").unwrap();
    worked(&b.uses(), &sixty);
    let note = b.note();
    assert!(note.contains(" worked with the 60° blade on "), "{note}");
    assert!(!note.contains("own-flock"), "{note}");
}

/// An own product that is linked to a built-in one shares its cuts.
#[test]
fn a_linked_material_shares_its_memory() {
    const ORACAL: &str = "orafol-oracal-651-eu";
    let mut b = bench();
    let sixty = b.blade(60.0, "60° blade");
    let first = b.first();
    let own = NewMaterial {
        name: "ORACAL 651 from the shop".into(),
        brand: Some("ORAFOL".into()),
        type_id: "adhesive-vinyl-permanent".into(),
        facts: FactsOverride::default(),
        new_kind: false,
        cleared: Default::default(),
    };
    let own = b.s.new_material(own).unwrap();
    run(&mut b.s, "job.set_material", json!({ "id": own }));
    b.worked(&sixty);
    let shipped = Step::new(StepId(1), "a", ORACAL);
    in_machine(&b.uses_for(&shipped), &first);
    b.s.link(&own, ORACAL).unwrap();
    worked(&b.uses_for(&shipped), &sixty);
    worked(&b.uses(), &sixty);
    // The pick of a step counts for a ladder of either.
    b.step().tool_id = Some(first.clone());
    for id in [&*own, ORACAL] {
        assert_eq!(ladder_blade(&b.s, id, &b.m), Some(first.clone()), "{id}");
    }
}

/// A rating of another window counts here at once.
#[test]
fn another_window_rates() {
    let mut b = bench();
    let sixty = b.blade(60.0, "60° blade");
    let first = b.first();
    let e = b.cut(&sixty);
    in_machine(&b.uses(), &first);
    let mut other = b.window();
    rate(&mut other, &e, 0, Through::Yes, Backing::No);
    worked(&b.uses(), &sixty);
}

/// A force typed on Automatic is for the blade it names then, and stays with
/// that one when a rating leads to another.
#[test]
fn a_typed_force_stays_with_its_blade() {
    let mut b = bench();
    let sixty = b.blade(60.0, "60° blade");
    let first = b.first();
    let e = b.cut(&first);
    b.worked(&sixty);
    let set = run(&mut b.s, "steps.set", json!({ "id": 1, "force": 21 }));
    assert_eq!(set["values_for"], "60° blade", "{set}");
    assert_eq!(set["values_note"], Value::Null, "{set}");
    b.log(&e, |_| {});
    worked(&b.uses(), &first);
    let row = run(&mut b.s, "steps.list", json!({}))["steps"][0].clone();
    assert_eq!(row["force"], 21, "{row}");
    let note = row["values_note"].as_str().unwrap();
    assert!(note.contains("was set for the 60° blade"), "{note}");
}

/// Undo brings a force back only for the blade it was in use with, also when
/// the material leads to the blade.
#[test]
fn undo_keeps_a_force_with_its_blade() {
    let mut b = bench();
    let sixty = b.blade(60.0, "60° blade");
    let first = b.first();
    let e = b.cut(&first);
    b.worked(&sixty);
    run(&mut b.s, "steps.set", json!({ "id": 1, "force": 21 }));
    run(&mut b.s, "steps.set", json!({ "id": 1, "force": null }));
    run(&mut b.s, "edit.undo", json!({}));
    assert_eq!(b.step().force, Some(21), "the same blade");
    run(&mut b.s, "steps.set", json!({ "id": 1, "force": null }));
    b.log(&e, |_| {});
    worked(&b.uses(), &first);
    run(&mut b.s, "edit.undo", json!({}));
    assert_eq!(b.step().force, None, "another blade now");
}

/// A force ladder is cut with the blade its material leads to, and its forces
/// are those of that blade.
#[test]
fn a_force_ladder_follows_the_material() {
    let mut b = bench();
    let sixty = b.blade(60.0, "60° blade");
    let first = b.first();
    b.worked(&sixty);
    let ladder = |b: &mut Bench| {
        let r = run(&mut b.s, "materials.force_ladder", json!({ "id": FLOCK }));
        run(&mut b.s, "edit.undo", json!({}));
        (r["blade"].clone(), r["forces"].clone())
    };
    // The active step cuts another material: the ladder's own counts.
    run(&mut b.s, "job.set_material", json!({ "id": PAPER }));
    in_machine(&b.uses(), &first);
    let automatic = ladder(&mut b);
    run(&mut b.s, "steps.set", json!({ "id": 1, "tool_id": sixty }));
    assert_eq!(automatic, ladder(&mut b));
    assert_eq!(automatic.0, "60° blade");
}

/// "12 Dec", and the year when it is not this one, both by the local day.
#[test]
fn a_day_of_another_year_says_the_year() {
    let tz = |h: i8| TimeZone::fixed(jiff::tz::offset(h));
    let now = "2026-12-25T10:00:00Z".parse().unwrap();
    let words = |date: &str, h| cutlog::day_in_words(date, now, &tz(h));
    assert_eq!(words("2026-12-12T10:00:00Z", 0), "12 Dec");
    assert_eq!(words("2026-03-02T10:00:00Z", 0), "2 Mar");
    assert_eq!(words("2025-12-12T10:00:00Z", 0), "12 Dec 2025");
    assert_eq!(words("2025-12-31T23:30:00Z", 0), "31 Dec 2025");
    assert_eq!(words("2025-12-31T23:30:00Z", 1), "1 Jan");
    assert_eq!(words("not a date", 0), "not a date");

    let mut b = bench();
    let sixty = b.blade(60.0, "60° blade");
    let e = b.worked(&sixty);
    b.edit(&e, |v| v["date"] = json!("2019-06-15T12:00:00Z"));
    assert_eq!(
        b.note(),
        format!("{FLOCK_NAME} worked with the 60° blade on 15 Jun 2019.")
    );
}

/// The forces of a ladder are made for one blade. Neither a rating nor
/// another blade in the machine gives it another one afterwards.
#[test]
fn a_force_ladder_keeps_its_blade_after_a_rating() {
    let last = |b: &Bench| b.s.doc().document.job.steps.last().unwrap().clone();
    let mut b = bench();
    let sixty = b.blade(60.0, "60° blade");
    let first = b.first();
    let e = b.cut(&first);
    let before = b.s.doc().document.clone();
    let r = run(&mut b.s, "materials.force_ladder", json!({ "id": FLOCK }));
    assert_eq!(r["blade"], "45° blade");
    b.log(&e, |e| e.steps[0].blade = Some(sixty.clone()));
    worked(&b.uses(), &sixty);
    assert_eq!(b.uses_for(&last(&b)).id.as_deref(), Some(&*first));
    // One undo takes the ladder back with its blade.
    run(&mut b.s, "edit.undo", json!({}));
    assert_eq!(b.s.doc().document.job, before.job);
    assert_eq!(b.s.doc().document.objects.len(), before.objects.len());

    let mut b = bench();
    let sixty = b.blade(60.0, "60° blade");
    let (m, first) = (b.m.clone(), b.first());
    run(&mut b.s, "materials.force_ladder", json!({ "id": FLOCK }));
    b.s.put_tool_in(&m, &sixty).unwrap();
    in_machine(&b.uses(), &sixty);
    assert_eq!(b.uses_for(&last(&b)).id.as_deref(), Some(&*first));

    // A picked blade of another computer: the one like it stays, too.
    let mut b = bench();
    let sixty = b.blade(60.0, "60° blade");
    let step = b.step();
    step.tool_id = Some("blade-elsewhere".into());
    step.tool_name = "Flock blade".into();
    step.tool_like = Some(ToolLike {
        angle_deg: Some(60.0),
        ..Default::default()
    });
    run(&mut b.s, "materials.force_ladder", json!({ "id": FLOCK }));
    assert_eq!(last(&b).tool_id, Some(sixty));

    // With one blade nothing is picked.
    let mut b = bench();
    run(&mut b.s, "materials.force_ladder", json!({ "id": FLOCK }));
    assert_eq!(last(&b).tool_id, None);
}

/// What Materials says of a material is for the blade a step without a pick
/// cuts it with: an agent that takes the force from `materials.get` sets it
/// for that blade.
#[test]
fn materials_shows_the_numbers_of_the_blade_a_job_uses() {
    let mut b = bench();
    let get = |b: &mut Bench, id: &str| run(&mut b.s, "materials.get", json!({ "id": id }));
    let list = |b: &mut Bench, id: &str| {
        let r = run(&mut b.s, "materials.list", json!({}));
        let rows = r["materials"].as_array().unwrap().clone();
        rows.into_iter().find(|r| r["id"] == json!(id)).unwrap()
    };
    // One blade has no name beside its numbers.
    assert!(get(&mut b, FLOCK).get("blade").is_none());
    assert!(list(&mut b, FLOCK).get("blade").is_none());

    let sixty = b.blade(60.0, "60° blade");
    let first = b.first();
    assert_eq!(get(&mut b, FLOCK)["blade"], "45° blade");
    b.worked(&sixty);
    let (one, row) = (get(&mut b, FLOCK), list(&mut b, FLOCK));
    for v in [&one, &row] {
        assert_eq!(v["blade"], "60° blade", "{v}");
    }
    assert_eq!(one["setting"]["active"]["force"], 22, "{one}");
    assert_eq!(row["setting"]["force"], 22, "{row}");
    let suggested = &one["pools"][0];
    assert_eq!(suggested["pool"]["blade"], json!(sixty));
    assert_eq!(suggested["suggestion"]["force"], row["suggestion"]["force"]);
    // Another material still has the blade in the machine.
    assert_eq!(get(&mut b, PAPER)["blade"], "45° blade");
    assert_eq!(list(&mut b, PAPER)["blade"], "45° blade");

    // The force goes on a step without a pick: it is for the blade it uses.
    let force = suggested["suggestion"]["force"].clone();
    run(&mut b.s, "job.set_overrides", json!({ "force": force }));
    worked(&b.uses(), &sixty);
    assert_eq!(b.step().values_for.as_deref(), Some(&*sixty));
    let steps = run(&mut b.s, "steps.list", json!({}));
    assert_eq!(steps["steps"][0]["values_note"], Value::Null, "{steps}");
    // The person picks the other blade: the numbers of Materials stay.
    run(&mut b.s, "steps.set", json!({ "id": 1, "tool_id": first }));
    assert_eq!(get(&mut b, FLOCK)["blade"], "60° blade");
}

/// A result and a setting saved for a material are of the blade its numbers
/// are for, or of the one the window showed.
#[test]
fn saved_results_are_of_the_blade_the_material_leads_to() {
    let mut b = bench();
    let sixty = b.blade(60.0, "60° blade");
    let first = b.first();
    b.worked(&sixty);
    let m = b.m.clone();
    let added = |blade: Option<&str>| AddedResult {
        material: FLOCK.into(),
        machine: m.clone(),
        blade: blade.map(str::to_string),
        blade_depth: None,
        speed: 4,
        force: 18,
        passes: 1,
        through: Through::Yes,
        backing: Some(Backing::No),
        month: "2026-12".into(),
        also_my_setting: true,
    };
    let last = |b: &Bench, n: usize| -> Vec<String> {
        let log = b.s.cut_log();
        let of = log.records().iter().rev().take(n);
        of.map(|r| r.record.blade.clone()).collect()
    };
    b.s.add_result(added(None)).unwrap();
    assert_eq!(last(&b, 2), [sixty.clone(), sixty.clone()]);
    let one = run(&mut b.s, "materials.get", json!({ "id": FLOCK }));
    assert_eq!(one["setting"]["active"]["force"], 18, "{one}");
    b.s.add_result(added(Some(RATCHET))).unwrap();
    assert_eq!(last(&b, 2), [RATCHET, RATCHET]);

    let v = CutValues {
        speed: 4,
        force: 19,
        passes: 1,
        blade_depth: None,
    };
    let job = SaveFrom::Job { force_typed: true };
    b.s.save_as_my_setting(FLOCK, &m, v, job.clone()).unwrap();
    assert_eq!(last(&b, 1), [sixty]);
    b.s.save_as_my_setting(PAPER, &m, v, job).unwrap();
    assert_eq!(last(&b, 1), [RATCHET]);
    in_machine(&b.uses_for(&Step::new(StepId(1), "a", PAPER)), &first);
}
