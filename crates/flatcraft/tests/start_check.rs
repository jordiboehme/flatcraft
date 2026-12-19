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
use flatcraft_engine::jobs::state::{
    Change, ChangeKind, Check, CheckReason, JobState, JobView, ToolLine,
};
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
    let (fresh, written) = Machines::update(&dir, &g.machines, |m| {
        id = Some(m.add(&info, info.id != "test-machine"))
    });
    written.unwrap();
    g.machines = fresh;
    drop(g);
    run(s, "job.set_plotter", json!({ "id": "test-machine" }));
    run(s, "job.set_material", json!({ "id": "cardstock-light" }));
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
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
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
        Some(c) => c.title(),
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
    let (_d, _s, h) = waiting_check();
    // A design without a file: the title names its tab.
    let title = "Start \"Untitled 1\" on Workbench test?";
    h.get_by_label(title);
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
    // The test machine says what it is, not the model it imitates.
    assert!(open.test_machine);
    beside(&h, "Machine", "Test machine, ready");
    beside(&h, "Mat", &open.mat);
    beside(&h, "Material", &open.material);
    // The values and where they come from.
    assert_eq!(
        open.values,
        format!(
            "{}: speed {}, force {}, 1 pass, blade 3 (suggestion)",
            open.material, open.speed, open.force
        )
    );
    beside(
        &h,
        "Material",
        &format!(
            "speed {}, force {}, 1 pass, blade 3 (suggestion)",
            open.speed, open.force
        ),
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
        blocked: None,
        untested: false,
        test_machine: true,
        send_only: false,
        step_index: 0,
        step_count: 1,
        step_name: "Cut".into(),
        mat: "Standard 12 x 12".into(),
        mat_stays_loaded: false,
        material: "Cardstock".into(),
        values: "Cardstock: speed 3, force 18, 1 pass, blade 3 (suggestion)".into(),
        source: flatcraft_materials::ValueSource::Suggestion,
        speed: 3,
        force: 18,
        passes: 1,
        tool,
        hand_actions: Vec::new(),
        machine_changes: Vec::new(),
        note: String::new(),
        hidden: false,
        info: Vec::new(),
        mirror: None,
    }
}

type DialogHarness = Harness<'static, (StartCheck, Vec<Answer>)>;

fn dialog(c: Check) -> DialogHarness {
    dialog_of(StartCheck::new(JobId(7), c, None))
}

fn dialog_of(check: StartCheck) -> DialogHarness {
    let mut h = Harness::builder()
        .with_size([900.0, 900.0])
        .with_context_setup(flatcraft::ui::fonts::install)
        .build_ui_state(
            |ui, st: &mut (StartCheck, Vec<Answer>)| {
                let t = Tokens::dark();
                if let Some(a) = start_check::show(ui.ctx(), &mut st.0, &t, Instant::now(), false) {
                    st.1.push(a);
                }
            },
            (check, Vec::new()),
        );
    h.run(); // run: the dialog alone, no workers to wait for
    h
}

/// The check before step 2 of 2, "Cut out", with the mat kept loaded.
fn next_step(tool: ToolLine) -> Check {
    let mut c = check(CheckReason::NextStep, tool);
    c.step_index = 1;
    c.step_count = 2;
    c.step_name = "Cut out".into();
    c.mat_stays_loaded = true;
    c
}

/// The colour the last frame painted the text `text` in.
fn text_colour(h: &DialogHarness, text: &str) -> Option<egui::Color32> {
    fn walk(shape: &egui::Shape, text: &str, out: &mut Option<egui::Color32>) {
        match shape {
            egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, text, out)),
            egui::Shape::Text(t) if t.galley.text() == text => {
                *out = t.galley.job.sections.first().map(|s| s.format.color);
            }
            _ => {}
        }
    }
    let mut out = None;
    // output: what the last frame painted is the state to read
    for c in &h.output().shapes {
        walk(&c.shape, text, &mut out);
    }
    out
}

#[test]
fn pause_card_says_the_cut_is_mirrored() {
    use flatcraft_core::document::Mirror;
    for (m, line) in [
        (Mirror::Layout, flatcraft_engine::mirror::LINE_LAYOUT),
        (Mirror::EachGroup, flatcraft_engine::mirror::LINE_EACH_GROUP),
    ] {
        let mut c = next_step(ToolLine::Blade { setting: None });
        c.mirror = Some(m);
        let h = dialog(c);
        assert!(
            h.query_by_label_contains(line).is_some(),
            "{line} on the material line"
        );
    }
    let h = dialog(next_step(ToolLine::Blade { setting: None }));
    assert!(h.query_by_label_contains("Cut mirrored").is_none());
}

#[test]
fn pause_card_shows_both_lists() {
    let mut c = next_step(ToolLine::Blade {
        setting: Some("3".into()),
    });
    c.hand_actions = vec![
        "Peel off the pen lines.".into(),
        "Take out the pen and put in the blade (set to 3).".into(),
    ];
    c.machine_changes = vec![
        Change {
            what: ChangeKind::Force,
            from: "10".into(),
            to: "22".into(),
        },
        Change {
            what: ChangeKind::Speed,
            from: "5".into(),
            to: "3".into(),
        },
    ];
    c.hidden = true;
    c.info = vec![flatcraft_engine::jobs::check::hidden_line("Cut out")];
    let h = dialog(c);
    let head = h.get_by_label("Step 2 of 2 - Cut out").rect();
    let todo = h.get_by_label(start_check::DO_THIS_NOW).rect();
    let first = h.get_by_label_contains("1. Peel off the pen lines.").rect();
    h.get_by_label_contains("2. Take out the pen and put in the blade (set to 3).");
    let changes_head = h.get_by_label(start_check::MACHINE_CHANGES_HEADING).rect();
    let changes = h.get_by_label("Force 10 -> 22 · Speed 5 -> 3").rect();
    let material = h.get_by_role_and_label(Role::CheckBox, "Material").rect();
    // Head, what to do, what FlatCraft changes, then material and tool.
    assert!(head.bottom() <= todo.top());
    assert!(todo.bottom() <= first.top());
    assert!(first.bottom() <= changes_head.top());
    assert!(changes_head.bottom() <= changes.top());
    assert!(changes.bottom() <= material.top());
    h.get_by_label("Cardstock");
    h.get_by_role_and_label(Role::CheckBox, "Blade");
    h.get_by_label("Cut out is hidden in the window, but it is still cut.");
    // The exact headings, with no colon and no em-dash.
    assert_eq!(start_check::DO_THIS_NOW, "Do this now");
    assert_eq!(
        start_check::MACHINE_CHANGES_HEADING,
        "FlatCraft changes on its own"
    );
    h.get_by_role_and_label(Role::Button, start_check::NOT_NOW);
    h.get_by_role_and_label(Role::Button, start_check::STOP_JOB);
    h.get_by_role_and_label(Role::Button, "Start step 2");
    // A step that asks nothing and changes nothing shows neither heading.
    let plain = dialog(next_step(ToolLine::Blade {
        setting: Some("3".into()),
    }));
    plain.get_by_label("Step 2 of 2 - Cut out");
    assert!(plain.query_by_label(start_check::DO_THIS_NOW).is_none());
    assert!(
        plain
            .query_by_label(start_check::MACHINE_CHANGES_HEADING)
            .is_none()
    );
}

/// True when the last frame painted a filled circle of `colour`.
fn has_dot(h: &DialogHarness, colour: egui::Color32) -> bool {
    fn walk(shape: &egui::Shape, colour: egui::Color32) -> bool {
        match shape {
            egui::Shape::Vec(v) => v.iter().any(|s| walk(s, colour)),
            egui::Shape::Circle(c) => c.fill == colour,
            _ => false,
        }
    }
    // output: every frame paints the dot again
    h.output().shapes.iter().any(|c| walk(&c.shape, colour))
}

/// The head of the card between steps carries the step colour as a dot
/// before the title; the title itself stays in the text colour, since the
/// step colours are made to read on the mat, not as text on the panel.
#[test]
fn pause_card_head_uses_the_step_colour() {
    let t = Tokens::dark();
    for colour in [0u8, 3, 8] {
        let h = dialog_of(
            StartCheck::new(JobId(7), next_step(ToolLine::Pen), None).with_colour(Some(colour)),
        );
        assert!(
            has_dot(&h, t.step_colours[usize::from(colour)]),
            "step colour {colour}"
        );
        assert_eq!(text_colour(&h, "Step 2 of 2 - Cut out"), Some(t.text));
    }
    // A check of a job without step colours has no dot.
    let h = dialog(check(CheckReason::Start, ToolLine::Pen));
    assert!(!t.step_colours.iter().any(|c| has_dot(&h, *c)));
}

#[test]
fn pen_step_button_says_start_drawing() {
    let h = dialog(next_step(ToolLine::Pen));
    h.get_by_role_and_label(Role::Button, "Start drawing");
    assert!(
        h.query_by_role_and_label(Role::Button, "Start step 2")
            .is_none()
    );
    // A blade step names the step.
    let h = dialog(next_step(ToolLine::Blade { setting: None }));
    h.get_by_role_and_label(Role::Button, "Start step 2");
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
fn between_steps_the_check_leads_with_the_hand_actions_and_the_machine_changes() {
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
    c.note = "Cut slowly round the fins.".into();
    c.hand_actions = vec![
        "Cut slowly round the fins.".into(),
        "Take out the pen and put in the blade (set to 3).".into(),
        "Leave the mat in the machine.".into(),
    ];
    c.machine_changes = vec![Change {
        what: ChangeKind::Force,
        from: "10".into(),
        to: "22".into(),
    }];
    let mut h = dialog(c);
    let title = h.get_by_label("Step 2 of 2 - Cut out").rect();
    let lead = h
        .get_by_label("Step 1 is done. Change these before the next step starts.")
        .rect();
    let hand = h
        .get_by_label_contains("Take out the pen and put in the blade (set to 3).")
        .rect();
    let head = h.get_by_label(start_check::MACHINE_CHANGES_HEADING).rect();
    let changes = h.get_by_label("Force 10 -> 22").rect();
    let machine = h.get_by_role_and_label(Role::CheckBox, "Machine").rect();
    // Title, lead, what to do by hand (the note first), what FlatCraft
    // changes, then the usual lines.
    assert!(title.top() < lead.top());
    assert!(lead.bottom() <= hand.top());
    assert!(hand.bottom() <= head.top());
    assert!(head.bottom() <= changes.top());
    assert!(changes.bottom() <= machine.top());
    h.get_by_label_contains("Cut slowly round the fins.");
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
    // The design has no file: the message names its tab.
    let job = "Untitled 1";
    let text = start_check::waits(job, "Workbench test");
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
    // The send gate reads the preference from the file.
    headless
        .lock()
        .unwrap()
        .update_prefs(|p| p.allow_agent_cuts = true)
        .unwrap();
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
    // The check closes once the runner takes the start, on its own thread.
    step_until(&mut h, "the check closes", |h| {
        h.query_by_label(&title).is_none()
    });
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
    // The design has no file: the message names its tab.
    let job = "Untitled 1";
    let text = start_check::waits(job, "Workbench test");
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

// ------------------------------------------------------- fix round 1

/// Puts `events` into the next frame together and runs that one frame.
fn one_frame(h: &mut AppHarness, keys: &[Key]) {
    for key in keys {
        for pressed in [true, false] {
            h.input_mut().events.push(egui::Event::Key {
                key: *key,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers: Modifiers::NONE,
            });
        }
    }
    h.step();
}

/// Opens the check again from its message when it is closed.
fn reopen(h: &mut AppHarness, title: &str) {
    if h.query_by_label(title).is_none() {
        h.get_by_role_and_label(Role::Button, start_check::OPEN_AGAIN)
            .click();
        h.run_plan();
    }
    h.get_by_label(title);
}

/// Tab and then `key` in one frame, after `before` Tabs on their own, for
/// every place the focus can be: the start button is never pressed.
fn tab_and(key: Key) {
    let (_d, s, mut h) = waiting_check();
    let title = title_of(&h);
    for before in 0..10 {
        reopen(&mut h, &title);
        for _ in 0..before {
            one_frame(&mut h, &[Key::Tab]);
        }
        one_frame(&mut h, &[Key::Tab, key]);
        h.run_plan();
        assert!(waiting(&s), "{key:?} after {before} tabs");
    }
}

#[test]
fn tab_and_enter_in_one_frame_do_not_start_the_knife() {
    tab_and(Key::Enter);
}

#[test]
fn tab_and_space_in_one_frame_do_not_start_the_knife() {
    tab_and(Key::Space);
}

#[test]
fn no_other_dialog_opens_over_a_start_check() {
    let (_d, s, mut h, clock) = fresh_check();
    past_quiet(&mut h, &clock);
    let title = title_of(&h);
    // Quit goes through the menu while a dialog is open; it asks about
    // the unsaved document.
    let ctx = h.ctx.clone();
    app_mut(&mut h).apply(&ctx, vec![flatcraft::ui::Action::Quit]);
    h.run_plan();
    assert!(app(&h).ui.unsaved.is_some());
    // The check stepped aside: one dialog at a time, the job still waits.
    assert!(app(&h).ui.start_check.open.is_none());
    assert!(h.query_by_label(&title).is_none());
    assert!(waiting(&s));
    h.get_by_role_and_label(Role::Button, "Cancel").click();
    h.run_plan();
    assert!(app(&h).ui.unsaved.is_none());
    // Back after it, with its quiet moment.
    h.get_by_label(&title);
    let back = app(&h).ui.start_check.open.as_ref().unwrap();
    assert!(back.opened_by_itself.is_some());
    // While the check is open, the outcome question waits too.
    app_mut(&mut h).ui.outcome = Some(flatcraft::ui::outcome::RatingDialog {
        entry: "x".into(),
        about: "A cut".into(),
        ..Default::default()
    });
    h.run_plan();
    assert!(app(&h).ui.start_check.open.is_none());
    assert!(h.query_by_label(&title).is_none());
    assert!(waiting(&s));
}

#[test]
fn a_click_on_a_stale_check_does_not_start_the_next_step() {
    let (_d, s, mut h, clock) = fresh_check();
    past_quiet(&mut h, &clock);
    // The check shown is out of date: it says step 2, the job waits at
    // its first start.
    {
        let open = app_mut(&mut h).ui.start_check.open.as_mut().unwrap();
        open.check.reason = CheckReason::NextStep;
        open.check.step_index = 1;
        open.check.step_count = 2;
    }
    h.run_plan();
    h.get_by_role_and_label(Role::Button, "Start step 2")
        .click();
    h.run_plan();
    assert!(waiting(&s));
    // The check the job waits at is shown again, quietly.
    let open = app(&h).ui.start_check.open.as_ref().unwrap();
    assert_eq!(open.check.reason, CheckReason::Start);
    assert_eq!(open.check.step_index, 0);
    assert!(open.opened_by_itself.is_some());
    h.get_by_role_and_label(Role::Button, "Start cutting")
        .click();
    h.run_plan();
    assert!(waiting(&s), "the quiet moment of the rebuilt check");
}

#[test]
fn an_open_check_closes_when_its_job_is_cancelled() {
    let (_d, s, mut h) = waiting_check();
    let title = title_of(&h);
    let id = app(&h).ui.start_check.open.as_ref().unwrap().job;
    let runner = s.lock().unwrap().jobs.clone();
    runner.cancel(id);
    step_until(&mut h, "the check closes", |h| {
        app(h).ui.start_check.open.is_none()
    });
    assert!(h.query_by_label(&title).is_none());
    assert_eq!(runner.get(id).unwrap().state, JobState::Cancelled);
    // No message offers it again.
    assert!(
        h.query_by_role_and_label(Role::Button, start_check::OPEN_AGAIN)
            .is_none()
    );
}

/// A transport that finishes every step at once.
struct Instantly;

struct InstantTransport;

impl flatcraft_device::Transport for InstantTransport {
    fn send_job(
        &mut self,
        job: &flatcraft_device::gpgl::CheckedJob,
        _name: &str,
        _log: &mut flatcraft_device::bytelog::ByteLog,
        ctl: &mut dyn flatcraft_device::RunControl,
    ) -> Result<flatcraft_device::SendReport, flatcraft_device::TransportError> {
        ctl.progress(1.0);
        Ok(flatcraft_device::SendReport {
            files: Vec::new(),
            bytes_sent: job.bytes.len(),
            end_confirmed: true,
        })
    }
}

impl flatcraft_engine::jobs::TransportFactory for Instantly {
    fn open(
        &self,
        _machine: &flatcraft_engine::machines::Machine,
        _profile: &flatcraft_device::PlotterProfile,
        _folder: Option<flatcraft_engine::jobs::runner::OutputFolder>,
        _estimate_s: f64,
    ) -> Result<Box<dyn flatcraft_device::Transport + Send>, flatcraft_device::TransportError> {
        Ok(Box::new(InstantTransport))
    }
}

#[test]
fn a_check_is_rebuilt_quietly_for_the_next_step() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    test_machine(&s);
    {
        let mut g = s.lock().unwrap();
        g.use_transports(Box::new(Instantly));
        let job = &mut g.doc_mut().document.job;
        let material = job.primary().material_id.clone();
        let mut step = flatcraft_core::document::Step::new(
            flatcraft_core::document::StepId(2),
            "Draw",
            material,
        );
        step.note = "Leave the mat in.".into();
        step.colour = flatcraft_core::document::StepColour(4);
        job.steps.push(step);
        common::square_in_step(&mut g, 2);
    }
    let clock: Clock = Arc::new(Mutex::new(Instant::now()));
    let c = clock.clone();
    let mut h = harness_with(&dir, s.clone(), move |a| {
        a.with_clock(move || *c.lock().unwrap())
    });
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    h.run_plan();
    h.get_by_role_and_label(Role::Button, "Send to Workbench test")
        .click();
    h.run_plan();
    step_until(&mut h, "the first check", |h| {
        app(h).ui.start_check.open.is_some()
    });
    past_quiet(&mut h, &clock);
    h.get_by_role_and_label(Role::Button, "Start cutting")
        .click();
    // The first step runs at once; the check of the second opens by
    // itself.
    let next = "Step 2 of 2 - Draw";
    step_until(&mut h, "the next step's check", |h| {
        h.query_by_label(next).is_some()
    });
    let open = app(&h).ui.start_check.open.as_ref().unwrap();
    assert_eq!(open.check.reason, CheckReason::NextStep);
    assert!(open.opened_by_itself.is_some());
    // The head takes the colour of the step it is about.
    assert_eq!(open.colour, Some(4));
    h.get_by_label_contains("Leave the mat in.");
    // A click in its first moment does not start step 2.
    h.get_by_role_and_label(Role::Button, "Start step 2")
        .click();
    h.run_plan();
    let at_step_2 = |s: &SharedSession| {
        jobs(s)
            .iter()
            .any(|j| matches!(&j.state, JobState::Waiting(c) if c.reason == CheckReason::NextStep))
    };
    assert!(at_step_2(&s));
    past_quiet(&mut h, &clock);
    h.get_by_role_and_label(Role::Button, "Start step 2")
        .click();
    h.run_plan();
    step_until(&mut h, "the job is done", |_| {
        jobs(&s).iter().all(|j| j.state == JobState::Done)
    });
}

#[test]
fn no_check_opens_for_a_folder_wait() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let machine = {
        let mut g = s.lock().unwrap();
        let info = PresetInfo {
            id: "file-output-gpgl-cameo2".into(),
            name: "Spare".into(),
            system: true,
            inherits: None,
            simulator: false,
            developer: false,
            import_hint: None,
        };
        let dir = g.config_dir.clone();
        let mut id = None;
        let (fresh, written) = Machines::update(&dir, &g.machines, |m| {
            id = Some(m.add(&info, info.id != "test-machine"))
        });
        written.unwrap();
        g.machines = fresh;
        id.unwrap()
    };
    let mut h = harness(&dir, s.clone(), false);
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    h.run_plan();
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
    assert_eq!(r["state"], json!("waiting"), "{r}");
    step_until(&mut h, "the folder message", |h| {
        h.query_by_role_and_label(Role::Button, flatcraft::ui::toasts::PICK_FOLDER)
            .is_some()
    });
    for _ in 0..5 {
        h.step();
    }
    assert!(app(&h).ui.start_check.open.is_none());
    assert!(!flatcraft::ui::modal_open(app(&h)));
}

// ------------------------------------- the keyboard start preference

/// Turns "Reach the start button with the keyboard" on in the session.
fn keyboard_start(s: &SharedSession) {
    s.lock().unwrap().prefs.keyboard_start = true;
}

fn start_focused(h: &AppHarness) -> bool {
    h.get_by_role_and_label(Role::Button, "Start cutting")
        .accesskit_node()
        .is_focused()
}

#[test]
fn with_the_preference_tab_then_enter_starts() {
    let (_d, s, mut h) = waiting_check();
    keyboard_start(&s);
    h.run_plan();
    // Tab, one frame at a time, reaches the start button.
    let mut tabs = 0;
    while !start_focused(&h) {
        assert!(tabs < 10, "Tab never reaches the start button");
        one_frame(&mut h, &[Key::Tab]);
        h.run_plan();
        tabs += 1;
    }
    assert!(waiting(&s));
    // Enter in a frame of its own presses it.
    one_frame(&mut h, &[Key::Enter]);
    h.run_plan();
    step_until(&mut h, "the job left its check", |_| !waiting(&s));
    let runner = s.lock().unwrap().jobs.clone();
    for j in runner.jobs() {
        runner.stop(j.id);
    }
}

#[test]
fn with_the_preference_space_on_the_start_button_starts() {
    let (_d, s, mut h) = waiting_check();
    keyboard_start(&s);
    h.run_plan();
    let mut tabs = 0;
    while !start_focused(&h) {
        assert!(tabs < 10, "Tab never reaches the start button");
        one_frame(&mut h, &[Key::Tab]);
        h.run_plan();
        tabs += 1;
    }
    one_frame(&mut h, &[Key::Space]);
    h.run_plan();
    step_until(&mut h, "the job left its check", |_| !waiting(&s));
    let runner = s.lock().unwrap().jobs.clone();
    for j in runner.jobs() {
        runner.stop(j.id);
    }
}

/// Like [`tab_and`], with the preference on: Tab and `key` in one frame
/// never press the start button, wherever the focus was.
fn tab_and_with_the_preference(key: Key) {
    let (_d, s, mut h) = waiting_check();
    keyboard_start(&s);
    let title = title_of(&h);
    for before in 0..10 {
        reopen(&mut h, &title);
        for _ in 0..before {
            one_frame(&mut h, &[Key::Tab]);
        }
        one_frame(&mut h, &[Key::Tab, key]);
        h.run_plan();
        assert!(waiting(&s), "{key:?} after {before} tabs");
    }
}

#[test]
fn with_the_preference_tab_and_enter_in_one_frame_do_not_start() {
    tab_and_with_the_preference(Key::Enter);
}

#[test]
fn with_the_preference_tab_and_space_in_one_frame_do_not_start() {
    tab_and_with_the_preference(Key::Space);
}

#[test]
fn with_the_preference_enter_alone_is_still_not_now() {
    let (_d, s, mut h) = waiting_check();
    keyboard_start(&s);
    h.run_plan();
    let title = title_of(&h);
    h.key_press(Key::Enter);
    h.run_plan();
    assert!(h.query_by_label(&title).is_none());
    assert!(waiting(&s));
    // The design has no file: the message names its tab.
    let job = "Untitled 1";
    let text = start_check::waits(job, "Workbench test");
    assert!(app(&h).ui.toasts.iter().any(|t| t.text == text));
    // Escape alone too.
    reopen(&mut h, &title);
    h.key_press(Key::Escape);
    h.run_plan();
    assert!(h.query_by_label(&title).is_none());
    assert!(waiting(&s));
}

#[test]
fn with_the_preference_tabs_in_the_quiet_moment_do_not_reach_the_start_button() {
    let (_d, s, mut h, clock) = fresh_check();
    keyboard_start(&s);
    // Tabs while the check that opened by itself is still quiet.
    for _ in 0..6 {
        one_frame(&mut h, &[Key::Tab]);
        assert!(!start_focused(&h));
    }
    past_quiet(&mut h, &clock);
    assert!(!start_focused(&h));
    one_frame(&mut h, &[Key::Enter]);
    h.run_plan();
    assert!(waiting(&s));
}

// ------------------------------------------------------- fix round 1 (T12)

fn key_event(key: Key, pressed: bool, repeat: bool, modifiers: Modifiers) -> egui::Event {
    egui::Event::Key {
        key,
        physical_key: None,
        pressed,
        repeat,
        modifiers,
    }
}

/// Tabs, one frame each, until the start button has the focus. Returns
/// how many it took.
fn tab_to_start(h: &mut AppHarness) -> usize {
    let mut tabs = 0;
    while !start_focused(h) {
        assert!(tabs < 10, "Tab never reaches the start button");
        one_frame(h, &[Key::Tab]);
        h.run_plan();
        tabs += 1;
    }
    tabs
}

#[test]
fn with_the_preference_a_held_enter_after_tab_does_not_start() {
    let (_d, s, mut h) = waiting_check();
    keyboard_start(&s);
    let title = title_of(&h);
    h.run_plan();
    let tabs = tab_to_start(&mut h);
    // The check opens again while a key is still held, so Enter does not
    // answer it with Not now yet (it is not armed).
    h.key_press(Key::Escape);
    h.run_plan();
    h.input_mut()
        .events
        .push(key_event(Key::A, true, false, Modifiers::NONE));
    h.step();
    h.get_by_role_and_label(Role::Button, start_check::OPEN_AGAIN)
        .click();
    h.run_plan();
    h.get_by_label(&title);
    for _ in 1..tabs {
        one_frame(&mut h, &[Key::Tab]);
    }
    // Tab and Enter in one frame, Enter held: its auto-repeats follow
    // while the start button has the focus.
    for e in [
        key_event(Key::Tab, true, false, Modifiers::NONE),
        key_event(Key::Tab, false, false, Modifiers::NONE),
        key_event(Key::Enter, true, false, Modifiers::NONE),
    ] {
        h.input_mut().events.push(e);
    }
    h.step();
    assert!(start_focused(&h), "Tab reached the start button");
    for _ in 0..3 {
        h.input_mut()
            .events
            .push(key_event(Key::Enter, true, true, Modifiers::NONE));
        h.step();
        assert!(waiting(&s));
    }
    for key in [Key::Enter, Key::A] {
        h.input_mut()
            .events
            .push(key_event(key, false, false, Modifiers::NONE));
    }
    h.step();
    h.run_plan();
    assert!(waiting(&s));
}

#[test]
fn with_the_preference_arrow_and_enter_in_one_frame_do_not_start() {
    let (_d, s, mut h) = waiting_check();
    keyboard_start(&s);
    let title = title_of(&h);
    h.run_plan();
    for arrow in [
        Key::ArrowLeft,
        Key::ArrowRight,
        Key::ArrowUp,
        Key::ArrowDown,
    ] {
        reopen(&mut h, &title);
        let _ = tab_to_start(&mut h);
        // egui moves the focus with the arrows at the end of the frame:
        // the start button still has it while Enter comes in.
        one_frame(&mut h, &[arrow, Key::Enter]);
        h.run_plan();
        assert!(waiting(&s), "{arrow:?}");
    }
}

#[test]
fn with_the_preference_shift_tab_and_enter_in_one_frame_do_not_start() {
    let (_d, s, mut h) = waiting_check();
    keyboard_start(&s);
    h.run_plan();
    let _ = tab_to_start(&mut h);
    for (key, pressed) in [(Key::Tab, true), (Key::Tab, false)] {
        h.input_mut()
            .events
            .push(key_event(key, pressed, false, Modifiers::SHIFT));
    }
    for pressed in [true, false] {
        h.input_mut()
            .events
            .push(key_event(Key::Enter, pressed, false, Modifiers::NONE));
    }
    h.step();
    h.run_plan();
    assert!(waiting(&s));
}

#[test]
fn with_the_preference_focus_from_assistive_tech_and_enter_in_one_frame_do_not_start() {
    let (_d, s, mut h) = waiting_check();
    keyboard_start(&s);
    h.run_plan();
    assert!(!start_focused(&h));
    // A screen reader moves the focus there, and Enter comes in the same
    // frame: no Tab, no arrow, but the button did not have the focus.
    h.get_by_role_and_label(Role::Button, "Start cutting")
        .focus();
    for pressed in [true, false] {
        h.input_mut()
            .events
            .push(key_event(Key::Enter, pressed, false, Modifiers::NONE));
    }
    h.step();
    h.run_plan();
    assert!(waiting(&s));
}

#[test]
fn a_rebuilt_check_drops_the_start_buttons_focus() {
    let mut h = Harness::builder()
        .with_size([900.0, 900.0])
        .with_context_setup(flatcraft::ui::fonts::install)
        .build_ui_state(
            |ui, st: &mut (StartCheck, Vec<Answer>)| {
                let t = Tokens::dark();
                if let Some(a) = start_check::show(ui.ctx(), &mut st.0, &t, Instant::now(), true) {
                    st.1.push(a);
                }
            },
            (
                StartCheck::new(
                    JobId(7),
                    check(
                        CheckReason::Start,
                        ToolLine::Blade {
                            setting: Some("3".into()),
                        },
                    ),
                    None,
                ),
                Vec::new(),
            ),
        );
    h.run(); // run: the dialog alone, no workers to wait for
    let mut tabs = 0;
    while !h
        .get_by_role_and_label(Role::Button, "Start cutting")
        .accesskit_node()
        .is_focused()
    {
        assert!(tabs < 10);
        h.key_press(Key::Tab);
        h.run(); // run: the dialog alone, no workers to wait for
        tabs += 1;
    }
    // The check is rebuilt for the next step, and Enter comes in the same
    // frame: the focus belonged to the old question.
    let mut next = check(
        CheckReason::NextStep,
        ToolLine::Blade {
            setting: Some("3".into()),
        },
    );
    next.step_index = 1;
    next.step_count = 2;
    h.state_mut().0 = StartCheck::new(JobId(7), next, None);
    for pressed in [true, false] {
        h.input_mut()
            .events
            .push(key_event(Key::Enter, pressed, false, Modifiers::NONE));
    }
    h.step();
    assert!(!h.state().1.contains(&Answer::Primary), "{:?}", h.state().1);
    // And it does not keep it for a later Enter.
    h.state_mut().1.clear();
    h.run(); // run: the dialog alone, no workers to wait for
    h.key_press(Key::Space);
    h.run(); // run: the dialog alone, no workers to wait for
    assert!(!h.state().1.contains(&Answer::Primary), "{:?}", h.state().1);
}

/// Plan-1 carry: the start check compares values the way the Job card
/// does, so a step's own passes are "set by hand" there too.
#[test]
fn a_step_with_its_own_passes_is_set_by_hand_in_the_check() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    test_machine(&s);
    let id = {
        let g = s.lock().unwrap();
        let doc = &g.doc().document;
        doc.active_step().0
    };
    run(&s, "steps.set", json!({ "id": id, "passes": 2 }));
    let mut h = harness_with(&dir, s.clone(), |a| a);
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    h.run_plan();
    h.get_by_role_and_label(Role::Button, "Send to Workbench test")
        .click();
    h.run_plan();
    step_until(&mut h, "the start check", |h| {
        h.query_by_label(&title_of(h)).is_some()
    });
    let open = app(&h).ui.start_check.open.as_ref().unwrap().check.clone();
    assert_eq!(open.passes, 2);
    assert!(
        open.values.ends_with("2 passes, blade 3 (set by hand)"),
        "{}",
        open.values
    );
}

/// Plan-1 carry: a run of a force ladder sets its square's force, so its
/// values read "(force ladder)" in the check, never "(set by hand)".
#[test]
fn a_ladder_run_reads_force_ladder_not_set_by_hand() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    test_machine(&s);
    run(&s, "job.set_material", json!({ "id": "copy-paper" }));
    run(&s, "materials.force_ladder", json!({ "id": "copy-paper" }));
    let mut h = harness_with(&dir, s.clone(), |a| a);
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    h.run_plan();
    h.get_by_role_and_label(Role::Button, "Send to Workbench test")
        .click();
    h.run_plan();
    step_until(&mut h, "the start check", |h| {
        h.query_by_label(&title_of(h)).is_some()
    });
    let open = app(&h).ui.start_check.open.as_ref().unwrap().check.clone();
    assert!(open.values.ends_with(" (force ladder)"), "{}", open.values);
    assert!(!open.values.contains("set by hand"), "{}", open.values);
    let shown = open.values.split_once(": ").unwrap().1.to_string();
    h.get_by_label(&shown);
}

/// A start check that opens over the Journal stands above the notices: a
/// notice that stays (an Undo of a Remove, an error here) must not cover
/// the safety dialog or take its clicks.
#[test]
fn a_start_check_over_the_journal_stays_above_the_notices() {
    let (_d, s, mut h) = waiting_check();
    h.get_by_role_and_label(Role::Button, start_check::NOT_NOW)
        .click();
    h.run_plan();
    assert!(app(&h).ui.start_check.open.is_none());
    let job = jobs(&s)[0].clone();
    // A notice that stays until closed.
    const NOTICE: &str = "Something else went wrong.";
    app_mut(&mut h).toast(flatcraft::ui::toasts::Toast::error(NOTICE));
    app_mut(&mut h).ui.journal.show();
    h.run_plan();
    assert!(app(&h).ui.journal.open);
    app_mut(&mut h).ui.start_check.ask(job.id);
    step_until(&mut h, "the check opens over the journal", |h| {
        app(h).ui.start_check.open.is_some()
    });
    for _ in 0..4 {
        h.step();
    }
    h.run_plan();
    // The notice lies under the check's backdrop: the topmost layer at its
    // place is not the notice stack.
    let at = h.get_by_label(NOTICE).rect().center();
    let top = h.ctx.layer_id_at(at).expect("a layer there");
    assert_ne!(
        top.id,
        egui::Id::unique("flatcraft-toasts"),
        "the notices cover the start check"
    );
    // Not now reaches the check.
    let not_now = h
        .get_by_role_and_label(Role::Button, start_check::NOT_NOW)
        .rect()
        .center();
    common::click_at(&mut h, not_now);
    h.run_plan();
    assert!(app(&h).ui.start_check.open.is_none(), "Not now closed it");
    assert!(app(&h).ui.journal.open, "the journal stays");
}

// ------------------------------------------------- the last good cut

use flatcraft::ui::recall;

// The material of `test_machine` is `CARD`.
use common::last_good::{CARD, card_says, good_cut};

/// Sets values of the one step of the active document.
fn set_step(s: &SharedSession, values: Value) {
    let mut item = json!({ "id": 1 });
    for (k, v) in values.as_object().into_iter().flatten() {
        item[k] = v.clone();
    }
    run(s, "steps.apply", json!({ "steps": [item] }));
}

/// The step's force in the document now.
fn step_force(s: &SharedSession) -> u8 {
    s.lock().unwrap().doc().document.job.steps[0]
        .force
        .expect("a force on the step")
}

/// A square on the test machine at speed 3, force 18, one pass, after a
/// good cut at force 14; the person's Send queued it and its check is
/// open, past its quiet moment.
fn recall_check() -> (tempfile::TempDir, SharedSession, AppHarness, Clock) {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    test_machine(&s);
    set_step(&s, json!({ "speed": 3, "force": 18, "passes": 1 }));
    good_cut(dir.path(), "good", "test-machine", 14, 1, json!({}));
    let (h, clock) = sent(&dir, &s, "Send to Workbench test");
    (dir, s, h, clock)
}

/// A window on Cut; the Send button `send` clicked, the check open and
/// past its quiet moment.
fn sent(dir: &tempfile::TempDir, s: &SharedSession, send: &str) -> (AppHarness, Clock) {
    let clock: Clock = Arc::new(Mutex::new(Instant::now()));
    let c = clock.clone();
    let mut h = harness_with(dir, s.clone(), move |a| {
        a.with_clock(move || *c.lock().unwrap())
    });
    h.ctx
        .global_style_mut(|st| st.interaction.tooltip_delay = 0.0);
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    h.run_plan();
    h.get_by_role_and_label(Role::Button, send).click();
    h.run_plan();
    step_until(&mut h, "the start check", |h| {
        app(h).ui.start_check.open.is_some()
    });
    off_cut(&mut h);
    past_quiet(&mut h, &clock);
    (h, clock)
}

/// Back to Prepare with the check open: the Cut panel names the same
/// difference behind the check, and the tests read the check's.
fn off_cut(h: &mut AppHarness) {
    app_mut(h).ui.workspace = Workspace::Layout;
    h.run_plan();
}

fn open_job(h: &AppHarness) -> JobId {
    app(h).ui.start_check.open.as_ref().expect("a check").job
}

fn use_disabled(h: &AppHarness) -> bool {
    h.get_by_role_and_label(Role::Button, recall::USE)
        .accesskit_node()
        .is_disabled()
}

fn error_toasts(h: &AppHarness) -> Vec<String> {
    app(h)
        .ui
        .toasts
        .iter()
        .filter(|t| t.kind == flatcraft::ui::toasts::ToastKind::Error)
        .map(|t| t.text.clone())
        .collect()
}

#[test]
fn the_recall_texts_are_plain() {
    assert_eq!(recall::HEADING, "Different from your last good cut");
    assert_eq!(
        recall::HEADING_CARD,
        "FlatCraft compares these values with your newest cut of this material on this plotter that you rated Worked, a kiss cut with a kiss cut and a through cut with a through cut. It is only a hint: what you set now is what gets cut."
    );
    assert_eq!(recall::USE, "Use those");
    assert_eq!(
        recall::USE_CARD,
        "Puts the force, speed, passes and blade depth of your last good cut back on this step, as one change you can undo. Handy when something changed by accident, or when you want what worked last time."
    );
    assert_eq!(
        recall::USE_CHECK_CARD,
        "Puts the force, speed, passes and blade depth of your last good cut back on the design, as one change you can undo, and sends it again. This check closes and a new one opens with those values; the new job goes to the end of this machine's line. Nothing is cut until you start it."
    );
    assert_eq!(
        recall::USE_CHECK_CARD_HPGL,
        "Puts the passes and the blade depth of the last good cut back on the design and sends it again, as one step you can undo. Force and speed stay with the cutter."
    );
    assert_eq!(
        recall::ONE_OFF_WHY,
        "This job cuts only part of the design. Change the values in the Cut panel, then send that part again."
    );
    assert_eq!(
        recall::RUNNING_WHY,
        "A job of this document is running. Change the values once it is done."
    );
    assert_eq!(
        recall::AGENT_JOB_WHY,
        "An agent sent this job. Change the values in the Cut panel and send again, or ask the agent to."
    );
    assert_eq!(recall::SAVING_WHY, "Wait until the design is saved.");
    assert_eq!(
        recall::BLADE_DIFFERS_WHY,
        "The blade differs from your last good cut, and the blade sits in your machine. Its force and depth only fit that blade: put in the one named here, or change the values by hand."
    );
    assert_eq!(
        recall::DOC_CLOSED_WHY,
        "The document of this job is closed. Open it to change its values."
    );
    assert_eq!(
        recall::CHANGED_WHY,
        "The design changed after Send, so this job no longer matches it. Change the values in the Cut panel and send again."
    );
    for text in [
        recall::HEADING,
        recall::HEADING_CARD,
        recall::USE,
        recall::USE_CARD,
        recall::USE_CHECK_CARD,
        recall::USE_CHECK_CARD_HPGL,
        recall::ONE_OFF_WHY,
        recall::RUNNING_WHY,
        recall::AGENT_JOB_WHY,
        recall::SAVING_WHY,
        recall::BLADE_DIFFERS_WHY,
        recall::DOC_CLOSED_WHY,
        recall::CHANGED_WHY,
    ] {
        assert!(!text.contains('\u{2014}'), "{text}");
    }
}

#[test]
fn the_check_names_what_differs_from_the_last_good_cut() {
    let (_dir, _s, mut h, _clock) = recall_check();
    h.get_by_label(recall::HEADING);
    h.get_by_label("Force 18 (last good: 14)");
    assert!(card_says(&mut h, recall::HEADING, recall::HEADING_CARD));
    assert!(!use_disabled(&h), "Use those works");
    assert!(card_says(&mut h, recall::USE, recall::USE_CHECK_CARD));
    // Under the lead ("Do this now" has nothing here), above the lines
    // of the machine and the footer.
    let heading = h.get_by_label(recall::HEADING).rect();
    let lead = h.get_by_label(start_check::LEAD).rect();
    let footer = h.get_by_label(start_check::FOOTER).rect();
    assert!(lead.bottom() <= heading.top());
    assert!(heading.bottom() <= footer.top());
}

#[test]
fn tab_reaches_use_those() {
    let (_dir, _s, mut h, _clock) = recall_check();
    let mut reached = false;
    for _ in 0..40 {
        h.key_press(Key::Tab);
        h.run_plan();
        if h.get_by_role_and_label(Role::Button, recall::USE)
            .accesskit_node()
            .is_focused()
        {
            reached = true;
            break;
        }
    }
    assert!(reached, "Tab never reaches Use those");
}

#[test]
fn no_line_when_nothing_differs() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    test_machine(&s);
    set_step(&s, json!({ "speed": 3, "force": 14, "passes": 1 }));
    good_cut(dir.path(), "good", "test-machine", 14, 1, json!({}));
    let (h, _clock) = sent(&dir, &s, "Send to Workbench test");
    assert!(h.query_by_label(recall::HEADING).is_none());
    assert!(h.query_by_label(recall::USE).is_none());
    assert!(
        app(&h)
            .ui
            .start_check
            .open
            .as_ref()
            .unwrap()
            .recall
            .is_empty()
    );
}

#[test]
fn the_line_card_names_the_job_and_day() {
    let (_dir, _s, mut h, _clock) = recall_check();
    let r = app(&h).ui.start_check.open.as_ref().unwrap().recall[0].clone();
    let card = recall::card(&r);
    assert!(card.starts_with("Last good cut: \"Fox\" on "), "{card}");
    assert!(card.ends_with(", rated Worked."), "{card}");
    assert!(card.contains(" Dec 2026"), "{card}");
    assert!(!card.contains("blade sits"), "{card}");
    assert!(card_says(&mut h, "Force 18 (last good: 14)", &card));
}

#[test]
fn use_those_sends_again_with_the_last_good_values() {
    let (_dir, s, mut h, _clock) = recall_check();
    let old = open_job(&h);
    h.get_by_role_and_label(Role::Button, recall::USE).click();
    h.run_plan();
    step_until(&mut h, "the new check", |h| {
        app(h)
            .ui
            .start_check
            .open
            .as_ref()
            .is_some_and(|o| o.job != old)
    });
    let runner = s.lock().unwrap().jobs.clone();
    assert_eq!(runner.get(old).unwrap().state, JobState::Cancelled);
    let new = open_job(&h);
    let frozen = runner.frozen(new).unwrap();
    assert_eq!(frozen.steps[0].force, 14);
    assert_eq!(frozen.machine, runner.frozen(old).unwrap().machine);
    assert!(matches!(
        runner.get(new).unwrap().state,
        JobState::Waiting(c) if c.reason == CheckReason::Start
    ));
    assert_eq!(step_force(&s), 14);
    // The new check names nothing: the values are the good ones.
    h.run_plan();
    assert!(h.query_by_label(recall::HEADING).is_none());
    assert!(error_toasts(&h).is_empty(), "{:?}", error_toasts(&h));
    // One step back gives 18 again.
    run(&s, "edit.undo", json!({}));
    assert_eq!(step_force(&s), 18);
}

#[test]
fn a_failed_apply_keeps_the_waiting_job() {
    let (_dir, s, mut h, _clock) = recall_check();
    let old = open_job(&h);
    let doc_id = s.lock().unwrap().doc().id();
    let count = jobs(&s).len();
    let ctx = h.ctx.clone();
    app_mut(&mut h).apply(
        &ctx,
        vec![flatcraft::ui::Action::UseLastGood {
            job: Some(old),
            doc_id,
            params: json!({ "steps": [{ "id": 99, "force": 14 }] }),
        }],
    );
    h.run_plan();
    let errors = error_toasts(&h);
    assert_eq!(errors.len(), 1, "{:?}", app(&h).ui.toasts);
    // The refusal of steps.apply, not the guard of a stale click.
    assert_ne!(errors[0], recall::CHANGED_WHY);
    assert!(errors[0].contains("99"), "{errors:?}");
    assert!(waiting(&s), "the old job still waits");
    assert_eq!(open_job(&h), old, "its check stays open");
    assert_eq!(jobs(&s).len(), count, "no new job");
    assert_eq!(step_force(&s), 18, "the document as it was");
}

#[test]
fn use_those_is_dimmed_after_an_edit() {
    let (_dir, s, mut h, _clock) = recall_check();
    h.key_press(Key::Escape);
    h.run_plan();
    assert!(app(&h).ui.start_check.open.is_none());
    import_square(&s);
    h.get_by_role_and_label(Role::Button, start_check::OPEN_AGAIN)
        .click();
    h.run_plan();
    assert!(use_disabled(&h));
    assert!(card_says(&mut h, recall::USE, recall::CHANGED_WHY));
}

#[test]
fn use_those_is_dimmed_for_an_agents_job() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    test_machine(&s);
    set_step(&s, json!({ "speed": 3, "force": 18, "passes": 1 }));
    good_cut(dir.path(), "good", "test-machine", 14, 1, json!({}));
    let s2 = s.clone();
    let r = std::thread::spawn(move || {
        flatcraft_engine::unlocked::execute(&s2, "job.send", json!({}), Origin::Agent)
    })
    .join()
    .unwrap()
    .unwrap();
    let id = JobId(r["job_id"].as_u64().unwrap());
    s.lock().unwrap().jobs.clone().wait_settled(id);
    let clock: Clock = Arc::new(Mutex::new(Instant::now()));
    let c = clock.clone();
    let mut h = harness_with(&dir, s.clone(), move |a| {
        a.with_clock(move || *c.lock().unwrap())
    });
    h.ctx
        .global_style_mut(|st| st.interaction.tooltip_delay = 0.0);
    step_until(&mut h, "the start check", |h| {
        app(h).ui.start_check.open.is_some()
    });
    past_quiet(&mut h, &clock);
    h.get_by_label("Force 18 (last good: 14)");
    assert!(use_disabled(&h));
    assert!(card_says(&mut h, recall::USE, recall::AGENT_JOB_WHY));
}

#[test]
fn use_those_is_dimmed_between_steps() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    test_machine(&s);
    {
        let mut g = s.lock().unwrap();
        g.use_transports(Box::new(Instantly));
        let job = &mut g.doc_mut().document.job;
        let material = job.primary().material_id.clone();
        job.steps.push(flatcraft_core::document::Step::new(
            flatcraft_core::document::StepId(2),
            "Second",
            material,
        ));
        common::square_in_step(&mut g, 2);
    }
    set_step(&s, json!({ "speed": 3, "passes": 1 }));
    // Step 2 cuts at the material's force: not the good cut's.
    good_cut(dir.path(), "good", "test-machine", 14, 1, json!({}));
    let (mut h, clock) = sent(&dir, &s, "Send to Workbench test");
    h.get_by_role_and_label(Role::Button, "Start cutting")
        .click();
    step_until(&mut h, "the next step's check", |h| {
        h.query_by_label("Step 2 of 2 - Second").is_some()
    });
    past_quiet(&mut h, &clock);
    h.get_by_label(recall::HEADING);
    assert!(use_disabled(&h));
    assert!(card_says(&mut h, recall::USE, recall::RUNNING_WHY));
}

#[test]
fn use_those_is_dimmed_whenever_the_blade_differs() {
    for force in [10, 18] {
        let dir = tempfile::tempdir().unwrap();
        let s = session(&dir);
        import_square(&s);
        test_machine(&s);
        set_step(&s, json!({ "speed": 3, "force": force, "passes": 1 }));
        good_cut(
            dir.path(),
            "good",
            "test-machine",
            10,
            1,
            json!({ "blade": "another-blade" }),
        );
        let (mut h, _clock) = sent(&dir, &s, "Send to Workbench test");
        h.get_by_label(recall::HEADING);
        let r = app(&h).ui.start_check.open.as_ref().unwrap().recall[0].clone();
        assert!(
            recall::card(&r).ends_with(
                " FlatCraft cannot swap the blade for you: the blade sits in your machine."
            ),
            "{}",
            recall::card(&r)
        );
        assert!(use_disabled(&h), "force {force}");
        assert!(card_says(&mut h, recall::USE, recall::BLADE_DIFFERS_WHY));
    }
}

#[test]
fn a_good_cut_of_another_intent_shows_no_line() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    test_machine(&s);
    set_step(&s, json!({ "speed": 3, "force": 18, "passes": 1 }));
    // The cardstock step cuts through: a good kiss cut is no match.
    good_cut(
        dir.path(),
        "good",
        "test-machine",
        14,
        1,
        json!({ "cut_intent": "kiss" }),
    );
    let (h, _clock) = sent(&dir, &s, "Send to Workbench test");
    let open = app(&h).ui.start_check.open.as_ref().unwrap();
    let frozen = s.lock().unwrap().jobs.frozen(open.job).unwrap();
    assert_eq!(
        frozen.steps[0].cut_intent,
        Some(flatcraft_materials::facts::CutIntent::Through)
    );
    assert!(h.query_by_label(recall::HEADING).is_none());
}

#[test]
fn use_those_is_dimmed_for_cut_selected_only() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let square = import_square(&s);
    import_square(&s);
    test_machine(&s);
    set_step(&s, json!({ "speed": 3, "force": 18, "passes": 1 }));
    good_cut(dir.path(), "good", "test-machine", 14, 1, json!({}));
    let clock: Clock = Arc::new(Mutex::new(Instant::now()));
    let c = clock.clone();
    let mut h = harness_with(&dir, s.clone(), move |a| {
        a.with_clock(move || *c.lock().unwrap())
    });
    h.ctx
        .global_style_mut(|st| st.interaction.tooltip_delay = 0.0);
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    h.run_plan();
    let doc_id = s.lock().unwrap().doc().id();
    let ctx = h.ctx.clone();
    app_mut(&mut h).apply(
        &ctx,
        vec![flatcraft::ui::Action::SendSelected {
            doc_id,
            plotter_id: "test-machine".into(),
            ids: vec![square],
        }],
    );
    step_until(&mut h, "the start check", |h| {
        app(h).ui.start_check.open.is_some()
    });
    off_cut(&mut h);
    past_quiet(&mut h, &clock);
    h.get_by_label(recall::HEADING);
    assert!(use_disabled(&h));
    assert!(card_says(&mut h, recall::USE, recall::ONE_OFF_WHY));
}

/// A session with the USB HPGL cutter "Jinka" picked for a square of
/// cardstock at force 18 and `passes` passes, after a good cut on it at
/// force 14 and one pass (logged as HPGL when `logged_hpgl`, else as a
/// cut of the same plotter id before its preset spoke HPGL); the person's
/// Send queued it.
fn hpgl_check(
    passes: u32,
    logged_hpgl: bool,
) -> (tempfile::TempDir, SharedSession, AppHarness, Clock) {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    {
        let mut g = s.lock().unwrap();
        let info = PresetInfo {
            id: "jinka-xl-pro-721".into(),
            name: "Jinka".into(),
            system: true,
            inherits: None,
            simulator: false,
            developer: false,
            import_hint: None,
        };
        let dir = g.config_dir.clone();
        let (fresh, written) = Machines::update(&dir, &g.machines, |m| {
            m.add(&info, false);
        });
        written.unwrap();
        g.machines = fresh;
    }
    run(&s, "job.set_plotter", json!({ "id": "jinka-xl-pro-721" }));
    run(&s, "job.set_material", json!({ "id": CARD }));
    set_step(&s, json!({ "speed": 3, "force": 18, "passes": passes }));
    good_cut(
        dir.path(),
        "good",
        "jinka-xl-pro-721",
        14,
        1,
        if logged_hpgl {
            json!({ "language": "hpgl" })
        } else {
            json!({})
        },
    );
    let (h, clock) = sent(&dir, &s, "Send to Jinka");
    (dir, s, h, clock)
}

#[test]
fn an_hpgl_check_names_no_force() {
    // Ruling X2: an HPGL job never sends force.
    let (_dir, _s, h, _clock) = hpgl_check(1, true);
    assert!(h.query_by_label(recall::HEADING).is_none());
    drop(h);
    // The job now is HPGL, the good cut was not: still no force.
    let (_dir, _s, h, _clock) = hpgl_check(1, false);
    assert!(h.query_by_label(recall::HEADING).is_none());
    drop(h);
    // Two passes against one: the line names the passes only, and Use
    // those puts back no force.
    let (_dir, s, mut h, _clock) = hpgl_check(2, true);
    h.get_by_label(recall::HEADING);
    h.get_by_label("Passes 2 (last good: 1)");
    // Its card promises no force or speed.
    h.ctx
        .global_style_mut(|st| st.interaction.tooltip_delay = 0.0);
    assert!(card_says(&mut h, recall::USE, recall::USE_CHECK_CARD_HPGL));
    assert!(!card_says(&mut h, recall::USE, recall::USE_CHECK_CARD));
    let old = open_job(&h);
    h.get_by_role_and_label(Role::Button, recall::USE).click();
    h.run_plan();
    step_until(&mut h, "the new check", |h| {
        app(h)
            .ui
            .start_check
            .open
            .as_ref()
            .is_some_and(|o| o.job != old)
    });
    let step = s.lock().unwrap().doc().document.job.steps[0].clone();
    assert_eq!(step.passes, Some(1));
    assert_eq!(step.force, Some(18), "no force put back");
    assert_eq!(step.speed, Some(3), "no speed put back");
}

#[test]
fn use_those_ignores_a_click_in_the_first_moment() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    test_machine(&s);
    set_step(&s, json!({ "speed": 3, "force": 18, "passes": 1 }));
    good_cut(dir.path(), "good", "test-machine", 14, 1, json!({}));
    let clock: Clock = Arc::new(Mutex::new(Instant::now()));
    let c = clock.clone();
    let mut h = harness_with(&dir, s.clone(), move |a| {
        a.with_clock(move || *c.lock().unwrap())
    });
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    h.run_plan();
    h.get_by_role_and_label(Role::Button, "Send to Workbench test")
        .click();
    h.run_plan();
    step_until(&mut h, "the start check", |h| {
        app(h).ui.start_check.open.is_some()
    });
    off_cut(&mut h);
    let old = open_job(&h);
    h.get_by_role_and_label(Role::Button, recall::USE).click();
    h.run_plan();
    assert_eq!(open_job(&h), old, "the same check");
    assert!(waiting(&s));
    assert_eq!(step_force(&s), 18, "nothing put back");
}

#[test]
fn a_refused_send_keeps_the_waiting_job() {
    // Iron-on vinyl is cut from the back: the send waits for the mirror
    // answer, so it is refused after the values went on.
    let (_dir, s, mut h, _clock) = recall_check();
    let old = open_job(&h);
    let doc_id = s.lock().unwrap().doc().id();
    let count = jobs(&s).len();
    let ctx = h.ctx.clone();
    app_mut(&mut h).apply(
        &ctx,
        vec![flatcraft::ui::Action::UseLastGood {
            job: Some(old),
            doc_id,
            params: json!({ "steps": [{ "id": 1, "material_id": "heat-transfer-vinyl" }] }),
        }],
    );
    h.run_plan();
    let errors = error_toasts(&h);
    assert_eq!(
        errors,
        [flatcraft_engine::mirror::CHOOSE_FIRST.to_string()],
        "{:?}",
        app(&h).ui.toasts
    );
    assert!(waiting(&s), "the old job still waits");
    assert_eq!(open_job(&h), old, "its check stays open");
    assert_eq!(jobs(&s).len(), count, "no new job");
    let material = |s: &SharedSession| {
        s.lock().unwrap().doc().document.job.steps[0]
            .material_id
            .clone()
    };
    assert_eq!(material(&s), "heat-transfer-vinyl", "the values stay");
    run(&s, "edit.undo", json!({}));
    assert_eq!(material(&s), CARD, "one Undo away");
}

#[test]
fn use_those_is_dimmed_when_only_the_presets_vs_differs() {
    // An HPGL cutter whose preset sends VS 100; the good cut sent VS 50.
    // Nothing of the step can go back: the button stays, dimmed.
    assert_eq!(
        recall::USE_PRESET_WHY,
        "Nothing here can go back on the design. The difference is the speed in the machine's preset: change Speed (VS) in Settings, under Profiles, Plotters."
    );
    assert!(!recall::USE_PRESET_WHY.contains('\u{2014}'));
    let dir = tempfile::tempdir().unwrap();
    let plotters = dir.path().join("profiles").join("plotters");
    std::fs::create_dir_all(&plotters).unwrap();
    std::fs::write(
        plotters.join("vv.toml"),
        "id = \"vv\"\nname = \"Vevor VS\"\ninherits = \"vevor-eh-720ts\"\nprotocol = { Hpgl = { variant = \"LinePerCommandPadded\", swap_xy = true, vs_range = [20, 400], speed = 100 } }\n",
    )
    .unwrap();
    let s = session(&dir);
    import_square(&s);
    {
        let mut g = s.lock().unwrap();
        let info = PresetInfo {
            id: "vv".into(),
            name: "Vevor".into(),
            system: false,
            inherits: Some("vevor-eh-720ts".into()),
            simulator: false,
            developer: false,
            import_hint: None,
        };
        let dir = g.config_dir.clone();
        let (fresh, written) = Machines::update(&dir, &g.machines, |m| {
            m.add(&info, false);
        });
        written.unwrap();
        g.machines = fresh;
    }
    run(&s, "job.set_plotter", json!({ "id": "vv" }));
    run(&s, "job.set_material", json!({ "id": CARD }));
    set_step(&s, json!({ "speed": 3, "force": 18, "passes": 1 }));
    good_cut(
        dir.path(),
        "good",
        "vv",
        14,
        1,
        json!({ "language": "hpgl", "hpgl_speed": 50 }),
    );
    let (mut h, _clock) = sent(&dir, &s, "Send to Vevor");
    h.get_by_label(recall::HEADING);
    h.get_by_label("Speed 100 (last good: 50)");
    assert!(use_disabled(&h), "there, and dimmed");
    assert!(card_says(&mut h, recall::USE, recall::USE_PRESET_WHY));
}

/// Pushes "Use those" for `job` with force 14, as a stale frame or a
/// direct action would.
fn push_use(h: &mut AppHarness, s: &SharedSession, job: JobId) {
    let doc_id = s.lock().unwrap().doc().id();
    let ctx = h.ctx.clone();
    app_mut(h).apply(
        &ctx,
        vec![flatcraft::ui::Action::UseLastGood {
            job: Some(job),
            doc_id,
            params: json!({ "steps": [{ "id": 1, "force": 14 }] }),
        }],
    );
    h.run_plan();
}

#[test]
fn use_those_does_nothing_for_an_agents_job() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    test_machine(&s);
    set_step(&s, json!({ "speed": 3, "force": 18, "passes": 1 }));
    let s2 = s.clone();
    let r = std::thread::spawn(move || {
        flatcraft_engine::unlocked::execute(&s2, "job.send", json!({}), Origin::Agent)
    })
    .join()
    .unwrap()
    .unwrap();
    let id = JobId(r["job_id"].as_u64().unwrap());
    s.lock().unwrap().jobs.clone().wait_settled(id);
    let mut h = harness(&dir, s.clone(), false);
    let count = jobs(&s).len();
    push_use(&mut h, &s, id);
    assert_eq!(step_force(&s), 18, "the values stay");
    assert_eq!(jobs(&s).len(), count, "no new job");
    assert!(waiting(&s), "the agent's job still waits");
    assert!(app(&h).ui.toasts.is_empty(), "{:?}", app(&h).ui.toasts);
}

#[test]
fn use_those_does_nothing_for_a_job_between_steps() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    test_machine(&s);
    {
        let mut g = s.lock().unwrap();
        g.use_transports(Box::new(Instantly));
        let job = &mut g.doc_mut().document.job;
        let material = job.primary().material_id.clone();
        job.steps.push(flatcraft_core::document::Step::new(
            flatcraft_core::document::StepId(2),
            "Second",
            material,
        ));
        common::square_in_step(&mut g, 2);
    }
    set_step(&s, json!({ "speed": 3, "force": 18, "passes": 1 }));
    let (mut h, _clock) = sent(&dir, &s, "Send to Workbench test");
    let job = open_job(&h);
    h.get_by_role_and_label(Role::Button, "Start cutting")
        .click();
    step_until(&mut h, "the next step's check", |h| {
        h.query_by_label("Step 2 of 2 - Second").is_some()
    });
    let count = jobs(&s).len();
    let toasts = app(&h).ui.toasts.len();
    push_use(&mut h, &s, job);
    assert_eq!(step_force(&s), 18, "the values stay");
    assert_eq!(jobs(&s).len(), count, "no new job");
    assert!(
        matches!(&s.lock().unwrap().jobs.clone().get(job).unwrap().state,
            JobState::Waiting(c) if c.reason == CheckReason::NextStep),
        "the job still waits between steps"
    );
    assert_eq!(app(&h).ui.toasts.len(), toasts, "{:?}", app(&h).ui.toasts);
}

/// "Do this now", the card of the last good cut, then what FlatCraft
/// changes on its own, all in one check.
#[test]
fn the_recall_card_sits_between_the_hand_actions_and_the_machine_changes() {
    use flatcraft_engine::recall::StepNow;
    let dir = tempfile::tempdir().unwrap();
    good_cut(dir.path(), "good", "test-machine", 14, 1, json!({}));
    let log = flatcraft_engine::cutlog::read(dir.path());
    let now = StepNow {
        step_id: 1,
        name: "Cut".into(),
        material_id: CARD.into(),
        speed: 3,
        force: 18,
        passes: 1,
        blade: None,
        blade_depth: None,
        cut_intent: None,
        language: flatcraft_engine::cutlog::CutLanguage::Gpgl,
        hpgl_speed: None,
    };
    let recalls =
        flatcraft_engine::recall::recall(&log, "test-machine", &[now], &|b: &str| b.to_string());
    assert_eq!(recalls.len(), 1);
    let mut c = check(CheckReason::Start, ToolLine::Blade { setting: None });
    c.hand_actions = vec!["Peel off the pen lines.".into()];
    c.machine_changes = vec![Change {
        what: ChangeKind::Force,
        from: "10".into(),
        to: "18".into(),
    }];
    let mut st = StartCheck::new(JobId(7), c, None);
    st.recall = recalls;
    let h = dialog_of(st);
    let todo = h.get_by_label(start_check::DO_THIS_NOW).rect();
    let hand = h.get_by_label_contains("Peel off the pen lines.").rect();
    let heading = h.get_by_label(recall::HEADING).rect();
    let line = h.get_by_label("Force 18 (last good: 14)").rect();
    let changes = h.get_by_label(start_check::MACHINE_CHANGES_HEADING).rect();
    let footer = h.get_by_label(start_check::FOOTER).rect();
    assert!(todo.bottom() <= hand.top());
    assert!(hand.bottom() <= heading.top());
    assert!(heading.bottom() <= line.top());
    assert!(line.bottom() <= changes.top());
    assert!(changes.bottom() <= footer.top());
}

/// Send from Cut: the check opens over the Cut panel, whose own "Use
/// those" (which sends nothing) sits behind it. Neither Tab nor a click
/// reaches that button while the check is open: a click there is the
/// dialog's "Not now".
#[test]
fn the_cut_panels_use_those_is_out_of_reach_behind_the_check() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    test_machine(&s);
    set_step(&s, json!({ "speed": 3, "force": 18, "passes": 1 }));
    good_cut(dir.path(), "good", "test-machine", 14, 1, json!({}));
    let clock: Clock = Arc::new(Mutex::new(Instant::now()));
    let c = clock.clone();
    let mut h = harness_with(&dir, s.clone(), move |a| {
        a.with_clock(move || *c.lock().unwrap())
    });
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    h.run_plan();
    // Only the panel shows it before Send.
    let panel = h.get_by_role_and_label(Role::Button, recall::USE).rect();
    h.get_by_role_and_label(Role::Button, "Send to Workbench test")
        .click();
    h.run_plan();
    step_until(&mut h, "the start check", |h| {
        app(h).ui.start_check.open.is_some()
    });
    past_quiet(&mut h, &clock);
    let old = open_job(&h);
    let count = jobs(&s).len();
    for _ in 0..60 {
        h.key_press(Key::Tab);
        h.run_plan();
        assert!(
            !h.query_all_by_role_and_label(Role::Button, recall::USE)
                .any(|n| n.accesskit_node().is_focused() && n.rect() == panel),
            "Tab reached the panel's Use those"
        );
    }
    // A click there lands on the dialog's backdrop: that is "Not now"
    // (dialog.rs), never the panel's button.
    common::click_at(&mut h, panel.center());
    h.run_plan();
    assert_eq!(step_force(&s), 18, "the values stay");
    assert_eq!(jobs(&s).len(), count, "no new job");
    assert!(
        app(&h).ui.start_check.open.is_none(),
        "the click was Not now"
    );
    assert!(
        matches!(&s.lock().unwrap().jobs.clone().get(old).unwrap().state,
            JobState::Waiting(c) if c.reason == CheckReason::Start),
        "the job keeps waiting"
    );
}

// ------------------------------- a waiting job you notice (Part 10 Task 11)

use egui::{UserAttentionType, ViewportCommand};
use flatcraft::ui::attention;

/// Steps frames until `done` holds (fails after 10 s) and returns the
/// window commands of all those frames.
fn commands_until(
    h: &mut AppHarness,
    what: &str,
    done: impl Fn(&AppHarness) -> bool,
) -> Vec<ViewportCommand> {
    common::capture(h, |h| step_until(h, what, done)).viewport
}

/// The window commands of `n` frames.
fn commands_of(h: &mut AppHarness, n: usize) -> Vec<ViewportCommand> {
    common::capture(h, |h| {
        for _ in 0..n {
            h.step();
        }
    })
    .viewport
}

fn titles(cmds: &[ViewportCommand]) -> Vec<String> {
    cmds.iter()
        .filter_map(|c| match c {
            ViewportCommand::Title(t) => Some(t.clone()),
            _ => None,
        })
        .collect()
}

fn asks(cmds: &[ViewportCommand]) -> usize {
    cmds.iter()
        .filter(|c| **c == ViewportCommand::RequestUserAttention(UserAttentionType::Informational))
        .count()
}

#[test]
fn the_window_title_says_waiting() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    test_machine(&s);
    let clock: Clock = Arc::new(Mutex::new(Instant::now()));
    let c = clock.clone();
    let mut h = harness_with(&dir, s.clone(), move |a| {
        a.with_clock(move || *c.lock().unwrap())
    });
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    let before = commands_of(&mut h, 3);
    assert!(titles(&before).is_empty(), "nothing waits: {before:?}");
    h.get_by_role_and_label(Role::Button, "Send to Workbench test")
        .click();
    let sent = commands_until(&mut h, "the start check", |h| {
        h.query_by_label(&title_of(h)).is_some()
    });
    assert_eq!(titles(&sent), ["Waiting: FlatCraft"], "{sent:?}");
    assert_eq!(asks(&sent), 0, "the window has the focus");
    past_quiet(&mut h, &clock);
    h.get_by_role_and_label(Role::Button, "Start cutting")
        .click();
    let started = commands_until(&mut h, "the job runs", |_| {
        !waiting(&s)
            && jobs(&s)
                .iter()
                .any(|j| matches!(j.state, JobState::Running { .. } | JobState::Done))
    });
    let started = [started, commands_of(&mut h, 3)].concat();
    assert_eq!(titles(&started), ["FlatCraft"], "{started:?}");
    let runner = s.lock().unwrap().jobs.clone();
    for j in runner.jobs() {
        runner.stop(j.id);
    }
}

#[test]
fn attention_comes_once_without_any_input() {
    let (_d, s, mut h, clock) = fresh_check();
    let tick = |secs: u64| *clock.lock().unwrap() += Duration::from_secs(secs);
    // Every repaint the window asks for, with its delay (the harness
    // repaints at once anyway, so its output's delay says nothing here).
    let delays = Arc::new(Mutex::new(Vec::new()));
    let d2 = delays.clone();
    h.ctx
        .set_repaint_observer(move |info| d2.lock().unwrap().push(info.delay));
    let asked_for = |d: Duration| delays.lock().unwrap().contains(&d);
    // The window goes to the background: a paint at the 10-minute mark.
    h.event(egui::Event::WindowFocused(false));
    let away = commands_of(&mut h, 1);
    assert_eq!(asks(&away), 0);
    assert!(asked_for(attention::ATTENTION_AFTER), "{delays:?}");
    // Halfway: the next paint still comes by the 10-minute mark.
    delays.lock().unwrap().clear();
    tick(300);
    assert_eq!(asks(&commands_of(&mut h, 1)), 0);
    assert!(asked_for(Duration::from_secs(300)), "{delays:?}");
    // The 10 minutes are up: one frame asks, once.
    tick(300);
    let due = commands_of(&mut h, 1);
    assert_eq!(asks(&due), 1, "{due:?}");
    assert!(waiting(&s), "the job still waits");
    tick(600);
    assert_eq!(asks(&commands_of(&mut h, 5)), 0, "never again");
    // Back to the window and away again: the same wait never asks again.
    h.event(egui::Event::WindowFocused(true));
    commands_of(&mut h, 1);
    h.event(egui::Event::WindowFocused(false));
    commands_of(&mut h, 1);
    tick(3600);
    assert_eq!(asks(&commands_of(&mut h, 5)), 0, "the same wait");
    let runner = s.lock().unwrap().jobs.clone();
    for j in runner.jobs() {
        runner.stop(j.id);
    }
}

#[test]
fn a_focused_window_never_asks() {
    let (_d, s, mut h, clock) = fresh_check();
    *clock.lock().unwrap() += Duration::from_secs(3600);
    let cmds = commands_of(&mut h, 5);
    assert_eq!(asks(&cmds), 0, "{cmds:?}");
    let runner = s.lock().unwrap().jobs.clone();
    for j in runner.jobs() {
        runner.stop(j.id);
    }
}

/// A job waiting for a folder waits for the person too: the title says
/// so (a File Output machine without a folder, sent by an agent so no
/// picker opens).
#[test]
fn a_folder_wait_counts_too() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let machine = {
        let mut g = s.lock().unwrap();
        let info = PresetInfo {
            id: "file-output-gpgl-cameo2".into(),
            name: "Spare".into(),
            system: true,
            inherits: None,
            simulator: false,
            developer: false,
            import_hint: None,
        };
        let dir = g.config_dir.clone();
        let mut id = None;
        let (fresh, written) = Machines::update(&dir, &g.machines, |m| {
            id = Some(m.add(&info, info.id != "test-machine"))
        });
        written.unwrap();
        g.machines = fresh;
        id.unwrap()
    };
    let mut h = harness(&dir, s.clone(), false);
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    h.run_plan();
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
    assert_eq!(r["state"], json!("waiting"), "{r}");
    let id = JobId(r["job_id"].as_u64().unwrap());
    let waiting = commands_until(&mut h, "the folder message", |h| {
        h.query_by_role_and_label(Role::Button, flatcraft::ui::toasts::PICK_FOLDER)
            .is_some()
    });
    assert_eq!(titles(&waiting), ["Waiting: FlatCraft"], "{waiting:?}");
    let runner = s.lock().unwrap().jobs.clone();
    runner.stop(id);
    let stopped = commands_until(&mut h, "the job stops", |_| {
        jobs(&s).iter().all(|j| !j.state.is_active())
    });
    let stopped = [stopped, commands_of(&mut h, 3)].concat();
    assert_eq!(titles(&stopped), ["FlatCraft"], "{stopped:?}");
}

/// A minimised or hidden window runs no frame, only eframe's
/// `App::logic` (through `Context::run_logic`), with the window's focus in
/// `ViewportInfo::focused` and no events: the request still comes, once.
#[test]
fn a_hidden_window_asks_from_its_logic_pass() {
    let (_d, s, mut h, clock) = fresh_check();
    let raw = egui::RawInput {
        focused: false,
        viewports: std::iter::once((
            egui::ViewportId::ROOT,
            egui::ViewportInfo {
                focused: Some(false),
                minimized: Some(true),
                ..Default::default()
            },
        ))
        .collect(),
        ..Default::default()
    };
    // Every repaint asked for, with its delay.
    let delays = Arc::new(Mutex::new(Vec::new()));
    let d2 = delays.clone();
    h.ctx
        .set_repaint_observer(move |info| d2.lock().unwrap().push(info.delay));
    let ctx = h.ctx.clone();
    // What eframe does for a hidden window: `App::logic` only.
    let logic = |h: &mut AppHarness| -> Vec<ViewportCommand> {
        let out = ctx.run_logic(&raw, |c| {
            eframe::App::logic(app_mut(h), c, &mut eframe::Frame::_new_kittest());
        });
        out.viewport_commands
            .get(&egui::ViewportId::ROOT)
            .cloned()
            .unwrap_or_default()
    };
    assert_eq!(asks(&logic(&mut h)), 0, "the wait starts away");
    assert!(
        delays.lock().unwrap().contains(&attention::ATTENTION_AFTER),
        "a pass at the 10-minute mark: {delays:?}"
    );
    *clock.lock().unwrap() += attention::ATTENTION_AFTER;
    assert_eq!(asks(&logic(&mut h)), 1, "the 10 minutes are up");
    *clock.lock().unwrap() += Duration::from_secs(600);
    assert_eq!(asks(&logic(&mut h)), 0, "never again");
    let runner = s.lock().unwrap().jobs.clone();
    for j in runner.jobs() {
        runner.stop(j.id);
    }
}

// ------------------------------------------------- polish (0.3.0)

use flatcraft::ui::{metrics, save_offer};

/// A square sent after a good cut at another force, with the save area
/// on and a long folder path: the check with every block, in a window
/// `size` big, past its quiet moment.
fn crowded_check(size: [f32; 2]) -> (tempfile::TempDir, SharedSession, AppHarness) {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    test_machine(&s);
    set_step(&s, json!({ "speed": 3, "force": 18, "passes": 1 }));
    good_cut(dir.path(), "good", "test-machine", 14, 1, json!({}));
    let deep = dir
        .path()
        .join("A folder with a rather long name for all the projects")
        .join("Cards and stickers for the summer fair this year")
        .join("Projects");
    std::fs::create_dir_all(&deep).unwrap();
    s.lock()
        .unwrap()
        .update_prefs(|p| {
            p.offer_save = true;
            p.last_save_folder = Some(deep.clone());
        })
        .unwrap();
    let clock: Clock = Arc::new(Mutex::new(Instant::now()));
    let c = clock.clone();
    let mut h = common::harness_sized(&dir, s.clone(), size, 8, move |a| {
        a.with_clock(move || *c.lock().unwrap())
    });
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    h.run_plan();
    h.get_by_role_and_label(Role::Button, "Send to Workbench test")
        .click();
    h.run_plan();
    step_until(&mut h, "the start check", |h| {
        app(h).ui.start_check.open.is_some()
    });
    off_cut(&mut h);
    past_quiet(&mut h, &clock);
    (dir, s, h)
}

/// With the save area, the recall card and a long folder the check still
/// fits the smallest window: the title and Start cutting stay on screen,
/// and the lines between scroll.
#[test]
fn the_start_check_fits_the_smallest_window() {
    let (_d, _s, mut h) = crowded_check([1400.0, flatcraft::ui::MIN_WINDOW[1]]);
    let screen = h.ctx.content_rect();
    assert!(
        h.query_by_label(recall::HEADING).is_some(),
        "the recall card"
    );
    assert!(
        h.query_by_label(save_offer::TICK_KNIFE).is_some(),
        "the save area"
    );
    let start = h
        .get_by_role_and_label(Role::Button, "Start cutting")
        .rect();
    assert!(screen.contains_rect(start), "{start:?} in {screen:?}");
    let title = h.get_by_label_contains("on Workbench test?").rect();
    assert!(screen.contains_rect(title), "{title:?} in {screen:?}");
    // The last line scrolls into view between the title and the footer.
    h.get_by_role_and_label(Role::CheckBox, "Blade")
        .scroll_to_me();
    h.run_plan();
    let blade = h.get_by_role_and_label(Role::CheckBox, "Blade").rect();
    assert!(
        blade.top() >= title.bottom() && blade.bottom() <= start.top(),
        "{blade:?} between {title:?} and {start:?}"
    );
    assert_eq!(
        h.get_by_role_and_label(Role::Button, "Start cutting")
            .rect(),
        start,
        "the footer stays"
    );
}

/// A design without a file is named after its tab in the title, as the
/// save area right under it names it.
#[test]
fn the_title_names_the_tab_of_a_design_without_a_file() {
    let (_d, s, h) = waiting_check();
    assert_eq!(jobs(&s)[0].name, "flatcraft-job");
    h.get_by_label("Start \"Untitled 1\" on Workbench test?");
    assert!(h.query_by_label_contains("flatcraft-job").is_none());
}

/// The save area and the check part are kept apart by a hairline, with
/// `SPACE_12` on each side.
#[test]
fn a_hairline_parts_the_save_area_from_the_check() {
    let (_d, _s, h) = crowded_check([1400.0, 900.0]);
    let border = app(&h).tokens.border;
    let above = h
        .get_by_role_and_label(Role::Button, save_offer::PICK_FOLDER)
        .rect();
    let below = h.get_by_label(recall::HEADING).rect();
    let lines: Vec<f32> = common::painted(&h)
        .into_iter()
        .filter_map(|s| match s {
            egui::Shape::LineSegment { points, stroke }
                if stroke.color == border
                    && (points[0].y - points[1].y).abs() < 0.01
                    && points[0].y > above.bottom()
                    && points[0].y < below.top() =>
            {
                Some(points[0].y)
            }
            _ => None,
        })
        .collect();
    assert_eq!(
        lines.len(),
        1,
        "one hairline between {above:?} and {below:?}"
    );
    let y = lines[0];
    assert!(
        y - above.bottom() >= metrics::SPACE_12 - 0.5,
        "{y} {above:?}"
    );
    // The room below is measured to the recall card's frame, not to the
    // heading inside its padding.
    let surface = app(&h).tokens.surface;
    let card = common::painted(&h)
        .into_iter()
        .filter_map(|s| match s {
            egui::Shape::Rect(r)
                if r.fill == surface && r.rect.contains_rect(below) && r.rect.top() > y =>
            {
                Some(r.rect)
            }
            _ => None,
        })
        .min_by(|a, b| a.area().total_cmp(&b.area()))
        .expect("the recall card's frame");
    assert!(card.top() - y >= metrics::SPACE_12 - 0.5, "{y} {card:?}");
}

/// "Not now" names the job in its message the way the title does: the
/// tab's name of a design without a file.
#[test]
fn not_now_names_the_tab_of_a_design_without_a_file() {
    let (_d, s, mut h) = waiting_check();
    assert_eq!(jobs(&s)[0].name, "flatcraft-job");
    h.get_by_role_and_label(Role::Button, start_check::NOT_NOW)
        .click();
    h.run_plan();
    let text = start_check::waits("Untitled 1", "Workbench test");
    let toasts: Vec<String> = app(&h).ui.toasts.iter().map(|t| t.text.clone()).collect();
    assert!(toasts.contains(&text), "{toasts:?}");
}
