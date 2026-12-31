//! Hints about the design a person hid in a project: `document.check`
//! keeps them and marks them, for their kind and their objects only, and
//! nothing that is cut changes.

use flatcraft_core::document::HiddenIssue;
use flatcraft_device::ProfileStore;
use flatcraft_engine::job::{self, JobInput};
use flatcraft_engine::prefs::Preferences;
use flatcraft_engine::report::{Code, Hiding};
use flatcraft_engine::session::{Origin, Session};
use serde_json::{Value, json};

struct T {
    s: Session,
    _dir: tempfile::TempDir,
    _out: tempfile::TempDir,
}

fn t() -> T {
    let dir = tempfile::tempdir().unwrap();
    let out = tempfile::tempdir().unwrap();
    flatcraft_engine::machines::Machines::seeded(Some(out.path().to_path_buf()))
        .save(dir.path())
        .unwrap();
    let profiles = ProfileStore::load(dir.path()).unwrap();
    T {
        s: Session::new(
            profiles,
            Preferences::default(),
            false,
            dir.path().to_path_buf(),
        ),
        _dir: dir,
        _out: out,
    }
}

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, params, Origin::User)
        .unwrap_or_else(|e| panic!("{id} failed: {e}"))
}

fn import(s: &mut Session, name: &str, body: &str) -> u64 {
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="100mm" viewBox="0 0 100 100">{body}</svg>"#
    );
    run(s, "object.import_svg", json!({ "name": name, "svg": svg }))["id"]
        .as_u64()
        .unwrap()
}

/// A frame of a 1 mm stroke at `x`: cut once along its middle
/// (`strokes_cut_once`), or around both edges (`hairline`) when outlined.
fn frame(s: &mut Session, x: f64) -> u64 {
    import(
        s,
        "frame",
        &format!(
            r#"<rect x="{x}" y="20" width="12" height="12" fill="none" stroke="black" stroke-width="1"/>"#
        ),
    )
}

fn hairline(s: &mut Session, x: f64) -> u64 {
    let id = frame(s, x);
    run(
        s,
        "object.set_cut_options",
        json!({ "ids": [id], "strokes": "outline" }),
    );
    id
}

fn square(s: &mut Session, x: f64) -> u64 {
    import(
        s,
        "square",
        &format!(r#"<rect x="{x}" y="50" width="10" height="10"/>"#),
    )
}

fn check_of(s: &mut Session, params: Value) -> Vec<Value> {
    s.execute("document.check", params, Origin::Agent).unwrap()["issues"]
        .as_array()
        .unwrap()
        .clone()
}

/// The objects of every issue `code`, and whether it is marked as hidden.
fn found(s: &mut Session, code: &str) -> Vec<(Vec<u64>, bool)> {
    check_of(s, json!({}))
        .iter()
        .filter(|i| i["code"] == code)
        .map(|i| {
            // Written only when true.
            assert_ne!(i.get("hidden"), Some(&json!(false)), "{i}");
            (
                serde_json::from_value(i["object_ids"].clone()).unwrap(),
                i["hidden"] == true,
            )
        })
        .collect()
}

fn hide(s: &mut Session, code: &str, ids: &[u64]) -> Value {
    run(
        s,
        "document.ignore_issue",
        json!({ "code": code, "object_ids": ids }),
    )
}

fn show(s: &mut Session, code: &str, ids: &[u64]) {
    run(
        s,
        "document.ignore_issue",
        json!({ "code": code, "object_ids": ids, "ignore": false }),
    );
}

fn undo(s: &mut Session) {
    run(s, "edit.undo", json!({}));
}

fn undo_len(s: &Session) -> usize {
    s.doc().undo.undo_len()
}

#[test]
fn a_hidden_hint_is_kept_and_marked_for_its_object_only() {
    let mut t = t();
    let s = &mut t.s;
    let a = hairline(s, 10.0);
    let b = hairline(s, 40.0);
    assert_eq!(found(s, "hairline"), [(vec![a], false), (vec![b], false)]);
    let before = undo_len(s);
    let r = hide(s, "hairline", &[a]);
    assert_eq!(
        r,
        json!({ "code": "hairline", "object_ids": [a], "ignored": true })
    );
    assert_eq!(undo_len(s), before + 1, "one undo step");
    assert_eq!(found(s, "hairline"), [(vec![a], true), (vec![b], false)]);
    // Again: nothing changes, so no undo step.
    hide(s, "hairline", &[a]);
    assert_eq!(undo_len(s), before + 1);
    // Another kind about the same object shows.
    run(
        s,
        "object.set_cut_options",
        json!({ "ids": [a], "strokes": "auto" }),
    );
    assert_eq!(found(s, "strokes_cut_once"), [(vec![a], false)]);
    undo(s);
    undo(s);
    assert_eq!(found(s, "hairline"), [(vec![a], false), (vec![b], false)]);
    run(s, "edit.redo", json!({}));
    show(s, "hairline", &[a]);
    assert_eq!(found(s, "hairline"), [(vec![a], false), (vec![b], false)]);
}

/// Only its own hint comes back, not the edits made since (the Undo of the
/// window's note).
#[test]
fn showing_one_hint_again_leaves_later_edits_alone() {
    let mut t = t();
    let s = &mut t.s;
    let (a, b) = (hairline(s, 10.0), hairline(s, 40.0));
    hide(s, "hairline", &[a]);
    hide(s, "hairline", &[b]);
    run(s, "object.rename", json!({ "id": a, "name": "Later" }));
    show(s, "hairline", &[a]);
    assert_eq!(found(s, "hairline"), [(vec![a], false), (vec![b], true)]);
    let o = s.doc().document.get(flatcraft_core::document::ObjectId(a));
    assert_eq!(o.unwrap().name, "Later");
}

#[test]
fn delete_and_undo_keep_the_hidden_hints_in_step() {
    let mut t = t();
    let s = &mut t.s;
    let (a, b) = (hairline(s, 10.0), hairline(s, 40.0));
    hide(s, "hairline", &[a]);
    run(s, "object.delete", json!({ "ids": [a] }));
    assert!(s.doc().document.hidden_issues.is_empty());
    assert_eq!(found(s, "hairline"), [(vec![b], false)]);
    undo(s);
    assert_eq!(s.doc().document.hidden_issues.len(), 1);
    assert_eq!(found(s, "hairline"), [(vec![a], true), (vec![b], false)]);
}

#[test]
fn a_copy_is_another_object_with_the_same_problem() {
    let mut t = t();
    let s = &mut t.s;
    let a = hairline(s, 10.0);
    hide(s, "hairline", &[a]);
    // Pasted: an object of its own.
    run(s, "object.select", json!({ "ids": [a] }));
    run(s, "object.copy", json!({ "ids": [a] }));
    run(s, "object.paste", json!({}));
    let now = found(s, "hairline");
    let hidden: Vec<_> = now.iter().filter(|i| i.1).collect();
    assert_eq!(hidden, [&(vec![a], true)], "{now:?}");
    assert_eq!(now.len(), 2, "{now:?}");
    undo(s);
    // A linked copy shares the issue: it names one object more, so it shows.
    run(
        s,
        "object.copies",
        json!({ "id": a, "count": 1, "linked": true }),
    );
    let now = found(s, "hairline");
    assert_eq!(now.len(), 1, "{now:?}");
    let both = now[0].0.clone();
    assert_eq!((both.len(), now[0].1), (2, false), "{now:?}");
    hide(s, "hairline", &both);
    assert_eq!(found(s, "hairline"), [(both.clone(), true)]);
    // One of the two goes: the hint about the other stays hidden.
    let copy = both.iter().copied().find(|id| *id != a).unwrap();
    run(s, "object.delete", json!({ "ids": [a] }));
    assert_eq!(found(s, "hairline"), [(vec![copy], true)]);
    undo(s);
    assert_eq!(found(s, "hairline"), [(both, true)]);
    undo(s);
    // Duplicated.
    run(s, "object.duplicate", json!({ "ids": [copy] }));
    assert!(found(s, "hairline").iter().any(|i| !i.1));
}

/// Two hints about one object each, seen later as one hint about both.
#[test]
fn a_hint_whose_objects_are_all_hidden_one_by_one_is_hidden() {
    let mut t = t();
    let s = &mut t.s;
    let a = hairline(s, 10.0);
    run(s, "object.duplicate", json!({ "ids": [a] }));
    let b = found(s, "hairline")[1].0[0];
    hide(s, "hairline", &[a]);
    run(s, "object.link", json!({ "ids": [a, b] }));
    let now = found(s, "hairline");
    assert_eq!((now.len(), now[0].0.len(), now[0].1), (1, 2, false));
    hide(s, "hairline", &[b]);
    assert!(found(s, "hairline")[0].1);
}

#[test]
fn a_pair_is_marked_and_a_third_object_shows() {
    let mut t = t();
    let s = &mut t.s;
    let (a, b) = (square(s, 10.0), square(s, 20.4));
    let bytes = job::build_input(&JobInput::of(s).unwrap())
        .unwrap()
        .job
        .bytes;
    hide(s, "objects_close", &[b, a]);
    // Pairs stay where 0.4.0 reads them.
    assert_eq!(s.doc().document.ignored_pairs.len(), 1);
    assert!(s.doc().document.hidden_issues.is_empty());
    assert_eq!(found(s, "objects_close"), [(vec![a, b], true)]);
    // A hidden hint does not offer to hide it again.
    let i = check_of(s, json!({}));
    assert!(
        !i[0]["fixes"].to_string().contains("document.ignore"),
        "{i:?}"
    );
    assert_eq!(
        job::build_input(&JobInput::of(s).unwrap())
            .unwrap()
            .job
            .bytes,
        bytes
    );
    let c = square(s, 30.8);
    assert_eq!(
        found(s, "objects_close"),
        [(vec![a, b], true), (vec![b, c], false)]
    );
    // Hidden with b each, a and c are still a pair of their own.
    hide(s, "objects_close", &[b, c]);
    run(
        s,
        "object.move",
        json!({ "ids": [b], "x_mm": 60.0, "y_mm": 80.0 }),
    );
    run(s, "object.move", json!({ "ids": [c], "dx_mm": -10.4 }));
    assert_eq!(found(s, "objects_close"), [(vec![a, c], false)]);
}

#[test]
fn a_hidden_group_hint_comes_back_with_another_member() {
    let mut t = t();
    let s = &mut t.s;
    let (a, b) = (square(s, 10.0), square(s, 20.4));
    let far = square(s, 60.0);
    run(s, "object.group", json!({ "ids": [a, b, far] }));
    assert_eq!(found(s, "group_objects_close"), [(vec![a, b], false)]);
    hide(s, "group_objects_close", &[a, b]);
    assert_eq!(found(s, "group_objects_close"), [(vec![a, b], true)]);
    // A part of the group is asked for: the same hint, still marked.
    let one = check_of(s, json!({ "ids": [a] }));
    assert!(one.iter().all(|i| i["hidden"] == true), "{one:?}");
    run(s, "object.move", json!({ "ids": [far], "dx_mm": -29.2 }));
    let now = found(s, "group_objects_close");
    assert_eq!(now, [(vec![a, b, far], false)]);
    show(s, "group_objects_close", &[a, b]);
    assert!(s.doc().document.hidden_issues.is_empty());
}

/// "Ignore for this group" hides the hint whatever its members do, as
/// before, and a pair ignored before it was grouped is not counted.
#[test]
fn ignored_groups_and_pairs_in_a_group_are_marked() {
    let mut t = t();
    let s = &mut t.s;
    let (a, b, c) = (square(s, 10.0), square(s, 20.4), square(s, 30.8));
    hide(s, "objects_close", &[a, b]);
    let g = run(s, "object.group", json!({ "ids": [a, b, c] }))["group_id"].clone();
    assert_eq!(found(s, "group_objects_close"), [(vec![b, c], false)]);
    hide(s, "objects_close", &[b, c]);
    assert_eq!(found(s, "group_objects_close"), [(vec![a, b, c], true)]);
    run(s, "document.show_hidden_issues", json!({}));
    assert_eq!(found(s, "group_objects_close"), [(vec![a, b, c], false)]);
    run(s, "document.ignore_group_hint", json!({ "group_id": g }));
    assert_eq!(found(s, "group_objects_close"), [(vec![a, b, c], true)]);
}

#[test]
fn show_hidden_brings_everything_back_in_one_step() {
    let mut t = t();
    let s = &mut t.s;
    let a = hairline(s, 10.0);
    let (b, c) = (square(s, 10.0), square(s, 20.4));
    let (d, e) = (square(s, 50.0), square(s, 60.4));
    let g = run(s, "object.group", json!({ "ids": [d, e] }))["group_id"].clone();
    let start = undo_len(s);
    let r = run(s, "document.show_hidden_issues", json!({}));
    assert_eq!(r, json!({ "shown": 0 }));
    assert_eq!(undo_len(s), start, "nothing hidden, no undo step");
    hide(s, "hairline", &[a]);
    hide(s, "objects_close", &[b, c]);
    run(s, "document.ignore_group_hint", json!({ "group_id": g }));
    let marked = |s: &mut Session| {
        check_of(s, json!({}))
            .iter()
            .filter(|i| i["hidden"] == true)
            .count()
    };
    assert_eq!(marked(s), 3);
    let r = s
        .execute("document.show_hidden_issues", json!({}), Origin::Agent)
        .unwrap();
    assert_eq!(r, json!({ "shown": 3 }));
    assert_eq!(marked(s), 0);
    let doc = &s.doc().document;
    assert!(doc.ignored_pairs.is_empty() && doc.ignored_groups.is_empty());
    assert!(doc.hidden_issues.is_empty());
    undo(s);
    assert_eq!(marked(s), 3);
}

/// What stops a cut and what is left out of it is never hidden, whatever
/// the project file says.
#[test]
fn errors_and_what_is_left_out_are_never_hidden() {
    let mut t = t();
    let s = &mut t.s;
    // Off the mat, with a sliver the cut drops.
    let a = import(
        s,
        "sliver",
        r#"<rect x="20" y="20" width="30" height="30"/><rect x="20" y="60" width="30" height="0.05"/>"#,
    );
    run(
        s,
        "object.move",
        json!({ "ids": [a], "x_mm": -10.0, "y_mm": 20.0 }),
    );
    let codes = ["outside_area", "thin_slivers"];
    for code in codes {
        assert_eq!(found(s, code), [(vec![a], false)]);
    }
    for c in Code::ALL.iter().filter(|c| c.hiding() == Hiding::Never) {
        let params = json!({ "code": c.as_str(), "object_ids": [a] });
        let e = s
            .execute("document.ignore_issue", params, Origin::User)
            .unwrap_err()
            .to_string();
        assert!(e.contains("cannot be hidden"), "{e}");
    }
    // A hand-edited file cannot hide them either.
    let id = flatcraft_core::document::ObjectId(a);
    s.doc_mut().document.hidden_issues = codes
        .map(|c| HiddenIssue::new(c, [id]))
        .into_iter()
        .collect();
    for code in codes {
        assert_eq!(found(s, code), [(vec![a], false)]);
    }
}

#[test]
fn wrong_parameters_are_refused() {
    let mut t = t();
    let s = &mut t.s;
    let (a, b) = (square(s, 10.0), square(s, 20.4));
    let g = run(s, "object.group", json!({ "ids": [a, b] }))["group_id"].clone();
    for bad in [
        json!({ "code": "hairline", "object_ids": [] }),
        json!({ "code": "hairline", "object_ids": [999] }),
        json!({ "code": "hairline", "object_ids": [g] }),
        json!({ "code": "no_such_code", "object_ids": [a] }),
        json!({ "code": "objects_close", "object_ids": [a] }),
        json!({ "code": "objects_close", "object_ids": [a, a] }),
    ] {
        assert!(
            s.execute("document.ignore_issue", bad.clone(), Origin::Agent)
                .is_err(),
            "{bad}"
        );
    }
}

#[test]
fn hiding_changes_no_plan_and_no_byte() {
    let mut t = t();
    let s = &mut t.s;
    let (a, b) = (hairline(s, 10.0), frame(s, 40.0));
    let built = |s: &Session| {
        let r = job::build_input(&JobInput::of(s).unwrap()).unwrap();
        (r.job.bytes.clone(), r.plan.clone(), r.warnings)
    };
    let before = built(s);
    let preview = run(s, "job.preview", json!({}));
    hide(s, "hairline", &[a]);
    hide(s, "strokes_cut_once", &[b]);
    let after = built(s);
    assert_eq!(after.0, before.0, "bytes");
    assert_eq!(after.2, before.2, "warnings");
    assert_eq!(after.1, before.1, "plan");
    assert_eq!(run(s, "job.preview", json!({})), preview);
}

#[test]
fn hidden_hints_are_saved_with_the_project() {
    let mut t1 = t();
    let s = &mut t1.s;
    let (a, b) = (hairline(s, 10.0), hairline(s, 40.0));
    hide(s, "hairline", &[a]);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("p.flatcraft");
    run(s, "project.save", json!({ "path": path }));
    let mut t2 = t();
    run(&mut t2.s, "project.open", json!({ "path": path }));
    assert_eq!(
        found(&mut t2.s, "hairline"),
        [(vec![a], true), (vec![b], false)]
    );
}

/// The kinds with a checkbox in the settings: only good to know, never a
/// warning.
#[test]
fn good_to_know_is_the_list_of_the_design() {
    let list: Vec<&str> = Code::ALL
        .iter()
        .filter(|c| c.good_to_know())
        .map(|c| c.as_str())
        .collect();
    assert_eq!(
        list,
        [
            "strokes_cut_once",
            "objects_overlap",
            "group_objects_close",
            "weld_split",
            "offset_band_thin"
        ]
    );
    let never: Vec<&str> = Code::ALL
        .iter()
        .filter(|c| c.hiding() == Hiding::Never)
        .map(|c| c.as_str())
        .collect();
    assert_eq!(
        never,
        [
            "fill_ignored",
            "thin_slivers",
            "outside_area",
            "larger_than_area",
            "job_too_large",
            "missing_font",
            "clip_ignored",
            "images_skipped",
            "dashes_unusable",
            "parts_left_out",
            "no_paths",
            "nothing_traced",
            "trace_downscaled",
            "dpi_ignored",
            "shapes_dropped",
            "empty_document",
            "hidden",
            "skipped",
            "cut_alone",
            "too_small",
            "offset_vanished",
            "offset_parts_lost",
            "shapes_hidden",
            "auto_arrange_overflow",
            "auto_copy_overflow",
            "too_many_dashes",
            "lines_cut_nowhere",
            "on_earlier_cut",
            "points_left_out"
        ]
    );
}

/// Showing a hint about several objects again leaves one hidden earlier
/// about some of them as it was.
#[test]
fn showing_a_hint_again_keeps_an_earlier_one_hidden() {
    let mut t = t();
    let s = &mut t.s;
    let (a, b) = (hairline(s, 10.0), hairline(s, 40.0));
    let kept = |s: &Session| -> Vec<Vec<u64>> {
        s.doc()
            .document
            .hidden_issues
            .iter()
            .map(|h| h.ids.iter().map(|i| i.0).collect())
            .collect()
    };
    hide(s, "hairline", &[a]);
    hide(s, "hairline", &[a, b]);
    show(s, "hairline", &[a, b]);
    assert_eq!(kept(s), [vec![a]]);
    // Without such an entry it is the objects that are shown again.
    hide(s, "hairline", &[a, b]);
    show(s, "hairline", &[b, a]);
    show(s, "hairline", &[a]);
    assert!(kept(s).is_empty(), "{:?}", kept(s));
}
