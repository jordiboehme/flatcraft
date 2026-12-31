//! The list of the Handwriting page of Settings: add, rename and remove
//! hands, what another window changes meanwhile, and a list that is long.
//! The models are made up, see `settings_handwriting.rs`.

use crate::common;
use crate::settings_handwriting::{Desk, RESULT, desk, desk_sized, file_for, fixture};

use std::path::PathBuf;
use std::sync::Arc;

use common::*;
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use flatcraft::ui::MIN_WINDOW;
use flatcraft::ui::settings_handwriting::*;
use flatcraft_engine::handwriting::hands::{self, Hand, HandId, MAX_HANDS};
use flatcraft_engine::handwriting::{Handwriter, LineWriter, Strokes, own};
use flatcraft_engine::prefs::{HandwritingPrefs, Preferences};
use flatcraft_engine::session::Origin;

fn id(n: usize) -> HandId {
    HandId::parse(&format!("{n:012x}")).unwrap()
}

/// A line of `n` strokes.
fn scribble(n: usize) -> Strokes {
    let stroke = |i| vec![[i as f64, -1.0], [i as f64 + 0.5, 0.0]];
    Strokes {
        paths: Arc::new((0..n).map(stroke).collect()),
        hard_to_read: false,
    }
}

/// The stored hands `names`, each with a model and a sample.
fn stored(d: &Desk, names: &[&str]) {
    let folder = d.dir.path().join("handwriting");
    std::fs::create_dir_all(folder).unwrap();
    let mut all = Vec::new();
    for (n, name) in names.iter().enumerate() {
        std::fs::copy(fixture("tiny.fchw"), own::path(d.dir.path(), &id(n))).unwrap();
        hands::keep_sample(d.dir.path(), &id(n), &scribble(n + 1)).unwrap();
        all.push(Hand {
            id: id(n),
            name: (*name).into(),
            passed: n as u32,
            tries: 60,
            sample: None,
            letters_from: "tiny".into(),
            model: None,
        });
    }
    let mut s = d.s.lock().unwrap();
    s.update_prefs(|p| p.handwriting.hands = all).unwrap();
}

/// What another FlatCraft with the same folder stores.
fn elsewhere(d: &Desk, change: impl FnOnce(&mut HandwritingPrefs)) {
    let now = Preferences::load(d.dir.path());
    let (_, r) = Preferences::update(d.dir.path(), &now, |p| change(&mut p.handwriting));
    r.unwrap();
    own::sweep(d.dir.path());
}

/// This window looks at the file, as it does every second.
fn looks(d: &mut Desk) {
    d.s.lock().unwrap().refresh_prefs_now();
    d.settle();
}

/// Files of their own for `names`, of the fixture `from`.
fn files(d: &Desk, names: &[&str]) -> Vec<PathBuf> {
    let file = |name: &&str| {
        let path = d.dir.path().join(name);
        std::fs::write(&path, file_for("writer.pth", name)).unwrap();
        path
    };
    names.iter().map(file).collect()
}

/// The names on the page, from the top.
fn rows(d: &Desk) -> Vec<String> {
    let all = d.h.query_all_by_role(Role::Button);
    let mut all: Vec<_> = all
        .filter_map(|n| Some((n.rect().top(), n.accesskit_node().label()?)))
        .filter(|(_, label)| label.starts_with("Remove "))
        .collect();
    all.sort_by(|a, b| a.0.total_cmp(&b.0));
    let name = |(_, label): (f32, String)| label.trim_start_matches("Remove ").to_owned();
    all.into_iter().map(name).collect()
}

fn types(d: &mut Desk, name: &str) {
    d.h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    match name {
        "" => d.h.key_press(egui::Key::Backspace),
        name => d.h.event(egui::Event::Text(name.into())),
    }
    d.settle();
}

#[test]
fn the_page_lists_every_hand() {
    let mut d = desk();
    stored(&d, &["Marta", "Jon"]);
    d.open();
    d.samples_done();
    d.settle();
    for text in [
        PURPOSE,
        BUILT_IN,
        BUILT_IN_LINE,
        "Marta",
        "0 of 60 test words could be read",
        "Sample: Marta",
        "Jon",
        "1 of 60 test words could be read",
        "Sample: Jon",
        ADD_NOTE,
    ] {
        assert!(d.has(text), "{text}");
    }
    assert_eq!(rows(&d), ["Marta", "Jon"]);
    let samples = &app(&d.h).ui.hand_samples;
    assert_eq!(samples.strokes(Some(&id(1))), Some(&scribble(2)));
    // The built-in one stays as it is, and says why.
    assert!(!d.has("Rename Built-in") && !d.has("Remove Built-in"));
    assert!(d.card_says(BUILT_IN, BUILT_IN_CARD));
    for (name, card) in [
        ("Rename Jon", RENAME_CARD),
        ("Remove Jon", REMOVE_CARD),
        ("Sample: Jon", SAMPLE_CARD),
        ("1 of 60 test words could be read", RESULT_CARD),
        ("Jon", "You find Jon by this name"),
        (ADD, ADD_CARD),
        (HOW_TO, HOW_TO_CARD),
    ] {
        assert!(d.card_says(name, card), "{name}");
    }
    assert!(RENAME_CARD.contains("project holds the name"));
    assert!(RENAME_CARD.contains("keep the old name until you save them again"));
    assert!(HOW_TO_CARD.starts_with("Opens the page of Gargot"));
    // Each program a model can come from is named, and what FlatCraft does not do.
    for text in [ADD_CARD, ADD_NOTE, HOW_TO_CARD] {
        for from in ["Notedown", "Gargot", "Ductus"] {
            assert!(text.contains(from), "{from}: {text}");
        }
    }
    assert!(HOW_TO_CARD.contains("does not make a model from a photo or a scan"));
}

/// Every row is as high as the others, also the first one, which has no
/// buttons, and nothing in a row moves when its name is typed.
#[test]
fn the_rows_stand_still() {
    let mut d = desk();
    stored(&d, &["Marta", "Jon", "Grandma"]);
    d.open();
    d.samples_done();
    d.settle();
    let top = |d: &Desk, name: &str| d.h.get_by_label(name).rect().top();
    let tops = [BUILT_IN, "Marta", "Jon", "Grandma"].map(|name| top(&d, name));
    for two in tops.windows(2) {
        assert!((two[1] - two[0] - 60.0).abs() < 0.5, "{tops:?}");
    }
    let stay = ["Remove Jon", "Sample: Jon", "Remove Grandma", ADD];
    let rects = |d: &Desk| stay.map(|name| d.h.get_by_label(name).rect());
    let before = rects(&d);
    d.click("Rename Jon");
    assert!(d.has(RENAME_FIELD));
    assert_eq!(rects(&d), before);
}

#[test]
fn add_checks_and_then_shows() {
    let mut d = desk();
    d.open();
    *d.meter.held.lock().unwrap() = true;
    let three = files(&d, &["one.pth", "two.pth", "three.pth"]);
    d.picker.several.lock().unwrap().push(three);
    d.add();
    // One after the other, with one progress line.
    for (n, name) in ["one", "two"].iter().enumerate() {
        d.meter.begun.recv_timeout(WORKER_TIMEOUT).unwrap();
        d.h.step();
        assert!(d.has(&checking(&format!("{name}.pth"), n + 1, 3)));
        assert_eq!(d.h.query_all_by_label(PROGRESS).count(), 1);
        assert_eq!(rows(&d).len(), n);
        d.meter.go.send(()).unwrap();
        d.until("its row", |d| rows(d).len() == n + 1);
    }
    // Stop ends the third one, and what is there stays.
    d.meter.begun.recv_timeout(WORKER_TIMEOUT).unwrap();
    d.click(STOP);
    d.meter.stopped.recv_timeout(WORKER_TIMEOUT).unwrap();
    assert!(d.has(STOPPED) && !d.has(PROGRESS));
    assert_eq!(rows(&d), ["one", "two"]);
    assert_eq!(d.h.query_all_by_label(RESULT).count(), 2);
    d.click("OK");
    assert_eq!(d.names(), ["one", "two"]);
}

#[test]
fn stop_forgets_the_files_that_wait() {
    let mut d = desk();
    d.open();
    *d.meter.held.lock().unwrap() = true;
    let two = files(&d, &["one.pth", "two.pth"]);
    d.picker.several.lock().unwrap().push(two);
    d.add();
    d.meter.begun.recv_timeout(WORKER_TIMEOUT).unwrap();
    d.click(STOP);
    d.meter.stopped.recv_timeout(WORKER_TIMEOUT).unwrap();
    *d.meter.held.lock().unwrap() = false;
    d.settle();
    assert!(!app(&d.h).ui.settings.handwriting.checking());
    assert!(rows(&d).is_empty() && d.on("OK") && !d.on("Apply"));
}

#[test]
fn add_takes_fchw_and_pth() {
    let mut d = desk();
    d.open();
    let mut picked = files(&d, &["Sunday.pth"]);
    let folder = d.dir.path().join("b");
    std::fs::create_dir_all(&folder).unwrap();
    // The same name twice, and one that is no model.
    picked.push(folder.join("Sunday.fchw"));
    std::fs::copy(fixture("tiny.fchw"), &picked[1]).unwrap();
    picked.push(folder.join("diary.pth"));
    std::fs::write(&picked[2], b"Dear diary").unwrap();
    d.picker.several.lock().unwrap().push(picked);
    d.add();
    d.checked();
    assert_eq!(rows(&d), ["Sunday", "Sunday 2"]);
    let why = "diary.pth: This is not a model file from Notedown, Gargot or Ductus. The list stays as it is.";
    assert!(d.has(why) && d.has(REPORT));
    d.click("Apply");
    assert_eq!(d.names(), ["Sunday", "Sunday 2"]);
    assert_eq!(d.writes("Sunday"), "Sunday");
    assert_eq!(d.writes("Sunday 2"), "tiny");
}

#[test]
fn a_file_of_the_list_marks_its_row() {
    let mut d = desk();
    d.open();
    let one = files(&d, &["one.pth"]).remove(0);
    d.pick_this(&one);
    d.checked();
    d.click("Rename one");
    types(&mut d, "Sunday");
    d.click(RENAME_DONE);
    let mark = app(&d.h).tokens.accent_layout.gamma_multiply(0.12);
    let marked = |d: &Desk| {
        painted(&d.h).iter().any(|s| match s {
            // The tab of the page has the same colour.
            egui::Shape::Rect(r) => r.fill == mark && r.rect.height() > 50.0,
            _ => false,
        })
    };
    assert!(!marked(&d));
    d.pick_this(&one);
    d.checked();
    assert!(marked(&d));
    assert_eq!(rows(&d), ["Sunday"]);
    assert!(d.has("one.pth is in the list already: it is \"Sunday\"."));
    d.click("OK");
    assert_eq!((d.names(), d.models().len()), (vec!["Sunday".into()], 1));
}

#[test]
fn rename_in_place() {
    let mut d = desk();
    stored(&d, &["Marta", "Jon"]);
    d.open();
    d.click("Rename Marta");
    assert!(d.has(RENAME_FIELD) && !d.has("Rename Marta"));
    types(&mut d, "Grandma");
    d.h.key_press(egui::Key::Enter);
    d.settle();
    assert_eq!(rows(&d), ["Grandma", "Jon"]);
    assert!(!d.has(RENAME_FIELD) && d.has("Rename Grandma"));

    // Escape brings the old name back, and the window stays.
    d.click("Rename Grandma");
    types(&mut d, "x");
    d.h.key_press(egui::Key::Escape);
    d.settle();
    assert!(app(&d.h).ui.show_settings);
    assert_eq!(rows(&d), ["Grandma", "Jon"]);

    // An empty name is refused, and Enter does not take it.
    d.click("Rename Grandma");
    types(&mut d, "");
    assert!(d.has(RENAME_EMPTY) && !d.on(RENAME_DONE));
    assert!(d.card_says(RENAME_DONE, RENAME_EMPTY));
    d.h.get_by_label(RENAME_FIELD).focus();
    d.settle();
    d.h.key_press(egui::Key::Enter);
    d.settle();
    assert!(d.has(RENAME_FIELD));
    // 60 letters are the most, and a name that is taken gets a number.
    types(&mut d, &"m".repeat(80));
    assert_eq!(rows(&d)[0], "m".repeat(60));
    types(&mut d, "jon");
    d.click(RENAME_DONE);
    assert_eq!(rows(&d), ["jon 2", "Jon"]);

    // What is typed counts for OK, also without Done.
    d.click("Rename Jon");
    types(&mut d, "Jonny");
    d.click("OK");
    assert_eq!(d.names(), ["jon 2", "Jonny"]);
}

#[test]
fn remove_asks_and_says_what_stays() {
    let mut d = desk();
    stored(&d, &["Marta", "Jon"]);
    let mut original = d.dir.path().to_path_buf();
    original.push("original.fchw");
    std::fs::copy(fixture("tiny.fchw"), &original).unwrap();
    d.writes("Marta");
    let was = d.s.lock().unwrap().doc().document.objects[0].clone();
    d.open();
    d.click("Remove Marta");
    assert!(d.has("Remove \"Marta\"?"));
    for line in REMOVE_BODY {
        assert!(d.has(line), "{line}");
    }
    assert!(!d.has(REMOVE_LAST));
    // Enter and Escape keep it, and the window stays.
    for key in [egui::Key::Enter, egui::Key::Escape] {
        d.h.key_press(key);
        d.settle();
        assert!(!d.has("Remove \"Marta\"?") && app(&d.h).ui.show_settings);
        assert_eq!(rows(&d), ["Marta", "Jon"]);
        d.click("Remove Marta");
    }
    d.click(KEEP);
    d.click("Remove Marta");
    d.click(REMOVE);
    assert_eq!(rows(&d), ["Jon"]);
    // Nothing is gone before Apply.
    assert_eq!((d.names().len(), d.models().len()), (2, 2));
    d.click("Apply");
    assert_eq!(d.names(), ["Jon"]);
    d.until("the sweep", |d| d.models() == [id(1).file()]);
    assert!(original.exists());
    assert!(d.s.lock().unwrap().doc().document.objects[0].shares_with(&was));
}

#[test]
fn cancel_leaves_the_list_alone() {
    let mut d = desk();
    stored(&d, &["Marta", "Jon"]);
    let before = (d.choice(), d.models().len());
    d.open();
    d.pick("writer.pth", "new.pth");
    d.checked();
    d.click("Rename Jon");
    types(&mut d, "x");
    d.click("Remove Marta");
    d.click(REMOVE);
    assert_eq!(rows(&d), ["x", "new"]);
    d.click("Cancel");
    d.until("the sweep", |d| d.models().len() == before.1);
    assert_eq!(d.choice(), before.0);
    d.open();
    assert_eq!(rows(&d), ["Marta", "Jon"]);
    assert!(!d.on("Apply") && !d.has(RENAME_FIELD));
}

/// Whether nothing can be stored. An administrator may write everywhere.
#[cfg(unix)]
fn locked(d: &Desk, on: bool) -> bool {
    use std::os::unix::fs::PermissionsExt as _;
    let mode = if on { 0o555 } else { 0o755 };
    let mode = std::fs::Permissions::from_mode(mode);
    std::fs::set_permissions(d.dir.path(), mode).unwrap();
    std::fs::write(d.dir.path().join("probe"), "").is_err()
}

#[cfg(unix)]
const NOT_SAVED: &str = "Nothing was saved. Press Apply to try again.";

#[cfg(unix)]
fn says_not_saved(d: &Desk) -> bool {
    d.h.query_all_by_label_contains(NOT_SAVED).count() > 0
}

/// The original of an added hand may be deleted by now.
#[cfg(unix)]
#[test]
fn a_store_that_fails_loses_nothing() {
    let mut d = desk();
    stored(&d, &["Marta", "Jon"]);
    d.open();
    d.pick("writer.pth", "new.pth");
    d.checked();
    d.click("Rename Jon");
    types(&mut d, "Jonny");
    d.click("Remove Marta");
    d.click(REMOVE);
    if !locked(&d, true) {
        locked(&d, false);
        return;
    }
    for button in ["OK", "Apply"] {
        d.click(button);
        assert!(app(&d.h).ui.show_settings, "{button}");
        assert!(says_not_saved(&d) && d.on("Apply"), "{button}");
        assert_eq!(rows(&d), ["Jonny", "new"], "{button}");
    }
    own::sweep(d.dir.path());
    assert_eq!(d.models().len(), 3);
    locked(&d, false);
    // What the session has is what is stored.
    assert_eq!(d.names(), ["Marta", "Jon"]);
    // Something else is stored first.
    (d.s.lock().unwrap())
        .update_prefs(|p| p.rotate_each = true)
        .unwrap();
    own::sweep(d.dir.path());
    d.settle();
    assert_eq!(rows(&d), ["Jonny", "new"]);
    d.click("Apply");
    assert!(!says_not_saved(&d) && !d.on("Apply"));
    assert_eq!(d.names(), ["Jonny", "new"]);
    assert!(Preferences::load(d.dir.path()).rotate_each);
    d.until("the sweep", |d| d.models().len() == 2);
    d.click("OK");
    assert!(!app(&d.h).ui.show_settings);
    assert_eq!(d.writes("new"), "new");
}

#[cfg(unix)]
#[test]
fn cancel_after_a_failed_store_says_what_is_lost() {
    let lost = "new was not saved. Cancel removes FlatCraft's copy.";
    let mut d = desk();
    d.open();
    d.pick("writer.pth", "new.pth");
    d.checked();
    if !locked(&d, true) {
        locked(&d, false);
        return;
    }
    d.click("OK");
    locked(&d, false);
    for how in ["Cancel", "escape"] {
        match how {
            "escape" => {
                d.h.key_press(egui::Key::Escape);
                d.settle();
            }
            name => d.click(name),
        }
        assert!(d.has(lost), "{how}");
        // Enter is the safe way.
        d.h.key_press(egui::Key::Enter);
        d.settle();
        assert!(!d.has(lost) && app(&d.h).ui.show_settings, "{how}");
        assert_eq!((rows(&d).len(), d.models().len()), (1, 1), "{how}");
    }
    d.click("Cancel");
    d.click("Cancel anyway");
    assert!(!app(&d.h).ui.show_settings);
    d.until("the sweep", |d| d.models().is_empty());
    assert_eq!(d.choice(), HandwritingPrefs::default());
    d.open();
    assert!(rows(&d).is_empty() && !says_not_saved(&d));
}

/// Another page, and nothing that needs a question.
#[cfg(unix)]
#[test]
fn every_page_waits_after_a_failed_store() {
    let reload = "Reload changed files automatically";
    let mut d = desk();
    d.open();
    d.tab("General");
    let was = Preferences::load(d.dir.path()).auto_reload;
    d.click(reload);
    if !locked(&d, true) {
        locked(&d, false);
        return;
    }
    d.click("OK");
    locked(&d, false);
    assert!(app(&d.h).ui.show_settings && says_not_saved(&d) && d.on("Apply"));
    // Plain words first, those of the system behind them.
    let why = format!("{NOT_SAVED} FlatCraft may not write there: Permission denied");
    assert!(d.h.query_all_by_label_contains(&why).count() > 0);
    assert_eq!(d.s.lock().unwrap().prefs.auto_reload, was);
    // Taken back by hand, nothing waits any more.
    d.click(reload);
    assert!(!says_not_saved(&d) && !d.on("Apply"));
    d.click(reload);
    d.click("Cancel");
    assert!(!app(&d.h).ui.show_settings);
    assert_eq!(d.s.lock().unwrap().prefs.auto_reload, was);
}

/// Agents lose the permission at once. Given back, it waits for Apply.
#[cfg(unix)]
#[test]
fn a_permission_taken_from_agents_is_gone_at_once() {
    let allow = "Allow agents to start jobs";
    let mut d = desk();
    let may = |d: &Desk| d.s.lock().unwrap().prefs.allow_agent_cuts;
    let stored = |d: &Desk| Preferences::load(d.dir.path()).allow_agent_cuts;
    (d.s.lock().unwrap())
        .update_prefs(|p| p.allow_agent_cuts = true)
        .unwrap();
    d.open();
    d.tab("Agents");
    d.click(allow);
    if !locked(&d, true) {
        locked(&d, false);
        return;
    }
    d.click("Apply");
    locked(&d, false);
    assert!(says_not_saved(&d) && d.on("Apply"));
    assert!(!may(&d) && stored(&d));
    // Nothing happens before Apply, also with the second thoughts.
    d.click(allow);
    assert!(d.on("Apply") && !may(&d));
    d.click("Apply");
    assert!(may(&d) && stored(&d) && !d.on("Apply"));
    d.click(allow);
    d.click("Apply");
    assert!(!may(&d) && !stored(&d));
}

/// The file still says yes after Cancel: the row says so, and Apply can
/// store it later.
#[cfg(unix)]
#[test]
fn a_permission_that_is_off_only_here_says_so() {
    use flatcraft::ui::settings_window::AGENTS_OFF_NOT_SAVED;
    let allow = "Allow agents to start jobs";
    let mut d = desk();
    let stored = |d: &Desk| Preferences::load(d.dir.path()).allow_agent_cuts;
    (d.s.lock().unwrap())
        .update_prefs(|p| p.allow_agent_cuts = true)
        .unwrap();
    d.open();
    d.tab("Agents");
    assert!(!d.has(AGENTS_OFF_NOT_SAVED));
    d.click(allow);
    if !locked(&d, true) {
        locked(&d, false);
        return;
    }
    d.click("Apply");
    assert!(d.has(AGENTS_OFF_NOT_SAVED));
    d.click("Cancel");
    locked(&d, false);
    d.open();
    d.tab("Agents");
    assert!(d.has(AGENTS_OFF_NOT_SAVED) && stored(&d));
    assert!(d.on("Apply"));
    // Nothing was changed here, so nothing is lost on the way out.
    let ways = ["Go to Machines", "Go to Materials"];
    let open = |d: &mut Desk| {
        d.tab("Jobs");
        let on = ways.map(|way| d.on(way));
        d.tab("Agents");
        on
    };
    assert_eq!(open(&mut d), [true; 2]);
    d.click(allow);
    assert_eq!(open(&mut d), [false; 2], "a change of the person");
    d.click(allow);
    d.click("Apply");
    assert!(!d.has(AGENTS_OFF_NOT_SAVED) && !stored(&d) && !d.on("Apply"));
    assert!(!d.s.lock().unwrap().prefs.allow_agent_cuts);
}

/// One that was never stored has nothing to wait for.
#[test]
fn a_new_hand_that_is_removed_goes_at_once() {
    let mut d = desk();
    d.open();
    d.pick("writer.pth", "new.pth");
    d.checked();
    assert_eq!(d.models().len(), 1);
    d.click("Remove new");
    assert!(d.has("This hand is not stored yet, so FlatCraft deletes its copy of the model at once. Cancel does not bring it back."));
    assert!(!d.has(REMOVE_BODY[0]));
    d.click(REMOVE);
    d.until("the sweep", |d| d.models().is_empty());
    assert!(!d.on("Apply"));
}

#[test]
fn another_window_added_one() {
    let mut d = desk();
    stored(&d, &["Marta", "Jon"]);
    d.s.lock().unwrap().watch_prefs_file();
    d.open();
    d.click("Rename Marta");
    types(&mut d, "Grandma");
    let theirs = Hand {
        id: id(7),
        name: "Theirs".into(),
        ..d.choice().hands[1].clone()
    };
    elsewhere(&d, |l| {
        l.add(theirs);
        l.remove(&id(1));
    });
    looks(&mut d);
    assert_eq!(rows(&d), ["Grandma", "Theirs"]);
    assert!(d.has(RENAME_FIELD), "the person still types");
    d.click("OK");
    assert_eq!(d.names(), ["Grandma", "Theirs"]);
}

/// The window may not have seen the removal yet when the file is picked, and
/// it may come after that.
#[test]
fn a_hand_removed_elsewhere_can_be_added_again() {
    let mut d = desk();
    d.s.lock().unwrap().watch_prefs_file();
    d.open();
    let file = files(&d, &["one.pth"]).remove(0);
    d.pick_this(&file);
    d.checked();
    d.click("OK");
    let one = d.choice().hands[0].id.clone();

    d.open();
    elsewhere(&d, |l| l.remove(&one));
    assert!(d.models().is_empty());
    d.pick_this(&file);
    d.checked();
    assert_eq!(rows(&d), ["one"]);
    assert!(d.on("Apply"));
    d.click("OK");
    assert_eq!((d.names(), d.models().len()), (vec!["one".into()], 1));

    // Both add it, and the other one takes it away again.
    elsewhere(&d, |l| l.remove(&one));
    looks(&mut d);
    d.open();
    d.pick_this(&file);
    d.checked();
    let hand = Hand {
        id: one.clone(),
        name: "theirs".into(),
        passed: 1,
        tries: 2,
        sample: None,
        letters_from: "x".into(),
        model: None,
    };
    elsewhere(&d, |l| l.add(hand));
    looks(&mut d);
    assert_eq!(rows(&d), ["one"]);
    elsewhere(&d, |l| l.remove(&one));
    looks(&mut d);
    assert_eq!(rows(&d), ["one"]);
    d.click("OK");
    assert_eq!((d.names(), d.models().len()), (vec!["one".into()], 1));
}

fn many(n: usize) -> Vec<String> {
    (1..=n).map(|n| format!("Hand {n}")).collect()
}

#[test]
fn twenty_hands_dim_add() {
    let mut d = desk();
    let names = many(MAX_HANDS);
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    stored(&d, &names[..MAX_HANDS - 1]);
    d.open();
    // Of three files one finds a place.
    let three = files(&d, &["a.pth", "b.pth", "c.pth"]);
    d.picker.several.lock().unwrap().push(three);
    d.add();
    d.checked();
    assert_eq!(rows(&d).len(), MAX_HANDS);
    assert!(rows(&d).contains(&"a".into()) && d.has(NO_ROOM));
    assert!(FULL.contains(&format!("at most {MAX_HANDS} ")));
    assert!(!d.on(ADD) && d.card_says(ADD, FULL));
    d.click("Remove a");
    d.click(REMOVE);
    assert!(d.on(ADD) && !d.has(NO_ROOM));
}

/// Add is dimmed then.
#[test]
fn a_lost_hand_of_a_full_list_says_what_comes_first() {
    let mut d = desk();
    let names = many(MAX_HANDS);
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    stored(&d, &names);
    std::fs::remove_file(own::path(d.dir.path(), &id(0))).unwrap();
    d.s.lock().unwrap().follow_hand();
    d.open();
    assert!(d.card_says(
        OWN_LOST,
        "the list is full. Remove a hand, then add the same file again."
    ));
    d.click("Remove Hand 2");
    d.click(REMOVE);
    assert!(d.card_says(OWN_LOST, OWN_LOST_CARD));
}

/// The lines of the check above them go when it ends.
#[test]
fn the_links_keep_the_keyboard_when_a_check_ends() {
    for link in [HOW_TO, REPORT] {
        let mut d = desk();
        d.open();
        *d.meter.held.lock().unwrap() = true;
        let two = files(&d, &["diary.pth", "one.pth"]);
        std::fs::write(&two[0], b"Dear diary").unwrap();
        d.picker.several.lock().unwrap().push(two);
        d.add();
        // A frame starts it, once the first one is refused.
        d.until("the second check", |d| d.meter.begun.try_recv().is_ok());
        d.h.step();
        assert!(d.has(PROGRESS));
        d.h.get_by_label(link).focus();
        d.h.step();
        d.h.step();
        assert!(d.h.get_by_label(link).is_focused(), "{link}");
        d.meter.go.send(()).unwrap();
        d.checked();
        assert!(!d.has(PROGRESS));
        assert!(d.h.get_by_label(link).is_focused(), "{link}");
    }
}

/// In a large window and in the smallest one.
#[test]
fn long_names_and_twenty_rows() {
    for size in [[1400.0, 900.0], MIN_WINDOW] {
        let dir = tempfile::tempdir().unwrap();
        let s = session(&dir);
        let tiny = Handwriter::from_file(fixture("tiny.fchw"));
        let mut d = desk_sized(tiny, dir, s, size);
        let long = "W".repeat(60);
        let mut names = many(MAX_HANDS);
        names[0] = long.clone();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        stored(&d, &names);
        d.open();
        d.samples_done();
        d.settle();
        let rect = |d: &Desk, name: &str| d.h.get_by_label(name).rect();
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, size.into());
        // The long name is cut short, and what stands beside it has its room.
        let name = rect(&d, &long);
        let sample = rect(&d, &format!("Sample: {long}"));
        let rename = rect(&d, &format!("Rename {long}"));
        assert!(name.right() <= sample.left() && sample.right() <= rename.left());
        assert!(sample.width() > 100.0, "{sample:?}");
        // The heading, Add and the buttons of the window do not scroll.
        let stay = [PURPOSE, ADD, HOW_TO, "OK", "Cancel"];
        let before = stay.map(|name| rect(&d, name));
        assert!(before.iter().all(|r| screen.contains_rect(*r)), "{size:?}");
        // A part that is cut off has a place too, but no pointer gets there.
        assert!(d.card_says(ADD, FULL) && d.card_says(HOW_TO, HOW_TO_CARD));
        let add = rect(&d, ADD);
        let last = format!("Rename {}", names[MAX_HANDS - 1]);
        assert!(rect(&d, &last).top() > add.top());
        // The keyboard gets to the last row, and the list follows.
        d.h.get_by_label(&last).focus();
        d.settle();
        assert!(rect(&d, &last).bottom() <= add.top(), "{size:?}");
        assert_eq!(stay.map(|name| rect(&d, name)), before);
        assert!(rect(&d, BUILT_IN_LINE).bottom() < before[0].bottom());
    }
}

#[test]
fn tab_goes_through_a_row_from_left_to_right() {
    let mut d = desk();
    stored(&d, &["Marta", "Jon"]);
    d.open();
    d.h.get_by_label("Rename Marta").focus();
    d.settle();
    for next in ["Remove Marta", "Rename Jon", "Remove Jon", ADD] {
        d.h.key_press(egui::Key::Tab);
        d.settle();
        let node = d.h.get_by_role_and_label(Role::Button, next);
        assert!(node.is_focused(), "{next}");
    }
}

/// Models that can be read, and write a scribble.
fn scribbler() -> Handwriter {
    let reads = |_: &std::path::Path| {
        let writer: LineWriter = Arc::new(|_, _, _, _| Ok(scribble(4)));
        Ok(("mine".to_owned(), writer))
    };
    Handwriter::from_file(fixture("tiny.fchw")).reading_with(Box::new(reads))
}

/// A sample comes when it is ready, maybe in the middle of a click.
#[test]
fn a_sample_that_arrives_takes_no_focus_and_no_click() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut d = desk_sized(scribbler(), dir, s, [1400.0, 900.0]);
    stored(&d, &["Marta"]);
    let sample = own::path(d.dir.path(), &id(0)).with_extension("sample");
    std::fs::remove_file(sample).unwrap();
    let turn = d.s.lock().unwrap().handwriter.take(Origin::Agent).unwrap();
    d.open();
    assert_eq!(d.h.query_all_by_label(SAMPLE_WAITS).count(), 2);
    d.h.get_by_label("Remove Marta").focus();
    d.settle();
    drop(turn);
    d.samples_done();
    assert!(d.has("Sample: Marta"));
    assert!(d.h.get_by_label("Remove Marta").is_focused());
}

/// Nor does a row above that goes.
#[test]
fn a_row_that_goes_leaves_the_keyboard_where_it_is() {
    let mut d = desk();
    stored(&d, &["Marta", "Jon"]);
    d.s.lock().unwrap().watch_prefs_file();
    d.open();
    d.samples_done();
    d.click("Rename Jon");
    elsewhere(&d, |l| l.remove(&id(0)));
    looks(&mut d);
    assert_eq!(rows(&d), ["Jon"]);
    assert!(d.h.get_by_label(RENAME_FIELD).is_focused());
}

/// The model of 0.5.0 is a hand of the list. It has no sample yet.
#[test]
fn a_model_of_0_5_0_gets_its_sample() {
    let dir = tempfile::tempdir().unwrap();
    let mine = id(3);
    let text = format!(
        "[handwriting]\nown = true\n\n[handwriting.model]\nfile = \"{}\"\nname = \"mine\"\npassed = 41\ntries = 60\n",
        mine.file()
    );
    std::fs::write(dir.path().join("preferences.toml"), text).unwrap();
    std::fs::create_dir_all(dir.path().join("handwriting")).unwrap();
    std::fs::copy(fixture("tiny.fchw"), own::path(dir.path(), &mine)).unwrap();
    let s = session(&dir);
    s.lock().unwrap().prefs = Preferences::load(dir.path());
    let mut d = desk_sized(scribbler(), dir, s, [1400.0, 900.0]);
    d.open();
    assert!(d.has("mine") && d.has("41 of 60 test words could be read"));
    d.samples_done();
    d.settle();
    assert!(d.has("Sample: mine"));
    // It is kept beside the model for the next time.
    let kept = hands::load_sample(d.dir.path(), &mine);
    assert_eq!(kept, Some(scribble(4)));
    assert!(!d.on("Apply"));
}

/// A model that is being added is lost with a quit.
#[test]
fn a_close_names_a_model_that_is_added() {
    let mut d = desk();
    d.open();
    *d.meter.held.lock().unwrap() = true;
    let one = files(&d, &["one.pth"]);
    d.picker.several.lock().unwrap().push(one);
    d.add();
    d.meter.begun.recv_timeout(WORKER_TIMEOUT).unwrap();
    let root = d.h.input_mut().viewports.entry(egui::ViewportId::ROOT);
    root.or_default().events.push(egui::ViewportEvent::Close);
    let got = capture(&mut d.h, |h| h.step());
    assert!(got.viewport.contains(&egui::ViewportCommand::CancelClose));
    d.h.step();
    let note = checking("one.pth", 1, 1);
    assert!(d.has(&format!("FlatCraft is still at it: {note}")));
    // It is in the list then, but not kept before the person says OK.
    d.meter.go.send(()).unwrap();
    d.until("its row", |d| rows(d).len() == 1);
    assert!(!app(&d.h).ui.closing && app(&d.h).ui.unsaved.is_none());
    assert!(app(&d.h).ui.show_settings);
}
