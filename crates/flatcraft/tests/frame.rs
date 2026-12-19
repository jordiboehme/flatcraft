//! The frame's tables: the side panels drawn from one `Panel` table and
//! the workspaces drawn from one `WorkspaceRow` table.

mod common;

#[test]
fn the_panel_table_keeps_todays_ids_sizes_and_widths() {
    use flatcraft::ui::{
        metrics, panel,
        rails::{self, Side, SidePanel},
    };
    let want = [
        (
            SidePanel::Objects,
            Side::Left,
            "Objects",
            "panel_objects",
            "flatcraft-objects",
            "flatcraft-objects-rail",
            metrics::LEFT_PANEL_W,
            rails::LEFT_BELOW,
        ),
        (
            SidePanel::Settings,
            Side::Right,
            "Cut and Job",
            "panel_settings",
            "flatcraft-settings",
            "flatcraft-settings-rail",
            metrics::RIGHT_PANEL_W,
            rails::RIGHT_BELOW,
        ),
        (
            SidePanel::Cut,
            Side::Right,
            "Cut",
            "panel_cut",
            "flatcraft-cut-panel",
            "flatcraft-cut-panel-rail",
            metrics::RIGHT_PANEL_W,
            rails::RIGHT_BELOW,
        ),
        (
            SidePanel::Machines,
            Side::Right,
            "Machines",
            "panel_machines",
            "flatcraft-machines-panel",
            "flatcraft-machines-rail",
            metrics::MACHINES_PANEL_W,
            rails::MACHINES_BELOW,
        ),
    ];
    assert_eq!(panel::PANELS.len(), 4);
    for (id, side, title, key, egui_id, rail_id, w, below) in want {
        let p = panel::panel(id);
        assert_eq!((p.id, p.side, p.title, p.pref_key), (id, side, title, key));
        assert_eq!((p.egui_id, p.rail_id), (egui_id, rail_id));
        assert_eq!((p.default_width, p.auto_below), (w, below));
        assert_eq!(id.title(), title);
    }
    assert_eq!((panel::panel(SidePanel::Settings).margin)().right, 0);
}

#[test]
fn every_panel_pref_key_is_a_setting_row() {
    // The Settings window lists each panel by its pref key.
    for p in &flatcraft::ui::panel::PANELS {
        assert!(
            flatcraft::ui::settings_window::has_pref(p.pref_key),
            "{}",
            p.pref_key
        );
    }
}

#[test]
fn every_panel_row_sits_at_its_index() {
    for (i, p) in flatcraft::ui::panel::PANELS.iter().enumerate() {
        assert_eq!(p.id.index(), i, "{:?}", p.id);
    }
}

#[test]
fn the_workspace_table_has_todays_three_rows() {
    use flatcraft::ui::{
        Workspace,
        frame::{self, MainView, Toolbar},
        rails::SidePanel,
    };
    let order: Vec<_> = frame::WORKSPACES.iter().map(|r| r.workspace).collect();
    assert_eq!(
        order,
        [Workspace::Home, Workspace::Layout, Workspace::Prepare]
    );
    for r in &frame::WORKSPACES {
        assert_eq!(frame::row(r.workspace).workspace, r.workspace);
    }
    let p = frame::row(Workspace::Layout);
    assert!(matches!(
        (p.toolbar, p.main),
        (Toolbar::Ribbon, MainView::Arrange)
    ));
    assert_eq!(
        (p.left, p.right),
        (&[SidePanel::Objects][..], &[SidePanel::Settings][..])
    );
    let c = frame::row(Workspace::Prepare);
    assert!(matches!(
        (c.toolbar, c.main),
        (Toolbar::CutBar, MainView::Send)
    ));
    assert_eq!((c.left, c.right), (&[][..], &[SidePanel::Cut][..]));
    let h = frame::row(Workspace::Home);
    assert!(h.machines_dock && !h.debug && !h.in_switcher);
    assert!(!p.debug && c.debug && p.machines_dock && c.machines_dock);
}

#[test]
fn the_workspaces_are_called_home_layout_and_prepare() {
    use flatcraft::ui::{Workspace, switcher};
    assert_eq!(
        [
            Workspace::Home.name(),
            Workspace::Layout.name(),
            Workspace::Prepare.name()
        ],
        ["Home", "Layout", "Prepare"]
    );
    assert_eq!(
        switcher::purpose(Workspace::Layout),
        "Import, place and size your designs."
    );
    assert_eq!(
        switcher::purpose(Workspace::Prepare),
        "Choose plotter and material, see the cut and send it."
    );
    // The ribbon tab inside Layout keeps its name (Jordi 2026-12-19).
    assert_eq!(switcher::holds(Workspace::Layout), "Layout \u{b7} View");
    assert_eq!(
        switcher::choices().collect::<Vec<_>>(),
        [Workspace::Layout, Workspace::Prepare]
    );
    assert_eq!(
        switcher::KEYS,
        "Keys: Cmd+1 Home, Cmd+2 Layout, Cmd+3 Prepare (Ctrl instead of Cmd on Windows and Linux)."
    );
    assert_eq!(
        switcher::HOME_BAND_LINE,
        "Drop an SVG, a PDF, an image or a project anywhere on the window to get going. Cmd+2 goes to Layout, Cmd+3 to Prepare (Ctrl on Windows and Linux)."
    );
}

/// Cmd+1, Cmd+2 and Cmd+3 open Home, Layout and Prepare. On macOS the
/// menu bar owns these keys, so there the test runs each row's action,
/// as the menu item does.
#[test]
fn the_number_keys_open_home_layout_and_prepare() {
    use egui::{Key, Modifiers};
    use flatcraft::ui::{Workspace as W, help};
    let dir = tempfile::tempdir().unwrap();
    let s = common::session(&dir);
    common::import_square(&s);
    let mut h = common::harness(&dir, s, false);
    for (key, what, want) in [
        (Key::Num2, "Show Layout", W::Layout),
        (Key::Num3, "Show Prepare", W::Prepare),
        (Key::Num1, "Show Home", W::Home),
    ] {
        let row = help::SHORTCUTS
            .iter()
            .find(|r| r.key() == Some(key) && r.modifiers == Modifiers::COMMAND)
            .unwrap_or_else(|| panic!("no row for {key:?}"));
        assert_eq!(row.what, what, "{key:?}");
        if cfg!(target_os = "macos") {
            let ctx = h.ctx.clone();
            let action = (row.run.expect("a global key"))(0);
            common::app_mut(&mut h).apply(&ctx, vec![action]);
        } else {
            h.key_press_modifiers(Modifiers::COMMAND, key);
        }
        common::RunPlan::run_plan(&mut h);
        assert_eq!(common::app(&h).ui.workspace, want, "{key:?}");
    }
    let rows: Vec<&str> = help::SHORTCUTS.iter().map(|r| r.what).collect();
    assert!(!rows.contains(&"Show Cut"));
    assert_eq!(
        help::SEND_JOB,
        "Send the job (in Prepare, when Send can be pressed)"
    );
}

#[test]
fn no_workspace_shows_a_marker_yet() {
    let dir = tempfile::tempdir().unwrap();
    let h = common::harness(&dir, common::session(&dir), false);
    for r in &flatcraft::ui::frame::WORKSPACES {
        assert_eq!((r.marker)(common::app(&h)), 0, "{:?}", r.workspace);
    }
}

#[test]
fn old_recent_values_map_to_the_new_workspaces() {
    use flatcraft::ui::Workspace as W;
    assert_eq!(W::from_saved("Prepare"), Some(W::Layout));
    assert_eq!(W::from_saved("Cut"), Some(W::Prepare));
    assert_eq!(W::from_saved("layout"), Some(W::Layout));
    assert_eq!(W::from_saved("prepare-job"), Some(W::Prepare));
    assert_eq!(W::from_saved(""), None);
    assert_eq!(W::from_saved("Home"), None);
    assert_eq!(W::from_saved("Layout"), None);
    for w in [W::Layout, W::Prepare] {
        assert_eq!(W::from_saved(w.saved_key().unwrap()), Some(w));
    }
    assert_eq!(W::Home.saved_key(), None);
}
