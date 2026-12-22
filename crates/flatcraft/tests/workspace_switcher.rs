//! The compact workspace switcher and the flat rows of the Objects panel.

mod common;
use common::RunPlan;

use common::{AppHarness, app, app_mut, harness, import_square, painted, session, to_layout};
use egui::accesskit::Role;
use egui_kittest::kittest::Queryable as _;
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

fn open_list(h: &mut AppHarness) {
    h.get_by_role_and_label(Role::Button, "Workspace").click();
    h.run_plan();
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
    ] {
        assert!(t.iter().any(|s| s == want), "missing {want:?} in {t:?}");
    }
    assert_eq!(t.iter().filter(|s| *s == "Current").count(), 1);
    assert_eq!(
        switcher::FOOTER,
        "Layout and Prepare work on the open document. Jobs follows what your machines do, and the Journal remembers every job."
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
