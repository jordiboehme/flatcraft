//! The save offer at send: a frozen job remembers its document at the
//! click, and the cut log names the file it was saved to or flags the
//! changes that were not saved.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use flatcraft_device::{PresetInfo, ProfileStore};
use flatcraft_engine::cutlog::{self, CutEntry};
use flatcraft_engine::jobs::runner::{ONLY_THE_PERSON_SAVES, STARTED_ALREADY};
use flatcraft_engine::jobs::state::DocAtClick;
use flatcraft_engine::jobs::{CheckReason, JobId, JobRunner, JobState};
use flatcraft_engine::machines::{MachineId, Machines};
use flatcraft_engine::prefs::Preferences;
use flatcraft_engine::session::{CommandError, Origin, Session};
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
    fn waiting(&self, id: JobId) {
        match self.runner().wait_settled(id).unwrap().state {
            JobState::Waiting(c) => {
                assert_eq!(c.step_index, 0);
                assert_eq!(c.reason, CheckReason::Start);
            }
            other => panic!("not waiting: {other:?}"),
        }
    }

    /// The person starts job `id` at its first check; waits until it is done.
    fn start_and_finish(&self, id: JobId) {
        let r = self.runner();
        r.start_if(id, 0, &CheckReason::Start, Origin::User, false)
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
