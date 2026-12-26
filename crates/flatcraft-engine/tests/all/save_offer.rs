//! The save offer at send: a frozen job remembers its document at the
//! click, and the cut log names the file it was saved to or flags the
//! changes that were not saved.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use flatcraft_device::{PresetInfo, ProfileStore};
use flatcraft_engine::cutlog::{self, CutEntry};
use flatcraft_engine::jobs::runner::{ONLY_THE_PERSON_SAVES, SAVE_RUNNING, STARTED_ALREADY};
use flatcraft_engine::jobs::state::DocAtClick;
use flatcraft_engine::jobs::{CheckReason, JobId, JobRunner, JobState};
use flatcraft_engine::machines::{MachineId, Machines};
use flatcraft_engine::prefs::Preferences;
use flatcraft_engine::save_offer::{
    CHANGED_SINCE_SEND, JobOffer, SaveTarget, folder_gone, job_offer, save_for_job,
};
use flatcraft_engine::session::{CommandError, Origin, SaveWriteHook, Session};
use serde_json::json;

const SQUARE: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="100mm" viewBox="0 0 100 100"><rect x="20" y="20" width="30" height="30"/></svg>"#;
const SMALL: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="100mm" viewBox="0 0 100 100"><rect x="60" y="60" width="10" height="10"/></svg>"#;

struct Bench {
    config: tempfile::TempDir,
    /// The output folder of File Output, and a place for project files.
    out: tempfile::TempDir,
    s: Mutex<Session>,
}

/// A session with File Output (saving into a temp folder) and the test
/// machine "Bench", developer on, with a window, and a square on the mat.
fn bench() -> Bench {
    let config = tempfile::tempdir().unwrap();
    let out = tempfile::tempdir().unwrap();
    let mut m = Machines::seeded(Some(out.path().to_path_buf()));
    m.add(
        &PresetInfo {
            id: "test-machine".into(),
            name: "Bench".into(),
            system: true,
            inherits: None,
            simulator: false,
            developer: true,
            import_hint: None,
        },
        false,
    );
    m.save(config.path()).unwrap();
    let profiles = ProfileStore::load(config.path()).unwrap();
    let prefs = Preferences {
        developer: true,
        ..Preferences::default()
    };
    let mut s = Session::new(profiles, prefs, true, config.path().to_path_buf());
    s.execute(
        "object.import_svg",
        json!({ "svg": SQUARE, "name": "square" }),
        Origin::User,
    )
    .unwrap();
    Bench {
        config,
        out,
        s: Mutex::new(s),
    }
}

impl Bench {
    fn machine(&self, name: &str) -> MachineId {
        self.s
            .lock()
            .unwrap()
            .machines
            .list
            .iter()
            .find(|m| m.name == name)
            .unwrap_or_else(|| panic!("no machine {name}"))
            .id
            .clone()
    }

    fn runner(&self) -> Arc<JobRunner> {
        Arc::clone(&self.s.lock().unwrap().jobs)
    }

    fn run(&self, id: &str, params: serde_json::Value, origin: Origin) -> serde_json::Value {
        self.s
            .lock()
            .unwrap()
            .execute(id, params, origin)
            .unwrap_or_else(|e| panic!("{id} failed: {e}"))
    }

    fn save(&self, path: &PathBuf) {
        self.run("project.save", json!({ "path": path }), Origin::User);
    }

    /// Adds a second square: the document has unsaved changes.
    fn edit(&self) {
        self.run(
            "object.import_svg",
            json!({ "svg": SMALL, "name": "small" }),
            Origin::User,
        );
        assert!(self.s.lock().unwrap().doc().dirty);
    }

    fn last_entry(&self) -> CutEntry {
        let log = cutlog::read(self.config.path());
        assert_eq!(log.entries.len(), 1, "{:#?}", log.entries);
        log.entries.last().unwrap().clone()
    }

    /// Job `id` once it waits at the start check of its first step.
    fn waiting(&self, id: JobId) -> u64 {
        match self.runner().wait_settled(id).unwrap().state {
            JobState::Waiting(c) => {
                assert_eq!(c.step_index, 0);
                assert_eq!(c.reason, CheckReason::Start);
                c.number
            }
            other => panic!("not waiting: {other:?}"),
        }
    }

    /// The person starts job `id` at its first check; waits until it is done.
    fn start_and_finish(&self, id: JobId) {
        let r = self.runner();
        let number = self.waiting(id);
        r.start_if(id, number, 0, &CheckReason::Start, Origin::User, false)
            .unwrap();
        assert_eq!(r.wait_finished(id).unwrap().state, JobState::Done);
    }
}

/// Sends the active document to `machine` by `origin`: click and freeze
/// under the session lock, submit after it is released.
fn send_to(s: &Mutex<Session>, machine: &MachineId, origin: Origin) -> JobId {
    let ready = {
        let g = s.lock().unwrap();
        let doc_id = g.doc().id();
        flatcraft_engine::jobs::send::click(&g, doc_id, Some(&machine.0), None, None, origin)
            .unwrap_or_else(|e| panic!("click failed: {e}"))
            .freeze(None)
            .unwrap_or_else(|e| panic!("freeze failed: {e}"))
    };
    ready.submit()
}

#[test]
fn a_job_remembers_its_document_at_the_click() {
    let b = bench();
    let p = b.out.path().join("Card.flatcraft");
    b.save(&p);
    b.edit();
    let (doc_id, revision) = {
        let g = b.s.lock().unwrap();
        (g.doc().id(), g.doc().revision())
    };
    let id = send_to(&b.s, &b.machine("Bench"), Origin::User);
    assert_eq!(
        b.runner().frozen(id).unwrap().at_click,
        Some(DocAtClick {
            doc_id,
            revision,
            dirty: true,
        })
    );
}

#[test]
fn an_agents_send_of_a_changed_document_logs_unsaved_changes() {
    let b = bench();
    let p = b.out.path().join("Card.flatcraft");
    b.save(&p);
    b.edit();
    let before = std::fs::read(&p).unwrap();
    let file_output = b.machine(flatcraft_engine::machines::SEED_NAME);
    b.run(
        "job.send",
        json!({ "machine_id": file_output.0 }),
        Origin::Agent,
    );
    let entry = b.last_entry();
    assert_eq!(entry.path, Some(p.clone()));
    assert!(entry.unsaved_changes);
    assert_eq!(
        std::fs::read(&p).unwrap(),
        before,
        "an agent's send never saves"
    );
}

#[test]
fn a_clean_document_logs_no_unsaved_changes() {
    let b = bench();
    let p = b.out.path().join("Card.flatcraft");
    b.save(&p);
    let file_output = b.machine(flatcraft_engine::machines::SEED_NAME);
    b.run(
        "job.send",
        json!({ "machine_id": file_output.0 }),
        Origin::User,
    );
    let entry = b.last_entry();
    assert_eq!(entry.path, Some(p));
    assert!(!entry.unsaved_changes);
}

#[test]
fn note_saved_names_the_saved_file_in_the_entry() {
    let b = bench();
    let id = send_to(&b.s, &b.machine("Bench"), Origin::User);
    b.waiting(id);
    let card = b.out.path().join("Card.flatcraft");
    let r = b.runner();
    r.note_saved(id, card.clone(), Origin::User).unwrap();
    assert_eq!(r.saved_path(id), Some(card.clone()));
    b.start_and_finish(id);
    let entry = b.last_entry();
    assert_eq!(entry.path, Some(card));
    assert_eq!(entry.document, "Card");
    assert!(!entry.unsaved_changes);
}

#[test]
fn note_saved_refuses_agents_and_started_jobs() {
    let b = bench();
    let id = send_to(&b.s, &b.machine("Bench"), Origin::User);
    b.waiting(id);
    let card = b.out.path().join("Card.flatcraft");
    let r = b.runner();
    assert_eq!(
        r.note_saved(id, card.clone(), Origin::Agent),
        Err(CommandError::Refused(ONLY_THE_PERSON_SAVES.into()))
    );
    assert_eq!(r.saved_path(id), None);
    b.start_and_finish(id);
    assert_eq!(
        r.note_saved(id, card.clone(), Origin::User),
        Err(CommandError::Refused(STARTED_ALREADY.into()))
    );
    assert!(matches!(
        r.note_saved(JobId(999_999), card, Origin::User),
        Err(CommandError::NotFound(_))
    ));
}

#[test]
fn a_changed_design_saved_for_its_job_logs_no_unsaved_changes() {
    let b = bench();
    let p = b.out.path().join("Card.flatcraft");
    b.save(&p);
    b.edit();
    let id = send_to(&b.s, &b.machine("Bench"), Origin::User);
    b.waiting(id);
    assert!(b.runner().frozen(id).unwrap().at_click.unwrap().dirty);
    b.runner().note_saved(id, p.clone(), Origin::User).unwrap();
    b.start_and_finish(id);
    let entry = b.last_entry();
    assert_eq!(entry.path, Some(p));
    assert!(!entry.unsaved_changes);
}

#[test]
fn a_design_without_a_file_logs_no_unsaved_changes() {
    let b = bench();
    assert!(b.s.lock().unwrap().doc().dirty);
    assert_eq!(b.s.lock().unwrap().doc().path, None);
    let id = send_to(&b.s, &b.machine("Bench"), Origin::User);
    b.waiting(id);
    b.start_and_finish(id);
    let entry = b.last_entry();
    assert_eq!(entry.path, None);
    assert!(!entry.unsaved_changes);
}

// Part 9 Task 3: saving a design for a send.

impl Bench {
    /// What the start check offers for job `id` now.
    fn offer(&self, id: JobId) -> JobOffer {
        let r = self.runner();
        let job = r.frozen(id).expect("planned");
        let noted = r.saved_path(id);
        let g = self.s.lock().unwrap();
        let live = job
            .at_click
            .and_then(|at| g.docs.iter().find(|d| d.id() == at.doc_id));
        job_offer(&job, noted.as_deref(), live)
    }

    fn live_path(&self) -> Option<PathBuf> {
        self.s.lock().unwrap().doc().path.clone()
    }

    fn live_dirty(&self) -> bool {
        self.s.lock().unwrap().doc().dirty
    }

    fn objects(&self) -> usize {
        self.s.lock().unwrap().doc().document.objects.len()
    }

    fn hook(&self, f: impl Fn(&Path) + Send + Sync + 'static) {
        self.s.lock().unwrap().save_write_hook = Some(SaveWriteHook(Arc::new(f)));
    }
}

/// A design saved to `Card.flatcraft` in the output folder, then changed.
fn saved_and_changed(b: &Bench) -> PathBuf {
    let p = b.out.path().join("Card.flatcraft");
    b.save(&p);
    b.edit();
    p
}

fn loaded_objects(p: &Path) -> usize {
    flatcraft_core::project::load(p).unwrap().objects.len()
}

#[test]
fn save_the_changes_writes_the_job_as_clicked() {
    let b = bench();
    let p = saved_and_changed(&b);
    let at_click = b.objects();
    let id = send_to(&b.s, &b.machine("Bench"), Origin::User);
    b.waiting(id);
    assert_eq!(save_for_job(&b.s, id, &SaveTarget::Over), Ok(p.clone()));
    assert_eq!(loaded_objects(&p), at_click);
    assert_eq!(b.live_path(), Some(p.clone()));
    assert!(!b.live_dirty());
    b.start_and_finish(id);
    let entry = b.last_entry();
    assert_eq!(entry.path, Some(p));
    assert!(!entry.unsaved_changes);
}

#[test]
fn an_edit_after_the_click_is_never_saved_for_the_job() {
    let b = bench();
    let p = saved_and_changed(&b);
    let id = send_to(&b.s, &b.machine("Bench"), Origin::User);
    b.waiting(id);
    let before = std::fs::read(&p).unwrap();
    b.run(
        "object.import_svg",
        json!({ "svg": SQUARE, "name": "later" }),
        Origin::User,
    );
    assert_eq!(
        save_for_job(&b.s, id, &SaveTarget::Over),
        Err(CommandError::Refused(CHANGED_SINCE_SEND.into()))
    );
    assert_eq!(std::fs::read(&p).unwrap(), before);
    assert_eq!(b.offer(id), JobOffer::Changed);
}

#[test]
fn save_as_a_new_file_moves_the_document_to_the_copy() {
    let b = bench();
    let p = saved_and_changed(&b);
    let before = std::fs::read(&p).unwrap();
    let id = send_to(&b.s, &b.machine("Bench"), Origin::User);
    b.waiting(id);
    let dir = b.out.path().to_path_buf();
    let copy = dir.join("Card 2026-12-18.flatcraft");
    assert_eq!(
        save_for_job(
            &b.s,
            id,
            &SaveTarget::NewFile {
                folder: dir,
                name: "Card 2026-12-18".into(),
            },
        ),
        Ok(copy.clone())
    );
    assert_eq!(std::fs::read(&p).unwrap(), before);
    assert_eq!(b.live_path(), Some(copy.clone()));
    b.start_and_finish(id);
    let entry = b.last_entry();
    assert_eq!(entry.document, "Card 2026-12-18");
    assert_eq!(entry.path, Some(copy));
}

#[test]
fn a_document_without_a_file_becomes_the_saved_file() {
    let b = bench();
    let id = send_to(&b.s, &b.machine("Bench"), Origin::User);
    b.waiting(id);
    let folder = b.out.path().join("Projects");
    std::fs::create_dir(&folder).unwrap();
    let want = folder.join("Untitled 1.flatcraft");
    assert_eq!(
        save_for_job(
            &b.s,
            id,
            &SaveTarget::NewFile {
                folder,
                name: "Untitled 1".into(),
            },
        ),
        Ok(want.clone())
    );
    assert!(want.is_file());
    assert_eq!(b.live_path(), Some(want));
    assert!(!b.live_dirty());
}

#[test]
fn a_failed_save_keeps_the_job_waiting() {
    // A folder that is a regular file.
    let b = bench();
    let p = saved_and_changed(&b);
    let id = send_to(&b.s, &b.machine("Bench"), Origin::User);
    b.waiting(id);
    let not_a_folder = b.out.path().join("plain.txt");
    std::fs::write(&not_a_folder, b"x").unwrap();
    assert_eq!(
        save_for_job(
            &b.s,
            id,
            &SaveTarget::NewFile {
                folder: not_a_folder.clone(),
                name: "Card".into(),
            },
        ),
        Err(CommandError::Refused(folder_gone(&not_a_folder)))
    );
    b.waiting(id);
    b.start_and_finish(id);
    let entry = b.last_entry();
    assert_eq!(entry.path, Some(p));
    assert!(entry.unsaved_changes);

    // The folder of the file is gone.
    let b = bench();
    let folder = b.out.path().join("gone");
    std::fs::create_dir(&folder).unwrap();
    let p = folder.join("Card.flatcraft");
    b.save(&p);
    b.edit();
    let id = send_to(&b.s, &b.machine("Bench"), Origin::User);
    b.waiting(id);
    std::fs::remove_dir_all(&folder).unwrap();
    let r = save_for_job(&b.s, id, &SaveTarget::Over);
    assert!(matches!(r, Err(CommandError::Failed(_))), "{r:?}");
    b.waiting(id);
    b.start_and_finish(id);
    let entry = b.last_entry();
    assert_eq!(entry.path, Some(p));
    assert!(entry.unsaved_changes);
}

/// An SVG file imported as a linked source: the first save moves its link.
fn import_linked(b: &Bench) {
    let svg = b.out.path().join("linked.svg");
    std::fs::write(&svg, SMALL).unwrap();
    b.run("object.import", json!({ "path": svg }), Origin::User);
}

#[test]
fn job_offer_follows_the_live_document() {
    // Unsaved at the click.
    let b = bench();
    let id = send_to(&b.s, &b.machine("Bench"), Origin::User);
    b.waiting(id);
    assert_eq!(b.offer(id), JobOffer::NoFile);
    // A closed document.
    let job = b.runner().frozen(id).unwrap();
    assert_eq!(job_offer(&job, None, None), JobOffer::None);

    // No file at the click, then edited.
    let b = bench();
    let id = send_to(&b.s, &b.machine("Bench"), Origin::User);
    b.waiting(id);
    b.edit();
    assert_eq!(b.offer(id), JobOffer::Changed);

    // Saved, then changed at the click.
    let b = bench();
    let p = saved_and_changed(&b);
    let id = send_to(&b.s, &b.machine("Bench"), Origin::User);
    b.waiting(id);
    assert_eq!(b.offer(id), JobOffer::Changes(p));

    // A clean click.
    let b = bench();
    b.save(&b.out.path().join("Clean.flatcraft"));
    let id = send_to(&b.s, &b.machine("Bench"), Origin::User);
    b.waiting(id);
    assert_eq!(b.offer(id), JobOffer::None);

    // Unsaved at the click, then saved by project.save with no edit, on a
    // design with a linked file: the save moves the link and raises the
    // revision.
    let b = bench();
    import_linked(&b);
    let id = send_to(&b.s, &b.machine("Bench"), Origin::User);
    b.waiting(id);
    let at = b.runner().frozen(id).unwrap().at_click.unwrap();
    let path = b.out.path().join("Later.flatcraft");
    b.save(&path);
    assert_ne!(
        b.s.lock().unwrap().doc().revision(),
        at.revision,
        "the first save moved the link"
    );
    assert_eq!(b.offer(id), JobOffer::Adopt(path));

    // After save_for_job, the noted path: no offer, also on a linked design.
    let b = bench();
    import_linked(&b);
    let id = send_to(&b.s, &b.machine("Bench"), Origin::User);
    b.waiting(id);
    let at = b.runner().frozen(id).unwrap().at_click.unwrap();
    let saved = save_for_job(
        &b.s,
        id,
        &SaveTarget::NewFile {
            folder: b.out.path().to_path_buf(),
            name: "Linked".into(),
        },
    )
    .unwrap();
    assert_ne!(b.s.lock().unwrap().doc().revision(), at.revision);
    assert_eq!(b.runner().saved_path(id), Some(saved));
    assert_eq!(b.offer(id), JobOffer::None);

    // An agent's job.
    let b = bench();
    saved_and_changed(&b);
    let id = send_to(&b.s, &b.machine("Bench"), Origin::Agent);
    b.waiting(id);
    assert_eq!(b.offer(id), JobOffer::None);
}

#[test]
fn an_agents_job_is_never_saved() {
    let b = bench();
    let id = send_to(&b.s, &b.machine("Bench"), Origin::Agent);
    b.waiting(id);
    let dir = tempfile::tempdir().unwrap();
    let refused = Err(CommandError::Refused(ONLY_THE_PERSON_SAVES.into()));
    assert_eq!(save_for_job(&b.s, id, &SaveTarget::Over), refused);
    assert_eq!(
        save_for_job(
            &b.s,
            id,
            &SaveTarget::NewFile {
                folder: dir.path().to_path_buf(),
                name: "Card".into(),
            },
        ),
        refused
    );
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    assert_eq!(b.live_path(), None);
}

#[test]
fn a_job_cancelled_while_saving_keeps_the_saved_file() {
    let b = bench();
    let id = send_to(&b.s, &b.machine("Bench"), Origin::User);
    b.waiting(id);
    let runner = b.runner();
    b.hook(move |_| runner.cancel(id));
    let want = b.out.path().join("Card.flatcraft");
    assert_eq!(
        save_for_job(
            &b.s,
            id,
            &SaveTarget::NewFile {
                folder: b.out.path().to_path_buf(),
                name: "Card".into(),
            },
        ),
        Ok(want.clone())
    );
    assert!(want.is_file());
    assert_eq!(b.live_path(), Some(want));
    assert_eq!(
        b.runner().wait_finished(id).unwrap().state,
        JobState::Cancelled
    );
    assert!(cutlog::read(b.config.path()).entries.is_empty());
}

#[test]
fn a_file_send_saves_first_and_queues_after() {
    let b = bench();
    let dir = b.out.path().join("projects");
    std::fs::create_dir(&dir).unwrap();
    let doc_id = b.s.lock().unwrap().doc().id();
    let (id, path) = flatcraft_engine::unlocked::queue_window_send_saving(
        &b.s,
        doc_id,
        flatcraft_engine::machines::SEED_PROFILE,
        None,
        None,
        &SaveTarget::NewFile {
            folder: dir.clone(),
            name: "Tags".into(),
        },
    )
    .unwrap();
    let want = dir.join("Tags.flatcraft");
    assert_eq!(path, want);
    assert_eq!(b.runner().wait_finished(id).unwrap().state, JobState::Done);
    assert!(want.is_file());
    let outputs: Vec<String> = std::fs::read_dir(b.out.path())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| n != "projects")
        .collect();
    assert!(
        !outputs.is_empty() && outputs.iter().all(|n| n.starts_with("Tags")),
        "{outputs:?}"
    );
    let entry = b.last_entry();
    assert_eq!(entry.path, Some(want));
    assert!(!entry.unsaved_changes);
    assert!(!b.live_dirty());
}

#[test]
fn a_failed_file_send_save_queues_nothing() {
    let b = bench();
    let not_a_folder = b.out.path().join("plain.txt");
    std::fs::write(&not_a_folder, b"x").unwrap();
    let doc_id = b.s.lock().unwrap().doc().id();
    let r = flatcraft_engine::unlocked::queue_window_send_saving(
        &b.s,
        doc_id,
        flatcraft_engine::machines::SEED_PROFILE,
        None,
        None,
        &SaveTarget::NewFile {
            folder: not_a_folder,
            name: "Tags".into(),
        },
    );
    assert!(r.is_err(), "{r:?}");
    assert!(b.runner().jobs().is_empty());
    assert_eq!(b.live_path(), None);
}

// R6: no agent start while the job's save runs.

const CAMEO2: &str = "silhouette-cameo-2";

/// A session with one USB Cameo 2 on a fake finder, "Allow agents to
/// start cuts" on, a square on the mat, and the person's job (the design
/// has no file) waiting at its start check.
struct Usb {
    config: tempfile::TempDir,
    out: tempfile::TempDir,
    s: Mutex<Session>,
    id: JobId,
}

fn usb() -> Usb {
    use flatcraft_device::link::fake::{FakeEvent, FakeFinder};
    use flatcraft_device::link::{Finder, Found};
    let config = tempfile::tempdir().unwrap();
    let out = tempfile::tempdir().unwrap();
    let mut m = Machines::seeded(Some(out.path().to_path_buf()));
    m.add_with_serial(
        &PresetInfo {
            id: CAMEO2.into(),
            name: "Cameo".into(),
            system: true,
            inherits: None,
            simulator: false,
            developer: false,
            import_hint: None,
        },
        false,
        Some("SER1".into()),
    );
    m.save(config.path()).unwrap();
    let prefs = Preferences {
        allow_agent_cuts: true,
        ..Preferences::default()
    };
    prefs.save(config.path()).unwrap();
    let found = Found {
        strings: Default::default(),
        vid: 0x0b4d,
        pid: 0x112b,
        serial: Some("SER1".into()),
        port: "usb-1".into(),
    };
    let finder = Arc::new(FakeFinder::new(vec![(
        found,
        vec![FakeEvent::status("0"), FakeEvent::status("0")],
    )]));
    let profiles = ProfileStore::load(config.path()).unwrap();
    let mut s = Session::with_finder(
        profiles,
        prefs,
        false,
        config.path().to_path_buf(),
        finder as Arc<dyn Finder>,
    );
    s.execute("job.set_plotter", json!({ "id": CAMEO2 }), Origin::User)
        .unwrap();
    s.execute(
        "object.import_svg",
        json!({ "svg": SQUARE, "name": "square" }),
        Origin::User,
    )
    .unwrap();
    let r = s.execute("job.send", json!({}), Origin::User).unwrap();
    let id = JobId(r["job_id"].as_u64().unwrap());
    match s.jobs.wait_settled(id).unwrap().state {
        JobState::Waiting(c) => assert_eq!(c.step_index, 0),
        other => panic!("not waiting: {other:?}"),
    }
    Usb {
        config,
        out,
        s: Mutex::new(s),
        id,
    }
}

impl Usb {
    fn agent_start(&self) -> Result<serde_json::Value, CommandError> {
        flatcraft_engine::unlocked::execute(
            &self.s,
            "jobs.start",
            json!({ "id": self.id.0 }),
            Origin::Agent,
        )
    }

    fn runner(&self) -> Arc<JobRunner> {
        Arc::clone(&self.s.lock().unwrap().jobs)
    }

    fn is_waiting(&self) -> bool {
        matches!(
            self.runner().get(self.id).unwrap().state,
            JobState::Waiting(_)
        )
    }
}

#[test]
fn an_agents_start_waits_while_the_job_is_saved() {
    use std::sync::mpsc::channel;
    let u = usb();
    let (entered_tx, entered) = channel::<()>();
    let (go, go_rx) = channel::<()>();
    let once = Mutex::new(Some((entered_tx, go_rx)));
    u.s.lock().unwrap().save_write_hook = Some(SaveWriteHook(Arc::new(move |_: &Path| {
        if let Some((entered_tx, go_rx)) = once.lock().unwrap().take() {
            entered_tx.send(()).unwrap();
            go_rx.recv().unwrap();
        }
    })));
    let target = SaveTarget::NewFile {
        folder: u.out.path().to_path_buf(),
        name: "Card".into(),
    };
    let want = u.out.path().join("Card.flatcraft");
    // The write is let go before anything is asserted, so a failure never
    // leaves the save waiting.
    let (started, waiting, saved) = std::thread::scope(|sc| {
        let save = sc.spawn(|| save_for_job(&u.s, u.id, &target));
        entered.recv().unwrap();
        let started = u.agent_start();
        let waiting = u.is_waiting();
        go.send(()).unwrap();
        (started, waiting, save.join().unwrap())
    });
    assert_eq!(started, Err(CommandError::Refused(SAVE_RUNNING.into())));
    assert!(waiting);
    assert_eq!(saved, Ok(want.clone()));
    u.agent_start().unwrap();
    assert_eq!(
        u.runner().wait_finished(u.id).unwrap().state,
        JobState::Done
    );
    let log = cutlog::read(u.config.path());
    assert_eq!(log.entries.last().unwrap().path, Some(want));

    // A failed save clears the mark too.
    let u = usb();
    let not_a_folder = u.out.path().join("plain.txt");
    std::fs::write(&not_a_folder, b"x").unwrap();
    assert!(
        save_for_job(
            &u.s,
            u.id,
            &SaveTarget::NewFile {
                folder: not_a_folder,
                name: "Card".into(),
            },
        )
        .is_err()
    );
    u.agent_start().unwrap();
    assert_eq!(
        u.runner().wait_finished(u.id).unwrap().state,
        JobState::Done
    );
}

// Boy scout from the Task 3 review.

#[test]
fn a_new_file_never_replaces_a_file_that_appears_meanwhile() {
    use std::io::Write;
    let b = bench();
    let id = send_to(&b.s, &b.machine("Bench"), Origin::User);
    b.waiting(id);
    let want = b.out.path().join("Card.flatcraft");
    // Another program creates the chosen file while the project is written.
    let theirs = Arc::new(Mutex::new(None));
    let seen = Arc::clone(&theirs);
    b.hook(move |p| {
        let made = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(p)
            .and_then(|mut f| f.write_all(b"theirs"));
        *seen.lock().unwrap() = Some(made.map_err(|e| e.kind()));
    });
    let saved = save_for_job(
        &b.s,
        id,
        &SaveTarget::NewFile {
            folder: b.out.path().to_path_buf(),
            name: "Card".into(),
        },
    );
    assert_eq!(saved, Ok(want.clone()));
    assert_eq!(
        theirs.lock().unwrap().take(),
        Some(Err(std::io::ErrorKind::AlreadyExists)),
        "the name was free while the project was written"
    );
    assert_eq!(loaded_objects(&want), 1);
}

#[test]
fn a_failed_new_file_write_leaves_no_file_behind() {
    let b = bench();
    let id = send_to(&b.s, &b.machine("Bench"), Origin::User);
    b.waiting(id);
    b.hook(|_| panic!("the disk is full"));
    let r = save_for_job(
        &b.s,
        id,
        &SaveTarget::NewFile {
            folder: b.out.path().to_path_buf(),
            name: "Card".into(),
        },
    );
    assert!(matches!(r, Err(CommandError::Failed(_))), "{r:?}");
    let names: Vec<_> = std::fs::read_dir(b.out.path())
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert!(names.is_empty(), "{names:?}");
    assert_eq!(b.live_path(), None);
}

#[test]
fn the_save_mark_counts_every_save_of_a_job() {
    let b = bench();
    let id = send_to(&b.s, &b.machine("Bench"), Origin::User);
    b.waiting(id);
    let r = b.runner();
    r.begin_saving(id).unwrap();
    r.begin_saving(id).unwrap();
    r.end_saving(id);
    assert!(r.is_saving(id), "one save still runs");
    r.end_saving(id);
    assert!(!r.is_saving(id));
}

#[test]
fn a_refused_save_never_clears_another_saves_mark() {
    let b = bench();
    let id = send_to(&b.s, &b.machine("Bench"), Origin::Agent);
    b.waiting(id);
    let r = b.runner();
    // Another save of the job holds the mark.
    r.begin_saving(id).unwrap();
    assert_eq!(
        save_for_job(&b.s, id, &SaveTarget::Over),
        Err(CommandError::Refused(ONLY_THE_PERSON_SAVES.into()))
    );
    assert!(r.is_saving(id));
}

#[test]
fn saved_from_is_cleared_when_the_design_changes_during_the_write() {
    use std::sync::mpsc::channel;
    let b = bench();
    let p = b.out.path().join("Card.flatcraft");
    b.save(&p);
    assert!(b.s.lock().unwrap().doc().saved_from.is_some());
    b.edit();
    let (entered_tx, entered) = channel::<()>();
    let (go, go_rx) = channel::<()>();
    let once = Mutex::new(Some((entered_tx, go_rx)));
    b.hook(move |_| {
        if let Some((entered_tx, go_rx)) = once.lock().unwrap().take() {
            entered_tx.send(()).unwrap();
            go_rx.recv().unwrap();
        }
    });
    let saved = std::thread::scope(|sc| {
        let save = sc.spawn(|| {
            flatcraft_engine::commands::project::save_unlocked(
                &b.s,
                json!({ "path": p }),
                Origin::User,
            )
        });
        entered.recv().unwrap();
        let edited = b.s.lock().unwrap().execute(
            "object.import_svg",
            json!({ "svg": SQUARE, "name": "meanwhile" }),
            Origin::User,
        );
        go.send(()).unwrap();
        (edited, save.join().unwrap())
    });
    saved.0.unwrap();
    saved.1.unwrap();
    let g = b.s.lock().unwrap();
    assert!(g.doc().dirty);
    assert_eq!(g.doc().saved_from, None);
}

#[test]
fn a_failed_file_send_write_queues_nothing() {
    let b = bench();
    let dir = b.out.path().join("projects");
    std::fs::create_dir(&dir).unwrap();
    let gone = dir.clone();
    // The folder goes away while the project is written.
    b.hook(move |_| std::fs::remove_dir_all(&gone).unwrap());
    let doc_id = b.s.lock().unwrap().doc().id();
    let r = flatcraft_engine::unlocked::queue_window_send_saving(
        &b.s,
        doc_id,
        flatcraft_engine::machines::SEED_PROFILE,
        None,
        None,
        &SaveTarget::NewFile {
            folder: dir,
            name: "Tags".into(),
        },
    );
    assert!(matches!(r, Err(CommandError::Failed(_))), "{r:?}");
    assert!(b.runner().jobs().is_empty());
    assert_eq!(b.live_path(), None);
    assert!(b.live_dirty());
}

/// the person saved the design of their job meanwhile, exactly as
/// clicked; an agent starts the job (jobs.start, off the lock or under
/// it): the entry names that file and has no unsaved changes, as after
/// the window's Start.
#[test]
fn an_agents_start_of_a_job_saved_meanwhile_logs_its_file() {
    for off_lock in [true, false] {
        let u = usb();
        let card = u.out.path().join("Card.flatcraft");
        u.s.lock()
            .unwrap()
            .execute("project.save", json!({ "path": card }), Origin::User)
            .unwrap();
        if off_lock {
            u.agent_start().unwrap();
        } else {
            u.s.lock()
                .unwrap()
                .execute("jobs.start", json!({ "id": u.id.0 }), Origin::Agent)
                .unwrap();
        }
        assert_eq!(
            u.runner().wait_finished(u.id).unwrap().state,
            JobState::Done
        );
        let log = cutlog::read(u.config.path());
        let e = log.entries.last().unwrap();
        assert_eq!(e.path.as_ref(), Some(&card), "off the lock {off_lock}");
        assert!(!e.unsaved_changes, "off the lock {off_lock}");
    }
}
