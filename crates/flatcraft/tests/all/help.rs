//! The Help menu, the Shortcuts page it opens and the shortcut table.

use crate::common;
use common::RunPlan;

use common::{AppHarness, app, app_mut, harness, import_square, session, to_layout};
use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::kittest::Queryable as _;
use flatcraft::ui::help::{self, HelpItem, SHORTCUTS};
use flatcraft::ui::prepare::SelectTool;
use flatcraft::ui::{Action, about};

/// Opens the Help popup, clicks an item and returns what the click asked of
/// the platform (see `common::capture`).
fn pick(h: &mut AppHarness, item: HelpItem) -> common::Captured {
    h.get_by_role_and_label(Role::Button, "Help").click();
    h.run_plan();
    common::capture(h, |h| {
        h.get_by_label(item.label()).click();
        h.step();
    })
}

#[test]
fn the_help_menu_lists_its_items() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = harness(&dir, session(&dir), false);
    h.get_by_role_and_label(Role::Button, "Help").click();
    h.run_plan();
    for item in HelpItem::ALL {
        h.get_by_label(item.label());
    }
}

#[test]
fn user_guide_opens_the_readme() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = harness(&dir, session(&dir), false);
    let got = pick(&mut h, HelpItem::UserGuide);
    assert_eq!(
        got.urls(),
        vec!["https://github.com/jordiboehme/flatcraft#readme".to_string()]
    );
}

#[test]
fn ask_for_your_plotter_opens_the_plotter_form() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = harness(&dir, session(&dir), false);
    let got = pick(&mut h, HelpItem::AskPlotter);
    assert_eq!(
        got.urls(),
        vec![
            "https://github.com/jordiboehme/flatcraft/issues/new?template=plotter_support.yml"
                .to_string()
        ]
    );
}

#[test]
fn report_a_problem_fills_in_version_build_and_system() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = harness(&dir, session(&dir), false);
    let urls = pick(&mut h, HelpItem::ReportProblem).urls();
    assert_eq!(urls.len(), 1, "{urls:?}");
    let url = &urls[0];
    assert!(
        url.starts_with(
            "https://github.com/jordiboehme/flatcraft/issues/new?template=bug_report.yml&"
        ),
        "{url}"
    );
    let version = env!("CARGO_PKG_VERSION");
    assert!(
        url.contains(&format!("version={version}%20%28{}%29", about::BUILD)),
        "{url}"
    );
    assert!(
        url.contains(&format!("system={}", help::encode(&help::system()))),
        "{url}"
    );
    // The ids are the form's own field ids.
    let form = include_str!("../../../../.github/ISSUE_TEMPLATE/bug_report.yml");
    assert!(form.contains("id: version") && form.contains("id: system"));
    assert!(HelpItem::ReportProblem.hint().contains("debug report"));
    assert!(
        HelpItem::ReportProblem
            .hint()
            .contains("the Prepare bar or the Jobs bar"),
        "where the Debug panel is"
    );
}

#[test]
fn the_bug_form_asks_for_the_debug_report() {
    let form = include_str!("../../../../.github/ISSUE_TEMPLATE/bug_report.yml");
    assert!(form.contains("id: debug_report") && form.contains("Save debug report"));
    assert!(form.contains("id: version") && form.contains("id: system"));
}

#[test]
fn the_plotter_form_links_the_support_guide() {
    let form = include_str!("../../../../.github/ISSUE_TEMPLATE/plotter_support.yml");
    assert!(form.contains("docs/plotter-support.md") && form.contains("id: usb"));
    assert!(form.contains("id: model"));
    let guide = include_str!("../../../../docs/plotter-support.md");
    for must in [
        "system_profiler",
        "lsusb",
        "Hardware Ids",
        "USBPcap",
        "print to file",
        "Save debug report",
    ] {
        assert!(guide.contains(must), "{must}");
    }
    assert!(!guide.contains('\u{2014}') && !form.contains('\u{2014}'));
}

#[test]
fn about_item_opens_the_dialog_on_every_platform() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = harness(&dir, session(&dir), false);
    let got = pick(&mut h, HelpItem::About);
    h.run_plan();
    assert!(app(&h).ui.about.open);
    assert!(got.urls().is_empty());
}

/// Help > Keyboard shortcuts opens the Shortcuts page of Settings; there is
/// no sheet of its own any more.
#[test]
fn shortcuts_item_opens_the_settings_page() {
    use flatcraft::ui::settings_window::Page;
    let dir = tempfile::tempdir().unwrap();
    let mut h = harness(&dir, session(&dir), false);
    pick(&mut h, HelpItem::Shortcuts);
    h.run_plan();
    assert!(app(&h).ui.show_settings);
    assert_eq!(app(&h).ui.settings.page, Page::Shortcuts);
    let cmd = if cfg!(target_os = "macos") {
        "Cmd"
    } else {
        "Ctrl"
    };
    h.get_by_label(&format!("{cmd}+Shift+S"));
    h.get_by_label("Save As");
    // Another page last time: the item still opens Shortcuts.
    app_mut(&mut h).ui.show_settings = false;
    app_mut(&mut h).ui.settings.page = Page::Appearance;
    h.run_plan();
    pick(&mut h, HelpItem::Shortcuts);
    h.run_plan();
    assert!(app(&h).ui.show_settings);
    assert_eq!(app(&h).ui.settings.page, Page::Shortcuts);
}

/// Opens the Shortcuts page as the Help menu does.
fn open_shortcuts(h: &mut AppHarness) {
    let ctx = h.ctx.clone();
    app_mut(h).apply(&ctx, vec![Action::ShowShortcuts]);
    h.run_plan();
}

#[test]
fn escape_closes_the_shortcuts_page() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = harness(&dir, session(&dir), false);
    open_shortcuts(&mut h);
    assert!(app(&h).ui.show_settings);
    h.key_press(Key::Escape);
    h.run_plan();
    assert!(!app(&h).ui.show_settings);
}

#[test]
fn the_menu_waits_while_the_shortcuts_page_is_open() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = harness(&dir, session(&dir), false);
    let all = || HelpItem::ALL.map(HelpItem::action).to_vec();
    assert_eq!(app(&h).menu_gate(all()), all());
    open_shortcuts(&mut h);
    assert_eq!(app(&h).menu_gate(all()), Vec::<Action>::new());
}

#[test]
fn the_shortcuts_page_shows_the_platform_modifier() {
    let save = SHORTCUTS.iter().find(|s| s.what == "Save").unwrap();
    let want = if cfg!(target_os = "macos") {
        "Cmd+S"
    } else {
        "Ctrl+S"
    };
    assert_eq!(save.keys(), want);
}

/// Every global shortcut in the table has a handler: pressing it makes the
/// key handler produce its action. (On macOS the menu bar owns some of
/// them, and some rows exist only there, so those are skipped.)
#[test]
fn every_global_shortcut_has_a_handler() {
    for s in &SHORTCUTS {
        let Some(run) = s.run else { continue };
        if !s.here() || (s.menu_on_macos && cfg!(target_os = "macos")) {
            continue;
        }
        let ctx = egui::Context::default();
        let mut actions = Vec::new();
        let input = egui::RawInput {
            events: vec![egui::Event::Key {
                key: s.key().expect("a global row has a key"),
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: s.modifiers,
            }],
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, |ui| help::run_shortcuts(ui, 7, &mut actions));
        out.textures_delta.clear();
        assert_eq!(actions, vec![run(7)], "{} {}", s.keys(), s.what);
    }
}

/// Every Prepare key in the table does what the Shortcuts page says.
#[test]
fn every_prepare_key_does_what_the_shortcuts_page_says() {
    // The keys while typing a text are checked in tests/all/text.rs.
    for s in SHORTCUTS
        .iter()
        .filter(|s| s.prepare.is_some_and(|p| p != help::PrepareKey::Typing))
    {
        let dir = tempfile::tempdir().unwrap();
        let sess = session(&dir);
        let id = import_square(&sess);
        import_square(&sess);
        let select = |ids: Vec<u64>| {
            sess.lock()
                .unwrap()
                .execute(
                    "object.select",
                    serde_json::json!({ "ids": ids }),
                    flatcraft_engine::session::Origin::User,
                )
                .unwrap();
        };
        let selection = || sess.lock().unwrap().doc().selection.len();
        let objects = || sess.lock().unwrap().doc().document.objects.len();
        select(vec![id]);
        let picker = common::FakePicker::default();
        let p = picker.clone();
        let mut h = common::harness_with(&dir, sess.clone(), move |app| app.with_file_picker(p));
        to_layout(&mut h);
        let undo_before = common::undo_len(&sess);
        let who = format!("{} {}", s.keys(), s.what);
        // A double-click on an object goes inside it.
        if s.trigger == help::Trigger::DoubleClick {
            common::settle(&mut h);
            let r = common::prepare::screen_bounds(&h, &sess, id);
            // Two clicks 20 ms apart by the input clock, so egui sees a
            // double-click whatever the step time.
            let p = r.center();
            h.event(egui::Event::PointerMoved(p));
            h.run_plan();
            let mut t = h.ctx.input(|i| i.time) + 2.0;
            for _ in 0..2 {
                for pressed in [true, false] {
                    t += 0.02;
                    h.input_mut().time = Some(t);
                    h.event(egui::Event::PointerButton {
                        pos: p,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: Modifiers::NONE,
                    });
                    h.step();
                }
            }
            h.run_plan();
            assert!(app(&h).ui.prepare.inside.is_some(), "{who}");
            continue;
        }
        // Held while dragging a handle; see `tests/all/position_size.rs`.
        let Some(key) = s.key() else { continue };
        // A row of another system has no handler here.
        if !s.here() {
            continue;
        }
        // A paste needs something on the clipboard.
        if matches!(
            s.prepare,
            Some(help::PrepareKey::Paste | help::PrepareKey::PasteInPlace)
        ) {
            sess.lock()
                .unwrap()
                .execute(
                    "object.copy",
                    serde_json::json!({ "ids": [id] }),
                    flatcraft_engine::session::Origin::User,
                )
                .unwrap();
        }
        h.key_press_modifiers(s.modifiers, key);
        h.run_plan();
        let clipboard = || sess.lock().unwrap().clipboard_info().map(|c| c.count);
        match key {
            Key::X => {
                assert_eq!(objects(), 1, "{who}");
                assert_eq!(clipboard(), Some(1), "{who}");
            }
            Key::C => assert_eq!(clipboard(), Some(1), "{who}"),
            // Windows: Shift+Insert pastes, Ctrl+Insert copies.
            Key::Insert if s.modifiers.shift => assert_eq!(objects(), 3, "{who}"),
            Key::Insert => assert_eq!(clipboard(), Some(1), "{who}"),
            // Windows: Shift+Delete cuts.
            Key::Delete if s.modifiers.shift => {
                assert_eq!(objects(), 1, "{who}");
                assert_eq!(clipboard(), Some(1), "{who}");
            }
            Key::V if s.modifiers.command => assert_eq!(objects(), 3, "{who}"),
            Key::A => assert_eq!(selection(), 2, "{who}"),
            Key::D => assert_eq!(objects(), 3, "{who}"),
            Key::I => assert_eq!(picker.requests.lock().unwrap().len(), 1, "{who}"),
            // Held while dragging; see `space_drag_pans_the_canvas`.
            Key::Space => continue,
            Key::ArrowLeft | Key::ArrowRight | Key::ArrowUp | Key::ArrowDown => {
                assert!(common::undo_len(&sess) > undo_before, "{who}")
            }
            Key::Delete | Key::Backspace => assert_eq!(objects(), 1, "{who}"),
            Key::Escape => assert_eq!(selection(), 0, "{who}"),
            // Inside the one selected object, nothing picked.
            Key::Enter => assert!(app(&h).ui.prepare.inside.is_some(), "{who}"),
            Key::L => assert_eq!(app(&h).ui.prepare.select_tool, SelectTool::Lasso, "{who}"),
            Key::T => assert!(app(&h).ui.prepare.text_tool, "{who}"),
            Key::B => assert!(app(&h).ui.prepare.bridge_tool.is_some(), "{who}"),
            // A shape tool starts, of the shape of its key.
            Key::N | Key::R | Key::E | Key::P | Key::S | Key::H => {
                let Some(help::PrepareKey::ShapeTool(kind)) = s.prepare else {
                    panic!("{who}")
                };
                let tool = app(&h).ui.prepare.shape_tool.clone();
                assert_eq!(tool.map(|t| t.kind), Some(kind), "{who}");
            }
            // From the Lasso tool back to Select.
            Key::V => {
                app_mut(&mut h).ui.prepare.select_tool = SelectTool::Lasso;
                h.key_press_modifiers(s.modifiers, key);
                h.run_plan();
                assert_eq!(app(&h).ui.prepare.select_tool, SelectTool::Select, "{who}")
            }
            // One object: nothing to group or ungroup, nothing changes
            // (tests/all/groups.rs presses them on a real group).
            Key::G => assert_eq!(common::undo_len(&sess), undo_before, "{who}"),
            // The selected object is the one at the back: front and
            // forward move it (one step), back and backward change nothing.
            Key::CloseBracket => assert_eq!(common::undo_len(&sess), undo_before + 1, "{who}"),
            Key::OpenBracket => assert_eq!(common::undo_len(&sess), undo_before, "{who}"),
            // One step: Alt+0 shows all steps at full strength (a view
            // state), Alt+1 to 9 change nothing (tests/all/steps_list.rs
            // presses them with two steps).
            Key::Num0 => assert!(app(&h).ui.prepare.all_steps_shown, "{who}"),
            Key::Num1
            | Key::Num2
            | Key::Num3
            | Key::Num4
            | Key::Num5
            | Key::Num6
            | Key::Num7
            | Key::Num8
            | Key::Num9 => {
                assert_eq!(common::undo_len(&sess), undo_before, "{who}");
                assert_eq!(selection(), 1, "{who}");
            }
            other => panic!("no check for {other:?}"),
        }
    }
}

#[test]
fn no_em_dash_in_the_help_texts() {
    for item in HelpItem::ALL {
        assert!(!item.label().contains('\u{2014}'));
    }
    for s in &SHORTCUTS {
        assert!(!s.what.contains('\u{2014}'));
    }
    let _ = Modifiers::NONE;
}

/// Global, Prepare and Cut rows are told apart by exactly one of the
/// three fields.
#[test]
fn every_row_is_global_prepare_or_cut() {
    for s in &SHORTCUTS {
        let kinds = [s.run.is_some(), s.prepare.is_some(), s.cut.is_some()];
        assert_eq!(kinds.iter().filter(|k| **k).count(), 1, "{}", s.what);
    }
}

/// The Shortcuts page lists Esc for leaving the simulation view, and that row is
/// the key the Cut workspace handles.
#[test]
fn the_shortcuts_page_lists_esc_back_to_the_job() {
    use flatcraft::ui::help::CutKey;
    let row = SHORTCUTS
        .iter()
        .find(|s| s.cut == Some(CutKey::BackToJob))
        .unwrap();
    assert_eq!(row.key(), Some(Key::Escape));
    assert_eq!(row.what, "In Prepare: back to the job from the simulation");
}

/// The table has a row for each arrow key, and they are the nudge keys.
#[test]
fn the_nudge_rows_are_the_four_arrows() {
    let keys: Vec<Key> = SHORTCUTS
        .iter()
        .filter(|s| s.prepare == Some(help::PrepareKey::Nudge))
        .filter_map(|s| s.key())
        .collect();
    assert_eq!(
        keys,
        [
            Key::ArrowLeft,
            Key::ArrowRight,
            Key::ArrowUp,
            Key::ArrowDown
        ]
    );
    assert!(keys.iter().all(|k| help::is_nudge_key(*k)));
    assert!(!help::is_nudge_key(Key::A));
}

#[test]
fn the_delete_hint_names_the_key_of_the_platform() {
    let hint = help::hint(help::PrepareKey::Delete);
    if cfg!(target_os = "macos") {
        // The bundled font has no delete-key glyph, so it is spelled out.
        assert_eq!(hint, "Backspace");
    } else {
        assert_eq!(hint, "Del");
    }
}

#[test]
fn the_shortcuts_page_lists_the_space_drag_pan_and_settings() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = harness(&dir, session(&dir), false);
    open_shortcuts(&mut h);
    h.get_by_label("Space");
    h.get_by_label("Pan the canvas (hold it and drag, or drag with the middle button)");
    h.get_by_label("Settings...");
    assert_eq!(help::pan_key(), Key::Space);
}

/// Holding the pan key and dragging moves the view, not the object.
#[test]
fn space_drag_pans_the_canvas() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let mut h = harness(&dir, s, false);
    to_layout(&mut h);
    let before = app(&h).ui.prepare.view;
    let from = app(&h).ui.prepare.canvas_rect.center();
    h.hover_at(from);
    h.run_plan();
    h.event(egui::Event::Key {
        key: help::pan_key(),
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Modifiers::NONE,
    });
    h.run_plan();
    h.drag_at(from);
    h.run_plan();
    for t in [0.5, 1.0] {
        h.hover_at(from + egui::vec2(60.0, 20.0) * t);
        h.run_plan();
    }
    h.drop_at(from + egui::vec2(60.0, 20.0));
    h.run_plan();
    let moved = app(&h).ui.prepare.view.offset - before.offset;
    assert!(
        (moved.x - 60.0).abs() < 1.0 && (moved.y - 20.0).abs() < 1.0,
        "{moved:?}"
    );
}

/// The drag modifiers (Shift, Option or Alt, Cmd or Ctrl, and the rotate
/// zone) are rows of the table, and the canvas asks the table for them.
#[test]
fn the_shortcuts_page_lists_the_handle_modifiers() {
    use help::Os;
    use help::PrepareKey::{
        DrawFromCentre, DrawRegular, FlipKeepAspect, Lasso, RotateOnCorner, RotateZone,
        ScaleFromCentre, SelectBox, SnapAngle, SuspendSnap, ToggleInSelection,
    };
    let drags: Vec<_> = SHORTCUTS.iter().filter(|s| s.is_drag()).collect();
    assert_eq!(drags.len(), 11);
    let (option, cmd, suspend_keys) = if cfg!(target_os = "macos") {
        ("Option+drag", "Cmd+drag", "Control+drag")
    } else {
        ("Alt+drag", "Ctrl+drag", "Ctrl+drag")
    };
    let keys: Vec<String> = drags.iter().map(|s| s.keys()).collect();
    assert_eq!(
        keys,
        [
            "drag",
            "Shift+drag",
            option,
            cmd,
            "Shift+drag",
            suspend_keys,
            "drag",
            option,
            "Shift+drag",
            "Shift+drag",
            option
        ]
        .map(String::from)
    );
    // The rows hold the modifiers of this system's table.
    for s in &drags {
        let action = s.prepare.unwrap();
        assert_eq!(
            s.modifiers,
            help::drag_modifiers(Os::CURRENT, action),
            "{}",
            s.what
        );
    }
    assert!(help::held(Modifiers::SHIFT, FlipKeepAspect));
    assert!(!help::held(Modifiers::NONE, FlipKeepAspect));
    assert!(!help::held(Modifiers::SHIFT, ScaleFromCentre));
    assert!(help::held(Modifiers::ALT, ScaleFromCentre));
    assert!(help::held(Modifiers::SHIFT, SnapAngle));
    let suspend = help::drag_modifiers(Os::CURRENT, SuspendSnap);
    assert!(help::held(suspend, SuspendSnap));
    assert!(!help::held(Modifiers::SHIFT, SuspendSnap));
    let rotate = help::drag_modifiers(Os::CURRENT, RotateOnCorner);
    assert!(help::held(rotate, RotateOnCorner));
    assert!(!help::held(Modifiers::ALT, RotateOnCorner));
    // The rotate zone and the box need no key: they are never "held".
    assert!(!help::held(Modifiers::NONE, RotateZone));
    assert!(!help::held(Modifiers::NONE, SelectBox));
    assert!(help::held(Modifiers::ALT, Lasso));
    assert!(!help::held(Modifiers::SHIFT, Lasso));
    assert!(help::held(Modifiers::SHIFT, ToggleInSelection));
    assert!(help::held(Modifiers::SHIFT, DrawRegular));
    assert!(!help::held(Modifiers::ALT, DrawRegular));
    assert!(help::held(Modifiers::ALT, DrawFromCentre));
    assert!(!help::held(Modifiers::SHIFT, DrawFromCentre));
    // A drag row is never taken for a key press.
    assert!(drags.iter().all(|s| s.run.is_none()));
    let dir = tempfile::tempdir().unwrap();
    let mut h = harness(&dir, session(&dir), false);
    open_shortcuts(&mut h);
    assert_eq!(h.get_all_by_label("Shift+drag").count(), 4);
    assert_eq!(h.get_all_by_label("drag").count(), 2);
    assert_eq!(h.get_all_by_label(option).count(), 3);
    h.get_by_label("Drag on the empty mat: select what lies fully inside the box");
    h.get_by_label(
        "While clicking, or drawing a box or lasso: flip objects in or out of the selection",
    );
    // Cmd (Ctrl) rotates on a corner; Control (Ctrl) suspends snapping.
    if cfg!(target_os = "macos") {
        assert_eq!(h.get_all_by_label(cmd).count(), 1);
        assert_eq!(h.get_all_by_label(suspend_keys).count(), 1);
    } else {
        assert_eq!(h.get_all_by_label(cmd).count(), 2);
    }
    h.get_by_label("While moving, resizing or drawing a shape or a frame: hold to place freely, without snapping");
    h.get_by_label("While dragging a handle: scale from the centre");
    h.get_by_label("Drag just outside a corner of the selection: rotate it");
    h.get_by_label("While dragging a corner handle: rotate instead of resize");
    h.get_by_label("While rotating: turn in 15 degree steps");
}

/// One table per system names the drag modifiers. The tests read all
/// three, whatever system runs them.
#[test]
fn each_system_has_its_own_drag_modifiers() {
    use help::Os;
    use help::PrepareKey::{
        FlipKeepAspect, RotateOnCorner, RotateZone, ScaleFromCentre, SnapAngle, SuspendSnap,
    };
    let name = |os, k| help::modifier_names(help::drag_modifiers(os, k), os);
    assert_eq!(name(Os::MacOs, RotateOnCorner), "Cmd");
    assert_eq!(name(Os::Windows, RotateOnCorner), "Ctrl");
    assert_eq!(name(Os::Linux, RotateOnCorner), "Ctrl");
    assert_eq!(name(Os::MacOs, SuspendSnap), "Control");
    assert_eq!(name(Os::Windows, SuspendSnap), "Ctrl");
    assert_eq!(name(Os::Linux, SuspendSnap), "Ctrl");
    assert_eq!(name(Os::MacOs, ScaleFromCentre), "Option");
    assert_eq!(name(Os::Windows, ScaleFromCentre), "Alt");
    assert_eq!(name(Os::Linux, ScaleFromCentre), "Alt");
    for os in Os::ALL {
        assert_eq!(name(os, FlipKeepAspect), "Shift");
        assert_eq!(name(os, SnapAngle), "Shift");
        assert_eq!(name(os, RotateZone), "");
        // Scale from the centre and rotate never share a key.
        assert_ne!(
            help::drag_modifiers(os, ScaleFromCentre),
            help::drag_modifiers(os, RotateOnCorner)
        );
    }
    // The Mac table uses the Command key to rotate and Control to place
    // freely, the others Ctrl for both.
    assert!(help::drag_modifiers(Os::MacOs, RotateOnCorner).mac_cmd);
    assert_eq!(
        help::drag_modifiers(Os::MacOs, SuspendSnap),
        Modifiers::CTRL
    );
    assert_eq!(
        help::drag_modifiers(Os::Windows, SuspendSnap),
        Modifiers::CTRL
    );
    assert!(help::handle_card(Os::MacOs).contains(
        "To place freely, without snapping, hold Control while you drag, before or after you press."
    ));
    assert!(
        help::select_card(Os::Windows)
            .contains("To place freely, without snapping, start the drag and then press Ctrl.")
    );
    // The key counts at once, and a turn never snaps.
    assert!(help::handle_card(Os::Linux).contains(
        "Let go of it mid-drag and snapping is back. Held before you press, Ctrl picks inside a group or turns on a corner instead. A turn never lines up with other things."
    ));
    // The Snap card, the handle card and the Select card say the same.
    for os in Os::ALL {
        let suspend = help::suspend_sentence(os);
        assert!(help::snap_card(os).contains(&suspend), "{os:?}");
        assert!(help::handle_card(os).contains(&suspend), "{os:?}");
        assert!(help::select_card(os).contains(&suspend), "{os:?}");
    }
    assert!(help::drag_modifiers(Os::MacOs, RotateOnCorner).mac_cmd);
    assert!(help::drag_modifiers(Os::Windows, RotateOnCorner).ctrl);
    assert!(help::drag_modifiers(Os::Linux, RotateOnCorner).ctrl);
}

/// The hover cards of the handles, the rotate zone and the Angle field
/// name the keys of each system, from the same table.
#[test]
fn the_cards_name_the_keys_of_each_system() {
    use help::Os;
    for os in Os::ALL {
        let cards = [
            help::handle_card(os),
            help::rotate_card(os),
            help::angle_card(os),
        ];
        for c in &cards {
            assert!(!c.contains('\u{2014}'), "{c}");
        }
        let (centre, rotate, other) = match os {
            Os::MacOs => ("Option", "Cmd", ["Alt", "Ctrl"]),
            _ => ("Alt", "Ctrl", ["Option", "Cmd"]),
        };
        assert!(
            cards[0].contains(centre) && cards[0].contains(rotate),
            "{}",
            cards[0]
        );
        assert!(cards[0].contains("Shift"), "{}", cards[0]);
        assert!(
            cards[1].contains(rotate) && cards[1].contains("15 degree"),
            "{}",
            cards[1]
        );
        assert!(
            cards[2].contains(rotate) && cards[2].contains("clockwise"),
            "{}",
            cards[2]
        );
        for c in &cards {
            for word in other {
                assert!(!c.contains(word), "{os:?}: {c}");
            }
        }
        // Linux desktops often take Alt-drag for moving windows.
        assert_eq!(
            cards[0].contains("desktop settings"),
            os == Os::Linux,
            "{}",
            cards[0]
        );
    }
}

#[test]
fn the_shortcuts_page_shows_calculations_and_its_examples_are_right() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = harness(&dir, session(&dir), false);
    pick(&mut h, HelpItem::Shortcuts);
    h.run_plan();
    h.get_by_label(help::CALC_INTRO);
    h.get_by_label("3/4in + 1cm");
    use flatcraft_core::numexpr::{Kind, eval};
    for (typed, what) in help::CALC_EXAMPLES {
        assert!(!what.contains('\u{2014}') && !typed.contains('\u{2014}'));
        let kind = if what.contains("degrees") {
            Kind::Angle
        } else {
            Kind::Length
        };
        let v = eval(typed, kind, Some(5.0)).unwrap();
        // The first number of the text is the result (+= adds to 5 here).
        let first: String = what
            .chars()
            .take_while(|c| c.is_ascii_digit() || *c == '.')
            .collect();
        let want: f64 = if typed.starts_with("+=") {
            15.0
        } else {
            first.parse().unwrap()
        };
        assert!((v - want).abs() < 0.01, "{typed}: {v} vs {what}");
    }
}

/// Every item of the app bar's Help menu has a hover card that says what
/// it does (the native macOS menu cannot show cards).
#[test]
fn every_help_item_has_a_hover_card() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = harness(&dir, session(&dir), false);
    for item in HelpItem::ALL {
        assert!(!item.hint().is_empty(), "{item:?}");
        assert!(!item.hint().contains('\u{2014}'), "{item:?}");
        h.get_by_role_and_label(Role::Button, "Help").click();
        h.run_plan();
        h.get_by_label(item.label()).hover();
        h.run_plan();
        h.get_by_label(item.hint());
        h.key_press(Key::Escape);
        h.run_plan();
    }
}

/// The text of the Cmd+V row (and of Windows' Shift+Insert).
const PASTE_ROW: &str = "Paste objects, or SVG, PDF, pictures and text from other apps";

/// Cmd+V also takes what other apps copied, and its row says so, on every
/// platform.
#[test]
fn the_paste_row_names_other_apps() {
    let rows: Vec<_> = SHORTCUTS
        .iter()
        .filter(|s| s.prepare == Some(help::PrepareKey::Paste))
        .collect();
    assert_eq!(rows.len(), 2, "Cmd+V and Shift+Insert");
    for r in rows {
        assert!(r.what.contains("from other apps"), "{}", r.what);
        assert_eq!(r.what, PASTE_ROW);
    }
}

/// Cut, Copy and the Pastes of objects, in the table's order: the Shift
/// row before its plain key.
#[test]
fn the_shortcuts_list_has_the_clipboard_keys() {
    use help::PrepareKey::{CopyToClipboard, CutToClipboard, Paste, PasteInPlace};
    let rows: Vec<_> = SHORTCUTS
        .iter()
        .filter(|s| {
            matches!(
                s.prepare,
                Some(CutToClipboard | CopyToClipboard | Paste | PasteInPlace)
            ) && !s.windows_only
        })
        .collect();
    let shift = |shift: bool| Modifiers {
        shift,
        ..Modifiers::COMMAND
    };
    let got: Vec<_> = rows
        .iter()
        .map(|s| (s.what, s.key(), s.modifiers, s.tool))
        .collect();
    assert_eq!(
        got,
        [
            (
                "Cut the selection to the clipboard",
                Some(Key::X),
                shift(false),
                Some("cut")
            ),
            (
                "Copy the selection to the clipboard",
                Some(Key::C),
                shift(false),
                Some("copy")
            ),
            (
                "Paste in place, where the objects were",
                Some(Key::V),
                shift(true),
                Some("paste_in_place")
            ),
            (PASTE_ROW, Some(Key::V), shift(false), Some("paste")),
        ]
    );
    // Windows also has Shift+Delete, Ctrl+Insert and Shift+Insert.
    let windows: Vec<_> = SHORTCUTS
        .iter()
        .filter(|s| s.windows_only)
        .map(|s| (s.prepare, s.keys_on(help::Os::Windows)))
        .collect();
    assert_eq!(
        windows,
        [
            (Some(CutToClipboard), "Shift+Del".to_string()),
            (Some(CopyToClipboard), "Ctrl+Ins".to_string()),
            (Some(Paste), "Shift+Ins".to_string()),
        ]
    );
    assert!(SHORTCUTS.iter().all(|s| !(s.windows_only && s.mac_only)));
    // Right after Duplicate.
    let at = |what: &str| SHORTCUTS.iter().position(|s| s.what == what).unwrap();
    assert_eq!(
        at("Cut the selection to the clipboard"),
        at("Duplicate the selection") + 1
    );
    let dir = tempfile::tempdir().unwrap();
    let mut h = harness(&dir, session(&dir), false);
    open_shortcuts(&mut h);
    // On Windows the extra keys share their row's text, so a label may
    // show more than once.
    for r in rows {
        assert!(h.query_all_by_label(r.what).count() >= 1, "{}", r.what);
    }
}

/// Enter and a double-click go inside an object; Escape leaves it.
#[test]
fn the_shortcuts_page_lists_going_inside_and_out() {
    use help::PrepareKey::{ClearSelection, EnterObject};
    let rows: Vec<_> = SHORTCUTS
        .iter()
        .filter(|s| s.prepare == Some(EnterObject))
        .collect();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].key(), Some(Key::Enter));
    assert_eq!(rows[0].modifiers, Modifiers::NONE);
    assert_eq!(rows[0].tool, Some("edit_shapes"));
    assert_eq!(rows[1].trigger, help::Trigger::DoubleClick);
    assert_eq!(rows[1].keys(), "Double-click");
    assert_eq!(help::hint(EnterObject), "Enter");
    // Cmd+A picks every shape inside an object: a second row of Select all,
    // after the first, so the menus keep "Select all objects".
    let select_all: Vec<_> = SHORTCUTS
        .iter()
        .filter(|s| s.prepare == Some(help::PrepareKey::SelectAll))
        .collect();
    assert_eq!(select_all.len(), 2);
    assert_eq!(select_all[0].what, "Select all objects");
    assert_eq!(select_all[1].what, "Inside an object: pick every shape");
    assert_eq!(select_all[1].key(), Some(Key::A));
    assert_eq!(select_all[1].modifiers, select_all[0].modifiers);
    let esc = SHORTCUTS
        .iter()
        .find(|s| s.prepare == Some(ClearSelection))
        .unwrap();
    assert_eq!(
        esc.what,
        "Close the panel, cancel the lasso, stop typing a text, drop the bridge line you are drawing, then leave the Bridge tool, leave a shape tool, go back to the Select tool from the Lasso, Text or Handwriting tool, take the marker of a new handwriting without words off the mat, leave the object, leave the group, or clear the selection"
    );
    let dir = tempfile::tempdir().unwrap();
    let mut h = harness(&dir, session(&dir), false);
    open_shortcuts(&mut h);
    h.get_by_label("Double-click");
    h.get_by_label(rows[0].what);
    h.get_by_label(rows[1].what);
    h.get_by_label(select_all[1].what);
}

#[test]
fn control_skips_snapping_on_macos() {
    use help::{Os, PrepareKey, drag_modifiers, modifier_names, suspend_sentence};
    assert_eq!(
        drag_modifiers(Os::MacOs, PrepareKey::SuspendSnap),
        Modifiers::CTRL
    );
    assert_eq!(
        drag_modifiers(Os::MacOs, PrepareKey::RotateOnCorner),
        Modifiers::MAC_CMD
    );
    assert_eq!(
        drag_modifiers(Os::Windows, PrepareKey::SuspendSnap),
        Modifiers::CTRL
    );
    assert_eq!(modifier_names(Modifiers::CTRL, Os::MacOs), "Control");
    assert_eq!(modifier_names(Modifiers::CTRL, Os::Windows), "Ctrl");
    let mac = suspend_sentence(Os::MacOs);
    assert!(
        mac.contains("hold Control while you drag, before or after you press"),
        "{mac}"
    );
    assert!(!mac.contains("Cmd") && !mac.contains('\u{2014}'));
    assert!(suspend_sentence(Os::Linux).contains("start the drag and then press Ctrl"));
}

/// N, R, E, P, S and H start the six shape tools; Shift and Alt (Option)
/// change the shape while it is drawn.
#[test]
fn shape_keys_are_listed() {
    use flatcraft_core::basic_shape::BasicKind;
    use help::PrepareKey::{DrawFromCentre, DrawRegular, ShapeTool};
    let rows = [
        (
            BasicKind::Line,
            Key::N,
            "Line tool: drag to draw a straight line",
            "shape.line",
        ),
        (
            BasicKind::Rectangle,
            Key::R,
            "Rectangle tool: drag to draw a rectangle",
            "shape.rectangle",
        ),
        (
            BasicKind::Ellipse,
            Key::E,
            "Ellipse tool: drag to draw an ellipse or a circle",
            "shape.ellipse",
        ),
        (
            BasicKind::Polygon,
            Key::P,
            "Polygon tool: drag to draw a polygon",
            "shape.polygon",
        ),
        (
            BasicKind::Star,
            Key::S,
            "Star tool: drag to draw a star",
            "shape.star",
        ),
        (
            BasicKind::Heart,
            Key::H,
            "Heart tool: drag to draw a heart",
            "shape.heart",
        ),
    ];
    for (kind, key, what, tool) in rows {
        let found: Vec<_> = SHORTCUTS
            .iter()
            .filter(|s| s.prepare == Some(ShapeTool(kind)))
            .collect();
        assert_eq!(found.len(), 1, "{what}");
        let s = found[0];
        assert_eq!(s.key(), Some(key), "{what}");
        assert_eq!(s.modifiers, Modifiers::NONE, "{what}");
        assert_eq!(s.what, what);
        assert_eq!(s.tool, Some(tool));
    }
    let held = |k| {
        let found: Vec<_> = SHORTCUTS.iter().filter(|s| s.prepare == Some(k)).collect();
        assert_eq!(found.len(), 1);
        assert!(found[0].is_drag());
        found[0].what
    };
    assert_eq!(
        held(DrawRegular),
        "While drawing a shape: a square, a circle, a regular polygon or star, or a line in 45 degree steps"
    );
    assert_eq!(
        held(DrawFromCentre),
        "While drawing a shape: draw it from the centre"
    );
    for os in help::Os::ALL {
        assert_eq!(help::drag_modifiers(os, DrawRegular), Modifiers::SHIFT);
        assert_eq!(help::drag_modifiers(os, DrawFromCentre), Modifiers::ALT);
    }
    // The Shortcuts page lists them.
    let dir = tempfile::tempdir().unwrap();
    let mut h = harness(&dir, session(&dir), false);
    open_shortcuts(&mut h);
    for (_, _, what, _) in rows {
        h.get_by_label(what);
    }
    h.get_by_label(held(DrawRegular));
    h.get_by_label(held(DrawFromCentre));
}

/// The README and the material guide describe the material database:
/// no material presets and no material overrides. Lower case, so
/// "Material presets" is caught too.
#[test]
fn docs_name_no_material_presets() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    for file in ["README.md", "docs/materials.md"] {
        let text = std::fs::read_to_string(root.join(file))
            .unwrap()
            .to_lowercase();
        for gone in ["material preset", "materialoverride"] {
            assert!(!text.contains(gone), "{file} still says \"{gone}\"");
        }
    }
}

/// The README shows and names the workspace Materials, its graph, your
/// setting, the two questions of "How did it go?" and the force ladder,
/// and the blade in Machines; neither it nor the material guide
/// speaks of thumbs or of a part of Materials that comes later.
#[test]
fn readme_names_the_materials_workspace() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let readme = std::fs::read_to_string(root.join("README.md")).unwrap();
    let lower = readme.to_lowercase();
    for named in [
        "materials workspace",
        "graph",
        "your setting",
        "how did it go?",
        "did it cut through",
        "force ladder",
        "fresh install",
        "i put in a new blade",
    ] {
        assert!(lower.contains(named), "README.md does not name \"{named}\"");
    }
    for shot in ["materials-list", "materials-graph", "rating"] {
        let path = format!("docs/images/{shot}.png");
        assert!(readme.contains(&path), "README.md does not show {path}");
        assert!(root.join(&path).exists(), "{path} is missing");
    }
    let guide = std::fs::read_to_string(root.join("docs/materials.md"))
        .unwrap()
        .to_lowercase();
    assert!(guide.contains("the materials workspace"));
    for (file, text) in [("README.md", &lower), ("docs/materials.md", &guide)] {
        for gone in [
            "thumbs",
            "comes later",
            "comes with the materials window",
            "materials window, later",
        ] {
            assert!(!text.contains(gone), "{file} still says \"{gone}\"");
        }
    }
}

/// The table grew by the keys of the Journal, of Materials and of Machines.
#[test]
fn the_shortcuts_table_has_81_rows() {
    assert_eq!(SHORTCUTS.len(), 81);
}

/// Cmd+4 opens Jobs; the Shortcuts table has its row.
#[test]
fn cmd_4_opens_jobs() {
    use egui::{Key, Modifiers};
    use flatcraft::ui::{Workspace as W, help};
    let dir = tempfile::tempdir().unwrap();
    let mut h = common::harness(&dir, common::session(&dir), false);
    let row = help::SHORTCUTS
        .iter()
        .find(|r| r.key() == Some(Key::Num4) && r.modifiers == Modifiers::COMMAND)
        .expect("a row for Cmd+4");
    assert_eq!(row.what, help::SHOW_JOBS);
    assert_eq!(help::SHOW_JOBS, "Show Jobs");
    if cfg!(target_os = "macos") {
        let ctx = h.ctx.clone();
        let action = (row.run.expect("a global key"))(0);
        common::app_mut(&mut h).apply(&ctx, vec![action]);
    } else {
        h.key_press_modifiers(Modifiers::COMMAND, Key::Num4);
    }
    common::RunPlan::run_plan(&mut h);
    assert_eq!(common::app(&h).ui.workspace, W::Jobs);
}
