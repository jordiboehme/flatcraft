//! The Handwriting section of the object inspector: typing changes nothing
//! before Apply, untouched fields follow the object, and the words are
//! never lost while they are not written.

use crate::common;
use crate::handwriting_worker::{Desk, desk};

use std::sync::{Arc, mpsc};

use common::*;
use egui::{Key, Modifiers};
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use flatcraft::ui::handwriting::draft::MAX_SHOWN;
use flatcraft::ui::handwriting::{Draft, Of};
use flatcraft::ui::inspector::handwriting::{self as section, *};
use flatcraft::ui::inspector::{InspectorView, blocks, object};
use flatcraft::ui::{Action, Workspace, prepare};
use flatcraft_core::document::ObjectId;
use flatcraft_core::text::Align;
use flatcraft_engine::handwriting::{
    CHANGED, CUT_FIXED, EMPTY, FOR_A_PEN, Handwriter, MISSING, STOPPED, TOO_LONG, TOO_MANY_LINES,
    Turn, UNSUPPORTED, VINYL_NEEDS_OFFSET,
};
use flatcraft_engine::session::Origin;
use serde_json::json;

// ---------------------------------------------------------------- helpers

/// What a person does and sees in the section.
impl Desk {
    pub(crate) fn has(&self, name: &str) -> bool {
        self.h.query_by_label(name).is_some()
    }

    pub(crate) fn on(&self, name: &str) -> bool {
        !self.h.get_by_label(name).accesskit_node().is_disabled()
    }

    pub(crate) fn text(&self, name: &str) -> String {
        field_text(&self.h, name)
    }

    /// Clicks into the field `name` and types `text` in place of what it has.
    pub(crate) fn type_in(&mut self, name: &str, text: &str) {
        self.h.get_by_label(name).focus();
        self.h.step();
        self.h.key_press_modifiers(Modifiers::COMMAND, Key::A);
        self.h.step();
        if text.is_empty() {
            self.h.key_press(Key::Backspace);
        } else {
            self.h.get_by_label(name).type_text(text);
        }
        self.h.step();
    }

    /// Types a number and leaves the field.
    pub(crate) fn set(&mut self, name: &str, text: &str) {
        self.type_in(name, text);
        self.h.key_press(Key::Tab);
        self.h.step();
        self.h.step();
    }

    pub(crate) fn click(&mut self, name: &str) {
        let at = self.h.get_by_label(name).rect().center();
        self.h.drag_at(at);
        self.h.step();
        self.h.drop_at(at);
        self.h.step();
    }

    /// The hover card of `name` says `text`.
    pub(crate) fn card_says(&mut self, name: &str, text: &str) -> bool {
        self.h.hover_at(egui::pos2(1.0, 1.0));
        self.h.step();
        self.h.step();
        let shown = |d: &Desk| d.h.query_all_by_label_contains(text).count();
        let before = shown(self);
        self.h.get_by_label(name).hover();
        for _ in 0..6 {
            self.h.step();
        }
        let found = shown(self) > before;
        self.h.hover_at(egui::pos2(1.0, 1.0));
        self.h.step();
        self.h.step();
        found
    }

    /// `name` is dimmed and its card says why.
    pub(crate) fn dimmed(&mut self, name: &str, why: &str) {
        assert!(!self.on(name), "{name} is not dimmed");
        assert!(self.card_says(name, why), "{name} does not say: {why}");
    }

    /// Presses and releases within one frame.
    fn quick_click(&mut self, at: egui::Pos2) {
        let button = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        let events = [egui::Event::PointerMoved(at), button(true), button(false)];
        self.h.input_mut().events.extend(events);
        self.h.step();
    }

    pub(crate) fn select(&mut self, ids: &[u64]) {
        self.run("object.select", json!({ "ids": ids }));
        self.show();
    }

    /// Runs frames until the note shows.
    fn note(&mut self, text: &str) {
        self.frames(|d| d.has(text));
    }

    /// Runs frames until the worker is done and the window shows it.
    pub(crate) fn done(&mut self) {
        self.frames(|d| !d.busy());
        self.show();
    }

    fn as_agent(&mut self, id: &str, params: serde_json::Value) {
        let mut s = self.s.lock().unwrap();
        s.execute(id, params, Origin::Agent).unwrap();
        drop(s);
        self.show();
    }

    fn pen_step(&mut self) {
        self.run("steps.set", json!({ "id": 1, "tool": "pen" }));
        self.show();
    }

    fn draft(&self) -> Option<&Draft> {
        let state = &app(&self.h).ui.prepare.handwriting;
        state.drafts.iter().next()
    }

    /// An agent begins to write and holds the pen.
    fn agent_writes(&mut self) -> Turn {
        let turn = {
            let s = self.s.lock().unwrap();
            s.handwriter.take(Origin::Agent).unwrap()
        };
        self.h.step();
        self.h.step();
        turn
    }
}

fn pen_note() -> String {
    format!("{FOR_A_PEN} {PEN_HOW} {VINYL_NEEDS_OFFSET}")
}

// ---------------------------------------------------------------- the draft

#[test]
fn typing_changes_nothing() {
    let mut d = desk();
    let id = d.card(&["ab", "cd"]);
    assert_eq!(d.text(WORDS), "ab\ncd");
    assert!(!d.has(NOT_WRITTEN));
    let rev = d.rev();
    d.type_in(WORDS, "ab\nxy");
    d.set("Size", "12");
    assert_eq!(d.text(WORDS), "ab\nxy");
    assert_eq!((d.rev(), d.words(id)), (rev, "ab\ncd".into()));
    assert!(d.has(NOT_WRITTEN));
    assert!(d.on(APPLY));
    assert!(!d.busy());
}

#[test]
fn apply_waits_for_a_change() {
    let mut d = desk();
    d.card(&["ab"]);
    d.dimmed(APPLY, NOTHING_CHANGED);
    assert!(d.on(AGAIN));
    d.type_in(WORDS, "xy");
    assert!(d.on(APPLY));
    d.dimmed(AGAIN, APPLY_FIRST);
    d.type_in(WORDS, "ab");
    d.dimmed(APPLY, NOTHING_CHANGED);
    assert!(!d.has(NOT_WRITTEN));
    // What cannot be written says why.
    d.type_in(WORDS, "");
    d.dimmed(APPLY, EMPTY);
    d.type_in(WORDS, "\u{42f}");
    d.dimmed(
        APPLY,
        "These characters cannot be written by hand yet: \u{42f}",
    );
    // Every setting counts as a change, and back is none.
    d.type_in(WORDS, "ab");
    d.set(NEATNESS_VALUE, "80");
    assert!(d.on(APPLY));
    d.set(NEATNESS_VALUE, "50");
    assert!(!d.on(APPLY));
    // A number that is still typed counts too.
    d.type_in("Line spacing", "1.5");
    assert!(d.on(APPLY));
}

#[test]
fn apply_writes_and_clears_the_draft() {
    let mut d = desk();
    let id = d.card(&["ab"]);
    let undo = undo_len(&d.s);
    d.type_in(WORDS, "xy");
    d.set("Line spacing", "1.5");
    d.click(APPLY);
    d.done();
    assert_eq!(d.words(id), "xy");
    assert_eq!(d.object(id).handwriting.unwrap().line_spacing, 1.5);
    assert_eq!(undo_len(&d.s), undo + 1);
    assert!(!d.has(NOT_WRITTEN));
    assert_eq!(d.draft(), None);
    d.dimmed(APPLY, NOTHING_CHANGED);
    // Undo shows the old words in the field.
    d.run("edit.undo", json!({}));
    d.show();
    assert_eq!(d.text(WORDS), "ab");
}

#[test]
fn a_typed_number_counts_when_apply_is_clicked() {
    let mut d = desk();
    let id = d.card(&["ab"]);
    d.type_in("Size", "20");
    d.click(APPLY);
    d.h.step();
    d.done();
    let size = flatcraft_engine::handwriting::size_now(&d.object(id));
    assert_eq!(size, 20.0);
}

#[test]
fn write_it_again_keeps_the_words() {
    let mut d = desk();
    let id = d.card(&["ab"]);
    let (old, undo) = (d.strokes(id), undo_len(&d.s));
    d.click(AGAIN);
    d.done();
    assert_eq!(d.words(id), "ab");
    assert_ne!(d.strokes(id), old);
    assert_eq!(undo_len(&d.s), undo + 1);
}

#[test]
fn unsent_words_wait_for_their_object() {
    let mut d = desk();
    let a = d.card(&["ab"]);
    let b = d.card(&["cd"]);
    d.select(&[a]);
    d.type_in(WORDS, "xy");
    let waits = |d: &mut Desk, how: &str| {
        d.select(&[a]);
        assert_eq!(d.text(WORDS), "xy", "{how}");
        assert!(d.has(NOT_WRITTEN), "{how}");
    };
    // Each object has its own.
    d.select(&[b]);
    assert_eq!(d.text(WORDS), "cd");
    d.type_in(WORDS, "vw");
    waits(&mut d, "another object");
    d.select(&[b]);
    assert_eq!(d.text(WORDS), "vw");
    // Several at once have no section.
    d.select(&[a, b]);
    assert!(!d.has(WORDS));
    d.select(&[]);
    waits(&mut d, "nothing selected");
    d.as_agent("object.select", json!({ "ids": [b] }));
    waits(&mut d, "an agent selected something else");
    d.run("object.duplicate", json!({ "ids": [a] }));
    d.show();
    assert_eq!(d.text(WORDS), "ab", "the copy has none");
    waits(&mut d, "a duplicate");
    d.run("object.delete", json!({ "ids": [a] }));
    d.show();
    d.run("edit.undo", json!({}));
    d.show();
    waits(&mut d, "deleted and undone");
    let first = d.doc_id();
    d.run("document.new", json!({}));
    d.show();
    let ctx = d.h.ctx.clone();
    app_mut(&mut d.h).apply(&ctx, vec![Action::Switch(first)]);
    d.show();
    waits(&mut d, "another tab");
    // Applying one leaves the other.
    d.click(APPLY);
    d.done();
    assert_eq!(d.words(a), "xy");
    assert!(!d.has(NOT_WRITTEN));
    d.select(&[b]);
    assert_eq!(d.text(WORDS), "vw");
}

#[test]
fn unsent_words_never_show_on_another_object() {
    let mut d = desk();
    let a = d.card(&["ab"]);
    d.type_in(WORDS, "xy");
    d.h.step();
    // Undo takes the object away, and the next one gets its id.
    d.run("edit.undo", json!({}));
    d.show();
    let b = d.card(&["cd"]);
    assert_eq!(a, b, "ids come back after an undo");
    assert_eq!(d.text(WORDS), "cd");
    assert!(!d.has(NOT_WRITTEN));
}

#[test]
fn an_undone_object_comes_back_with_its_words() {
    let mut d = desk();
    let a = d.card(&["ab"]);
    d.type_in(WORDS, "xy");
    d.h.step();
    d.run("edit.undo", json!({}));
    d.show();
    d.run("edit.redo", json!({}));
    d.select(&[a]);
    assert_eq!(d.text(WORDS), "xy");
}

#[test]
fn an_undone_copy_leaves_its_words_to_the_others() {
    let mut d = desk();
    let a = d.card(&["ab"]);
    d.run(
        "object.copies",
        json!({ "id": a, "count": 1, "linked": true }),
    );
    let copy = {
        let s = d.s.lock().unwrap();
        let ids = s.doc().document.objects.iter().map(|o| o.id.0);
        ids.max().unwrap()
    };
    d.select(&[copy]);
    d.type_in(WORDS, "xy");
    d.h.step();
    d.run("edit.undo", json!({}));
    d.select(&[a]);
    assert_eq!(d.text(WORDS), "xy", "they share the words");
}

#[test]
fn a_draft_knows_its_object_at_once() {
    let mut d = desk();
    let id = d.card(&["ab"]);
    d.h.get_by_label(WORDS).focus();
    d.h.step();
    // The frame of the first letter, and an agent right after it.
    d.h.get_by_label(WORDS).type_text("!");
    d.h.step();
    d.run("object.delete", json!({ "ids": [id] }));
    d.show();
    d.run("edit.undo", json!({}));
    d.select(&[id]);
    assert_eq!(d.text(WORDS), "ab!");
}

#[test]
fn a_closed_project_takes_its_drafts_along() {
    let mut d = desk();
    let first = d.doc_id();
    d.run("document.new", json!({}));
    let doc = d.doc_id();
    d.card(&["ab"]);
    d.type_in(WORDS, "xy");
    assert!(d.draft().is_some());
    d.run(
        "project.save",
        json!({ "path": d.dir.path().join("a.flatcraft") }),
    );
    let ctx = d.h.ctx.clone();
    app_mut(&mut d.h).apply(&ctx, vec![Action::Close(doc)]);
    d.show();
    // It asks first: no save keeps the words.
    d.h.get_by_role_and_label(egui::accesskit::Role::Button, flatcraft::ui::CLOSE_ANYWAY)
        .click();
    d.show();
    assert_eq!(d.doc_id(), first);
    assert!(d.draft().is_none());
}

#[test]
fn discard_changes_shows_the_writing_as_it_is() {
    let mut d = desk();
    let id = d.card(&["ab"]);
    assert!(!d.has(DISCARD));
    d.type_in(WORDS, "xy");
    d.set("Neatness value", "80");
    assert!(d.card_says(DISCARD, DISCARD_CARD));
    let rev = d.rev();
    // One click, also with a number that is still typed.
    d.type_in("Size", "20");
    d.click(DISCARD);
    d.h.step();
    d.h.step();
    assert_eq!((d.text(WORDS), d.text("Size")), ("ab".into(), "10".into()));
    assert_eq!(d.text(NEATNESS_VALUE), "50");
    assert!(!d.has(DISCARD) && !d.has(NOT_WRITTEN));
    assert_eq!((d.rev(), d.words(id)), (rev, "ab".into()));
}

#[test]
fn convert_waits_for_apply() {
    let mut d = desk();
    d.card(&["ab"]);
    assert!(d.on(CONVERT));
    d.type_in(WORDS, "xy");
    d.dimmed(CONVERT, APPLY_FIRST);
}

#[test]
fn a_size_has_one_decimal() {
    let mut d = desk();
    let id = d.card(&["ab"]);
    d.set("Size", "12.34");
    assert_eq!(d.text("Size"), "12.3");
    d.click(APPLY);
    d.done();
    let size = flatcraft_engine::handwriting::size_now(&d.object(id));
    assert_eq!(size, 12.3);
    assert!(!d.has(NOT_WRITTEN));
    d.dimmed(APPLY, NOTHING_CHANGED);
    // Rounded to what it has already, it is no change.
    d.set("Size", "12.31");
    assert!(!d.on(APPLY));
}

#[test]
fn a_paste_that_is_cut_says_so() {
    let mut d = desk();
    d.card(&["ab"]);
    let paste = |d: &mut Desk, n: usize| {
        d.h.get_by_label(WORDS).focus();
        d.h.step();
        d.h.key_press_modifiers(Modifiers::COMMAND, Key::A);
        d.h.step();
        d.h.input_mut()
            .events
            .push(egui::Event::Paste("a".repeat(n)));
        d.h.step();
    };
    paste(&mut d, MAX_SHOWN);
    assert!(!d.has(PASTE_CUT), "all of it is there");
    paste(&mut d, MAX_SHOWN + 1);
    assert_eq!(d.text(WORDS).chars().count(), MAX_SHOWN);
    assert!(d.has(PASTE_CUT));
    d.type_in(WORDS, "xy");
    assert!(!d.has(PASTE_CUT));
}

#[test]
fn the_size_shown_follows_a_resize() {
    let mut d = desk();
    let id = d.card(&["ab"]);
    assert_eq!(d.text("Size"), "10");
    d.run(
        "object.scale",
        json!({ "ids": [id], "factor": 1.6, "keep_aspect": true }),
    );
    d.show();
    assert_eq!(d.text("Size"), "16");
    d.dimmed(APPLY, NOTHING_CHANGED);
    d.type_in(WORDS, "xyz");
    let ctx = d.h.ctx.clone();
    let snap = prepare::snapshot(app_mut(&mut d.h), &ctx);
    let ask = d.draft().unwrap().ask(snap.object(id)).unwrap();
    assert_eq!((ask.size_mm, ask.lines), (None, Some(vec!["xyz".into()])));
}

#[test]
fn an_agents_change_shows_in_untouched_fields() {
    let mut d = desk();
    let id = d.card(&["ab"]);
    d.type_in(WORDS, "xy");
    d.as_agent(
        "object.set_handwriting",
        json!({ "id": id, "align": "right", "line_spacing": 2.0 }),
    );
    assert_eq!(d.text("Line spacing"), "2.0");
    assert_eq!(d.text(WORDS), "xy", "the words stay");
    d.click(APPLY);
    d.done();
    let h = d.object(id).handwriting.unwrap();
    assert_eq!(
        (h.words(), h.align, h.line_spacing),
        ("xy".into(), Align::Right, 2.0)
    );
}

// ---------------------------------------------------------------- while it writes

#[test]
fn stop_and_a_failure_keep_the_words() {
    let mut d = desk();
    let id = d.card(&["ab"]);
    d.pen.hold();
    d.type_in(WORDS, "xy");
    d.click(APPLY);
    d.pen.begins("xy");
    d.click(STOP);
    // It gives up its line; the words are there meanwhile.
    d.h.step();
    assert_eq!(d.text(WORDS), "xy");
    assert!(d.has(STOPPING), "the click on Stop is answered at once");
    d.dimmed(APPLY, STOPPING);
    d.pen.finish();
    d.done();
    assert!(d.has(STOPPED) && !d.has(STOPPING));
    assert_eq!((d.text(WORDS), d.words(id)), ("xy".into(), "ab".into()));
    assert!(d.on(APPLY));

    // Somebody changed the words meanwhile.
    d.click(APPLY);
    d.pen.begins("xy");
    assert!(!d.has(STOPPED), "the old reason is gone");
    d.pen_free_agent(id, "abab");
    d.pen.finish();
    d.done();
    assert!(d.has(CHANGED));
    assert!(
        d.toasts().is_empty(),
        "the section says it: {:?}",
        d.toasts()
    );
    assert_eq!(d.text(WORDS), "xy");
    // The reason was that of the last try.
    d.type_in(WORDS, "xyz");
    assert!(!d.has(CHANGED));
}

impl Desk {
    /// An agent changes the words while the pen is taken: an undo step of
    /// the engine's own, which needs no pen.
    fn pen_free_agent(&mut self, id: u64, words: &str) {
        let mut s = self.s.lock().unwrap();
        let i = s.active;
        let doc = &mut s.docs[i].document;
        let o = doc.get_mut(ObjectId(id)).unwrap();
        o.handwriting.as_mut().unwrap().lines[0].words = words.into();
    }
}

#[test]
fn the_words_come_back_with_their_object() {
    let mut d = desk();
    let a = d.card(&["ab"]);
    let b = d.card(&["cd"]);
    d.select(&[a]);
    d.pen.hold();
    d.type_in(WORDS, "xy");
    d.click(APPLY);
    d.pen.begins("xy");
    d.select(&[b]);
    assert_eq!(d.text(WORDS), "cd");
    d.dimmed(AGAIN, &OTHER_WRITES.replace("{button}", AGAIN));
    d.pen_free_agent(a, "abab");
    d.pen.finish();
    d.done();
    assert_eq!(d.toasts(), [CHANGED], "nobody would see it in the section");
    d.select(&[a]);
    assert_eq!(d.text(WORDS), "xy");
    let says = d.h.query_all_by_label(CHANGED).count();
    assert_eq!(says, 2, "the section and the notice");
}

#[test]
fn fields_are_dimmed_while_it_writes() {
    let mut d = desk();
    let a = d.card(&["ab", "cd"]);
    let b = d.card(&["ef"]);
    d.select(&[a]);
    d.pen.hold();
    d.type_in(WORDS, "gh\ncd\nij");
    d.click(APPLY);
    d.pen.begins("gh");
    let writes = |d: &mut Desk, line: usize| {
        d.note(&writing_note(line, 2));
        assert_eq!(d.text(WORDS), "gh\ncd\nij", "what is written");
        for name in [WORDS, "Size", "Line spacing", "Align", NEATNESS] {
            d.dimmed(name, FIELDS_WAIT);
        }
        assert!(d.on(STOP));
        assert!(!d.has(APPLY) && !d.has(AGAIN));
        d.dimmed(CONVERT, CONVERT_WAITS);
    };
    writes(&mut d, 1);
    // Also when it is selected again.
    d.select(&[b]);
    assert!(d.has(APPLY) && !d.has(STOP));
    d.select(&[a]);
    writes(&mut d, 1);
    d.pen.finish();
    d.pen.begins("ij");
    d.note(&writing_note(2, 2));
    d.pen.finish();
    d.done();
    assert_eq!(d.words(a), "gh\ncd\nij");
    assert!(d.on(WORDS) && d.has(APPLY));
}

/// Words that were written before take the room they took, not a guess, so
/// the finished lines hardly move or grow until the last one is there.
#[test]
fn the_same_words_again_do_not_jump() {
    let mut d = desk();
    let id = d.card(&["ab", "abcdefghij", "cd"]);
    d.pen.hold();
    d.click(AGAIN);
    d.pen.begins("ab");
    d.pen.finish();
    d.pen.begins("abcdefghij");
    d.note(&writing_note(2, 3));
    let p = d.preview().unwrap();
    let lines: Vec<usize> = p.placed.lines.iter().map(Vec::len).collect();
    assert_eq!(lines, [2, 0, 0], "the old strokes only keep the room");
    let first = p.placed.size_mm;
    assert!(
        (first - 10.0).abs() < 0.01,
        "{first}: the long line decides"
    );
    d.pen.finish();
    d.pen.begins("cd");
    d.pen.finish();
    d.done();
    let last = d.object(id).handwriting.unwrap().size_mm;
    assert!((last - first).abs() < 0.01, "{first} and {last}");
}

#[test]
fn a_double_click_on_apply_writes() {
    for button in [APPLY, AGAIN] {
        let mut d = desk();
        let id = d.card(&["ab"]);
        d.pen.hold();
        if button == APPLY {
            d.type_in(WORDS, "xy");
        }
        let words = if button == APPLY { "xy" } else { "ab" };
        let at = d.h.get_by_label(button).rect().center();
        // Two frames are a quarter of a second apart.
        d.quick_click(at);
        d.quick_click(at);
        d.pen.begins(words);
        assert!(d.has(STOP), "{button}: it still writes");
        d.h.step();
        d.click(STOP);
        assert!(!d.has(STOP), "{button}");
        d.pen.finish();
        d.done();
        assert_eq!(d.words(id), "ab");
    }
}

#[test]
fn fast_clicks_stop_it_after_half_a_second() {
    let mut d = desk();
    let id = d.card(&["ab"]);
    d.pen.hold();
    d.type_in(WORDS, "xy");
    // Every click belongs to a double or a triple click.
    d.h.ctx
        .options_mut(|o| o.input_options.max_double_click_delay = 1.0);
    let at = d.h.get_by_label(APPLY).rect().center();
    d.quick_click(at);
    d.pen.begins("xy");
    d.quick_click(at);
    assert!(d.has(STOP), "a quarter of a second");
    d.quick_click(at);
    d.h.step();
    assert!(!d.has(STOP), "half a second");
    d.pen.finish();
    d.done();
    assert_eq!(d.words(id), "ab");
}

#[test]
fn a_held_key_does_not_stop_it() {
    for key in [Key::Enter, Key::Space] {
        let mut d = desk();
        d.card(&["ab"]);
        d.pen.hold();
        d.type_in(WORDS, "xy");
        d.h.get_by_label(APPLY).focus();
        d.h.step();
        let press = |d: &mut Desk, pressed: bool| {
            d.h.input_mut().events.push(egui::Event::Key {
                key,
                physical_key: Some(key),
                pressed,
                repeat: false,
                modifiers: Modifiers::NONE,
            });
            d.h.step();
        };
        // The key repeats for two seconds.
        for _ in 0..8 {
            press(&mut d, true);
        }
        d.pen.begins("xy");
        assert!(d.has(STOP), "{key:?}: it still writes");
        press(&mut d, false);
        d.h.get_by_label(STOP).focus();
        d.h.step();
        press(&mut d, true);
        d.h.step();
        assert!(!d.has(STOP), "{key:?}: a press of its own stops it");
        d.pen.finish();
        d.done();
    }
}

#[test]
fn the_bar_shows_your_writing_when_the_section_does_not() {
    let mut d = desk();
    let id = d.card(&["ab"]);
    d.pen.hold();
    d.type_in(WORDS, "xy");
    d.click(APPLY);
    d.pen.begins("xy");
    d.h.step();
    assert!(d.has(STOP) && !d.has(STOP_OWN), "the section has it");
    d.run("object.select", json!({ "ids": [] }));
    d.h.step();
    d.h.step();
    assert!(d.card_says(&writing_note(1, 1), OWN_CARD));
    assert!(!d.card_says(&writing_note(1, 1), "It is in the project"));
    assert!(d.has(STOP_OWN) && d.has(&writing_note(1, 1)) && d.has(PROGRESS));
    let ctx = d.h.ctx.clone();
    app_mut(&mut d.h).apply(&ctx, vec![Action::SetWorkspace(Workspace::Prepare)]);
    d.h.step();
    d.h.step();
    assert!(d.card_says(STOP_OWN, STOP_OWN_CARD));
    d.click(STOP_OWN);
    d.pen.finish();
    d.frames(|d| !d.busy());
    d.h.step();
    assert!(!d.has(STOP_OWN));
    app_mut(&mut d.h).apply(&ctx, vec![Action::SetWorkspace(Workspace::Layout)]);
    d.select(&[id]);
    assert_eq!((d.text(WORDS), d.words(id)), ("xy".into(), "ab".into()));
    assert!(d.has(STOPPED));
    // The next change of the project ends that note, not the words.
    d.run(
        "object.move",
        json!({ "ids": [id], "dx_mm": 5.0, "dy_mm": 0.0 }),
    );
    d.show();
    assert!(!d.has(STOPPED));
    assert_eq!(d.text(WORDS), "xy");
}

#[test]
fn the_bar_names_the_project_of_your_writing() {
    let mut d = desk();
    d.card(&["ab"]);
    let doc = d.doc_id();
    let name = app(&d.h).doc_name(doc);
    d.pen.hold();
    d.type_in(WORDS, "xy");
    d.click(APPLY);
    d.pen.begins("xy");
    d.run("document.new", json!({}));
    d.h.step();
    d.h.step();
    let says = format!("It is in the project {name}.");
    assert!(d.card_says(&writing_note(1, 1), &says));
    d.pen.finish();
    d.done();
}

#[test]
fn it_says_that_the_model_loads() {
    let mut d = desk();
    let id = d.card(&["ab"]);
    // The thread waits before it begins its first line.
    let (go, gate) = mpsc::channel::<()>();
    let gate = std::sync::Mutex::new(gate);
    d.s.lock().unwrap().unlocked_hook = Some(flatcraft_engine::session::UnlockedHook(Arc::new(
        move |_| {
            let _ = gate.lock().unwrap().recv();
        },
    )));
    d.type_in(WORDS, "xy");
    d.click(APPLY);
    d.note(LOADING);
    drop(go);
    d.done();
    assert_eq!(d.words(id), "xy");
}

#[test]
fn an_agent_can_be_stopped() {
    let mut d = desk();
    d.card(&["ab"]);
    let turn = d.agent_writes();
    let pace = turn.pace();
    d.dimmed(AGAIN, &AGENT_WRITES.replace("{button}", AGAIN));
    // Lines that only move need no pen.
    d.set("Line spacing", "1.5");
    assert!(d.on(APPLY));
    // One button in the section, one in the bar at the top.
    let stops = |d: &Desk| d.h.query_all_by_label(STOP_AGENT).count();
    assert_eq!(stops(&d), 2);
    d.select(&[]);
    assert_eq!(stops(&d), 1);
    let ctx = d.h.ctx.clone();
    app_mut(&mut d.h).apply(&ctx, vec![Action::SetWorkspace(Workspace::Prepare)]);
    d.h.step();
    d.h.step();
    assert_eq!(stops(&d), 1, "in every workspace");
    assert!(d.card_says(STOP_AGENT, STOP_AGENT_CARD));
    d.click(STOP_AGENT);
    assert!(pace.is_stopped());
    d.h.step();
    assert!(!d.on(STOP_AGENT));
    drop(turn);
    d.h.step();
    d.h.step();
    assert_eq!(stops(&d), 0);
}

#[test]
fn a_stopped_agent_shows_until_it_is_done() {
    let mut d = desk();
    d.card(&["ab"]);
    let turn = d.agent_writes();
    let ctx = d.h.ctx.clone();
    app_mut(&mut d.h).apply(&ctx, vec![Action::StopAgentWriting]);
    d.h.step();
    let says = d.h.query_all_by_label(STOPPING).count();
    assert_eq!(says, 2, "in the section and in the bar");
    drop(turn);
    d.h.step();
    d.h.step();
    assert!(!d.has(STOPPING));
}

// ---------------------------------------------------------------- notes

#[test]
fn notes_say_what_is_cut() {
    let mut d = desk();
    let id = d.card(&["ab"]);
    assert!(d.card_says(PEN_ONLY, &pen_note()), "a knife step");
    d.pen_step();
    assert!(!d.has(PEN_ONLY));
    d.run("steps.set", json!({ "id": 1, "tool": "blade" }));
    d.run("object.offset", json!({ "ids": [id], "distance_mm": 2.0 }));
    d.select(&[id]);
    assert!(d.has(OUTLINE_ONLY));
    assert!(!d.has(PEN_ONLY));
}

#[test]
fn notes_say_how_it_turned_out() {
    let mut d = desk();
    let id = d.card(&["ab", "hard", "cd", "hard x"]);
    let hard = "Line 2 may be hard to read. Write it again for another try.";
    assert!(d.has("Lines 2 and 4 may be hard to read. Write it again for another try."));
    assert!(d.has(PEN_ONLY));
    d.type_in(WORDS, "ab\nhard");
    // They are about the old writing.
    assert!(
        !d.h.query_all_by_label_contains("hard to read")
            .next()
            .is_some()
    );
    d.click(APPLY);
    d.done();
    // Two lines fill the box of four: they got bigger. Two notes at most.
    assert!(d.has(hard) && d.has(BIGGER) && !d.has(PEN_ONLY));
    // Until the next change of the letters.
    d.run(
        "object.move",
        json!({ "ids": [id], "dx_mm": 5.0, "dy_mm": 0.0 }),
    );
    d.show();
    assert!(d.has(BIGGER), "a move is none of the letters");
    d.type_in(WORDS, "ab ab ab ab ab ab ab ab ab ab");
    assert!(!d.has(BIGGER));
    d.click(APPLY);
    d.done();
    assert!(d.has(SMALLER) && !d.has(BIGGER));
    assert!(d.has(PEN_ONLY), "the next one comes");
    d.set("Size", "10");
    d.click(APPLY);
    d.done();
    assert!(!d.has(SMALLER));
}

#[test]
fn a_line_of_another_model_is_named_with_the_hard_ones() {
    let mut d = desk();
    d.card(&["ab", "hard"]);
    let other = |d: &mut Desk| {
        let writer = Handwriter::made_up(
            "another",
            Arc::new(|_, _, _, _| {
                Ok(flatcraft_engine::handwriting::Strokes {
                    paths: Arc::new(vec![vec![[0.0, -1.0], [0.5, 0.0]]]),
                    width: 0.5,
                    hard_to_read: false,
                })
            }),
        );
        d.s.lock().unwrap().handwriter = Arc::new(writer);
    };
    other(&mut d);
    d.type_in(WORDS, "ab\nhard\nq");
    d.click(APPLY);
    d.done();
    assert!(d.has("Line 2 may be hard to read, and the lines come from different models. Write it again for another try."));
    assert!(!d.has(TWO_HANDS));
    d.type_in(WORDS, "ab\nq");
    d.click(APPLY);
    d.done();
    assert!(d.has(TWO_HANDS));
}

/// Why Apply is dimmed stands under it, not only in its card.
#[test]
fn what_cannot_be_written_shows_without_a_hover() {
    let mut d = desk();
    d.card(&["ab"]);
    let says = |d: &Desk, why: &str| d.h.query_all_by_label_contains(why).count();
    let signs = UNSUPPORTED.replace("{chars}", "\u{42f}");
    d.type_in(WORDS, "ab\u{42f}");
    assert_eq!(says(&d, &signs), 1);
    d.type_in(WORDS, "ok\nab");
    assert_eq!(says(&d, &signs), 0, "it goes with its reason");
    d.type_in(WORDS, &format!("ok\n{}", "a".repeat(201)));
    assert_eq!(says(&d, &TOO_LONG.replace("{n}", "2")), 1);
    d.type_in(WORDS, &["a"; 41].join("\n"));
    assert_eq!(says(&d, TOO_MANY_LINES), 1);
    // Nothing is wrong yet while the field is empty.
    d.type_in(WORDS, "");
    assert_eq!(says(&d, EMPTY), 0);
    // Without a model new words wait, lines that only move do not.
    d.s.lock().unwrap().handwriter = Arc::new(Handwriter::none());
    d.show();
    d.type_in(WORDS, "xy");
    assert_eq!(says(&d, MISSING), 1);
    d.type_in(WORDS, "ab");
    d.set("Line spacing", "2");
    assert_eq!(says(&d, MISSING), 0);
}

/// The way the pen note names leads to a pen.
#[test]
fn the_pen_note_names_a_way_that_works() {
    let mut d = desk();
    let id = d.card(&["ab"]);
    assert!(d.has(PEN_ONLY));
    // Move to step, New step.
    let action = Action::NewStepWith {
        doc_id: d.doc_id(),
        after: 1,
        ids: vec![id],
        project: false,
    };
    let ctx = d.h.ctx.clone();
    app_mut(&mut d.h).apply(&ctx, vec![action]);
    d.show();
    // A click on the empty mat shows the step with its tool.
    d.select(&[]);
    assert!(d.has("Tool"));
    let step = d.s.lock().unwrap().doc().document.objects[0].step.0;
    d.run("steps.set", json!({ "id": step, "tool": "pen" }));
    d.select(&[id]);
    assert!(!d.has(PEN_ONLY));
}

/// In a narrow panel the words under the slider never lie on each other.
#[test]
fn the_ends_of_neatness_keep_apart() {
    for (width, both) in [(200.0, true), (45.0, false)] {
        assert_eq!(ends_fit(width, [22.0, 24.0]), both, "{width}");
    }
}

// ---------------------------------------------------------------- the way there

#[test]
fn a_double_click_goes_to_the_words() {
    let mut d = desk();
    let id = d.card(&["ab"]);
    let ends = |d: &mut Desk, how: &str| {
        d.show();
        let field = d.h.get_by_label(WORDS);
        assert!(field.is_focused(), "{how}: Words has the keys");
        // The cursor is behind the last word.
        d.h.get_by_label(WORDS).type_text("!");
        d.h.step();
        assert_eq!(d.text(WORDS), "ab!", "{how}");
        assert_eq!(d.words(id), "ab");
        d.click(DISCARD);
        d.select(&[]);
    };
    blocks::set_open(&d.h.ctx, section::SECTION, false);
    d.select(&[]);
    // Between the letters, inside its box.
    let at = {
        let view = app(&d.h).ui.prepare.view;
        let o = d.object(id);
        let c = o.transform.affine(o.local_bounds) * o.local_bounds.center();
        view.mm_to_screen(c)
    };
    d.h.ctx
        .options_mut(|o| o.input_options.max_double_click_delay = 2.0);
    double_click_at(&mut d.h, at);
    ends(&mut d, "double-click");
    // Enter on the selected one, with the job shown over it.
    d.select(&[id]);
    app_mut(&mut d.h).ui.prepare.inspector = InspectorView::Job;
    d.h.step();
    d.h.key_press(Key::Enter);
    d.h.step();
    ends(&mut d, "Enter");
}

#[test]
fn the_kept_box_shows() {
    let mut d = desk();
    let id = d.card(&["ab ab ab ab", "cd"]);
    let frame = |d: &Desk| {
        let view = app(&d.h).ui.prepare.view;
        let o = d.object(id);
        let at = o.transform.affine(o.local_bounds);
        let b = at.transform_rect_bbox(o.anchor_frame());
        // Dashes on the right edge of the box.
        painted(&d.h).iter().any(|s| {
            matches!(s, egui::Shape::LineSegment { points, stroke }
            if stroke.width == 1.0
            && points.iter().all(|p| {
                let p = view.screen_to_mm(*p);
                (p.x - b.x1).abs() < 0.05 && p.y > b.y0 - 0.1 && p.y < b.y1 + 0.1
            }))
        })
    };
    assert!(!frame(&d), "the ink fills it");
    d.type_in(WORDS, "a\nb");
    d.click(APPLY);
    d.done();
    assert!(frame(&d), "short lines in a wide box");
    d.select(&[]);
    assert!(!frame(&d), "only while it is selected");
}

/// The dashes of the kept box: none when the ink almost fills it, where
/// they would only double the selection, and they read on the light mat in
/// the dark theme too.
#[test]
fn the_kept_box_is_clear_or_not_there() {
    let mut d = desk();
    d.s.lock().unwrap().prefs.theme = flatcraft_engine::prefs::Theme::Dark;
    d.card(&[&"a".repeat(30)]);
    let dashes = |d: &Desk| -> Vec<egui::Color32> {
        let canvas = app(&d.h).ui.prepare.canvas_rect;
        // Not the ticks of the rulers.
        let mut mat = canvas;
        mat.min += egui::Vec2::splat(flatcraft::ui::canvas::RULER + 1.0);
        let found = painted_in(&d.h, canvas)
            .into_iter()
            .filter_map(|s| match s {
                egui::Shape::LineSegment { points, stroke }
                    if stroke.width == 1.0
                        && (points[0] - points[1]).length() < 5.1
                        && points.iter().all(|p| mat.contains(*p)) =>
                {
                    Some(stroke.color)
                }
                _ => None,
            });
        found.collect()
    };
    let before = dashes(&d).len();
    let apply = |d: &mut Desk, n: usize| {
        d.type_in(WORDS, &"a".repeat(n));
        d.click(APPLY);
        d.done();
        dashes(d)
    };
    assert_eq!(apply(&mut d, 28).len(), before, "7 % are not worth a frame");
    let shown = apply(&mut d, 10);
    assert!(shown.len() > before + 10);
    let ctx = d.h.ctx.clone();
    let mat = flatcraft::ui::canvas::mat_rgb(&prepare::snapshot(app_mut(&mut d.h), &ctx));
    let c = shown.last().unwrap();
    let ratio = flatcraft_core::colour::contrast_ratio([c.r(), c.g(), c.b()], mat);
    assert!(ratio >= 3.0, "{c:?} on {mat:?}: {ratio}");
}

// ---------------------------------------------------------------- the rest

#[test]
fn no_model_still_moves_lines() {
    let mut d = desk();
    let id = d.card(&["ab", "c"]);
    d.s.lock().unwrap().handwriter = Arc::new(Handwriter::none());
    d.show();
    d.dimmed(AGAIN, MISSING);
    d.type_in(WORDS, "xy\nc");
    d.dimmed(APPLY, MISSING);
    assert_eq!(d.text(WORDS), "xy\nc");
    d.type_in(WORDS, "ab\nc");
    d.set(NEATNESS_VALUE, "80");
    d.dimmed(APPLY, MISSING);
    d.set(NEATNESS_VALUE, "50");
    d.set("Line spacing", "2");
    assert!(d.on(APPLY));
    d.click(APPLY);
    d.done();
    assert_eq!(d.object(id).handwriting.unwrap().line_spacing, 2.0);
}

#[test]
fn copies_change_together() {
    let mut d = desk();
    let id = d.card(&["ab"]);
    d.run(
        "object.copies",
        json!({ "id": id, "count": 1, "linked": true }),
    );
    let copy = {
        let s = d.s.lock().unwrap();
        let ids = s.doc().document.objects.iter().map(|o| o.id.0);
        ids.max().unwrap()
    };
    d.select(&[copy]);
    assert!(d.card_says(NAME, section_linked()));
    let undo = undo_len(&d.s);
    d.type_in(WORDS, "xy");
    // They share the words, so they share the draft.
    d.select(&[id]);
    assert_eq!(d.text(WORDS), "xy");
    d.select(&[copy]);
    d.click(APPLY);
    d.done();
    assert_eq!((d.words(id), d.words(copy)), ("xy".into(), "xy".into()));
    assert_eq!(undo_len(&d.s), undo + 1);
    // While one is written, the section of the other shows it too.
    d.pen.hold();
    d.type_in(WORDS, "vw");
    d.click(APPLY);
    d.pen.begins("vw");
    d.select(&[id]);
    assert!(d.has(STOP));
    assert_eq!(d.text(WORDS), "vw");
    d.pen.finish();
    d.done();
}

fn section_linked() -> &'static str {
    flatcraft::ui::inspector::text::LINKED_CARD
}

#[test]
fn convert_to_paths_ends_the_words() {
    let mut d = desk();
    let id = d.card(&["ab"]);
    d.click(CONVERT);
    d.show();
    assert!(d.object(id).handwriting.is_none());
    assert!(!d.has(WORDS));
}

#[test]
fn line_mode_and_strokes_stay_as_they_are() {
    let mut d = desk();
    d.card(&["ab"]);
    blocks::set_open(&d.h.ctx, section::SECTION, false);
    blocks::set_open(&d.h.ctx, object::CUT, true);
    d.show();
    d.dimmed("Line mode", CUT_FIXED);
    d.dimmed("Strokes", CUT_FIXED);
}

#[test]
fn a_very_long_line_is_not_shown_whole() {
    let mut d = desk();
    let id = d.card(&["ab"]);
    let long = "a ".repeat(250_000);
    d.pen_free_agent(id, &long);
    d.run(
        "object.move",
        json!({ "ids": [id], "dx_mm": 1.0, "dy_mm": 0.0 }),
    );
    d.show();
    assert_eq!(d.text(WORDS).chars().count(), MAX_SHOWN);
    assert!(d.has(CUT_SHORT));
    d.dimmed(APPLY, NOTHING_CHANGED);
    // Another setting leaves the words alone.
    d.set("Line spacing", "2");
    d.click(APPLY);
    d.done();
    assert_eq!(d.words(id).len(), long.len());
    // New words are the words that are there.
    d.type_in(WORDS, "xy");
    assert!(!d.has(CUT_SHORT));
    d.click(APPLY);
    d.done();
    assert_eq!(d.words(id), "xy");
}

#[test]
fn a_new_one_starts_with_the_last_settings() {
    let mut d = desk();
    d.run(
        "object.handwriting",
        json!({ "lines": ["ab"], "at": { "x": 60.0, "y": 60.0 }, "size_mm": 14.0, "neatness": 0.9 }),
    );
    let ctx = d.h.ctx.clone();
    let snap = prepare::snapshot(app_mut(&mut d.h), &ctx);
    let mut new = Draft::new(d.doc_id(), Of::New { at: [10.0, 20.0] });
    new.words = Some("xy\r\nz".into());
    let fields = flatcraft::ui::handwriting::draft::Fields::of(None, snap.handwriting_defaults);
    assert_eq!((fields.size_mm, fields.neatness), (14.0, 0.9));
    let ask = new.ask(None).unwrap();
    assert_eq!(ask.lines, Some(vec!["xy".into(), "z".into()]));
    assert_eq!(ask.size_mm, None, "the engine knows it");
}
