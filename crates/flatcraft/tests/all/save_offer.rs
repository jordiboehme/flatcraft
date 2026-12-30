//! The save offer before a send, in the window: the save bookkeeping, and
//! the save area of the start check and of a file send (a design without
//! a file gets a tick box, a name and a folder; a design with unsaved
//! changes gets three choices). The save runs on a worker of its own,
//! never on the UI thread.

use crate::common;

use std::path::{Path, PathBuf};
use std::sync::mpsc::channel;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use common::{
    AppHarness, FakePicker, RunPlan, app, app_mut, harness, harness_with, import_square, session,
    wait_for_long,
};
use egui::Key;
use egui::accesskit::{Role, Toggled};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use flatcraft::ui::save_offer::{self, *};
use flatcraft::ui::start_check;
use flatcraft::ui::theme::Tokens;
use flatcraft::ui::{Action, FlatCraftApp, Workspace};
use flatcraft_device::PresetInfo;
use flatcraft_engine::cutlog::{self, CutEntry};
use flatcraft_engine::jobs::JobId;
use flatcraft_engine::jobs::state::{CheckReason, JobState};
use flatcraft_engine::machines::Machines;
use flatcraft_engine::prefs::Preferences;
use flatcraft_engine::save_offer::{NO_NAME, SaveTarget};
use flatcraft_engine::session::{Origin, SaveWriteHook};
use flatcraft_mcp::SharedSession;
use jiff::civil::date;
use serde_json::{Value, json};

fn run(s: &SharedSession, cmd: &str, params: Value) -> Value {
    s.lock()
        .unwrap()
        .execute(cmd, params, Origin::User)
        .unwrap()
}

#[test]
fn saving_a_project_remembers_its_folder() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let projects = dir.path().join("Projects");
    std::fs::create_dir_all(&projects).unwrap();
    let elsewhere = dir.path().join("Elsewhere");
    std::fs::create_dir_all(&elsewhere).unwrap();
    let other = elsewhere.join("Other.flatcraft");
    s.lock()
        .unwrap()
        .execute(
            "project.save",
            serde_json::json!({ "path": other }),
            flatcraft_engine::session::Origin::User,
        )
        .unwrap();
    let mut h = harness(&dir, s.clone(), false);
    let ctx = h.ctx.clone();
    let doc_id = s.lock().unwrap().doc().id();
    let path = projects.join("Card.flatcraft");
    app_mut(&mut h).apply(&ctx, vec![Action::SaveTo { doc_id, path }]);
    let want = std::path::absolute(&projects).unwrap();
    assert_eq!(
        Preferences::load(dir.path()).last_save_folder,
        Some(want.clone())
    );
    // An open is no save.
    app_mut(&mut h).apply(&ctx, vec![Action::Open(other)]);
    wait_for_long(&mut h);
    assert_eq!(Preferences::load(dir.path()).last_save_folder, Some(want));
}

type AreaHarness = Harness<'static, OfferState>;

/// The area alone, as the start check (`Where::Knife`) or Send
/// (`Where::File`) shows it.
fn area_of(st: OfferState, at: Where) -> AreaHarness {
    let watch = common::cards::Watch::default();
    let cards = watch.started();
    let mut h = Harness::builder()
        .with_size([480.0, 640.0])
        .with_context_setup(flatcraft::ui::fonts::install)
        .build_ui_state(
            move |ui, st: &mut OfferState| {
                // Checks the hover cards when the window is dropped.
                let _ = &watch;
                let t = Tokens::dark();
                save_offer::area(ui, &t, st, at);
            },
            st,
        );
    cards.on(&h.ctx);
    h.run(); // run: the area alone, no workers to wait for
    h
}

fn toggled(h: &AreaHarness, label: &str) -> Option<Toggled> {
    h.get_by_label(label).accesskit_node().toggled()
}

fn click(h: &mut AreaHarness, label: &str) {
    h.get_by_label(label).click();
    h.run(); // run: the area alone, no workers to wait for
}

fn tab(h: &mut AreaHarness) {
    h.key_press(Key::Tab);
    h.run(); // run: the area alone, no workers to wait for
}

fn focused(h: &AreaHarness, label: &str) -> bool {
    h.get_by_label(label).is_focused()
}

#[test]
fn a_new_design_shows_tick_name_and_folder() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().to_path_buf();
    let h = area_of(
        OfferState::no_file("Untitled 1".into(), Some(folder.clone())),
        Where::Knife,
    );
    assert_eq!(toggled(&h, TICK_KNIFE), Some(Toggled::True));
    assert_eq!(
        h.get_by_label(NAME).accesskit_node().value().as_deref(),
        Some("Untitled 1")
    );
    // The folder by its own name; the whole path is in its card.
    let last = folder.file_name().unwrap().to_string_lossy().into_owned();
    assert!(h.query_by_label(&last).is_some(), "the folder is shown");
    assert!(
        h.query_by_label(&folder.display().to_string()).is_none(),
        "the path is not shown"
    );
    assert!(
        h.query_by_label(&saves_as("Untitled 1.flatcraft"))
            .is_some()
    );
    assert_eq!(
        h.state().target(),
        Some(SaveTarget::NewFile {
            folder: folder.clone(),
            name: "Untitled 1".into(),
        })
    );
    assert_eq!(h.state().blocked(Where::Knife), None);

    let h = area_of(
        OfferState::no_file("Untitled 1".into(), Some(folder)),
        Where::File,
    );
    assert_eq!(toggled(&h, TICK_FILE), Some(Toggled::True));
    assert!(h.query_by_label(TICK_KNIFE).is_none());
}

#[test]
fn no_folder_holds_start_back() {
    let mut h = area_of(OfferState::no_file("Untitled 1".into(), None), Where::Knife);
    assert_eq!(h.state().blocked(Where::Knife), Some(NO_FOLDER_KNIFE));
    assert_eq!(h.state().blocked(Where::File), Some(NO_FOLDER_FILE));
    assert!(h.query_by_label(FOLDER_NONE).is_some());
    click(&mut h, TICK_KNIFE);
    assert!(!h.state().tick);
    assert_eq!(h.state().blocked(Where::Knife), None);
    assert_eq!(h.state().target(), None);

    // A folder that is not there any more is no folder.
    let gone = tempfile::tempdir().unwrap().path().join("gone");
    let st = OfferState::no_file("Untitled 1".into(), Some(gone));
    assert_eq!(st.folder, None);
    // A bad name holds it back too, with the engine's reason.
    let dir = tempfile::tempdir().unwrap();
    let st = OfferState::no_file("  ".into(), Some(dir.path().to_path_buf()));
    assert_eq!(st.blocked(Where::Knife), Some(NO_NAME));
}

#[test]
fn changes_offer_three_choices_with_save_the_changes_ticked() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("Card.flatcraft");
    let mut h = area_of(OfferState::changes(file, date(2026, 12, 18)), Where::Knife);
    assert!(h.query_by_label(CHANGES).is_some());
    assert_eq!(toggled(&h, SAVE_CHANGES), Some(Toggled::True));
    assert_eq!(toggled(&h, SAVE_COPY), Some(Toggled::False));
    assert_eq!(toggled(&h, DONT_SAVE), Some(Toggled::False));
    assert_eq!(h.state().target(), Some(SaveTarget::Over));
    assert_eq!(h.state().blocked(Where::Knife), None);

    click(&mut h, SAVE_COPY);
    assert_eq!(h.state().choice, Choice::SaveCopy);
    assert_eq!(
        h.state().target(),
        Some(SaveTarget::NewFile {
            folder: dir.path().to_path_buf(),
            name: "Card 2026-12-18".into(),
        })
    );
    click(&mut h, DONT_SAVE);
    assert_eq!(h.state().target(), None);
    assert_eq!(h.state().blocked(Where::Knife), None);
}

#[test]
fn the_copy_line_names_the_free_file() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("Card 2026-12-18.flatcraft"), b"x").unwrap();
    let mut h = area_of(
        OfferState::changes(dir.path().join("Card.flatcraft"), date(2026, 12, 18)),
        Where::Knife,
    );
    click(&mut h, SAVE_COPY);
    assert!(
        h.query_by_label(&saves_as("Card 2026-12-18 2.flatcraft"))
            .is_some()
    );
}

#[test]
fn every_area_text_is_plain() {
    let texts = [
        TICK_KNIFE,
        TICK_FILE,
        NAME,
        FOLDER,
        FOLDER_NONE,
        PICK_FOLDER,
        PICKER_TITLE,
        CHANGES,
        SAVE_CHANGES,
        SAVE_COPY,
        DONT_SAVE,
        CHANGED_HEADING,
        CHANGED_TEXT,
        SAVING,
        SAVING_WHY,
        SAVING_FIRST,
        SAVE_BUSY,
        NO_FOLDER_KNIFE,
        NO_FOLDER_FILE,
        WAY_OUT_KNIFE_CHANGES,
        WAY_OUT_KNIFE_NEW,
        WAY_OUT_FILE_CHANGES,
        WAY_OUT_FILE_NEW,
        UNTICKED_KNIFE,
        UNTICKED_FILE,
        COPY_NOT_PICKED,
        SAVE_LOST,
    ];
    let cards = [
        TICK_CARD,
        NAME_CARD,
        FOLDER_CARD,
        PICK_FOLDER_CARD,
        CHANGES_CARD,
        SAVE_CHANGES_CARD,
        SAVE_COPY_CARD,
        DONT_SAVE_CARD,
    ];
    for s in texts.iter().chain(cards.iter()) {
        assert!(!s.is_empty());
        assert!(!s.contains('\u{2014}'), "{s}");
    }
    for c in cards {
        assert!(c.ends_with('.'), "{c}");
        assert!(c.starts_with(|ch: char| ch.is_uppercase()), "{c}");
    }
    assert_eq!(saves_as("Card.flatcraft"), "Saves as Card.flatcraft");
    let projects = Path::new("/Users/me/Projects");
    assert_eq!(folder_name(projects), "Projects");
    assert_eq!(
        saves_into(projects),
        "Saves into /Users/me/Projects. Pick a folder... to change it."
    );
    assert_eq!(start_check::NO_FOLDER_LINE, "Pick a folder above to start.");
    assert_eq!(
        save_failed("the disk is full", WAY_OUT_KNIFE_NEW),
        "Could not save the design: the disk is full. Nothing started. Untick Save the project before the job starts to start without saving."
    );
    // A reason that is a sentence of its own keeps one full stop.
    assert_eq!(
        save_failed(NO_NAME, WAY_OUT_FILE_NEW),
        "Could not save the design: Type a file name first. Nothing was sent. Untick Save the project before sending to send without saving."
    );
    assert!(!include_str!("../../src/ui/save_offer.rs").contains('\u{2014}'));
    // The way to report a bug is the engine's, in one place.
    assert!(
        SAVE_LOST.ends_with(flatcraft_engine::session::REPORT),
        "{SAVE_LOST}"
    );
}

#[test]
fn the_area_is_reached_with_tab() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = area_of(
        OfferState::no_file("Untitled 1".into(), Some(dir.path().to_path_buf())),
        Where::Knife,
    );
    tab(&mut h);
    assert!(focused(&h, TICK_KNIFE));
    tab(&mut h);
    assert!(focused(&h, NAME));
    tab(&mut h);
    assert!(focused(&h, PICK_FOLDER));

    // The three choices; the copy's name only while it is picked, under it.
    let file = dir.path().join("Card.flatcraft");
    let mut h = area_of(
        OfferState::changes(file.clone(), date(2026, 12, 18)),
        Where::Knife,
    );
    for label in [SAVE_CHANGES, SAVE_COPY, DONT_SAVE] {
        tab(&mut h);
        assert!(focused(&h, label), "{label}");
        assert!(!focused(&h, NAME), "the dimmed copy name is skipped");
    }
    let mut st = OfferState::changes(file, date(2026, 12, 18));
    st.choice = Choice::SaveCopy;
    let mut h = area_of(st, Where::Knife);
    for label in [SAVE_CHANGES, SAVE_COPY, NAME, DONT_SAVE] {
        tab(&mut h);
        assert!(focused(&h, label), "{label}");
    }
}

#[test]
fn pick_a_folder_is_asked_once() {
    let mut h = area_of(OfferState::no_file("Untitled 1".into(), None), Where::File);
    assert!(!h.state_mut().take_pick());
    click(&mut h, PICK_FOLDER);
    assert!(h.state_mut().take_pick());
    assert!(!h.state_mut().take_pick());
}

#[test]
fn today_is_the_local_day() {
    let at = std::time::UNIX_EPOCH + Duration::from_secs(1_797_552_000); // 2026-12-18T00:00:00Z
    assert_eq!(today(at, &jiff::tz::TimeZone::UTC), date(2026, 12, 18));
    let behind = jiff::tz::TimeZone::fixed(jiff::tz::offset(-1));
    assert_eq!(today(at, &behind), date(2026, 12, 17));
}

/// The test machine's own transport on a clock that never sleeps: a job
/// is done as soon as it is sent, not after its estimated time on the wall
/// clock (two squares take about 9 s, too close to the 10 s of
/// [`step_until`] on a slow runner). Every other machine goes through the
/// real transports, so File Output still writes its file.
struct NoWait;

/// A clock whose time passes at once.
struct NoSleep;

impl flatcraft_device::Clock for NoSleep {
    fn sleep(&mut self, _secs: f64) {}
}

impl flatcraft_engine::jobs::TransportFactory for NoWait {
    fn open(
        &self,
        machine: &flatcraft_engine::machines::Machine,
        profile: &flatcraft_device::PlotterProfile,
        folder: Option<flatcraft_engine::jobs::runner::OutputFolder>,
        estimate_s: f64,
    ) -> Result<Box<dyn flatcraft_device::Transport + Send>, flatcraft_device::TransportError> {
        if profile.transport == flatcraft_device::TransportSpec::Test {
            return Ok(Box::new(flatcraft_device::TestTransport::new(
                estimate_s,
                Box::new(NoSleep),
            )));
        }
        flatcraft_engine::jobs::runner::DeviceTransports.open(machine, profile, folder, estimate_s)
    }
}

/// A test machine picked for the document, on [`NoWait`].
fn test_machine(s: &SharedSession) {
    let mut g = s.lock().unwrap();
    assert!(
        g.jobs.jobs().is_empty(),
        "the runner is swapped before a job"
    );
    g.use_transports(Box::new(NoWait));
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
    let (fresh, written) = Machines::update(&dir, &g.machines, |m| {
        m.add(&info, false);
    });
    written.unwrap();
    g.machines = fresh;
    g.execute(
        "job.set_plotter",
        json!({ "id": "test-machine" }),
        Origin::User,
    )
    .unwrap();
}

/// The person's job of the square, waiting at its start check.
fn waiting_job(s: &SharedSession) -> JobId {
    import_square(s);
    test_machine(s);
    let r = s
        .lock()
        .unwrap()
        .execute("job.send", json!({}), Origin::User)
        .unwrap();
    let id = JobId(r["job_id"].as_u64().unwrap());
    let runner = s.lock().unwrap().jobs.clone();
    assert!(matches!(
        runner.wait_settled(id).unwrap().state,
        JobState::Waiting(_)
    ));
    id
}

#[test]
fn the_saver_answers_off_the_ui_thread() {
    let dir = tempfile::tempdir().unwrap();
    let out = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let id = waiting_job(&s);
    let (entered_tx, entered) = channel::<Option<String>>();
    let (go, go_rx) = channel::<()>();
    let once = Mutex::new(Some((entered_tx, go_rx)));
    s.lock().unwrap().save_write_hook = Some(SaveWriteHook(Arc::new(move |_: &Path| {
        if let Some((entered_tx, go_rx)) = once.lock().unwrap().take() {
            let name = std::thread::current().name().map(str::to_string);
            entered_tx.send(name).unwrap();
            let _ = go_rx.recv_timeout(Duration::from_secs(10));
        }
    })));
    let ctx = egui::Context::default();
    let mut saver = Saver::default();
    assert!(!saver.busy());
    let after = After::Start {
        job: id,
        number: 1,
        step_index: 0,
        reason: CheckReason::Start,
    };
    let target = SaveTarget::NewFile {
        folder: out.path().to_path_buf(),
        name: "Card".into(),
    };
    assert!(saver.start(
        &ctx,
        &s,
        SaveWork::ForJob {
            job: id,
            target: target.clone(),
        },
        after.clone(),
    ));
    // Collected while the write is held, asserted after it is let go.
    let thread = entered.recv_timeout(Duration::from_secs(5));
    let busy = saver.busy();
    let early = saver.poll().is_none();
    let second = saver.start(
        &ctx,
        &s,
        SaveWork::ForJob { job: id, target },
        After::Send {
            doc_id: 1,
            material: None,
        },
    );
    go.send(()).unwrap();
    let start = Instant::now();
    let done = loop {
        if let Some(done) = saver.poll() {
            break Some(done);
        }
        if start.elapsed() > Duration::from_secs(60) {
            break None;
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    assert_eq!(thread, Ok(Some("flatcraft-save".to_string())));
    assert!(busy, "busy while the file is written");
    assert!(early, "no answer while the file is written");
    assert!(!second, "one save at a time");
    let want: PathBuf = out.path().join("Card.flatcraft");
    assert_eq!(done, Some((after, Ok((Some(id), want.clone())))));
    assert!(!saver.busy());
    assert!(want.is_file());
    assert_eq!(
        s.lock().unwrap().jobs.saved_path(id),
        Some(want),
        "the path is noted on the job"
    );
}

// ------------------------------------------------- the area in the start check

/// Switches the save offer on, with `folder` as the last save folder.
/// Written through the preferences file, as the Settings window does.
fn offer_on(s: &SharedSession, folder: Option<&Path>) {
    s.lock()
        .unwrap()
        .update_prefs(|p| {
            p.offer_save = true;
            p.last_save_folder = folder.map(Path::to_path_buf);
        })
        .unwrap();
}

/// The window's clock, moved by hand.
type Clock = Arc<Mutex<Instant>>;

thread_local! {
    /// The clock of the window this test built (`window`).
    static CLOCK: std::cell::RefCell<Option<Clock>> = const { std::cell::RefCell::new(None) };
}

/// Moves the window's clock past the quiet moment of a card first seen.
fn past_quiet(h: &mut AppHarness, clock: &Clock) {
    // Drawn first: the moment counts from there.
    h.run_plan();
    *clock.lock().unwrap() += start_check::QUIET + Duration::from_millis(1);
    h.run_plan();
}

/// Moves the clock of the window `window` built past the quiet moment,
/// stepping frames only (a spinner never lets the window settle).
fn quiet_over(h: &mut AppHarness) {
    let clock = CLOCK.with(|c| c.borrow().clone()).expect("a window");
    *clock.lock().unwrap() += start_check::QUIET + Duration::from_millis(1);
    for _ in 0..3 {
        h.step();
    }
}

/// Scrolls the button `label` of the card into view and clicks it.
fn press(h: &mut AppHarness, label: &str) {
    h.get_by_role_and_label(Role::Button, label).scroll_to_me();
    h.run_plan();
    h.get_by_role_and_label(Role::Button, label).click();
}

/// Steps frames until `done` holds; fails after 10 s. Never waits for the
/// window to settle, so it also runs while a save is held.
fn step_until(h: &mut AppHarness, what: &str, done: impl Fn(&AppHarness) -> bool) {
    let start = Instant::now();
    while !done(h) {
        assert!(start.elapsed() < Duration::from_secs(10), "{what}");
        h.step();
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// The person's send of the active document to the test machine.
fn send(s: &SharedSession) -> JobId {
    let r = s
        .lock()
        .unwrap()
        .execute("job.send", json!({}), Origin::User)
        .unwrap();
    JobId(r["job_id"].as_u64().unwrap())
}

/// A window on Jobs whose start check card shows and is past its quiet
/// moment. `setup` adjusts the app first.
fn window(
    dir: &tempfile::TempDir,
    s: &SharedSession,
    setup: impl FnOnce(FlatCraftApp) -> FlatCraftApp,
) -> AppHarness {
    let clock: Clock = Arc::new(Mutex::new(Instant::now()));
    let c = clock.clone();
    let mut h = harness_with(dir, s.clone(), move |a| {
        setup(a.with_clock(move || *c.lock().unwrap()))
    });
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    h.run_plan();
    step_until(&mut h, "the start check", |h| {
        !app(h).ui.start_check.cards.is_empty()
    });
    app_mut(&mut h).ui.workspace = Workspace::Jobs;
    h.run_plan();
    past_quiet(&mut h, &clock);
    CLOCK.with(|c| *c.borrow_mut() = Some(clock));
    h
}

fn state(s: &SharedSession, id: JobId) -> JobState {
    s.lock().unwrap().jobs.get(id).unwrap().state
}

fn is_waiting(s: &SharedSession, id: JobId) -> bool {
    matches!(state(s, id), JobState::Waiting(c) if c.reason == CheckReason::Start)
}

fn start(h: &mut AppHarness) {
    press(h, "Start cutting");
    h.step();
}

fn until_done(h: &mut AppHarness, s: &SharedSession, id: JobId) {
    step_until(h, "the job is done", |_| state(s, id) == JobState::Done);
}

/// The one entry of the cut log.
fn entry(dir: &tempfile::TempDir) -> CutEntry {
    let log = cutlog::read(dir.path());
    assert_eq!(log.entries.len(), 1, "{:#?}", log.entries);
    log.entries[0].clone()
}

/// True while the first card shows unfolded.
fn check_open(h: &AppHarness) -> bool {
    let sc = &app(h).ui.start_check;
    sc.cards.first().is_some_and(|c| !sc.folded(c.job))
}

/// Not now folds the card to its title.
fn not_now(h: &mut AppHarness) {
    press(h, start_check::NOT_NOW);
    h.run_plan();
}

/// Not now, then the folded card's button opens the check again.
fn not_now_and_back(h: &mut AppHarness) {
    not_now(h);
    assert!(!check_open(h));
    open_again(h);
}

/// "Show the check" on the folded card, then past the quiet moment of a
/// card that shows again.
fn open_again(h: &mut AppHarness) {
    press(h, start_check::OPEN_AGAIN);
    h.run_plan();
    quiet_over(h);
    assert!(check_open(h));
}

fn shows(h: &AppHarness, text: &str) -> bool {
    h.query_by_label(text).is_some()
}

fn saved_toast(h: &AppHarness) -> bool {
    app(h).ui.toasts.iter().any(|t| t.text == "Saved")
}

/// True when hovering `label` shows a card with `text`, stepping frames
/// only (a spinner never lets the window settle).
fn card_says(h: &mut AppHarness, label: &str, text: &str) -> bool {
    h.input_mut()
        .events
        .push(egui::Event::PointerMoved(egui::pos2(1.0, 1.0)));
    for _ in 0..4 {
        h.step();
    }
    // In view first: a card in the Jobs panel may be taller than it.
    h.query_all_by_label(label)
        .next()
        .unwrap_or_else(|| panic!("no {label}"))
        .scroll_to_me();
    for _ in 0..4 {
        h.step();
    }
    let before = h.query_all_by_label_contains(text).count();
    h.query_all_by_label(label)
        .next()
        .unwrap_or_else(|| panic!("no {label}"))
        .hover();
    for _ in 0..12 {
        h.step();
    }
    h.query_all_by_label_contains(text).count() > before
}

fn start_disabled(h: &AppHarness) -> bool {
    h.get_by_role_and_label(Role::Button, "Start cutting")
        .accesskit_node()
        .is_disabled()
}

/// A write hook that holds the first write until the returned sender is
/// used (or dropped, or 10 s pass).
fn hold_write(s: &SharedSession) -> std::sync::mpsc::Sender<()> {
    let (go, go_rx) = channel::<()>();
    let once = Mutex::new(Some(go_rx));
    s.lock().unwrap().save_write_hook = Some(SaveWriteHook(Arc::new(move |_: &Path| {
        if let Some(go_rx) = once.lock().unwrap().take() {
            let _ = go_rx.recv_timeout(Duration::from_secs(10));
        }
    })));
    go
}

/// Imports a square from a file in `dir`: a linked source, which a first
/// save moves (a new revision).
fn import_linked(s: &SharedSession, dir: &Path) {
    let svg = dir.join("linked.svg");
    std::fs::write(&svg, common::SQUARE_SVG).unwrap();
    s.lock()
        .unwrap()
        .execute("object.import", json!({ "path": svg }), Origin::User)
        .unwrap();
}

fn flatcraft_files(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for e in std::fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        if p.is_dir() {
            out.extend(flatcraft_files(&p));
        } else if p.extension().is_some_and(|x| x == "flatcraft") {
            out.push(p);
        }
    }
    out
}

#[test]
fn start_saves_first_then_cuts() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let projects = dir.path().join("Projects");
    std::fs::create_dir_all(&projects).unwrap();
    import_square(&s);
    test_machine(&s);
    offer_on(&s, Some(&projects));
    let id = send(&s);
    let mut h = window(&dir, &s, |a| a);
    assert_eq!(
        h.get_by_label(TICK_KNIFE).accesskit_node().toggled(),
        Some(Toggled::True)
    );
    start(&mut h);
    until_done(&mut h, &s, id);
    h.run_plan();
    let file = projects.join("Untitled 1.flatcraft");
    assert!(file.is_file());
    let doc_id = s.lock().unwrap().doc().id();
    assert_eq!(app(&h).doc_name(doc_id), "Untitled 1");
    assert!(!s.lock().unwrap().doc().dirty, "no dirty dot");
    assert_eq!(entry(&dir).path, Some(file));
    assert!(saved_toast(&h));
}

#[test]
fn save_as_new_file_switches_the_tab_to_the_copy() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    test_machine(&s);
    let card = dir.path().join("Card.flatcraft");
    run(&s, "project.save", json!({ "path": card }));
    import_square(&s);
    let bytes = std::fs::read(&card).unwrap();
    offer_on(&s, None);
    let id = send(&s);
    // 2026-12-18 12:00 UTC.
    let now = std::time::UNIX_EPOCH + Duration::from_secs(1_797_552_000 + 12 * 3600);
    let mut h = window(&dir, &s, move |a| a.with_wall_clock(move || now));
    h.get_by_label(SAVE_COPY).click();
    h.run_plan();
    start(&mut h);
    until_done(&mut h, &s, id);
    h.run_plan();
    let day = today(now, &jiff::tz::TimeZone::system());
    let name = flatcraft_engine::save_offer::copy_name("Card", day);
    let doc_id = s.lock().unwrap().doc().id();
    assert_eq!(app(&h).doc_name(doc_id), name);
    assert_eq!(std::fs::read(&card).unwrap(), bytes, "the old file is kept");
    let copy = dir.path().join(format!("{name}.flatcraft"));
    assert!(copy.is_file());
    assert_eq!(entry(&dir).path, Some(copy));
}

#[test]
fn a_failed_save_keeps_the_check_open_and_dont_save_starts() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    test_machine(&s);
    let sub = dir.path().join("sub");
    std::fs::create_dir_all(&sub).unwrap();
    run(
        &s,
        "project.save",
        json!({ "path": sub.join("Card.flatcraft") }),
    );
    import_square(&s);
    std::fs::remove_dir_all(&sub).unwrap();
    offer_on(&s, None);
    let id = send(&s);
    let mut h = window(&dir, &s, |a| a);
    start(&mut h);
    step_until(&mut h, "the save ends", |h| !app(h).saver.busy());
    h.run_plan();
    assert!(check_open(&h));
    let error = app(&h)
        .ui
        .start_check
        .cards
        .first()
        .unwrap()
        .offer
        .as_ref()
        .unwrap()
        .error
        .clone();
    let error = error.expect("the area says why");
    // The engine's message, without the "Failed: " of its error kind.
    assert!(
        error.starts_with("Could not save the design: cannot write"),
        "{error}"
    );
    assert!(error.ends_with(WAY_OUT_KNIFE_CHANGES), "{error}");
    assert!(shows(&h, &error));
    assert!(is_waiting(&s, id));
    h.get_by_label(DONT_SAVE).click();
    h.run_plan();
    start(&mut h);
    until_done(&mut h, &s, id);
    assert!(entry(&dir).unsaved_changes);
}

#[test]
fn a_slow_save_keeps_the_window_alive_and_starts_after() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let projects = dir.path().join("Projects");
    std::fs::create_dir_all(&projects).unwrap();
    import_square(&s);
    test_machine(&s);
    offer_on(&s, Some(&projects));
    let id = send(&s);
    let mut h = window(&dir, &s, |a| a);
    let go = hold_write(&s);
    start(&mut h);
    // Collected while the write is held, asserted after it is let go.
    for _ in 0..20 {
        h.step();
    }
    let open = check_open(&h);
    let saving = shows(&h, SAVING);
    let waits = is_waiting(&s, id);
    let card = card_says(&mut h, "Start cutting", SAVING_WHY);
    let disabled = start_disabled(&h);
    go.send(()).unwrap();
    assert!(open, "the check stays open while the file is written");
    assert!(saving, "it says so");
    assert!(waits, "nothing started yet");
    assert!(card, "the start button says why it waits");
    assert!(disabled, "the start button waits");
    until_done(&mut h, &s, id);
    assert!(projects.join("Untitled 1.flatcraft").is_file());
}

#[test]
fn not_now_while_saving_starts_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let projects = dir.path().join("Projects");
    std::fs::create_dir_all(&projects).unwrap();
    import_linked(&s, dir.path());
    test_machine(&s);
    offer_on(&s, Some(&projects));
    let id = send(&s);
    let mut h = window(&dir, &s, |a| a);
    let go = hold_write(&s);
    start(&mut h);
    for _ in 0..5 {
        h.step();
    }
    let not_now = h
        .query_by_role_and_label(Role::Button, start_check::NOT_NOW)
        .is_some();
    if not_now {
        h.get_by_role_and_label(Role::Button, start_check::NOT_NOW)
            .click();
    }
    for _ in 0..5 {
        h.step();
    }
    let closed = !check_open(&h);
    go.send(()).unwrap();
    assert!(not_now, "Not now is there while saving");
    assert!(closed, "Not now folds the card while saving");
    step_until(&mut h, "the save ends", |h| !app(h).saver.busy());
    h.run_plan();
    for _ in 0..5 {
        h.step();
    }
    assert!(is_waiting(&s, id), "nothing started");
    let file = projects.join("Untitled 1.flatcraft");
    assert!(file.is_file());
    open_again(&mut h);
    assert!(!shows(&h, TICK_KNIFE));
    assert!(!shows(&h, CHANGES));
    assert!(!shows(&h, CHANGED_HEADING));
    start(&mut h);
    until_done(&mut h, &s, id);
    assert_eq!(entry(&dir).path, Some(file));
}

#[test]
fn enter_in_the_name_field_keeps_the_check_open() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    test_machine(&s);
    offer_on(&s, Some(dir.path()));
    let id = send(&s);
    let mut h = window(&dir, &s, |a| a);
    h.get_by_label(NAME).focus();
    h.run_plan();
    h.key_press(Key::End);
    h.run_plan();
    h.get_by_label(NAME).type_text(" card");
    h.run_plan();
    h.key_press(Key::Enter);
    h.run_plan();
    assert!(check_open(&h), "Enter that ends typing is no answer");
    assert_eq!(
        h.get_by_label(NAME).accesskit_node().value().as_deref(),
        Some("Untitled 1 card")
    );
    h.key_press(Key::Enter);
    h.run_plan();
    assert!(check_open(&h), "Enter does nothing to a card");
    assert!(is_waiting(&s, id));
}

#[test]
fn no_folder_dims_start_with_a_reason() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let projects = dir.path().join("Projects");
    std::fs::create_dir_all(&projects).unwrap();
    import_square(&s);
    test_machine(&s);
    offer_on(&s, None);
    let _id = send(&s);
    let picker = FakePicker::answering([projects.clone()]);
    let p = picker.clone();
    let mut h = window(&dir, &s, move |a| a.with_file_picker(p));
    assert!(start_disabled(&h));
    assert!(card_says(&mut h, "Start cutting", NO_FOLDER_KNIFE));
    h.run_plan();
    h.get_by_label(PICK_FOLDER).click();
    h.run_plan();
    assert_eq!(*picker.kinds.lock().unwrap(), vec!["pick_folder"]);
    assert_eq!(picker.requests.lock().unwrap()[0].title, PICKER_TITLE);
    assert!(!start_disabled(&h));
    assert!(shows(&h, "Projects"));
    // Cancel keeps the folder.
    h.get_by_label(PICK_FOLDER).click();
    h.run_plan();
    assert!(!start_disabled(&h));
    assert!(shows(&h, "Projects"));
}

#[test]
fn an_agents_job_has_no_save_area() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    test_machine(&s);
    offer_on(&s, Some(dir.path()));
    let r = flatcraft_engine::unlocked::execute(&s, "job.send", json!({}), Origin::Agent).unwrap();
    let id = JobId(r["job_id"].as_u64().unwrap());
    let mut h = window(&dir, &s, |a| a);
    assert!(!shows(&h, TICK_KNIFE));
    start(&mut h);
    until_done(&mut h, &s, id);
    assert!(flatcraft_files(dir.path()).is_empty());
}

#[test]
fn no_save_area_between_steps() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    test_machine(&s);
    {
        let mut g = s.lock().unwrap();
        let job = &mut g.doc_mut().document.job;
        let material = job.primary().material_id.clone();
        let step = flatcraft_core::document::Step::new(
            flatcraft_core::document::StepId(2),
            "Draw",
            material,
        );
        job.steps.push(step);
        common::square_in_step(&mut g, 2);
    }
    offer_on(&s, Some(dir.path()));
    let id = send(&s);
    let mut h = window(&dir, &s, |a| a);
    assert!(shows(&h, TICK_KNIFE), "the first step offers to save");
    start(&mut h);
    step_until(&mut h, "the check of step 2", |h| {
        app(h)
            .ui
            .start_check
            .cards
            .first()
            .is_some_and(|o| o.check.reason == CheckReason::NextStep)
    });
    h.run_plan();
    assert!(!shows(&h, TICK_KNIFE));
    assert!(!shows(&h, CHANGES));
    s.lock().unwrap().jobs.stop(id);
}

#[test]
fn the_preference_off_hides_the_area() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    test_machine(&s);
    let id = send(&s);
    let mut h = window(&dir, &s, |a| a);
    assert!(!shows(&h, TICK_KNIFE));
    start(&mut h);
    until_done(&mut h, &s, id);
    assert!(flatcraft_files(dir.path()).is_empty());
}

#[test]
fn a_design_saved_meanwhile_logs_its_file_with_the_offer_off() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    test_machine(&s);
    let id = send(&s);
    let mut h = window(&dir, &s, |a| a);
    not_now(&mut h);
    let doc_id = s.lock().unwrap().doc().id();
    let path = dir.path().join("Card.flatcraft");
    let ctx = h.ctx.clone();
    app_mut(&mut h).apply(
        &ctx,
        vec![Action::SaveTo {
            doc_id,
            path: path.clone(),
        }],
    );
    h.run_plan();
    open_again(&mut h);
    start(&mut h);
    until_done(&mut h, &s, id);
    let e = entry(&dir);
    assert_eq!(e.path, Some(path));
    assert!(!e.unsaved_changes);
}

#[test]
fn an_edit_after_send_shows_the_changed_note() {
    // No file at the click.
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    test_machine(&s);
    offer_on(&s, Some(dir.path()));
    let id = send(&s);
    let mut h = window(&dir, &s, |a| a);
    not_now(&mut h);
    import_square(&s);
    open_again(&mut h);
    assert!(shows(&h, CHANGED_HEADING));
    assert!(!shows(&h, TICK_KNIFE));
    assert!(!shows(&h, SAVE_CHANGES));
    start(&mut h);
    until_done(&mut h, &s, id);
    assert!(flatcraft_files(dir.path()).is_empty());

    // A file with changes at the click.
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    test_machine(&s);
    run(
        &s,
        "project.save",
        json!({ "path": dir.path().join("Card.flatcraft") }),
    );
    import_square(&s);
    offer_on(&s, None);
    let id = send(&s);
    let mut h = window(&dir, &s, |a| a);
    assert!(shows(&h, CHANGES));
    not_now_and_back(&mut h);
    not_now(&mut h);
    import_square(&s);
    open_again(&mut h);
    assert!(shows(&h, CHANGED_HEADING));
    assert!(!shows(&h, SAVE_CHANGES));
    start(&mut h);
    until_done(&mut h, &s, id);
    assert!(entry(&dir).unsaved_changes);
}

#[test]
fn a_design_saved_meanwhile_shows_no_area_and_logs_its_file() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_linked(&s, dir.path());
    test_machine(&s);
    offer_on(&s, Some(dir.path()));
    let id = send(&s);
    let mut h = window(&dir, &s, |a| a);
    assert!(shows(&h, TICK_KNIFE));
    not_now(&mut h);
    let doc_id = s.lock().unwrap().doc().id();
    let path = dir.path().join("Card.flatcraft");
    let ctx = h.ctx.clone();
    app_mut(&mut h).apply(
        &ctx,
        vec![Action::SaveTo {
            doc_id,
            path: path.clone(),
        }],
    );
    h.run_plan();
    open_again(&mut h);
    assert!(!shows(&h, TICK_KNIFE));
    assert!(!shows(&h, CHANGES));
    assert!(!shows(&h, CHANGED_HEADING));
    start(&mut h);
    until_done(&mut h, &s, id);
    let e = entry(&dir);
    assert_eq!(e.path, Some(path));
    assert!(!e.unsaved_changes);
}

/// On a card folded and shown again: the folder picker opens from the
/// area, and a check shown again while its save runs waits for it.
#[test]
fn the_save_area_works_on_a_card_shown_again() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let projects = dir.path().join("Projects");
    std::fs::create_dir_all(&projects).unwrap();
    import_square(&s);
    test_machine(&s);
    offer_on(&s, None);
    let id = send(&s);
    let picker = FakePicker::answering([projects.clone()]);
    let p = picker.clone();
    let mut h = window(&dir, &s, move |a| a.with_file_picker(p));
    not_now_and_back(&mut h);
    h.get_by_label(PICK_FOLDER).click();
    h.run_plan();
    assert_eq!(*picker.kinds.lock().unwrap(), vec!["pick_folder"]);
    assert!(!start_disabled(&h));
    let go = hold_write(&s);
    start(&mut h);
    for _ in 0..5 {
        h.step();
    }
    h.get_by_role_and_label(Role::Button, start_check::NOT_NOW)
        .click();
    for _ in 0..5 {
        h.step();
    }
    h.get_by_role_and_label(Role::Button, start_check::OPEN_AGAIN)
        .click();
    for _ in 0..5 {
        h.step();
    }
    quiet_over(&mut h);
    // Shown again while its save runs: Start waits for it.
    let open = check_open(&h);
    let held = start_disabled(&h);
    let card = card_says(&mut h, "Start cutting", SAVING_WHY);
    go.send(()).unwrap();
    assert!(open, "the check opens again");
    assert!(held, "Start waits for the save");
    assert!(card, "and says why");
    step_until(&mut h, "the save ends", |h| !app(h).saver.busy());
    h.run_plan();
    assert!(check_open(&h), "the save never starts a check opened again");
    assert!(is_waiting(&s, id));
    assert!(saved_toast(&h));
    // It offers nothing now: the file is noted on the job.
    assert!(!shows(&h, TICK_KNIFE));
    assert!(!start_disabled(&h));
    start(&mut h);
    until_done(&mut h, &s, id);
    assert_eq!(
        entry(&dir).path,
        Some(projects.join("Untitled 1.flatcraft"))
    );
}

/// Another dialog that opens while the save runs (Settings, say) does not
/// push the check aside: the job still starts once the file is written.
#[test]
fn a_saving_check_never_steps_aside() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let projects = dir.path().join("Projects");
    std::fs::create_dir_all(&projects).unwrap();
    import_square(&s);
    test_machine(&s);
    offer_on(&s, Some(&projects));
    let id = send(&s);
    let mut h = window(&dir, &s, |a| a);
    let go = hold_write(&s);
    start(&mut h);
    for _ in 0..3 {
        h.step();
    }
    app_mut(&mut h).ui.show_settings = true;
    for _ in 0..5 {
        h.step();
    }
    let open = check_open(&h);
    go.send(()).unwrap();
    assert!(open, "the saving check stays");
    until_done(&mut h, &s, id);
}

/// A save worker that dies without an answer: the window hears an
/// internal error, never waits for ever.
#[test]
fn a_save_worker_that_dies_answers_save_lost() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let ctx = egui::Context::default();
    let mut saver = Saver::default();
    saver.set_runner(|_, _| panic!("the save worker died"));
    let job = JobId(1);
    let after = After::Start {
        job,
        number: 1,
        step_index: 0,
        reason: CheckReason::Start,
    };
    let work = SaveWork::ForJob {
        job,
        target: SaveTarget::Over,
    };
    assert!(saver.start(&ctx, &s, work, after.clone()));
    let start = Instant::now();
    let done = loop {
        if let Some(done) = saver.poll() {
            break Some(done);
        }
        if start.elapsed() > Duration::from_secs(60) {
            break None;
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    assert_eq!(
        done,
        Some((
            after,
            Err(flatcraft_engine::session::CommandError::Failed(
                SAVE_LOST.into()
            ))
        ))
    );
    assert!(!saver.busy());
}

/// A check opened again after "Not now" waits for its job's save from the
/// moment Start was pressed, also before the save thread got to the
/// engine: unticked, it would otherwise start the job mid-save.
#[test]
fn a_check_opened_again_waits_for_its_save_from_the_start() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let projects = dir.path().join("Projects");
    std::fs::create_dir_all(&projects).unwrap();
    import_square(&s);
    test_machine(&s);
    offer_on(&s, Some(&projects));
    let id = send(&s);
    let mut h = window(&dir, &s, |a| a);
    // The save thread waits before it reaches the engine.
    let (go, go_rx) = channel::<()>();
    let gate = Mutex::new(Some(go_rx));
    app_mut(&mut h).saver.set_runner(move |session, work| {
        if let Some(rx) = gate.lock().unwrap().take() {
            let _ = rx.recv_timeout(Duration::from_secs(10));
        }
        let SaveWork::ForJob { job, target } = work else {
            unreachable!("a start check saves for its job")
        };
        flatcraft_engine::save_offer::save_for_job(session, job, &target).map(|p| (Some(job), p))
    });
    start(&mut h);
    for _ in 0..3 {
        h.step();
    }
    h.get_by_role_and_label(Role::Button, start_check::NOT_NOW)
        .click();
    for _ in 0..3 {
        h.step();
    }
    h.get_by_role_and_label(Role::Button, start_check::OPEN_AGAIN)
        .click();
    for _ in 0..3 {
        h.step();
    }
    quiet_over(&mut h);
    let open = check_open(&h);
    if open {
        h.get_by_label(TICK_KNIFE).click();
        for _ in 0..3 {
            h.step();
        }
    }
    let held = open && start_disabled(&h);
    let card = open && card_says(&mut h, "Start cutting", SAVING_WHY);
    let engine_saving = s.lock().unwrap().jobs.is_saving(id);
    go.send(()).unwrap();
    assert!(open, "the check opens again");
    assert!(!engine_saving, "the save did not reach the engine yet");
    assert!(held, "Start waits for the job's save");
    assert!(card, "and says why");
    step_until(&mut h, "the save ends", |h| !app(h).saver.busy());
    h.run_plan();
    assert!(is_waiting(&s, id));
    start(&mut h);
    until_done(&mut h, &s, id);
    assert_eq!(
        entry(&dir).path,
        Some(projects.join("Untitled 1.flatcraft"))
    );
}

// ------------------------------------------- the start check and other layers

/// A write hook that holds the first write until the returned sender is
/// used (or dropped, or 10 s pass), then puts a folder where the file
/// goes: the write fails, as on a drive that went wrong. The receiver hears
/// once the write is held. Removing the whole folder would do on Linux and
/// macOS only: on Windows the save holds its folder, which cannot be
/// removed meanwhile; a file never replaces a folder on any of them.
fn hold_then_fail(
    s: &SharedSession,
) -> (std::sync::mpsc::Sender<()>, std::sync::mpsc::Receiver<()>) {
    let (go, go_rx) = channel::<()>();
    let (held, held_rx) = channel::<()>();
    let once = Mutex::new(Some((go_rx, held)));
    s.lock().unwrap().save_write_hook = Some(SaveWriteHook(Arc::new(move |target: &Path| {
        if let Some((go_rx, held)) = once.lock().unwrap().take() {
            let _ = held.send(());
            let _ = go_rx.recv_timeout(Duration::from_secs(10));
            // The new file's reserved name, taken by a folder.
            let _ = std::fs::remove_file(target);
            std::fs::create_dir(target).unwrap();
            std::fs::write(target.join("in the way"), "x").unwrap();
        }
    })));
    (go, held_rx)
}

/// A dialog opened while a card saves stays on top when a notice shows
/// up, and takes clicks; the card stays.
#[test]
fn a_dialog_over_a_saving_check_stays_on_top() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let projects = dir.path().join("Projects");
    std::fs::create_dir_all(&projects).unwrap();
    import_square(&s);
    test_machine(&s);
    offer_on(&s, Some(&projects));
    let id = send(&s);
    let mut h = window(&dir, &s, |a| a);
    let go = hold_write(&s);
    start(&mut h);
    for _ in 0..3 {
        h.step();
    }
    app_mut(&mut h).ui.show_settings = true;
    for _ in 0..5 {
        h.step();
    }
    app_mut(&mut h).toast(flatcraft::ui::toasts::Toast::info("Hello from the toaster"));
    for _ in 0..5 {
        h.step();
    }
    let open = check_open(&h);
    h.get_by_role_and_label(Role::Tab, "Appearance").click();
    for _ in 0..5 {
        h.step();
    }
    let reacts = h.query_by_label("Theme: Dark").is_some();
    go.send(()).unwrap();
    assert!(open, "the saving check stays");
    assert!(reacts, "Settings takes the click");
    app_mut(&mut h).ui.show_settings = false;
    until_done(&mut h, &s, id);
}

/// A card keeps the reason of a failed save while another dialog opens
/// and after it closes.
#[test]
fn a_failed_save_is_still_said_after_another_dialog() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    test_machine(&s);
    let sub = dir.path().join("sub");
    std::fs::create_dir_all(&sub).unwrap();
    run(
        &s,
        "project.save",
        json!({ "path": sub.join("Card.flatcraft") }),
    );
    import_square(&s);
    std::fs::remove_dir_all(&sub).unwrap();
    offer_on(&s, None);
    send(&s);
    let mut h = window(&dir, &s, |a| a);
    start(&mut h);
    step_until(&mut h, "the save ends", |h| !app(h).saver.busy());
    h.run_plan();
    let error = app(&h)
        .ui
        .start_check
        .cards
        .first()
        .unwrap()
        .offer
        .as_ref()
        .unwrap()
        .error
        .clone();
    let error = error.expect("the area says why");
    app_mut(&mut h).ui.show_settings = true;
    h.run_plan();
    assert!(check_open(&h), "the card stays");
    app_mut(&mut h).ui.show_settings = false;
    h.run_plan();
    h.run_plan();
    assert!(shows(&h, &error), "the reason is still there");
}

/// The save of a check that is gone (the job was stopped meanwhile)
/// fails: the notice says why, and never points at a check to untick.
#[test]
fn a_failed_save_without_its_check_names_no_way_out() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let projects = dir.path().join("Projects");
    std::fs::create_dir_all(&projects).unwrap();
    import_square(&s);
    test_machine(&s);
    offer_on(&s, Some(&projects));
    let id = send(&s);
    let mut h = window(&dir, &s, |a| a);
    let (go, held) = hold_then_fail(&s);
    start(&mut h);
    step_until(&mut h, "the write is held", |_| held.try_recv().is_ok());
    s.lock().unwrap().jobs.clone().stop(id);
    // While the write is held. A failed wait drops `go`, which lets it go.
    step_until(&mut h, "the check of a stopped job goes", |h| {
        !check_open(h)
    });
    go.send(()).unwrap();
    step_until(&mut h, "the save ends", |h| !app(h).saver.busy());
    h.run_plan();
    let toast = app(&h)
        .ui
        .toasts
        .iter()
        .find(|t| t.text.starts_with("Could not save the design:"))
        .map(|t| t.text.clone())
        .expect("a notice says the save failed");
    assert!(toast.ends_with('.'), "{toast}");
    for way_out in [
        WAY_OUT_KNIFE_NEW,
        WAY_OUT_KNIFE_CHANGES,
        WAY_OUT_FILE_NEW,
        WAY_OUT_FILE_CHANGES,
    ] {
        assert!(!toast.contains(way_out), "{toast}");
    }
    assert!(!toast.contains("Nothing started"), "{toast}");
}

// ------------------------------------------------- the area above Send

use flatcraft::ui::cut::{CHECK_SAVE_FIRST, COMPACT_SEND};
use flatcraft::ui::rails::SidePanel;

const SEND_FILE: &str = "Send to File Output";

/// A window on Cut, `size` points large, sending to File Output.
fn file_window(dir: &tempfile::TempDir, s: &SharedSession, size: [f32; 2]) -> AppHarness {
    let mut h = common::harness_sized(dir, s.clone(), size, 8, |a| a);
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    h.run_plan();
    h
}

fn jobs(s: &SharedSession) -> Vec<flatcraft_engine::jobs::JobView> {
    let runner = s.lock().unwrap().jobs.clone();
    runner.jobs()
}

fn send_button(h: &AppHarness) -> egui::Rect {
    h.get_by_role_and_label(Role::Button, SEND_FILE).rect()
}

fn send_disabled(h: &AppHarness) -> bool {
    h.get_by_role_and_label(Role::Button, SEND_FILE)
        .accesskit_node()
        .is_disabled()
}

fn click_send(h: &mut AppHarness) {
    h.get_by_role_and_label(Role::Button, SEND_FILE).click();
    h.step();
}

/// The person's Send of the active document, as the menu or a key would
/// ask for it: past every button.
fn send_action(h: &mut AppHarness, s: &SharedSession) {
    let (doc_id, plotter_id) = {
        let g = s.lock().unwrap();
        (g.doc().id(), g.doc().document.job.plotter_id.clone())
    };
    let ctx = h.ctx.clone();
    app_mut(h).apply(&ctx, vec![Action::Send { doc_id, plotter_id }]);
    h.step();
}

/// Steps until the one job is done.
fn one_job_done(h: &mut AppHarness, s: &SharedSession) -> JobId {
    step_until(h, "the job is done", |_| {
        jobs(s).iter().any(|j| j.state == JobState::Done)
    });
    h.run_plan();
    let all = jobs(s);
    assert_eq!(all.len(), 1, "{all:#?}");
    all[0].id
}

fn output_files(dir: &tempfile::TempDir) -> Vec<String> {
    std::fs::read_dir(dir.path().join("output"))
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect()
}

fn toasted(h: &AppHarness, text: &str) -> bool {
    app(h).ui.toasts.iter().any(|t| t.text == text)
}

/// The objects of the project file `path`, opened in a session of its own.
fn objects_in(path: &Path) -> usize {
    let other = tempfile::tempdir().unwrap();
    let s = session(&other);
    run(&s, "project.open", json!({ "path": path }));
    s.lock().unwrap().doc().document.objects.len()
}

#[test]
fn file_output_send_saves_a_new_design_first() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let projects = dir.path().join("Projects");
    std::fs::create_dir_all(&projects).unwrap();
    import_square(&s);
    offer_on(&s, Some(&projects));
    let mut h = file_window(&dir, &s, [1400.0, 900.0]);
    assert_eq!(
        h.get_by_label(save_offer::TICK_FILE)
            .accesskit_node()
            .toggled(),
        Some(Toggled::True)
    );
    let send = send_button(&h);
    let tick = h.get_by_label(save_offer::TICK_FILE).rect();
    assert!(
        tick.bottom() <= send.top(),
        "the area sits above Send: {tick:?} {send:?}"
    );
    click_send(&mut h);
    let id = one_job_done(&mut h, &s);
    let file = projects.join("Untitled 1.flatcraft");
    assert!(file.is_file());
    assert!(
        output_files(&dir)
            .iter()
            .any(|n| n.starts_with("Untitled_1")),
        "{:?}",
        output_files(&dir)
    );
    assert_eq!(entry(&dir).path, Some(file));
    assert!(saved_toast(&h));
    assert!(!shows(&h, save_offer::TICK_FILE), "the design is saved");
    assert_eq!(send_button(&h), send, "Send never moves");
    assert_eq!(
        app(&h).ui.cut.last_job.get(&s.lock().unwrap().doc().id()),
        Some(&id)
    );
}

#[test]
fn file_output_dont_save_logs_unsaved_changes() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let p = dir.path().join("Card.flatcraft");
    run(&s, "project.save", json!({ "path": p }));
    import_square(&s);
    let bytes = std::fs::read(&p).unwrap();
    offer_on(&s, None);
    let mut h = file_window(&dir, &s, [1400.0, 900.0]);
    assert!(shows(&h, CHANGES));
    h.get_by_label(DONT_SAVE).click();
    h.run_plan();
    click_send(&mut h);
    one_job_done(&mut h, &s);
    assert_eq!(std::fs::read(&p).unwrap(), bytes, "the file is kept");
    assert!(entry(&dir).unsaved_changes);
}

#[test]
fn a_send_while_the_area_is_hidden_opens_the_cut_panel() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let projects = dir.path().join("Projects");
    std::fs::create_dir_all(&projects).unwrap();
    import_square(&s);
    offer_on(&s, Some(&projects));
    let mut h = file_window(&dir, &s, [1400.0, 900.0]);
    app_mut(&mut h)
        .ui
        .prepare
        .panels
        .set_collapsed(SidePanel::Cut, true);
    h.run_plan();
    assert!(shows(&h, COMPACT_SEND));
    assert!(!shows(&h, save_offer::TICK_FILE));
    click_send(&mut h);
    h.run_plan();
    assert!(jobs(&s).is_empty(), "nothing is sent unseen");
    assert!(!app(&h).ui.prepare.panels.collapsed(SidePanel::Cut));
    assert!(toasted(&h, CHECK_SAVE_FIRST));
    assert!(shows(&h, save_offer::TICK_FILE));
    click_send(&mut h);
    one_job_done(&mut h, &s);
    assert!(projects.join("Untitled 1.flatcraft").is_file());
}

#[test]
fn at_the_smallest_window_the_redirect_leaves_the_area_on_screen() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let projects = dir.path().join("Projects");
    std::fs::create_dir_all(&projects).unwrap();
    import_square(&s);
    offer_on(&s, Some(&projects));
    let mut h = file_window(&dir, &s, flatcraft::ui::MIN_WINDOW);
    assert!(
        app(&h).ui.prepare.panels.collapsed(SidePanel::Cut),
        "Auto folds the Plan panel here"
    );
    h.key_press_modifiers(egui::Modifiers::COMMAND, Key::Enter);
    h.run_plan();
    assert!(jobs(&s).is_empty());
    assert!(toasted(&h, CHECK_SAVE_FIRST));
    let screen = h.ctx.content_rect();
    for _ in 0..5 {
        h.run_plan();
        let tick = h.get_by_label(save_offer::TICK_FILE).rect();
        assert!(screen.contains_rect(tick), "{tick:?} in {screen:?}");
        assert!(!app(&h).ui.prepare.panels.collapsed(SidePanel::Cut));
    }
    click_send(&mut h);
    one_job_done(&mut h, &s);
}

#[test]
fn a_running_save_holds_another_save_back() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let projects = dir.path().join("Projects");
    std::fs::create_dir_all(&projects).unwrap();
    import_square(&s);
    test_machine(&s);
    offer_on(&s, Some(&projects));
    let knife = send(&s);
    // Another unsaved design, on File Output.
    run(&s, "document.new", json!({}));
    import_square(&s);
    let mut h = window(&dir, &s, |a| a);
    let go = hold_write(&s);
    start(&mut h);
    for _ in 0..3 {
        h.step();
    }
    h.get_by_role_and_label(Role::Button, start_check::NOT_NOW)
        .click();
    for _ in 0..5 {
        h.step();
    }
    let closed = !check_open(&h);
    // Back to the design, where Send is.
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    for _ in 0..3 {
        h.step();
    }
    let busy = shows(&h, SAVE_BUSY);
    let disabled = send_disabled(&h);
    click_send(&mut h);
    send_action(&mut h, &s);
    for _ in 0..3 {
        h.step();
    }
    let queued = jobs(&s).len();
    let said = toasted(&h, SAVE_BUSY);
    go.send(()).unwrap();
    assert!(closed, "Not now folded the check");
    assert!(busy, "the Send line says another save runs");
    assert!(disabled, "Send waits");
    assert_eq!(queued, 1, "only the knife job");
    assert!(said, "a send past the button hears why");
    step_until(&mut h, "the save ends", |h| !app(h).saver.busy());
    app_mut(&mut h).ui.toasts.clear();
    h.run_plan();
    assert!(!shows(&h, SAVE_BUSY));
    click_send(&mut h);
    step_until(&mut h, "the file job is done", |_| {
        jobs(&s)
            .iter()
            .any(|j| j.id != knife && j.state == JobState::Done)
    });
    assert!(projects.join("Untitled 2.flatcraft").is_file());
}

#[test]
fn the_send_line_says_saving_first_while_it_saves() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let projects = dir.path().join("Projects");
    std::fs::create_dir_all(&projects).unwrap();
    import_square(&s);
    offer_on(&s, Some(&projects));
    let mut h = file_window(&dir, &s, [1400.0, 900.0]);
    let go = hold_write(&s);
    click_send(&mut h);
    for _ in 0..5 {
        h.step();
    }
    let line = shows(&h, SAVING_FIRST);
    let spinner = shows(&h, SAVING);
    let disabled = send_disabled(&h);
    click_send(&mut h);
    send_action(&mut h, &s);
    for _ in 0..3 {
        h.step();
    }
    let none = jobs(&s).is_empty();
    let said = toasted(&h, SAVING_FIRST);
    go.send(()).unwrap();
    assert!(line, "the Send line says it saves first");
    assert!(spinner, "the area says it saves");
    assert!(disabled, "Send waits");
    assert!(none, "nothing is queued while the file is written");
    assert!(said, "a send past the button hears why");
    one_job_done(&mut h, &s);
    app_mut(&mut h).ui.toasts.clear();
    h.run_plan();
    assert!(!shows(&h, SAVING_FIRST));
}

#[test]
fn an_edit_while_saving_is_not_in_the_file() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let projects = dir.path().join("Projects");
    std::fs::create_dir_all(&projects).unwrap();
    import_square(&s);
    offer_on(&s, Some(&projects));
    let mut h = file_window(&dir, &s, [1400.0, 900.0]);
    let at_click = s.lock().unwrap().doc().revision();
    // The write waits; `entered` says the click was taken and the file
    // is being written.
    let (entered_tx, entered) = channel::<()>();
    let (go, go_rx) = channel::<()>();
    let once = Mutex::new(Some((entered_tx, go_rx)));
    s.lock().unwrap().save_write_hook = Some(SaveWriteHook(Arc::new(move |_: &Path| {
        if let Some((entered_tx, go_rx)) = once.lock().unwrap().take() {
            let _ = entered_tx.send(());
            let _ = go_rx.recv_timeout(Duration::from_secs(10));
        }
    })));
    click_send(&mut h);
    let writing = entered.recv_timeout(Duration::from_secs(10));
    // The write runs off the session lock: the edit goes through now.
    import_square(&s);
    go.send(()).unwrap();
    assert_eq!(writing, Ok(()), "the save got to its write");
    let id = one_job_done(&mut h, &s);
    let file = projects.join("Untitled 1.flatcraft");
    assert_eq!(objects_in(&file), 1, "the file holds the design as clicked");
    {
        let g = s.lock().unwrap();
        assert_eq!(g.doc().document.objects.len(), 2);
        assert_eq!(g.doc().path.as_deref(), Some(file.as_path()));
        assert!(g.doc().dirty, "the edit is not saved");
    }
    let runner = s.lock().unwrap().jobs.clone();
    let frozen = runner.frozen(id).unwrap();
    assert_eq!(frozen.at_click.unwrap().revision, at_click);
}

#[test]
fn a_failed_file_save_sends_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let projects = dir.path().join("Projects");
    std::fs::create_dir_all(&projects).unwrap();
    import_square(&s);
    offer_on(&s, Some(&projects));
    let mut h = file_window(&dir, &s, [1400.0, 900.0]);
    assert!(shows(&h, "Projects"));
    // An unplugged drive: a file where the folder was.
    std::fs::remove_dir_all(&projects).unwrap();
    std::fs::write(&projects, b"not a folder").unwrap();
    click_send(&mut h);
    step_until(&mut h, "the save ends", |h| !app(h).saver.busy());
    h.run_plan();
    let doc_id = s.lock().unwrap().doc().id();
    let error = app_mut(&mut h)
        .ui
        .cut
        .offer_of(doc_id)
        .and_then(|o| o.error.clone())
        .expect("the area says why");
    assert!(error.starts_with("Could not save the design:"), "{error}");
    assert!(error.ends_with(WAY_OUT_FILE_NEW), "{error}");
    assert!(shows(&h, &error));
    assert!(jobs(&s).is_empty());
    assert!(!send_disabled(&h), "Send is back");
    h.get_by_label(save_offer::TICK_FILE).click();
    h.run_plan();
    click_send(&mut h);
    one_job_done(&mut h, &s);
    assert!(entry(&dir).path.is_none());
}

#[test]
fn the_simulator_gets_no_save_area() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let plotter = s.lock().unwrap().doc().document.job.plotter_id.clone();
    let sim = {
        let g = s.lock().unwrap();
        g.profiles
            .plotters()
            .into_iter()
            .find(|p| p.simulator)
            .map(|p| p.id)
            .expect("a simulator")
    };
    assert_ne!(sim, plotter);
    run(&s, "job.set_plotter", json!({ "id": sim }));
    offer_on(&s, None);
    let h = file_window(&dir, &s, [1400.0, 900.0]);
    assert!(!shows(&h, save_offer::TICK_FILE));
    assert!(!shows(&h, save_offer::NO_FOLDER_FILE));
}

/// Cut the test fires its send in the first frame of Cut: the area was
/// not on screen before, so nothing is saved with picks nobody saw.
#[test]
fn cut_the_test_waits_until_the_area_was_seen() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let projects = dir.path().join("Projects");
    std::fs::create_dir_all(&projects).unwrap();
    import_square(&s);
    offer_on(&s, Some(&projects));
    let mut h = common::harness_sized(&dir, s.clone(), [1400.0, 900.0], 8, |a| a);
    let doc_id = s.lock().unwrap().doc().id();
    app_mut(&mut h).cut_the_test(doc_id);
    h.run_plan();
    assert_eq!(app(&h).ui.workspace, Workspace::Prepare);
    assert!(jobs(&s).is_empty(), "nothing is sent unseen");
    assert!(flatcraft_files(dir.path()).is_empty(), "nothing is saved");
    assert!(toasted(&h, flatcraft::ui::cut::CHECK_SAVE_FIRST_TEST));
    assert!(
        !toasted(&h, CHECK_SAVE_FIRST),
        "Send would cut the whole design"
    );
    assert!(shows(&h, save_offer::TICK_FILE));
    let material = s
        .lock()
        .unwrap()
        .doc()
        .document
        .job
        .primary()
        .material_id
        .clone();
    assert!(
        !flatcraft::ui::materials::test_cut_was_folded(&h.ctx, &material),
        "nothing was sent: the test cut card stays"
    );
    // Seen now: Cut the test again saves, then cuts the test alone.
    app_mut(&mut h).cut_the_test(doc_id);
    h.run_plan();
    let id = one_job_done(&mut h, &s);
    let runner = s.lock().unwrap().jobs.clone();
    let frozen = runner.frozen(id).unwrap();
    assert_eq!(frozen.tests_alone.len(), 1, "the peel test alone");
    assert!(projects.join("Untitled 1.flatcraft").is_file());
}

/// Send selected only while the area was not on screen names itself as
/// the way back.
#[test]
fn cut_selected_only_unseen_names_itself() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let projects = dir.path().join("Projects");
    std::fs::create_dir_all(&projects).unwrap();
    let id = import_square(&s);
    run(&s, "object.select", json!({ "ids": [id] }));
    offer_on(&s, Some(&projects));
    let mut h = file_window(&dir, &s, [1400.0, 900.0]);
    app_mut(&mut h)
        .ui
        .prepare
        .panels
        .set_collapsed(SidePanel::Cut, true);
    h.run_plan();
    let (doc_id, plotter_id) = {
        let g = s.lock().unwrap();
        (g.doc().id(), g.doc().document.job.plotter_id.clone())
    };
    let ctx = h.ctx.clone();
    app_mut(&mut h).apply(
        &ctx,
        vec![Action::SendSelected {
            doc_id,
            plotter_id,
            ids: vec![id],
        }],
    );
    h.run_plan();
    assert!(jobs(&s).is_empty());
    assert!(toasted(&h, flatcraft::ui::cut::CHECK_SAVE_FIRST_SELECTED));
    assert!(!app(&h).ui.prepare.panels.collapsed(SidePanel::Cut));
}

/// The area holds Send back only while it shows: saved by hand, or with
/// the offer turned off, Send goes again.
#[test]
fn an_area_that_is_gone_holds_nothing_back() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    offer_on(&s, None);
    let mut h = file_window(&dir, &s, [1400.0, 900.0]);
    assert!(shows(&h, save_offer::NO_FOLDER_FILE));
    assert!(send_disabled(&h));
    s.lock()
        .unwrap()
        .update_prefs(|p| p.offer_save = false)
        .unwrap();
    h.run_plan();
    assert!(!shows(&h, save_offer::TICK_FILE));
    assert!(!send_disabled(&h), "the offer is off");
    offer_on(&s, None);
    h.run_plan();
    assert!(send_disabled(&h));
    // Folded, the area is not drawn; a save by hand still frees Send.
    app_mut(&mut h)
        .ui
        .prepare
        .panels
        .set_collapsed(SidePanel::Cut, true);
    h.run_plan();
    assert!(send_disabled(&h), "the compact Send says why too");
    run(
        &s,
        "project.save",
        json!({ "path": dir.path().join("Card.flatcraft") }),
    );
    h.run_plan();
    assert!(!send_disabled(&h), "the design is saved");
}

/// After "Save the changes" went through, the next change offers the
/// area again, ready to send: it never stays saving.
#[test]
fn the_area_is_ready_again_after_a_save_and_send() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let p = dir.path().join("Card.flatcraft");
    run(&s, "project.save", json!({ "path": p }));
    import_square(&s);
    offer_on(&s, None);
    let mut h = file_window(&dir, &s, [1400.0, 900.0]);
    assert!(shows(&h, CHANGES));
    click_send(&mut h);
    one_job_done(&mut h, &s);
    assert!(!s.lock().unwrap().doc().dirty);
    assert!(!shows(&h, CHANGES));
    import_square(&s);
    // Send rests a moment after a send; let it pass.
    std::thread::sleep(flatcraft::ui::cut::SEND_REST);
    h.run_plan();
    assert!(shows(&h, CHANGES));
    assert!(!shows(&h, SAVING_FIRST));
    assert!(!shows(&h, SAVING));
    assert!(!send_disabled(&h));
}

/// The name typed into the area is the file's name.
#[test]
fn a_typed_name_names_the_file() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let projects = dir.path().join("Projects");
    std::fs::create_dir_all(&projects).unwrap();
    import_square(&s);
    offer_on(&s, Some(&projects));
    let mut h = file_window(&dir, &s, [1400.0, 900.0]);
    h.get_by_label(NAME).click();
    h.run_plan();
    h.key_press_modifiers(egui::Modifiers::COMMAND, Key::A);
    h.run_plan();
    h.get_by_label(NAME).type_text("My Card");
    h.run_plan();
    assert_eq!(
        s.lock().unwrap().doc().document.objects.len(),
        1,
        "the keys typed, nothing more"
    );
    assert!(shows(&h, &saves_as("My Card.flatcraft")));
    click_send(&mut h);
    one_job_done(&mut h, &s);
    assert!(projects.join("My Card.flatcraft").is_file());
}

/// A write that fails at a send says the engine's message plainly, not
/// the kind of its error ("Failed: ").
#[test]
fn a_failed_write_at_a_send_says_why_plainly() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let projects = dir.path().join("Projects");
    std::fs::create_dir_all(&projects).unwrap();
    import_square(&s);
    offer_on(&s, Some(&projects));
    let mut h = file_window(&dir, &s, [1400.0, 900.0]);
    let (go, _held) = hold_then_fail(&s);
    click_send(&mut h);
    let _ = go.send(());
    step_until(&mut h, "the save ends", |h| !app(h).saver.busy());
    h.run_plan();
    let doc_id = s.lock().unwrap().doc().id();
    let error = app_mut(&mut h)
        .ui
        .cut
        .offer_of(doc_id)
        .and_then(|o| o.error.clone())
        .expect("the area says why");
    assert!(
        error.starts_with("Could not save the design: Could not read or write"),
        "{error}"
    );
    assert!(error.ends_with(WAY_OUT_FILE_NEW), "{error}");
    assert!(jobs(&s).is_empty());
}

/// The Send key with the Plan panel folded and a save area that holds Send
/// back says what the compact Send says: the area is not on screen.
#[test]
fn the_send_key_with_the_panel_folded_says_the_compact_reason() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    // No folder yet: the area holds Send back.
    offer_on(&s, None);
    let mut h = file_window(&dir, &s, [1400.0, 900.0]);
    assert!(shows(&h, save_offer::TICK_FILE));
    assert!(send_disabled(&h));
    app_mut(&mut h)
        .ui
        .prepare
        .panels
        .set_collapsed(SidePanel::Cut, true);
    h.run_plan();
    assert!(!shows(&h, save_offer::TICK_FILE));
    assert!(shows(&h, flatcraft::ui::cut::COMPACT_SAVE));
    app_mut(&mut h).ui.toasts.clear();
    let doc = s.lock().unwrap().doc().id();
    let ctx = h.ctx.clone();
    app_mut(&mut h).apply(&ctx, vec![Action::SendKey(doc)]);
    h.run_plan();
    assert!(
        toasted(&h, flatcraft::ui::cut::COMPACT_SAVE),
        "{:?}",
        app(&h)
            .ui
            .toasts
            .iter()
            .map(|t| &t.text)
            .collect::<Vec<_>>()
    );
    assert!(!toasted(&h, NO_FOLDER_FILE));
    assert!(jobs(&s).is_empty());
}

/// A send refused when the save thread gets the session (another tab
/// became active a moment after the click) wrote nothing: it is said as
/// the send's refusal, not as a failed save with a way out.
#[test]
fn a_send_refused_at_the_save_is_no_failed_save() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let projects = dir.path().join("Projects");
    std::fs::create_dir_all(&projects).unwrap();
    import_square(&s);
    offer_on(&s, Some(&projects));
    let mut h = file_window(&dir, &s, [1400.0, 900.0]);
    let doc_id = s.lock().unwrap().doc().id();
    app_mut(&mut h).saver.set_runner(|session, work| {
        // The quick tab switch, then the engine's save and send.
        session
            .lock()
            .unwrap()
            .execute("document.new", json!({}), Origin::User)
            .unwrap();
        let SaveWork::AndSend {
            doc_id,
            plotter_id,
            machine_id,
            only,
            target,
        } = work
        else {
            panic!("a send");
        };
        flatcraft_engine::unlocked::queue_window_send_saving(
            session,
            doc_id,
            &plotter_id,
            machine_id.as_deref(),
            only,
            &target,
        )
        .map(|(id, path)| (Some(id), path))
    });
    app_mut(&mut h).ui.toasts.clear();
    click_send(&mut h);
    step_until(&mut h, "the save ends", |h| !app(h).saver.busy());
    h.run_plan();
    let offer = app_mut(&mut h).ui.cut.offer_of(doc_id).cloned();
    let offer = offer.expect("the area is kept");
    assert_eq!(offer.error, None, "no save failed");
    assert!(!offer.saving);
    let texts: Vec<String> = app(&h).ui.toasts.iter().map(|t| t.text.clone()).collect();
    assert!(
        toasted(&h, flatcraft_engine::unlocked::SEND_NOT_ACTIVE),
        "{texts:?}"
    );
    assert!(
        !texts.iter().any(|t| t.starts_with("Could not save")),
        "{texts:?}"
    );
    assert!(jobs(&s).is_empty());
    assert!(flatcraft_files(&projects).is_empty(), "nothing was written");
}

/// "Use those" with the offer on: the clean, saved design gets the good
/// values as a change, and the new check offers to save that change.
#[test]
fn use_those_with_the_save_offer_open() {
    use flatcraft::ui::recall;
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    test_machine(&s);
    run(&s, "job.set_material", json!({ "id": "cardstock-light" }));
    run(
        &s,
        "steps.apply",
        json!({ "steps": [{ "id": 1, "speed": 3, "force": 18, "passes": 1 }] }),
    );
    run(
        &s,
        "project.save",
        json!({ "path": dir.path().join("Card.flatcraft") }),
    );
    offer_on(&s, Some(dir.path()));
    common::last_good::good_cut(dir.path(), "good", "test-machine", 14, 1, json!({}));
    let old = send(&s);
    let mut h = window(&dir, &s, |a| a);
    off_cut(&mut h);
    assert!(!shows(&h, CHANGES), "a clean design: no save area");
    assert!(!shows(&h, TICK_KNIFE));
    h.get_by_label("Force 18 (last good: 14)");
    h.get_by_role_and_label(Role::Button, recall::USE).click();
    h.run_plan();
    step_until(&mut h, "the new check", |h| {
        app(h)
            .ui
            .start_check
            .cards
            .first()
            .is_some_and(|o| o.job != old)
    });
    h.run_plan();
    assert!(
        shows(&h, CHANGES),
        "the new check offers to save the change"
    );
    let new = app(&h).ui.start_check.cards.first().unwrap().job;
    let runner = s.lock().unwrap().jobs.clone();
    assert_eq!(runner.frozen(new).unwrap().steps[0].force, 14);
    assert_eq!(state(&s, old), JobState::Cancelled);
}

/// "Use those" while the save area shows (a design with no file, and one
/// with unsaved changes): the new check shows the area again, the new job
/// has the good values and the old one is cancelled.
#[test]
fn use_those_while_the_save_area_shows() {
    use flatcraft::ui::recall;
    for saved in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let s = session(&dir);
        import_square(&s);
        test_machine(&s);
        run(&s, "job.set_material", json!({ "id": "cardstock-light" }));
        let values =
            |force: u8| json!({ "steps": [{ "id": 1, "speed": 3, "force": force, "passes": 1 }] });
        if saved {
            run(&s, "steps.apply", values(17));
            run(
                &s,
                "project.save",
                json!({ "path": dir.path().join("Card.flatcraft") }),
            );
        }
        run(&s, "steps.apply", values(18));
        offer_on(&s, Some(dir.path()));
        common::last_good::good_cut(dir.path(), "good", "test-machine", 14, 1, json!({}));
        let area = if saved { CHANGES } else { TICK_KNIFE };
        let old = send(&s);
        let mut h = window(&dir, &s, |a| a);
        off_cut(&mut h);
        assert!(shows(&h, area), "saved {saved}: the area shows");
        h.get_by_label("Force 18 (last good: 14)");
        h.get_by_role_and_label(Role::Button, recall::USE).click();
        h.run_plan();
        step_until(&mut h, "the new check", |h| {
            app(h)
                .ui
                .start_check
                .cards
                .first()
                .is_some_and(|o| o.job != old)
        });
        h.run_plan();
        assert!(shows(&h, area), "saved {saved}: the new check shows it too");
        let new = app(&h).ui.start_check.cards.first().unwrap().job;
        let runner = s.lock().unwrap().jobs.clone();
        assert_eq!(runner.frozen(new).unwrap().steps[0].force, 14);
        assert_eq!(state(&s, old), JobState::Cancelled);
        assert!(is_waiting(&s, new));
    }
}

/// In Jobs, where only the card names the difference (the Plan panel
/// names it too), with the card's "Use those" in view.
fn off_cut(h: &mut AppHarness) {
    app_mut(h).ui.workspace = Workspace::Jobs;
    h.run_plan();
    if let Some(b) = h.query_by_role_and_label(Role::Button, flatcraft::ui::recall::USE) {
        b.scroll_to_me();
        h.run_plan();
    }
}

// ------------------------------------------------- polish (0.3.0)

/// The font the last frame painted the text `text` in.
fn font_of<S>(h: &Harness<'_, S>, text: &str) -> Option<egui::FontId> {
    fn walk(shape: &egui::Shape, text: &str, out: &mut Option<egui::FontId>) {
        match shape {
            egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, text, out)),
            egui::Shape::Text(t) if t.galley.text() == text => {
                *out = t
                    .galley
                    .job
                    .sections
                    .first()
                    .map(|s| s.format.font_id.clone());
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

/// The folder line shows the folder's own name; the whole path is in the
/// row's card, which says how to change it.
#[test]
fn the_folder_line_names_the_last_folder_and_its_card_the_path() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("Crafts").join("Projects");
    std::fs::create_dir_all(&folder).unwrap();
    let mut h = area_of(
        OfferState::no_file("Untitled 1".into(), Some(folder.clone())),
        Where::Knife,
    );
    h.ctx
        .global_style_mut(|st| st.interaction.tooltip_delay = 0.0);
    assert!(h.query_by_label(&folder.display().to_string()).is_none());
    h.get_by_label("Projects").hover();
    for _ in 0..6 {
        h.step();
    }
    let card = format!(
        "Saves into {}. Pick a folder... to change it.",
        folder.display()
    );
    assert!(
        h.query_by_label_contains(&card).is_some(),
        "the card says {card}"
    );
}

/// The heading of a design with unsaved changes is a section title.
#[test]
fn the_changes_heading_is_a_section_title() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("Card.flatcraft");
    let h = area_of(OfferState::changes(file, date(2026, 12, 19)), Where::Knife);
    assert_eq!(
        font_of(&h, CHANGES),
        Some(flatcraft::ui::metrics::section_title())
    );
}

/// Rows of the area sit on the panel's rhythm: `ROW_GAP` between rows,
/// `SPACE_2` between the name field and the line under it.
#[test]
fn the_area_rows_keep_the_row_rhythm() {
    use flatcraft::ui::metrics;
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("Projects");
    std::fs::create_dir_all(&folder).unwrap();
    let h = area_of(
        OfferState::no_file("Untitled 1".into(), Some(folder)),
        Where::Knife,
    );
    let tick = h.get_by_label(TICK_KNIFE).rect();
    let field = h.get_by_label(NAME).rect();
    let under = h.get_by_label(&saves_as("Untitled 1.flatcraft")).rect();
    let folder = h.get_by_label("Projects").rect();
    let gap = |a: egui::Rect, b: egui::Rect| b.top() - a.bottom();
    assert!(
        (gap(tick, field) - metrics::ROW_GAP).abs() < 0.5,
        "{tick:?} {field:?}"
    );
    assert!(
        (gap(field, under) - metrics::SPACE_2).abs() < 0.5,
        "{field:?} {under:?}"
    );
    assert!(
        (gap(under, folder) - metrics::ROW_GAP).abs() < 0.5,
        "{under:?} {folder:?}"
    );
}

/// In the Plan panel the area's values start where the values of Details
/// start: one fitted label column.
#[test]
fn in_the_cut_panel_the_area_lines_up_with_details() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let projects = dir.path().join("Projects");
    std::fs::create_dir_all(&projects).unwrap();
    import_square(&s);
    offer_on(&s, Some(&projects));
    let mut h = file_window(&dir, &s, [1400.0, 900.0]);
    step_until(&mut h, "the plan", |h| h.query_by_label("Paths").is_some());
    h.run_plan();
    let paths = h.get_by_label("Paths").rect();
    let value = h
        .query_all_by_role(Role::Label)
        .map(|n| n.rect())
        .filter(|r| (r.top() - paths.top()).abs() < 0.5 && r.left() > paths.right())
        .map(|r| r.left())
        .fold(f32::INFINITY, f32::min);
    assert!(value.is_finite(), "a value beside Paths");
    let field = h.get_by_label(NAME).rect();
    assert!(
        (field.left() - value).abs() < 0.5,
        "the name field at {} and the Details values at {value}",
        field.left()
    );
}

/// Start cutting dimmed for want of a folder says why under the footer.
#[test]
fn no_folder_says_why_under_the_footer() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    test_machine(&s);
    offer_on(&s, None);
    let _id = send(&s);
    let mut h = window(&dir, &s, |a| a);
    assert!(start_disabled(&h));
    // The line goes with the footer: in view with it.
    h.get_by_label("Pick a folder above to start.")
        .scroll_to_me();
    h.run_plan();
    let start = h
        .get_by_role_and_label(Role::Button, "Start cutting")
        .rect();
    let line = h.get_by_label("Pick a folder above to start.").rect();
    assert!(line.top() >= start.bottom(), "{line:?} under {start:?}");
    assert!(h.ctx.content_rect().contains_rect(line), "{line:?}");
}

// ---------------------------------------------- the last folder in the card

/// The last save folder is looked at once, when the card takes its offer,
/// never again on every frame of Jobs.
#[test]
fn the_last_folder_is_looked_at_once_per_offer() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let projects = dir.path().join("Projects");
    std::fs::create_dir_all(&projects).unwrap();
    import_square(&s);
    test_machine(&s);
    offer_on(&s, Some(&projects));
    let id = send(&s);
    let looks = Arc::new(AtomicUsize::new(0));
    let counted = looks.clone();
    let mut h = window(&dir, &s, move |mut a| {
        a.ui.start_check.folder_check = start_check::FolderCheck(Arc::new(move |p: &Path| {
            counted.fetch_add(1, Ordering::SeqCst);
            p.is_dir()
        }));
        a
    });
    step_until(&mut h, "the folder shows", |h| shows(h, "Projects"));
    assert_eq!(looks.load(Ordering::SeqCst), 1);
    for _ in 0..20 {
        h.step();
    }
    assert_eq!(looks.load(Ordering::SeqCst), 1, "20 frames, no new look");
    // The design changes: the note takes the area's place, with no look.
    import_square(&s);
    step_until(&mut h, "the note", |h| shows(h, CHANGED_HEADING));
    for _ in 0..5 {
        h.step();
    }
    assert_eq!(looks.load(Ordering::SeqCst), 1);
    assert!(is_waiting(&s, id));
}

/// A disk that does not answer never holds the window: the frames go on
/// with no folder yet, the person can pick one, and a late answer fills
/// the line in only while nothing was picked.
#[test]
fn a_disk_that_hangs_never_holds_the_window() {
    for pick in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let s = session(&dir);
        let projects = dir.path().join("Projects");
        let other = dir.path().join("Other");
        std::fs::create_dir_all(&projects).unwrap();
        std::fs::create_dir_all(&other).unwrap();
        import_square(&s);
        test_machine(&s);
        offer_on(&s, Some(&projects));
        let (go, go_rx) = channel::<()>();
        let go_rx = Mutex::new(go_rx);
        let picker = FakePicker::answering([other.clone()]);
        // The disk answers only when the test lets it: on the window's own
        // thread this would run into the 10 s and fail.
        let late = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let timed_out = late.clone();
        // Not `window`: it waits for the disk to answer. The job comes
        // once the window is there, which settles first.
        let clock: Clock = Arc::new(Mutex::new(Instant::now()));
        let c = clock.clone();
        let mut h = harness_with(&dir, s.clone(), move |mut a| {
            a.ui.start_check.folder_check = start_check::FolderCheck(Arc::new(move |p: &Path| {
                if go_rx
                    .lock()
                    .unwrap()
                    .recv_timeout(Duration::from_secs(10))
                    .is_err()
                {
                    timed_out.store(true, std::sync::atomic::Ordering::SeqCst);
                }
                p.is_dir()
            }));
            a.with_file_picker(picker)
                .with_clock(move || *c.lock().unwrap())
        });
        let _id = send(&s);
        app_mut(&mut h).ui.workspace = Workspace::Jobs;
        step_until(&mut h, "the card", |h| shows(h, TICK_KNIFE));
        CLOCK.with(|c| *c.borrow_mut() = Some(clock));
        quiet_over(&mut h);
        assert!(app(&h).ui.start_check.looking());
        assert!(
            !late.load(std::sync::atomic::Ordering::SeqCst),
            "the window waited for the disk"
        );
        assert!(shows(&h, FOLDER_NONE), "no folder yet");
        assert!(start_disabled(&h));
        if pick {
            h.get_by_label(PICK_FOLDER).click();
            h.step();
            step_until(&mut h, "the picked folder", |h| shows(h, "Other"));
        }
        go.send(()).unwrap();
        if pick {
            for _ in 0..40 {
                h.step();
                std::thread::sleep(Duration::from_millis(5));
            }
            assert!(shows(&h, "Other"), "the person's pick stays");
        } else {
            step_until(&mut h, "the last folder", |h| shows(h, "Projects"));
            step_until(&mut h, "Start", |h| !start_disabled(h));
        }
    }
}

/// The first start with File Output only: no folder is remembered, and the
/// button above Send opens the picker. Cancel changes nothing; the folder
/// goes to the design that asked for it, and Send works.
#[test]
fn pick_a_folder_above_send_works_on_the_first_start() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    offer_on(&s, None);
    let projects = dir.path().join("Projects");
    std::fs::create_dir_all(&projects).unwrap();
    let picker = common::FakePicker::default();
    let p = picker.clone();
    let mut h = harness_with(&dir, s.clone(), move |a| a.with_file_picker(p));
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    h.run_plan();
    let ready = |h: &AppHarness| {
        h.query_all_by_label_contains("Send to")
            .find(|n| n.accesskit_node().role() == Role::Button)
            .is_some_and(|n| !n.accesskit_node().is_disabled())
    };
    assert!(shows(&h, FOLDER_NONE) && !ready(&h));
    // Cancel.
    press(&mut h, PICK_FOLDER);
    h.run_plan();
    assert_eq!(*picker.kinds.lock().unwrap(), ["pick_folder"]);
    assert!(shows(&h, FOLDER_NONE) && !ready(&h));
    picker.answers.lock().unwrap().push(projects.clone());
    press(&mut h, PICK_FOLDER);
    h.run_plan();
    assert_eq!(picker.kinds.lock().unwrap().len(), 2, "asked once a click");
    assert!(shows(&h, "Projects") && ready(&h));
    let request = picker.requests.lock().unwrap()[1].clone();
    assert_eq!(request.title, PICKER_TITLE);
    // Send writes the project and the file.
    let send = h
        .query_all_by_label_contains("Send to")
        .find(|n| n.accesskit_node().role() == Role::Button)
        .unwrap();
    send.click();
    step_until(&mut h, "the project is saved", |_| {
        std::fs::read_dir(&projects).unwrap().count() == 1
    });
}

/// A picker during which an agent brings another tab to the front.
struct SwitchesTabs(SharedSession, PathBuf);

impl flatcraft::ui::files::FilePicker for SwitchesTabs {
    fn pick_file(&mut self, _: &flatcraft::ui::files::FileRequest) -> Option<PathBuf> {
        None
    }
    fn pick_files(&mut self, _: &flatcraft::ui::files::FileRequest) -> Vec<PathBuf> {
        Vec::new()
    }
    fn save_file(&mut self, _: &flatcraft::ui::files::FileRequest) -> Option<PathBuf> {
        None
    }
    fn pick_folder(&mut self, _: &flatcraft::ui::files::FileRequest) -> Option<PathBuf> {
        run(&self.0, "document.new", json!({}));
        import_square(&self.0);
        Some(self.1.clone())
    }
}

/// The folder goes to the design whose button was clicked, also when another
/// tab is in front by the time the answer comes.
#[test]
fn the_folder_goes_to_the_design_that_asked() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    offer_on(&s, None);
    let projects = dir.path().join("Projects");
    std::fs::create_dir_all(&projects).unwrap();
    let picker = SwitchesTabs(s.clone(), projects.clone());
    let mut h = harness_with(&dir, s.clone(), move |a| a.with_file_picker(picker));
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    h.run_plan();
    let asked = s.lock().unwrap().doc().id();
    press(&mut h, PICK_FOLDER);
    h.run_plan();
    let front = s.lock().unwrap().doc().id();
    assert_ne!(front, asked);
    let offers = &mut app_mut(&mut h).ui.cut;
    assert_eq!(offers.offer_of(asked).unwrap().folder, Some(projects));
    assert_eq!(offers.offer_of(front).and_then(|o| o.folder.clone()), None);
}
