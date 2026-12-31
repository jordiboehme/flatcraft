//! The start check: a card in Jobs under the step a job waits at, before
//! a knife moves. It lists the machine, the mat, the material and the
//! blade (or pen), leads with what changes between steps, and only the
//! person's click on its start button (or the Jobs bar's Start for the
//! picked card) lets the job go.

use crate::common;
use common::RunPlan;
use common::jobs::{Clock, harness_with_clock, past_quiet, press, step_until, test_machine};
use common::reach::{on_a_roll, plotter_at, rect_at};

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use common::{AppHarness, app, app_mut, harness, harness_with, import_square, session};
use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use flatcraft::ui::Workspace;
use flatcraft::ui::start_check::{self, CardAnswer, StartCheck, StartChecks};
use flatcraft::ui::theme::Tokens;
use flatcraft_device::PresetInfo;
use flatcraft_engine::jobs::JobId;
use flatcraft_engine::jobs::state::{
    Change, ChangeKind, Check, CheckReason, JobState, JobView, ToolLine,
};
use flatcraft_engine::machines::Machines;
use flatcraft_engine::session::Origin;
use flatcraft_mcp::SharedSession;
use serde_json::{Value, json};

fn run(s: &SharedSession, cmd: &str, params: Value) -> Value {
    s.lock()
        .unwrap()
        .execute(cmd, params, Origin::User)
        .unwrap()
}

fn jobs(s: &SharedSession) -> Vec<JobView> {
    let runner = s.lock().unwrap().jobs.clone();
    runner.jobs()
}

/// A window with a square and the test machine; the person's Send in
/// Prepare queued a job, and its card shows in Jobs past its quiet
/// moment.
fn waiting_check() -> (tempfile::TempDir, SharedSession, AppHarness) {
    let (d, s, h, _clock) = waiting_check_clock();
    (d, s, h)
}

/// [`waiting_check`] with the window's clock.
fn waiting_check_clock() -> (tempfile::TempDir, SharedSession, AppHarness, Clock) {
    let (d, s, mut h, clock) = fresh_check();
    past_quiet(&mut h, &clock);
    (d, s, h, clock)
}

/// Like [`waiting_check`], in the frame the card first showed in Jobs,
/// with the window's clock standing still.
fn fresh_check() -> (tempfile::TempDir, SharedSession, AppHarness, Clock) {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    test_machine(&s);
    let (mut h, clock) = harness_with_clock(&dir, s.clone());
    h.ctx
        .global_style_mut(|st| st.interaction.tooltip_delay = 0.0);
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    h.run_plan();
    h.get_by_role_and_label(Role::Button, "Send to Workbench test")
        .click();
    h.run_plan();
    to_jobs(&mut h);
    (dir, s, h, clock)
}

/// Waits for a card, switches to Jobs and steps until the first card's
/// title shows there.
fn to_jobs(h: &mut AppHarness) {
    step_until(h, "a start check card", |h| {
        !app(h).ui.start_check.cards.is_empty()
    });
    app_mut(h).ui.workspace = Workspace::Jobs;
    h.run_plan();
    step_until(h, "the card in Jobs", |h| {
        h.query_by_label(&title_of(h)).is_some()
    });
}

/// The title of the first card.
fn title_of(h: &AppHarness) -> String {
    match app(h).ui.start_check.cards.first() {
        Some(c) => c.title(),
        None => "no start check card".into(),
    }
}

/// The check of the first card.
fn first_check(h: &AppHarness) -> Check {
    app(h).ui.start_check.cards[0].check.clone()
}

fn waiting(s: &SharedSession) -> bool {
    jobs(s)
        .iter()
        .any(|j| matches!(&j.state, JobState::Waiting(c) if c.reason == CheckReason::Start))
}

/// How long [`holds`] looks for a stray start. The runner takes a start
/// within a few milliseconds; a loaded computer needs longer.
const STRAY_START: Duration = Duration::from_millis(400);

/// `check` holds now and goes on holding: the runner's own thread takes a
/// start a little after the click or the key, so one look right after it
/// would miss a start that should not be there. Every "this starts
/// nothing" ends with it; after a row of keys once is enough.
#[track_caller]
fn holds(what: &str, check: impl Fn() -> bool) {
    let until = Instant::now() + STRAY_START;
    loop {
        assert!(check(), "{what}: started");
        if Instant::now() >= until {
            return;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// [`holds`] for the one job of a session, [`waiting`].
#[track_caller]
fn keeps_waiting(s: &SharedSession, what: &str) {
    holds(what, || waiting(s));
}

/// [`holds`] for job `id`, [`waits_at_start`].
#[track_caller]
fn stays_waiting(s: &SharedSession, id: JobId, what: &str) {
    holds(what, || waits_at_start(s, id));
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
    let open = first_check(&h);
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

/// A hand-made check, shown by a card alone.
fn check(reason: CheckReason, tool: ToolLine) -> Check {
    Check {
        number: 0,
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
        material_colour: None,
        values: "Cardstock: speed 3, force 18, 1 pass, blade 3 (suggestion)".into(),
        source: flatcraft_materials::ValueSource::Suggestion,
        speed: 3,
        force: 18,
        passes: 1,
        tool,
        panel: None,
        names_tool: true,
        hand_actions: Vec::new(),
        machine_changes: Vec::new(),
        note: String::new(),
        hidden: false,
        info: Vec::new(),
        tool_notes: 0,
        mirror: None,
        changed_since: Vec::new(),
    }
}

/// A card alone: its cards, the clock it reads, the keyboard preference
/// and what the person answered.
struct Alone {
    sc: StartChecks,
    now: Instant,
    keyboard: bool,
    answers: Vec<CardAnswer>,
}

type DialogHarness = Harness<'static, Alone>;

fn dialog(c: Check) -> DialogHarness {
    dialog_of(StartCheck::new(JobId(7), c, None))
}

/// The card of `check` alone, in a 360 pt column like the Jobs panel,
/// past its quiet moment.
fn dialog_of(check: StartCheck) -> DialogHarness {
    alone(check, false)
}

fn alone(check: StartCheck, keyboard: bool) -> DialogHarness {
    let mut h = in_quiet(check, keyboard);
    h.state_mut().now += start_check::QUIET + Duration::from_millis(1);
    h.run(); // run: the card alone, no workers to wait for
    h
}

/// [`alone`], still in its quiet moment.
fn in_quiet(check: StartCheck, keyboard: bool) -> DialogHarness {
    let mut sc = StartChecks::default();
    sc.cards.push(check);
    let watch = common::cards::Watch::default();
    let cards = watch.started();
    let mut h = Harness::builder()
        .with_size([900.0, 900.0])
        .with_context_setup(flatcraft::ui::fonts::install)
        .build_ui_state(
            move |ui, st: &mut Alone| {
                // Checks the hover cards when the window is dropped.
                let _ = &watch;
                let t = Tokens::dark();
                ui.set_max_width(flatcraft::ui::metrics::JOBS_PANEL_W);
                let job = st.sc.cards[0].job;
                start_check::card_ui(ui, &mut st.sc, job, &t, st.keyboard, st.now);
                st.answers
                    .extend(st.sc.take_answers().into_iter().map(|(_, a)| a));
            },
            Alone {
                sc,
                now: Instant::now(),
                keyboard,
                answers: Vec::new(),
            },
        );
    cards.on(&h.ctx);
    h.run(); // run: the card alone, no workers to wait for
    h
}

/// The left button goes down (`pressed`) or up at `at`.
fn pointer(at: egui::Pos2, pressed: bool) -> egui::Event {
    egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    }
}

/// What began in the quiet moment does not count when it ends after it,
/// on every button of the card, and what begins after it counts.
#[test]
fn a_press_that_began_in_the_quiet_moment_does_not_count_after_it() {
    let card = || {
        let mut c = next_step(ToolLine::Pen { name: None });
        c.changed_since = vec!["The blade offset is another one.".into()];
        StartCheck::new(JobId(7), c, None)
    };
    let mut wrong = Vec::new();
    for (button, answer) in [
        (start_check::AS_THEN, CardAnswer::Start),
        (start_check::NOT_NOW, CardAnswer::NotNow),
        (start_check::STOP_JOB, CardAnswer::Stop),
        (start_check::USE_INSTEAD, CardAnswer::UseSettings),
    ] {
        for key in [None, Some(Key::Enter), Some(Key::Space)] {
            // The start button lets go of the focus in the quiet moment.
            if key.is_some() && button == start_check::AS_THEN {
                continue;
            }
            let what = format!("{button}, {key:?}");
            let mut h = in_quiet(card(), true);
            let at = h.get_by_role_and_label(Role::Button, button).rect();
            let at = at.center();
            let press = |h: &mut DialogHarness, down: bool| {
                let event = key.map_or(pointer(at, down), |k| {
                    key_event(k, down, false, Modifiers::NONE)
                });
                h.input_mut().events.push(event);
                h.step();
            };
            if key.is_some() {
                h.get_by_role_and_label(Role::Button, button).focus();
                h.step();
            } else {
                h.hover_at(at);
                h.step();
            }
            h.state_mut().now += start_check::QUIET - Duration::from_millis(1);
            h.step();
            press(&mut h, true);
            h.state_mut().now += Duration::from_millis(1);
            // A held key repeats; the finger lifts.
            if key.is_some() {
                press(&mut h, true);
                press(&mut h, true);
            }
            press(&mut h, false);
            h.step();
            let got = std::mem::take(&mut h.state_mut().answers);
            if !got.is_empty() {
                wrong.push(format!("{what}: begun too soon, it counts: {got:?}"));
            }
            press(&mut h, true);
            press(&mut h, false);
            let got = std::mem::take(&mut h.state_mut().answers);
            if got != [answer] {
                wrong.push(format!("{what}: begun after it: {got:?}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// The mouse is judged by the mouse alone: a key held since the quiet
/// moment takes no click away, and gives no answer of its own.
#[test]
fn a_key_held_since_the_quiet_moment_takes_no_click_away() {
    let mut wrong = Vec::new();
    for (key, focus, click, want) in [
        (Key::F5, None, start_check::STOP_JOB, CardAnswer::Stop),
        (
            Key::ArrowDown,
            None,
            start_check::STOP_JOB,
            CardAnswer::Stop,
        ),
        (Key::Space, None, start_check::STOP_JOB, CardAnswer::Stop),
        (Key::Space, None, "the start button", CardAnswer::Start),
        // The held key has a button of its own.
        (
            Key::Space,
            Some(start_check::STOP_JOB),
            start_check::NOT_NOW,
            CardAnswer::NotNow,
        ),
        (
            Key::Enter,
            Some(start_check::STOP_JOB),
            start_check::NOT_NOW,
            CardAnswer::NotNow,
        ),
    ] {
        let what = format!("{key:?} held, {focus:?} focused, a click on {click}");
        let c = next_step(ToolLine::Pen { name: None });
        let start = start_check::start_label(&c);
        let click = if want == CardAnswer::Start {
            &start
        } else {
            click
        };
        let mut h = in_quiet(StartCheck::new(JobId(7), c, None), true);
        if let Some(focus) = focus {
            h.get_by_role_and_label(Role::Button, focus).focus();
        }
        let at = h.get_by_role_and_label(Role::Button, click).rect();
        let at = at.center();
        h.hover_at(at);
        h.step();
        let held = || key_event(key, true, false, Modifiers::NONE);
        h.input_mut().events.push(held());
        h.step();
        h.state_mut().now += start_check::QUIET + Duration::from_millis(1);
        // Every frame of the click has a repeat of the held key.
        for down in [true, false] {
            h.input_mut().events.extend([held(), pointer(at, down)]);
            h.step();
        }
        h.input_mut().events.push(held());
        h.step();
        let got = std::mem::take(&mut h.state_mut().answers);
        if got != [want] {
            wrong.push(format!("{what}: {got:?}"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// The press of the quiet moment ends in the frame the next one begins.
#[test]
fn a_new_press_in_the_frame_the_old_one_ends_counts() {
    let mut h = in_quiet(
        StartCheck::new(JobId(7), next_step(ToolLine::Pen { name: None }), None),
        false,
    );
    let stop = h.get_by_role_and_label(Role::Button, start_check::STOP_JOB);
    let at = stop.rect().center();
    h.hover_at(at);
    h.step();
    h.input_mut().events.push(pointer(at, true));
    h.step();
    h.state_mut().now += start_check::QUIET + Duration::from_millis(1);
    h.input_mut()
        .events
        .extend([pointer(at, false), pointer(at, true)]);
    h.step();
    assert_eq!(h.state().answers, [], "the old press");
    h.input_mut().events.push(pointer(at, false));
    h.step();
    assert_eq!(h.state().answers, [CardAnswer::Stop], "the new one");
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
        let mut c = next_step(ToolLine::Blade {
            setting: None,
            name: None,
        });
        c.mirror = Some(m);
        let h = dialog(c);
        assert!(
            h.query_by_label_contains(line).is_some(),
            "{line} on the material line"
        );
    }
    let h = dialog(next_step(ToolLine::Blade {
        setting: None,
        name: None,
    }));
    assert!(h.query_by_label_contains("Cut mirrored").is_none());
}

#[test]
fn pause_card_shows_both_lists() {
    let mut c = next_step(ToolLine::Blade {
        setting: Some("3".into()),
        name: None,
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
        name: None,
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
            StartCheck::new(JobId(7), next_step(ToolLine::Pen { name: None }), None)
                .with_colour(Some(colour)),
        );
        assert!(
            has_dot(&h, t.step_colours[usize::from(colour)]),
            "step colour {colour}"
        );
        assert_eq!(text_colour(&h, "Step 2 of 2 - Cut out"), Some(t.text));
    }
    // A check of a job without step colours has no dot.
    let h = dialog(check(CheckReason::Start, ToolLine::Pen { name: None }));
    assert!(!t.step_colours.iter().any(|c| has_dot(&h, *c)));
}

/// The filled squares of `colour` the last frame painted.
fn squares(h: &DialogHarness, colour: [u8; 3]) -> usize {
    let [r, g, b] = colour;
    let fill = egui::Color32::from_rgb(r, g, b);
    // output: every frame paints the swatch again
    let shapes = h.output().shapes.iter();
    shapes
        .filter(|c| matches!(&c.shape, egui::Shape::Rect(r) if r.fill == fill))
        .count()
}

/// The colour's square stands on the last line of the words `label`, right
/// after the last one.
fn square_after(h: &DialogHarness, label: &str) -> bool {
    fn end_of(shape: &egui::Shape, label: &str) -> Option<egui::Rect> {
        match shape {
            egui::Shape::Vec(v) => v.iter().find_map(|s| end_of(s, label)),
            egui::Shape::Text(t) if t.galley.text() == label => {
                let row = t.galley.rows.last()?;
                Some(row.rect().translate(t.pos.to_vec2()))
            }
            _ => None,
        }
    }
    // output: what the last frame painted is the state to read
    let mut shapes = h.output().shapes.iter();
    let last = shapes.find_map(|c| end_of(&c.shape, label)).unwrap();
    let square = h
        .get_by_role_and_label(Role::Image, "Material colour: red")
        .rect();
    let gap = square.left() - last.right();
    (0.0..=8.0).contains(&gap) && last.y_range().contains(square.center().y)
}

/// Whatever the length of the material's name, the square stays with its
/// last word and inside the card.
#[test]
fn a_long_material_name_keeps_the_square_at_its_last_word() {
    let red = [0xD6, 0x28, 0x28];
    let mut c = next_step(ToolLine::Blade {
        setting: Some("3".into()),
        name: None,
    });
    c.material_colour = Some(red);
    for n in 0..40 {
        c.material = format!("Adhesive vinyl {}(permanent)", "a".repeat(n));
        let h = dialog(c.clone());
        let label = format!("{} in red", c.material);
        assert!(square_after(&h, &label), "{label}");
        let square = h
            .get_by_role_and_label(Role::Image, "Material colour: red")
            .rect();
        assert!(
            square.right() <= flatcraft::ui::metrics::JOBS_PANEL_W,
            "{label}"
        );
    }
}

#[test]
fn the_check_shows_the_sheet_colour() {
    let red = [0xD6, 0x28, 0x28];
    let mut c = next_step(ToolLine::Blade {
        setting: Some("3".into()),
        name: None,
    });
    let plain = dialog(c.clone());
    plain.get_by_label("Cardstock");
    assert!(plain.query_by_label_contains("Material colour").is_none());
    c.material_colour = Some(red);
    let h = dialog(c);
    h.get_by_label("Cardstock in red");
    h.get_by_role_and_label(Role::Image, "Material colour: red");
    assert_eq!(squares(&h, red), 1);
    assert!(square_after(&h, "Cardstock in red"));
    // The values stay on their own line.
    h.get_by_label("speed 3, force 18, 1 pass, blade 3 (suggestion)");
}

#[test]
fn the_check_shows_the_pen_colour() {
    let red = [0xD6, 0x28, 0x28];
    let mut c = next_step(ToolLine::Pen { name: None });
    let plain = dialog(c.clone());
    assert!(plain.query_by_label_contains("Colour:").is_none());
    c.material_colour = Some(red);
    let h = dialog(c);
    h.get_by_label("Cardstock");
    h.get_by_label(start_check::PEN_LINE);
    assert!(square_after(&h, "Colour: red"));
    assert_eq!(squares(&h, red), 1);
    assert!(h.query_by_label_contains("in red").is_none());
}

#[test]
fn pen_step_button_says_start_drawing() {
    let h = dialog(next_step(ToolLine::Pen { name: None }));
    h.get_by_role_and_label(Role::Button, "Start drawing");
    assert!(
        h.query_by_role_and_label(Role::Button, "Start step 2")
            .is_none()
    );
    // A blade step names the step.
    let h = dialog(next_step(ToolLine::Blade {
        setting: None,
        name: None,
    }));
    h.get_by_role_and_label(Role::Button, "Start step 2");
}

#[test]
fn a_pen_step_says_put_the_pen_in_and_start_drawing() {
    let h = dialog(check(CheckReason::Start, ToolLine::Pen { name: None }));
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
            name: None,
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
    h.run(); // run: the card alone, no workers to wait for
    assert_eq!(h.state().answers, vec![CardAnswer::Stop]);
    // A resume and a failure before it can stop the job too; a first
    // start cannot.
    let resume = dialog(check(CheckReason::Resume, ToolLine::Pen { name: None }));
    resume.get_by_label("Resume \"Rocket tags\" on Workbench test?");
    resume.get_by_label(start_check::LEAD);
    resume.get_by_role_and_label(Role::Button, start_check::STOP_JOB);
    let failed = dialog(check(
        CheckReason::AfterFailure("The cable came loose.".into()),
        ToolLine::Blade {
            setting: None,
            name: None,
        },
    ));
    failed.get_by_role_and_label(Role::Button, start_check::STOP_JOB);
    failed.get_by_label_contains("The cable came loose.");
    // A blade without a setting never says "Set to " with nothing after.
    assert!(failed.query_by_label("Set to ").is_none());
    failed.get_by_label(start_check::BLADE_SUB);
}

#[test]
fn not_now_folds_the_card_and_the_job_keeps_waiting() {
    let (_d, s, mut h, clock) = waiting_check_clock();
    let title = title_of(&h);
    let job = app(&h).ui.start_check.cards[0].job;
    press(&mut h, start_check::NOT_NOW);
    h.run_plan();
    // Folded to its title: the lines and the buttons are gone, the job
    // still waits at its check and still counts.
    h.get_by_label(&title);
    assert!(h.query_by_label(start_check::LEAD).is_none());
    assert!(
        h.query_by_role_and_label(Role::Button, "Start cutting")
            .is_none()
    );
    assert!(waiting(&s));
    assert!(app(&h).ui.start_check.folded(job));
    assert_eq!(app(&h).ui.start_check.waiting(), 1);
    // Its row stays open and marked: the waiting step shows.
    assert_eq!(
        h.query_all_by_label(flatcraft::ui::jobs::panel::WAITS)
            .count(),
        2,
        "the job and its step"
    );
    // It does not open again on its own, and no message comes.
    for _ in 0..5 {
        h.step();
    }
    assert!(h.query_by_label(start_check::LEAD).is_none());
    assert!(app(&h).ui.toasts.is_empty(), "{:?}", app(&h).ui.toasts);
    assert!(card_says(
        &mut h,
        start_check::OPEN_AGAIN,
        start_check::OPEN_AGAIN_CARD
    ));
    assert_eq!(start_check::OPEN_AGAIN, "Show the check");
    assert_eq!(
        start_check::OPEN_AGAIN_CARD,
        "Opens this job's start check again: what to set up on the machine, and the button that starts it."
    );
    // "Show the check" brings it back, quiet for its first moment again.
    press(&mut h, start_check::OPEN_AGAIN);
    h.run_plan();
    h.get_by_label(start_check::LEAD);
    assert!(!app(&h).ui.start_check.folded(job));
    let now = *clock.lock().unwrap();
    assert!(app(&h).ui.start_check.quiet(job, now));
    keeps_waiting(&s, "folded and shown again");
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
    assert!(app(&h2).ui.start_check.cards.is_empty());
}

#[test]
fn start_cutting_runs_the_test_machine() {
    let (_d, s, mut h, clock) = fresh_check();
    past_quiet(&mut h, &clock);
    let title = title_of(&h);
    press(&mut h, "Start cutting");
    h.run_plan();
    // The card goes once the runner takes the start.
    step_until(&mut h, "the card goes", |h| {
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
        app(h).ui.start_check.card(id).is_some()
    });
    h.run_plan();
    assert!(runner.start(id, Origin::Agent, false).is_err());
    past_quiet(&mut h, &clock);
    press(&mut h, "Start cutting");
    h.run_plan();
    step_until(&mut h, "the agent's job runs", |_| {
        runner
            .get(id)
            .is_some_and(|j| matches!(j.state, JobState::Running { .. } | JobState::Done))
    });
    runner.stop(id);
}

#[test]
fn enter_does_not_start_the_knife() {
    // Enter does nothing to a card: it stays open and the job waits.
    let (_d, s, mut h) = waiting_check();
    let title = title_of(&h);
    h.key_press(Key::Enter);
    h.run_plan();
    reopen(&mut h, &title);
    keeps_waiting(&s, "Enter");
    // The start button never takes the keyboard focus, so neither Tab
    // and Enter nor Tab and Space start the knife.
    for key in [Key::Enter, Key::Space] {
        let (_d, s, mut h) = waiting_check();
        for _ in 0..6 {
            h.key_press(Key::Tab);
            h.run_plan();
            let start = h.get_by_role_and_label(Role::Button, "Start cutting");
            assert!(!start.accesskit_node().is_focused(), "{key:?}");
        }
        h.key_press(key);
        h.run_plan();
        holds(&format!("Tab and {key:?}"), || !started(&s));
    }
    // Only a click starts it.
    press(&mut h, "Start cutting");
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
    for button in ["Start cutting", start_check::NOT_NOW] {
        h.get_by_role_and_label(Role::Button, button).click();
        h.run_plan();
    }
    h.key_press(Key::Escape);
    h.run_plan();
    h.get_by_label(&title);
    h.get_by_label(start_check::LEAD);
    keeps_waiting(&s, "in the first moment");
    // After the moment, the click counts.
    past_quiet(&mut h, &clock);
    press(&mut h, start_check::NOT_NOW);
    h.run_plan();
    assert!(h.query_by_label(start_check::LEAD).is_none());
    // Shown again, it has its quiet moment again.
    press(&mut h, start_check::OPEN_AGAIN);
    h.run_plan();
    press(&mut h, "Start cutting");
    h.run_plan();
    keeps_waiting(&s, "shown again");
    past_quiet(&mut h, &clock);
    press(&mut h, "Start cutting");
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

/// The card is still there and open: no key folded it.
fn reopen(h: &mut AppHarness, title: &str) {
    h.get_by_label(title);
    h.get_by_label(start_check::LEAD);
}

/// True once a job ran: the start button was pressed.
fn started(s: &SharedSession) -> bool {
    jobs(s).iter().any(|j| {
        matches!(
            j.state,
            JobState::Running { .. } | JobState::Paused { .. } | JobState::Done
        )
    })
}

/// Tab and then `key` in one frame, after `before` Tabs on their own, for
/// every place the focus can be: the start button is never pressed. (The
/// key may press another button the Tabs reached, Not now or a row's
/// Cancel: each place gets a card of its own.)
fn tab_and(key: Key) {
    let mut all = Vec::new();
    for before in 0..12 {
        let (d, s, mut h) = waiting_check();
        for _ in 0..before {
            one_frame(&mut h, &[Key::Tab]);
        }
        one_frame(&mut h, &[Key::Tab, key]);
        h.run_plan();
        assert!(!started(&s), "{key:?} after {before} tabs");
        all.push((d, s));
    }
    // One wait for all the cards.
    holds(&format!("Tab and {key:?}"), || {
        all.iter().all(|(_d, s)| !started(s))
    });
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
fn a_click_on_a_stale_check_does_not_start_the_next_step() {
    let (_d, s, mut h, clock) = fresh_check();
    past_quiet(&mut h, &clock);
    // The card shown is out of date: it says step 2, the job waits at
    // its first start.
    {
        let open = &mut app_mut(&mut h).ui.start_check.cards[0];
        open.check.reason = CheckReason::NextStep;
        open.check.step_index = 1;
        open.check.step_count = 2;
    }
    h.run_plan();
    past_quiet(&mut h, &clock);
    press(&mut h, "Start step 2");
    h.run_plan();
    keeps_waiting(&s, "the stale check");
    // The check the job waits at is shown again, quietly.
    let open = first_check(&h);
    assert_eq!(open.reason, CheckReason::Start);
    assert_eq!(open.step_index, 0);
    let job = app(&h).ui.start_check.cards[0].job;
    assert!(app(&h).ui.start_check.quiet(job, *clock.lock().unwrap()));
    press(&mut h, "Start cutting");
    h.run_plan();
    keeps_waiting(&s, "the quiet moment of the rebuilt check");
}

#[test]
fn an_open_check_closes_when_its_job_is_cancelled() {
    let (_d, s, mut h) = waiting_check();
    let title = title_of(&h);
    let id = app(&h).ui.start_check.cards[0].job;
    let runner = s.lock().unwrap().jobs.clone();
    runner.cancel(id);
    step_until(&mut h, "the card goes", |h| {
        app(h).ui.start_check.cards.is_empty()
    });
    assert!(h.query_by_label(&title).is_none());
    assert_eq!(runner.get(id).unwrap().state, JobState::Cancelled);
    // Nothing offers it again.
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
    let (mut h, clock) = harness_with_clock(&dir, s.clone());
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    h.run_plan();
    h.get_by_role_and_label(Role::Button, "Send to Workbench test")
        .click();
    h.run_plan();
    to_jobs(&mut h);
    past_quiet(&mut h, &clock);
    press(&mut h, "Start cutting");
    // The first step runs at once; the card of the second shows by
    // itself.
    let next = "Step 2 of 2 - Draw";
    step_until(&mut h, "the next step's check", |h| {
        h.query_by_label(next).is_some()
    });
    let open = &app(&h).ui.start_check.cards[0];
    assert_eq!(open.check.reason, CheckReason::NextStep);
    assert!(
        app(&h)
            .ui
            .start_check
            .quiet(open.job, *clock.lock().unwrap())
    );
    // The head takes the colour of the step it is about.
    assert_eq!(open.colour, Some(4));
    h.get_by_label_contains("Leave the mat in.");
    // A click in its first moment does not start step 2.
    press(&mut h, "Start step 2");
    h.run_plan();
    let at_step_2 = |s: &SharedSession| {
        jobs(s)
            .iter()
            .any(|j| matches!(&j.state, JobState::Waiting(c) if c.reason == CheckReason::NextStep))
    };
    assert!(at_step_2(&s));
    past_quiet(&mut h, &clock);
    press(&mut h, "Start step 2");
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
    app_mut(&mut h).ui.workspace = Workspace::Jobs;
    for _ in 0..5 {
        h.step();
    }
    assert!(app(&h).ui.start_check.cards.is_empty());
    assert!(
        h.query_by_role_and_label(Role::Button, "Start cutting")
            .is_none()
    );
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
        assert!(tabs < 60, "Tab never reaches the start button");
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
        assert!(tabs < 60, "Tab never reaches the start button");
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
    let mut all = Vec::new();
    for before in 0..30 {
        let (d, s, mut h) = waiting_check();
        keyboard_start(&s);
        h.run_plan();
        for _ in 0..before {
            one_frame(&mut h, &[Key::Tab]);
        }
        one_frame(&mut h, &[Key::Tab, key]);
        h.run_plan();
        assert!(!started(&s), "{key:?} after {before} tabs");
        all.push((d, s));
    }
    // One wait for all the cards.
    holds(&format!("Tab and {key:?}"), || {
        all.iter().all(|(_d, s)| !started(s))
    });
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
fn with_the_preference_enter_alone_starts_nothing() {
    let (_d, s, mut h) = waiting_check();
    keyboard_start(&s);
    h.run_plan();
    let title = title_of(&h);
    // Enter and Escape on their own do nothing to the card.
    for key in [Key::Enter, Key::Escape, Key::Space] {
        h.key_press(key);
        h.run_plan();
        reopen(&mut h, &title);
        assert!(waiting(&s), "{key:?}");
    }
    keeps_waiting(&s, "Enter, Escape and Space");
    assert!(app(&h).ui.toasts.is_empty(), "{:?}", app(&h).ui.toasts);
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
    keeps_waiting(&s, "Enter after the quiet Tabs");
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
        assert!(tabs < 60, "Tab never reaches the start button");
        one_frame(h, &[Key::Tab]);
        h.run_plan();
        tabs += 1;
    }
    tabs
}

#[test]
fn with_the_preference_a_held_enter_after_tab_does_not_start() {
    let (_d, s, mut h, clock) = waiting_check_clock();
    keyboard_start(&s);
    let title = title_of(&h);
    h.run_plan();
    let tabs = tab_to_start(&mut h);
    // The card shows again while a key is still held, so it is not armed:
    // no key press counts on its start button yet.
    press(&mut h, start_check::NOT_NOW);
    h.run_plan();
    h.input_mut()
        .events
        .push(key_event(Key::A, true, false, Modifiers::NONE));
    h.step();
    press(&mut h, start_check::OPEN_AGAIN);
    h.run_plan();
    past_quiet(&mut h, &clock);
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
    keeps_waiting(&s, "a held Enter");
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
    keeps_waiting(&s, "an arrow and Enter");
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
    keeps_waiting(&s, "Shift+Tab and Enter");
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
    keeps_waiting(&s, "focus and Enter");
}

#[test]
fn a_rebuilt_check_drops_the_start_buttons_focus() {
    let mut h = alone(
        StartCheck::new(
            JobId(7),
            check(
                CheckReason::Start,
                ToolLine::Blade {
                    setting: Some("3".into()),
                    name: None,
                },
            ),
            None,
        ),
        true,
    );
    let mut tabs = 0;
    while !h
        .get_by_role_and_label(Role::Button, "Start cutting")
        .accesskit_node()
        .is_focused()
    {
        assert!(tabs < 10);
        h.key_press(Key::Tab);
        h.run(); // run: the card alone, no workers to wait for
        tabs += 1;
    }
    // The card is rebuilt for the next step, and Enter comes in the same
    // frame: the focus belonged to the old check.
    let mut next = check(
        CheckReason::NextStep,
        ToolLine::Blade {
            setting: Some("3".into()),
            name: None,
        },
    );
    next.step_index = 1;
    next.step_count = 2;
    h.state_mut().sc.cards[0] = StartCheck::new(JobId(7), next, None);
    for pressed in [true, false] {
        h.input_mut()
            .events
            .push(key_event(Key::Enter, pressed, false, Modifiers::NONE));
    }
    h.step();
    assert!(
        !h.state().answers.contains(&CardAnswer::Start),
        "{:?}",
        h.state().answers
    );
    // And it does not keep it for a later key, past the new card's quiet
    // moment.
    h.state_mut().answers.clear();
    h.run(); // run: the card alone, no workers to wait for
    h.state_mut().now += start_check::QUIET + Duration::from_millis(1);
    h.run(); // run: the card alone, no workers to wait for
    h.key_press(Key::Space);
    h.run(); // run: the card alone, no workers to wait for
    assert!(
        !h.state().answers.contains(&CardAnswer::Start),
        "{:?}",
        h.state().answers
    );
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
    to_jobs(&mut h);
    let open = first_check(&h);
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
    to_jobs(&mut h);
    let open = first_check(&h);
    assert!(open.values.ends_with(" (force ladder)"), "{}", open.values);
    assert!(!open.values.contains("set by hand"), "{}", open.values);
    let shown = open.values.split_once(": ").unwrap().1.to_string();
    h.get_by_label(&shown);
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
pub(crate) fn recall_check() -> (tempfile::TempDir, SharedSession, AppHarness, Clock) {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    test_machine(&s);
    set_step(&s, json!({ "speed": 3, "force": 18, "passes": 1 }));
    good_cut(dir.path(), "good", "test-machine", 14, 1, json!({}));
    let (h, clock) = sent(&dir, &s, "Send to Workbench test");
    (dir, s, h, clock)
}

/// A window on Prepare; the Send button `send` clicked, then Jobs with
/// the card past its quiet moment.
fn sent(dir: &tempfile::TempDir, s: &SharedSession, send: &str) -> (AppHarness, Clock) {
    let (mut h, clock) = harness_with_clock(dir, s.clone());
    h.ctx
        .global_style_mut(|st| st.interaction.tooltip_delay = 0.0);
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    h.run_plan();
    h.get_by_role_and_label(Role::Button, send).click();
    h.run_plan();
    off_cut(&mut h);
    past_quiet(&mut h, &clock);
    (h, clock)
}

/// On to Jobs, where the card shows: the Plan panel of Prepare names the
/// same difference, and the tests read the card's.
fn off_cut(h: &mut AppHarness) {
    to_jobs(h);
}

fn open_job(h: &AppHarness) -> JobId {
    app(h).ui.start_check.cards.first().expect("a card").job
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

/// The start check goes by the machine, too: a good cut of another one with
/// the same preset is not compared.
#[test]
fn the_check_compares_with_a_cut_of_this_machine() {
    for here in [true, false] {
        let dir = tempfile::tempdir().unwrap();
        let s = session(&dir);
        import_square(&s);
        let own = test_machine(&s);
        let other = common::held::add_machine(&s, "test-machine", "Other test", None);
        let doc = s.lock().unwrap().doc().id();
        s.lock().unwrap().pick_machine(doc, Some(own.clone()));
        set_step(&s, json!({ "speed": 3, "force": 18, "passes": 1 }));
        let extra = json!({ "machine_id": if here { own.0 } else { other.0 } });
        good_cut(dir.path(), "good", "test-machine", 14, 1, extra);
        let (h, _clock) = sent(&dir, &s, "Send to Workbench test");
        open_job(&h);
        let shown = h.query_by_label("Force 18 (last good: 14)").is_some();
        assert_eq!(shown, here);
    }
}

#[test]
fn the_recall_texts_are_plain() {
    assert_eq!(recall::HEADING, "Different from your last good cut");
    assert_eq!(
        recall::HEADING_CARD,
        "Compares these values with your newest cut of this material on this machine that you rated Worked.\nA kiss cut is compared with a kiss cut and a through cut with a through cut. It is only a hint: what you set now is what gets cut."
    );
    assert_eq!(recall::USE, "Use those");
    assert_eq!(
        recall::USE_CARD,
        "Puts the force, speed, passes and blade depth of your last good cut back on this step, as one change you can undo.\nHandy when something changed by accident, or when you want what worked last time."
    );
    assert_eq!(
        recall::USE_CHECK_CARD,
        "Puts the values of your last good cut back on the design and sends it again. Nothing is cut until you start it.\nThese are force, speed, passes and blade depth, as one change you can undo. This card goes, and a new one shows once the job, now at the end of this machine's line, has its turn."
    );
    assert_eq!(
        recall::USE_CHECK_CARD_HPGL,
        "Puts the passes and the blade depth of the last good cut back on the design and sends it again.\nIt is one step you can undo. Force and speed stay with the cutter."
    );
    assert_eq!(
        recall::ONE_OFF_WHY,
        "This job has only part of the design. Change the values in the Plan panel, then send that part again."
    );
    assert_eq!(
        recall::RUNNING_WHY,
        "A job of this document is running. Change the values once it is done."
    );
    assert_eq!(
        recall::AGENT_JOB_WHY,
        "An agent sent this job. Change the values in the Plan panel and send again, or ask the agent to."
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
        "The design changed after Send, so this job no longer matches it. Change the values in the Plan panel and send again."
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
    assert!(app(&h).ui.start_check.cards[0].recall.is_empty());
}

#[test]
fn the_line_card_names_the_job_and_day() {
    let (_dir, _s, mut h, _clock) = recall_check();
    let r = app(&h).ui.start_check.cards[0].recall[0].clone();
    let card = recall::card(&r);
    assert!(card.starts_with("Last good cut: \"Fox\" on "), "{card}");
    assert!(card.ends_with(", rated Worked."), "{card}");
    assert!(card.contains(" Dec 2026"), "{card}");
    assert!(!card.contains("blade sits"), "{card}");
    assert!(card_says(&mut h, "Force 18 (last good: 14)", &card));
}

#[test]
fn use_those_sends_again_with_the_last_good_values() {
    let (_dir, s, mut h, clock) = recall_check();
    let old = open_job(&h);
    // Back in Jobs the card is quiet again: a press that begins now does
    // not count when it ends later.
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    h.run_plan();
    to_jobs(&mut h);
    h.get_by_role_and_label(Role::Button, recall::USE)
        .scroll_to_me();
    h.run_plan();
    let at = h.get_by_role_and_label(Role::Button, recall::USE).rect();
    assert!(app(&h).ui.start_check.quiet(old, *clock.lock().unwrap()));
    h.drag_at(at.center());
    h.step();
    *clock.lock().unwrap() += start_check::QUIET + Duration::from_millis(1);
    h.drop_at(at.center());
    h.run_plan();
    assert_eq!(jobs(&s).len(), 1, "it sent again");
    press(&mut h, recall::USE);
    h.run_plan();
    step_until(&mut h, "the new check", |h| {
        app(h)
            .ui
            .start_check
            .cards
            .first()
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
    assert!(!use_disabled(&h));
    // The design changes while the card shows.
    import_square(&s);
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
    let (mut h, clock) = harness_with_clock(&dir, s.clone());
    h.ctx
        .global_style_mut(|st| st.interaction.tooltip_delay = 0.0);
    to_jobs(&mut h);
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
        let mut second = flatcraft_core::document::Step::new(
            flatcraft_core::document::StepId(2),
            "Second",
            material,
        );
        // Not the force of the good cut.
        second.force = Some(18);
        job.steps.push(second);
        common::square_in_step(&mut g, 2);
    }
    set_step(&s, json!({ "speed": 3, "passes": 1 }));
    good_cut(dir.path(), "good", "test-machine", 14, 1, json!({}));
    let (mut h, clock) = sent(&dir, &s, "Send to Workbench test");
    press(&mut h, "Start cutting");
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
        let r = app(&h).ui.start_check.cards[0].recall[0].clone();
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
    let open = &app(&h).ui.start_check.cards[0];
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
    let (mut h, clock) = harness_with_clock(&dir, s.clone());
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
    press(&mut h, recall::USE);
    h.run_plan();
    step_until(&mut h, "the new check", |h| {
        app(h)
            .ui
            .start_check
            .cards
            .first()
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
    let (mut h, _clock) = harness_with_clock(&dir, s.clone());
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    h.run_plan();
    h.get_by_role_and_label(Role::Button, "Send to Workbench test")
        .click();
    h.run_plan();
    off_cut(&mut h);
    let old = open_job(&h);
    press(&mut h, recall::USE);
    h.run_plan();
    assert_eq!(open_job(&h), old, "the same check");
    stays_waiting(&s, old, "a click on Use those");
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
        "Nothing here can go back on the design. The difference is the speed in the machine's preset: change Speed (VS) in Machines, under Presets."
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
    // Only the notice of the wait itself (the window is on Home).
    let said: Vec<_> = app(&h)
        .ui
        .toasts
        .iter()
        .filter(|t| t.action != Some(flatcraft::ui::toasts::ToastAction::ShowJob(id)))
        .collect();
    assert!(said.is_empty(), "{said:?}");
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
    press(&mut h, "Start cutting");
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
    let here = {
        let g = session(&dir);
        let g = g.lock().unwrap();
        g.cuts_of(&g.profiles.plotter("test-machine").unwrap(), None)
            .unwrap()
    };
    let blade = |b: &str| b.to_string();
    let recalls = flatcraft_engine::recall::recall(&log, &here, &[now], &blade);
    assert_eq!(recalls.len(), 1);
    let mut c = check(
        CheckReason::Start,
        ToolLine::Blade {
            setting: None,
            name: None,
        },
    );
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

/// Send from Prepare: the job waits at its card in Jobs, and the Plan
/// panel's own "Use those" (which sends nothing) is out of reach while it
/// waits: dimmed with where to press it, and a click does nothing.
#[test]
fn the_cut_panels_use_those_waits_while_a_card_waits_in_jobs() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    test_machine(&s);
    set_step(&s, json!({ "speed": 3, "force": 18, "passes": 1 }));
    good_cut(dir.path(), "good", "test-machine", 14, 1, json!({}));
    let (mut h, _clock) = harness_with_clock(&dir, s.clone());
    h.ctx
        .global_style_mut(|st| st.interaction.tooltip_delay = 0.0);
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    h.run_plan();
    // Only the panel shows it before Send.
    assert!(!use_disabled(&h));
    h.get_by_role_and_label(Role::Button, "Send to Workbench test")
        .click();
    h.run_plan();
    step_until(&mut h, "the card", |h| {
        !app(h).ui.start_check.cards.is_empty()
    });
    h.run_plan();
    let old = open_job(&h);
    let count = jobs(&s).len();
    assert!(use_disabled(&h));
    assert!(card_says(&mut h, recall::USE, recall::WAITING_CHECK_WHY));
    press(&mut h, recall::USE);
    h.run_plan();
    assert_eq!(step_force(&s), 18, "the values stay");
    assert_eq!(jobs(&s).len(), count, "no new job");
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
    let (mut h, clock) = harness_with_clock(&dir, s.clone());
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    let before = commands_of(&mut h, 3);
    assert!(titles(&before).is_empty(), "nothing waits: {before:?}");
    h.get_by_role_and_label(Role::Button, "Send to Workbench test")
        .click();
    let sent = commands_until(&mut h, "the start check", |h| {
        !app(h).ui.start_check.cards.is_empty()
    });
    assert_eq!(titles(&sent), ["Waiting: FlatCraft"], "{sent:?}");
    assert_eq!(asks(&sent), 0, "the window has the focus");
    app_mut(&mut h).ui.workspace = Workspace::Jobs;
    h.run_plan();
    past_quiet(&mut h, &clock);
    press(&mut h, "Start cutting");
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
    let long = "A folder with a rather long name for all the projects";
    let deep = dir
        .path()
        .join(long)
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
    common::cards::long_name(&h.ctx, long);
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    h.run_plan();
    h.get_by_role_and_label(Role::Button, "Send to Workbench test")
        .click();
    h.run_plan();
    off_cut(&mut h);
    past_quiet(&mut h, &clock);
    (dir, s, h)
}

/// With the save area, the recall card and a long folder the card fits
/// the smallest window: the Jobs panel shows it, and its title, its lines
/// and Start cutting scroll into view.
#[test]
fn the_start_check_fits_the_smallest_window() {
    let (_d, _s, mut h) = crowded_check([1000.0, flatcraft::ui::MIN_WINDOW[1]]);
    let screen = h.ctx.content_rect();
    assert!(
        h.query_by_label(recall::HEADING).is_some(),
        "the recall card"
    );
    assert!(
        h.query_by_label(save_offer::TICK_KNIFE).is_some(),
        "the save area"
    );
    // The Jobs panel shows the card at this width, and its lines and
    // buttons scroll into view one after another.
    for (role, label) in [
        (Role::CheckBox, "Blade"),
        (Role::Button, "Start cutting"),
        (Role::Button, start_check::NOT_NOW),
    ] {
        h.get_by_role_and_label(role, label).scroll_to_me();
        h.run_plan();
        let r = h.get_by_role_and_label(role, label).rect();
        assert!(screen.contains_rect(r), "{label}: {r:?} in {screen:?}");
    }
    h.get_by_label_contains("on Workbench test?").scroll_to_me();
    h.run_plan();
    let title = h.get_by_label_contains("on Workbench test?").rect();
    assert!(screen.contains_rect(title), "{title:?} in {screen:?}");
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

/// A card folded with "Not now" names the job in its title the way the
/// open card does: the tab's name of a design without a file.
#[test]
fn not_now_names_the_tab_of_a_design_without_a_file() {
    let (_d, s, mut h) = waiting_check();
    assert_eq!(jobs(&s)[0].name, "flatcraft-job");
    press(&mut h, start_check::NOT_NOW);
    h.run_plan();
    h.get_by_label("Start \"Untitled 1\" on Workbench test?");
    assert!(h.query_by_label_contains("flatcraft-job").is_none());
}

// ------------------------------------------------- the card in Jobs

use flatcraft::ui::jobs::tree::RowKey;
use flatcraft::ui::jobs::{Pick, bar, panel};
use flatcraft::ui::rails::SidePanel;

/// A square and two test machines, "Workbench test" (the document's) and
/// "Workbench test 2"; the person sent the design to each, and both jobs
/// wait at their start check. The window stays in Prepare.
fn two_waits(
    offer_save: bool,
) -> (
    tempfile::TempDir,
    SharedSession,
    AppHarness,
    Clock,
    [JobId; 2],
) {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let first = test_machine(&s);
    let second = common::jobs::second_test_machine(&s);
    // With "Offer to save" the first step's check of a design without a
    // file has the save area.
    s.lock()
        .unwrap()
        .update_prefs(|p| p.offer_save = offer_save)
        .unwrap();
    let (mut h, clock) = harness_with_clock(&dir, s.clone());
    h.ctx
        .global_style_mut(|st| st.interaction.tooltip_delay = 0.0);
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    h.run_plan();
    let send = |m: &flatcraft_engine::machines::MachineId| {
        let s2 = s.clone();
        let m = m.0.clone();
        let r = std::thread::spawn(move || {
            flatcraft_engine::unlocked::execute(
                &s2,
                "job.send",
                json!({ "machine_id": m }),
                Origin::User,
            )
        })
        .join()
        .unwrap()
        .unwrap();
        JobId(r["job_id"].as_u64().unwrap())
    };
    let ids = [send(&first), send(&second)];
    step_until(&mut h, "both cards", |h| {
        app(h).ui.start_check.waiting() == 2
    });
    (dir, s, h, clock, ids)
}

/// True while job `id` waits at the check of its first start.
fn waits_at_start(s: &SharedSession, id: JobId) -> bool {
    let runner = s.lock().unwrap().jobs.clone();
    matches!(runner.get(id).map(|j| j.state),
        Some(JobState::Waiting(c)) if c.reason == CheckReason::Start)
}

/// The title of the card of job `id`.
fn card_title(h: &AppHarness, id: JobId) -> String {
    app(h).ui.start_check.card(id).expect("a card").title()
}

#[test]
fn the_check_shows_as_a_card_under_its_step() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    test_machine(&s);
    let (mut h, _clock) = harness_with_clock(&dir, s.clone());
    common::jobs::send_to(&mut h, "Workbench test");
    step_until(&mut h, "the job waits", |_| waiting(&s));
    for _ in 0..3 {
        h.step();
    }
    // No dialog, no switch: the job waits for the person to come to Jobs.
    assert!(!flatcraft::ui::modal_open(app(&h)));
    assert_eq!(app(&h).ui.workspace, Workspace::Prepare);
    let title = "Start \"Untitled 1\" on Workbench test?";
    assert!(h.query_by_label(title).is_none());
    app_mut(&mut h).ui.workspace = Workspace::Jobs;
    h.run_plan();
    // In Jobs: the card's lines under the step the job waits at.
    let step = app(&h).ui.jobs.rows[0].steps[0].clone();
    let row = h
        .get_by_role_and_label(Role::ListItem, &panel::step_name(&step))
        .rect();
    let head = h.get_by_label(title).rect();
    let lead = h.get_by_label(start_check::LEAD).rect();
    let start = h
        .get_by_role_and_label(Role::Button, "Start cutting")
        .rect();
    assert!(row.bottom() <= head.top(), "{row:?} above {head:?}");
    assert!(head.bottom() <= lead.top());
    assert!(lead.bottom() <= start.top());
    // Indented under the step, inside the panel.
    assert!(head.left() > row.left(), "{head:?} {row:?}");
    h.get_by_role_and_label(Role::CheckBox, "Machine");
    h.get_by_role_and_label(Role::Button, start_check::NOT_NOW);
    assert!(!flatcraft::ui::modal_open(app(&h)));
}

#[test]
fn two_waits_show_two_open_cards_and_start_acts_on_the_picked_one() {
    let (_d, s, mut h, clock, [first, second]) = two_waits(false);
    app_mut(&mut h).ui.workspace = Workspace::Jobs;
    h.run_plan();
    // Both rows open, both cards drawn.
    // (The picked one's title also stands over its buttons at the foot.)
    for id in [first, second] {
        assert!(h.query_all_by_label(&card_title(&h, id)).count() > 0);
    }
    assert_eq!(
        h.query_all_by_role_and_label(Role::Button, "Start cutting")
            .count(),
        2
    );
    // Pick the second job's waiting step; the bar's Start starts it.
    app_mut(&mut h).ui.jobs.picked = Some(Pick::new(RowKey::Job(second), Some(0)));
    past_quiet(&mut h, &clock);
    h.get_by_role_and_label(Role::Button, bar::START).click();
    h.run_plan();
    step_until(&mut h, "the second job starts", |_| {
        !waits_at_start(&s, second)
    });
    stays_waiting(&s, first, "the card not picked");
    assert!(app(&h).ui.start_check.card(first).is_some());
    let runner = s.lock().unwrap().jobs.clone();
    for j in runner.jobs() {
        runner.stop(j.id);
    }
}

#[test]
fn the_bar_start_follows_the_cards_guard() {
    let (_d, s, mut h, clock, [first, _second]) = two_waits(false);
    app_mut(&mut h).ui.jobs.picked = Some(Pick::new(RowKey::Job(first), Some(0)));
    app_mut(&mut h).ui.workspace = Workspace::Jobs;
    h.run_plan();
    // In the card's quiet moment the bar's Start does nothing either.
    h.get_by_role_and_label(Role::Button, bar::START).click();
    h.run_plan();
    stays_waiting(&s, first, "in the quiet moment");
    // Nor does a press that began in it and ends after it.
    let start = h.get_by_role_and_label(Role::Button, bar::START).rect();
    let start = start.center();
    h.drag_at(start);
    h.step();
    *clock.lock().unwrap() += start_check::QUIET + Duration::from_millis(1);
    h.drop_at(start);
    h.step();
    stays_waiting(&s, first, "a press begun in the quiet moment");
    past_quiet(&mut h, &clock);
    // Folded, the card says why Start waits.
    let open = h.query_all_by_role_and_label(Role::Button, start_check::NOT_NOW);
    let not_now = open
        .min_by(|a, b| a.rect().top().total_cmp(&b.rect().top()))
        .unwrap()
        .rect()
        .center();
    common::click_at(&mut h, not_now);
    h.run_plan();
    assert!(app(&h).ui.start_check.folded(first));
    assert!(
        h.get_by_role_and_label(Role::Button, bar::START)
            .accesskit_node()
            .is_disabled()
    );
    assert!(card_says(&mut h, bar::START, bar::FOLDED));
    // Tab never reaches the bar's Start, with the preference on too.
    keyboard_start(&s);
    app_mut(&mut h).ui.start_check.show(first);
    h.run_plan();
    past_quiet(&mut h, &clock);
    for _ in 0..40 {
        one_frame(&mut h, &[Key::Tab]);
        assert!(
            !h.get_by_role_and_label(Role::Button, bar::START)
                .accesskit_node()
                .is_focused()
        );
    }
    stays_waiting(&s, first, "40 Tabs");
    for text in [bar::FOLDED, bar::NO_CARD, start_check::SIM_HOLD] {
        assert!(!text.contains('\u{2014}'), "{text}");
    }
}

#[test]
fn typing_in_one_card_starts_nothing() {
    let (_d, s, mut h, clock, [first, second]) = two_waits(true);
    app_mut(&mut h).ui.workspace = Workspace::Jobs;
    h.run_plan();
    past_quiet(&mut h, &clock);
    // An untitled design: each card has the save area's name field.
    let fields: Vec<_> = h
        .query_all_by_label(flatcraft::ui::save_offer::NAME)
        .map(|n| n.rect())
        .collect();
    assert_eq!(fields.len(), 2, "{fields:?}");
    common::click_at(&mut h, fields[0].center());
    h.run_plan();
    h.input_mut().events.push(egui::Event::Text("x".into()));
    h.run_plan();
    h.key_press(Key::Enter);
    h.run_plan();
    h.key_press(Key::Tab);
    h.run_plan();
    h.key_press(Key::Enter);
    h.run_plan();
    one_frame(&mut h, &[Key::Tab, Key::Enter]);
    h.run_plan();
    one_frame(&mut h, &[Key::Tab, Key::Space]);
    h.run_plan();
    holds("typing", || {
        waits_at_start(&s, first) && waits_at_start(&s, second)
    });
}

#[test]
fn a_card_first_seen_is_quiet_for_its_first_moment() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    test_machine(&s);
    let (mut h, clock) = harness_with_clock(&dir, s.clone());
    // The wait begins in Prepare, and 2 s pass there.
    common::jobs::send_to(&mut h, "Workbench test");
    step_until(&mut h, "the job waits", |_| waiting(&s));
    *clock.lock().unwrap() += Duration::from_secs(2);
    h.run_plan();
    // In the frame the person switches to Jobs, a click on Start does
    // nothing.
    app_mut(&mut h).ui.workspace = Workspace::Jobs;
    h.run_plan();
    let job = app(&h).ui.start_check.cards[0].job;
    assert!(app(&h).ui.start_check.quiet(job, *clock.lock().unwrap()));
    press(&mut h, "Start cutting");
    h.run_plan();
    keeps_waiting(&s, "the first moment in Jobs");
    past_quiet(&mut h, &clock);
    press(&mut h, "Start cutting");
    h.run_plan();
    step_until(&mut h, "the job left its check", |_| !waiting(&s));
    let runner = s.lock().unwrap().jobs.clone();
    for j in runner.jobs() {
        runner.stop(j.id);
    }
}

#[test]
fn enter_alone_starts_nothing() {
    let (_d, s, mut h) = waiting_check();
    let title = title_of(&h);
    for key in [Key::Enter, Key::Space, Key::Escape, Key::Enter] {
        h.key_press(key);
        h.run_plan();
        reopen(&mut h, &title);
        assert!(waiting(&s), "{key:?}");
    }
    keeps_waiting(&s, "Enter, Space and Escape");
    assert!(
        !app(&h)
            .ui
            .start_check
            .folded(app(&h).ui.start_check.cards[0].job)
    );
}

#[test]
fn with_the_preference_tab_reaches_only_the_picked_cards_start() {
    // Tall enough for both cards with their buttons, then with the picked
    // one's at the foot of the panel.
    for tall in [true, false] {
        let (_d, s, mut h, clock, [first, second]) = two_waits(false);
        if tall {
            h.set_size(egui::vec2(1400.0, 2400.0));
        }
        keyboard_start(&s);
        app_mut(&mut h).ui.jobs.picked = Some(Pick::new(RowKey::Job(first), Some(0)));
        app_mut(&mut h).ui.workspace = Workspace::Jobs;
        h.run_plan();
        past_quiet(&mut h, &clock);
        // The start button of the card a focused button belongs to: the
        // card whose title is the nearest above it.
        let owner = |h: &AppHarness, at: egui::Rect| {
            [first, second]
                .into_iter()
                .filter_map(|id| {
                    let top = h.get_by_label(&card_title(h, id)).rect().top();
                    (top < at.top()).then_some((id, top))
                })
                .max_by(|a, b| a.1.total_cmp(&b.1))
                .map(|(id, _)| id)
        };
        let at_foot = |h: &AppHarness, at: egui::Rect| {
            let bottom = h.ctx.content_rect().bottom();
            (0.0..20.0).contains(&(bottom - at.bottom()))
        };
        let mut reached = false;
        for _ in 0..60 {
            one_frame(&mut h, &[Key::Tab]);
            let focused: Vec<_> = h
                .query_all_by_role_and_label(Role::Button, "Start cutting")
                .filter(|n| n.accesskit_node().is_focused())
                .map(|n| n.rect())
                .collect();
            for r in focused {
                let mine = match tall {
                    true => owner(&h, r) == Some(first),
                    false => at_foot(&h, r),
                };
                assert!(mine, "Tab reached the other card, tall: {tall}");
                reached = true;
            }
        }
        assert!(reached, "Tab never reaches the picked card's Start");
        holds("60 Tabs", || {
            waits_at_start(&s, first) && waits_at_start(&s, second)
        });
    }
}

#[test]
fn the_jobs_panel_shows_while_a_card_waits_at_any_width() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    test_machine(&s);
    let clock: Clock = Arc::new(Mutex::new(Instant::now()));
    let c = clock.clone();
    let mut h = common::harness_sized(&dir, s.clone(), [1000.0, 760.0], 8, move |a| {
        a.with_clock(move || *c.lock().unwrap())
    });
    // Folded by hand, and below the width it folds at anyway.
    app_mut(&mut h)
        .ui
        .prepare
        .panels
        .set_collapsed(SidePanel::Jobs, true);
    app_mut(&mut h).ui.workspace = Workspace::Jobs;
    h.run_plan();
    assert!(app(&h).ui.prepare.panels.collapsed(SidePanel::Jobs));
    common::jobs::send_to(&mut h, "Workbench test");
    to_jobs(&mut h);
    assert!(!app(&h).ui.prepare.panels.collapsed(SidePanel::Jobs));
    h.get_by_label(start_check::LEAD);
    // Folded with Not now, the card still waits: the panel stays.
    past_quiet(&mut h, &clock);
    press(&mut h, start_check::NOT_NOW);
    h.run_plan();
    assert!(!app(&h).ui.prepare.panels.collapsed(SidePanel::Jobs));
    // Once nothing waits, the person's choice holds again.
    let runner = s.lock().unwrap().jobs.clone();
    for j in runner.jobs() {
        runner.cancel(j.id);
    }
    step_until(&mut h, "the panel folds again", |h| {
        app(h).ui.prepare.panels.collapsed(SidePanel::Jobs)
    });
}

#[test]
fn an_agent_start_leaves_no_stale_click_for_the_next_step() {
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
            "Draw",
            material,
        ));
        common::square_in_step(&mut g, 2);
        g.update_prefs(|p| p.allow_agent_cuts = true).unwrap();
    }
    let (mut h, clock) = harness_with_clock(&dir, s.clone());
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    h.run_plan();
    h.get_by_role_and_label(Role::Button, "Send to Workbench test")
        .click();
    h.run_plan();
    to_jobs(&mut h);
    past_quiet(&mut h, &clock);
    let job = open_job(&h);
    // The person's pointer rests on Start cutting.
    let at = h
        .get_by_role_and_label(Role::Button, "Start cutting")
        .rect()
        .center();
    h.hover_at(at);
    h.run_plan();
    // The agent starts the job; step 1 ends at once and step 2 waits.
    let s2 = s.clone();
    std::thread::spawn(move || {
        flatcraft_engine::unlocked::execute(
            &s2,
            "jobs.start",
            json!({ "id": job.0 }),
            Origin::Agent,
        )
    })
    .join()
    .unwrap()
    .unwrap();
    let runner = s.lock().unwrap().jobs.clone();
    let at_step_2 = || {
        matches!(runner.get(job).map(|j| j.state),
            Some(JobState::Waiting(c)) if c.reason == CheckReason::NextStep)
    };
    step_until(&mut h, "step 2 waits", |_| at_step_2());
    // The next frame's click where Start was does not start step 2.
    common::click_at(&mut h, at);
    h.run_plan();
    assert!(at_step_2(), "step 2 did not start");
    // The card rebuilt for step 2 is quiet.
    h.get_by_label_contains("Step 2 of 2");
    assert!(app(&h).ui.start_check.quiet(job, *clock.lock().unwrap()));
    runner.stop(job);
}

/// A press and a release at `at` in one frame: a click the window sees in
/// the very frame it draws.
fn click_in_one_frame(h: &mut AppHarness, at: egui::Pos2) {
    let ev = &mut h.input_mut().events;
    ev.push(egui::Event::PointerMoved(at));
    for pressed in [true, false] {
        ev.push(egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
    }
    h.step();
    h.run_plan();
}

/// The waiting job of `waiting_check_clock`, picked in Jobs, and the place
/// of the bar's Start, which is ready.
fn bar_start_ready(h: &mut AppHarness) -> (JobId, egui::Pos2) {
    let job = app(h).ui.start_check.cards[0].job;
    app_mut(h).ui.jobs.picked = Some(Pick::new(RowKey::Job(job), Some(0)));
    h.run_plan();
    let start = h.get_by_role_and_label(Role::Button, bar::START);
    assert!(
        !start.accesskit_node().is_disabled(),
        "the bar's Start is ready"
    );
    (job, start.rect().center())
}

/// A real click on the bar's Start in the very frame Jobs opens again
/// starts nothing, whatever stops it: this passes without the quiet check
/// too. That one is held by
/// `a_start_in_the_frame_a_card_shows_again_starts_nothing`.
#[test]
fn a_click_on_the_bar_start_in_the_first_frame_back_in_jobs_starts_nothing() {
    let (_d, s, mut h, _clock) = waiting_check_clock();
    let (job, at) = bar_start_ready(&mut h);
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    h.run_plan();
    // Back in Jobs: the card shows again, and the click of that very
    // frame on the bar's Start starts nothing.
    app_mut(&mut h).ui.workspace = Workspace::Jobs;
    click_in_one_frame(&mut h, at);
    stays_waiting(&s, job, "back in Jobs");
    s.lock().unwrap().jobs.clone().stop(job);
}

/// The same for the frame a folded card shows again. The quiet check is
/// held by `a_start_in_the_frame_a_card_shows_again_starts_nothing`.
#[test]
fn a_click_on_the_bar_start_in_the_frame_a_folded_card_shows_again_starts_nothing() {
    let (_d, s, mut h, clock) = waiting_check_clock();
    let (job, at) = bar_start_ready(&mut h);
    press(&mut h, start_check::NOT_NOW);
    h.run_plan();
    assert!(app(&h).ui.start_check.folded(job));
    past_quiet(&mut h, &clock);
    // Shown again: the click of that very frame starts nothing.
    app_mut(&mut h).ui.start_check.show(job);
    click_in_one_frame(&mut h, at);
    assert!(!app(&h).ui.start_check.folded(job));
    stays_waiting(&s, job, "shown again");
    s.lock().unwrap().jobs.clone().stop(job);
}

/// The bar's Start reaches the cards as an answer after the frame. One
/// that comes in the frame a card shows again (back in Jobs, or shown
/// again after Not now) is dropped: the card is quiet then.
#[test]
fn a_start_in_the_frame_a_card_shows_again_starts_nothing() {
    for again in ["back in Jobs", "shown again"] {
        let (_d, s, mut h, clock) = waiting_check_clock();
        let card = &app(&h).ui.start_check.cards[0];
        let (job, key) = (card.job, card.key());
        if again == "back in Jobs" {
            app_mut(&mut h).ui.workspace = Workspace::Prepare;
            h.run_plan();
            app_mut(&mut h).ui.workspace = Workspace::Jobs;
        } else {
            press(&mut h, start_check::NOT_NOW);
            h.run_plan();
            past_quiet(&mut h, &clock);
            app_mut(&mut h).ui.start_check.show(job);
        }
        app_mut(&mut h).ui.start_check.start_from_bar(key);
        h.step();
        h.run_plan();
        stays_waiting(&s, job, again);
        // Past its quiet moment the same Start starts it.
        past_quiet(&mut h, &clock);
        app_mut(&mut h).ui.start_check.start_from_bar(key);
        h.run_plan();
        // The runner's own thread takes the start, so wait for it.
        step_until(&mut h, &format!("{again}: then it starts"), |_| {
            !waits_at_start(&s, job)
        });
        s.lock().unwrap().jobs.clone().stop(job);
    }
}

// ------------------------------------------- a job on a changed machine

/// What changed stands above what the person does, whatever the check is
/// for, and its start button never reads like a plain start.
#[test]
fn what_changed_stands_first_on_every_kind_of_check() {
    let mut wrong = Vec::new();
    let blade = || ToolLine::Blade {
        setting: Some("3".into()),
        name: None,
    };
    for (what, reason, tool) in [
        ("start", CheckReason::Start, blade()),
        ("next step", CheckReason::NextStep, blade()),
        ("resume", CheckReason::Resume, blade()),
        (
            "after a failure",
            CheckReason::AfterFailure("Jam.".into()),
            blade(),
        ),
        ("pen", CheckReason::Start, ToolLine::Pen { name: None }),
    ] {
        let mut c = check(reason, tool);
        c.hand_actions = vec!["Load the mat again.".into()];
        c.changed_since = vec!["The mat was calibrated again.".into(), "Off.".into()];
        let plain = start_check::start_label(&check(c.reason.clone(), c.tool.clone()));
        let mut h = dialog(c);
        let changed = h.query_by_label(start_check::CHANGED).map(|n| n.rect());
        let todo = h.get_by_label(start_check::DO_THIS_NOW).rect();
        if changed.is_none_or(|r| r.bottom() > todo.top()) {
            wrong.push(format!("{what}: {changed:?}, then {todo:?}"));
        }
        if h.query_by_role_and_label(Role::Button, &plain).is_some() {
            wrong.push(format!("{what}: {plain}"));
        }
        for (button, answer) in [
            (start_check::USE_INSTEAD, CardAnswer::UseSettings),
            (start_check::AS_THEN, CardAnswer::Start),
        ] {
            match h.query_by_role_and_label(Role::Button, button) {
                None => wrong.push(format!("{what}: no {button}")),
                Some(b) => {
                    b.click();
                    h.run(); // run: the card alone, no workers to wait for
                    let answers = std::mem::take(&mut h.state_mut().answers);
                    if answers != [answer] {
                        wrong.push(format!("{what}: {button} is {answers:?}"));
                    }
                }
            }
        }
    }
    for text in [
        start_check::CHANGED,
        start_check::CHANGED_CARD,
        start_check::AS_THEN,
        start_check::AS_THEN_CARD,
        start_check::USE_INSTEAD,
        start_check::USE_INSTEAD_CARD,
        start_check::USE_LATE_WHY,
        bar::CHANGED_BAR,
    ] {
        assert!(!text.contains('\u{2014}'), "{text}");
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// The picture of a job run again comes from a file anybody can edit.
#[test]
fn a_picture_over_the_limits_is_not_drawn() {
    let png = |side: u32| {
        let p = tiny_skia::Pixmap::new(side, side).unwrap();
        p.encode_png().unwrap()
    };
    // In the card's first frames, decoded or not.
    let shows = |png: Vec<u8>| {
        let c = check(CheckReason::Start, ToolLine::Pen { name: None });
        let h = dialog_of(StartCheck::new(JobId(7), c, Some(Arc::new(png))));
        h.query_by_role_and_label(Role::Image, start_check::DRAWING_NAME)
            .is_some()
    };
    assert!(shows(png(320)));
    assert!(!shows(png(2049)));
    let mut long = png(320);
    long.resize(8 * 1024 * 1024 + 1, 0);
    assert!(!shows(long));
    assert!(!shows(
        b"no picture at all, but a long line of text".to_vec()
    ));
}

/// The Blade or Pen line names the tool of the machine, also when nothing
/// has to be changed, and adds no button.
#[test]
fn the_check_line_names_the_tool() {
    let blade = |setting: Option<&str>, name: Option<&str>| ToolLine::Blade {
        setting: setting.map(str::to_string),
        name: name.map(str::to_string),
    };
    let buttons = |h: &DialogHarness| h.query_all_by_role(Role::Button).count();
    let plain = dialog(check(CheckReason::Start, blade(Some("3"), None)));
    plain.get_by_label("Set to 3");
    plain.get_by_label(start_check::BLADE_SUB);

    let h = dialog(check(
        CheckReason::Start,
        blade(Some("3"), Some("Ratchet blade")),
    ));
    h.get_by_label("Ratchet blade, set to 3");
    h.get_by_label(start_check::BLADE_SUB);
    assert_eq!(buttons(&h), buttons(&plain));

    // A blade without a cap: its name, and no cap to turn.
    let h = dialog(check(CheckReason::Start, blade(None, Some("60° blade"))));
    h.get_by_label("60° blade");
    assert!(h.query_by_label(start_check::BLADE_SUB).is_none());
    assert!(h.query_by_label(start_check::BLADE_ANY).is_none());

    let pen = ToolLine::Pen {
        name: Some("Fineliner 0.4".into()),
    };
    let h = dialog(check(CheckReason::Start, pen));
    h.get_by_label("Put Fineliner 0.4 in the holder");
    assert!(h.query_by_label(start_check::PEN_LINE).is_none());
    let h = dialog(check(CheckReason::Start, ToolLine::Pen { name: None }));
    h.get_by_label(start_check::PEN_LINE);
}

/// What there is to say of the blade is easy to notice, in the warning
/// colour; the other lines stay quiet. It has no frame of its own and
/// stands under "Do this now", which stays the loudest.
#[test]
fn a_line_about_the_tool_is_easy_to_notice() {
    let blade = ToolLine::Blade {
        setting: None,
        name: Some("60° blade".into()),
    };
    let mut c = check(CheckReason::Start, blade);
    c.hand_actions = vec!["Take out the 45° blade and put in the 60° blade.".into()];
    let note =
        "The force of this step was set for the 45° blade, and the step cuts with the 60° blade.";
    let hidden = flatcraft_engine::jobs::check::hidden_line("Cut");
    c.info = vec![note.into(), hidden.clone()];
    c.tool_notes = 1;
    let h = dialog(c);
    // output: what the last frame painted is the state to read
    let shapes = &h.output().shapes;
    let ink = |text: &str| {
        shapes.iter().find_map(|s| match &s.shape {
            egui::Shape::Text(t) if t.galley.text() == text => {
                Some(t.galley.job.sections[0].format.color)
            }
            _ => None,
        })
    };
    let t = Tokens::dark();
    assert_eq!(ink(note), Some(t.warn_text));
    assert_eq!(ink(&hidden), Some(t.text_dim));
    let todo = h.get_by_label(start_check::DO_THIS_NOW).rect();
    assert!(todo.bottom() <= h.get_by_label(note).rect().top());
}

/// A cutter whose panel sets the force: the check says what to set there,
/// under the material, with a card.
#[test]
fn the_check_of_a_cutter_with_a_panel_says_what_to_set() {
    let (_dir, _s, mut h, _clock) = hpgl_check(1, true);
    to_jobs(&mut h);
    let line = flatcraft_engine::materials::NO_PANEL_VALUE;
    assert_eq!(first_check(&h).panel.as_deref(), Some(line));
    beside(&h, "Material", line);
    h.ctx
        .global_style_mut(|st| st.interaction.tooltip_delay = 0.0);
    // The line about the blade stands over it: it may have to scroll.
    h.get_by_label(line).scroll_to_me();
    h.run_plan();
    h.get_by_label(line).hover();
    h.run_plan();
    h.run_plan();
    h.get_by_label(&flatcraft::ui::groups::full(
        flatcraft_engine::materials::NO_PANEL_VALUE_CARD,
    ));
}

/// A blade of an HPGL cutter has no cap with numbers: no row asks to turn one.
/// With several blades the row has the name of the blade.
#[test]
fn an_hpgl_check_asks_for_no_blade_cap() {
    let (_dir, s, mut h, _clock) = hpgl_check(1, true);
    to_jobs(&mut h);
    let row = |h: &AppHarness| h.query_by_role_and_label(Role::CheckBox, "Blade").is_some();
    assert!(!row(&h));
    assert!(h.query_by_label(start_check::BLADE_SUB).is_none());
    let runner = s.lock().unwrap().jobs.clone();
    for job in runner.jobs() {
        runner.cancel(job.id);
    }
    step_until(&mut h, "the job is gone", |_| {
        runner.jobs().iter().all(|j| !j.state.is_active())
    });
    drop(h);
    {
        let mut g = s.lock().unwrap();
        let m = g
            .machines
            .for_profile("jinka-xl-pro-721")
            .unwrap()
            .id
            .clone();
        let new = flatcraft_engine::machine_tools::NewTool::Blade {
            angle_deg: 60.0,
            offset_mm: 0.38,
            numbered_cap: false,
            name: "Sixty".into(),
        };
        g.add_tool(&m, new, Some(45.0)).unwrap();
    }
    let dir = tempfile::tempdir().unwrap();
    let (mut h, _clock) = sent(&dir, &s, "Send to Jinka");
    to_jobs(&mut h);
    assert!(row(&h));
    beside(&h, "Blade", "45° blade");
    assert!(h.query_by_label(start_check::BLADE_SUB).is_none());
}

/// The card names a cut past the edge of the roll. It asks for nothing more:
/// the same ticks and the same button as without it.
#[test]
fn the_check_names_a_cut_past_the_edge_of_the_roll() {
    let note = "This goes 9 mm past the edge of the roll. The plotter starts 14 mm in from the left, so 286 mm of the 300 mm can be used.";
    let mut asked = Vec::new();
    for with in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let s = session(&dir);
        let m = common::reach::cameo(&s);
        on_a_roll(&s, 300.0, true);
        rect_at(&s, 5.0, 20.0, 290.0, 40.0);
        if with {
            plotter_at(&s, &m, [14.0, 14.8]);
        }
        let (mut h, clock) = harness_with_clock(&dir, s.clone());
        app_mut(&mut h).ui.workspace = Workspace::Prepare;
        h.run_plan();
        h.get_by_role_and_label(Role::Button, "Send to Workbench Cameo")
            .click();
        h.run_plan();
        to_jobs(&mut h);
        past_quiet(&mut h, &clock);
        assert_eq!(h.query_by_label(note).is_some(), with);
        let boxes = h.query_all_by_role(Role::CheckBox).count();
        asked.push((boxes, first_check(&h).hand_actions));
    }
    assert_eq!(asked[0], asked[1]);
}

/// The note wraps in the narrowest Jobs panel, and nothing of it is cut off.
#[test]
fn the_note_of_a_roll_fits_the_narrowest_panel() {
    use flatcraft::ui::metrics;
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let m = common::reach::cameo(&s);
    on_a_roll(&s, 300.0, true);
    rect_at(&s, 5.0, 20.0, 290.0, 40.0);
    plotter_at(&s, &m, [14.0, 14.8]);
    let machine = s.lock().unwrap().machines.get(&m).unwrap().clone();
    let g = s.lock().unwrap();
    let job = flatcraft_engine::jobs::freeze(&g, g.doc().id(), &machine, None, None).unwrap();
    let id = g.jobs.submit(job);
    let JobState::Waiting(check) = g.jobs.wait_settled(id).unwrap().state else {
        panic!("no start check");
    };
    drop(g);
    let note = check.info[0].clone();
    assert!(
        note.contains("The plotter starts 14 mm in from the left"),
        "{note}"
    );
    let mut sc = StartChecks::default();
    sc.cards.push(StartCheck::new(JobId(7), check, None));
    let w = metrics::JOBS_PANEL_MIN_W;
    let mut h = Harness::builder()
        .with_size([900.0, 900.0])
        .with_context_setup(flatcraft::ui::fonts::install)
        .build_ui_state(
            |ui, sc: &mut StartChecks| {
                ui.set_max_width(w);
                start_check::card_ui(ui, sc, JobId(7), &Tokens::dark(), false, Instant::now());
            },
            sc,
        );
    h.run(); // run: the card alone, no workers to wait for
    let r = h.get_by_label(&note).rect();
    assert!(r.right() <= w + metrics::SPACE_8, "{r:?} in {w}");
    // output: painted again in every frame.
    let shapes = &h.output().shapes;
    let galley = shapes.iter().find_map(|c| match &c.shape {
        egui::Shape::Text(t) if t.galley.text() == note => Some((t.galley.clone(), c.clip_rect)),
        _ => None,
    });
    let (galley, clip) = galley.expect("the note is painted");
    assert!(
        galley.rows.len() > 2 && !galley.elided,
        "{}",
        galley.rows.len()
    );
    assert!(clip.contains_rect(r), "{r:?} in {clip:?}");
}
