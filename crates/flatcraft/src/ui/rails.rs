//! Collapsible side panels. Every side panel (the Layout Objects panel,
//! the Layout Object and Job panel, the Prepare workspace's stage panel, the
//! Machines panel, the Jobs panel and the Details panel of the Journal)
//! has a chevron in its header that
//! collapses it into a [`RAIL_W`] wide rail. The rail is one button: a click anywhere on it
//! opens the panel again.
//! It shows the arrow, a state dot (right rails), and a one-line summary
//! turned on its side, starting right under the arrow. The left rail reads
//! bottom to top, the right rails top to bottom. A summary that is too long
//! ends in "..." (the tooltip holds all of it), measured so it never runs
//! into the dot or the arrow.
//!
//! A panel also collapses on its own when the window is narrow
//! ([`auto_collapsed`]). What the person chose by hand ([`PanelUser`]) wins
//! over the width until the person uses the opposite control, and is kept
//! in the preferences.

use egui::epaint::TextShape;
use egui::text::{LayoutJob, TextFormat};
use egui::{Color32, Pos2, Rect, Sense, Stroke, Ui, vec2};
use flatcraft_core::document::CutMode;
use flatcraft_engine::prefs::{PanelUser, Preferences};

use super::cut::CutState;
use super::fonts;
use super::groups;
use super::icons::{self, Icon};
use super::machines_panel::Counts;
use super::prepare::Snapshot;
use super::settings::set_name;
use super::theme::Tokens;

/// The width of a rail, in points.
pub const RAIL_W: f32 = 28.0;
/// The right panels collapse on their own below this window width. In Prepare
/// a compact Send stays on the canvas then (`cut::compact_send`).
pub const RIGHT_BELOW: f32 = 1100.0;
/// The Objects panel collapses on its own below this window width: before
/// the right panel, which holds the job and the main action.
pub const LEFT_BELOW: f32 = 1240.0;
/// The Machines panel collapses on its own below this window width: first
/// of all, before the Objects panel and the right panel.
pub const MACHINES_BELOW: f32 = 1600.0;

/// The Details panel of the Journal never folds on its own: this is the
/// width of the smallest window (`MIN_WINDOW`).
pub const JOURNAL_BELOW: f32 = 900.0;

/// How many side panels there are.
pub const PANEL_COUNT: usize = 8;

/// Which side panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SidePanel {
    /// Layout, left.
    Objects,
    /// Layout, right: Object and Job.
    Settings,
    /// Prepare, right: the Plan panel (hints, details and Send).
    Cut,
    /// What each machine is doing, left of the right panel.
    Machines,
    /// Jobs, right: every job, grouped Now, Next and Recent.
    Jobs,
    /// Journal, right: the details of the picked job.
    Journal,
    /// Machines, left: the list of your machines.
    MachineList,
    /// Materials, right: the details of the picked material.
    MaterialDetails,
}

impl SidePanel {
    /// Its place in [`super::panel::PANELS`] and in the collapse flags.
    pub fn index(self) -> usize {
        match self {
            SidePanel::Objects => 0,
            SidePanel::Settings => 1,
            SidePanel::Cut => 2,
            SidePanel::Machines => 3,
            SidePanel::Jobs => 4,
            SidePanel::Journal => 5,
            SidePanel::MachineList => 6,
            SidePanel::MaterialDetails => 7,
        }
    }

    /// The name of the panel in the words of the tooltips.
    pub fn title(self) -> &'static str {
        super::panel::panel(self).title
    }

    /// The panel in a sentence: "the Objects panel", "the machine list".
    fn called(self) -> String {
        match super::panel::panel(self).called {
            Some(called) => called.to_string(),
            None => format!("the {} panel", self.title()),
        }
    }

    fn what(self) -> &'static str {
        super::panel::panel(self).what
    }
}

/// Whether the window is too narrow for the panel, so it collapses on its
/// own.
pub fn auto_collapsed(kind: SidePanel, window_w: f32) -> bool {
    window_w < super::panel::panel(kind).auto_below
}

/// The collapse state of the side panels: what the person chose, and the
/// window the panels follow when they chose nothing.
#[derive(Debug, Clone, PartialEq)]
pub struct Panels {
    users: [PanelUser; PANEL_COUNT],
    saved: [PanelUser; PANEL_COUNT],
    /// The window width of this frame, in points.
    pub window_w: f32,
    /// A tool card is open (Layout). It sits on top of the inspector, so
    /// the Object and Job panel shows while it is open, whatever the width
    /// and the person's choice. Never stored: the choice stays as it was.
    pub card_open: bool,
    /// A start check or a folder to pick waits in Jobs: the Jobs panel
    /// shows whatever the width and the person's choice, so the wait is never missed. Never
    /// stored: the choice stays as it was.
    pub jobs_wait: bool,
}

impl Default for Panels {
    fn default() -> Self {
        Self {
            users: [PanelUser::None; PANEL_COUNT],
            saved: [PanelUser::None; PANEL_COUNT],
            window_w: 1400.0,
            card_open: false,
            jobs_wait: false,
        }
    }
}

impl Panels {
    /// The stored choices, in the order of [`SidePanel::index`].
    fn read(p: &Preferences) -> [PanelUser; PANEL_COUNT] {
        [
            p.panel_objects,
            p.panel_settings,
            p.panel_cut,
            p.panel_machines,
            p.panel_jobs,
            p.panel_journal,
            p.panel_machine_list,
            p.panel_material_details,
        ]
    }

    /// The choices stored in the preferences.
    pub fn from_prefs(p: &Preferences) -> Self {
        let users = Self::read(p);
        Self {
            users,
            saved: users,
            ..Self::default()
        }
    }

    pub fn user(&self, kind: SidePanel) -> PanelUser {
        self.users[kind.index()]
    }

    /// Whether the panel shows as a rail now.
    pub fn collapsed(&self, kind: SidePanel) -> bool {
        if kind == SidePanel::Settings && self.card_open {
            return false;
        }
        if kind == SidePanel::Jobs && self.jobs_wait {
            return false;
        }
        match self.user(kind) {
            PanelUser::Collapsed => true,
            PanelUser::Open => false,
            PanelUser::None => auto_collapsed(kind, self.window_w),
        }
    }

    /// The person collapsed (the chevron) or opened (the rail) the panel. The
    /// choice is kept only when it differs from what the window width
    /// gives.
    pub fn set_collapsed(&mut self, kind: SidePanel, collapsed: bool) {
        // A choice the window width would make anyway is no choice: the
        // panel follows the width again.
        let auto = auto_collapsed(kind, self.window_w);
        self.users[kind.index()] = if collapsed == auto {
            PanelUser::None
        } else if collapsed {
            PanelUser::Collapsed
        } else {
            PanelUser::Open
        };
    }

    /// The ribbon toggle: the opposite of what shows now.
    pub fn toggle(&mut self, kind: SidePanel) {
        let now = self.collapsed(kind);
        self.set_collapsed(kind, !now);
    }

    /// The choices when they changed since they were last stored; the
    /// caller stores them in the preferences.
    pub fn take_changed(&mut self) -> Option<[PanelUser; PANEL_COUNT]> {
        (self.users != self.saved).then(|| {
            self.saved = self.users;
            self.users
        })
    }

    /// Takes the stored choices of `p` (the Settings window applied them),
    /// keeping the window width. They count as stored, so nothing is
    /// written back.
    pub fn adopt(&mut self, p: &Preferences) {
        self.users = Self::read(p);
        self.saved = self.users;
    }

    /// Stores the choices in a preferences value.
    pub fn write(users: [PanelUser; PANEL_COUNT], p: &mut Preferences) {
        [
            p.panel_objects,
            p.panel_settings,
            p.panel_cut,
            p.panel_machines,
            p.panel_jobs,
            p.panel_journal,
            p.panel_machine_list,
            p.panel_material_details,
        ] = users;
    }
}

// ---------------------------------------------------------------- state dot

/// How the job stands, for the dot of a right rail; on the left rail,
/// that the project has notes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dot {
    Ready,
    Warning,
    Nothing,
    /// The project has notes (the Objects rail).
    Notes,
    /// The job is ready, but the quiet quality check found spots worth a
    /// look (see `simulate::SimState::quality`).
    Quality,
    /// A job is running (the Machines rail).
    Cutting,
    /// A job waits for the person (the Machines rail).
    WaitsForYou,
}

impl Dot {
    /// What the dot says.
    pub fn label(self) -> &'static str {
        match self {
            Dot::Ready => "Ready to send",
            Dot::Warning => "The job has warnings",
            Dot::Nothing => "Nothing to send",
            Dot::Notes => "Has notes",
            Dot::Quality => "The simulation found spots worth a look",
            Dot::Cutting => "A job is running",
            Dot::WaitsForYou => "A job waits for you",
        }
    }

    pub fn colour(self, t: &Tokens) -> Color32 {
        match self {
            Dot::Ready => t.ok,
            Dot::Warning => t.warn,
            Dot::Nothing => t.text_dim,
            Dot::Notes => t.accent_layout,
            Dot::Quality => t.warn,
            Dot::Cutting => t.accent_cut,
            Dot::WaitsForYou => t.warn,
        }
    }
}

/// The one rule for the state dot, used by the Layout and the Prepare rails.
///
/// Grey: no visible object is set to be cut ("Nothing to send"). Amber: a
/// real problem of the job: no plotter or material, a plotter or mat
/// problem, a cut object outside the cutting area, a job too large for the
/// roll, or a warning of the
/// job builder that is not the person's own choice. A hidden or a skipped
/// object is the person's choice and never turns it amber. Amber too
/// ([`Dot::Quality`]), for a job that is otherwise ready, when the quiet
/// quality check of the current state found spots worth a look. Green:
/// otherwise.
///
/// The job is not built for the dot. Layout reads what its snapshot
/// already knows; the Prepare workspace passes its plan (`cut`), which is the
/// job builder's own answer (`JobResult::problem_warnings`,
/// `BuildFailure::nothing_to_cut`) and also sees problems the snapshot
/// cannot, such as a filled path too thin to cut.
pub fn job_dot(snap: &Snapshot, cut: Option<&CutState>) -> Dot {
    let dot = plan_dot(snap, cut);
    match cut {
        Some(cut)
            if dot == Dot::Ready
                && matches!(cut.sim.quality(snap), super::simulate::Quality::Found(_)) =>
        {
            Dot::Quality
        }
        _ => dot,
    }
}

/// [`job_dot`] without the quality check.
fn plan_dot(snap: &Snapshot, cut: Option<&CutState>) -> Dot {
    if let Some(cut) = cut
        && let Some(plan) = &cut.plan
    {
        return match plan {
            Ok(job) if job.problem_warnings() == 0 => Dot::Ready,
            Ok(_) => Dot::Warning,
            Err(_) if cut.nothing_to_cut => Dot::Nothing,
            Err(_) if cut.export_only(snap) => Dot::Ready,
            Err(_) => Dot::Warning,
        };
    }
    if !snap.objects.iter().any(|o| o.is_cut()) {
        return Dot::Nothing;
    }
    if snap.plotter.is_none()
        || snap.material.is_none()
        || snap.profile_problem.is_some()
        || snap.mat_warning.is_some()
        || snap.outside_area() > 0
        || snap.too_large().is_some()
    {
        return Dot::Warning;
    }
    Dot::Ready
}

// ---------------------------------------------------------------- summaries

/// What a rail says: the parts of its text, the first one in semibold.
#[derive(Debug, Clone, PartialEq)]
pub struct Summary {
    pub parts: Vec<String>,
    pub dot: Option<Dot>,
    /// The Objects list is filtered by this text: the rail says
    /// "filtered" and its card explains it.
    pub filter: Option<String>,
}

impl Summary {
    /// The parts joined with " · ", and the dot's words after them. The
    /// tooltip and the accessible name hold this.
    pub fn full(&self) -> String {
        let mut text = self.parts.join(" · ");
        if let Some(d) = self.dot {
            if !text.is_empty() {
                text.push_str(" · ");
            }
            text.push_str(d.label());
        }
        text
    }
}

fn count(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// The Objects rail: "<n> objects", then the counts that are not zero,
/// and a dot when the project has notes (a description alone is none).
pub fn objects_summary(snap: &Snapshot) -> Summary {
    let mut parts = vec![count(snap.objects.len(), "object", "objects")];
    let selected = snap.selection.len();
    let skipped = snap.objects.iter().filter(|o| !o.cut_enabled).count();
    let hidden = snap.objects.iter().filter(|o| !o.visible).count();
    for (n, what) in [
        (selected, "selected"),
        (skipped, "skipped"),
        (hidden, "hidden"),
    ] {
        if n > 0 {
            parts.push(format!("{n} {what}"));
        }
    }
    let dot = (!snap.notes.trim().is_empty()).then_some(Dot::Notes);
    Summary {
        parts,
        dot,
        filter: None,
    }
}

/// The word the Objects rail adds while the list is filtered.
pub const FILTERED: &str = "filtered";

/// [`objects_summary`] while the Objects list is filtered by `filter`
/// (nothing changes when it is empty): "filtered" right after the object
/// count.
pub fn objects_summary_filtered(snap: &Snapshot, filter: &str) -> Summary {
    let mut s = objects_summary(snap);
    let f = filter.trim();
    if !f.is_empty() {
        // Right after the count, so a rail cut short never drops it.
        s.parts.insert(1, FILTERED.to_string());
        s.filter = Some(f.to_string());
    }
    s
}

/// What the rail's card adds while the Objects list is filtered.
pub fn filtered_note(filter: &str) -> String {
    format!("The list is filtered by \"{filter}\".")
}
pub const FILTERED_MORE: &str = "Press Esc in the filter field to see every row again. The filter changes nothing on the mat and nothing in the selection.";

/// The card of a rail: what a click opens, and what the panel says now. Its
/// parts stand between commas here, the state of the job has a sentence of
/// its own.
pub fn rail_card(kind: SidePanel, summary: &Summary) -> String {
    let mut card = format!("Opens {} with {}.", kind.called(), kind.what());
    if !summary.parts.is_empty() {
        let now = summary.parts.join(", ");
        card = groups::with_note(&card, &format!("\n\nNow: {now}."));
    }
    if let Some(dot) = summary.dot {
        card = groups::with_note(&card, &format!(" {}.", dot.label()));
    }
    if let Some(filter) = &summary.filter {
        card = groups::with_more(&card, FILTERED_MORE);
        card = groups::with_note(&card, &format!(" {}", filtered_note(filter)));
    }
    card
}

fn mode_word(m: CutMode) -> &'static str {
    super::settings::mode_name(m)
}

/// The Object and Job rail: the selection as the inspector's heading names
/// it, with its cut mode ("Star: Object outlines", "2 objects: mixed"),
/// then the job line's parts: plotter, material, mat and strategy.
pub fn settings_summary(snap: &Snapshot, dot: Dot) -> Summary {
    let mut parts = Vec::new();
    let selected: Vec<_> = snap.selected().collect();
    if let Some(first) = selected.first() {
        let mode = if selected.iter().all(|o| o.cut.mode == first.cut.mode) {
            mode_word(first.cut.mode)
        } else {
            "mixed"
        };
        let (title, _) = super::inspector::object::heading(snap);
        parts.push(format!("{title}: {mode}"));
    }
    let job = super::inspector::job::summary(snap, dot, false);
    parts.extend([
        job.plotter_short.unwrap_or(job.plotter),
        job.material,
        job.mat,
        job.strategy,
    ]);
    Summary {
        parts,
        dot: Some(dot),
        filter: None,
    }
}

/// The Prepare workspace rail: where the job goes ("Send to File Output"),
/// and the job's state dot.
pub fn cut_summary(send: &str, dot: Dot) -> Summary {
    Summary {
        parts: vec![send.to_string()],
        dot: Some(dot),
        filter: None,
    }
}

/// The Machines rail: the indicator's words ("Machines", "1 cutting",
/// "1 cutting · 1 waiting for you"), and an amber dot while a job waits
/// for the person, else the cut colour while a job runs.
pub fn machines_summary(counts: Counts) -> Summary {
    let dot = if counts.waiting > 0 {
        Some(Dot::WaitsForYou)
    } else if counts.cutting > 0 {
        Some(Dot::Cutting)
    } else {
        None
    };
    Summary {
        parts: vec![super::machines_panel::indicator_label(&counts)],
        dot,
        filter: None,
    }
}

// ---------------------------------------------------------------- drawing

/// The side a panel sits on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
}

const PAD: f32 = 6.0;
const DOT: f32 = 9.0;
const ARROW: f32 = 16.0;
const GAP: f32 = 8.0;
const FONT: f32 = 12.0;

/// One run of rail text.
struct Run {
    text: String,
    format: TextFormat,
}

fn runs(parts: &[String], t: &Tokens) -> Vec<Run> {
    let mut out = Vec::new();
    let format = |font, color| TextFormat {
        font_id: font,
        color,
        ..Default::default()
    };
    for (i, p) in parts.iter().enumerate() {
        if i > 0 {
            out.push(Run {
                text: " \u{b7} ".into(),
                format: format(egui::FontId::proportional(FONT), t.text_dim),
            });
        }
        let font = if i == 0 {
            fonts::semibold(FONT)
        } else {
            egui::FontId::proportional(FONT)
        };
        out.push(Run {
            text: p.clone(),
            format: format(font, t.text),
        });
    }
    out
}

/// The text of the first `n` characters of `runs`, with "..." after it
/// when it is cut.
fn job_of(runs: &[Run], n: usize, total: usize) -> LayoutJob {
    let mut job = LayoutJob::default();
    let mut left = n;
    let mut last = None;
    for r in runs {
        if left == 0 {
            break;
        }
        let len = r.text.chars().count();
        let take = len.min(left);
        let text: String = r.text.chars().take(take).collect();
        job.append(&text, 0.0, r.format.clone());
        last = Some(r.format.clone());
        left -= take;
    }
    if n < total {
        let f = last.unwrap_or_else(|| runs[0].format.clone());
        job.append("...", 0.0, f);
    }
    job
}

/// The rail's text as a galley no wider than `avail`: the whole text, or
/// the longest start of it that fits with "..." after it. `None` when not
/// even "..." fits.
fn fit(ui: &Ui, parts: &[String], t: &Tokens, avail: f32) -> Option<std::sync::Arc<egui::Galley>> {
    let runs = runs(parts, t);
    if runs.is_empty() {
        return None;
    }
    let total: usize = runs.iter().map(|r| r.text.chars().count()).sum();
    let galley = |n: usize| ui.painter().layout_job(job_of(&runs, n, total));
    let full = galley(total);
    if full.size().x <= avail {
        return Some(full);
    }
    // The widest start that fits: the width only grows with the length.
    let (mut lo, mut hi) = (0, total);
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        if galley(mid).size().x <= avail {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    let g = galley(lo);
    (g.size().x <= avail).then_some(g)
}

/// The geometry of a rail, in points: the arrow, the dot (right rails) and
/// the room left for the text, all in one column.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RailLayout {
    pub arrow: Rect,
    pub dot: Option<Pos2>,
    /// Where the text starts (its top) and how long it may be.
    pub text_top: f32,
    pub text_len: f32,
}

pub fn layout(rect: Rect, has_dot: bool) -> RailLayout {
    let cx = rect.center().x;
    let arrow = Rect::from_center_size(
        Pos2::new(cx, rect.top() + PAD + ARROW / 2.0),
        vec2(ARROW, ARROW),
    );
    let mut y = arrow.bottom() + GAP;
    let dot = has_dot.then(|| {
        let c = Pos2::new(cx, y + DOT / 2.0);
        y += DOT + GAP;
        c
    });
    RailLayout {
        arrow,
        dot,
        text_top: y,
        text_len: (rect.bottom() - PAD - y).max(0.0),
    }
}

/// Paints the rail into `rect` and returns its response. The text is laid
/// out, measured and cut to fit, then painted turned by 90 degrees.
fn paint_rail(
    ui: &mut Ui,
    rect: Rect,
    side: Side,
    t: &Tokens,
    summary: &Summary,
    name: &str,
) -> egui::Response {
    let id = ui.scope_id().with(("rail", name));
    let resp = ui.interact(rect, id, Sense::click());
    let hovered = resp.hovered() || resp.has_focus();
    let fill = if hovered {
        t.rail.lerp_to_gamma(t.text, 0.08)
    } else {
        t.rail
    };
    let p = ui.painter_at(rect);
    p.rect_filled(rect, 0.0, fill);
    let edge = Stroke::new(1.0, t.text_dim.gamma_multiply(0.35));
    match side {
        Side::Left => p.vline(rect.right() - 0.5, rect.y_range(), edge),
        Side::Right => p.vline(rect.left() + 0.5, rect.y_range(), edge),
    };
    if resp.has_focus() {
        p.rect_stroke(
            rect.shrink(1.0),
            0.0,
            Stroke::new(2.0, t.accent_layout),
            egui::StrokeKind::Inside,
        );
    }
    let lay = layout(rect, summary.dot.is_some());
    let arrow = match side {
        Side::Left => Icon::ChevronRight,
        Side::Right => Icon::ChevronLeft,
    };
    let tex = icons::texture_colored(ui.ctx(), arrow, ARROW, t.text_dim);
    p.image(
        tex.id(),
        lay.arrow,
        Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
        Color32::WHITE,
    );
    if let (Some(c), Some(dot)) = (lay.dot, summary.dot) {
        p.circle_filled(c, DOT / 2.0, dot.colour(t));
    }
    if let Some(galley) = fit(ui, &summary.parts, t, lay.text_len) {
        let (w, h) = (galley.size().x, galley.size().y);
        let cx = rect.center().x;
        // The left rail reads bottom to top, the right ones top to bottom;
        // both sit at the top, right under the arrow.
        let (pos, angle) = match side {
            Side::Left => (
                Pos2::new(cx - h / 2.0, lay.text_top + w),
                -std::f32::consts::FRAC_PI_2,
            ),
            Side::Right => (
                Pos2::new(cx + h / 2.0, lay.text_top),
                std::f32::consts::FRAC_PI_2,
            ),
        };
        p.add(TextShape::new(pos, galley, t.text).with_angle(angle));
    }
    resp
}

/// Draws a collapsed panel as a rail in its own panel. Returns whether
/// the person clicked it (open the panel) and where the rail was drawn.
pub fn show_rail_at(
    ui: &mut Ui,
    kind: SidePanel,
    side: Side,
    t: &Tokens,
    summary: &Summary,
) -> (bool, Rect) {
    let id = super::panel::panel(kind).rail_id;
    let panel = match side {
        Side::Left => egui::Panel::left(id),
        Side::Right => egui::Panel::right(id),
    };
    let name = format!("Open {}. {}", kind.called(), summary.full());
    let mut clicked = false;
    let shown = panel
        .exact_size(RAIL_W)
        .resizable(false)
        .frame(egui::Frame::new())
        .show(ui, |ui| {
            let rect = ui.max_rect();
            let resp = paint_rail(ui, rect, side, t, summary, kind.title());
            resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name.as_str()));
            set_name(ui, &resp, &name);
            let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
            groups::card(
                &resp,
                &format!("Open {}", kind.called()),
                &rail_card(kind, summary),
                None,
                false,
            );
            clicked = resp.clicked();
        });
    (clicked, shown.response.rect)
}

/// The content of a resizable side panel, held to the panel's width.
///
/// A resizable egui panel takes the width its content used as its new
/// width. Content that asks for a little more than the room it has (a
/// field with a unit measured a fraction too narrow, a label rounded up
/// to the pixel grid) would make the panel grow on every frame, so with
/// every pointer move, until it fills the window. Here the content draws
/// in a child that is clipped to the panel, and the panel only learns its
/// height: what over-asks is cut off at the edge instead.
pub fn panel_body<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    let w = ui.available_width();
    let rect = Rect::from_min_size(ui.cursor().min, vec2(w, ui.available_height()));
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .id_salt("flatcraft-panel-body")
            .max_rect(rect)
            .layout(*ui.layout()),
    );
    // The clip reaches a little past the content on every side, so the
    // focus ring and the hover stroke of a control at the edge (a footer
    // button at the foot) are not cut; never past the panel's own clip.
    let clip = rect.expand(super::metrics::SPACE_2);
    child.set_clip_rect(ui.clip_rect().intersect(clip));
    let r = add(&mut child);
    let used = Rect::from_min_size(rect.min, vec2(w, child.min_rect().height()));
    ui.advance_cursor_after_rect(used);
    r
}

/// The accessible name of the button that collapses the panel `kind`.
pub fn collapse_name(kind: SidePanel) -> String {
    format!("Collapse {}", kind.called())
}

/// The hover card of the button that collapses the panel `kind`.
pub fn collapse_card(kind: SidePanel) -> String {
    format!(
        "Folds this panel into a thin strip to give {} more room.\nThe strip still shows a short summary. Click it to open the panel again. This is {}.",
        super::panel::panel(kind).room,
        kind.what()
    )
}

/// The button in a panel's header that collapses the panel into its
/// rail: a compact button with the panel-close icon of its side. Returns
/// true when clicked. Put it at the right end of the header row with
/// [`header`]. `why` dims it and says why on its card.
pub fn collapse_button(ui: &mut Ui, kind: SidePanel, side: Side, why: Option<&str>) -> bool {
    if why.is_some() {
        let dimmed = egui::UiBuilder::new().disabled();
        return ui
            .scope_builder(dimmed, |ui| collapse_button_ui(ui, kind, side, why))
            .inner;
    }
    collapse_button_ui(ui, kind, side, None)
}

fn collapse_button_ui(ui: &mut Ui, kind: SidePanel, side: Side, why: Option<&str>) -> bool {
    let icon = match side {
        Side::Left => Icon::PanelLeftClose,
        Side::Right => Icon::PanelRightClose,
    };
    let name = collapse_name(kind);
    let b = super::metrics::ICON_BUTTON;
    let (rect, resp) = ui.allocate_exact_size(vec2(b, b), egui::Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, why.is_none(), &name));
    set_name(ui, &resp, &name);
    if ui.is_rect_visible(rect) {
        // Hover is a light fill, and the icon in the text colour.
        let t = Tokens::of(ui.visuals());
        let lit = why.is_none() && (resp.hovered() || resp.has_focus());
        if lit {
            ui.painter().rect_filled(rect, t.radius, t.surface);
        }
        let ink = if lit { t.text } else { t.text_dim };
        let size = super::metrics::ICON_COMPACT;
        let tex = icons::texture_colored(ui.ctx(), icon, size, ink);
        ui.painter().image(
            tex.id(),
            Rect::from_center_size(rect.center(), vec2(size, size)),
            Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
            Color32::WHITE,
        );
    }
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    groups::card(&resp, &name, &collapse_card(kind), why, false);
    why.is_none() && resp.clicked()
}

/// A panel's heading with the collapse chevron at the right end. Returns
/// true when the chevron was clicked.
pub fn header(ui: &mut Ui, kind: SidePanel, side: Side, heading: &str) -> bool {
    header_with_note(ui, kind, side, heading, None)
}

/// [`header`] with a dimmed note between the heading and the chevron
/// (its text and its hover card): a state that comes and goes sits in
/// the header's one line, cut short when it does not fit.
pub fn header_with_note(
    ui: &mut Ui,
    kind: SidePanel,
    side: Side,
    heading: &str,
    note: Option<(&str, &str)>,
) -> bool {
    header_with_buttons(ui, kind, side, heading, note, |_| {})
}

/// [`header_with_note`] with buttons of the panel's own (`buttons`, drawn
/// right to left) between the note and the chevron.
pub fn header_with_buttons(
    ui: &mut Ui,
    kind: SidePanel,
    side: Side,
    heading: &str,
    note: Option<(&str, &str)>,
    buttons: impl FnOnce(&mut Ui),
) -> bool {
    header_row(ui, kind, side, heading, note, None, buttons)
}

/// [`header`] of a panel that has to stay open now: `why` dims the
/// chevron and says so on its card. `None`: as [`header`].
pub fn header_held(
    ui: &mut Ui,
    kind: SidePanel,
    side: Side,
    heading: &str,
    why: Option<&str>,
) -> bool {
    header_row(ui, kind, side, heading, None, why, |_| {})
}

fn header_row(
    ui: &mut Ui,
    kind: SidePanel,
    side: Side,
    heading: &str,
    note: Option<(&str, &str)>,
    why: Option<&str>,
    buttons: impl FnOnce(&mut Ui),
) -> bool {
    let mut clicked = false;
    let w = ui.available_width();
    ui.allocate_ui_with_layout(
        vec2(w, super::metrics::ROW),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            ui.set_min_height(super::metrics::ROW);
            ui.label(egui::RichText::new(heading).font(super::metrics::heading()));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                clicked = collapse_button(ui, kind, side, why);
                buttons(ui);
                if let Some((text, card)) = note {
                    let dim = Tokens::of(ui.visuals()).text_dim;
                    let r = ui.add(
                        egui::Label::new(
                            egui::RichText::new(text)
                                .font(super::metrics::secondary())
                                .color(dim),
                        )
                        .truncate()
                        .selectable(false),
                    );
                    groups::card(&r, text, card, None, false);
                }
            });
        },
    );
    clicked
}
