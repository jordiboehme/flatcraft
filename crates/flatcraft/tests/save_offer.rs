//! The save offer before a send, in the window: the save bookkeeping, and
//! the save area of the start check and of a file send (a design without
//! a file gets a tick box, a name and a folder; a design with unsaved
//! changes gets three choices). The save runs on a worker of its own,
//! never on the UI thread.

mod common;

use std::path::{Path, PathBuf};
use std::sync::mpsc::channel;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use common::{app_mut, harness, import_square, session, wait_for_long};
use egui::Key;
use egui::accesskit::Toggled;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use flatcraft::ui::Action;
use flatcraft::ui::save_offer::{self, *};
use flatcraft::ui::theme::Tokens;
use flatcraft_device::PresetInfo;
use flatcraft_engine::jobs::JobId;
use flatcraft_engine::jobs::state::{CheckReason, JobState};
use flatcraft_engine::machines::Machines;
use flatcraft_engine::prefs::Preferences;
use flatcraft_engine::save_offer::{NO_NAME, SaveTarget};
use flatcraft_engine::session::{Origin, SaveWriteHook};
use flatcraft_mcp::SharedSession;
use jiff::civil::date;
use serde_json::json;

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
    let mut h = Harness::builder()
        .with_size([480.0, 640.0])
        .with_context_setup(flatcraft::ui::fonts::install)
        .build_ui_state(
            move |ui, st: &mut OfferState| {
                let t = Tokens::dark();
                save_offer::area(ui, &t, st, at);
            },
            st,
        );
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
    assert!(
        h.query_by_label(&folder.display().to_string()).is_some(),
        "the folder is shown"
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
    assert_eq!(
        save_failed("the disk is full", WAY_OUT_KNIFE_NEW),
        "Could not save the design: the disk is full. Nothing started. Untick Save it before the knife moves to start without saving."
    );
    // A reason that is a sentence of its own keeps one full stop.
    assert_eq!(
        save_failed(NO_NAME, WAY_OUT_FILE_NEW),
        "Could not save the design: Type a file name first. Nothing was sent. Untick Save it before sending to send without saving."
    );
    assert!(!include_str!("../src/ui/save_offer.rs").contains('\u{2014}'));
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

/// A test machine picked for the document.
fn test_machine(s: &SharedSession) {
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
        if start.elapsed() > Duration::from_secs(5) {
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
