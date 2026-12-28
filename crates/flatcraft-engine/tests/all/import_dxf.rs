//! DXF drawings: their true size, the unit a file does not name, what is
//! left out, and reading the file again.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use flatcraft_core::document::{Object, Source};
use flatcraft_engine::commands::sources::{IMPORT_TYPES, is_importable};
use flatcraft_engine::cut_list::take;
use flatcraft_engine::session::{CommandError, Origin, Session, UnlockedHook};
use flatcraft_engine::unlocked;
use serde_json::{Value, json};

use crate::common::{Dirs, cut_lines, dirs, run, session};
use crate::cut_list_jobs::Bench;
use crate::cut_list_sheet::{PLAIN, Shop};

const NONE: &str = "";
const MM: &str = "9 $INSUNITS, 70 4";
const INCH: &str = "9 $INSUNITS, 70 1";
const CM: &str = "9 $INSUNITS, 70 5";

/// The lines of a DXF for `code value` pairs with a comma between them.
fn pairs(short: &str) -> String {
    let pairs = short.split(',').map(str::trim).filter(|p| !p.is_empty());
    pairs
        .map(|p| p.split_once(' ').unwrap_or((p, "")))
        .map(|(code, value)| format!("{code}\n{value}\n"))
        .collect()
}

/// A drawing with a header, layers and entities.
fn drawing(header: &str, layers: &str, entities: &str) -> String {
    pairs(&format!(
        "0 SECTION, 2 HEADER, {header}, 0 ENDSEC,
         0 SECTION, 2 TABLES, 0 TABLE, 2 LAYER, 70 1, {layers}, 0 ENDTAB, 0 ENDSEC,
         0 SECTION, 2 ENTITIES, {entities}, 0 ENDSEC, 0 EOF"
    ))
}

fn line(x0: f64, y0: f64, x1: f64, y1: f64, more: &str) -> String {
    format!("0 LINE, 8 0, 10 {x0}, 20 {y0}, 11 {x1}, 21 {y1}, {more},")
}

/// A closed rectangle.
fn rect(w: f64, h: f64) -> String {
    format!(
        "0 LWPOLYLINE, 8 0, 90 4, 70 1, 10 0, 20 0, 10 {w}, 20 0, 10 {w}, 20 {h}, 10 0, 20 {h},"
    )
}

/// A file with one rectangle.
fn file(header: &str, w: f64, h: f64) -> String {
    drawing(header, "", &rect(w, h))
}

fn write(d: &Dirs, name: &str, text: impl AsRef<[u8]>) -> PathBuf {
    let path = d.out.path().join(name);
    std::fs::write(&path, text).unwrap();
    path
}

fn objects(s: &Session) -> &[Object] {
    &s.doc().document.objects
}

/// Width and height of every object, in mm.
#[track_caller]
fn assert_sizes(s: &Session, want: &[[f64; 2]]) {
    let got: Vec<[f64; 2]> = objects(s)
        .iter()
        .map(|o| [o.local_bounds.width(), o.local_bounds.height()])
        .collect();
    let near = |a: &[f64; 2], b: &[f64; 2]| (0..2).all(|i| (a[i] - b[i]).abs() < 0.01);
    assert!(
        got.len() == want.len() && got.iter().zip(want).all(|(a, b)| near(a, b)),
        "{got:?} instead of {want:?}"
    );
}

/// The unit the object keeps, as it is saved.
fn answer(o: &Object) -> Value {
    assert!(matches!(o.source, Source::Dxf { .. }), "{:?}", o.source);
    serde_json::to_value(&o.source).unwrap()["Dxf"]["unit"].clone()
}

fn texts(v: &Value) -> Vec<String> {
    let text = |w: &Value| w.as_str().unwrap().to_string();
    v.as_array().unwrap().iter().map(text).collect()
}

/// The error of a command, which changed nothing.
#[track_caller]
fn refused(s: &mut Session, id: &str, params: Value) -> String {
    let state = |s: &Session| {
        let objects = serde_json::to_value(objects(s)).unwrap();
        (objects, s.doc().undo.undo_len(), s.doc().dirty)
    };
    let before = state(s);
    let e = s.execute(id, params, Origin::User).unwrap_err().to_string();
    assert_eq!(before, state(s), "{e}");
    e
}

/// The codes and messages of the parts a report says were left out.
fn left_out(v: &Value) -> Vec<String> {
    let issues = v["report"]["issues"].as_array().unwrap().iter();
    issues
        .filter(|i| i["code"] == "parts_left_out")
        .map(|i| {
            assert!(!i["hint"].as_str().unwrap().is_empty(), "{i}");
            i["message"].as_str().unwrap().to_string()
        })
        .collect()
}

#[test]
fn dxf_is_a_type_that_can_be_imported() {
    assert!(is_importable(Path::new("a.DXF")));
    let dxf = IMPORT_TYPES.iter().find(|t| t.extensions == ["dxf"]);
    assert_eq!(dxf.unwrap().name, "DXF");
}

#[test]
fn the_file_names_its_unit() {
    let d = dirs();
    let mut s = session(&d);
    for (header, w) in [(MM, 120.0), (INCH, 3048.0), (CM, 1200.0)] {
        let path = write(&d, "bracket.dxf", file(header, 120.0, 80.0));
        let r = run(&mut s, "object.import", json!({ "path": path }));
        let o = objects(&s).last().unwrap();
        assert_eq!((o.name.as_str(), answer(o)), ("bracket", Value::Null));
        assert!(o.link.is_some());
        assert_eq!(r["id"], o.id.0);
        assert_sizes(&s, &[[w, w / 1.5]]);
        run(&mut s, "edit.undo", json!({}));
    }
    // The file knows better than the one who asks.
    let path = write(&d, "bracket.dxf", file(MM, 120.0, 80.0));
    let r = run(
        &mut s,
        "object.import",
        json!({ "path": path, "unit": "in" }),
    );
    assert_sizes(&s, &[[120.0, 80.0]]);
    assert_eq!(answer(&objects(&s)[0]), Value::Null);
    assert_eq!(
        texts(&r["warnings"]),
        ["The file says it is drawn in mm, so the unit you gave (inches) was not used."]
    );
    // Nothing to say when both agree.
    let r = run(
        &mut s,
        "object.import",
        json!({ "path": path, "unit": "mm" }),
    );
    assert_eq!(r["warnings"], json!([]));
    assert_eq!(answer(&objects(&s)[1]), Value::Null);
}

#[test]
fn no_unit_is_refused_with_both_sizes() {
    let d = dirs();
    let mut s = session(&d);
    let path = write(&d, "bracket.dxf", file(NONE, 120.0, 80.0));
    let sizes = "120 x 80 mm (4.72 x 3.15 in) or 120 x 80 in (3048 x 2032 mm)";
    let e = refused(&mut s, "object.import", json!({ "path": path }));
    assert!(e.contains(sizes) && e.contains("bracket.dxf"), "{e}");
    assert!(e.contains("unit"), "{e}");
    // The window asks with the size, not with the text.
    let e = s.execute("object.import", json!({ "path": path }), Origin::User);
    let Err(CommandError::UnitMissing { size, .. }) = e else {
        panic!("{e:?}");
    };
    assert!((size[0] - 120.0).abs() < 1e-9 && (size[1] - 80.0).abs() < 1e-9);
    // Asking for its one page is the same question.
    let e = refused(
        &mut s,
        "object.import",
        json!({ "path": path, "pages": "all" }),
    );
    assert!(e.contains(sizes), "{e}");

    // Of several files the others come, and the size is there as numbers.
    let named = write(&d, "named.dxf", file(MM, 30.0, 20.0));
    for params in [
        json!({ "paths": [path, named] }),
        json!({ "files": [{ "path": path }, { "path": named }] }),
    ] {
        let r = run(&mut s, "object.import", params);
        assert_eq!(r["imported"].as_array().unwrap().len(), 1, "{r}");
        let failed = r["failed"].as_array().unwrap();
        assert_eq!(failed.len(), 1, "{r}");
        assert_eq!(failed[0]["path"], json!(path));
        let size = failed[0]["size_in_units"].as_array().unwrap();
        assert!((size[0].as_f64().unwrap() - 120.0).abs() < 1e-9, "{r}");
        assert!((size[1].as_f64().unwrap() - 80.0).abs() < 1e-9, "{r}");
        let reason = failed[0]["reason"].as_str().unwrap();
        assert!(reason.contains(sizes), "{reason}");
        assert!(reason.contains("bracket.dxf"), "{reason}");
    }
    // Another failure has no size.
    let bad = write(&d, "bad.dxf", "no drawing");
    let r = run(&mut s, "object.import", json!({ "paths": [bad] }));
    assert_eq!(r["failed"][0].get("size_in_units"), None, "{r}");
}

#[test]
fn mm_and_inches_give_the_right_size() {
    let d = dirs();
    let mut s = session(&d);
    let path = write(&d, "a.dxf", file(NONE, 12.5, 8.0));
    let mm = json!({ "path": path, "unit": "mm" });
    let r = run(&mut s, "object.import", mm);
    assert_eq!(r["warnings"], json!([]));
    run(
        &mut s,
        "object.import",
        json!({ "path": path, "unit": "in" }),
    );
    let (small, large) = ([12.5, 8.0], [317.5, 203.2]);
    assert_sizes(&s, &[small, large]);
    let units: Vec<Value> = objects(&s).iter().map(answer).collect();
    assert_eq!(units, [json!("mm"), json!("in")]);

    // Each file has its own answer; with paths one counts for all.
    let r = run(
        &mut s,
        "object.import",
        json!({ "files": [{ "path": path, "unit": "in" }, { "path": path, "unit": "mm" }] }),
    );
    assert_eq!(r["failed"], json!([]), "{r}");
    let r = run(
        &mut s,
        "object.import",
        json!({ "paths": [path, path], "unit": "in" }),
    );
    assert_eq!(r["failed"], json!([]), "{r}");
    assert_sizes(&s, &[small, large, large, small, large, large]);
    let both = json!({ "files": [{ "path": path }], "unit": "in" });
    let e = refused(&mut s, "object.import", both);
    assert!(e.contains("give unit in each entry of files"), "{e}");
    let e = refused(
        &mut s,
        "object.import",
        json!({ "path": path, "unit": "cm" }),
    );
    assert!(e.contains("mm") && e.contains("in"), "{e}");
}

/// Off the session lock, as the window and the MCP server run it: the
/// drawing is recorded, and replayed when the document changed meanwhile.
#[test]
fn a_drawing_lands_in_a_document_that_changed_meanwhile() {
    let d = dirs();
    let mut s = session(&d);
    let other = write(&d, "other.dxf", file(MM, 10.0, 10.0));
    let path = write(&d, "a.dxf", file(NONE, 2.0, 1.0));
    let id = run(&mut s, "object.import", json!({ "path": other }))["id"].clone();
    let calls = Arc::new(AtomicUsize::new(0));
    let s = Arc::new(Mutex::new(s));
    let (session, counted) = (Arc::downgrade(&s), calls.clone());
    s.lock().unwrap().unlocked_hook = Some(UnlockedHook(Arc::new(move |_: &str| {
        counted.fetch_add(1, Ordering::SeqCst);
        let s = session.upgrade().unwrap();
        let params = json!({ "ids": [id], "dx_mm": 1.0 });
        run(&mut s.lock().unwrap(), "object.move", params);
    })));
    let params = json!({ "path": path, "unit": "in" });
    unlocked::execute(&s, "object.import", params, Origin::Agent).unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_sizes(&s.lock().unwrap(), &[[10.0, 10.0], [50.8, 25.4]]);
    // Read again, which looks at the old file and the new one.
    write(&d, "other.dxf", file(NONE, 20.0, 10.0));
    write(&d, "a.dxf", file(MM, 3.0, 1.0));
    let r = unlocked::execute(&s, "object.reload", json!({}), Origin::Agent).unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    assert_eq!(texts(&r["warnings"]).len(), 2, "{r}");
    assert_sizes(&s.lock().unwrap(), &[[20.0, 10.0], [3.0, 1.0]]);
}

#[test]
fn reload_keeps_the_answer() {
    let d = dirs();
    let mut s = session(&d);
    let path = write(&d, "a.dxf", file(NONE, 2.0, 1.0));
    let r = run(
        &mut s,
        "object.import",
        json!({ "path": path, "unit": "in" }),
    );
    let id = r["id"].clone();
    write(&d, "a.dxf", file(NONE, 3.0, 1.0));
    let r = run(&mut s, "object.reload", json!({}));
    assert_eq!((&r["reloaded"], &r["warnings"]), (&json!([id]), &json!([])));
    assert_sizes(&s, &[[76.2, 25.4]]);
    assert_eq!(answer(&objects(&s)[0]), json!("in"));

    // Saved and opened: no question, the same size.
    let project = d.out.path().join("p.flatcraft");
    run(&mut s, "project.save", json!({ "path": project }));
    let mut s = session(&d);
    let r = run(&mut s, "project.open", json!({ "path": project }));
    assert_eq!(r["warnings"], json!([]), "{r}");
    assert_sizes(&s, &[[76.2, 25.4]]);
    // The file is found again after that.
    write(&d, "a.dxf", file(NONE, 4.0, 1.0));
    run(&mut s, "object.reload", json!({}));
    assert_sizes(&s, &[[101.6, 25.4]]);
    // So it is under another name, which must be a DXF.
    let other = write(&d, "b.dxf", file(NONE, 5.0, 1.0));
    let relink = |path: &Path| json!({ "id": id, "path": path });
    let r = run(&mut s, "object.relink", relink(&other));
    assert_eq!(r["reloaded"], json!([id]), "{r}");
    assert_sizes(&s, &[[127.0, 25.4]]);
    let svg = write(&d, "b.svg", "<svg/>");
    let e = refused(&mut s, "object.relink", relink(&svg));
    assert!(e.contains("a DXF drawing; pick a .dxf file"), "{e}");
}

#[test]
fn reload_when_the_file_names_a_unit_now() {
    let d = dirs();
    let mut s = session(&d);
    let path = write(&d, "a.dxf", file(NONE, 2.0, 1.0));
    let params = json!({ "path": path, "unit": "in" });
    run(&mut s, "object.import", params);
    let id = objects(&s)[0].id.0;
    let mut reload = |header: &str, w: f64| {
        write(&d, "a.dxf", file(header, w, 1.0));
        let r = run(&mut s, "object.reload", json!({}));
        let size = objects(&s)[0].local_bounds.width();
        let warnings = texts(&r["warnings"]);
        assert!(warnings.len() <= 1, "{r}");
        let warning = warnings.first().cloned().unwrap_or_default();
        let reloaded = r["reloaded"] == json!([id]);
        assert_eq!(r["failed"] == json!([id]), !reloaded, "{r}");
        (
            (size * 100.0).round() / 100.0,
            warning,
            answer(&objects(&s)[0]),
        )
    };
    let none = String::new();
    // The file wins, and it is said.
    let follows = |now: &str, before: &str| {
        format!(
            "a (id {id}): the file says now that it is drawn in {now}, not in {before} as before, so the size follows it"
        )
    };
    assert_eq!(reload(MM, 3.0), (3.0, follows("mm", "inches"), Value::Null));
    assert_eq!(reload(MM, 4.0), (4.0, none.clone(), Value::Null));
    // It names none any more: as before, said once.
    let keeps = format!(
        "a (id {id}): the file does not say any more what it is drawn in, so it is still read in mm"
    );
    assert_eq!(reload(NONE, 5.0), (5.0, keeps, json!("mm")));
    assert_eq!(reload(NONE, 6.0), (6.0, none.clone(), json!("mm")));
    // The same unit as the answer changes nothing.
    assert_eq!(reload(MM, 7.0), (7.0, none, Value::Null));
    assert_eq!(reload(CM, 8.0), (80.0, follows("cm", "mm"), Value::Null));
    // Neither mm nor inches: no guess, the object stays.
    let (size, warning, unit) = reload(NONE, 9.0);
    assert_eq!((size, unit), (80.0, Value::Null));
    assert_eq!(
        warning,
        format!(
            "a (id {id}): the file does not say any more what it is drawn in, before it was cm, so the object was kept as it was. Save the file again with its unit, or import it again."
        )
    );
}

/// Nothing was drawn, so there never was a unit.
#[test]
fn reload_of_an_empty_drawing_without_a_unit() {
    let d = dirs();
    let mut s = session(&d);
    let path = write(&d, "a.dxf", drawing(NONE, "", "0 TEXT, 8 0, 1 a"));
    let id = run(&mut s, "object.import", json!({ "path": path }))["id"].clone();
    write(&d, "a.dxf", file(NONE, 3.0, 1.0));
    let r = run(&mut s, "object.reload", json!({}));
    assert_eq!(r["failed"], json!([id]), "{r}");
    assert_eq!(
        texts(&r["warnings"]),
        [format!(
            "a (id {id}): the file does not say what it is drawn in, so the object was kept as it was. Save the file again with its unit, or import it again."
        )]
    );
}

/// An SVG object cannot become a DXF, and a DXF without a unit that is
/// given to an object with one follows the object.
#[test]
fn relink_follows_the_rules_of_reload() {
    let d = dirs();
    let mut s = session(&d);
    let path = write(&d, "a.dxf", file(INCH, 2.0, 1.0));
    run(&mut s, "object.import", json!({ "path": path }));
    let id = objects(&s)[0].id.0;
    let plain = write(&d, "b.dxf", file(NONE, 3.0, 1.0));
    let r = run(&mut s, "object.relink", json!({ "id": id, "path": plain }));
    assert_sizes(&s, &[[76.2, 25.4]]);
    assert!(
        texts(&r["warnings"])[0].contains("still read in inches"),
        "{r}"
    );
    let bad = write(&d, "bad.dxf", "no drawing");
    refused(&mut s, "object.relink", json!({ "id": id, "path": bad }));
}

#[test]
fn left_out_parts_are_in_the_report() {
    let d = dirs();
    let mut s = session(&d);
    let hidden = "0 LAYER, 2 Off, 70 0, 62 -1";
    let few = "0 TEXT, 8 0, 1 a, 0 TEXT, 8 0, 1 b, 0 MTEXT, 8 0, 1 c, 0 POINT, 8 0, 10 0, 20 0,
               0 LINE, 8 Off, 10 0, 20 0, 11 5, 21 5, 0 CIRCLE, 8 Off, 10 0, 20 0, 40 1,";
    let path = write(&d, "a.dxf", drawing(MM, hidden, &(rect(9.0, 9.0) + few)));
    let r = run(&mut s, "object.import", json!({ "path": path }));
    assert_eq!(
        left_out(&r),
        [
            "'a': 3 texts were left out, so they are not cut.",
            "'a': 1 point was left out, so it is not cut.",
            "'a': 2 hidden parts were left out, so they are not cut.",
        ],
        "{r}"
    );
    assert_eq!(texts(&r["warnings"]).len(), 3, "{r}");

    // Every kind, and the same when the file is read again.
    let all = "0 TEXT, 8 0, 1 a, 0 DIMENSION, 8 0, 2 x, 0 LEADER, 8 0, 0 HATCH, 8 0, 0 IMAGE, 8 0,
               0 3DFACE, 8 0, 0 POINT, 8 0, 0 POINT, 8 0, 0 LINE, 8 Off, 10 0, 20 0, 11 5, 21 5,
               0 RAY, 8 0, 0 XLINE, 8 0,";
    write(&d, "a.dxf", drawing(MM, hidden, &(rect(9.0, 9.0) + all)));
    let r = run(&mut s, "object.reload", json!({}));
    let want = [
        "1 text was left out, so it is not cut",
        "2 dimensions were left out, so they are not cut",
        "1 hatched area was left out, so it is not cut",
        "1 picture was left out, so it is not cut",
        "1 3D part was left out, so it is not cut",
        "2 points were left out, so they are not cut",
        "1 hidden part was left out, so it is not cut",
        "2 other parts were left out, so they are not cut",
    ];
    assert_eq!(left_out(&r), want.map(|w| format!("'a': {w}.")), "{r}");

    // Nothing that is drawn: what there is instead, and no question.
    let path = write(&d, "b.dxf", drawing(NONE, "", "0 TEXT, 8 0, 1 a"));
    let r = run(&mut s, "object.import", json!({ "path": path }));
    let warnings = texts(&r["warnings"]);
    assert!(warnings.iter().any(|w| w.contains("no visible paths")));
    assert_eq!(
        left_out(&r),
        ["'b': 1 text was left out, so it is not cut."],
        "{r}"
    );
    // Moved beside the design, the report still has them.
    let params = json!({ "path": d.out.path().join("a.dxf"), "place": "beside" });
    let r = run(&mut s, "object.import", params);
    assert_eq!(left_out(&r).len(), 8, "{r}");
}

#[test]
fn two_colours_offer_steps() {
    let d = dirs();
    let mut s = session(&d);
    let layers = "0 LAYER, 2 Cut, 70 0, 62 1, 0 LAYER, 2 Fold, 70 0, 62 5";
    let entities = line(0.0, 0.0, 50.0, 0.0, "").replace("8 0", "8 Cut")
        + &line(0.0, 9.0, 50.0, 9.0, "").replace("8 0", "8 Fold");
    let path = write(&d, "a.dxf", drawing(MM, layers, &entities));
    let r = run(&mut s, "object.import", json!({ "path": path }));
    let colours: Vec<&str> = r["colours"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["colour"].as_str().unwrap())
        .collect();
    assert_eq!(colours, ["#FF0000", "#0000FF"], "{r}");
    assert_eq!(r["colour_steps"], 2, "{r}");
    run(
        &mut s,
        "object.split_by_colour",
        json!({ "ids": [r["id"]] }),
    );
    assert_eq!(s.doc().document.job.steps.len(), 2);
}

/// Four lines, two of them drawn backwards, are cut as one outline.
#[test]
fn open_ends_join() {
    let d = dirs();
    let mut s = session(&d);
    let sides = line(0.0, 0.0, 40.0, 0.0, "")
        + &line(40.0, 40.0, 40.0, 0.0, "")
        + &line(40.0, 40.0, 0.0, 40.0, "")
        + &line(0.0, 0.0, 0.0, 40.0, "");
    let path = write(&d, "a.dxf", drawing(MM, "", &sides));
    let r = run(&mut s, "object.import", json!({ "path": path }));
    assert_eq!(r["report"]["issues"], json!([]), "{r}");
    let cut = cut_lines(&s);
    assert_eq!(cut.len(), 1, "{cut:?}");
    let around: f64 = cut[0].windows(2).map(|p| (p[1] - p[0]).hypot()).sum();
    assert!(around > 159.0, "{around}");
}

/// A line that goes out from a corner does not keep the outline open,
/// wherever it is in the file.
#[test]
fn an_outline_with_a_line_at_its_corner_is_closed() {
    let d = dirs();
    let mut s = session(&d);
    let mut parts = [
        line(40.0, 40.0, 60.0, 60.0, ""),
        line(0.0, 0.0, 40.0, 0.0, ""),
        line(40.0, 40.0, 40.0, 0.0, ""),
        line(40.0, 40.0, 0.0, 40.0, ""),
        line(0.0, 0.0, 0.0, 40.0, ""),
    ];
    for _ in 0..parts.len() {
        let path = write(&d, "a.dxf", drawing(MM, "", &parts.concat()));
        run(&mut s, "object.import", json!({ "path": path }));
        let plan = flatcraft_engine::job::build(&s).unwrap().plan;
        let length = |points: &[kurbo::Point]| -> f64 {
            points.windows(2).map(|p| p[0].distance(p[1])).sum()
        };
        let mut cuts: Vec<(bool, f64)> = plan
            .toolpaths
            .iter()
            .map(|t| (t.closed, length(&t.points)))
            .collect();
        cuts.sort_by_key(|c| c.0);
        assert!(!cuts[0].0 && cuts[1].0 && cuts.len() == 2, "{cuts:?}");
        assert!((cuts[0].1 - 20.0 * 2f64.sqrt()).abs() < 0.01, "{cuts:?}");
        // All four sides and the overcut.
        assert!((cuts[1].1 - 160.5).abs() < 0.01, "{cuts:?}");
        run(&mut s, "edit.undo", json!({}));
        parts.rotate_left(1);
    }
}

/// Opening a project never asks. A drawing that is damaged, or has lost its
/// answer, is named like any source that cannot be read.
#[test]
fn a_drawing_that_cannot_be_read_is_named_on_open() {
    let d = dirs();
    let s = session(&d);
    let mut doc = s.doc().document.clone();
    for (name, text) in [
        ("broken", "0\nEOF\n".to_string()),
        ("unknown", file(NONE, 2.0, 1.0)),
        ("fine", file(MM, 2.0, 1.0)),
    ] {
        let source = Source::Dxf {
            name: name.into(),
            bytes: text.into_bytes().into(),
            unit: None,
        };
        doc.add(name.into(), source, vec![]);
    }
    let path = d.out.path().join("p.flatcraft");
    flatcraft_core::project::save(&doc, &path).unwrap();
    let mut s = session(&d);
    let r = run(&mut s, "project.open", json!({ "path": path }));
    let warnings = texts(&r["warnings"]);
    assert_eq!(warnings.len(), 2, "{r}");
    assert!(warnings[0].starts_with("broken: cannot rebuild the shape: "));
    assert!(warnings[1].starts_with("unknown: cannot rebuild the shape: "));
    assert!(warnings[1].contains("2 x 1 mm"), "{r}");
    assert_eq!(objects(&s).len(), 3);
    assert_eq!(objects(&s)[2].geometry.len(), 1);
}

#[test]
fn a_dxf_in_a_cut_list_entry_and_a_past_job() {
    let mut shop = Shop::new("mat-12x12");
    let values = json!({ "id": 1, "speed": 5, "force": 10, "passes": 1 });
    shop.run("steps.set", values);
    let path = write(&shop.d, "a.dxf", file(NONE, 2.0, 1.0));
    let params = json!({ "path": path, "unit": "in" });
    let id = shop.run("object.import", params)["id"].clone();
    let to = json!({ "ids": [id], "x_mm": 30.0, "y_mm": 40.0 });
    shop.run("object.move", to);
    // Off the list, where only the bytes and the answer are kept.
    let sheet = shop.join(&[shop.pick("Rocket", 2)], PLAIN);
    let sizes: Vec<_> = sheet
        .document
        .objects
        .iter()
        .map(|o| o.local_bounds)
        .collect();
    assert_eq!(sizes.len(), 2);
    for b in sizes {
        assert!((b.width() - 50.8).abs() < 0.01 && (b.height() - 25.4).abs() < 0.01);
    }
    // A job of the past goes onto the list and opens as a design.
    let b = Bench::of(shop, "silhouette-cameo-2");
    {
        let mut s = b.lock();
        let doc = s.doc().id();
        s.pick_machine(doc, Some(b.machine.clone()));
    }
    let sent = b.send(json!({}));
    let config = b.d.config.path();
    let put = take::put(&b.s, take::recent(config, &b.last_entry().id)).unwrap();
    let design = flatcraft_engine::cut_list::store::design(config, &put.id).unwrap();
    assert_eq!(answer(&design.objects[0]), json!("in"));
    let project = b.d.out.path().join("past.flatcraft");
    flatcraft_core::project::save(&design, &project).unwrap();
    let mut s = b.lock();
    let r = run(&mut s, "project.open", json!({ "path": project }));
    assert_eq!(r["warnings"], json!([]), "{r}");
    assert_sizes(&s, &[[50.8, 25.4]]);
    drop(s);
    // The same job again.
    let doc = b.lock().doc().id();
    b.lock().pick_machine(doc, Some(b.machine.clone()));
    assert!(b.send(json!({})) == sent);
}
