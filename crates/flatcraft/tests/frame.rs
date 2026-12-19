//! The frame's tables: the side panels drawn from one `Panel` table.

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
