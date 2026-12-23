//! What a look with fresh eyes found before 0.4.0, across the workspaces:
//! the buttons of a start check are always on the screen, the picture
//! follows the step that waits, nothing of a machine goes without a
//! question, and no text covers, repeats or contradicts another one.

use crate::common;
use common::RunPlan as _;
use common::held::{Hold, JAMMED, LetGo, add_machine, run};
use common::jobs::{Clock, past_quiet, second_test_machine, step_until, test_machine};

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use common::{AppHarness, app, app_mut, click_at, harness_sized, import_square, session};
use egui::accesskit::Role;
use egui::{Rect, Shape};
use egui_kittest::kittest::Queryable as _;
use flatcraft::ui::jobs::{Pick, tree::RowKey};
use flatcraft::ui::machines::Tab;
use flatcraft::ui::theme::Tokens;
use flatcraft::ui::{Workspace, metrics};
use flatcraft_engine::jobs::JobId;
use flatcraft_engine::jobs::state::JobState;
use flatcraft_engine::session::Origin;
use flatcraft_mcp::SharedSession;
use serde_json::json;

const SMALL: [f32; 2] = [900.0, 600.0];
const LARGE: [f32; 2] = [1400.0, 900.0];
const START: &str = "Start cutting";
const NOT_NOW: &str = "Not now";

// ---------------------------------------------------------------- helpers

/// A window of `size` points on a clock moved by hand.
fn window(dir: &tempfile::TempDir, s: &SharedSession, size: [f32; 2]) -> (AppHarness, Clock) {
    let clock: Clock = Arc::new(Mutex::new(Instant::now()));
    let c = clock.clone();
    let h = harness_sized(dir, s.clone(), size, 8, move |a| {
        a.with_clock(move || *c.lock().unwrap())
    });
    (h, clock)
}

fn go(h: &mut AppHarness, w: Workspace) {
    app_mut(h).ui.workspace = w;
    h.run_plan();
}

/// Sends the open design to `machine`, as the person does.
fn send(s: &SharedSession, machine: &flatcraft_engine::machines::MachineId) -> JobId {
    common::held::send(s, machine)
}

fn waits_at(s: &SharedSession, id: JobId) -> Option<usize> {
    let runner = s.lock().unwrap().jobs.clone();
    match runner.get(id)?.state {
        JobState::Waiting(c) => Some(c.step_index),
        _ => None,
    }
}

/// Job `id` goes on waiting: the runner's own thread takes a start a
/// little after the click.
#[track_caller]
fn keeps_waiting(s: &SharedSession, id: JobId, what: &str) {
    let until = Instant::now() + Duration::from_millis(400);
    while Instant::now() < until {
        assert!(waits_at(s, id).is_some(), "{what}: it started");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// The buttons `label` in the Jobs panel, top to bottom.
fn buttons(h: &AppHarness, label: &str) -> Vec<Rect> {
    let mut all: Vec<Rect> = h
        .query_all_by_role_and_label(Role::Button, label)
        .map(|n| n.rect())
        .collect();
    all.sort_by(|a, b| a.top().total_cmp(&b.top()));
    all
}

/// The start button at the foot of the Jobs panel.
#[track_caller]
fn foot(h: &AppHarness) -> Rect {
    let bottom = h.ctx.content_rect().bottom();
    let at = buttons(h, START);
    let foot = at
        .iter()
        .find(|r| (0.0..20.0).contains(&(bottom - r.bottom())));
    *foot.unwrap_or_else(|| panic!("none at the foot: {at:?}"))
}

/// Every step of a job on a test machine is over at once.
fn quick(s: &SharedSession) {
    let hold = Hold::default();
    hold.release();
    s.lock().unwrap().use_transports(Box::new(hold));
}

/// A second step under the square's, with a square of its own.
fn two_steps(s: &SharedSession) {
    import_square(s);
    let before = steps(s);
    run(s, "steps.add", json!({}));
    let new = steps(s).into_iter().find(|i| !before.contains(i)).unwrap();
    common::square_in_step(&mut s.lock().unwrap(), new);
}

fn steps(s: &SharedSession) -> Vec<u32> {
    let g = s.lock().unwrap();
    let steps = &g.doc().document.job.steps;
    steps.iter().map(|x| x.id.0).collect()
}

/// The filled circles painted in `colour`.
fn dots(h: &AppHarness, colour: egui::Color32) -> usize {
    let is = |s: &Shape| matches!(s, Shape::Circle(c) if c.fill == colour);
    common::painted(h).iter().filter(|s| is(s)).count()
}

/// The colour `text` was painted in, and whether it was cut short or
/// stretched.
fn painted_text(h: &AppHarness, text: &str) -> Vec<(egui::Color32, bool, bool)> {
    let of = |s| match s {
        Shape::Text(t) if t.galley.text() == text => {
            let section = t.galley.job.sections.first()?;
            let ink = t.override_text_color.unwrap_or(match section.format.color {
                egui::Color32::PLACEHOLDER => t.fallback_color,
                c => c,
            });
            Some((ink, t.galley.elided, t.galley.job.justify))
        }
        _ => None,
    };
    common::painted(h).into_iter().filter_map(of).collect()
}

fn tokens(h: &AppHarness) -> Tokens {
    app(h).tokens
}

// ------------------------------------------ 1: the buttons of a start check

/// Whatever the window's size, the buttons of a start check are whole on
/// the screen, and no scrolling is needed to reach them. Folded, they go.
#[test]
fn the_buttons_of_a_start_check_are_always_on_the_screen() {
    for size in [SMALL, LARGE, [1400.0, 500.0]] {
        let dir = tempfile::tempdir().unwrap();
        let s = session(&dir);
        import_square(&s);
        let machine = test_machine(&s);
        s.lock()
            .unwrap()
            .update_prefs(|p| p.offer_save = true)
            .unwrap();
        let (mut h, clock) = window(&dir, &s, size);
        let id = send(&s, &machine);
        go(&mut h, Workspace::Jobs);
        step_until(&mut h, "the card", |h| h.query_by_label(START).is_some());
        past_quiet(&mut h, &clock);
        let screen = h.ctx.content_rect().shrink(1.0);
        for label in [START, NOT_NOW] {
            let at = buttons(&h, label);
            assert_eq!(at.len(), 1, "{size:?} {label}");
            assert!(screen.contains_rect(at[0]), "{size:?} {label}: {at:?}");
        }
        let not_now = buttons(&h, NOT_NOW)[0].center();
        click_at(&mut h, not_now);
        h.run_plan();
        assert!(buttons(&h, START).is_empty(), "{size:?}: folded");
        assert!(waits_at(&s, id).is_some());
    }
}

/// Two jobs that wait on two machines, in a window of `size` points.
fn two_waits(
    size: [f32; 2],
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
    let machines = [test_machine(&s), second_test_machine(&s)];
    let (mut h, clock) = window(&dir, &s, size);
    let ids = machines.map(|m| send(&s, &m));
    step_until(&mut h, "both wait", |_| {
        ids.iter().all(|id| waits_at(&s, *id).is_some())
    });
    app_mut(&mut h).ui.jobs.picked = Some(Pick::new(RowKey::Job(ids[0]), Some(0)));
    go(&mut h, Workspace::Jobs);
    past_quiet(&mut h, &clock);
    (dir, s, h, clock, ids)
}

/// With two checks at once each keeps its buttons under its card while
/// everything fits; else the picked one's stand at the foot of the panel.
#[test]
fn of_two_start_checks_the_picked_one_has_its_buttons_at_the_foot() {
    let (_d, _s, mut h, _c, _) = two_waits([1400.0, 2400.0]);
    let title = |h: &AppHarness, i: usize| {
        let card = &app(h).ui.start_check.cards[i];
        h.get_by_label(&card.title()).rect()
    };
    let at = buttons(&h, START);
    assert_eq!(at.len(), 2);
    assert!(at[0].bottom() < title(&h, 1).top(), "under its own card");
    assert!(at[1].top() > title(&h, 1).bottom());
    let window = h.ctx.content_rect().bottom();
    assert!(at[1].bottom() < window - 100.0, "not at the foot");

    let (_d, s, mut small, clock, [first, second]) = two_waits(LARGE);
    foot(&small);
    app_mut(&mut small).ui.jobs.picked = Some(Pick::new(RowKey::Job(second), Some(0)));
    past_quiet(&mut small, &clock);
    let at = foot(&small);
    // Its title is over them, so nobody takes them for the other card's.
    let title = app(&small).ui.start_check.card(second).unwrap().title();
    assert_eq!(over_the_foot(&small, at), Some(title));
    click_at(&mut small, at.center());
    step_until(&mut small, "the picked one starts", |_| {
        waits_at(&s, second).is_none()
    });
    keeps_waiting(&s, first, "the one not picked");
    s.lock().unwrap().jobs.clone().stop(first);
    h.run_plan();
}

/// The buttons of a check that come to the foot where another one's just
/// stood take no click that was meant for those: neither the second of a
/// double click nor a press that began on them.
#[test]
fn a_click_meant_for_one_start_check_never_answers_the_next() {
    let (_d, s, mut h, clock, [first, second]) = two_waits(LARGE);
    let foot = foot(&h);
    click_at(&mut h, foot.center());
    step_until(&mut h, "the first starts", |_| {
        waits_at(&s, first).is_none()
    });
    // Its card is gone, and the other one is the only one now.
    step_until(&mut h, "the second is at the foot", |h| {
        buttons(h, START)
            .iter()
            .any(|r| r.center().distance(foot.center()) < 4.0)
    });
    assert!(app(&h).ui.start_check.quiet(second, *clock.lock().unwrap()));
    click_at(&mut h, foot.center());
    h.run_plan();
    keeps_waiting(&s, second, "the second click of a double click");
    // A press that begins now and ends after the quiet moment.
    h.drag_at(foot.center());
    h.step();
    *clock.lock().unwrap() += Duration::from_secs(1);
    h.drop_at(foot.center());
    h.step();
    keeps_waiting(&s, second, "a press from the quiet moment");
    past_quiet(&mut h, &clock);
    click_at(&mut h, foot.center());
    step_until(&mut h, "then it starts", |_| waits_at(&s, second).is_none());
}

// ------------------- 1 again: which machine the pinned button starts

/// The title over the buttons at the foot of the panel: painted, right
/// above the start button `at`.
fn over_the_foot(h: &AppHarness, at: Rect) -> Option<String> {
    let above = |s| match s {
        Shape::Text(t) => {
            let r = t.galley.rect.translate(t.pos.to_vec2());
            let near = (0.0..12.0).contains(&(at.top() - r.bottom()));
            (near && r.left() < at.right() && t.galley.text().contains("Workbench"))
                .then(|| t.galley.text().to_string())
        }
        _ => None,
    };
    common::painted(h).into_iter().find_map(above)
}

/// A job of the design on `machine` run to its end; its row.
fn ended(h: &mut AppHarness, s: &SharedSession, m: &flatcraft_engine::machines::MachineId) {
    let id = send(s, m);
    let runner = s.lock().unwrap().jobs.clone();
    step_until(h, "it waits", |_| waits_at(s, id).is_some());
    runner.start(id, Origin::User, false).unwrap();
    runner.wait_finished(id);
}

/// Clicks the first job row of Recent.
fn click_recent(h: &mut AppHarness) {
    let top = h.get_by_label("RECENT").rect().bottom();
    let rows = h.get_all_by_role(Role::ListItem).map(|n| n.rect());
    let row = rows.filter(|r| r.top() >= top - 1.0);
    let row = row.min_by(|a, b| a.top().total_cmp(&b.top())).unwrap();
    click_at(h, egui::pos2(row.center().x, row.top() + 8.0));
    h.run_plan();
}

/// Whatever is picked, the start button at the foot says which machine it
/// starts: an ended job while another one waits, and with two that wait.
#[test]
fn the_pinned_start_names_its_machine_while_another_row_is_picked() {
    for both in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let s = session(&dir);
        import_square(&s);
        let one = test_machine(&s);
        let two = second_test_machine(&s);
        quick(&s);
        let (mut h, clock) = window(&dir, &s, LARGE);
        ended(&mut h, &s, &one);
        go(&mut h, Workspace::Jobs);
        click_recent(&mut h);
        let first = send(&s, &two);
        let second = both.then(|| send(&s, &one));
        step_until(&mut h, "they wait", |_| {
            waits_at(&s, first).is_some() && second.is_none_or(|id| waits_at(&s, id).is_some())
        });
        h.set_size(SMALL.into());
        past_quiet(&mut h, &clock);
        assert!(!app(&h).ui.jobs.picks(first), "the ended job is picked");
        let title = app(&h).ui.start_check.card(first).unwrap().title();
        assert!(title.ends_with("on Workbench test 2?"), "{title}");
        let at = foot(&h);
        assert_eq!(over_the_foot(&h, at), Some(title), "both: {both}");
        click_at(&mut h, at.center());
        step_until(&mut h, "that one starts", |_| waits_at(&s, first).is_none());
        if let Some(second) = second {
            keeps_waiting(&s, second, "the other one");
        }
    }
}

/// "Not now" on the picked one of two: the other one's button comes to the
/// same place, and says so.
#[test]
fn the_pinned_start_names_its_machine_after_not_now() {
    let (_d, s, mut h, _clock, [first, second]) = two_waits(SMALL);
    let title = |h: &AppHarness, id| app(h).ui.start_check.card(id).unwrap().title();
    let at = foot(&h);
    assert_eq!(over_the_foot(&h, at), Some(title(&h, first)));
    let bottom = h.ctx.content_rect().bottom();
    let not_now = buttons(&h, NOT_NOW);
    let not_now = not_now
        .iter()
        .find(|r| bottom - r.bottom() < 20.0)
        .unwrap()
        .center();
    click_at(&mut h, not_now);
    h.run_plan();
    assert!(app(&h).ui.start_check.folded(first));
    let at = foot(&h);
    assert_eq!(over_the_foot(&h, at), Some(title(&h, second)));
    keeps_waiting(&s, second, "Not now");
}

/// Between steps too, where the card's title names only the step.
#[test]
fn the_pinned_start_names_its_machine_between_steps() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    two_steps(&s);
    let machine = test_machine(&s);
    quick(&s);
    let (mut h, _clock) = window(&dir, &s, SMALL);
    let id = send(&s, &machine);
    go(&mut h, Workspace::Jobs);
    step_until(&mut h, "step 1 waits", |_| waits_at(&s, id) == Some(0));
    let runner = s.lock().unwrap().jobs.clone();
    runner.start(id, Origin::User, false).unwrap();
    step_until(&mut h, "step 2 waits", |_| waits_at(&s, id) == Some(1));
    h.run_plan();
    let at = buttons(&h, "Start step 2");
    assert_eq!(at.len(), 1);
    let want = "Step 2 of 2 - Step 2 on Workbench test";
    assert_eq!(over_the_foot(&h, at[0]).as_deref(), Some(want));
    runner.stop(id);
}

/// What the person does by hand is on the screen beside the live start
/// button, also with the save area, in the smallest window.
#[test]
fn do_this_now_stands_above_the_save_area() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let machine = test_machine(&s);
    let step = steps(&s)[0];
    let note = "Clean the mat";
    run(&s, "steps.set", json!({ "id": step, "note": note }));
    let folder = dir.path().to_path_buf();
    s.lock()
        .unwrap()
        .update_prefs(|p| {
            p.offer_save = true;
            p.last_save_folder = Some(folder);
        })
        .unwrap();
    let (mut h, clock) = window(&dir, &s, SMALL);
    let id = send(&s, &machine);
    go(&mut h, Workspace::Jobs);
    step_until(&mut h, "the card", |h| h.query_by_label(START).is_some());
    past_quiet(&mut h, &clock);
    let todo = h.get_by_label("Do this now").rect();
    let line = h.get_by_label_contains(note).rect();
    assert!(line.bottom() < foot(&h).top(), "{line:?}");
    let area = h
        .get_by_label("Save the project before the job starts")
        .rect();
    assert!(todo.bottom() < area.top(), "{todo:?} {area:?}");
    s.lock().unwrap().jobs.clone().stop(id);
}

/// A dropped file that went away, is a folder or is too large.
#[test]
fn a_file_that_cannot_be_opened_is_named_in_plain_words() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let (mut h, _) = window(&dir, &s, LARGE);
    std::fs::create_dir(dir.path().join("folder.svg")).unwrap();
    let large = std::fs::File::create(dir.path().join("large.svg")).unwrap();
    large.set_len(51 * 1024 * 1024).unwrap();
    for (name, why) in [
        ("gone.svg", "The file was not found."),
        ("folder.svg", "It is not a regular file."),
        ("large.svg", "The file is larger than 50 MB."),
    ] {
        app_mut(&mut h).ui.toasts.clear();
        let ctx = h.ctx.clone();
        let drop = flatcraft::ui::Action::Dropped(vec![dir.path().join(name)]);
        app_mut(&mut h).apply(&ctx, vec![drop]);
        step_until(&mut h, name, |h| !app(h).ui.toasts.is_empty());
        let toast = &app(&h).ui.toasts[0];
        assert_eq!(toast.text, format!("FlatCraft cannot read {name}."));
        assert_eq!(toast.detail.as_deref(), Some(why));
    }
}

/// The picture of the mat is whole in the narrowest Jobs panel.
#[test]
fn the_mat_of_a_start_check_is_whole_in_the_narrowest_panel() {
    use flatcraft::ui::start_check::{DRAWING_NAME, StartCheck, StartChecks, card_ui};
    let (_d, _s, h, _c, _) = two_waits(LARGE);
    let c = app(&h).ui.start_check.cards[0].check.clone();
    let png = tiny_skia::Pixmap::new(600, 800)
        .unwrap()
        .encode_png()
        .unwrap();
    let mut sc = StartChecks::default();
    sc.cards
        .push(StartCheck::new(JobId(7), c, Some(Arc::new(png))));
    let w = metrics::JOBS_PANEL_MIN_W;
    let mut h = egui_kittest::Harness::builder()
        .with_size([900.0, 900.0])
        .with_context_setup(flatcraft::ui::fonts::install)
        .build_ui_state(
            |ui, sc: &mut StartChecks| {
                ui.set_max_width(w);
                card_ui(ui, sc, JobId(7), &Tokens::dark(), false, Instant::now());
            },
            sc,
        );
    h.run(); // run: the card alone, no workers to wait for
    let r = h.get_by_label(DRAWING_NAME).rect();
    assert!(r.right() <= w + metrics::SPACE_8, "{r:?} in {w}");
    assert!((r.width() / r.height() - 0.75).abs() < 0.02, "{r:?}");
}

// --------------------------------------------- 2: the step that waits

/// A job of two steps, started and through its first one.
#[test]
fn the_picture_goes_on_to_the_step_that_waits() {
    for clicked in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let s = session(&dir);
        two_steps(&s);
        let machine = test_machine(&s);
        quick(&s);
        let (mut h, _clock) = window(&dir, &s, LARGE);
        let id = send(&s, &machine);
        go(&mut h, Workspace::Jobs);
        step_until(&mut h, "step 1 waits", |_| waits_at(&s, id) == Some(0));
        h.run_plan();
        let key = RowKey::Job(id);
        assert_eq!(
            app(&h).ui.jobs.picked,
            Some(Pick::new(key.clone(), Some(0)))
        );
        if clicked {
            app_mut(&mut h).ui.jobs.picked = Some(Pick::clicked(key.clone(), 0));
        }
        let runner = s.lock().unwrap().jobs.clone();
        runner.start(id, Origin::User, false).unwrap();
        step_until(&mut h, "step 2 waits", |_| waits_at(&s, id) == Some(1));
        h.run_plan();
        let want = match clicked {
            true => Pick::clicked(key, 0),
            false => Pick::new(key, Some(1)),
        };
        assert_eq!(app(&h).ui.jobs.picked, Some(want), "clicked: {clicked}");
        runner.stop(id);
    }
}

// ------------------------------------------------- 3: Remove asks

#[test]
fn remove_always_asks_and_says_what_is_lost() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let id = add_machine(&s, "cricut-design-space-svg", "Cricut", None);
    let (mut h, _) = window(&dir, &s, LARGE);
    let there = || s.lock().unwrap().machines.get(&id).is_some();
    go(&mut h, Workspace::Machines);
    h.get_by_role_and_label(Role::Button, "Cricut").click();
    h.run_plan();
    h.get_by_role_and_label(Role::Button, "Remove").click();
    h.run_plan();
    assert!(there(), "it asks first");
    let ask = common::dialog(&h, "Remove Cricut?");
    ask.get_by_label("Its name, its blade and its folder are gone then. Your plotter presets and your journal stay.");
    // Enter keeps it, as for every question about a machine.
    h.key_press(egui::Key::Enter);
    h.run_plan();
    assert!(there());
    h.get_by_role_and_label(Role::Button, "Remove").click();
    h.run_plan();
    common::dialog_button(&h, "Remove Cricut?", "Remove").click();
    h.run_plan();
    assert!(!there(), "a click removes it");
}

// ------------------------------------------- 4: Prepare without a design

#[test]
fn an_empty_design_asks_for_no_folder_and_names_a_way_out() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    s.lock()
        .unwrap()
        .update_prefs(|p| p.offer_save = true)
        .unwrap();
    let (mut h, _) = window(&dir, &s, LARGE);
    go(&mut h, Workspace::Prepare);
    assert!(h.query_by_label("File name").is_none(), "no save area");
    h.get_by_label("There is nothing to send yet. The cards above say why.");
    h.get_by_label("Import a design in Layout, or drop a file on the window.");
    import_square(&s);
    h.run_plan();
    assert!(h.query_by_label("File name").is_some(), "with a design");
}

// ------------------------------------------------ 5: one mark a step

/// A step whose sheet has a colour shows only its square in Objects, in
/// the Plan panel and in the start check; one without keeps its dot.
#[test]
fn a_step_with_a_material_colour_has_no_second_colour() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    two_steps(&s);
    let machine = test_machine(&s);
    quick(&s);
    let (mut h, _) = window(&dir, &s, LARGE);
    let blue = tokens(&h).step_colours[1];
    // The dots of the panels: those on the mat stay.
    let marks = |h: &AppHarness| dots(h, blue);
    let mut shown = Vec::new();
    for w in [Workspace::Layout, Workspace::Prepare] {
        go(&mut h, w);
        shown.push(marks(&h));
    }
    let second = steps(&s)[1];
    run(
        &s,
        "steps.set",
        json!({ "id": second, "material_colour": "#D62828" }),
    );
    for (w, before) in [Workspace::Layout, Workspace::Prepare]
        .into_iter()
        .zip(shown)
    {
        go(&mut h, w);
        assert!(before > 0, "{w:?}: a dot without a colour");
        assert_eq!(marks(&h), before - 1, "{w:?}");
    }
    let id = send(&s, &machine);
    let runner = s.lock().unwrap().jobs.clone();
    step_until(&mut h, "step 1 waits", |_| waits_at(&s, id) == Some(0));
    runner.start(id, Origin::User, false).unwrap();
    step_until(&mut h, "step 2 waits", |_| waits_at(&s, id) == Some(1));
    go(&mut h, Workspace::Jobs);
    assert_eq!(marks(&h), 0, "the head of the start check");
    runner.stop(id);
}

// ------------------------------------------- 6, 17: the rows of Jobs

#[test]
fn a_failed_job_says_so_in_amber_with_its_reason() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let machine = test_machine(&s);
    let hold = Hold::default();
    let _go = LetGo(hold.clone());
    s.lock().unwrap().use_transports(Box::new(hold.clone()));
    hold.jam();
    let (mut h, _) = window(&dir, &s, LARGE);
    let id = send(&s, &machine);
    let runner = s.lock().unwrap().jobs.clone();
    step_until(&mut h, "it waits", |_| waits_at(&s, id).is_some());
    runner.start(id, Origin::User, false).unwrap();
    runner.wait_finished(id);
    go(&mut h, Workspace::Jobs);
    step_until(&mut h, "its row", |h| h.query_by_label(JAMMED).is_some());
    app_mut(&mut h).ui.toasts.clear();
    h.run_plan();
    let t = tokens(&h);
    // The picked row draws in the text colour on its fill; its step does
    // not, and the reason stands under the row.
    let words = painted_text(&h, "Failed");
    assert!(words.iter().any(|w| w.0 == t.warn_text), "{words:?}");
    let why = painted_text(&h, JAMMED);
    assert_eq!(why.len(), 1);
    assert_eq!(why[0].0, t.warn_text);
}

/// The second line of a row is no bolder than its name, and nothing
/// touches the edge of the picked row's fill.
#[test]
fn the_second_line_of_a_job_row_is_plain_and_the_state_keeps_clear_of_the_edge() {
    let (_d, _s, h, _c, _) = two_waits(LARGE);
    let small = metrics::small();
    let line = common::painted(&h).into_iter().find_map(|s| match s {
        Shape::Text(t)
            if t.galley
                .text()
                .starts_with("Workbench test \u{b7} 50 x 50 mm") =>
        {
            Some(t)
        }
        _ => None,
    });
    let line = line.expect("the line of the job");
    assert_eq!(line.galley.job.sections[0].format.font_id, small);
    let row = h
        .get_all_by_role(Role::ListItem)
        .map(|n| n.rect())
        .fold(f32::MIN, |x, r| x.max(r.right()));
    let ends = h
        .query_all_by_label("Waits for you")
        .map(|n| n.rect().right());
    for end in ends {
        assert!(end <= row - metrics::SPACE_8 + 0.5, "{end} in {row}");
    }
}

// ------------------------------------------- 8: the size and the title

#[test]
fn the_size_never_covers_the_name_of_the_mat() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let id = import_square(&s);
    run(
        &s,
        "object.move",
        json!({ "ids": [id], "x_mm": 5, "y_mm": 5 }),
    );
    let machine = test_machine(&s);
    let (mut h, _) = window(&dir, &s, LARGE);
    let job = send(&s, &machine);
    go(&mut h, Workspace::Jobs);
    step_until(&mut h, "it waits", |_| waits_at(&s, job).is_some());
    h.run_plan();
    let title = h.get_by_label("Workbench test \u{b7} Mat 12x12").rect();
    let width = {
        let sizes = h.query_all_by_label("50 mm").map(|n| n.rect());
        sizes.min_by(|a, b| a.left().total_cmp(&b.left())).unwrap()
    };
    assert!(!title.intersects(width), "{title:?} {width:?}");
}

// --------------------------------------------- 9: the Machines panel

#[test]
fn a_long_machine_name_leaves_its_labels_free() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let name = "The big old Portrait in the workroom of Marlene upstairs";
    add_machine(&s, "silhouette-portrait-3", name, None);
    s.lock().unwrap().prefs.panel_machines = flatcraft_engine::prefs::PanelUser::Open;
    let (mut h, _) = window(&dir, &s, [1700.0, 1000.0]);
    go(&mut h, Workspace::Layout);
    let shown = h.get_by_label(name).rect();
    let badge = h.query_all_by_label("Untested").map(|n| n.rect());
    let beside: Vec<Rect> = badge
        .filter(|r| r.y_range().contains(shown.center().y))
        .collect();
    assert!(!beside.is_empty());
    for r in beside {
        assert!(shown.right() <= r.left(), "{shown:?} {r:?}");
    }
}

// ------------------------------------------- 10: a file that is broken

#[test]
fn a_broken_file_is_named_in_plain_words() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let (mut h, _) = window(&dir, &s, LARGE);
    for name in ["broken.svg", "broken.pdf", "broken.png"] {
        let path = dir.path().join(name);
        std::fs::write(&path, "<svg").unwrap();
        app_mut(&mut h).ui.toasts.clear();
        let ctx = h.ctx.clone();
        let drop = flatcraft::ui::Action::Dropped(vec![path.clone()]);
        app_mut(&mut h).apply(&ctx, vec![drop]);
        step_until(&mut h, name, |h| !app(h).ui.toasts.is_empty());
        let toast = &app(&h).ui.toasts[0];
        assert_eq!(toast.text, format!("FlatCraft cannot read {name}."));
        let why = toast.detail.as_deref().unwrap_or_default();
        assert!(!why.is_empty() && !why.contains("Failed"), "{why}");
        assert!(!why.contains(&*dir.path().to_string_lossy()), "{why}");
    }
}

// ------------------------------------------------- 11 to 15: Machines

/// Machines on the page `tab`, with the first machine picked.
fn machines(s: &SharedSession, dir: &tempfile::TempDir, tab: Tab) -> AppHarness {
    let (mut h, _) = window(dir, s, LARGE);
    go(&mut h, Workspace::Machines);
    app_mut(&mut h).ui.manage.tab = tab;
    h.run_plan();
    h
}

#[test]
fn the_mats_say_nothing_of_what_is_not_there() {
    let dir = tempfile::tempdir().unwrap();
    let h = machines(&session(&dir), &dir, Tab::Mats);
    for text in ["Calibration", "coming soon", "mat assistant"] {
        assert!(h.query_by_label_contains(text).is_none(), "{text}");
    }
    let note = flatcraft::ui::prepare::UNCALIBRATED_NOTE;
    assert!(note.contains("5 mm") && !note.contains("wizard"), "{note}");
}

/// The number of a copy keeps its brackets in the list of presets.
#[test]
fn the_number_of_a_copy_reads_as_one() {
    let mut shown = Vec::new();
    egui::__run_test_ui(|ui| {
        flatcraft::ui::fonts::install(ui.ctx());
        shown = [
            "My Silhouette Cameo 2 (2)",
            "My File Output (GPGL Cameo 2) (12)",
            "Cardstock (heavy)",
        ]
        .map(|n| flatcraft::ui::profiles_window::list_name(ui, n, &Tokens::dark()).text)
        .to_vec();
    });
    assert_eq!(
        shown,
        [
            "My Silhouette Cameo 2 (2)",
            "My File OutputGPGL Cameo 2 (12)",
            "Cardstockheavy"
        ]
    );
}

/// A file machine without a folder says once that it asks.
#[test]
fn a_new_file_machine_says_each_thing_once() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    add_machine(&s, "file-output-gpgl-cameo2", "New file output", None);
    let mut h = machines(&s, &dir, Tab::Machine);
    h.get_by_role_and_label(Role::Button, "New file output")
        .click();
    h.run_plan();
    let rests = ["Nothing to do", "When the folder is missing"];
    for text in rests {
        assert!(h.query_by_label_contains(text).is_none(), "{text}");
    }
    h.get_by_label("No folder yet. FlatCraft asks the first time you send.");
}

// ------------------------------------------- 18, 21, 29: Prepare's lists

fn open_list(h: &mut AppHarness, group: &str) {
    h.get_by_role_and_label(Role::Button, &format!("{group} list"))
        .click();
    h.run_plan();
}

#[test]
fn a_number_field_in_a_list_has_its_edge() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let roll = {
        let g = s.lock().unwrap();
        let d = &g.doc().document;
        let p = g.profiles.plotter(&d.job.plotter_id).unwrap();
        p.media.iter().find(|m| m.is_roll()).unwrap().id.clone()
    };
    run(&s, "job.set_media", json!({ "id": roll }));
    run(&s, "job.set_start_at_origin", json!({ "on": true }));
    let (mut h, _) = window(&dir, &s, LARGE);
    go(&mut h, Workspace::Prepare);
    open_list(&mut h, "Machine");
    let field = h.get_by_role_and_label(Role::TextInput, "Distance from the edge");
    let field = field.rect().expand(2.0);
    let edge = tokens(&h).field_border;
    let has = common::painted(&h).iter().any(|s| match s {
        Shape::Rect(r) => {
            r.stroke.color == edge && r.stroke.width > 0.0 && field.contains_rect(r.rect)
        }
        _ => false,
    });
    assert!(has, "no edge around {field:?}");
}

#[test]
fn no_text_in_a_list_is_stretched() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let (mut h, _) = window(&dir, &s, LARGE);
    go(&mut h, Workspace::Prepare);
    for list in ["Material", "Weeding", "Cut order"] {
        open_list(&mut h, list);
        let stretched: Vec<String> = common::painted(&h)
            .into_iter()
            .filter_map(|s| match s {
                Shape::Text(t) if t.galley.job.justify => Some(t.galley.text().to_string()),
                _ => None,
            })
            .collect();
        assert!(stretched.is_empty(), "{list}: {stretched:?}");
        open_list(&mut h, list);
    }
}

/// The switches of Show are pressed in one colour, in the bar and in the
/// list under it.
#[test]
fn the_switches_of_show_have_one_colour() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let (mut h, _) = window(&dir, &s, LARGE);
    go(&mut h, Workspace::Prepare);
    let teal = tokens(&h).accent_layout.gamma_multiply(0.45);
    let count = |h: &AppHarness| {
        let is = |s: &&Shape| matches!(s, Shape::Rect(r) if r.fill == teal);
        common::painted(h).iter().filter(is).count()
    };
    let before = count(&h);
    open_list(&mut h, "Show");
    assert_eq!(h.query_all_by_label("Order numbers").count(), 2, "the list");
    assert_eq!(count(&h), before);
}

// --------------------------------------------------- 19: on a roll

#[test]
fn a_plotter_with_a_roll_asks_for_the_roll() {
    use flatcraft::ui::cut::ready_line;
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    run(&s, "job.set_plotter", json!({ "id": "silhouette-cameo-2" }));
    let (mut h, _) = window(&dir, &s, LARGE);
    let line = |h: &mut AppHarness| {
        let ctx = h.ctx.clone();
        ready_line(&flatcraft::ui::prepare::snapshot_with(
            app_mut(h),
            &ctx,
            true,
        ))
    };
    assert_eq!(line(&mut h), "Ready. Load the mat and punch it, Chewie.");
    let roll = {
        let g = s.lock().unwrap();
        let p = g.profiles.plotter("silhouette-cameo-2").unwrap();
        p.media.iter().find(|m| m.is_roll()).unwrap().id.clone()
    };
    run(&s, "job.set_media", json!({ "id": roll }));
    assert_eq!(line(&mut h), "Ready. Load the roll and punch it, Chewie.");
}

// ----------------------------------------------------- 36: the dates

#[test]
fn a_day_reads_as_in_the_journal() {
    use flatcraft::ui::outcome::day;
    assert_eq!(day("2026-12-19T12:00:00Z"), "19 Dec 2026");
    assert_eq!(day("not a date"), "not a date");
}

// --------------------------------------- 32: a recipe named as its design

#[test]
fn a_recipe_named_like_its_design_says_the_name_once() {
    use flatcraft::ui::journal::recipe_line;
    assert_eq!(recipe_line("Best fox", "Fox"), "Recipe of Fox");
    assert_eq!(recipe_line("Fox", "Fox"), "Recipe");
}

/// A step that is refused after others were done stays in the Journal for
/// good, and in Jobs only for a while: the text names both, and the button
/// a recipe has in the Journal.
#[test]
fn the_way_to_use_these_settings_goes_over_jobs_or_the_journal() {
    use flatcraft_engine::jobs::again as a;
    let first = a::OTHER_PLOTTER;
    let way = "Pick the job in Jobs and press Use these settings";
    assert!(first.contains(way), "{first}");
    let mat = "Mat 12x12";
    let later = [
        a::OTHER_PLOTTER_LATER.to_string(),
        a::OUT_OF_RANGE_LATER.to_string(),
        a::mat_gone_later(mat),
        a::past_the_mat_later(mat),
    ];
    let way = "Pick the job in Jobs or in the Journal and press Use these settings (Make it again on a recipe). Then run only the steps that are left";
    for text in later {
        assert!(text.contains(way), "{text}");
    }
}
