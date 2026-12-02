//! The start check: the dialog shown before a knife moves. It lists the
//! machine, the mat, the material and the blade (or pen), leads with what
//! changes between steps, and only the person's click on its start button
//! lets the job go.

mod common;
use common::RunPlan;

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use common::{AppHarness, app, app_mut, harness, harness_with, import_square, session};
use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use flatcraft::ui::Workspace;
use flatcraft::ui::dialog::Answer;
use flatcraft::ui::start_check::{self, StartCheck};
use flatcraft::ui::theme::Tokens;
use flatcraft_device::PresetInfo;
use flatcraft_engine::jobs::JobId;
use flatcraft_engine::jobs::state::{Check, CheckReason, JobState, JobView, ToolLine};
use flatcraft_engine::machines::{MachineId, Machines};
use flatcraft_engine::session::Origin;
use flatcraft_mcp::SharedSession;
use serde_json::{Value, json};

fn run(s: &SharedSession, cmd: &str, params: Value) -> Value {
    s.lock()
        .unwrap()
        .execute(cmd, params, Origin::User)
        .unwrap()
}

/// A test machine named "Workbench test", picked for the document, with
/// cardstock (blade 3) as the material.
fn test_machine(s: &SharedSession) -> MachineId {
    let mut g = s.lock().unwrap();
    g.prefs.developer = true;
    let info = PresetInfo {
        id: "test-machine".into(),
        name: "Workbench test".into(),
        system: true,
        inherits: None,
        simulator: false,
        developer: false,
        import_hint: None,
    };
    let dir = g.config_dir.clone();
    let mut id = None;
    let (fresh, written) = Machines::update(&dir, &g.machines, |m| id = Some(m.add(&info)));
    written.unwrap();
    g.machines = fresh;
    drop(g);
    run(s, "job.set_plotter", json!({ "id": "test-machine" }));
    run(s, "job.set_material", json!({ "id": "cardstock" }));
    id.unwrap()
}

fn jobs(s: &SharedSession) -> Vec<JobView> {
    let runner = s.lock().unwrap().jobs.clone();
    runner.jobs()
}

/// Steps frames until `done` holds; fails after 10 s.
fn step_until(h: &mut AppHarness, what: &str, done: impl Fn(&AppHarness) -> bool) {
    let start = std::time::Instant::now();
    while !done(h) {
        assert!(start.elapsed() < Duration::from_secs(10), "{what}");
        h.step();
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// The window's clock, moved by hand.
type Clock = Arc<Mutex<Instant>>;

/// A window on Cut with a square and the test machine; the person's Send
/// queued a job, and its start check is open and past its quiet moment.
fn waiting_check() -> (tempfile::TempDir, SharedSession, AppHarness) {
    let (d, s, mut h, clock) = fresh_check();
    past_quiet(&mut h, &clock);
    (d, s, h)
}

/// Moves the window's clock past the quiet moment of a check that opened
/// by itself.
fn past_quiet(h: &mut AppHarness, clock: &Clock) {
    *clock.lock().unwrap() += start_check::QUIET + Duration::from_millis(1);
    h.run_plan();
}

/// Like [`waiting_check`], in the frame the check opened by itself, with
/// the window's clock standing still.
fn fresh_check() -> (tempfile::TempDir, SharedSession, AppHarness, Clock) {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    test_machine(&s);
    let clock: Clock = Arc::new(Mutex::new(Instant::now()));
    let c = clock.clone();
    let mut h = harness_with(&dir, s.clone(), move |a| {
        a.with_clock(move || *c.lock().unwrap())
    });
    app_mut(&mut h).ui.workspace = Workspace::Cut;
    h.run_plan();
    h.get_by_role_and_label(Role::Button, "Send to Workbench test")
        .click();
    h.run_plan();
    step_until(&mut h, "the start check", |h| {
        h.query_by_label(&title_of(h)).is_some()
    });
    (dir, s, h, clock)
}

fn title_of(h: &AppHarness) -> String {
    match &app(h).ui.start_check.open {
        Some(c) => start_check::title(&c.check),
        None => "no start check open".into(),
    }
}

fn waiting(s: &SharedSession) -> bool {
    jobs(s)
        .iter()
        .any(|j| matches!(&j.state, JobState::Waiting(c) if c.reason == CheckReason::Start))
}

#[test]
fn the_check_lists_machine_mat_material_and_blade() {
    let (_d, s, h) = waiting_check();
    let job = jobs(&s)[0].name.clone();
    let title = format!("Start \"{job}\" on Workbench test?");
    h.get_by_label(&title);
    h.get_by_label(start_check::LEAD);
    for line in ["Machine", "Mat", "Material", "Blade"] {
        let tick = h.get_by_role_and_label(Role::CheckBox, line);
        // Optional: never ticked to begin with.
        assert_ne!(
            tick.accesskit_node().toggled(),
            Some(egui::accesskit::Toggled::True),
            "{line}"
        );
    }
    let open = app(&h).ui.start_check.open.as_ref().unwrap().check.clone();
    assert_eq!(open.machine, "Workbench test");
    assert!(open.material.starts_with("Cardstock"), "{}", open.material);
    assert!(!open.mat.is_empty());
    // Each line: its value, then a dimmed line under it, right of its box.
    beside(&h, "Machine", "Workbench test");
    beside(&h, "Machine", &format!("{}, connected", open.model));
    beside(&h, "Mat", &open.mat);
    beside(&h, "Material", &open.material);
    beside(
        &h,
        "Material",
        &format!("speed {}, force {}, 1 pass", open.speed, open.force),
    );
    beside(&h, "Blade", "Set to 3");
    h.get_by_label(start_check::BLADE_SUB);
    h.get_by_label(start_check::FOOTER);
    // The mat drawing.
    h.get_by_role_and_label(Role::Image, start_check::DRAWING_NAME);
    // A first start has nothing to stop yet: Not now and Start cutting.
    h.get_by_role_and_label(Role::Button, start_check::NOT_NOW);
    h.get_by_role_and_label(Role::Button, "Start cutting");
    assert!(
        h.query_by_role_and_label(Role::Button, start_check::STOP_JOB)
            .is_none()
    );
    for text in [
        start_check::LEAD,
        start_check::FOOTER,
        start_check::BLADE_SUB,
        start_check::MAT_STAYS,
        start_check::PEN_LINE,
        start_check::NOT_NOW_HINT,
        start_check::STOP_HINT,
        start_check::TICK_HINT,
    ] {
        assert!(!text.contains('\u{2014}'), "{text}");
    }
}

/// The text `text` is shown right of the tick box `tick`, from its row
/// down (the value and the line under it).
fn beside(h: &AppHarness, tick: &str, text: &str) {
    let b = h.get_by_role_and_label(Role::CheckBox, tick).rect();
    let found = h.query_all_by_label(text).any(|n| {
        let r = n.rect();
        r.left() > b.right() && r.top() >= b.top() - 4.0 && r.top() < b.bottom() + 40.0
    });
    let all: Vec<_> = h.query_all_by_label(text).map(|n| n.rect()).collect();
    assert!(found, "{text} beside {tick} {b:?}: {all:?}");
}

/// A hand-made check, shown by the dialog alone.
fn check(reason: CheckReason, tool: ToolLine) -> Check {
    Check {
        reason,
        job: "Rocket tags".into(),
        machine: "Workbench test".into(),
        model: "Test machine".into(),
        connected: true,
        step_index: 0,
        step_count: 1,
        step_name: "Cut".into(),
        mat: "Standard 12 x 12".into(),
        mat_stays_loaded: false,
        material: "Cardstock".into(),
        speed: 3,
        force: 18,
        passes: 1,
        tool,
        changes: Vec::new(),
        note: String::new(),
    }
}

type DialogHarness = Harness<'static, (StartCheck, Vec<Answer>)>;

fn dialog(c: Check) -> DialogHarness {
    let mut h = Harness::builder()
        .with_size([900.0, 900.0])
        .with_context_setup(flatcraft::ui::fonts::install)
        .build_ui_state(
            |ui, st: &mut (StartCheck, Vec<Answer>)| {
                let t = Tokens::dark();
                if let Some(a) = start_check::show(ui.ctx(), &mut st.0, &t, Instant::now()) {
                    st.1.push(a);
                }
            },
            (StartCheck::new(JobId(7), c, None), Vec::new()),
        );
    h.run(); // run: the dialog alone, no workers to wait for
    h
}

#[test]
fn a_pen_step_says_put_the_pen_in_and_start_drawing() {
    let h = dialog(check(CheckReason::Start, ToolLine::Pen));
    h.get_by_role_and_label(Role::CheckBox, "Pen");
    h.get_by_label(start_check::PEN_LINE);
    assert!(h.query_by_role_and_label(Role::CheckBox, "Blade").is_none());
    assert!(h.query_by_label(start_check::BLADE_SUB).is_none());
    h.get_by_role_and_label(Role::Button, "Start drawing");
    assert!(
        h.query_by_role_and_label(Role::Button, "Start cutting")
            .is_none()
    );
    h.get_by_label("Start \"Rocket tags\" on Workbench test?");
}

#[test]
fn between_steps_the_check_leads_with_the_changes_and_the_note() {
    let mut c = check(
        CheckReason::NextStep,
        ToolLine::Blade {
            setting: Some("3".into()),
        },
    );
    c.step_index = 1;
    c.step_count = 2;
    c.step_name = "Cut out".into();
    c.mat_stays_loaded = true;
    c.changes = vec!["The pen comes out, the blade goes in (set to 3).".into()];
    c.note = "Cut slowly round the fins.".into();
    let mut h = dialog(c);
    let title = h
        .get_by_label("Step 2 of 2 on Workbench test: Cut out")
        .rect();
    let lead = h
        .get_by_label("Step 1 is done. Change these before the next step starts.")
        .rect();
    let change = h
        .get_by_label_contains("The pen comes out, the blade goes in (set to 3).")
        .rect();
    let note_head = h.get_by_label(start_check::NOTE_HEADING).rect();
    let note = h.get_by_label("Cut slowly round the fins.").rect();
    let machine = h.get_by_role_and_label(Role::CheckBox, "Machine").rect();
    // Title, lead, the changes, the note, then the usual lines.
    assert!(title.top() < lead.top());
    assert!(lead.bottom() <= change.top());
    assert!(change.bottom() <= note_head.top());
    assert!(note_head.bottom() <= note.top());
    assert!(note.bottom() <= machine.top());
    // The mat stays loaded from the step before.
    h.get_by_label(start_check::MAT_STAYS);
    // Not now, Stop the job and Start step 2.
    h.get_by_role_and_label(Role::Button, start_check::NOT_NOW);
    h.get_by_role_and_label(Role::Button, "Start step 2");
    h.get_by_role_and_label(Role::Button, start_check::STOP_JOB)
        .click();
    h.run(); // run: the dialog alone, no workers to wait for
    assert_eq!(h.state().1, vec![Answer::Secondary]);
    // A resume and a failure before it can stop the job too; a first
    // start cannot.
    let resume = dialog(check(CheckReason::Resume, ToolLine::Pen));
    resume.get_by_label("Resume \"Rocket tags\" on Workbench test?");
    resume.get_by_label(start_check::LEAD);
    resume.get_by_role_and_label(Role::Button, start_check::STOP_JOB);
    let failed = dialog(check(
        CheckReason::AfterFailure("The cable came loose.".into()),
        ToolLine::Blade { setting: None },
    ));
    failed.get_by_role_and_label(Role::Button, start_check::STOP_JOB);
    failed.get_by_label_contains("The cable came loose.");
    // A blade without a setting never says "Set to " with nothing after.
    assert!(failed.query_by_label("Set to ").is_none());
    failed.get_by_label(start_check::BLADE_SUB);
}

#[test]
fn not_now_keeps_the_job_waiting() {
    let (_d, s, mut h) = waiting_check();
    let title = title_of(&h);
    h.get_by_role_and_label(Role::Button, start_check::NOT_NOW)
        .click();
    h.run_plan();
    // The dialog is gone, the job still waits at its check.
    assert!(h.query_by_label(&title).is_none());
    assert!(waiting(&s));
    // It does not pop up again on its own.
    for _ in 0..5 {
        h.step();
    }
    assert!(h.query_by_label(&title).is_none());
    // A toast offers it again.
    let job = jobs(&s)[0].name.clone();
    let text = start_check::waits(&job, "Workbench test");
    assert!(!text.contains('\u{2014}'));
    assert!(app(&h).ui.toasts.iter().any(|t| t.text == text));
    h.get_by_role_and_label(Role::Button, start_check::OPEN_AGAIN)
        .click();
    h.run_plan();
    h.get_by_label(&title);
    assert!(waiting(&s));
    // Nothing is shown in a session without a window.
    let dir = tempfile::tempdir().unwrap();
    let headless = session(&dir);
    headless.lock().unwrap().has_ui = false;
    import_square(&headless);
    let machine = test_machine(&headless);
    headless.lock().unwrap().prefs.allow_agent_cuts = true;
    let mut h2 = harness(&dir, headless.clone(), false);
    let r = flatcraft_engine::unlocked::execute(
        &headless,
        "job.send",
        json!({ "machine_id": machine.0 }),
        Origin::Agent,
    )
    .unwrap();
    assert_eq!(r["state"], json!("waiting"), "{r}");
    for _ in 0..5 {
        h2.step();
    }
    assert!(app(&h2).ui.start_check.open.is_none());
}

#[test]
fn start_cutting_runs_the_test_machine() {
    let (_d, s, mut h, clock) = fresh_check();
    past_quiet(&mut h, &clock);
    let title = title_of(&h);
    h.get_by_role_and_label(Role::Button, "Start cutting")
        .click();
    h.run_plan();
    assert!(h.query_by_label(&title).is_none());
    step_until(&mut h, "the test machine runs", |_| {
        jobs(&s)
            .iter()
            .any(|j| matches!(j.state, JobState::Running { .. } | JobState::Done))
    });
    // An agent's knife job waits for the person too: an agent cannot
    // answer it, the person's click does.
    let runner = s.lock().unwrap().jobs.clone();
    for j in runner.jobs() {
        runner.stop(j.id);
    }
    step_until(&mut h, "the first job ends", |_| {
        jobs(&s).iter().all(|j| !j.state.is_active())
    });
    let machine = s.lock().unwrap().machines.list.last().unwrap().id.clone();
    let s2 = s.clone();
    let r = std::thread::spawn(move || {
        flatcraft_engine::unlocked::execute(
            &s2,
            "job.send",
            json!({ "machine_id": machine.0 }),
            Origin::Agent,
        )
    })
    .join()
    .unwrap()
    .unwrap();
    let id = JobId(r["job_id"].as_u64().unwrap());
    step_until(&mut h, "the agent's start check", |h| {
        app(h).ui.start_check.open.as_ref().map(|c| c.job) == Some(id)
    });
    assert!(runner.start(id, Origin::Agent, false).is_err());
    past_quiet(&mut h, &clock);
    h.get_by_role_and_label(Role::Button, "Start cutting")
        .click();
    h.run_plan();
    step_until(&mut h, "the agent's job runs", |_| {
        runner
            .get(id)
            .is_some_and(|j| matches!(j.state, JobState::Running { .. } | JobState::Done))
    });
    runner.stop(id);
}

#[test]
fn the_dialog_owns_the_keys() {
    let (_d, s, mut h) = waiting_check();
    let title = title_of(&h);
    let before = s.lock().unwrap().doc().document.objects.len();
    // Cmd+A and Delete do not reach the document behind the dialog.
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.run_plan();
    h.key_press(Key::Delete);
    h.run_plan();
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run_plan();
    assert_eq!(s.lock().unwrap().doc().document.objects.len(), before);
    assert!(flatcraft::ui::modal_open(app(&h)));
    h.get_by_label(&title);
    assert!(waiting(&s));
}

#[test]
fn escape_is_not_now() {
    let (_d, s, mut h) = waiting_check();
    let title = title_of(&h);
    // Escape is Not now: the job keeps waiting, it is never stopped.
    h.key_press(Key::Escape);
    h.run_plan();
    assert!(h.query_by_label(&title).is_none());
    assert!(waiting(&s));
    assert!(!flatcraft::ui::modal_open(app(&h)));
    let job = jobs(&s)[0].name.clone();
    let text = start_check::waits(&job, "Workbench test");
    assert!(app(&h).ui.toasts.iter().any(|t| t.text == text));
}

#[test]
fn enter_does_not_start_the_knife() {
    let (_d, s, mut h) = waiting_check();
    let title = title_of(&h);
    // Enter is Not now, like Escape: the safe answer.
    h.key_press(Key::Enter);
    h.run_plan();
    assert!(h.query_by_label(&title).is_none());
    assert!(waiting(&s));
    // Opened again: the start button never keeps the keyboard focus, so
    // neither Tab and Enter nor Tab and Space start the knife.
    h.get_by_role_and_label(Role::Button, start_check::OPEN_AGAIN)
        .click();
    h.run_plan();
    for key in [Key::Enter, Key::Space] {
        if h.query_by_label(&title).is_none() {
            h.get_by_role_and_label(Role::Button, start_check::OPEN_AGAIN)
                .click();
            h.run_plan();
        }
        h.get_by_label(&title);
        for _ in 0..6 {
            h.key_press(Key::Tab);
            h.run_plan();
            let start = h.get_by_role_and_label(Role::Button, "Start cutting");
            assert!(!start.accesskit_node().is_focused(), "{key:?}");
        }
        h.key_press(key);
        h.run_plan();
        assert!(waiting(&s), "{key:?}");
    }
    // Only a click starts it.
    if h.query_by_label(&title).is_none() {
        h.get_by_role_and_label(Role::Button, start_check::OPEN_AGAIN)
            .click();
        h.run_plan();
    }
    h.get_by_role_and_label(Role::Button, "Start cutting")
        .click();
    h.run_plan();
    step_until(&mut h, "the job left its check", |_| !waiting(&s));
    let runner = s.lock().unwrap().jobs.clone();
    for j in runner.jobs() {
        runner.stop(j.id);
    }
}

#[test]
fn a_check_that_opens_by_itself_ignores_a_click_in_the_first_moment() {
    let (_d, s, mut h, clock) = fresh_check();
    let title = title_of(&h);
    // No "Queued." for a job that goes straight to its check.
    assert!(
        !app(&h)
            .ui
            .toasts
            .iter()
            .any(|t| t.text == flatcraft::ui::QUEUED)
    );
    // A click and a key in the first moment: meant for something else.
    h.get_by_role_and_label(Role::Button, "Start cutting")
        .click();
    h.run_plan();
    h.key_press(Key::Escape);
    h.run_plan();
    h.get_by_label(&title);
    assert!(waiting(&s));
    // After the moment, the click counts.
    past_quiet(&mut h, &clock);
    h.get_by_role_and_label(Role::Button, start_check::NOT_NOW)
        .click();
    h.run_plan();
    assert!(h.query_by_label(&title).is_none());
    // Opened by the person's own click, it has no quiet moment.
    h.get_by_role_and_label(Role::Button, start_check::OPEN_AGAIN)
        .click();
    h.run_plan();
    h.get_by_role_and_label(Role::Button, "Start cutting")
        .click();
    h.run_plan();
    step_until(&mut h, "the job left its check", |_| !waiting(&s));
    let runner = s.lock().unwrap().jobs.clone();
    for j in runner.jobs() {
        runner.stop(j.id);
    }
}
