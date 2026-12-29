//! What the rest of FlatCraft does with handwriting: outlines, projections,
//! paths, shapes, cut options, files, the job, the check and the clipboard.

use crate::common;

use std::path::Path;
use std::sync::Arc;

use common::{Dirs, dirs, run, session};
use flatcraft_core::document::{CutMode, CutOptions, Object, ObjectId, Source, StrokeMode};
use flatcraft_core::line_style::{LineStyle, RingId};
use flatcraft_core::project::Archive;
use flatcraft_engine::handwriting::{Handwriter, LineWriter, Strokes, size_now};
use flatcraft_engine::job::{JobInput, JobObject};
use flatcraft_engine::offset::{has_lines, only_lines};
use flatcraft_engine::paste::out::snapshot;
use flatcraft_engine::report::{self, Code};
use flatcraft_engine::session::{CommandError, Origin, Session};
use kurbo::{BezPath, PathEl, Rect, Shape as _};
use serde_json::{Value, json};

// ---------------------------------------------------------------- the pen

/// A closed-looking stroke: it ends where it starts.
fn ring(x: f64) -> Vec<[f64; 2]> {
    let mut out: Vec<[f64; 2]> = (0..24)
        .map(|k| {
            let a = f64::from(k) / 24.0 * std::f64::consts::TAU;
            [x + 0.25 + 0.25 * a.cos(), -0.5 + 0.5 * a.sin()]
        })
        .collect();
    out.push(out[0]);
    out
}

/// One stroke for each letter: a ring for "0" and "o", a ring with a dot
/// inside it (two strokes) for "@", else a zigzag.
fn scribble(words: &str) -> Strokes {
    let mut paths = Vec::new();
    for (i, c) in words.chars().enumerate() {
        let x = i as f64 * 0.7;
        match c {
            c if c.is_whitespace() => {}
            '0' | 'o' => paths.push(ring(x)),
            '@' => {
                paths.push(ring(x));
                paths.push(vec![[x + 0.2, -0.5], [x + 0.3, -0.5]]);
            }
            _ => paths.push(vec![[x, -1.0], [x + 0.2, -0.3], [x + 0.5, 0.0]]),
        }
    }
    Strokes {
        paths: Arc::new(paths),
        hard_to_read: false,
    }
}

fn with_pen(d: &Dirs) -> Session {
    let mut s = session(d);
    give_pen(&mut s);
    s
}

fn give_pen(s: &mut Session) {
    let writer: LineWriter = Arc::new(|words, _, _, _| Ok(scribble(words)));
    s.handwriter = Arc::new(Handwriter::made_up("pen", writer));
}

// ---------------------------------------------------------------- helpers

fn write_at(s: &mut Session, lines: &[&str], x: f64, y: f64, size: f64) -> u64 {
    let params = json!({ "lines": lines, "at": { "x": x, "y": y }, "size_mm": size });
    run(s, "object.handwriting", params)["id"].as_u64().unwrap()
}

fn write(s: &mut Session, lines: &[&str]) -> u64 {
    write_at(s, lines, 50.0, 60.0, 10.0)
}

fn new_words(s: &mut Session, id: u64, lines: &[&str]) {
    run(
        s,
        "object.set_handwriting",
        json!({ "id": id, "lines": lines }),
    );
}

fn obj(s: &Session, id: u64) -> &Object {
    s.doc().document.get(ObjectId(id)).unwrap()
}

fn obj_mut(s: &mut Session, id: u64) -> &mut Object {
    s.doc_mut().document.get_mut(ObjectId(id)).unwrap()
}

fn words(s: &Session, id: u64) -> String {
    obj(s, id).handwriting.as_ref().unwrap().words()
}

fn placed(o: &Object) -> Vec<BezPath> {
    let a = o.transform.affine(o.local_bounds);
    o.geometry.iter().map(|p| a * p.path.clone()).collect()
}

/// The box of what `o` draws on the mat.
fn ink(o: &Object) -> Rect {
    placed(o)
        .iter()
        .map(|p| p.bounding_box())
        .reduce(|a, b| a.union(b))
        .unwrap()
}

fn near_box(a: Rect, b: Rect, tol: f64) {
    for (p, q) in [(a.x0, b.x0), (a.y0, b.y0), (a.x1, b.x1), (a.y1, b.y1)] {
        assert!((p - q).abs() < tol, "{a:?} is not {b:?} (within {tol})");
    }
}

fn why(e: CommandError) -> String {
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
fn refused(s: &mut Session, id: &str, params: Value) -> String {
    why(s.execute(id, params, Origin::Agent).unwrap_err())
}

fn offset(s: &mut Session, id: u64, d: f64) -> u64 {
    run(s, "object.offset", json!({ "ids": [id], "distance_mm": d }))["created"][0]
        .as_u64()
        .unwrap()
}

fn job_object(s: &Session, id: u64) -> JobObject {
    let input = JobInput::of(s).unwrap();
    input.objects.iter().find(|o| o.id.0 == id).unwrap().clone()
}

fn closed_subpaths(o: &Object) -> (usize, usize) {
    let mut all = 0;
    let mut closed = 0;
    for p in o.geometry.iter() {
        for el in p.path.elements() {
            match el {
                PathEl::MoveTo(_) => all += 1,
                PathEl::ClosePath => closed += 1,
                _ => {}
            }
        }
    }
    (all, closed)
}

fn add_step(s: &mut Session) -> u64 {
    run(s, "steps.add", json!({}))["id"].as_u64().unwrap()
}

fn project(s: &mut Session, id: u64, step: u64) -> u64 {
    run(s, "object.project", json!({ "ids": [id], "step": step }))["projections"][0]
        .as_u64()
        .unwrap()
}

fn undo_len(s: &Session) -> usize {
    s.doc().undo.undo_len()
}

fn save(s: &mut Session, d: &Dirs) -> std::path::PathBuf {
    let path = d.out.path().join("card.flatcraft");
    run(s, "project.save", json!({ "path": path }));
    path
}

fn open(d: &Dirs, path: &Path) -> (Session, Vec<String>) {
    let mut s = session(d);
    let r = run(&mut s, "project.open", json!({ "path": path }));
    let warnings = r["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|w| w.as_str().unwrap().to_owned())
        .collect();
    (s, warnings)
}

// ---------------------------------------------------------------- outlines

#[test]
fn an_outline_makes_a_name_cuttable() {
    let d = dirs();
    let mut s = with_pen(&d);
    let id = write(&mut s, &["Anna"]);
    let outline = offset(&mut s, id, 1.0);
    let (all, closed) = closed_subpaths(obj(&s, outline));
    assert!(
        all > 0 && all == closed,
        "{closed} of {all} rings are closed"
    );
    let original = job_object(&s, id);
    assert!(!original.cut_enabled && original.greyed_by.is_some());
    assert!(job_object(&s, outline).cut_enabled);
}

#[test]
fn the_outline_follows_new_words() {
    let d = dirs();
    let mut s = with_pen(&d);
    let id = write(&mut s, &["Anna"]);
    let outline = offset(&mut s, id, 1.0);
    near_box(
        ink(obj(&s, outline)),
        ink(obj(&s, id)).inflate(1.0, 1.0),
        0.05,
    );
    let was = (words(&s, id), ink(obj(&s, outline)), undo_len(&s));
    new_words(&mut s, id, &["Liebe Anna"]);
    near_box(
        ink(obj(&s, outline)),
        ink(obj(&s, id)).inflate(1.0, 1.0),
        0.05,
    );
    assert_ne!(ink(obj(&s, outline)), was.1);
    assert_eq!(undo_len(&s), was.2 + 1);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(words(&s, id), was.0);
    near_box(ink(obj(&s, outline)), was.1, 1e-6);
}

#[test]
fn a_lone_ring_is_a_line() {
    let d = dirs();
    let mut s = with_pen(&d);
    for words in ["0", "o", "oo"] {
        let id = write(&mut s, &[words]);
        let o = obj(&s, id).clone();
        assert!(only_lines(&[&o]), "{words}");
        assert!(has_lines(&[&o]), "{words}");
    }
    let id = write_at(&mut s, &["0"], 120.0, 60.0, 20.0);
    let outline = offset(&mut s, id, 1.0);
    // A thickness along the ring: an edge outside and one inside.
    assert_eq!(obj(&s, outline).geometry.len(), 2);
    assert!(!obj(&s, outline).offset.as_ref().unwrap().fill_holes);
}

// ---------------------------------------------------------------- paths

#[test]
fn it_converts_to_paths() {
    let d = dirs();
    let mut s = with_pen(&d);
    let id = write(&mut s, &["Anna", "ok"]);
    run(
        &mut s,
        "object.set_cut_options",
        json!({ "ids": [id], "overcut_mm": 1.0 }),
    );
    let was = obj(&s, id).clone();
    let r = run(&mut s, "object.text_to_paths", json!({ "ids": [id] }));
    assert_eq!(r["ids"], json!([id]));
    let now = obj(&s, id);
    assert!(now.handwriting.is_none());
    assert_eq!(now.geometry, was.geometry);
    assert_eq!(
        (now.transform, now.local_bounds, now.frame),
        (was.transform, was.local_bounds, was.frame)
    );
    assert_eq!(
        (now.cut, now.step, &now.name),
        (was.cut, was.step, &was.name)
    );
    let flatcraft_core::document::Source::Svg { name, .. } = &now.source else {
        panic!("an SVG source");
    };
    assert_eq!(*name, format!("{}.svg", now.name));
    assert_eq!(
        refused(
            &mut s,
            "object.set_handwriting",
            json!({ "id": id, "again": true })
        ),
        format!("{id} is not handwriting")
    );
    // It opens where it was.
    let was = ink(&was);
    let path = save(&mut s, &d);
    let (s2, warnings) = open(&d, &path);
    assert_eq!(warnings, Vec::<String>::new());
    near_box(ink(obj(&s2, id)), was, 1e-4);
}

#[test]
fn only_texts_handwriting_and_shapes_convert() {
    let d = dirs();
    let mut s = with_pen(&d);
    let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="10mm" height="10mm" viewBox="0 0 10 10"><rect width="10" height="10"/></svg>"#;
    let square = run(
        &mut s,
        "object.import_svg",
        json!({ "name": "s", "svg": svg }),
    )["id"]
        .as_u64()
        .unwrap();
    assert_eq!(
        refused(&mut s, "object.text_to_paths", json!({ "ids": [square] })),
        format!("{square} is not a text, handwriting or a shape")
    );
}

// ---------------------------------------------------------------- projections

#[test]
fn it_projects() {
    let d = dirs();
    let mut s = with_pen(&d);
    let id = write(&mut s, &["Anna"]);
    let step = add_step(&mut s);
    let p = project(&mut s, id, step);
    new_words(&mut s, id, &["Liebe Anna", "bis bald"]);
    assert_eq!(words(&s, p), "Liebe Anna\nbis bald");
    assert_eq!(obj(&s, p).geometry, obj(&s, id).geometry);
    near_box(ink(obj(&s, p)), ink(obj(&s, id)), 1e-6);
}

// ---------------------------------------------------------------- what stays fixed

const CUT_FIXED: &str = "Handwriting is drawn once along its strokes, so its line mode and strokes stay as they are. Convert it to paths to change them.";

#[test]
fn cut_options_are_fixed() {
    let d = dirs();
    let mut s = with_pen(&d);
    let id = write(&mut s, &["Anna"]);
    let step = add_step(&mut s);
    let p = project(&mut s, id, step);
    for target in [id, p] {
        for change in [
            json!({ "mode": "object_outlines" }),
            json!({ "mode": "visible_outline" }),
            json!({ "strokes": "auto" }),
            json!({ "strokes": "outline" }),
            json!({ "auto_threshold_mm": 2.0 }),
        ] {
            let mut params = change.clone();
            params["ids"] = json!([target]);
            assert_eq!(
                refused(&mut s, "object.set_cut_options", params),
                CUT_FIXED,
                "{change}"
            );
        }
    }
    // What it has already is no change, and the overcut works.
    run(
        &mut s,
        "object.set_cut_options",
        json!({ "ids": [id], "mode": "all_lines", "strokes": "centre_line", "auto_threshold_mm": "blade", "overcut_mm": 1.5 }),
    );
    assert_eq!(
        obj(&s, id).cut,
        CutOptions {
            mode: CutMode::AllLines,
            strokes: StrokeMode::CentreLine,
            auto_threshold_mm: None,
            overcut_mm: Some(1.5),
        }
    );
}

const NO_FILE: &str = "Handwriting has no file to reload.";

#[test]
fn there_is_no_file() {
    let d = dirs();
    let mut s = with_pen(&d);
    let id = write(&mut s, &["Anna"]);
    assert_eq!(
        refused(
            &mut s,
            "object.retrace",
            json!({ "id": id, "settings": {} })
        ),
        NO_FILE
    );
    assert_eq!(
        refused(&mut s, "object.reload", json!({ "ids": [id] })),
        NO_FILE
    );
    let file = d.out.path().join("a.svg");
    std::fs::write(&file, r#"<svg xmlns="http://www.w3.org/2000/svg" width="10mm" height="10mm" viewBox="0 0 10 10"><rect width="10" height="10"/></svg>"#).unwrap();
    assert_eq!(
        refused(&mut s, "object.relink", json!({ "id": id, "path": file })),
        NO_FILE
    );
    // Reloading all, or a group, passes it by, also with a link in a file
    // somebody changed by hand.
    obj_mut(&mut s, id).link = Some(flatcraft_core::document::SourceLink {
        path: file.clone(),
        relative: None,
        sha256: String::new(),
        modified: None,
        anchor_dir: None,
    });
    let r = run(&mut s, "object.reload", json!({}));
    for key in ["reloaded", "unchanged", "missing", "failed"] {
        if let Some(list) = r.get(key) {
            assert_eq!(list, &json!([]), "{key}: {r}");
        }
    }
    let other = write(&mut s, &["Ben"]);
    let g = run(&mut s, "object.group", json!({ "ids": [id, other] }))["group_id"]
        .as_u64()
        .unwrap();
    run(&mut s, "object.reload", json!({ "ids": [g] }));
    assert_eq!(words(&s, id), "Anna");
}

const NO_SHAPES: &str = "Handwriting has no shapes to edit. Convert it to paths first.";

#[test]
fn shapes_stay_closed() {
    let d = dirs();
    let mut s = with_pen(&d);
    let id = write(&mut s, &["oo"]);
    for (command, params) in [
        ("object.shapes", json!({ "id": id })),
        (
            "shape.move",
            json!({ "id": id, "shapes": [{ "shape": 1 }], "dx_mm": 1.0 }),
        ),
        (
            "shape.set_line_style",
            json!({ "id": id, "shapes": [{ "shape": 1 }], "style": "none" }),
        ),
        (
            "shape.move_to_step",
            json!({ "id": id, "shapes": [{ "shape": 1 }], "step": 1 }),
        ),
    ] {
        assert_eq!(refused(&mut s, command, params), NO_SHAPES, "{command}");
    }
}

#[test]
fn line_styles_are_for_the_whole_object() {
    let d = dirs();
    let mut s = with_pen(&d);
    let id = write(&mut s, &["ab"]);
    run(
        &mut s,
        "object.set_line_style",
        json!({ "ids": [id], "style": "dashed" }),
    );
    assert_ne!(obj(&s, id).line_style, LineStyle::Cut);
    // An exception somebody wrote by hand does not count, as for a text.
    let style = LineStyle::None;
    let object = obj(&s, id).line_style.clone();
    let index = flatcraft_engine::shapes::view::index_now(obj(&s, id));
    let key = index.rings[0].key;
    obj_mut(&mut s, id)
        .line_styles
        .set(RingId::Ring(key), Some(style), &object);
    assert_eq!(obj(&s, id).line_styles.list.len(), 1);
    let state = run(&mut s, "document.state", json!({}));
    assert_eq!(state["objects"][0]["line_styles"], json!([]));
    let cut = JobInput::of(&s).unwrap().cut_geometry();
    let sources: std::collections::BTreeSet<_> = cut
        .pieces(ObjectId(id))
        .iter()
        .filter_map(|p| p.source)
        .collect();
    assert_eq!(sources.len(), 2, "both strokes are cut");
}

const BROKE: &str = "The handwriting became shapes, one object per stroke.";

#[test]
fn it_breaks_into_strokes() {
    let d = dirs();
    let mut s = with_pen(&d);
    // A dot inside a ring is a stroke of its own.
    let id = write(&mut s, &["@b"]);
    let was = ink(obj(&s, id));
    let r = run(&mut s, "object.break_apart", json!({ "ids": [id] }));
    assert_eq!(r["note"], json!(BROKE));
    let parts: Vec<u64> = r["broken"][0]["parts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_u64().unwrap())
        .collect();
    assert_eq!(parts.len(), 3);
    for p in &parts {
        let o = obj(&s, *p);
        assert!(o.handwriting.is_none());
        assert_eq!(o.geometry.len(), 1);
        assert_eq!(o.cut.mode, CutMode::AllLines);
    }
    let all = parts
        .iter()
        .map(|p| ink(obj(&s, *p)))
        .reduce(|a, b| a.union(b))
        .unwrap();
    near_box(all, was, 1e-4);
}

#[test]
fn a_text_and_handwriting_broken_together_say_both() {
    let d = dirs();
    let mut s = common::text_session(&d);
    give_pen(&mut s);
    let id = write(&mut s, &["ab"]);
    let text = run(
        &mut s,
        "object.text",
        json!({ "text": "ab", "at": { "x": 20.0, "y": 20.0 } }),
    )["id"]
        .as_u64()
        .unwrap();
    let r = run(&mut s, "object.break_apart", json!({ "ids": [text, id] }));
    assert_eq!(
        r["note"],
        json!(format!(
            "The text became shapes, one object per letter. {BROKE}"
        ))
    );
}

// ---------------------------------------------------------------- job and check

#[test]
fn a_job_draws_each_stroke_once() {
    let d = dirs();
    let mut s = with_pen(&d);
    run(&mut s, "steps.set", json!({ "id": 1, "tool": "pen" }));
    let words = ["An0 o@", "bis"];
    let id = write(&mut s, &words);
    // What the pen wrote, in mm: a letter is 10 mm high.
    let lengths: Vec<f64> = words
        .iter()
        .flat_map(|w| scribble(w).paths.to_vec())
        .map(|p| {
            p.windows(2)
                .map(|w| 10.0 * (w[1][0] - w[0][0]).hypot(w[1][1] - w[0][1]))
                .sum()
        })
        .collect();
    assert_eq!(lengths.len(), 9);
    let input = JobInput::of(&s).unwrap();
    let cut = input.cut_geometry();
    let pieces = cut.pieces(ObjectId(id));
    assert_eq!(pieces.len(), lengths.len());
    for (i, length) in lengths.iter().enumerate() {
        let of: Vec<_> = pieces.iter().filter(|p| p.source == Some(i)).collect();
        assert_eq!(of.len(), 1, "stroke {i}");
        let drawn = of[0].path.perimeter(1e-4);
        assert!(
            (drawn - length).abs() < 0.05,
            "stroke {i}: {drawn} is not {length}"
        );
    }
}

#[test]
fn the_check_takes_it_for_pen_strokes() {
    let d = dirs();
    let mut s = with_pen(&d);
    // Small rings close to each other: what a drawing would be warned of.
    let id = write_at(&mut s, &["oo oo"], 50.0, 60.0, 4.0);
    // Cut options a file holds are set again, so these cannot happen.
    let o = job_object(&s, id);
    assert!(o.handwriting && !o.text);
    let report = report::check(&JobInput::of(&s).unwrap(), None);
    for issue in &report.issues {
        assert!(
            !matches!(
                issue.code,
                Code::Hairline | Code::StrokesCutOnce | Code::OpenPaths
            ),
            "{issue:?}"
        );
        assert!(!issue.hint.contains("Edit shapes"), "{issue:?}");
        assert!(!issue.hint.contains("Close the gaps"), "{issue:?}");
    }
}

#[test]
fn a_stroke_that_nearly_closes_is_no_open_shape() {
    let d = dirs();
    let mut s = session(&d);
    let writer: LineWriter = Arc::new(|_, _, _, _| {
        let mut almost = ring(0.0);
        almost.pop();
        Ok(Strokes {
            paths: Arc::new(vec![almost]),
            hard_to_read: false,
        })
    });
    s.handwriter = Arc::new(Handwriter::made_up("pen", writer));
    let id = write(&mut s, &["c"]);
    let report = report::check(&JobInput::of(&s).unwrap(), None);
    assert!(
        report.issues.iter().all(|i| i.code != Code::OpenPaths),
        "{:?}",
        report.issues
    );
    // The same strokes as a drawing are asked about.
    run(&mut s, "object.text_to_paths", json!({ "ids": [id] }));
    let report = report::check(&JobInput::of(&s).unwrap(), None);
    assert!(
        report.issues.iter().any(|i| i.code == Code::OpenPaths),
        "{:?}",
        report.issues
    );
}

const FOR_A_PEN: &str = "Handwriting is made for a pen. A blade only cuts along the strokes.";
const USE_OFFSET: &str = "To write them with a pen, move them into a step whose tool is a pen. To cut the words out of vinyl, use Offset: it gives the strokes a thickness.";

/// The hint while the project has one step.
const USE_OFFSET_ONE: &str = "To write them with a pen, set Tool to Pen in the Job card in Layout (click on the empty mat), or move them into a new step with a pen. To cut the words out of vinyl, use Offset: it gives the strokes a thickness.";

/// What the check says of handwriting under a blade: the objects of each
/// finding.
fn under_a_blade(s: &Session, ids: Option<&[ObjectId]>) -> Vec<Vec<u64>> {
    let report = report::check(&JobInput::of(s).unwrap(), ids);
    let found = report.issues.iter();
    found
        .filter(|i| i.code == Code::HandwritingBlade)
        .map(|i| {
            assert_eq!(i.severity, report::Severity::Info);
            let hint = match s.doc().document.job.steps.len() {
                1 => USE_OFFSET_ONE,
                _ => USE_OFFSET,
            };
            assert_eq!((&*i.message, &*i.hint), (FOR_A_PEN, hint));
            i.object_ids.clone()
        })
        .collect()
}

#[test]
fn a_blade_step_says_that_handwriting_is_for_a_pen() {
    let d = dirs();
    let mut s = with_pen(&d);
    let a = write_at(&mut s, &["Anna"], 40.0, 60.0, 10.0);
    let b = write_at(&mut s, &["Ben"], 40.0, 120.0, 10.0);
    // One finding for both; a check of one object names that one.
    assert_eq!(under_a_blade(&s, None), [vec![a, b]]);
    assert_eq!(under_a_blade(&s, Some(&[ObjectId(b)])), [vec![b]]);
    // The one in another step has its own.
    let step = add_step(&mut s);
    run(
        &mut s,
        "object.set_step",
        json!({ "ids": [b], "step": step }),
    );
    assert_eq!(under_a_blade(&s, None), [vec![a], vec![b]]);
    // It stops no send.
    let preview = run(&mut s, "job.preview", json!({}));
    assert_eq!(preview["ready"], true, "{preview}");
    // A pen draws it as it is made.
    run(&mut s, "steps.set", json!({ "id": 1, "tool": "pen" }));
    assert_eq!(under_a_blade(&s, None), [vec![b]]);
    run(&mut s, "steps.set", json!({ "id": step, "tool": "pen" }));
    assert_eq!(under_a_blade(&s, None), [[0; 0]; 0]);
}

#[test]
fn handwriting_that_no_blade_cuts_gets_no_note() {
    let d = dirs();
    let mut s = with_pen(&d);
    let id = write(&mut s, &["Anna"]);
    let none = [[0; 0]; 0];
    for key in ["visible", "cut_enabled"] {
        flag(&mut s, id, key, false);
        assert_eq!(under_a_blade(&s, None), none, "{key}");
        flag(&mut s, id, key, true);
    }
    assert_eq!(under_a_blade(&s, None), [vec![id]]);
    // An outline is cut in its place.
    offset(&mut s, id, 2.0);
    assert_eq!(under_a_blade(&s, None), none);
}

fn flag(s: &mut Session, id: u64, key: &str, on: bool) {
    let o = obj_mut(s, id);
    match key {
        "visible" => o.visible = on,
        _ => o.cut_enabled = on,
    }
}

/// New words keep the size, so they may reach over the mat.
#[test]
fn longer_words_off_the_mat_get_the_usual_warning() {
    let d = dirs();
    let mut s = with_pen(&d);
    let id = write_at(&mut s, &["Anna"], 100.0, 60.0, 20.0);
    let off = |s: &Session| {
        let report = report::check(&JobInput::of(s).unwrap(), None);
        let mut issues = report.issues.iter();
        issues.any(|i| i.code == Code::OutsideArea && i.object_ids == [id])
    };
    assert!(!off(&s));
    new_words(&mut s, id, &["Congratulations, Anna"]);
    assert_eq!(size_now(obj(&s, id)), 20.0);
    assert!(off(&s));
}

#[test]
fn the_descriptions_name_handwriting() {
    for id in [
        "object.reload",
        "object.shapes",
        "shape.move",
        "shape.scale",
        "shape.rotate",
        "shape.hide",
        "shape.show",
        "shape.reset",
        "object.set_line_style",
        "shape.set_line_style",
        "shape.move_to_step",
    ] {
        let text = flatcraft_engine::registry::get(id).unwrap().description();
        assert!(text.contains("handwriting"), "{id}");
    }
}

// ---------------------------------------------------------------- elsewhere

#[test]
fn it_has_no_file_colours() {
    let d = dirs();
    let mut s = with_pen(&d);
    let id = write(&mut s, &["ab"]);
    assert_eq!(
        refused(&mut s, "object.split_by_colour", json!({ "ids": [id] })),
        flatcraft_engine::colours::NO_COLOURS
    );
}

#[test]
fn words_go_to_the_clipboard() {
    let d = dirs();
    let mut s = common::text_session(&d);
    give_pen(&mut s);
    let id = write(&mut s, &["Liebe Anna,", "", "bis bald"]);
    let out = snapshot(&s, &[id]).unwrap().outgoing();
    assert_eq!(out.text.as_deref(), Some("Liebe Anna,\n\nbis bald"));
    let text = run(
        &mut s,
        "object.text",
        json!({ "text": "Box", "at": { "x": 20.0, "y": 20.0 } }),
    )["id"]
        .as_u64()
        .unwrap();
    let out = snapshot(&s, &[id, text]).unwrap().outgoing();
    assert_eq!(out.text.as_deref(), Some("Liebe Anna,\n\nbis bald\n\nBox"));
}

#[test]
fn copies_are_placed_again_when_the_words_change() {
    let d = dirs();
    let mut s = with_pen(&d);
    let id = write_at(&mut s, &["ab"], 10.0, 20.0, 8.0);
    let g = run(
        &mut s,
        "group.auto_copy",
        json!({ "id": id, "frame": { "x": 0.0, "y": 0.0, "w": 100.0, "h": 60.0 }, "count": null }),
    )["group_id"]
        .as_u64()
        .unwrap();
    let count = |s: &Session| s.doc().document.tree().leaves_of(ObjectId(g)).len();
    let was = count(&s);
    // Three lines take more room than one, so fewer fit.
    new_words(&mut s, id, &["ab", "ab", "ab"]);
    assert!(count(&s) < was);
}

#[test]
fn a_unit_of_two_takes_new_words() {
    let d = dirs();
    let mut s = with_pen(&d);
    let id = write_at(&mut s, &["Anna"], 10.0, 20.0, 8.0);
    // Resized, so the next write brings its scale back to 1.
    run(
        &mut s,
        "object.scale",
        json!({ "ids": [id], "factor": 1.5 }),
    );
    let other = write_at(&mut s, &["ab"], 10.0, 40.0, 8.0);
    let unit = run(&mut s, "object.group", json!({ "ids": [id, other] }))["group_id"]
        .as_u64()
        .unwrap();
    run(
        &mut s,
        "group.auto_copy",
        json!({ "id": unit, "frame": { "x": 0.0, "y": 0.0, "w": 200.0, "h": 200.0 }, "count": 2 }),
    );
    new_words(&mut s, id, &["Liebe Anna"]);
    assert_eq!(words(&s, id), "Liebe Anna");
    run(
        &mut s,
        "object.set_handwriting",
        json!({ "id": id, "size_mm": 5.0 }),
    );
    assert_eq!(size_now(obj(&s, id)), 5.0);
}

#[test]
fn a_name_with_its_outline_in_a_unit_takes_new_words() {
    let d = dirs();
    let mut s = with_pen(&d);
    let id = write_at(&mut s, &["Anna"], 20.0, 20.0, 8.0);
    let outline = offset(&mut s, id, 1.0);
    let g = run(&mut s, "object.group", json!({ "ids": [id, outline] }))["group_id"]
        .as_u64()
        .unwrap();
    run(
        &mut s,
        "group.auto_copy",
        json!({ "id": g, "frame": { "x": 0.0, "y": 0.0, "w": 200.0, "h": 200.0 }, "count": 2 }),
    );
    new_words(&mut s, id, &["Liebe Anna"]);
    near_box(
        ink(obj(&s, outline)),
        ink(obj(&s, id)).inflate(1.0, 1.0),
        0.05,
    );
}

// ---------------------------------------------------------------- the project file

#[test]
fn an_open_sets_the_cut_options_again_and_says_nothing_of_fonts() {
    let d = dirs();
    let mut s = with_pen(&d);
    let id = write(&mut s, &["ab"]);
    let was = obj(&s, id).clone();
    let path = save(&mut s, &d);
    Archive::edit(&path, |ar| {
        let o = &mut ar.project["objects"][0];
        o["cut"]["mode"] = json!("object_outlines");
        o["cut"]["strokes"] = json!("outline");
        o["cut"]["auto_threshold_mm"] = json!(2.0);
        // Bounds that do not fit the source, as other fonts would give.
        o["local_bounds_mm"]["x1"] = json!(o["local_bounds_mm"]["x1"].as_f64().unwrap() + 5.0);
    })
    .unwrap();
    let (s2, warnings) = open(&d, &path);
    assert_eq!(warnings, Vec::<String>::new());
    assert_eq!(obj(&s2, id).cut, was.cut);
}

#[test]
fn handwriting_with_shape_changes_opens_as_a_drawing() {
    let d = dirs();
    let mut s = with_pen(&d);
    let id = write(&mut s, &["ab"]);
    let path = save(&mut s, &d);
    // Only somebody's own edit of the file can give it both.
    let edits = {
        let mut drawing = with_pen(&d);
        let other = write(&mut drawing, &["ab"]);
        run(
            &mut drawing,
            "object.text_to_paths",
            json!({ "ids": [other] }),
        );
        run(
            &mut drawing,
            "shape.move",
            json!({ "id": other, "shapes": [{ "shape": 1 }], "dy_mm": 3.0 }),
        );
        let moved = ink(obj(&drawing, other));
        let path = drawing_path(&d);
        run(&mut drawing, "project.save", json!({ "path": path }));
        let o = Archive::read(&path).unwrap().project["objects"][0].clone();
        (o, moved)
    };
    let (drawing, moved) = edits;
    Archive::edit(&path, |ar| {
        let o = &mut ar.project["objects"][0];
        for key in ["shapes", "transform", "local_bounds_mm", "frame_mm"] {
            o[key] = drawing[key].clone();
        }
    })
    .unwrap();
    let (mut s2, warnings) = open(&d, &path);
    assert_eq!(
        warnings,
        [
            "'ab' had both handwriting and shape changes, so it is now a plain drawing with those changes."
        ]
    );
    assert!(obj(&s2, id).handwriting.is_none());
    assert!(matches!(&obj(&s2, id).source, Source::Svg { name, .. } if name == "ab.svg"));
    near_box(ink(obj(&s2, id)), moved, 1e-4);
    run(&mut s2, "object.shapes", json!({ "id": id }));
}

fn drawing_path(d: &Dirs) -> std::path::PathBuf {
    d.out.path().join("drawing.flatcraft")
}
