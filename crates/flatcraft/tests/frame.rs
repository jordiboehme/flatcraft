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
            "Object and Job",
            "panel_settings",
            "flatcraft-settings",
            "flatcraft-settings-rail",
            metrics::RIGHT_PANEL_W,
            rails::RIGHT_BELOW,
        ),
        (
            SidePanel::Cut,
            Side::Right,
            "Plan",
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
    assert_eq!(panel::PANELS.len(), rails::PANEL_COUNT);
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
fn the_workspace_table_has_todays_rows() {
    use flatcraft::ui::{
        Workspace,
        frame::{self, MainView, Toolbar},
        rails::SidePanel,
    };
    let order: Vec<_> = frame::WORKSPACES.iter().map(|r| r.workspace).collect();
    assert_eq!(
        order,
        [
            Workspace::Home,
            Workspace::Layout,
            Workspace::Prepare,
            Workspace::Jobs,
            Workspace::Journal,
            Workspace::Materials,
            Workspace::Machines
        ]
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
    assert_eq!(
        (c.left, c.right),
        (&[SidePanel::Material][..], &[SidePanel::Cut][..])
    );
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
        [
            Workspace::Layout,
            Workspace::Prepare,
            Workspace::Jobs,
            Workspace::Journal,
            Workspace::Materials,
            Workspace::Machines
        ]
    );
    assert_eq!(
        switcher::HOME_BAND_LINE,
        "Drop an SVG, a PDF, an image or a project anywhere on the window to get going. Cmd+2 goes to Layout, Cmd+3 to Prepare (Ctrl on Windows and Linux)."
    );
}

/// The keys in the switcher's card come in the order of the table, each
/// number from the workspace's row of the shortcut table.
#[test]
fn the_keys_text_follows_the_table() {
    use flatcraft::ui::{frame, help, switcher};
    let keys = switcher::keys();
    assert_eq!(
        keys,
        "Keys: Cmd+1 Home, Cmd+2 Layout, Cmd+3 Prepare, Cmd+4 Jobs, Cmd+5 Journal, Cmd+6 Materials, Cmd+7 Machines (Ctrl instead of Cmd on Windows and Linux)."
    );
    for r in &frame::WORKSPACES {
        let what = format!("Show {}", r.name);
        let row = help::SHORTCUTS.iter().find(|s| s.what == what);
        let key = row
            .and_then(|s| s.key())
            .unwrap_or_else(|| panic!("{what}"));
        assert!(keys.contains(&format!("Cmd+{} {}", key.name(), r.name)));
    }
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

#[test]
fn jobs_is_the_fourth_workspace() {
    use flatcraft::ui::{
        Workspace as W,
        frame::{self, MainView, Toolbar},
        rails::SidePanel,
        switcher,
    };
    let j = frame::row(W::Jobs);
    assert_eq!(j.name, "Jobs");
    assert!(matches!(
        (j.toolbar, j.main),
        (Toolbar::JobsBar, MainView::Jobs)
    ));
    assert_eq!((j.left, j.right), (&[][..], &[SidePanel::Jobs][..]));
    assert!(!j.machines_dock && j.debug && j.in_switcher && !j.document);
    assert!(
        frame::row(W::Layout).document
            && frame::row(W::Prepare).document
            && !frame::row(W::Home).document
    );
    assert_eq!(
        switcher::purpose(W::Jobs),
        "What runs now, what waits next, and what ran lately."
    );
    assert_eq!(switcher::holds(W::Jobs), "Job \u{b7} Again \u{b7} List");
    assert_eq!(
        switcher::FOOTER,
        "Layout, Prepare and Materials work on the open document. Jobs follows your machines, and the Journal remembers every job."
    );
    assert_eq!(W::Jobs.saved_key(), None);
    assert_eq!(W::from_saved("Jobs"), None);
    assert_eq!(W::from_saved("jobs"), None);
}

#[test]
fn the_journal_is_the_fifth_workspace() {
    use flatcraft::ui::{
        Workspace as W,
        frame::{self, MainView, Toolbar},
        icons::Icon,
        rails::SidePanel,
        switcher,
    };
    let order: Vec<_> = frame::WORKSPACES.iter().map(|r| r.workspace).collect();
    assert_eq!(
        order[..5],
        [W::Home, W::Layout, W::Prepare, W::Jobs, W::Journal]
    );
    let j = frame::row(W::Journal);
    assert_eq!((j.name, j.icon), ("Journal", Icon::Journal));
    assert_eq!(
        switcher::purpose(W::Journal),
        "Every job you ever sent, and how it went."
    );
    assert_eq!(
        (j.toolbar, j.main),
        (Toolbar::JournalBar, MainView::Journal)
    );
    assert_eq!((j.left, j.right), (&[][..], &[SidePanel::Journal][..]));
    assert!(!j.machines_dock && !j.debug && j.in_switcher && !j.document);
    assert!(!W::Journal.shows_document());
    assert_eq!(
        switcher::holds(W::Journal),
        "Find \u{b7} Filter \u{b7} Picked"
    );
    // Never a recent project's workspace.
    assert_eq!(W::Journal.saved_key(), None);
    assert_eq!(W::from_saved("Journal"), None);
    assert_eq!(W::from_saved("journal"), None);
}

#[test]
fn materials_is_a_workspace_of_its_own() {
    use flatcraft::ui::{
        Workspace as W,
        frame::{self, MainView, Toolbar},
        icons::Icon,
        metrics, panel,
        rails::{self, Side, SidePanel},
        switcher,
        theme::Tokens,
    };
    let order: Vec<_> = frame::WORKSPACES.iter().map(|r| r.workspace).collect();
    assert_eq!(order[4..], [W::Journal, W::Materials, W::Machines]);
    let m = frame::row(W::Materials);
    assert_eq!((m.name, m.icon), ("Materials", Icon::Layers));
    assert_eq!(
        switcher::purpose(W::Materials),
        "Every material with its best settings for your machine."
    );
    assert_eq!(
        (m.toolbar, m.main),
        (Toolbar::MaterialsBar, MainView::Materials)
    );
    assert_eq!(
        (m.left, m.right),
        (&[][..], &[SidePanel::MaterialDetails][..])
    );
    assert!(!m.machines_dock && !m.debug && m.in_switcher && !m.document);
    assert_eq!(
        switcher::holds(W::Materials),
        "View \u{b7} Values for \u{b7} Find \u{b7} Yours"
    );
    for t in [Tokens::dark(), Tokens::light()] {
        assert_eq!((m.accent)(&t), t.accent_materials);
        assert_eq!((m.ink)(&t), t.materials_ink);
    }
    // Never a recent project's workspace.
    assert_eq!(W::Materials.saved_key(), None);
    assert_eq!(W::from_saved("Materials"), None);
    assert_eq!(W::from_saved("materials"), None);
    assert!(switcher::keys().ends_with(
        "Cmd+5 Journal, Cmd+6 Materials, Cmd+7 Machines (Ctrl instead of Cmd on Windows and Linux)."
    ));
    // Its panel.
    let p = panel::panel(SidePanel::MaterialDetails);
    assert_eq!(
        (p.id, p.side, p.title, p.pref_key, p.egui_id, p.rail_id),
        (
            SidePanel::MaterialDetails,
            Side::Right,
            "Material details",
            "panel_material_details",
            "flatcraft-material-details",
            "flatcraft-material-details-rail"
        )
    );
    assert_eq!(
        p.what,
        "the picked material: your setting, what FlatCraft suggests, its facts, your notes and every cut"
    );
    assert_eq!(
        (p.default_width, p.min_width, p.auto_below),
        (
            metrics::RIGHT_PANEL_W,
            metrics::PANEL_MIN_W,
            rails::RIGHT_BELOW
        )
    );
    assert_eq!(SidePanel::MaterialDetails.index(), 7);
}

#[test]
fn the_material_card_has_its_own_ids_and_pref() {
    use flatcraft::ui::{
        material_card, metrics, panel,
        rails::{self, Side, SidePanel},
    };
    let p = panel::panel(SidePanel::Material);
    assert_eq!(
        (p.id, p.side, p.title, p.pref_key, p.egui_id, p.rail_id),
        (
            SidePanel::Material,
            Side::Left,
            "Material",
            "panel_material",
            "flatcraft-material-card",
            "flatcraft-material-card-rail"
        )
    );
    assert_eq!(
        p.what,
        "the material of this step: its values, your last good cut and the force ladder"
    );
    assert_eq!(
        (p.default_width, p.min_width, p.auto_below, p.leaves),
        (
            metrics::LEFT_PANEL_W,
            metrics::PANEL_MIN_W,
            rails::LEFT_BELOW,
            material_card::LEAVES
        )
    );
    assert_eq!(SidePanel::Material.index(), 8);
}

#[test]
fn machines_is_a_workspace_of_its_own() {
    use flatcraft::ui::{
        Workspace as W,
        frame::{self, MainView, Toolbar},
        icons::Icon,
        metrics, panel,
        rails::{self, Side, SidePanel},
        switcher,
        theme::Tokens,
    };
    assert_eq!(frame::WORKSPACES.last().unwrap().workspace, W::Machines);
    let m = frame::row(W::Machines);
    assert_eq!((m.name, m.icon), ("Machines", Icon::Machines));
    assert_eq!(
        switcher::purpose(W::Machines),
        "Your machines, their plotter presets and their mats."
    );
    assert_eq!(
        (m.toolbar, m.main),
        (Toolbar::MachinesBar, MainView::Machines)
    );
    assert_eq!((m.left, m.right), (&[SidePanel::MachineList][..], &[][..]));
    assert!(!m.machines_dock && m.debug && m.in_switcher && !m.document);
    assert_eq!(
        switcher::holds(W::Machines),
        "Machine \u{b7} Presets \u{b7} Mats"
    );
    for t in [Tokens::dark(), Tokens::light()] {
        assert_eq!((m.accent)(&t), t.accent_machines);
        assert_eq!((m.ink)(&t), t.machines_ink);
    }
    // Never a recent project's workspace.
    assert_eq!(W::Machines.saved_key(), None);
    assert_eq!(W::from_saved("Machines"), None);
    assert_eq!(W::from_saved("machines"), None);
    assert!(switcher::keys().contains("Cmd+7 Machines"));
    // Its panel.
    assert_eq!(panel::PANELS.len(), rails::PANEL_COUNT);
    let p = panel::panel(SidePanel::MachineList);
    assert_eq!(
        (p.id, p.side, p.title, p.pref_key, p.egui_id, p.rail_id),
        (
            SidePanel::MachineList,
            Side::Left,
            "Your machines",
            "panel_machine_list",
            "flatcraft-machine-list",
            "flatcraft-machine-list-rail"
        )
    );
    assert_eq!(p.what, "your machines, with what each one is doing");
    assert_eq!(
        (p.default_width, p.min_width, p.auto_below),
        (
            metrics::LEFT_PANEL_W,
            metrics::PANEL_MIN_W,
            rails::LEFT_BELOW
        )
    );
    assert_eq!(SidePanel::MachineList.index(), 6);
}

#[test]
fn the_jobs_panel_has_its_own_ids_and_pref() {
    use flatcraft::ui::{
        metrics, panel,
        rails::{self, Side, SidePanel},
    };
    let p = panel::panel(SidePanel::Jobs);
    assert_eq!(
        (p.id, p.side, p.title, p.pref_key, p.egui_id, p.rail_id),
        (
            SidePanel::Jobs,
            Side::Right,
            "Jobs",
            "panel_jobs",
            "flatcraft-jobs-panel",
            "flatcraft-jobs-rail"
        )
    );
    assert_eq!(
        (p.default_width, p.auto_below),
        (metrics::JOBS_PANEL_W, rails::RIGHT_BELOW)
    );
    assert_eq!(metrics::JOBS_PANEL_W, 360.0);
    assert_eq!(
        p.what,
        "every job: what runs now, what waits its turn, and the latest ones that ended"
    );
    assert_eq!(SidePanel::Jobs.index(), 4);
}

#[test]
fn the_details_panel_has_its_own_ids_and_pref() {
    use flatcraft::ui::{
        metrics, panel,
        rails::{self, Side, SidePanel},
    };
    let p = panel::panel(SidePanel::Journal);
    assert_eq!(
        (p.id, p.side, p.title, p.pref_key, p.egui_id, p.rail_id),
        (
            SidePanel::Journal,
            Side::Right,
            "Details",
            "panel_journal",
            "flatcraft-journal-panel",
            "flatcraft-journal-rail"
        )
    );
    assert_eq!(
        (p.default_width, p.min_width, p.auto_below),
        (
            metrics::JOURNAL_PANEL_W,
            metrics::JOURNAL_PANEL_MIN_W,
            rails::JOURNAL_BELOW
        )
    );
    assert_eq!(
        (metrics::JOURNAL_PANEL_W, metrics::JOURNAL_PANEL_MIN_W),
        (320.0, 224.0)
    );
    assert_eq!((p.margin)(), metrics::panel_margin());
    assert_eq!(
        p.what,
        "how the picked job was made: its file, its settings, how it went and your notes"
    );
    assert_eq!(panel::PANELS.len(), rails::PANEL_COUNT);
    assert_eq!(SidePanel::Journal.index(), 5);
}

/// A fresh session (no import) in Jobs: the frame draws without a
/// document snapshot and the panel and the main view say there is
/// nothing yet.
#[test]
fn jobs_draws_without_a_document_snapshot() {
    use egui_kittest::kittest::Queryable as _;
    use flatcraft::ui::{Workspace, jobs};
    let dir = tempfile::tempdir().unwrap();
    let mut h = common::harness(&dir, common::session(&dir), false);
    common::app_mut(&mut h).ui.workspace = Workspace::Jobs;
    common::RunPlan::run_plan(&mut h);
    h.get_by_label(jobs::panel::EMPTY);
    h.get_by_label(jobs::preview::EMPTY);
    assert_eq!(
        jobs::panel::EMPTY,
        "No jobs yet. Send one from Prepare, and it shows up here."
    );
    assert_eq!(
        jobs::preview::EMPTY,
        "Pick a job or a step on the right to see it here."
    );
    let a = common::app(&h);
    assert!(a.ui.jobs.preview.rect.is_some(), "the preview has its rect");
    // No Layout or Prepare canvas was drawn.
    assert!(!a.ui.prepare.canvas_rect.is_positive());
    assert!(!a.ui.cut.canvas_rect.is_positive());
}

/// The Debug panel opens in Jobs as it is: it reads the session's log,
/// report and last sent job, and no job is planned for it.
#[test]
fn debug_opens_in_jobs_without_a_document() {
    use flatcraft::ui::Workspace;
    let dir = tempfile::tempdir().unwrap();
    let s = common::session(&dir);
    common::import_square(&s);
    let mut h = common::harness(&dir, s, false);
    {
        let a = common::app_mut(&mut h);
        a.ui.workspace = Workspace::Jobs;
        a.ui.show_debug = true;
    }
    common::RunPlan::run_plan(&mut h);
    common::RunPlan::run_plan(&mut h);
    let a = common::app(&h);
    assert!(a.ui.debug.window_rect.is_some(), "the Debug panel shows");
    assert!(a.ui.cut.plan.is_none(), "no snapshot, so no plan");
    assert!(!a.ui.cut.canvas_rect.is_positive());
}

/// Export in Jobs says where it works instead of opening a dialog that
/// has no document to show.
#[test]
fn export_in_jobs_says_where_it_works() {
    use flatcraft::ui::{Action, Workspace, export_dialog};
    let dir = tempfile::tempdir().unwrap();
    let s = common::session(&dir);
    common::import_square(&s);
    let mut h = common::harness(&dir, s.clone(), false);
    common::app_mut(&mut h).ui.workspace = Workspace::Jobs;
    common::RunPlan::run_plan(&mut h);
    let doc_id = s.lock().unwrap().doc().id();
    let ctx = h.ctx.clone();
    common::app_mut(&mut h).apply(&ctx, vec![Action::ExportDialog { doc_id }]);
    let a = common::app(&h);
    assert!(a.ui.export.is_none());
    assert!(
        a.ui.toasts
            .iter()
            .any(|t| t.text == export_dialog::NOT_SHOWN)
    );
    assert_eq!(
        export_dialog::NOT_SHOWN,
        "Export works on the document in Layout or Prepare. Go to one of them first."
    );
    assert_eq!(
        export_dialog::away_why(Workspace::Home),
        Some(export_dialog::NO_DOCUMENT)
    );
}

/// Jobs and the Journal are never stored as a recent project's workspace:
/// going there keeps the workspace it was last in.
#[test]
fn being_in_jobs_never_writes_the_recent_workspace() {
    use flatcraft::ui::Workspace;
    for away in [
        Workspace::Jobs,
        Workspace::Journal,
        Workspace::Materials,
        Workspace::Machines,
    ] {
        never_writes_the_recent_workspace(away);
    }
}

fn never_writes_the_recent_workspace(away: flatcraft::ui::Workspace) {
    use flatcraft::ui::{Action, Workspace};
    use flatcraft_engine::session::Origin;
    use serde_json::json;
    let dir = tempfile::tempdir().unwrap();
    let s = common::session(&dir);
    let path = dir.path().join("coasters.flatcraft");
    common::import_square(&s);
    s.lock()
        .unwrap()
        .execute("project.save", json!({ "path": path }), Origin::User)
        .unwrap();
    let mut h = common::harness(&dir, s.clone(), false);
    let ctx = h.ctx.clone();
    common::app_mut(&mut h).apply(&ctx, vec![Action::Open(path.clone())]);
    common::wait_for_long(&mut h);
    common::app_mut(&mut h).ui.workspace = Workspace::Layout;
    common::RunPlan::run_plan(&mut h);
    let stored = |s: &flatcraft_mcp::SharedSession| {
        s.lock()
            .unwrap()
            .prefs
            .recent_detail(&std::path::absolute(&path).unwrap())
            .map(|d| d.workspace.clone())
    };
    assert_eq!(stored(&s).as_deref(), Some("layout"));
    common::app_mut(&mut h).ui.workspace = away;
    common::RunPlan::run_plan(&mut h);
    common::RunPlan::run_plan(&mut h);
    assert_eq!(stored(&s).as_deref(), Some("layout"));
    // In Prepare it is stored as Prepare; a Save from `away` keeps that.
    common::app_mut(&mut h).ui.workspace = Workspace::Prepare;
    common::RunPlan::run_plan(&mut h);
    assert_eq!(stored(&s).as_deref(), Some("prepare-job"));
    common::app_mut(&mut h).ui.workspace = away;
    common::RunPlan::run_plan(&mut h);
    let doc_id = s.lock().unwrap().doc().id();
    common::app_mut(&mut h).apply(&ctx, vec![Action::Save { doc_id }]);
    common::wait_for_long(&mut h);
    common::RunPlan::run_plan(&mut h);
    assert_eq!(stored(&s).as_deref(), Some("prepare-job"));
}

/// A cut log line as 0.1.0 wrote it.
const LOGGED: &str = r#"{"kind":"cut","id":"c-0001","date":"2026-12-10T10:00:00Z","document":"Fox","plotter_id":"file-output-gpgl-cameo2","plotter":"File Output (GPGL, Cameo 2)","material_id":"adhesive-vinyl-permanent","material":"Adhesive vinyl","mat_id":"cameo-12x12","mat":"Cameo 12 x 12 in","speed":5,"force":14,"passes":1,"strategy":"quality","keep_mode":"pieces","size":{"bytes":1200,"toolpaths":3,"cut_mm":400.0,"travel_mm":120.0},"target":{"kind":"file","files":["/tmp/out/Fox.gpgl"]},"machine_id":"m-0123456789abcdef","machine":"File Output","end":{"state":"done"}}"#;

/// The rows stay fresh in Jobs: with the Machines panel folded, a
/// logged job still reaches the Jobs panel.
#[test]
fn jobs_reads_the_rows_while_it_shows() {
    use egui_kittest::kittest::Queryable as _;
    use flatcraft::ui::{Workspace, jobs, rails::SidePanel};
    let dir = tempfile::tempdir().unwrap();
    let s = common::session(&dir);
    std::fs::write(
        flatcraft_engine::cutlog::path(dir.path()),
        format!("{LOGGED}\n"),
    )
    .unwrap();
    let mut h = common::harness(&dir, s, false);
    {
        let a = common::app_mut(&mut h);
        a.ui.prepare.panels.set_collapsed(SidePanel::Machines, true);
        a.ui.workspace = Workspace::Jobs;
    }
    assert!(!common::app(&h).machines_open());
    common::RunPlan::run_plan(&mut h);
    common::RunPlan::run_plan(&mut h);
    assert!(common::app(&h).ui.jobs.count() >= 1);
    assert!(h.query_by_label(jobs::panel::EMPTY).is_none());
}

/// The troubleshooter reads the document's job: from Jobs it opens in
/// Prepare, where it shows.
#[test]
fn troubleshoot_from_jobs_opens_in_prepare() {
    use flatcraft::ui::{Action, Workspace};
    let dir = tempfile::tempdir().unwrap();
    let s = common::session(&dir);
    common::import_square(&s);
    let mut h = common::harness(&dir, s, false);
    common::app_mut(&mut h).ui.workspace = Workspace::Jobs;
    common::RunPlan::run_plan(&mut h);
    let ctx = h.ctx.clone();
    common::app_mut(&mut h).apply(&ctx, vec![Action::Troubleshoot]);
    common::RunPlan::run_plan(&mut h);
    let a = common::app(&h);
    assert_eq!(a.ui.workspace, Workspace::Prepare);
    assert!(a.ui.troubleshoot.open);
}

/// A square moved twice with the last move undone: Undo and Redo both
/// have something to do. The window stands in `w`.
fn undoable(
    w: flatcraft::ui::Workspace,
) -> (
    tempfile::TempDir,
    flatcraft_mcp::SharedSession,
    common::AppHarness,
) {
    use flatcraft_engine::session::Origin;
    use serde_json::json;
    let dir = tempfile::tempdir().unwrap();
    let s = common::session(&dir);
    let id = common::import_square(&s);
    {
        let mut s = s.lock().unwrap();
        let shift = json!({ "ids": [id], "dx_mm": 5.0, "dy_mm": 0.0 });
        for _ in 0..2 {
            s.execute("object.move", shift.clone(), Origin::User)
                .unwrap();
        }
        s.execute("edit.undo", json!({}), Origin::User).unwrap();
    }
    let mut h = common::harness(&dir, s.clone(), false);
    h.ctx
        .global_style_mut(|st| st.interaction.tooltip_delay = 0.0);
    common::app_mut(&mut h).ui.workspace = w;
    common::RunPlan::run_plan(&mut h);
    (dir, s, h)
}

/// Undo and Redo work on the design. Home, Jobs and the Journal do not show it, so
/// there the buttons and the menu items are dimmed with the way out, and
/// neither the keys nor a late click change it.
#[test]
fn undo_and_redo_never_change_a_design_that_is_not_shown() {
    use common::RunPlan as _;
    use egui::accesskit::Role;
    use egui_kittest::kittest::{NodeT as _, Queryable as _};
    use flatcraft::ui::{Action, Workspace, app_bar, frame, menu_model::Cmd};
    for w in frame::WORKSPACES.iter().map(|r| r.workspace) {
        let (_d, s, mut h) = undoable(w);
        let shown = matches!(w, Workspace::Layout | Workspace::Prepare);
        assert_eq!(w.shows_document(), shown, "{w:?}");
        let state = |s: &flatcraft_mcp::SharedSession| {
            let s = s.lock().unwrap();
            let d = s.doc();
            (d.revision(), d.undo.can_undo(), d.undo.can_redo())
        };
        let before = state(&s);
        assert!(before.1 && before.2, "{w:?}: both can run");
        for (name, why) in [("Undo", app_bar::UNDO_AWAY), ("Redo", app_bar::REDO_AWAY)] {
            let b = h.get_by_role_and_label(Role::Button, name);
            assert_eq!(b.accesskit_node().is_disabled(), !shown, "{w:?} {name}");
            let at = b.rect().center();
            h.hover_at(at);
            h.run_plan();
            assert_eq!(h.query_by_label(why).is_some(), !shown, "{w:?} {name} card");
            assert!(!why.contains('\u{2014}'));
        }
        let ctx = h.ctx.clone();
        let snap = shown.then(|| flatcraft::ui::prepare::snapshot(common::app_mut(&mut h), &ctx));
        let model = common::app(&h).menu_model(&ctx, snap.as_ref());
        for leaf in model.leaves() {
            if matches!(leaf.cmd, Cmd::Undo | Cmd::Redo) {
                assert_eq!(leaf.enabled, shown, "{w:?} {:?}", leaf.cmd);
            }
        }
        if shown {
            continue;
        }
        let shift = egui::Modifiers::COMMAND | egui::Modifiers::SHIFT;
        for (m, k) in [
            (egui::Modifiers::COMMAND, egui::Key::Z),
            (shift, egui::Key::Z),
            (egui::Modifiers::COMMAND, egui::Key::Y),
        ] {
            h.key_press_modifiers(m, k);
            h.run_plan();
            assert_eq!(state(&s), before, "{w:?} {k:?}");
        }
        let doc = s.lock().unwrap().doc().id();
        for a in [
            Action::Undo(doc),
            Action::Redo(doc),
            Action::Menu(Cmd::Undo),
            Action::Menu(Cmd::Redo),
        ] {
            common::app_mut(&mut h).apply(&ctx, vec![a.clone()]);
            assert_eq!(state(&s), before, "{w:?} {a:?}");
        }
        assert!(common::app(&h).ui.toasts.is_empty(), "{w:?}: quiet");
    }
}

/// A text field in Jobs keeps its own undo, and the Undo of a notice,
/// which names the change it takes back, works where it shows.
#[test]
fn a_text_field_and_a_notice_keep_their_undo_in_jobs() {
    use common::RunPlan as _;
    use egui::accesskit::Role;
    use egui_kittest::kittest::Queryable as _;
    use flatcraft::ui::{
        Workspace,
        menu_model::{Cmd, MenuInput, MenuModel},
        toasts::{Toast, ToastAction, UNDO_PASTE_CARD},
    };
    let (_d, s, mut h) = undoable(Workspace::Jobs);
    let model = MenuModel::build(&MenuInput {
        workspace: Workspace::Jobs,
        snap: None,
        prepare: &common::app(&h).ui.prepare,
        can_undo: true,
        can_redo: true,
        text_focused: true,
        send_ready: false,
        selected_ready: false,
        recent: &[],
        modal: false,
    });
    for leaf in model.leaves() {
        if matches!(leaf.cmd, Cmd::Undo | Cmd::Redo) {
            assert!(leaf.enabled, "{:?} for the field", leaf.cmd);
        }
    }
    let (doc_id, revision) = {
        let s = s.lock().unwrap();
        (s.doc().id(), s.doc().revision())
    };
    common::app_mut(&mut h).toast(Toast::info("Pasted").with_action(ToastAction::Undo {
        doc_id,
        revision,
        card: UNDO_PASTE_CARD,
    }));
    h.run_plan();
    // The app bar's Undo is the other one; it is dimmed.
    h.query_all_by_role_and_label(Role::Button, "Undo")
        .max_by(|a, b| a.rect().top().total_cmp(&b.rect().top()))
        .expect("the notice's Undo")
        .click();
    h.run_plan();
    assert_ne!(s.lock().unwrap().doc().revision(), revision, "taken back");
}
