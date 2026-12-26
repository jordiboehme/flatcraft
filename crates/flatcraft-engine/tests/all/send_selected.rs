//! Send selected only: a one-off send of some objects (`job.send` with
//! `ids`) that changes no Skip flag, and a test pattern cut that way left
//! out of the next full send until it is put back.

use crate::common;

use std::collections::BTreeSet;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use common::{dirs, import_svg, run, session};
use flatcraft_core::document::ObjectId;
use flatcraft_core::project::Archive;
use flatcraft_engine::jobs::send::prepared_reply;
use flatcraft_engine::session::{CommandError, Origin, Session};
use flatcraft_engine::unlocked;
use serde_json::{Value, json};

const SQUARE: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="20mm" height="20mm" viewBox="0 0 20 20"><path d="M0 0H20V20H0Z"/></svg>"#;

/// A 20 mm square named `name` with its top-left at `x`, `y`.
fn square_at(s: &mut Session, name: &str, x: f64, y: f64) -> u64 {
    let id = import_svg(s, name, SQUARE);
    run(
        s,
        "object.move",
        json!({ "ids": [id], "x_mm": x, "y_mm": y }),
    );
    id
}

/// A Peel test pattern on a free spot.
fn peel_test(s: &mut Session) -> u64 {
    run(
        s,
        "tools.test_patterns",
        json!({ "preset": "peel_test", "place": "free_spot" }),
    )["id"]
        .as_u64()
        .unwrap()
}

/// The object ids a listing names (`object <id> '<name>', ...`).
fn listed(listing: &Value) -> BTreeSet<u64> {
    listing
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|l| l["note"].as_str())
        .filter_map(|n| n.strip_prefix("object "))
        .filter_map(|n| n.split(' ').next())
        .filter_map(|n| n.parse().ok())
        .collect()
}

/// The object ids the job file a send wrote cuts (its readable listing).
fn sent_ids(reply: &Value) -> BTreeSet<u64> {
    let files = reply["files"]
        .as_array()
        .unwrap_or_else(|| panic!("{reply}"));
    let txt = files
        .iter()
        .filter_map(|f| f.as_str())
        .find(|f| f.ends_with(".txt"))
        .unwrap_or_else(|| panic!("no listing in {reply}"));
    let text = std::fs::read_to_string(txt).unwrap();
    text.lines()
        .filter_map(|l| l.split("object ").nth(1))
        .filter_map(|n| n.split(' ').next())
        .filter_map(|n| n.parse().ok())
        .collect()
}

fn send(s: &mut Session, params: Value) -> Result<Value, CommandError> {
    s.execute("job.send", params, Origin::User)
}

fn cut_alone(s: &Session, id: u64) -> bool {
    s.doc().document.get(ObjectId(id)).unwrap().cut_alone
}

fn cut_flags(s: &Session) -> Vec<(ObjectId, bool)> {
    s.doc()
        .document
        .objects
        .iter()
        .map(|o| (o.id, o.cut_enabled))
        .collect()
}

#[test]
fn only_the_given_objects_are_cut_and_no_flag_changes() {
    let d = dirs();
    let mut s = session(&d);
    let a = square_at(&mut s, "a", 10.0, 10.0);
    let b = square_at(&mut s, "b", 50.0, 10.0);
    let c = square_at(&mut s, "c", 90.0, 10.0);
    run(
        &mut s,
        "object.set_cut",
        json!({ "ids": [c], "cut": false }),
    );
    let flags = cut_flags(&s);
    let can_undo = s.doc().undo.can_undo();
    let dirty = s.doc().dirty;

    let r = send(&mut s, json!({ "ids": [a] })).unwrap();
    assert_eq!(r["state"], "done", "{r}");
    assert_eq!(sent_ids(&r), BTreeSet::from([a]), "{r}");
    assert_eq!(cut_flags(&s), flags, "no Skip flag changed");
    assert_eq!(s.doc().undo.can_undo(), can_undo, "not an undo step");
    assert_eq!(s.doc().dirty, dirty);
    // The full send still cuts a and b.
    let r = send(&mut s, json!({})).unwrap();
    assert_eq!(sent_ids(&r), BTreeSet::from([a, b]));
}

#[test]
fn a_selected_group_sends_its_members() {
    let d = dirs();
    let mut s = session(&d);
    let a = square_at(&mut s, "a", 10.0, 10.0);
    let b = square_at(&mut s, "b", 50.0, 10.0);
    let c = square_at(&mut s, "c", 90.0, 10.0);
    let group = run(&mut s, "object.group", json!({ "ids": [b, c] }))["group_id"]
        .as_u64()
        .unwrap();
    let r = send(&mut s, json!({ "ids": [group] })).unwrap();
    assert_eq!(sent_ids(&r), BTreeSet::from([b, c]), "{r}");
    assert!(s.doc().document.get(ObjectId(a)).is_some());
}

#[test]
fn an_unselected_object_outside_does_not_block_the_selection() {
    let d = dirs();
    let mut s = session(&d);
    let a = square_at(&mut s, "a", -500.0, 10.0);
    let b = square_at(&mut s, "b", 50.0, 10.0);
    let e = send(&mut s, json!({})).unwrap_err();
    assert!(matches!(e, CommandError::Refused(_)), "{e:?}");
    let r = send(&mut s, json!({ "ids": [b] })).unwrap();
    assert_eq!(r["state"], "done", "{r}");
    assert_eq!(sent_ids(&r), BTreeSet::from([b]));
    // The outside one stays where it is, and still blocks the full send.
    assert!(send(&mut s, json!({})).is_err());
    let _ = a;
}

#[test]
fn a_test_cut_alone_is_left_out_of_the_full_send_until_put_back() {
    let d = dirs();
    let mut s = session(&d);
    let a = square_at(&mut s, "a", 150.0, 150.0);
    let p = peel_test(&mut s);
    let can_undo = s.doc().undo.can_undo();
    let revision = s.doc().revision();

    let r = send(&mut s, json!({ "ids": [p] })).unwrap();
    assert_eq!(sent_ids(&r), BTreeSet::from([p]), "{r}");
    assert!(cut_alone(&s, p));
    assert!(!cut_alone(&s, a));
    assert!(s.doc().document.get(ObjectId(p)).unwrap().cut_enabled);
    assert_eq!(s.doc().undo.can_undo(), can_undo, "not an undo step");
    assert!(s.doc().dirty, "a change to save");
    assert!(s.doc().revision() > revision, "views see the change");

    let v = run(&mut s, "job.preview", json!({}));
    assert_eq!(v["ready"], true, "{v}");
    assert_eq!(listed(&v["listing"]), BTreeSet::from([a]), "{v}");
    let warning = "'Test pattern' was cut on its own already, so it is left out. Put it back to cut it again.";
    assert!(
        v["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|w| w == warning),
        "{v}"
    );
    let r = send(&mut s, json!({})).unwrap();
    assert_eq!(sent_ids(&r), BTreeSet::from([a]));

    let back = run(&mut s, "job.put_back", json!({}));
    assert_eq!(back["put_back"], json!([p]), "{back}");
    assert!(!cut_alone(&s, p));
    assert_eq!(s.doc().undo.can_undo(), can_undo, "not an undo step");
    let v = run(&mut s, "job.preview", json!({}));
    assert_eq!(listed(&v["listing"]), BTreeSet::from([a, p]), "{v}");
}

#[test]
fn put_back_with_ids_puts_back_only_those() {
    let d = dirs();
    let mut s = session(&d);
    let p = peel_test(&mut s);
    let q = peel_test(&mut s);
    send(&mut s, json!({ "ids": [p, q] })).unwrap();
    assert!(cut_alone(&s, p) && cut_alone(&s, q));
    let back = run(&mut s, "job.put_back", json!({ "ids": [q] }));
    assert_eq!(back["put_back"], json!([q]), "{back}");
    assert!(cut_alone(&s, p));
    assert!(!cut_alone(&s, q));
    // Nothing left out among the ids: nothing to put back.
    let back = run(&mut s, "job.put_back", json!({ "ids": [q] }));
    assert_eq!(back["put_back"], json!([]), "{back}");
}

#[test]
fn a_selected_test_cut_alone_before_is_cut_again() {
    let d = dirs();
    let mut s = session(&d);
    let p = peel_test(&mut s);
    send(&mut s, json!({ "ids": [p] })).unwrap();
    assert!(cut_alone(&s, p));
    let r = send(&mut s, json!({ "ids": [p] })).unwrap();
    assert_eq!(sent_ids(&r), BTreeSet::from([p]), "{r}");
    assert!(cut_alone(&s, p));
}

#[test]
fn only_the_test_left_out_is_nothing_to_cut_with_a_fix() {
    let d = dirs();
    let mut s = session(&d);
    let p = peel_test(&mut s);
    send(&mut s, json!({ "ids": [p] })).unwrap();
    let v = run(&mut s, "job.preview", json!({}));
    assert_eq!(v["ready"], false, "{v}");
    assert_eq!(v["nothing_to_cut"], true, "{v}");
    let issues = v["issues"].as_array().unwrap();
    let issue = issues
        .iter()
        .find(|i| i["code"] == "cut_alone")
        .unwrap_or_else(|| panic!("{v}"));
    assert_eq!(issue["object_ids"], json!([p]), "{issue}");
    assert_eq!(issue["fixes"][0]["command"], "job.put_back", "{issue}");
    assert_eq!(issue["fixes"][0]["label"], "Put it back", "{issue}");
    assert!(
        issues.iter().all(|i| i["code"] != "skipped"),
        "a test left out is not skipped: {v}"
    );
    // The fix runs as it is and brings the test back.
    let fix = &issue["fixes"][0];
    run(
        &mut s,
        fix["command"].as_str().unwrap(),
        fix["args"].clone(),
    );
    assert_eq!(run(&mut s, "job.preview", json!({}))["ready"], true);
}

#[test]
fn undo_keeps_a_test_left_out() {
    let d = dirs();
    let mut s = session(&d);
    let a = square_at(&mut s, "a", 150.0, 150.0);
    let p = peel_test(&mut s);
    // Undo: the step taken back was recorded before the test was cut.
    run(&mut s, "object.move", json!({ "ids": [a], "dx_mm": 5.0 }));
    send(&mut s, json!({ "ids": [p] })).unwrap();
    assert!(cut_alone(&s, p));
    run(&mut s, "edit.undo", json!({}));
    assert!(cut_alone(&s, p), "undo keeps it left out");
    // Redo: the step was undone while the test was left out.
    run(&mut s, "job.put_back", json!({}));
    run(&mut s, "edit.redo", json!({}));
    assert!(!cut_alone(&s, p), "redo keeps it put back");
    // Redo: the step was undone before the test was cut.
    run(&mut s, "edit.undo", json!({}));
    assert!(!cut_alone(&s, p));
    send(&mut s, json!({ "ids": [p] })).unwrap();
    run(&mut s, "edit.redo", json!({}));
    assert!(cut_alone(&s, p), "redo keeps it left out");
    // Undo: the step was redone while the test was left out.
    run(&mut s, "job.put_back", json!({}));
    run(&mut s, "edit.undo", json!({}));
    assert!(!cut_alone(&s, p), "undo keeps it put back");
}

#[test]
fn a_selected_object_covered_by_an_unselected_one_gets_its_full_outline() {
    let d = dirs();
    let mut s = session(&d);
    let a = square_at(&mut s, "a", 50.0, 50.0);
    // b covers the right half of a, in front of it.
    let b = square_at(&mut s, "b", 60.0, 50.0);
    run(
        &mut s,
        "object.set_cut_options",
        json!({ "ids": [a], "mode": "visible_outline" }),
    );
    // The whole outline of a: what is cut of it with b hidden.
    run(
        &mut s,
        "object.set_visible",
        json!({ "ids": [b], "visible": false }),
    );
    let whole = run(&mut s, "job.preview", json!({}))["cut_mm"]
        .as_f64()
        .unwrap();
    run(
        &mut s,
        "object.set_visible",
        json!({ "ids": [b], "visible": true }),
    );
    let v = run(&mut s, "job.preview", json!({}));
    let both = v["cut_mm"].as_f64().unwrap();
    assert!(both > whole, "{v}");
    assert!(
        both + 1.0 < 2.0 * whole,
        "b covers part of a in the full job: {v}"
    );
    assert!(
        s.doc().cached_cut_geometry().is_some(),
        "the cache is filled"
    );

    let r = send(&mut s, json!({ "ids": [a] })).unwrap();
    assert_eq!(sent_ids(&r), BTreeSet::from([a]), "{r}");
    let cut = r["cut_mm"].as_f64().unwrap();
    assert!((cut - whole).abs() < 1e-6, "{cut} != {whole}: {r}");
}

#[test]
fn a_plain_object_sent_alone_is_not_left_out() {
    let d = dirs();
    let mut s = session(&d);
    let a = square_at(&mut s, "a", 10.0, 10.0);
    square_at(&mut s, "b", 50.0, 10.0);
    send(&mut s, json!({ "ids": [a] })).unwrap();
    assert!(!cut_alone(&s, a));
    let v = run(&mut s, "job.preview", json!({}));
    assert!(listed(&v["listing"]).contains(&a), "{v}");
}

#[test]
fn the_simulator_refuses_ids() {
    let d = dirs();
    let mut s = session(&d);
    let a = square_at(&mut s, "a", 10.0, 10.0);
    run(
        &mut s,
        "job.set_plotter",
        json!({ "id": "simulator:silhouette-cameo-2" }),
    );
    for origin in [Origin::User, Origin::Agent] {
        let e = s
            .execute("job.send", json!({ "ids": [a] }), origin)
            .unwrap_err();
        assert_eq!(
            e,
            CommandError::Refused(flatcraft_engine::unlocked::SIMULATOR_WHOLE.into())
        );
    }
    // Off the lock, as the MCP server and the window run it.
    let plotter = s.doc().document.job.plotter_id.clone();
    let doc_id = s.doc().id();
    let session = Mutex::new(s);
    let e =
        unlocked::execute(&session, "job.send", json!({ "ids": [a] }), Origin::Agent).unwrap_err();
    assert_eq!(e, CommandError::Refused(unlocked::SIMULATOR_WHOLE.into()));
    let e = unlocked::queue_window_send_only(
        &session,
        doc_id,
        &plotter,
        None,
        BTreeSet::from([ObjectId(a)]),
    )
    .unwrap_err();
    assert_eq!(e, CommandError::Refused(unlocked::SIMULATOR_WHOLE.into()));
}

#[test]
fn the_window_sends_only_the_selection_and_lands_the_mark() {
    let d = dirs();
    let mut s = session(&d);
    let a = square_at(&mut s, "a", 150.0, 150.0);
    // Off the cutting area and not selected: it never stops the one-off.
    square_at(&mut s, "far", -500.0, 10.0);
    let p = peel_test(&mut s);
    let plotter = s.doc().document.job.plotter_id.clone();
    let doc_id = s.doc().id();
    let runner = std::sync::Arc::clone(&s.jobs);
    let session = Mutex::new(s);
    let id = unlocked::queue_window_send_only(
        &session,
        doc_id,
        &plotter,
        None,
        BTreeSet::from([ObjectId(p)]),
    )
    .unwrap();
    let start = Instant::now();
    let sent = loop {
        if let Some(r) = prepared_reply(&runner, id, Some(doc_id)) {
            break r.unwrap();
        }
        assert!(start.elapsed() < Duration::from_secs(20), "the job ends");
        std::thread::sleep(Duration::from_millis(5));
    };
    let v = sent.land(&mut session.lock().unwrap());
    assert_eq!(v["state"], "done", "{v}");
    assert_eq!(sent_ids(&v), BTreeSet::from([p]), "{v}");
    let name = runner.get(id).unwrap().name;
    assert_eq!(name, "flatcraft-job-selection");
    let s = session.lock().unwrap();
    assert!(cut_alone(&s, p));
    assert!(!cut_alone(&s, a));
}

#[test]
fn an_agent_send_off_the_lock_takes_ids() {
    let d = dirs();
    let mut s = session(&d);
    let a = square_at(&mut s, "a", 150.0, 150.0);
    let p = peel_test(&mut s);
    let session = Mutex::new(s);
    let r = unlocked::execute(&session, "job.send", json!({ "ids": [p] }), Origin::Agent).unwrap();
    assert_eq!(sent_ids(&r), BTreeSet::from([p]), "{r}");
    let s = session.lock().unwrap();
    assert!(cut_alone(&s, p));
    assert!(!cut_alone(&s, a));
}

#[test]
fn ids_that_are_not_there_or_not_cut_are_refused() {
    let d = dirs();
    let mut s = session(&d);
    let a = square_at(&mut s, "a", 10.0, 10.0);
    let b = square_at(&mut s, "b", 50.0, 10.0);
    run(
        &mut s,
        "object.set_cut",
        json!({ "ids": [b], "cut": false }),
    );
    let e = send(&mut s, json!({ "ids": [999] })).unwrap_err();
    assert_eq!(
        e,
        CommandError::Refused("None of those objects is in this document.".into())
    );
    let e = send(&mut s, json!({ "ids": [b] })).unwrap_err();
    assert_eq!(
        e,
        CommandError::Refused(
            "Nothing you selected can be sent: it is hidden or set to Skip.".into()
        )
    );
    let _ = a;
}

#[test]
fn cut_alone_is_saved_and_not_written_while_false() {
    let d = dirs();
    let mut s = session(&d);
    let a = square_at(&mut s, "a", 150.0, 150.0);
    let p = peel_test(&mut s);
    send(&mut s, json!({ "ids": [p] })).unwrap();
    let path = d.out.path().join("work").join("p.flatcraft");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    run(&mut s, "project.save", json!({ "path": path }));

    let project = Archive::read(&path).unwrap().project;
    for o in project["objects"].as_array().unwrap() {
        if o["id"] == json!(p) {
            assert_eq!(o["cut_alone"], true, "{o}");
        } else {
            assert!(o.get("cut_alone").is_none(), "{o}");
        }
    }

    let mut s2 = session(&d);
    run(&mut s2, "project.open", json!({ "path": path }));
    assert!(cut_alone(&s2, p));
    assert!(!cut_alone(&s2, a));
}

#[test]
fn a_copy_of_a_test_cut_alone_is_in_the_next_full_send() {
    let d = dirs();
    let mut s = session(&d);
    let p = peel_test(&mut s);
    send(&mut s, json!({ "ids": [p] })).unwrap();
    assert!(cut_alone(&s, p));
    let r = run(&mut s, "object.duplicate", json!({ "ids": [p] }));
    let copy = s
        .doc()
        .document
        .objects
        .iter()
        .map(|o| o.id.0)
        .find(|id| *id != p)
        .unwrap_or_else(|| panic!("{r}"));
    assert!(!cut_alone(&s, copy), "the copy was never cut");
    assert!(cut_alone(&s, p));
    let v = run(&mut s, "job.preview", json!({}));
    assert_eq!(listed(&v["listing"]), BTreeSet::from([copy]), "{v}");
    // Copies too (circular copies turn, which a test pattern refuses).
    run(&mut s, "object.copies", json!({ "id": p, "count": 1 }));
    let left_out: Vec<u64> = s
        .doc()
        .document
        .objects
        .iter()
        .filter(|o| o.cut_alone)
        .map(|o| o.id.0)
        .collect();
    assert_eq!(left_out, vec![p]);
}

#[test]
fn a_clean_project_has_changes_to_save_after_a_test_cut_and_a_put_back() {
    let d = dirs();
    let mut s = session(&d);
    square_at(&mut s, "a", 150.0, 150.0);
    let p = peel_test(&mut s);
    let path = d.out.path().join("clean.flatcraft");
    run(&mut s, "project.save", json!({ "path": path }));
    assert!(!s.doc().dirty);
    let can_undo = s.doc().undo.can_undo();
    let can_redo = s.doc().undo.can_redo();

    send(&mut s, json!({ "ids": [p] })).unwrap();
    assert!(cut_alone(&s, p));
    assert!(s.doc().dirty, "the mark is a change to save");
    assert_eq!(s.doc().undo.can_undo(), can_undo, "not an undo step");
    assert_eq!(s.doc().undo.can_redo(), can_redo);

    run(&mut s, "project.save", json!({}));
    assert!(!s.doc().dirty);
    run(&mut s, "job.put_back", json!({}));
    assert!(s.doc().dirty, "put back is a change to save");
    assert_eq!(s.doc().undo.can_undo(), can_undo, "not an undo step");
    // Nothing to put back: nothing changes.
    run(&mut s, "project.save", json!({}));
    run(&mut s, "job.put_back", json!({}));
    assert!(!s.doc().dirty);
}

#[test]
fn empty_ids_send_the_selection() {
    let d = dirs();
    let mut s = session(&d);
    let a = square_at(&mut s, "a", 10.0, 10.0);
    square_at(&mut s, "b", 50.0, 10.0);
    run(&mut s, "object.select", json!({ "ids": [a] }));
    let r = send(&mut s, json!({ "ids": [] })).unwrap();
    assert_eq!(sent_ids(&r), BTreeSet::from([a]), "{r}");

    run(&mut s, "object.select", json!({ "ids": [] }));
    let nothing = CommandError::Refused(
        "Select what to send in Layout first. Send selected only sends just that.".into(),
    );
    assert_eq!(send(&mut s, json!({ "ids": [] })).unwrap_err(), nothing);
    assert_eq!(
        flatcraft_engine::commands::job::NOTHING_SELECTED,
        "Select what to send in Layout first. Send selected only sends just that."
    );
    // Off the lock, as agents run it.
    let session = Mutex::new(s);
    let e =
        unlocked::execute(&session, "job.send", json!({ "ids": [] }), Origin::Agent).unwrap_err();
    assert_eq!(e, nothing);
    session
        .lock()
        .unwrap()
        .execute("object.select", json!({ "ids": [a] }), Origin::User)
        .unwrap();
    let r = unlocked::execute(&session, "job.send", json!({ "ids": [] }), Origin::Agent).unwrap();
    assert_eq!(sent_ids(&r), BTreeSet::from([a]), "{r}");
}

#[test]
fn document_state_reports_a_test_cut_alone() {
    let d = dirs();
    let mut s = session(&d);
    let a = square_at(&mut s, "a", 150.0, 150.0);
    let p = peel_test(&mut s);
    send(&mut s, json!({ "ids": [p] })).unwrap();
    let v = run(&mut s, "document.state", json!({}));
    let objects = v["objects"].as_array().unwrap_or_else(|| panic!("{v}"));
    let of = |id: u64| objects.iter().find(|o| o["id"] == json!(id)).unwrap();
    assert_eq!(of(p)["cut_alone"], true, "{v}");
    assert!(of(a).get("cut_alone").is_none(), "{v}");
}
