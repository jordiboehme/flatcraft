//! Text in the window: the Create group, the Text tool and typing on the
//! canvas.

mod common;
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
    to_prepare(&mut h);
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
    assert_eq!(ids, ["text", "test_pattern"]);
    let pins = flatcraft_engine::prefs::default_ribbon_pins();
    for t in GroupId::Create.tools() {
        assert_eq!(t.style, Style::Big, "{}", t.id);
        assert!(pins.iter().any(|p| p == t.id), "{} is pinned", t.id);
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
    // At 1440 pt the whole Layout tab, Create included, shows in full.
    let dir = tempfile::tempdir().unwrap();
    let s = text_session(&dir);
    let a = import_square(&s);
    select(&s, &[a]);
    let mut h = harness_sized(&dir, s, [1440.0, 900.0], 8, |app| app);
    to_prepare(&mut h);
    h.run_plan();
    assert_eq!(
        flatcraft::ui::collapse::level(&h.ctx, flatcraft::ui::ribbon::bar_id()),
        Some(flatcraft::ui::collapse::Level::Full)
    );
    for name in ["Text", "Test pattern"] {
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
    }
}
