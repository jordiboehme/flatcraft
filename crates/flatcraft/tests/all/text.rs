//! Text in the window: the Create group, the Text tool and typing on the
//! canvas.

use crate::common;
use common::RunPlan;

use common::prepare::*;
use common::*;
use egui::accesskit::Role;
use egui::{Event, Key, Modifiers};
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use flatcraft::ui::canvas::CanvasView;
use flatcraft::ui::prepare::RibbonTab;
use flatcraft::ui::text_edit::TEXT_HINT;
use flatcraft::ui::tools::{self, GroupId, Style};
use flatcraft_import::text::testing;
use flatcraft_mcp::SharedSession;

/// A session with the test fonts.
fn text_session(dir: &tempfile::TempDir) -> SharedSession {
    let s = session(dir);
    s.lock().unwrap().set_fonts(testing::fixed_library());
    s
}

/// Prepare on the Layout tab, 1 mm = 2 pt, 120,60 mm at the canvas centre.
fn rig(dir: &tempfile::TempDir, s: SharedSession) -> (AppHarness, CanvasView) {
    let mut h = harness(dir, s, false);
    to_layout(&mut h);
    h.get_by_role_and_label(Role::Tab, "Layout").click();
    h.run_plan();
    let v = known_view(&mut h, kurbo::Point::new(120.0, 60.0));
    (h, v)
}

fn cursor(h: &AppHarness) -> egui::CursorIcon {
    // output: the cursor is the last frame's state
    h.output().platform_output.cursor_icon
}

fn hint_shown(h: &AppHarness) -> bool {
    painted_texts(h).iter().any(|t| t == TEXT_HINT)
}

#[test]
fn the_create_group_follows_files() {
    let layout: Vec<GroupId> = tools::groups_of(RibbonTab::Layout).map(|g| g.id).collect();
    assert_eq!(
        layout,
        [
            GroupId::Files,
            GroupId::Create,
            GroupId::Edit,
            GroupId::Size,
            GroupId::Transform,
            GroupId::Arrange,
        ]
    );
    let create = GroupId::Create.def();
    assert_eq!(create.title, "Create");
    assert_eq!(create.description, flatcraft::ui::text_edit::CREATE_CARD);
    let ids: Vec<&str> = GroupId::Create.tools().map(|t| t.id).collect();
    assert_eq!(
        ids,
        [
            "text",
            "handwriting",
            "shapes",
            "shapes.menu",
            "shape.line",
            "shape.rectangle",
            "shape.ellipse",
            "shape.polygon",
            "shape.star",
            "shape.heart",
            "test_pattern",
            "bridge",
            "bridge.auto"
        ]
    );
    let pins = flatcraft_engine::prefs::default_ribbon_pins();
    // Auto bridges is the chevron of the Bridge button, and the Shapes
    // chevron and the six shapes wait in the list: not pinned alone.
    for t in GroupId::Create.tools() {
        assert_eq!(t.style, Style::Big, "{}", t.id);
        let alone = !matches!(
            t.act,
            flatcraft::ui::tools::Act::AutoBridges
                | flatcraft::ui::tools::Act::ShapesMenu
                | flatcraft::ui::tools::Act::Shape(_)
        );
        assert_eq!(pins.iter().any(|p| p == t.id), alone, "{} is pinned", t.id);
    }
    // Both show on the ribbon of a new install, right of Files.
    let dir = tempfile::tempdir().unwrap();
    let (h, _) = rig(&dir, text_session(&dir));
    let files = h.get_by_role_and_label(Role::Button, "Files").rect();
    let group = h.get_by_role_and_label(Role::Button, "Create").rect();
    assert!(group.left() > files.right(), "{group:?} {files:?}");
    for name in ["Text", "Test pattern"] {
        let b = h.get_by_role_and_label(Role::Button, name);
        assert!(!b.accesskit_node().is_disabled(), "{name}");
        assert!(b.rect().left() >= group.left() - 0.5, "{name}");
        assert!(b.rect().right() <= group.right() + 0.5, "{name}");
    }
}

#[test]
fn t_starts_the_tool_with_its_hint_and_cursor() {
    let dir = tempfile::tempdir().unwrap();
    let (mut h, v) = rig(&dir, text_session(&dir));
    let at = v.mm_to_screen(kurbo::Point::new(120.0, 60.0));
    h.hover_at(at);
    h.run_plan();
    assert!(!hint_shown(&h));
    press(&mut h, Modifiers::NONE, Key::T);
    assert!(app(&h).ui.prepare.text_tool);
    assert!(hint_shown(&h), "{:?}", painted_texts(&h));
    assert_eq!(cursor(&h), egui::CursorIcon::Text);
    press(&mut h, Modifiers::NONE, Key::Escape);
    assert!(!app(&h).ui.prepare.text_tool);
    assert!(!hint_shown(&h));
    assert_ne!(cursor(&h), egui::CursorIcon::Text);
}

#[test]
fn t_in_a_field_types_a_t() {
    let dir = tempfile::tempdir().unwrap();
    let s = text_session(&dir);
    let a = import_square(&s);
    select(&s, &[a]);
    let (mut h, _) = rig(&dir, s);
    // The X position field of the ribbon.
    h.get_by_label("X (mm)").click();
    h.run_plan();
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.run_plan();
    h.event(Event::Key {
        key: Key::T,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Modifiers::NONE,
    });
    h.event(Event::Text("T".into()));
    h.event(Event::Key {
        key: Key::T,
        physical_key: None,
        pressed: false,
        repeat: false,
        modifiers: Modifiers::NONE,
    });
    h.run_plan();
    assert!(!app(&h).ui.prepare.text_tool);
    assert!(!hint_shown(&h));
    assert!(
        h.ctx.egui_wants_keyboard_input(),
        "the field keeps the keys"
    );
    assert_eq!(field_text(&h, "X (mm)"), "T");
}

#[test]
fn the_test_pattern_button_adds_one() {
    let dir = tempfile::tempdir().unwrap();
    let s = text_session(&dir);
    let (mut h, _) = rig(&dir, s.clone());
    let before = undo_len(&s);
    h.get_by_role_and_label(Role::Button, "Test pattern")
        .click();
    h.run_plan();
    settle(&mut h);
    let st = state(&s);
    let objects = st["objects"].as_array().unwrap();
    let patterns: Vec<u64> = objects
        .iter()
        .filter(|o| o["kind"] == "test_pattern")
        .map(|o| o["id"].as_u64().unwrap())
        .collect();
    assert_eq!(patterns.len(), 1, "{objects:?}");
    assert_eq!(selection(&s), patterns);
    assert_eq!(undo_len(&s), before + 1);
}

#[test]
fn the_layout_tab_still_fits() {
    // At 1560 pt the whole Layout tab, Create and its Shapes button
    // included, shows in full (narrower, Create drops its labels first).
    let dir = tempfile::tempdir().unwrap();
    let s = text_session(&dir);
    let a = import_square(&s);
    select(&s, &[a]);
    let mut h = harness_sized(&dir, s, [1560.0, 900.0], 8, |app| app);
    to_layout(&mut h);
    h.run_plan();
    assert_eq!(
        flatcraft::ui::collapse::level(&h.ctx, flatcraft::ui::ribbon::bar_id()),
        Some(flatcraft::ui::collapse::Level::Full)
    );
    for name in ["Text", "Handwriting", "Test pattern"] {
        h.get_by_role_and_label(Role::Button, name);
    }
}

#[test]
fn the_text_button_starts_the_tool_and_a_click_on_the_mat_ends_it() {
    let dir = tempfile::tempdir().unwrap();
    let s = text_session(&dir);
    let (mut h, v) = rig(&dir, s.clone());
    let before = undo_len(&s);
    h.get_by_role_and_label(Role::Button, "Text").click();
    h.run_plan();
    assert!(app(&h).ui.prepare.text_tool);
    assert!(hint_shown(&h));
    click_at(&mut h, v.mm_to_screen(kurbo::Point::new(100.0, 50.0)));
    assert!(!app(&h).ui.prepare.text_tool);
    assert!(!hint_shown(&h));
    assert!(app(&h).ui.prepare.typing.is_some());
    // A click alone makes nothing.
    assert!(state(&s)["objects"].as_array().unwrap().is_empty());
    assert_eq!(undo_len(&s), before);
}

#[test]
fn another_tool_or_key_leaves_the_text_tool() {
    let dir = tempfile::tempdir().unwrap();
    let s = text_session(&dir);
    let a = import_square(&s);
    select(&s, &[a]);
    let (mut h, _) = rig(&dir, s);
    // The frame tool of Auto-arrange group takes over.
    press(&mut h, Modifiers::NONE, Key::T);
    assert!(app(&h).ui.prepare.text_tool);
    open_panel(&mut h, "Auto-arrange group");
    assert!(app(&h).ui.prepare.frame_tool.is_some());
    assert!(!app(&h).ui.prepare.text_tool);
    assert!(!hint_shown(&h));
    assert!(
        painted_texts(&h)
            .iter()
            .any(|t| t == flatcraft::ui::auto_group::FRAME_PROMPT)
    );
    press(&mut h, Modifiers::NONE, Key::Escape);
    // T ends the frame tool; V and L leave the Text tool.
    for key in [Key::V, Key::L] {
        press(&mut h, Modifiers::NONE, Key::T);
        assert!(app(&h).ui.prepare.text_tool, "{key:?}");
        press(&mut h, Modifiers::NONE, key);
        assert!(!app(&h).ui.prepare.text_tool, "{key:?}");
        assert!(!hint_shown(&h), "{key:?}");
    }
}

#[test]
fn a_drag_with_the_text_tool_moves_and_selects_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let s = text_session(&dir);
    let a = import_square(&s);
    select(&s, &[a]);
    let (mut h, v) = rig(&dir, s.clone());
    settle(&mut h);
    let before = (bounds(&s, a), selection(&s), undo_len(&s));
    // On the empty mat, then across the selected square (20..70 mm).
    for (from, to) in [
        ((100.0, 100.0), (150.0, 130.0)),
        ((40.0, 40.0), (90.0, 60.0)),
    ] {
        press(&mut h, Modifiers::NONE, Key::T);
        assert!(app(&h).ui.prepare.text_tool);
        let p = |(x, y): (f64, f64)| v.mm_to_screen(kurbo::Point::new(x, y));
        drag(&mut h, p(from), p(to));
        settle(&mut h);
        assert!(!app(&h).ui.prepare.text_tool, "{from:?}");
        assert_eq!(
            (bounds(&s, a), selection(&s), undo_len(&s)),
            before,
            "{from:?}"
        );
        assert!(app(&h).ui.prepare.drag.is_none(), "{from:?}");
        // The drag started typing there; Esc stops it with nothing made.
        assert!(app(&h).ui.prepare.typing.is_some(), "{from:?}");
        press(&mut h, Modifiers::NONE, Key::Escape);
        assert!(app(&h).ui.prepare.typing.is_none(), "{from:?}");
    }
}

// ------------------------------------------------------------- typing

use flatcraft::ui::text_edit::{Typing, missing_note};
use flatcraft_core::text::Align;
use flatcraft_engine::session::Origin;
use flatcraft_import::text::layout::{self as text_layout, Layout, Settings};
use flatcraft_import::text::library::{Face, FontLibrary, Lookup};
use serde_json::{Value, json};

fn run(s: &SharedSession, cmd: &str, params: Value) -> Value {
    s.lock()
        .unwrap()
        .execute(cmd, params, Origin::User)
        .unwrap_or_else(|e| panic!("{cmd}: {e:?}"))
}

/// The text objects of the document, as `document.state` gives them.
fn texts(s: &SharedSession) -> Vec<Value> {
    state(s)["objects"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|o| o["kind"] == "text")
        .cloned()
        .collect()
}

fn object_count(s: &SharedSession) -> usize {
    state(s)["objects"].as_array().unwrap().len()
}

fn typing(h: &AppHarness) -> Option<&Typing> {
    app(h).ui.prepare.typing.as_ref()
}

fn words(h: &AppHarness) -> String {
    typing(h).expect("typing").words.clone()
}

fn toasts(h: &AppHarness) -> Vec<String> {
    app(h).ui.toasts.iter().map(|t| t.text.clone()).collect()
}

/// Types `text` as the keyboard does: one `Event::Text` in one frame.
fn type_str(h: &mut AppHarness, text: &str) {
    h.event(Event::Text(text.into()));
    h.run_plan();
}

/// A letter key as the keyboard sends it: the key, its text, the release.
fn letter(h: &mut AppHarness, c: char) {
    let key = Key::from_name(&c.to_uppercase().to_string()).expect("a letter key");
    for pressed in [true, false] {
        h.event(Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: Modifiers::NONE,
        });
        if pressed {
            h.event(Event::Text(c.to_string()));
        }
    }
    h.run_plan();
}

/// A double-click at `at`. A test frame lasts longer than a real
/// double-click may take, so the delay is longer; the clicks before are
/// long past, so this is no triple click.
fn double_click(h: &mut AppHarness, at: egui::Pos2) {
    h.hover_at(at);
    h.run_plan();
    h.ctx
        .options_mut(|o| o.input_options.max_double_click_delay = 2.0);
    for _ in 0..8 {
        h.step();
    }
    double_click_at(h, at);
}

fn ime(h: &mut AppHarness, e: egui::ImeEvent) {
    h.event(Event::Ime(e));
    h.run_plan();
}

fn preedit(text: &str) -> egui::ImeEvent {
    egui::ImeEvent::Preedit {
        text: text.into(),
        active_range_chars: None,
    }
}

/// The Text tool, then a click at `x`, `y` mm.
fn click_with_tool(h: &mut AppHarness, v: CanvasView, x: f64, y: f64) {
    press(h, Modifiers::NONE, Key::T);
    assert!(app(h).ui.prepare.text_tool);
    click_at(h, v.mm_to_screen(kurbo::Point::new(x, y)));
}

/// An agent's text: `words` with its first baseline starting at `x`, `y`.
fn make_text(s: &SharedSession, words: &str, x: f64, y: f64, extra: Value) -> u64 {
    let mut p = json!({ "text": words, "at": { "x": x, "y": y } });
    for (k, v) in extra.as_object().unwrap() {
        p[k] = v.clone();
    }
    run(s, "object.text", p)["id"].as_u64().unwrap()
}

fn face_of(family: &str, style: &str) -> Face {
    let lib = testing::fixed_library();
    let id = lib
        .families_now()
        .iter()
        .filter(|f| f.name == family)
        .flat_map(|f| f.styles.iter())
        .find(|st| st.id.style == style)
        .map(|st| st.id.clone())
        .expect("the face");
    match lib.try_find(&id) {
        Lookup::Found(f) => f,
        other => panic!("{other:?}"),
    }
}

fn semibold() -> Face {
    match testing::fixed_library().try_find(&FontLibrary::default_font()) {
        Lookup::Found(f) => f,
        other => panic!("{other:?}"),
    }
}

/// `words` laid out at 10 mm, as a new text is.
fn lay(face: &Face, words: &str, align: Align) -> Layout {
    text_layout::layout(
        face,
        &Settings {
            string: words,
            size_mm: 10.0,
            letter_spacing_mm: 0.0,
            line_spacing: 1.0,
            align,
        },
    )
}

const HEBREW: &str = "IBM Plex Sans Hebrew";

#[test]
fn click_and_type_makes_one_text() {
    let dir = tempfile::tempdir().unwrap();
    let s = text_session(&dir);
    let (mut h, v) = rig(&dir, s.clone());
    let before = undo_len(&s);
    click_with_tool(&mut h, v, 20.0, 30.0);
    assert!(typing(&h).is_some());
    assert!(!app(&h).ui.prepare.text_tool);
    assert!(texts(&s).is_empty(), "nothing before the first letter");
    type_str(&mut h, "H");
    type_str(&mut h, "i");
    settle(&mut h);
    let t = texts(&s);
    assert_eq!(t.len(), 1, "{t:?}");
    assert_eq!(t[0]["text"]["text"], "Hi");
    assert_eq!(t[0]["text"]["align"], "left");
    let id = t[0]["id"].as_u64().unwrap();
    let anchor = {
        let sess = s.lock().unwrap();
        let o = sess
            .doc()
            .document
            .get(flatcraft_core::document::ObjectId(id))
            .unwrap();
        flatcraft_engine::text::anchor_on_mat(o)
    };
    assert!(
        (anchor.x - 20.0).abs() < 1e-6 && (anchor.y - 30.0).abs() < 1e-6,
        "{anchor:?}"
    );
    assert_eq!(undo_len(&s), before + 1);
    press(&mut h, Modifiers::NONE, Key::Escape);
    assert!(typing(&h).is_none());
    assert_eq!(texts(&s).len(), 1);
    assert_eq!(selection(&s), vec![id]);
    // Typing ended the tool too: the second Esc is the Select tool's.
    press(&mut h, Modifiers::NONE, Key::Escape);
    assert!(!app(&h).ui.prepare.text_tool);
    assert!(selection(&s).is_empty());
    assert_eq!(undo_len(&s), before + 1);
}

#[test]
fn one_editing_session_is_one_undo_step() {
    let dir = tempfile::tempdir().unwrap();
    let s = text_session(&dir);
    let (mut h, v) = rig(&dir, s.clone());
    let before = undo_len(&s);
    click_with_tool(&mut h, v, 20.0, 30.0);
    for c in ["a", "b", "c", "d", "e"] {
        type_str(&mut h, c);
    }
    press(&mut h, Modifiers::NONE, Key::Backspace);
    press(&mut h, Modifiers::NONE, Key::Backspace);
    press(&mut h, Modifiers::NONE, Key::Escape);
    settle(&mut h);
    assert_eq!(texts(&s)[0]["text"]["text"], "abc");
    assert_eq!(undo_len(&s), before + 1);
    run(&s, "edit.undo", json!({}));
    assert!(texts(&s).is_empty());
}

#[test]
fn an_empty_new_text_leaves_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let s = text_session(&dir);
    let (mut h, v) = rig(&dir, s.clone());
    let before = undo_len(&s);
    click_with_tool(&mut h, v, 20.0, 30.0);
    type_str(&mut h, "a");
    assert_eq!(texts(&s).len(), 1);
    press(&mut h, Modifiers::NONE, Key::Backspace);
    press(&mut h, Modifiers::NONE, Key::Escape);
    settle(&mut h);
    assert!(texts(&s).is_empty());
    assert_eq!(undo_len(&s), before);
    // A click and Esc.
    click_with_tool(&mut h, v, 20.0, 30.0);
    assert!(typing(&h).is_some());
    press(&mut h, Modifiers::NONE, Key::Escape);
    settle(&mut h);
    assert!(typing(&h).is_none());
    assert!(texts(&s).is_empty());
    assert_eq!(undo_len(&s), before);
}

#[test]
fn keys_while_typing_go_to_the_words() {
    let dir = tempfile::tempdir().unwrap();
    let s = text_session(&dir);
    let sq = import_square(&s);
    select(&s, &[sq]);
    let (mut h, v) = rig(&dir, s.clone());
    settle(&mut h);
    let square = bounds(&s, sq);
    click_with_tool(&mut h, v, 120.0, 100.0);
    for c in ['T', 'V', 'L', 'B'] {
        letter(&mut h, c);
    }
    assert_eq!(words(&h), "TVLB");
    assert!(!app(&h).ui.prepare.text_tool);
    assert_eq!(
        app(&h).ui.prepare.select_tool,
        flatcraft::ui::prepare::SelectTool::Select
    );
    // Delete at the end removes nothing, Backspace one letter.
    press(&mut h, Modifiers::NONE, Key::Delete);
    assert_eq!(words(&h), "TVLB");
    press(&mut h, Modifiers::NONE, Key::Backspace);
    assert_eq!(words(&h), "TVL");
    settle(&mut h);
    assert_eq!(object_count(&s), 2);
    let id = texts(&s)[0]["id"].as_u64().unwrap();
    let text_box = bounds(&s, id);
    // The arrows move the caret, not the objects.
    press(&mut h, Modifiers::NONE, Key::ArrowLeft);
    press(&mut h, Modifiers::NONE, Key::ArrowLeft);
    letter(&mut h, 'x');
    assert_eq!(words(&h), "TxVL");
    settle(&mut h);
    assert_eq!(bounds(&s, sq), square);
    let x0 = |b: &Value| b["x0"].as_f64().unwrap();
    assert!((x0(&bounds(&s, id)) - x0(&text_box)).abs() < 1e-4);
    // Cmd+A picks the words, not the objects.
    press(&mut h, Modifiers::COMMAND, Key::A);
    let t = typing(&h).unwrap();
    assert_eq!((t.anchor.min(t.caret), t.anchor.max(t.caret)), (0, 4));
    assert_eq!(selection(&s), vec![id]);
    // The clipboard keys are the words' (the system turns them into
    // Copy, Cut and Paste events): no object is copied or pasted.
    press(&mut h, Modifiers::COMMAND, Key::C);
    press(&mut h, Modifiers::COMMAND, Key::V);
    assert!(s.lock().unwrap().clipboard_info().is_none());
    assert_eq!(object_count(&s), 2);
    assert_eq!(words(&h), "TxVL");
    // Copy, then paste the copied words after them.
    let sent = capture(&mut h, |h| {
        h.event(Event::Copy);
        h.run_plan();
    });
    let copied = sent.commands.iter().find_map(|c| match c {
        egui::OutputCommand::CopyText(t) => Some(t.clone()),
        _ => None,
    });
    assert_eq!(copied.as_deref(), Some("TxVL"));
    press(&mut h, Modifiers::NONE, Key::ArrowRight);
    h.event(Event::Paste("TxVL".into()));
    h.run_plan();
    assert_eq!(words(&h), "TxVLTxVL");
    settle(&mut h);
    assert_eq!(object_count(&s), 2);
    // Cmd+Z steps back through the words; the app's undo is left alone.
    let steps = undo_len(&s);
    press(&mut h, Modifiers::COMMAND, Key::Z);
    assert_eq!(words(&h), "TxVL");
    settle(&mut h);
    assert_eq!(undo_len(&s), steps);
    assert_eq!(texts(&s)[0]["text"]["text"], "TxVL");
    press(&mut h, Modifiers::NONE, Key::Enter);
    assert_eq!(words(&h), "TxVL\n");
    press(&mut h, Modifiers::NONE, Key::Escape);
    assert!(typing(&h).is_none());
    assert_eq!(object_count(&s), 2);
}

#[test]
fn backspace_inside_a_ligature_removes_one_letter() {
    let dir = tempfile::tempdir().unwrap();
    let s = text_session(&dir);
    make_text(&s, "first", 50.0, 40.0, json!({}));
    let (mut h, v) = rig(&dir, s.clone());
    settle(&mut h);
    // Between f and i: inside the one "fi" glyph.
    let x = lay(&semibold(), "first", Align::Left).caret(1).1;
    click_with_tool(&mut h, v, 50.0 + x, 37.0);
    assert_eq!(typing(&h).unwrap().caret, 1);
    press(&mut h, Modifiers::NONE, Key::Backspace);
    assert_eq!(words(&h), "irst");
    settle(&mut h);
    assert_eq!(texts(&s)[0]["text"]["text"], "irst");
}

#[test]
fn up_and_down_keep_the_screen_column() {
    let dir = tempfile::tempdir().unwrap();
    let s = text_session(&dir);
    let words = "Hello\nHi there";
    make_text(&s, words, 100.0, 40.0, json!({ "align": "centre" }));
    let (mut h, v) = rig(&dir, s.clone());
    settle(&mut h);
    let l = lay(&semibold(), words, Align::Centre);
    let (_, x) = l.caret(3);
    click_with_tool(&mut h, v, 100.0 + x, 37.0);
    assert_eq!(typing(&h).unwrap().caret, 3);
    press(&mut h, Modifiers::NONE, Key::ArrowDown);
    let below = typing(&h).unwrap().caret;
    let (line, bx) = l.caret(below);
    assert_eq!(line, 1);
    let half_glyph = 3.5;
    assert!((bx - x).abs() <= half_glyph, "{bx} {x}");
    let next = l.lines[1].bytes.clone();
    for b in next.clone() {
        if words.is_char_boundary(b) {
            assert!((l.caret(b).1 - x).abs() >= (bx - x).abs() - 1e-9, "{b}");
        }
    }
    press(&mut h, Modifiers::NONE, Key::ArrowUp);
    assert_eq!(typing(&h).unwrap().caret, 3);
    press(&mut h, Modifiers::NONE, Key::ArrowDown);
    press(&mut h, Modifiers::NONE, Key::Home);
    assert_eq!(typing(&h).unwrap().caret, next.start);
    press(&mut h, Modifiers::NONE, Key::End);
    assert_eq!(typing(&h).unwrap().caret, next.end);
}

#[test]
fn arrows_follow_the_line_direction_inside_an_opposite_run() {
    let dir = tempfile::tempdir().unwrap();
    let s = text_session(&dir);
    let words = "שלום abc";
    let (mut h, v) = rig(&dir, s.clone());
    make_text(
        &s,
        words,
        100.0,
        40.0,
        json!({ "font": { "family": HEBREW, "style": "Regular" } }),
    );
    settle(&mut h);
    let l = lay(&face_of(HEBREW, "Regular"), words, Align::Left);
    assert!(l.lines[0].rtl);
    click_with_tool(&mut h, v, 100.0 + l.caret(0).1 - 1.0, 37.0);
    assert!(typing(&h).is_some());
    // The caret before "b".
    let b = words.find('b').unwrap();
    {
        let t = app_mut(&mut h).ui.prepare.typing.as_mut().unwrap();
        t.caret = b;
        t.anchor = b;
    }
    // In a right-to-left line Left goes forward: to the next character,
    // which is to the right on screen inside "abc".
    press(&mut h, Modifiers::NONE, Key::ArrowLeft);
    assert_eq!(typing(&h).unwrap().caret, b + 1);
    assert!(l.caret(b + 1).1 > l.caret(b).1);
    press(&mut h, Modifiers::NONE, Key::ArrowRight);
    assert_eq!(typing(&h).unwrap().caret, b);
}

#[test]
fn a_dead_key_accent_is_one_character_and_one_step() {
    let dir = tempfile::tempdir().unwrap();
    let s = text_session(&dir);
    let (mut h, v) = rig(&dir, s.clone());
    let before = undo_len(&s);
    click_with_tool(&mut h, v, 20.0, 30.0);
    ime(&mut h, preedit("´"));
    assert_eq!(typing(&h).unwrap().preedit.as_deref(), Some("´"));
    assert_eq!(words(&h), "");
    assert!(texts(&s).is_empty(), "nothing is sent during the preedit");
    assert_eq!(undo_len(&s), before);
    ime(&mut h, egui::ImeEvent::Commit("é".into()));
    assert_eq!(typing(&h).unwrap().preedit, None);
    assert_eq!(words(&h), "é");
    settle(&mut h);
    assert_eq!(texts(&s)[0]["text"]["text"], "é");
    press(&mut h, Modifiers::NONE, Key::Escape);
    assert_eq!(undo_len(&s), before + 1);
}

#[test]
fn a_cancelled_composition_leaves_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let s = text_session(&dir);
    let (mut h, v) = rig(&dir, s.clone());
    let before = undo_len(&s);
    click_with_tool(&mut h, v, 20.0, 30.0);
    ime(&mut h, preedit("か"));
    ime(&mut h, preedit(""));
    assert_eq!(typing(&h).unwrap().preedit, None);
    press(&mut h, Modifiers::NONE, Key::Escape);
    settle(&mut h);
    assert!(typing(&h).is_none());
    assert!(texts(&s).is_empty());
    assert_eq!(undo_len(&s), before);
}

#[test]
fn a_new_text_with_nothing_to_draw_is_removed_with_a_note() {
    let dir = tempfile::tempdir().unwrap();
    let s = text_session(&dir);
    let (mut h, v) = rig(&dir, s.clone());
    let before = undo_len(&s);
    click_with_tool(&mut h, v, 20.0, 30.0);
    type_str(&mut h, "שלום");
    settle(&mut h);
    assert!(texts(&s).is_empty());
    press(&mut h, Modifiers::NONE, Key::Escape);
    settle(&mut h);
    assert!(texts(&s).is_empty());
    assert_eq!(undo_len(&s), before);
    let note = missing_note(&['ש', 'ל', 'ו', 'ם']);
    assert_eq!(note, "This font has no ש ל ו ם. They are left out.");
    assert!(toasts(&h).contains(&note), "{:?}", toasts(&h));
}

#[test]
fn a_long_paste_stops_at_2000_with_the_note() {
    let dir = tempfile::tempdir().unwrap();
    let s = text_session(&dir);
    let (mut h, v) = rig(&dir, s.clone());
    click_with_tool(&mut h, v, 20.0, 30.0);
    let pasted = "abcdefgh\r\n".repeat(250);
    assert_eq!(pasted.chars().count(), 2500);
    h.event(Event::Paste(pasted));
    h.run_plan();
    let t = typing(&h).unwrap();
    assert_eq!(t.words.chars().count(), 2000);
    assert!(!t.words.contains('\r'));
    assert!(t.at_limit);
    // A letter more does nothing.
    type_str(&mut h, "x");
    assert_eq!(words(&h).chars().count(), 2000);
    settle(&mut h);
    let o = &texts(&s)[0];
    assert_eq!(o["text"]["text"].as_str().unwrap().chars().count(), 2000);
}

#[test]
fn clicking_a_text_puts_the_caret_there() {
    let dir = tempfile::tempdir().unwrap();
    let s = text_session(&dir);
    make_text(&s, "Hello", 50.0, 40.0, json!({}));
    let (mut h, v) = rig(&dir, s.clone());
    settle(&mut h);
    let before = undo_len(&s);
    let x = lay(&semibold(), "Hello", Align::Left).caret(2).1;
    click_with_tool(&mut h, v, 50.0 + x, 37.0);
    assert_eq!(typing(&h).unwrap().caret, 2);
    type_str(&mut h, "X");
    settle(&mut h);
    assert_eq!(texts(&s)[0]["text"]["text"], "HeXllo");
    assert_eq!(texts(&s).len(), 1);
    press(&mut h, Modifiers::NONE, Key::Escape);
    assert_eq!(undo_len(&s), before + 1);
}

#[test]
fn double_click_edits_a_text() {
    let dir = tempfile::tempdir().unwrap();
    let s = text_session(&dir);
    let id = make_text(&s, "Hello", 50.0, 40.0, json!({}));
    select_none(&s);
    let (mut h, _) = rig(&dir, s.clone());
    settle(&mut h);
    let r = screen_bounds(&h, &s, id);
    double_click(&mut h, r.center());
    h.run_plan();
    let t = typing(&h).expect("typing");
    assert_eq!(t.id, Some(id));
    assert!(
        app(&h).ui.prepare.inside.is_none(),
        "Edit shapes not entered"
    );
    assert_eq!(selection(&s), vec![id]);
}

#[test]
fn typing_hebrew_turns_a_new_text_to_the_right() {
    let dir = tempfile::tempdir().unwrap();
    let s = text_session(&dir);
    // The last text was in the Hebrew font.
    let old = make_text(
        &s,
        "a",
        10.0,
        10.0,
        json!({ "font": { "family": HEBREW, "style": "Regular" } }),
    );
    run(&s, "object.delete", json!({ "ids": [old] }));
    let (mut h, v) = rig(&dir, s.clone());
    click_with_tool(&mut h, v, 100.0, 30.0);
    for c in ["ש", "ל", "ו", "ם"] {
        type_str(&mut h, c);
    }
    settle(&mut h);
    let t = texts(&s);
    assert_eq!(t.len(), 1);
    assert_eq!(t[0]["text"]["text"], "שלום");
    assert_eq!(t[0]["text"]["align"], "right");
    let id = t[0]["id"].as_u64().unwrap();
    let anchor = {
        let sess = s.lock().unwrap();
        let o = sess
            .doc()
            .document
            .get(flatcraft_core::document::ObjectId(id))
            .unwrap();
        flatcraft_engine::text::anchor_on_mat(o)
    };
    assert!((anchor.x - 100.0).abs() < 0.01, "{anchor:?}");
    let b = bounds(&s, id);
    let right = b["x1"].as_f64().unwrap();
    assert!(right <= 100.0 + 0.01 && right > 98.0, "{b:?}");
}

#[test]
fn the_ime_window_follows_the_caret() {
    let dir = tempfile::tempdir().unwrap();
    let s = text_session(&dir);
    let (mut h, v) = rig(&dir, s.clone());
    click_with_tool(&mut h, v, 20.0, 30.0);
    type_str(&mut h, "Hi");
    // output: the IME rect is the last frame's state
    let ime = h.output().platform_output.ime.expect("an IME rect");
    let x = lay(&semibold(), "Hi", Align::Left).caret(2).1;
    let want = v.mm_to_screen(kurbo::Point::new(20.0 + x, 30.0)).x;
    assert!(
        (ime.cursor_rect.center().x - want).abs() <= 1.0,
        "{ime:?} {want}"
    );
    assert!(ime.cursor_rect.top() < v.mm_to_screen(kurbo::Point::new(20.0, 25.0)).y);
    press(&mut h, Modifiers::NONE, Key::Escape);
    // output: the IME rect is the last frame's state
    assert!(h.output().platform_output.ime.is_none());
}

#[test]
fn an_agent_delete_ends_typing() {
    let dir = tempfile::tempdir().unwrap();
    let s = text_session(&dir);
    let id = make_text(&s, "Hello", 50.0, 40.0, json!({}));
    let (mut h, v) = rig(&dir, s.clone());
    settle(&mut h);
    click_with_tool(&mut h, v, 52.0, 37.0);
    assert_eq!(typing(&h).unwrap().id, Some(id));
    run(&s, "object.delete", json!({ "ids": [id] }));
    h.run_plan();
    assert!(typing(&h).is_none());
    assert!(!h.ctx.egui_wants_keyboard_input());
}

#[test]
fn a_missing_font_gives_a_toast_instead_of_a_caret() {
    let dir = tempfile::tempdir().unwrap();
    let s = text_session(&dir);
    let id = make_text(
        &s,
        "Hello",
        50.0,
        40.0,
        json!({ "font": { "postscript_name": "IBMPlexMonoVar-Bold" } }),
    );
    select_none(&s);
    s.lock().unwrap().set_fonts(FontLibrary::shipped());
    let (mut h, _) = rig(&dir, s.clone());
    settle(&mut h);
    let r = screen_bounds(&h, &s, id);
    double_click(&mut h, r.center());
    h.run_plan();
    assert!(typing(&h).is_none());
    assert!(
        toasts(&h)
            .iter()
            .any(|t| t.contains("is not installed on this computer")),
        "{:?}",
        toasts(&h)
    );
    assert!(app(&h).ui.prepare.inside.is_none());
}

#[test]
fn the_shortcuts_page_lists_the_typing_keys() {
    use flatcraft::ui::help::{PrepareKey, SHORTCUTS};
    let rows: Vec<(Key, &str)> = SHORTCUTS
        .iter()
        .filter(|r| r.prepare == Some(PrepareKey::Typing))
        .map(|r| (r.key().unwrap(), r.what))
        .collect();
    let cmd = if cfg!(target_os = "macos") {
        "Cmd"
    } else {
        "Ctrl"
    };
    assert_eq!(
        rows,
        vec![
            (Key::Enter, "Typing a text: Enter starts a new line"),
            (
                Key::C,
                &*format!("Typing a text: {cmd}+C, X and V copy and paste words")
            ),
            (
                Key::Z,
                &*format!("Typing a text: {cmd}+Z steps back through your typing")
            ),
            (Key::Escape, "Typing a text: Esc stops typing"),
        ]
    );
    let esc = SHORTCUTS
        .iter()
        .find(|r| r.prepare == Some(PrepareKey::ClearSelection))
        .unwrap();
    assert!(esc.what.contains("stop typing a text"), "{}", esc.what);
}

#[test]
fn an_emptied_text_of_an_auto_copy_group_gets_its_words_back() {
    use flatcraft::ui::text_edit::KEPT_IN_COPIES;
    let dir = tempfile::tempdir().unwrap();
    let s = text_session(&dir);
    let id = make_text(&s, "HI", 20.0, 30.0, json!({}));
    run(
        &s,
        "group.auto_copy",
        json!({ "id": id, "frame": { "x": 0.0, "y": 0.0, "w": 200.0, "h": 100.0 }, "count": 2 }),
    );
    let (mut h, v) = rig(&dir, s.clone());
    settle(&mut h);
    let start = s.lock().unwrap().doc().document.objects.clone();
    let before = undo_len(&s);
    let anchor = {
        let sess = s.lock().unwrap();
        let o = sess
            .doc()
            .document
            .get(flatcraft_core::document::ObjectId(id))
            .unwrap();
        flatcraft_engine::text::anchor_on_mat(o)
    };
    click_with_tool(&mut h, v, anchor.x + 2.0, anchor.y - 3.0);
    assert_eq!(typing(&h).unwrap().id, Some(id));
    press(&mut h, Modifiers::COMMAND, Key::A);
    press(&mut h, Modifiers::NONE, Key::Backspace);
    assert_eq!(words(&h), "");
    settle(&mut h);
    press(&mut h, Modifiers::NONE, Key::Escape);
    settle(&mut h);
    assert!(typing(&h).is_none());
    let t = texts(&s);
    assert_eq!(t.len(), 2, "{t:?}");
    for o in &t {
        assert_eq!(o["text"]["text"], "HI");
    }
    assert!(
        toasts(&h).iter().any(|t| t == KEPT_IN_COPIES),
        "{:?}",
        toasts(&h)
    );
    // Back where it started: no step, and the document bit-exact.
    assert_eq!(undo_len(&s), before);
    let now = s.lock().unwrap().doc().document.objects.clone();
    let place = |o: &[flatcraft_core::document::Object]| -> Vec<_> {
        o.iter().map(|o| (o.id, o.transform)).collect()
    };
    assert_eq!(place(&now), place(&start));
}

#[test]
fn another_document_ends_typing_and_keeps_the_text() {
    let dir = tempfile::tempdir().unwrap();
    let s = text_session(&dir);
    let (mut h, v) = rig(&dir, s.clone());
    let first = s.lock().unwrap().doc().id();
    click_with_tool(&mut h, v, 20.0, 30.0);
    type_str(&mut h, "Hi");
    settle(&mut h);
    // An agent opens a new document: it becomes the active one.
    run(&s, "document.new", json!({}));
    h.run_plan();
    settle(&mut h);
    assert!(typing(&h).is_none());
    assert!(!h.ctx.egui_wants_keyboard_input());
    let sess = s.lock().unwrap();
    let words: Vec<String> = sess
        .docs
        .iter()
        .find(|d| d.id() == first)
        .unwrap()
        .document
        .objects
        .iter()
        .filter_map(|o| o.text.as_ref().map(|t| t.string.clone()))
        .collect();
    assert_eq!(words, ["Hi"]);
}

#[test]
fn a_font_still_loading_sends_nothing_and_says_so() {
    use flatcraft::ui::text_edit::LOOKING;
    let dir = tempfile::tempdir().unwrap();
    let s = text_session(&dir);
    // The last text was in the Hebrew font, which FlatCraft does not ship.
    let old = make_text(
        &s,
        "a",
        10.0,
        10.0,
        json!({ "font": { "family": HEBREW, "style": "Regular" } }),
    );
    run(&s, "object.delete", json!({ "ids": [old] }));
    let (release, wait) = std::sync::mpsc::channel();
    s.lock().unwrap().set_fonts(FontLibrary::loading_until(
        vec![testing::fixture_font("IBMPlexSansHebrew-Regular.ttf")],
        wait,
    ));
    let (mut h, v) = rig(&dir, s.clone());
    click_with_tool(&mut h, v, 20.0, 30.0);
    type_str(&mut h, "abc");
    settle(&mut h);
    assert_eq!(words(&h), "abc");
    assert!(texts(&s).is_empty(), "nothing is sent while the font loads");
    assert!(painted_texts(&h).iter().any(|t| t == LOOKING));
    release.send(()).unwrap();
    for _ in 0..200 {
        if !texts(&s).is_empty() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
        h.step();
    }
    let t = texts(&s);
    assert_eq!(t.len(), 1);
    assert_eq!(t[0]["text"]["text"], "abc");
    assert_eq!(t[0]["text"]["font"]["family"], HEBREW);
    assert!(!painted_texts(&h).iter().any(|t| t == LOOKING));
}

#[test]
fn another_document_ends_the_text_tool() {
    let dir = tempfile::tempdir().unwrap();
    let s = text_session(&dir);
    let (mut h, _) = rig(&dir, s.clone());
    press(&mut h, Modifiers::NONE, Key::T);
    assert!(app(&h).ui.prepare.text_tool);
    run(&s, "document.new", json!({}));
    h.run_plan();
    assert!(!app(&h).ui.prepare.text_tool);
    assert!(!hint_shown(&h));
}

#[test]
fn words_typed_in_the_frame_of_esc_are_kept() {
    let dir = tempfile::tempdir().unwrap();
    let s = text_session(&dir);
    let (mut h, v) = rig(&dir, s.clone());
    let before = undo_len(&s);
    click_with_tool(&mut h, v, 20.0, 30.0);
    // One frame: the letters, then Esc.
    h.event(Event::Text("Hi".into()));
    for pressed in [true, false] {
        h.event(Event::Key {
            key: Key::Escape,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: Modifiers::NONE,
        });
    }
    h.run_plan();
    settle(&mut h);
    assert!(typing(&h).is_none());
    let t = texts(&s);
    assert_eq!(t.len(), 1, "{t:?}");
    assert_eq!(t[0]["text"]["text"], "Hi");
    assert_eq!(undo_len(&s), before + 1);
}

/// Runs exactly one frame with `events`. `Harness::step` runs a frame
/// per queued event, and `drop_at` also queues the pointer leaving, so
/// the keys would come frames later than in the app.
fn one_frame(h: &mut AppHarness, events: Vec<Event>) {
    h.input_mut().events.extend(events);
    h.step();
}

/// One press and one release, one frame each, and nothing after: the
/// next key may come in the very next frame, as in the app.
fn click_one_frame(h: &mut AppHarness, at: egui::Pos2) {
    for pressed in [true, false] {
        one_frame(
            h,
            vec![
                Event::PointerMoved(at),
                Event::PointerButton {
                    pos: at,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: Modifiers::NONE,
                },
            ],
        );
    }
}

fn key(key: Key, pressed: bool) -> Event {
    Event::Key {
        key,
        physical_key: None,
        pressed,
        repeat: false,
        modifiers: Modifiers::NONE,
    }
}

/// Delete, then the T key with its "t", in one frame.
fn delete_and_t(h: &mut AppHarness) {
    one_frame(
        h,
        vec![
            key(Key::Delete, true),
            key(Key::Delete, false),
            key(Key::T, true),
            Event::Text("t".into()),
            key(Key::T, false),
        ],
    );
}

#[test]
fn the_first_key_after_a_click_goes_to_the_words() {
    let dir = tempfile::tempdir().unwrap();
    let s = text_session(&dir);
    let id = make_text(&s, "Hello", 100.0, 60.0, json!({}));
    import_square(&s);
    select(&s, &[id]);
    let (mut h, v) = rig(&dir, s.clone());
    settle(&mut h);
    let l = lay(&semibold(), "Hello", Align::Left);
    // Off the caret line itself, but nearest to letter boundary `b`.
    let at = |b: usize| v.mm_to_screen(kurbo::Point::new(100.0 + l.caret(b).1 - 1.0, 57.0));
    // The Text tool's click, then the keys in the very next frame.
    press(&mut h, Modifiers::NONE, Key::T);
    click_one_frame(&mut h, at(4));
    assert_eq!(typing(&h).expect("typing").caret, 4);
    delete_and_t(&mut h);
    assert_eq!(object_count(&s), 2, "no object went");
    assert_eq!(words(&h), "Hellt");
    assert!(!app(&h).ui.prepare.text_tool);
    // A click on the words while typing, then the keys again.
    click_one_frame(&mut h, at(2));
    assert_eq!(typing(&h).expect("typing").caret, 2);
    delete_and_t(&mut h);
    settle(&mut h);
    assert_eq!(object_count(&s), 2, "no object went");
    assert_eq!(words(&h), "Hetlt");
    assert!(!app(&h).ui.prepare.text_tool);
    assert_eq!(texts(&s)[0]["text"]["text"], "Hetlt");
}

/// The text `id` as the document holds it.
fn object_of(s: &SharedSession, id: u64) -> flatcraft_core::document::Object {
    s.lock()
        .unwrap()
        .doc()
        .document
        .get(flatcraft_core::document::ObjectId(id))
        .unwrap()
        .clone()
}

#[test]
fn editing_a_text_back_to_its_words_leaves_no_step() {
    for align in ["left", "centre", "right"] {
        let dir = tempfile::tempdir().unwrap();
        let s = text_session(&dir);
        let id = make_text(&s, "Hello", 100.0, 60.0, json!({ "align": align }));
        select_none(&s);
        s.lock().unwrap().doc_mut().dirty = false;
        let start = object_of(&s, id);
        let (mut h, _) = rig(&dir, s.clone());
        settle(&mut h);
        let before = undo_len(&s);
        let r = screen_bounds(&h, &s, id);
        double_click(&mut h, r.center());
        h.run_plan();
        assert_eq!(typing(&h).expect("typing").id, Some(id));
        press(&mut h, Modifiers::NONE, Key::End);
        for c in ["Ä", "g", "j"] {
            type_str(&mut h, c);
            settle(&mut h);
        }
        for _ in 0..3 {
            press(&mut h, Modifiers::NONE, Key::Backspace);
            settle(&mut h);
        }
        assert_eq!(words(&h), "Hello");
        press(&mut h, Modifiers::NONE, Key::Escape);
        settle(&mut h);
        assert_eq!(undo_len(&s), before, "{align}: no step");
        assert!(!s.lock().unwrap().doc().dirty, "{align}: nothing to save");
        let now = object_of(&s, id);
        assert_eq!(now.transform, start.transform, "{align}: bit-exact");
        assert_eq!(now.text, start.text);
    }
}

#[test]
fn an_emptied_linked_text_gets_its_words_back_and_deletes_alone() {
    use flatcraft::ui::text_edit::KEPT_LINKED;
    let dir = tempfile::tempdir().unwrap();
    let s = text_session(&dir);
    let id = make_text(&s, "HI", 20.0, 30.0, json!({}));
    let copy = run(
        &s,
        "object.copies",
        json!({ "id": id, "count": 1, "linked": true }),
    )["ids"][0]
        .as_u64()
        .unwrap();
    select_none(&s);
    let (mut h, v) = rig(&dir, s.clone());
    settle(&mut h);
    let before = undo_len(&s);
    let start = s.lock().unwrap().doc().document.objects.clone();
    click_with_tool(&mut h, v, 22.0, 27.0);
    assert_eq!(typing(&h).unwrap().id, Some(id));
    press(&mut h, Modifiers::COMMAND, Key::A);
    press(&mut h, Modifiers::NONE, Key::Backspace);
    settle(&mut h);
    press(&mut h, Modifiers::NONE, Key::Escape);
    settle(&mut h);
    assert!(typing(&h).is_none());
    let t = texts(&s);
    assert_eq!(t.len(), 2, "{t:?}");
    for o in &t {
        assert_eq!(o["text"]["text"], "HI");
    }
    assert!(
        toasts(&h).iter().any(|t| t == KEPT_LINKED),
        "{:?}",
        toasts(&h)
    );
    assert_eq!(undo_len(&s), before, "back where it started");
    let place = |o: &[flatcraft_core::document::Object]| -> Vec<_> {
        o.iter().map(|o| (o.id, o.transform)).collect()
    };
    let now = s.lock().unwrap().doc().document.objects.clone();
    assert_eq!(place(&now), place(&start));
    // What the note says: select it and press Delete. The copy stays.
    select(&s, &[id]);
    h.run_plan();
    press(&mut h, Modifiers::NONE, Key::Delete);
    settle(&mut h);
    let ids: Vec<u64> = texts(&s)
        .iter()
        .map(|o| o["id"].as_u64().unwrap())
        .collect();
    assert_eq!(ids, vec![copy]);
}

#[test]
fn an_agent_change_to_the_words_is_taken_over() {
    let dir = tempfile::tempdir().unwrap();
    let s = text_session(&dir);
    let id = make_text(&s, "Hello", 50.0, 40.0, json!({}));
    select_none(&s);
    let (mut h, _) = rig(&dir, s.clone());
    settle(&mut h);
    let r = screen_bounds(&h, &s, id);
    double_click(&mut h, r.center());
    h.run_plan();
    press(&mut h, Modifiers::NONE, Key::End);
    type_str(&mut h, "X");
    settle(&mut h);
    assert_eq!(texts(&s)[0]["text"]["text"], "HelloX");
    run(&s, "object.set_text", json!({ "id": id, "text": "Agent" }));
    h.run_plan();
    assert_eq!(words(&h), "Agent", "the window takes the agent's words");
    type_str(&mut h, "!");
    settle(&mut h);
    assert_eq!(texts(&s)[0]["text"]["text"], "Agent!");
    // An agent's undo of its change: the words follow again.
    press(&mut h, Modifiers::NONE, Key::Escape);
    settle(&mut h);
    let r = screen_bounds(&h, &s, id);
    double_click(&mut h, r.center());
    h.run_plan();
    assert_eq!(typing(&h).expect("typing").id, Some(id));
    run(&s, "edit.undo", json!({}));
    h.run_plan();
    assert_eq!(texts(&s)[0]["text"]["text"], "Agent");
    assert_eq!(words(&h), "Agent");
}

#[test]
fn esc_while_the_font_loads_says_the_words_were_not_kept() {
    use flatcraft::ui::text_edit::NOT_KEPT;
    let dir = tempfile::tempdir().unwrap();
    let s = text_session(&dir);
    let old = make_text(
        &s,
        "a",
        10.0,
        10.0,
        json!({ "font": { "family": HEBREW, "style": "Regular" } }),
    );
    run(&s, "object.delete", json!({ "ids": [old] }));
    let (_release, wait) = std::sync::mpsc::channel::<()>();
    s.lock().unwrap().set_fonts(FontLibrary::loading_until(
        vec![testing::fixture_font("IBMPlexSansHebrew-Regular.ttf")],
        wait,
    ));
    let (mut h, v) = rig(&dir, s.clone());
    let before = undo_len(&s);
    click_with_tool(&mut h, v, 20.0, 30.0);
    type_str(&mut h, "abc");
    press(&mut h, Modifiers::NONE, Key::Escape);
    h.run_plan();
    assert!(typing(&h).is_none());
    assert!(texts(&s).is_empty());
    assert_eq!(undo_len(&s), before);
    assert_eq!(toasts(&h), vec![NOT_KEPT.to_string()], "a note, no error");
}

/// A new text "Hi" typed at 150,60 mm, still being typed.
fn typing_hi(h: &mut AppHarness, v: CanvasView) {
    click_with_tool(h, v, 150.0, 60.0);
    type_str(h, "Hi");
    settle(h);
}

#[test]
fn a_press_elsewhere_on_the_canvas_ends_typing_and_selects_there() {
    let dir = tempfile::tempdir().unwrap();
    let s = text_session(&dir);
    let square = import_square(&s);
    select_none(&s);
    let (mut h, v) = rig(&dir, s.clone());
    settle(&mut h);
    typing_hi(&mut h, v);
    let r = screen_bounds(&h, &s, square);
    click_at(&mut h, r.center());
    settle(&mut h);
    assert!(typing(&h).is_none());
    assert_eq!(texts(&s)[0]["text"]["text"], "Hi");
    assert_eq!(selection(&s), vec![square]);
}

#[test]
fn a_press_on_the_app_bar_ends_typing_before_its_button_runs() {
    let dir = tempfile::tempdir().unwrap();
    let s = text_session(&dir);
    // A step for the Undo to take back.
    import_square(&s);
    let (mut h, v) = rig(&dir, s.clone());
    settle(&mut h);
    let before = undo_len(&s);
    typing_hi(&mut h, v);
    press(&mut h, Modifiers::COMMAND, Key::A);
    press(&mut h, Modifiers::NONE, Key::Backspace);
    settle(&mut h);
    // A quick click: the press and the release in one frame. The emptied
    // text goes first (its step with it), then the Undo.
    let at = h.get_by_label("Undo").rect().center();
    one_frame(&mut h, vec![Event::PointerMoved(at)]);
    let button = |pressed| Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    one_frame(
        &mut h,
        vec![Event::PointerMoved(at), button(true), button(false)],
    );
    h.run_plan();
    settle(&mut h);
    assert!(typing(&h).is_none());
    assert_eq!(object_count(&s), 0, "the text and the square are gone");
    assert_eq!(undo_len(&s), before - 1);
    assert!(toasts(&h).is_empty(), "{:?}", toasts(&h));
}

#[test]
fn a_dialog_ends_typing_and_keeps_the_words() {
    let dir = tempfile::tempdir().unwrap();
    let s = text_session(&dir);
    let (mut h, v) = rig(&dir, s.clone());
    typing_hi(&mut h, v);
    app_mut(&mut h).ui.show_settings = true;
    h.run_plan();
    assert!(typing(&h).is_none());
    assert_eq!(texts(&s)[0]["text"]["text"], "Hi");
}

#[test]
fn leaving_prepare_ends_typing_and_keeps_the_words() {
    let dir = tempfile::tempdir().unwrap();
    let s = text_session(&dir);
    let (mut h, v) = rig(&dir, s.clone());
    typing_hi(&mut h, v);
    app_mut(&mut h).ui.workspace = flatcraft::ui::Workspace::Prepare;
    h.run_plan();
    assert!(typing(&h).is_none());
    assert!(!h.ctx.egui_wants_keyboard_input());
    assert_eq!(texts(&s)[0]["text"]["text"], "Hi");
}

// ------------------------------------------------------------- the Text section

use flatcraft::ui::inspector::text as section;
use flatcraft_engine::text::{CENTRE_CUT_FIXED, FONT_MISSING, font_name};

/// The nodes named `label` in the right panel.
fn in_panel<'a>(h: &'a AppHarness, label: &'a str) -> Vec<egui_kittest::Node<'a>> {
    let left = app(h).ui.prepare.canvas_rect.right();
    h.query_all_by_label(label)
        .filter(|n| n.rect().left() >= left)
        .collect()
}

/// The one node named `label` in the right panel, scrolled into view.
fn panel_node<'a>(h: &'a mut AppHarness, label: &'a str) -> egui_kittest::Node<'a> {
    {
        let found = in_panel(h, label);
        assert_eq!(found.len(), 1, "{label} in the panel");
        found[0].scroll_to_me();
    }
    h.run_plan();
    let mut found = in_panel(h, label);
    assert_eq!(found.len(), 1, "{label} in the panel");
    found.remove(0)
}

fn panel_disabled(h: &mut AppHarness, label: &str) -> bool {
    panel_node(h, label).accesskit_node().is_disabled()
}

/// Whether hovering the row `label` of the panel shows `text`.
fn hover_says(h: &mut AppHarness, label: &str, text: &str) -> bool {
    let before = h.query_all_by_label_contains(text).count();
    panel_node(h, label).hover();
    h.run_plan();
    h.run_plan();
    let shown = h.query_all_by_label_contains(text).count() > before;
    h.hover_at(egui::pos2(1.0, 1.0));
    h.run_plan();
    shown
}

/// Types `value` into the panel field `label` and presses Enter.
fn type_in_panel(h: &mut AppHarness, label: &str, value: &str) {
    panel_node(h, label).click();
    h.run_plan();
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.run_plan();
    h.event(Event::Text(value.into()));
    h.run_plan();
    h.key_press(Key::Enter);
    h.run_plan();
}

/// Picks `choice` in the panel's combo `label`.
fn pick(h: &mut AppHarness, label: &str, choice: &str) {
    panel_node(h, label).click();
    h.run_plan();
    let item = h
        .query_all_by_label(choice)
        .last()
        .unwrap_or_else(|| panic!("{choice} in {label}"))
        .rect()
        .center();
    click_at(h, item);
    h.run_plan();
}

fn text_of(s: &SharedSession) -> Value {
    texts(s)[0]["text"].clone()
}

#[test]
fn the_text_section_sits_above_cut() {
    let dir = tempfile::tempdir().unwrap();
    let s = text_session(&dir);
    make_text(&s, "Hello", 50.0, 40.0, json!({}));
    let (mut h, _) = rig(&dir, s.clone());
    settle(&mut h);
    // All in one frame: the panel scrolls.
    let rect = |h: &AppHarness, label: &str| {
        let found = in_panel(h, label);
        assert_eq!(found.len(), 1, "{label} in the panel");
        found[0].rect()
    };
    let head = rect(&h, section::NAME);
    let mut last = head.bottom() - 0.5;
    for label in section::ROWS {
        let r = rect(&h, label);
        assert!(r.top() >= last, "{label} follows: {r:?} after {last}");
        last = r.top();
    }
    // Lines comes right after the section.
    let cut = rect(&h, "Lines");
    assert!(cut.top() > last, "{cut:?} after {last}");
    // The settings of a text are not an object's: no Text section for a
    // square.
    let square = import_square(&s);
    select(&s, &[square]);
    h.run_plan();
    assert!(in_panel(&h, section::NAME).is_empty());
}

#[test]
fn changing_the_size_is_one_step() {
    let dir = tempfile::tempdir().unwrap();
    let s = text_session(&dir);
    make_text(&s, "Hello", 50.0, 40.0, json!({}));
    let (mut h, _) = rig(&dir, s.clone());
    settle(&mut h);
    let before = undo_len(&s);
    type_in_panel(&mut h, "Size", "25");
    settle(&mut h);
    assert_eq!(text_of(&s)["size_mm"], 25.0);
    assert_eq!(undo_len(&s), before + 1);
    // 600 mm is more than a text may be: the field refuses it.
    type_in_panel(&mut h, "Size", "600");
    settle(&mut h);
    h.key_press(Key::Escape);
    settle(&mut h);
    assert_eq!(text_of(&s)["size_mm"], 25.0);
    assert_eq!(undo_len(&s), before + 1);
}

#[test]
fn draw_as_dims_its_partners() {
    let dir = tempfile::tempdir().unwrap();
    let s = text_session(&dir);
    make_text(&s, "Hello", 50.0, 40.0, json!({}));
    let (mut h, _) = rig(&dir, s.clone());
    settle(&mut h);
    // Outline: no centre line to trim.
    assert!(panel_disabled(&mut h, "Trim branches"));
    assert!(hover_says(&mut h, "Trim branches", section::CENTRE_ONLY));
    assert!(!panel_disabled(&mut h, "Join touching letters"));
    assert!(!panel_disabled(&mut h, "Line mode"));
    let before = undo_len(&s);
    pick(&mut h, "Draw as", "Centre line");
    settle(&mut h);
    assert_eq!(text_of(&s)["draw"], "centre_line");
    assert_eq!(undo_len(&s), before + 1);
    // Centre line: nothing to join, and the cut mode is fixed.
    assert!(!panel_disabled(&mut h, "Trim branches"));
    assert!(panel_disabled(&mut h, "Join touching letters"));
    assert!(hover_says(
        &mut h,
        "Join touching letters",
        section::OUTLINE_ONLY
    ));
    assert!(panel_disabled(&mut h, "Line mode"));
    assert!(hover_says(&mut h, "Line mode", CENTRE_CUT_FIXED));
    // A text's strokes are never chosen.
    assert!(panel_disabled(&mut h, "Strokes"));
}

#[test]
fn a_missing_font_dims_the_fields_and_says_why() {
    let dir = tempfile::tempdir().unwrap();
    let s = text_session(&dir);
    let id = make_text(
        &s,
        "Hello",
        50.0,
        40.0,
        json!({ "font": { "postscript_name": "IBMPlexMonoVar-Bold" } }),
    );
    s.lock().unwrap().set_fonts(FontLibrary::shipped());
    select(&s, &[id]);
    let (mut h, _) = rig(&dir, s.clone());
    settle(&mut h);
    let fields = [
        "Words",
        "Style",
        "Letter spacing",
        "Line spacing",
        "Align",
        "Draw as",
        "Trim branches",
        "Join touching letters",
    ];
    for label in fields {
        assert!(panel_disabled(&mut h, label), "{label}");
        assert!(
            hover_says(&mut h, label, section::FONT_MISSING_FIELD),
            "{label}"
        );
    }
    assert!(!panel_disabled(&mut h, "Size"));
    assert!(!panel_disabled(&mut h, "Font"));
    let font = object_of(&s, id).text.unwrap().font;
    let note = FONT_MISSING.replace("{font}", &font_name(&font));
    assert!(painted_texts(&h).contains(&note), "{:?}", painted_texts(&h));
    // Size still works: the saved letters scale.
    let before = undo_len(&s);
    type_in_panel(&mut h, "Size", "20");
    settle(&mut h);
    assert_eq!(text_of(&s)["size_mm"], 20.0);
    assert_eq!(undo_len(&s), before + 1);
}

#[test]
fn missing_characters_are_named() {
    let dir = tempfile::tempdir().unwrap();
    let s = text_session(&dir);
    make_text(&s, "Hiש", 50.0, 40.0, json!({}));
    let (mut h, _) = rig(&dir, s.clone());
    settle(&mut h);
    let note = "This font has no ש. They are left out.";
    assert_eq!(section::missing_note(&['ש']), note);
    assert!(
        painted_texts(&h).iter().any(|t| t == note),
        "{:?}",
        painted_texts(&h)
    );
    // Its faint box shows while the text is selected, not after.
    let boxes = |h: &AppHarness| {
        let ink = egui::epaint::ColorMode::Solid(app(h).tokens.text_dim);
        painted(h)
            .into_iter()
            .filter(|s| {
                matches!(s, egui::Shape::Path(p) if is_ring(p) && p.points.len() == 4 + 2 && p.stroke.color == ink)
            })
            .count()
    };
    let selected = boxes(&h);
    select_none(&s);
    h.run_plan();
    assert_eq!(boxes(&h) + 1, selected);
}

#[test]
fn a_letter_too_bold_for_a_centre_line_is_named() {
    let dir = tempfile::tempdir().unwrap();
    let s = text_session(&dir);
    // No shipped letter is too bold: the H is made so.
    let face = semibold();
    let h = face.font.charmap().map_unicode('H').unwrap().to_u32();
    flatcraft_engine::text::centre::pretend_too_bold(&face, h);
    make_text(&s, "Hi", 50.0, 40.0, json!({ "draw": "centre_line" }));
    let (mut h, _) = rig(&dir, s.clone());
    settle(&mut h);
    let note = flatcraft_engine::text::wide_note(1);
    assert_eq!(in_panel(&h, &note).len(), 1, "{:?}", painted_texts(&h));
}

#[test]
fn outline_in_a_single_line_font_says_so() {
    let dir = tempfile::tempdir().unwrap();
    let s = text_session(&dir);
    make_text(
        &s,
        "Hi",
        50.0,
        40.0,
        json!({
            "font": { "postscript_name": "ReliefSingleLineCAD-Regular" },
            "draw": "outline",
        }),
    );
    let (mut h, _) = rig(&dir, s.clone());
    settle(&mut h);
    assert_eq!(
        in_panel(&h, flatcraft_engine::text::SINGLE_LINE_OUTLINE).len(),
        1
    );
}

#[test]
fn the_words_field_edits_in_one_step() {
    let dir = tempfile::tempdir().unwrap();
    let s = text_session(&dir);
    make_text(&s, "Hi", 50.0, 40.0, json!({}));
    let (mut h, _) = rig(&dir, s.clone());
    settle(&mut h);
    let before = undo_len(&s);
    panel_node(&mut h, "Words").click();
    h.run_plan();
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.run_plan();
    type_str(&mut h, "Ho");
    type_str(&mut h, "!");
    h.key_press(Key::Enter);
    h.run_plan();
    type_str(&mut h, "Yo");
    settle(&mut h);
    assert_eq!(text_of(&s)["text"], "Ho!\nYo");
    // Click elsewhere: the field is left, one step for all of it.
    panel_node(&mut h, "Line spacing").click();
    settle(&mut h);
    assert_eq!(undo_len(&s), before + 1);
    run(&s, "edit.undo", json!({}));
    assert_eq!(text_of(&s)["text"], "Hi");
}

#[test]
fn a_long_paste_shows_the_limit_note() {
    let dir = tempfile::tempdir().unwrap();
    let s = text_session(&dir);
    let (mut h, v) = rig(&dir, s.clone());
    click_with_tool(&mut h, v, 20.0, 30.0);
    h.event(Event::Paste("abcdefgh\n".repeat(250)));
    h.run_plan();
    settle(&mut h);
    assert!(typing(&h).unwrap().at_limit);
    assert_eq!(
        in_panel(&h, flatcraft_engine::text::TOO_MANY_CHARS).len(),
        1
    );
    // The field grows only so far, then scrolls: the panel stays usable.
    let head = in_panel(&h, section::NAME)[0].rect();
    let font = in_panel(&h, "Font")[0].rect();
    assert!(
        font.top() - head.bottom() < 10.0 * flatcraft::ui::metrics::ROW,
        "{font:?} {head:?}"
    );
}

#[test]
fn the_centre_line_preview_draws_the_letters_faint() {
    let dir = tempfile::tempdir().unwrap();
    let s = text_session(&dir);
    make_text(
        &s,
        "Hi",
        50.0,
        40.0,
        json!({ "draw": "centre_line", "size_mm": 20.0 }),
    );
    let (mut h, _) = rig(&dir, s.clone());
    settle(&mut h);
    let faint = |h: &AppHarness| {
        let t = app(h).tokens;
        let ink = egui::epaint::ColorMode::Solid(flatcraft::ui::text_edit::letter_ink(&t));
        painted(h)
            .into_iter()
            .filter(|s| matches!(s, egui::Shape::Path(p) if p.stroke.color == ink))
            .count()
    };
    assert!(faint(&h) >= 2, "one outline per letter at least");
    select_none(&s);
    h.run_plan();
    assert_eq!(faint(&h), 0);
}

#[test]
fn convert_to_paths_in_the_section() {
    let dir = tempfile::tempdir().unwrap();
    let s = text_session(&dir);
    make_text(&s, "Hello", 50.0, 40.0, json!({}));
    let (mut h, _) = rig(&dir, s.clone());
    settle(&mut h);
    let before = undo_len(&s);
    panel_node(&mut h, "Convert to paths").click();
    settle(&mut h);
    assert!(texts(&s).is_empty());
    assert_eq!(object_count(&s), 1);
    assert!(in_panel(&h, section::NAME).is_empty());
    assert_eq!(undo_len(&s), before + 1);
}

#[test]
fn undo_after_esc_on_an_emptied_text_brings_it_back() {
    let dir = tempfile::tempdir().unwrap();
    let s = text_session(&dir);
    make_text(&s, "Hi", 50.0, 40.0, json!({}));
    select_none(&s);
    let (mut h, v) = rig(&dir, s.clone());
    settle(&mut h);
    let before = undo_len(&s);
    click_with_tool(&mut h, v, 51.0, 37.0);
    assert!(typing(&h).is_some());
    press(&mut h, Modifiers::COMMAND, Key::A);
    press(&mut h, Modifiers::NONE, Key::Backspace);
    press(&mut h, Modifiers::NONE, Key::Escape);
    settle(&mut h);
    assert!(texts(&s).is_empty());
    assert_eq!(undo_len(&s), before + 1);
    // Typing is over: Undo is the app's again (on macOS Cmd+Z is the
    // menu's Undo, which the app bar's button runs too).
    assert!(!h.ctx.egui_wants_keyboard_input());
    h.get_by_label("Undo").click();
    h.run_plan();
    settle(&mut h);
    assert_eq!(texts(&s).len(), 1);
    assert_eq!(text_of(&s)["text"], "Hi");
}

#[test]
fn a_text_tool_click_on_a_missing_font_text_gives_the_toast() {
    let dir = tempfile::tempdir().unwrap();
    let s = text_session(&dir);
    make_text(
        &s,
        "Hello",
        50.0,
        40.0,
        json!({ "font": { "postscript_name": "IBMPlexMonoVar-Bold" } }),
    );
    select_none(&s);
    s.lock().unwrap().set_fonts(FontLibrary::shipped());
    let (mut h, v) = rig(&dir, s.clone());
    settle(&mut h);
    click_with_tool(&mut h, v, 52.0, 37.0);
    assert!(typing(&h).is_none());
    assert!(!app(&h).ui.prepare.text_tool);
    assert!(
        toasts(&h)
            .iter()
            .any(|t| t.contains("is not installed on this computer")),
        "{:?}",
        toasts(&h)
    );
    assert_eq!(texts(&s).len(), 1);
}

#[test]
fn several_texts_share_their_settings() {
    let dir = tempfile::tempdir().unwrap();
    let s = text_session(&dir);
    let a = make_text(&s, "Hi", 50.0, 40.0, json!({}));
    let b = make_text(&s, "Yo", 50.0, 80.0, json!({ "size_mm": 20.0 }));
    select(&s, &[a, b]);
    let (mut h, _) = rig(&dir, s.clone());
    settle(&mut h);
    assert_eq!(in_panel(&h, section::NAME).len(), 1);
    // The words belong to one text.
    assert!(in_panel(&h, "Words").is_empty());
    let before = undo_len(&s);
    type_in_panel(&mut h, "Size", "15");
    settle(&mut h);
    for id in [a, b] {
        assert_eq!(object_of(&s, id).text.unwrap().size_mm, 15.0);
    }
    // One command for both: one step to undo.
    assert_eq!(undo_len(&s), before + 1);
    // Different fonts: Style waits for one font.
    run(
        &s,
        "object.set_text",
        json!({ "id": b, "font": { "family": HEBREW, "style": "Regular" } }),
    );
    settle(&mut h);
    assert!(panel_disabled(&mut h, "Style"));
    assert!(hover_says(&mut h, "Style", section::MIXED_FONTS));
    assert!(!panel_disabled(&mut h, "Font"));
}

#[test]
fn a_typed_value_sets_texts_that_differ() {
    let dir = tempfile::tempdir().unwrap();
    let s = text_session(&dir);
    let a = make_text(&s, "Hi", 50.0, 40.0, json!({}));
    let b = make_text(&s, "Yo", 50.0, 80.0, json!({ "size_mm": 20.0 }));
    select(&s, &[a, b]);
    let (mut h, _) = rig(&dir, s.clone());
    settle(&mut h);
    assert!(hover_says(&mut h, "Size", section::MIXED_CARD));
    // The first one's value: still a change for the other.
    let before = undo_len(&s);
    type_in_panel(&mut h, "Size", "10");
    settle(&mut h);
    for id in [a, b] {
        assert_eq!(object_of(&s, id).text.unwrap().size_mm, 10.0);
    }
    assert_eq!(undo_len(&s), before + 1);
}

/// Empties the Words field (Cmd+A, then `with`).
fn words_to(h: &mut AppHarness, with: Option<&str>) {
    panel_node(h, "Words").click();
    h.run_plan();
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.run_plan();
    match with {
        Some(t) => type_str(h, t),
        None => {
            h.key_press(Key::Backspace);
            h.run_plan();
        }
    }
    settle(h);
}

#[test]
fn emptied_words_remove_the_text_in_one_step() {
    let dir = tempfile::tempdir().unwrap();
    let s = text_session(&dir);
    make_text(&s, "Hi", 50.0, 40.0, json!({}));
    let (mut h, _) = rig(&dir, s.clone());
    settle(&mut h);
    let before = undo_len(&s);
    words_to(&mut h, None);
    assert_eq!(texts(&s).len(), 1, "kept while the field has the keys");
    panel_node(&mut h, "Line spacing").click();
    settle(&mut h);
    assert!(texts(&s).is_empty());
    assert_eq!(undo_len(&s), before + 1);
    h.get_by_label("Undo").click();
    settle(&mut h);
    assert_eq!(text_of(&s)["text"], "Hi");
}

#[test]
fn words_of_only_missing_letters_remove_the_text_and_name_them() {
    let dir = tempfile::tempdir().unwrap();
    let s = text_session(&dir);
    make_text(&s, "Hi", 50.0, 40.0, json!({}));
    let (mut h, _) = rig(&dir, s.clone());
    settle(&mut h);
    words_to(&mut h, Some("ש"));
    panel_node(&mut h, "Line spacing").click();
    settle(&mut h);
    assert!(texts(&s).is_empty());
    let note = missing_note(&['ש']);
    assert!(toasts(&h).contains(&note), "{:?}", toasts(&h));
}

#[test]
fn an_emptied_linked_text_gets_its_words_back_from_the_field() {
    let dir = tempfile::tempdir().unwrap();
    let s = text_session(&dir);
    let id = make_text(&s, "Hi", 50.0, 40.0, json!({}));
    linked_copies(&s, id, 1);
    select(&s, &[id]);
    let (mut h, _) = rig(&dir, s.clone());
    settle(&mut h);
    words_to(&mut h, None);
    panel_node(&mut h, "Line spacing").click();
    settle(&mut h);
    assert_eq!(texts(&s).len(), 2);
    assert!(texts(&s).iter().all(|t| t["text"]["text"] == "Hi"));
    assert!(
        toasts(&h).contains(&flatcraft::ui::text_edit::KEPT_LINKED.to_string()),
        "{:?}",
        toasts(&h)
    );
}

#[test]
fn emptied_words_go_when_the_selection_changes_without_a_click() {
    // Spaces, and a zero-width space that draws nothing either.
    for words in [None, Some("\u{200B}")] {
        let dir = tempfile::tempdir().unwrap();
        let s = text_session(&dir);
        make_text(&s, "Hi", 50.0, 40.0, json!({}));
        let (mut h, _) = rig(&dir, s.clone());
        settle(&mut h);
        words_to(&mut h, words);
        assert_eq!(texts(&s).len(), 1);
        // An agent selects nothing: the field is gone without a click.
        select_none(&s);
        settle(&mut h);
        assert!(texts(&s).is_empty(), "{words:?}: no blank text is left");
        assert!(app(&h).ui.prepare.words_edit.is_none());
    }
}

/// The faint letter outlines painted last frame, and their bounds.
fn faint_paths(h: &AppHarness) -> (usize, egui::Rect) {
    let ink = egui::epaint::ColorMode::Solid(flatcraft::ui::text_edit::letter_ink(&app(h).tokens));
    let mut n = 0;
    let mut r = egui::Rect::NOTHING;
    for sh in painted(h) {
        if let egui::Shape::Path(p) = sh
            && p.stroke.color == ink
        {
            n += 1;
            for q in &p.points {
                r.extend_with(*q);
            }
        }
    }
    (n, r)
}

#[test]
fn the_preview_follows_changes_and_needs_the_font() {
    let dir = tempfile::tempdir().unwrap();
    let s = text_session(&dir);
    let id = make_text(
        &s,
        "Hi",
        50.0,
        40.0,
        json!({ "draw": "centre_line", "size_mm": 20.0 }),
    );
    let (mut h, _) = rig(&dir, s.clone());
    settle(&mut h);
    let (n, r) = faint_paths(&h);
    assert!(n >= 2);
    // A new size while it stays selected: the outline grows.
    run(&s, "object.set_text", json!({ "id": id, "size_mm": 30.0 }));
    settle(&mut h);
    let (_, bigger) = faint_paths(&h);
    assert!(bigger.height() > r.height() * 1.3, "{bigger:?} {r:?}");
    // More words: more letters.
    run(&s, "object.set_text", json!({ "id": id, "text": "Hil" }));
    settle(&mut h);
    assert!(faint_paths(&h).0 > n);
    // Hidden: nothing.
    run(
        &s,
        "object.set_visible",
        json!({ "ids": [id], "visible": false }),
    );
    settle(&mut h);
    assert_eq!(faint_paths(&h).0, 0);
    run(
        &s,
        "object.set_visible",
        json!({ "ids": [id], "visible": true }),
    );
    // Without its font: nothing either.
    let mono = make_text(
        &s,
        "Hi",
        50.0,
        120.0,
        json!({ "draw": "centre_line", "font": { "postscript_name": "IBMPlexMonoVar-Bold" } }),
    );
    s.lock().unwrap().set_fonts(FontLibrary::shipped());
    select(&s, &[mono]);
    settle(&mut h);
    assert_eq!(faint_paths(&h).0, 0);
}

// ------------------------------------------------------------- font picker

use flatcraft::ui::inspector::font_picker;

/// Opens the font picker from the Font row of the Text section.
fn open_picker(h: &mut AppHarness) {
    panel_node(h, "Font").click();
    h.run_plan();
    assert!(
        egui::Popup::is_id_open(&h.ctx, font_picker::popup_id()),
        "the picker opens"
    );
}

/// The families the open picker lists in view, in its order.
fn listed(h: &AppHarness) -> Vec<String> {
    h.query_all_by_role(Role::ListBoxOption)
        .filter_map(|n| n.accesskit_node().label())
        .collect()
}

/// Frames until the picker drew every row in view in its own letters.
fn draw_rows(h: &mut AppHarness) {
    for _ in 0..50 {
        h.step();
    }
    h.run_plan();
}

#[test]
fn the_picker_filters_single_line_fonts() {
    let dir = tempfile::tempdir().unwrap();
    let s = text_session(&dir);
    make_text(&s, "Hello", 50.0, 40.0, json!({}));
    let (mut h, _) = rig(&dir, s.clone());
    settle(&mut h);
    open_picker(&mut h);
    assert_eq!(listed(&h).len(), 5, "{:?}", listed(&h));
    // Opening the picker starts the scan of the session.
    h.step();
    assert!(s.lock().unwrap().font_scan_now().is_some(), "the scan runs");
    let switch = h.get_by_label(font_picker::SINGLE_LINE_LABEL);
    switch.click();
    wait_for_scan(&mut h, &s);
    assert!(egui::Popup::is_id_open(&h.ctx, font_picker::popup_id()));
    assert_eq!(listed(&h), ["Relief SingleLine CAD"]);
    // Off again: every family.
    h.get_by_label(font_picker::SINGLE_LINE_LABEL).click();
    h.run_plan();
    assert_eq!(listed(&h).len(), 5, "{:?}", listed(&h));
    // On again with letters no single-line name has: the note says so.
    h.get_by_label(font_picker::SINGLE_LINE_LABEL).click();
    search(&mut h, "zzz");
    assert!(listed(&h).is_empty());
    assert!(h.query_by_label(font_picker::NO_SINGLE_LINE_NAME).is_some());
}

/// Types `text` into the picker's search field, in place of what it held.
fn search(h: &mut AppHarness, text: &str) {
    h.get_by_label(font_picker::SEARCH).click();
    h.run_plan();
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    type_str(h, text);
    h.run_plan();
}

/// Waits until the session's single-line scan is done.
fn wait_for_scan(h: &mut AppHarness, s: &SharedSession) {
    let scanned = s.clone();
    wait_until(h, move |_| {
        !scanned
            .lock()
            .unwrap()
            .font_scan_now()
            .is_some_and(|sc| sc.is_done())
    });
    h.run_plan();
}

#[test]
fn the_picker_says_when_no_single_line_font_is_installed() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    s.lock()
        .unwrap()
        .set_fonts(FontLibrary::fixed(vec![testing::fixture_font(
            "IBMPlexSansHebrew-Regular.ttf",
        )]));
    make_text(&s, "Hello", 50.0, 40.0, json!({}));
    let (mut h, _) = rig(&dir, s.clone());
    settle(&mut h);
    open_picker(&mut h);
    h.get_by_label(font_picker::SINGLE_LINE_LABEL).click();
    h.step();
    wait_for_scan(&mut h, &s);
    assert!(listed(&h).is_empty(), "{:?}", listed(&h));
    assert!(h.query_by_label(font_picker::NO_SINGLE_LINE).is_some());
    assert!(h.query_by_label(font_picker::NO_NAME).is_none());
}

#[test]
fn the_picker_searches() {
    let dir = tempfile::tempdir().unwrap();
    let s = text_session(&dir);
    make_text(&s, "Hello", 50.0, 40.0, json!({}));
    let (mut h, _) = rig(&dir, s.clone());
    settle(&mut h);
    open_picker(&mut h);
    search(&mut h, "heb");
    assert_eq!(listed(&h), [HEBREW]);
    // Capital letters do not matter.
    search(&mut h, "PLEX SANS A");
    assert_eq!(listed(&h), ["IBM Plex Sans Arabic"]);
    // No name has these letters: the note says so, and only that.
    search(&mut h, "zzz");
    assert!(listed(&h).is_empty());
    assert!(h.query_by_label(font_picker::NO_NAME).is_some());
    assert!(h.query_by_label(font_picker::NO_SINGLE_LINE_NAME).is_none());
    // Esc closes the picker and keeps the text selected.
    h.key_press(Key::Escape);
    h.run_plan();
    assert!(!egui::Popup::is_id_open(&h.ctx, font_picker::popup_id()));
    assert_eq!(in_panel(&h, section::NAME).len(), 1);
    // Opened again, it starts with an empty search.
    open_picker(&mut h);
    assert_eq!(listed(&h).len(), 5, "{:?}", listed(&h));
}

#[test]
fn the_picker_says_it_is_looking() {
    use flatcraft::ui::text_edit::LOOKING;
    let dir = tempfile::tempdir().unwrap();
    let s = text_session(&dir);
    make_text(&s, "Hello", 50.0, 40.0, json!({}));
    let (release, wait) = std::sync::mpsc::channel();
    s.lock().unwrap().set_fonts(FontLibrary::loading_until(
        vec![testing::fixture_font("IBMPlexSansHebrew-Regular.ttf")],
        wait,
    ));
    let (mut h, _) = rig(&dir, s.clone());
    settle(&mut h);
    open_picker(&mut h);
    assert!(h.query_by_label(LOOKING).is_some(), "{:?}", listed(&h));
    assert!(!listed(&h).iter().any(|f| f == HEBREW));
    release.send(()).unwrap();
    for _ in 0..400 {
        if listed(&h).iter().any(|f| f == HEBREW) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
        h.step();
    }
    assert!(listed(&h).iter().any(|f| f == HEBREW), "{:?}", listed(&h));
    assert!(h.query_by_label(LOOKING).is_none());
}

#[test]
fn picking_a_family_keeps_the_weight() {
    let dir = tempfile::tempdir().unwrap();
    let s = text_session(&dir);
    make_text(&s, "Hello", 50.0, 40.0, json!({}));
    assert_eq!(text_of(&s)["font"]["style"], "SemiBold");
    let (mut h, _) = rig(&dir, s.clone());
    settle(&mut h);
    let before = undo_len(&s);
    open_picker(&mut h);
    let row = h.get_by_label("IBM Plex Mono Var").rect().center();
    click_at(&mut h, row);
    settle(&mut h);
    assert_eq!(text_of(&s)["font"]["family"], "IBM Plex Mono Var");
    assert_eq!(text_of(&s)["font"]["style"], "SemiBold");
    assert_eq!(undo_len(&s), before + 1);
    assert!(!egui::Popup::is_id_open(&h.ctx, font_picker::popup_id()));
    // Bold, which IBM Plex Sans does not have: its nearest weight,
    // SemiBold, not Regular.
    run(
        &s,
        "object.set_text",
        json!({ "ids": [texts(&s)[0]["id"]], "font": { "postscript_name": "IBMPlexMonoVar-Bold" } }),
    );
    settle(&mut h);
    assert_eq!(text_of(&s)["font"]["style"], "Bold");
    open_picker(&mut h);
    let row = h.get_by_label("IBM Plex Sans").rect().center();
    click_at(&mut h, row);
    settle(&mut h);
    assert_eq!(text_of(&s)["font"]["family"], "IBM Plex Sans");
    assert_eq!(text_of(&s)["font"]["style"], "SemiBold");
}

#[test]
fn rows_are_rendered_only_in_view() {
    let dir = tempfile::tempdir().unwrap();
    let s = text_session(&dir);
    make_text(&s, "Hello", 50.0, 40.0, json!({}));
    let names: Vec<String> = (1..=40).map(|n| format!("Test Font {n:02}")).collect();
    s.lock().unwrap().set_fonts(FontLibrary::fixed_copies(
        testing::fixture_font("IBMPlexSansHebrew-Regular.ttf"),
        &names,
    ));
    let (mut h, _) = rig(&dir, s.clone());
    settle(&mut h);
    let before = font_picker::textures_made(&h.ctx);
    open_picker(&mut h);
    draw_rows(&mut h);
    let rows = listed(&h).len();
    assert!((8..20).contains(&rows), "{rows} rows in view");
    let made = font_picker::textures_made(&h.ctx) - before;
    assert!(made >= rows - 2, "{made} names drawn for {rows} rows");
    assert!(made <= rows + 2, "{made} names drawn for {rows} rows");
    // Drawn again: nothing new.
    draw_rows(&mut h);
    assert_eq!(font_picker::textures_made(&h.ctx) - before, made);
    // Closed: the names give their textures back.
    assert!(font_picker::names_kept(&h.ctx) >= rows - 2);
    h.key_press(Key::Escape);
    h.run_plan();
    assert_eq!(font_picker::names_kept(&h.ctx), 0);
}

// ------------------------------------------- layers, menus, dims, the handle limit

use flatcraft::ui::context_menu::{self, Item};
use flatcraft::ui::menu_model::{Cmd, MenuInput, MenuModel};
use flatcraft::ui::tools::Act;
use flatcraft_engine::text::{BROKE_TEXT, TEXT_NO_FILE, TEXT_NO_SHAPES};

/// The snapshot the window draws from now.
fn snap_of(h: &mut AppHarness) -> flatcraft::ui::prepare::Snapshot {
    let ctx = h.ctx.clone();
    flatcraft::ui::prepare::snapshot(app_mut(h), &ctx)
}

/// The menu bar as the window builds it now.
fn menu_bar(h: &mut AppHarness) -> MenuModel {
    let snap = snap_of(h);
    let a = app(h);
    MenuModel::build(&MenuInput {
        workspace: a.ui.workspace,
        snap: Some(&snap),
        prepare: &a.ui.prepare,
        can_undo: true,
        can_redo: false,
        text_focused: false,
        send_ready: false,
        selected_ready: false,
        file_ready: false,
        recent: &[],
        modal: false,
    })
}

fn image_count(h: &AppHarness, name: &str) -> usize {
    h.query_all_by_role(Role::Image)
        .filter(|n| n.accesskit_node().label().as_deref() == Some(name))
        .count()
}

#[test]
fn a_text_has_its_icon_and_its_words_as_name() {
    let dir = tempfile::tempdir().unwrap();
    let s = text_session(&dir);
    make_text(&s, "Happy birthday, dear friend", 20.0, 40.0, json!({}));
    let (mut h, _) = rig(&dir, s.clone());
    settle(&mut h);
    assert_eq!(texts(&s)[0]["name"], "Happy birthday, dear...");
    // The row in the layers list, left of the canvas.
    let left = app(&h).ui.prepare.canvas_rect.left();
    assert!(
        h.query_all_by_label("Happy birthday, dear...")
            .any(|n| n.rect().right() <= left)
    );
    assert_eq!(image_count(&h, "Text"), 1);
    assert_eq!(image_count(&h, "SVG"), 0);
}

#[test]
fn convert_to_paths_is_in_both_menus() {
    let dir = tempfile::tempdir().unwrap();
    let s = text_session(&dir);
    let text = make_text(&s, "Hello", 50.0, 40.0, json!({}));
    let square = import_square(&s);
    let (mut h, _) = rig(&dir, s.clone());
    select(&s, &[text]);
    settle(&mut h);
    // A right-click on its row in the layers list: listed after Break
    // apart, enabled.
    let left = app(&h).ui.prepare.canvas_rect.left();
    let p = h
        .query_all_by_label("Hello")
        .find(|n| n.rect().right() <= left)
        .expect("the layers row")
        .rect()
        .center();
    h.hover_at(p);
    h.run_plan();
    for pressed in [true, false] {
        h.event(Event::PointerButton {
            pos: p,
            button: egui::PointerButton::Secondary,
            pressed,
            modifiers: Modifiers::NONE,
        });
    }
    h.run_plan();
    h.run_plan();
    let snap = snap_of(&mut h);
    let st = &app(&h).ui.prepare;
    let groups = context_menu::items(&snap, st, &[text]);
    let first = &groups[0];
    let at = first.iter().position(|i| *i == Item::BreakApart).unwrap();
    assert_eq!(first.get(at + 1), Some(&Item::SplitByColour));
    assert_eq!(first.get(at + 2), Some(&Item::ConvertToPaths));
    assert_eq!(Item::ConvertToPaths.why(&snap, st, &[text]), None);
    assert_eq!(Item::ConvertToPaths.label(), section::CONVERT);
    assert_eq!(Item::ConvertToPaths.description(), tools::CONVERT_CARD);
    let menu = h.get_by_role(Role::Menu);
    let item = menu.get_by_label(section::CONVERT);
    assert!(!item.accesskit_node().is_disabled());
    item.click();
    settle(&mut h);
    assert!(texts(&s).is_empty(), "converted from the context menu");
    // Undo brings the text back; the Object menu converts it too.
    run(&s, "edit.undo", json!({}));
    select(&s, &[text]);
    settle(&mut h);
    let leaf = |m: &MenuModel| {
        m.leaves()
            .into_iter()
            .find(|l| l.cmd == Cmd::Tool("convert_to_paths"))
            .cloned()
            .expect("Convert to paths in the Object menu")
    };
    let m = menu_bar(&mut h);
    assert!(leaf(&m).enabled);
    assert_eq!(leaf(&m).title, section::CONVERT);
    // A square alone: listed, dimmed, and the card says why.
    select(&s, &[square]);
    settle(&mut h);
    let m = menu_bar(&mut h);
    assert!(!leaf(&m).enabled);
    let snap = snap_of(&mut h);
    let st = &app(&h).ui.prepare;
    let all: Vec<Item> = context_menu::items(&snap, st, &[square])
        .into_iter()
        .flatten()
        .collect();
    assert!(all.contains(&Item::ConvertToPaths));
    assert_eq!(
        Item::ConvertToPaths.why(&snap, st, &[square]),
        Some(tools::SELECT_A_TEXT)
    );
    // With a text among them the drawings are passed by.
    assert_eq!(Item::ConvertToPaths.why(&snap, st, &[square, text]), None);
    // The ribbon row: in Edit, after Break apart, small, not pinned.
    let row = tools::by_id("convert_to_paths").unwrap();
    assert_eq!(row.act, Act::ConvertToPaths);
    assert_eq!(row.group, GroupId::Edit);
    assert_eq!(row.style, Style::Small);
    assert_eq!(row.command(), Some("object.text_to_paths"));
    assert!(
        !flatcraft_engine::prefs::default_ribbon_pins().contains(&"convert_to_paths".to_string())
    );
}

#[test]
fn convert_to_paths_waits_inside_an_auto_copy_group() {
    let dir = tempfile::tempdir().unwrap();
    let s = text_session(&dir);
    let text = make_text(&s, "Hi", 20.0, 30.0, json!({}));
    let made = run(
        &s,
        "group.auto_copy",
        json!({ "id": text, "frame": { "x": 0.0, "y": 0.0, "w": 200.0, "h": 100.0 }, "count": 3 }),
    );
    let (mut h, _) = rig(&dir, s.clone());
    select(&s, &[text]);
    settle(&mut h);
    let snap = snap_of(&mut h);
    assert_eq!(
        tools::by_act(Act::ConvertToPaths).blocked_for(&snap, &[text]),
        Some(flatcraft_engine::auto_group::copies::LINKS_STAY),
        "{made}"
    );
    // The Text section's button says the same.
    assert!(panel_disabled(&mut h, section::CONVERT));
}

#[test]
fn edit_shapes_and_reload_are_dimmed_for_text() {
    let dir = tempfile::tempdir().unwrap();
    let s = text_session(&dir);
    let text = make_text(&s, "Hello", 50.0, 40.0, json!({}));
    let (mut h, _) = rig(&dir, s.clone());
    select(&s, &[text]);
    settle(&mut h);
    let snap = snap_of(&mut h);
    assert_eq!(
        flatcraft::ui::inside::can_enter(&snap, &[text]),
        Err(TEXT_NO_SHAPES)
    );
    assert_eq!(
        tools::by_act(Act::EditShapes).blocked_for(&snap, &[text]),
        Some(TEXT_NO_SHAPES)
    );
    assert_eq!(
        tools::by_act(Act::Reload).blocked_for(&snap, &[text]),
        Some(TEXT_NO_FILE)
    );
    let st = &app(&h).ui.prepare;
    use flatcraft::ui::inspector::object::item_why;
    for item in [Item::Reload, Item::Reconnect, Item::TraceAgain] {
        assert_eq!(
            item_why(item, &snap, st, &[text]),
            Some(TEXT_NO_FILE),
            "{item:?}"
        );
    }
    // Enter does not go inside a text: it types in it, at the end.
    press(&mut h, Modifiers::NONE, Key::Enter);
    settle(&mut h);
    assert!(app(&h).ui.prepare.inside.is_none());
    let t = typing(&h).expect("Enter starts typing");
    assert_eq!(t.id, Some(text));
    assert_eq!(t.caret, "Hello".len());
    letter(&mut h, 'x');
    press(&mut h, Modifiers::NONE, Key::Escape);
    settle(&mut h);
    assert_eq!(text_of(&s)["text"], "Hellox");
}

#[test]
fn enter_on_a_text_with_a_missing_font_gives_the_toast() {
    let dir = tempfile::tempdir().unwrap();
    let s = text_session(&dir);
    let text = make_text(
        &s,
        "Hello",
        50.0,
        40.0,
        json!({ "font": { "postscript_name": "IBMPlexMonoVar-Bold" } }),
    );
    // The fonts of the session lose the text's font.
    s.lock().unwrap().set_fonts(FontLibrary::shipped());
    let (mut h, _) = rig(&dir, s.clone());
    select(&s, &[text]);
    settle(&mut h);
    press(&mut h, Modifiers::NONE, Key::Enter);
    settle(&mut h);
    assert!(typing(&h).is_none());
    assert!(app(&h).ui.prepare.inside.is_none());
    let all = toasts(&h);
    assert!(
        all.iter()
            .any(|t| t.contains("is not installed on this computer")),
        "{all:?}"
    );
}

#[test]
fn break_apart_says_the_text_became_shapes() {
    let dir = tempfile::tempdir().unwrap();
    let s = text_session(&dir);
    let text = make_text(&s, "Hi", 50.0, 40.0, json!({}));
    let (mut h, _) = rig(&dir, s.clone());
    select(&s, &[text]);
    settle(&mut h);
    let snap = snap_of(&mut h);
    let st = &mut app_mut(&mut h).ui.prepare;
    let mut actions = Vec::new();
    assert!(context_menu::run_item(
        Item::BreakApart,
        &snap,
        st,
        &[text],
        &mut actions
    ));
    let ctx = h.ctx.clone();
    app_mut(&mut h).apply(&ctx, actions);
    settle(&mut h);
    assert!(texts(&s).is_empty());
    let all = toasts(&h);
    assert!(all.iter().any(|t| t.starts_with(BROKE_TEXT)), "{all:?}");
}

/// Drags the bottom-right handle of the selected `id` to `factor` times
/// its box, keeping the shape.
fn corner_drag(h: &mut AppHarness, s: &SharedSession, id: u64, factor: f64) {
    app_mut(h).ui.prepare.fields.keep_aspect = true;
    let b = bounds(s, id);
    let f = |k: &str| b[k].as_f64().unwrap();
    let (x0, y0, x1, y1) = (f("x0"), f("y0"), f("x1"), f("y1"));
    let v = known_view(h, kurbo::Point::new((x0 + x1) / 2.0, (y0 + y1) / 2.0));
    let from = v.mm_to_screen(kurbo::Point::new(x1, y1));
    let to = v.mm_to_screen(kurbo::Point::new(
        x0 + factor * (x1 - x0),
        y0 + factor * (y1 - y0),
    ));
    drag(h, from, to);
    settle(h);
}

/// Drags handle `handle` (0..4 corners, 4..8 sides: top, right,
/// bottom, left) of the selection box to `factor` times its size about
/// the opposite side or corner, keeping the shape.
fn handle_drag(h: &mut AppHarness, handle: usize, factor: f64, px_per_mm: f32) {
    app_mut(h).ui.prepare.fields.keep_aspect = true;
    let snap = snap_of(h);
    let b = flatcraft::ui::canvas::selection_box(&snap).unwrap();
    let c = b.center();
    let grip = [
        (b.x0, b.y0),
        (b.x1, b.y0),
        (b.x1, b.y1),
        (b.x0, b.y1),
        (c.x, b.y0),
        (b.x1, c.y),
        (c.x, b.y1),
        (b.x0, c.y),
    ][handle];
    let fixed = [
        (b.x1, b.y1),
        (b.x0, b.y1),
        (b.x0, b.y0),
        (b.x1, b.y0),
        (c.x, b.y1),
        (b.x0, c.y),
        (c.x, b.y0),
        (b.x1, c.y),
    ][handle];
    // Zoomed in, so the side handles show on a small text.
    let rect = app(h).ui.prepare.canvas_rect;
    let v = CanvasView {
        offset: rect.center().to_vec2() - egui::vec2(c.x as f32, c.y as f32) * px_per_mm,
        px_per_mm,
    };
    let p = &mut app_mut(h).ui.prepare;
    p.view = v;
    p.fit_pending = false;
    h.run_plan();
    let at = |x: f64, y: f64| v.mm_to_screen(kurbo::Point::new(x, y));
    let from = at(grip.0, grip.1);
    let to = at(
        fixed.0 + factor * (grip.0 - fixed.0),
        fixed.1 + factor * (grip.1 - fixed.1),
    );
    drag(h, from, to);
    settle(h);
}

#[test]
fn the_limits_cover_every_text_and_nothing_else() {
    let dir = tempfile::tempdir().unwrap();
    let s = text_session(&dir);
    let small = make_text(&s, "a", 20.0, 40.0, json!({ "size_mm": 2.0 }));
    let big = make_text(&s, "b", 20.0, 450.0, json!({ "size_mm": 400.0 }));
    let square = import_square(&s);
    let (mut h, _) = rig(&dir, s.clone());
    settle(&mut h);
    let snap = snap_of(&mut h);
    let limits = |ids: &[u64]| flatcraft::ui::canvas::text_limits(&snap, ids);
    let (lo, hi) = limits(&[small, big, square]).unwrap();
    assert!(
        (lo - 0.5).abs() < 1e-12 && (hi - 1.25).abs() < 1e-12,
        "{lo} {hi}"
    );
    assert_eq!(limits(&[square]), None);
}

#[test]
fn a_side_handle_stops_at_the_floor() {
    let dir = tempfile::tempdir().unwrap();
    let s = text_session(&dir);
    let text = make_text(&s, "Hi", 50.0, 40.0, json!({}));
    let (mut h, _) = rig(&dir, s.clone());
    select(&s, &[text]);
    settle(&mut h);
    let before = undo_len(&s);
    // The right side, in to a twentieth: stops at 1 mm.
    handle_drag(&mut h, 5, 1.0 / 20.0, 8.0);
    assert_eq!(undo_len(&s), before + 1);
    assert_eq!(text_of(&s)["size_mm"], 1.0);
    // At the floor a drag further in sends nothing.
    handle_drag(&mut h, 5, 0.5, 8.0);
    assert_eq!(undo_len(&s), before + 1);
    assert_eq!(text_of(&s)["size_mm"], 1.0);
}

#[test]
fn a_handle_drag_with_an_outline_stops_at_the_text_limits() {
    let dir = tempfile::tempdir().unwrap();
    let s = text_session(&dir);
    let text = make_text(&s, "Hi", 50.0, 40.0, json!({}));
    let outline = run(
        &s,
        "object.offset",
        json!({ "ids": [text], "distance_mm": 3.0 }),
    )["created"][0]
        .as_u64()
        .unwrap();
    let (mut h, _) = rig(&dir, s.clone());
    // With the outline selected there are no scale handles: its margin
    // would change the factor the text gets.
    select(&s, &[text, outline]);
    settle(&mut h);
    let snap = snap_of(&mut h);
    assert_eq!(
        flatcraft::ui::canvas::grips(&snap),
        flatcraft::ui::canvas::Grips::RotateOnly
    );
    // The text alone: its own box, the outline follows.
    select(&s, &[text]);
    settle(&mut h);
    let before = undo_len(&s);
    handle_drag(&mut h, 2, 1.0 / 20.0, 2.0);
    assert_eq!(undo_len(&s), before + 1);
    assert_eq!(text_of(&s)["size_mm"], 1.0);
    run(&s, "edit.undo", json!({}));
    select(&s, &[text]);
    settle(&mut h);
    handle_drag(&mut h, 2, 60.0, 2.0);
    assert_eq!(undo_len(&s), before + 1);
    assert_eq!(text_of(&s)["size_mm"], 500.0);
}

#[test]
fn a_handle_drag_stops_at_the_size_limits() {
    let dir = tempfile::tempdir().unwrap();
    let s = text_session(&dir);
    let text = make_text(&s, "Hi", 50.0, 40.0, json!({}));
    let (mut h, _) = rig(&dir, s.clone());
    select(&s, &[text]);
    settle(&mut h);
    let before = undo_len(&s);
    corner_drag(&mut h, &s, text, 1.0 / 20.0);
    assert_eq!(undo_len(&s), before + 1, "one object.scale");
    assert_eq!(text_of(&s)["size_mm"], 1.0);
    run(&s, "edit.undo", json!({}));
    select(&s, &[text]);
    settle(&mut h);
    assert_eq!(text_of(&s)["size_mm"], 10.0);
    corner_drag(&mut h, &s, text, 60.0);
    assert_eq!(undo_len(&s), before + 1, "one object.scale");
    assert_eq!(text_of(&s)["size_mm"], 500.0);
}
