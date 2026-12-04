//! Text objects: made from words in a font, kept as outlines in a
//! paths-only `text.svg`, and described by `document.state`.

mod common;

use std::time::{Duration, Instant};

use common::{dirs, run, session, text_session};
use flatcraft_core::document::{ObjectId, Source};
use flatcraft_engine::session::{CommandError, Origin, Session};
use flatcraft_engine::text::{self, EMPTY_WORDS, STILL_LOOKING, TOO_MANY_CHARS};
use flatcraft_import::text::library::{FontLibrary, LoadState};
use flatcraft_import::text::testing::fixture_font;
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
        json!({ "size_mm": 10.0, "letter_spacing_mm": -3.0 }),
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
fn a_font_still_loading_is_refused_without_waiting() {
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
    let started = Instant::now();
    let r = s.execute(
        "object.text",
        json!({ "text": "שלום", "at": at, "font": hebrew }),
        Origin::Agent,
    );
    assert!(started.elapsed() < Duration::from_millis(100));
    match r {
        Err(CommandError::Refused(why)) => assert_eq!(why, STILL_LOOKING),
        other => panic!("{other:?}"),
    }
    // The shipped default font needs no wait.
    let started = Instant::now();
    text(
        &mut s,
        "Hi",
        json!({ "font": { "postscript_name": "IBMPlexSans-SmBld" } }),
    );
    assert!(started.elapsed() < Duration::from_millis(1000));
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
