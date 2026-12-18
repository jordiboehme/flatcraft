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
    app_mut(&mut h).ui.workspace = Workspace::Cut;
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
    app_mut(&mut h).ui.workspace = Workspace::Cut;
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
    let job = jobs(&s)[0].name.clone();
    let text = start_check::waits(&job, "Workbench test");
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
    app_mut(&mut h).ui.workspace = Workspace::Cut;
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
    app_mut(&mut h).ui.workspace = Workspace::Cut;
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
