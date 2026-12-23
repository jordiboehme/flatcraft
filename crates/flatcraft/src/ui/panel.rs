//! The side panels from one table: the Objects panel and the Object and
//! Job panel of Layout, the Material card and the Plan panel of Prepare,
//! the Machines panel, the Jobs panel, the Details panel of the Journal,
//! the list of Machines and the details of Materials.
//! Each [`Panel`] says where it sits, its egui ids, its width, below which
//! window width it folds on its own, and how it draws its rail and its
//! content. [`show`] draws one of them, as a panel or as its rail.

use egui::{Rect, Ui};

use super::metrics;
use super::prepare::Snapshot;
use super::rails::{self, Side, SidePanel, Summary};
use super::{Action, FlatCraftApp};

/// What a frame's parts draw with: the app, the open document's snapshot
/// (None in a workspace whose row has no `document`), whether a modal
/// window is open, and the actions to apply after the frame.
pub struct FrameCx<'a> {
    pub app: &'a mut FlatCraftApp,
    /// The open document's snapshot: None on Home, in Jobs, in the
    /// Journal, in Materials and in Machines, the workspaces whose row has
    /// no `document`. Their panels and main views never read it (Materials
    /// takes one of its own); every other panel and main view expects one
    /// (a debug build asserts it).
    pub snap: Option<&'a Snapshot>,
    /// A modal window is open: it owns the keys.
    pub modal: bool,
    pub actions: &'a mut Vec<Action>,
}

/// Where a panel was drawn this frame: its rail or the open panel.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Shown {
    pub rail: Option<Rect>,
    pub panel: Option<Rect>,
}

/// One side panel.
pub struct Panel {
    pub id: SidePanel,
    pub side: Side,
    /// The name of the panel in the words of the tooltips.
    pub title: &'static str,
    /// What the sentences of its rail and its collapse button call it;
    /// `None`: "the <title> panel".
    pub called: Option<&'static str>,
    /// What the panel holds, for the hover cards of its rail and its
    /// collapse button.
    pub what: &'static str,
    /// What gets more room while it is folded, for the card of its collapse
    /// button.
    pub room: &'static str,
    /// The `Preferences` field that keeps the person's choice.
    pub pref_key: &'static str,
    /// The egui id of the open panel (egui keeps its width by it).
    pub egui_id: &'static str,
    /// The egui id of the rail.
    pub rail_id: &'static str,
    pub default_width: f32,
    /// The narrowest its edge drags it.
    pub min_width: f32,
    /// The room beside it that its edge never takes, once it is wider than
    /// `default_width`; 0: none is kept.
    pub leaves: f32,
    /// The panel folds on its own below this window width.
    pub auto_below: f32,
    pub margin: fn() -> egui::Margin,
    /// The rail's text and dot.
    pub summary: fn(&FrameCx<'_>) -> Summary,
    pub content: fn(&mut Ui, &mut FrameCx<'_>),
    /// Called after the panel or its rail is drawn.
    pub shown: fn(&mut FlatCraftApp, Shown),
}

/// The side panels, in the order of [`SidePanel`].
pub static PANELS: [Panel; rails::PANEL_COUNT] = [
    Panel {
        id: SidePanel::Objects,
        side: Side::Left,
        title: "Objects",
        called: None,
        what: "the list of everything on the mat and the project's notes",
        room: "the canvas",
        pref_key: "panel_objects",
        egui_id: "flatcraft-objects",
        rail_id: "flatcraft-objects-rail",
        default_width: metrics::LEFT_PANEL_W,
        min_width: metrics::PANEL_MIN_W,
        leaves: 0.0,
        auto_below: rails::LEFT_BELOW,
        margin: metrics::panel_margin,
        summary: objects_summary,
        content: objects_content,
        shown: no_shown,
    },
    Panel {
        id: SidePanel::Settings,
        side: Side::Right,
        title: "Object and Job",
        called: None,
        what: "the settings of the selected object and the job: line mode, plotter, mat, material, speed and force",
        room: "the canvas",
        pref_key: "panel_settings",
        egui_id: "flatcraft-settings",
        rail_id: "flatcraft-settings-rail",
        default_width: metrics::RIGHT_PANEL_W,
        min_width: metrics::PANEL_MIN_W,
        leaves: 0.0,
        auto_below: rails::RIGHT_BELOW,
        margin: settings_margin,
        summary: settings_summary,
        content: settings_content,
        shown: no_shown,
    },
    Panel {
        id: SidePanel::Cut,
        side: Side::Right,
        title: "Plan",
        called: None,
        what: "the hints for this job, its details and the Send button",
        room: "the canvas",
        pref_key: "panel_cut",
        egui_id: "flatcraft-cut-panel",
        rail_id: "flatcraft-cut-panel-rail",
        default_width: metrics::RIGHT_PANEL_W,
        min_width: metrics::PANEL_MIN_W,
        leaves: 0.0,
        auto_below: rails::RIGHT_BELOW,
        margin: metrics::panel_margin,
        summary: cut_summary,
        content: cut_content,
        shown: no_shown,
    },
    Panel {
        id: SidePanel::Machines,
        side: Side::Right,
        title: "Machines",
        called: None,
        what: "what each machine is doing, its jobs and the way to manage your machines",
        room: "the canvas",
        pref_key: "panel_machines",
        egui_id: "flatcraft-machines-panel",
        rail_id: "flatcraft-machines-rail",
        default_width: metrics::MACHINES_PANEL_W,
        min_width: metrics::PANEL_MIN_W,
        leaves: 0.0,
        auto_below: rails::MACHINES_BELOW,
        margin: metrics::panel_margin,
        summary: machines_summary,
        content: machines_content,
        shown: super::machines_panel::shown,
    },
    Panel {
        id: SidePanel::Jobs,
        side: Side::Right,
        title: "Jobs",
        called: None,
        what: "every job: what runs now, what waits its turn, and the latest ones that ended",
        room: "the canvas",
        pref_key: "panel_jobs",
        egui_id: "flatcraft-jobs-panel",
        rail_id: "flatcraft-jobs-rail",
        default_width: metrics::JOBS_PANEL_W,
        min_width: metrics::JOBS_PANEL_MIN_W,
        leaves: 0.0,
        auto_below: rails::RIGHT_BELOW,
        margin: metrics::panel_margin,
        summary: super::jobs::panel::summary,
        content: super::jobs::panel::content,
        shown: no_shown,
    },
    Panel {
        id: SidePanel::Journal,
        side: Side::Right,
        title: "Details",
        called: None,
        what: "how the picked job was made: its file, its settings, how it went and your notes",
        room: "the table",
        pref_key: "panel_journal",
        egui_id: "flatcraft-journal-panel",
        rail_id: "flatcraft-journal-rail",
        default_width: metrics::JOURNAL_PANEL_W,
        min_width: metrics::JOURNAL_PANEL_MIN_W,
        leaves: super::journal::table::MIN_W,
        auto_below: rails::JOURNAL_BELOW,
        margin: metrics::panel_margin,
        summary: super::journal::detail::summary,
        content: super::journal::detail::content,
        shown: super::journal::detail::shown,
    },
    Panel {
        id: SidePanel::MachineList,
        side: Side::Left,
        title: super::machines::list::TITLE,
        called: Some("the machine list"),
        what: "your machines, with what each one is doing",
        room: "the picked machine",
        pref_key: "panel_machine_list",
        egui_id: "flatcraft-machine-list",
        rail_id: "flatcraft-machine-list-rail",
        default_width: metrics::LEFT_PANEL_W,
        min_width: metrics::PANEL_MIN_W,
        leaves: 0.0,
        auto_below: rails::LEFT_BELOW,
        margin: metrics::panel_margin,
        summary: super::machines::list::summary,
        content: super::machines::list::content,
        shown: no_shown,
    },
    Panel {
        id: SidePanel::MaterialDetails,
        side: Side::Right,
        title: super::materials_window::text::DETAILS_TITLE,
        called: Some("the material details"),
        what: "the picked material: your setting, what FlatCraft suggests, its facts, your notes and every cut",
        room: "the list or the graph",
        pref_key: "panel_material_details",
        egui_id: "flatcraft-material-details",
        rail_id: "flatcraft-material-details-rail",
        default_width: metrics::RIGHT_PANEL_W,
        min_width: metrics::PANEL_MIN_W,
        leaves: 0.0,
        auto_below: rails::RIGHT_BELOW,
        margin: metrics::panel_margin,
        summary: super::materials_window::detail_summary,
        content: super::materials_window::detail_content,
        shown: no_shown,
    },
    Panel {
        id: SidePanel::Material,
        side: Side::Left,
        title: super::material_card::TITLE,
        called: None,
        what: "the material of this step: its values, your last good cut and the force ladder",
        room: "the canvas",
        pref_key: "panel_material",
        egui_id: "flatcraft-material-card",
        rail_id: "flatcraft-material-card-rail",
        default_width: metrics::LEFT_PANEL_W,
        min_width: metrics::PANEL_MIN_W,
        leaves: super::material_card::LEAVES,
        auto_below: rails::LEFT_BELOW,
        margin: metrics::panel_margin,
        summary: super::material_card::summary,
        content: super::material_card::content,
        shown: no_shown,
    },
];

/// The table row of the panel `id`: [`PANELS`] is in the order of
/// [`SidePanel::index`].
pub fn panel(id: SidePanel) -> &'static Panel {
    &PANELS[id.index()]
}

/// Draws the panel `id` docked on its side of `ui`'s remaining room, or
/// its rail while it is collapsed. A click on the rail opens it.
pub fn show(ui: &mut Ui, cx: &mut FrameCx<'_>, id: SidePanel) {
    let p = panel(id);
    let t = cx.app.tokens;
    let shown = if cx.app.ui.prepare.panels.collapsed(id) {
        let summary = (p.summary)(cx);
        let (clicked, rail) = rails::show_rail_at(ui, id, p.side, &t, &summary);
        if clicked {
            cx.app.ui.prepare.panels.set_collapsed(id, false);
        }
        Shown {
            rail: Some(rail),
            panel: None,
        }
    } else {
        let frame = match p.side {
            Side::Left => egui::Panel::left(p.egui_id),
            Side::Right => egui::Panel::right(p.egui_id),
        };
        let widest = (ui.available_width() - p.leaves).max(p.default_width);
        let shown = frame
            .resizable(true)
            .default_size(p.default_width)
            .min_size(p.min_width)
            .max_size(widest)
            .frame(egui::Frame::new().fill(t.panel).inner_margin((p.margin)()))
            .show(ui, |ui| {
                rails::panel_body(ui, |ui| (p.content)(ui, cx));
            });
        Shown {
            rail: None,
            panel: Some(shown.response.rect),
        }
    };
    (p.shown)(cx.app, shown);
}

fn no_shown(_: &mut FlatCraftApp, _: Shown) {}

/// No right margin: the inspector keeps the panel's padding itself, and
/// its scroll bar sits in it.
fn settings_margin() -> egui::Margin {
    egui::Margin {
        right: 0,
        ..metrics::panel_margin()
    }
}

/// A rail with nothing to say: a document's panel drawn without one (a
/// release build's fallback).
fn empty() -> Summary {
    Summary {
        parts: Vec::new(),
        dot: None,
        filter: None,
    }
}

fn objects_summary(cx: &FrameCx<'_>) -> Summary {
    let Some(snap) = cx.snap else {
        debug_assert!(false, "this rail draws only with a snapshot");
        return empty();
    };
    let filter = super::objects::filter_text(&cx.app.ui.prepare, snap);
    rails::objects_summary_filtered(snap, filter)
}

fn settings_summary(cx: &FrameCx<'_>) -> Summary {
    let Some(snap) = cx.snap else {
        debug_assert!(false, "this rail draws only with a snapshot");
        return empty();
    };
    rails::settings_summary(snap, rails::job_dot(snap, Some(&cx.app.ui.cut)))
}

fn cut_summary(cx: &FrameCx<'_>) -> Summary {
    let Some(snap) = cx.snap else {
        debug_assert!(false, "this rail draws only with a snapshot");
        return empty();
    };
    let dot = rails::job_dot(snap, Some(&cx.app.ui.cut));
    rails::cut_summary(&super::cut::send_label(snap), dot)
}

fn machines_summary(cx: &FrameCx<'_>) -> Summary {
    rails::machines_summary(cx.app.indicator_counts())
}

fn objects_content(ui: &mut Ui, cx: &mut FrameCx<'_>) {
    let Some(snap) = cx.snap else {
        debug_assert!(false, "this panel draws only with a snapshot");
        return;
    };
    let t = cx.app.tokens;
    super::objects::show(ui, &mut cx.app.ui.prepare, snap, &t, cx.actions);
}

fn settings_content(ui: &mut Ui, cx: &mut FrameCx<'_>) {
    let Some(snap) = cx.snap else {
        debug_assert!(false, "this panel draws only with a snapshot");
        return;
    };
    let t = cx.app.tokens;
    let app = &mut *cx.app;
    let dot = rails::job_dot(snap, Some(&app.ui.cut));
    super::inspector::show(ui, &mut app.ui.prepare, snap, dot, &t, cx.actions);
}

fn cut_content(ui: &mut Ui, cx: &mut FrameCx<'_>) {
    let Some(snap) = cx.snap else {
        debug_assert!(false, "this panel draws only with a snapshot");
        return;
    };
    super::cut::cut_panel(ui, cx.app, snap, cx.actions);
}

fn machines_content(ui: &mut Ui, cx: &mut FrameCx<'_>) {
    super::machines_panel::content(ui, cx.app);
}
