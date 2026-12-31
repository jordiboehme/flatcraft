//! Draws the Layout workspace (`Workspace::Layout`).
//!
//! The Layout workspace: the Objects panel on the left, the Settings panel
//! on the right, the canvas in the middle and its pills.
//!
//! Each frame starts with a [`Snapshot`] of the active document, taken
//! under one short lock. Everything is drawn from the snapshot; changes go
//! out as [`Action`]s that name the document they were made for.

use crate::ui::metrics;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use egui::{Pos2, Rect, Ui};
use flatcraft_core::document::{CutOptions, JobSettings, Object, ObjectId, Source, Tool};
use flatcraft_core::geometry::CutPath;
use flatcraft_core::nodes::Tree;
use flatcraft_core::transform::Transform;
use flatcraft_device::{Media, MediaKind, PlotterProfile, PresetInfo};
use flatcraft_engine::auto_group::copies;
use flatcraft_engine::by_shape::Saved;
use flatcraft_engine::commands::{placed_bounds, sources};
use flatcraft_engine::cutgeom::CutGeometry;
use flatcraft_engine::cutlog::Here;
use flatcraft_engine::destination::Goes;
use flatcraft_engine::job::JobInput;
use flatcraft_engine::machine_tools::{BladeQuestion, JOB_RUNS};
use flatcraft_engine::machines::MachineId;
use flatcraft_engine::reach::{self, Unreached};
use flatcraft_engine::start::{OnRoll, Stay};
use flatcraft_materials::MaterialProfile;
use flatcraft_materials::facts::CutIntent;
use serde_json::json;

use super::arrange::{self, ArrangePanel};
use super::canvas::{self, CanvasView};
use super::cutview;
use super::theme::Tokens;
use super::{Action, FlatCraftApp, lock, settings};

/// Linked files are checked at most this often.
pub const CHECK_INTERVAL: Duration = Duration::from_secs(2);
/// Curves are drawn as polylines this close to the true curve, in mm: the
/// lasso tests the same lines (`selection.set_in_polygon` too).
const DRAW_TOLERANCE_MM: f64 = flatcraft_engine::lasso::OUTLINE_TOLERANCE_MM;

/// What a drag on the empty canvas draws: a selection box, or a lasso (the
/// Select/Lasso toggle of the Layout tab, keys V and L).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SelectTool {
    #[default]
    Select,
    Lasso,
}

/// The ribbon tabs of Layout.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash)]
pub enum RibbonTab {
    #[default]
    Layout,
    View,
}

impl RibbonTab {
    pub const ALL: [RibbonTab; 2] = [RibbonTab::Layout, RibbonTab::View];

    pub fn name(self) -> &'static str {
        match self {
            RibbonTab::Layout => "Layout",
            RibbonTab::View => "View",
        }
    }
}

/// A drag on the canvas. Nothing is sent until it ends, and then only to
/// the document it started in; a document switch cancels it.
#[derive(Debug, Clone, PartialEq)]
pub enum Drag {
    Pan,
    Move {
        doc_id: u64,
        ids: Vec<u64>,
        start: kurbo::Point,
        current: kurbo::Point,
        /// The snap of this frame, added to `current - start` wherever the
        /// move is read (see `canvas_snap::snap_move_drag`).
        offset: kurbo::Vec2,
        /// The picked shapes of the object inside (`ids` is that object
        /// alone) when the drag began: the release changes only them, with
        /// `shape.*`, whatever the pick or the selection is by then.
        shapes: Option<Vec<flatcraft_core::shapes::ShapeRef>>,
        /// The frames the objects overlapped when the drag began: a drop
        /// never joins those groups (see `auto_group::move_release`).
        join: super::auto_group::DragJoin,
    },
    /// A handle of the selection box. Several objects scale as one group
    /// (`object.scale` with `group`). See `canvas::Stretch`.
    Scale {
        doc_id: u64,
        ids: Vec<u64>,
        /// 0..4 the corners (top-left, top-right, bottom-right,
        /// bottom-left), 4..8 the middles of the sides (top, right,
        /// bottom, left).
        handle: usize,
        /// The selection box when the drag began.
        start: kurbo::Rect,
        current: kurbo::Point,
        /// Keep aspect when the drag began.
        keep: bool,
        /// Width and height may change apart (see `canvas::free_aspect`):
        /// objects turned by a multiple of 90 degrees, or picked shapes
        /// that lie straight on the mat.
        free: bool,
        /// Shift is held: the opposite of `keep` for this drag.
        flip: bool,
        /// Option (Alt) is held: it scales about the centre.
        centre: bool,
        /// The snapped factors of this frame (see
        /// `canvas_snap::snap_scale_drag`); wherever the stretch is read,
        /// they replace the pointer's.
        snapped: Option<(f64, f64)>,
        /// The picked shapes of the object inside (`ids` is that object
        /// alone) when the drag began: the release changes only them, with
        /// `shape.*`, whatever the pick or the selection is by then.
        shapes: Option<Vec<flatcraft_core::shapes::ShapeRef>>,
        /// The smallest and largest factor a drag that keeps the shape
        /// may give, when texts are scaled: no text goes below 1 mm or
        /// above 500 mm (`canvas::text_limits`).
        limits: Option<(f64, f64)>,
    },
    /// A turn of the selection: from the rotate zone just outside a corner,
    /// or a corner handle with Cmd (macOS) or Ctrl held. One object turns
    /// about its own centre, several about the mean of their centres, as
    /// `object.rotate` does. See `canvas::rotate_delta`.
    Rotate {
        doc_id: u64,
        ids: Vec<u64>,
        /// The point it turns about, in mm.
        pivot: kurbo::Point,
        /// The pointer when the drag began, and now, in mm.
        start: kurbo::Point,
        current: kurbo::Point,
        /// The rotation of the one object turned (Shift snaps its angle),
        /// `None` for several (Shift snaps the turn).
        base: Option<f64>,
        /// Shift is held: 15 degree steps.
        snap: bool,
        /// The picked shapes of the object inside (`ids` is that object
        /// alone) when the drag began: the release changes only them, with
        /// `shape.*`, whatever the pick or the selection is by then.
        shapes: Option<Vec<flatcraft_core::shapes::ShapeRef>>,
    },
    /// A side handle of one test pattern selected on its own: the width
    /// (left, right) or the height (top, bottom) of its page, the
    /// opposite side fixed. The tests repack live; the release sends one
    /// `object.set_test_pattern`. See `canvas::pattern_drag_layout`.
    PatternSize {
        doc_id: u64,
        id: u64,
        /// 4..8, the middles of the sides (top, right, bottom, left).
        handle: usize,
        /// The page on the mat (mm) when the drag began.
        start: kurbo::Rect,
        current: kurbo::Point,
        /// The snapped width or height of this frame (see
        /// `canvas_snap::snap_pattern_drag`), used instead of the
        /// pointer's.
        snapped: Option<f64>,
    },
    /// A handle of the frame of one Auto-arrange or Auto-copy group
    /// selected whole: the edges it holds follow the pointer (see
    /// `auto_group::frame_drag_rect`), snapped like a side or corner
    /// handle; the members show at their preview places, and the release
    /// sends one `group.set_auto_arrange` (`group.set_auto_copy`).
    FrameSize {
        doc_id: u64,
        group: u64,
        /// 0..8, as [`Drag::Scale`] numbers them.
        handle: usize,
        /// The frame when the drag began.
        start: kurbo::Rect,
        current: kurbo::Point,
        /// The snapped frame of this frame (see
        /// `canvas_snap::snap_frame_drag`), used instead of the
        /// pointer's.
        snapped: Option<kurbo::Rect>,
    },
    /// A point handle of one bridge selected on its own: point `index`
    /// follows the pointer (snapped as the Bridge tool snaps), and the
    /// release sends one `object.set_bridge` with the new points.
    BridgePoint {
        doc_id: u64,
        id: u64,
        index: usize,
        /// The point on the mat (mm) when the drag began, and where it is
        /// now.
        start: kurbo::Point,
        current: kurbo::Point,
    },
    /// An end handle of one line selected on its own: end `which` (0 or
    /// 1, as `ends_mm` takes them) follows the pointer (snapped as a drawn
    /// line's end), the other stays, and the release sends one
    /// `object.set_basic_shape` with the new ends.
    LineEnd {
        doc_id: u64,
        id: u64,
        which: usize,
        /// The end on the mat (mm) when the drag began, and where it is
        /// now.
        start: kurbo::Point,
        current: kurbo::Point,
    },
    /// A selection box or lasso drawn from the empty canvas (see
    /// `flatcraft_engine::lasso`). On release the box selects the shown
    /// objects fully inside it, the lasso every one its line touches or
    /// encloses; with `toggle` (Shift) each picked one flips in the
    /// selection instead.
    Frame {
        doc_id: u64,
        start: kurbo::Point,
        current: kurbo::Point,
        toggle: bool,
        /// The lasso's points in mm, from `start`; `None` for a box.
        lasso: Option<Vec<kurbo::Point>>,
    },
}

/// Arrow-key presses that share one undo step (`object.move` with a
/// `coalesce_key`): a held key, or presses less than [`NUDGE_BURST`]
/// apart, on the same document and the same objects.
#[derive(Debug, Clone, PartialEq)]
pub struct Nudge {
    pub doc_id: u64,
    pub ids: Vec<u64>,
    /// Numbers the bursts of this window; the coalesce key.
    pub burst: u64,
    /// When the last press of the burst came.
    pub last: Instant,
}

/// Arrow-key presses closer than this join one undo step.
pub const NUDGE_BURST: Duration = Duration::from_millis(500);

impl PrepareState {
    /// Ends the burst of arrow keys once none is held and the last press is
    /// [`NUDGE_BURST`] ago, and wakes the window for that.
    pub(crate) fn end_nudge(&mut self, ctx: &egui::Context, now: Instant) {
        let Some(nudge) = &self.nudge else {
            return;
        };
        let held = |i: &egui::InputState| super::help::NUDGE_KEYS.iter().any(|k| i.key_down(*k));
        if ctx.input(held) {
            return;
        }
        match NUDGE_BURST.checked_sub(now.saturating_duration_since(nudge.last)) {
            Some(rest) if !rest.is_zero() => ctx.request_repaint_after(rest),
            _ => self.nudge = None,
        }
    }
}

/// What the last check of linked files found, for one document.
#[derive(Debug, Clone, Default)]
pub struct SourceStatus {
    /// The document these lists belong to.
    pub doc_id: u64,
    pub changed: Vec<u64>,
    pub missing: Vec<u64>,
    pub unreadable: Vec<u64>,
    /// The ids the last automatic reload asked for.
    pub auto_reloaded: Vec<u64>,
    /// A check was asked for (project open, window focus) and waits for the
    /// debounce or the end of a drag.
    pub check_pending: bool,
    /// The pending check skips the debounce (a document switch).
    pub check_now: bool,
    /// When the last check ran, for any document (the debounce).
    pub last_check: Option<Instant>,
    /// When a check last filled these lists.
    pub checked_at: Option<Instant>,
    /// Objects whose file `object.relink` also found in the new folder.
    pub also_found: Vec<(u64, PathBuf)>,
}

impl SourceStatus {
    /// Forgets these objects in every list.
    pub fn forget(&mut self, ids: &[u64]) {
        for list in [&mut self.changed, &mut self.missing, &mut self.unreadable] {
            list.retain(|i| !ids.contains(i));
        }
        self.also_found.retain(|(i, _)| !ids.contains(i));
    }

    pub fn broken(&self, id: u64) -> bool {
        self.missing.contains(&id) || self.unreadable.contains(&id)
    }
}

/// A number field of the Position and size group.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SizeField {
    X,
    Y,
    Width,
    Height,
    Percent,
    /// The rotation in degrees, clockwise.
    Angle,
}

/// Where a Position and size field is drawn: the same fields, with the
/// same rules, sit in the ribbon and in the object inspector.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum FieldPlace {
    #[default]
    Ribbon,
    Inspector,
}

/// The number field being edited: it applies when it loses the focus.
#[derive(Debug, Clone, PartialEq)]
pub struct FieldEdit {
    pub field: SizeField,
    /// Where it is being edited.
    pub place: FieldPlace,
    /// The text it showed when the editing began. An unchanged text
    /// applies nothing.
    pub shown: String,
    /// The document and the objects selected when the editing began.
    pub doc_id: u64,
    pub ids: Vec<u64>,
    /// Width and height of those objects may change apart (see
    /// `canvas::free_aspect`).
    pub free: bool,
    /// The value it showed, unrounded, for a relative edit (`+=10`);
    /// `None` when there was no single value (Mixed).
    pub value: Option<f64>,
    /// The test pattern selected on its own, if it is one: W and H then
    /// set its page (`object.set_test_pattern`).
    pub pattern: Option<u64>,
    /// The picked shapes of the object inside when the editing began: the
    /// value then goes to them (`shape.*`), not to the whole object.
    pub shapes: Option<Vec<flatcraft_core::shapes::ShapeRef>>,
    /// One object inside a copy of an Auto-copy group: W, H and % scale
    /// it about its own centre (`auto_group::scales_about_centre`).
    pub centre: bool,
}

/// Edit buffers of the Position and size fields (the ribbon's and the
/// object inspector's share them: one field is edited at a time).
#[derive(Debug, Clone)]
pub struct Fields {
    /// The top-left corner of the selection box, in mm from the grid's 0,0.
    pub x: String,
    pub y: String,
    pub width: String,
    pub height: String,
    pub percent: String,
    /// The rotation in degrees; empty while the selection is turned
    /// different ways (the field says Mixed).
    pub angle: String,
    pub keep_aspect: bool,
    /// Rotate and mirror each object about its own centre instead of the
    /// selection as one group.
    pub each: bool,
    /// Align to the cutting area instead of the selection.
    pub align_to_area: bool,
    pub search: String,
    /// The field being edited, if any.
    pub editing: Option<FieldEdit>,
    /// A field whose text could not be read, and why: it keeps the text
    /// and the focus, with a red outline and this message under it.
    pub error: Option<(SizeField, String)>,
}

impl Default for Fields {
    fn default() -> Self {
        Self {
            x: String::new(),
            y: String::new(),
            width: String::new(),
            height: String::new(),
            percent: String::new(),
            angle: String::new(),
            keep_aspect: true,
            each: false,
            align_to_area: false,
            search: String::new(),
            editing: None,
            error: None,
        }
    }
}

/// Speed, force or passes, the job settings a document can override.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Override {
    Speed,
    Force,
    Passes,
}

/// Everything Layout remembers between frames.
#[derive(Debug, Clone)]
pub struct PrepareState {
    pub view: CanvasView,
    /// Room for the peel test and the force ladder, per document revision (Job card hint).
    pub test_cut_cache: super::materials::TestCutCache,
    /// The force ladder's page for the same hint.
    pub ladder_pages: super::materials::LadderPages,
    /// Where the import report card stood this frame, if it shows: the
    /// notices go below it.
    pub report_rect: Option<Rect>,
    /// Where the status pills stood this frame: the notices go above.
    pub pills_rect: Option<Rect>,
    /// Where the banner of the object inside stood this frame, if it
    /// shows: the notices keep clear of it, and the canvas takes no hover
    /// or click under it.
    pub banner_rect: Option<Rect>,
    /// The material picker's entries (see `materials::CardsCache`).
    pub cards_cache: super::materials::CardsCache,
    /// Fit the mat into the canvas on the next frame.
    pub fit_pending: bool,
    /// The document the view was fitted for.
    pub view_doc: Option<u64>,
    /// The canvas area of the last frame, in points.
    pub canvas_rect: Rect,
    pub tab: RibbonTab,
    /// Which side panels are collapsed (see `rails`).
    pub panels: super::rails::Panels,
    pub show_grid: bool,
    pub show_rulers: bool,
    /// The objects (document id, object id, material id) the stencil
    /// hint was shown for (`floating_islands`): it shows once per object
    /// and material.
    pub stencil_told: std::collections::BTreeSet<(u64, u64, String)>,
    /// The kept and waste overlay on the Layout canvas (View, Show). Off
    /// until switched on; the Prepare workspace has its own switch (`CutShow`).
    pub show_kept_waste: bool,
    /// The shapes of a step with a material colour are filled in it, in
    /// Layout and in Prepare (one switch for both). Mirrors
    /// `Preferences::show_material_colours`.
    pub show_material_colours: bool,
    /// The meshes of those fills on the Layout canvas.
    pub fills: super::canvas::FillMeshes,
    /// The shared sheet is kept (see `cut::sheet_kept_now`), for the
    /// Weeding section. Set each frame.
    pub sheet_kept: bool,
    /// The keep picker on the canvas ("Pick what stays"), while it is on.
    pub keep_pick: Option<super::keep_pick::KeepPick>,
    /// [`Snapshot::on_roll`], worked out once per document state, profiles
    /// and plotter: it measures every object's cut box.
    /// With the preset of the whole job it was worked out with
    /// (`Session::plotter_of_job`).
    pub on_roll_cache: Option<(super::cut::PlaceKey, Option<OnRoll>, PlotterProfile)>,
    /// Whose cuts count for the last snapshot's job, and the last good one.
    pub good_cache: GoodCache,
    pub fields: Fields,
    /// The search hits stay open (see `ribbon::search_box`).
    pub search_open: bool,
    /// What a drag on the canvas draws (see [`SelectTool`]).
    pub select_tool: SelectTool,
    pub drag: Option<Drag>,
    /// The window's copy of the snapping preferences (`Preferences::snap`).
    pub snapping: flatcraft_engine::prefs::SnapPrefs,
    /// What a snapping drag lines up with, built once when it starts (see
    /// `canvas_snap::index`). Dropped when the drag ends or is cancelled.
    pub snap_cache: Option<std::sync::Arc<super::canvas_snap::SnapCache>>,
    /// The lines the drag snapped to this frame, one per line; empty when
    /// no drag snaps.
    pub snap_matches: Vec<flatcraft_engine::snapping::Match>,
    /// The burst of arrow-key nudges going on, if any.
    pub nudge: Option<Nudge>,
    /// How many bursts there were; the last one has this number.
    pub nudges: u64,
    /// A speed typed above the plotter's maximum (and clamped): the speed
    /// field says "These go to eleven." while that clamped value is still
    /// the document's speed override (see [`Eleven`]).
    pub speed_eleven: Option<Eleven>,
    /// The report of the last import, until dismissed or all fixed.
    pub report: Option<super::report::ImportCard>,
    /// Reports of imports that landed in a tab that was not active: each
    /// shows when its tab becomes active.
    pub waiting_reports: std::collections::BTreeMap<u64, super::report::ImportCard>,
    /// Move the view to these objects on the next frame ("Show me").
    pub center_on: Option<Vec<u64>>,
    /// Open this card on the next frame, for this document: its
    /// selection is made by then (an issue's "Auto bridges...").
    pub open_card: Option<(u64, super::arrange::PanelKind)>,
    pub sources: SourceStatus,
    /// The link status of the other open documents, so switching back
    /// shows it at once and a quick switch does not check again.
    pub source_memory: HashMap<u64, SourceStatus>,
    pub cache: ShapeCache,
    /// The tool card open on top of the inspector, if one is.
    pub panel: Option<ArrangePanel>,
    /// The values the cards last ran with (`Preferences::tool_cards`),
    /// for the next card.
    pub panel_last: super::inspector::tool_card::Values,
    /// The Arrange once card's last plan (see `arrange::AutoPlanCache`).
    pub auto_plan: super::arrange::AutoPlanCache,
    /// Open this group's list on the next frame (search asked for it).
    pub open_group: Option<super::tools::GroupId>,
    /// The screen area of the open tool card, last frame.
    pub panel_rect: Option<Rect>,
    /// At the end of the last frame a text field outside the tool card
    /// (the search box, a size field) had the keys. egui drops the focus on
    /// Escape before the key handler runs, so this is how the handler knows
    /// that the Escape only leaves that field.
    pub text_focus_elsewhere: bool,
    /// A popup (a ribbon group's list, a menu) was open at the end of the
    /// last frame, so an Escape now only closed it.
    pub popup_was_open: bool,
    /// The objects the open context menu works on (see `context_menu`).
    pub context: Option<Vec<u64>>,
    /// Where on the mat (mm) the open context menu was opened: the point
    /// of Paste here. `None` for a menu of the Objects panel.
    pub context_at_mm: Option<[f64; 2]>,
    /// The group the person went into (double-click or Cmd-click on a
    /// member), with its document: clicks then pick its members one by
    /// one. Escape or a click outside it leaves it (see `canvas::pick`).
    pub entered: Option<(u64, u64)>,
    /// The object the person went inside to work on its shapes (double-
    /// click, Enter, Edit shapes), if any (see `inside`).
    pub inside: Option<Inside>,
    /// The shapes view of the object inside, kept while its geometry,
    /// placement and edits stay the same, so it is not built every frame.
    pub inside_view: Option<super::inside::ViewCache>,
    /// The groups folded open in the Objects panel, with their document.
    pub open_groups: BTreeSet<(u64, u64)>,
    /// The Bridges rows folded open in the Objects panel: the document and
    /// the group the bridges are in (`None` at the top level).
    pub open_bridges: BTreeSet<(u64, Option<u64>)>,
    /// The steps folded away in the Objects panel (document, step id).
    pub folded_steps: BTreeSet<(u64, u32)>,
    /// The step heading being renamed in place, and the name typed so far.
    pub step_rename: Option<super::objects::StepRename>,
    /// The open question before a step with objects is removed.
    pub remove_step: Option<super::objects::RemoveStepAsk>,
    /// The step heading (document, step) whose last click flipped "All
    /// steps": a double-click there flips it back.
    pub all_steps_flipped_by: Option<(u64, u32)>,
    /// The row of the Objects panel a Shift+click selects a range from:
    /// the last row clicked without Shift (document, object or group).
    pub list_anchor: Option<(u64, u64)>,
    /// The canvas's last hit test (see `canvas::HitMemo`).
    pub hit_memo: super::canvas::HitMemo,
    /// What a click under the pointer would do inside an object, this
    /// frame (`None` outside, while dragging, or off the canvas).
    pub under: Option<super::inside::Under>,
    /// The last answer of `canvas::under_inside`.
    pub under_memo: super::canvas::UnderMemo,
    /// Where the canvas painted its rotate cursor last frame (egui has no
    /// rotate cursor, so it hides the pointer and paints one), if it did.
    pub rotate_cursor: Option<Pos2>,
    /// The open Rename dialog.
    pub rename: Option<RenameDialog>,
    /// The open question before a reload of objects with shape edits.
    pub reload_ask: Option<ReloadAsk>,
    /// The objects whose shape edits the last retrace, reload or relink
    /// of each reset, for their Hints. Window state only, never saved.
    pub resets: Vec<ResetNote>,
    /// Where the ribbon drew its tab row, its panel and its tools row,
    /// last frame (see `ribbon::show`).
    pub ribbon_layout: Option<super::ribbon::Layout>,
    /// The filter typed over the Objects list, with its document (UI
    /// state only, never saved; another document starts unfiltered).
    pub objects_filter: Option<(u64, String)>,
    /// The Objects filter field had the keys at the end of the last
    /// frame: an Escape now clears the filter.
    pub objects_filter_keys: bool,
    /// Counts the times a notes field got the keyboard: the typing of one
    /// visit to a field is one undo step (see `objects::notes`).
    pub notes_burst: u64,
    /// What the inspector on the right shows (the job line toggles it).
    /// UI state only: no undo step, never saved.
    pub inspector: super::inspector::InspectorView,
    /// The document and selection the inspector followed last frame: a
    /// change takes it back to the selection.
    pub inspector_key: Option<(u64, BTreeSet<u64>)>,
    /// The object inspector drew its Position and size fields last frame
    /// (their edit ends when they are gone, see `ribbon::finish_pending`).
    pub inspector_fields: bool,
    /// The hints of the selected objects, for the object inspector.
    pub object_hints: super::inspector::object::Hints,
    /// The cut geometry the canvas draws, and its worker.
    pub cut_view: cutview::CutView,
    /// The stencil hint's check (see `FlatCraftApp::stencil_hint`).
    pub stencil_check: super::stencil_check::StencilCheck,
    /// The Offset card's preview, and its worker.
    pub offset_preview: super::offset_preview::OffsetPreview,
    /// Arrange once by shape while its card is open, and its worker.
    pub shape_preview: super::shape_preview::ShapePreview,
    /// What Arrange once packed by shape last in each open project.
    pub packed_by_shape: BTreeMap<u64, super::shape_preview::Packed>,
    /// What the shown group by shape saves.
    pub group_saving: super::group_saving::GroupSaving,
    /// The handwriting that is written now, and its worker.
    pub handwriting: super::handwriting::HandwritingState,
    /// What the canvas drew last frame (tests).
    pub canvas_drawn: cutview::Drawn,
    /// "All steps" (Alt+0): the steps other than the active one are drawn
    /// undimmed. The window's own view, for every document.
    pub all_steps_shown: bool,
    /// The projections and sources the canvas outlined faintly last
    /// frame for the selection (tests).
    pub related_outlined: Vec<u64>,
    /// The frame tool of "Auto-arrange group": it waits for a frame on
    /// the mat.
    pub frame_tool: Option<super::auto_group::FrameTool>,
    /// The Text tool is on: a click on the mat places a text, and the
    /// canvas shows its hint and the text cursor
    /// (`super::text_edit::TEXT_HINT`).
    pub text_tool: bool,
    /// The Handwriting tool is on: a click on the mat sets where the first
    /// line starts (`super::handwriting::tool`).
    pub handwriting_tool: bool,
    /// The Bridge tool and the line it draws; `None` while it is off
    /// (`super::bridge_tool`).
    pub bridge_tool: Option<super::bridge_tool::Drawing>,
    /// The shape tool that is on and the shape it draws; `None` while
    /// none is (`super::shape_tool`).
    pub shape_tool: Option<super::shape_tool::Drawing>,
    /// The Keep regular switch of the inspector's shape section and the
    /// shapes it is for: while it is on, a typed width of a polygon or
    /// star sets its height so it stays regular, and back. For other
    /// shapes it starts again, on when they are all regular. Never saved.
    pub keep_regular: Option<super::inspector::basic_shape::KeepRegular>,
    /// The waste the Bridge tool previews against, and its worker.
    pub bridge_preview: super::bridge_preview::BridgePreview,
    /// The words typed on the canvas, while a text is being typed
    /// (`super::text_edit`). It belongs to its document.
    pub typing: Option<super::text_edit::Typing>,
    /// The faint drawing of the selected texts, laid out once per change
    /// (`super::text_edit::draw_selected`).
    pub text_preview: super::text_edit::Preview,
    /// The open edit of the inspector's Words field, ended first in the
    /// frame once the field has no keys (`super::text_edit::end_words_edit`).
    pub words_edit: Option<super::text_edit::WordsEdit>,
    /// What a frame resize prepared when it began, for its document,
    /// group and revision: each frame of the drag only lays the members
    /// out again (see `Snapshot::frame_preview`).
    pub frame_prepared: Option<(u64, u64, u64, FramePrepared)>,
    /// The None lines cut in another step of every object that has any
    /// ([`flatcraft_engine::line_styles::cut_elsewhere_all`]), for a
    /// document and revision: read once per change, not every frame.
    pub elsewhere: Option<(u64, u64, Arc<Elsewhere>)>,
    /// What the frame tool of an Auto-copy group prepared for its source
    /// when its drag began, for its document, source and revision and the
    /// bits of the distance between objects: each frame of the drag only
    /// counts the copies again (see `Snapshot::copy_badge`).
    /// `None` inside when the source has nothing to count (hidden or
    /// without a box), so that is not asked again every frame.
    pub copy_prepared: Option<([u64; 4], Option<FramePrepared>)>,
}

/// The engine's `pass::Prepared` of a frame resize, shared.
#[derive(Clone)]
pub struct FramePrepared(pub Arc<flatcraft_engine::auto_group::pass::Prepared>);

impl std::fmt::Debug for FramePrepared {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "FramePrepared({} members)", self.0.members.len())
    }
}

/// The object the person is inside: its shapes are picked and changed one
/// by one, the object stays selected alone.
#[derive(Debug, Clone, PartialEq)]
pub struct Inside {
    pub doc_id: u64,
    pub id: u64,
    /// The picked shapes and holes, by the key of their base ring, so a
    /// retrace, reload or undo finds them again.
    pub picked: Vec<flatcraft_core::shapes::RingKey>,
    /// The selection has been exactly this object since going in. Until
    /// then the selection is not checked: the `object.select` sent with
    /// going in may not have landed yet.
    pub confirmed: bool,
}

/// The object inside as the snapshot shows it.
#[derive(Debug, Clone)]
pub struct InsideView {
    pub id: u64,
    pub name: String,
    /// The groups it is in, outermost first, and its name, joined by " > ".
    pub breadcrumb: String,
    /// The groups it is in, outermost first: id and name.
    pub groups: Vec<(u64, String)>,
    pub view: Arc<flatcraft_engine::shapes::view::ShapesView>,
    /// The picks found again in this geometry, in pick order.
    pub picked: Vec<flatcraft_core::shapes::ShapeRef>,
    /// Where each ring with an edit of its own that moves, resizes or
    /// turns it lies in the base (as traced or imported), on the mat in
    /// mm: drawn faint and dashed under the object.
    pub ghosts: Arc<Vec<Vec<kurbo::Point>>>,
    /// The base rings with an edit of their own that moves, resizes or
    /// turns them, sorted: what Reset shape can put back.
    pub edited: Arc<Vec<usize>>,
    /// How many shapes and holes are hidden (a hole hidden with its shape
    /// counts once).
    pub hidden: usize,
    /// It has linked copies, which share its shapes.
    pub linked: bool,
}

/// The shapes of an object, for the rows and reasons that name them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShapeCounts {
    /// Its shapes in the base geometry, hidden ones too.
    pub count: usize,
    /// The shapes whose outer ring is not hidden.
    pub shown: usize,
    /// The shown edits that move, resize or turn a ring.
    pub edited: usize,
    /// The hidden shapes and holes; a hole hidden with its shape counts
    /// once.
    pub hidden: usize,
}

/// The Rename dialog: its object and the name typed so far.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenameDialog {
    pub doc_id: u64,
    pub id: u64,
    pub name: String,
}

/// The question before a reload of objects with shape edits: the
/// document and the ids `object.reload` gets (empty: every linked object).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReloadAsk {
    pub doc_id: u64,
    pub ids: Vec<u64>,
    /// "Reload 'donkey'?", "Reload 3 objects?".
    pub title: String,
}

/// Shape edits of one object a retrace, reload or relink could not find
/// again: `n` of them, after a reload or relink when `from_file`. The
/// Hints of the object say so while its geometry is still `geometry`: a
/// change of its shapes, an undo past the reset or its next retrace or
/// reload replaces it.
#[derive(Debug, Clone)]
pub struct ResetNote {
    pub doc_id: u64,
    pub id: u64,
    pub n: usize,
    pub from_file: bool,
    /// The object's geometry right after the reset.
    pub geometry: Arc<Vec<CutPath>>,
}

/// The speed attempt above the maximum: the document, plotter and
/// material it was made for and the clamped value it became.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Eleven {
    pub doc_id: u64,
    pub plotter_id: String,
    pub material_id: String,
    pub speed: u32,
}

impl Eleven {
    /// The attempt is still what the snapshot shows: same document,
    /// plotter and material, and the speed the job cuts at (the override,
    /// else the material's speed) is still the clamped value.
    pub fn current(&self, snap: &Snapshot) -> bool {
        self.doc_id == snap.doc_id
            && self.plotter_id == snap.job.plotter_id
            && self.material_id == snap.step().material_id
            && effective_speed(snap) == Some(self.speed)
    }
}

/// The speed the step runs at, as the job sends it.
fn effective_speed(snap: &Snapshot) -> Option<u32> {
    let step = snap.step();
    let of = |m| flatcraft_engine::materials::speed_of(step, m);
    (snap.material.as_ref().map(of).or(step.speed)).map(u32::from)
}

impl Default for PrepareState {
    fn default() -> Self {
        Self {
            view: CanvasView::default(),
            test_cut_cache: Default::default(),
            ladder_pages: Default::default(),
            cards_cache: Default::default(),
            report_rect: None,
            pills_rect: None,
            banner_rect: None,
            fit_pending: true,
            view_doc: None,
            canvas_rect: Rect::NOTHING,
            tab: RibbonTab::default(),
            panels: super::rails::Panels::default(),
            show_grid: true,
            show_rulers: true,
            show_kept_waste: false,
            show_material_colours: true,
            fills: Default::default(),
            keep_pick: None,
            on_roll_cache: None,
            good_cache: GoodCache::default(),
            sheet_kept: false,
            stencil_told: Default::default(),
            fields: Fields::default(),
            search_open: false,
            select_tool: SelectTool::default(),
            drag: None,
            snapping: Default::default(),
            snap_cache: None,
            snap_matches: Vec::new(),
            nudge: None,
            nudges: 0,
            speed_eleven: None,
            report: None,
            waiting_reports: Default::default(),
            center_on: None,
            open_card: None,
            sources: SourceStatus::default(),
            source_memory: HashMap::new(),
            cache: ShapeCache::default(),
            panel: None,
            panel_last: Default::default(),
            auto_plan: arrange::AutoPlanCache::default(),
            open_group: None,
            panel_rect: None,
            text_focus_elsewhere: false,
            popup_was_open: false,
            context: None,
            context_at_mm: None,
            entered: None,
            inside: None,
            inside_view: None,
            under: None,
            under_memo: Default::default(),
            open_groups: BTreeSet::new(),
            open_bridges: BTreeSet::new(),
            folded_steps: BTreeSet::new(),
            step_rename: None,
            remove_step: None,
            all_steps_flipped_by: None,
            list_anchor: None,
            hit_memo: Default::default(),
            rotate_cursor: None,
            rename: None,
            reload_ask: None,
            resets: Vec::new(),
            ribbon_layout: None,
            objects_filter: None,
            objects_filter_keys: false,
            notes_burst: 0,
            inspector: Default::default(),
            inspector_key: None,
            inspector_fields: false,
            object_hints: Default::default(),
            cut_view: Default::default(),
            stencil_check: Default::default(),
            offset_preview: Default::default(),
            shape_preview: Default::default(),
            packed_by_shape: BTreeMap::new(),
            group_saving: Default::default(),
            handwriting: Default::default(),
            canvas_drawn: Default::default(),
            all_steps_shown: false,
            related_outlined: Vec::new(),
            frame_tool: None,
            text_tool: false,
            handwriting_tool: false,
            bridge_tool: None,
            shape_tool: None,
            keep_regular: None,
            bridge_preview: Default::default(),
            typing: None,
            text_preview: Default::default(),
            words_edit: None,
            frame_prepared: None,
            elsewhere: None,
            copy_prepared: None,
        }
    }
}

// ---------------------------------------------------------------- snapshot

/// One drawn polyline, relative to the object's centre, in mm.
#[derive(Debug, Clone, PartialEq)]
pub struct Line {
    pub points: Vec<kurbo::Point>,
    pub closed: bool,
    pub colour: Option<[u8; 3]>,
    /// The index of the object's path it comes from: the lines of one
    /// path fill together.
    pub path: usize,
    /// How the source path is filled, `None` when it is not: a click
    /// inside a filled area hits the object (see `canvas::object_at`).
    pub fill: Option<flatcraft_core::geometry::FillRule>,
    /// The width of the source path's stroke as placed, mm (0 without).
    pub stroke_mm: f64,
    /// Its subpath within the path, counted as the engine counts rings
    /// (`shapes::index::subpaths`): every subpath with a segment, drawn
    /// or not. With [`Shape::ring_map`] it names the base ring.
    pub ring: usize,
}

/// An object's placed paths and engine bounds, relative to its centre.
/// Moving an object does not change it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Shape {
    pub lines: Vec<Line>,
    /// What `document.state` reports as `bounds_mm`, minus the centre.
    pub bounds: Option<kurbo::Rect>,
    /// The box Arrange once packs or packs around, minus the centre (for
    /// an untraced picture its image): the engine's
    /// `centred_arrange_bounds`, so the preview matches the command.
    pub arrange: Option<kurbo::Rect>,
    /// The same box after Arrange once's quarter turn, minus the centre:
    /// the engine's `centred_turned_arrange_bounds`.
    pub turned_arrange: Option<kurbo::Rect>,
    /// Its shapes, when it has shapes to edit (see `shapes::view::view_of`).
    pub counts: Option<ShapeCounts>,
    /// `ring_map[path][ring]` is the base ring a line of [`Shape::lines`]
    /// shows (see [`Line::ring`]); built from the same geometry as the
    /// lines. `None` when it has no shapes to edit.
    pub ring_map: Option<RingMap>,
    /// The colours of its geometry (`colours::leaders`), for Split by
    /// colour; `None` with more than `colours::MAX_COLOURS`.
    pub colours: Option<ObjColours>,
}

/// The colours of an object in drawing order; a gradient's is `None`.
pub type ObjColours = Arc<[Option<[u8; 3]>]>;

/// The base ring of each subpath of a geometry: `map[path][subpath]`.
pub type RingMap = Arc<Vec<Vec<usize>>>;

/// Everything a cached shape depends on, except the centre.
#[derive(Debug, Clone, Copy, PartialEq)]
struct ShapeKey {
    geometry: usize,
    scale_x: f64,
    scale_y: f64,
    rotation_deg: f64,
    mirror: bool,
    local_bounds: kurbo::Rect,
    frame: kurbo::Rect,
    cut: CutOptions,
    /// The knife's tolerance and narrowest feature, as bits: slivers do
    /// not count for the bounds.
    knife: [u64; 2],
    /// It has a line style other than cut: then slivers count.
    styled: bool,
    /// It has shapes to edit, so the counts are built.
    editable: bool,
}

impl ShapeKey {
    /// The key of `o`'s shape, without copying anything of it.
    fn of(o: &Object, min_width: flatcraft_engine::cutgeom::Knife) -> Self {
        let mut key = Self::placed(
            &o.geometry,
            &o.transform,
            o.local_bounds,
            o.frame,
            o.cut,
            min_width,
        );
        key.editable = has_shapes(o);
        key.styled = flatcraft_engine::line_styles::has_any(o);
        key
    }

    /// The key of a shape of `geometry` placed so, without shapes to edit.
    fn placed(
        geometry: &Arc<Vec<CutPath>>,
        t: &Transform,
        local_bounds: kurbo::Rect,
        frame: kurbo::Rect,
        cut: CutOptions,
        min_width: flatcraft_engine::cutgeom::Knife,
    ) -> Self {
        ShapeKey {
            geometry: Arc::as_ptr(geometry) as usize,
            scale_x: t.scale_x,
            scale_y: t.scale_y,
            rotation_deg: t.rotation_deg,
            mirror: t.mirror,
            local_bounds,
            frame,
            cut,
            knife: [
                min_width.tolerance_mm.to_bits(),
                min_width.min_width_mm.to_bits(),
            ],
            styled: false,
            editable: false,
        }
    }
}

/// Per object, its base rings that are None and cut in another step,
/// each with that step.
pub type Elsewhere = std::collections::HashMap<
    flatcraft_core::document::ObjectId,
    Vec<(usize, flatcraft_core::document::StepId)>,
>;

/// Whether `o` can have shapes to edit: not a test pattern, not a linked
/// outline and not a picture that was never traced (as
/// `shapes::view::view_of` decides).
fn has_shapes(o: &Object) -> bool {
    o.test_pattern.is_none()
        && o.offset.is_none()
        && !(matches!(o.source, Source::Raster { .. }) && o.geometry.is_empty())
}

/// A cached shape, its key and the geometry the key points to.
type CacheEntry = (ShapeKey, Arc<Vec<CutPath>>, Arc<Shape>);

/// Shapes with more path elements than this are built on a worker thread,
/// so scaling or rotating a huge object never freezes the window. Smaller
/// ones are built at once, in the frame that needs them.
pub const INLINE_ELEMENTS: usize = 4000;

/// What a shape is built from: the parts of an object it depends on. The
/// geometry is shared with the document (one `Arc`), so taking it under the
/// session lock is cheap.
#[derive(Debug, Clone)]
pub struct ShapeInput {
    pub geometry: Arc<Vec<CutPath>>,
    pub transform: Transform,
    pub local_bounds: kurbo::Rect,
    /// The source's page frame in local mm (`Object::frame`).
    pub frame: kurbo::Rect,
    pub cut: CutOptions,
    /// The narrowest filled shape the knife cuts
    /// (`commands::min_width_of`): slivers thinner are not cut and do not
    /// count for the bounds.
    pub min_width: flatcraft_engine::cutgeom::Knife,
    /// The object's shape edits, with the last build.
    pub shapes: Option<flatcraft_core::shapes::ShapeEdits>,
    /// It has a line style other than cut: the box then holds slivers too.
    pub styled: bool,
    /// It can have shapes to edit (see `has_shapes`).
    pub editable: bool,
    /// The counts and ring map of the last shape built from the same
    /// geometry `Arc`: they do not change with the placement, so a rescale
    /// or turn does not read the rings again.
    pub counted: Option<(ShapeCounts, RingMap)>,
}

impl ShapeInput {
    pub fn of(o: &Object, min_width: flatcraft_engine::cutgeom::Knife) -> Self {
        Self {
            geometry: o.geometry.clone(),
            transform: o.transform,
            local_bounds: o.local_bounds,
            frame: o.frame,
            cut: o.cut,
            min_width,
            shapes: o.shapes.clone(),
            styled: flatcraft_engine::line_styles::has_any(o),
            editable: has_shapes(o),
            counted: None,
        }
    }

    fn key(&self) -> ShapeKey {
        ShapeKey {
            editable: self.editable,
            styled: self.styled,
            ..ShapeKey::placed(
                &self.geometry,
                &self.transform,
                self.local_bounds,
                self.frame,
                self.cut,
                self.min_width,
            )
        }
    }

    fn elements(&self) -> usize {
        self.geometry.iter().map(|p| p.path.elements().len()).sum()
    }

    /// An object with only what drawing and bounds read.
    fn object(&self) -> Object {
        let mut o = Object::shape_only(
            self.geometry.clone(),
            self.local_bounds,
            self.transform,
            self.cut,
        );
        o.frame = self.frame;
        o.shapes = self.shapes.clone();
        if self.styled {
            // Which one is no matter to a box.
            o.line_style = flatcraft_core::line_style::LineStyle::None;
        }
        o
    }
}

/// Builds a shape on the worker thread; tests replace it.
pub type ShapeBuilder = Arc<dyn Fn(&ShapeInput) -> Shape + Send + Sync>;

/// A shape for the worker: document, object, input.
struct ShapeJob {
    doc_id: u64,
    id: u64,
    input: ShapeInput,
    ctx: egui::Context,
}

/// A finished shape from the worker.
struct ShapeDone {
    doc_id: u64,
    id: u64,
    key: ShapeKey,
    geometry: Arc<Vec<CutPath>>,
    shape: Arc<Shape>,
}

/// Shapes by document id, then object id. Kept for every open document,
/// so switching back to a document needs no rebuild.
pub struct ShapeCache {
    /// The geometry `Arc` is kept so its address cannot be reused by
    /// other geometry while the key names it.
    docs: HashMap<u64, HashMap<u64, CacheEntry>>,
    /// Shapes the worker is building, with the key they are built for.
    pending: HashMap<(u64, u64), ShapeKey>,
    builder: ShapeBuilder,
    jobs: Option<mpsc::Sender<ShapeJob>>,
    done: Option<mpsc::Receiver<ShapeDone>>,
    /// The worker died (or could not start): shapes are built inline.
    dead: bool,
}

/// The worker loop: takes every job waiting and builds only the newest one
/// per object, so a burst of scales builds the last shape, not each step.
fn shape_worker(
    rx: &mpsc::Receiver<ShapeJob>,
    tx: &mpsc::Sender<ShapeDone>,
    builder: &ShapeBuilder,
) {
    while let Ok(first) = rx.recv() {
        let mut batch = vec![first];
        batch.extend(rx.try_iter());
        let mut newest: Vec<ShapeJob> = Vec::new();
        for job in batch {
            match newest
                .iter_mut()
                .find(|j| (j.doc_id, j.id) == (job.doc_id, job.id))
            {
                Some(slot) => *slot = job,
                None => newest.push(job),
            }
        }
        for job in newest {
            let shape = Arc::new(builder(&job.input));
            let reply = ShapeDone {
                doc_id: job.doc_id,
                id: job.id,
                key: job.input.key(),
                geometry: job.input.geometry.clone(),
                shape,
            };
            if tx.send(reply).is_err() {
                return;
            }
            job.ctx.request_repaint();
        }
    }
}

impl Default for ShapeCache {
    fn default() -> Self {
        Self {
            docs: HashMap::new(),
            pending: HashMap::new(),
            builder: Arc::new(build_shape),
            jobs: None,
            done: None,
            dead: false,
        }
    }
}

impl std::fmt::Debug for ShapeCache {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ShapeCache")
            .field("docs", &self.docs.len())
            .field("pending", &self.pending.len())
            .finish()
    }
}

/// A clone starts empty: it never shares the worker.
impl Clone for ShapeCache {
    fn clone(&self) -> Self {
        Self {
            builder: self.builder.clone(),
            ..Self::default()
        }
    }
}

impl ShapeCache {
    /// Builds worker shapes with `f` instead of [`build_shape`] (tests).
    pub fn set_builder(&mut self, f: impl Fn(&ShapeInput) -> Shape + Send + Sync + 'static) {
        self.builder = Arc::new(f);
        self.jobs = None;
        self.done = None;
        self.pending.clear();
        self.dead = false;
    }

    /// The cached shape of an object, whatever transform it was built for.
    pub fn shape(&self, doc_id: u64, id: u64) -> Option<Arc<Shape>> {
        self.docs.get(&doc_id)?.get(&id).map(|e| e.2.clone())
    }

    /// How many shapes the worker is building.
    pub fn building(&self) -> usize {
        self.pending.len()
    }

    /// The x scale of the shape of object `id` in document `doc_id` that
    /// the worker builds or will build next, if any (tests wait on it).
    pub fn building_scale_x(&self, doc_id: u64, id: u64) -> Option<f64> {
        self.pending.get(&(doc_id, id)).map(|k| k.scale_x)
    }

    /// The worker is building shapes of document `doc_id`.
    pub fn building_for(&self, doc_id: u64) -> bool {
        self.pending.keys().any(|(d, _)| *d == doc_id)
    }

    /// The counts and ring map of the cached shape of object `id`, when it
    /// was built from `geometry` (the same `Arc`) with shapes to edit.
    fn counted(
        &self,
        doc_id: u64,
        id: u64,
        geometry: &Arc<Vec<CutPath>>,
    ) -> Option<(ShapeCounts, RingMap)> {
        let (key, built_from, shape) = self.docs.get(&doc_id)?.get(&id)?;
        if !key.editable || !Arc::ptr_eq(built_from, geometry) {
            return None;
        }
        Some((shape.counts?, shape.ring_map.clone()?))
    }

    /// The shape for this key, or `None` when it must be built.
    fn current(&self, doc_id: u64, id: u64, key: &ShapeKey) -> Option<Arc<Shape>> {
        match self.docs.get(&doc_id)?.get(&id) {
            Some((k, _, shape)) if k == key => Some(shape.clone()),
            _ => None,
        }
    }

    /// Takes the shapes the worker finished. A worker that died is
    /// dropped with what it was building, so those shapes are asked for
    /// again (and built inline, see `submit`). Layout's snapshot calls
    /// it, the window on Home.
    pub fn collect(&mut self) {
        let Some(done) = &self.done else { return };
        loop {
            match done.try_recv() {
                Ok(d) => {
                    if self.pending.get(&(d.doc_id, d.id)) == Some(&d.key) {
                        self.pending.remove(&(d.doc_id, d.id));
                    }
                    self.docs
                        .entry(d.doc_id)
                        .or_default()
                        .insert(d.id, (d.key, d.geometry, d.shape));
                }
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.worker_died();
                    break;
                }
            }
        }
    }

    /// Forgets a dead worker and what it was building.
    fn worker_died(&mut self) {
        self.jobs = None;
        self.done = None;
        self.pending.clear();
        self.dead = true;
    }

    /// Builds a shape on this thread.
    fn build_inline(&mut self, job: ShapeJob) {
        let key = job.input.key();
        let shape = Arc::new(build_shape(&job.input));
        self.docs
            .entry(job.doc_id)
            .or_default()
            .insert(job.id, (key, job.input.geometry, shape));
    }

    /// Hands a shape to the worker, unless it is being built already. The
    /// worker starts on first use.
    fn submit(&mut self, job: ShapeJob) {
        let key = job.input.key();
        if self.pending.get(&(job.doc_id, job.id)) == Some(&key) {
            return;
        }
        if self.dead {
            self.build_inline(job);
            return;
        }
        if self.jobs.is_none() {
            let (jobs, rx) = mpsc::channel::<ShapeJob>();
            let (tx, done) = mpsc::channel();
            let builder = self.builder.clone();
            let spawned = std::thread::Builder::new()
                .name("shape-cache".into())
                .spawn(move || shape_worker(&rx, &tx, &builder));
            if spawned.is_err() {
                // No thread: build it here rather than never.
                self.dead = true;
                self.build_inline(job);
                return;
            }
            self.jobs = Some(jobs);
            self.done = Some(done);
        }
        self.pending.insert((job.doc_id, job.id), key);
        if let Some(jobs) = &self.jobs
            && let Err(mpsc::SendError(job)) = jobs.send(job)
        {
            // The worker died: build inline from now on.
            self.worker_died();
            self.build_inline(job);
        }
    }

    /// Forgets closed documents and deleted objects.
    fn prune(&mut self, open: &[u64], doc_id: u64, ids: &BTreeSet<u64>) {
        self.docs.retain(|d, _| open.contains(d));
        if let Some(shapes) = self.docs.get_mut(&doc_id) {
            shapes.retain(|id, _| ids.contains(id));
        }
        self.pending
            .retain(|(d, id), _| open.contains(d) && (*d != doc_id || ids.contains(id)));
    }
}

/// The lines of `paths` placed by `affine`, flattened as the canvas draws
/// and fills them.
pub(crate) fn placed_lines(paths: &[CutPath], affine: kurbo::Affine) -> Vec<Line> {
    let mut lines = Vec::new();
    let scale = affine.determinant().abs().sqrt();
    for (index, p) in paths.iter().enumerate() {
        let path = affine * &p.path;
        let start_line = |pt: kurbo::Point, ring: usize| Line {
            points: vec![pt],
            closed: false,
            colour: p.color,
            path: index,
            fill: p.paint.fill,
            stroke_mm: p.paint.stroke.map_or(0.0, |st| st.width_mm * scale),
            ring,
        };
        let mut current: Option<Line> = None;
        // The engine's ring count: a subpath is a ring when it has a
        // segment, also one that draws nothing.
        let mut rings = 0usize;
        let mut segments = 0usize;
        let mut end_subpath = |segments: &mut usize| {
            if *segments > 0 {
                rings += 1;
            }
            *segments = 0;
            rings
        };
        flatcraft_path::flatten::lines(path.elements().iter().copied(), DRAW_TOLERANCE_MM, |el| {
            match el {
                kurbo::PathEl::MoveTo(pt) => {
                    if let Some(l) = current.take()
                        && l.points.len() > 1
                    {
                        lines.push(l);
                    }
                    let ring = end_subpath(&mut segments);
                    current = Some(start_line(pt, ring));
                }
                kurbo::PathEl::LineTo(pt) => {
                    segments += 1;
                    // A repeated point draws nothing.
                    if let Some(l) = &mut current
                        && l.points.last() != Some(&pt)
                    {
                        l.points.push(pt);
                    }
                }
                kurbo::PathEl::ClosePath => {
                    let ring = end_subpath(&mut segments);
                    if let Some(mut l) = current.take() {
                        l.closed = true;
                        let start = l.points[0];
                        // The closing edge comes from `closed`; a last
                        // point on the start would repeat it.
                        while l.points.len() > 1 && l.points.last() == Some(&start) {
                            l.points.pop();
                        }
                        if l.points.len() > 1 {
                            lines.push(l);
                        }
                        current = Some(start_line(start, ring));
                    }
                }
                _ => {}
            }
        });
        if let Some(l) = current
            && l.points.len() > 1
        {
            lines.push(l);
        }
    }
    lines
}

/// The shape of an object, built from the engine's placed paths and bounds
/// with the object's centre moved to 0,0.
pub fn build_shape(input: &ShapeInput) -> Shape {
    let mut o = input.object();
    o.transform.center_mm = kurbo::Point::ORIGIN;
    let lines = placed_lines(&o.geometry, o.transform.affine(o.local_bounds));
    let (counts, ring_map) = match &input.counted {
        _ if !input.editable => (None, None),
        Some((counts, map)) => (Some(*counts), Some(map.clone())),
        None => shape_counts(&o),
    };
    Shape {
        lines,
        bounds: placed_bounds(&o, input.min_width),
        arrange: flatcraft_engine::commands::centred_arrange_bounds(&o, input.min_width),
        turned_arrange: flatcraft_engine::commands::centred_turned_arrange_bounds(
            &o,
            input.min_width,
        ),
        counts,
        ring_map,
        colours: flatcraft_engine::colours::leaders(&input.geometry)
            .ok()
            .map(Arc::from),
    }
}

/// The shape counts of `o` and the base ring of each subpath of its
/// geometry; `None` when it has no rings.
fn shape_counts(o: &Object) -> (Option<ShapeCounts>, Option<RingMap>) {
    use flatcraft_engine::shapes::{apply, view};
    let index = view::index_now(o);
    if index.rings.is_empty() {
        return (None, None);
    }
    let edits = o.shapes.as_ref().map_or(&[][..], |s| &s.edits[..]);
    let looked = apply::RingEdits::new(&index, edits);
    let counts = ShapeCounts {
        count: index.shapes.len(),
        shown: index
            .shapes
            .iter()
            .filter(|sh| !looked.hidden(sh.outer))
            .count(),
        edited: o.shapes.as_ref().map_or(0, |s| s.moved()),
        hidden: looked.hidden_count(&index),
    };
    // The last build's map while the geometry is what it wrote; else the
    // geometry is the base itself and each subpath is its own ring.
    let built = o
        .shapes
        .as_ref()
        .and_then(|s| s.basis.0.as_ref())
        .filter(|b| Arc::ptr_eq(&b.written, &o.geometry));
    let ring_map = match built {
        Some(b) => b.ring_map.clone(),
        None => {
            let mut map = vec![Vec::new(); o.geometry.len()];
            for (i, r) in index.rings.iter().enumerate() {
                let subs: &mut Vec<usize> = &mut map[r.path];
                if subs.len() <= r.sub {
                    subs.resize(r.sub + 1, usize::MAX);
                }
                subs[r.sub] = i;
            }
            Arc::new(map)
        }
    };
    (Some(counts), Some(ring_map))
}

/// One object as Layout shows it.
#[derive(Debug, Clone)]
pub struct ObjView {
    pub id: u64,
    pub name: String,
    /// What the object is read from: an SVG, a PDF or a picture
    /// ([`sources::source_kind`]).
    pub kind: sources::FileKind,
    pub visible: bool,
    /// The person's Cut switch. False: shown, but left out of the cut.
    /// Whether the object is cut is [`ObjView::is_cut`]: a linked
    /// outline may leave it uncut with its switch on.
    pub cut_enabled: bool,
    /// The linked outline settings when the object is a linked outline.
    pub offset: Option<flatcraft_core::offset::Offset>,
    /// The linked outline that leaves this object uncut (its "Cut the
    /// original too" is off), when one does: the object is greyed.
    pub greyed_by: Option<u64>,
    /// It does not fit the frame of its auto group: it waits under the
    /// frame and is not cut
    /// (`flatcraft_core::document::Document::overflow_leaves`).
    pub overflow: bool,
    /// The kind of the auto group it does not fit (for an outline of such
    /// objects, the group of the first), when [`Self::overflow`].
    pub overflow_kind: Option<flatcraft_engine::auto_group::Kind>,
    /// A test cut on its own with Send selected only: the full Send leaves
    /// it out until Put it back (`Object::cut_alone`).
    pub cut_alone: bool,
    pub transform: Transform,
    pub cut: CutOptions,
    /// What is kept after cutting (shared by linked copies).
    pub keep: flatcraft_core::document::KeepMode,
    /// Last known path of the linked file.
    pub link: Option<PathBuf>,
    /// The whole link, to find the file where Reload would read it
    /// ([`flatcraft_engine::commands::sources::find_linked_file`]).
    pub source_link: Option<flatcraft_core::document::SourceLink>,
    /// The group of linked copies the object belongs to.
    pub link_group: Option<u64>,
    /// The group of objects it is in (Group, Cmd+G), if any.
    pub parent: Option<u64>,
    /// The source bytes, shared with the document. See [`ObjView::same_source`].
    pub source: Arc<[u8]>,
    /// The page of a PDF source, from 0; 0 for every other source.
    pub source_page: u32,
    pub shape: Arc<Shape>,
    /// The object's geometry, shared with the document: the canvas tells
    /// by it whether its cut geometry still fits (`cutview`).
    pub geometry: Arc<Vec<CutPath>>,
    /// Its geometry's box in local mm (`Object::local_bounds`).
    pub local_bounds: kurbo::Rect,
    /// The tests, size and ladder when it is a test pattern.
    pub test_pattern: Option<flatcraft_core::test_pattern::TestPattern>,
    /// A test pattern's page on the mat (mm): the tests plus the border,
    /// the box the person sizes. `None` for any other object.
    pub page: Option<kurbo::Rect>,
    /// Its shapes, when it has shapes to edit, from its built shape
    /// ([`Shape::counts`]).
    pub shapes: Option<ShapeCounts>,
    /// Its colours, from its built shape ([`Shape::colours`]).
    pub colours: Option<ObjColours>,
    /// Its shape for the object as it is now is still being built (a big
    /// object, on the worker): [`ObjView::shape`] and [`ObjView::shapes`]
    /// are an older one or empty until it lands.
    pub shapes_pending: bool,
    /// It has shape edits (`Object::shapes`): moved, resized, turned or
    /// hidden shapes inside it.
    pub shape_edits: bool,
    /// The words and their settings when it is a text.
    pub text: Option<flatcraft_core::text::Text>,
    /// The words and their settings when it is handwriting.
    pub handwriting: Option<flatcraft_core::handwriting::Handwriting>,
    /// The bridge when it is one: it cuts nothing of its own, and
    /// Arrange once never packs it.
    pub bridge: Option<flatcraft_core::bridge::Bridge>,
    /// The settings when it is a basic shape (a line, rectangle, ...).
    pub basic_shape: Option<flatcraft_core::basic_shape::BasicShape>,
    /// The id of the step it belongs to.
    pub step: u32,
    /// The object it follows into its step when it is a projection.
    pub projection: Option<u64>,
    /// Its step is hidden in the window: the canvas neither draws nor
    /// picks it, but it is still cut (see [`ObjView::shown`]).
    pub step_hidden: bool,
    /// The style of each of its lines
    /// ([`flatcraft_engine::line_styles::resolve`]); `None` when every
    /// line is cut solid. The canvas tells by it whether its cut geometry
    /// still fits (`cutview`).
    pub line_styles: Option<Arc<flatcraft_engine::line_styles::RingStyles>>,
    /// The object's own line style (a picked line without a style of its
    /// own has it).
    pub line_style: flatcraft_core::line_style::LineStyle,
    /// Its base rings that are None here and cut in another step by a
    /// projection of its family, each with the id of that step. Empty for
    /// an object with no None line or no projection.
    pub cut_elsewhere: Vec<(usize, u32)>,
}

impl ObjView {
    /// Whether the canvas draws it and a click can pick it: it is visible
    /// and its step is not hidden. A hidden step is a view setting only,
    /// so every "is it cut" question still asks [`ObjView::is_cut`].
    pub fn shown(&self) -> bool {
        self.visible && !self.step_hidden
    }

    /// True for a picture (traced, or waiting for its trace).
    pub fn raster(&self) -> bool {
        self.kind == sources::FileKind::Raster
    }

    /// Whether the object is cut: shown, its Cut switch on, not greyed by
    /// a linked outline and not left over by its Auto-arrange group. The
    /// engine's one rule
    /// (`flatcraft_engine::offset::object_is_cut`); every "is it cut"
    /// question of the window asks here.
    pub fn is_cut(&self) -> bool {
        self.cut_when_selected() && !self.cut_alone
    }

    /// Whether Send selected only cuts the object when it is picked: as
    /// [`ObjView::is_cut`], but a test cut on its own before is cut again
    /// (`flatcraft_engine::job::restrict` clears `cut_alone`).
    pub fn cut_when_selected(&self) -> bool {
        self.visible && self.cut_enabled && self.greyed_by.is_none() && !self.overflow
    }

    /// Shown with its Cut switch on, and left uncut only because a linked
    /// outline greys it: drawn faint, with the outline's name as reason.
    pub fn is_greyed(&self) -> bool {
        self.visible && self.cut_enabled && self.greyed_by.is_some()
    }

    /// True for a linked outline (it follows its sources).
    pub fn is_outline(&self) -> bool {
        self.offset.is_some()
    }

    /// True for a test pattern: it keeps its true size and its direction,
    /// so it never turns, scales, mirrors or links.
    pub fn is_pattern(&self) -> bool {
        self.test_pattern.is_some()
    }

    /// True for a bridge: it cuts nothing of its own.
    pub fn is_bridge(&self) -> bool {
        self.bridge.is_some()
    }

    /// The points of the bridge placed on the mat, mm, as the engine
    /// places them (`flatcraft_engine::bridge::object::placed_points`).
    /// Empty for an object that is not a bridge.
    pub fn bridge_points(&self) -> Vec<kurbo::Point> {
        let Some(b) = &self.bridge else {
            return Vec::new();
        };
        let affine = self.transform.affine(self.local_bounds);
        b.points_mm
            .iter()
            .map(|p| affine * kurbo::Point::new(p[0], p[1]))
            .collect()
    }

    /// Same source, as `object.link` compares: the same page of the same
    /// allocation, else of the same length and bytes (copies, and two
    /// imports of one file).
    pub fn same_source(&self, other: &ObjView) -> bool {
        self.source_page == other.source_page
            && (Arc::ptr_eq(&self.source, &other.source) || *self.source == *other.source)
    }

    /// The engine's bounds in mat mm, as `document.state` reports them.
    pub fn bounds(&self) -> Option<kurbo::Rect> {
        // A bridge's box is its band's, as the engine sizes it
        // (`object.scale`): its line has no width of its own.
        if let Some(b) = &self.bridge {
            let points: Vec<[f64; 2]> = self.bridge_points().iter().map(|p| [p.x, p.y]).collect();
            return flatcraft_engine::bridge::span::band_box(&points, b.width_mm);
        }
        self.shape
            .bounds
            .map(|b| b + self.transform.center_mm.to_vec2())
    }

    /// The box Arrange once packs or packs around, built as the engine's
    /// `arrange_bounds` (the cut geometry's box, or for an untraced
    /// picture its image), so both agree to the last bit. `None` while the
    /// shape is still being built.
    pub fn arrange_bounds(&self) -> Option<kurbo::Rect> {
        self.shape
            .arrange
            .map(|b| b + self.transform.center_mm.to_vec2())
    }

    /// Its true box after Arrange once turns it about the centre of its
    /// box, built as `arrange.auto` builds it
    /// (`placement::turned_box`). `None` while the shape is being built.
    pub fn turned_arrange_bounds(&self) -> Option<kurbo::Rect> {
        Some(flatcraft_engine::placement::turned_box(
            self.arrange_bounds()?,
            self.transform.center_mm,
            self.shape.turned_arrange?,
        ))
    }
}

/// One step of the active document as the window shows it.
#[derive(Debug, Clone, PartialEq)]
pub struct StepRow {
    pub id: u32,
    pub name: String,
    /// The index of its colour (`Tokens::step_colours`).
    pub colour: u8,
    /// The colour of the sheet it is made from, when the step names one
    /// (`flatcraft_core::document::Step::material_colour`).
    pub material_colour: Option<[u8; 3]>,
    pub tool: flatcraft_core::document::Tool,
    /// How many objects belong to it (groups not counted).
    pub objects: usize,
    /// Hidden in the window (still cut).
    pub hidden: bool,
    /// The step being edited.
    pub active: bool,
    pub pause_before: bool,
    /// Why its pause cannot be turned off ("This step needs you to ...
    /// first, so FlatCraft has to pause."), `None` while it needs no hand
    /// action (`flatcraft_engine::steps::hand_action_reason`).
    pub hand_action_reason: Option<String>,
}

/// The active document as Layout draws it.
#[derive(Debug, Clone)]
pub struct Snapshot {
    pub doc_id: u64,
    /// What the object clipboard holds (one for every tab), `None` while
    /// it is empty.
    pub clipboard: Option<flatcraft_engine::clipboard::ClipboardInfo>,
    /// What a Paste would make, from the last look at the system clipboard
    /// (`ClipWorker::offer`), first kind first; `None` while unknown or
    /// when the clipboard cannot be read.
    pub clip_offer: Option<Vec<flatcraft_engine::paste::offer::Kind>>,
    /// A long command of the window (import, trace, open, export) runs or
    /// waits (`FlatCraftApp::long`): the actions that start one are dimmed.
    pub busy: bool,
    /// Why Send rests now (`CutState::send_rest`): a send of this
    /// document runs or just went out.
    pub send_rest: Option<&'static str>,
    /// The document's revision (`DocState::revision`): it changes with
    /// every change of the document, undo and redo included.
    pub doc_rev: u64,
    /// The profile store's revision (`ProfileStore::revision`): a
    /// simulation is valid only for the profiles it was run with.
    pub profiles_rev: u64,
    /// The materials revision (`Session::materials_revision`): what the
    /// steps cut with changes with it.
    pub materials_rev: u64,
    /// `Preferences::roll_start_gap()` as bits: part of every key of a
    /// planned cut.
    pub roll_gap: u64,
    /// The cut list's revision (`CutList::revision`): it says whether the
    /// list is full.
    pub cut_list_rev: u64,
    /// Asks why something cannot go on the cut list
    /// ([`super::put_on_list::why`]).
    pub list_check: Arc<super::put_on_list::ListCheck>,
    /// What the canvas's cut geometry is for now (`CutView::is_current`).
    pub cut_key: cutview::GeomKey,
    pub objects: Vec<ObjView>,
    /// The groups of objects over `objects` (see `flatcraft_core::nodes`).
    pub tree: Tree,
    pub selection: BTreeSet<u64>,
    pub job: JobSettings,
    /// The step being worked on (`Document::active_step`).
    pub active_step: flatcraft_core::document::StepId,
    /// The steps in cut order.
    pub steps: Vec<StepRow>,
    /// Which step is active and which are hidden. A view setting: it
    /// changes without a new [`Snapshot::doc_rev`], so whatever the window
    /// keeps per revision and draws or picks by step keys on it too.
    pub step_view: flatcraft_core::document::StepView,
    /// "All steps": the other steps are drawn undimmed. The window's own
    /// state (`PrepareState::all_steps_shown`), not the document's.
    pub all_steps_shown: bool,
    /// "Pick what stays" is on (`PrepareState::keep_pick`).
    pub keep_picking: bool,
    /// Where the job goes (`Session::goes_to`), part of every key of a
    /// planned cut: a machine can get another preset or blade while the
    /// document stays as it is.
    pub goes: flatcraft_engine::destination::Goes,
    /// The preset the job is planned with: [`Snapshot::cut_plotter`], else
    /// the document's. The roll, the start and every plan come from it.
    pub plotter: Option<PlotterProfile>,
    /// The preset the job plans with on the machine it goes to
    /// ([`super::cut_bar::MachineChoice::cut_plotter`]): what the job
    /// settings say the job does.
    pub cut_plotter: Option<PlotterProfile>,
    /// What the active step cuts with on the plotter, from the material
    /// database (without the step's speed and force overrides). A step's
    /// passes and blade setting pick the pool the values come from, so
    /// they always match the step here.
    pub material: Option<MaterialProfile>,
    /// The material's own values for the active step, without the step's
    /// passes and blade setting: what the change dots of passes and the
    /// blade setting compare with, and what their reset arrows put back.
    /// The same as [`Snapshot::material`] while the step sets neither.
    pub material_default: Option<MaterialProfile>,
    pub plotters: Vec<PresetInfo>,
    /// The material picker's entries, in picker order.
    pub material_cards: Vec<super::materials::MaterialCard>,
    /// The picker's "Recent" and "Tried on this machine".
    pub picks: super::materials::Picks,
    /// "Your setting" of the active step's material on its own (without
    /// the step's passes and blade setting), on the machine of the
    /// plotter: the Job card's first line.
    pub setting: flatcraft_materials::setting::SettingState,
    /// The blade of the active step, by the id its cuts have.
    pub blade: Option<String>,
    /// The active step's typed values are of another blade than it cuts
    /// with, or of none that is known.
    pub unsettled: Option<flatcraft_engine::step_tools::UnsettledValues>,
    /// The blade or pen of the active step: what to pick from and what to
    /// say about it.
    pub tool: super::step_tool::ToolFacts,
    /// "Which blade is in your ...?", while it is open for the blade of the
    /// active step, and why its answers wait.
    pub blade_question: Option<(BladeQuestion, Option<&'static str>)>,
    /// The steps whose blade has its own offset, by their id, with the
    /// machine and that blade: the offset in the preset does not count there.
    pub own_offsets: Vec<(u32, flatcraft_engine::machines::MachineId, String)>,
    /// FlatCraft's suggestion for the same: the Job card's second line,
    /// whose values [`Snapshot::material_default`] holds without a
    /// setting.
    pub suggestion: Option<flatcraft_materials::suggest::Suggestion>,
    /// What to set on the panel of a cutter that takes no force from
    /// FlatCraft, for the active step: a quiet line on the Job card.
    pub panel: Option<String>,
    /// The type's setting for a product without one, for the
    /// suggestion's card.
    pub type_hint: Option<String>,
    /// The person's machine of the plotter, that "Save as my setting"
    /// saves for; `None` on an export or without a machine.
    pub machine: Option<flatcraft_engine::machines::MachineId>,
    /// Set when the document's material was never cut on this computer:
    /// the Job card suggests a test cut.
    pub test_cut: Option<super::materials::TestCut>,
    pub mat: Option<Media>,
    /// The colour the mat is drawn in: its own, else the Settings default of
    /// the theme in use (`flatcraft_engine::prefs::resolved_mat_colour`).
    /// Everything that draws on the mat or picks a contrast colour from it
    /// reads this, never `Media::color`.
    pub mat_colour: [u8; 3],
    /// The cutting area, in mm: on a roll the part the design uses, in
    /// Prepare where it is cut ([`Snapshot::place`]).
    pub area: Option<kurbo::Rect>,
    /// The roll, when the media is one, as long as `area` needs it.
    pub roll: Option<flatcraft_engine::roll::RollExtent>,
    /// How the job lies on the roll, where only its size counts and not its
    /// place in Layout (`flatcraft_engine::start::only_size_counts`); `None`
    /// where the place counts. See [`Snapshot::roll_is_guide`].
    pub on_roll: Option<flatcraft_engine::start::OnRoll>,
    /// Set when the document's mat is gone and the plotter's first mat is
    /// used instead.
    pub mat_warning: Option<String>,
    /// Why the plotter preset cannot be used (a bad value).
    pub profile_problem: Option<String>,
    pub auto_reload: bool,
    /// The ribbon actions pinned as buttons (preference ids).
    pub ribbon_pins: Vec<String>,
    /// The distance between objects of the settings, in mm.
    pub object_distance_mm: f64,
    /// The spacing of the one-click Arrange once, in mm (preferences).
    pub auto_spacing_mm: f64,
    /// Whether the one-click Arrange once may turn objects (preferences).
    pub auto_turning: bool,
    /// What the one-click Arrange once packs by (preferences).
    pub auto_fit: flatcraft_core::auto_arrange::Fit,
    /// By shape put objects so close that the weed boxes around each of them
    /// run together ([`super::settings::WEED_BOXES_TOGETHER`]).
    pub weed_boxes_together: bool,
    /// The Arrange group by shape that is selected whole, and what it saves
    /// against by boxes; no answer yet while it is worked out.
    pub group_saved: Option<(u64, Option<Option<Saved>>)>,
    /// The width new bridges get, in mm (preferences, default 2).
    pub bridge_width_mm: f64,
    /// The shape the Shapes button starts: the one used last
    /// (preferences, a rectangle at first).
    pub shapes_last: flatcraft_core::basic_shape::BasicKind,
    /// The objects Auto bridges works on for the selection (all visible
    /// ones with nothing selected), as `object.auto_bridges` picks them
    /// (`commands::bridge::auto_chosen_in`).
    pub bridge_chosen: Vec<u64>,
    /// The image or the trace settings of the Trace dialog's object
    /// changed since the dialog opened (an agent retraced or reloaded it).
    pub trace_source_changed: bool,
    /// What a job build reads, when the snapshot was asked for it (Prepare,
    /// Debug panel). An error says why there is no job (a missing profile).
    pub job_input: Option<Result<JobInput, flatcraft_engine::CommandError>>,
    /// What the Prepare workspace plans, when the snapshot was asked for a
    /// job: the input of the active step alone (`JobInput::for_step`).
    /// With one step it is `job_input` itself.
    pub step_input: Option<Result<JobInput, flatcraft_engine::CommandError>>,
    /// The input of every step in cut order, for the time of each step
    /// (`cut::Estimates`): only with two or more steps, and only when the
    /// estimates of this document state are not there yet.
    pub step_inputs: Option<super::cut::StepInputs>,
    /// What the job knows about mirroring material cut from the back:
    /// the answer, and which steps are cut from the back.
    pub mirror: flatcraft_engine::mirror::MirrorFacts,
    /// How the cut lies that the Prepare workspace plans and draws: its
    /// flip, then its move to the origin of the roll. As in Layout outside
    /// Prepare, on an export machine (its file is written the right way
    /// round) and when nothing flips or moves. The objects under the
    /// toolpaths go with it (`cut::placed_at`); the Layout canvas never does.
    pub place: flatcraft_engine::start::CutPlace,
    /// The Prepare workspace shows it. Only there the cut lies where `place`
    /// says, and only there the start line shows.
    pub in_prepare: bool,
    /// Why the job does not start at the origin; `None` when it does.
    pub start_stay: Option<flatcraft_engine::start::Stay>,
    /// How many cut objects are mirrored by hand in a cut that mirrors
    /// them again (`flatcraft_engine::mirror::mirrored_twice`).
    pub mirrored_twice: usize,
    /// Why Auto bridges cannot hold the selection (it is in another step
    /// than the active one), `None` when it can.
    pub bridge_refusal: Option<String>,
    /// The folder File Output writes into for the document's plotter: the
    /// folder of its machine. `None` when the machine asks where to save.
    pub output_dir: Option<PathBuf>,
    /// The machines the Prepare bar offers and the one a send goes to.
    pub choice: Arc<super::cut_bar::MachineChoice>,
    pub config_dir: PathBuf,
    /// The document's project file, if it has one.
    pub project: Option<PathBuf>,
    /// The document has changes that are not in its file (or no file).
    pub dirty: bool,
    /// The project's one-line description (empty when none).
    pub description: String,
    /// The project's notes (empty when none).
    pub notes: String,
    /// The cut the Job card recalls for the document's material (see
    /// `CutLog::last_time`).
    pub last_time: Option<flatcraft_engine::cutlog::CutEntry>,
    /// The newest cut with the document's material nobody rated yet (see
    /// `CutLog::to_rate`).
    pub to_rate: Option<flatcraft_engine::cutlog::CutEntry>,
    /// The cut of the document's last send from this window, once it
    /// ended and while it can be rated: the Plan panel's "Rate this cut"
    /// (`cut::rate_offer`).
    pub rate_now: Option<flatcraft_engine::cutlog::CutEntry>,
    /// The newest cut with the active step's material rated good on the
    /// machine the job goes to (`Session::last_good_cut`), for the "It didn't cut right..." helper.
    pub last_good: Option<flatcraft_engine::troubleshoot::LastGood>,
    /// What differs from the last good cut of the active step's material
    /// on the machine a send goes to (`choice`), in the Prepare workspace only
    /// ([`recall_now`]). Empty elsewhere, on an export machine (that app
    /// sets the values), the Simulator and a pen step.
    pub recall: Vec<flatcraft_engine::recall::StepRecall>,
    /// The cut geometry the canvas draws (see [`cutview`]): `None` before
    /// the first build of this document, or without a plotter and a
    /// material.
    pub cut: Option<Arc<cutview::Shown>>,
    /// The shown, cut objects of which nothing is cut (all slivers, or
    /// covered in visible outline), with why and what to do
    /// (`cutview::Shown::faint_reason`), and the greyed originals
    /// (`cutview::greyed_reason`).
    pub nothing_cut: HashMap<u64, String>,
    /// Who follows whom: the linked outlines and their sources.
    pub links: OutlineLinks,
    /// The earlier cuts on the sheet of the design.
    pub earlier: super::earlier::View,
    /// The object the person is inside, when it is in this document.
    pub inside: Option<InsideView>,
    /// The group the person is in (`canvas::entered`), when the
    /// selection lies in it.
    pub entered: Option<u64>,
    /// The Auto-arrange groups the selection holds whole
    /// (`auto_group::whole_groups`), worked out once per snapshot, after
    /// `entered`: the window asks it many times a frame. `None` until it
    /// is worked out.
    pub whole: Option<Vec<u64>>,
    /// The live preview of a frame resize: the group, its frame now and
    /// where its members go in it (`layout::arrange` on what the drag
    /// prepared, the same as `pass::plan_for`).
    pub frame_preview: Option<(
        u64,
        kurbo::Rect,
        flatcraft_engine::auto_group::pass::GroupArranged,
    )>,
    /// The count badge next to the pointer while the frame of an
    /// Auto-copy group is drawn or resized: "12 copies" (see
    /// `copies::badge`, the count of the pass itself).
    pub copy_badge: Option<String>,
    /// The session's fonts (a clone shares the one library): the caret
    /// and the typed words are laid out with them.
    pub fonts: flatcraft_import::text::library::FontLibrary,
    /// The settings a new text starts with (`Session::text_defaults`).
    pub text_defaults: flatcraft_engine::text::TextDefaults,
    /// The settings a new handwriting starts with
    /// (`Session::handwriting_defaults`).
    pub handwriting_defaults: flatcraft_engine::handwriting::HandwritingDefaults,
    /// The hands there are, each with whether it can write
    /// (`Session::hands`).
    pub hands: flatcraft_engine::handwriting::hands::Hands,
    /// Whether FlatCraft can write with the hand used last.
    pub handwriter: flatcraft_engine::handwriting::Ready,
    /// The objects with changed words or settings that are not written.
    pub unwritten: Vec<u64>,
    /// The objects the person has written by hand right now.
    pub written_now: Vec<u64>,
    /// Who writes by hand right now, in any document: the window or an
    /// agent. A stopped writing counts until its last line gave up.
    pub busy_by: Option<flatcraft_engine::session::Origin>,
    /// The session's single-line scan once something started it, with
    /// how many styles it checked, of how many. The open font picker
    /// starts it.
    pub scan: Option<(usize, usize, Arc<flatcraft_engine::text::scan::Scan>)>,
}

/// The links between linked outlines and their sources in a snapshot,
/// read once per snapshot.
#[derive(Debug, Clone, Default)]
pub struct OutlineLinks {
    /// Each linked outline's sources that exist and are not outlines
    /// (`links::sources_of`), in listed order.
    pub by_outline: HashMap<u64, Vec<u64>>,
    /// Each source's linked outlines, in document order.
    pub by_source: HashMap<u64, Vec<u64>>,
}

impl OutlineLinks {
    /// The links of `doc`.
    pub fn of(doc: &flatcraft_core::document::Document) -> Self {
        let mut out = Self::default();
        for o in doc.objects.iter().filter(|o| o.offset.is_some()) {
            let sources: Vec<u64> = flatcraft_engine::offset::links::sources_of(doc, o)
                .iter()
                .map(|s| s.id.0)
                .collect();
            for s in &sources {
                out.by_source.entry(*s).or_default().push(o.id.0);
            }
            out.by_outline.insert(o.id.0, sources);
        }
        out
    }

    pub fn is_empty(&self) -> bool {
        self.by_outline.is_empty()
    }

    /// What moves when `ids` are dragged: `ids`, the sources of the
    /// outlines among them (a command on an outline moves its sources),
    /// and every outline all of whose sources move (it is carried along).
    /// An outline only some of whose sources move is not among them: it
    /// is made again at the drop. Each once, `ids` first.
    pub fn followers(&self, ids: &[u64]) -> Vec<u64> {
        let mut out: Vec<u64> = Vec::with_capacity(ids.len());
        let push = |id: u64, out: &mut Vec<u64>| {
            if !out.contains(&id) {
                out.push(id);
            }
        };
        for id in ids {
            push(*id, &mut out);
        }
        for id in ids {
            for s in self.by_outline.get(id).into_iter().flatten() {
                push(*s, &mut out);
            }
        }
        let moved = out.clone();
        for s in &moved {
            for o in self.by_source.get(s).into_iter().flatten() {
                if self.by_outline[o].iter().all(|x| moved.contains(x)) {
                    push(*o, &mut out);
                }
            }
        }
        out
    }

    /// Whether `id` moves along when `ids` are dragged
    /// ([`OutlineLinks::followers`]), without building the list: the
    /// canvas asks this for every object in every frame of a drag.
    pub fn follows(&self, ids: &[u64], id: u64) -> bool {
        // Dragged, or a source of a dragged outline.
        let moved = |s: u64| {
            ids.contains(&s)
                || self
                    .by_source
                    .get(&s)
                    .is_some_and(|outlines| outlines.iter().any(|o| ids.contains(o)))
        };
        if moved(id) {
            return true;
        }
        // An outline all of whose sources move.
        self.by_outline
            .get(&id)
            .is_some_and(|sources| !sources.is_empty() && sources.iter().all(|s| moved(*s)))
    }
}

impl Snapshot {
    /// What a free spot keeps clear of, from the cut-aware box each shape
    /// holds: every object counts, hidden, skipped and cut-alone ones too,
    /// and the frames of the Auto-arrange groups, as for
    /// `tools.test_patterns` with `place: free_spot`.
    pub fn taken_boxes(&self) -> Vec<kurbo::Rect> {
        self.objects
            .iter()
            .filter_map(ObjView::bounds)
            .chain(flatcraft_engine::auto_group::taken_frames(
                &self.tree,
                |l| self.object(l.0).is_some_and(|o| o.visible),
            ))
            .collect()
    }

    /// The step being edited: the active step, else the first.
    pub fn step(&self) -> &flatcraft_core::document::Step {
        self.job
            .step(self.active_step)
            .unwrap_or_else(|| self.job.primary())
    }

    /// The step object `id` belongs to.
    pub fn step_of(&self, id: u64) -> Option<&StepRow> {
        let step = self.object(id)?.step;
        self.steps.iter().find(|r| r.id == step)
    }

    /// True with more than one step: only then does the canvas draw steps
    /// apart.
    pub fn several_steps(&self) -> bool {
        self.steps.len() > 1
    }

    /// Whether object `o` is in the active step.
    pub fn in_active_step(&self, o: &ObjView) -> bool {
        o.step == self.active_step.0
    }

    /// The colour index of step `step`; 0 for a step it does not know.
    pub fn step_colour(&self, step: u32) -> u8 {
        self.steps
            .iter()
            .find(|r| r.id == step)
            .map_or(0, |r| r.colour)
    }

    /// The material colour of step `step`; `None` without one, and for a
    /// step it does not know.
    pub fn step_material_colour(&self, step: u32) -> Option<[u8; 3]> {
        self.steps.iter().find(|r| r.id == step)?.material_colour
    }

    /// The physical mat in app coordinates (the grid's 0,0 is the origin).
    pub fn mat_rect(&self, m: &Media) -> kurbo::Rect {
        media_rect(m)
    }

    /// Where the mat or the roll of the job lies in its plotter, and what the
    /// blade reaches of it; `None` when nobody measured anything.
    pub fn unreached(&self) -> Option<Unreached> {
        reach::of(
            self.plotter.as_ref()?,
            self.mat.as_ref()?,
            self.roll.as_ref(),
        )
    }

    /// What Fit shows: the mat, or on a roll the part the design uses with
    /// the roll's band around it.
    /// What lies beside a roll that is only a guide shows too.
    pub fn view_rect(&self, m: &Media) -> kurbo::Rect {
        let media = match self.roll {
            Some(r) => roll_rect(&r, self.unreached().as_ref()),
            None => return self.mat_rect(m),
        };
        if !self.roll_is_guide() {
            return media;
        }
        let shown = self.objects.iter().filter(|o| o.shown());
        shown
            .filter_map(ObjView::bounds)
            .filter(|b| b.is_finite())
            .fold(media, |all, b| all.union(b))
    }

    /// What the times of the steps are worked out for.
    pub fn estimate_key(&self) -> super::cut::EstimateKey {
        (
            self.doc_id,
            self.doc_rev,
            self.profiles_rev,
            self.materials_rev,
            self.roll_gap,
            self.goes.clone(),
        )
    }

    /// Whether the roll only shows how wide the material is, and the design
    /// may lie anywhere. Not where Prepare shows the job at the origin.
    pub fn roll_is_guide(&self) -> bool {
        self.on_roll.is_some() && self.place.start.is_none()
    }

    /// The job that is too large for the roll.
    pub fn too_large(&self) -> Option<&flatcraft_engine::start::Oversize> {
        match &self.on_roll {
            Some(flatcraft_engine::start::OnRoll::TooLarge(t)) => Some(t),
            _ => None,
        }
    }

    /// Where Arrange, Place beside and the mat-edge snap look: the cutting area, and
    /// on a roll as far down as the machine feeds (the engine's own rule).
    pub fn placement_area(&self) -> Option<kurbo::Rect> {
        self.roll.map(|r| r.limit).or(self.area)
    }

    pub fn selected(&self) -> impl Iterator<Item = &ObjView> {
        self.objects
            .iter()
            .filter(|o| self.selection.contains(&o.id))
    }

    pub fn object(&self, id: u64) -> Option<&ObjView> {
        self.objects.iter().find(|o| o.id == id)
    }

    /// What moves when `ids` are dragged: `ids` with the sources of the
    /// outlines among them and the outlines all of whose sources move
    /// (see [`OutlineLinks::followers`]).
    pub fn followers(&self, ids: &[u64]) -> Vec<u64> {
        self.links.followers(ids)
    }

    /// The one bridge selected on its own, shown and not inside an
    /// object: its points have handles.
    pub fn lone_bridge(&self) -> Option<&ObjView> {
        if self.inside.is_some() {
            return None;
        }
        let mut ids = self.selection.iter();
        let (Some(id), None) = (ids.next(), ids.next()) else {
            return None;
        };
        self.object(*id).filter(|o| o.is_bridge() && o.shown())
    }

    /// The one line selected on its own, shown and not inside an
    /// object: its ends have handles.
    pub fn lone_line(&self) -> Option<&ObjView> {
        if self.inside.is_some() {
            return None;
        }
        let mut ids = self.selection.iter();
        let (Some(id), None) = (ids.next(), ids.next()) else {
            return None;
        };
        self.object(*id).filter(|o| {
            o.visible
                && matches!(
                    o.basic_shape,
                    Some(flatcraft_core::basic_shape::BasicShape::Line { .. })
                )
        })
    }

    /// Whether `ids` hold objects and every one of them (each leaf of a
    /// group) is a bridge.
    pub fn all_bridges(&self, ids: &[u64]) -> bool {
        let mut leaves = ids
            .iter()
            .flat_map(|u| self.leaves_of(*u))
            .filter_map(|l| self.object(l))
            .peekable();
        leaves.peek().is_some() && leaves.all(ObjView::is_bridge)
    }

    /// The test pattern `ids` are, when they are one test pattern on its
    /// own: its W and H set the pattern's page.
    pub fn lone_pattern(&self, ids: &[u64]) -> Option<u64> {
        match ids {
            [id] if self.object(*id).is_some_and(ObjView::is_pattern) => Some(*id),
            _ => None,
        }
    }

    /// Why the objects `ids` cannot be scaled, turned, mirrored or linked
    /// because a test pattern is among them, as the engine says it: one
    /// pattern alone, or a pattern with others. `None` without a pattern.
    pub fn pattern_why(&self, ids: &[u64]) -> Option<&'static str> {
        use flatcraft_engine::commands::object::{PATTERN_IN_MIXED, PATTERN_LOCKED};
        if !ids
            .iter()
            .any(|id| self.object(*id).is_some_and(ObjView::is_pattern))
        {
            return None;
        }
        Some(if ids.len() == 1 {
            PATTERN_LOCKED
        } else {
            PATTERN_IN_MIXED
        })
    }

    /// Why the objects `ids` cannot become linked copies because a linked
    /// outline is among them (or in a group among them). `None` without
    /// one.
    pub fn outline_why_no_link(&self, ids: &[u64]) -> Option<&'static str> {
        ids.iter()
            .flat_map(|id| self.leaves_of(*id))
            .any(|id| self.object(id).is_some_and(ObjView::is_outline))
            .then_some(OUTLINE_NO_LINK)
    }

    /// What moves as one in the selection: whole groups, and objects
    /// picked inside a group or outside any (see `Tree::units`).
    pub fn units(&self) -> Vec<u64> {
        self.units_of(&self.selection.iter().copied().collect::<Vec<_>>())
    }

    /// What moves as one for the objects `ids`.
    pub fn units_of(&self, ids: &[u64]) -> Vec<u64> {
        let leaves: Vec<ObjectId> = ids.iter().map(|i| ObjectId(*i)).collect();
        self.tree.units(&leaves).into_iter().map(|u| u.0).collect()
    }

    /// The objects of a unit: the object itself, or all of a group's.
    pub fn leaves_of(&self, unit: u64) -> Vec<u64> {
        self.tree
            .leaves_of(ObjectId(unit))
            .into_iter()
            .map(|u| u.0)
            .collect()
    }

    pub fn is_group(&self, id: u64) -> bool {
        self.tree.is_group(ObjectId(id))
    }

    /// The common box of the objects `ids` (the engine's bounds).
    /// Hidden objects do not count, unless all of them are hidden, as the
    /// engine's `common_box`.
    pub fn box_of(&self, ids: &[u64]) -> Option<kurbo::Rect> {
        // A whole Auto-arrange group counts by its frame, unless it is
        // hidden, as the engine's `common_box`.
        let mut frames = Vec::new();
        let mut covered: std::collections::HashSet<u64> = std::collections::HashSet::new();
        for g in super::auto_group::whole_groups(self, ids) {
            let leaves = self.leaves_of(g);
            if leaves
                .iter()
                .any(|l| self.object(*l).is_some_and(|o| o.visible))
                && let Some(f) = self.frame_of(g)
            {
                frames.push(f);
                covered.extend(leaves);
            }
        }
        let objs: Vec<&ObjView> = ids
            .iter()
            .filter(|id| !covered.contains(id))
            .filter_map(|id| self.object(*id))
            .collect();
        let any_shown = !frames.is_empty() || objs.iter().any(|o| o.visible);
        objs.into_iter()
            .filter(|o| o.visible || !any_shown)
            .filter_map(ObjView::bounds)
            .chain(frames)
            .reduce(|a, b| a.union(b))
    }

    /// The frame of Auto-arrange group `group`, `None` for any other id.
    pub fn frame_of(&self, group: u64) -> Option<kurbo::Rect> {
        self.tree
            .group(ObjectId(group))
            .and_then(|g| g.auto_arrange.as_ref())
            .map(|a| a.frame)
    }

    /// The objects `object.copies` of `unit` copies: the unit's, and the
    /// units of the sources of every linked outline in it, so each copy
    /// of an outline has copies of its sources to follow
    /// (`links::with_sources`). The unit's first.
    pub fn copy_leaves(&self, unit: u64) -> Vec<u64> {
        let mut held = self.leaves_of(unit);
        for leaf in self.leaves_of(unit) {
            let Some(sources) = self.links.by_outline.get(&leaf) else {
                continue;
            };
            let missing: Vec<u64> = sources
                .iter()
                .copied()
                .filter(|s| !held.contains(s))
                .collect();
            for u in self.units_of(&missing) {
                for l in self.leaves_of(u) {
                    if !held.contains(&l) {
                        held.push(l);
                    }
                }
            }
        }
        held
    }

    /// The one unit a pattern of `ids` copies (`object.copies` takes one):
    /// the single unit of `ids`, or, when `ids` are a linked outline's unit
    /// and the units of its sources, the outline's unit, so the outline
    /// comes along. `None` for anything else.
    pub fn copy_unit(&self, ids: &[u64]) -> Option<u64> {
        let units = self.units_of(ids);
        if let [one] = units.as_slice() {
            return Some(*one);
        }
        let leaves: Vec<u64> = units.iter().flat_map(|u| self.leaves_of(*u)).collect();
        units.iter().copied().find(|u| {
            self.leaves_of(*u)
                .iter()
                .any(|l| self.links.by_outline.contains_key(l))
                && {
                    let copied = self.copy_leaves(*u);
                    leaves.iter().all(|l| copied.contains(l))
                }
        })
    }

    /// Whether `ids` are several units joined by outline links into one
    /// piece ([`Snapshot::pieces_of`]), such as an original with two of
    /// its outlines.
    pub fn one_outlined_piece(&self, ids: &[u64]) -> bool {
        let units = self.units_of(ids);
        units.len() > 1 && self.pieces_of(&units).len() == 1
    }

    /// The units of `units` that `object.rotate` turns as one piece:
    /// units joined by an outline link (a linked outline in one and one of
    /// its sources in another, or outlines with a shared source), as the
    /// engine joins them (`links::joined_units`). In the order of the
    /// first unit of each piece.
    pub fn pieces_of(&self, units: &[u64]) -> Vec<Vec<u64>> {
        let leaves: Vec<Vec<u64>> = units.iter().map(|u| self.leaves_of(*u)).collect();
        // The sources of the linked outlines in each unit.
        let sources: Vec<Vec<u64>> = leaves
            .iter()
            .map(|l| {
                l.iter()
                    .filter_map(|id| self.links.by_outline.get(id))
                    .flatten()
                    .copied()
                    .collect()
            })
            .collect();
        let mut root: Vec<usize> = (0..units.len()).collect();
        fn find(root: &mut [usize], mut i: usize) -> usize {
            while root[i] != i {
                root[i] = root[root[i]];
                i = root[i];
            }
            i
        }
        if !self.links.is_empty() {
            for i in 0..units.len() {
                for j in 0..units.len() {
                    let joined = i != j
                        && sources[i]
                            .iter()
                            .any(|s| leaves[j].contains(s) || sources[j].contains(s));
                    if joined {
                        let (a, b) = (find(&mut root, i), find(&mut root, j));
                        root[a.max(b)] = a.min(b);
                    }
                }
            }
        }
        let mut out: Vec<(usize, Vec<u64>)> = Vec::new();
        for (i, u) in units.iter().enumerate() {
            let r = find(&mut root, i);
            match out.iter_mut().find(|(k, _)| *k == r) {
                Some((_, list)) => list.push(*u),
                None => out.push((r, vec![*u])),
            }
        }
        out.into_iter().map(|(_, list)| list).collect()
    }

    /// The point a piece of [`Snapshot::pieces_of`] turns about, as
    /// `object.rotate` has it: a unit's own ([`Snapshot::unit_centre`]),
    /// or for a piece with a linked outline the centre of the common box
    /// of its objects and the outlines' sources.
    pub fn piece_centre(&self, piece: &[u64]) -> Option<kurbo::Point> {
        let leaves: Vec<u64> = piece.iter().flat_map(|u| self.leaves_of(*u)).collect();
        match piece {
            [u] if !self.object(*u).is_some_and(ObjView::is_outline) => self.unit_centre(*u),
            _ => {
                let mut shown = leaves.clone();
                for s in leaves.iter().filter_map(|l| self.links.by_outline.get(l)) {
                    shown.extend(s.iter().filter(|s| !leaves.contains(s)));
                }
                self.box_of(&shown).map(|b| b.center())
            }
        }
    }

    /// The point a unit turns about on its own, as `object.rotate` has it:
    /// an object's centre, a group's box centre.
    pub fn unit_centre(&self, unit: u64) -> Option<kurbo::Point> {
        match self.object(unit) {
            Some(o) => Some(o.transform.center_mm),
            None => self.box_of(&self.leaves_of(unit)).map(|b| b.center()),
        }
    }

    /// The angle of a unit as the Angle field shows it: an object's
    /// rotation, a group's own angle.
    pub fn unit_angle(&self, unit: u64) -> Option<f64> {
        match self.object(unit) {
            Some(o) => Some(o.transform.rotation_deg),
            None => self.tree.group(ObjectId(unit)).map(|g| g.rotation_deg),
        }
    }

    /// The name of an object or a group.
    pub fn name_of(&self, id: u64) -> Option<String> {
        match self.object(id) {
            Some(o) => Some(o.name.clone()),
            None => self.tree.group(ObjectId(id)).map(|g| g.name.clone()),
        }
    }

    /// How many different linked files the objects `ids` have: linked
    /// copies, and plain copies of one import, share one file. An object
    /// without a known file counts on its own.
    pub fn files_of(&self, ids: &[u64]) -> usize {
        let mut files: BTreeSet<&std::path::Path> = BTreeSet::new();
        let mut others = 0;
        for id in ids {
            match self.object(*id).and_then(|o| o.link.as_deref()) {
                Some(path) => {
                    files.insert(path);
                }
                None => others += 1,
            }
        }
        files.len() + others
    }

    /// How many objects are in the group of linked copies `group`.
    pub fn group_size(&self, group: u64) -> usize {
        self.objects
            .iter()
            .filter(|o| o.link_group == Some(group))
            .count()
    }

    /// How many linked copies a change of a shared setting (cut options,
    /// scale) of the selection changes: every member of the groups of the
    /// selected objects. `None` when no selected object is a linked copy.
    pub fn linked_reach(&self) -> Option<usize> {
        let groups: BTreeSet<u64> = self.selected().filter_map(|o| o.link_group).collect();
        (!groups.is_empty()).then(|| {
            self.objects
                .iter()
                .filter(|o| o.link_group.is_some_and(|g| groups.contains(&g)))
                .count()
        })
    }

    /// Visible objects that are cut and not inside the cutting area. None
    /// where the place does not count.
    pub fn outside_area(&self) -> usize {
        if self.on_roll.is_some() {
            return 0;
        }
        let Some(a) = self.area else {
            return 0;
        };
        self.objects
            .iter()
            .filter(|o| o.is_cut())
            .filter_map(ObjView::bounds)
            .filter(|b| !flatcraft_engine::commands::inside(*b, a))
            .count()
    }

    pub fn uncalibrated_mat(&self) -> bool {
        self.mat
            .as_ref()
            .is_some_and(|m| m.kind == MediaKind::Mat && !m.calibrated)
    }

    /// How many cut objects reach into the 5 mm band an uncalibrated mat
    /// keeps free inside its grid: they touch the grid but leave the
    /// cutting area. 0 on a calibrated mat or without a mat.
    pub fn in_inset_band(&self) -> usize {
        let (Some(a), Some(m)) = (self.area, &self.mat) else {
            return 0;
        };
        if !self.uncalibrated_mat() {
            return 0;
        }
        let grid = kurbo::Rect::new(0.0, 0.0, m.grid.width_mm, m.grid.height_mm);
        self.objects
            .iter()
            .filter(|o| o.is_cut())
            .filter_map(ObjView::bounds)
            .filter(|b| !flatcraft_engine::commands::inside(*b, a) && b.overlaps(grid))
            .count()
    }
}

/// The mat's card, with the calibration note while the mat is not
/// calibrated: the note lives here (the Mat row of the Job panel and the
/// Mat label and list of the Prepare bar), not in a pill that cannot be fixed.
pub fn mat_card(snap: &Snapshot) -> String {
    let card = if snap.on_roll.is_some() {
        super::inspector::job::MAT_CARD_ROLL
    } else {
        super::inspector::job::MAT_CARD
    };
    let mut card = if snap.uncalibrated_mat() {
        crate::ui::groups::with_note(card, &format!(" {UNCALIBRATED_NOTE}"))
    } else {
        card.to_string()
    };
    if let Some(r) = snap.roll {
        let used = roll_used_line(match &snap.on_roll {
            Some(OnRoll::Fits(start)) => start.used_mm(),
            _ => r.used_length_mm(),
        });
        card = crate::ui::groups::with_note(&card, &format!(" {used}"));
    }
    card
}

/// How much of the roll the job uses, in the Mat row's card.
pub fn roll_used_line(len_mm: f64) -> String {
    format!("Uses {} mm of the roll.", len_mm.round())
}

/// What an uncalibrated mat means, in the mat's card.
pub const UNCALIBRATED_NOTE: &str = "This mat is not calibrated yet, so FlatCraft keeps every cut 5 mm inside its printed grid, to be safe.";

/// Why Link copies is dimmed for a linked outline.
pub const OUTLINE_NO_LINK: &str = "An outline follows its original, so it never becomes a linked copy. Select only the originals to link them.";

/// The warning when an object reaches into that 5 mm band.
pub const INSET_BAND_WARNING: &str = "Too close to the edge of an uncalibrated mat";
/// Its card.
pub const INSET_BAND_CARD: &str = "Something reaches into the 5 mm strip at the edge of the printed grid. Move it 5 mm in from the grid's edge.\nThis mat is not calibrated yet, so FlatCraft keeps every cut out of that strip, which is marked on the mat. Position and size in the ribbon, or a drag, moves it.";

/// The used part of the roll `r` with all of its width: the job may use from
/// 0 on, and the material lies where `unreached` says.
pub(super) fn roll_rect(
    r: &flatcraft_engine::roll::RollExtent,
    unreached: Option<&Unreached>,
) -> kurbo::Rect {
    let all = kurbo::Rect::new(0.0, 0.0, r.width_mm, r.length_mm);
    unreached.map_or(all, |u| all.union(u.body))
}

/// The mat `m` as the canvas draws it, in app mm (0,0 the grid's 0,0): from
/// its corner when that was measured.
pub fn media_rect(m: &Media) -> kurbo::Rect {
    if let Some(u) = reach::on_mat(m) {
        return u.body;
    }
    kurbo::Rect::new(
        -m.grid.origin_x_mm,
        -m.grid.origin_y_mm,
        m.width_mm - m.grid.origin_x_mm,
        m.height_mm - m.grid.origin_y_mm,
    )
}

/// What [`Here`] was worked out from: the profiles' revision, where the job
/// goes, whose values it uses and the machines in the list with their presets.
type HereKey = (u64, Goes, Option<MachineId>, Vec<(MachineId, String)>);
/// What the last good cut was looked up with: the materials revision (the
/// cut log's is in it), the step's material and tool and the cut intent.
type GoodKey = (u64, String, Tool, Option<CutIntent>);

/// The machine of the last snapshot's job as the cut log knows it, the last
/// good cut on it, and the cut to rate: worked out again only when what they
/// read changed.
#[derive(Debug, Clone, Default)]
pub struct GoodCache {
    here: Option<(HereKey, Option<Here>)>,
    cut: Option<(GoodKey, Option<flatcraft_engine::cutlog::CutEntry>)>,
    to_rate: Option<((u64, String), Option<flatcraft_engine::cutlog::CutEntry>)>,
    /// How often each was worked out (for tests).
    pub builds: (u64, u64, u64),
    /// Runs between the reads of the revision and of the log (for tests).
    #[doc(hidden)]
    pub meanwhile: Option<fn(&std::path::Path)>,
}

impl GoodCache {
    /// Works out whose cuts count, when that changed. Returns whether it did.
    fn at(
        &mut self,
        s: &flatcraft_engine::Session,
        plotter: Option<&PlotterProfile>,
        goes: &Goes,
        values: Option<&MachineId>,
    ) -> bool {
        let list = s.machines.list.iter();
        let list = list.map(|m| (m.id.clone(), m.profile_id.clone())).collect();
        let key = (s.profiles.revision(), goes.clone(), values.cloned(), list);
        if self.here.as_ref().is_some_and(|(k, _)| *k == key) {
            return false;
        }
        self.builds.0 += 1;
        self.here = Some((key, plotter.and_then(|p| s.cuts_of(p, values))));
        self.cut = None;
        true
    }

    fn here(&self) -> Option<&Here> {
        self.here.as_ref()?.1.as_ref()
    }

    /// The last good cut of the material of `step` there.
    fn last_good(
        &mut self,
        revision: u64,
        step: &flatcraft_core::document::Step,
        intent: Option<CutIntent>,
        log: &flatcraft_engine::cutlog::CutLog,
    ) -> Option<flatcraft_engine::cutlog::CutEntry> {
        let key = (revision, step.material_id.clone(), step.tool, intent);
        if let Some((k, found)) = &self.cut
            && *k == key
        {
            return found.clone();
        }
        self.builds.1 += 1;
        let here = self.here();
        let found = here
            .and_then(|h| log.last_good_for(step, h, intent))
            .cloned();
        self.cut = Some((key, found.clone()));
        found
    }

    /// The cut with the material `id` to rate (`CutLog::to_rate`).
    fn next_to_rate(
        &mut self,
        revision: u64,
        id: &str,
        log: &flatcraft_engine::cutlog::CutLog,
    ) -> Option<flatcraft_engine::cutlog::CutEntry> {
        if let Some(((r, of), found)) = &self.to_rate
            && (*r, of.as_str()) == (revision, id)
        {
            return found.clone();
        }
        self.builds.2 += 1;
        let found = log.to_rate(id).cloned();
        self.to_rate = Some(((revision, id.to_string()), found.clone()));
        found
    }
}

/// Takes the snapshot. The lock is held only to copy what is needed;
/// shapes that changed are rebuilt after it is released.
pub fn snapshot(app: &mut FlatCraftApp, ctx: &egui::Context) -> Snapshot {
    snapshot_with(app, ctx, false)
}

/// What differs from the last good cut of `step` on the machine a send
/// goes to (`choice`), as the start check will say it: the step's values
/// on the preset a send plans with and that machine (its overrides over
/// the resolved material, as `JobInput::for_step` cuts it), the machine's
/// blade, the material's cut intent, and the preset's language and `VS`
/// (ruling X2: an HPGL preset never names force, and speed only as a sent
/// `VS`). Empty without a machine (the Simulator), on an export preset
/// (that app sets the values), for a pen step, or when the material does
/// not resolve.
fn recall_now(
    s: &flatcraft_engine::Session,
    step: &flatcraft_core::document::Step,
    choice: &super::cut_bar::MachineChoice,
    here: Option<&Here>,
    log: &flatcraft_engine::cutlog::CutLog,
) -> Vec<flatcraft_engine::recall::StepRecall> {
    use flatcraft_device::{Protocol, TransportSpec};
    use flatcraft_engine::cutlog::CutLanguage;
    let (Some(machine), Some(profile), Some(here)) = (&choice.machine, &choice.cut_plotter, here)
    else {
        return Vec::new();
    };
    if step.tool == flatcraft_core::document::Tool::Pen
        || profile.transport == TransportSpec::Simulator
    {
        return Vec::new();
    }
    let (language, hpgl_speed) = match &profile.protocol {
        Protocol::Export { .. } => return Vec::new(),
        Protocol::Hpgl { speed, .. } => (CutLanguage::Hpgl, *speed),
        _ => (CutLanguage::Gpgl, None),
    };
    let Ok(m) = s.resolve_material(step, profile, Some(&machine.id)) else {
        return Vec::new();
    };
    let now = flatcraft_engine::recall::StepNow {
        step_id: step.id.0,
        name: step.name.clone(),
        material_id: step.material_id.clone(),
        speed: flatcraft_engine::materials::speed_of(step, &m),
        force: flatcraft_engine::materials::force_of(step, &m),
        passes: step.passes.unwrap_or(m.passes),
        blade: s.blade_of_cut(step, profile, Some(&machine.id)),
        blade_depth: flatcraft_engine::materials::step_depth(step, &m),
        cut_intent: Some(m.cut_intent),
        language,
        hpgl_speed,
    };
    let name = |id: &str| s.blade_name(Some(&machine.id), id);
    flatcraft_engine::recall::recall(log, here, &[now], &name)
}

/// [`snapshot`], plus the job input when `want_job` is true. Shapes with
/// more than [`INLINE_ELEMENTS`] path elements are built on a worker
/// thread; until one is ready the object shows its last shape (or none),
/// and the window repaints when it arrives.
pub fn snapshot_with(app: &mut FlatCraftApp, ctx: &egui::Context, want_job: bool) -> Snapshot {
    let busy = app.long.busy();
    let all_steps_shown = app.ui.prepare.all_steps_shown;
    let keep_picking = app.ui.prepare.keep_pick.is_some();
    let last_jobs = app.ui.cut.last_job.clone();
    let rate_log;
    let cached = app.ui.cut.machine_cache.take();
    let place_cached = app.ui.cut.place_cache.take();
    let on_roll_cached = app.ui.prepare.on_roll_cache.take();
    let mut recall_cached = app.ui.cut.recall_cache.take();
    // A choice made under the lock whose jobs are still to be read.
    let mut fresh_choice = None;
    let runner;
    let cache = &mut app.ui.prepare.cache;
    let test_cut_cache = &mut app.ui.prepare.test_cut_cache;
    let ladder_pages = &mut app.ui.prepare.ladder_pages;
    let cards_cache = &mut app.ui.prepare.cards_cache;
    let inside = &mut app.ui.prepare.inside;
    let inside_view = &mut app.ui.prepare.inside_view;
    // A frame resize: its group and live frame. Without one, what it
    // prepared is dropped.
    let frame_live = app
        .ui
        .prepare
        .drag
        .as_ref()
        .and_then(super::auto_group::live_frame);
    let elsewhere_cache = &mut app.ui.prepare.elsewhere;
    let sent_elsewhere = &app.devices.elsewhere;
    let frame_prepared = &mut app.ui.prepare.frame_prepared;
    if frame_live.is_none() {
        *frame_prepared = None;
    }
    // The frame tool of an Auto-copy group with a drag: its source and
    // the frame drawn now. Without one, what it prepared is dropped.
    let copy_live = app
        .ui
        .prepare
        .frame_tool
        .as_ref()
        .filter(|t| t.copies)
        .and_then(|t| {
            let (a, b) = t.drag?;
            Some((
                t.doc_id,
                t.source?,
                super::auto_group::frame_of_drag(t, a, b),
            ))
        });
    let copy_prepared = &mut app.ui.prepare.copy_prepared;
    if copy_live.is_none() {
        *copy_prepared = None;
    }
    let mut copy_badge: Option<String> = None;
    cache.collect();
    let trace = &mut app.ui.trace;
    // Only Layout asks for the canvas's cut geometry; Prepare's plan builds
    // it anyway and fills the same cache.
    let ask_cut = app.ui.workspace == super::Workspace::Layout;
    // The frame, Text and shape tools belong to Layout: another
    // workspace ends them.
    if !ask_cut {
        app.ui.prepare.frame_tool = None;
        app.ui.prepare.text_tool = false;
        app.ui.prepare.handwriting_tool = false;
        app.ui.prepare.handwriting.forget_unused(None);
        app.ui.prepare.shape_tool = None;
    }
    let cut_view = &mut app.ui.prepare.cut_view;
    let landed = cut_view.poll(ctx);
    let mut misses: Vec<(usize, ShapeInput)> = Vec::new();
    let open: Vec<u64>;
    let cut_key: cutview::GeomKey;
    let wants_test_cut: bool;
    let ladder_page: Option<kurbo::Vec2>;
    let cut_pending: Option<Result<Arc<CutGeometry>, JobInput>>;
    let want_scan = super::inspector::font_picker::wants_scan(ctx);
    // The time of each step shows in Prepare only.
    let in_cut = app.ui.workspace == super::Workspace::Prepare;
    let estimates_key = app.ui.cut.estimates.key().cloned();
    let estimates_known = |key| estimates_key.as_ref() == Some(key);
    let mut snap = {
        let mut s = lock(&app.session);
        open = s.docs.iter().map(|d| d.id()).collect();
        let doc_id = s.doc().id();
        let job = s.doc().document.job.clone();
        let plotter_result = s.profiles.plotter(&job.plotter_id);
        // A preset with a bad value: say why and how to fix it.
        let profile_problem = plotter_result
            .as_ref()
            .err()
            .filter(|e| matches!(e, flatcraft_device::ProfileError::Invalid { .. }))
            .map(flatcraft_engine::commands::profile_problem_text);
        let document_plotter = plotter_result.ok();
        let goes = s.goes_to(doc_id);
        let pick = goes.machine.as_ref();
        // Whose blade and settings the job uses.
        let values = s.values_machine(doc_id);
        let choice = match cached {
            Some((key, choice))
                if key.matches(&s, doc_id, pick, &job.plotter_id, sent_elsewhere) =>
            {
                app.ui.cut.machine_cache = Some((key, Arc::clone(&choice)));
                choice
            }
            _ => {
                let key = super::cut_bar::ChoiceKey::of(
                    &s,
                    doc_id,
                    pick,
                    &job.plotter_id,
                    sent_elsewhere,
                );
                let made = super::cut_bar::MachineChoice::of(
                    &s,
                    pick,
                    &job.plotter_id,
                    document_plotter.as_ref(),
                );
                fresh_choice = Some(key);
                Arc::new(made)
            }
        };
        // The preset the job is planned with, for all that says how it is
        // cut: the roll and its start, the plan, the material's values. The
        // machine may have another one of the document's plotter model.
        let plotter = choice
            .cut_plotter
            .clone()
            .or_else(|| document_plotter.clone());
        let on_its_preset = plotter.as_ref().is_none_or(|p| p.id == job.plotter_id);
        let roll = plotter
            .as_ref()
            .and_then(|p| flatcraft_engine::roll::extent(&mut s, p));
        let st = s.doc();
        // The step being edited: its material shows, its plan is cut.
        let active = st.document.active_step();
        let active_step = job.step(active).unwrap_or_else(|| job.primary());
        let step_material_id = active_step.material_id.clone();
        // What the active step cuts with on this plotter, from the
        // material database.
        let resolve = |step: &flatcraft_core::document::Step| {
            plotter
                .as_ref()
                .and_then(|p| s.resolve_material(step, p, values.as_ref()).ok())
        };
        let material = resolve(active_step);
        // What the job is written with (see `cut_bar::written_with`).
        let written = choice.cut_plotter.as_ref().or(plotter.as_ref());
        let panel = written.and_then(|p| s.panel_line_of(active_step, p));
        // Without the step's passes and blade setting: the material's own
        // values, the base of their change dots.
        let material_default =
            if active_step.passes.is_some() || active_step.blade_setting.is_some() {
                let mut plain = active_step.clone();
                plain.passes = None;
                plain.blade_setting = None;
                resolve(&plain)
            } else {
                material.clone()
            };
        // The document's cut geometry (the canvas, the checks) is built
        // with the first step's material, as the engine builds it.
        let whole_material = if active_step.id == job.primary().id {
            material.clone()
        } else {
            resolve(job.primary())
        };
        // The mat is drawn from the unchecked preset, so a bad value never
        // leaves the canvas blank.
        let shown_plotter = plotter
            .clone()
            .or_else(|| s.profiles.plotter_to_show(&job.plotter_id).ok());
        let effective = shown_plotter
            .as_ref()
            .and_then(|p| flatcraft_engine::commands::effective_media(p, &job).ok())
            .map(|(m, warning)| (m.clone(), warning));
        let area = shown_plotter
            .as_ref()
            .zip(effective.as_ref())
            .and_then(|(p, (m, _))| p.cutting_area(&m.id))
            .map(|a| roll.map_or(a, |r| r.used));
        let (mat, mat_warning) = effective.unzip();
        let dark = ctx.global_style().visuals.dark_mode;
        let mat_colour = mat.as_ref().map_or_else(
            || s.prefs.mat_default(dark),
            |m| flatcraft_engine::prefs::resolved_mat_colour(m, &s.prefs, dark),
        );
        // The revision first: a line written between the two reads is then in
        // a log of a newer revision, and the next snapshot looks again.
        let revision = s.materials_revision();
        if let Some(meanwhile) = app.ui.prepare.good_cache.meanwhile {
            meanwhile(&s.config_dir);
        }
        let cut_log = s.cut_log();
        rate_log = Arc::clone(&cut_log);
        let job_lines =
            cards_cache.lines(&s, active_step, plotter.as_ref(), values.as_ref(), &cut_log);
        let goes_to = s.destination(st.id()).ok();
        let unsettled = goes_to
            .as_ref()
            .and_then(|to| s.unsettled_values(active_step, &to.plotter, to.machine_id()));
        let tool = goes_to.as_ref().map_or_else(Default::default, |to| {
            super::step_tool::ToolFacts::of(&s, active_step, to, sent_elsewhere)
        });
        let blade_question = goes_to.as_ref().and_then(|to| {
            let q = s.blade_question_of_step(active_step, &to.plotter, to.machine_id())?;
            let cuts = s.jobs.cutting_on(&q.machine) || sent_elsewhere.contains(&q.machine);
            Some((q, cuts.then_some(JOB_RUNS)))
        });
        let own_offsets = goes_to.as_ref().map_or_else(Vec::new, |to| {
            let blade = |step| s.blade_with_own_offset(step, &to.plotter, to.machine_id());
            let steps = st.document.job.steps.iter();
            steps
                .filter_map(|step| blade(step).map(|(m, tool)| (step.id.0, m, tool)))
                .collect()
        });
        let mat_warning = mat_warning.flatten();
        let trace_source_changed = trace.as_mut().is_some_and(|d| {
            d.doc_id == st.id()
                && match st.document.get(flatcraft_core::document::ObjectId(d.id)) {
                    Some(
                        o @ Object {
                            source: Source::Raster { bytes, trace, .. },
                            ..
                        },
                    ) => d.rev.changed(bytes, trace, &o.geometry),
                    _ => false,
                }
        });
        let mut objects = Vec::with_capacity(st.document.objects.len());
        let min_width = flatcraft_engine::commands::knife_of(&s);
        let left = flatcraft_engine::offset::links::left_out(&st.document);
        let links = OutlineLinks::of(&st.document);
        // Read once per change of the document.
        let elsewhere = match elsewhere_cache {
            Some((d, rev, found)) if *d == doc_id && *rev == st.revision() => found.clone(),
            _ => {
                let found = Arc::new(flatcraft_engine::line_styles::cut_elsewhere_all(
                    &st.document,
                ));
                *elsewhere_cache = Some((doc_id, st.revision(), found.clone()));
                found
            }
        };
        for (i, o) in st.document.objects.iter().enumerate() {
            let styles = flatcraft_engine::line_styles::resolve(o);
            let (shape, shapes_pending) =
                match cache.current(doc_id, o.id.0, &ShapeKey::of(o, min_width)) {
                    Some(shape) => (shape, false),
                    None => {
                        let stale = cache.shape(doc_id, o.id.0);
                        let mut input = ShapeInput::of(o, min_width);
                        input.counted = cache.counted(doc_id, o.id.0, &o.geometry);
                        misses.push((i, input));
                        (stale.unwrap_or_default(), true)
                    }
                };
            objects.push(ObjView {
                id: o.id.0,
                name: o.name.clone(),
                kind: sources::source_kind(&o.source),
                visible: o.visible,
                cut_enabled: o.cut_enabled,
                offset: o.offset.clone(),
                greyed_by: left.greyed.get(&o.id).map(|g| g.0),
                overflow: left.overflow.contains_key(&o.id),
                overflow_kind: left
                    .overflow
                    .get(&o.id)
                    .and_then(|g| st.document.group_node(*g)?.auto_arrange.as_ref())
                    .map(flatcraft_engine::auto_group::Kind::of),
                cut_alone: o.cut_alone,
                transform: o.transform,
                cut: o.cut,
                keep: o.keep,
                link: o.link.as_ref().map(|l| l.path.clone()),
                source_link: o.link.clone(),
                link_group: o.link_group.map(|g| g.0),
                parent: o.parent.map(|g| g.0),
                source: match &o.source {
                    Source::Svg { bytes, .. }
                    | Source::Raster { bytes, .. }
                    | Source::Pdf { bytes, .. }
                    | Source::Dxf { bytes, .. } => bytes.clone(),
                },
                source_page: match o.source {
                    Source::Pdf { page, .. } => page,
                    Source::Svg { .. } | Source::Raster { .. } | Source::Dxf { .. } => 0,
                },
                geometry: o.geometry.clone(),
                local_bounds: o.local_bounds,
                test_pattern: o.test_pattern.clone(),
                page: o
                    .test_pattern
                    .as_ref()
                    .and_then(|_| flatcraft_engine::commands::placed_frame(o)),
                shapes: shape.counts,
                colours: shape.colours.clone(),
                shapes_pending,
                shape_edits: o.shapes.is_some(),
                text: o.text.clone(),
                handwriting: o.handwriting.clone(),
                bridge: o.bridge.clone(),
                basic_shape: o.basic_shape.clone(),
                step: o.step.0,
                projection: o.projection.map(|p| p.source.0),
                step_hidden: st.document.step_view.hidden.contains(&o.step),
                line_styles: styles,
                line_style: o.line_style.clone(),
                cut_elsewhere: elsewhere
                    .get(&o.id)
                    .map(|found| found.iter().map(|(r, step)| (*r, step.0)).collect())
                    .unwrap_or_default(),
                shape,
            });
        }
        let tree = st.document.tree();
        let earlier = app.ui.earlier.view(&s, st);
        // An Auto-arrange group keeps clear of them while its frame is drawn.
        let around = match frame_live.is_some() || copy_live.is_some() {
            true => flatcraft_engine::earlier::around::Around::of(&s, st),
            false => Default::default(),
        };
        let frame_preview = frame_live.and_then(|(g, frame)| {
            let a = tree.group(ObjectId(g))?.auto_arrange.as_ref()?;
            let key = (doc_id, g, st.revision());
            let fresh = !frame_prepared
                .as_ref()
                .is_some_and(|(d, pg, rev, _)| (*d, *pg, *rev) == key);
            if fresh {
                let p = flatcraft_engine::auto_group::pass::prepare(
                    &st.document,
                    ObjectId(g),
                    min_width,
                    &around,
                );
                *frame_prepared = Some((key.0, key.1, key.2, FramePrepared(Arc::new(p))));
            }
            let (_, _, _, p) = frame_prepared.as_ref()?;
            let settings = flatcraft_core::auto_arrange::AutoArrange { frame, ..a.clone() };
            // An Auto-copy group: the copies the pass would make, each
            // with the source's member. Unit i shows as the i-th unit the
            // pass keeps (copies go from the end, never the source), or
            // as the source when the group has no such unit yet.
            let source = a.copies.map(|c| c.source);
            if let Some(src) = source
                && let Some(member) = p.0.members.iter().find(|m| m.key == src)
            {
                let plan = copies::plan(&settings, member, &p.0.obstacles);
                copy_badge = Some(copies::badge(&plan));
                let (keys, _) =
                    copies::split_units(tree.children(Some(ObjectId(g))), src, plan.count as usize);
                let key = |i: u32| keys.get(i as usize).copied().unwrap_or(src);
                let arranged = flatcraft_engine::auto_group::pass::GroupArranged {
                    places: plan
                        .arranged
                        .places
                        .into_iter()
                        .map(|p| flatcraft_engine::auto_group::Place {
                            key: key(p.key),
                            at: p.at,
                            turn_deg: p.turn_deg,
                        })
                        .collect(),
                    overflow: plan.arranged.overflow.into_iter().map(key).collect(),
                };
                return Some((g, frame, arranged));
            }
            Some((
                g,
                frame,
                flatcraft_engine::auto_group::layout::arrange(
                    &settings,
                    &p.0.members,
                    &p.0.obstacles,
                ),
            ))
        });
        // The frame tool of an Auto-copy group: the count for the frame
        // drawn now, from what the drag prepared for its source.
        if let Some((tool_doc, src, frame)) = copy_live
            && tool_doc == doc_id
        {
            // A new group takes the distance of the settings.
            let spacing_mm = s.prefs.object_distance();
            let key = [doc_id, src, st.revision(), spacing_mm.to_bits()];
            let fresh = !copy_prepared.as_ref().is_some_and(|(was, _)| *was == key);
            if fresh {
                let source = ObjectId(src);
                let p =
                    copies::prepare_source(&st.document, source, min_width, &around, spacing_mm)
                        .map(|p| FramePrepared(Arc::new(p)));
                *copy_prepared = Some((key, p));
            }
            if let Some((_, Some(p))) = copy_prepared.as_ref()
                && let Some(member) = p.0.members.first()
            {
                let settings = flatcraft_core::auto_arrange::AutoArrange {
                    copies: Some(flatcraft_core::auto_arrange::AutoCopies {
                        source: ObjectId(src),
                        count: None,
                    }),
                    spacing_mm,
                    ..flatcraft_core::auto_arrange::AutoArrange::new(frame)
                };
                copy_badge = Some(copies::badge(&copies::plan(
                    &settings,
                    member,
                    &p.0.obstacles,
                )));
            }
        }
        let inside = super::inside::view_now(inside, inside_view, doc_id, &st.document, &tree);
        // The cut geometry the canvas draws: the document's cache when it
        // fits the document now, else an input for the worker. Nothing is
        // built here.
        if let Some(landed) = &landed {
            s.offer_cut_geometry(landed.0, landed.1, &landed.2);
        }
        cut_key = (
            doc_id,
            st.revision(),
            s.profiles.revision(),
            s.materials.revision,
        );
        // A pen cuts nothing, so there is no cut to test.
        wants_test_cut = active_step.tool == Tool::Blade
            && !cut_log.has_cut(&s.materials.data, &step_material_id);
        ladder_page = material
            .as_ref()
            .filter(|_| wants_test_cut)
            .and_then(|m| ladder_pages.get(&s, &m.id, None, false));
        // The canvas draws the document as the engine has it, with the
        // document's own preset.
        let canvas_material = if on_its_preset {
            whole_material.clone()
        } else {
            document_plotter
                .as_ref()
                .and_then(|p| s.resolve_material(job.primary(), p, None).ok())
        };
        let cut_now = match (&document_plotter, &canvas_material) {
            (Some(_), Some(_)) => s.current_cut_geometry().map(Ok),
            _ => None,
        };
        cut_pending = match (cut_now, &document_plotter, &canvas_material) {
            (Some(g), _, _) => Some(g),
            (None, Some(own), Some(m)) if ask_cut && !cut_view.asked(cut_key) => {
                let on_its_mat = s.design_plotter(doc_id).ok();
                let p = on_its_mat.as_ref().unwrap_or(own);
                let no_sheet = Default::default();
                Some(Err(JobInput::from_parts_on(
                    &st.document,
                    s.plotter_of_step(st.document.job.primary(), p, None),
                    m,
                    Some(&no_sheet),
                )
                .with_seed(st.cached_cut_geometry())
                .shared(cut_key)))
            }
            _ => None,
        };
        let good = &mut app.ui.prepare.good_cache;
        if good.at(&s, plotter.as_ref(), &goes, values.as_ref()) {
            recall_cached = None;
        }
        let to_rate = good.next_to_rate(revision, &step_material_id, &cut_log);
        let last_good = good.last_good(
            revision,
            active_step,
            material.as_ref().map(|m| m.cut_intent),
            &cut_log,
        );
        // With the names of the blades, which may change any time.
        let last_good = last_good
            .zip(plotter.as_ref())
            .map(|(cut, p)| s.last_good_of(&cut, active_step, p, values.as_ref()));
        // What differs from the last good cut: worked out again only when
        // what it reads changed.
        let recall = if in_cut {
            let key: super::cut::RecallKey = (
                doc_id,
                st.revision(),
                s.profiles.revision(),
                revision,
                active_step.id.0,
                choice.cut_plotter.as_ref().map(|p| p.id.clone()),
                choice.machine.clone(),
                s.prefs.default_material.clone(),
            );
            let recall = match recall_cached {
                Some((k, r)) if k == key => r,
                _ => recall_now(&s, active_step, &choice, good.here(), &cut_log),
            };
            app.ui.cut.recall_cache = Some((key, recall.clone()));
            recall
        } else {
            Vec::new()
        };
        runner = Arc::clone(&s.jobs);
        let clipboard = s.clipboard_info();
        let bridge_chosen = flatcraft_engine::commands::bridge::auto_chosen_in(
            &st.document,
            &st.selection.iter().map(|i| i.0).collect::<Vec<_>>(),
        );
        // Mirror for iron-on: the answer and the steps cut from the back.
        // Only the Prepare workspace's plan is flipped and moved to the
        // origin of a roll; the canvas's input stays as the document is.
        let mirror = flatcraft_engine::mirror::MirrorFacts::from_session(&st.document, &s);
        let exports = plotter
            .as_ref()
            .is_some_and(|p| matches!(p.protocol, flatcraft_device::Protocol::Export { .. }));
        // Worked out once per document state, profiles and plotter: it
        // measures every object's cut box.
        let roll_gap = s.prefs.roll_start_gap().to_bits();
        let place_key: super::cut::PlaceKey = (
            doc_id,
            st.revision(),
            s.profiles.revision(),
            s.materials_revision(),
            roll_gap,
            goes.clone(),
        );
        let (on_roll, placing) = match &plotter {
            Some(p) => {
                let (found, placing) = match on_roll_cached {
                    Some((k, found, placing)) if k == place_key => (found, placing),
                    _ => {
                        let placing = s.plotter_of_job(&st.document, p, pick);
                        let found = flatcraft_engine::start::on_roll(
                            &st.document,
                            &placing,
                            flatcraft_engine::commands::knife_of_plotter(p),
                            s.prefs.roll_start_gap(),
                        );
                        (found, placing)
                    }
                };
                let kept = (place_key.clone(), found.clone(), placing.clone());
                app.ui.prepare.on_roll_cache = Some(kept);
                (found, Some(placing))
            }
            None => (None, None),
        };
        let cut_place = match (&plotter, &placing) {
            (Some(p), Some(placing)) if want_job && in_cut && !exports => {
                let place = match place_cached {
                    Some((k, place)) if k == place_key => place,
                    _ => flatcraft_engine::start::cut_place(
                        &st.document,
                        &mirror,
                        placing,
                        flatcraft_engine::commands::knife_of_plotter(p),
                        s.prefs.roll_start_gap(),
                    ),
                };
                app.ui.cut.place_cache = Some((place_key, place.clone()));
                place
            }
            _ => Default::default(),
        };
        let start_stay = match &on_roll {
            _ if roll.is_none() => Some(Stay::Mat),
            _ if exports => Some(Stay::Export),
            None => Some(Stay::Off),
            Some(OnRoll::Empty) => Some(Stay::Nothing),
            Some(OnRoll::TooLarge(job)) => Some(Stay::TooLarge(job.size)),
            Some(OnRoll::Fits(_)) => None,
        };
        // Prepare shows the part of the roll the moved job uses.
        let (roll, area) = match &cut_place.start {
            Some(start) => (
                roll.map(|r| flatcraft_engine::roll::RollExtent {
                    used: start.area,
                    length_mm: start.length_mm,
                    ..r
                }),
                Some(start.area),
            ),
            None => (roll, area),
        };
        // Layout's own plan (what stays) is of the job as it is cut too, but
        // never mirrored. The canvas draws it back where the objects are.
        let plan_place = match &on_roll {
            Some(OnRoll::Fits(start)) if want_job && !in_cut => flatcraft_engine::start::CutPlace {
                start: Some(*start),
                ..Default::default()
            },
            _ => cut_place.clone(),
        };
        let mirrored_twice = if in_cut && !exports {
            flatcraft_engine::mirror::mirrored_twice(&st.document, &mirror).len()
        } else {
            0
        };
        let offsets = match &plotter {
            Some(p) if want_job => s.offsets_of_steps(&st.document, p, pick),
            _ => Default::default(),
        };
        let no_go = match want_job {
            true => flatcraft_engine::earlier::around::Around::of(&s, st).no_go(),
            false => Default::default(),
        };
        let in_job = |input: JobInput| {
            let input = input.with_offsets_of(&offsets).keeping_off(&no_go);
            match &placing {
                Some(placing) => input.in_job_on(placing),
                None => input,
            }
        };
        let for_cut =
            |input: JobInput| in_job(input.with_mirror(mirror.clone())).placed(&plan_place);
        // What lies on the sheets, for the alignment cut of a blade that
        // FlatCraft steers: read once per document state, and all steps
        // share it.
        let steered = plotter.as_ref().is_some_and(|p| {
            matches!(
                p.knife_compensation,
                flatcraft_device::KnifeCompensation::Host { .. }
            )
        });
        let sheet = (want_job && steered).then(|| st.sheet());
        let job_input = want_job.then(|| match (&plotter, &whole_material) {
            // The document's cached cut geometry seeds the build,
            // which runs outside the lock (`CutState::update`).
            // The canvas worker builds under the same key: one build
            // serves both, while both cut with the same knife.
            (Some(p), Some(m)) => {
                let blade = s.plotter_of_step(st.document.job.primary(), p, pick);
                let input = JobInput::from_parts_on(&st.document, blade, m, sheet.as_ref())
                    .with_seed(st.cached_cut_geometry())
                    .to_be_mirrored(&st.document, mirror.clone());
                let input = in_job(input);
                Ok(if on_its_preset {
                    input.shared(cut_key)
                } else {
                    input
                })
            }
            _ => JobInput::of(&s),
        });
        // With several steps, or a pen step, the Prepare workspace plans the
        // active step as a send cuts it (`JobInput::for_step`): only its
        // objects, and a pen's as they are. Those are not the document's
        // objects: it never shares the canvas's build, and its geometry
        // never goes into the document's cache.
        let several = st.document.job.steps.len() > 1;
        let pen = st
            .document
            .job
            .step(active)
            .is_some_and(|s| s.tool == flatcraft_core::document::Tool::Pen);
        // A flipped or moved cut is not the document's either.
        let step_input = if several || pen || !plan_place.is_layout() {
            want_job.then(|| match (&plotter, &material) {
                (Some(p), Some(m)) => {
                    let blade = s.plotter_of_step(active_step, p, pick);
                    Ok(for_cut(
                        JobInput::for_step_on(&st.document, active, blade, m, sheet.as_ref())
                            .with_seed(st.cached_cut_geometry()),
                    ))
                }
                _ => JobInput::of_step(&s, active),
            })
        } else {
            job_input.clone()
        };
        // The estimates follow the speed: the material data and the cut
        // log (a new setting) change it too.
        let estimate_key = (
            doc_id,
            st.revision(),
            s.profiles.revision(),
            s.materials_revision(),
            roll_gap,
            goes.clone(),
        );
        let step_inputs =
            (several && want_job && in_cut && !estimates_known(&estimate_key)).then(|| {
                super::cut::StepInputs {
                    key: estimate_key,
                    inputs: st
                        .document
                        .job
                        .steps
                        .iter()
                        .map(|step| {
                            let input = match (&plotter, resolve(step)) {
                                (Some(p), Some(m)) => Ok(for_cut(
                                    JobInput::for_step_on(
                                        &st.document,
                                        step.id,
                                        s.plotter_of_step(step, p, pick),
                                        &m,
                                        sheet.as_ref(),
                                    )
                                    .with_seed(st.cached_cut_geometry()),
                                )),
                                _ => JobInput::of_step(&s, step.id),
                            };
                            (step.id.0, input)
                        })
                        .collect(),
                }
            });
        Snapshot {
            goes,
            doc_id: st.id(),
            clip_offer: app.sysclip.offer(clipboard.is_some()),
            clipboard,
            busy,
            send_rest: None,
            doc_rev: st.revision(),
            profiles_rev: s.profiles.revision(),
            materials_rev: s.materials_revision(),
            roll_gap,
            cut_list_rev: s.cut_list.revision(),
            list_check: Arc::clone(&app.list_check),
            cut_key,
            objects,
            tree,
            selection: st.selection.iter().map(|i| i.0).collect(),
            job,
            active_step: st.document.active_step(),
            steps: st
                .document
                .job
                .steps
                .iter()
                .map(|step| StepRow {
                    id: step.id.0,
                    name: step.name.clone(),
                    colour: step.colour.0,
                    material_colour: step.material_colour,
                    tool: step.tool,
                    objects: st
                        .document
                        .objects
                        .iter()
                        .filter(|o| o.step == step.id)
                        .count(),
                    hidden: st.document.step_view.hidden.contains(&step.id),
                    active: step.id == st.document.active_step(),
                    pause_before: step.pause_before,
                    hand_action_reason: flatcraft_engine::steps::hand_action_reason(
                        &s,
                        &st.document,
                        step.id,
                    ),
                })
                .collect(),
            step_view: st.document.step_view.clone(),
            all_steps_shown,
            keep_picking,
            cut_plotter: choice.cut_plotter.clone(),
            plotter: plotter.clone(),
            material: material.clone(),
            material_default,
            plotters: s.profiles.plotters(),
            material_cards: cards_cache.get(&s, plotter.as_ref(), values.as_ref(), &cut_log),
            picks: cards_cache.picks(&s, values.as_ref(), &cut_log),
            setting: job_lines.setting,
            blade: job_lines.blade,
            unsettled,
            tool,
            blade_question,
            own_offsets,
            suggestion: job_lines.suggestion,
            panel,
            type_hint: job_lines.type_hint,
            machine: job_lines.machine,
            // Filled in below, from the boxes of the objects' shapes.
            test_cut: None,
            mat,
            mat_colour,
            area,
            roll,
            on_roll,
            mat_warning,
            profile_problem,
            auto_reload: s.prefs.auto_reload,
            ribbon_pins: s.prefs.ribbon_pins.clone(),
            object_distance_mm: s.prefs.object_distance(),
            auto_spacing_mm: arrange::remembered_spacing(
                &arrange::memory_from_prefs(&s.prefs.tool_cards),
                s.prefs.object_distance(),
            ),
            auto_turning: arrange::remembered_turning(&arrange::memory_from_prefs(
                &s.prefs.tool_cards,
            )),
            auto_fit: arrange::remembered_fit(&arrange::memory_from_prefs(&s.prefs.tool_cards)),
            weed_boxes_together: false,
            group_saved: None,
            bridge_width_mm: super::bridge_tool::width_from_prefs(&s.prefs.tool_cards),
            shapes_last: super::shape_tool::last_kind(&s.prefs.tool_cards),
            bridge_chosen: bridge_chosen
                .as_ref()
                .map(|ids| ids.iter().map(|i| i.0).collect())
                .unwrap_or_default(),
            bridge_refusal: bridge_chosen.err().map(|e| e.to_string()),
            trace_source_changed,
            job_input,
            step_input,
            step_inputs,
            mirror,
            place: cut_place,
            in_prepare: in_cut,
            start_stay,
            mirrored_twice,
            output_dir: choice.folder(),
            choice,
            config_dir: s.config_dir.clone(),
            project: st.path.clone(),
            dirty: st.dirty,
            description: st.document.description.clone(),
            notes: st.document.notes.clone(),
            last_time: cut_log.last_time(&step_material_id).cloned(),
            to_rate,
            // Filled in below, off the lock.
            rate_now: None,
            last_good,
            recall,
            cut: None,
            nothing_cut: HashMap::new(),
            links,
            earlier,
            inside,
            entered: None,
            whole: None,
            frame_preview,
            copy_badge,
            fonts: s.fonts(),
            text_defaults: s.text_defaults(),
            handwriting_defaults: s.handwriting_defaults(),
            hands: s.hands(),
            handwriter: s.handwriter.ready(),
            unwritten: app.ui.prepare.handwriting.drafts.changed(st.id()),
            written_now: app.ui.prepare.handwriting.written_now(st.id()),
            busy_by: s.handwriter.busy(),
            scan: if want_scan {
                Some(s.font_scan())
            } else {
                s.font_scan_now()
            }
            .map(|sc| {
                let (done, of) = sc.progress();
                (done, of, sc)
            }),
        }
    };
    // The runner's jobs are read off the session lock, only when the
    // choice was made again.
    if let Some(key) = fresh_choice {
        let made = Arc::unwrap_or_clone(std::mem::take(&mut snap.choice))
            .with_jobs(&runner, &key.elsewhere);
        snap.choice = Arc::new(made);
        app.ui.cut.machine_cache = Some((key, Arc::clone(&snap.choice)));
    }
    // The last send's job is read off the session lock too.
    snap.rate_now = last_jobs
        .get(&snap.doc_id)
        .and_then(|id| runner.get(*id))
        .and_then(|v| {
            super::cut::rate_offer(&v.state, v.cut_log_entry.as_deref(), &rate_log).cloned()
        });
    let doc_id = snap.doc_id;
    for (i, input) in misses {
        let id = snap.objects[i].id;
        if input.elements() > INLINE_ELEMENTS {
            cache.submit(ShapeJob {
                doc_id,
                id,
                input,
                ctx: ctx.clone(),
            });
            continue;
        }
        let shape = Arc::new(build_shape(&input));
        cache
            .docs
            .entry(doc_id)
            .or_default()
            .insert(id, (input.key(), input.geometry, shape.clone()));
        snap.objects[i].shapes = shape.counts;
        snap.objects[i].colours = shape.colours.clone();
        snap.objects[i].shapes_pending = false;
        snap.objects[i].shape = shape;
    }
    let ids: BTreeSet<u64> = snap.objects.iter().map(|o| o.id).collect();
    cache.prune(&open, doc_id, &ids);
    // The test cut's room, from the cut-aware box each shape holds: no cut
    // geometry is built in the frame. While shapes are still built on the
    // worker, their boxes may be old, so the answer is not kept.
    // A test pattern with the peel test already is the test cut.
    let peel_on_mat = snap.objects.iter().any(|o| {
        flatcraft_engine::patterns::brings_peel(o.visible, o.is_cut(), o.test_pattern.as_ref())
    });
    // Neither does a project ask for one that cuts nothing but a test.
    let mut cut = snap.objects.iter().filter(|o| o.visible && o.is_cut());
    let only_tests = cut.clone().next().is_some()
        && cut.all(|o| {
            o.test_pattern
                .as_ref()
                .is_some_and(flatcraft_engine::patterns::is_test_cut)
        });
    if wants_test_cut && !peel_on_mat && !only_tests {
        let settled = !cache.building_for(doc_id);
        snap.test_cut = Some(super::materials::TestCut::of(
            &snap,
            ladder_page,
            test_cut_cache,
            settled,
        ));
    }
    match cut_pending {
        Some(Ok(geometry)) => cut_view.adopt(cut_key, geometry, &snap.objects),
        Some(Err(input)) => cut_view.ask(ctx, cut_key, input),
        None => {}
    }
    // Without a plotter and a material nothing can be cut: the plain
    // shapes show.
    snap.cut = (snap.plotter.is_some() && snap.material.is_some())
        .then(|| cut_view.shown_for(doc_id))
        .flatten();
    // A greyed original says why also before the first cut geometry.
    snap.nothing_cut = snap.cut.as_deref().map_or_else(
        || cutview::greyed_reasons(&snap.objects),
        |c| c.nothing_cut(&snap.objects),
    );

    let p = &mut app.ui.prepare;
    super::canvas::prune_entered(p, &snap);
    snap.entered = super::canvas::entered(&snap, p);
    let selected: Vec<u64> = snap.selection.iter().copied().collect();
    snap.whole = Some(super::auto_group::whole_groups(&snap, &selected));
    // Leaves the object inside when it is gone or no longer selected
    // alone, before anything reads the snapshot.
    super::inside::prune(p, &snap);
    if p.inside.is_none() {
        snap.inside = None;
    }
    let src = &mut p.sources;
    if src.doc_id != snap.doc_id {
        // The lists belong to the old document: keep them for a switch
        // back. Check the new one soon (not the very first document: a new
        // window has nothing linked, and opening a project asks for its
        // own check).
        let switched = src.doc_id != 0;
        let old = std::mem::take(src);
        let next = p.source_memory.remove(&snap.doc_id).unwrap_or_default();
        *src = SourceStatus {
            doc_id: snap.doc_id,
            check_pending: old.check_pending || switched,
            check_now: switched,
            last_check: old.last_check,
            ..next
        };
        if switched {
            p.source_memory.insert(old.doc_id, old);
        }
    }
    p.source_memory.retain(|id, _| open.contains(id));
    let src = &mut p.sources;
    // Objects deleted since the check are no longer reported.
    let gone: Vec<u64> = [&src.changed, &src.missing, &src.unreadable]
        .into_iter()
        .flatten()
        .copied()
        .filter(|id| !ids.contains(id))
        .collect();
    src.forget(&gone);
    snap.send_rest = app.send_rest(ctx, snap.doc_id);
    let p = &mut app.ui.prepare;
    p.packed_by_shape.retain(|id, _| open.contains(id));
    let packed = p.packed_by_shape.get(&snap.doc_id);
    snap.weed_boxes_together = packed.is_some_and(|p| p.weed_boxes_together(&snap));
    p.group_saving.take();
    snap.group_saved = by_shape_group(&snap).map(|g| {
        let of = (snap.doc_id, g);
        (g, p.group_saving.look(ctx, &app.session, of))
    });
    snap
}

/// The group whose section shows, when it lies by shape.
fn by_shape_group(snap: &Snapshot) -> Option<u64> {
    let ids: Vec<u64> = snap.selection.iter().copied().collect();
    let g = super::auto_group::whole_alone(snap, &ids)?;
    let node = snap.tree.group(flatcraft_core::document::ObjectId(g))?;
    let a = node.auto_arrange.as_ref()?;
    (a.by_shape() && a.why_boxes.is_none()).then_some(g)
}

// ---------------------------------------------------------------- sources

/// A finished check of linked files: the result and whether it still
/// matches the document.
pub type CheckDone = (sources::CheckResult, bool);

/// How long a frame waits for a check it just started. Small checks land in
/// the same frame; a long one (hashing big files) finishes on its thread
/// and is taken in a later frame.
const CHECK_WAIT: Duration = Duration::from_millis(50);

impl FlatCraftApp {
    /// Runs a pending check of linked files unless a drag is in progress or
    /// the last check was less than [`CHECK_INTERVAL`] ago. A document
    /// switch checks at once, unless the document's lists are younger than
    /// [`CHECK_INTERVAL`] (an agent switching in a loop). The check runs on
    /// a worker thread through `sources::check_unlocked`: files are only
    /// stated under the session lock and hashed without it, and a result
    /// for a document that changed meanwhile is dropped and checked again.
    /// With the `auto_reload` preference on, changed files are reloaded
    /// right away (only those; never missing or unreadable ones).
    pub fn check_sources(&mut self, ctx: &egui::Context, now: Instant) {
        if let Some(rx) = &self.source_check_job {
            match rx.try_recv() {
                Ok(done) => {
                    self.source_check_job = None;
                    self.checked(ctx, now, done);
                }
                Err(mpsc::TryRecvError::Empty) => {}
                Err(mpsc::TryRecvError::Disconnected) => {
                    // The worker died: check again later.
                    self.source_check_job = None;
                    self.ui.prepare.sources.check_pending = true;
                }
            }
            return;
        }
        let p = &mut self.ui.prepare;
        if !p.sources.check_pending || p.drag.is_some() {
            return;
        }
        let recent = |t: Option<Instant>| {
            t.map(|t| now.saturating_duration_since(t))
                .filter(|since| *since < CHECK_INTERVAL)
        };
        if p.sources.check_now {
            if recent(p.sources.checked_at).is_some() {
                p.sources.check_pending = false;
                p.sources.check_now = false;
                return;
            }
        } else if let Some(since) = recent(p.sources.last_check) {
            ctx.request_repaint_after(CHECK_INTERVAL - since);
            return;
        }
        p.sources.check_pending = false;
        p.sources.check_now = false;
        p.sources.last_check = Some(now);
        let (tx, rx) = mpsc::channel();
        let session = self.session.clone();
        let check = self.source_check.clone();
        let repaint = ctx.clone();
        let spawned = std::thread::Builder::new()
            .name("source-check".into())
            .spawn(move || {
                let _ = tx.send(check(&session));
                repaint.request_repaint();
            });
        if spawned.is_err() {
            self.ui.prepare.sources.check_pending = true;
            return;
        }
        match rx.recv_timeout(CHECK_WAIT) {
            Ok(done) => self.checked(ctx, now, done),
            Err(_) => self.source_check_job = Some(rx),
        }
    }

    /// Takes a finished check into the link status of the active document.
    fn checked(&mut self, ctx: &egui::Context, now: Instant, (result, current): CheckDone) {
        let src = &mut self.ui.prepare.sources;
        if !current || src.doc_id != result.doc_id {
            // The document changed while its files were hashed.
            src.check_pending = true;
            ctx.request_repaint_after(CHECK_INTERVAL);
            return;
        }
        let ids = |v: &[flatcraft_core::document::ObjectId]| v.iter().map(|i| i.0).collect();
        src.changed = ids(&result.changed);
        src.missing = ids(&result.missing);
        src.unreadable = ids(&result.unreadable);
        src.checked_at = Some(now);
        // Objects with shape edits are passed by: nothing is reset without
        // a person's click. They keep their "changed" status and the
        // Reload offer.
        let changed: Vec<u64> = {
            let s = lock(&self.session);
            let doc = s.doc_index(result.doc_id).ok().map(|i| &s.docs[i].document);
            if s.prefs.auto_reload {
                src.changed
                    .iter()
                    .copied()
                    .filter(|id| {
                        doc.and_then(|d| d.get(ObjectId(*id)))
                            .is_some_and(|o| o.shapes.is_none())
                    })
                    .collect()
            } else {
                Vec::new()
            }
        };
        if !changed.is_empty() {
            self.ui.prepare.sources.auto_reloaded = changed.clone();
            self.apply(
                ctx,
                vec![Action::run(
                    result.doc_id,
                    "object.reload",
                    json!({ "ids": changed }),
                )],
            );
        }
    }
}

// ---------------------------------------------------------------- layout

/// The state of Layout that is set again before its panels draw (see
/// [`super::frame::MainView::before_panels`]).
pub fn before_panels(app: &mut FlatCraftApp, snap: &Snapshot) {
    arrange::keep_or_close(&mut app.ui.prepare, snap);
    super::inspector::follow_selection(&mut app.ui.prepare, snap);
    // The object inspector says again this frame whether its fields show.
    app.ui.prepare.inspector_fields = false;
    // The filter field says again this frame whether it has the keys; it
    // is not drawn while the Objects panel is a rail.
    app.ui.prepare.objects_filter_keys = false;
    // Another document or another selection cancels the keep picker.
    if app
        .ui
        .prepare
        .keep_pick
        .as_ref()
        .is_some_and(|k| !k.still_on(snap))
    {
        app.ui.prepare.keep_pick = None;
    }
    if let Some(pick) = &mut app.ui.prepare.keep_pick {
        pick.refresh(snap);
    }
    app.ui.prepare.panels.card_open = app.ui.prepare.panel.is_some();
    // The tool card sits in the inspector; until it is drawn this frame,
    // there is none.
    app.ui.prepare.panel_rect = None;
}

/// Layout's canvas in the central panel, after its side panels, and its
/// Rename, Reload and Remove step windows.
pub fn canvas_view(
    ui: &mut Ui,
    app: &mut FlatCraftApp,
    snap: &Snapshot,
    actions: &mut Vec<Action>,
) {
    let t = app.tokens;
    egui::CentralPanel::default()
        .frame(egui::Frame::new().fill(t.bg))
        .show(ui, |ui| {
            let rect = ui.max_rect();
            canvas::show(
                ui,
                rect,
                snap,
                (&mut app.ui.prepare, &mut app.ui.cut, &mut app.ui.earlier),
                &t,
                actions,
            );
            pills(ui, rect, snap, &mut app.ui.prepare, &t, actions);
            super::inside::banner(ui, rect, snap, &mut app.ui.prepare, &t, actions);
            let job = app.ui.cut.job();
            let p = &mut app.ui.prepare;
            if let Some(pick) = &mut p.keep_pick {
                let elsewhere = job.as_ref().is_some_and(|j| pick.sheet_kept_elsewhere(j));
                if pick.bar(ui, rect, snap, job.is_some(), elsewhere, &t) {
                    p.keep_pick = None;
                }
            }
            let p = &mut app.ui.prepare;
            p.report_rect = None;
            if let Some(card) = &mut p.report {
                card.off = super::inspector::hide::off_kinds(ui.ctx());
            }
            if let Some(card) = p
                .report
                .as_ref()
                .filter(|c| c.doc_id == snap.doc_id && c.shows())
            {
                let (keep, at) = super::report::import_card(ui, rect, card, &t, actions);
                p.report_rect = keep.then_some(at);
                if !keep {
                    p.report = None;
                }
            }
        });
    let p = &mut app.ui.prepare;
    rename_window(ui.ctx(), &mut p.rename, snap, &t, actions);
    reload_window(ui.ctx(), &mut p.reload_ask, snap, &t, actions);
    super::objects::remove_step_window(ui.ctx(), &mut p.remove_step, snap, &t, actions);
}

/// The body of the question before a reload of objects with shape edits.
pub const RELOAD_ASK_BODY: &str = "You changed shapes inside it. FlatCraft keeps your changes on every shape it finds again in the new file. A shape that changed too much goes back to how the file has it. Undo brings everything back.";
/// The card of its Reload button.
pub const RELOAD_ASK_HINT: &str = "Reads the file again now. Your shape changes stay on every shape FlatCraft finds again; the others go back to how the file has them.\nUndo takes the whole reload back.";
/// The card of its Not now button.
pub const RELOAD_NOT_NOW_HINT: &str = "Keeps everything as it is. You can reload it later.";

/// The question before a reload of objects with shape edits (the shared
/// [`super::dialog`]). Reload, the default, runs the `object.reload`; Not
/// now, Escape and × close it. It closes by itself when its document is no
/// longer shown or its objects are gone.
fn reload_window(
    ctx: &egui::Context,
    slot: &mut Option<ReloadAsk>,
    snap: &Snapshot,
    t: &Tokens,
    actions: &mut Vec<Action>,
) {
    let Some(ask) = slot else {
        return;
    };
    let gone = !ask.ids.is_empty() && ask.ids.iter().all(|id| snap.object(*id).is_none());
    if ask.doc_id != snap.doc_id || gone {
        *slot = None;
        return;
    }
    let answer =
        super::dialog::Dialog::new("reload", super::dialog::Kind::Warning, ask.title.clone())
            .about(ask.doc_id)
            .body(RELOAD_ASK_BODY)
            .primary("Reload")
            .primary_hint(RELOAD_ASK_HINT)
            .cancel("Not now")
            .cancel_hint(RELOAD_NOT_NOW_HINT)
            .show(ctx, t, |_| {});
    match answer {
        Some(super::dialog::Answer::Primary) => {
            let ids: Vec<u64> = ask
                .ids
                .iter()
                .copied()
                .filter(|id| snap.object(*id).is_some())
                .collect();
            actions.push(super::ribbon::reload_action(ask.doc_id, ids));
            *slot = None;
        }
        Some(_) => *slot = None,
        None => {}
    }
}

/// The card of the Rename dialog's Rename button.
pub const RENAME_HINT: &str = "Gives the object the name in the field.";
/// The card of its Cancel button.
pub const RENAME_CANCEL_HINT: &str = "Keeps the old name.";
/// Why Rename is dimmed with an empty field.
pub const RENAME_NEEDS_NAME: &str = "Type a name first. An object needs a name you can find again.";

/// The Rename dialog (the shared [`super::dialog`]). It closes when its
/// document is no longer shown or its object (or group) is gone. Enter or Rename
/// sends `object.rename`; Escape, × and Cancel close it.
fn rename_window(
    ctx: &egui::Context,
    slot: &mut Option<RenameDialog>,
    snap: &Snapshot,
    t: &Tokens,
    actions: &mut Vec<Action>,
) {
    let Some(d) = slot else {
        return;
    };
    // An object or a group.
    if d.doc_id != snap.doc_id || snap.name_of(d.id).is_none() {
        *slot = None;
        return;
    }
    let dialog = super::dialog::Dialog::new("rename", super::dialog::Kind::Info, "Rename")
        .body("A name you will find again in the Objects panel.")
        .primary("Rename")
        .primary_hint(RENAME_HINT)
        .cancel_hint(RENAME_CANCEL_HINT);
    // Whether Rename can run is decided after the field took this frame's
    // typing, so the button and Enter see the name as it is now.
    let answer = dialog.show_with(ctx, t, |ui| {
        ui.add_space(metrics::SPACE_8);
        let field = ui.add(egui::TextEdit::singleline(&mut d.name).desired_width(f32::INFINITY));
        settings::set_name(ui, &field, "Name");
        if !field.has_focus() && !field.lost_focus() {
            field.request_focus();
        }
        d.name
            .trim()
            .is_empty()
            .then(|| RENAME_NEEDS_NAME.to_string())
    });
    match answer {
        Some(super::dialog::Answer::Primary) => {
            actions.push(Action::run(
                d.doc_id,
                "object.rename",
                json!({ "id": d.id, "name": d.name }),
            ));
            *slot = None;
        }
        Some(_) => *slot = None,
        None => {}
    }
}

fn plural(n: usize, one: &str, many: &str) -> String {
    if n == 1 {
        format!("1 {one}")
    } else {
        format!("{n} {many}")
    }
}

/// The messages at the bottom-left of the canvas, stacked upwards, so
/// they never cover the top-left of the cutting area where imports land.
fn pills(
    ui: &mut Ui,
    rect: Rect,
    snap: &Snapshot,
    st: &mut PrepareState,
    t: &Tokens,
    actions: &mut Vec<Action>,
) {
    let area = Rect::from_min_max(
        rect.min
            + egui::vec2(
                canvas::RULER + metrics::SPACE_8,
                canvas::RULER + metrics::SPACE_8,
            ),
        rect.max - egui::vec2(metrics::SPACE_8, metrics::SPACE_8),
    );
    let doc_id = snap.doc_id;
    let danger = t.danger;
    // The changed files to reload, asked for this frame.
    let mut reload: Option<Vec<u64>> = None;
    let src = &mut st.sources;
    let shown = ui.scope_builder(
        egui::UiBuilder::new()
            .max_rect(area)
            .layout(egui::Layout::bottom_up(egui::Align::Min)),
        |ui| {
            let framed = |ui: &mut Ui, colour: egui::Color32, add: &mut dyn FnMut(&mut Ui)| {
                egui::Frame::new()
                    .fill(t.surface)
                    .stroke(egui::Stroke::new(1.0, colour))
                    .corner_radius(t.radius * 2)
                    .inner_margin(egui::Margin::symmetric(metrics::SPACE_16 as i8, metrics::SPACE_4 as i8))
                    .show(ui, |ui| add(ui));
            };
            let pill = |ui: &mut Ui, colour: egui::Color32, add: &mut dyn FnMut(&mut Ui)| {
                framed(ui, colour, &mut |ui| {
                    ui.horizontal(|ui| add(ui));
                });
            };
            if let Some(w) = &snap.profile_problem {
                pill(ui, t.danger, &mut |ui| {
                    ui.label(w.as_str());
                });
            }
            if let Some(w) = &snap.mat_warning {
                pill(ui, t.warn, &mut |ui| {
                    ui.label(w.as_str());
                });
            }
            if snap.in_inset_band() > 0 {
                pill(ui, t.warn, &mut |ui| {
                    let r = ui.label(INSET_BAND_WARNING);
                    super::groups::card(&r, INSET_BAND_WARNING, INSET_BAND_CARD, None, false);
                });
            }
            if let Some(t) = snap.too_large() {
                // The words of the refusal.
                let text = t.size.text();
                framed(ui, danger, &mut |ui| {
                    // It takes two lines on a narrow canvas. The pills stack
                    // upwards, so the row has to know its height first.
                    let font = egui::TextStyle::Body.resolve(ui.style());
                    let width = ui.available_width();
                    let galley = ui
                        .painter()
                        .layout(text.clone(), font, egui::Color32::PLACEHOLDER, width);
                    let size = egui::vec2(
                        galley.size().x.ceil(),
                        galley.size().y.max(ui.spacing().interact_size.y),
                    );
                    let row = egui::Layout::left_to_right(egui::Align::Center);
                    ui.allocate_ui_with_layout(size, row, |ui| {
                        let r = ui.add(egui::Label::new(text.as_str()).wrap());
                        let title = flatcraft_engine::report::Code::JobTooLarge.title();
                        let card = super::groups::by_sentence(&t.hint());
                        super::groups::card(&r, title, &card, None, false);
                    });
                });
            }
            let outside = snap.outside_area();
            if outside > 0 {
                // The words of the cut's left-out list.
                let text = super::left_out::outside_text(outside);
                pill(ui, t.danger, &mut |ui| {
                    ui.label(text.as_str())
                        .on_hover_text("Even the Millennium Falcon needs a hangar. Move it onto the mat.");
                });
            }
            if !src.changed.is_empty() {
                let text = plural(
                    snap.files_of(&src.changed),
                    "source file changed",
                    "source files changed",
                );
                let ids = src.changed.clone();
                pill(ui, t.accent_layout, &mut |ui| {
                    ui.label(text.as_str());
                    if ui
                        .button("Reload changed files")
                        .on_hover_text("Fresh from the workshop. Pull in the new version.")
                        .clicked()
                    {
                        reload = Some(ids.clone());
                    }
                });
            }
            if !src.missing.is_empty() || !src.unreadable.is_empty() {
                // The selected broken object first, else the first one.
                let target = snap
                    .selection
                    .iter()
                    .copied()
                    .find(|id| src.broken(*id))
                    .or_else(|| src.missing.first().copied())
                    .or_else(|| src.unreadable.first().copied());
                pill(ui, t.danger, &mut |ui| {
                    if !src.missing.is_empty() {
                        ui.label(plural(
                            snap.files_of(&src.missing),
                            "source file not found",
                            "source files not found",
                        ))
                        .on_hover_text("Your file moved out. Reconnect? The project keeps working from its own copy.");
                    }
                    if !src.unreadable.is_empty() {
                        ui.label(plural(
                            snap.files_of(&src.unreadable),
                            "source file can't be read",
                            "source files can't be read",
                        ));
                    }
                    if let Some(id) = target
                        && ui.button("Reconnect...").clicked()
                    {
                        actions.push(Action::Reconnect { doc_id, id });
                    }
                });
            }
            if !src.also_found.is_empty() {
                let n = src.also_found.len();
                let text = if n == 1 {
                    "1 more file found in that folder".to_string()
                } else {
                    format!("{n} more files found in that folder")
                };
                let items = src.also_found.clone();
                let mut dismiss = false;
                pill(ui, t.accent_layout, &mut |ui| {
                    ui.label(text.as_str());
                    if ui.button("Reconnect them too").clicked() {
                        actions.push(Action::ReconnectAll {
                            doc_id,
                            items: items.clone(),
                        });
                        dismiss = true;
                    }
                    dismiss |= ui.button("No thanks").clicked();
                });
                if dismiss {
                    src.also_found.clear();
                }
            }
        },
    );
    // An empty bottom-up scope still reports a point: no pills then.
    st.pills_rect = Some(shown.response.rect).filter(|r| r.height() >= 1.0);
    if let Some(a) = reload.and_then(|ids| super::ribbon::reload_or_ask(snap, st, doc_id, ids)) {
        actions.push(a);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use flatcraft_core::geometry::{CutPath, Paint};

    /// A ring drawn back to its start before `Z`, with a doubled corner,
    /// is four corners: no repeated point and no closing point.
    #[test]
    fn a_closed_shape_has_no_repeated_points() {
        let mut path = kurbo::BezPath::new();
        path.move_to((0.0, 0.0));
        path.line_to((10.0, 0.0));
        path.line_to((10.0, 0.0));
        path.line_to((10.0, 10.0));
        path.line_to((0.0, 10.0));
        path.line_to((0.0, 0.0));
        path.close_path();
        let geometry = vec![CutPath {
            path,
            color: None,
            label: None,
            paint: Paint::default(),
        }];
        let input = ShapeInput {
            local_bounds: flatcraft_core::geometry::bounds(&geometry).unwrap(),
            geometry: Arc::new(geometry),
            transform: Transform::default(),
            frame: kurbo::Rect::ZERO,
            cut: CutOptions::default(),
            min_width: Default::default(),
            shapes: None,
            styled: false,
            editable: true,
            counted: None,
        };
        let shape = build_shape(&input);
        assert_eq!(shape.lines.len(), 1);
        let line = &shape.lines[0];
        assert!(line.closed);
        assert_eq!(line.points.len(), 4, "{:?}", line.points);
    }
}
