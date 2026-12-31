//! The foot of the ticked designs in Jobs: what is ticked, the packed sheet
//! in the preview, "Cut together" with its menu, "Edit in Layout" and the
//! mirror question.

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};

use egui::Key;
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use flatcraft::ui::jobs::Pick;
use flatcraft::ui::jobs::again;
use flatcraft::ui::jobs::cut_list as list;
use flatcraft::ui::jobs::together::{
    CUT, CUT_MENU, GAP, LAYOUT, MIRROR_CHANGED, PACKING, PAUSE, PLAN_CRASHED, PLANNING, Packer,
    SHOW_SHEET, TURN, back_note, no_plan_text, sum_text,
};
use flatcraft::ui::jobs::tree::RowKey;
use flatcraft::ui::rails::SidePanel;
use flatcraft::ui::save_file::ITEM;
use flatcraft::ui::{Action, Workspace, cut, cut_bar};
use flatcraft_core::document::{Mirror, ObjectId};
use flatcraft_device::ProfileStore;
use flatcraft_device::link::fake::FakeFinder;
use flatcraft_engine::cut_list::ticks::Row;
use flatcraft_engine::cut_list::{CutDesign, CutList, Entry, EntryId, store, take};
use flatcraft_engine::cutlog::{self, Target};
use flatcraft_engine::jobs::JobId;
use flatcraft_engine::jobs::state::{JobState, JobView, StepState};
use flatcraft_engine::jobs::stored;
use flatcraft_engine::machines::MachineId;
use flatcraft_engine::mirror;
use flatcraft_engine::prefs::Preferences;
use flatcraft_engine::session::{Origin, Session, UnlockedHook};
use flatcraft_mcp::SharedSession;
use serde_json::{Value, json};

use crate::common::{
    self, AppHarness, FakePicker, RunPlan as _, app, app_mut, click_at, double_click_at,
    harness_sized, harness_with,
    jobs::{Clock, harness_with_clock, past_quiet, step_until, test_machine},
    session,
};
use crate::cut_list::{
    button, card_says, field, leak, logged, notes, number, quick_click, steps, tick, type_into,
};

const ROLL: &str = "no-mat";
const MAT: &str = "mat-12x12";
/// Room for a long piece only when it is turned.
const MAT_LONG: &str = "mat-12x24";
const CARD: &str = "cardstock-light";
const IRON_ON: &str = "heat-transfer-vinyl";

/// A design for the list: its name, size in mm and number.
type Design = (&'static str, f64, f64, u32);

/// 49 x 37 mm each: five beside each other and three under them with a gap
/// of 5 mm.
const THREE: [Design; 3] = [
    ("Rocket", 49.0, 37.0, 4),
    ("Star", 49.0, 37.0, 3),
    ("Moon", 49.0, 37.0, 1),
];
/// The design with a hole no plotter can cut.
const DOTTED: &str = "Dotted";
/// Six of them fill the mat.
const LARGE: [Design; 1] = [("Rocket", 140.0, 90.0, 8)];

fn run(s: &SharedSession, cmd: &str, params: Value) -> Value {
    let done = s.lock().unwrap().execute(cmd, params, Origin::User);
    done.unwrap()
}

/// Puts `designs` on the list of `s`, the first on top, as rectangles of
/// `material` on `media`. Their ids are their names in lower case.
fn fill(s: &SharedSession, machine: &MachineId, media: &str, material: &str, designs: &[Design]) {
    fill_of(s, machine, media, material, designs, false);
}

fn fill_of(
    s: &SharedSession,
    machine: &MachineId,
    media: &str,
    material: &str,
    designs: &[Design],
    two: bool,
) {
    run(s, "job.set_media", json!({ "id": media }));
    run(s, "job.set_material", json!({ "id": material }));
    let step = s.lock().unwrap().doc().document.job.steps[0].id.0;
    let values = json!({ "id": step, "speed": 5, "force": 10, "passes": 1 });
    run(s, "steps.set", values);
    for (i, (name, w, h, count)) in designs.iter().enumerate() {
        // A hole smaller than a step of the plotter.
        let hole = match *name {
            DOTTED => r#"<path d="M5 5h.01v.01h-.01z"/>"#,
            _ => "",
        };
        let svg = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="{w}mm" height="{h}mm" viewBox="0 0 {w} {h}"><path d="M0 0h{w}v{h}h-{w}z"/>{hole}</svg>"#
        );
        let made = run(s, "object.import_svg", json!({ "svg": svg, "name": name }));
        let id = made["id"].as_u64().unwrap();
        let mut only = BTreeSet::from([ObjectId(id)]);
        if two {
            let hole = r#"<svg xmlns="http://www.w3.org/2000/svg" width="9mm" height="9mm" viewBox="0 0 9 9"><path d="M0 0h9v9h-9z"/></svg>"#;
            let hole = run(
                s,
                "object.import_svg",
                json!({ "svg": hole, "name": "hole" }),
            );
            let hole = hole["id"].as_u64().unwrap();
            let second = run(s, "steps.add", json!({ "ids": [hole] }))["id"].clone();
            let values = json!({ "id": second, "speed": 5, "force": 10, "passes": 1 });
            run(s, "steps.set", values);
            only.insert(ObjectId(hole));
        }
        let taken = {
            let s = s.lock().unwrap();
            take::snapshot(&s, s.doc().id(), Some(only), Some(&machine.0)).unwrap()
        };
        let (entry, design, picture) = taken.finish().unwrap();
        let entry = Entry {
            id: EntryId(name.to_lowercase()),
            name: (*name).into(),
            date: format!("2026-12-27T10:{:02}:00Z", 59 - i),
            count: *count,
            ..entry
        };
        let list = &mut s.lock().unwrap().cut_list;
        list.add(entry, &design, &picture).unwrap();
    }
}

struct Window {
    dir: tempfile::TempDir,
    s: SharedSession,
    h: AppHarness,
    clock: Clock,
}

/// Jobs with `designs` on the list for the test machine.
fn window(media: &str, material: &str, designs: &[Design]) -> Window {
    window_of(media, material, designs, false)
}

/// [`window`], with `two` of designs with a second step that has a hole.
fn window_of(media: &str, material: &str, designs: &[Design], two: bool) -> Window {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let machine = test_machine(&s);
    fill_of(&s, &machine, media, material, designs, two);
    let (mut h, clock) = harness_with_clock(&dir, s.clone());
    h.ctx
        .global_style_mut(|st| st.interaction.tooltip_delay = 0.0);
    app_mut(&mut h).ui.workspace = Workspace::Jobs;
    h.run_plan();
    Window { dir, s, h, clock }
}

impl Window {
    fn tick_all(&mut self, designs: &[Design]) {
        for (name, ..) in designs {
            tick(&mut self.h, name);
        }
        self.h.run_plan();
    }

    fn press(&mut self, name: &str) {
        button(&self.h, name.into()).click();
        self.h.run_plan();
    }

    fn rest(&mut self) {
        *self.clock.lock().unwrap() += cut::SEND_REST;
        self.h.run_plan();
    }

    /// Long enough without a change that the cut of the sheet is planned.
    fn pause(&mut self) {
        *self.clock.lock().unwrap() += PAUSE;
        steps(&mut self.h, 4);
    }

    fn jobs(&self) -> Vec<JobView> {
        common::held::runner(&self.s).jobs()
    }

    fn ticked(&self) -> usize {
        app(&self.h).ui.jobs.cut.ticks.ticked().len()
    }

    fn on_disk(&self, name: &str) -> Entry {
        let list = CutList::load(self.dir.path());
        let entry = list.entries().iter().find(|e| e.name == name);
        entry.unwrap().clone()
    }
}

fn says(h: &AppHarness, text: &str) -> bool {
    h.query_by_label(text).is_some()
}

fn dimmed(h: &AppHarness, name: &str) -> bool {
    button(h, name.into()).accesskit_node().is_disabled()
}

fn made_of(j: &JobView) -> Vec<(String, u32)> {
    let designs = j.designs.iter();
    designs.map(|d| (d.name.clone(), d.count)).collect()
}

// ------------------------------------------------------------- the foot

#[test]
fn the_foot_says_what_is_ticked() {
    let mut w = window(ROLL, CARD, &THREE);
    let foot = |h: &AppHarness| h.query_by_role_and_label(Role::Button, CUT).is_some();
    assert!(!foot(&w.h), "a foot without a tick");
    w.tick_all(&THREE);
    let mut missing = Vec::new();
    for text in ["3 designs, 8 pieces", "265 x 79 mm of the roll"] {
        if !says(&w.h, text) {
            missing.push(text);
        }
    }
    // The preview shows the sheet: the machine and the roll above it, and
    // the size beside it.
    for text in ["265 mm", "79 mm"] {
        if !says(&w.h, text) {
            missing.push(text);
        }
    }
    assert!(missing.is_empty(), "{missing:?}");
    w.h.get_by_label_contains("Workbench test · Roll");
    assert!(foot(&w.h) && !dimmed(&w.h, CUT));

    type_into(&mut w.h, "Moon", "2");
    w.h.key_press(Key::Enter);
    w.h.run_plan();
    assert!(says(&w.h, "3 designs, 9 pieces"));
    for (name, ..) in THREE {
        tick(&mut w.h, name);
    }
    assert!(!foot(&w.h) && !says(&w.h, "265 mm"));
    assert_eq!(sum_text(1, 1), "1 design, 1 piece");
}

#[test]
fn six_of_eight_fit() {
    let mut w = window(MAT, CARD, &LARGE);
    w.tick_all(&LARGE);
    let mat = "6 of 8 pieces fit. 2 stay on the list for the next mat.";
    assert!(says(&w.h, mat), "{:?}", common::painted_texts(&w.h));
    w.press(CUT);
    assert_eq!(made_of(&w.jobs()[0]), [("Rocket".to_string(), 6)]);
    assert!(w.h.query_by_label_contains("2 of 8 left").is_some());
    assert_eq!((w.ticked(), w.on_disk("Rocket").left), (1, Some(2)));

    // As long as six of them and a bit.
    let long = {
        let s = w.s.lock().unwrap();
        let p = s.profiles.plotter("test-machine").unwrap();
        let m = p.media.iter().find(|m| m.id == ROLL).unwrap();
        (m.grid.height_mm / 6.0).floor() - 15.0
    };
    let roll = [("Rocket", 280.0, long, 8)];
    let mut w = window(ROLL, CARD, &roll);
    w.tick_all(&roll);
    let roll = "6 of 8 pieces fit. 2 stay on the list for the next piece of vinyl.";
    assert!(says(&w.h, roll), "{:?}", common::painted_texts(&w.h));
}

/// It is named with its size and the room there is, and never counts as
/// left for the next sheet.
#[test]
fn a_design_that_is_too_large() {
    let designs = [("Giant", 400.0, 320.0, 2), ("Star", 40.0, 30.0, 3)];
    let mut w = window(MAT, CARD, &designs);
    tick(&mut w.h, "Giant");
    w.h.get_by_label_contains("Giant is too large: 400 x 320 mm");
    assert!(w.h.query_by_label_contains("stay on the list").is_none());
    assert!(dimmed(&w.h, CUT) && dimmed(&w.h, LAYOUT));
    tick(&mut w.h, "Star");
    assert!(says(&w.h, "3 of 5 pieces fit."));
    w.press(CUT);
    assert_eq!(made_of(&w.jobs()[0]), [("Star".to_string(), 3)]);
    assert_eq!(w.on_disk("Giant").left, None);

    // One that only fits when it is turned names the switch.
    let designs = [("Banner", 400.0, 200.0, 1)];
    let mut w = window(ROLL, CARD, &designs);
    w.tick_all(&designs);
    assert!(!dimmed(&w.h, CUT));
    w.h.get_by_role_and_label(Role::CheckBox, TURN).click();
    w.h.run_plan();
    w.h.get_by_label_contains("Banner is 400 x 200 mm and there is room for");
    assert!(dimmed(&w.h, CUT));
    let lines = w.h.query_all_by_label_contains(TURN);
    assert!(lines.count() > 1, "the way out is named");
}

// ------------------------------------------------------------ the click

#[test]
fn one_click_one_job() {
    let mut w = window(ROLL, CARD, &THREE);
    w.tick_all(&THREE);
    let at = button(&w.h, CUT.into()).rect().center();
    double_click_at(&mut w.h, at);
    w.h.run_plan();
    let jobs = w.jobs();
    assert_eq!(jobs.len(), 1, "{jobs:?}");
    assert_eq!(jobs[0].name, "Rocket + 2 more");
    assert_eq!(w.ticked(), 0);
    assert!(app(&w.h).ui.jobs.picks(jobs[0].id));
    // Its card lists the designs.
    let row = w.h.get_by_role_and_label(Role::ListItem, "Rocket + 2 more");
    let at = row.rect().left_top() + egui::vec2(120.0, 8.0);
    assert!(card_says(&mut w.h, at, "Design: 4 x Rocket"));

    // What is left for the next sheet is never cut by the same double click.
    let mut w = window(MAT, CARD, &LARGE);
    w.tick_all(&LARGE);
    let at = button(&w.h, CUT.into()).rect().center();
    double_click_at(&mut w.h, at);
    w.h.run_plan();
    for _ in 0..3 {
        click_at(&mut w.h, at);
        w.h.run_plan();
    }
    assert_eq!((w.jobs().len(), w.ticked()), (1, 1));
    let at = button(&w.h, CUT.into()).rect().center();
    click_at(&mut w.h, at);
    assert_eq!(w.jobs().len(), 1);
    assert!(card_says(&mut w.h, at, again::JUST_RUN));
    w.rest();
    w.press(CUT);
    let counts: Vec<_> = w.jobs().iter().map(made_of).collect();
    let of = |n: u32| vec![("Rocket".to_string(), n)];
    assert_eq!(counts, [of(6), of(2)]);
    assert_eq!(w.ticked(), 0);
}

#[test]
fn cancel_brings_the_ticks_back() {
    let mut w = window(MAT, CARD, &LARGE);
    w.tick_all(&LARGE);
    w.press(CUT);
    assert_eq!(w.on_disk("Rocket").left, Some(2));
    let id = w.jobs()[0].id;
    step_until(&mut w.h, "the start check", |h| {
        !app(h).ui.start_check.cards.is_empty()
    });
    common::held::runner(&w.s).cancel(id);
    w.h.run_plan();
    let note = "Rocket x 6 was cancelled. Its designs are ticked again.";
    assert_eq!(notes(&w.h, note), 1);
    assert_eq!((w.ticked(), w.on_disk("Rocket").left), (1, None));
    assert!(says(&w.h, "1 design, 8 pieces"));

    // Once only, and nothing comes back for a job that is done.
    w.h.run_plan();
    assert_eq!(notes(&w.h, "ticked again"), 1);
}

/// The notes with `text`, whole.
fn told(h: &AppHarness, text: &str) -> Vec<String> {
    let all = app(h).ui.toasts.iter().map(|t| t.text.clone());
    all.filter(|t| t.contains(text)).collect()
}

const LOOK: &str = "Look at what is cut already before you cut them once more.";

/// A job that ended after something went out says so with the ticks, in one
/// note with the reason.
#[test]
fn ticks_of_a_job_that_broke_off_come_with_a_warning() {
    let running = || {
        let mut w = window(ROLL, CARD, &THREE);
        let hold = common::held::Hold::default();
        w.s.lock().unwrap().use_transports(Box::new(hold.clone()));
        w.tick_all(&THREE);
        w.press(CUT);
        let id = w.jobs()[0].id;
        let s = w.s.clone();
        step_until(&mut w.h, "the start check", |_| {
            matches!(common::held::job(&s, id).state, JobState::Waiting(_))
        });
        common::held::runner(&s)
            .start(id, Origin::User, false)
            .unwrap();
        step_until(
            &mut w.h,
            "the job runs",
            |_| matches!(common::held::job(&s, id).state, JobState::Running { progress, .. } if progress > 0.4),
        );
        assert_eq!(w.ticked(), 0);
        (w, hold, id)
    };
    let ended = |w: &mut Window| {
        step_until(&mut w.h, "the ticks are back", |h| {
            !app(h).ui.jobs.cut.ticks.ticked().is_empty()
        });
        steps(&mut w.h, 5);
        assert_eq!(w.ticked(), 3);
    };

    let (mut w, hold, _) = running();
    hold.jam();
    ended(&mut w);
    let all = told(&w.h, "Rocket + 2 more");
    assert_eq!(all.len(), 1, "one note: {all:?}");
    for text in [common::held::JAMMED, "Its designs are ticked again.", LOOK] {
        assert!(all[0].contains(text), "{all:?}");
    }

    let (mut w, hold, id) = running();
    common::held::runner(&w.s).stop(id);
    ended(&mut w);
    hold.release();
    let note = format!("Rocket + 2 more was stopped. Its designs are ticked again. {LOOK}");
    assert_eq!(told(&w.h, "Rocket + 2 more"), [note]);

    // A second step that failed before it was sent: the first one is cut.
    let mut view = w.jobs().remove(0);
    view.state = JobState::Failed("No plotter.".into());
    let of = |a, b| vec![("Step 1".to_string(), a), ("Step 2".to_string(), b)];
    view.steps = of(StepState::Done, StepState::Pending);
    assert!(back_note(&view.name, Some(&view)).ends_with(LOOK));
    view.steps = of(StepState::Pending, StepState::Pending);
    assert!(!back_note(&view.name, Some(&view)).contains(LOOK));
}

/// [`common::held::Hold`] on which a job can run again.
struct Repeats(common::held::Hold, std::path::PathBuf);

impl flatcraft_engine::jobs::TransportFactory for Repeats {
    fn open(
        &self,
        machine: &flatcraft_engine::machines::Machine,
        profile: &flatcraft_device::PlotterProfile,
        folder: Option<flatcraft_engine::jobs::runner::OutputFolder>,
        estimate_s: f64,
    ) -> Result<Box<dyn flatcraft_device::Transport + Send>, flatcraft_device::TransportError> {
        self.0.open(machine, profile, folder, estimate_s)
    }

    fn profile_now(&self, machine: &MachineId) -> Option<flatcraft_device::PlotterProfile> {
        common::held::preset_now(&self.1, machine)
    }
}

/// A job of `designs` on the test machine that was stopped while it was cut:
/// its pieces are back, and its log entry.
fn broken_off(media: &str, designs: &[Design]) -> (Window, common::held::Hold, String) {
    broken_off_of(media, designs, false)
}

/// [`broken_off`], with `two` of designs that are cut in two steps.
fn broken_off_of(
    media: &str,
    designs: &[Design],
    two: bool,
) -> (Window, common::held::Hold, String) {
    let mut w = window_of(media, CARD, designs, two);
    let hold = common::held::Hold::default();
    let transports = Repeats(hold.clone(), w.dir.path().into());
    w.s.lock().unwrap().use_transports(Box::new(transports));
    w.tick_all(designs);
    w.press(CUT);
    let id = waits_at_its_check(&mut w);
    let runner = common::held::runner(&w.s);
    runner.start(id, Origin::User, false).unwrap();
    step_until(
        &mut w.h,
        "the job runs",
        |_| matches!(runner.get(id).unwrap().state, JobState::Running { progress, .. } if progress > 0.4),
    );
    runner.stop(id);
    step_until(&mut w.h, "the ticks are back", |h| {
        notes(h, "ticked again") == 1
    });
    // Until the list is on the disk, too.
    w.h.run_plan();
    let entry = runner.get(id).unwrap().cut_log_entry.unwrap();
    (w, hold, entry)
}

/// Takes "Run it again" for the job `entry`; the new job at its check.
fn run_it_again(w: &mut Window, entry: &str) -> JobId {
    app_mut(&mut w.h).ui.jobs.picked = Some(Pick::new(RowKey::Entry(entry.into()), None));
    asked_again(w)
}

/// [`run_it_again`] for what is picked.
fn asked_again(w: &mut Window) -> JobId {
    w.rest();
    let before = w.jobs().len();
    w.h.run_plan();
    w.press(again::RUN_AGAIN);
    let s = w.s.clone();
    let newest = |s: &SharedSession| common::held::runner(s).jobs().pop().unwrap();
    step_until(&mut w.h, "the job is there again", |h| {
        common::held::runner(&s).jobs().len() > before
            && app(h).ui.jobs.running_again.is_none()
            && matches!(newest(&s).state, JobState::Waiting(_))
    });
    w.h.run_plan();
    newest(&s).id
}

fn runs_to_its_end(w: &mut Window, id: JobId) {
    let runner = common::held::runner(&w.s);
    runner.start(id, Origin::User, false).unwrap();
    step_until(&mut w.h, "the job is done", |_| {
        runner.get(id).unwrap().state == JobState::Done
    });
    // Until the list is on the disk, too.
    w.h.run_plan();
}

/// Its pieces are back on the list. Cut by "Run it again" they must not be
/// asked for a second time.
#[test]
fn run_it_again_counts_the_pieces_that_came_back() {
    // 6 of 8 fit.
    let (mut w, hold, entry) = broken_off(MAT, &LARGE);
    assert_eq!((w.ticked(), w.on_disk("Rocket").left), (1, None));
    let id = run_it_again(&mut w, &entry);
    hold.release();
    runs_to_its_end(&mut w, id);
    assert_eq!((w.ticked(), w.on_disk("Rocket").left), (1, Some(2)));
    assert_eq!(notes(&w.h, "ticked again"), 1, "only of the first job");
    // Nothing comes off for a job that ended well.
    let done = w.jobs().pop().unwrap().cut_log_entry.unwrap();
    let id = run_it_again(&mut w, &done);
    runs_to_its_end(&mut w, id);
    assert_eq!((w.ticked(), w.on_disk("Rocket").left), (1, Some(2)));

    // All of them fit: the ticks go as after "Cut together".
    let (mut w, hold, entry) = broken_off(ROLL, &THREE);
    assert_eq!(w.ticked(), 3);
    // It breaks off once more, and then it ends well.
    let id = run_it_again(&mut w, &entry);
    common::held::runner(&w.s).cancel(id);
    w.h.run_plan();
    assert_eq!(w.ticked(), 3);
    let id = run_it_again(&mut w, &entry);
    hold.release();
    runs_to_its_end(&mut w, id);
    assert_eq!(w.ticked(), 0);
    assert_eq!(w.on_disk("Rocket").left, None);
}

/// The person changed the list since the job broke off.
#[test]
fn run_it_again_takes_no_more_than_the_list_asks_for() {
    let (mut w, hold, entry) = broken_off(ROLL, &THREE);
    type_into(&mut w.h, "Rocket", "3");
    w.h.key_press(Key::Enter);
    type_into(&mut w.h, "Star", "5");
    w.h.key_press(Key::Enter);
    w.h.run_plan();
    w.press(&list::remove_name("Moon"));
    let id = run_it_again(&mut w, &entry);
    hold.release();
    runs_to_its_end(&mut w, id);
    assert_eq!(w.on_disk("Rocket").left, None);
    assert_eq!(w.on_disk("Star").left, Some(2));
    let ticked = app(&w.h).ui.jobs.cut.ticks.ticked().to_vec();
    assert_eq!(ticked, [Row::Entry(EntryId("star".into()))]);
    let list = CutList::load(w.dir.path());
    assert!(list.entries().iter().all(|e| e.name != "Moon"));
}

/// Whether the card of the job `id`, or of the entry it became, says that its
/// pieces stay on the cut list.
fn says_they_stay(w: &mut Window) -> bool {
    let rows = &app(&w.h).ui.jobs.rows;
    let row = rows.iter().find(|r| r.again_of.is_some()).unwrap();
    let name = row.name.clone();
    let nodes: Vec<_> =
        w.h.query_all_by_label(&name)
            .map(|n| n.rect().center())
            .collect();
    nodes
        .into_iter()
        .any(|at| card_says(&mut w.h, at, "Its pieces stay on the cut list."))
}

/// After a restart nobody knows any more what came back from the job.
#[test]
fn run_it_again_says_when_the_pieces_stay_on_the_list() {
    let (mut w, hold, entry) = broken_off(ROLL, &THREE);
    let mut later = next_start(w.dir.path());
    let ctx = later.h.ctx.clone();
    ctx.global_style_mut(|st| st.interaction.tooltip_delay = 0.0);
    let transports = Repeats(hold.clone(), later.dir.path().into());
    later.s.lock().unwrap().use_transports(Box::new(transports));
    // This run counts them.
    let id = run_it_again(&mut w, &entry);
    assert!(!says_they_stay(&mut w));
    hold.release();
    runs_to_its_end(&mut w, id);
    assert!(!says_they_stay(&mut w));

    let id = run_it_again(&mut later, &entry);
    assert!(says_they_stay(&mut later));
    runs_to_its_end(&mut later, id);
    assert!(says_they_stay(&mut later));
    // Not without its designs on the list.
    for (name, ..) in THREE {
        later.press(&list::remove_name(name));
    }
    assert!(!says_they_stay(&mut later));
}

/// One step of several cuts no piece whole.
#[test]
fn one_step_again_says_that_the_pieces_stay_on_the_list() {
    let (mut w, hold, entry) = broken_off_of(ROLL, &THREE, true);
    app_mut(&mut w.h).ui.jobs.picked = Some(Pick::new(RowKey::Entry(entry.clone()), Some(0)));
    let id = asked_again(&mut w);
    hold.release();
    runs_to_its_end(&mut w, id);
    assert!(says_they_stay(&mut w));
    assert_eq!(w.ticked(), 3);
}

/// Nothing went out: one note with the reason, and the row is as before the
/// click.
#[test]
fn a_job_that_cannot_be_planned_gives_its_ticks_back() {
    let mut w = window(MAT, CARD, &LARGE);
    w.tick_all(&LARGE);
    w.press(CUT);
    assert_eq!(w.on_disk("Rocket").left, Some(2));
    w.rest();
    w.s.lock().unwrap().unlocked_hook = Some(UnlockedHook(Arc::new(|what: &str| {
        assert_ne!(what, "job.send", "the planning breaks");
    })));
    w.press(CUT);
    let s = w.s.clone();
    step_until(&mut w.h, "the job fails", |_| {
        let jobs = common::held::runner(&s).jobs();
        jobs.iter().any(|j| matches!(j.state, JobState::Failed(_)))
    });
    w.h.run_plan();
    assert_eq!((w.ticked(), w.on_disk("Rocket").left), (1, Some(2)));
    let all = [told(&w.h, "ticked again"), told(&w.h, "internal")].concat();
    assert_eq!(all.len(), 2, "one note has both: {all:?}");
    assert_eq!(all[0], all[1]);
    assert!(all[0].contains("Rocket x 2 failed") && !all[0].contains(LOOK));
}

/// The job that waits is the one of the click, whatever happens to the list
/// meanwhile.
#[test]
fn a_waiting_job_stays_as_it_was() {
    let mut w = window(ROLL, CARD, &THREE);
    w.tick_all(&THREE);
    w.press(CUT);
    let id = w.jobs()[0].id;
    let waits = |s: &SharedSession, id: JobId| {
        let state = common::held::job(s, id).state;
        matches!(state, JobState::Waiting(_))
    };
    let s = w.s.clone();
    step_until(&mut w.h, "the start check", |_| waits(&s, id));
    let bytes = |s: &SharedSession| {
        let job = common::held::runner(s).frozen(id).unwrap();
        format!("{:?} {:?}", job.designs, job.steps[0].payload)
    };
    let before = bytes(&w.s);
    type_into(&mut w.h, "Rocket", "9");
    w.h.key_press(Key::Enter);
    w.h.run_plan();
    w.press(&list::remove_name("Star"));
    assert!(waits(&w.s, id) && before == bytes(&w.s));

    // Cancelled now, the one that is still there and untouched comes back.
    // A number typed since the click keeps its row as the person has it.
    common::held::runner(&w.s).cancel(id);
    w.h.run_plan();
    assert_eq!(w.ticked(), 1);
    assert!(says(&w.h, "1 design, 1 piece"));
}

// ---------------------------------------------------------- the packing

type Held = Arc<Mutex<Vec<Box<dyn FnOnce() + Send>>>>;

fn holding() -> (Held, Packer) {
    let held = Held::default();
    let jobs = Arc::clone(&held);
    let packer = Packer(Arc::new(move |job| {
        jobs.lock().unwrap().push(job);
        Ok(())
    }));
    (held, packer)
}

fn hold(h: &mut AppHarness) -> Held {
    let (held, packer) = holding();
    app_mut(h).ui.jobs.together.packer = packer;
    held
}

/// Holds the plannings; the packing goes on.
fn hold_plans(h: &mut AppHarness) -> Held {
    let (held, planner) = holding();
    app_mut(h).ui.jobs.together.planner = planner;
    held
}

fn run_held(held: &Held) -> usize {
    let jobs = std::mem::take(&mut *held.lock().unwrap());
    let n = jobs.len();
    jobs.into_iter().for_each(|job| job());
    n
}

#[test]
fn an_old_result_never_wins() {
    let mut w = window(ROLL, CARD, &THREE);
    let held = hold(&mut w.h);
    let ticks = |h: &mut AppHarness, name: &str| {
        button_tick(h, name);
        steps(h, 4);
    };
    ticks(&mut w.h, "Rocket");
    assert_eq!(held.lock().unwrap().len(), 1);
    ticks(&mut w.h, "Star");
    let mut jobs = std::mem::take(&mut *held.lock().unwrap());
    assert_eq!(jobs.len(), 2, "the newest does not wait for the old one");
    // The first one is asked for four pieces, the second one for seven.
    let (first, second) = (jobs.remove(0), jobs.remove(0));
    second();
    steps(&mut w.h, 3);
    let seven = "265 x 79 mm of the roll";
    assert!(says(&w.h, seven) && !dimmed(&w.h, CUT));
    first();
    steps(&mut w.h, 3);
    assert!(says(&w.h, seven) && !dimmed(&w.h, CUT));

    // While a newer one is packed the last one stays, and nothing is cut.
    ticks(&mut w.h, "Moon");
    assert!(says(&w.h, seven) && says(&w.h, "3 designs, 8 pieces"));
    assert!(dimmed(&w.h, CUT) && dimmed(&w.h, LAYOUT));
    let at = button(&w.h, CUT.into()).rect().center();
    w.h.hover_at(at);
    steps(&mut w.h, 4);
    assert!(w.h.query_by_label_contains(PACKING).is_some());
    quick_click(&mut w.h, at);
    assert!(w.jobs().is_empty());

    // Everything is unticked, then it answers: nothing shows.
    for name in ["Rocket", "Star", "Moon"] {
        ticks(&mut w.h, name);
    }
    for job in std::mem::take(&mut *held.lock().unwrap()) {
        job();
    }
    steps(&mut w.h, 3);
    ticks(&mut w.h, "Rocket");
    assert!(w.h.query_by_label_contains("mm of the roll").is_none());
}

// --------------------------------------------------------- the planning

/// The sheet shows and can be cut while its cut is still planned, and nothing
/// in the foot moves when the plan is there.
#[test]
fn the_sheet_never_waits_for_its_plan() {
    let mut w = window(ROLL, CARD, &THREE);
    let held = hold_plans(&mut w.h);
    w.tick_all(&THREE);
    let places = |h: &AppHarness| {
        let mut all = Vec::new();
        for name in [SHOW_SHEET, LAYOUT, CUT, CUT_MENU] {
            all.push((name, button(h, name.into()).rect()));
        }
        all.push((GAP, h.get_by_role_and_label(Role::TextInput, GAP).rect()));
        all
    };
    let ready = |h: &AppHarness| {
        for text in ["265 x 79 mm of the roll", "265 mm", "79 mm"] {
            assert!(says(h, text), "{text}: {:?}", common::painted_texts(h));
        }
        assert!(!dimmed(h, CUT) && !dimmed(h, LAYOUT));
    };
    ready(&w.h);
    assert!(held.lock().unwrap().is_empty(), "it waits for a pause");
    let before = places(&w.h);
    w.pause();
    assert_eq!(held.lock().unwrap().len(), 1);
    assert!(says(&w.h, PLANNING));
    ready(&w.h);
    assert_eq!(run_held(&held), 1);
    for _ in 0..5 {
        w.h.step();
        assert_eq!(places(&w.h), before);
    }
    assert!(!says(&w.h, PLANNING));
    ready(&w.h);
}

/// A warning only the plan knows comes with it, above the buttons.
#[test]
fn a_warning_of_the_plan_comes_with_it() {
    let mut w = window(MAT, CARD, &[(DOTTED, 49.0, 37.0, 2)]);
    let held = hold_plans(&mut w.h);
    tick(&mut w.h, DOTTED);
    w.pause();
    let place = |h: &AppHarness| button(h, CUT.into()).rect().left_top();
    let before = (common::painted_texts(&w.h), place(&w.h));
    let small = |texts: &[String]| {
        texts
            .iter()
            .any(|t| t.contains("has no area or is thinner"))
    };
    assert!(says(&w.h, PLANNING) && !small(&before.0), "{before:?}");
    assert_eq!(run_held(&held), 1);
    for _ in 0..5 {
        w.h.step();
        assert_eq!(place(&w.h), before.1, "the button moved");
    }
    let after = common::painted_texts(&w.h);
    assert!(small(&after), "{after:?}");
    assert!(!dimmed(&w.h, CUT));
}

/// One planning at a time, only after a pause and only for the newest sheet;
/// what an old one found is never shown.
#[test]
fn only_the_newest_sheet_is_planned() {
    let mut w = window(ROLL, CARD, &THREE);
    let held = hold_plans(&mut w.h);
    let waiting = |held: &Held| held.lock().unwrap().len();
    // Each a bit before the pause is over.
    for name in ["Rocket", "Star"] {
        tick(&mut w.h, name);
        *w.clock.lock().unwrap() += PAUSE - std::time::Duration::from_millis(1);
        steps(&mut w.h, 4);
        assert_eq!(waiting(&held), 0, "{name}");
    }
    w.pause();
    w.pause();
    assert_eq!(waiting(&held), 1);

    // Another sheet while that one is planned: it is told to stop, and the
    // new one waits for its end.
    app_mut(&mut w.h).ui.jobs.together.packer = Packer(Arc::new(|job| {
        job();
        Ok(())
    }));
    assert!(app(&w.h).ui.jobs.together.busy(), "it goes on");
    button_tick(&mut w.h, "Moon");
    steps(&mut w.h, 4);
    assert!(!app(&w.h).ui.jobs.together.busy(), "nobody told it to stop");
    w.pause();
    assert_eq!(waiting(&held), 1, "two at once");
    let old = held.lock().unwrap().pop().unwrap();
    old();
    w.h.step();
    assert!(says(&w.h, PLANNING), "the old plan is taken");
    steps(&mut w.h, 4);
    assert!(says(&w.h, PLANNING) && says(&w.h, "3 designs, 8 pieces"));
    assert_eq!(run_held(&held), 1, "the newest");
    steps(&mut w.h, 4);
    assert!(!says(&w.h, PLANNING));
    w.pause();
    assert_eq!(waiting(&held), 0, "once");

    // Its plan is not that of the next sheet.
    tick(&mut w.h, "Moon");
    assert!(says(&w.h, PLANNING));
    w.pause();
    // Done, and then something changed in the same moment.
    assert_eq!(run_held(&held), 1);
    button_tick(&mut w.h, "Star");
    steps(&mut w.h, 2);
    w.h.run_plan();
    assert!(says(&w.h, PLANNING));
}

/// The pieces lie where the planned cut has them, on every medium.
#[test]
fn nothing_jumps_when_the_plan_is_there() {
    let jinka = |s: &SharedSession| {
        let id = common::held::add_machine(s, "jinka-xl-pro-721", "Kitchen", None);
        run(s, "job.set_plotter", json!({ "id": "jinka-xl-pro-721" }));
        id
    };
    for (media, front_right) in [(MAT, false), (ROLL, false), ("roll", true)] {
        let dir = tempfile::tempdir().unwrap();
        let s = session(&dir);
        let machine = match front_right {
            true => jinka(&s),
            false => test_machine(&s),
        };
        fill(&s, &machine, media, "adhesive-vinyl-permanent", &THREE);
        let (mut h, clock) = harness_with_clock(&dir, s);
        app_mut(&mut h).ui.workspace = Workspace::Jobs;
        h.run_plan();
        let held = hold_plans(&mut h);
        for (name, ..) in THREE {
            tick(&mut h, name);
        }
        h.run_plan();
        *clock.lock().unwrap() += PAUSE;
        steps(&mut h, 4);
        assert!(says(&h, PLANNING), "{media}");
        let seen = |h: &AppHarness| {
            let over = app(h).ui.jobs.preview.rect.unwrap();
            // The arrows and what stands above the media.
            let texts: Vec<_> = (h.query_all_by_role(Role::Label))
                .filter(|n| over.contains_rect(n.rect()))
                .map(|n| (n.accesskit_node().value(), n.rect()))
                .collect();
            assert_eq!(texts.len(), 3, "{media}: {texts:?}");
            let mut lines: Vec<egui::Rect> = (common::painted(h).iter())
                .filter(|s| matches!(s, egui::Shape::Path(_)))
                .map(egui::Shape::visual_bounding_rect)
                .filter(|r| over.contains_rect(*r) && r.width() > 20.0)
                .collect();
            lines.sort_by(|a, b| {
                (a.top(), a.left())
                    .partial_cmp(&(b.top(), b.left()))
                    .unwrap()
            });
            (app(h).ui.jobs.preview.view, texts, lines)
        };
        let before = seen(&h);
        assert!(before.2.len() >= 8, "{media}: {:?}", before.2);
        assert_eq!(run_held(&held), 1);
        steps(&mut h, 4);
        assert!(!says(&h, PLANNING), "{media}");
        let after = seen(&h);
        assert_eq!((before.0, before.1), (after.0, after.1), "{media}");
        for line in &before.2 {
            let near = |r: &egui::Rect| {
                (r.min - line.min).length() < 1.0 && (r.max - line.max).length() < 1.0
            };
            assert!(after.2.iter().any(near), "{media}: {line:?} {:?}", after.2);
        }
    }
}

/// The job of a click that did not wait is the same.
#[test]
fn a_click_before_the_plan_is_there() {
    let job_of = |early: bool| {
        let mut w = window(MAT, CARD, &LARGE);
        let held = hold_plans(&mut w.h);
        w.tick_all(&LARGE);
        w.pause();
        assert!(says(&w.h, PLANNING));
        if !early {
            run_held(&held);
            steps(&mut w.h, 4);
            assert!(!says(&w.h, PLANNING));
        }
        w.press(CUT);
        let (id, s) = (w.jobs()[0].id, w.s.clone());
        step_until(&mut w.h, "the start check", |_| {
            matches!(common::held::job(&s, id).state, JobState::Waiting(_))
        });
        // The one nobody waits for ends, and is not taken for what is left.
        run_held(&held);
        steps(&mut w.h, 4);
        assert_eq!((w.jobs().len(), w.ticked()), (1, 1));
        assert!(says(&w.h, "1 design, 2 pieces"));
        let job = common::held::runner(&s).frozen(id).unwrap();
        format!("{:?} {:?}", job.designs, job.steps[0].payload)
    };
    assert_eq!(job_of(true), job_of(false));
}

/// What only the planning refuses: an early click comes back with its ticks
/// and one note, and once it is known the button says why.
#[test]
fn a_refusal_of_the_planning() {
    let mut w = window(MAT, CARD, &LARGE);
    let entry = w.on_disk("Rocket");
    let mut steps_of = entry.job.clone();
    steps_of.steps[0].passes = Some(99);
    let design = store::design(w.dir.path(), &entry.id).unwrap();
    let hard = Entry {
        id: EntryId("hard".into()),
        name: "Hard".into(),
        job: steps_of,
        ..entry
    };
    (w.s.lock().unwrap().cut_list)
        .add(hard, &design, b"")
        .unwrap();
    w.h.run_plan();
    let held = hold_plans(&mut w.h);
    tick(&mut w.h, "Hard");
    w.pause();
    assert!(!dimmed(&w.h, CUT));
    // No waiting for the workers: one is held.
    button(&w.h, CUT.into()).click();
    let s = w.s.clone();
    step_until(&mut w.h, "the job fails", |_| {
        let jobs = common::held::runner(&s).jobs();
        jobs.first()
            .is_some_and(|j| matches!(j.state, JobState::Failed(_)))
    });
    steps(&mut w.h, 8);
    let why = "asks for 99 passes";
    let all = told(&w.h, "Hard");
    assert_eq!(all.len(), 1, "{all:?}");
    assert!(all[0].contains(why) && all[0].contains("ticked again"));
    assert_eq!(w.ticked(), 1);

    // The planning from before the click still counts if the job failed at
    // once: it is the same sheet. Else there is a new one.
    *w.clock.lock().unwrap() += cut::SEND_REST;
    steps(&mut w.h, 4);
    assert!(!dimmed(&w.h, CUT) && says(&w.h, PLANNING));
    // The note and the row of the job say it already.
    let named = |h: &AppHarness| h.query_all_by_label_contains(why).count();
    let place = |h: &AppHarness| button(h, CUT.into()).rect().left_top();
    let before = (named(&w.h), place(&w.h));
    run_held(&held);
    w.pause();
    run_held(&held);
    for _ in 0..6 {
        w.h.step();
        assert_eq!(place(&w.h), before.1, "the button moved");
    }
    assert!(dimmed(&w.h, CUT) && !dimmed(&w.h, LAYOUT));
    assert_eq!(named(&w.h), before.0 + 1, "the foot says it");
    assert!(says(&w.h, "285 mm"), "the pieces stay");
}

fn button_tick(h: &mut AppHarness, name: &str) {
    let name = leak(list::tick_name(name));
    h.get_by_role_and_label(Role::CheckBox, name).click();
}

/// A thread that cannot be started, or that crashes, is said, and nothing is
/// cut.
#[test]
fn packing_that_fails_is_said() {
    let mut w = window(ROLL, CARD, &THREE);
    let together = &mut app_mut(&mut w.h).ui.jobs.together;
    together.packer = Packer(Arc::new(|_| {
        Err(std::io::Error::other("no thread is free"))
    }));
    tick(&mut w.h, "Rocket");
    assert!(w.h.query_all_by_label_contains("no thread is free").count() > 0);
    assert!(dimmed(&w.h, CUT));
    // The thread is gone without an answer.
    app_mut(&mut w.h).ui.jobs.together.packer = Packer(Arc::new(|job| {
        drop(job);
        Ok(())
    }));
    tick(&mut w.h, "Star");
    assert!(
        w.h.query_all_by_label_contains("Something went wrong")
            .count()
            > 0
    );
    assert!(dimmed(&w.h, CUT));

    // Without a thread for the planning nothing refused the sheet: that is
    // said once for each sheet, and it can be cut.
    let tries = Arc::new(Mutex::new(0));
    let count = Arc::clone(&tries);
    let together = &mut app_mut(&mut w.h).ui.jobs.together;
    together.packer = Packer::default();
    together.planner = Packer(Arc::new(move |_| {
        *count.lock().unwrap() += 1;
        Err(std::io::Error::other("no thread is free"))
    }));
    tick(&mut w.h, "Moon");
    w.pause();
    w.pause();
    assert!(says(&w.h, &no_plan_text(&"no thread is free")) && *tries.lock().unwrap() == 1);
    assert!(says(&w.h, "265 mm") && !says(&w.h, PLANNING));
    assert!(!dimmed(&w.h, CUT) && !dimmed(&w.h, LAYOUT));
    w.press(CUT);
    assert_eq!(made_of(&w.jobs()[0]).len(), 3);
}

/// A planning that crashes speaks of the planning, not of the packing.
#[test]
fn a_planning_that_crashes_is_said() {
    let mut w = window(ROLL, CARD, &THREE);
    app_mut(&mut w.h).ui.jobs.together.planner = Packer(Arc::new(|job| {
        drop(job);
        Ok(())
    }));
    w.tick_all(&THREE);
    w.pause();
    assert!(
        says(&w.h, PLAN_CRASHED),
        "{:?}",
        common::painted_texts(&w.h)
    );
    assert!(dimmed(&w.h, CUT) && !dimmed(&w.h, LAYOUT));
}

#[test]
fn gap_and_turning_are_remembered() {
    let dir = tempfile::tempdir().unwrap();
    // As 0.5.0 wrote them.
    let old =
        "theme = \"Dark\"\nroll_start_gap_mm = 7.5\nkeyboard_start = true\noffer_save = false\n";
    std::fs::write(dir.path().join("preferences.toml"), old).unwrap();
    let load = || flatcraft_engine::prefs::Preferences::load(dir.path());
    let p = load();
    assert_eq!((p.cut_list_gap(), p.cut_list_turn), (5.0, true));

    let mut w = window(ROLL, CARD, &THREE);
    w.tick_all(&THREE);
    let gap = |h: &AppHarness| h.get_by_role_and_label(Role::TextInput, GAP).value();
    assert_eq!(gap(&w.h).as_deref(), Some("5"));
    let type_gap = |h: &mut AppHarness, text: &str| {
        let at = h.get_by_role_and_label(Role::TextInput, GAP).rect();
        // Selects the old number.
        h.ctx
            .options_mut(|o| o.input_options.max_double_click_delay = 2.0);
        steps(h, 12);
        double_click_at(h, at.center());
        h.run_plan();
        h.event(egui::Event::Text(text.into()));
        h.key_press(Key::Enter);
        h.run_plan();
    };
    type_gap(&mut w.h, "2");
    // Five upright and one turned beside each other, two rows, 2 mm apart.
    assert!(
        says(&w.h, "292 x 76 mm of the roll"),
        "{:?}",
        common::painted_texts(&w.h)
    );
    w.h.get_by_role_and_label(Role::CheckBox, TURN).click();
    w.h.run_plan();
    // Out of range: it stays as it was.
    type_gap(&mut w.h, "101");
    let kept = {
        let s = w.s.lock().unwrap();
        (s.prefs.cut_list_gap(), s.prefs.cut_list_turn)
    };
    assert_eq!(kept, (2.0, false));
    let text = std::fs::read_to_string(w.dir.path().join("preferences.toml")).unwrap();
    assert!(text.contains("cut_list_gap_mm = 2") && text.contains("cut_list_turn = false"));

    // The next window has them.
    let mut h = harness_with(&w.dir, w.s.clone(), |a| a);
    app_mut(&mut h).ui.workspace = Workspace::Jobs;
    h.run_plan();
    tick(&mut h, "Rocket");
    assert_eq!(gap(&h).as_deref(), Some("2"));
    let turn = h.get_by_role_and_label(Role::CheckBox, TURN);
    let off = Some(egui::accesskit::Toggled::False);
    assert_eq!(turn.accesskit_node().toggled(), off);
}

/// Another window changed the settings: the sheet and the foot follow. What
/// this one could not write it keeps.
#[test]
fn the_settings_of_another_window_count() {
    let mut w = window(ROLL, CARD, &THREE);
    w.tick_all(&THREE);
    let gap = |h: &AppHarness| h.get_by_role_and_label(Role::TextInput, GAP).value();
    let other = |w: &mut Window, mm: f64| {
        let now = {
            let s = w.s.lock().unwrap();
            let change = |p: &mut Preferences| p.cut_list_gap_mm = Some(mm);
            let (now, written) = Preferences::update(w.dir.path(), &s.prefs, change);
            written.unwrap();
            now
        };
        w.s.lock().unwrap().prefs = now;
        w.h.run_plan();
    };
    other(&mut w, 2.0);
    assert_eq!(gap(&w.h).as_deref(), Some("2"));
    assert!(says(&w.h, "292 x 76 mm of the roll"));

    // A folder where the file should be.
    let file = w.dir.path().join("preferences.toml");
    std::fs::remove_file(&file).unwrap();
    std::fs::create_dir(&file).unwrap();
    w.h.get_by_role_and_label(Role::CheckBox, TURN).click();
    w.h.run_plan();
    assert_eq!(notes(&w.h, "could not remember this setting"), 1);
    std::fs::remove_dir(&file).unwrap();
    other(&mut w, 5.0);
    w.s.lock().unwrap().prefs.cut_list_turn = true;
    w.h.run_plan();
    let turn = w.h.get_by_role_and_label(Role::CheckBox, TURN);
    let off = Some(egui::accesskit::Toggled::False);
    assert_eq!(turn.accesskit_node().toggled(), off, "it is kept here");
    assert_eq!(gap(&w.h).as_deref(), Some("5"));
}

// ----------------------------------------------------------- the mirror

#[test]
fn the_open_mirror_question_comes_once() {
    let mut w = window(MAT, IRON_ON, &THREE);
    w.tick_all(&THREE);
    let asked = |h: &AppHarness| h.query_by_label(mirror::QUESTION).is_some();
    assert!(!asked(&w.h), "asked before the click");
    w.press(CUT);
    assert!(asked(&w.h) && w.jobs().is_empty());
    // Closed without an answer: nothing happens.
    w.h.key_press(Key::Escape);
    w.h.run_plan();
    assert!(!asked(&w.h) && w.jobs().is_empty() && w.ticked() == 3);
    assert_eq!(w.on_disk("Rocket").job.mirror, None);

    w.press(CUT);
    w.press(cut_bar::MIRROR_USUAL);
    assert!(!asked(&w.h));
    let jobs = w.jobs();
    assert_eq!(jobs.len(), 1, "the click goes on");
    assert_eq!(made_of(&jobs[0]).len(), 3);
    for (name, ..) in THREE {
        assert_eq!(w.on_disk(name).job.mirror, Some(Mirror::Layout), "{name}");
    }
    // Never again for them.
    w.rest();
    w.tick_all(&THREE);
    w.press(CUT);
    assert!(!asked(&w.h));
    assert_eq!(w.jobs().len(), 2);
}

/// The answers cannot be written: the job goes on, they count until
/// FlatCraft closes, and one note says it for all designs.
#[test]
fn an_answer_that_cannot_be_written_counts() {
    let mut w = window(MAT, IRON_ON, &THREE);
    let folder = w.dir.path().join(store::DIR);
    let away = w.dir.path().join("away");
    let broken = move |job: Box<dyn FnOnce() + Send>| {
        std::fs::rename(&folder, &away)?;
        std::fs::write(&folder, b"in the way")?;
        job();
        std::fs::remove_file(&folder)?;
        std::fs::rename(&away, &folder)
    };
    w.tick_all(&THREE);
    app_mut(&mut w.h).ui.jobs.cut.writer = list::Writer {
        start: Arc::new(broken),
        ..list::Writer::default()
    };
    w.press(CUT);
    w.press(cut_bar::MIRROR_USUAL);
    assert_eq!(w.jobs().len(), 1, "the click goes on");
    assert_eq!(w.on_disk("Star").job.mirror, None);
    let all = told(&w.h, "How to mirror");
    assert_eq!(all.len(), 1, "{all:?}");
    w.rest();
    w.tick_all(&THREE);
    w.press(CUT);
    assert!(w.h.query_by_label(mirror::QUESTION).is_none());
    assert_eq!(w.jobs().len(), 2);
}

/// With the answer another number fits: nothing is sent, and the person
/// looks again.
#[test]
fn an_answer_that_changes_the_sheet_sends_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let machine = test_machine(&s);
    let long = [("Banner", 400.0, 50.0, 1)];
    fill(&s, &machine, MAT_LONG, IRON_ON, &long);
    // Two loose parts, which are never turned when each is mirrored in place.
    let part = |x: f64| {
        let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="190mm" height="50mm" viewBox="0 0 190 50"><rect width="190" height="50"/></svg>"#;
        let id = run(
            &s,
            "object.import_svg",
            json!({ "svg": svg, "name": "part" }),
        );
        let id = id["id"].as_u64().unwrap();
        run(
            &s,
            "object.move",
            json!({ "ids": [id], "x_mm": x, "y_mm": 10.0 }),
        );
        ObjectId(id)
    };
    let parts = BTreeSet::from([part(10.0), part(220.0)]);
    let taken = {
        let s = s.lock().unwrap();
        take::snapshot(&s, s.doc().id(), Some(parts), Some(&machine.0)).unwrap()
    };
    let (entry, design, picture) = taken.finish().unwrap();
    let entry = Entry {
        id: EntryId("pair".into()),
        name: "Pair".into(),
        ..entry
    };
    (s.lock().unwrap().cut_list)
        .add(entry, &design, &picture)
        .unwrap();
    let mut h = harness_with(&dir, s.clone(), |a| a);
    app_mut(&mut h).ui.workspace = Workspace::Jobs;
    h.run_plan();
    tick(&mut h, "Pair");
    assert!(!dimmed(&h, CUT));
    button(&h, CUT.into()).click();
    h.run_plan();
    button(&h, cut_bar::MIRROR_EACH_GROUP.into()).click();
    h.run_plan();
    assert!(common::held::runner(&s).jobs().is_empty());
    assert_eq!(notes(&h, MIRROR_CHANGED), 1);
    assert_eq!(app(&h).ui.jobs.cut.ticks.ticked().len(), 1);
}

/// The answer for a job of Recent counts until FlatCraft closes; its file
/// stays as it was cut.
#[test]
fn the_answer_for_a_job_of_recent() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let machine = test_machine(&s);
    fill(&s, &machine, MAT, IRON_ON, &THREE);
    // "Rocket" is a job of Recent too.
    let past = stored::design_path(dir.path(), "past").unwrap();
    std::fs::create_dir_all(past.parent().unwrap()).unwrap();
    let rocket = EntryId("rocket".into());
    let head = s
        .lock()
        .unwrap()
        .cut_list
        .entries()
        .iter()
        .find(|e| e.id == rocket)
        .cloned();
    let head = Entry {
        id: EntryId("past".into()),
        ..head.unwrap()
    };
    let design = store::design(dir.path(), &rocket).unwrap();
    store::write_at(&past, &head, &design, b"").unwrap();
    let before = std::fs::read(&past).unwrap();
    cutlog::append(dir.path(), &logged("past", "Past job")).unwrap();
    let clock: Clock = Arc::new(Mutex::new(std::time::Instant::now()));
    let c = Arc::clone(&clock);
    let mut h = harness_with(&dir, s.clone(), move |mut a| {
        a.ui.jobs.kept.files.look = Arc::new(|_, _| Ok(()));
        a.with_clock(move || *c.lock().unwrap())
    });
    app_mut(&mut h).ui.workspace = Workspace::Jobs;
    h.run_plan();
    let jobs = || common::held::runner(&s).jobs();
    tick(&mut h, "Past job");
    button(&h, CUT.into()).click();
    h.run_plan();
    assert!(says(&h, mirror::QUESTION) && jobs().is_empty());
    button(&h, cut_bar::MIRROR_USUAL.into()).click();
    h.run_plan();
    assert_eq!(jobs().len(), 1, "the click goes on");
    *clock.lock().unwrap() += cut::SEND_REST;
    // Cancelled, so it is ticked again.
    common::held::runner(&s).cancel(jobs()[0].id);
    h.run_plan();
    button(&h, CUT.into()).click();
    h.run_plan();
    assert!(!says(&h, mirror::QUESTION), "asked twice");
    assert_eq!(jobs().len(), 2);
    assert_eq!(std::fs::read(&past).unwrap(), before);
}

// ---------------------------------------------------------- file, layout

#[test]
fn save_as_file() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let machine = common::held::add_machine(&s, "silhouette-cameo-2", "Kitchen", None);
    run(&s, "job.set_plotter", json!({ "id": "silhouette-cameo-2" }));
    fill(&s, &machine, MAT, CARD, &LARGE);
    let picker = FakePicker::default();
    let p = picker.clone();
    let mut h = harness_with(&dir, s.clone(), move |a| a.with_file_picker(p));
    app_mut(&mut h).ui.workspace = Workspace::Jobs;
    h.run_plan();
    tick(&mut h, "Rocket");
    let save = |h: &mut AppHarness| {
        button(h, CUT_MENU.into()).click();
        h.run_plan();
        button(h, ITEM.into()).click();
        h.run_plan();
    };
    let state = |h: &AppHarness| {
        let ticks = &app(h).ui.jobs.cut.ticks;
        let row = flatcraft_engine::cut_list::ticks::Row::Entry(EntryId("rocket".into()));
        (ticks.ticked().len(), ticks.left(&row))
    };
    save(&mut h);
    assert_eq!(picker.requests.lock().unwrap().len(), 1);
    assert_eq!(state(&h), (1, None), "closing the dialog counts");
    // A folder where the file should go: nothing is saved, nothing counts.
    let file = dir.path().join("sheet.gpgl");
    picker.answers.lock().unwrap().push(dir.path().into());
    save(&mut h);
    assert_eq!(state(&h), (1, None), "a failed save counts");

    picker.answers.lock().unwrap().push(file.clone());
    save(&mut h);
    assert!(std::fs::metadata(&file).unwrap().len() > 0);
    assert_eq!(state(&h), (1, Some(2)));
    let log = cutlog::read(dir.path());
    let entry = log.entries.last().unwrap();
    assert!(matches!(entry.target, Target::Saved { .. }));
    let want = CutDesign {
        entry: Some("rocket".into()),
        name: "Rocket".into(),
        count: 6,
    };
    assert_eq!(entry.designs, [want]);
    assert!(
        common::held::runner(&s).jobs().is_empty(),
        "nothing is sent"
    );
}

/// A sheet saved for a plotter whose blade nobody named says the offset it
/// was made with, once.
#[test]
fn a_saved_sheet_with_an_unknown_blade_says_so_once() {
    const JINKA: &str = "jinka-xl-pro-721";
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let machine = common::held::add_machine(&s, JINKA, "Garage", None);
    run(&s, "job.set_plotter", json!({ "id": JINKA }));
    let designs = [("Rocket", 40.0, 30.0, 1), ("Fox", 40.0, 30.0, 1)];
    fill(&s, &machine, "roll", CARD, &designs);
    let files = ["a.plt", "b.plt"].map(|n| dir.path().join(n));
    let picker = FakePicker::answering(files.clone());
    let mut h = harness_with(&dir, s.clone(), move |a| a.with_file_picker(picker));
    app_mut(&mut h).ui.workspace = Workspace::Jobs;
    h.run_plan();
    let mut said = Vec::new();
    for (file, design) in files.iter().zip(["Rocket", "Fox"]) {
        tick(&mut h, design);
        app_mut(&mut h).ui.toasts.clear();
        button(&h, CUT_MENU.into()).click();
        h.run_plan();
        button(&h, ITEM.into()).click();
        h.run_plan();
        step_until(&mut h, "the file", |h| {
            file.exists() && !app(h).file_save.busy()
        });
        steps(&mut h, 2);
        let toasts = app(&h).ui.toasts.iter();
        let details = toasts.filter_map(|t| t.detail.clone());
        said.push(details.filter(|d| d.contains("0.23 mm")).count());
        let g = s.lock().unwrap();
        let m = g.machines.get(&machine).unwrap();
        assert!(m.remembered.blade_answered);
    }
    assert_eq!(said, [1, 0]);
}

/// The file of a click that did not wait for the plan is the same.
#[test]
fn save_as_file_before_the_plan_is_there() {
    let file_of = |early: bool| {
        let dir = tempfile::tempdir().unwrap();
        let s = session(&dir);
        let machine = common::held::add_machine(&s, "silhouette-cameo-2", "Kitchen", None);
        run(&s, "job.set_plotter", json!({ "id": "silhouette-cameo-2" }));
        fill(&s, &machine, MAT, CARD, &LARGE);
        let file = dir.path().join("sheet.gpgl");
        let picker = FakePicker::answering([file.clone()]);
        let mut h = harness_with(&dir, s, move |a| a.with_file_picker(picker));
        app_mut(&mut h).ui.workspace = Workspace::Jobs;
        h.run_plan();
        let held = hold_plans(&mut h);
        tick(&mut h, "Rocket");
        step_until(&mut h, "the planning", |_| !held.lock().unwrap().is_empty());
        if !early {
            run_held(&held);
            steps(&mut h, 4);
        }
        assert_eq!(says(&h, PLANNING), early);
        // No waiting for the workers: one is held.
        button(&h, CUT_MENU.into()).click();
        steps(&mut h, 3);
        button(&h, ITEM.into()).click();
        step_until(&mut h, "the file", |h| {
            file.exists() && !app(h).file_save.busy()
        });
        steps(&mut h, 4);
        run_held(&held);
        steps(&mut h, 4);
        assert!(says(&h, "1 design, 2 pieces"), "it counts once");
        std::fs::read(&file).unwrap()
    };
    let early = file_of(true);
    assert!(!early.is_empty() && early == file_of(false));
}

/// The file is written while the window is minimised, where no frame runs,
/// and FlatCraft closes: the sheet counts as cut all the same.
#[test]
fn a_file_saved_while_closing_counts() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let machine = common::held::add_machine(&s, "silhouette-cameo-2", "Kitchen", None);
    run(&s, "job.set_plotter", json!({ "id": "silhouette-cameo-2" }));
    fill(&s, &machine, MAT, CARD, &LARGE);
    let picker = FakePicker::answering([dir.path().join("sheet.gpgl")]);
    let mut h = harness_with(&dir, s.clone(), move |a| a.with_file_picker(picker));
    app_mut(&mut h).ui.workspace = Workspace::Jobs;
    h.run_plan();
    tick(&mut h, "Rocket");
    let (go, wait) = std::sync::mpsc::channel::<()>();
    let wait = Mutex::new(wait);
    // The planning, then the write waits.
    let seen = std::sync::atomic::AtomicUsize::new(0);
    s.lock().unwrap().unlocked_hook = Some(UnlockedHook(Arc::new(move |what: &str| {
        let n = seen.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        if what == "job.save_file" && n > 0 {
            let _ = wait
                .lock()
                .unwrap()
                .recv_timeout(std::time::Duration::from_secs(20));
        }
    })));
    button(&h, CUT_MENU.into()).click();
    h.run_plan();
    button(&h, ITEM.into()).click();
    step_until(&mut h, "the file is written", |h| {
        app(h).file_save.writing()
    });
    for doc in &mut s.lock().unwrap().docs {
        doc.dirty = false;
    }
    let ctx = h.ctx.clone();
    app_mut(&mut h).apply(&ctx, vec![Action::Quit]);
    assert!(!app(&h).ui.closing, "it waits for the file");
    let raw = egui::RawInput::default();
    go.send(()).unwrap();
    let start = std::time::Instant::now();
    while app(&h).file_save.busy() {
        assert!(start.elapsed() < std::time::Duration::from_secs(20));
        let _ = ctx.run_logic(&raw, |c| {
            eframe::App::logic(app_mut(&mut h), c, &mut eframe::Frame::_new_kittest());
        });
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    eframe::App::on_exit(app_mut(&mut h), None);
    let list = CutList::load(dir.path());
    assert_eq!(list.entries()[0].left, Some(2));
}

/// The same for a job that ended there: what was not cut is asked for again.
#[test]
fn a_job_that_ends_while_closing_gives_its_pieces_back() {
    let mut w = window(MAT, CARD, &LARGE);
    w.tick_all(&LARGE);
    w.press(CUT);
    assert_eq!(w.on_disk("Rocket").left, Some(2));
    let id = w.jobs()[0].id;
    let s = w.s.clone();
    step_until(&mut w.h, "the start check", |_| {
        matches!(common::held::job(&s, id).state, JobState::Waiting(_))
    });
    let runner = common::held::runner(&s);
    runner.cancel(id);
    let start = std::time::Instant::now();
    while runner.get(id).unwrap().state.is_active() {
        assert!(start.elapsed() < std::time::Duration::from_secs(20));
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    eframe::App::on_exit(app_mut(&mut w.h), None);
    assert_eq!(w.on_disk("Rocket").left, None);
}

/// The window is minimised, so it runs no frame: an agent sets a number, a
/// job of the person ends without a cut, and FlatCraft closes.
#[test]
fn an_agents_number_holds_while_closing() {
    let mut w = window(MAT, CARD, &LARGE);
    w.tick_all(&LARGE);
    w.press(CUT);
    let id = w.jobs()[0].id;
    let s = w.s.clone();
    step_until(&mut w.h, "the start check", |_| {
        matches!(common::held::job(&s, id).state, JobState::Waiting(_))
    });
    let set = json!({ "id": "rocket", "count": 5 });
    flatcraft_engine::unlocked::execute(&s, "cut_list.set", set, Origin::Agent).unwrap();
    let runner = common::held::runner(&s);
    runner.cancel(id);
    runner.wait_finished(id).unwrap();
    eframe::App::on_exit(app_mut(&mut w.h), None);
    let on_disk = w.on_disk("Rocket");
    assert_eq!((on_disk.count, on_disk.left), (5, None));
}

#[test]
fn edit_in_layout() {
    let mut w = window(ROLL, CARD, &THREE);
    w.tick_all(&THREE);
    let docs = w.s.lock().unwrap().docs.len();
    let before = std::fs::read_dir(w.dir.path().join("cut-list"))
        .unwrap()
        .count();
    w.press(LAYOUT);
    {
        let s = w.s.lock().unwrap();
        assert_eq!(s.docs.len(), docs + 1);
        let doc = s.doc();
        assert!(doc.dirty && doc.path.is_none());
        let machine = s.cut_list.entries()[0].machine.as_ref();
        assert!(machine.is_some());
        assert_eq!(
            s.machine_pick(doc.id()),
            machine,
            "the machine of the sheet"
        );
        assert_eq!(doc.document.job.media_id, ROLL);
        assert_eq!(doc.document.job.steps[0].speed, Some(5));
        assert!(doc.document.objects.len() >= 8, "all pieces");
        assert_eq!(s.cut_list.entries().len(), 3);
    }
    assert_eq!(app(&w.h).ui.workspace, Workspace::Layout);
    assert_eq!((w.ticked(), w.jobs().len()), (3, 0));
    let after = std::fs::read_dir(w.dir.path().join("cut-list"))
        .unwrap()
        .count();
    assert_eq!(before, after);
}

/// The sheet of a click that did not wait for the plan is the same.
#[test]
fn edit_in_layout_before_the_plan_is_there() {
    let sheet_of = |early: bool| {
        let mut w = window(ROLL, CARD, &THREE);
        let held = hold_plans(&mut w.h);
        w.tick_all(&THREE);
        w.pause();
        if !early {
            run_held(&held);
            steps(&mut w.h, 4);
        }
        assert_eq!(says(&w.h, PLANNING), early);
        button(&w.h, LAYOUT.into()).click();
        steps(&mut w.h, 4);
        assert_eq!(app(&w.h).ui.workspace, Workspace::Layout);
        // The plan that comes now changes nothing.
        run_held(&held);
        steps(&mut w.h, 4);
        assert_eq!((w.ticked(), w.jobs().len()), (3, 0));
        let s = w.s.lock().unwrap();
        let objects = s.doc().document.objects.iter();
        let places = objects.map(|o| (o.name.clone(), o.transform));
        format!("{:?}", places.collect::<Vec<_>>())
    };
    assert_eq!(sheet_of(true), sheet_of(false));
}

// ------------------------------------------------------------- the room

/// The buttons of a start check and those of the ticked designs are all in
/// the smallest window, beside nothing else.
#[test]
fn a_start_check_and_the_foot_both_fit() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let machine = test_machine(&s);
    fill(&s, &machine, MAT, CARD, &LARGE);
    let mut h = harness_sized(&dir, s, [900.0, 600.0], 8, |a| a);
    let panels = &mut app_mut(&mut h).ui.prepare.panels;
    panels.set_collapsed(SidePanel::Jobs, false);
    app_mut(&mut h).ui.workspace = Workspace::Jobs;
    h.run_plan();
    tick(&mut h, "Rocket");
    button(&h, CUT.into()).click();
    step_until(&mut h, "the start check", |h| {
        !app(h).ui.start_check.cards.is_empty()
    });
    h.run_plan();
    h.run_plan();
    // Two are left and ticked, so both feet show.
    let window = h.ctx.content_rect();
    let start = h.query_all_by_role(Role::Button);
    let start = start.filter(|n| {
        n.accesskit_node()
            .label()
            .is_some_and(|l| l == "Start cutting")
    });
    let mut all: Vec<(&str, egui::Rect)> = start.map(|n| ("Start", n.rect())).collect();
    assert_eq!(all.len(), 1, "the button of the start check");
    for name in [CUT, CUT_MENU, LAYOUT] {
        all.push((name, button(&h, name.into()).rect()));
    }
    all.push((GAP, h.get_by_role_and_label(Role::TextInput, GAP).rect()));
    all.push((TURN, h.get_by_role_and_label(Role::CheckBox, TURN).rect()));
    let mut wrong = Vec::new();
    for (i, (name, r)) in all.iter().enumerate() {
        if !window.contains_rect(*r) {
            wrong.push(format!("{name} is outside: {r:?}"));
        }
        for (other, o) in &all[..i] {
            if o.shrink(1.0).intersects(r.shrink(1.0)) {
                wrong.push(format!("{name} is over {other}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
    assert_eq!(number(&h, "Rocket"), "8");
    let field = field(&h, "Rocket").rect();
    assert!(field.bottom() < all[1].1.top(), "the row is covered");
}

/// With the keyboard the line that shows the sheet looks like any other row
/// that has the keys.
#[test]
fn the_line_with_the_keys_shows_it() {
    let mut w = window(MAT, CARD, &LARGE);
    w.tick_all(&LARGE);
    let lit = |h: &AppHarness, name: &str, role: Role| {
        let r = h.get_by_role_and_label(role, name).rect();
        let fill = h.ctx.global_style().visuals.widgets.hovered.weak_bg_fill;
        common::painted(h).iter().any(
            |s| matches!(s, egui::Shape::Rect(s) if s.fill == fill && s.rect.contains_rect(r.shrink(1.0))),
        )
    };
    assert!(!lit(&w.h, SHOW_SHEET, Role::Button));
    w.h.get_by_role_and_label(Role::ListItem, "Rocket").focus();
    w.h.run_plan();
    assert!(lit(&w.h, "Rocket", Role::ListItem));
    button(&w.h, SHOW_SHEET.into()).focus();
    w.h.run_plan();
    assert!(lit(&w.h, SHOW_SHEET, Role::Button));
}

/// The preview follows the person: a tick shows the sheet, a click on a job
/// that job, and the line of the foot the sheet again.
#[test]
fn the_preview_shows_the_sheet_or_the_job() {
    let mut w = window(MAT, CARD, &LARGE);
    w.tick_all(&LARGE);
    let sheet = |h: &AppHarness| says(h, "285 mm");
    assert!(sheet(&w.h), "{:?}", common::painted_texts(&w.h));
    w.press(CUT);
    let id = w.jobs()[0].id;
    let picked = |h: &AppHarness| app(h).ui.jobs.picked.as_ref().map(|p| p.key.clone());
    assert_eq!(picked(&w.h), Some(RowKey::Job(id)));
    // The job has six pieces, what is left has two.
    assert!(says(&w.h, "280 mm"));
    w.press(SHOW_SHEET);
    assert!(!says(&w.h, "280 mm"), "the sheet of the two");
    assert_eq!(picked(&w.h), Some(RowKey::Job(id)), "the pick stays");
    past_quiet(&mut w.h, &w.clock);
    let name = w.h.get_by_role_and_label(Role::ListItem, "Rocket x 6");
    name.click();
    w.h.run_plan();
    assert!(says(&w.h, "280 mm"));
}

// ------------------------------------------- removed, closed, two at once

/// Lets the writes of the cut list wait until the test does them.
fn hold_writes(h: &mut AppHarness) -> Held {
    let (held, Packer(start)) = holding();
    let writer = &mut app_mut(h).ui.jobs.cut.writer;
    writer.start = start;
    writer.again_after = std::time::Duration::from_millis(1);
    held
}

fn remove(w: &mut Window, name: &str) {
    let at = button(&w.h, list::remove_name(name)).rect().center();
    quick_click(&mut w.h, at);
}

/// Remove counts at the click, not when the file is gone: nothing of the
/// design is on the sheet any more, whatever is done with it.
#[test]
fn a_removed_design_is_not_cut() {
    let mut w = window(ROLL, CARD, &THREE);
    w.tick_all(&THREE);
    let held = hold_writes(&mut w.h);
    remove(&mut w, "Star");
    step_until(&mut w.h, "the sheet without it", |h| {
        says(h, "2 designs, 5 pieces") && !dimmed(h, CUT)
    });
    let at = button(&w.h, CUT.into()).rect().center();
    quick_click(&mut w.h, at);
    steps(&mut w.h, 5);
    let of = |name: &str, n: u32| (name.to_string(), n);
    let made: Vec<_> = w.jobs().iter().map(made_of).collect();
    assert_eq!(made, [[of("Rocket", 4), of("Moon", 1)]]);
    while run_held(&held) > 0 {
        steps(&mut w.h, 3);
    }
    assert!(
        !CutList::load(w.dir.path())
            .entries()
            .iter()
            .any(|e| e.name == "Star")
    );
}

/// The first ticked design sets what fits. Once it is removed the next one
/// does, and a removal that fails brings it back with its tick and number.
#[test]
fn a_removed_design_leads_no_more_and_comes_back() {
    let mut w = window(ROLL, CARD, &THREE);
    // Another speed: it does not fit with the others.
    let other = EntryId("star".into());
    let slow = |e: &mut Entry| e.job.steps[0].speed = Some(1);
    flatcraft_engine::cut_list::change(&w.s, &other, slow).unwrap();
    w.h.run_plan();
    tick(&mut w.h, "Rocket");
    let free = |h: &AppHarness| {
        !crate::cut_list::tick_box(h, "Star")
            .accesskit_node()
            .is_disabled()
    };
    assert!(!free(&w.h));
    let held = hold_writes(&mut w.h);
    remove(&mut w, "Rocket");
    steps(&mut w.h, 3);
    assert!(free(&w.h), "it still leads");
    assert_eq!(w.ticked(), 0);
    // Every try crashes.
    step_until(&mut w.h, "the note", |h| {
        held.lock().unwrap().clear();
        notes(h, "Rocket is still on the cut list") == 1
    });
    assert_eq!(w.ticked(), 1);
    assert_eq!(number(&w.h, "Rocket"), "4");
    assert!(!free(&w.h));
}

/// What the note says after a crash, and after a stop while closing.
const CLOSED: &str = "FlatCraft closed while this was being cut. Look at what is cut already before you cut it once more.";

fn waits_at_its_check(w: &mut Window) -> JobId {
    let id = w.jobs()[0].id;
    let s = w.s.clone();
    step_until(&mut w.h, "the start check", |_| {
        matches!(common::held::job(&s, id).state, JobState::Waiting(_))
    });
    id
}

/// Another FlatCraft process on the config folder `dir`: a session that shares
/// nothing with the first one but the files.
pub(crate) fn another(dir: &std::path::Path) -> SharedSession {
    let prefs = Preferences {
        developer: true,
        ..Preferences::load(dir)
    };
    Arc::new(Mutex::new(Session::with_finder(
        ProfileStore::load(&dir.join("profiles")).unwrap(),
        prefs,
        true,
        dir.to_path_buf(),
        Arc::new(FakeFinder::new(Vec::new())),
    )))
}

/// The window of the next start, on a copy of the config folder as it is
/// now: nothing of the process before is alive there.
fn next_start(dir: &std::path::Path) -> Window {
    let copy = tempfile::tempdir().unwrap();
    let mut folders = vec![(dir.to_path_buf(), copy.path().to_path_buf())];
    while let Some((from, to)) = folders.pop() {
        std::fs::create_dir_all(&to).unwrap();
        for file in std::fs::read_dir(from).unwrap() {
            let file = file.unwrap();
            let to = to.join(file.file_name());
            match file.file_type().unwrap().is_dir() {
                true => folders.push((file.path(), to)),
                false => drop(std::fs::copy(file.path(), to).unwrap()),
            }
        }
    }
    let s = another(copy.path());
    let (mut h, clock) = harness_with_clock(&copy, s.clone());
    app_mut(&mut h).ui.workspace = Workspace::Jobs;
    h.run_plan();
    Window {
        dir: copy,
        s,
        h,
        clock,
    }
}

/// FlatCraft closes while the job waits at its start check: nothing was cut,
/// so all of it is asked for again and nobody is warned.
#[test]
fn closing_with_a_waiting_job_gives_its_pieces_back() {
    let mut w = window(MAT, CARD, &LARGE);
    w.tick_all(&LARGE);
    w.press(CUT);
    waits_at_its_check(&mut w);
    assert_eq!(w.on_disk("Rocket").left, Some(2));
    eframe::App::on_exit(app_mut(&mut w.h), None);
    assert_eq!(w.on_disk("Rocket").left, None);
    let next = next_start(w.dir.path());
    assert!(next.h.query_by_label_contains("of 8 left").is_none());
    assert_eq!(notes(&next.h, CLOSED), 0);
}

/// FlatCraft closes while the job is cut: its pieces come back, and the next
/// start says to look first.
#[test]
fn closing_while_a_job_is_cut_warns_at_the_next_start() {
    let mut w = window(MAT, CARD, &LARGE);
    let hold = common::held::Hold::default();
    w.s.lock().unwrap().use_transports(Box::new(hold.clone()));
    w.tick_all(&LARGE);
    w.press(CUT);
    let id = waits_at_its_check(&mut w);
    let s = w.s.clone();
    common::held::runner(&s)
        .start(id, Origin::User, false)
        .unwrap();
    step_until(
        &mut w.h,
        "the job runs",
        |_| matches!(common::held::job(&s, id).state, JobState::Running { progress, .. } if progress > 0.4),
    );
    eframe::App::on_exit(app_mut(&mut w.h), None);
    assert_eq!(w.on_disk("Rocket").left, None);
    let mut next = next_start(w.dir.path());
    hold.release();
    assert_eq!(told(&next.h, CLOSED), [format!("Rocket: {CLOSED}")]);
    // Said once: the start after that knows nothing of it.
    eframe::App::on_exit(app_mut(&mut next.h), None);
    assert_eq!(notes(&next_start(next.dir.path()).h, CLOSED), 0);
}

/// The person called the quit off while a job was cut: the note was there to
/// read, so the next start does not say that FlatCraft closed.
#[test]
fn a_quit_that_was_called_off_leaves_no_mark() {
    let mut w = window(MAT, CARD, &LARGE);
    let hold = common::held::Hold::default();
    w.s.lock().unwrap().use_transports(Box::new(hold.clone()));
    w.tick_all(&LARGE);
    w.press(CUT);
    let id = waits_at_its_check(&mut w);
    let runner = common::held::runner(&w.s);
    runner.start(id, Origin::User, false).unwrap();
    step_until(
        &mut w.h,
        "the job runs",
        |_| matches!(runner.get(id).unwrap().state, JobState::Running { progress, .. } if progress > 0.4),
    );
    app_mut(&mut w.h).ui.closing = true;
    runner.stop(id);
    step_until(&mut w.h, "the job is over", |_| {
        !runner.get(id).unwrap().state.is_active()
    });
    w.h.run_plan();
    let state = runner.get(id).unwrap().state;
    let row = w.on_disk("Rocket");
    assert_eq!(row.out.len(), 1, "{state:?} {row:?}");
    app_mut(&mut w.h).ui.closing = false;
    w.h.run_plan();
    assert!(w.on_disk("Rocket").out.is_empty());
    let next = next_start(w.dir.path());
    assert_eq!(notes(&next.h, CLOSED), 0);
}

/// Another window crashes while this one is open and no file of the list
/// changes: this one finds out by itself. Until the pieces are back their
/// design cannot be ticked, its number would be too small.
#[test]
fn a_crash_of_another_window_is_noticed() {
    let mut w = window(MAT, CARD, &LARGE);
    w.tick_all(&LARGE);
    w.press(CUT);
    waits_at_its_check(&mut w);
    let (mut h, _) = harness_with_clock(&w.dir, another(w.dir.path()));
    app_mut(&mut h).ui.workspace = Workspace::Jobs;
    h.run_plan();
    let name = || leak(list::tick_name("Rocket"));
    let free = |h: &AppHarness| {
        let tick = h.get_by_role_and_label(Role::CheckBox, name());
        !tick.accesskit_node().is_disabled()
    };
    assert!(free(&h) && h.query_by_label_contains("2 of 8 left").is_some());

    let held: Arc<Mutex<Vec<list::Job>>> = Arc::default();
    let line = Arc::clone(&held);
    let cut = &mut app_mut(&mut h).ui.jobs.cut;
    cut.checker.look_every = std::time::Duration::ZERO;
    cut.writer.start = Arc::new(move |job| {
        line.lock().unwrap().push(job);
        Ok(())
    });
    w.s.lock().unwrap().cut_list.end_run();
    step_until(&mut h, "it is noticed", |_| {
        !held.lock().unwrap().is_empty()
    });
    h.step();
    assert!(!free(&h), "its number is not known");
    for job in std::mem::take(&mut *held.lock().unwrap()) {
        job();
    }
    step_until(&mut h, "the pieces are back", |h| {
        h.query_by_label_contains("of 8 left").is_none() && free(h)
    });
    assert_eq!(told(&h, CLOSED), [format!("Rocket: {CLOSED}")]);
}

/// Another window that is there has pieces of a design in a job. Each change
/// of the list asks whether it still is, and meanwhile the row stays as it
/// is: a plus that is held goes on.
#[test]
fn a_design_in_a_job_of_a_living_window_is_never_dimmed() {
    let mut w = window(MAT, CARD, &LARGE);
    w.tick_all(&LARGE);
    w.press(CUT);
    waits_at_its_check(&mut w);
    let other = another(w.dir.path());
    let (mut h, _) = harness_with_clock(&w.dir, other.clone());
    app_mut(&mut h).ui.workspace = Workspace::Jobs;
    h.run_plan();
    let held = hold_writes(&mut h);
    let note = |e: &mut Entry| e.job.steps[0].note = "x".into();
    assert!(flatcraft_engine::cut_list::change(&other, &EntryId("rocket".into()), note).unwrap());
    step_until(&mut h, "it asks", |_| !held.lock().unwrap().is_empty());
    for _ in 0..3 {
        h.step();
        let tick = h.get_by_role_and_label(Role::CheckBox, leak(list::tick_name("Rocket")));
        assert!(!tick.accesskit_node().is_disabled());
        assert!(!says(&h, list::COUNTING));
    }
    run_held(&held);
    h.run_plan();
    assert_eq!(notes(&h, CLOSED), 0);
}

/// The pieces of a window that crashed cannot be written, as on a full disk:
/// that is not tried in every look, and between two tries the row is free.
#[cfg(unix)]
#[test]
fn pieces_that_cannot_be_given_back_are_not_tried_all_the_time() {
    use std::os::unix::fs::PermissionsExt as _;
    use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
    let mut w = window(MAT, CARD, &LARGE);
    w.tick_all(&LARGE);
    w.press(CUT);
    waits_at_its_check(&mut w);
    let (mut h, _) = harness_with_clock(&w.dir, another(w.dir.path()));
    app_mut(&mut h).ui.workspace = Workspace::Jobs;
    h.run_plan();
    let tries = Arc::new(AtomicUsize::new(0));
    let cut = &mut app_mut(&mut h).ui.jobs.cut;
    cut.checker.look_every = std::time::Duration::ZERO;
    cut.checker.back_after = std::time::Duration::from_secs(600);
    let (count, start) = (Arc::clone(&tries), Arc::clone(&cut.writer.start));
    cut.writer.start = Arc::new(move |job| {
        count.fetch_add(1, SeqCst);
        start(job)
    });
    let folder = w.dir.path().join(store::DIR);
    let mode = |m| std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(m)).unwrap();
    mode(0o555);
    w.s.lock().unwrap().cut_list.end_run();
    let free = |h: &AppHarness| {
        let tick = h.get_by_role_and_label(Role::CheckBox, leak(list::tick_name("Rocket")));
        !tick.accesskit_node().is_disabled()
    };
    step_until(&mut h, "it is tried", |_| tries.load(SeqCst) > 0);
    step_until(&mut h, "it failed", free);
    for _ in 0..40 {
        h.step();
        std::thread::sleep(std::time::Duration::from_millis(5));
        assert!(free(&h));
    }
    let tried = tries.load(SeqCst);
    mode(0o755);
    assert_eq!(tried, 1);
    assert_eq!(notes(&h, CLOSED), 0);
}

/// Changes the list of the window `h`, so that it learns it again.
fn learn_again(h: &mut AppHarness, session: &SharedSession, note: &str) {
    let f = |e: &mut Entry| e.job.steps[0].note = note.into();
    assert!(flatcraft_engine::cut_list::change(session, &EntryId("rocket".into()), f).unwrap());
    h.step();
}

/// The list changes while the pieces of a window that is gone are on their way
/// back: they are given back once, not once more for each change.
#[test]
fn pieces_on_their_way_back_are_not_given_back_again() {
    let mut w = window(MAT, CARD, &LARGE);
    w.tick_all(&LARGE);
    w.press(CUT);
    waits_at_its_check(&mut w);
    let other = another(w.dir.path());
    let (mut h, _) = harness_with_clock(&w.dir, other.clone());
    app_mut(&mut h).ui.workspace = Workspace::Jobs;
    h.run_plan();
    let held = hold_writes(&mut h);
    // Only a change of the list asks for the pieces.
    app_mut(&mut h).ui.jobs.cut.checker.look_every = std::time::Duration::from_secs(600);
    w.s.lock().unwrap().cut_list.end_run();
    learn_again(&mut h, &other, "one");
    learn_again(&mut h, &other, "two");
    learn_again(&mut h, &other, "three");
    assert_eq!(run_held(&held), 1);
    for _ in 0..5 {
        h.step();
    }
    assert!(w.on_disk("Rocket").out.is_empty());
    assert_eq!(told(&h, CLOSED), [format!("Rocket: {CLOSED}")]);
    assert_eq!(held.lock().unwrap().len(), 0, "it tries it once more");
}

/// A change of the list that came while pieces were on their way back asked
/// for nothing. When that try had nothing to do, or failed, the pieces still
/// come back later.
#[cfg(unix)]
#[test]
fn pieces_come_back_after_a_try_that_did_not_help() {
    use std::os::unix::fs::PermissionsExt as _;
    for fails in [false, true] {
        let mut w = window(MAT, CARD, &LARGE);
        w.tick_all(&LARGE);
        w.press(CUT);
        waits_at_its_check(&mut w);
        let other = another(w.dir.path());
        let (mut h, _) = harness_with_clock(&w.dir, other.clone());
        app_mut(&mut h).ui.workspace = Workspace::Jobs;
        h.run_plan();
        let threads = Arc::clone(&app(&h).ui.jobs.cut.writer.start);
        let held = hold_writes(&mut h);
        let cut = &mut app_mut(&mut h).ui.jobs.cut;
        cut.checker.look_every = std::time::Duration::from_secs(600);
        cut.checker.back_after = std::time::Duration::ZERO;
        learn_again(&mut h, &other, "one");
        learn_again(&mut h, &other, "two");
        let folder = w.dir.path().join(store::DIR);
        let mode =
            |m| std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(m)).unwrap();
        if fails {
            w.s.lock().unwrap().cut_list.end_run();
            mode(0o555);
        }
        assert_eq!(run_held(&held), 1);
        mode(0o755);
        // The other window is there until the first try is over.
        w.s.lock().unwrap().cut_list.end_run();
        assert_eq!(w.on_disk("Rocket").out.len(), 1, "fails: {fails}");
        let cut = &mut app_mut(&mut h).ui.jobs.cut;
        cut.writer.start = threads;
        cut.checker.look_every = std::time::Duration::ZERO;
        step_until(&mut h, "the pieces are back", |h| notes(h, CLOSED) == 1);
        assert!(w.on_disk("Rocket").out.is_empty(), "fails: {fails}");
    }
}

/// Another process hangs with the lock of the list while FlatCraft closes:
/// the last number is written all the same.
#[test]
fn closing_writes_the_last_number_when_the_lock_is_held() {
    let mut w = window(ROLL, CARD, &THREE);
    let path = w.dir.path().join(flatcraft_engine::locks::LOCKS_DIR);
    std::fs::create_dir_all(&path).unwrap();
    let mut options = std::fs::File::options();
    let options = options.read(true).write(true).create(true).truncate(false);
    let lock = options.open(path.join("cut-list.lock")).unwrap();
    lock.try_lock().unwrap();
    type_into(&mut w.h, "Rocket", "7");
    eframe::App::on_exit(app_mut(&mut w.h), None);
    assert_eq!(w.on_disk("Rocket").count, 7);
    lock.unlock().unwrap();
}

/// Killed, or no power any more: nothing was closed, and the pieces that were
/// in the job are there again at the next start, with a warning.
#[test]
fn after_a_crash_the_pieces_are_there_again() {
    let mut w = window(MAT, CARD, &LARGE);
    w.tick_all(&LARGE);
    w.press(CUT);
    waits_at_its_check(&mut w);
    let mut next = next_start(w.dir.path());
    assert_eq!(told(&next.h, CLOSED), [format!("Rocket: {CLOSED}")]);
    let row = next.on_disk("Rocket");
    assert_eq!((row.count, row.left), (8, None));
    assert!(next.h.query_by_label_contains("of 8 left").is_none());
    next.tick_all(&LARGE);
    assert!(says(&next.h, "1 design, 8 pieces"));

    // Two jobs of one row: 6 are done, the other 2 were still to come.
    let mut w = window(MAT, CARD, &LARGE);
    let hold = common::held::Hold::default();
    hold.release();
    w.s.lock().unwrap().use_transports(Box::new(hold));
    w.tick_all(&LARGE);
    w.press(CUT);
    waits_at_its_check(&mut w);
    w.rest();
    w.press(CUT);
    let first = w.jobs()[0].id;
    let runner = common::held::runner(&w.s);
    runner.start(first, Origin::User, false).unwrap();
    step_until(&mut w.h, "the first is done", |_| {
        runner.get(first).unwrap().state == JobState::Done
    });
    w.h.run_plan();
    assert_eq!(w.on_disk("Rocket").left, None);
    let next = next_start(w.dir.path());
    assert_eq!(next.on_disk("Rocket").left, Some(2));
}

/// Done is done: no mark stays that a later start could take for a crash.
#[test]
fn a_job_that_is_done_leaves_no_mark() {
    let mut w = window(MAT, CARD, &LARGE);
    let hold = common::held::Hold::default();
    hold.release();
    w.s.lock().unwrap().use_transports(Box::new(hold));
    w.tick_all(&LARGE);
    w.press(CUT);
    let id = waits_at_its_check(&mut w);
    let runner = common::held::runner(&w.s);
    runner.start(id, Origin::User, false).unwrap();
    step_until(&mut w.h, "it is done", |_| {
        runner.get(id).unwrap().state == JobState::Done
    });
    w.h.run_plan();
    let next = next_start(w.dir.path());
    assert_eq!(notes(&next.h, CLOSED), 0);
    assert_eq!(next.on_disk("Rocket").left, Some(2));
}

/// Another FlatCraft on the same folder starts while the job waits: the
/// pieces are in that job, not lost.
#[test]
fn a_running_job_of_another_window_is_no_crash() {
    let mut w = window(MAT, CARD, &LARGE);
    w.tick_all(&LARGE);
    w.press(CUT);
    let id = waits_at_its_check(&mut w);
    let other = another(w.dir.path());
    let (mut h, _) = harness_with_clock(&w.dir, other);
    app_mut(&mut h).ui.workspace = Workspace::Jobs;
    h.run_plan();
    assert_eq!(notes(&h, CLOSED), 0);
    assert_eq!(w.on_disk("Rocket").left, Some(2));
    assert!(h.query_by_label_contains("2 of 8 left").is_some());

    // The job is cancelled there, and this window sees that.
    common::held::runner(&w.s).cancel(id);
    w.h.run_plan();
    assert_eq!(w.on_disk("Rocket").left, None);
    step_until(&mut h, "all eight", |h| {
        h.query_by_label_contains("of 8 left").is_none()
    });
}

/// A headless `flatcraft mcp` on the same folder changes the list: the window
/// shows it, and what the window writes later keeps it.
#[test]
fn a_change_of_another_process_is_seen_and_kept() {
    let mut w = window(ROLL, CARD, &THREE);
    let other = another(w.dir.path());
    let agent = |id: &str, params: Value| {
        flatcraft_engine::unlocked::execute(&other, id, params, Origin::Agent).unwrap()
    };
    let row = |h: &AppHarness, name: &str| {
        h.query_by_role_and_label(Role::ListItem, leak(name.into()))
            .is_some()
    };
    tick(&mut w.h, "Rocket");
    agent(
        "cut_list.set",
        json!({ "id": "rocket", "count": 20, "name": "Big rocket" }),
    );
    // Before the window had a frame: the name stays.
    flatcraft_engine::cut_list::change(&w.s, &EntryId("rocket".into()), |e| {
        e.job.steps[0].note = "x".into();
    })
    .unwrap();
    let on_disk = w.on_disk("Big rocket");
    assert_eq!(on_disk.count, 20);

    step_until(&mut w.h, "the new name", |h| row(h, "Big rocket"));
    w.h.run_plan();
    assert_eq!(number(&w.h, "Big rocket"), "20");
    assert!(says(&w.h, "1 design, 20 pieces"));
    // The number of the person counts again.
    type_into(&mut w.h, "Big rocket", "3");
    w.h.key_press(Key::Enter);
    w.h.run_plan();
    assert_eq!(w.on_disk("Big rocket").count, 3);
    let got = agent("cut_list.get", json!({}));
    assert_eq!(got["entries"][0]["count"], 3, "{got}");

    agent("cut_list.remove", json!({ "id": "star" }));
    step_until(&mut w.h, "it is gone", |h| !row(h, "Star"));
    assert!(row(&w.h, "Moon"));
}

/// The file of a ticked design is gone, and the window does not know yet.
#[test]
fn a_design_whose_file_is_gone_is_not_cut() {
    let mut w = window(ROLL, CARD, &THREE);
    w.tick_all(&THREE);
    assert!(!dimmed(&w.h, CUT));
    let at = button(&w.h, CUT.into()).rect().center();
    w.h.drag_at(at);
    w.h.step();
    std::fs::remove_file(store::path(w.dir.path(), &EntryId("star".into())).unwrap()).unwrap();
    w.h.drop_at(at);
    steps(&mut w.h, 3);
    w.h.run_plan();
    let made: Vec<_> = w.jobs().iter().map(made_of).collect();
    assert!(made.is_empty(), "{made:?}");
    step_until(&mut w.h, "the sheet without it", |h| {
        says(h, "2 designs, 5 pieces") && !dimmed(h, CUT)
    });
}

/// Nobody waits for a plan away from Jobs. Back there it is made again.
#[test]
fn leaving_jobs_stops_the_planning() {
    let mut w = window(ROLL, CARD, &THREE);
    let held = hold_plans(&mut w.h);
    w.tick_all(&THREE);
    w.pause();
    assert!(app(&w.h).ui.jobs.together.busy());
    app_mut(&mut w.h).ui.workspace = Workspace::Layout;
    steps(&mut w.h, 4);
    assert!(!app(&w.h).ui.jobs.together.busy(), "it goes on");
    run_held(&held);
    app_mut(&mut w.h).ui.workspace = Workspace::Jobs;
    steps(&mut w.h, 4);
    w.pause();
    assert_eq!(run_held(&held), 1);
    steps(&mut w.h, 4);
    assert!(!says(&w.h, PLANNING) && !dimmed(&w.h, CUT));
}

/// A row the person ticked is in a job of an agent already: its card says so.
#[test]
fn a_ticked_design_that_waits_in_a_job_of_an_agent() {
    let mut w = window(ROLL, CARD, &THREE);
    let cut = json!({ "entries": [{ "id": "rocket", "count": 2 }] });
    flatcraft_engine::unlocked::execute(&w.s, "cut_list.cut_together", cut, Origin::Agent).unwrap();
    w.h.run_plan();
    let hint = "Also in a job that waits: Rocket x 2.";
    let at = |h: &AppHarness, name: &str| {
        let row = h.get_all_by_role_and_label(Role::ListItem, leak(name.into()));
        let top = row.min_by(|a, b| a.rect().top().total_cmp(&b.rect().top()));
        top.unwrap().rect().left_bottom() + egui::vec2(120.0, -8.0)
    };
    let spot = at(&w.h, "Rocket");
    assert!(!card_says(&mut w.h, spot, hint), "without a tick");
    tick(&mut w.h, "Rocket");
    tick(&mut w.h, "Star");
    let spot = at(&w.h, "Rocket");
    assert!(card_says(&mut w.h, spot, hint));
    let spot = at(&w.h, "Star");
    assert!(!card_says(&mut w.h, spot, "Also in a job"));
}

/// Only the designs that are ticked stay in memory.
#[test]
fn a_design_that_is_not_ticked_is_let_go() {
    let mut w = window(ROLL, CARD, &THREE);
    w.tick_all(&THREE);
    w.h.run_plan();
    let held = |w: &Window| app(&w.h).ui.jobs.together.designs_held();
    assert_eq!(held(&w), 3);
    tick(&mut w.h, "Moon");
    w.h.run_plan();
    assert_eq!(held(&w), 2);
}
