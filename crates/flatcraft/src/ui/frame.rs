//! The workspaces from one table: each [`WorkspaceRow`] says what a
//! workspace is called, its colours, its toolbar, its main view, its side
//! panels, whether the Machines panel docks in it, whether it has the
//! debug panel and whether it shows the open document. [`toolbar`] and
//! [`show`] draw the current workspace from its row, so `shell` never
//! matches on the workspace to draw it.

use egui::{Color32, Ui};

use super::icons::Icon;
use super::prepare::{RibbonTab, Snapshot};
use super::rails::SidePanel;
use super::theme::Tokens;
use super::{
    FlatCraftApp, Workspace, cut_bar, jobs, journal, machines, materials_window, panel, toasts,
};

pub use super::panel::FrameCx;

/// What sits beside the workspace tile in the ribbon row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Toolbar {
    /// Home's band with the quickest ways in.
    HomeBand,
    /// Layout's ribbon with its tabs.
    Ribbon,
    /// The Prepare bar.
    CutBar,
    /// The Jobs bar.
    JobsBar,
    /// The Journal's bar: the search field and the filters.
    JournalBar,
    /// The Materials bar: the view, the machine and units, the search and
    /// the filters, and your own materials.
    MaterialsBar,
    /// The Machines bar: Add machine and Remove. The switcher's list names
    /// the tabs of the main view instead: they are what Machines holds.
    MachinesBar,
}

impl Toolbar {
    /// The names of its tabs or groups, for the switcher's list.
    pub fn group_names(self) -> Vec<&'static str> {
        match self {
            Toolbar::HomeBand => Vec::new(),
            Toolbar::Ribbon => RibbonTab::ALL.iter().map(|t| t.name()).collect(),
            Toolbar::CutBar => cut_bar::GROUPS.iter().map(|g| g.title()).collect(),
            Toolbar::JobsBar => jobs::bar::GROUPS.iter().map(|g| g.title()).collect(),
            Toolbar::JournalBar => journal::bar::GROUPS.iter().map(|g| g.title()).collect(),
            Toolbar::MaterialsBar => {
                let groups = materials_window::bar::GROUPS.iter();
                groups.map(|g| g.title()).collect()
            }
            Toolbar::MachinesBar => machines::Tab::ALL.iter().map(|t| t.name()).collect(),
        }
    }

    /// Draws it right of the workspace tile. The ribbon and the Prepare bar
    /// need the document's snapshot and draw nothing without one; the
    /// bars of Jobs, the Journal, Materials and Machines never read it.
    pub fn show(self, ui: &mut Ui, cx: &mut FrameCx<'_>) {
        match (self, cx.snap) {
            (Toolbar::HomeBand, _) => super::switcher::home_band(ui, &cx.app.tokens),
            (Toolbar::JobsBar, _) => jobs::bar::show(ui, cx),
            (Toolbar::JournalBar, _) => journal::bar::show(ui, cx),
            (Toolbar::MaterialsBar, _) => materials_window::bar::show(ui, cx),
            (Toolbar::MachinesBar, _) => machines::bar::show(ui, cx),
            (Toolbar::Ribbon, Some(snap)) => {
                let app = &mut *cx.app;
                super::ribbon::show(ui, &mut app.ui.prepare, snap, cx.actions);
            }
            (Toolbar::CutBar, Some(snap)) => {
                let app = &mut *cx.app;
                let mut bar = cut_bar::BarCx {
                    cut: &mut app.ui.cut,
                    prepare: &mut app.ui.prepare,
                    snap,
                    show_debug: &mut app.ui.show_debug,
                    actions: cx.actions,
                };
                cut_bar::show(ui, &mut bar);
            }
            (_, None) => {}
        }
    }
}

/// What fills the room the panels leave.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MainView {
    /// Home: new, recent and recovered projects and the samples.
    Home,
    /// Layout's canvas (`prepare.rs`).
    Arrange,
    /// Prepare's canvas with the planned cut and its playback bar (`cut.rs`).
    Send,
    /// Jobs' preview of the picked job or step (`jobs/preview.rs`). It
    /// never reads the snapshot.
    Jobs,
    /// The Journal's table (`journal/table.rs`). It never reads the
    /// snapshot.
    Journal,
    /// The list or the graph of Materials (`materials_window/parts.rs`).
    /// It never reads the snapshot: Materials takes one of its own.
    Materials,
    /// The picked machine of Machines (`machines/view.rs`). It never reads
    /// the snapshot.
    Machines,
}

impl MainView {
    /// Before any panel draws: the keys of the view (unless a dialog owns
    /// them) and the state its panels read.
    pub fn before_panels(self, ui: &mut Ui, cx: &mut FrameCx<'_>) {
        match self {
            MainView::Home | MainView::Jobs | MainView::Machines => {}
            MainView::Journal => journal::before_panels(ui, cx),
            MainView::Materials => materials_window::before_panels(ui, cx),
            MainView::Arrange => {
                if let Some(snap) = self.snapshot(cx) {
                    Self::arrange_before_panels(ui, cx, snap);
                }
            }
            MainView::Send => {
                if let Some(snap) = self.snapshot(cx) {
                    Self::send_before_panels(ui, cx, snap);
                }
            }
        }
    }

    /// The snapshot a view of the open document draws with.
    fn snapshot<'a>(self, cx: &FrameCx<'a>) -> Option<&'a Snapshot> {
        let snap = cx.snap;
        debug_assert!(snap.is_some(), "{self:?} draws only with a snapshot");
        snap
    }

    fn arrange_before_panels(ui: &mut Ui, cx: &mut FrameCx<'_>, snap: &Snapshot) {
        let ctx = ui.ctx().clone();
        let app = &mut *cx.app;
        // A dialog owns Escape, and Delete must not remove what is
        // behind it (for the Trace dialog, the image it traces).
        if !cx.modal {
            let now = (app.clock)();
            super::prepare_keys(&ctx, snap, &mut app.ui.prepare, now, cx.actions);
        }
        super::prepare::before_panels(app, snap);
    }

    fn send_before_panels(ui: &mut Ui, cx: &mut FrameCx<'_>, snap: &Snapshot) {
        let ctx = ui.ctx().clone();
        let app = &mut *cx.app;
        // A dialog owns Escape, also the "How did it go?" one.
        if !cx.modal {
            app.ui.cut.keys(&ctx);
        }
        super::cut::before_panels(ui, app, snap, cx.actions);
    }

    /// Draws the view in the central panel, after the side panels (a
    /// bottom bar goes before the central panel), and what follows it.
    pub fn show(self, ui: &mut Ui, cx: &mut FrameCx<'_>) {
        match self {
            MainView::Home => {
                let app = &mut *cx.app;
                egui::CentralPanel::default()
                    .frame(egui::Frame::new().fill(app.tokens.bg))
                    .show(ui, |ui| super::home::show(ui, app, cx.actions));
            }
            MainView::Arrange => {
                if let Some(snap) = self.snapshot(cx) {
                    Self::arrange_show(ui, cx, snap);
                }
            }
            MainView::Send => {
                if let Some(snap) = self.snapshot(cx) {
                    Self::send_show(ui, cx, snap);
                }
            }
            MainView::Jobs => jobs::preview::show(ui, cx),
            MainView::Journal => journal::table::view(ui, cx),
            MainView::Materials => materials_window::view(ui, cx),
            MainView::Machines => machines::view::show(ui, cx),
        }
    }

    fn arrange_show(ui: &mut Ui, cx: &mut FrameCx<'_>, snap: &Snapshot) {
        let ctx = ui.ctx().clone();
        let app = &mut *cx.app;
        super::prepare::canvas_view(ui, app, snap, cx.actions);
        let p = &mut app.ui.prepare;
        p.text_focus_elsewhere = super::text_focus_outside(&ctx, p.panel_rect);
        p.popup_was_open = egui::Popup::is_any_open(&ctx);
        let t = app.tokens;
        if let Some(why) = super::import_dialog::show(&ctx, &mut app.ui.trace, snap, &t, cx.actions)
        {
            app.toast(toasts::Toast::info(why));
        }
    }

    fn send_show(ui: &mut Ui, cx: &mut FrameCx<'_>, snap: &Snapshot) {
        let ctx = ui.ctx().clone();
        let app = &mut *cx.app;
        super::cut::main_view(ui, app, snap, cx.actions);
        app.ui.cut.note_keys(&ctx);
    }

    /// Where the notices stand: over the canvas, so no notice covers Send
    /// or a cut's rating.
    pub fn toast_place(self, app: &FlatCraftApp, ctx: &egui::Context) -> Option<toasts::Place> {
        match self {
            MainView::Arrange => Some(toasts::Place {
                canvas: app.ui.prepare.canvas_rect,
                report: app.ui.prepare.report_rect,
                pills: app.ui.prepare.pills_rect,
                bar: app.ui.prepare.keep_pick.as_ref().and_then(|k| k.bar_rect()),
                banner: app.ui.prepare.banner_rect,
                debug: None,
            }),
            MainView::Send => Some(toasts::Place {
                canvas: app.ui.cut.canvas_rect,
                report: None,
                pills: None,
                // The compact Send of a narrow window, bottom right.
                bar: app.ui.cut.compact_send_rect,
                banner: None,
                debug: None,
            }),
            // Jobs' preview, the Journal's table, the list of Materials and
            // the picked machine take the place of a canvas.
            MainView::Jobs => app.ui.jobs.preview.rect.map(toasts::Place::over),
            MainView::Journal => app.ui.journal.rect.map(toasts::Place::over),
            MainView::Materials => app.ui.materials.rect.map(toasts::Place::over),
            MainView::Machines => app.ui.manage.rect.map(toasts::Place::over),
            // Home has no canvas: the bottom-right corner, left of the
            // Machines rail, unless the docked Machines panel covers it
            // (its footer holds Manage machines...); then the room left of
            // the panel.
            MainView::Home => app.ui.machines.rect.map(|panel| {
                toasts::Place::over(egui::Rect::from_min_max(
                    egui::pos2(ctx.content_rect().left(), panel.top()),
                    egui::pos2(panel.left(), panel.bottom()),
                ))
            }),
        }
    }
}

/// One workspace.
pub struct WorkspaceRow {
    pub workspace: Workspace,
    pub name: &'static str,
    pub icon: Icon,
    /// Its colour for fills.
    pub accent: fn(&Tokens) -> Color32,
    /// Its colour for text and thin lines.
    pub ink: fn(&Tokens) -> Color32,
    /// The one sentence of what it is for, in the switcher.
    pub purpose: &'static str,
    pub toolbar: Toolbar,
    pub main: MainView,
    /// The panels on the left, the first one outermost.
    pub left: &'static [SidePanel],
    /// The panels on the right, the first one outermost.
    pub right: &'static [SidePanel],
    /// The Machines panel docks inside the right panels.
    pub machines_dock: bool,
    /// The debug panel shows here when it is on.
    pub debug: bool,
    /// The switcher's list offers it. Home is not in it: the app bar's
    /// Home button and Cmd+1 go there.
    pub in_switcher: bool,
    /// The number on the workspace's marker; 0 shows none.
    pub marker: fn(&FlatCraftApp) -> usize,
    /// It shows the open document: a snapshot is taken for it, and it is
    /// stored as a recent project's workspace. Home, Jobs, the Journal,
    /// Materials and Machines do not.
    pub document: bool,
}

/// The workspaces, in the order of [`Workspace`].
pub static WORKSPACES: [WorkspaceRow; 7] = [
    WorkspaceRow {
        workspace: Workspace::Home,
        name: "Home",
        icon: Icon::Home,
        accent: |t| t.text,
        ink: |t| t.text,
        purpose: "Open a project or start a new one.",
        toolbar: Toolbar::HomeBand,
        main: MainView::Home,
        left: &[],
        right: &[],
        machines_dock: true,
        debug: false,
        in_switcher: false,
        marker: no_marker,
        document: false,
    },
    WorkspaceRow {
        workspace: Workspace::Layout,
        name: "Layout",
        icon: Icon::Prepare,
        accent: |t| t.accent_layout,
        ink: |t| t.layout_ink,
        purpose: "Import, place and size your designs.",
        toolbar: Toolbar::Ribbon,
        main: MainView::Arrange,
        left: &[SidePanel::Objects],
        right: &[SidePanel::Settings],
        machines_dock: true,
        debug: false,
        in_switcher: true,
        marker: no_marker,
        document: true,
    },
    WorkspaceRow {
        workspace: Workspace::Prepare,
        name: "Prepare",
        icon: Icon::Cut,
        accent: |t| t.accent_cut,
        ink: |t| t.cut_ink,
        purpose: "Choose plotter and material, see the cut and send it.",
        toolbar: Toolbar::CutBar,
        main: MainView::Send,
        left: &[SidePanel::Material],
        right: &[SidePanel::Cut],
        machines_dock: true,
        debug: true,
        in_switcher: true,
        marker: no_marker,
        document: true,
    },
    WorkspaceRow {
        workspace: Workspace::Jobs,
        name: "Jobs",
        icon: Icon::Jobs,
        accent: |t| t.accent_jobs,
        ink: |t| t.jobs_ink,
        purpose: "What runs now, what waits next, and what ran lately.",
        toolbar: Toolbar::JobsBar,
        main: MainView::Jobs,
        left: &[],
        right: &[SidePanel::Jobs],
        machines_dock: false,
        debug: true,
        in_switcher: true,
        marker: jobs_marker,
        document: false,
    },
    WorkspaceRow {
        workspace: Workspace::Journal,
        name: "Journal",
        icon: Icon::Journal,
        accent: |t| t.accent_journal,
        ink: |t| t.journal_ink,
        purpose: "Every job you ever sent, and how it went.",
        toolbar: Toolbar::JournalBar,
        main: MainView::Journal,
        left: &[],
        right: &[SidePanel::Journal],
        machines_dock: false,
        debug: false,
        in_switcher: true,
        marker: no_marker,
        document: false,
    },
    WorkspaceRow {
        workspace: Workspace::Materials,
        name: "Materials",
        icon: Icon::Layers,
        accent: |t| t.accent_materials,
        ink: |t| t.materials_ink,
        purpose: "Every material with its best settings for your machine.",
        toolbar: Toolbar::MaterialsBar,
        main: MainView::Materials,
        left: &[],
        right: &[SidePanel::MaterialDetails],
        machines_dock: false,
        debug: false,
        in_switcher: true,
        marker: no_marker,
        document: false,
    },
    WorkspaceRow {
        workspace: Workspace::Machines,
        name: "Machines",
        icon: Icon::Machines,
        accent: |t| t.accent_machines,
        ink: |t| t.machines_ink,
        purpose: "Your machines, their plotter presets and their mats.",
        toolbar: Toolbar::MachinesBar,
        main: MainView::Machines,
        left: &[SidePanel::MachineList],
        right: &[],
        machines_dock: false,
        debug: true,
        in_switcher: true,
        marker: no_marker,
        document: false,
    },
];

fn no_marker(_: &FlatCraftApp) -> usize {
    0
}

/// What waits for the person in Jobs: what the app bar's indicator counts
/// as waiting (jobs at a start check or a folder pick, paused jobs, and
/// USB machines with a mark and no active job), so the two never disagree.
pub fn jobs_marker(app: &FlatCraftApp) -> usize {
    app.indicator_counts().waiting
}

/// The row of the workspace `w`.
pub fn row(w: Workspace) -> &'static WorkspaceRow {
    WORKSPACES
        .iter()
        .find(|r| r.workspace == w)
        .expect("every workspace has a row")
}

/// The current workspace's toolbar, right of the workspace tile.
pub fn toolbar(ui: &mut Ui, cx: &mut FrameCx<'_>) {
    row(cx.app.ui.workspace).toolbar.show(ui, cx);
}

/// The current workspace under the ribbon row, in the order egui's panel
/// nesting needs: the view's keys and state, the left panels, the right
/// panels (the first outermost), the Machines dock inside them, then the
/// main view.
pub fn show(ui: &mut Ui, cx: &mut FrameCx<'_>) {
    let row = row(cx.app.ui.workspace);
    row.main.before_panels(ui, cx);
    for &id in row.left {
        panel::show(ui, cx, id);
    }
    for &id in row.right {
        panel::show(ui, cx, id);
    }
    if row.machines_dock {
        // Left of the right panels or their rails, the whole height under
        // the ribbon; on Home at the window's right edge.
        panel::show(ui, cx, SidePanel::Machines);
    } else {
        // Not drawn here: no rect of an earlier frame stays behind.
        let none = panel::Shown {
            rail: None,
            panel: None,
        };
        (panel::panel(SidePanel::Machines).shown)(cx.app, none);
    }
    row.main.show(ui, cx);
}
