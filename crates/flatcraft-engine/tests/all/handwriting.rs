//! Writing by hand: which lines are written, what happens to the document
//! meanwhile, and the two commands. A made-up pen writes, but for one test
//! with a tiny model of random numbers.

use crate::common;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use common::{Dirs, dirs, run, session};
use flatcraft_core::document::{GroupId, Object, ObjectId, Source};
use flatcraft_core::text::Align;
use flatcraft_engine::commands::project::save_unlocked;
use flatcraft_engine::handwriting::{
    self as hand, Ask, Handwriter, LineWriter, Pace, Ready, Strokes, Target, size_now, strokes_of,
};
use flatcraft_engine::session::{CommandError, Origin, Session};
use flatcraft_engine::unlocked;
use gargot::WriteError;
use kurbo::{PathEl, Point};
use serde_json::{Value, json};

/// How long a test waits for another thread before it fails.
const WAIT: Duration = Duration::from_secs(60);

type Calls = Arc<Mutex<Vec<String>>>;

/// What the made-up pen writes for `words` on its call `n`: one stroke for
/// each letter, a little different on every call. Words with "hard" in
/// them are hard to read.
fn scribble(words: &str, n: usize) -> Strokes {
    let paths: Vec<_> = words
        .chars()
        .enumerate()
        .filter(|(_, c)| !c.is_whitespace())
        .map(|(i, _)| {
            let x = i as f64 * 0.7;
            vec![[x, -1.0], [x + 0.1 + 0.01 * n as f64, -0.5], [x + 0.5, 0.0]]
        })
        .collect();
    Strokes {
        paths: Arc::new(paths),
        hard_to_read: words.contains("hard"),
    }
}

/// A pen that notes the lines it wrote.
fn pen() -> (Calls, LineWriter) {
    let calls = Calls::default();
    let noted = calls.clone();
    let count = AtomicUsize::new(1);
    let writer: LineWriter = Arc::new(move |words, _, _, _| {
        noted.lock().unwrap().push(words.to_owned());
        Ok(scribble(words, count.fetch_add(1, Ordering::Relaxed)))
    });
    (calls, writer)
}

fn give(s: &mut Session, model: &str, writer: LineWriter) {
    s.handwriter = Arc::new(Handwriter::made_up(model, writer));
}

/// A session with a pen of the model "pen-1".
fn with_pen(d: &Dirs) -> (Session, Calls) {
    let mut s = session(d);
    let (calls, writer) = pen();
    give(&mut s, "pen-1", writer);
    (s, calls)
}

/// The lines written since the last look.
fn taken(calls: &Calls) -> Vec<String> {
    std::mem::take(&mut calls.lock().unwrap())
}

fn make(s: &mut Session, lines: &[&str]) -> u64 {
    let params = json!({ "lines": lines, "at": { "x": 50.0, "y": 60.0 } });
    run(s, "object.handwriting", params)["id"].as_u64().unwrap()
}

fn obj(s: &Session, id: u64) -> &Object {
    s.doc().document.get(ObjectId(id)).unwrap()
}

fn words(s: &Session, id: u64) -> String {
    obj(s, id).handwriting.as_ref().unwrap().words()
}

fn models(s: &Session, id: u64) -> Vec<String> {
    let h = obj(s, id).handwriting.as_ref().unwrap();
    h.lines.iter().map(|l| l.model.clone()).collect()
}

fn undo_len(s: &Session) -> usize {
    s.doc().undo.undo_len()
}

fn fails(s: &mut Session, id: &str, params: Value) -> String {
    text(s.execute(id, params, Origin::Agent).unwrap_err())
}

/// The reason of a refusal, without the words in front that name its kind.
fn text(e: CommandError) -> String {
    match e {
        CommandError::InvalidParams(t)
        | CommandError::Refused(t)
        | CommandError::NotFound(t)
        | CommandError::Failed(t)
        | CommandError::UnitMissing { text: t, .. }
        | CommandError::UnknownCommand(t) => t,
    }
}

#[track_caller]
fn near(a: f64, b: f64, tol: f64) {
    assert!((a - b).abs() < tol, "{a} is not {b} (within {tol})");
}

/// The same strokes, but for the last decimals.
fn same(a: &Strokes, b: &Strokes) -> bool {
    a.paths.len() == b.paths.len()
        && a.paths.iter().zip(b.paths.iter()).all(|(a, b)| {
            a.len() == b.len()
                && a.iter()
                    .zip(b)
                    .all(|(p, q)| (p[0] - q[0]).abs() < 1e-4 && (p[1] - q[1]).abs() < 1e-4)
        })
}

fn lines_of(s: &Session, id: u64) -> Vec<Strokes> {
    strokes_of(obj(s, id)).expect("its strokes")
}

#[test]
fn an_agent_writes_two_lines() {
    let d = dirs();
    let (mut s, calls) = with_pen(&d);
    let params = json!({
        "lines": ["Liebe Marta,", "a hard one"],
        "at": { "x": 50.0, "y": 60.0 },
        "size_mm": 10.0,
        "align": "left",
    });
    let r = s
        .execute("object.handwriting", params, Origin::Agent)
        .unwrap();
    let id = r["id"].as_u64().unwrap();
    assert_eq!(
        r,
        json!({ "id": id, "size_mm": 10.0, "written": [1, 2], "hard_to_read": [2] })
    );
    assert_eq!(taken(&calls), ["Liebe Marta,", "a hard one"]);
    let o = obj(&s, id);
    assert_eq!(o.name, "Liebe Marta,");
    assert_eq!(size_now(o), 10.0);
    let h = o.handwriting.as_ref().unwrap();
    assert_eq!(
        (h.line_spacing, h.align, h.neatness),
        (1.0, Align::Left, 0.5)
    );
    let flags: Vec<bool> = h.lines.iter().map(|l| l.hard_to_read).collect();
    assert_eq!(flags, [false, true]);
    // The starting point is where it was asked for.
    let start = o.transform.affine(o.local_bounds) * Point::new(h.baseline[0], h.baseline[1]);
    near(start.x, 50.0, 1e-4);
    near(start.y, 60.0, 1e-4);
    assert_eq!(s.doc().document.objects.len(), 1);
    assert!(s.doc().selection.contains(&ObjectId(id)));
    assert_eq!(undo_len(&s), 1);
    run(&mut s, "edit.undo", json!({}));
    assert!(s.doc().document.objects.is_empty());
}

#[test]
fn only_changed_lines_are_written() {
    let d = dirs();
    let (mut s, calls) = with_pen(&d);
    let id = make(&mut s, &["one", "two", "three"]);
    let was = lines_of(&s, id);
    taken(&calls);
    let r = run(
        &mut s,
        "object.set_handwriting",
        json!({ "id": id, "lines": ["one", "zwei", "three"] }),
    );
    assert_eq!(taken(&calls), ["zwei"]);
    assert_eq!(r["written"], json!([2]));
    let now = lines_of(&s, id);
    assert!(same(&now[0], &was[0]) && same(&now[2], &was[2]));
    assert_eq!(undo_len(&s), 2);
    // A line put in front, with an empty one after it.
    run(
        &mut s,
        "object.set_handwriting",
        json!({ "id": id, "lines": ["zero", "", "one", "zwei", "three"] }),
    );
    assert_eq!(taken(&calls), ["zero"]);
    let after = lines_of(&s, id);
    assert!(after[1].paths.is_empty());
    for (i, line) in now.iter().enumerate() {
        assert!(same(&after[i + 2], line), "line {i}");
    }
    // A line taken out, and two that changed places: one of them is new.
    run(
        &mut s,
        "object.set_handwriting",
        json!({ "id": id, "lines": ["zero", "zwei", "one"] }),
    );
    assert_eq!(taken(&calls).len(), 1);
}

#[test]
fn as_many_lines_as_possible_are_kept() {
    let d = dirs();
    let (mut s, calls) = with_pen(&d);
    let id = make(&mut s, &["a", "b", "c"]);
    let was = lines_of(&s, id);
    taken(&calls);
    // Keeping the c, which comes first, would cost two lines.
    run(
        &mut s,
        "object.set_handwriting",
        json!({ "id": id, "lines": ["c", "a", "b"] }),
    );
    assert_eq!(taken(&calls), ["c"]);
    let now = lines_of(&s, id);
    assert!(same(&now[1], &was[0]) && same(&now[2], &was[1]));
}

#[test]
fn a_kept_line_stays_hard_to_read() {
    let d = dirs();
    let (mut s, calls) = with_pen(&d);
    let id = make(&mut s, &["hard", "one"]);
    taken(&calls);
    let r = run(
        &mut s,
        "object.set_handwriting",
        json!({ "id": id, "lines": ["two", "hard"] }),
    );
    assert_eq!(taken(&calls), ["two"]);
    assert_eq!(r["hard_to_read"], json!([2]));
}

#[test]
fn spaces_at_the_ends_are_nothing_to_write() {
    let d = dirs();
    let (mut s, calls) = with_pen(&d);
    let id = make(&mut s, &["one", "two "]);
    taken(&calls);
    let r = run(
        &mut s,
        "object.set_handwriting",
        json!({ "id": id, "lines": ["  one ", "two"] }),
    );
    assert!(taken(&calls).is_empty());
    assert_eq!(r["written"], json!([]));
    assert_eq!(words(&s, id), "  one \ntwo");
}

#[test]
fn the_same_words_twice_are_matched_in_order() {
    let d = dirs();
    let (mut s, calls) = with_pen(&d);
    let id = make(&mut s, &["ha", "ha", "ho"]);
    let was = lines_of(&s, id);
    assert!(!same(&was[0], &was[1]), "each was written");
    taken(&calls);
    run(
        &mut s,
        "object.set_handwriting",
        json!({ "id": id, "lines": ["ha", "ho", "ha"] }),
    );
    assert_eq!(taken(&calls), ["ha"]);
    let now = lines_of(&s, id);
    assert!(same(&now[1], &was[2]));
}

#[test]
fn size_align_and_spacing_write_nothing() {
    let d = dirs();
    let (mut s, calls) = with_pen(&d);
    let id = make(&mut s, &["one", "three"]);
    let was = lines_of(&s, id);
    taken(&calls);
    for (n, params) in [
        json!({ "id": id, "size_mm": 12.0 }),
        json!({ "id": id, "align": "right" }),
        json!({ "id": id, "line_spacing": 1.5 }),
        json!({ "id": id, "align": "centre", "size_mm": 10.0, "line_spacing": 2.0 }),
    ]
    .into_iter()
    .enumerate()
    {
        if n == 2 {
            // Without a model it works as well.
            s.handwriter = Arc::new(Handwriter::none());
        }
        let r = run(&mut s, "object.set_handwriting", params);
        assert_eq!(r["written"], json!([]));
        assert_eq!(undo_len(&s), n + 2);
        for (a, b) in lines_of(&s, id).iter().zip(&was) {
            assert!(same(a, b));
        }
    }
    assert!(taken(&calls).is_empty());
    let h = obj(&s, id).handwriting.as_ref().unwrap();
    assert_eq!(
        (h.size_mm, h.line_spacing, h.align),
        (10.0, 2.0, Align::Centre)
    );
}

#[test]
fn words_and_a_size_together() {
    let d = dirs();
    let (mut s, _) = with_pen(&d);
    let id = make(&mut s, &["one"]);
    let r = run(
        &mut s,
        "object.set_handwriting",
        json!({ "id": id, "lines": ["one", "six"], "size_mm": 12.0 }),
    );
    assert_eq!(r["size_mm"], 12.0);
    // From the top of the first line to the second baseline.
    near(obj(&s, id).frame.height(), 3.0 * 12.0, 1e-4);
    assert!(start(obj(&s, id)).distance(Point::new(50.0, 60.0)) < UNMOVED);
}

#[test]
fn the_size_it_has_is_no_new_size() {
    let d = dirs();
    let (mut s, _) = with_pen(&d);
    let id = make(&mut s, &["Liebe Marta"]);
    // 9.92 mm, shown as 9.9.
    run(
        &mut s,
        "object.scale",
        json!({ "ids": [id], "factor": 1.24 }),
    );
    let last = s.handwriting_defaults();
    let was = on_the_mat(&s, id);
    let state = run(&mut s, "document.state", json!({}));
    let block = &state["objects"][0]["handwriting"];
    // All settings back as they were read, with a second line.
    let r = run(
        &mut s,
        "object.set_handwriting",
        json!({
            "id": id,
            "lines": ["Liebe Marta", "bis bald"],
            "size_mm": block["size_mm"],
            "line_spacing": block["line_spacing"],
            "align": block["align"],
            "neatness": block["neatness"],
        }),
    );
    assert_eq!(r["written"], json!([2]));
    unmoved(&on_the_mat(&s, id)[0], &was[0]);
    assert_eq!(r["size_mm"], block["size_mm"]);
    assert_eq!(s.handwriting_defaults(), last);
}

#[test]
fn neatness_and_again_write_all() {
    let d = dirs();
    let (mut s, calls) = with_pen(&d);
    let id = make(&mut s, &["one", "", "two", "three"]);
    taken(&calls);
    for params in [
        json!({ "id": id, "neatness": 0.9 }),
        json!({ "id": id, "again": true }),
    ] {
        let was = lines_of(&s, id);
        let r = run(&mut s, "object.set_handwriting", params);
        assert_eq!(taken(&calls), ["one", "two", "three"]);
        assert_eq!(r["written"], json!([1, 3, 4]));
        assert!(!same(&lines_of(&s, id)[0], &was[0]));
    }
    assert_eq!(obj(&s, id).handwriting.as_ref().unwrap().neatness, 0.9);
}

#[test]
fn a_call_without_a_change_changes_nothing() {
    let d = dirs();
    let (mut s, calls) = with_pen(&d);
    let id = make(&mut s, &["one", "two"]);
    run(
        &mut s,
        "object.scale",
        json!({ "ids": [id], "factor": 1.5 }),
    );
    let was = s.doc().document.clone();
    let steps = undo_len(&s);
    taken(&calls);
    for params in [
        json!({ "id": id }),
        json!({ "id": id, "again": false }),
        json!({ "id": id, "lines": ["one", "two"], "neatness": 0.5, "align": "left",
                "line_spacing": 1.0, "size_mm": 12.0 }),
    ] {
        let r = run(&mut s, "object.set_handwriting", params);
        assert_eq!(
            r,
            json!({ "id": id, "size_mm": 12.0, "written": [], "hard_to_read": [] })
        );
        assert_eq!(undo_len(&s), steps);
        assert_eq!(obj(&s, id).transform, was.objects[0].transform);
        assert!(obj(&s, id).shares_with(&was.objects[0]));
    }
    // Also when its strokes cannot be told apart any more.
    let doc = &mut s.doc_mut().document;
    let o = doc.get_mut(ObjectId(id)).unwrap();
    o.handwriting.as_mut().unwrap().lines[0].strokes = 1;
    run(&mut s, "object.set_handwriting", json!({ "id": id }));
    assert_eq!(undo_len(&s), steps);
    assert!(taken(&calls).is_empty());
}

#[test]
fn strokes_that_cannot_be_told_apart_are_written_again() {
    let d = dirs();
    let (mut s, calls) = with_pen(&d);
    let id = make(&mut s, &["one", "two"]);
    taken(&calls);
    let doc = &mut s.doc_mut().document;
    let o = doc.get_mut(ObjectId(id)).unwrap();
    o.handwriting.as_mut().unwrap().lines[0].strokes = 1;
    run(
        &mut s,
        "object.set_handwriting",
        json!({ "id": id, "align": "right" }),
    );
    assert_eq!(taken(&calls), ["one", "two"]);
    assert!(strokes_of(obj(&s, id)).is_some());
    // A line with words and no strokes of its own.
    let doc = &mut s.doc_mut().document;
    let o = doc.get_mut(ObjectId(id)).unwrap();
    let lines = &mut o.handwriting.as_mut().unwrap().lines;
    (lines[0].strokes, lines[1].strokes) = (0, 6);
    run(
        &mut s,
        "object.set_handwriting",
        json!({ "id": id, "align": "left" }),
    );
    assert_eq!(taken(&calls), ["one"]);
}

#[test]
fn another_model_writes_only_changed_lines() {
    let d = dirs();
    let (mut s, _) = with_pen(&d);
    let id = make(&mut s, &["one", "", "three"]);
    assert_eq!(models(&s, id), ["pen-1", "", "pen-1"]);
    let was = lines_of(&s, id);
    let (calls, writer) = pen();
    give(&mut s, "pen-2", writer);
    run(
        &mut s,
        "object.set_handwriting",
        json!({ "id": id, "lines": ["one", "", "drei"] }),
    );
    assert_eq!(taken(&calls), ["drei"]);
    assert_eq!(models(&s, id), ["pen-1", "", "pen-2"]);
    assert!(same(&lines_of(&s, id)[0], &was[0]));
    let state = run(&mut s, "document.state", json!({}));
    let block = &state["objects"][0]["handwriting"];
    assert_eq!(block["models"], json!(["pen-1", "pen-2"]));
    run(
        &mut s,
        "object.set_handwriting",
        json!({ "id": id, "again": true }),
    );
    assert_eq!(taken(&calls), ["one", "drei"]);
    assert_eq!(models(&s, id), ["pen-2", "", "pen-2"]);
}

#[test]
fn signs_it_cannot_write_are_named() {
    let d = dirs();
    let (mut s, calls) = with_pen(&d);
    let at = json!({ "x": 50.0, "y": 60.0 });
    let e = fails(
        &mut s,
        "object.handwriting",
        json!({ "lines": ["fine", "Hi 😀 Ω", "Ω"], "at": at }),
    );
    assert_eq!(e, "These characters cannot be written by hand yet: 😀 Ω");
    // One that cannot be seen is named by its number.
    let e = fails(
        &mut s,
        "object.handwriting",
        json!({ "lines": ["a\u{7}"], "at": at }),
    );
    assert!(e.ends_with(": U+0007"), "{e}");
    assert!(taken(&calls).is_empty());
    assert!(s.doc().document.objects.is_empty());
}

#[test]
fn limits_are_refused() {
    let d = dirs();
    let (mut s, calls) = with_pen(&d);
    let id = make(&mut s, &["one"]);
    taken(&calls);
    let long = "a".repeat(201);
    let huge = "a".repeat(500_000);
    let many = vec!["a"; 41];
    for (params, why) in [
        (json!({ "lines": many }), hand::TOO_MANY_LINES),
        (
            json!({ "lines": ["", long] }),
            "Line 2 is too long. A line holds at most 200 characters.",
        ),
        (
            json!({ "lines": [huge] }),
            "Line 1 is too long. A line holds at most 200 characters.",
        ),
        (json!({ "lines": ["a"], "size_mm": 0.5 }), hand::SIZE_RANGE),
        (json!({ "lines": ["a"], "size_mm": 501 }), hand::SIZE_RANGE),
        (json!({ "lines": ["", "  "] }), hand::EMPTY),
        // Only characters nobody can see.
        (json!({ "lines": ["\u{ad}\u{200b}"] }), hand::EMPTY),
        (json!({ "lines": [] }), hand::EMPTY),
        (
            json!({ "lines": ["a\nb"] }),
            "The handwriting has a line break inside a line.",
        ),
        (
            json!({ "lines": ["a"], "line_spacing": 9 }),
            "line_spacing must be from 0.5 to 3; it was 9",
        ),
        (
            json!({ "lines": ["a"], "neatness": 1.5 }),
            "neatness must be from 0 to 1; it was 1.5",
        ),
    ] {
        let mut new = params.clone();
        new["at"] = json!({ "x": 50.0, "y": 60.0 });
        assert_eq!(fails(&mut s, "object.handwriting", new), why);
        let mut change = params;
        change["id"] = id.into();
        assert_eq!(fails(&mut s, "object.set_handwriting", change), why);
    }
    // 200 fit, spaces at the ends do not count.
    let full = format!("  {}  ", "a".repeat(200));
    make(&mut s, &[&full]);
    assert_eq!(taken(&calls).len(), 1);
    assert_eq!(undo_len(&s), 2);
    // The window asks without a schema: the same limits hold.
    let doc_id = s.doc().id();
    for ask in [
        Ask {
            line_spacing: Some(9.0),
            ..change(id)
        },
        Ask {
            neatness: Some(f64::NAN),
            ..change(id)
        },
        Ask {
            size_mm: Some(f64::NAN),
            ..change(id)
        },
    ] {
        let e = hand::begin(&s, doc_id, ask.clone())
            .map(|_| ())
            .unwrap_err();
        assert!(matches!(e, CommandError::InvalidParams(_)), "{ask:?} {e}");
    }
}

/// Nothing asked of the object `id` yet.
fn change(id: u64) -> Ask {
    Ask::new(Target::Change(ObjectId(id)))
}

#[test]
fn a_long_line_of_a_file_still_moves() {
    let d = dirs();
    let (mut s, calls) = with_pen(&d);
    let id = make(&mut s, &["one", "two"]);
    taken(&calls);
    let huge = "a".repeat(500_000);
    let doc = &mut s.doc_mut().document;
    let o = doc.get_mut(ObjectId(id)).unwrap();
    o.handwriting.as_mut().unwrap().lines[1].words = huge.clone();
    // Its strokes are there, so nothing is written.
    for params in [
        json!({ "id": id, "size_mm": 12.0 }),
        json!({ "id": id, "lines": ["one", huge], "align": "right" }),
        json!({ "id": id, "lines": ["zero", huge] }),
    ] {
        run(&mut s, "object.set_handwriting", params);
    }
    assert_eq!(taken(&calls), ["zero"]);
    assert_eq!(
        fails(
            &mut s,
            "object.set_handwriting",
            json!({ "id": id, "again": true })
        ),
        "Line 2 is too long. A line holds at most 200 characters."
    );
    assert!(taken(&calls).is_empty());
}

#[test]
fn only_handwriting_can_be_changed() {
    let d = dirs();
    let (mut s, _) = with_pen(&d);
    let id = common::import_svg(&mut s, "Card", common::LETTER_O);
    assert_eq!(
        fails(&mut s, "object.set_handwriting", json!({ "id": id })),
        format!("{id} is not handwriting")
    );
    assert_eq!(
        fails(&mut s, "object.set_handwriting", json!({ "id": 99 })),
        "no object with id 99"
    );
}

#[test]
fn the_next_one_starts_at_the_last_settings() {
    let d = dirs();
    let (mut s, _) = with_pen(&d);
    let first = s.handwriting_defaults();
    assert_eq!(
        (
            first.size_mm,
            first.line_spacing,
            first.align,
            first.neatness
        ),
        (8.0, 1.0, Align::Left, 0.5)
    );
    let at = json!({ "x": 50.0, "y": 60.0 });
    run(
        &mut s,
        "object.handwriting",
        json!({ "lines": ["one"], "at": at, "size_mm": 12.0, "align": "centre" }),
    );
    let id = make(&mut s, &["two"]);
    let h = obj(&s, id).handwriting.clone().unwrap();
    assert_eq!((h.size_mm, h.align), (12.0, Align::Centre));
    // A change counts for what it names, not for the size it kept.
    run(
        &mut s,
        "object.set_handwriting",
        json!({ "id": id, "lines": ["two", "three"], "neatness": 0.8 }),
    );
    let last = s.handwriting_defaults();
    assert_eq!((last.size_mm, last.neatness), (12.0, 0.8));
    // A refusal counts for nothing, also one after it was written: this
    // pen writes further than a kilometre from the mat.
    let wide: LineWriter = Arc::new(|_, _, _, _| {
        Ok(Strokes {
            paths: Arc::new(vec![vec![[0.0, 0.0], [5000.0, -1.0]]]),
            hard_to_read: false,
        })
    });
    give(&mut s, "wide", wide);
    let e = fails(
        &mut s,
        "object.handwriting",
        json!({ "lines": ["one"], "at": at, "size_mm": 500.0 }),
    );
    assert!(e.contains("1 km"), "{e}");
    assert_eq!(s.handwriting_defaults(), last);
    s.handwriter = Arc::new(Handwriter::none());
    fails(
        &mut s,
        "object.handwriting",
        json!({ "lines": ["one"], "at": at, "size_mm": 30.0 }),
    );
    assert_eq!(s.handwriting_defaults(), last);
}

#[test]
fn linked_copies_change_together() {
    let d = dirs();
    let (mut s, _) = with_pen(&d);
    let a = make(&mut s, &["one"]);
    run(
        &mut s,
        "object.copies",
        json!({ "id": a, "count": 1, "linked": true }),
    );
    let b = s.doc().document.objects.last().unwrap().id.0;
    assert_ne!(obj(&s, a).link_group, None::<GroupId>);
    let steps = undo_len(&s);
    run(
        &mut s,
        "object.set_handwriting",
        json!({ "id": b, "lines": ["hard", "two"] }),
    );
    assert_eq!(undo_len(&s), steps + 1);
    for id in [a, b] {
        assert_eq!(words(&s, id), "hard\ntwo");
        assert_eq!(obj(&s, id).name, "hard");
        assert!(obj(&s, id).handwriting.as_ref().unwrap().lines[0].hard_to_read);
    }
    assert!(obj(&s, a).shares_with(obj(&s, b)));
}

#[test]
fn a_projection_changes_its_original() {
    let d = dirs();
    let (mut s, calls) = with_pen(&d);
    let id = make(&mut s, &["one"]);
    let step = run(&mut s, "steps.add", json!({}))["id"].clone();
    let r = run(
        &mut s,
        "object.project",
        json!({ "ids": [id], "step": step }),
    );
    let projection = r["projections"][0].as_u64().unwrap();
    assert!(obj(&s, projection).projection.is_some());
    taken(&calls);
    for (params, written, size) in [
        (json!({ "lines": ["two"] }), vec!["two"], None),
        (json!({ "size_mm": 12.0 }), vec![], Some(12.0)),
        (json!({ "again": true }), vec!["two"], None),
    ] {
        let steps = undo_len(&s);
        let was = lines_of(&s, id);
        let mut params = params;
        params["id"] = json!(projection);
        let r = run(&mut s, "object.set_handwriting", params);
        assert_eq!(r["id"], json!(id));
        assert_eq!(taken(&calls), written);
        assert_eq!(undo_len(&s), steps + 1);
        assert_eq!(same(&lines_of(&s, id)[0], &was[0]), written.is_empty());
        for id in [id, projection] {
            assert_eq!(words(&s, id), "two");
            let now = size_now(obj(&s, id));
            assert_eq!(r["size_mm"], json!(now));
            assert_eq!(size.unwrap_or(now), now);
        }
        assert!(same(&lines_of(&s, id)[0], &lines_of(&s, projection)[0]));
    }
}

#[test]
fn the_state_tells_what_it_is() {
    let d = dirs();
    let (mut s, _) = with_pen(&d);
    let id = make(&mut s, &["one", "", "hard"]);
    run(
        &mut s,
        "object.scale",
        json!({ "ids": [id], "factor": 2.0 }),
    );
    let state = run(&mut s, "document.state", json!({}));
    let o = &state["objects"][0];
    assert_eq!(o["kind"], "handwriting");
    assert_eq!(
        o["handwriting"],
        json!({
            "hand": { "id": "built-in", "name": "Built-in", "here": true },
            "lines": ["one", "", "hard"],
            "size_mm": 16.0,
            "line_spacing": 1.0,
            "align": "left",
            "neatness": 0.5,
            "models": ["pen-1"],
            "hard_to_read": [3],
        })
    );
    // Written again it can be read.
    run(
        &mut s,
        "object.set_handwriting",
        json!({ "id": id, "lines": ["one", "", "easy"] }),
    );
    let state = run(&mut s, "document.state", json!({}));
    assert_eq!(
        state["objects"][0]["handwriting"]["hard_to_read"],
        json!([])
    );
}

#[test]
fn the_descriptions_say_how_long_it_takes() {
    for id in ["object.handwriting", "object.set_handwriting"] {
        let about = flatcraft_engine::registry::get(id).unwrap().description();
        assert!(
            about.contains("about 3 seconds for a short line, longer for a long one"),
            "{id}"
        );
        let stopped = match id {
            "object.handwriting" => "Stopped. Nothing was written.",
            _ => hand::STOPPED,
        };
        assert!(about.contains(stopped), "{id}");
    }
}

// ------------------------------------------------- off the session lock

type Shared = Arc<Mutex<Session>>;

/// A pen that tells which line it starts and then waits until the test
/// lets it go on.
struct Gate {
    entered: Receiver<String>,
    go: Sender<()>,
}

impl Gate {
    fn wait(&self) -> String {
        self.entered.recv_timeout(WAIT).expect("a line is written")
    }

    fn go(&self) {
        self.go.send(()).unwrap();
    }
}

/// The shared session of `s` with a [`Gate`] as its pen.
fn gated(mut s: Session) -> (Shared, Gate) {
    let (entered_tx, entered) = mpsc::channel();
    let (go, go_rx) = mpsc::channel::<()>();
    let ends = Mutex::new((entered_tx, go_rx, 100));
    let writer: LineWriter = Arc::new(move |words, _, _, control| {
        let mut ends = ends.lock().unwrap();
        ends.0.send(words.to_owned()).unwrap();
        ends.1.recv_timeout(WAIT).expect("the test lets it go");
        if control.is_cancelled() {
            return Err(WriteError::Cancelled);
        }
        ends.2 += 1;
        Ok(scribble(words, ends.2))
    });
    give(&mut s, "gate", writer);
    (Arc::new(Mutex::new(s)), Gate { entered, go })
}

fn agent(s: &Shared, id: &'static str, params: Value) -> JoinHandle<Result<Value, CommandError>> {
    let s = s.clone();
    std::thread::spawn(move || unlocked::execute(&s, id, params, Origin::Agent))
}

/// A card of two lines, and the document as `other` left it while an agent
/// waited for the second line to be written anew, with the agent's answer.
fn meanwhile(
    d: &Dirs,
    other: impl FnOnce(&mut Session, u64),
) -> (Shared, u64, Result<Value, CommandError>) {
    let (mut s, _) = with_pen(d);
    let id = make(&mut s, &["Liebe Marta,", "alles Gute"]);
    let (s, gate) = gated(s);
    let job = agent(
        &s,
        "object.set_handwriting",
        json!({ "id": id, "lines": ["Liebe Marta,", "bis bald"] }),
    );
    assert_eq!(gate.wait(), "bis bald");
    other(&mut s.lock().unwrap(), id);
    let left = s.lock().unwrap().doc().document.clone();
    gate.go();
    let r = job.join().unwrap();
    if r.is_err() {
        let s = s.lock().unwrap();
        let now = &s.doc().document;
        assert_eq!(now.objects.len(), left.objects.len());
        for (a, b) in now.objects.iter().zip(&left.objects) {
            assert!(a.shares_with(b) && a.transform == b.transform);
        }
        assert!(s.handwriter.busy().is_none());
    }
    (s, id, r)
}

#[test]
fn the_lock_is_free_while_it_writes() {
    let d = dirs();
    let (mut s, _) = with_pen(&d);
    let id = make(&mut s, &["old words"]);
    let other = common::import_svg(&mut s, "O", common::LETTER_O);
    let (s, gate) = gated(s);
    let job = agent(
        &s,
        "object.set_handwriting",
        json!({ "id": id, "lines": ["new words"] }),
    );
    gate.wait();
    let steps = {
        let mut s = s.try_lock().expect("the lock is free");
        assert_eq!(s.handwriter.busy(), Some(Origin::Agent));
        run(
            &mut s,
            "object.move",
            json!({ "ids": [other], "dx_mm": 5.0 }),
        );
        undo_len(&s)
    };
    let path = d.out.path().join("card.flatcraft");
    save_unlocked(&s, json!({ "path": path }), Origin::User).unwrap();
    assert!(!job.is_finished());
    gate.go();
    let r = job.join().unwrap().unwrap();
    assert_eq!(r["written"], json!([1]));
    {
        let s = s.lock().unwrap();
        assert_eq!(words(&s, id), "new words");
        assert_eq!(undo_len(&s), steps + 1);
        assert!(s.doc().dirty, "the file has the old words");
        assert!(s.handwriter.busy().is_none());
    }
    let d2 = dirs();
    let mut saved = session(&d2);
    run(&mut saved, "project.open", json!({ "path": path }));
    assert_eq!(words(&saved, id), "old words");
}

#[test]
fn a_deleted_object_stays_deleted() {
    let d = dirs();
    let (s, _, r) = meanwhile(&d, |s, id| {
        run(s, "object.delete", json!({ "ids": [id] }));
    });
    assert_eq!(r, Err(CommandError::Refused(hand::GONE.into())));
    assert!(s.lock().unwrap().doc().document.objects.is_empty());
}

#[test]
fn a_deleted_object_ends_the_work_between_lines() {
    let d = dirs();
    let (mut s, _) = with_pen(&d);
    let id = make(&mut s, &["one"]);
    let (s, gate) = gated(s);
    let job = agent(
        &s,
        "object.set_handwriting",
        json!({ "id": id, "lines": ["two", "three"] }),
    );
    assert_eq!(gate.wait(), "two");
    run(
        &mut s.lock().unwrap(),
        "object.delete",
        json!({ "ids": [id] }),
    );
    gate.go();
    // The second line is never started.
    let r = job.join().unwrap();
    assert_eq!(r, Err(CommandError::Refused(hand::GONE.into())));
    assert!(gate.entered.try_recv().is_err());
}

#[test]
fn changed_words_win() {
    let changed = Err(CommandError::Refused(hand::CHANGED.into()));
    let d = dirs();
    let (s, id, r) = meanwhile(&d, |s, id| {
        // A line taken out needs no pen, so another agent can do it.
        run(
            s,
            "object.set_handwriting",
            json!({ "id": id, "lines": ["Liebe Marta,"] }),
        );
    });
    assert_eq!(r, changed);
    assert_eq!(words(&s.lock().unwrap(), id), "Liebe Marta,");
    // The neatness, the notes on lines, and an object that is no
    // handwriting any more.
    type Edit = fn(&mut Object);
    let edits: [Edit; 3] = [
        |o| o.handwriting.as_mut().unwrap().neatness = 0.1,
        |o| o.handwriting.as_mut().unwrap().lines[0].hard_to_read = true,
        |o| o.handwriting = None,
    ];
    for edit in edits {
        let d = dirs();
        let (_, _, r) = meanwhile(&d, |s, id| {
            edit(s.doc_mut().document.get_mut(ObjectId(id)).unwrap());
        });
        assert_eq!(r, changed);
    }
}

#[test]
fn an_undo_meanwhile_wins() {
    let d = dirs();
    let (mut s, _) = with_pen(&d);
    let id = make(&mut s, &["first"]);
    run(
        &mut s,
        "object.set_handwriting",
        json!({ "id": id, "lines": ["second"] }),
    );
    let (s, gate) = gated(s);
    let ask = json!({ "id": id, "lines": ["third"] });
    // Back to the words before.
    let job = agent(&s, "object.set_handwriting", ask.clone());
    gate.wait();
    run(&mut s.lock().unwrap(), "edit.undo", json!({}));
    gate.go();
    let r = job.join().unwrap();
    assert_eq!(r, Err(CommandError::Refused(hand::CHANGED.into())));
    assert_eq!(words(&s.lock().unwrap(), id), "first");
    assert!(s.lock().unwrap().doc().undo.can_redo());
    // Back to before it was made.
    let job = agent(&s, "object.set_handwriting", ask);
    gate.wait();
    run(&mut s.lock().unwrap(), "edit.undo", json!({}));
    gate.go();
    let r = job.join().unwrap();
    assert_eq!(r, Err(CommandError::Refused(hand::GONE.into())));
    assert!(s.lock().unwrap().doc().document.objects.is_empty());
}

#[test]
fn an_undo_of_another_try_wins() {
    let d = dirs();
    let (mut s, _) = with_pen(&d);
    let id = make(&mut s, &["one"]);
    let first = lines_of(&s, id);
    let again = json!({ "id": id, "again": true });
    run(&mut s, "object.set_handwriting", again.clone());
    assert!(!same(&lines_of(&s, id)[0], &first[0]));
    let (s, gate) = gated(s);
    let job = agent(&s, "object.set_handwriting", again);
    gate.wait();
    // The words are the same, the strokes are those of before.
    run(&mut s.lock().unwrap(), "edit.undo", json!({}));
    gate.go();
    let r = job.join().unwrap();
    assert_eq!(r, Err(CommandError::Refused(hand::CHANGED.into())));
    let s = s.lock().unwrap();
    assert!(same(&lines_of(&s, id)[0], &first[0]));
    assert!(s.doc().undo.can_redo());
}

#[test]
fn a_very_small_size_meanwhile_is_fine() {
    let d = dirs();
    let (_, _, r) = meanwhile(&d, |s, id| {
        for params in [
            json!({ "id": id, "size_mm": 1.0, "align": "centre" }),
            json!({ "id": id, "line_spacing": 3.0 }),
        ] {
            run(s, "object.set_handwriting", params);
        }
        run(s, "object.scale", json!({ "ids": [id], "factor": 0.3 }));
        let align = json!({ "id": id, "align": "right" });
        run(s, "object.set_handwriting", align);
    });
    assert_eq!(r.unwrap()["written"], json!([2]));
}

#[test]
fn moved_and_resized_meanwhile_is_fine() {
    let d = dirs();
    let mut placed = None;
    let (s, id, r) = meanwhile(&d, |s, id| {
        run(
            s,
            "object.move",
            json!({ "ids": [id], "dx_mm": 40.0, "dy_mm": 30.0 }),
        );
        run(s, "object.rotate", json!({ "ids": [id], "degrees": 30.0 }));
        run(s, "object.scale", json!({ "ids": [id], "factor": 2.0 }));
        run(
            s,
            "object.set_handwriting",
            json!({ "id": id, "align": "right" }),
        );
        let o = obj(s, id);
        placed = Some((size_now(o), start(o), on_the_mat(s, id)));
    });
    assert_eq!(r.unwrap()["written"], json!([2]));
    let s = s.lock().unwrap();
    let o = obj(&s, id);
    let (size, from, lines) = placed.unwrap();
    assert_eq!(size_now(o), size);
    assert!(start(o).distance(from) < UNMOVED);
    unmoved(&on_the_mat(&s, id)[0], &lines[0]);
    assert_eq!(o.transform.rotation_deg, 30.0);
    assert_eq!(words(&s, id), "Liebe Marta,\nbis bald");
    // What the ask left out is as the other command set it.
    assert_eq!(o.handwriting.as_ref().unwrap().align, Align::Right);
}

#[test]
fn a_closed_document_gets_nothing() {
    let d = dirs();
    let (mut s, _) = with_pen(&d);
    make(&mut s, &["other tab"]);
    let other = s.doc().id();
    run(&mut s, "document.new", json!({}));
    let id = make(&mut s, &["one"]);
    let mine = s.doc().id();
    let (s, gate) = gated(s);
    for (command, params) in [
        (
            "object.set_handwriting",
            json!({ "id": id, "lines": ["two", "three"] }),
        ),
        (
            "object.handwriting",
            json!({ "lines": ["two"], "at": { "x": 50.0, "y": 60.0 } }),
        ),
    ] {
        let doc_id = s.lock().unwrap().doc().id();
        assert_ne!(doc_id, other);
        let job = agent(&s, command, params);
        gate.wait();
        {
            let mut s = s.lock().unwrap();
            let close = json!({ "doc_id": doc_id, "discard_changes": true });
            run(&mut s, "document.close", close);
        }
        gate.go();
        let r = job.join().unwrap();
        assert_eq!(r, Err(CommandError::Refused(hand::CLOSED.into())));
        let mut s = s.lock().unwrap();
        assert_eq!(s.docs.len(), 1);
        assert_eq!(s.doc().id(), other);
        assert_eq!(s.doc().document.objects.len(), 1);
        assert_eq!(s.doc().document.objects[0].name, "other tab");
        assert_eq!(undo_len(&s), 1);
        run(&mut s, "document.new", json!({}));
    }
    assert!(s.lock().unwrap().doc_index(mine).is_err());
}

#[test]
fn another_tab_stays_the_active_one() {
    let d = dirs();
    let (mut s, _) = with_pen(&d);
    let id = make(&mut s, &["one"]);
    let mine = s.doc().id();
    let (s, gate) = gated(s);
    let job = agent(
        &s,
        "object.set_handwriting",
        json!({ "id": id, "lines": ["two"] }),
    );
    gate.wait();
    run(&mut s.lock().unwrap(), "document.new", json!({}));
    gate.go();
    job.join().unwrap().unwrap();
    let s = s.lock().unwrap();
    assert_ne!(s.doc().id(), mine);
    assert!(s.doc().document.objects.is_empty());
    let mine = &s.docs[s.doc_index(mine).unwrap()];
    let o = mine.document.get(ObjectId(id)).unwrap();
    assert_eq!(o.handwriting.as_ref().unwrap().words(), "two");
    assert!(mine.dirty);
}

#[test]
fn an_open_keeps_an_untouched_project_somebody_writes_in() {
    let d = dirs();
    let (mut s, _) = with_pen(&d);
    let path = d.out.path().join("a.flatcraft");
    run(&mut s, "project.save", json!({ "path": path }));
    let saved = s.doc().id();
    run(&mut s, "document.new", json!({}));
    let mine = s.doc().id();
    run(&mut s, "document.close", json!({ "doc_id": saved }));
    let (s, gate) = gated(s);
    let ask = json!({ "lines": ["two"], "at": { "x": 5.0, "y": 60.0 } });
    let job = agent(&s, "object.handwriting", ask);
    gate.wait();
    assert!(!s.lock().unwrap().may_be_replaced());
    run(
        &mut s.lock().unwrap(),
        "project.open",
        json!({ "path": path }),
    );
    gate.go();
    job.join().unwrap().unwrap();
    let mut s = s.lock().unwrap();
    let i = s.doc_index(mine).unwrap();
    assert_eq!(s.docs[i].document.objects.len(), 1);
    // Words that wait in the window count too, and only for their project.
    run(&mut s, "document.new", json!({}));
    let fresh = s.doc().id();
    assert!(s.may_be_replaced());
    s.unwritten = [mine].into();
    assert!(s.may_be_replaced());
    s.unwritten = [fresh].into();
    assert!(!s.may_be_replaced());
}

#[test]
fn one_at_a_time() {
    let d = dirs();
    let (mut s, _) = with_pen(&d);
    let id = make(&mut s, &["one"]);
    let (s, gate) = gated(s);
    let job = agent(
        &s,
        "object.set_handwriting",
        json!({ "id": id, "again": true }),
    );
    gate.wait();
    let ask = json!({ "lines": ["two"], "at": { "x": 5.0, "y": 60.0 } });
    let new = |s: &Shared| unlocked::execute(s, "object.handwriting", ask.clone(), Origin::Agent);
    assert_eq!(new(&s), Err(CommandError::Refused(hand::BUSY_AGENT.into())));
    // Words that cannot be written are named first.
    let wrong = json!({ "lines": [""], "at": { "x": 5.0, "y": 60.0 } });
    let e = unlocked::execute(&s, "object.handwriting", wrong, Origin::Agent);
    assert_eq!(e, Err(CommandError::InvalidParams(hand::EMPTY.into())));
    gate.go();
    job.join().unwrap().unwrap();

    // The window writes.
    let handwriter = s.lock().unwrap().handwriter.clone();
    let turn = handwriter.take(Origin::User).unwrap();
    assert_eq!(handwriter.busy(), Some(Origin::User));
    assert_eq!(
        new(&s),
        Err(CommandError::Refused(hand::BUSY_WINDOW.into()))
    );
    drop(turn);
    assert_eq!(handwriter.busy(), None);
}

#[test]
fn a_pen_that_breaks_leaves_everything_free() {
    let d = dirs();
    let (mut s, _) = with_pen(&d);
    let id = make(&mut s, &["one"]);
    let writer: LineWriter = Arc::new(|words, _, _, _| {
        assert_ne!(words, "boom", "test: the pen breaks");
        Ok(scribble(words, 7))
    });
    give(&mut s, "breaks", writer);
    let s = Arc::new(Mutex::new(s));
    let write = |line: &str| {
        let params = json!({ "id": id, "lines": [line] });
        unlocked::execute(&s, "object.set_handwriting", params, Origin::Agent)
    };
    let e = write("boom").unwrap_err();
    assert!(e.to_string().contains("internal error"), "{e}");
    assert!(!s.is_poisoned());
    assert!(s.lock().unwrap().handwriter.busy().is_none());
    assert_eq!(words(&s.lock().unwrap(), id), "one");
    write("two").unwrap();
    assert_eq!(words(&s.lock().unwrap(), id), "two");
}

// ------------------------------------------------- the three steps

#[test]
fn stop_reaches_the_line_at_work() {
    let d = dirs();
    let (mut s, _) = with_pen(&d);
    let id = make(&mut s, &["one"]);
    let (s, gate) = gated(s);
    let (job, turn) = {
        let s = s.lock().unwrap();
        let ask = Ask {
            lines: Some(["one", "", "two", "three"].map(String::from).to_vec()),
            ..change(id)
        };
        let job = hand::begin(&s, s.doc().id(), ask).unwrap();
        (job, s.handwriter.take(Origin::User).unwrap())
    };
    assert_eq!(job.new_lines(), [2, 3]);
    assert_eq!(job.lines(), ["one", "", "two", "three"]);
    assert_eq!(job.size_mm(), None);
    let pace = turn.pace();
    assert_eq!((pace.line(), pace.progress()), (0, 0.0));
    let shown = Mutex::new(Vec::new());
    let r = std::thread::scope(|t| {
        let writing = t.spawn(|| {
            let on = |i: usize, s: &Strokes| shown.lock().unwrap().push((i, s.paths.len()));
            hand::write(&job, Some(&turn), &on, &|| Ok(()))
        });
        assert_eq!(gate.wait(), "two");
        // The kept line is shown before anything is written.
        assert_eq!(*shown.lock().unwrap(), [(0, 3)]);
        assert_eq!((pace.line(), pace.progress()), (3, 0.0));
        gate.go();
        assert_eq!(gate.wait(), "three");
        assert_eq!(*shown.lock().unwrap(), [(0, 3), (2, 3)]);
        assert_eq!((pace.line(), pace.progress()), (4, 0.5));
        pace.stop();
        assert!(pace.is_stopped());
        gate.go();
        writing.join().unwrap()
    });
    assert_eq!(r.err(), Some(CommandError::Refused(hand::STOPPED.into())));
    assert_eq!(shown.lock().unwrap().len(), 2);
    // Stopped before it starts, it does not start.
    let r = hand::write(&job, Some(&turn), &|_, _| (), &|| Ok(()));
    assert_eq!(r.err(), Some(CommandError::Refused(hand::STOPPED.into())));
    assert!(gate.entered.try_recv().is_err());
    assert_eq!(words(&s.lock().unwrap(), id), "one");
}

#[test]
fn a_stop_while_the_last_line_ends_counts() {
    let d = dirs();
    let (mut s, _) = with_pen(&d);
    let id = make(&mut s, &["one"]);
    let pace = Arc::new(Pace::new());
    let stops = pace.clone();
    let writer: LineWriter = Arc::new(move |words, _, _, _| {
        // Too late for the pen: it was done already.
        stops.stop();
        Ok(scribble(words, 1))
    });
    give(&mut s, "late", writer);
    let ask = Ask {
        again: true,
        ..change(id)
    };
    let job = hand::begin(&s, s.doc().id(), ask).unwrap();
    let turn = s.handwriter.take_with(Origin::User, pace).unwrap();
    let shown = Mutex::new(Vec::new());
    let on = |i: usize, _: &Strokes| shown.lock().unwrap().push(i);
    let r = hand::write(&job, Some(&turn), &on, &|| Ok(()));
    assert_eq!(r.err(), Some(CommandError::Refused(hand::STOPPED.into())));
    assert!(shown.lock().unwrap().is_empty());
}

#[test]
fn a_stop_before_it_is_stored_counts() {
    let d = dirs();
    let (mut s, _) = with_pen(&d);
    let id = make(&mut s, &["one"]);
    let steps = undo_len(&s);
    let ask = Ask {
        lines: Some(vec!["two".into()]),
        ..change(id)
    };
    let job = hand::begin(&s, s.doc().id(), ask).unwrap();
    let turn = s.handwriter.take(Origin::User).unwrap();
    let written = hand::write(&job, Some(&turn), &|_, _| (), &|| Ok(())).unwrap();
    turn.pace().stop();
    let r = hand::store(&mut s, job, written, Origin::User);
    assert_eq!(r, Err(CommandError::Refused(hand::STOPPED.into())));
    assert_eq!(words(&s, id), "one");
    assert_eq!(undo_len(&s), steps);
}

/// There is no old writing that could stay.
#[test]
fn a_stopped_first_writing_says_that_nothing_was_written() {
    let d = dirs();
    let (s, _) = with_pen(&d);
    let (s, gate) = gated(s);
    let handwriter = s.lock().unwrap().handwriter.clone();
    let ask = json!({ "lines": ["one"], "at": { "x": 20.0, "y": 60.0 } });
    let job = agent(&s, "object.handwriting", ask);
    assert_eq!(gate.wait(), "one");
    handwriter.at_work().expect("an agent writes").1.stop();
    gate.go();
    let why = "Stopped. Nothing was written.";
    assert_eq!(
        job.join().unwrap(),
        Err(CommandError::Refused(why.into())),
        "while it writes"
    );

    // Stopped after the last line, before it is stored.
    let mut s = s.lock().unwrap();
    let writer: LineWriter = Arc::new(|words, _, _, _| Ok(scribble(words, 1)));
    give(&mut s, "pen", writer);
    let ask = Ask {
        lines: Some(vec!["one".into()]),
        ..Ask::new(Target::New { at: [20.0, 60.0] })
    };
    let job = hand::begin(&s, s.doc().id(), ask).unwrap();
    let turn = s.handwriter.take(Origin::User).unwrap();
    let written = hand::write(&job, Some(&turn), &|_, _| (), &|| Ok(())).unwrap();
    turn.pace().stop();
    let r = hand::store(&mut s, job, written, Origin::User);
    assert_eq!(r, Err(CommandError::Refused(why.into())));
    assert!(s.doc().document.objects.is_empty());
}

#[test]
fn the_window_can_stop_an_agent() {
    let d = dirs();
    let (mut s, _) = with_pen(&d);
    let id = make(&mut s, &["one"]);
    let (s, gate) = gated(s);
    let handwriter = s.lock().unwrap().handwriter.clone();
    assert!(handwriter.at_work().is_none());
    let steps = undo_len(&s.lock().unwrap());
    let ask = json!({ "id": id, "lines": ["two", "three"] });
    let job = agent(&s, "object.set_handwriting", ask);
    assert_eq!(gate.wait(), "two");
    gate.go();
    assert_eq!(gate.wait(), "three");
    let (who, pace) = handwriter.at_work().expect("an agent writes");
    assert_eq!(who, Origin::Agent);
    assert_eq!((pace.line(), pace.progress()), (2, 0.5));
    pace.stop();
    gate.go();
    let r = job.join().unwrap();
    assert_eq!(r, Err(CommandError::Refused(hand::STOPPED.into())));
    assert!(handwriter.at_work().is_none());
    let s = s.lock().unwrap();
    assert_eq!(words(&s, id), "one");
    assert_eq!(undo_len(&s), steps);
}

#[test]
fn every_line_gets_a_seed_and_the_neatness() {
    let d = dirs();
    let mut s = session(&d);
    let seen = Arc::new(Mutex::new(Vec::new()));
    let noted = seen.clone();
    let writer: LineWriter = Arc::new(move |words, neatness, seed, _| {
        noted.lock().unwrap().push((neatness, seed));
        Ok(scribble(words, 1))
    });
    give(&mut s, "seeds", writer);
    let at = json!({ "x": 50.0, "y": 60.0 });
    for _ in 0..2 {
        run(
            &mut s,
            "object.handwriting",
            json!({ "lines": ["one", "one"], "at": at, "neatness": 0.25 }),
        );
    }
    let mut seen = seen.lock().unwrap().clone();
    assert!(seen.iter().all(|s| s.0 == 0.25));
    seen.sort_by_key(|s| s.1);
    seen.dedup_by_key(|s| s.1);
    assert_eq!(seen.len(), 4, "{seen:?}");
}

// ------------------------------------------------- the model

/// A model of random numbers from Gargot's own tests (MPL-2.0, like
/// FlatCraft). It holds nothing of Ductus.
fn tiny() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/tiny.fchw")
}

fn from_file(s: &mut Session, path: PathBuf) {
    s.handwriter = Arc::new(Handwriter::from_file(path));
}

#[test]
fn without_a_model() {
    let d = dirs();
    let (mut s, _) = with_pen(&d);
    let id = make(&mut s, &["one"]);
    let was = s.doc().document.clone();
    let cut_off = d.out.path().join("cut-off.fchw");
    let bytes = std::fs::read(tiny()).unwrap();
    std::fs::write(&cut_off, &bytes[..bytes.len() / 2]).unwrap();
    let nowhere = d.out.path().join("nowhere.fchw");

    assert_eq!(Handwriter::none().ready(), Ready::Missing);
    assert_eq!(
        Handwriter::from_file(nowhere.clone()).ready(),
        Ready::Missing
    );
    assert_eq!(
        Handwriter::from_file(cut_off.clone()).ready(),
        Ready::NotLoaded
    );
    let none = Arc::new(Handwriter::none());
    let missing = Arc::new(Handwriter::from_file(nowhere));
    let broken = Arc::new(Handwriter::from_file(cut_off.clone()));
    for (writer, why) in [
        (none, hand::MISSING),
        (missing, hand::MISSING),
        (broken.clone(), hand::BROKEN),
    ] {
        s.handwriter = writer;
        for (command, params) in [
            (
                "object.handwriting",
                json!({ "lines": ["two"], "at": { "x": 50.0, "y": 60.0 } }),
            ),
            (
                "object.set_handwriting",
                json!({ "id": id, "lines": ["two"] }),
            ),
        ] {
            assert_eq!(fails(&mut s, command, params), why);
            assert_eq!(s.doc().document.objects.len(), 1);
            assert!(obj(&s, id).shares_with(&was.objects[0]));
        }
        assert!(s.handwriter.busy().is_none());
    }
    assert!(matches!(broken.ready(), Ready::Broken(_)));
    // An old one still takes a size.
    let r = run(
        &mut s,
        "object.set_handwriting",
        json!({ "id": id, "size_mm": 20.0 }),
    );
    assert_eq!(r["size_mm"], 20.0);
    // The file came back: no restart is needed.
    std::fs::write(&cut_off, &bytes).unwrap();
    let r = run(
        &mut s,
        "object.set_handwriting",
        json!({ "id": id, "lines": ["abc"] }),
    );
    assert_eq!(r["written"], json!([1]));
}

#[test]
fn the_kept_lines_show_before_the_model_loads() {
    let d = dirs();
    let (mut s, _) = with_pen(&d);
    let id = make(&mut s, &["one"]);
    s.handwriter = Arc::new(Handwriter::none());
    let ask = Ask {
        lines: Some(vec!["one".into(), "two".into()]),
        ..change(id)
    };
    let job = hand::begin(&s, s.doc().id(), ask).unwrap();
    let turn = s.handwriter.take(Origin::User).unwrap();
    let shown = Mutex::new(Vec::new());
    let on = |i: usize, _: &Strokes| shown.lock().unwrap().push(i);
    let r = hand::write(&job, Some(&turn), &on, &|| Ok(()));
    assert_eq!(r.err(), Some(CommandError::Refused(hand::MISSING.into())));
    assert_eq!(*shown.lock().unwrap(), [0]);
}

#[test]
fn the_tiny_model_writes() {
    let d = dirs();
    let mut s = session(&d);
    from_file(&mut s, tiny());
    assert_eq!(s.handwriter.ready(), Ready::NotLoaded);
    let id = make(&mut s, &["abc", "", "cab."]);
    let model = gargot::Model::from_bytes(&std::fs::read(tiny()).unwrap()).unwrap();
    let name = model.name().to_owned();
    assert_eq!(
        s.handwriter.ready(),
        Ready::Yes {
            model: name.clone()
        }
    );
    assert_eq!(models(&s, id), [name.clone(), String::new(), name]);
    let lines = lines_of(&s, id);
    assert!(!lines[0].paths.is_empty() && !lines[2].paths.is_empty());
    let Source::Svg { name, .. } = &obj(&s, id).source else {
        panic!("no SVG");
    };
    assert_eq!(name, hand::SOURCE_NAME);
    // It knows a few letters only, which it says before it writes.
    let steps = undo_len(&s);
    assert_eq!(
        fails(
            &mut s,
            "object.set_handwriting",
            json!({ "id": id, "lines": ["abxy"] })
        ),
        "These characters cannot be written by hand yet: x y"
    );
    assert_eq!(undo_len(&s), steps);
}

// ------------------------------------------------- new words keep the size

/// Changes the words of `id`.
fn change_words(s: &mut Session, id: u64, lines: &[&str]) -> Value {
    let params = json!({ "id": id, "lines": lines });
    run(s, "object.set_handwriting", params)
}

/// The starting point on the mat.
fn start(o: &Object) -> Point {
    let [x, y] = o.handwriting.as_ref().unwrap().baseline;
    o.transform.affine(o.local_bounds) * Point::new(x, y)
}

/// The points of each line on the mat.
fn on_the_mat(s: &Session, id: u64) -> Vec<Vec<Point>> {
    let o = obj(s, id);
    let a = o.transform.affine(o.local_bounds);
    let mut paths = o.geometry.iter();
    let lines = o.handwriting.as_ref().unwrap().lines.iter();
    lines
        .map(|l| {
            let of_line = paths.by_ref().take(l.strokes);
            let points = of_line
                .flat_map(|c| c.path.elements())
                .filter_map(|e| match e {
                    PathEl::MoveTo(p) | PathEl::LineTo(p) => Some(a * *p),
                    _ => None,
                });
            points.collect()
        })
        .collect()
}

/// The left and the right edge of one line.
fn edges(line: &[Point]) -> (f64, f64) {
    let xs = || line.iter().map(|p| p.x);
    (
        xs().fold(f64::INFINITY, f64::min),
        xs().fold(f64::NEG_INFINITY, f64::max),
    )
}

/// A thousandth of what the machine can do: 20 steps are 1 mm.
const UNMOVED: f64 = 5e-5;

#[track_caller]
fn unmoved(a: &[Point], b: &[Point]) {
    assert_eq!(a.len(), b.len());
    assert!(!a.is_empty());
    let far = a.iter().zip(b).map(|(a, b)| a.distance(*b));
    let far = far.fold(0.0, f64::max);
    assert!(far < UNMOVED, "a point moved by {far} mm");
}

#[test]
fn new_words_keep_the_size() {
    let d = dirs();
    let (mut s, _) = with_pen(&d);
    let id = make(&mut s, &["1"]);
    let was = obj(&s, id).clone();
    let steps = undo_len(&s);
    let r = change_words(&mut s, id, &["Congratulations"]);
    assert_eq!(r["size_mm"], 8.0);
    let o = obj(&s, id);
    assert_eq!(o.handwriting.as_ref().unwrap().size_mm, 8.0);
    assert!(start(o).distance(Point::new(50.0, 60.0)) < UNMOVED);
    let (left, right) = edges(&on_the_mat(&s, id)[0]);
    near(left, 50.0, UNMOVED);
    // 14 letters further, each 0.7 letter heights, and the last one.
    near(right, 50.0 + 8.0 * (14.0 * 0.7 + 0.5), 1e-4);
    // The box is that of the writing.
    near(o.frame.width(), o.local_bounds.width(), 1e-4);
    near(o.frame.height(), o.local_bounds.height(), 1e-4);
    assert_eq!(undo_len(&s), steps + 1);
    // The same once more is no change.
    let (long, steps) = (o.clone(), undo_len(&s));
    change_words(&mut s, id, &["Congratulations"]);
    assert_eq!(undo_len(&s), steps);
    assert_eq!(obj(&s, id).transform, long.transform);
    assert!(obj(&s, id).shares_with(&long));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(obj(&s, id).transform, was.transform);
    assert_eq!(words(&s, id), "1");
}

#[test]
fn a_third_line_moves_none_of_the_others() {
    for align in ["left", "centre", "right"] {
        let d = dirs();
        let (mut s, _) = with_pen(&d);
        let id = make(&mut s, &["Liebe Marta", "alles Gute"]);
        run(
            &mut s,
            "object.set_handwriting",
            json!({ "id": id, "align": align }),
        );
        let was = on_the_mat(&s, id);
        let box_of = |s: &Session| obj(s, id).frame.size();
        let two = box_of(&s);
        change_words(
            &mut s,
            id,
            &["Liebe Marta", "alles Gute", "bis bald und auf Wiedersehen"],
        );
        let now = on_the_mat(&s, id);
        unmoved(&now[0], &was[0]);
        unmoved(&now[1], &was[1]);
        let three = box_of(&s);
        assert!(three.width > two.width && three.height > two.height);
        // Fewer words: the box shrinks, the first line stays.
        change_words(&mut s, id, &["Liebe Marta"]);
        unmoved(&on_the_mat(&s, id)[0], &was[0]);
        assert!(box_of(&s).height < two.height, "{align}");
    }
}

#[test]
fn a_resized_one_keeps_its_letters() {
    let d = dirs();
    let (mut s, _) = with_pen(&d);
    let id = make(&mut s, &["Liebe Marta"]);
    // To 12 mm, and to a size that is no round number.
    for (factor, size, shown) in [(1.5, 12.0, 12.0), (0.84, 10.08, 10.1)] {
        let scale = json!({ "ids": [id], "factor": factor });
        run(&mut s, "object.scale", scale);
        let (was, from) = (on_the_mat(&s, id), start(obj(&s, id)));
        let r = change_words(&mut s, id, &["Liebe Marta", &format!("mit {size}")]);
        assert_eq!(r["size_mm"], shown);
        unmoved(&on_the_mat(&s, id)[0], &was[0]);
        let o = obj(&s, id);
        near(o.handwriting.as_ref().unwrap().size_mm, size, 1e-9);
        assert_eq!((o.transform.scale_x, o.transform.scale_y), (1.0, 1.0));
        assert!(start(o).distance(from) < UNMOVED);
    }
}

#[test]
fn a_stretched_one_is_written_undistorted() {
    let d = dirs();
    let (mut s, _) = with_pen(&d);
    let id = make(&mut s, &["Anna"]);
    let was = obj(&s, id).clone();
    let (left, right) = edges(&on_the_mat(&s, id)[0]);
    let size = was.local_bounds.size();
    run(
        &mut s,
        "object.scale",
        json!({ "ids": [id], "width_mm": 3.0 * size.width, "height_mm": 1.5 * size.height, "keep_aspect": false }),
    );
    let from = start(obj(&s, id));
    let r = change_words(&mut s, id, &["Anna", "Marta"]);
    assert_eq!(r["size_mm"], 12.0, "the height decides");
    let o = obj(&s, id);
    assert_eq!((o.transform.scale_x, o.transform.scale_y), (1.0, 1.0));
    assert!(start(o).distance(from) < UNMOVED);
    let now = edges(&on_the_mat(&s, id)[0]);
    near(now.1 - now.0, 1.5 * (right - left), 1e-3);
}

#[test]
fn each_align_keeps_its_edge() {
    let d = dirs();
    let (mut s, _) = with_pen(&d);
    // Where the first line touches the starting point.
    let edge = |s: &Session, id: u64, align: &str| {
        let (left, right) = edges(&on_the_mat(s, id)[0]);
        match align {
            "left" => left,
            "centre" => (left + right) / 2.0,
            _ => right,
        }
    };
    for align in ["left", "centre", "right"] {
        let id = make(&mut s, &["Anna", "Marta"]);
        // Only another Align: the starting point stays, the lines move.
        let params = json!({ "id": id, "align": align });
        run(&mut s, "object.set_handwriting", params);
        near(edge(&s, id, align), 50.0, 1e-4);
        near(start(obj(&s, id)).y, 60.0, 1e-4);
        for lines in [&["Congratulations", "Marta"][..], &["x"], &["", "Nuria"]] {
            change_words(&mut s, id, lines);
            assert!(start(obj(&s, id)).distance(Point::new(50.0, 60.0)) < UNMOVED);
            if !lines[0].is_empty() {
                near(edge(&s, id, align), 50.0, 1e-4);
            }
        }
    }
}

#[test]
fn copies_each_keep_their_own_start() {
    let d = dirs();
    let (mut s, _) = with_pen(&d);
    let a = make(&mut s, &["Anna", "Marta"]);
    run(
        &mut s,
        "object.copies",
        json!({ "id": a, "count": 1, "linked": true }),
    );
    let b = s.doc().document.objects.last().unwrap().id.0;
    // Turned, mirrored and larger.
    run(
        &mut s,
        "object.rotate",
        json!({ "ids": [b], "degrees": 30.0 }),
    );
    let mirror = json!({ "ids": [b], "axis": "horizontal" });
    run(&mut s, "object.mirror", mirror);
    let larger = json!({ "ids": [b], "factor": 1.5 });
    run(&mut s, "object.scale", larger);
    assert_eq!(size_now(obj(&s, b)), 12.0);
    let was = [a, b].map(|id| {
        (
            obj(&s, id).transform,
            start(obj(&s, id)),
            on_the_mat(&s, id),
        )
    });
    assert!(was[1].0.mirror && was[0].1.distance(was[1].1) > 1.0);
    let steps = undo_len(&s);
    change_words(&mut s, b, &["Anna", "Marta", "Congratulations"]);
    assert_eq!(undo_len(&s), steps + 1);
    for (id, (transform, from, lines)) in [a, b].into_iter().zip(&was) {
        let o = obj(&s, id);
        assert!(start(o).distance(*from) < UNMOVED);
        assert_eq!(o.transform.rotation_deg, transform.rotation_deg);
        assert_eq!(o.transform.mirror, transform.mirror);
        let now = on_the_mat(&s, id);
        unmoved(&now[0], &lines[0]);
        unmoved(&now[1], &lines[1]);
    }
    run(&mut s, "edit.undo", json!({}));
    for (id, (transform, _, _)) in [a, b].into_iter().zip(&was) {
        assert_eq!(obj(&s, id).transform, *transform);
    }
}

#[test]
fn a_kept_line_does_not_drift() {
    let d = dirs();
    let (mut s, calls) = with_pen(&d);
    let id = make(&mut s, &["Liebe Marta", "x"]);
    run(
        &mut s,
        "object.scale",
        json!({ "ids": [id], "factor": 1.26 }),
    );
    run(
        &mut s,
        "object.rotate",
        json!({ "ids": [id], "degrees": 17.0 }),
    );
    let was = on_the_mat(&s, id);
    let from = start(obj(&s, id));
    let names = ["a", "Hanna", "Annabel und Marta", ""];
    taken(&calls);
    for i in 0..20 {
        let below = format!("{} {i}", names[i % 4]);
        change_words(&mut s, id, &["Liebe Marta", &below]);
        unmoved(&on_the_mat(&s, id)[0], &was[0]);
    }
    assert_eq!(taken(&calls).len(), 20, "the first line was never written");
    let to = start(obj(&s, id));
    assert!(to.distance(from) < 1e-9, "{to:?} is not {from:?}");
    assert_eq!(size_now(obj(&s, id)), 10.1);
}

/// Written before the words kept their size: the page is larger than its
/// ink, which stands at its right.
#[test]
fn a_project_with_a_kept_box_still_loads() {
    let d = dirs();
    let (mut s, _) = with_pen(&d);
    let file =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/handwriting-kept-box.flatcraft");
    let path = d.out.path().join("old.flatcraft");
    std::fs::copy(file, &path).unwrap();
    run(&mut s, "project.open", json!({ "path": path }));
    let o = s.doc().document.objects[0].clone();
    let id = o.id.0;
    assert_eq!(words(&s, id), "hi");
    assert!(o.frame.width() > 2.0 * o.local_bounds.width());
    let (was, from, size) = (on_the_mat(&s, id), start(&o), size_now(&o));
    let r = change_words(&mut s, id, &["hi", "Marta"]);
    assert_eq!(r["written"], json!([2]));
    assert_eq!(r["size_mm"], json!(size));
    let new = obj(&s, id);
    assert!(start(new).distance(from) < UNMOVED);
    unmoved(&on_the_mat(&s, id)[0], &was[0]);
    near(new.frame.width(), new.local_bounds.width(), 1e-4);

    // Back to what the old one wrote, and through a file once more.
    run(&mut s, "edit.undo", json!({}));
    let as_it_was = |s: &Session, id: u64| {
        let now = obj(s, id);
        assert_eq!(words(s, id), "hi");
        assert_eq!(now.transform, o.transform);
        assert_eq!(now.frame, o.frame);
        assert_eq!(now.geometry, o.geometry);
        assert_eq!(now.handwriting, o.handwriting);
    };
    as_it_was(&s, id);
    let again = d.out.path().join("again.flatcraft");
    run(&mut s, "project.save", json!({ "path": again }));
    run(&mut s, "project.open", json!({ "path": again }));
    let id = s.doc().document.objects[0].id.0;
    as_it_was(&s, id);
}
