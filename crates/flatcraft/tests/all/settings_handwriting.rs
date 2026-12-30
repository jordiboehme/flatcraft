//! The Handwriting page of Settings, its files and samples: a picked file is
//! checked beside the window, only Apply or OK keep its model, and every
//! other way out leaves everything as it was. The files are tiny networks of
//! random numbers, so the tests hand in the measuring. The list itself is in
//! `settings_hands.rs`.

use crate::common;

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use common::*;
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use flatcraft::ui::settings_handwriting::*;
use flatcraft::ui::settings_window::{self, CLOSE_NAME, Page, ROWS};
use flatcraft_core::document::ObjectId;
use flatcraft_engine::handwriting::hands::HandId;
use flatcraft_engine::handwriting::own::{self, Control, Measure, Readable};
use flatcraft_engine::handwriting::{Handwriter, LineWriter, OWN_BROKEN, Ready, Strokes, sample};
use flatcraft_engine::prefs::{HandwritingPrefs, Preferences};
use flatcraft_engine::session::Origin;
use flatcraft_mcp::SharedSession;
use serde_json::json;

pub(crate) const RESULT: &str = "37 of 40 test words could be read";

pub(crate) fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../flatcraft-engine/tests/fixtures")
        .join(name)
}

/// The fixture as a file of its own for `name`: the same networks, with the
/// name as the comment at the end of the zip. Another file is another hand.
pub(crate) fn file_for(fixture_name: &str, name: &str) -> Vec<u8> {
    let mut bytes = std::fs::read(fixture(fixture_name)).unwrap();
    let end = bytes.len() - 2;
    assert_eq!(bytes[end..], [0, 0], "it has a comment already");
    bytes.truncate(end);
    bytes.extend((name.len() as u16).to_le_bytes());
    bytes.extend(name.as_bytes());
    bytes
}

/// The measuring. While it is `held` it says that it began, and waits until
/// the test lets it go on or somebody stops it.
pub(crate) struct Meter {
    pub(crate) held: Arc<Mutex<bool>>,
    pub(crate) begun: Receiver<()>,
    pub(crate) go: Sender<()>,
    /// The check saw that it was stopped.
    pub(crate) stopped: Receiver<()>,
}

pub(crate) struct Desk {
    pub(crate) dir: tempfile::TempDir,
    pub(crate) s: SharedSession,
    pub(crate) h: AppHarness,
    pub(crate) picker: FakePicker,
    pub(crate) meter: Meter,
}

/// A window whose built-in model is `built_in`.
pub(crate) fn desk_with(built_in: Handwriter, dir: tempfile::TempDir, s: SharedSession) -> Desk {
    desk_sized(built_in, dir, s, [1400.0, 900.0])
}

pub(crate) fn desk_sized(
    built_in: Handwriter,
    dir: tempfile::TempDir,
    s: SharedSession,
    size: [f32; 2],
) -> Desk {
    s.lock().unwrap().set_handwriter(built_in);
    let picker = FakePicker::default();
    let mut h = harness_sized(&dir, s.clone(), size, 8, {
        let picker = picker.clone();
        |app| app.with_file_picker(picker)
    });
    let held = Arc::new(Mutex::new(false));
    let (begun_tx, begun) = mpsc::channel();
    let (go, gate) = mpsc::channel::<()>();
    let (stopped_tx, stopped) = mpsc::channel();
    let gate = Mutex::new((begun_tx, gate, stopped_tx));
    let hold = Arc::clone(&held);
    let measure: Arc<Measure> = Arc::new(move |model, control: &Control| {
        if *hold.lock().unwrap() {
            let gate = gate.lock().unwrap();
            let _ = gate.0.send(());
            let start = Instant::now();
            while !control.is_cancelled()
                && start.elapsed() < WORKER_TIMEOUT
                && gate.1.recv_timeout(std::time::Duration::from_millis(5))
                    == Err(mpsc::RecvTimeoutError::Timeout)
            {}
            if control.is_cancelled() {
                let _ = gate.2.send(());
                return Err(own::MeasureError::Cancelled);
            }
        }
        let readable = Readable {
            passed: 37,
            tries: 40,
        };
        Ok((model, readable))
    });
    app_mut(&mut h).ui.settings.handwriting.set_measure(measure);
    Desk {
        dir,
        s,
        h,
        picker,
        meter: Meter {
            held,
            begun,
            go,
            stopped,
        },
    }
}

pub(crate) fn desk() -> Desk {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    desk_with(Handwriter::from_file(fixture("tiny.fchw")), dir, s)
}

impl Desk {
    pub(crate) fn open(&mut self) {
        self.h
            .get_by_role_and_label(Role::Button, "Settings")
            .click();
        self.settle();
        self.h
            .get_by_role_and_label(Role::Tab, "Handwriting")
            .click();
        self.settle();
    }

    /// Goes to a page, whatever still runs.
    pub(crate) fn tab(&mut self, page: &str) {
        self.h.get_by_role_and_label(Role::Tab, page).click();
        self.h.step();
        self.h.step();
    }

    pub(crate) fn settle(&mut self) {
        settle(&mut self.h);
    }

    pub(crate) fn click(&mut self, name: &str) {
        self.h.get_by_label(name).click();
        self.settle();
    }

    pub(crate) fn has(&self, text: &str) -> bool {
        let text = &flatcraft::ui::groups::full(text);
        self.h.query_by_label(text).is_some()
    }

    pub(crate) fn on(&self, name: &str) -> bool {
        !self.h.get_by_label(name).accesskit_node().is_disabled()
    }

    /// Runs frames until `there`.
    pub(crate) fn until(&mut self, what: &str, there: impl Fn(&Self) -> bool) {
        let start = Instant::now();
        while !there(self) {
            assert!(start.elapsed() < WORKER_TIMEOUT, "it never came: {what}");
            self.h.step();
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
    }

    /// The hover card of `name` says `text`.
    pub(crate) fn card_says(&mut self, name: &str, text: &str) -> bool {
        let text = &flatcraft::ui::groups::full(text);
        self.h.get_by_label(name).hover();
        for _ in 0..6 {
            self.h.step();
        }
        let found = self.h.query_all_by_label_contains(text).count() > 0;
        self.h.hover_at(egui::pos2(1.0, 1.0));
        self.settle();
        found
    }

    /// Clicks Add handwriting and picks the fixture under the name `name`.
    pub(crate) fn pick(&mut self, from: &str, name: &str) -> PathBuf {
        let folder = self.dir.path().join("downloads");
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join(name);
        std::fs::write(&file, file_for(from, name)).unwrap();
        self.pick_this(&file);
        file
    }

    pub(crate) fn pick_this(&mut self, file: &Path) {
        self.picker.answers.lock().unwrap().push(file.into());
        self.add();
    }

    /// Clicks Add handwriting, and the first file is checked.
    pub(crate) fn add(&mut self) {
        self.h.get_by_label(ADD).click();
        for _ in 0..3 {
            self.h.step();
        }
    }

    pub(crate) fn checked(&mut self) {
        self.until("the end of the check", |d| {
            !app(&d.h).ui.settings.handwriting.checking()
        });
        self.settle();
    }

    /// Picks a file whose check waits.
    pub(crate) fn pick_held(&mut self) {
        *self.meter.held.lock().unwrap() = true;
        self.pick("writer.pth", "mine.pth");
        self.meter.begun.recv_timeout(WORKER_TIMEOUT).unwrap();
        self.h.step();
        assert!(app(&self.h).ui.settings.handwriting.checking());
    }

    pub(crate) fn models(&self) -> Vec<String> {
        let Ok(all) = std::fs::read_dir(self.dir.path().join("handwriting")) else {
            return Vec::new();
        };
        all.filter_map(|e| e.ok()?.file_name().into_string().ok())
            .filter(|n| n.ends_with(".fchw"))
            .collect()
    }

    pub(crate) fn choice(&self) -> HandwritingPrefs {
        let stored = Preferences::load(self.dir.path()).handwriting;
        assert_eq!(self.s.lock().unwrap().prefs.handwriting, stored);
        stored
    }

    /// The names in the stored list.
    pub(crate) fn names(&self) -> Vec<String> {
        self.choice().hands.into_iter().map(|h| h.name).collect()
    }

    pub(crate) fn samples_done(&mut self) {
        self.until("the samples", |d| {
            !app(&d.h).ui.hand_samples.busy()
                && d.h.query_all_by_label(SAMPLE_WAITS).count() == 0
                && d.h.query_all_by_label(SAMPLE_WRITES).count() == 0
        });
    }

    /// An agent writes a line with the hand `name`; the name of the model
    /// that wrote it.
    pub(crate) fn writes(&mut self, name: &str) -> String {
        self.until("the turn to write", |d| {
            d.s.lock().unwrap().handwriter.busy().is_none()
        });
        let mut s = self.s.lock().unwrap();
        let params = json!({ "lines": ["abc"], "at": { "x": 40.0, "y": 60.0 }, "hand": name });
        let r = s
            .execute("object.handwriting", params, Origin::Agent)
            .unwrap();
        let o = s.doc().document.get(ObjectId(r["id"].as_u64().unwrap()));
        let model = &o.unwrap().handwriting.as_ref().unwrap().lines[0].model;
        let hand = HandId::parse(model).map(|id| s.prefs.handwriting.find(&id).unwrap());
        hand.map_or(model, |h| &h.letters_from).clone()
    }
}

// ------------------------------------------------- pick, Cancel, OK

#[test]
fn ok_adds_the_hand() {
    let mut d = desk();
    assert_eq!(d.writes("Built-in"), "tiny");
    let was = d.s.lock().unwrap().doc().document.objects[0].clone();
    d.open();
    assert!(!d.on("Apply"));
    d.pick("writer.pth", "My hand.pth");
    d.checked();
    assert!(d.has(RESULT) && d.has("My hand"));
    let request = d.picker.requests.lock().unwrap()[0].clone();
    assert_eq!(request.filters[0].1, ["fchw", "pth"]);
    assert_eq!(*d.picker.kinds.lock().unwrap(), ["pick_files"]);
    // Nothing counts before OK.
    assert_eq!(d.choice(), HandwritingPrefs::default());

    d.click("OK");
    assert!(!app(&d.h).ui.show_settings);
    assert_eq!(d.names(), ["My hand"]);
    // The one used last stays the one used last.
    assert!(d.choice().last.is_none());
    assert_eq!(d.writes("My hand"), "My hand");
    assert!(d.s.lock().unwrap().doc().document.objects[0].shares_with(&was));
    d.open();
    assert!(d.has(RESULT) && d.has("My hand") && !d.on("Apply"));
    own::sweep(d.dir.path());
    assert_eq!(d.models().len(), 1);
}

#[test]
fn cancel_leaves_no_model() {
    for how in ["Cancel", CLOSE_NAME, "escape"] {
        let mut d = desk();
        d.open();
        d.pick("writer.pth", "one.pth");
        d.checked();
        d.pick("writer.pth", "two.pth");
        d.checked();
        assert_eq!(d.models().len(), 2, "{how}");
        match how {
            "escape" => {
                d.h.key_press(egui::Key::Escape);
                d.settle();
            }
            name => d.click(name),
        }
        assert!(!app(&d.h).ui.show_settings, "{how}");
        d.until("the sweep", |d| d.models().is_empty());
        assert_eq!(d.choice(), HandwritingPrefs::default(), "{how}");
        // Opened again, nothing of it is left.
        d.open();
        assert!(!d.has(RESULT) && !d.on("Apply"), "{how}");
    }
}

/// Another FlatCraft starts with the same config folder and cleans up.
#[test]
fn another_window_leaves_picked_models_alone() {
    let mut d = desk();
    d.open();
    d.pick("writer.pth", "one.pth");
    d.checked();
    d.pick("writer.pth", "two.pth");
    d.checked();
    own::sweep(d.dir.path());
    d.click("OK");
    assert_eq!(d.models().len(), 2);
    assert_eq!(d.writes("one"), "one");
    assert_eq!(d.writes("two"), "two");
}

/// The list was lost with the preferences: whatever the person does with
/// other files, the only copy stays.
#[test]
fn a_cancelled_pick_leaves_a_lost_hand_alone() {
    let mut d = desk();
    d.open();
    d.pick("writer.pth", "mine.pth");
    d.checked();
    d.click("OK");
    let mine = d.models();
    std::fs::remove_file(d.dir.path().join("preferences.toml")).unwrap();
    d.s.lock().unwrap().prefs = Preferences::load(d.dir.path());
    d.open();
    // The same file again, and another one: only that one goes.
    d.pick("writer.pth", "mine.pth");
    d.checked();
    d.pick("writer.pth", "other.pth");
    d.checked();
    assert_eq!(d.models().len(), 2);
    d.click("Cancel");
    d.until("the sweep", |d| d.models().len() <= 1);
    // All of it, whatever the one beside the window still has to do.
    own::sweep(d.dir.path());
    assert_eq!(d.models(), mine);
}

#[test]
fn a_lost_model_added_again_works_at_once() {
    let mut d = desk();
    d.open();
    d.pick("writer.pth", "mine.pth");
    d.checked();
    d.click("OK");
    // Another model is in memory when the file gets lost.
    let looks = d.s.lock().unwrap().handwriter.take_for_sample().unwrap();
    sample(&looks, None, "abc").unwrap();
    drop(looks);
    let id = d.choice().hands[0].id.clone();
    std::fs::remove_file(own::path(d.dir.path(), &id)).unwrap();
    d.s.lock().unwrap().follow_hand();
    let ready = {
        let id = id.clone();
        move |d: &Desk| d.s.lock().unwrap().handwriter.ready_with(Some(&id))
    };
    assert!(matches!(ready(&d), Ready::OwnBroken(_)));
    d.open();
    assert!(d.has(OWN_LOST) && d.card_says(OWN_LOST, OWN_LOST_CARD));
    d.pick("writer.pth", "mine.pth");
    d.checked();
    assert!(!d.has(OWN_LOST) && d.has(RESULT));
    assert!(d.has(&listed("mine.pth", "mine")));
    // It is in the stored list: there is nothing to apply.
    assert!(!d.on("Apply"));
    assert!(!matches!(ready(&d), Ready::OwnBroken(_)));
    d.click("OK");
    assert_eq!(d.writes("mine"), "mine");
}

// ------------------------------------------------- the check

#[test]
fn stop_ends_the_check() {
    let mut d = desk();
    d.open();
    d.pick_held();
    assert!(d.has("Checking mine.pth. This can take a minute.") && d.has(PROGRESS));
    assert!(!d.on(ADD) && d.card_says(ADD, CHECK_RUNS));
    assert!(!d.on("OK") && d.card_says("OK", OK_WAITS));
    d.click(STOP);
    d.meter.stopped.recv_timeout(WORKER_TIMEOUT).unwrap();
    assert!(d.has(STOPPED) && !d.has(PROGRESS));
    assert!(d.on(ADD) && d.on("OK"));
    assert!(!d.has(REPORT), "a stop is no fault of the file");
    assert!(!d.on("Apply"));
    // The next one works.
    *d.meter.held.lock().unwrap() = false;
    d.pick("writer.pth", "mine.pth");
    d.checked();
    assert!(d.has(RESULT) && !d.has(STOPPED));
}

#[test]
fn closing_the_window_ends_the_check() {
    for how in ["Cancel", CLOSE_NAME, "escape"] {
        let mut d = desk();
        d.open();
        d.pick_held();
        match how {
            "escape" => {
                d.h.key_press(egui::Key::Escape);
                d.settle();
            }
            name => d.click(name),
        }
        d.meter.stopped.recv_timeout(WORKER_TIMEOUT).expect(how);
        assert!(!app(&d.h).ui.settings.handwriting.checking(), "{how}");
        *d.meter.held.lock().unwrap() = false;
        d.open();
        assert!(!d.has(PROGRESS) && !d.has(STOPPED), "{how}");
        assert!(d.models().is_empty(), "{how}");
        assert_eq!(d.choice(), HandwritingPrefs::default(), "{how}");
    }
}

#[test]
fn apply_and_other_pages_leave_the_check_alone() {
    let mut d = desk();
    d.open();
    d.pick_held();
    d.h.get_by_role_and_label(Role::Tab, "General").click();
    d.settle();
    d.click("Reload changed files automatically");
    d.click("Apply");
    assert!(app(&d.h).ui.settings.handwriting.checking());
    d.meter.go.send(()).unwrap();
    d.checked();
    assert_eq!(d.choice(), HandwritingPrefs::default());
    d.click("OK");
    assert!(Preferences::load(d.dir.path()).auto_reload);
    assert_eq!(d.writes("mine"), "mine");
}

#[test]
fn a_refused_file_says_why_and_can_be_reported() {
    let mut d = desk();
    d.open();
    let file = d.dir.path().join("Secret name.pth");
    std::fs::write(&file, b"Dear diary").unwrap();
    d.pick_this(&file);
    d.checked();
    let why = "Secret name.pth: This is not a model file from Notedown, Gargot or Ductus. The list stays as it is.";
    assert!(d.has(why));
    assert!(!d.on("Apply"));
    let urls = capture(&mut d.h, |h| {
        h.get_by_label(REPORT).click();
        settle(h);
    })
    .urls();
    assert_eq!(urls.len(), 1);
    assert!(urls[0].contains("template=bug_report.yml"));
    assert!(urls[0].contains("not%20a%20model%20file"), "{urls:?}");
    assert!(!urls[0].contains("Secret"), "{urls:?}");
    let urls = capture(&mut d.h, |h| {
        h.get_by_label(HOW_TO).click();
        settle(h);
    })
    .urls();
    assert_eq!(
        urls,
        ["https://github.com/jordiboehme/gargot#teach-it-your-hand"]
    );
    // A dialog that is closed changes nothing.
    d.click(ADD);
    assert!(d.has(why));
    d.pick("writer.pth", "mine.pth");
    d.checked();
    assert!(!d.has(why) && !d.has(REPORT) && d.has(RESULT));
}

// ------------------------------------------------- without the built-in one

#[test]
fn without_the_built_in_model_it_asks_for_two_files() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut d = desk_with(Handwriter::none(), dir, s);
    d.open();
    assert!(d.has(NO_BUILT_IN) && d.has(BUILT_IN_BROKEN));
    assert!(NO_BUILT_IN.contains(".fchw file from Notedown or Gargot"));
    assert!(!d.has(SAMPLE_WAITS));
    d.pick("writer.pth", "pretrained_model.pth");
    d.checked();
    assert!(!d.has(NO_BUILT_IN));
    assert!(
        d.has("First file: pretrained_model.pth. Now pick the one that reads (recognizer.pth).")
    );
    *d.meter.held.lock().unwrap() = true;
    d.pick("reader.pth", "recognizer.pth");
    d.meter.begun.recv_timeout(WORKER_TIMEOUT).unwrap();
    d.h.step();
    // The hand comes from the one that writes.
    assert!(d.has(&checking("pretrained_model.pth", 1, 1)));
    d.meter.go.send(()).unwrap();
    d.checked();
    *d.meter.held.lock().unwrap() = false;
    assert!(d.has(RESULT) && d.has("pretrained_model"));
    assert!(!d.has(NO_BUILT_IN), "it is done");
    let titles: Vec<String> = (d.picker.requests.lock().unwrap().iter())
        .map(|r| r.title.clone())
        .collect();
    assert_eq!(
        titles,
        [
            "Add handwriting",
            "Pick the file that reads (recognizer.pth)"
        ]
    );
    d.click("OK");
    assert_eq!(d.writes("pretrained_model"), "pretrained_model");

    // The wrong way round, it starts over.
    d.open();
    d.pick("reader.pth", "recognizer.pth");
    d.checked();
    d.pick("writer.pth", "pretrained_model.pth");
    d.checked();
    assert!(d.has(
        "recognizer.pth: This file reads writing, it does not write. Pick the other one. The list stays as it is."
    ));
    d.click(ADD);
    let requests = d.picker.requests.lock().unwrap();
    assert_eq!(requests.last().unwrap().title, "Add handwriting");
}

/// Nobody asks for a second file then, also when one was picked first.
#[test]
fn a_file_of_notedown_needs_no_built_in_model() {
    for first in [None, Some("writer.pth")] {
        let dir = tempfile::tempdir().unwrap();
        let s = session(&dir);
        let mut d = desk_with(Handwriter::none(), dir, s);
        d.open();
        if let Some(first) = first {
            d.pick(first, "first.pth");
            d.checked();
        }
        let file = d.dir.path().join("Sunday.fchw");
        std::fs::copy(fixture("tiny.fchw"), &file).unwrap();
        *d.meter.held.lock().unwrap() = true;
        d.pick_this(&file);
        d.meter.begun.recv_timeout(WORKER_TIMEOUT).unwrap();
        d.h.step();
        assert!(d.has(&checking("Sunday.fchw", 1, 1)));
        d.meter.go.send(()).unwrap();
        d.checked();
        assert!(d.has("Sunday") && !d.has(NO_BUILT_IN));
        d.click("OK");
        assert_eq!(d.writes("Sunday"), "tiny");
    }
}

#[test]
fn a_damaged_built_in_model_asks_for_the_second_file() {
    let dir = tempfile::tempdir().unwrap();
    let bad = dir.path().join("bad.fchw");
    std::fs::write(&bad, b"FCHW").unwrap();
    let s = session(&dir);
    let mut d = desk_with(Handwriter::from_file(bad), dir, s);
    // Nobody has read it yet when the person is quick.
    let turn = d.s.lock().unwrap().handwriter.take(Origin::Agent).unwrap();
    d.open();
    assert!(!d.has(NO_BUILT_IN));
    let writer = d.pick("writer.pth", "mine.pth");
    d.until("the end of the check", |d| d.has(&now_the_reader(&writer)));
    drop(turn);
    d.pick("reader.pth", "recognizer.pth");
    d.checked();
    assert!(d.has(RESULT) && d.has("mine"));
}

#[test]
fn a_lost_own_model_says_so() {
    let mut d = desk();
    d.open();
    d.pick("writer.pth", "mine.pth");
    d.checked();
    d.click("OK");
    d.settle();
    let Desk { dir, s, h, .. } = d;
    drop(h);
    for name in std::fs::read_dir(dir.path().join("handwriting")).unwrap() {
        std::fs::remove_file(name.unwrap().path()).unwrap();
    }
    (s.lock().unwrap())
        .update_prefs(|p| p.handwriting.last = Some(p.handwriting.hands[0].id.clone()))
        .unwrap();
    // The next start.
    let mut d = desk_with(Handwriter::from_file(fixture("tiny.fchw")), dir, s);
    to_layout(&mut d.h);
    let tool = "Handwriting";
    assert!(
        d.h.get_by_role_and_label(Role::Button, tool)
            .accesskit_node()
            .is_disabled()
    );
    assert!(d.card_says(tool, OWN_BROKEN));
    let r = d.s.lock().unwrap().execute(
        "object.handwriting",
        json!({ "lines": ["abc"], "at": { "x": 40.0, "y": 60.0 } }),
        Origin::Agent,
    );
    assert!(r.unwrap_err().to_string().contains(OWN_BROKEN));
    // The page says it too, and Remove is a way out.
    d.open();
    assert!(d.has(OWN_LOST));
    d.click("Remove mine");
    assert!(d.has(REMOVE_LAST));
    d.click(REMOVE);
    d.click("OK");
    assert_eq!(d.choice(), HandwritingPrefs::default());
    assert_eq!(d.writes("Built-in"), "tiny");
}

// ------------------------------------------------- the sample

/// A pen that knows every letter, and counts.
fn pen() -> (Arc<Mutex<Vec<String>>>, LineWriter) {
    let calls = Arc::new(Mutex::new(Vec::new()));
    let noted = Arc::clone(&calls);
    let writer: LineWriter = Arc::new(move |words, _, _, _| {
        noted.lock().unwrap().push(words.to_owned());
        Ok(Strokes {
            paths: Arc::new(vec![vec![[0.0, -1.0], [9.0, 0.3]], vec![[9.5, 0.0]]]),
            hard_to_read: false,
        })
    });
    (calls, writer)
}

#[test]
fn a_sample_is_written_once() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let (calls, writer) = pen();
    let mut d = desk_with(Handwriter::made_up("pen", writer), dir, s);
    // Somebody writes: it comes later.
    let turn = d.s.lock().unwrap().handwriter.take(Origin::Agent).unwrap();
    d.open();
    assert!(d.has(SAMPLE_WAITS));
    assert!(calls.lock().unwrap().is_empty());
    drop(turn);
    d.samples_done();
    assert!(d.has("Sample: Built-in"));
    assert_eq!(*calls.lock().unwrap(), [SAMPLE_WORDS]);
    assert!(d.s.lock().unwrap().doc().document.objects.is_empty());
    // Also when the window opens again.
    d.click("Cancel");
    d.open();
    assert!(d.has("Sample: Built-in"));
    assert_eq!(calls.lock().unwrap().len(), 1, "once is enough");

    // The tiny network knows only a, b and c.
    let file = d.dir.path().join("mine.fchw");
    std::fs::copy(fixture("tiny.fchw"), &file).unwrap();
    d.pick_this(&file);
    d.checked();
    d.samples_done();
    let unknown = "These characters cannot be written by hand yet:";
    assert!(d.h.query_by_label_contains(unknown).is_some());
}

/// A pen whose first line waits until it is stopped, and tells when it
/// begins and when it is stopped. Later ones are quick.
fn slow_pen() -> (Receiver<()>, Receiver<()>, LineWriter) {
    let (begun_tx, begun) = mpsc::channel();
    let (stopped_tx, stopped) = mpsc::channel();
    let first = Mutex::new(Some((begun_tx, stopped_tx)));
    let writer: LineWriter = Arc::new(move |_, _, _, control| {
        if let Some((begun, stopped)) = first.lock().unwrap().take() {
            let _ = begun.send(());
            let start = Instant::now();
            while !control.is_cancelled() && start.elapsed() < WORKER_TIMEOUT {
                std::thread::yield_now();
            }
            if control.is_cancelled() {
                let _ = stopped.send(());
            }
            return Ok(Strokes::default());
        }
        Ok(Strokes {
            paths: Arc::new(vec![vec![[0.0, -1.0], [9.0, 0.3]]]),
            hard_to_read: false,
        })
    });
    (begun, stopped, writer)
}

/// A window that writes its first sample.
fn sampling() -> (Desk, Receiver<()>) {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let (begun, stopped, writer) = slow_pen();
    let mut d = desk_with(Handwriter::made_up("pen", writer), dir, s);
    // Its frames keep coming, so nothing here waits for them to end.
    d.h.get_by_role_and_label(Role::Button, "Settings").click();
    d.settle();
    d.tab("Handwriting");
    begun.recv_timeout(WORKER_TIMEOUT).unwrap();
    d.h.step();
    assert!(d.has(SAMPLE_WRITES));
    (d, stopped)
}

/// Nobody waits for a sample that nobody sees.
#[test]
fn a_sample_nobody_sees_stops() {
    for how in ["Cancel", "General", "search"] {
        let (mut d, stopped) = sampling();
        match how {
            "Cancel" => d.h.get_by_label("Cancel").click(),
            "General" => d.h.get_by_role_and_label(Role::Tab, "General").click(),
            _ => app_mut(&mut d.h).ui.settings.search = "theme".into(),
        }
        d.h.step();
        d.h.step();
        stopped.recv_timeout(WORKER_TIMEOUT).expect(how);
        d.settle();
        if how == "Cancel" {
            continue;
        }
        // Back on the page it is written again, and stays once it is done.
        app_mut(&mut d.h).ui.settings.search.clear();
        d.tab("Handwriting");
        d.samples_done();
        d.tab("General");
        d.settle();
        assert!(app(&d.h).ui.hand_samples.strokes(None).is_some());
    }
}

#[test]
fn an_agent_does_not_wait_for_the_sample() {
    let (mut d, stopped) = sampling();
    let params = json!({ "lines": ["abc"], "at": { "x": 40.0, "y": 60.0 } });
    let r = (d.s.lock().unwrap()).execute("object.handwriting", params, Origin::Agent);
    r.unwrap();
    stopped.recv_timeout(WORKER_TIMEOUT).unwrap();
    // It comes after that.
    d.until("the sample", |d| {
        app(&d.h).ui.hand_samples.strokes(None).is_some()
    });
}

// ------------------------------------------------- the page

#[test]
fn the_list_has_no_defaults_to_restore() {
    let mut d = desk();
    d.open();
    d.pick("writer.pth", "mine.pth");
    d.checked();
    assert!(!d.on("Restore page defaults"));
    assert!(d.card_says("Restore page defaults", "has no defaults"));
}

#[test]
fn search_finds_the_page() {
    let rows: Vec<&str> = ROWS
        .iter()
        .filter(|r| r.page == Page::Handwriting)
        .map(|r| r.id)
        .collect();
    assert_eq!(rows, ["handwriting", "handwriting_add"]);
    for word in [
        "handwriting",
        "model",
        "ductus",
        "notedown",
        "gargot",
        "fchw",
        "rename",
    ] {
        let hits = settings_window::search(word);
        for id in &rows {
            assert!(hits.iter().any(|h| h.id == *id), "{word}: {id}");
        }
    }
    let mut d = desk();
    d.open();
    app_mut(&mut d.h).ui.settings.search = "notedown".into();
    d.settle();
    d.click("Your handwritings (Handwriting)");
    assert!(d.has(ADD) && d.has(BUILT_IN_LINE));
}
