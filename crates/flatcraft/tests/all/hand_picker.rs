//! The row "Hand" of the Handwriting section: a hand is picked like a font,
//! nothing happens before Apply, and the words stay whatever happens to the
//! hand. The models are made up, see `handwriting_worker.rs`.

use crate::common;
use crate::handwriting_worker::{Desk, desk, desk_in, zigzags};

use common::*;
use egui::Key;
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use flatcraft::ui::MIN_WINDOW;
use flatcraft::ui::inspector::handwriting::*;
use flatcraft::ui::settings_window::Page;
use flatcraft_core::document::ObjectId;
use flatcraft_engine::handwriting::hands::{self, Hand, HandId, MAX_HANDS};
use flatcraft_engine::handwriting::{BUSY_WINDOW, HAND_GONE, NO_HAND, own};
use flatcraft_engine::prefs::{PanelUser, Preferences};
use flatcraft_engine::session::Origin;
use serde_json::json;

const HAND: &str = "Hand";
const BUILT_IN: &str = "Built-in";
const ADD: &str = "Add handwriting...";

/// The id of the hand `name`.
fn id(name: &str) -> HandId {
    HandId::of(&[name.as_bytes()])
}

/// Strokes of a sample, to be told from those of the pen.
fn sample(name: &str) -> flatcraft_engine::handwriting::Strokes {
    zigzags(name, 7, 6)
}

impl Desk {
    /// Adds these hands, as Settings does.
    fn hands(&mut self, names: &[&str]) {
        std::fs::create_dir_all(self.dir.path().join("handwriting")).unwrap();
        for name in names {
            let id = id(name);
            std::fs::write(own::path(self.dir.path(), &id), format!("{name}-model")).unwrap();
            hands::keep_sample(self.dir.path(), &id, &sample(name)).unwrap();
            let hand = Hand {
                id,
                name: (*name).into(),
                passed: 30,
                tries: 60,
                sample: None,
                letters_from: format!("{name}-model"),
                model: None,
            };
            let mut s = self.s.lock().unwrap();
            s.update_prefs(|p| p.handwriting.add(hand)).unwrap();
        }
        self.show();
    }

    fn remove(&mut self, name: &str) {
        let id = id(name);
        (self.s.lock().unwrap())
            .update_prefs(|p| p.handwriting.remove(&id))
            .unwrap();
        self.show();
    }

    /// Writes `lines` with the hand `hand`.
    fn card_by(&mut self, hand: &str, lines: &[&str]) -> u64 {
        let at = json!({ "x": 60.0, "y": 60.0 });
        let params = json!({ "lines": lines, "at": at, "size_mm": 10.0, "hand": hand });
        let id = self.run("object.handwriting", params)["id"].as_u64();
        self.show();
        id.unwrap()
    }

    /// What the row says.
    fn hand(&self) -> String {
        self.text(HAND)
    }

    fn is_open(&self) -> bool {
        self.h.query_by_label(ADD).is_some()
    }

    fn open(&mut self) {
        self.click(HAND);
        self.h.step();
        assert!(self.is_open(), "the list opens");
    }

    /// The names in the list, from the top.
    fn listed(&self) -> Vec<String> {
        let rows = self.h.query_all_by_role(Role::ListBoxOption);
        let mut rows: Vec<_> = rows
            .filter_map(|n| Some((n.rect().top(), n.accesskit_node().label()?)))
            .collect();
        rows.sort_by(|a, b| a.0.total_cmp(&b.0));
        rows.into_iter().map(|(_, name)| name).collect()
    }

    fn row(&self, name: &str) -> egui_kittest::Node<'_> {
        let mut rows = self.h.query_all_by_role(Role::ListBoxOption);
        let row = rows.find(|n| n.accesskit_node().label().as_deref() == Some(name));
        row.expect("the row is there")
    }

    fn pick(&mut self, name: &str) {
        self.open();
        let at = self.row(name).rect().center();
        click_at(&mut self.h, at);
        self.h.step();
        assert!(!self.is_open(), "a pick closes the list");
    }

    fn keys(&mut self, keys: &[Key]) {
        for key in keys {
            self.h.key_press(*key);
            self.h.step();
            self.h.step();
        }
    }

    /// The models of its lines.
    fn models(&self, id: u64) -> Vec<String> {
        let lines = self.object(id).handwriting.unwrap().lines;
        lines.into_iter().map(|l| l.model).collect()
    }

    fn its_hand(&self, id: u64) -> Option<String> {
        self.object(id).handwriting.unwrap().hand.map(|h| h.name)
    }

    /// The hand used last, as it is stored.
    fn last(&self) -> Option<HandId> {
        Preferences::load(self.dir.path()).handwriting.last
    }

    /// A new handwriting waits at its marker.
    fn new_card(&mut self) {
        self.select(&[]);
        let doc = self.doc_id();
        let st = &mut app_mut(&mut self.h).ui.prepare.handwriting;
        st.drafts.place(doc, [50.0, 60.0]);
        self.h.step();
        self.h.step();
    }

    /// Without a hand of its own, as before there was a list.
    fn forget_hand(&mut self, id: u64, model: &str) {
        let mut s = self.s.lock().unwrap();
        let o = s.doc_mut().document.get_mut(ObjectId(id)).unwrap();
        let h = o.handwriting.as_mut().unwrap();
        h.hand = None;
        h.lines.iter_mut().for_each(|l| l.model = model.into());
        drop(s);
        // The window sees it with the next change.
        self.run("object.rename", json!({ "id": id, "name": "old" }));
        self.show();
    }

    /// Nobody may write into the folder with the settings. `false` for an
    /// administrator, who may anyway.
    #[cfg(unix)]
    fn locked(&self, on: bool) -> bool {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = std::fs::Permissions::from_mode(if on { 0o555 } else { 0o755 });
        std::fs::set_permissions(self.dir.path(), mode).unwrap();
        std::fs::write(self.dir.path().join("probe"), "").is_err()
    }
}

// ------------------------------------------------- the draft

#[test]
fn hand_is_a_change_until_apply() {
    let mut d = desk();
    d.hands(&["Marta", "Jon"]);
    let card = d.card_by(BUILT_IN, &["ab", "cd"]);
    let (old, undo, rev) = (d.strokes(card), undo_len(&d.s), d.rev());
    assert_eq!(d.hand(), BUILT_IN);
    d.pick("Marta");
    assert_eq!(d.hand(), "Marta");
    assert!(d.has(NOT_WRITTEN) && d.on(APPLY) && !d.on(AGAIN));
    assert_eq!((d.rev(), d.strokes(card)), (rev, old.clone()));
    // Only looking is not using.
    assert_eq!(d.last(), None);
    // The hand it has is no change.
    d.pick(BUILT_IN);
    assert!(!d.has(NOT_WRITTEN) && !d.on(APPLY));
    d.pick("Marta");
    d.click(DISCARD);
    assert_eq!(d.hand(), BUILT_IN);
    d.pick("Marta");
    d.click(APPLY);
    d.done();
    assert_eq!(d.models(card), [id("Marta").as_str(); 2]);
    assert_eq!(d.its_hand(card).as_deref(), Some("Marta"));
    assert_eq!(d.words(card), "ab\ncd");
    assert_eq!((undo_len(&d.s), d.hand()), (undo + 1, "Marta".into()));
    assert!(!d.has(NOT_WRITTEN));
    assert_eq!(d.last(), Some(id("Marta")));
    d.run("edit.undo", json!({}));
    d.show();
    assert_eq!((d.strokes(card), d.hand()), (old, BUILT_IN.into()));
}

#[test]
fn a_new_handwriting_starts_with_the_last_hand() {
    let mut d = desk();
    d.hands(&["Marta", "Jon"]);
    d.new_card();
    assert_eq!(d.hand(), BUILT_IN);
    d.pick("Marta");
    d.type_in(WORDS, "ab");
    assert_eq!(d.last(), None);
    d.click(APPLY);
    d.done();
    let new = d.s.lock().unwrap().doc().document.objects[0].id.0;
    assert_eq!(d.models(new), [id("Marta").as_str()]);
    assert_eq!(d.last(), Some(id("Marta")));
    d.new_card();
    assert_eq!(d.hand(), "Marta");
    // An agent with another hand changes nothing here.
    let params = json!({ "id": new, "hand": "Jon" });
    let mut s = d.s.lock().unwrap();
    s.execute("object.set_handwriting", params, Origin::Agent)
        .unwrap();
    drop(s);
    d.show();
    assert_eq!((d.hand(), d.last()), ("Marta".into(), Some(id("Marta"))));
    // After a restart too.
    let Desk { dir, h, s, pen, .. } = d;
    drop((h, s, pen));
    let mut d = desk_in(dir, 4, [1400.0, 900.0]);
    d.new_card();
    assert_eq!(d.hand(), "Marta");
    // The built-in one takes over when it is gone.
    d.remove("Marta");
    assert_eq!(d.hand(), BUILT_IN);
}

/// The settings cannot be stored: the writing goes well.
#[cfg(unix)]
#[test]
fn a_last_hand_that_cannot_be_stored_stops_nothing() {
    let mut d = desk();
    d.hands(&["Marta"]);
    let card = d.card_by(BUILT_IN, &["ab"]);
    d.pick("Marta");
    let locked = d.locked(true);
    d.click(APPLY);
    d.done();
    d.locked(false);
    assert_eq!(d.models(card), [id("Marta").as_str()]);
    assert!(!d.has(NOT_WRITTEN));
    if locked {
        assert_eq!(d.last(), None);
    }
    d.new_card();
    assert_eq!(d.hand(), "Marta");
}

#[test]
fn a_stopped_hand_was_not_used() {
    let mut d = desk();
    d.hands(&["Marta"]);
    let card = d.card_by(BUILT_IN, &["ab"]);
    d.pick("Marta");
    d.pen.hold();
    d.click(APPLY);
    d.pen.begins("ab");
    d.stop();
    d.pen.finish();
    d.done();
    assert_eq!((d.models(card), d.last()), (vec!["pen".into()], None));
    assert_eq!(d.hand(), "Marta", "the pick stays");
}

/// What another window did.
impl Desk {
    fn elsewhere(&self, change: impl FnOnce(&mut Preferences)) {
        let now = Preferences::load(self.dir.path());
        Preferences::update(self.dir.path(), &now, change)
            .1
            .unwrap();
    }

    fn count(&self) -> usize {
        self.s.lock().unwrap().doc().document.objects.len()
    }
}

/// A pick stays, also when it is the hand used last and that changes.
#[test]
fn a_new_handwriting_keeps_the_hand_that_was_picked() {
    let mut d = desk();
    d.hands(&["Marta", "Jon"]);
    let last = |d: &mut Desk, name: &str| {
        let id = id(name);
        (d.s.lock().unwrap())
            .update_prefs(|p| p.handwriting.last = Some(id))
            .unwrap();
        d.show();
    };
    last(&mut d, "Marta");
    d.new_card();
    d.type_in(WORDS, "ab");
    d.pick("Jon");
    d.pick("Marta");
    last(&mut d, "Jon");
    assert_eq!(d.hand(), "Marta");
    d.click(APPLY);
    d.done();
    let new = d.s.lock().unwrap().doc().document.objects[0].id.0;
    assert_eq!(d.models(new), [id("Marta").as_str()]);
}

#[test]
fn a_new_handwriting_says_when_its_pick_is_gone() {
    let mut d = desk();
    d.hands(&["Marta", "Jon"]);
    d.new_card();
    d.type_in(WORDS, "ab");
    d.pick(BUILT_IN);
    d.pick("Jon");
    (d.s.lock().unwrap())
        .update_prefs(|p| p.handwriting.last = Some(id("Jon")))
        .unwrap();
    d.show();
    d.remove("Jon");
    assert_eq!(d.hand(), "Jon (not on this computer)");
    assert!(d.has(PICK_GONE) && !d.has(NOT_HERE));
    assert!(d.card_says(HAND, &PICK_GONE_CARD.replace("{name}", "Jon")));
    assert!(d.card_says(HAND, &PICK_GONE_HOW.replace("{link}", TAKE_BACK)));
    d.dimmed(APPLY, NO_HAND);
    d.click(TAKE_BACK);
    d.h.step();
    assert_eq!((d.hand(), d.text(WORDS)), (BUILT_IN.into(), "ab".into()));
    assert!(!d.has(TAKE_BACK) && d.on(APPLY));
}

/// What the row shows is what writes, whatever another window did just
/// before the click.
#[test]
fn a_new_handwriting_is_written_by_the_hand_it_shows() {
    let mut d = desk();
    d.hands(&["Marta", "Jon"]);
    (d.s.lock().unwrap())
        .update_prefs(|p| p.handwriting.last = Some(id("Marta")))
        .unwrap();
    d.new_card();
    d.type_in(WORDS, "ab");
    let blind = |d: &Desk| {
        // The window looks at the file only when something is written.
        let mut s = d.s.lock().unwrap();
        s.watch_prefs_file();
        let later = std::time::Duration::from_secs(3600);
        s.refresh_prefs(std::time::Instant::now() + later);
    };
    blind(&d);
    d.elsewhere(|p| p.handwriting.remove(&id("Marta")));
    assert_eq!(d.hand(), "Marta");
    d.click(APPLY);
    d.done();
    assert_eq!(d.count(), 0);
    assert_eq!(d.hand(), "Marta (not on this computer)");
    assert!(d.has(NO_HAND));
    assert_eq!(d.text(WORDS), "ab");

    // The other one wrote with another hand.
    d.hands(&["Marta"]);
    blind(&d);
    d.elsewhere(|p| p.handwriting.last = Some(id("Jon")));
    d.click(APPLY);
    d.done();
    let new = d.s.lock().unwrap().doc().document.objects[0].id.0;
    assert_eq!(d.models(new), [id("Marta").as_str()]);
    assert_eq!(d.last(), Some(id("Marta")));
}

/// Only the pick goes, the words stay: the old hand is in no list.
#[test]
fn a_pick_can_be_taken_back_alone() {
    let mut d = desk();
    d.hands(&["Marta", "Jon"]);
    d.card_by("Marta", &["ab"]);
    d.remove("Marta");
    d.type_in(WORDS, "xy");
    assert!(!d.has(TAKE_BACK));
    d.pick("Jon");
    assert!(d.card_says(TAKE_BACK, TAKE_BACK_CARD));
    d.remove("Jon");
    assert_eq!(d.hand(), "Jon (not on this computer)");
    assert!(d.has(PICK_GONE) && !d.card_says(HAND, NOT_HERE_HOW));
    d.click(TAKE_BACK);
    d.h.step();
    assert_eq!(d.hand(), "Marta (not on this computer)");
    assert!(d.has(NOT_HERE) && !d.has(TAKE_BACK));
    assert_eq!(d.text(WORDS), "xy");
}

/// Nobody picked it: it was the last one, and the writing was stopped.
#[test]
fn a_gone_hand_that_nobody_picked_is_not_called_a_pick() {
    let mut d = desk();
    d.hands(&["Marta"]);
    (d.s.lock().unwrap())
        .update_prefs(|p| p.handwriting.last = Some(id("Marta")))
        .unwrap();
    d.new_card();
    d.type_in(WORDS, "ab");
    d.pen.hold();
    d.click(APPLY);
    d.pen.begins("ab");
    d.stop();
    d.pen.finish();
    d.done();
    d.remove("Marta");
    assert_eq!(d.hand(), "Marta (not on this computer)");
    assert!(d.has("This hand is not on this computer any more."));
    assert!(!d.card_says(HAND, "picked it"));
    let way = "\"Take back the hand\" forgets it, your words stay.";
    assert!(d.card_says(HAND, way));
}

/// With several the link has another name, and one of them may have been
/// written by the hand that is gone.
#[test]
fn several_say_what_is_true_of_a_gone_hand() {
    let mut d = desk();
    d.hands(&["Marta", "Jon"]);
    let a = d.card_by("Marta", &["ab"]);
    let b = d.card_by(BUILT_IN, &["cd"]);
    let c = d.card_by(BUILT_IN, &["ef"]);
    d.select(&[b, c]);
    d.pick("Jon");
    d.remove("Jon");
    let way = "\"Discard changes\" forgets it, your words stay.";
    assert!(d.has(DISCARD) && d.card_says(HAND, way));
    assert!(!d.card_says(HAND, TAKE_BACK));
    d.click(DISCARD);
    d.select(&[a, b]);
    d.pick("Marta");
    d.remove("Marta");
    assert_eq!(d.hand(), "Marta (not on this computer)");
    assert!(d.has(NOT_HERE) && d.card_says(HAND, NOT_HERE_HOW));
}

/// The cards say what happens in each case.
#[test]
fn the_cards_are_true_for_every_case() {
    let mut d = desk();
    d.hands(&["Marta"]);
    let card = d.card_by(BUILT_IN, &["ab"]);
    d.type_in(WORDS, "xy");
    assert!(d.card_says(APPLY, APPLY_CARD));
    d.pick("Marta");
    assert!(d.card_says(APPLY, APPLY_ALL_CARD) && !d.card_says(APPLY, APPLY_CARD));
    d.pick(BUILT_IN);
    d.set(NEATNESS_VALUE, "80");
    assert!(d.card_says(APPLY, APPLY_ALL_CARD));
    d.click(DISCARD);
    d.new_card();
    d.type_in(WORDS, "ab");
    assert!(d.card_says(APPLY, APPLY_NEW_CARD));
    assert!(d.card_says(HAND, HAND_NEW_CARD) && !d.card_says(HAND, "Undo brings"));
    assert!(d.card_says(HAND, "a small network learned from one person"));
    d.select(&[card]);
    assert!(d.card_says(HAND, HAND_CARD));
    assert!(d.card_says(HAND, "a small network learned from one person"));
}

// ------------------------------------------------- several

#[test]
fn several_selected_show_mixed() {
    let mut d = desk();
    d.hands(&["Marta", "Jon"]);
    let a = d.card_by("Marta", &["ab", "cd"]);
    let b = d.card_by(BUILT_IN, &["ef"]);
    // Words that wait stay with their handwriting.
    d.type_in(WORDS, "xy");
    d.select(&[a, b]);
    assert_eq!(d.hand(), "Mixed");
    assert!(!d.has(WORDS) && !d.has("Size") && !d.has(AGAIN));
    d.dimmed(APPLY, NOTHING_PICKED);
    d.pick("Jon");
    assert_eq!(d.hand(), "Jon");
    let (old, undo) = ((d.strokes(a), d.strokes(b)), undo_len(&d.s));
    d.pen.hold();
    d.click(APPLY);
    d.pen.begins("ab");
    d.frames(|d| d.has("Writing line 1 of 3"));
    d.pen.finish();
    d.pen.begins("cd");
    d.pen.finish();
    d.pen.begins("ef");
    // Nothing is stored before all is written.
    d.frames(|d| d.has("Writing line 3 of 3"));
    assert_eq!((d.strokes(a), d.strokes(b)), old);
    d.pen.finish();
    d.done();
    assert_eq!(d.models(a), [id("Jon").as_str(); 2]);
    assert_eq!(d.models(b), [id("Jon").as_str()]);
    assert_eq!((d.hand(), d.last()), ("Jon".into(), Some(id("Jon"))));
    assert_eq!(undo_len(&d.s), undo + 1);
    d.run("edit.undo", json!({}));
    d.show();
    assert_eq!((d.strokes(a), d.strokes(b)), old);
    assert_eq!(d.hand(), "Mixed");
    d.select(&[b]);
    assert_eq!(d.text(WORDS), "xy");
}

#[test]
fn several_only_write_what_has_another_hand() {
    let mut d = desk();
    d.hands(&["Marta"]);
    let a = d.card_by("Marta", &["ab"]);
    let b = d.card_by(BUILT_IN, &["cd"]);
    let linked = json!({ "id": b, "count": 1, "linked": true });
    d.run("object.copies", linked);
    let copy = d.s.lock().unwrap().doc().document.objects[2].id.0;
    let c = d.card_by("Marta", &["ef"]);
    d.select(&[b]);
    d.type_in(WORDS, "xy");
    d.select(&[a, b, copy, c]);
    let old = d.strokes(a);
    d.pick("Marta");
    d.click(DISCARD);
    assert_eq!(d.hand(), "Mixed");
    d.pick("Marta");
    d.pen.hold();
    d.click(APPLY);
    // Linked copies are written once.
    d.pen.begins("cd");
    d.frames(|d| d.has("Writing one line"));
    d.h.step();
    assert!(!d.has(STOP_OWN), "the section has it");
    d.pen.finish();
    d.done();
    assert_eq!(d.strokes(a), old);
    assert_eq!(d.models(copy), [id("Marta").as_str()]);
    assert!(!d.on(APPLY));
    // Words typed for it still wait.
    d.select(&[b]);
    assert_eq!((d.text(WORDS), d.words(b)), ("xy".into(), "cd".into()));
    assert!(d.has(NOT_WRITTEN));
}

#[test]
fn several_that_stop_change_nothing() {
    let mut d = desk();
    d.hands(&["Marta"]);
    let a = d.card_by(BUILT_IN, &["ab"]);
    let b = d.card_by(BUILT_IN, &["cd"]);
    let old = (d.strokes(a), d.strokes(b));
    d.select(&[a, b]);
    d.pick("Marta");
    d.pen.hold();
    // Stopped by the person, and because one of them goes.
    for gone in [false, true] {
        d.click(APPLY);
        d.pen.begins("ab");
        d.pen.finish();
        d.pen.begins("cd");
        match gone {
            false => d.stop(),
            true => {
                d.run("object.delete", json!({ "ids": [a] }));
                d.h.step();
            }
        }
        d.pen.finish();
        d.done();
        if gone {
            d.run("edit.undo", json!({}));
            d.show();
        }
        assert_eq!((d.strokes(a), d.strokes(b)), old, "{gone}");
        d.select(&[a, b]);
        assert_eq!(d.hand(), "Marta", "{gone}");
    }
}

/// One of them keeps the others waiting: it is named.
#[test]
fn several_name_the_one_that_cannot_be_written() {
    let mut d = desk();
    d.hands(&["Marta"]);
    let a = d.card_by(BUILT_IN, &["ab"]);
    let b = d.card_by(BUILT_IN, &["cd"]);
    {
        // As a project of somebody else may have it.
        let mut s = d.s.lock().unwrap();
        let o = s.doc_mut().document.get_mut(ObjectId(b)).unwrap();
        o.handwriting.as_mut().unwrap().lines[0].words =
            "Happy birthday to you, dear \u{42f}".into();
    }
    d.run("object.rename", json!({ "id": b, "name": "card" }));
    d.select(&[a, b]);
    d.pick("Marta");
    let named = "\"Happy birthday to you...\": ";
    assert!(d.h.query_all_by_label_contains(named).count() > 0);
    d.dimmed(APPLY, named);
    assert_eq!(
        d.h.query_all_by_label_contains("\"ab\": ").count(),
        0,
        "the other one is fine"
    );
}

// ------------------------------------------------- a hand that is not here

#[test]
fn a_missing_hand_says_so_and_dims_apply() {
    let mut d = desk();
    d.hands(&["Marta", "Jon"]);
    let card = d.card_by("Marta", &["ab", "cd"]);
    d.remove("Marta");
    let missing = "Marta (not on this computer)";
    assert_eq!(d.hand(), missing);
    assert!(d.has(NOT_HERE));
    d.dimmed(AGAIN, NO_HAND);
    d.type_in(WORDS, "ab\nxy");
    d.dimmed(APPLY, NO_HAND);
    d.type_in(WORDS, "ab\ncd");
    // Without new lines no hand is needed.
    d.set("Size", "20");
    d.set("Line spacing", "1.5");
    d.click(APPLY);
    d.done();
    assert_eq!(d.models(card), [id("Marta").as_str(); 2]);
    assert_eq!(d.object(card).handwriting.unwrap().line_spacing, 1.5);
    assert_eq!(d.hand(), missing);
    // It is not in the list, and another one can take over.
    d.open();
    assert_eq!(d.listed(), [BUILT_IN, "Jon"]);
    d.keys(&[Key::Escape]);
    d.pick("Jon");
    assert!(!d.has(NOT_HERE));
    d.click(APPLY);
    d.done();
    assert_eq!(d.models(card), [id("Jon").as_str(); 2]);
}

#[test]
fn not_known_can_be_picked_anew() {
    let mut d = desk();
    d.hands(&["Marta"]);
    let card = d.card_by(BUILT_IN, &["ab"]);
    d.forget_hand(card, "nobody");
    assert_eq!(d.hand(), "Not known");
    assert!(d.has(NOT_KNOWN));
    d.dimmed(AGAIN, NO_HAND);
    d.pick(BUILT_IN);
    d.click(APPLY);
    d.done();
    assert_eq!(d.models(card), ["pen"]);
    assert_eq!(d.hand(), BUILT_IN);
    // One whose lines say who wrote them has its hand.
    d.forget_hand(card, "Marta-model");
    assert_eq!(d.hand(), "Marta");
}

/// A line from before says the name of the model, a new one the hand.
#[test]
fn an_old_line_and_a_new_one_are_of_one_hand() {
    let mut d = desk();
    d.hands(&["Marta"]);
    let card = d.card_by("Marta", &["ab"]);
    d.forget_hand(card, "Marta-model");
    let was = d.strokes(card);
    d.type_in(WORDS, "ab\ncd");
    d.click(APPLY);
    d.done();
    let now = d.object(card).handwriting.unwrap();
    assert_ne!(now.lines[0].model, now.lines[1].model);
    let new = d.strokes(card);
    assert!(
        new[0]
            .iter()
            .zip(&was[0])
            .all(|(a, b)| a.distance(*b) < 1e-4)
    );
    assert!(!d.has(TWO_HANDS));
}

#[test]
fn a_hand_removed_meanwhile_keeps_the_words() {
    let mut d = desk();
    d.hands(&["Marta"]);
    let card = d.card_by(BUILT_IN, &["ab"]);
    d.type_in(WORDS, "xy");
    d.pick("Marta");
    d.remove("Marta");
    assert_eq!(d.hand(), "Marta (not on this computer)");
    assert_eq!(d.text(WORDS), "xy");
    d.dimmed(APPLY, NO_HAND);
    // The same while it writes.
    d.hands(&["Marta"]);
    assert_eq!(d.hand(), "Marta");
    d.pen.hold();
    d.click(APPLY);
    d.pen.begins("xy");
    d.remove("Marta");
    d.pen.finish();
    d.done();
    assert!(d.has(HAND_GONE));
    assert_eq!((d.text(WORDS), d.words(card)), ("xy".into(), "ab".into()));
    assert_eq!(d.last(), None);
}

// ------------------------------------------------- the list

#[test]
fn the_list_shows_names_and_samples() {
    let mut d = desk();
    d.hands(&["Marta", "Jon"]);
    d.card_by("Jon", &["ab"]);
    d.open();
    assert_eq!(d.listed(), [BUILT_IN, "Marta", "Jon"]);
    let samples = |d: &Desk| {
        let kept = &app(&d.h).ui.hand_samples;
        let own = ["Marta", "Jon"].map(|n| kept.strokes(Some(&id(n))).cloned());
        (own, kept.strokes(None).is_some())
    };
    d.frames(|d| samples(d) == (["Marta", "Jon"].map(|n| Some(sample(n))), true));
    d.h.step();
    d.h.step();
    // Each one is in its row, right of the name.
    for name in [BUILT_IN, "Marta", "Jon"] {
        let row = d.row(name).rect();
        let lines = painted(&d.h).into_iter().filter(|s| {
            let at = s.visual_bounding_rect();
            matches!(s, egui::Shape::Path(_)) && row.contains_rect(at) && at.left() > row.left()
        });
        assert!(lines.count() > 0, "{name}");
    }
    let on = Some(egui::accesskit::Toggled::True);
    let picked = |name| d.row(name).accesskit_node().toggled() == on;
    assert!(picked("Jon") && !picked("Marta"));
}

/// A sample that comes late, maybe in the middle of a click, changes
/// nothing under the pointer or the keys.
#[test]
fn a_late_sample_takes_no_click_and_no_focus() {
    let mut d = desk();
    d.hands(&["Marta"]);
    let file = own::path(d.dir.path(), &id("Marta")).with_extension("sample");
    std::fs::remove_file(file).unwrap();
    d.card_by(BUILT_IN, &["ab"]);
    let turn = d.s.lock().unwrap().handwriter.take(Origin::Agent).unwrap();
    // The frames of a test may take longer than a click does.
    (d.h.ctx).options_mut(|o| o.input_options.max_click_duration = f64::INFINITY);
    d.open();
    d.keys(&[Key::ArrowDown]);
    assert!(d.row("Marta").is_focused());
    let (row, at) = (d.row("Marta").rect(), d.row("Marta").rect().center());
    d.h.drag_at(at);
    d.h.step();
    drop(turn);
    d.frames(|d| {
        let kept = &app(&d.h).ui.hand_samples;
        kept.strokes(Some(&id("Marta"))).is_some()
    });
    d.h.step();
    assert!(d.row("Marta").is_focused());
    assert_eq!(d.row("Marta").rect(), row);
    d.h.drop_at(at);
    d.h.step();
    d.h.step();
    assert_eq!(d.hand(), "Marta");
}

/// A sample gives way to the writing, and a closed list writes none.
#[test]
fn samples_hold_nobody_up() {
    let mut d = desk();
    d.card(&["ab"]);
    d.pen.hold();
    d.open();
    d.frames(|d| app(&d.h).ui.hand_samples.busy());
    d.keys(&[Key::Escape]);
    d.h.step();
    assert!(!app(&d.h).ui.hand_samples.busy());
    d.pen.finish();
    d.frames(|d| d.turn().is_none());
    assert!(!d.toasts().iter().any(|t| t == BUSY_WINDOW));
}

#[test]
fn add_from_the_picker_opens_settings() {
    let mut d = desk();
    d.hands(&["Marta"]);
    d.card(&["ab"]);
    app_mut(&mut d.h).ui.settings.search = "mat".into();
    d.type_in(WORDS, "xy");
    d.pick("Marta");
    d.open();
    d.click(ADD);
    d.show();
    let ui = &app(&d.h).ui;
    assert!(ui.show_settings && ui.settings.search.is_empty());
    assert_eq!(ui.settings.page, Page::Handwriting);
    d.click("Cancel");
    d.show();
    assert!(!app(&d.h).ui.show_settings && !d.is_open());
    assert_eq!((d.text(WORDS), d.hand()), ("xy".into(), "Marta".into()));
    // So does a new one with its first words.
    d.new_card();
    d.type_in(WORDS, "vw");
    d.open();
    d.click(ADD);
    d.click("Cancel");
    d.show();
    assert_eq!(d.text(WORDS), "vw");
}

#[test]
fn keys_work_in_the_list() {
    let mut d = desk();
    d.hands(&["Marta", "Jon"]);
    d.card_by("Marta", &["ab"]);
    d.h.get_by_label(HAND).focus();
    d.h.step();
    d.keys(&[Key::Enter]);
    assert!(d.is_open());
    // It begins at the hand it has.
    assert!(d.row("Marta").is_focused());
    for side in [Key::ArrowLeft, Key::ArrowRight] {
        d.keys(&[side, side]);
        assert!(d.is_open() && d.row("Marta").is_focused(), "{side:?}");
    }
    d.keys(&[Key::ArrowDown]);
    assert!(d.row("Jon").is_focused());
    d.keys(&[Key::ArrowDown]);
    assert!(d.h.get_by_label(ADD).is_focused());
    d.keys(&[Key::ArrowDown]);
    assert!(d.h.get_by_label(ADD).is_focused(), "it ends there");
    d.keys(&[Key::Home]);
    assert!(d.row(BUILT_IN).is_focused());
    d.keys(&[Key::ArrowUp]);
    assert!(d.row(BUILT_IN).is_focused());
    // Escape changes nothing and goes back to the row.
    d.keys(&[Key::Escape]);
    assert!(!d.is_open() && d.h.get_by_label(HAND).is_focused());
    assert!(d.hand() == "Marta" && d.has(WORDS));
    d.keys(&[Key::Space, Key::End, Key::ArrowUp, Key::Enter]);
    assert!(!d.is_open());
    assert_eq!(d.hand(), "Jon");
    assert!(d.h.get_by_label(HAND).is_focused());
}

#[test]
fn the_row_fits_the_narrowest_panel() {
    let long = "W".repeat(60);
    let mut names: Vec<String> = (1..=MAX_HANDS).map(|n| format!("Hand {n}")).collect();
    names[0].clone_from(&long);
    let mut d = desk_in(tempfile::tempdir().unwrap(), 4, MIN_WINDOW);
    {
        let mut s = d.s.lock().unwrap();
        s.update_prefs(|p| {
            p.panel_objects = PanelUser::Open;
            p.panel_settings = PanelUser::Open;
        })
        .unwrap();
        let fresh = s.prefs.clone();
        drop(s);
        app_mut(&mut d.h).ui.prepare.panels.adopt(&fresh);
    }
    d.hands(&names.iter().map(String::as_str).collect::<Vec<_>>());
    d.card_by(&long, &["ab"]);
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, MIN_WINDOW.into());
    let panel = d.h.get_by_label(WORDS).rect();
    let row = d.h.get_by_label(HAND).rect();
    assert!(row.right() <= panel.right() + 0.5, "{row:?} {panel:?}");
    assert!(row.left() > panel.left() && row.width() > 100.0, "{row:?}");
    d.open();
    let add = d.h.get_by_label(ADD).rect();
    assert!(screen.contains_rect(add), "{add:?}");
    let shown = |d: &Desk, name: &str| {
        let r = d.row(name).rect();
        screen.contains_rect(r) && r.bottom() <= d.h.get_by_label(ADD).rect().top() + 0.5
    };
    assert!(shown(&d, &long) && !shown(&d, "Hand 20"));
    // The keys get to the last one, and the list follows.
    d.keys(&[Key::End, Key::ArrowUp]);
    for _ in 0..30 {
        d.h.step();
    }
    assert!(d.row("Hand 20").is_focused() && shown(&d, "Hand 20"));
    assert_eq!(d.h.get_by_label(ADD).rect(), add);
    d.keys(&[Key::Enter]);
    assert_eq!(d.hand(), "Hand 20");
    // It opens where the hand is that it has.
    d.open();
    for _ in 0..30 {
        d.h.step();
    }
    assert!(shown(&d, "Hand 20") && !shown(&d, &long));
}

/// A hand whose model is damaged can be seen and says why.
#[test]
fn a_lost_model_says_so() {
    let mut d = desk();
    d.hands(&["Marta"]);
    d.card_by(BUILT_IN, &["ab"]);
    std::fs::remove_file(own::path(d.dir.path(), &id("Marta"))).unwrap();
    d.pick("Marta");
    d.click(APPLY);
    d.done();
    let broken = flatcraft_engine::handwriting::OWN_BROKEN;
    d.dimmed(APPLY, broken);
    d.open();
    assert!(
        painted_texts(&d.h)
            .iter()
            .any(|t| t == "Its model cannot be read")
    );
}

/// What a beginner reads.
#[test]
fn the_card_explains_a_hand() {
    let mut d = desk();
    d.hands(&["Marta"]);
    d.card_by("Marta", &["ab"]);
    assert!(d.card_says(HAND, HAND_CARD));
    d.remove("Marta");
    assert!(d.card_says(HAND, NOT_HERE_HOW));
    // A long name fits only there.
    let long = "Grandma from the house at the end of the long road up north";
    common::cards::long_name(&d.h.ctx, long);
    d.hands(&[long]);
    d.card_by(long, &["ab"]);
    d.remove(long);
    assert!(d.card_says(HAND, &NOT_HERE_CARD.replace("{name}", long)));
}
