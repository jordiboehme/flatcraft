//! The Handwriting page of Settings: a picked file is checked beside the
//! window, only Apply or OK make its model write, and every other way out
//! leaves everything as it was. The files are tiny networks of random
//! numbers, so the tests hand in the measuring.

use crate::common;

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use common::*;
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use flatcraft::ui::settings_handwriting::{self as page, *};
use flatcraft::ui::settings_window::{self, CLOSE_NAME, Page, ROWS};
use flatcraft_core::document::ObjectId;
use flatcraft_engine::handwriting::own::{self, Control, Measure, Readable};
use flatcraft_engine::handwriting::{Handwriter, LineWriter, OWN_BROKEN, Ready, Strokes, sample};
use flatcraft_engine::prefs::{HandwritingPrefs, Preferences};
use flatcraft_engine::session::Origin;
use flatcraft_mcp::SharedSession;
use serde_json::json;

const RESULT: &str = "37 of 40 test words could be read. The built-in hand gets about 2 of 3. The check learned on other people's writing, so misses are normal.";

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../flatcraft-engine/tests/fixtures")
        .join(name)
}

/// The fixture as a file of its own for `name`: the same networks, with the
/// name as the comment at the end of the zip. Another file is another hand.
fn file_for(fixture_name: &str, name: &str) -> Vec<u8> {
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
struct Meter {
    held: Arc<Mutex<bool>>,
    begun: Receiver<()>,
    go: Sender<()>,
    /// The check saw that it was stopped.
    stopped: Receiver<()>,
}

struct Desk {
    dir: tempfile::TempDir,
    s: SharedSession,
    h: AppHarness,
    picker: FakePicker,
    meter: Meter,
}

/// A window whose built-in model is `built_in`.
fn desk_with(built_in: Handwriter, dir: tempfile::TempDir, s: SharedSession) -> Desk {
    s.lock().unwrap().set_handwriter(built_in);
    let picker = FakePicker::default();
    let mut h = harness_steps(&dir, s.clone(), 8, {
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

fn desk() -> Desk {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    desk_with(Handwriter::from_file(fixture("tiny.fchw")), dir, s)
}

impl Desk {
    fn open(&mut self) {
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
    fn tab(&mut self, page: &str) {
        self.h.get_by_role_and_label(Role::Tab, page).click();
        self.h.step();
        self.h.step();
    }

    fn settle(&mut self) {
        settle(&mut self.h);
    }

    fn click(&mut self, name: &str) {
        self.h.get_by_label(name).click();
        self.settle();
    }

    fn has(&self, text: &str) -> bool {
        self.h.query_by_label(text).is_some()
    }

    fn on(&self, name: &str) -> bool {
        !self.h.get_by_label(name).accesskit_node().is_disabled()
    }

    /// Runs frames until `there`.
    fn until(&mut self, what: &str, there: impl Fn(&Self) -> bool) {
        let start = Instant::now();
        while !there(self) {
            assert!(start.elapsed() < WORKER_TIMEOUT, "it never came: {what}");
            self.h.step();
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
    }

    /// The hover card of `name` says `text`.
    fn card_says(&mut self, name: &str, text: &str) -> bool {
        self.h.get_by_label(name).hover();
        for _ in 0..6 {
            self.h.step();
        }
        let found = self.h.query_all_by_label_contains(text).count() > 0;
        self.h.hover_at(egui::pos2(1.0, 1.0));
        self.settle();
        found
    }

    /// Clicks Pick file and picks the fixture under the name `name`.
    fn pick(&mut self, from: &str, name: &str) -> PathBuf {
        let folder = self.dir.path().join("downloads");
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join(name);
        std::fs::write(&file, file_for(from, name)).unwrap();
        self.pick_this(&file);
        file
    }

    fn pick_this(&mut self, file: &Path) {
        self.picker.answers.lock().unwrap().push(file.into());
        self.h.get_by_label(PICK).click();
        self.h.step();
        self.h.step();
    }

    fn checked(&mut self) {
        self.until("the end of the check", |d| {
            !app(&d.h).ui.settings.handwriting.checking()
        });
        self.settle();
    }

    /// Picks a file whose check waits.
    fn pick_held(&mut self) {
        *self.meter.held.lock().unwrap() = true;
        self.pick("writer.pth", "mine.pth");
        self.meter.begun.recv_timeout(WORKER_TIMEOUT).unwrap();
        self.h.step();
        assert!(app(&self.h).ui.settings.handwriting.checking());
    }

    fn models(&self) -> Vec<String> {
        let Ok(all) = std::fs::read_dir(self.dir.path().join("handwriting")) else {
            return Vec::new();
        };
        all.filter_map(|e| e.ok()?.file_name().into_string().ok())
            .filter(|n| n.ends_with(".fchw"))
            .collect()
    }

    fn choice(&self) -> HandwritingPrefs {
        let stored = Preferences::load(self.dir.path()).handwriting;
        assert_eq!(self.s.lock().unwrap().prefs.handwriting, stored);
        stored
    }

    fn sample_done(&mut self) {
        self.until("the sample", |d| {
            !app(&d.h).ui.settings.handwriting.busy() && !d.has(SAMPLE_WAITS)
        });
    }

    /// An agent writes a line; the name of the model that wrote it.
    fn hand(&mut self) -> String {
        self.until("the turn to write", |d| {
            d.s.lock().unwrap().handwriter.busy().is_none()
        });
        let mut s = self.s.lock().unwrap();
        let params = json!({ "lines": ["abc"], "at": { "x": 40.0, "y": 60.0 } });
        let r = s
            .execute("object.handwriting", params, Origin::Agent)
            .unwrap();
        let o = s.doc().document.get(ObjectId(r["id"].as_u64().unwrap()));
        o.unwrap().handwriting.as_ref().unwrap().lines[0]
            .model
            .clone()
    }
}

// ------------------------------------------------- pick, Cancel, OK

#[test]
fn ok_switches_the_hand() {
    let mut d = desk();
    assert_eq!(d.hand(), "tiny");
    let was = d.s.lock().unwrap().doc().document.objects[0].clone();
    d.open();
    assert!(!d.on("Model: My own model"));
    assert!(d.card_says("Model: My own model", PICK_FIRST));
    assert!(!d.on("Apply"));

    d.pick("writer.pth", "My hand.pth");
    d.checked();
    assert!(d.has(RESULT) && d.has("My hand"));
    assert!(d.on("Model: My own model"));
    let request = d.picker.requests.lock().unwrap()[0].clone();
    assert_eq!(request.filters[0].1, ["pth"]);
    // Nothing counts before OK.
    assert_eq!(d.choice(), HandwritingPrefs::default());
    assert_eq!(d.hand(), "tiny");

    d.click("OK");
    assert!(!app(&d.h).ui.show_settings);
    let choice = d.choice();
    assert_eq!(choice.chosen().unwrap().name, "My hand");
    assert_eq!(d.hand(), "My hand");
    assert!(d.s.lock().unwrap().doc().document.objects[0].shares_with(&was));

    // It is there again, and Built-in is a click away.
    d.open();
    assert!(d.has(RESULT) && d.has("My hand"));
    d.click("Model: Built-in");
    d.click("OK");
    assert_eq!(d.hand(), "tiny");
    assert_eq!(d.choice().hands, choice.hands);
    own::sweep(d.dir.path());
    assert_eq!(d.models().len(), 1, "for the way back");
}

#[test]
fn cancel_keeps_the_model_in_use() {
    for how in ["Cancel", CLOSE_NAME, "escape"] {
        let mut d = desk();
        d.open();
        d.pick("writer.pth", "mine.pth");
        d.checked();
        assert_eq!(d.models().len(), 1, "{how}");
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
        assert_eq!(d.hand(), "tiny", "{how}");
        // Opened again, nothing of it is left.
        d.open();
        assert!(!d.has(RESULT) && !d.on("Model: My own model"), "{how}");
    }
}

#[test]
fn a_second_pick_forgets_the_first() {
    let mut d = desk();
    d.open();
    d.pick("writer.pth", "one.pth");
    d.checked();
    let one = d.models();
    d.pick("writer.pth", "two.pth");
    d.checked();
    d.until("the sweep", |d| d.models().len() == 1);
    assert_ne!(d.models(), one);
    // The very same file once more is still one model.
    let two = d.models();
    d.pick("writer.pth", "two.pth");
    d.checked();
    d.click("Apply");
    assert!(app(&d.h).ui.show_settings);
    d.settle();
    assert_eq!(d.models(), two);
    assert_eq!(d.hand(), "two");
    // A new one takes its place, and the old one goes after Apply only.
    d.pick("writer.pth", "three.pth");
    d.checked();
    own::sweep(d.dir.path());
    assert_eq!(d.models().len(), 2);
    d.click("OK");
    d.until("the sweep", |d| d.models().len() == 1);
    assert_ne!(d.models(), two);
    assert_eq!(d.hand(), "three");
}

/// Every model from Notedown has the same name inside.
#[test]
fn a_second_pick_has_the_name_of_its_file() {
    let mut d = desk();
    d.open();
    d.pick("writer.pth", "one.pth");
    d.checked();
    let file = d.dir.path().join("Sunday.fchw");
    std::fs::copy(fixture("tiny.fchw"), &file).unwrap();
    d.pick_this(&file);
    d.checked();
    assert!(d.has("Sunday"));
    d.click("OK");
    assert_eq!(d.choice().chosen().unwrap().name, "Sunday");
}

/// Another FlatCraft starts with the same config folder and cleans up.
#[test]
fn another_window_leaves_a_picked_model_alone() {
    let mut d = desk();
    d.open();
    d.pick("writer.pth", "mine.pth");
    d.checked();
    own::sweep(d.dir.path());
    d.click("OK");
    assert_eq!(d.models().len(), 1);
    assert_eq!(d.hand(), "mine");
}

/// The choice was lost with the preferences: whatever the person does with
/// other files, the only copy stays until a model is chosen.
#[test]
fn a_cancelled_pick_leaves_the_lost_choice_alone() {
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
    d.until("the sweep", |d| d.models().len() == 1);
    assert_eq!(d.models(), mine);
}

#[test]
fn a_lost_model_picked_again_works_at_once() {
    let mut d = desk();
    d.open();
    d.pick("writer.pth", "mine.pth");
    d.checked();
    d.click("OK");
    // Another model is in memory when the file gets lost.
    let looks = d.s.lock().unwrap().handwriter.take_for_sample().unwrap();
    sample(&looks, None, "abc").unwrap();
    drop(looks);
    std::fs::remove_file(d.dir.path().join("handwriting").join(&d.models()[0])).unwrap();
    d.s.lock().unwrap().follow_hand();
    let ready = |d: &Desk| d.s.lock().unwrap().handwriter.ready();
    assert!(matches!(ready(&d), Ready::OwnBroken(_)));
    // Without the sample, which would load the model too.
    let turn = d.s.lock().unwrap().handwriter.take(Origin::Agent).unwrap();
    d.open();
    d.pick("writer.pth", "mine.pth");
    d.checked();
    // It is the stored choice: there is nothing to apply.
    assert!(!d.on("Apply"));
    assert_eq!(ready(&d), Ready::NotLoaded);
    drop(turn);
    d.click("OK");
    assert_eq!(d.hand(), "mine");
}

/// After Apply the window needs the new model, and the old one no more.
#[test]
fn apply_lets_the_old_model_go() {
    let mut d = desk();
    d.open();
    d.pick("writer.pth", "one.pth");
    d.checked();
    d.click("OK");
    let one = d.models();
    d.open();
    d.pick("writer.pth", "two.pth");
    d.checked();
    d.click("Apply");
    assert!(app(&d.h).ui.show_settings);
    d.until("the sweep", |d| d.models().len() == 1);
    assert_ne!(d.models(), one);
}

// ------------------------------------------------- the check

#[test]
fn stop_ends_the_check() {
    let mut d = desk();
    d.open();
    d.pick_held();
    assert!(d.has(CHECKING) && d.has(PROGRESS));
    assert!(!d.on(PICK) && d.card_says(PICK, CHECK_RUNS));
    assert!(!d.on("OK") && d.card_says("OK", OK_WAITS));
    d.click(STOP);
    d.meter.stopped.recv_timeout(WORKER_TIMEOUT).unwrap();
    assert!(d.has(page::STOPPED) && !d.has(CHECKING));
    assert!(d.on(PICK) && d.on("OK"));
    assert!(!d.has(REPORT), "a stop is no fault of the file");
    assert!(!d.on("Model: My own model") && !d.on("Apply"));
    // The next one works.
    *d.meter.held.lock().unwrap() = false;
    d.pick("writer.pth", "mine.pth");
    d.checked();
    assert!(d.has(RESULT) && !d.has(page::STOPPED));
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
        assert!(!d.has(CHECKING) && !d.has(page::STOPPED), "{how}");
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
    assert_eq!(d.hand(), "mine");
}

#[test]
fn a_refused_file_says_why_and_can_be_reported() {
    let mut d = desk();
    d.open();
    let file = d.dir.path().join("Secret name.pth");
    std::fs::write(&file, b"Dear diary").unwrap();
    d.pick_this(&file);
    d.checked();
    let why = "This is not a model file from Ductus or Notedown. The model in use stays.";
    assert!(d.has(why));
    assert!(!d.on("Apply") && !d.on("Model: My own model"));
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
    assert_eq!(urls, [DUCTUS_URL]);
    // A dialog that is closed changes nothing.
    d.click(PICK);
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
    d.sample_done();
    assert!(d.has(NO_BUILT_IN) && d.has(NO_SAMPLE));
    let writer = d.pick("writer.pth", "pretrained_model.pth");
    d.settle();
    assert!(!app(&d.h).ui.settings.handwriting.checking());
    assert!(d.has(&now_the_reader(&writer)) && !d.has(NO_BUILT_IN));
    assert!(
        d.has("First file: pretrained_model.pth. Now pick the one that reads (recognizer.pth).")
    );
    d.pick("reader.pth", "recognizer.pth");
    d.checked();
    assert!(d.has(RESULT) && d.has("pretrained_model"));
    assert!(!d.has(NO_BUILT_IN), "it is done");
    let titles: Vec<String> = (d.picker.requests.lock().unwrap().iter())
        .map(|r| r.title.clone())
        .collect();
    assert!(titles[0].contains("pretrained_model.pth") && titles[1].contains("recognizer.pth"));
    d.click("OK");
    assert_eq!(d.hand(), "pretrained_model");

    // The wrong way round, it starts over.
    d.open();
    d.pick("reader.pth", "recognizer.pth");
    d.pick("writer.pth", "pretrained_model.pth");
    d.checked();
    assert!(d.has(
        "This file reads writing, it does not write. Pick the other one. The model in use stays."
    ));
    assert!(d.has(NO_BUILT_IN));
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
    d.checked();
    assert!(d.has(&now_the_reader(&writer)));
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
    // The next start.
    let mut d = desk_with(Handwriter::from_file(fixture("tiny.fchw")), dir, s);
    // The same preferences and no file: the handwriter was made anew.
    to_layout(&mut d.h);
    let tool = || "Handwriting";
    assert!(
        d.h.get_by_role_and_label(Role::Button, tool())
            .accesskit_node()
            .is_disabled()
    );
    assert!(d.card_says(tool(), OWN_BROKEN));
    let r = d.s.lock().unwrap().execute(
        "object.handwriting",
        json!({ "lines": ["abc"], "at": { "x": 40.0, "y": 60.0 } }),
        Origin::Agent,
    );
    assert!(r.unwrap_err().to_string().contains(OWN_BROKEN));
    // The page says it too, and Built-in is the way out.
    d.open();
    d.sample_done();
    assert!(d.has(OWN_BROKEN));
    d.click("Model: Built-in");
    d.click("OK");
    assert_eq!(d.hand(), "tiny");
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
fn the_sample_shows_the_picked_hand() {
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
    d.sample_done();
    assert!(d.has("Sample: Made by hand, sort of."));
    assert_eq!(*calls.lock().unwrap(), [SAMPLE_WORDS]);
    assert!(d.s.lock().unwrap().doc().document.objects.is_empty());
    for _ in 0..5 {
        d.h.step();
    }
    assert_eq!(calls.lock().unwrap().len(), 1, "once is enough");

    // The own hand: the tiny network knows only a, b and c.
    let choice = {
        let pick = own::Pick::Writer(fixture("writer.pth"));
        let measure = |m, _: &Control| {
            let readable = Readable {
                passed: 1,
                tries: 1,
            };
            Ok((m, readable))
        };
        let tiny = fixture("tiny.fchw");
        let none = HandwritingPrefs::default();
        own::import_measured(
            d.dir.path(),
            Some(&tiny),
            &pick,
            &none,
            &Control::new(),
            &measure,
        )
        .unwrap()
    };
    let draft = app_mut(&mut d.h).ui.settings.draft.as_mut().unwrap();
    draft.handwriting.hands = vec![choice.hand.clone()];
    d.settle();
    d.click("Model: My own model");
    d.sample_done();
    let unknown = "These characters cannot be written by hand yet:";
    assert!(d.h.query_by_label_contains(unknown).is_some());
    assert!(app(&d.h).ui.settings.handwriting.sample().is_none());
    // And back.
    d.click("Model: Built-in");
    d.sample_done();
    assert_eq!(calls.lock().unwrap().len(), 2);
    assert!(app(&d.h).ui.settings.handwriting.sample().is_some());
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
        d.sample_done();
        d.tab("General");
        d.settle();
        assert!(app(&d.h).ui.settings.handwriting.sample().is_some());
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
        app(&d.h).ui.settings.handwriting.sample().is_some()
    });
}

// ------------------------------------------------- the page

#[test]
fn restore_page_defaults_keeps_the_picked_model() {
    let mut d = desk();
    d.open();
    assert!(!d.on("Restore page defaults"));
    d.pick("writer.pth", "mine.pth");
    d.checked();
    d.click("Apply");
    d.click("Restore page defaults");
    assert!(!d.on("Restore page defaults"));
    d.click("OK");
    let choice = d.choice();
    assert!(choice.last.is_none() && choice.hands.len() == 1);
    assert_eq!(d.hand(), "tiny");
}

#[test]
fn every_row_is_found_by_search() {
    let rows: Vec<&str> = ROWS
        .iter()
        .filter(|r| r.page == Page::Handwriting)
        .map(|r| r.id)
        .collect();
    assert_eq!(rows.len(), 3);
    for word in ["handwriting", "model", "ductus", "own"] {
        let hits = settings_window::search(word);
        for id in &rows {
            assert!(hits.iter().any(|h| h.id == *id), "{word}: {id}");
        }
    }
    assert_eq!(
        settings_window::search("handwriting")[0].page,
        Page::Handwriting
    );
}
