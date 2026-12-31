//! "Save as file..." in the window: the item of the Send menu, its dialog,
//! the note after it and why it is dimmed.

use crate::common;
use common::RunPlan;

use std::path::PathBuf;
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use common::held::add_machine;
use common::{
    AppHarness, FakePicker, FakeRevealer, app, app_mut, harness_with, import_square, session,
    wait_until,
};
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use flatcraft::os_quit::{OsQuit, Reply};
use flatcraft::ui::files::{FilePicker, FileRequest, show_in_label};
use flatcraft::ui::jobs::again as ra;
use flatcraft::ui::jobs::panel;
use flatcraft::ui::jobs::tree::{CanRun, RowKey};
use flatcraft::ui::jobs::{Pick, RATE};
use flatcraft::ui::journal::{self, NO_FILE_SAVED, USE_NO_FILE_SAVED};
use flatcraft::ui::outcome;
use flatcraft::ui::save_file::QUIT_SAVING;
use flatcraft::ui::save_file::{
    CARD, ITEM, NOT_EVERY_PLOTTER, OLD_CARD, SAVED, SILHOUETTE_UNKNOWN, saved_files,
};
use flatcraft::ui::{Action, Workspace, cut};
use flatcraft_engine::cutlog::{self, Target};
use flatcraft_engine::jobs::JobState;
use flatcraft_engine::jobs::{again, stored};
use flatcraft_engine::machine_tools::NewTool;
use flatcraft_engine::machines::{MachineId, Machines};
use flatcraft_engine::session::Origin;
use flatcraft_engine::session::UnlockedHook;
use flatcraft_mcp::SharedSession;
use serde_json::{Value, json};

const JINKA: &str = "jinka-xl-pro-721";
const CAMEO: &str = "silhouette-cameo-2";

fn run(s: &SharedSession, cmd: &str, params: Value) -> Value {
    s.lock()
        .unwrap()
        .execute(cmd, params, Origin::User)
        .unwrap()
}

/// [`unsaid_shop`], where the question about the blade was put away.
fn shop(dir: &tempfile::TempDir, preset: &str, name: &str) -> (SharedSession, MachineId) {
    let (s, m) = unsaid_shop(dir, preset, name);
    s.lock().unwrap().leave_blade_question(&m).unwrap();
    (s, m)
}

/// A design with a square in step 1 that goes to a new machine of
/// `preset` named `name`, with values of the step's own.
fn unsaid_shop(dir: &tempfile::TempDir, preset: &str, name: &str) -> (SharedSession, MachineId) {
    let s = session(dir);
    let m = add_machine(&s, preset, name, None);
    run(&s, "job.set_plotter", json!({ "id": preset }));
    import_square(&s);
    values(&s, 1);
    (s, m)
}

fn values(s: &SharedSession, step: u64) {
    let what = json!({ "id": step, "speed": 5, "force": 10, "passes": 1 });
    run(s, "steps.set", what);
}

/// Another step with a square of its own; its id.
fn step(s: &SharedSession, tool: &str) -> u64 {
    let last = s
        .lock()
        .unwrap()
        .doc()
        .document
        .job
        .steps
        .last()
        .unwrap()
        .id
        .0;
    let id = run(s, "steps.add", json!({ "tool": tool, "after": last }))["id"]
        .as_u64()
        .unwrap();
    let object = import_square(s);
    run(s, "object.set_step", json!({ "ids": [object], "step": id }));
    values(s, id);
    id
}

/// A window in Prepare with the plan landed, a picker that answers with
/// `answers` and a revealer that only records.
fn window(
    dir: &tempfile::TempDir,
    s: &SharedSession,
    answers: Vec<PathBuf>,
) -> (AppHarness, FakePicker, FakeRevealer) {
    let picker = FakePicker::answering(answers);
    let shown = FakeRevealer::default();
    let (p, r) = (picker.clone(), shown.clone());
    let mut h = harness_with(dir, s.clone(), move |a| {
        a.with_file_picker(p).with_revealer(r)
    });
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    h.run_plan();
    (h, picker, shown)
}

fn open_menu(h: &mut AppHarness) {
    h.get_by_role_and_label(Role::Button, cut::SEND_MENU)
        .click();
    h.run_plan();
}

fn dimmed(h: &AppHarness) -> bool {
    h.get_by_role_and_label(Role::Button, ITEM)
        .accesskit_node()
        .is_disabled()
}

/// Opens the menu, presses the item and waits for the file.
fn save(h: &mut AppHarness) {
    open_menu(h);
    h.get_by_role_and_label(Role::Button, ITEM).click();
    h.step();
    wait_until(h, |a| a.file_save.busy());
}

/// A folder `name` in `dir` that is there.
fn folder(dir: &tempfile::TempDir, name: &str) -> PathBuf {
    let f = dir.path().join(name);
    std::fs::create_dir_all(&f).unwrap();
    f
}

/// What `job.save_file` writes for the design now: the same code as the
/// window's, tested against the plotter in the engine.
fn reference(dir: &tempfile::TempDir, s: &SharedSession, name: &str) -> Vec<u8> {
    let to = folder(dir, "reference").join(name);
    run(s, "job.save_file", json!({ "path": to }));
    std::fs::read(to).unwrap()
}

fn toasts(h: &AppHarness) -> Vec<String> {
    app(h)
        .ui
        .toasts
        .iter()
        .map(|t| format!("{}\n{}", t.text, t.detail.clone().unwrap_or_default()))
        .collect()
}

fn log(dir: &tempfile::TempDir) -> usize {
    cutlog::read(dir.path()).entries.len()
}

#[test]
fn the_item_saves_what_send_sends() {
    let dir = tempfile::tempdir().unwrap();
    let (s, _) = shop(&dir, JINKA, "Jinka");
    let expected = reference(&dir, &s, "a.plt");
    let to = folder(&dir, "stick").join("fox.plt");
    let (mut h, picker, shown) = window(&dir, &s, vec![to.clone()]);
    save(&mut h);
    assert_eq!(std::fs::read(&to).unwrap(), expected);
    assert_eq!(*picker.kinds.lock().unwrap(), ["save_file"]);
    assert_eq!(toasts(&h), [format!("{SAVED}\nfox.plt")]);
    h.get_by_role_and_label(Role::Button, show_in_label())
        .click();
    h.run_plan();
    assert_eq!(*shown.0.lock().unwrap(), [to]);
    assert_eq!(toasts(&h).len(), 1, "the note stays");
}

/// The first file cut with a blade nobody named says which offset it has and
/// counts as an answer, like a file of File Output.
#[test]
fn a_file_with_an_unknown_blade_says_so_once() {
    let line =
        "Made with the blade offset of the preset, 0.23 mm. Another blade may need another offset.";
    let answered = |s: &SharedSession, m: &MachineId| {
        let g = s.lock().unwrap();
        g.machines.get(m).unwrap().remembered.blade_answered
    };
    let dir = tempfile::tempdir().unwrap();
    let (s, m) = unsaid_shop(&dir, JINKA, "Jinka");
    let to = folder(&dir, "stick");
    let files = ["one.plt", "two.plt", "old.plt"].map(|n| to.join(n));
    let (mut h, _, shown) = window(&dir, &s, files.to_vec());
    assert!(!answered(&s, &m));
    save(&mut h);
    h.run_plan();
    assert_eq!(toasts(&h), [format!("{SAVED}\none.plt\n{line}")]);
    assert!(answered(&s, &m));
    // The file is still one click away, beside the way to the blade.
    let show = flatcraft::ui::files::reveal_label();
    h.get_by_role_and_label(Role::Button, show).click();
    h.run_plan();
    assert_eq!(*shown.0.lock().unwrap(), files[..1]);
    h.get_by_role_and_label(Role::Button, "Set the blade...")
        .click();
    h.run_plan();
    assert_eq!(app(&h).ui.workspace, Workspace::Machines);
    assert_eq!(app(&h).ui.manage.selected.as_ref(), Some(&m));
    // The next one has nothing to say.
    app_mut(&mut h).ui.toasts.clear();
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    h.key_press(egui::Key::Escape);
    h.run_plan();
    save(&mut h);
    assert_eq!(toasts(&h), [format!("{SAVED}\ntwo.plt")]);

    // An older job keeps its bytes, so its file says nothing of the preset of
    // now, and it answers nothing.
    s.lock().unwrap().ask_blade_again(&m).unwrap();
    app_mut(&mut h).ui.toasts.clear();
    let entry = newest(&dir);
    pick(&mut h, &entry, None);
    wait_until(&mut h, |a| {
        a.ui.jobs
            .picked_row()
            .is_none_or(|r| r.can_run != CanRun::Yes)
    });
    h.run_plan();
    let name = app(&h).ui.jobs.picked_row().unwrap().name.clone();
    open_run_menu(&mut h, &name);
    h.get_by_role_and_label(Role::Button, &under(&name)).click();
    h.step();
    wait_until(&mut h, |a| a.file_save.busy() || log(&dir) < 3);
    assert!(files[2].exists());
    let all = toasts(&h);
    assert!(all.iter().all(|t| !t.contains("blade offset")), "{all:?}");
    assert!(!answered(&s, &m));
}

#[test]
fn the_dialog_starts_at_the_right_place() {
    let dir = tempfile::tempdir().unwrap();
    let (s, _) = shop(&dir, JINKA, "Jinka");
    let (mut h, picker, _) = window(&dir, &s, Vec::new());
    let last = |picker: &FakePicker| picker.requests.lock().unwrap().last().unwrap().clone();

    // Never saved, no file yet: the system picks the folder.
    save(&mut h);
    let r = last(&picker);
    assert_eq!(r.directory, None);
    assert_eq!(
        r.filters,
        [("Plotter file".to_string(), vec!["plt".to_string()])]
    );
    let name = r.file_name.unwrap();
    assert!(name.ends_with("_Blade_Jinka.plt"), "{name}");

    let project = folder(&dir, "project");
    run(
        &s,
        "project.save",
        json!({ "path": project.join("Sticker.flatcraft") }),
    );
    h.run_plan();
    save(&mut h);
    let r = last(&picker);
    assert_eq!(r.directory, Some(project.clone()));
    let name = r.file_name.unwrap();
    assert!(name.starts_with("Sticker_"), "{name}");
    assert!(name.ends_with("_Blade_Jinka.plt"), "{name}");

    // The folder of the last file of this machine wins while it is there.
    let stick = folder(&dir, "stick");
    picker.answers.lock().unwrap().push(stick.join("one.plt"));
    save(&mut h);
    save(&mut h);
    assert_eq!(last(&picker).directory, Some(stick.clone()));
    std::fs::remove_dir_all(&stick).unwrap();
    save(&mut h);
    assert_eq!(last(&picker).directory, Some(project));
}

/// The note after several files says which of them go on the same sheet.
#[test]
fn files_on_the_same_sheet_are_named() {
    let roll = "Cut them one after the other and keep the start point.";
    let mat = "Leave it on the mat between them.";
    // (on a roll, how many steps, the steps that take the sheet out, the sentence)
    type Row = (bool, usize, &'static [u64], Option<String>);
    let rows: [Row; 4] = [
        (
            true,
            2,
            &[],
            Some(format!("All files go on the same paper. {roll}")),
        ),
        (
            true,
            3,
            &[1],
            Some(format!("Files 2 and 3 go on the same paper. {roll}")),
        ),
        (
            false,
            3,
            &[],
            Some(format!("All files go on the same sheet. {mat}")),
        ),
        (true, 3, &[1, 2], None),
    ];
    for (on_roll, steps, out, sentence) in rows {
        let dir = tempfile::tempdir().unwrap();
        // A Cameo cuts on a mat, the Jinka from its roll.
        let preset = if on_roll { JINKA } else { CAMEO };
        let (s, _) = shop(&dir, preset, "Cutter");
        if on_roll {
            run(&s, "job.set_media", json!({ "id": "roll" }));
        }
        for _ in 1..steps {
            step(&s, "blade");
        }
        for id in 1..=steps as u64 {
            let stays = !out.contains(&id);
            run(
                &s,
                "steps.set",
                json!({ "id": id, "mat_stays_loaded": stays }),
            );
        }
        let to = folder(&dir, "stick").join("fox.plt");
        let (mut h, ..) = window(&dir, &s, vec![to]);
        save(&mut h);
        let said = toasts(&h).join("\n");
        assert!(said.starts_with(&saved_files(steps)), "{said}");
        match sentence {
            Some(x) => assert!(said.contains(&x), "{on_roll} {steps} {out:?}: {said}"),
            None => assert!(
                !said.contains("go on the same"),
                "{on_roll} {steps} {out:?}: {said}"
            ),
        }
        // The note stays until the person closes it.
        assert!(app(&h).ui.toasts[0].lifetime().is_none());
    }
}

#[test]
fn cancel_does_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let (s, m) = shop(&dir, JINKA, "Jinka");
    let (mut h, picker, _) = window(&dir, &s, Vec::new());
    save(&mut h);
    assert_eq!(picker.kinds.lock().unwrap().len(), 1);
    assert!(toasts(&h).is_empty(), "{:?}", toasts(&h));
    assert_eq!(log(&dir), 0);
    let all = Machines::read(dir.path()).unwrap();
    assert_eq!(all.get(&m).unwrap().job_files, None);
}

/// Nothing of the plotter itself holds a file back: it is not connected,
/// it needs a reset, or a job waits on it.
#[test]
fn a_plotter_that_is_off_is_fine() {
    let dir = tempfile::tempdir().unwrap();
    let (s, m) = shop(&dir, JINKA, "Jinka");
    {
        let mut g = s.lock().unwrap();
        let config = g.config_dir.clone();
        g.machines.set_marks(&config, &m, true, None).unwrap();
    }
    let to = folder(&dir, "stick").join("fox.plt");
    let (mut h, ..) = window(&dir, &s, vec![to.clone()]);
    open_menu(&mut h);
    assert!(!dimmed(&h));
    h.get_by_role_and_label(Role::Button, ITEM).click();
    h.step();
    wait_until(&mut h, |a| a.file_save.busy());
    assert!(to.exists());

    // A job of this design waits for its start check on the machine.
    run(&s, "job.send", json!({}));
    h.run_plan();
    open_menu(&mut h);
    assert!(!dimmed(&h));
}

/// The job's own problems dim it, as they dim Send.
#[test]
fn a_problem_of_the_job_dims_it() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    add_machine(&s, JINKA, "Jinka", None);
    run(&s, "job.set_plotter", json!({ "id": JINKA }));
    let (mut h, ..) = window(&dir, &s, Vec::new());
    let why = |h: &mut AppHarness| {
        let ctx = h.ctx.clone();
        let snap = flatcraft::ui::prepare::snapshot(app_mut(h), &ctx);
        let st = &app(h).ui.cut;
        (cut::send_gate(st, &snap), cut::file_gate(st, &snap))
    };
    // Nothing to cut.
    let (send, file) = why(&mut h);
    assert!(file.is_err(), "{file:?}");
    assert_eq!(file, send);
    open_menu(&mut h);
    assert!(dimmed(&h));
    // The card says why.
    h.get_by_role_and_label(Role::Button, ITEM).hover();
    h.run_plan();
    assert!(h.query_all_by_label_contains(file.unwrap_err()).count() > 0);

    // Too large for the roll.
    let big = import_square(&s);
    run(&s, "job.set_media", json!({ "id": "roll" }));
    run(&s, "object.scale", json!({ "ids": [big], "factor": 400.0 }));
    values(&s, 1);
    h.run_plan();
    let (send, file) = why(&mut h);
    assert!(file.is_err(), "{file:?}");
    assert_eq!(file, send);
}

/// File machines and the simulator have their own sentence.
#[test]
fn machines_that_write_files_dim_it() {
    for (plotter, why) in [
        (None, "This machine already writes files. Press Send."),
        (
            Some("simulator:silhouette-cameo-2"),
            "The simulator only plays the job.",
        ),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let s = session(&dir);
        import_square(&s);
        if let Some(id) = plotter {
            run(&s, "job.set_plotter", json!({ "id": id }));
        }
        let (mut h, ..) = window(&dir, &s, Vec::new());
        open_menu(&mut h);
        assert!(dimmed(&h), "{why}");
        let ctx = h.ctx.clone();
        let snap = flatcraft::ui::prepare::snapshot(app_mut(&mut h), &ctx);
        assert_eq!(cut::file_gate(&app(&h).ui.cut, &snap), Err(why));
    }
}

/// Changes the design while the dialog is open.
struct Changing(FakePicker, SharedSession, u64);

impl FilePicker for Changing {
    fn pick_file(&mut self, req: &FileRequest) -> Option<PathBuf> {
        self.0.pick_file(req)
    }

    fn pick_files(&mut self, req: &FileRequest) -> Vec<PathBuf> {
        self.0.pick_files(req)
    }

    fn save_file(&mut self, req: &FileRequest) -> Option<PathBuf> {
        run(
            &self.1,
            "object.scale",
            json!({ "ids": [self.2], "factor": 2.0 }),
        );
        self.0.save_file(req)
    }

    fn pick_folder(&mut self, req: &FileRequest) -> Option<PathBuf> {
        self.0.pick_folder(req)
    }
}

#[test]
fn the_job_of_the_click_is_saved() {
    let dir = tempfile::tempdir().unwrap();
    let (s, _) = shop(&dir, JINKA, "Jinka");
    let object = s.lock().unwrap().doc().document.objects[0].id.0;
    let before = reference(&dir, &s, "before.plt");
    let to = folder(&dir, "stick").join("fox.plt");
    let picker = Changing(FakePicker::answering([to.clone()]), s.clone(), object);
    let mut h = harness_with(&dir, s.clone(), move |a| a.with_file_picker(picker));
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    h.run_plan();
    save(&mut h);
    assert_eq!(std::fs::read(&to).unwrap(), before);
    assert_ne!(reference(&dir, &s, "after.plt"), before, "it did change");
}

#[test]
fn a_failed_write_says_so() {
    let dir = tempfile::tempdir().unwrap();
    let (s, _) = shop(&dir, JINKA, "Jinka");
    let to = dir.path().join("gone").join("fox.plt");
    let (mut h, ..) = window(&dir, &s, vec![to.clone()]);
    save(&mut h);
    let said = toasts(&h).join("\n");
    assert!(
        said.contains(&to.parent().unwrap().display().to_string()),
        "{said}"
    );
    assert!(app(&h).ui.toasts[0].lifetime().is_none());
    assert_eq!(log(&dir), 0);
    open_menu(&mut h);
    assert!(!dimmed(&h), "ready again");
}

/// What the card says of the stick, by plotter.
#[test]
fn the_card_says_what_is_known_about_the_stick() {
    for (preset, added) in [
        (JINKA, None),
        (CAMEO, Some(SILHOUETTE_UNKNOWN)),
        ("vevor-sk-720t", Some(NOT_EVERY_PLOTTER)),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let s = session(&dir);
        add_machine(&s, preset, "Cutter", None);
        run(&s, "job.set_plotter", json!({ "id": preset }));
        import_square(&s);
        values(&s, 1);
        let (mut h, ..) = window(&dir, &s, Vec::new());
        open_menu(&mut h);
        h.get_by_role_and_label(Role::Button, ITEM).hover();
        h.run_plan();
        let card = match added {
            Some(x) => flatcraft::ui::groups::with_note(CARD, &format!(" {x}")),
            None => CARD.to_string(),
        };
        let card = flatcraft::ui::groups::full(&card);
        assert!(h.query_by_label(&card).is_some(), "{preset}: {card}");
    }
}

/// The command search finds it by the words people use for it.
#[test]
fn it_is_in_search() {
    for word in ["file", "stick", "usb", "plt", "save as file"] {
        let hits = flatcraft::ui::ribbon::search(word, 1);
        assert!(
            hits.iter().any(|h| h.title() == ITEM),
            "{word}: {:?}",
            hits.iter().map(|h| h.title()).collect::<Vec<_>>()
        );
    }
}

// ------------------------------------------------------------ older jobs

/// The entry of the newest job in the journal.
fn newest(dir: &tempfile::TempDir) -> String {
    cutlog::read(dir.path()).entries.last().unwrap().id.clone()
}

/// Jobs with the entry `entry` picked, or its step `step`.
fn pick(h: &mut AppHarness, entry: &str, step: Option<usize>) {
    app_mut(h).ui.workspace = Workspace::Jobs;
    h.run_plan();
    let key = RowKey::Entry(entry.into());
    app_mut(h).ui.jobs.picked = Some(match step {
        Some(step) => Pick::clicked(key, step),
        None => Pick::new(key, None),
    });
    h.run_plan();
    h.run_plan();
}

/// The name of "Save as file..." under a row of Recent, for `what`.
fn under(what: &str) -> String {
    panel::action_name(ITEM, what)
}

fn offered(h: &AppHarness, name: &str) -> bool {
    h.query_by_role_and_label(Role::Button, name)
        .is_some_and(|b| !b.accesskit_node().is_disabled())
}

/// Opens the menu beside "Run it again" of `what`.
fn open_run_menu(h: &mut AppHarness, what: &str) {
    let name = panel::action_name(ra::RUN_MENU, what);
    h.get_by_role_and_label(Role::Button, &name).click();
    h.run_plan();
}

/// A Jinka whose design was saved as a file once, with that file.
fn saved_once(
    dir: &tempfile::TempDir,
    answers: &[&str],
) -> (SharedSession, AppHarness, FakeRevealer, Vec<PathBuf>) {
    let (s, _) = shop(dir, JINKA, "Jinka");
    let to: Vec<PathBuf> = answers
        .iter()
        .map(|n| folder(dir, "stick").join(n))
        .collect();
    let (mut h, _, shown) = window(dir, &s, to.clone());
    save(&mut h);
    (s, h, shown, to)
}

#[test]
fn a_saved_job_says_what_it_is() {
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h, shown, to) = saved_once(&dir, &["fox.plt"]);
    app_mut(&mut h).ui.toasts.clear();
    let entry = newest(&dir);
    pick(&mut h, &entry, None);
    let row = app(&h).ui.jobs.picked_row().unwrap().clone();
    assert_eq!(panel::state_word(&row).0, SAVED);
    assert_eq!(panel::step_word(&row, &row.steps[0]).0, "Saved");
    assert_eq!(row.file.as_ref(), Some(&to[0]));
    assert!(!row.writes_file);
    h.get_by_role_and_label(Role::Button, show_in_label())
        .click();
    h.run_plan();
    assert_eq!(*shown.0.lock().unwrap(), to);

    // "Run it again" cuts it on the plotter, after its start check.
    let what = panel::action_name(ra::RUN_AGAIN, &row.name);
    wait_until(&mut h, |a| {
        a.ui.jobs
            .picked_row()
            .is_none_or(|r| r.can_run != CanRun::Yes)
    });
    h.run_plan();
    assert!(offered(&h, &what));
    h.get_by_role_and_label(Role::Button, &what).click();
    h.step();
    wait_until(&mut h, |_| {
        let g = s.lock().unwrap();
        !g.jobs
            .jobs()
            .iter()
            .any(|j| matches!(j.state, JobState::Waiting(_)))
    });

    // The journal says the same.
    app_mut(&mut h).ui.workspace = Workspace::Journal;
    h.run_plan();
    wait_until(&mut h, |a| a.ui.journal.loading());
    h.run_plan();
    assert!(h.query_all_by_label_contains(SAVED).count() > 0);
    assert_eq!(h.query_all_by_label("Done").count(), 0);
}

#[test]
fn a_saved_job_can_be_rated() {
    let dir = tempfile::tempdir().unwrap();
    let (_, mut h, ..) = saved_once(&dir, &["fox.plt"]);
    let entry = newest(&dir);
    pick(&mut h, &entry, None);
    assert!(offered(&h, RATE));
    // Nobody is asked how it went: nothing was cut yet.
    assert_eq!(app(&h).ui.toasts.len(), 1, "{:?}", toasts(&h));
    assert!(toasts(&h)[0].starts_with(SAVED));
}

#[test]
fn an_older_job_is_saved_from_recent() {
    let dir = tempfile::tempdir().unwrap();
    let (s, _) = shop(&dir, JINKA, "Jinka");
    step(&s, "pen");
    let stick = folder(&dir, "stick");
    let to = vec![
        stick.join("fox.plt"),
        stick.join("old.plt"),
        stick.join("one.plt"),
    ];
    let (mut h, picker, _) = window(&dir, &s, to);
    save(&mut h);
    let entry = newest(&dir);
    let first = cutlog::read(dir.path()).entries.pop().unwrap();
    pick(&mut h, &entry, None);
    let row = app(&h).ui.jobs.picked_row().unwrap().clone();
    let button = under(&row.name);
    wait_until(&mut h, |a| {
        a.ui.jobs
            .picked_row()
            .is_none_or(|r| r.can_run != CanRun::Yes)
    });
    h.run_plan();
    // "Run it again" stands level with the button beside it.
    app_mut(&mut h).ui.toasts.clear();
    h.run_plan();
    let beside = h
        .get_by_role_and_label(Role::Button, show_in_label())
        .rect();
    let run = panel::action_name(ra::RUN_AGAIN, &row.name);
    let run = h.get_by_role_and_label(Role::Button, &run).rect();
    let chevron = panel::action_name(ra::RUN_MENU, &row.name);
    let chevron = h.get_by_role_and_label(Role::Button, &chevron).rect();
    assert_eq!((run.top(), run.bottom()), (beside.top(), beside.bottom()));
    assert_eq!((chevron.top(), chevron.left()), (run.top(), run.right()));
    // It waits in the menu beside "Run it again", not in the row.
    assert!(h.query_by_role_and_label(Role::Button, &button).is_none());
    open_run_menu(&mut h, &row.name);
    h.get_by_role_and_label(Role::Button, &button).hover();
    h.run_plan();
    assert!(h.query_all_by_label_contains(OLD_CARD).count() > 0);
    h.get_by_role_and_label(Role::Button, &button).click();
    h.step();
    wait_until(&mut h, |a| a.file_save.busy() || log(&dir) < 2);
    assert_eq!(picker.kinds.lock().unwrap().len(), 2);
    let log_now = cutlog::read(dir.path());
    let saved = log_now.entries.last().unwrap();
    assert_eq!(saved.again_of.as_deref(), Some(entry.as_str()));
    assert!(saved.is_saved_file(), "{first:?}");

    // One step alone, from under that step.
    app_mut(&mut h)
        .ui
        .jobs
        .open
        .insert(RowKey::Entry(entry.clone()));
    pick(&mut h, &entry, Some(1));
    let name = panel::step_name(&row.steps[1]);
    wait_until(&mut h, |a| {
        a.ui.jobs
            .picked_row()
            .is_none_or(|r| r.can_run != CanRun::Yes)
    });
    h.run_plan();
    open_run_menu(&mut h, &name);
    h.get_by_role_and_label(Role::Button, &under(&name)).click();
    h.step();
    wait_until(&mut h, |a| a.file_save.busy() || log(&dir) < 3);
    let last = cutlog::read(dir.path()).entries.pop().unwrap();
    assert_eq!(last.steps.len(), 1);
    let Target::Saved { files } = last.target else {
        panic!("{:?}", last.target);
    };
    assert_eq!(files, [stick.join("one.plt")]);
}

#[test]
fn it_is_dimmed_with_a_reason() {
    // The data is gone.
    let dir = tempfile::tempdir().unwrap();
    let (_, mut h, ..) = saved_once(&dir, &["fox.plt"]);
    let entry = newest(&dir);
    std::fs::remove_file(stored::path(dir.path(), &entry).unwrap()).unwrap();
    pick(&mut h, &entry, None);
    wait_until(&mut h, |a| {
        a.ui.jobs
            .picked_row()
            .is_none_or(|r| r.can_run == CanRun::Looking)
    });
    h.run_plan();
    let row = app(&h).ui.jobs.picked_row().unwrap().name.clone();
    open_run_menu(&mut h, &row);
    let name = under(&row);
    assert!(!offered(&h, &name));
    h.get_by_role_and_label(Role::Button, &name).hover();
    h.run_plan();
    let gone = again::whats_wrong(stored::Unusable::Missing);
    assert!(h.query_all_by_label_contains(gone).count() > 0);

    // A machine that writes files, and the simulator.
    for (plotter, why) in [
        (None, "This machine already writes files. Press Send."),
        (
            Some("simulator:silhouette-cameo-2"),
            "The simulator only plays the job.",
        ),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let s = session(&dir);
        if let Some(id) = plotter {
            run(&s, "job.set_plotter", json!({ "id": id }));
        }
        import_square(&s);
        let (mut h, ..) = window(&dir, &s, Vec::new());
        run(&s, "job.send", json!({}));
        wait_until(&mut h, |_| {
            let g = s.lock().unwrap();
            g.jobs.jobs().iter().any(|j| j.state.is_active())
        });
        app_mut(&mut h).ui.workspace = Workspace::Jobs;
        h.run_plan();
        h.run_plan();
        let key = app(&h).ui.jobs.rows[0].key.clone();
        app_mut(&mut h).ui.jobs.picked = Some(Pick::new(key, None));
        h.run_plan();
        h.run_plan();
        let row = app(&h).ui.jobs.picked_row().unwrap().name.clone();
        open_run_menu(&mut h, &row);
        let name = under(&row);
        assert!(!offered(&h, &name), "{plotter:?}");
        h.get_by_role_and_label(Role::Button, &name).hover();
        h.run_plan();
        assert!(
            h.query_all_by_label_contains(why).count() > 0,
            "{plotter:?}"
        );
    }
}

/// A file far down in folders: the Journal shortens the folder in the
/// middle and keeps the name; the cards have both whole.
#[test]
fn a_long_path_of_a_saved_file_is_shortened() {
    let dir = tempfile::tempdir().unwrap();
    let (s, _) = shop(&dir, JINKA, "Jinka");
    let deep = folder(
        &dir,
        "stickers-for-the-spring-market/kitchen-and-pantry/second-try/stick",
    );
    let to = deep.join("fox.plt");
    let (mut h, ..) = window(&dir, &s, vec![to.clone()]);
    save(&mut h);
    app_mut(&mut h).ui.toasts.clear();
    app_mut(&mut h).ui.workspace = Workspace::Journal;
    h.step();
    wait_until(&mut h, |a| a.ui.journal.loading());
    h.run_plan();
    let rect = app(&h).ui.journal.rect.unwrap();
    let at = h
        .query_all_by_label("Unsaved design")
        .map(|n| n.rect().center())
        .find(|c| rect.contains(*c))
        .expect("the job's row");
    for pressed in [true, false] {
        h.event(egui::Event::PointerMoved(at));
        h.event(egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
        h.step();
    }
    h.run_plan();
    let whole = to.display().to_string();
    let folder = deep.display().to_string();
    assert_eq!(h.query_all_by_label(&whole).count(), 0);
    assert_eq!(h.query_all_by_label(&folder).count(), 0);
    let short = h.get_by_role_and_label(Role::Label, "fox.plt").rect();
    h.event(egui::Event::PointerMoved(short.center()));
    h.run_plan();
    assert!(h.query_all_by_label_contains(&whole).count() > 0);
    let shortened = h
        .query_all_by_label_contains("...")
        .find(|n| n.accesskit_node().role() == Role::Label)
        .expect("the shortened folder")
        .rect();
    h.event(egui::Event::PointerMoved(shortened.center()));
    h.run_plan();
    assert!(h.query_all_by_label_contains(&folder).count() > 0);
}

/// Holds the write of the next file until the sender says so: a slow disk.
fn slow_disk(s: &SharedSession) -> Sender<()> {
    let (go, wait) = channel::<()>();
    let wait = Mutex::new(wait);
    s.lock().unwrap().unlocked_hook = Some(UnlockedHook(Arc::new(move |id: &str| {
        // Other work off the lock goes on.
        if id == "job.save_file" {
            let _ = wait.lock().unwrap().recv_timeout(Duration::from_secs(60));
        }
    })));
    go
}

/// A way out of FlatCraft.
#[derive(Debug, Clone, Copy)]
enum Way {
    Menu,
    CloseButton,
    System,
}

const WAYS: [Way; 3] = [Way::Menu, Way::CloseButton, Way::System];

/// A window that answers the system's quits and has a clock of its own.
struct Leaving {
    h: AppHarness,
    system: &'static OsQuit,
    clock: Arc<Mutex<Instant>>,
    go: Sender<()>,
    _dir: tempfile::TempDir,
}

/// One whose file is being written to `to` (inside its folder).
fn leaving(to: &str) -> (Leaving, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let (s, _) = shop(&dir, JINKA, "Jinka");
    let to = dir.path().join(to);
    let system: &'static OsQuit = Box::leak(Box::new(OsQuit::new()));
    let clock = Arc::new(Mutex::new(Instant::now()));
    let (picker, c) = (FakePicker::answering([to.clone()]), clock.clone());
    let mut h = harness_with(&dir, s.clone(), move |a| {
        a.with_file_picker(picker)
            .with_os_quit(system)
            .with_clock(move || *c.lock().unwrap())
    });
    // The design counts as saved: a quit has nothing else to ask.
    s.lock().unwrap().docs[0].dirty = false;
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    h.run_plan();
    let go = slow_disk(&s);
    let w = Leaving {
        h,
        system,
        clock,
        go,
        _dir: dir,
    };
    (w, to)
}

impl Leaving {
    fn start_writing(&mut self) {
        open_menu(&mut self.h);
        self.h.get_by_role_and_label(Role::Button, ITEM).click();
        self.h.step();
        wait_until(&mut self.h, |a| !a.file_save.writing());
    }

    fn quit(&mut self, way: Way) {
        let ctx = self.h.ctx.clone();
        match way {
            Way::Menu => app_mut(&mut self.h).apply(&ctx, vec![Action::Quit]),
            Way::CloseButton => {
                let viewports = &mut self.h.input_mut().viewports;
                let root = viewports.get_mut(&egui::ViewportId::ROOT).unwrap();
                root.events.push(egui::ViewportEvent::Close);
            }
            Way::System => {
                app_mut(&mut self.h).pump_os_quit(&ctx);
                assert_eq!(self.system.decide(), Reply::Cancel, "the system waits");
                app_mut(&mut self.h).pump_os_quit(&ctx);
            }
        }
        self.h.step();
    }

    /// Lets the disk finish and takes its answer.
    fn finish(&mut self) {
        self.go.send(()).unwrap();
        wait_until(&mut self.h, |a| a.file_save.busy());
    }

    fn closing(&self) -> bool {
        app(&self.h).ui.closing
    }
}

#[test]
fn a_quit_waits_for_the_file_being_written() {
    for way in WAYS {
        let (mut w, to) = leaving("fox.plt");
        w.start_writing();
        w.quit(way);
        w.h.step();
        assert!(!w.closing(), "{way:?}");
        let held = toasts(&w.h);
        assert!(
            held.iter().any(|t| t.starts_with(QUIT_SAVING)),
            "{way:?}: {held:?}"
        );
        w.finish();
        assert!(w.closing(), "{way:?}");
        assert!(to.is_file(), "{way:?}");
    }
}

#[test]
fn a_write_that_fails_keeps_the_window_open() {
    for way in WAYS {
        let (mut w, _) = leaving("no-such-folder/fox.plt");
        w.start_writing();
        w.quit(way);
        assert!(!w.closing(), "{way:?}");
        w.finish();
        assert!(!w.closing(), "{way:?}");
        assert!(
            toasts(&w.h).iter().any(|t| t.contains("no-such-folder")),
            "{way:?}: {:?}",
            toasts(&w.h)
        );
        // The next quit has nothing to wait for.
        let ctx = w.h.ctx.clone();
        app_mut(&mut w.h).apply(&ctx, vec![Action::Quit]);
        assert!(w.closing(), "{way:?}");
    }
}

#[test]
fn a_disk_that_hangs_does_not_keep_the_window_open() {
    for way in WAYS {
        let (mut w, _) = leaving("fox.plt");
        w.start_writing();
        w.quit(way);
        *w.clock.lock().unwrap() += Duration::from_secs(9);
        w.h.step();
        assert!(!w.closing(), "{way:?}");
        *w.clock.lock().unwrap() += Duration::from_secs(2);
        w.h.step();
        assert!(w.closing(), "{way:?}");
        w.go.send(()).unwrap();
    }
}

/// Before anything is written there is nothing to lose.
#[test]
fn a_quit_goes_through_while_the_job_is_only_planned() {
    let (mut w, to) = leaving("fox.plt");
    open_menu(&mut w.h);
    w.h.get_by_role_and_label(Role::Button, ITEM).click();
    w.h.step();
    let ctx = w.h.ctx.clone();
    if !app(&w.h).file_save.writing() {
        app_mut(&mut w.h).apply(&ctx, vec![Action::Quit]);
        assert!(w.closing());
    }
    assert!(!to.exists() || w.closing());
    let _ = w.go.send(());
}

/// The system dialog asked about this very name.
#[test]
fn a_file_that_is_there_is_replaced() {
    let dir = tempfile::tempdir().unwrap();
    let (s, _) = shop(&dir, JINKA, "Jinka");
    let expected = reference(&dir, &s, "a.plt");
    let stick = folder(&dir, "stick");
    let to = stick.join("fox.plt");
    std::fs::write(&to, b"old").unwrap();
    let (mut h, ..) = window(&dir, &s, vec![to.clone()]);
    save(&mut h);
    assert_eq!(std::fs::read(&to).unwrap(), expected);
    assert_eq!(std::fs::read_dir(&stick).unwrap().count(), 1);
}

#[test]
fn a_change_after_the_click_is_not_saved() {
    let dir = tempfile::tempdir().unwrap();
    let (s, _) = shop(&dir, JINKA, "Jinka");
    let expected = reference(&dir, &s, "a.plt");
    let to = folder(&dir, "stick").join("fox.plt");
    let (mut h, ..) = window(&dir, &s, vec![to.clone()]);
    let ctx = h.ctx.clone();
    let doc_id = s.lock().unwrap().doc().id();
    let click = Action::SaveFile {
        doc_id,
        plotter_id: None,
    };
    app_mut(&mut h).apply(&ctx, vec![click]);
    // Before the thread's answer is taken.
    import_square(&s);
    wait_until(&mut h, |a| a.file_save.busy());
    assert_eq!(std::fs::read(&to).unwrap(), expected);
}

/// A picker that changes something while its dialog is open.
struct Meanwhile(Box<dyn FnMut() + Send>, PathBuf);

impl FilePicker for Meanwhile {
    fn pick_file(&mut self, _: &FileRequest) -> Option<PathBuf> {
        None
    }
    fn pick_files(&mut self, _: &FileRequest) -> Vec<PathBuf> {
        Vec::new()
    }
    fn save_file(&mut self, _: &FileRequest) -> Option<PathBuf> {
        (self.0)();
        Some(self.1.clone())
    }
    fn pick_folder(&mut self, _: &FileRequest) -> Option<PathBuf> {
        None
    }
}

#[test]
fn the_machine_may_change_while_the_dialog_is_open() {
    let dir = tempfile::tempdir().unwrap();
    let (s, machine) = shop(&dir, JINKA, "Jinka");
    let expected = reference(&dir, &s, "a.plt");
    let to = folder(&dir, "stick").join("fox.plt");
    let other = add_machine(&s, CAMEO, "Cameo", None);
    let (t, m, o) = (s.clone(), machine.clone(), other.clone());
    let change = move || {
        let mut g = t.lock().unwrap();
        let new = NewTool::Blade {
            numbered_cap: false,
            angle_deg: 30.0,
            offset_mm: 0.9,
            name: "Other blade".into(),
        };
        g.add_tool(&m, new, Some(30.0)).unwrap();
        let id = g.doc().id();
        // As the window's Machine list does it: the pick and its preset.
        g.pick_machine(id, Some(o.clone()));
        g.execute("job.set_plotter", json!({ "id": CAMEO }), Origin::User)
            .unwrap();
        assert_eq!(g.goes_to(id).machine.as_ref(), Some(&o));
    };
    let picker = Meanwhile(Box::new(change), to.clone());
    let mut h = harness_with(&dir, s.clone(), move |a| a.with_file_picker(picker));
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    h.run_plan();
    save(&mut h);
    assert_eq!(std::fs::read(&to).unwrap(), expected);
    let entry = cutlog::read(dir.path()).entries.pop().unwrap();
    assert_eq!(entry.machine_id, Some(machine));
}

#[test]
fn only_one_file_is_saved_at_a_time() {
    let dir = tempfile::tempdir().unwrap();
    let (s, _) = shop(&dir, JINKA, "Jinka");
    let stick = folder(&dir, "stick");
    let to = [stick.join("a.plt"), stick.join("b.plt")];
    let (mut h, picker, _) = window(&dir, &s, to.to_vec());
    save(&mut h);
    let entry = newest(&dir);
    let go = slow_disk(&s);
    let ctx = h.ctx.clone();
    let doc_id = s.lock().unwrap().doc().id();
    let click = || Action::SaveFile {
        doc_id,
        plotter_id: None,
    };
    app_mut(&mut h).apply(&ctx, vec![click()]);
    app_mut(&mut h).apply(&ctx, vec![click()]);
    wait_until(&mut h, |a| !a.file_save.writing());
    // The menu and an older job wait too.
    app_mut(&mut h).apply(&ctx, vec![click()]);
    app_mut(&mut h).save_old_job_now(&ctx, entry, None);
    go.send(()).unwrap();
    wait_until(&mut h, |a| a.file_save.busy());
    h.run_plan();
    assert_eq!(picker.kinds.lock().unwrap().len(), 2);
    assert_eq!(log(&dir), 2);
}

#[test]
fn an_older_job_keeps_its_bytes_through_the_window() {
    let dir = tempfile::tempdir().unwrap();
    let (s, _) = shop(&dir, JINKA, "Jinka");
    let stick = folder(&dir, "stick");
    let to = [stick.join("then.plt"), stick.join("again.plt")];
    let (mut h, ..) = window(&dir, &s, to.to_vec());
    save(&mut h);
    let entry = newest(&dir);
    let then = std::fs::read(&to[0]).unwrap();
    // Another square: today's design gives other bytes.
    import_square(&s);
    assert_ne!(reference(&dir, &s, "now.plt"), then);
    pick(&mut h, &entry, None);
    let row = app(&h).ui.jobs.picked_row().unwrap().name.clone();
    wait_until(&mut h, |a| {
        a.ui.jobs
            .picked_row()
            .is_none_or(|r| r.can_run != CanRun::Yes)
    });
    h.run_plan();
    open_run_menu(&mut h, &row);
    h.get_by_role_and_label(Role::Button, &under(&row)).click();
    h.step();
    wait_until(&mut h, |a| a.file_save.busy());
    assert_eq!(std::fs::read(&to[1]).unwrap(), then);
}

/// A design that was not kept is no reason to think the job is lost: the
/// note says which of the two it is.
#[test]
fn a_design_that_was_not_kept_is_said_after_the_file() {
    let dir = tempfile::tempdir().unwrap();
    let (s, _) = shop(&dir, JINKA, "Jinka");
    let stick = folder(&dir, "stick");
    let to = [stick.join("then.plt"), stick.join("again.plt")];
    let (mut h, ..) = window(&dir, &s, to.to_vec());
    save(&mut h);
    let entry = newest(&dir);
    let design = flatcraft_engine::jobs::stored::design_path(dir.path(), &entry).unwrap();
    std::fs::write(design, b"junk").unwrap();
    app_mut(&mut h).ui.toasts.clear();
    let ctx = h.ctx.clone();
    app_mut(&mut h).save_old_job_now(&ctx, entry, None);
    h.step();
    wait_until(&mut h, |a| a.file_save.busy());
    let said = toasts(&h).join("\n");
    assert!(
        said.contains("The design of this job could not be kept"),
        "{said}"
    );
    assert!(!said.contains("to run this job again"), "{said}");
}

#[test]
fn a_rating_of_a_saved_file_is_stored() {
    let dir = tempfile::tempdir().unwrap();
    let (_s, mut h, ..) = saved_once(&dir, &["fox.plt"]);
    app_mut(&mut h).ui.toasts.clear();
    let entry = newest(&dir);
    pick(&mut h, &entry, None);
    h.get_by_role_and_label(Role::Button, RATE).click();
    wait_until(&mut h, |a| a.ui.outcome.is_none());
    h.run_plan();
    for choice in [outcome::THROUGH_YES, outcome::BACKING_NO] {
        h.get_by_role_and_label(Role::RadioButton, choice).click();
        h.run_plan();
    }
    h.root()
        .children_recursive()
        .filter(|n| n.accesskit_node().role() == Role::Dialog)
        .find(|d| d.query_by_label(outcome::THROUGH_Q).is_some())
        .expect("the question is open")
        .get_by_role_and_label(Role::Button, outcome::SAVE)
        .click();
    h.run_plan();
    wait_until(&mut h, |a| a.ui.outcome.is_some());
    let e = cutlog::read(dir.path()).entries.pop().unwrap();
    assert!(e.rating.is_some(), "{:?}", e.rating);
    assert!(e.was_cut());
}

/// Clear takes the files saved since the start off Recent too; the journal
/// keeps them, and Undo clear brings them back.
#[test]
fn clear_takes_saved_files_off_recent() {
    let dir = tempfile::tempdir().unwrap();
    let (_s, mut h, ..) = saved_once(&dir, &["fox.plt"]);
    app_mut(&mut h).ui.toasts.clear();
    let entry = newest(&dir);
    // One of an earlier run of FlatCraft stays.
    let mut old = cutlog::read(dir.path()).entries.pop().unwrap();
    old.id = "old".into();
    old.date = "2026-01-02T10:00:00Z".into();
    let mut lines = std::fs::read_to_string(dir.path().join(cutlog::FILE)).unwrap();
    let mut line = serde_json::to_value(&old).unwrap();
    line["kind"] = json!("saved_file");
    lines.push_str(&format!("{line}\n"));
    std::fs::write(dir.path().join(cutlog::FILE), lines).unwrap();
    pick(&mut h, &entry, None);
    let listed = |h: &AppHarness, id: &str| {
        let key = RowKey::Entry(id.into());
        app(h).ui.jobs.rows.iter().any(|r| r.key == key)
    };
    assert!(listed(&h, &entry));
    assert!(app(&h).ui.jobs.can_clear());
    app_mut(&mut h).ui.jobs.clear();
    h.run_plan();
    assert!(!listed(&h, &entry));
    assert_eq!(log(&dir), 2);
    app_mut(&mut h).ui.jobs.undo_clear();
    h.run_plan();
    assert!(listed(&h, &entry));
}

/// What the files do not hold is said after the save.
#[test]
fn the_note_names_what_was_left_out() {
    let dir = tempfile::tempdir().unwrap();
    let (s, _) = shop(&dir, JINKA, "Jinka");
    step(&s, "blade");
    run(&s, "steps.add", json!({ "name": "Empty one" }));
    let to = folder(&dir, "stick").join("fox.plt");
    let (mut h, ..) = window(&dir, &s, vec![to]);
    save(&mut h);
    let said = toasts(&h).join("\n");
    assert!(
        said.contains("Empty one is not in the files: nothing to cut."),
        "{said}"
    );
}

/// The journal says "saved" of a job that was never sent.
#[test]
fn a_saved_job_is_not_called_sent_in_the_journal() {
    let dir = tempfile::tempdir().unwrap();
    let (_s, mut h, ..) = saved_once(&dir, &["fox.plt"]);
    app_mut(&mut h).ui.toasts.clear();
    app_mut(&mut h).ui.workspace = Workspace::Journal;
    h.run_plan();
    wait_until(&mut h, |a| a.ui.journal.loading());
    h.run_plan();
    let rect = app(&h).ui.journal.rect.unwrap();
    let at = h
        .query_all_by_label("Unsaved design")
        .map(|n| n.rect().center())
        .find(|c| rect.contains(*c))
        .expect("the job's row");
    for pressed in [true, false] {
        h.event(egui::Event::PointerMoved(at));
        h.event(egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
        h.step();
    }
    h.run_plan();
    for (button, why) in [
        ("Show the project file", NO_FILE_SAVED),
        (journal::USE, USE_NO_FILE_SAVED),
    ] {
        let at = h
            .get_by_role_and_label(Role::Button, button)
            .rect()
            .center();
        h.event(egui::Event::PointerMoved(at));
        h.run_plan();
        assert!(h.query_all_by_label_contains(why).count() > 0, "{why}");
    }
}
