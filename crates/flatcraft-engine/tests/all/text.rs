//! Text objects: made from words in a font, kept as outlines in a
//! paths-only `text.svg`, and described by `document.state`.

use crate::common;

use std::time::{Duration, Instant};

use common::{dirs, import_svg, run, session, text_session};
use flatcraft_core::document::{ObjectId, Source, StrokeMode};
use flatcraft_core::project::Archive;
use flatcraft_engine::session::{CommandError, Origin, Session};
use flatcraft_engine::text::{self, EMPTY_WORDS, STILL_LOOKING, TOO_MANY_CHARS};
use flatcraft_import::text::library::{FontLibrary, LoadState};
use flatcraft_import::text::testing::fixture_font;
use kurbo::Point;
use serde_json::{Value, json};

/// Makes a text of `words` at 20, 30 with the settings of `extra`, as the
/// person, and returns its id.
fn text(s: &mut Session, words: &str, extra: Value) -> u64 {
    let mut p = json!({ "text": words, "at": { "x": 20.0, "y": 30.0 } });
    for (k, v) in extra.as_object().unwrap() {
        p[k] = v.clone();
    }
    run(s, "object.text", p)["id"].as_u64().unwrap()
}

/// `object.text` as an agent; the error text when it is refused.
fn refused(s: &mut Session, p: Value) -> String {
    match s.execute("object.text", p, Origin::Agent) {
        Ok(v) => panic!("not refused: {v}"),
        Err(e) => e.to_string(),
    }
}

/// The `document.state` entry of object `id`.
fn state_of(s: &mut Session, id: u64) -> Value {
    let st = run(s, "document.state", json!({}));
    st["objects"]
        .as_array()
        .unwrap()
        .iter()
        .find(|o| o["id"] == id)
        .cloned()
        .unwrap_or_else(|| panic!("no object {id} in {st}"))
}

fn near(a: f64, b: f64, tol: f64) -> bool {
    (a - b).abs() <= tol
}

#[test]
fn a_new_session_has_only_the_shipped_fonts() {
    let d = dirs();
    let s = session(&d);
    let fonts = s.fonts();
    assert_eq!(fonts.state(), LoadState::Ready);
    let names: Vec<String> = fonts
        .families_now()
        .iter()
        .map(|f| f.name.clone())
        .collect();
    assert_eq!(names, ["IBM Plex Sans"]);
}

#[test]
fn a_text_is_made_where_the_click_was() {
    let d = dirs();
    let mut s = text_session(&d);
    let id = text(&mut s, "H", json!({}));
    let o = state_of(&mut s, id);
    assert_eq!(o["kind"], "text", "{o}");
    assert_eq!(o["name"], "H");
    assert_eq!(o["text"]["text"], "H");
    assert_eq!(o["text"]["font"]["postscript_name"], "IBMPlexSans-SmBld");
    assert_eq!(o["text"]["font"]["family"], "IBM Plex Sans");
    assert_eq!(o["text"]["font"]["style"], "SemiBold");
    assert_eq!(o["text"]["font_installed"], true);
    assert_eq!(o["text"]["size_mm"], 10.0);
    assert_eq!(o["text"]["align"], "left");
    assert_eq!(o["text"]["draw"], "outline");
    assert_eq!(o["text"]["join_letters"], true);
    assert_eq!(o["text"]["trim_branches"], "auto");
    assert_eq!(o["text"]["single_line"], false);
    let b = &o["bounds_mm"];
    let (x0, y0, y1) = (
        b["x0"].as_f64().unwrap(),
        b["y0"].as_f64().unwrap(),
        b["y1"].as_f64().unwrap(),
    );
    assert!(near(y1 - y0, 10.0, 1e-4), "height {} in {b}", y1 - y0);
    assert!(near(y1, 30.0, 1e-4), "bottom in {b}");
    assert!(near(x0, 20.0 + 82.0 * 10.0 / 698.0, 1e-4), "left in {b}");
    let obj = s.doc().document.get(ObjectId(id)).unwrap();
    let a = text::anchor_on_mat(obj);
    assert!(near(a.x, 20.0, 1e-9) && near(a.y, 30.0, 1e-9), "{a:?}");
    assert_eq!(
        s.doc().selection.iter().map(|i| i.0).collect::<Vec<_>>(),
        [id]
    );
    assert_eq!(s.doc().undo.undo_len(), 1);
}

#[test]
fn the_source_holds_paths_only() {
    let d = dirs();
    let mut s = text_session(&d);
    let id = text(&mut s, "Hi there", json!({}));
    let o = s.doc().document.get(ObjectId(id)).unwrap();
    let Source::Svg { name, bytes } = &o.source else {
        panic!("not an SVG source");
    };
    assert_eq!(name, text::SOURCE_NAME);
    assert_eq!(name, "text.svg");
    assert!(!bytes.windows(4).any(|w| w == b"text"));
    let svg = std::str::from_utf8(bytes).unwrap();
    let elements: Vec<&str> = svg
        .split('<')
        .skip(1)
        .map(|t| {
            t.trim_start_matches('/')
                .split(|c: char| !c.is_ascii_alphanumeric())
                .next()
                .unwrap()
        })
        .collect();
    assert!(elements.contains(&"path"), "{svg}");
    assert!(
        elements.iter().all(|e| *e == "svg" || *e == "path"),
        "{elements:?}"
    );
}

#[test]
fn touching_letters_are_united_unless_join_is_off() {
    let d = dirs();
    let mut s = text_session(&d);
    let joined = text(
        &mut s,
        "HH",
        json!({ "size_mm": 10.0, "letter_spacing_mm": -2.5 }),
    );
    let apart = text(
        &mut s,
        "HH",
        json!({ "size_mm": 10.0, "letter_spacing_mm": -3.0, "join_letters": false }),
    );
    let rings = |s: &Session, id: u64| s.doc().document.get(ObjectId(id)).unwrap().geometry.len();
    assert_eq!(rings(&s, joined), 1);
    assert_eq!(rings(&s, apart), 2);
    assert_eq!(state_of(&mut s, joined)["cut"]["mode"], "object_outlines");
    assert_eq!(state_of(&mut s, apart)["text"]["join_letters"], false);
}

#[test]
fn words_with_nothing_to_draw_are_refused_for_agents() {
    let d = dirs();
    let mut s = text_session(&d);
    let at = json!({ "x": 20.0, "y": 30.0 });
    for blank in ["", "   ", "\n\t"] {
        let e = refused(&mut s, json!({ "text": blank, "at": at }));
        assert!(e.contains(EMPTY_WORDS), "{e}");
    }
    let e = refused(&mut s, json!({ "text": "שלום", "at": at }));
    assert!(
        e.contains("None of these characters is in IBM Plex Sans SemiBold."),
        "{e}"
    );
    assert!(s.doc().document.objects.is_empty());
    assert_eq!(s.doc().undo.undo_len(), 0);
}

#[test]
fn pasted_line_ends_and_tabs_are_cleaned() {
    let d = dirs();
    let mut s = text_session(&d);
    let id = text(&mut s, "a\r\nb\tc", json!({}));
    assert_eq!(state_of(&mut s, id)["text"]["text"], "a\nb c");
    let e = refused(
        &mut s,
        json!({ "text": "a".repeat(2001), "at": { "x": 20.0, "y": 30.0 } }),
    );
    assert!(e.contains(TOO_MANY_CHARS), "{e}");
    // A Windows line end counts as one character once cleaned.
    let words = format!("{}\r\n", "a".repeat(1999));
    text(&mut s, &words, json!({}));
}

#[test]
fn the_next_text_takes_the_last_settings() {
    let d = dirs();
    let mut s = text_session(&d);
    text(&mut s, "One", json!({ "size_mm": 25.0, "align": "right" }));
    let two = text(&mut s, "Two", json!({}));
    let t = &state_of(&mut s, two)["text"];
    assert_eq!(t["size_mm"], 25.0);
    assert_eq!(t["align"], "right");
    let d = s.text_defaults();
    assert_eq!(d.size_mm, 25.0);
    assert_eq!(d.align, flatcraft_core::text::Align::Right);
}

#[test]
fn a_font_is_picked_by_name_or_family_and_style() {
    let d = dirs();
    let mut s = text_session(&d);
    let by_name = text(
        &mut s,
        "Hi",
        json!({ "font": { "postscript_name": "IBMPlexMonoVar-Bold" } }),
    );
    let by_family = text(
        &mut s,
        "Hi",
        json!({ "font": { "family": "IBM Plex Mono Var", "style": "Bold" } }),
    );
    let a = state_of(&mut s, by_name)["text"]["font"].clone();
    let b = state_of(&mut s, by_family)["text"]["font"].clone();
    assert_eq!(a, b);
    assert_eq!(a["family"], "IBM Plex Mono Var");
    assert_eq!(a["style"], "Bold");
    assert_eq!(a["postscript_name"], "IBMPlexMonoVar-Bold");
    let font = |s: &Session, id: u64| {
        s.doc()
            .document
            .get(ObjectId(id))
            .unwrap()
            .text
            .clone()
            .unwrap()
            .font
    };
    assert_eq!(font(&s, by_name), font(&s, by_family));

    let at = json!({ "x": 20.0, "y": 30.0 });
    let e = refused(
        &mut s,
        json!({ "text": "Hi", "at": at, "font": { "postscript_name": "NoSuchFont-Bold" } }),
    );
    assert!(
        e.contains(
            "No installed font is called NoSuchFont-Bold. fonts.list names the fonts on this computer."
        ),
        "{e}"
    );
    let e = refused(
        &mut s,
        json!({ "text": "Hi", "at": at, "font": { "family": "Comic Neue", "style": "Bold" } }),
    );
    assert!(
        e.contains("No installed font is called Comic Neue Bold."),
        "{e}"
    );
}

#[test]
fn a_font_still_loading_is_refused_instead_of_waited_for() {
    // If the command waited for the font, it would never end: the loading is only
    // finished at the end of the test (nextest stops a test that hangs).
    let d = dirs();
    let mut s = text_session(&d);
    let hebrew = json!({ "family": "IBM Plex Sans Hebrew", "style": "Regular" });
    // Made while the font is there.
    let made = text(&mut s, "שלום", json!({ "font": hebrew }));
    let (tx, rx) = std::sync::mpsc::channel();
    s.set_fonts(FontLibrary::loading_until(
        vec![fixture_font("IBMPlexSansHebrew-Regular.ttf")],
        rx,
    ));
    let at = json!({ "x": 20.0, "y": 30.0 });
    let r = s.execute(
        "object.text",
        json!({ "text": "שלום", "at": at, "font": hebrew }),
        Origin::Agent,
    );
    match r {
        Err(CommandError::Refused(why)) => assert_eq!(why, STILL_LOOKING),
        other => panic!("{other:?}"),
    }
    // The shipped default font needs no wait.
    text(
        &mut s,
        "Hi",
        json!({ "font": { "postscript_name": "IBMPlexSans-SmBld" } }),
    );
    assert_eq!(
        state_of(&mut s, made)["text"]["font_installed"],
        Value::Null
    );
    tx.send(()).unwrap();
}

#[test]
fn missing_characters_come_back() {
    let d = dirs();
    let mut s = text_session(&d);
    let r = run(
        &mut s,
        "object.text",
        json!({ "text": "Hiשלום", "at": { "x": 20.0, "y": 30.0 } }),
    );
    assert_eq!(r["missing_chars"], json!(["ש", "ל", "ו", "ם"]));
    assert_eq!(r["wide_letters"], 0);
    let id = r["id"].as_u64().unwrap();
    assert_eq!(
        state_of(&mut s, id)["text"]["missing_chars"],
        json!(["ש", "ל", "ו", "ם"])
    );
}

#[test]
fn a_text_is_cut_once_along_each_letter_edge() {
    let d = dirs();
    let mut s = text_session(&d);
    let id = text(&mut s, "HO", json!({}));
    let before = state_of(&mut s, id);
    assert_eq!(before["cut"]["strokes"], "centre_line", "{before}");
    for p in [
        json!({ "ids": [id], "strokes": "outline" }),
        json!({ "ids": [id], "strokes": "auto" }),
        json!({ "ids": [id], "auto_threshold_mm": 0.05 }),
        json!({ "ids": [id], "strokes": "outline", "auto_threshold_mm": 0.05 }),
    ] {
        match s.execute("object.set_cut_options", p.clone(), Origin::Agent) {
            Err(CommandError::Refused(why)) => assert_eq!(why, text::TEXT_CUT_FIXED, "{p}"),
            other => panic!("{p}: {other:?}"),
        }
    }
    // The mode and the overcut still change; a value it has already is
    // no change.
    run(
        &mut s,
        "object.set_cut_options",
        json!({ "ids": [id], "mode": "merged_outline", "overcut_mm": 1.0,
                "strokes": "centre_line", "auto_threshold_mm": "blade" }),
    );
    let after = state_of(&mut s, id);
    assert_eq!(after["cut"]["mode"], "merged_outline");
    assert_eq!(after["cut"]["strokes"], "centre_line");
    // Each edge is cut once: the box is the ink's, not grown by a stroke.
    assert_eq!(after["bounds_mm"], before["bounds_mm"]);
    let h =
        before["bounds_mm"]["y1"].as_f64().unwrap() - before["bounds_mm"]["y0"].as_f64().unwrap();
    assert!(h < 10.5, "{h}");
}

#[test]
fn a_refused_text_leaves_the_next_settings() {
    let d = dirs();
    let mut s = text_session(&d);
    // Lands more than 1 km from the mat: put back after the command.
    let r = s.execute(
        "object.text",
        json!({ "text": "Far away", "size_mm": 25.0, "align": "right",
                "at": { "x": 1e6, "y": 1e6 } }),
        Origin::Agent,
    );
    match r {
        Err(CommandError::Refused(why)) => assert!(why.contains("1 km"), "{why}"),
        other => panic!("{other:?}"),
    }
    assert!(s.doc().document.objects.is_empty());
    assert_eq!(s.text_defaults(), text::TextDefaults::default());
}

#[test]
fn font_installed_says_whether_the_font_is_here() {
    let d = dirs();
    let mut s = text_session(&d);
    let id = text(
        &mut s,
        "שלום",
        json!({ "font": { "family": "IBM Plex Sans Hebrew", "style": "Regular" } }),
    );
    assert_eq!(state_of(&mut s, id)["text"]["font_installed"], true);
    s.set_fonts(FontLibrary::shipped());
    assert_eq!(state_of(&mut s, id)["text"]["font_installed"], false);
}

#[test]
fn a_wrong_font_or_trim_says_what_it_takes() {
    let d = dirs();
    let mut s = text_session(&d);
    let at = json!({ "x": 20.0, "y": 30.0 });
    for font in [
        json!({ "family": "IBM Plex Sans" }),
        json!({ "family": "IBM Plex Sans", "postscript_name": "IBMPlexSans" }),
        json!({ "name": "IBM Plex Sans" }),
    ] {
        let e = refused(&mut s, json!({ "text": "Hi", "at": at, "font": font }));
        assert!(
            e.contains("font is {postscript_name} or {family, style}"),
            "{e}"
        );
    }
    let e = refused(
        &mut s,
        json!({ "text": "Hi", "at": at, "trim_branches": "12" }),
    );
    assert!(
        e.contains("trim_branches is \"auto\" or a number from 1 to 50"),
        "{e}"
    );
    text(&mut s, "Hi", json!({ "trim_branches": 12.5 }));
    text(&mut s, "Hi", json!({ "trim_branches": "auto" }));
}

// ---------------------------------------------------------------- object.set_text

/// `object.set_text` on `id` with `p`, as the person.
fn set(s: &mut Session, id: u64, p: Value) -> Value {
    let mut p = p;
    p["id"] = json!(id);
    run(s, "object.set_text", p)
}

/// `object.set_text` on `id` with `p`, as an agent: the error.
fn set_refused(s: &mut Session, id: u64, p: Value) -> CommandError {
    let mut p = p;
    p["id"] = json!(id);
    match s.execute("object.set_text", p, Origin::Agent) {
        Ok(v) => panic!("not refused: {v}"),
        Err(e) => e,
    }
}

/// Where the alignment point of object `id`'s first baseline is on the mat.
fn anchor(s: &Session, id: u64) -> Point {
    text::anchor_on_mat(s.doc().document.get(ObjectId(id)).unwrap())
}

fn same_point(a: Point, b: Point) -> bool {
    near(a.x, b.x, 1e-9) && near(a.y, b.y, 1e-9)
}

fn words_of(s: &Session, id: u64) -> String {
    let o = s.doc().document.get(ObjectId(id)).unwrap();
    o.text.as_ref().unwrap().string.clone()
}

fn bounds_of(s: &mut Session, id: u64) -> (f64, f64, f64, f64) {
    let b = state_of(s, id)["bounds_mm"].clone();
    let f = |k: &str| b[k].as_f64().unwrap();
    (f("x0"), f("y0"), f("x1"), f("y1"))
}

#[test]
fn changing_the_words_keeps_the_alignment_point() {
    for align in ["left", "centre", "right"] {
        let d = dirs();
        let mut s = text_session(&d);
        let id = text(&mut s, "Hi", json!({ "align": align }));
        let at = anchor(&s, id);
        assert!(same_point(at, Point::new(20.0, 30.0)), "{align}: {at:?}");
        let narrow = bounds_of(&mut s, id);
        set(&mut s, id, json!({ "text": "Hello there" }));
        assert!(
            same_point(anchor(&s, id), at),
            "{align}: {:?}",
            anchor(&s, id)
        );
        let wide = bounds_of(&mut s, id);
        match align {
            // The left end stays, the words grow to the right.
            "left" => assert!(wide.2 > narrow.2 + 20.0 && near(wide.0, narrow.0, 0.5)),
            // The right end stays, the words grow to the left.
            "right" => assert!(wide.0 < narrow.0 - 20.0 && near(wide.2, narrow.2, 0.5)),
            // The middle stays.
            _ => assert!(near((wide.0 + wide.2) / 2.0, 20.0, 0.5), "{wide:?}"),
        }
        // Turned, it still keeps its point.
        run(
            &mut s,
            "object.rotate",
            json!({ "ids": [id], "degrees": 30.0 }),
        );
        let at = anchor(&s, id);
        set(&mut s, id, json!({ "text": "Hi\nthere" }));
        assert!(same_point(anchor(&s, id), at), "{align} turned");
        assert_eq!(words_of(&s, id), "Hi\nthere");
    }
}

#[test]
fn a_new_alignment_keeps_the_point_and_moves_the_words() {
    let d = dirs();
    let mut s = text_session(&d);
    let id = text(&mut s, "Hi", json!({}));
    let (x0, ..) = bounds_of(&mut s, id);
    assert!(x0 > 20.0);
    set(&mut s, id, json!({ "align": "right" }));
    assert!(same_point(anchor(&s, id), Point::new(20.0, 30.0)));
    let (x0, _, x1, y1) = bounds_of(&mut s, id);
    // The line's right end is at x 20 now: the ink lies left of it.
    assert!(x1 < 20.0 && x1 > 18.0, "{x1}");
    assert!(x0 < 10.0, "{x0}");
    assert!(near(y1, 30.0, 1e-4), "{y1}");
    assert_eq!(state_of(&mut s, id)["text"]["align"], "right");
}

#[test]
fn a_run_of_changes_with_one_key_is_one_step() {
    let d = dirs();
    let mut s = text_session(&d);
    let id = text(&mut s, "H", json!({ "coalesce_key": "k" }));
    for words in ["He", "Hel", "Hell", "Hello", "Hello!"] {
        set(&mut s, id, json!({ "text": words, "coalesce_key": "k" }));
    }
    assert_eq!(s.doc().undo.undo_len(), 1);
    assert_eq!(words_of(&s, id), "Hello!");
    run(&mut s, "edit.undo", json!({}));
    assert!(s.doc().document.objects.is_empty());
}

#[test]
fn a_new_text_deleted_in_its_own_burst_leaves_no_step() {
    let d = dirs();
    let mut s = text_session(&d);
    let dirty = s.doc().dirty;
    let id = text(&mut s, "H", json!({ "coalesce_key": "k" }));
    set(&mut s, id, json!({ "text": "", "coalesce_key": "k" }));
    assert_eq!(state_of(&mut s, id)["name"], "Text");
    run(
        &mut s,
        "object.delete",
        json!({ "ids": [id], "coalesce_key": "k" }),
    );
    assert!(s.doc().document.objects.is_empty());
    assert_eq!(s.doc().undo.undo_len(), 0);
    assert_eq!(s.doc().dirty, dirty);
    // Ids are never used twice.
    let next = text(&mut s, "H", json!({}));
    assert!(next > id);
}

#[test]
fn a_save_splits_the_burst() {
    let d = dirs();
    let mut s = text_session(&d);
    let id = text(&mut s, "H", json!({ "coalesce_key": "k" }));
    let path = d.out.path().join("p.flatcraft");
    run(&mut s, "project.save", json!({ "path": path }));
    // A save clears dirty, which alone would split the burst. Dirty again
    // without a command, so only the save's end of the burst splits it.
    s.doc_mut().dirty = true;
    set(&mut s, id, json!({ "text": "Ho", "coalesce_key": "k" }));
    assert_eq!(s.doc().undo.undo_len(), 2);
}

#[test]
fn linked_copies_change_together_and_keep_their_place() {
    let d = dirs();
    let mut s = text_session(&d);
    let id = text(&mut s, "Hi", json!({ "align": "right" }));
    let r = run(
        &mut s,
        "object.copies",
        json!({ "id": id, "count": 1, "linked": true }),
    );
    let copy = r["ids"][0].as_u64().unwrap();
    run(
        &mut s,
        "object.rotate",
        json!({ "ids": [copy], "degrees": 90.0 }),
    );
    let r = run(
        &mut s,
        "object.copies",
        json!({ "id": id, "count": 1, "linked": true }),
    );
    let mirrored = r["ids"][0].as_u64().unwrap();
    run(
        &mut s,
        "object.mirror",
        json!({ "ids": [mirrored], "axis": "horizontal", "mirrored": true }),
    );
    // A stretch in one direction: the scale is shared, so every copy has it.
    let (x0, _, x1, _) = bounds_of(&mut s, mirrored);
    run(
        &mut s,
        "object.scale",
        json!({ "ids": [mirrored], "width_mm": 2.0 * (x1 - x0), "keep_aspect": false }),
    );
    let all = [id, copy, mirrored];
    let t = s.doc().document.get(ObjectId(mirrored)).unwrap().transform;
    assert!(
        t.mirror && (t.scale_x - 2.0 * t.scale_y).abs() < 1e-3,
        "{t:?}"
    );
    let before: Vec<Point> = all.iter().map(|m| anchor(&s, *m)).collect();
    let undo = s.doc().undo.undo_len();
    set(&mut s, id, json!({ "text": "Hello there" }));
    for (m, at) in all.iter().zip(&before) {
        assert_eq!(words_of(&s, *m), "Hello there");
        assert!(
            same_point(anchor(&s, *m), *at),
            "{m}: {:?} {at:?}",
            anchor(&s, *m)
        );
    }
    let doc = &s.doc().document;
    let o = doc.get(ObjectId(id)).unwrap();
    for m in [copy, mirrored] {
        assert!(o.shares_with(doc.get(ObjectId(m)).unwrap()));
    }
    assert_eq!(s.doc().undo.undo_len(), undo + 1);
}

#[test]
fn a_text_in_a_copied_group_changes_in_every_copy() {
    let d = dirs();
    let mut s = text_session(&d);
    let id = text(&mut s, "Hi", json!({ "align": "right" }));
    let square = import_svg(
        &mut s,
        "square",
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="10mm" height="10mm" viewBox="0 0 10 10"><path d="M0 0H10V10H0Z"/></svg>"#,
    );
    run(
        &mut s,
        "object.move",
        json!({ "ids": [square], "x_mm": 30.0, "y_mm": 20.0 }),
    );
    let tag = run(&mut s, "object.group", json!({ "ids": [id, square] }))["group_id"]
        .as_u64()
        .unwrap();
    let g = run(
        &mut s,
        "group.auto_copy",
        json!({ "id": tag, "frame": { "x": 0.0, "y": 0.0, "w": 250.0, "h": 100.0 }, "count": 3,
                "allow_turning": false }),
    )["group_id"]
        .as_u64()
        .unwrap();
    // Each unit: its text's alignment point against its square's centre.
    let units = |s: &Session| -> Vec<(u64, kurbo::Vec2)> {
        let doc = &s.doc().document;
        let tree = doc.tree();
        tree.children(Some(ObjectId(g)))
            .into_iter()
            .map(|u| {
                let leaves = tree.leaves_of(u);
                let t = leaves
                    .iter()
                    .find(|l| doc.get(**l).unwrap().text.is_some())
                    .unwrap();
                let q = leaves.iter().find(|l| *l != t).unwrap();
                let point = text::anchor_on_mat(doc.get(*t).unwrap());
                (t.0, doc.get(*q).unwrap().transform.center_mm - point)
            })
            .collect()
    };
    let before = units(&s);
    assert_eq!(before.len(), 3);
    let r = s.execute(
        "object.set_text",
        json!({ "id": id, "text": "Hello there" }),
        Origin::User,
    );
    assert!(r.is_ok(), "{r:?}");
    let after = units(&s);
    assert_eq!(after.len(), 3);
    for ((t, was), (t2, now)) in before.iter().zip(&after) {
        assert_eq!(t, t2);
        assert_eq!(words_of(&s, *t), "Hello there");
        // The text kept its point against the rest of its unit.
        assert!(
            near(was.x, now.x, 1e-4) && near(was.y, now.y, 1e-4),
            "{t}: {was:?} {now:?}"
        );
    }
}

#[test]
fn a_text_in_an_auto_copy_group_keeps_each_place() {
    let d = dirs();
    let mut s = text_session(&d);
    let id = text(&mut s, "HI", json!({}));
    run(
        &mut s,
        "group.auto_copy",
        json!({ "id": id, "frame": { "x": 0.0, "y": 0.0, "w": 200.0, "h": 100.0 }, "count": 4 }),
    );
    let texts = |s: &Session| -> Vec<u64> {
        s.doc()
            .document
            .objects
            .iter()
            .filter(|o| o.text.is_some())
            .map(|o| o.id.0)
            .collect()
    };
    let members = texts(&s);
    assert_eq!(members.len(), 4);
    let anchors = |s: &Session| -> Vec<Point> { members.iter().map(|m| anchor(s, *m)).collect() };
    let before = anchors(&s);
    // The ink box is read back in f32: 1e-4 mm.
    let kept = |a: Point, b: Point| near(a.x, b.x, 1e-4) && near(a.y, b.y, 1e-4);

    // Words that keep the ink where it was keep every alignment point.
    set(&mut s, id, json!({ "text": "HI " }));
    assert_eq!(texts(&s), members);
    for (k, now) in anchors(&s).into_iter().enumerate() {
        assert_eq!(words_of(&s, members[k]), "HI ");
        assert!(kept(now, before[k]), "{k}: {now:?} {:?}", before[k]);
    }

    // Wider words: every copy takes them, and the group places its units
    // again by their ink boxes, from the top left of the frame, so only
    // the first keeps its point.
    set(&mut s, id, json!({ "text": "HIH" }));
    assert_eq!(texts(&s), members);
    let now = anchors(&s);
    assert!(kept(now[0], before[0]), "{:?} {:?}", now[0], before[0]);
    let doc = &s.doc().document;
    let lead = doc.get(ObjectId(id)).unwrap();
    for m in &members {
        assert_eq!(words_of(&s, *m), "HIH");
        assert!(lead.shares_with(doc.get(ObjectId(*m)).unwrap()));
    }
    let boxes: Vec<_> = members
        .iter()
        .map(|m| {
            let o = doc.get(ObjectId(*m)).unwrap();
            o.transform
                .affine(o.local_bounds)
                .transform_rect_bbox(o.local_bounds)
        })
        .collect();
    for (k, a) in boxes.iter().enumerate() {
        for b in &boxes[k + 1..] {
            let i = a.intersect(*b);
            assert!(
                i.width() <= 0.0 || i.height() <= 0.0,
                "{a:?} overlaps {b:?}"
            );
        }
    }
}

#[test]
fn the_name_follows_the_words_until_renamed() {
    let d = dirs();
    let mut s = text_session(&d);
    let id = text(&mut s, "Hi", json!({}));
    assert_eq!(state_of(&mut s, id)["name"], "Hi");
    set(&mut s, id, json!({ "text": "Ho" }));
    assert_eq!(state_of(&mut s, id)["name"], "Ho");
    run(&mut s, "object.rename", json!({ "id": id, "name": "Tag" }));
    set(&mut s, id, json!({ "text": "Hu" }));
    assert_eq!(state_of(&mut s, id)["name"], "Tag");
    assert_eq!(words_of(&s, id), "Hu");
}

#[test]
fn a_long_name_ends_at_a_whole_word() {
    let d = dirs();
    let mut s = text_session(&d);
    let id = text(&mut s, "ONE SMALL CUT FOR A MAKER", json!({}));
    assert_eq!(state_of(&mut s, id)["name"], "ONE SMALL CUT FOR A...");
}

#[test]
fn a_name_from_0_1_still_follows_the_words() {
    // FlatCraft 0.1 cut a long first line at 24 characters, anywhere. A
    // text saved with that name still has its words' own name.
    let d = dirs();
    let mut s = text_session(&d);
    let id = text(&mut s, "ONE SMALL CUT FOR A MAKER", json!({}));
    run(
        &mut s,
        "object.rename",
        json!({ "id": id, "name": "ONE SMALL CUT FOR A MAKE" }),
    );
    set(&mut s, id, json!({ "text": "ONE GIANT LEAP" }));
    assert_eq!(state_of(&mut s, id)["name"], "ONE GIANT LEAP");
}

#[test]
fn a_text_opens_unchanged_without_its_font() {
    let d = dirs();
    let mut a = text_session(&d);
    let id = text(
        &mut a,
        "Hi there",
        json!({ "font": { "postscript_name": "IBMPlexMonoVar-Bold" } }),
    );
    run(
        &mut a,
        "object.rotate",
        json!({ "ids": [id], "degrees": 15.0 }),
    );
    let path = d.out.path().join("text.flatcraft");
    run(&mut a, "project.save", json!({ "path": path }));
    let saved = a.doc().document.get(ObjectId(id)).unwrap().clone();

    // The file says the text is cut as a stroke outline: open puts the
    // text's own cut back.
    let mut value = Archive::read(&path).unwrap().project;
    value["objects"][0]["cut"]["strokes"] = json!("outline");
    value["objects"][0]["cut"]["auto_threshold_mm"] = json!(0.5);
    let edited = d.out.path().join("edited.flatcraft");
    let mut archive = Archive::read(&path).unwrap();
    archive.project = value;
    archive.write(&edited).unwrap();

    let same = |o: &flatcraft_core::document::Object| {
        assert_eq!(*o.geometry, *saved.geometry);
        assert_eq!(o.local_bounds, saved.local_bounds);
        assert_eq!(o.frame, saved.frame);
        assert_eq!(o.cut, saved.cut);
        assert_eq!(o.text, saved.text);
        assert_eq!(o.source, saved.source);
        let (t, u) = (o.transform, saved.transform);
        assert!(
            near(t.center_mm.x, u.center_mm.x, 1e-9) && near(t.center_mm.y, u.center_mm.y, 1e-9)
        );
        assert_eq!(
            (t.scale_x, t.scale_y, t.rotation_deg, t.mirror),
            (u.scale_x, u.scale_y, u.rotation_deg, u.mirror)
        );
        assert!(same_point(
            text::anchor_on_mat(o),
            text::anchor_on_mat(&saved)
        ));
    };

    // With its font.
    for file in [&path, &edited] {
        let r = run(&mut a, "project.open", json!({ "path": file }));
        assert_eq!(r["warnings"], json!([]), "{r}");
        same(a.doc().document.get(ObjectId(id)).unwrap());
    }
    assert_eq!(saved.cut.strokes, StrokeMode::CentreLine);
    assert_eq!(saved.cut.auto_threshold_mm, None);

    // Without it: only the shipped fonts.
    let d2 = dirs();
    let mut b = session(&d2);
    for file in [&path, &edited] {
        let r = run(&mut b, "project.open", json!({ "path": file }));
        assert_eq!(r["warnings"], json!([]), "{r}");
        same(b.doc().document.get(ObjectId(id)).unwrap());
    }
    let st = state_of(&mut b, id);
    assert_eq!(st["text"]["font_installed"], false);
    assert_eq!(st["cut"]["strokes"], "centre_line");

    for p in [
        json!({ "text": "Ho" }),
        json!({ "letter_spacing_mm": 1.0 }),
        json!({ "line_spacing": 2.0 }),
        json!({ "align": "right" }),
        json!({ "draw": "centre_line" }),
        json!({ "join_letters": false }),
        json!({ "trim_branches": 10.0 }),
        json!({ "size_mm": 20.0, "text": "Ho" }),
    ] {
        match set_refused(&mut b, id, p.clone()) {
            CommandError::Refused(why) => {
                assert_eq!(
                    why,
                    text::FONT_MISSING.replace("{font}", "IBM Plex Mono Var Bold"),
                    "{p}"
                );
            }
            other => panic!("{p}: {other:?}"),
        }
    }
    let at = anchor(&b, id);
    set(
        &mut b,
        id,
        json!({ "font": { "postscript_name": "IBMPlexSans-SmBld" } }),
    );
    assert_eq!(words_of(&b, id), "Hi there");
    let st = state_of(&mut b, id);
    assert_eq!(st["text"]["font"]["postscript_name"], "IBMPlexSans-SmBld");
    assert_eq!(st["text"]["font_installed"], true);
    assert!(same_point(anchor(&b, id), at));
}

#[test]
fn a_font_still_loading_is_refused_for_a_change() {
    let d = dirs();
    let mut s = text_session(&d);
    let id = text(
        &mut s,
        "שלום",
        json!({ "font": { "family": "IBM Plex Sans Hebrew", "style": "Regular" } }),
    );
    let (tx, rx) = std::sync::mpsc::channel();
    s.set_fonts(FontLibrary::loading_until(
        vec![fixture_font("IBMPlexSansHebrew-Regular.ttf")],
        rx,
    ));
    match set_refused(&mut s, id, json!({ "text": "של" })) {
        CommandError::Refused(why) => assert_eq!(why, STILL_LOOKING),
        other => panic!("{other:?}"),
    }
    tx.send(()).unwrap();
}

#[test]
fn equal_values_record_nothing() {
    let d = dirs();
    let mut s = text_session(&d);
    let id = text(&mut s, "Hi", json!({ "coalesce_key": "k" }));
    let undo = s.doc().undo.undo_len();
    let before = s.doc().document.get(ObjectId(id)).unwrap().clone();
    let r = set(
        &mut s,
        id,
        json!({ "text": "Hi", "size_mm": 10.0, "align": "left" }),
    );
    assert_eq!(
        r,
        json!({ "id": id, "missing_chars": [], "wide_letters": 0 })
    );
    assert_eq!(s.doc().undo.undo_len(), undo);
    let after = s.doc().document.get(ObjectId(id)).unwrap();
    assert_eq!(after.transform, before.transform);
    assert!(std::sync::Arc::ptr_eq(&after.geometry, &before.geometry));
    // An equal change in a burst leaves the burst going.
    set(&mut s, id, json!({ "text": "Hi", "coalesce_key": "k" }));
    set(&mut s, id, json!({ "text": "Ho", "coalesce_key": "k" }));
    assert_eq!(s.doc().undo.undo_len(), undo);
}

#[test]
fn not_a_text_is_refused() {
    let d = dirs();
    let mut s = text_session(&d);
    let id = import_svg(
        &mut s,
        "square",
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="10mm" height="10mm" viewBox="0 0 10 10"><path d="M0 0H10V10H0Z"/></svg>"#,
    );
    match set_refused(&mut s, id, json!({ "text": "Hi" })) {
        CommandError::InvalidParams(why) => assert_eq!(why, format!("{id} is not a text")),
        other => panic!("{other:?}"),
    }
}

#[test]
fn an_emptied_text_saved_and_opened_has_nothing_to_cut_and_stays_editable() {
    let d = dirs();
    let mut s = text_session(&d);
    let id = text(&mut s, "Hi", json!({}));
    // A save in the middle of typing, or an agent that empties a text.
    set(&mut s, id, json!({ "text": "" }));
    let path = d.out.path().join("empty.flatcraft");
    run(&mut s, "project.save", json!({ "path": path }));
    // With the font and without it.
    let d2 = dirs();
    let mut without = session(&d2);
    for s in [&mut s, &mut without] {
        let r = run(s, "project.open", json!({ "path": path }));
        assert_eq!(
            r["warnings"],
            json!(["Text: the file has no visible paths, so nothing will be cut"]),
            "{r}"
        );
        let o = s.doc().document.get(ObjectId(id)).unwrap();
        assert!(o.geometry.is_empty());
        assert_eq!(o.local_bounds, kurbo::Rect::ZERO);
        assert_eq!(o.text.as_ref().unwrap().string, "");
        run(s, "document.check", json!({}));
        let p = run(s, "job.preview", json!({}));
        assert_eq!(p["ready"], false, "{p}");
    }
    // With its font it takes words again.
    set(&mut s, id, json!({ "text": "Ho" }));
    assert_eq!(words_of(&s, id), "Ho");
    assert!(!paths_on_mat(&s, id).is_empty());
}

#[test]
fn a_change_takes_the_ranges_and_the_next_settings() {
    let d = dirs();
    let mut s = text_session(&d);
    let id = text(&mut s, "Hi", json!({}));
    match set_refused(&mut s, id, json!({ "size_mm": 600.0 })) {
        CommandError::InvalidParams(why) => assert_eq!(why, text::SIZE_RANGE),
        other => panic!("{other:?}"),
    }
    match set_refused(&mut s, id, json!({ "text": "a".repeat(2001) })) {
        CommandError::InvalidParams(why) => assert_eq!(why, TOO_MANY_CHARS),
        other => panic!("{other:?}"),
    }
    // A size off by float maths lands on the limit.
    set(
        &mut s,
        id,
        json!({ "size_mm": 500.0 + 1e-10, "align": "centre" }),
    );
    let t = &state_of(&mut s, id)["text"];
    assert_eq!(t["size_mm"], 500.0);
    // Blank words and missing letters are kept while typing.
    let r = set(&mut s, id, json!({ "text": "Hiש" }));
    assert_eq!(r["missing_chars"], json!(["ש"]));
    set(&mut s, id, json!({ "text": "  " }));
    // Only the fields set here become the next text's settings.
    let next = s.text_defaults();
    assert_eq!(next.size_mm, 500.0);
    assert_eq!(next.align, flatcraft_core::text::Align::Centre);
    assert_eq!(next.font, FontLibrary::default_font());
}

#[test]
fn one_size_out_of_range_gives_one_refusal() {
    let d = dirs();
    let mut s = text_session(&d);
    for size in [0.5, 600.0] {
        let e = refused(
            &mut s,
            json!({ "text": "Hi", "size_mm": size, "at": { "x": 20.0, "y": 30.0 } }),
        );
        assert!(e.ends_with(text::SIZE_RANGE), "{e}");
    }
    let id = text(
        &mut s,
        "Hi",
        json!({ "font": { "postscript_name": "IBMPlexMonoVar-Bold" } }),
    );
    match set_refused(&mut s, id, json!({ "size_mm": 600.0 })) {
        CommandError::InvalidParams(why) => assert_eq!(why, text::SIZE_RANGE),
        other => panic!("{other:?}"),
    }
    // Without its font: the same words.
    s.set_fonts(FontLibrary::shipped());
    match set_refused(&mut s, id, json!({ "size_mm": 600.0 })) {
        CommandError::InvalidParams(why) => assert_eq!(why, text::SIZE_RANGE),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_key_on_a_long_text_reshapes_one_line() {
    let d = dirs();
    let mut s = text_session(&d);
    let line = "Hello world ".repeat(4);
    let lines: Vec<String> = (0..32).map(|k| format!("{k:02} {line}")).collect();
    let words = lines.join("\n");
    assert!(words.chars().count() <= 2000);
    let start = text::build_cache_misses();
    let id = text(&mut s, &words, json!({ "size_mm": 5.0 }));
    // Every line is laid out once.
    assert_eq!(text::build_cache_misses() - start, 32);
    let before = text::build_cache_misses();
    let mut changed = lines.clone();
    changed[31] = format!("{}!", lines[31]);
    set(&mut s, id, json!({ "text": changed.join("\n") }));
    // A key in the last line lays out that line only.
    assert_eq!(text::build_cache_misses() - before, 1);
    // A new line distance lays out nothing: the lines only move.
    let (_, y0, _, y1) = bounds_of(&mut s, id);
    let before = text::build_cache_misses();
    set(&mut s, id, json!({ "line_spacing": 2.0 }));
    assert_eq!(text::build_cache_misses() - before, 0);
    let (_, y0_now, _, y1_now) = bounds_of(&mut s, id);
    // IBM Plex Sans SemiBold: a line of 1300 units, 698 to the cap height.
    let pitch = 1300.0 * 5.0 / 698.0;
    assert!(near(y0_now, y0, 1e-4), "{y0} {y0_now}");
    assert!(near(y1_now - y1, 31.0 * pitch, 1e-3), "{}", y1_now - y1);
}

/// Asserts that text `id`'s geometry and frame are those its `text.svg`
/// gives when read whole, as an open reads it.
fn reads_back_whole(s: &Session, id: u64, what: &str) {
    let o = s.doc().document.get(ObjectId(id)).unwrap();
    let Source::Svg { bytes, .. } = &o.source else {
        panic!("{what}: no SVG");
    };
    let fonts = flatcraft_import::fonts::fonts_for(bytes);
    let read = flatcraft_import::svg::import_svg(bytes, fonts).unwrap();
    assert!(read.paths == *o.geometry, "{what}: other paths");
    assert_eq!(read.page_frame_mm, o.frame, "{what}");
}

#[test]
fn a_text_read_back_line_by_line_is_the_whole_file_read_back() {
    let d = dirs();
    let mut s = text_session(&d);
    let mut lines = vec!["Hello", "wide world of letters", "Hello", "", "e", "Hello"];
    let words = |l: &[&str]| l.join("\n");
    let id = text(
        &mut s,
        &words(&lines),
        json!({ "align": "centre", "size_mm": 8.0 }),
    );
    reads_back_whole(&s, id, "new");
    // A line that is not the widest: the page stays.
    lines[4] = "ex";
    set(&mut s, id, json!({ "text": words(&lines) }));
    reads_back_whole(&s, id, "a key");
    // The widest line: a new page.
    lines[1] = "wide world of letters!";
    set(&mut s, id, json!({ "text": words(&lines) }));
    reads_back_whole(&s, id, "the widest");
    // Lines added and taken away, and back to earlier words.
    lines.push("Hello");
    set(&mut s, id, json!({ "text": words(&lines) }));
    reads_back_whole(&s, id, "a line more");
    lines.remove(0);
    set(&mut s, id, json!({ "text": words(&lines) }));
    reads_back_whole(&s, id, "a line less");
    set(
        &mut s,
        id,
        json!({ "text": "Hello\nwide world of letters" }),
    );
    reads_back_whole(&s, id, "back");
    for p in [
        json!({ "align": "right" }),
        json!({ "line_spacing": 1.5 }),
        json!({ "draw": "centre_line" }),
        json!({ "letter_spacing_mm": 0.5 }),
    ] {
        set(&mut s, id, p.clone());
        reads_back_whole(&s, id, &p.to_string());
    }
    // A second text with the same words, elsewhere.
    let other = text(
        &mut s,
        "Hello\nwide world of letters",
        json!({ "align": "centre" }),
    );
    reads_back_whole(&s, other, "a second text");
    // Saved and opened again: the same.
    let path = d.out.path().join("lines.flatcraft");
    run(&mut s, "project.save", json!({ "path": path }));
    let before = s.doc().document.get(ObjectId(id)).unwrap().clone();
    run(&mut s, "project.open", json!({ "path": path }));
    let after = s.doc().document.get(ObjectId(id)).unwrap();
    assert!(*after.geometry == *before.geometry);
    assert_eq!(after.frame, before.frame);
}

#[test]
fn a_long_typing_session_keeps_the_placements_of_recent_lines_only() {
    let d = dirs();
    let mut s = text_session(&d);
    let lines: Vec<String> = (0..10).map(|k| format!("Line {k} of the text")).collect();
    let id = text(&mut s, &lines.join("\n"), json!({}));
    let mut changed = lines.clone();
    for k in 0..100 {
        changed[5].push(if k % 2 == 0 { 'a' } else { 'b' });
        set(
            &mut s,
            id,
            json!({ "text": changed.join("\n"), "coalesce_key": "k" }),
        );
    }
    // The 10 lines of the text, and the line 5 of the three builds before.
    assert!(text::kept_placements() <= 13, "{}", text::kept_placements());
    reads_back_whole(&s, id, "after a long session");
}

#[test]
fn a_key_on_a_2000_character_text_reads_back_only_its_line() {
    // 40 lines of about 48 characters, as long as a text gets, large and
    // bold. A key in a line that is not the widest.
    let d = dirs();
    let mut s = text_session(&d);
    let line = "The quick brown fox jumps over the lazy dog 01";
    let lines: Vec<String> = (0..40)
        .map(|k| format!("{line}{}", "x".repeat(k % 5)))
        .collect();
    let words = lines.join("\n");
    assert!((1950..=2000).contains(&words.chars().count()));
    let id = text(&mut s, &words, json!({ "size_mm": 20.0 }));
    // One key in the middle line, three times.
    for c in ['a', 'b', 'c'] {
        let mut changed = lines.clone();
        changed[20].push(c);
        let reads = text::line_read_backs();
        set(
            &mut s,
            id,
            json!({ "text": changed.join("\n"), "coalesce_key": "k" }),
        );
        // Only the changed line is read back. While every key wrote and read the
        // whole file it took 27 ms instead of about 2 ms: the count is what guards
        // that, without a clock.
        assert_eq!(text::line_read_backs() - reads, 1);
    }
}

#[test]
fn a_text_never_says_it_looks_different() {
    let d = dirs();
    let mut s = text_session(&d);
    let id = text(&mut s, "Hi", json!({}));
    let square = import_svg(
        &mut s,
        "square",
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="10mm" height="10mm" viewBox="0 0 10 10"><path d="M0 0H10V10H0Z"/></svg>"#,
    );
    let path = d.out.path().join("p.flatcraft");
    run(&mut s, "project.save", json!({ "path": path }));
    // Saved bounds that the rebuilt shapes do not match: what other fonts
    // give an SVG with text in it.
    let mut archive = Archive::read(&path).unwrap();
    for o in archive.project["objects"].as_array_mut().unwrap() {
        let b = &mut o["local_bounds_mm"];
        let x1 = b["x1"].as_f64().unwrap_or_else(|| panic!("{b}"));
        b["x1"] = json!(x1 + 0.5);
    }
    let edited = d.out.path().join("edited.flatcraft");
    archive.write(&edited).unwrap();
    let r = run(&mut s, "project.open", json!({ "path": edited }));
    assert_eq!(
        r["warnings"],
        json!(["square looks different on this computer (missing fonts?)"]),
        "{r}"
    );
    assert!(s.doc().document.get(ObjectId(id)).is_some());
    assert!(s.doc().document.get(ObjectId(square)).is_some());
}

/// The family names of a `fonts.list` reply.
fn family_names(v: &Value) -> Vec<String> {
    v["families"]
        .as_array()
        .unwrap_or_else(|| panic!("no families in {v}"))
        .iter()
        .map(|f| f["family"].as_str().unwrap().to_owned())
        .collect()
}

/// `fonts.list` with `p`, once the scan is done.
fn fonts_after_scan(s: &mut Session, p: Value) -> Value {
    let start = Instant::now();
    loop {
        let v = run(s, "fonts.list", p.clone());
        if v["loading"] == false {
            return v;
        }
        assert!(start.elapsed() < Duration::from_secs(30), "never done: {v}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// The `fonts.list` entry of the style `style` of `family`.
fn style_of<'a>(v: &'a Value, family: &str, style: &str) -> &'a Value {
    v["families"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["family"] == family)
        .and_then(|f| {
            f["styles"]
                .as_array()
                .unwrap()
                .iter()
                .find(|s| s["style"] == style)
        })
        .unwrap_or_else(|| panic!("no {family} {style} in {v}"))
}

const RELIEF: &str = "Relief SingleLine CAD";

#[test]
fn fonts_list_filters_and_reports_the_scan() {
    let d = dirs();
    let mut s = text_session(&d);
    let all = fonts_after_scan(&mut s, json!({}));
    let names = family_names(&all);
    for family in [
        "IBM Plex Mono Var",
        "IBM Plex Sans",
        "IBM Plex Sans Arabic",
        "IBM Plex Sans Hebrew",
        RELIEF,
    ] {
        assert!(names.iter().any(|n| n == family), "{family} in {names:?}");
    }
    let (done, of) = (&all["scan"]["done"], &all["scan"]["of"]);
    assert_eq!(done, of, "{all}");
    assert!(of.as_u64().unwrap() >= 14, "{all}");
    let semibold = style_of(&all, "IBM Plex Sans", "SemiBold");
    assert_eq!(semibold["postscript_name"], "IBMPlexSans-SmBld");
    assert_eq!(semibold["weight"], 600);
    assert_eq!(semibold["italic"], false);
    assert_eq!(semibold["single_line"], false);
    assert_eq!(style_of(&all, RELIEF, "Regular")["single_line"], true);

    let single = run(&mut s, "fonts.list", json!({ "single_line_only": true }));
    assert_eq!(family_names(&single), [RELIEF]);
    assert_eq!(single["loading"], false);
    let mono = run(&mut s, "fonts.list", json!({ "query": "mono" }));
    assert_eq!(family_names(&mono), ["IBM Plex Mono Var"]);
    assert_eq!(mono["families"][0]["styles"].as_array().unwrap().len(), 8);
    let none = run(
        &mut s,
        "fonts.list",
        json!({ "query": "mono", "single_line_only": true }),
    );
    assert_eq!(family_names(&none), Vec::<String>::new());
}

#[test]
fn fonts_list_never_waits_for_the_fonts() {
    let d = dirs();
    let mut s = session(&d);
    let (tx, rx) = std::sync::mpsc::channel();
    s.set_fonts(FontLibrary::loading_until(
        vec![fixture_font("ReliefSingleLineCAD-Regular.ttf")],
        rx,
    ));
    let v = run(&mut s, "fonts.list", json!({}));
    assert_eq!(v["loading"], true, "{v}");
    assert_eq!(family_names(&v), ["IBM Plex Sans"]);
    assert_eq!(
        style_of(&v, "IBM Plex Sans", "Regular")["single_line"],
        Value::Null
    );
    let single = run(&mut s, "fonts.list", json!({ "single_line_only": true }));
    assert_eq!(family_names(&single), Vec::<String>::new());
    tx.send(()).unwrap();
    let v = fonts_after_scan(&mut s, json!({ "single_line_only": true }));
    assert_eq!(family_names(&v), [RELIEF]);
}

#[test]
fn a_single_line_font_starts_on_centre_line() {
    let d = dirs();
    let mut s = text_session(&d);
    let relief = json!({ "family": RELIEF, "style": "Regular" });
    let reply = run(
        &mut s,
        "object.text",
        json!({ "text": "HI", "font": relief, "at": { "x": 20.0, "y": 30.0 } }),
    );
    assert!(reply.get("note").is_none(), "{reply}");
    let id = reply["id"].as_u64().unwrap();
    let o = state_of(&mut s, id);
    assert_eq!(o["text"]["draw"], "centre_line", "{o}");
    assert_eq!(o["text"]["single_line"], true, "{o}");
    // Nothing asked for the scan: the text knows it from its own face.
    assert!(s.font_scan_now().is_none());
    // Draw as given wins.
    let id = text(&mut s, "HI", json!({ "font": relief, "draw": "outline" }));
    assert_eq!(state_of(&mut s, id)["text"]["draw"], "outline");
}

/// The open polylines of object `id` (mm, page coordinates), and whether
/// any path is closed.
fn polylines(s: &Session, id: u64) -> (Vec<Vec<Point>>, bool) {
    let o = s.doc().document.get(ObjectId(id)).unwrap();
    let mut closed = false;
    let mut lines: Vec<Vec<Point>> = Vec::new();
    for p in o.geometry.iter() {
        for el in p.path.elements() {
            match el {
                kurbo::PathEl::MoveTo(q) => lines.push(vec![*q]),
                kurbo::PathEl::LineTo(q) => lines.last_mut().unwrap().push(*q),
                kurbo::PathEl::ClosePath => closed = true,
                other => panic!("a curve in a text: {other:?}"),
            }
        }
    }
    (lines, closed)
}

fn polyline_mm(line: &[Point]) -> f64 {
    line.windows(2).map(|w| w[0].distance(w[1])).sum()
}

#[test]
fn outline_with_a_single_line_font_cuts_strokes() {
    use flatcraft_import::text::library::Lookup;
    use flatcraft_import::text::single_line::fold;

    let d = dirs();
    let mut s = text_session(&d);
    let relief = json!({ "family": RELIEF, "style": "Regular" });
    let reply = run(
        &mut s,
        "object.text",
        json!({ "text": "HI", "font": relief, "draw": "outline", "size_mm": 10.0,
                "at": { "x": 20.0, "y": 30.0 } }),
    );
    assert_eq!(reply["note"], text::SINGLE_LINE_OUTLINE, "{reply}");
    let id = reply["id"].as_u64().unwrap();

    // The geometry is the folded strokes of H and I, as open lines.
    let lib = s.fonts();
    let id_of = lib
        .families_now()
        .iter()
        .find(|f| f.name == RELIEF)
        .map(|f| f.styles[0].id.clone())
        .unwrap();
    let Lookup::Found(face) = lib.try_find(&id_of) else {
        panic!("no Relief");
    };
    let mm_per_unit = 10.0 / 680.0;
    let (mut count, mut units) = (0, 0.0);
    for c in ['H', 'I'] {
        let gid = face.font.charmap().map_unicode(c).unwrap();
        let path = flatcraft_import::text::layout::glyph_outline(&face, gid.to_u32()).unwrap();
        for line in fold(&path, 1000, 1.0) {
            count += 1;
            units += line
                .windows(2)
                .map(|w| Point::new(w[0][0], w[0][1]).distance(Point::new(w[1][0], w[1][1])))
                .sum::<f64>();
        }
    }
    let (lines, closed) = polylines(&s, id);
    assert!(!closed);
    assert_eq!(lines.len(), count);
    for line in &lines {
        assert_ne!(line[0], line[line.len() - 1], "{line:?}");
    }
    let total: f64 = lines.iter().map(|l| polyline_mm(l)).sum();
    assert!(
        near(total, units * mm_per_unit, 1e-3),
        "{total} vs {}",
        units * mm_per_unit
    );
    let o = state_of(&mut s, id);
    assert_eq!(o["text"]["draw"], "outline");
    assert_eq!(o["text"]["single_line"], true);

    // A change keeps saying so, and Centre line draws the same strokes.
    let again = set(&mut s, id, json!({ "text": "IH" }));
    assert_eq!(again["note"], text::SINGLE_LINE_OUTLINE, "{again}");
    let same = set(&mut s, id, json!({ "text": "IH" }));
    assert_eq!(same["note"], text::SINGLE_LINE_OUTLINE, "{same}");
    let centre = set(&mut s, id, json!({ "draw": "centre_line" }));
    assert!(centre.get("note").is_none(), "{centre}");
    let (lines, closed) = polylines(&s, id);
    assert!(!closed);
    assert_eq!(lines.len(), count);

    // A filled font says nothing.
    let plex = run(
        &mut s,
        "object.text",
        json!({ "text": "HI", "font": { "postscript_name": "IBMPlexSans-SmBld" },
                "draw": "outline", "at": { "x": 20.0, "y": 60.0 } }),
    );
    assert!(plex.get("note").is_none(), "{plex}");
    let st = state_of(&mut s, plex["id"].as_u64().unwrap());
    assert_eq!(st["text"]["single_line"], false);
}

#[test]
fn an_automatic_centre_line_is_not_carried_over() {
    let d = dirs();
    let mut s = text_session(&d);
    let relief = json!({ "family": RELIEF, "style": "Regular" });
    let first = text(&mut s, "HI", json!({ "font": relief }));
    assert_eq!(state_of(&mut s, first)["text"]["draw"], "centre_line");
    let plex = text(
        &mut s,
        "HI",
        json!({ "font": { "postscript_name": "IBMPlexSans-SmBld" } }),
    );
    assert_eq!(state_of(&mut s, plex)["text"]["draw"], "outline");
    // A Centre line someone chose carries over.
    text(&mut s, "HI", json!({ "draw": "centre_line" }));
    let next = text(&mut s, "HI", json!({}));
    assert_eq!(state_of(&mut s, next)["text"]["draw"], "centre_line");
}

#[test]
fn a_new_single_line_font_switches_to_centre_line() {
    let d = dirs();
    let mut s = text_session(&d);
    let relief = json!({ "family": RELIEF, "style": "Regular" });
    let id = text(&mut s, "HI", json!({ "draw": "outline" }));
    let reply = set(&mut s, id, json!({ "font": relief }));
    assert!(reply.get("note").is_none(), "{reply}");
    let st = state_of(&mut s, id);
    assert_eq!(st["text"]["draw"], "centre_line");
    assert_eq!(st["text"]["single_line"], true);
    // With draw given, it stays as given, and says why it cuts strokes.
    let other = text(&mut s, "HI", json!({ "draw": "outline" }));
    let reply = set(&mut s, other, json!({ "font": relief, "draw": "outline" }));
    assert_eq!(reply["note"], text::SINGLE_LINE_OUTLINE, "{reply}");
    assert_eq!(state_of(&mut s, other)["text"]["draw"], "outline");
    // The switch is not carried to the next text.
    let next = text(
        &mut s,
        "HI",
        json!({ "font": { "postscript_name": "IBMPlexSans-SmBld" } }),
    );
    assert_eq!(state_of(&mut s, next)["text"]["draw"], "outline");
}

#[test]
fn single_line_strokes_keep_their_loops_and_places() {
    use flatcraft_core::text::Align;
    use flatcraft_import::text::layout::{Settings, glyph_outline, layout};
    use flatcraft_import::text::library::Lookup;
    use flatcraft_import::text::single_line::fold;

    let d = dirs();
    let mut s = text_session(&d);
    let relief = json!({ "family": RELIEF, "style": "Regular" });

    // The O is one closed loop after the source is written and read back.
    let o = text(&mut s, "O", json!({ "font": relief }));
    let obj = s.doc().document.get(ObjectId(o)).unwrap();
    assert_eq!(obj.geometry.len(), 1);
    let els = obj.geometry[0].path.elements();
    assert!(
        matches!(els.last(), Some(kurbo::PathEl::ClosePath)),
        "{els:?}"
    );
    assert_eq!(
        els.iter()
            .filter(|e| matches!(e, kurbo::PathEl::MoveTo(_)))
            .count(),
        1
    );

    // "HI" sits where its folded strokes are laid out, from the click.
    let hi = text(&mut s, "HI", json!({ "font": relief, "size_mm": 10.0 }));
    let lib = s.fonts();
    let id_of = lib
        .families_now()
        .iter()
        .find(|f| f.name == RELIEF)
        .map(|f| f.styles[0].id.clone())
        .unwrap();
    let Lookup::Found(face) = lib.try_find(&id_of) else {
        panic!("no Relief");
    };
    let l = layout(
        &face,
        &Settings {
            string: "HI",
            size_mm: 10.0,
            letter_spacing_mm: 0.0,
            line_spacing: 1.0,
            align: Align::Left,
        },
    );
    let (mut x0, mut y0, mut x1, mut y1) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
    for g in &l.lines[0].glyphs {
        let path = glyph_outline(&face, g.gid).unwrap();
        for p in fold(&path, 1000, 1.0).iter().flatten() {
            let (x, y) = (20.0 + g.x + p[0] * l.scale, 30.0 + g.y - p[1] * l.scale);
            (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
        }
    }
    let (bx0, by0, bx1, by1) = bounds_of(&mut s, hi);
    for (got, want) in [(bx0, x0), (by0, y0), (bx1, x1), (by1, y1)] {
        assert!(near(got, want, 1e-3), "{got} vs {want}");
    }
}

// ---------------------------------------------------------------- centre line and resize

/// The square the group tests put beside a text.
const SQUARE: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="10mm" height="10mm" viewBox="0 0 10 10"><path d="M0 0H10V10H0Z"/></svg>"#;

/// Each subpath of object `id` on the mat, with whether it is closed.
fn paths_on_mat(s: &Session, id: u64) -> Vec<(Vec<Point>, bool)> {
    let o = s.doc().document.get(ObjectId(id)).unwrap();
    let at = o.transform.affine(o.local_bounds);
    let mut out: Vec<(Vec<Point>, bool)> = Vec::new();
    for p in o.geometry.iter() {
        for el in p.path.elements() {
            match el {
                kurbo::PathEl::MoveTo(q) => out.push((vec![at * *q], false)),
                kurbo::PathEl::LineTo(q) => out.last_mut().unwrap().0.push(at * *q),
                kurbo::PathEl::ClosePath => out.last_mut().unwrap().1 = true,
                other => panic!("a curve in a text: {other:?}"),
            }
        }
    }
    out
}

/// The box on the mat of the leftmost subpath of object `id`: the first
/// letter of a text whose letters do not touch.
fn first_letter_box(s: &Session, id: u64) -> kurbo::Rect {
    paths_on_mat(s, id)
        .into_iter()
        .map(|(pts, _)| {
            pts.iter()
                .map(|p| kurbo::Rect::from_points(*p, *p))
                .reduce(|a, b| a.union(b))
                .unwrap()
        })
        .min_by(|a, b| a.x0.total_cmp(&b.x0))
        .unwrap()
}

fn same_box(a: kurbo::Rect, b: kurbo::Rect, tol: f64) -> bool {
    near(a.x0, b.x0, tol) && near(a.y0, b.y0, tol) && near(a.x1, b.x1, tol) && near(a.y1, b.y1, tol)
}

fn scale(s: &mut Session, p: Value) -> Result<Value, CommandError> {
    s.execute("object.scale", p, Origin::Agent)
}

#[test]
fn centre_line_text_is_open_lines_cut_as_all_lines() {
    let d = dirs();
    let mut s = text_session(&d);
    let id = text(&mut s, "Hello", json!({ "draw": "centre_line" }));
    let paths = paths_on_mat(&s, id);
    assert!(!paths.is_empty());
    // Open lines along the strokes, and the o as one closed loop.
    assert!(paths.iter().any(|(_, closed)| !closed), "{paths:?}");
    assert_eq!(paths.iter().filter(|(_, closed)| *closed).count(), 1);
    let st = state_of(&mut s, id);
    assert_eq!(st["cut"]["mode"], "all_lines");
    assert_eq!(st["cut"]["strokes"], "centre_line");
    assert_eq!(st["text"]["wide_letters"], 0);

    for mode in ["object_outlines", "merged_outline", "visible_outline"] {
        match s.execute(
            "object.set_cut_options",
            json!({ "ids": [id], "mode": mode }),
            Origin::Agent,
        ) {
            Err(CommandError::Refused(why)) => assert_eq!(why, text::CENTRE_CUT_FIXED),
            other => panic!("{mode}: {other:?}"),
        }
    }
    // Its own mode and the overcut can be set.
    run(
        &mut s,
        "object.set_cut_options",
        json!({ "ids": [id], "mode": "all_lines", "overcut_mm": 1.0 }),
    );

    // Back to Outline: Object outlines, which can change.
    set(&mut s, id, json!({ "draw": "outline" }));
    let st = state_of(&mut s, id);
    assert_eq!(st["cut"]["mode"], "object_outlines");
    assert!(paths_on_mat(&s, id).iter().all(|(_, closed)| *closed));
    run(
        &mut s,
        "object.set_cut_options",
        json!({ "ids": [id], "mode": "merged_outline" }),
    );
    // Other edits keep the mode the person chose.
    set(&mut s, id, json!({ "text": "Hello!" }));
    assert_eq!(state_of(&mut s, id)["cut"]["mode"], "merged_outline");
    set(&mut s, id, json!({ "draw": "centre_line" }));
    assert_eq!(state_of(&mut s, id)["cut"]["mode"], "all_lines");

    // A saved file that says otherwise opens in All lines.
    let path = d.out.path().join("centre.flatcraft");
    run(&mut s, "project.save", json!({ "path": path }));
    let mut archive = Archive::read(&path).unwrap();
    archive.project["objects"][0]["cut"]["mode"] = json!("object_outlines");
    let edited = d.out.path().join("edited.flatcraft");
    archive.write(&edited).unwrap();
    run(&mut s, "project.open", json!({ "path": edited }));
    assert_eq!(state_of(&mut s, id)["cut"]["mode"], "all_lines");
}

#[test]
fn a_letter_too_bold_is_drawn_around_its_edge_among_centre_lines() {
    let d = dirs();
    let mut s = text_session(&d);
    // No shipped letter is too bold: the H is made so.
    let lookup = FontLibrary::shipped().try_find(&FontLibrary::default_font());
    let flatcraft_import::text::library::Lookup::Found(face) = lookup else {
        panic!("{lookup:?}");
    };
    let h = face.font.charmap().map_unicode('H').unwrap().to_u32();
    text::centre::pretend_too_bold(&face, h);
    let r = run(
        &mut s,
        "object.text",
        json!({ "text": "Hi", "draw": "centre_line", "at": { "x": 20.0, "y": 30.0 } }),
    );
    assert_eq!(r["wide_letters"], 1, "{r}");
    let id = r["id"].as_u64().unwrap();
    let st = state_of(&mut s, id);
    assert_eq!(st["text"]["wide_letters"], 1);
    assert_eq!(st["cut"]["mode"], "all_lines");
    // The H's edge, one closed ring, and the i's open lines in one
    // object, cut along every line.
    let paths = paths_on_mat(&s, id);
    let rings = paths.iter().filter(|(_, closed)| *closed).count();
    assert_eq!(rings, 1, "{paths:?}");
    assert!(paths.len() > rings, "{paths:?}");
    reads_back_whole(&s, id, "a too bold letter");
    // The ring is the H, left of the i.
    let right_of_ring = paths
        .iter()
        .filter(|(_, closed)| *closed)
        .flat_map(|(l, _)| l.iter().map(|p| p.x))
        .fold(f64::MIN, f64::max);
    let left_of_lines = paths
        .iter()
        .filter(|(_, closed)| !*closed)
        .flat_map(|(l, _)| l.iter().map(|p| p.x))
        .fold(f64::MAX, f64::min);
    assert!(right_of_ring < left_of_lines, "{paths:?}");
}

#[test]
fn plex_letters_are_never_too_bold() {
    let d = dirs();
    let mut s = text_session(&d);
    let r = run(
        &mut s,
        "object.text",
        json!({ "text": "Hello world", "draw": "centre_line", "at": { "x": 20.0, "y": 30.0 } }),
    );
    assert_eq!(r["wide_letters"], 0, "{r}");
    let id = r["id"].as_u64().unwrap();
    assert_eq!(state_of(&mut s, id)["text"]["wide_letters"], 0);
    // Every letter but the o's is open lines.
    let paths = paths_on_mat(&s, id);
    assert_eq!(paths.iter().filter(|(_, closed)| *closed).count(), 2);
}

#[test]
fn a_uniform_resize_changes_the_size_and_the_next_edit_stays_put() {
    let d = dirs();
    let mut s = text_session(&d);
    let id = text(
        &mut s,
        "HI",
        json!({ "size_mm": 10.0, "letter_spacing_mm": 1.0 }),
    );
    let (x0, y0, x1, y1) = bounds_of(&mut s, id);
    run(
        &mut s,
        "object.scale",
        json!({ "ids": [id], "factor": 2.0 }),
    );
    let st = state_of(&mut s, id);
    assert_eq!(st["text"]["size_mm"], 20.0);
    assert_eq!(st["text"]["letter_spacing_mm"], 2.0);
    assert_eq!(st["transform"]["scale_x"], 1.0);
    assert_eq!(st["transform"]["scale_y"], 1.0);
    // The ink is twice as large, about its centre.
    let (a0, b0, a1, b1) = bounds_of(&mut s, id);
    assert!(near(a1 - a0, 2.0 * (x1 - x0), 0.02), "{a0} {a1} {x0} {x1}");
    assert!(near(b1 - b0, 2.0 * (y1 - y0), 0.02), "{b0} {b1} {y0} {y1}");
    assert!(near(a0 + a1, x0 + x1, 0.02) && near(b0 + b1, y0 + y1, 0.02));
    // The next edit does not move the letters.
    let first = first_letter_box(&s, id);
    set(&mut s, id, json!({ "text": "HI!" }));
    let now = first_letter_box(&s, id);
    assert!(same_box(first, now, 1e-4), "{first:?} {now:?}");
    assert_eq!(state_of(&mut s, id)["text"]["size_mm"], 20.0);
}

#[test]
fn a_text_dragged_large_stays_smooth() {
    use flatcraft_import::text::layout::{Settings, layout, placed_outline};
    use flatcraft_import::text::library::Lookup;
    use kurbo::ParamCurveNearest as _;

    let d = dirs();
    let mut s = text_session(&d);
    let id = text(&mut s, "O", json!({ "size_mm": 5.0 }));
    run(
        &mut s,
        "object.scale",
        json!({ "ids": [id], "factor": 20.0 }),
    );
    let o = s.doc().document.get(ObjectId(id)).unwrap().clone();
    let t = o.text.clone().unwrap();
    assert_eq!(t.size_mm, 100.0);
    let Lookup::Found(face) = FontLibrary::shipped().try_find(&FontLibrary::default_font()) else {
        panic!("no Plex");
    };
    let l = layout(
        &face,
        &Settings {
            string: "O",
            size_mm: 100.0,
            letter_spacing_mm: 0.0,
            line_spacing: 1.0,
            align: flatcraft_core::text::Align::Left,
        },
    );
    let exact = placed_outline(&face, &l, &l.lines[0].glyphs[0]).unwrap();
    let segments: Vec<_> = exact.segments().collect();
    let off = |p: Point| {
        segments
            .iter()
            .map(|seg| seg.nearest(p, 1e-9).distance_sq.sqrt())
            .fold(f64::INFINITY, f64::min)
    };
    // The page's points in the layout's mm.
    let (bx, by) = (t.baseline[0], t.baseline[1]);
    let mut worst: f64 = 0.0;
    let mut rings = 0;
    for p in o.geometry.iter() {
        let mut ring: Vec<Point> = Vec::new();
        for el in p.path.elements() {
            match el {
                kurbo::PathEl::MoveTo(q) | kurbo::PathEl::LineTo(q) => {
                    ring.push(Point::new(q.x - bx, q.y - by));
                }
                kurbo::PathEl::ClosePath => {
                    rings += 1;
                    ring.push(ring[0]);
                    for w in ring.windows(2) {
                        worst = worst.max(off(w[0].midpoint(w[1])));
                    }
                    ring.clear();
                }
                other => panic!("{other:?}"),
            }
        }
    }
    assert_eq!(rings, 2);
    assert!(worst <= 0.02, "{worst} mm off the letter");
}

#[test]
fn a_text_in_a_scaled_group_changes_its_size() {
    let d = dirs();
    let mut s = text_session(&d);
    let id = text(&mut s, "Hi", json!({ "size_mm": 10.0 }));
    let square = import_svg(&mut s, "square", SQUARE);
    run(
        &mut s,
        "object.move",
        json!({ "ids": [square], "x_mm": 60.0, "y_mm": 40.0 }),
    );
    let g = run(&mut s, "object.group", json!({ "ids": [id, square] }))["group_id"]
        .as_u64()
        .unwrap();
    let centre = |s: &Session| {
        s.doc()
            .document
            .get(ObjectId(square))
            .unwrap()
            .transform
            .center_mm
    };
    let before = anchor(&s, id) - centre(&s);
    run(&mut s, "object.scale", json!({ "ids": [g], "factor": 0.5 }));
    let st = state_of(&mut s, id);
    assert_eq!(st["text"]["size_mm"], 5.0);
    assert_eq!(st["transform"]["scale_x"], 1.0);
    assert_eq!(st["transform"]["scale_y"], 1.0);
    // The layout of the group stays: the text's point against the square.
    let after = anchor(&s, id) - centre(&s);
    assert!(
        near(after.x, before.x * 0.5, 1e-6) && near(after.y, before.y * 0.5, 1e-6),
        "{before:?} {after:?}"
    );
    let sq = state_of(&mut s, square);
    assert_eq!(sq["transform"]["scale_x"], 0.5);
}

#[test]
fn linked_copies_of_a_text_resize_together() {
    let d = dirs();
    let mut s = text_session(&d);
    let id = text(&mut s, "Hi", json!({}));
    let copy = run(
        &mut s,
        "object.copies",
        json!({ "id": id, "count": 1, "linked": true }),
    );
    let copy = copy["ids"][0].as_u64().unwrap_or_else(|| panic!("{copy}"));
    let centre = |s: &Session, i: u64| {
        s.doc()
            .document
            .get(ObjectId(i))
            .unwrap()
            .transform
            .center_mm
    };
    let was = centre(&s, copy);
    run(
        &mut s,
        "object.scale",
        json!({ "ids": [id], "factor": 2.0 }),
    );
    assert_eq!(state_of(&mut s, copy)["text"]["size_mm"], 20.0);
    assert_eq!(state_of(&mut s, copy)["transform"]["scale_x"], 1.0);
    // The copy changed about its own centre.
    let now = centre(&s, copy);
    assert!(
        near(now.x, was.x, 1e-4) && near(now.y, was.y, 1e-4),
        "{was:?} {now:?}"
    );
    let doc = &s.doc().document;
    assert!(
        doc.get(ObjectId(id))
            .unwrap()
            .shares_with(doc.get(ObjectId(copy)).unwrap())
    );
    // Both in one call: the size doubles once.
    run(
        &mut s,
        "object.scale",
        json!({ "ids": [id, copy], "factor": 2.0, "group": true }),
    );
    assert_eq!(state_of(&mut s, copy)["text"]["size_mm"], 40.0);
    assert_eq!(state_of(&mut s, id)["text"]["size_mm"], 40.0);
}

#[test]
fn a_resize_works_without_the_font() {
    let d = dirs();
    let mut a = text_session(&d);
    let id = text(
        &mut a,
        "Hi there",
        json!({ "font": { "postscript_name": "IBMPlexMonoVar-Bold" }, "letter_spacing_mm": 0.5 }),
    );
    let path = d.out.path().join("text.flatcraft");
    run(&mut a, "project.save", json!({ "path": path }));

    let d2 = dirs();
    let mut b = session(&d2);
    run(&mut b, "project.open", json!({ "path": path }));
    let (x0, y0, x1, y1) = bounds_of(&mut b, id);
    run(
        &mut b,
        "object.scale",
        json!({ "ids": [id], "factor": 2.0 }),
    );
    let st = state_of(&mut b, id);
    assert_eq!(st["text"]["font_installed"], false);
    assert_eq!(st["text"]["size_mm"], 20.0);
    assert_eq!(st["text"]["letter_spacing_mm"], 1.0);
    assert_eq!(st["transform"]["scale_x"], 1.0);
    let (a0, b0, a1, b1) = bounds_of(&mut b, id);
    assert!(near(a1 - a0, 2.0 * (x1 - x0), 1e-3), "{a0} {a1} {x0} {x1}");
    assert!(near(b1 - b0, 2.0 * (y1 - y0), 1e-3));
    assert!(near(a0 + a1, x0 + x1, 1e-3) && near(b0 + b1, y0 + y1, 1e-3));

    // Saved and opened again: the new size is in its source.
    let resized = d2.out.path().join("resized.flatcraft");
    run(&mut b, "project.save", json!({ "path": resized }));
    let saved = b.doc().document.get(ObjectId(id)).unwrap().clone();
    let d3 = dirs();
    let mut c = session(&d3);
    run(&mut c, "project.open", json!({ "path": resized }));
    let o = c.doc().document.get(ObjectId(id)).unwrap();
    assert_eq!(*o.geometry, *saved.geometry);
    assert_eq!(o.local_bounds, saved.local_bounds);
    assert_eq!(o.text, saved.text);
    assert!(same_point(
        text::anchor_on_mat(o),
        text::anchor_on_mat(&saved)
    ));
    assert_eq!(bounds_of(&mut c, id), (a0, b0, a1, b1));

    // The Size alone can be set too; the alignment point stays.
    let at = anchor(&c, id);
    set(&mut c, id, json!({ "size_mm": 30.0 }));
    let st = state_of(&mut c, id);
    assert_eq!(st["text"]["size_mm"], 30.0);
    assert!(same_point(anchor(&c, id), at));
    let (c0, _, c1, _) = bounds_of(&mut c, id);
    assert!(near(c1 - c0, 1.5 * (a1 - a0), 1e-3));
}

#[test]
fn a_resize_waits_while_the_fonts_load() {
    let d = dirs();
    let mut s = text_session(&d);
    let id = text(
        &mut s,
        "שלום",
        json!({ "font": { "family": "IBM Plex Sans Hebrew", "style": "Regular" } }),
    );
    let (tx, rx) = std::sync::mpsc::channel();
    s.set_fonts(FontLibrary::loading_until(
        vec![fixture_font("IBMPlexSansHebrew-Regular.ttf")],
        rx,
    ));
    match scale(&mut s, json!({ "ids": [id], "factor": 2.0 })) {
        Err(CommandError::Refused(why)) => assert_eq!(why, STILL_LOOKING),
        other => panic!("{other:?}"),
    }
    assert_eq!(state_of(&mut s, id)["text"]["size_mm"], 10.0);
    tx.send(()).unwrap();
}

#[test]
fn a_stretch_stays_a_stretch() {
    let d = dirs();
    let mut s = text_session(&d);
    let id = text(&mut s, "Hi", json!({}));
    let (x0, _, x1, _) = bounds_of(&mut s, id);
    run(
        &mut s,
        "object.scale",
        json!({ "ids": [id], "width_mm": 2.0 * (x1 - x0), "keep_aspect": false }),
    );
    let st = state_of(&mut s, id);
    assert_eq!(st["text"]["size_mm"], 10.0);
    assert!(
        near(st["transform"]["scale_x"].as_f64().unwrap(), 2.0, 1e-9),
        "{st}"
    );
    assert_eq!(st["transform"]["scale_y"], 1.0);
}

#[test]
fn sizes_out_of_range_are_refused() {
    let d = dirs();
    let mut s = text_session(&d);
    let id = text(&mut s, "Hi", json!({ "size_mm": 400.0 }));
    match scale(&mut s, json!({ "ids": [id], "factor": 2.0 })) {
        Err(CommandError::InvalidParams(why)) => assert_eq!(why, text::SIZE_RANGE),
        other => panic!("{other:?}"),
    }
    assert_eq!(state_of(&mut s, id)["text"]["size_mm"], 400.0);
    let small = text(&mut s, "Hi", json!({ "size_mm": 10.0 }));
    run(
        &mut s,
        "object.scale",
        json!({ "ids": [small], "factor": 0.1 }),
    );
    assert_eq!(state_of(&mut s, small)["text"]["size_mm"], 1.0);
    match scale(&mut s, json!({ "ids": [small], "factor": 0.5 })) {
        Err(CommandError::InvalidParams(why)) => assert_eq!(why, text::SIZE_RANGE),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_text_in_an_auto_copy_unit_resizes_only_about_its_centre() {
    let d = dirs();
    let mut s = text_session(&d);
    let id = text(&mut s, "Hi", json!({}));
    let square = import_svg(&mut s, "square", SQUARE);
    run(
        &mut s,
        "object.move",
        json!({ "ids": [square], "x_mm": 30.0, "y_mm": 20.0 }),
    );
    let tag = run(&mut s, "object.group", json!({ "ids": [id, square] }))["group_id"]
        .as_u64()
        .unwrap();
    run(
        &mut s,
        "group.auto_copy",
        json!({ "id": tag, "frame": { "x": 0.0, "y": 0.0, "w": 250.0, "h": 150.0 }, "count": 3,
                "allow_turning": false }),
    );
    // About another point the text would move against its square.
    match scale(
        &mut s,
        json!({ "ids": [id], "factor": 1.5, "anchor": "top_right" }),
    ) {
        Err(CommandError::Refused(why)) => {
            assert_eq!(why, flatcraft_engine::auto_group::copies::UNIT_SHAPE);
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(state_of(&mut s, id)["text"]["size_mm"], 10.0);
    // About its centre every copy follows.
    run(
        &mut s,
        "object.scale",
        json!({ "ids": [id], "factor": 1.5 }),
    );
    let doc = &s.doc().document;
    let texts: Vec<_> = doc.objects.iter().filter(|o| o.text.is_some()).collect();
    assert_eq!(texts.len(), 3);
    for t in texts {
        assert_eq!(t.text.as_ref().unwrap().size_mm, 15.0);
    }
}

// ---------------------------------------------------------------- Convert to paths, Break apart

/// `id` on `cmd` with `p`, as an agent: the error.
fn refused_by(s: &mut Session, cmd: &str, p: Value) -> CommandError {
    match s.execute(cmd, p.clone(), Origin::Agent) {
        Ok(v) => panic!("{cmd} {p}: not refused: {v}"),
        Err(e) => e,
    }
}

/// Converts `ids` to paths as the person; the reply's ids.
fn to_paths(s: &mut Session, ids: &[u64]) -> Vec<u64> {
    let r = run(s, "object.text_to_paths", json!({ "ids": ids }));
    r["ids"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_u64().unwrap())
        .collect()
}

/// A text of `extra` converted to paths cuts the same lines as before,
/// also after a save and an open, and is a plain SVG object.
fn converts_and_cuts_the_same(extra: Value) {
    let d = dirs();
    let mut s = text_session(&d);
    let id = text(&mut s, "Hi", extra);
    let before_cut = common::cut_lines(&s);
    assert!(!before_cut.is_empty());
    let o = s.doc().document.get(ObjectId(id)).unwrap().clone();
    let st = state_of(&mut s, id);
    let steps = s.doc().undo.undo_len();

    assert_eq!(to_paths(&mut s, &[id]), [id]);
    assert_eq!(s.doc().undo.undo_len(), steps + 1);
    let now = s.doc().document.get(ObjectId(id)).unwrap().clone();
    assert!(now.text.is_none());
    assert!(std::sync::Arc::ptr_eq(&now.geometry, &o.geometry));
    assert_eq!(now.transform, o.transform);
    assert_eq!(now.local_bounds, o.local_bounds);
    assert_eq!(now.frame, o.frame);
    assert_eq!(now.cut, o.cut);
    assert_eq!(now.name, "Hi");
    let (Source::Svg { name, bytes }, Source::Svg { bytes: was, .. }) = (&now.source, &o.source)
    else {
        panic!("not an SVG source");
    };
    assert_eq!(name, "Hi.svg");
    assert_eq!(bytes, was);
    let after = state_of(&mut s, id);
    assert_eq!(after["kind"], "svg");
    assert!(
        after.get("text").is_none() || after["text"].is_null(),
        "{after}"
    );
    assert_eq!(after["cut"], st["cut"]);
    assert_eq!(after["bounds_mm"], st["bounds_mm"]);
    assert_eq!(common::cut_lines(&s), before_cut);

    // Saved and opened: still the same cut, in the same place.
    let path = d.out.path().join("paths.flatcraft");
    run(&mut s, "project.save", json!({ "path": path }));
    let d2 = dirs();
    let mut b = session(&d2);
    let r = run(&mut b, "project.open", json!({ "path": path }));
    assert_eq!(r["warnings"], json!([]), "{r}");
    let opened = b.doc().document.get(ObjectId(id)).unwrap();
    assert!(opened.text.is_none());
    assert_eq!(opened.cut, o.cut);
    assert_eq!(state_of(&mut b, id)["bounds_mm"], st["bounds_mm"]);
    assert_eq!(common::cut_lines(&b), before_cut);

    // A plain object: its cut options change like any other's.
    run(
        &mut s,
        "object.set_cut_options",
        json!({ "ids": [id], "mode": "merged_outline" }),
    );

    // One undo brings the text back.
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "edit.undo", json!({}));
    let back = s.doc().document.get(ObjectId(id)).unwrap();
    assert_eq!(back.text, o.text);
    assert_eq!(back.source, o.source);
    assert_eq!(state_of(&mut s, id)["kind"], "text");
}

#[test]
fn convert_to_paths_keeps_the_look() {
    converts_and_cuts_the_same(json!({}));
}

#[test]
fn a_centre_line_text_converted_cuts_the_same_lines() {
    converts_and_cuts_the_same(json!({ "draw": "centre_line" }));
}

#[test]
fn convert_to_paths_takes_the_selection_and_refuses_a_drawing() {
    let d = dirs();
    let mut s = text_session(&d);
    let square = import_svg(&mut s, "square", SQUARE);
    match refused_by(&mut s, "object.text_to_paths", json!({ "ids": [square] })) {
        CommandError::InvalidParams(why) => {
            assert_eq!(
                why,
                text::NOT_A_TEXT_OR_SHAPE.replace("{id}", &square.to_string())
            );
        }
        other => panic!("{other:?}"),
    }
    // A group of drawings is named by the group's own id.
    let other = import_svg(&mut s, "other", SQUARE);
    let g = run(&mut s, "object.group", json!({ "ids": [square, other] }))["group_id"]
        .as_u64()
        .unwrap();
    match refused_by(&mut s, "object.text_to_paths", json!({ "ids": [g] })) {
        CommandError::InvalidParams(why) => {
            assert_eq!(
                why,
                text::NOT_A_TEXT_OR_SHAPE.replace("{id}", &g.to_string())
            );
        }
        other => panic!("{other:?}"),
    }
    let id = text(&mut s, "Hi", json!({}));
    // The selection, a text and a drawing: only the text is converted.
    run(&mut s, "object.select", json!({ "ids": [id, square] }));
    let r = run(&mut s, "object.text_to_paths", json!({}));
    assert_eq!(r["ids"], json!([id]));
    assert!(s.doc().document.get(ObjectId(id)).unwrap().text.is_none());
    // A font still loading does not matter: nothing is shaped.
    let id2 = text(&mut s, "Ho", json!({}));
    let (tx, rx) = std::sync::mpsc::channel();
    s.set_fonts(FontLibrary::loading_until(Vec::new(), rx));
    assert_eq!(to_paths(&mut s, &[id2]), [id2]);
    tx.send(()).unwrap();
}

#[test]
fn converting_a_linked_copy_leaves_the_others_texts() {
    let d = dirs();
    let mut s = text_session(&d);
    let id = text(&mut s, "Hi", json!({}));
    let r = run(
        &mut s,
        "object.copies",
        json!({ "id": id, "count": 2, "linked": true }),
    );
    let copies: Vec<u64> = r["ids"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_u64().unwrap())
        .collect();
    assert_eq!(copies.len(), 2);
    assert_eq!(to_paths(&mut s, &[copies[0]]), [copies[0]]);
    let doc = &s.doc().document;
    let gone = doc.get(ObjectId(copies[0])).unwrap();
    assert!(gone.text.is_none());
    assert!(gone.link_group.is_none());
    let (a, b) = (
        doc.get(ObjectId(id)).unwrap(),
        doc.get(ObjectId(copies[1])).unwrap(),
    );
    assert!(a.text.is_some() && b.text.is_some());
    assert!(a.link_group.is_some() && a.link_group == b.link_group);
    assert!(a.shares_with(b));
    // The texts still change together; the converted one stays as it is.
    set(&mut s, id, json!({ "text": "Hello" }));
    assert_eq!(words_of(&s, copies[1]), "Hello");
    assert!(
        s.doc()
            .document
            .get(ObjectId(copies[0]))
            .unwrap()
            .text
            .is_none()
    );
    // Undo twice: the copy is a text again, linked as before, and all
    // three change together.
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "edit.undo", json!({}));
    let link = |s: &Session, m: u64| s.doc().document.get(ObjectId(m)).unwrap().link_group;
    assert_eq!(words_of(&s, copies[0]), "Hi");
    assert!(link(&s, id).is_some() && link(&s, copies[0]) == link(&s, id));
    set(&mut s, id, json!({ "text": "Again" }));
    for m in [id, copies[0], copies[1]] {
        assert_eq!(words_of(&s, m), "Again");
    }

    // A pair: the other's lone link goes with the conversion, and comes
    // back with undo; redo converts again.
    let d = dirs();
    let mut s = text_session(&d);
    let id = text(&mut s, "Hi", json!({}));
    let r = run(
        &mut s,
        "object.copies",
        json!({ "id": id, "count": 1, "linked": true }),
    );
    let other = r["ids"][0].as_u64().unwrap();
    let was = link(&s, id);
    assert!(was.is_some() && link(&s, other) == was);
    assert_eq!(to_paths(&mut s, &[other]), [other]);
    assert!(link(&s, id).is_none() && link(&s, other).is_none());
    assert!(s.doc().document.get(ObjectId(id)).unwrap().text.is_some());
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(link(&s, id), was);
    assert_eq!(link(&s, other), was);
    assert_eq!(words_of(&s, other), "Hi");
    let doc = &s.doc().document;
    assert!(
        doc.get(ObjectId(id))
            .unwrap()
            .shares_with(doc.get(ObjectId(other)).unwrap())
    );
    run(&mut s, "edit.redo", json!({}));
    assert!(
        s.doc()
            .document
            .get(ObjectId(other))
            .unwrap()
            .text
            .is_none()
    );
    assert!(link(&s, id).is_none() && link(&s, other).is_none());
    assert_eq!(words_of(&s, id), "Hi");
}

#[test]
fn a_text_in_an_auto_copy_group_is_converted_only_with_its_group_plain() {
    let d = dirs();
    let mut s = text_session(&d);
    let id = text(&mut s, "HI", json!({}));
    run(
        &mut s,
        "group.auto_copy",
        json!({ "id": id, "frame": { "x": 0.0, "y": 0.0, "w": 200.0, "h": 100.0 }, "count": 3 }),
    );
    let steps = s.doc().undo.undo_len();
    match refused_by(&mut s, "object.text_to_paths", json!({ "ids": [id] })) {
        CommandError::Refused(why) => {
            assert_eq!(why, flatcraft_engine::auto_group::copies::LINKS_STAY);
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(s.doc().undo.undo_len(), steps);
    assert!(s.doc().document.get(ObjectId(id)).unwrap().text.is_some());
    // Break apart says the same as for any object in such a group.
    match refused_by(&mut s, "object.break_apart", json!({ "ids": [id] })) {
        CommandError::Refused(why) => {
            assert_eq!(why, flatcraft_engine::auto_group::copies::BREAK_IN_COPY);
        }
        other => panic!("{other:?}"),
    }
    // Made a normal group, as the refusal says, the text converts.
    let g = s
        .doc()
        .document
        .get(ObjectId(id))
        .unwrap()
        .parent
        .unwrap()
        .0;
    run(&mut s, "group.make_plain", json!({ "group_id": g }));
    assert_eq!(to_paths(&mut s, &[id]), [id]);
    assert!(s.doc().document.get(ObjectId(id)).unwrap().text.is_none());
}

#[test]
fn edit_shapes_is_refused_on_text() {
    let d = dirs();
    let mut s = text_session(&d);
    let id = text(&mut s, "Hi", json!({}));
    let shape = json!([{ "shape": 1 }]);
    for (cmd, p) in [
        ("object.shapes", json!({ "id": id })),
        (
            "shape.move",
            json!({ "id": id, "shapes": shape, "dx_mm": 1.0 }),
        ),
        (
            "shape.scale",
            json!({ "id": id, "shapes": shape, "factor": 1.5 }),
        ),
        (
            "shape.rotate",
            json!({ "id": id, "shapes": shape, "degrees": 10.0 }),
        ),
        ("shape.hide", json!({ "id": id, "shapes": shape })),
        ("shape.show", json!({ "id": id })),
        ("shape.reset", json!({ "id": id })),
    ] {
        match refused_by(&mut s, cmd, p) {
            CommandError::Refused(why) => assert_eq!(why, text::TEXT_NO_SHAPES, "{cmd}"),
            other => panic!("{cmd}: {other:?}"),
        }
    }
    // After Convert to paths its shapes can be edited.
    to_paths(&mut s, &[id]);
    run(
        &mut s,
        "shape.move",
        json!({ "id": id, "shapes": shape, "dx_mm": 1.0 }),
    );
}

/// Every subpath of the objects `ids` on the mat, sorted by its first
/// point, with whether it is closed.
fn sorted_paths(s: &Session, ids: &[u64]) -> Vec<(Vec<Point>, bool)> {
    let mut all: Vec<(Vec<Point>, bool)> = ids.iter().flat_map(|id| paths_on_mat(s, *id)).collect();
    // By the first point, to a tenth of a micrometre: paths read back in
    // f32 differ below that, and a centre line's stem and the crossbar
    // that leaves it start on the same x.
    let key = |p: &(Vec<Point>, bool)| {
        let r = |v: f64| (v * 1e4).round() as i64;
        (r(p.0[0].x), r(p.0[0].y), p.0.len())
    };
    all.sort_by_key(key);
    all
}

/// Breaks apart a "Hi" of `extra`: the parts are plain, lie exactly where
/// the letters were and cut the same lines. Returns how many parts.
fn breaks_in_place(extra: Value) -> usize {
    let d = dirs();
    let mut s = text_session(&d);
    let id = text(&mut s, "Hi", extra);
    let before = sorted_paths(&s, &[id]);
    let before_cut = common::cut_lines(&s).len();
    let r = run(&mut s, "object.break_apart", json!({ "ids": [id] }));
    assert_eq!(r["note"], text::BROKE_TEXT, "{r}");
    let parts: Vec<u64> = r["broken"][0]["parts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_u64().unwrap())
        .collect();
    let doc = &s.doc().document;
    for p in &parts {
        let o = doc.get(ObjectId(*p)).unwrap();
        assert!(o.text.is_none(), "{}", o.name);
        assert!(o.link_group.is_none() && o.shapes.is_none(), "{}", o.name);
    }
    assert!(doc.get(ObjectId(id)).is_none());
    // Point by point where the letters were.
    let after = sorted_paths(&s, &parts);
    assert_eq!(after.len(), before.len());
    for ((a, ca), (b, cb)) in before.iter().zip(&after) {
        assert_eq!(ca, cb);
        assert_eq!(a.len(), b.len());
        // Each part is read back from its own SVG in f32: 30 mm in f32
        // is good to about 2e-6 mm.
        for (p, q) in a.iter().zip(b) {
            assert!(p.distance(*q) < 1e-5, "{p:?} {q:?}");
        }
    }
    assert_eq!(common::cut_lines(&s).len(), before_cut);
    for p in s
        .doc()
        .document
        .objects
        .iter()
        .flat_map(|o| o.geometry.iter())
    {
        assert_eq!(p.color, Some([0, 0, 0]), "letters are black, no gradient");
    }
    parts.len()
}

#[test]
fn break_apart_makes_one_object_per_letter() {
    // The H, and the stem and dot of the i.
    assert_eq!(breaks_in_place(json!({})), 3);
    // A centre line text breaks into one part per line.
    let lines = breaks_in_place(json!({ "draw": "centre_line" }));
    assert!(lines >= 3, "{lines}");

    // A drawing broken apart has no note.
    let d2 = dirs();
    let mut s2 = session(&d2);
    let two = import_svg(
        &mut s2,
        "two",
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="30mm" height="10mm" viewBox="0 0 30 10"><path d="M0 0H10V10H0Z"/><path d="M20 0H30V10H20Z"/></svg>"#,
    );
    let r = run(&mut s2, "object.break_apart", json!({ "ids": [two] }));
    assert!(r.get("note").is_none(), "{r}");
}

#[test]
fn reload_and_relink_refuse_text() {
    let d = dirs();
    let mut s = text_session(&d);
    let id = text(&mut s, "Hi", json!({}));
    let file = d.out.path().join("square.svg");
    std::fs::write(&file, SQUARE).unwrap();
    for (cmd, p) in [
        ("object.reload", json!({ "ids": [id] })),
        ("object.relink", json!({ "id": id, "path": file })),
        ("object.retrace", json!({ "id": id, "settings": {} })),
    ] {
        let e = refused_by(&mut s, cmd, p.clone());
        match &e {
            CommandError::Refused(why) if why == text::TEXT_NO_FILE => {}
            _ => panic!("{cmd} {p}: {e:?}"),
        }
    }
    // With items, relink lists the text as failed and goes on.
    let r = run(
        &mut s,
        "object.relink",
        json!({ "items": [{ "id": id, "path": file }] }),
    );
    assert_eq!(
        r["failed"][0]["reason"],
        format!("Refused: {}", text::TEXT_NO_FILE),
        "{r}"
    );
    // A group that holds a text and a drawing reloads the drawing and
    // passes the text by.
    let square = import_svg(&mut s, "square", SQUARE);
    let g = run(&mut s, "object.group", json!({ "ids": [id, square] }))["group_id"]
        .as_u64()
        .unwrap();
    run(&mut s, "object.reload", json!({ "ids": [g] }));
    assert!(s.doc().document.get(ObjectId(id)).unwrap().text.is_some());
    // A reload of everything passes a text by.
    let r = run(&mut s, "object.reload", json!({}));
    assert_eq!(r["reloaded"], json!([]), "{r}");
}

#[test]
fn offset_and_copies_take_a_text() {
    let d = dirs();
    let mut s = text_session(&d);
    let id = text(&mut s, "Hi", json!({}));
    let r = run(
        &mut s,
        "object.offset",
        json!({ "ids": [id], "distance_mm": 2.0 }),
    );
    let outline = r["created"][0].as_u64().unwrap_or_else(|| panic!("{r}"));
    let o = state_of(&mut s, outline);
    assert_eq!(o["kind"], "offset", "{o}");
    let r = run(&mut s, "object.duplicate", json!({ "ids": [id] }));
    let copy = r["ids"][0].as_u64().unwrap_or_else(|| panic!("{r}"));
    let doc = &s.doc().document;
    assert_eq!(
        doc.get(ObjectId(copy)).unwrap().text,
        doc.get(ObjectId(id)).unwrap().text
    );
    assert!(doc.get(ObjectId(copy)).unwrap().text.is_some());
}

#[test]
fn an_outline_follows_its_text() {
    let d = dirs();
    let mut s = text_session(&d);
    let id = text(&mut s, "Hi", json!({}));
    let r = run(
        &mut s,
        "object.offset",
        json!({ "ids": [id], "distance_mm": 2.0 }),
    );
    let outline = r["created"][0].as_u64().unwrap_or_else(|| panic!("{r}"));
    let geometry = |s: &Session| {
        s.doc()
            .document
            .get(ObjectId(outline))
            .unwrap()
            .geometry
            .clone()
    };
    let (x0, _, x1, _) = bounds_of(&mut s, outline);
    let g0 = geometry(&s);

    // Wider words: a wider outline.
    set(&mut s, id, json!({ "text": "Hi Hi" }));
    let g1 = geometry(&s);
    assert!(!std::sync::Arc::ptr_eq(&g0, &g1));
    let (a0, _, a1, _) = bounds_of(&mut s, outline);
    let (t0, _, t1, _) = bounds_of(&mut s, id);
    assert!(a1 - a0 > x1 - x0 + 5.0, "{a0} {a1} {x0} {x1}");
    assert!(near(a1 - a0, t1 - t0 + 4.0, 0.1), "{a0} {a1} {t0} {t1}");

    // A resize: the outline grows with the text and keeps its distance.
    run(
        &mut s,
        "object.scale",
        json!({ "ids": [id], "factor": 2.0 }),
    );
    assert_eq!(state_of(&mut s, id)["text"]["size_mm"], 20.0);
    let g2 = geometry(&s);
    assert!(!std::sync::Arc::ptr_eq(&g1, &g2));
    let (b0, _, b1, _) = bounds_of(&mut s, outline);
    let (u0, _, u1, _) = bounds_of(&mut s, id);
    assert!(near(u1 - u0, 2.0 * (t1 - t0), 1e-3));
    assert!(near(b1 - b0, u1 - u0 + 4.0, 0.1), "{b0} {b1} {u0} {u1}");
}

#[test]
fn a_thin_strip_in_a_text_is_not_told_to_use_edit_shapes() {
    let d = dirs();
    let mut s = text_session(&d);
    // Two I's set so close that the sheet between them, in a stencil, is
    // far thinner than the blade can cut well.
    let id = text(
        &mut s,
        "II",
        json!({ "size_mm": 20.0, "letter_spacing_mm": -2.5 }),
    );
    run(
        &mut s,
        "object.set_keep",
        json!({ "ids": [id], "keep": "stencil" }),
    );
    let all = run(&mut s, "document.check", json!({}));
    let found: Vec<&Value> = all["issues"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|i| i["code"] == "thin_slivers" && i["object_ids"] == json!([id]))
        .collect();
    assert!(!found.is_empty(), "{all}");
    for issue in found {
        let hint = issue["hint"].as_str().unwrap();
        assert!(!hint.contains("Edit shapes"), "{hint}");
    }
}

/// The `thin_slivers` hints of `document.check`.
fn thin_hints(s: &mut Session) -> Vec<String> {
    run(s, "document.check", json!({}))["issues"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|i| i["code"] == "thin_slivers")
        .map(|i| i["hint"].as_str().unwrap().to_string())
        .collect()
}

#[test]
fn thin_letters_get_advice_for_a_text() {
    use flatcraft_engine::report::THIN_TEXT_STRIPS_HINT;
    let t = THIN_TEXT_STRIPS_HINT;
    assert!(!t.contains("drawing app"), "{t}");
    assert!(!t.contains("Edit shapes"), "{t}");
    assert!(!t.contains("bolder"), "{t}");
    assert!(!t.contains('\u{2014}'), "{t}");
    // A letter's own stroke around its counter is no strip between
    // shapes: small default letters raise nothing.
    for words in ["O", "e", "Hello", "Bag"] {
        for size in [6.0, 8.0, 10.0] {
            let d = dirs();
            let mut s = text_session(&d);
            text(&mut s, words, json!({ "size_mm": size }));
            assert!(thin_hints(&mut s).is_empty(), "{words} at {size} mm");
        }
    }
    // Two letters set very close, without touching, in a stencil: the
    // strip of sheet between them may tear.
    let d = dirs();
    let mut s = text_session(&d);
    let id = text(
        &mut s,
        "II",
        json!({ "size_mm": 20.0, "letter_spacing_mm": -3.0 }),
    );
    run(
        &mut s,
        "object.set_keep",
        json!({ "ids": [id], "keep": "stencil" }),
    );
    assert_eq!(thin_hints(&mut s), [THIN_TEXT_STRIPS_HINT]);
}

#[test]
fn several_texts_change_in_one_step_or_not_at_all() {
    let d = dirs();
    let mut s = text_session(&d);
    let a = text(&mut s, "Hi", json!({}));
    let b = text(&mut s, "Yo", json!({ "size_mm": 20.0 }));
    let spacing = |s: &mut Session, id: u64| state_of(s, id)["text"]["letter_spacing_mm"].clone();
    let before = s.doc().undo.undo_len();
    // 12 mm is more than the 10 mm text allows: neither text changes,
    // also when the 20 mm text, which allows it, comes first.
    for ids in [[b, a], [a, b]] {
        let out = s.execute(
            "object.set_text",
            json!({ "ids": ids, "letter_spacing_mm": 12.0 }),
            Origin::User,
        );
        assert!(out.is_err(), "{ids:?}: {out:?}");
        assert_eq!(spacing(&mut s, a), 0.0, "{ids:?}");
        assert_eq!(spacing(&mut s, b), 0.0, "{ids:?}");
        assert_eq!(s.doc().undo.undo_len(), before, "{ids:?}");
    }
    // Both change in one step; a second edit with the same key joins it.
    let key = json!("k");
    run(
        &mut s,
        "object.set_text",
        json!({ "ids": [a, b], "size_mm": 15.0, "coalesce_key": key }),
    );
    run(
        &mut s,
        "object.set_text",
        json!({ "ids": [b, a], "size_mm": 16.0, "coalesce_key": key }),
    );
    for id in [a, b] {
        assert_eq!(state_of(&mut s, id)["text"]["size_mm"], 16.0);
    }
    assert_eq!(s.doc().undo.undo_len(), before + 1);
    // One of id and ids.
    assert!(
        s.execute("object.set_text", json!({ "size_mm": 15.0 }), Origin::User)
            .is_err()
    );
    assert!(
        s.execute(
            "object.set_text",
            json!({ "id": a, "ids": [b], "size_mm": 15.0 }),
            Origin::User
        )
        .is_err()
    );
}

#[test]
fn linked_copies_join_one_step_in_any_order() {
    let d = dirs();
    let mut s = text_session(&d);
    let a = text(&mut s, "Hi", json!({}));
    let copy = run(
        &mut s,
        "object.copies",
        json!({ "id": a, "count": 1, "linked": true }),
    )["ids"][0]
        .as_u64()
        .unwrap();
    let before = s.doc().undo.undo_len();
    let key = json!("k");
    run(
        &mut s,
        "object.set_text",
        json!({ "ids": [copy, a], "size_mm": 15.0, "coalesce_key": key }),
    );
    run(
        &mut s,
        "object.set_text",
        json!({ "ids": [a, copy], "size_mm": 16.0, "coalesce_key": key }),
    );
    for id in [a, copy] {
        assert_eq!(state_of(&mut s, id)["text"]["size_mm"], 16.0);
    }
    assert_eq!(s.doc().undo.undo_len(), before + 1);
}

/// The `d` of every path of the text's source.
fn source_paths(svg: &str) -> Vec<&str> {
    svg.split(" d=\"")
        .skip(1)
        .map(|rest| rest.split('"').next().unwrap())
        .collect()
}

/// Changes the saved file at `path` as an older FlatCraft could have
/// written it: the first line of its text has one more point, a little
/// beside the line.
fn bend_the_first_line(path: &std::path::Path) {
    use sha2::{Digest as _, Sha256};
    Archive::edit(path, |ar| {
        let name = ar.project["objects"][0]["source"]
            .as_object()
            .and_then(|s| s.values().next())
            .and_then(|s| s["file"].as_str())
            .unwrap()
            .to_owned();
        let svg = String::from_utf8(ar.sources.remove(&name).unwrap().to_vec()).unwrap();
        let d = source_paths(&svg)[0].to_owned();
        let numbers: Vec<f64> = d
            .split(|c: char| !(c.is_ascii_digit() || c == '.' || c == '-'))
            .filter(|n| !n.is_empty())
            .map(|n| n.parse().unwrap())
            .collect();
        let mid = [
            (numbers[0] + numbers[2]) / 2.0 + 0.2,
            (numbers[1] + numbers[3]) / 2.0,
        ];
        let at = d.find('L').unwrap();
        let bent = format!("{}L{} {} {}", &d[..at], mid[0], mid[1], &d[at..]);
        let svg = svg.replacen(&d, &bent, 1);
        let sha: String = Sha256::digest(svg.as_bytes())
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        let new = format!("sources/{sha}.svg");
        for source in ar.project["objects"][0]["source"]
            .as_object_mut()
            .unwrap()
            .values_mut()
        {
            source["file"] = json!(new);
        }
        ar.sources.insert(new, svg.into_bytes().into());
    })
    .unwrap();
}

/// A saved centre line text "NAK" whose lines are not those FlatCraft draws
/// today, with a linked outline. Returns the file, the text's id, the
/// outline's and the number of points FlatCraft draws.
fn old_centre_line_file(d: &common::Dirs) -> (std::path::PathBuf, u64, u64, usize) {
    let mut s = text_session(d);
    let id = text(&mut s, "NAK", json!({ "draw": "centre_line" }));
    let fresh = points_of(&s, id);
    let outline = run(
        &mut s,
        "object.offset",
        json!({ "ids": [id], "distance_mm": 1.0 }),
    )["created"][0]
        .as_u64()
        .unwrap();
    let path = d.out.path().join("old.flatcraft");
    run(&mut s, "project.save", json!({ "path": path }));
    bend_the_first_line(&path);
    (path, id, outline, fresh)
}

fn points_of(s: &Session, id: u64) -> usize {
    paths_on_mat(s, id).iter().map(|(l, _)| l.len()).sum()
}

#[test]
fn an_old_centre_line_text_opens_unchanged() {
    let d = dirs();
    let (path, id, outline, fresh) = old_centre_line_file(&d);
    let mut s = text_session(&d);
    let r = run(&mut s, "project.open", json!({ "path": path }));
    assert_eq!(r["warnings"], json!([]), "{r}");
    // Exactly the lines of the file, one point more than drawn today.
    assert_eq!(points_of(&s, id), fresh + 1);
    let lines = paths_on_mat(&s, id);
    let around = paths_on_mat(&s, outline);
    assert!(!around.is_empty());

    // Saved and opened again, both are still the same.
    let again = d.out.path().join("again.flatcraft");
    run(&mut s, "project.save", json!({ "path": again }));
    run(&mut s, "project.open", json!({ "path": again }));
    assert_eq!(paths_on_mat(&s, id), lines);
    assert_eq!(paths_on_mat(&s, outline), around);
}

#[test]
fn a_scale_to_the_same_size_keeps_an_old_centre_line() {
    let d = dirs();
    let (path, id, outline, fresh) = old_centre_line_file(&d);
    let mut s = text_session(&d);
    run(&mut s, "project.open", json!({ "path": path }));
    let (lines, around) = (paths_on_mat(&s, id), paths_on_mat(&s, outline));
    run(
        &mut s,
        "object.scale",
        json!({ "ids": [id], "factor": 1.0 }),
    );
    assert_eq!(paths_on_mat(&s, id), lines);
    assert_eq!(paths_on_mat(&s, outline), around);
    // Another size draws the letters again.
    run(
        &mut s,
        "object.scale",
        json!({ "ids": [id], "factor": 1.5 }),
    );
    assert_ne!(points_of(&s, id), fresh + 1);
}

#[test]
fn editing_the_words_draws_all_letters_again() {
    let d = dirs();
    let (path, id, _, fresh) = old_centre_line_file(&d);
    let mut s = text_session(&d);
    run(&mut s, "project.open", json!({ "path": path }));
    assert_eq!(points_of(&s, id), fresh + 1);
    set(&mut s, id, json!({ "text": "NAKA" }));
    set(&mut s, id, json!({ "text": "NAK" }));
    assert_eq!(points_of(&s, id), fresh);
}
