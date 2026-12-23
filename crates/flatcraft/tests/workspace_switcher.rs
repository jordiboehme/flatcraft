//! The compact workspace switcher and the flat rows of the Objects panel.

mod common;
use common::RunPlan;

use common::{AppHarness, app, app_mut, harness, import_square, painted, session, to_layout};
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use flatcraft::ui::{Workspace, switcher};
use flatcraft_engine::session::Origin;
use serde_json::json;

fn texts(h: &AppHarness) -> Vec<String> {
    painted(h)
        .iter()
        .filter_map(|s| match s {
            egui::Shape::Text(t) => Some(t.galley.text().to_string()),
            _ => None,
        })
        .collect()
}

/// The list's row of `w`: the app bar above it has a button "Machines" too.
fn list_row(h: &AppHarness, w: Workspace) -> egui_kittest::Node<'_> {
    h.query_all_by_role_and_label(Role::Button, w.name())
        .max_by(|a, b| a.rect().top().total_cmp(&b.rect().top()))
        .unwrap_or_else(|| panic!("no row of {w:?}"))
}

/// The rectangle of the list's row of `w`.
fn row_rect(h: &AppHarness, w: Workspace) -> egui::Rect {
    list_row(h, w).rect()
}

/// The workspaces whose row has the focus.
fn focused_rows(h: &AppHarness) -> Vec<Workspace> {
    switcher::choices()
        .filter(|w| list_row(h, *w).is_focused())
        .collect()
}

fn tile_has_focus(h: &AppHarness) -> bool {
    h.get_by_role_and_label(Role::Button, "Workspace")
        .is_focused()
}

/// A window of `size` on Jobs, whose bar and view have no button with a
/// workspace's name.
fn on_jobs(dir: &tempfile::TempDir, size: [f32; 2]) -> AppHarness {
    let mut h = common::harness_sized(dir, session(dir), size, 8, |a| a);
    app_mut(&mut h).ui.workspace = Workspace::Jobs;
    h.run_plan();
    h
}

fn open_list(h: &mut AppHarness) {
    h.get_by_role_and_label(Role::Button, "Workspace").click();
    h.run_plan();
    h.run_plan();
}

/// Opens the list with Enter on the tile.
fn open_list_by_key(h: &mut AppHarness) {
    h.get_by_role_and_label(Role::Button, "Workspace").focus();
    h.run_plan();
    assert!(tile_has_focus(h));
    h.key_press(egui::Key::Enter);
    h.run_plan();
    h.run_plan();
    assert!(is_open(h));
}

fn is_open(h: &AppHarness) -> bool {
    h.query_by_label("WORKSPACE").is_some()
}

/// Drags the scroll bar of a low list from its top by `by` and lets go.
fn drag_the_bar(h: &mut AppHarness, by: f32) {
    let row = row_rect(h, switcher::choices().next().unwrap());
    let from = egui::pos2(row.right() - 3.0, row.top() + 12.0);
    h.hover_at(from);
    h.run_plan();
    h.drag_at(from);
    h.run_plan();
    h.hover_at(from + egui::vec2(0.0, by));
    h.run_plan();
    h.drop_at(from + egui::vec2(0.0, by));
    h.run_plan();
}

#[test]
fn the_closed_tile_is_narrow_and_as_tall_as_the_ribbon() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = harness(&dir, session(&dir), false);
    for w in [
        Workspace::Home,
        Workspace::Layout,
        Workspace::Prepare,
        Workspace::Jobs,
        Workspace::Journal,
        Workspace::Materials,
        Workspace::Machines,
    ] {
        app_mut(&mut h).ui.workspace = w;
        h.run_plan();
        let r = h.get_by_role_and_label(Role::Button, "Workspace").rect();
        assert!(r.width() < 110.0, "{w:?} tile is {} pt wide", r.width());
        assert!(r.width() > 60.0, "{w:?} tile is {} pt wide", r.width());
        assert!((r.height() - switcher::TILE_HEIGHT).abs() < 0.5);
    }
    // Layout: the tile is as tall as the tab row plus the ribbon panel.
    app_mut(&mut h).ui.workspace = Workspace::Layout;
    h.run_plan();
    let layout = app(&h).ui.prepare.ribbon_layout.unwrap();
    let tile = h.get_by_role_and_label(Role::Button, "Workspace").rect();
    assert!((tile.top() - layout.tab_row.top()).abs() < 0.5);
    assert!((tile.bottom() - layout.panel.bottom()).abs() < 0.5);
    // The closed tile says the name and "Workspace", inside the tile (the
    // ribbon's own tab is also called "Layout").
    let in_tile = |want: &str| {
        painted(&h).iter().any(|s| match s {
            egui::Shape::Text(t) => t.galley.text() == want && tile.contains(t.pos),
            _ => false,
        })
    };
    assert!(in_tile("Layout"), "no Layout in the tile");
    assert!(in_tile("Workspace"), "no Workspace in the tile");
}

#[test]
fn the_list_has_a_heading_rows_a_badge_and_a_footer() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = harness(&dir, session(&dir), false);
    to_layout(&mut h);
    open_list(&mut h);
    h.get_by_label("WORKSPACE");
    h.get_by_label(switcher::FOOTER);
    h.get_by_role_and_label(Role::Button, "Layout");
    h.get_by_role_and_label(Role::Button, "Prepare");
    h.get_by_role_and_label(Role::Button, "Jobs");
    h.get_by_role_and_label(Role::Button, "Journal");
    let t = texts(&h);
    for want in [
        "Current",
        "Import, place and size your designs.",
        "Layout \u{b7} View",
        "Choose plotter and material, see the cut and send it.",
        "Machine \u{b7} Material \u{b7} Mirror \u{b7} Cut order \u{b7} Weeding \u{b7} Show",
        "What runs now, what waits next, and what ran lately.",
        "Job \u{b7} Again \u{b7} List",
        "Every job you ever sent, and how it went.",
        "Find \u{b7} Filter \u{b7} Picked",
        "Your machines, their plotter presets and their mats.",
    ] {
        assert!(t.iter().any(|s| s == want), "missing {want:?} in {t:?}");
    }
    assert_eq!(t.iter().filter(|s| *s == "Current").count(), 1);
    assert_eq!(
        switcher::FOOTER,
        "Layout, Prepare and Materials work on the open document. Jobs follows your machines, and the Journal remembers every job."
    );
}

#[test]
fn the_current_badge_follows_the_workspace() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = harness(&dir, session(&dir), false);
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    h.run_plan();
    open_list(&mut h);
    let prepare_row = h.get_by_role_and_label(Role::Button, "Prepare").rect();
    let badge = painted(&h)
        .iter()
        .find_map(|s| match s {
            egui::Shape::Text(t) if t.galley.text() == "Current" => Some(t.pos),
            _ => None,
        })
        .expect("a Current badge");
    assert!(
        prepare_row.contains(badge),
        "{badge:?} not in {prepare_row:?}"
    );
}

#[test]
fn arrows_move_enter_picks_and_escape_closes() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = harness(&dir, session(&dir), false);
    to_layout(&mut h);
    open_list(&mut h);
    h.key_press(egui::Key::ArrowDown);
    h.run_plan();
    h.key_press(egui::Key::Enter);
    h.run_plan();
    h.run_plan();
    assert_eq!(app(&h).ui.workspace, Workspace::Prepare);
    assert!(h.query_by_label("WORKSPACE").is_none());

    open_list(&mut h);
    h.key_press(egui::Key::ArrowUp);
    h.run_plan();
    h.key_press(egui::Key::Enter);
    h.run_plan();
    h.run_plan();
    assert_eq!(app(&h).ui.workspace, Workspace::Layout);

    open_list(&mut h);
    h.key_press(egui::Key::ArrowDown);
    h.run_plan();
    h.key_press(egui::Key::Escape);
    h.run_plan();
    h.run_plan();
    assert!(h.query_by_label("WORKSPACE").is_none());
    assert_eq!(app(&h).ui.workspace, Workspace::Layout);
}

#[test]
fn the_list_fits_under_the_tile_in_the_smallest_window() {
    for size in [flatcraft::ui::MIN_WINDOW, [1400.0, 900.0]] {
        let dir = tempfile::tempdir().unwrap();
        let mut h = on_jobs(&dir, size);
        open_list(&mut h);
        let window = egui::Rect::from_min_size(egui::Pos2::ZERO, size.into());
        let tile = h.get_by_role_and_label(Role::Button, "Workspace").rect();
        let footer = h.get_by_label(switcher::FOOTER).rect();
        let rows: Vec<egui::Rect> = switcher::choices().map(|w| row_rect(&h, w)).collect();
        for r in rows.iter().chain([&footer]) {
            assert!(window.contains_rect(*r), "{r:?} leaves {size:?}");
            assert!(r.top() >= tile.bottom(), "{r:?} covers the tile {tile:?}");
        }
        for pair in rows.windows(2) {
            assert!(pair[0].bottom() <= pair[1].top(), "{pair:?} overlap");
        }
        assert!(rows.last().unwrap().bottom() <= footer.top());
        // Six workspaces fit the smallest window too: what is above the
        // rows and below them, as measured here, and six rows.
        let above = rows[0].top();
        let popup = painted(&h)
            .iter()
            .filter_map(|s| match s {
                egui::Shape::Rect(r) if r.rect.contains_rect(footer) => Some(r.rect),
                _ => None,
            })
            .filter(|r| r.contains_rect(rows[0]) && r.width() < rows[0].width() + 40.0)
            .map(|r| r.bottom())
            .fold(footer.bottom(), f32::max);
        let below = popup - rows.last().unwrap().bottom();
        let six = above + 6.0 * (56.0 + 4.0) + below;
        assert!(six <= 600.0, "six rows need {six} pt");
        assert!((rows[0].height() - 56.0).abs() < 0.5, "{:?}", rows[0]);
    }
}

#[test]
fn a_low_window_scrolls_to_every_workspace() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = on_jobs(&dir, [900.0, 380.0]);
    let window = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900.0, 380.0));
    open_list(&mut h);
    let all: Vec<Workspace> = switcher::choices().collect();
    // The heading and the footer stay on screen.
    for text in ["WORKSPACE", switcher::FOOTER] {
        assert!(window.contains_rect(h.get_by_label(text).rect()), "{text}");
    }
    // It starts on the current one, though the pointer is on the tile.
    assert_eq!(focused_rows(&h), [Workspace::Jobs]);
    for _ in &all {
        h.key_press(egui::Key::ArrowUp);
        h.run_plan();
    }
    for (i, w) in all.iter().enumerate() {
        if i > 0 {
            h.key_press(egui::Key::ArrowDown);
            h.run_plan();
        }
        assert_eq!(focused_rows(&h), [*w]);
        let (row, footer) = (row_rect(&h, *w), h.get_by_label(switcher::FOOTER).rect());
        assert!(window.contains_rect(row), "{w:?} at {row:?}");
        assert!(row.bottom() <= footer.top(), "{w:?} under the footer");
        assert!(row.top() >= h.get_by_label("WORKSPACE").rect().bottom());
    }
    h.key_press(egui::Key::Enter);
    h.run_plan();
    assert_eq!(app(&h).ui.workspace, *all.last().unwrap());
    assert!(h.query_by_label("WORKSPACE").is_none());
}

#[test]
fn the_arrow_keys_move_the_focus_and_escape_gives_it_back() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = on_jobs(&dir, [1400.0, 900.0]);
    open_list_by_key(&mut h);
    let all: Vec<Workspace> = switcher::choices().collect();
    assert_eq!(focused_rows(&h), [Workspace::Jobs], "the current one");
    let mut at = all.iter().position(|w| *w == Workspace::Jobs).unwrap();
    let last = all.len() - 1;
    let shift = egui::Modifiers::SHIFT;
    let none = egui::Modifiers::NONE;
    for (modifiers, key, down) in [
        (none, egui::Key::ArrowUp, false),
        (none, egui::Key::ArrowUp, false),
        (none, egui::Key::ArrowUp, false),
        (none, egui::Key::ArrowDown, true),
        (none, egui::Key::Tab, true),
        (none, egui::Key::ArrowDown, true),
        (shift, egui::Key::Tab, false),
        (none, egui::Key::ArrowUp, false),
        (none, egui::Key::Tab, true),
        (none, egui::Key::Tab, true),
        (none, egui::Key::Tab, true),
    ] {
        at = if down {
            (at + 1).min(last)
        } else {
            at.saturating_sub(1)
        };
        h.key_press_modifiers(modifiers, key);
        h.run_plan();
        assert_eq!(focused_rows(&h), [all[at]], "after {key:?}");
        assert!(!tile_has_focus(&h));
    }
    h.key_press(egui::Key::Escape);
    h.run_plan();
    assert!(h.query_by_label("WORKSPACE").is_none());
    assert!(tile_has_focus(&h), "Escape gives the focus back");
    assert_eq!(app(&h).ui.workspace, Workspace::Jobs);
    // The Enter that opens the list picks nothing from it.
    h.key_press(egui::Key::Enter);
    h.run_plan();
    assert_eq!(focused_rows(&h), [Workspace::Jobs]);
    assert_eq!(app(&h).ui.workspace, Workspace::Jobs);
}

/// Opened by mouse, nothing has the focus after Escape: Delete and the
/// arrows go to the canvas, and Space does not open the list again.
#[test]
fn escape_leaves_no_focus_when_the_mouse_opened_the_list() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = on_jobs(&dir, [1400.0, 900.0]);
    open_list(&mut h);
    h.key_press(egui::Key::ArrowDown);
    h.run_plan();
    h.key_press(egui::Key::Escape);
    h.run_plan();
    assert!(!is_open(&h));
    assert_eq!(h.ctx.memory(|m| m.focused()), None);
    h.key_press(egui::Key::Space);
    h.run_plan();
    assert!(!is_open(&h));
}

/// The scroll bar moves the rows and keeps the list open, and a key brings
/// the mark back into view, also when it has no further row to go to.
#[test]
fn a_key_brings_the_mark_back_after_the_scroll_bar() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = on_jobs(&dir, [900.0, 380.0]);
    open_list(&mut h);
    let all: Vec<Workspace> = switcher::choices().collect();
    for _ in &all {
        h.key_press(egui::Key::ArrowUp);
        h.run_plan();
    }
    let first = row_rect(&h, all[0]);
    // A plain click on the bar, then a drag.
    let bar = egui::pos2(first.right() - 3.0, first.top() + 12.0);
    h.hover_at(bar);
    h.run_plan();
    h.drag_at(bar);
    h.drop_at(bar);
    h.step();
    h.run_plan();
    assert!(is_open(&h), "a click on the scroll bar keeps the list");
    drag_the_bar(&mut h, 90.0);
    assert!(is_open(&h), "a drag keeps the list");
    assert!(
        row_rect(&h, all[0]).top() < first.top() - 40.0,
        "the bar moved the rows"
    );
    assert_eq!(focused_rows(&h), [all[0]], "the mark stays on its row");
    h.key_press(egui::Key::ArrowUp);
    h.run_plan();
    assert_eq!(focused_rows(&h), [all[0]]);
    let now = row_rect(&h, all[0]);
    assert!((now.top() - first.top()).abs() < 1.0, "{now:?} {first:?}");
}

#[test]
fn a_pick_by_key_gives_the_focus_back_to_the_tile() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = on_jobs(&dir, [1400.0, 900.0]);
    open_list_by_key(&mut h);
    h.key_press(egui::Key::ArrowDown);
    h.run_plan();
    h.key_press(egui::Key::Enter);
    h.run_plan();
    assert_eq!(app(&h).ui.workspace, Workspace::Journal);
    assert!(!is_open(&h));
    assert!(tile_has_focus(&h));
}

/// A field beside the open list, or a dialog over it, keeps the keys.
#[test]
fn a_field_or_a_dialog_keeps_the_keys_from_the_list() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = on_jobs(&dir, [1400.0, 900.0]);
    app_mut(&mut h).ui.workspace = Workspace::Journal;
    h.run_plan();
    open_list(&mut h);
    let field = h.get_all_by_role(Role::TextInput).next().unwrap();
    field.focus();
    h.run_plan();
    assert!(is_open(&h));
    h.key_press(egui::Key::ArrowDown);
    h.run_plan();
    assert!(focused_rows(&h).is_empty(), "the list took the focus");
    h.key_press(egui::Key::Enter);
    h.run_plan();
    assert_eq!(app(&h).ui.workspace, Workspace::Journal);

    let mut h = on_jobs(&dir, [1400.0, 900.0]);
    open_list(&mut h);
    app_mut(&mut h).ui.about.open = true;
    h.run_plan();
    h.key_press(egui::Key::ArrowDown);
    h.run_plan();
    h.key_press(egui::Key::Enter);
    h.run_plan();
    assert_eq!(app(&h).ui.workspace, Workspace::Jobs);
}

/// Only a pointer that moves takes the mark.
#[test]
fn a_resting_pointer_does_not_move_the_mark() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = on_jobs(&dir, [1400.0, 900.0]);
    open_list(&mut h);
    let all: Vec<Workspace> = switcher::choices().collect();
    h.hover_at(row_rect(&h, all[1]).center());
    h.run_plan();
    assert_eq!(focused_rows(&h), [all[1]], "the mark follows the pointer");
    for w in &all[2..4] {
        h.key_press(egui::Key::ArrowDown);
        h.run_plan();
        h.run_plan();
        assert_eq!(focused_rows(&h), [*w], "the pointer rests on {:?}", all[1]);
    }
}

/// A pick by mouse leaves the keys to the canvas, as before: a focus on
/// the tile would take Delete and the arrow keys from the design.
#[test]
fn a_mouse_pick_leaves_the_keys_to_the_canvas() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = on_jobs(&dir, [1400.0, 900.0]);
    open_list(&mut h);
    h.get_by_role_and_label(Role::Button, "Prepare").click();
    h.run_plan();
    assert_eq!(app(&h).ui.workspace, Workspace::Prepare);
    assert!(h.query_by_label("WORKSPACE").is_none());
    assert_eq!(h.ctx.memory(|m| m.focused()), None);
}

#[test]
fn each_row_tells_a_screen_reader_what_it_is_for() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let machine = common::held::test_machine(&s);
    let mut h = harness(&dir, s.clone(), false);
    app_mut(&mut h).ui.workspace = Workspace::Journal;
    h.run_plan();
    let check = |h: &AppHarness, waits: Option<Workspace>| {
        for w in switcher::choices() {
            let row = list_row(h, w);
            let node = row.accesskit_node();
            let node = node.data();
            assert_eq!(
                node.toggled() == Some(egui::accesskit::Toggled::True),
                w == Workspace::Journal,
                "{w:?}"
            );
            let want = if waits == Some(w) {
                format!("1 waits for you. {}", switcher::purpose(w))
            } else {
                switcher::purpose(w).to_string()
            };
            assert_eq!(node.description(), Some(want.as_str()), "{w:?}");
        }
    };
    open_list(&mut h);
    check(&h, None);
    h.key_press(egui::Key::Escape);
    h.run_plan();
    let job = common::held::send(&s, &machine);
    common::held::step_until(&mut h, "the start check", |h| {
        !app(h).ui.start_check.cards.is_empty()
    });
    // The send may have opened Jobs.
    app_mut(&mut h).ui.workspace = Workspace::Journal;
    h.run_plan();
    open_list(&mut h);
    check(&h, Some(Workspace::Jobs));
    common::held::runner(&s).stop(job);
}

#[test]
fn texts_come_from_the_cut_bar_groups() {
    for g in flatcraft::ui::cut_bar::GROUPS {
        assert!(switcher::holds(Workspace::Prepare).contains(g.title()));
    }
    for w in [
        Workspace::Home,
        Workspace::Layout,
        Workspace::Prepare,
        Workspace::Jobs,
        Workspace::Journal,
        Workspace::Materials,
        Workspace::Machines,
    ] {
        assert!(!switcher::purpose(w).contains('\u{2014}'));
        assert!(!switcher::holds(w).contains('\u{2014}'));
    }
}

#[test]
fn object_rows_show_normal_skipped_and_hidden_and_toggle_independently() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = import_square(&s);
    let b = import_square(&s);
    let c = import_square(&s);
    {
        let mut g = s.lock().unwrap();
        g.execute(
            "object.set_cut",
            json!({ "ids": [b], "cut": false }),
            Origin::User,
        )
        .unwrap();
        g.execute(
            "object.set_visible",
            json!({ "ids": [c], "visible": false }),
            Origin::User,
        )
        .unwrap();
    }
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    // One of each state, each with its own names.
    assert_eq!(
        h.query_all_by_role_and_label(Role::Button, "Skip square")
            .count(),
        2
    );
    assert_eq!(
        h.query_all_by_role_and_label(Role::Button, "Include again square")
            .count(),
        1
    );
    assert_eq!(
        h.query_all_by_role_and_label(Role::Button, "Hide square")
            .count(),
        2
    );
    assert_eq!(
        h.query_all_by_role_and_label(Role::Button, "Show square")
            .count(),
        1
    );
    // The rows are comfortable to click and flat.
    for row in h.query_all_by_role_and_label(Role::Button, "square") {
        assert!(row.rect().height() >= 24.0, "{:?}", row.rect());
    }
    // Skipped keeps its eye, hidden keeps its scissors: the toggles do not
    // depend on each other.
    h.get_by_role_and_label(Role::Button, "Include again square")
        .click();
    h.run_plan();
    let g = s.lock().unwrap();
    let doc = &g.doc().document;
    assert!(
        doc.get(flatcraft_core::document::ObjectId(b))
            .unwrap()
            .cut_enabled
    );
    assert!(
        doc.get(flatcraft_core::document::ObjectId(b))
            .unwrap()
            .visible
    );
    assert!(
        doc.get(flatcraft_core::document::ObjectId(c))
            .unwrap()
            .cut_enabled
    );
    assert!(
        !doc.get(flatcraft_core::document::ObjectId(c))
            .unwrap()
            .visible
    );
    let _ = a;
}

#[test]
fn a_row_click_selects_and_a_double_click_renames() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let id = import_square(&s);
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    h.get_by_role_and_label(Role::Button, "square").click();
    h.run_plan();
    assert!(
        s.lock()
            .unwrap()
            .doc()
            .selection
            .contains(&flatcraft_core::document::ObjectId(id))
    );
    h.ctx
        .options_mut(|o| o.input_options.max_double_click_delay = 1.0);
    let at = h
        .get_by_role_and_label(Role::Button, "square")
        .rect()
        .center();
    h.hover_at(at);
    h.step();
    for _ in 0..2 {
        h.drag_at(at);
        h.event(egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        });
    }
    for _ in 0..3 {
        h.step();
    }
    assert!(app(&h).ui.prepare.rename.is_some());
}

#[test]
fn in_cut_the_stage_panel_is_flush_with_the_tile() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = harness(&dir, session(&dir), false);
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    h.run_plan();
    h.run_plan();
    let tile = h.get_by_role_and_label(Role::Button, "Workspace").rect();
    let border = app(&h).tokens.border;
    let panel = painted(&h)
        .iter()
        .find_map(|s| match s {
            egui::Shape::Rect(r)
                if r.stroke.color == border
                    && (r.rect.height() - switcher::TILE_HEIGHT).abs() < 1.0
                    && r.rect.width() > 300.0 =>
            {
                Some(r.rect)
            }
            _ => None,
        })
        .expect("the stage panel");
    assert!((panel.top() - tile.top()).abs() < 0.5, "{panel:?} {tile:?}");
    assert!((panel.bottom() - tile.bottom()).abs() < 0.5);
}

#[test]
fn the_switcher_marks_jobs_while_something_waits() {
    assert_eq!(switcher::marker_line(1), "1 waits for you");
    assert_eq!(switcher::marker_line(3), "3 wait for you");
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let machine = common::held::test_machine(&s);
    let mut h = harness(&dir, s.clone(), false);
    h.ctx
        .global_style_mut(|st| st.interaction.tooltip_delay = 0.0);
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    h.run_plan();
    let tile = h.get_by_role_and_label(Role::Button, "Workspace").rect();
    let in_tile = |h: &AppHarness, want: &str| {
        painted(h).iter().any(|sh| match sh {
            egui::Shape::Text(t) => t.galley.text() == want && tile.contains(t.pos),
            _ => false,
        })
    };
    assert!(!in_tile(&h, "1"), "nothing waits: no badge");
    let job = common::held::send(&s, &machine);
    common::held::step_until(&mut h, "the start check", |h| {
        !app(h).ui.start_check.cards.is_empty()
    });
    h.run_plan();
    assert!(in_tile(&h, "1"), "the tile's badge");
    // The tile's card says what the badge counts.
    h.get_by_role_and_label(Role::Button, "Workspace").hover();
    h.run_plan();
    h.run_plan();
    assert!(
        h.query_all_by_label_contains("1 waits for you in Jobs.")
            .next()
            .is_some()
    );
    open_list(&mut h);
    let jobs_row = h.get_by_role_and_label(Role::Button, "Jobs").rect();
    let line = painted(&h)
        .iter()
        .find_map(|sh| match sh {
            egui::Shape::Text(t) if t.galley.text() == "1 waits for you" => Some(t.pos),
            _ => None,
        })
        .expect("the Jobs row says it");
    assert!(jobs_row.contains(line), "{line:?} not in {jobs_row:?}");
    // In Jobs itself the tile shows no badge: its own marker counts not.
    h.key_press(egui::Key::Escape);
    h.run_plan();
    app_mut(&mut h).ui.workspace = Workspace::Jobs;
    h.run_plan();
    h.run_plan();
    let tile = h.get_by_role_and_label(Role::Button, "Workspace").rect();
    let badge = painted(&h).iter().any(|sh| match sh {
        egui::Shape::Text(t) => t.galley.text() == "1" && tile.contains(t.pos),
        _ => false,
    });
    assert!(!badge, "no badge on the Jobs tile");
    common::held::runner(&s).stop(job);
}

/// In a low window the bar beside the rows shows without a pointer on it:
/// it tells that there is more. Where all rows fit there is none.
#[test]
fn a_low_window_shows_the_scroll_bar() {
    for (size, shows) in [([900.0, 380.0], true), ([1400.0, 900.0], false)] {
        let dir = tempfile::tempdir().unwrap();
        let mut h = on_jobs(&dir, size);
        open_list(&mut h);
        h.hover_at(egui::pos2(size[0] - 5.0, 100.0));
        for _ in 0..40 {
            h.step();
        }
        let rows = switcher::choices()
            .map(|w| row_rect(&h, w))
            .reduce(egui::Rect::union)
            .unwrap();
        let bar = painted(&h).iter().any(|s| match s {
            egui::Shape::Rect(r) => {
                let slim = r.rect.width() > 1.0 && r.rect.width() < 12.0;
                let beside = (r.rect.center().x - rows.right()).abs() < 16.0;
                slim && beside && r.rect.height() > 40.0 && r.fill.a() > 100
            }
            _ => false,
        });
        assert_eq!(bar, shows, "{size:?}");
    }
}
