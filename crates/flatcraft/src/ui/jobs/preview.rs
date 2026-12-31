//! The main view of Jobs: the picked job or step, drawn from what the
//! job froze when it was sent (D18), or the packed sheet of the ticked
//! designs ([`super::together`]), drawn the same way, and until its cut is
//! planned with its pieces alone ([`draft_view`]). Without jobs it is empty. Jobs has no document, so this never reads a snapshot.
//!
//! A job the runner still holds is drawn like the Prepare canvas: its mat
//! or roll, the toolpaths of the picked step (or of every step) in their
//! step colours, each step with a material colour filling its closed
//! shapes under its lines (D24), the machine and mat above the media and
//! arrows with the width and height of what is cut. A job of an earlier
//! run is drawn the same way from its data on disk, once [`super::kept`]
//! read it. A job from the cut log without data, an export and a job still
//! being prepared have no plan to draw: their picture shows, with a line
//! that says why.
//!
//! A job run again is drawn on the preset its bytes were made for, where
//! they go.
//!
//! A step of a Simulator job with a run (`app.ui.jobs.sim`) shows the
//! simulation instead of its toolpaths, up to the time of the playback
//! bar under the view: a send plays it from 0, Play plays it again.

use std::collections::BTreeMap;
use std::sync::Arc;

use egui::{Align2, Pos2, Rect, Sense, Stroke, Ui, Vec2, pos2, vec2};
use flatcraft_core::geometry::{CutPath, FillRule};
use flatcraft_device::PlotterProfile;
use flatcraft_engine::jobs::draft::Draft;
use flatcraft_engine::jobs::state::StepShape;
use flatcraft_engine::jobs::stored::Unusable;
use flatcraft_engine::jobs::{Bounds, FrozenJob, FrozenStep};
use flatcraft_engine::lasso::OUTLINE_TOLERANCE_MM;
use flatcraft_engine::reach::{self, Unreached};
use flatcraft_engine::roll::{self, RollExtent};
use flatcraft_engine::start::{Edge, Start};
use flatcraft_path::ToolpathKind;
use kurbo::PathEl;

use super::Pick;
use super::kept::Picked;
use super::together::SheetView;
use super::tree::{JobRow, LOOKING, RowKey, Source, Thumb};
use crate::ui::canvas::{self, CanvasView, FillBudget, MaterialFill, MediaDraw};
use crate::ui::cut::{self, CutShow, LabelCache};
use crate::ui::earlier::Drawn;
use crate::ui::frame::FrameCx;
use crate::ui::icons::Icon;
use crate::ui::job_picture::{OnePicture, Shows, Source as PictureSource};
use crate::ui::theme::Tokens;
use crate::ui::{IconLook, fonts, icon_button, icon_button_width, lock, metrics};

/// The accessible name of the picture of a job without a plan.
pub const PICTURE_NAME: &str = "Picture of the job";
/// Why a job whose plan was never kept, or was deleted since, shows its
/// picture.
pub const NO_PLAN_LOGGED: &str = "FlatCraft did not keep the plan of this job or does not have it any more. Here is the picture of what was sent.";
/// Why a job whose plan was kept and cannot be used shows its picture.
pub const NO_PLAN_USABLE: &str =
    "FlatCraft has no plan it can draw for this job, so here is the picture of what was sent.";
/// Why an export shows its picture.
pub const NO_PLAN_EXPORT: &str =
    "An export has no cut plan: the other app plans the cut. Here is the picture of what was sent.";
/// Why a job being prepared shows nothing yet.
pub const NO_PLAN_YET: &str =
    "FlatCraft is still preparing this job. Its plan shows here as soon as it is ready.";

/// Why a plotter job whose machine no longer knows its mat shows its
/// picture.
pub const NO_PLAN_MAT: &str = "The machine no longer has the mat this job was cut on, so FlatCraft cannot draw its plan. Here is the picture of what was sent.";

/// Fits the whole mat into the view again: the name of the ribbon's
/// button in Layout that does the same.
pub const ZOOM_TO_FIT: &str = "Zoom to fit";
pub const ZOOM_TO_FIT_CARD: &str = "Shows the whole mat again. A double-click on the preview goes back and forth between the job and the mat.";
pub const ZOOM_TO_FIT_PICTURE_CARD: &str = "Shows the whole picture again. A double-click on the picture goes back and forth between the job and the whole picture.";
/// Fits what the picked job or step cuts into the view.
pub const ZOOM_TO_JOB: &str = "Zoom to the job";
pub const ZOOM_TO_JOB_CARD: &str = "Shows what the picked job or step cuts as large as it fits, so you see its details.\nA double-click on the preview does the same, and one more goes back.";
/// Why Zoom to the job is dimmed.
pub const NO_PART: &str = "FlatCraft finds no smaller part of this picture with the job on it. Scroll with the mouse wheel to zoom in.";
pub const CUTS_NOTHING: &str = "What you picked cuts nothing, so there is nothing to zoom to.";

/// Why a job with too much to draw shows its picture.
pub const NO_PLAN_BIG: &str =
    "This job has more lines than FlatCraft can draw here. Here is the picture of what was sent.";

/// The largest side of the preview picture's texture, in pixels.
pub(super) const PICTURE_PX: u32 = 1024;
/// The most points (and lines) of a job from a file that are drawn. A
/// dense job has some ten thousand; somebody can edit the file.
const MAX_DRAWN: usize = 500_000;
/// The most work for the fills of such a job.
const FILLS: FillBudget = FillBudget {
    points: 4_000_000,
    looks: 50_000_000,
    quads: 500_000,
};
/// The larger side of a picture, in the mm of the view: about a mat, which
/// is what it shows. So it zooms as far as a plan, however many pixels it
/// has.
const PICTURE_MM: f64 = 320.0;
/// The room beside a fitted job for its arrows and their texts: above it
/// and right of it.
const ARROWS: Vec2 = vec2(3.0 * metrics::SPACE_24, 2.0 * metrics::SPACE_24);
/// The longest mat name drawn, in characters.
const MAX_MAT_NAME: usize = 100;

/// The view of the preview and what it keeps between frames.
pub struct PreviewState {
    /// Pan and zoom; fitted again when the pick changes, and when the
    /// room changes while the person has not moved it.
    pub view: CanvasView,
    /// What the view was last fitted for.
    fit: Option<Fit>,
    /// Where the view was drawn in the last frame it showed; the notices
    /// stand over it.
    pub rect: Option<Rect>,
    /// The fills of the frozen job drawn last, for the step drawn (held,
    /// so the address is never another job's).
    fills: Option<(Arc<FrozenJob>, Option<usize>, Vec<MaterialFill>)>,
    /// Those fills as they were painted last.
    painted: canvas::PaintedFills,
    /// The earlier cuts of the packed sheet as they were painted last.
    painted_earlier: canvas::PaintedFills,
    /// The picture of the row drawn last.
    picture: OnePicture,
}

/// What the preview is about.
#[derive(Debug, Clone, PartialEq)]
enum Viewed {
    Pick(Pick),
    /// The packed sheet of the ticked designs ([`super::together`]).
    Sheet,
}

/// What the view was fitted to.
#[derive(Debug, Clone, PartialEq)]
struct Fit {
    pick: Option<Viewed>,
    to: FitTo,
    /// The box shown, in the mm of the view.
    what: kurbo::Rect,
    /// The part of the screen it was fitted into.
    room: Rect,
    /// The view that came of it: the person moved a view that is another.
    view: CanvasView,
}

/// What the view shows as large as fits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FitTo {
    /// The whole mat, or the part of the roll the job uses.
    Mat,
    /// What the picked job or step cuts.
    Job,
    /// The picture of a job without a plan.
    Picture,
    /// The part of that picture with the design.
    Design,
}

impl Default for PreviewState {
    fn default() -> Self {
        Self {
            view: CanvasView::default(),
            fit: None,
            rect: None,
            fills: None,
            painted: canvas::PaintedFills::default(),
            painted_earlier: canvas::PaintedFills::default(),
            picture: OnePicture::new(Shows::WholeAndDesign, PICTURE_PX),
        }
    }
}

impl PreviewState {
    /// Takes the picture that came in.
    pub(crate) fn take_picture(&mut self, ctx: &egui::Context) {
        self.picture.take(ctx);
    }

    /// The picture is being read.
    pub fn busy(&self) -> bool {
        self.picture.busy()
    }

    /// Fits the view to `what` in `room`.
    fn fit_to(&mut self, pick: Option<&Viewed>, to: FitTo, what: kurbo::Rect, room: Rect) {
        self.view = CanvasView::fit(what, room);
        self.fit = Some(Fit {
            pick: pick.cloned(),
            to,
            what,
            room,
            view: self.view,
        });
    }

    /// What the view was fitted to for `pick`, and whether the person has
    /// moved it since.
    fn fitted_to(&self, pick: Option<&Viewed>) -> Option<(FitTo, bool)> {
        let fit = self.fit.as_ref().filter(|f| f.pick.as_ref() == pick)?;
        Some((fit.to, fit.view != self.view))
    }
}

impl std::fmt::Debug for PreviewState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PreviewState")
            .field("view", &self.view)
            .field("fit", &self.fit)
            .field("rect", &self.rect)
            .finish_non_exhaustive()
    }
}

// ---------------------------------------------------------------- pure

/// Whether `frozen` came from a file, itself or the job it was run again
/// from: then what it holds is measured before it is drawn.
fn from_file(frozen: &FrozenJob) -> bool {
    frozen.again.is_some() || frozen.steps.iter().any(|s| s.stored.is_some())
}

/// Where a job lies: what says which part of which medium it uses.
struct Lying<'a> {
    profile: &'a PlotterProfile,
    mat_id: &'a str,
    roll_width_mm: Option<f64>,
    /// The box of what it cuts, and on a roll how far down it uses it.
    bounds: Option<kurbo::Rect>,
    down_to: Option<f64>,
    start: Option<Start>,
    /// The medium its steps are cut on.
    medium: Option<&'a flatcraft_device::Media>,
    /// It is known whether it starts at the origin.
    knows_start: bool,
}

impl<'a> Lying<'a> {
    fn of(frozen: &'a FrozenJob) -> Self {
        let steps = &frozen.steps;
        let bounds = picked_bounds(frozen, None);
        Self {
            profile: frozen.made_for(),
            mat_id: &frozen.mat_id,
            roll_width_mm: frozen.roll_width_mm,
            bounds,
            down_to: bounds.map(|b| b.y1),
            start: steps.iter().find_map(|s| s.result.as_ref()?.start),
            medium: steps.iter().find_map(FrozenStep::media),
            // The data on disk does not say it.
            knows_start: steps.iter().any(|s| s.result.is_some()),
        }
    }

    fn of_draft(draft: &'a Draft) -> Self {
        let bounds = draft_bounds(draft);
        Self {
            profile: &draft.profile,
            mat_id: &draft.mat_id,
            roll_width_mm: draft.roll_width_mm,
            bounds,
            down_to: bounds.map(|b| b.y1 + draft.reach_mm),
            start: draft.start,
            medium: draft.media.as_ref(),
            knows_start: true,
        }
    }

    /// The medium in the profile; `None` when it no longer knows it.
    fn mat(&self) -> Option<&'a flatcraft_device::Media> {
        self.profile.media.iter().find(|m| m.id == self.mat_id)
    }

    /// The roll; `None` on a mat.
    fn roll(&self) -> Option<RollExtent> {
        let m = self.mat().filter(|m| m.is_roll())?;
        roll_extent(self, m)
    }
}

/// The media of a job as the preview draws it, without its colour, and
/// the rect a fit shows: the mat, or the part of the roll the job uses
/// with the roll's band around it. `None` when the profile no longer
/// knows the mat.
fn media(lying: &Lying<'_>) -> Option<(MediaDraw, kurbo::Rect)> {
    let m = lying.mat()?;
    if m.is_roll() {
        let r = roll_extent(lying, m)?;
        let unreached = reach::of(lying.profile, m, Some(&r));
        let fit = crate::ui::prepare::roll_rect(&r, unreached.as_ref());
        let draw = MediaDraw {
            mat_rect: fit,
            area: Some(r.used),
            grid: None,
            unreached,
            roll: Some(r),
            guide: false,
            mat_rgb: [0; 3],
        };
        return Some((draw, fit));
    }
    let draw = mat_media(lying.profile, m);
    Some((draw, draw.mat_rect))
}

/// The mat `m` of `profile` as the preview draws it, without its colour.
pub(super) fn mat_media(profile: &PlotterProfile, m: &flatcraft_device::Media) -> MediaDraw {
    let mat_rect = crate::ui::prepare::media_rect(m);
    let area = profile.cutting_area(&m.id);
    MediaDraw {
        mat_rect,
        area: Some(area.unwrap_or(mat_rect)),
        grid: Some((m.grid.width_mm, m.grid.height_mm)),
        unreached: reach::on_mat(m),
        roll: None,
        guide: false,
        mat_rgb: [0; 3],
    }
}

/// The media the preview draws for `frozen`, in mat mm: the mat, or the
/// part of the roll the job uses with the roll's band around it. `None`
/// when the profile no longer knows the mat.
pub fn media_rect(frozen: &FrozenJob) -> Option<kurbo::Rect> {
    media(&Lying::of(frozen)).map(|(_, r)| r)
}

/// Where the mat or the roll of `frozen` lies in the plotter of then, and
/// what the blade reached of it.
pub fn unreached(frozen: &FrozenJob) -> Option<Unreached> {
    media(&Lying::of(frozen))?.0.unreached
}

/// Why the preview shows the picture of `frozen` (step `only`, or the
/// whole job) instead of its plan; `None` when it draws the plan.
pub fn no_plan_reason(frozen: &FrozenJob, only: Option<usize>) -> Option<&'static str> {
    let plans = || {
        frozen
            .steps
            .iter()
            .enumerate()
            .filter(|(i, _)| only.is_none_or(|o| o == *i))
            .filter_map(|(_, s)| s.toolpaths())
    };
    let has_plan = plans().next().is_some();
    let too_big = || {
        let mut left = MAX_DRAWN;
        plans()
            .flat_map(|(paths, _)| paths)
            .any(|tp| match left.checked_sub(tp.points.len() + 1) {
                Some(l) => {
                    left = l;
                    false
                }
                None => true,
            })
    };
    let export = frozen
        .steps
        .iter()
        .any(|s| matches!(s.payload, flatcraft_engine::jobs::Payload::Export(_)));
    if export {
        Some(NO_PLAN_EXPORT)
    } else if !has_plan || media(&Lying::of(frozen)).is_none() {
        Some(NO_PLAN_MAT)
    } else if from_file(frozen) && too_big() {
        Some(NO_PLAN_BIG)
    } else {
        None
    }
}

/// The roll a job cuts: as wide as the job's roll and as long as
/// it was planned. Where the feed is mirrored that is the medium of its
/// steps, else all its steps plus the feed out.
fn roll_extent(lying: &Lying<'_>, m: &flatcraft_device::Media) -> Option<RollExtent> {
    let profile = lying.profile;
    let limit = profile.cutting_area_for(&m.id, lying.roll_width_mm)?;
    let width_mm = limit.x1 + limit.x0;
    let (used, length_mm) = if let Some(start) = lying.start {
        (start.area, start.length_mm)
    } else {
        let mut used = roll::used_area(limit, lying.down_to);
        if roll::mirrors_on_roll(profile, m)
            && let Some(medium) = lying.medium
        {
            used.y1 = medium.grid.height_mm - limit.y0;
        }
        let length_mm = used.y1 + limit.y0;
        // Without knowing it no band shows at the edges the roll starts at.
        if !lying.knows_start {
            if profile.axis.mirror_x {
                used.x1 = width_mm;
            } else {
                used.x0 = 0.0;
            }
            match flatcraft_engine::start::edge(profile) {
                Edge::Top => used.y0 = 0.0,
                Edge::Bottom => used.y1 = length_mm,
            }
        }
        // Where it cuts in the band there was none.
        if let Some(b) = lying.bounds {
            let to_edge = |out: bool, edge: f64, at: f64| if out { edge } else { at };
            used = kurbo::Rect::new(
                to_edge(b.x0 < used.x0, 0.0, used.x0),
                to_edge(b.y0 < used.y0, 0.0, used.y0),
                to_edge(b.x1 > used.x1, width_mm, used.x1),
                to_edge(b.y1 > used.y1, length_mm, used.y1),
            );
        }
        (used, length_mm)
    };
    Some(RollExtent {
        width_mm,
        max_width_mm: m.grid.width_mm,
        used,
        limit,
        length_mm,
        edge: flatcraft_engine::start::edge(profile),
    })
}

/// The roll the preview draws for `frozen`; `None` on a mat, or when the
/// profile no longer knows it.
pub fn roll_of(frozen: &FrozenJob) -> Option<RollExtent> {
    Lying::of(frozen).roll()
}

/// "<machine> · <mat name>", or on a roll "<machine> · Roll <w> mm wide":
/// what stands above the media. `machine` is the machine's name as the
/// person sees it (the row's).
pub fn label(frozen: &FrozenJob, machine: &str) -> String {
    label_of(&Lying::of(frozen), &frozen.mat, machine)
}

fn label_of(lying: &Lying<'_>, mat: &str, machine: &str) -> String {
    match lying.roll() {
        Some(r) => format!("{machine} · Roll {} mm wide", r.width_mm.round() as i64),
        // A file can hold any name.
        None => match mat.char_indices().nth(MAX_MAT_NAME) {
            Some((end, _)) => format!("{machine} · {}...", &mat[..end]),
            None => format!("{machine} · {mat}"),
        },
    }
}

/// The box of what `draft` cuts, in mat mm; `None` when it cuts nothing.
fn draft_bounds(draft: &Draft) -> Option<kurbo::Rect> {
    let b = draft.bounds()?;
    Some(kurbo::Rect::new(b.x0, b.y0, b.x1, b.y1))
}

/// The box of what the picked step cuts, or with `only` `None` of what
/// the whole job cuts, in mat mm; `None` when it cuts nothing.
pub fn picked_bounds(frozen: &FrozenJob, only: Option<usize>) -> Option<kurbo::Rect> {
    frozen
        .steps
        .iter()
        .enumerate()
        .filter(|(i, _)| only.is_none_or(|o| o == *i))
        .filter_map(|(_, s)| s.bounds)
        .reduce(Bounds::union)
        .map(|b| kurbo::Rect::new(b.x0, b.y0, b.x1, b.y1))
}

/// The material colour fills of `frozen` (D24), of step `only` or of
/// every step, in step order: per object of each step with a material
/// colour, its closed shapes as they were at the click, by the same rule
/// as Layout and Prepare (`covered::areas`). The tiles of a
/// calibration series are no objects: their closed cut toolpaths (the
/// first pass, the first lap of each ring) are filled even-odd. Open
/// paths, weed paths and steps without a material colour or a plan get
/// none. A job from a file gets no more fills once they are too much work
/// ([`FILLS`]): its lines show all the same.
pub fn material_fills(frozen: &FrozenJob, only: Option<usize>) -> Vec<MaterialFill> {
    let mut budget = fill_budget(frozen);
    frozen
        .steps
        .iter()
        .enumerate()
        .filter(|(i, _)| only.is_none_or(|o| o == *i))
        .flat_map(|(_, fs)| step_fills(fs, &mut budget))
        .collect()
}

/// [`material_fills`] of each step of `frozen`.
pub(super) fn fills_by_step(frozen: &FrozenJob) -> Vec<Vec<MaterialFill>> {
    let mut budget = fill_budget(frozen);
    frozen
        .steps
        .iter()
        .map(|fs| step_fills(fs, &mut budget))
        .collect()
}

/// [`material_fills`] of a draft: those of its job, as far as they are known.
pub(super) fn draft_fills(draft: &Draft) -> Vec<MaterialFill> {
    let mut budget = FillBudget::unlimited();
    let mut fills = Vec::new();
    for step in &draft.steps {
        if let Some(rgb) = step.step.material_colour {
            fills.extend(shape_fills(rgb, &step.shapes, &mut budget));
        }
    }
    fills
}

/// The fills of `shapes` in the colour `rgb` within `budget`; without the ones
/// after it is used up.
fn shape_fills(rgb: [u8; 3], shapes: &[StepShape], budget: &mut FillBudget) -> Vec<MaterialFill> {
    let fill = |sh: &StepShape| {
        FillBudget::take(&mut budget.points, points_at_most(&sh.paths, sh.place))?;
        let lines = crate::ui::prepare::placed_lines(&sh.paths, sh.place);
        colour(rgb, canvas::colour_mesh(&lines, &sh.cut, budget))
    };
    let mut fills: Vec<_> = shapes.iter().map_while(fill).collect();
    // An object of open lines only has nothing to fill.
    fills.retain(|f| !f.mesh.vertices.is_empty());
    fills
}

fn fill_budget(frozen: &FrozenJob) -> FillBudget {
    if from_file(frozen) {
        FILLS
    } else {
        FillBudget::unlimited()
    }
}

/// How many points the flattened `paths` have at most, placed by `place`.
/// A curve gets about the square root of its length over the tolerance.
fn points_at_most(paths: &[CutPath], place: kurbo::Affine) -> usize {
    let [a, b, c, d, _, _] = place.as_coeffs();
    let grows = a.abs().max(b.abs()) + c.abs().max(d.abs());
    let curve = |points: &[kurbo::Point]| {
        let long: f64 = points.windows(2).map(|w| w[0].distance(w[1])).sum();
        2 + (4.0 * (long * grows / OUTLINE_TOLERANCE_MM).sqrt()) as usize
    };
    let mut at = kurbo::Point::ZERO;
    let mut points = 0usize;
    for el in paths.iter().flat_map(|p| p.path.elements()) {
        let n = match *el {
            PathEl::QuadTo(p, q) => curve(&[at, p, q]),
            PathEl::CurveTo(p, q, r) => curve(&[at, p, q, r]),
            _ => 1,
        };
        points = points.saturating_add(n);
        at = el.end_point().unwrap_or(at);
    }
    points
}

/// The fills of the step `fs` within `budget`; without the ones after it
/// is used up.
fn step_fills(fs: &FrozenStep, budget: &mut FillBudget) -> Vec<MaterialFill> {
    let mut out = Vec::new();
    let (Some(rgb), Some((toolpaths, _))) = (fs.step.material_colour, fs.toolpaths()) else {
        return out;
    };
    if fs.calibration().is_none() {
        out = shape_fills(rgb, &fs.shapes, budget);
    } else {
        let mut by_object: BTreeMap<u64, Vec<Vec<kurbo::Point>>> = BTreeMap::new();
        for tp in toolpaths {
            if tp.kind != ToolpathKind::Cut || !tp.closed || tp.pass != 1 {
                continue;
            }
            let ring = tp.points.get(tp.lap_range.clone()).unwrap_or(&tp.points);
            if ring.len() < 3 {
                continue;
            }
            by_object
                .entry(tp.source.object.0)
                .or_default()
                .push(ring.to_vec());
        }
        out.extend(by_object.into_values().map_while(|rings| {
            let rings = rings.iter().map(|r| &r[..]).collect();
            let mesh = canvas::mm_fill_mesh(&(FillRule::EvenOdd, rings), budget);
            colour(rgb, mesh)
        }));
    }
    out.retain(|f| !f.mesh.vertices.is_empty());
    out
}

/// The fill of `mesh`, in mat mm, in the colour `rgb`; `None` without one: the
/// budget is used up.
fn colour(rgb: [u8; 3], mesh: Option<egui::Mesh>) -> Option<MaterialFill> {
    let mesh = mesh?;
    Some(MaterialFill {
        rgb,
        alpha: 1.0,
        bounds: canvas::mesh_bounds(&mesh),
        mesh: Arc::new(mesh),
        place: kurbo::Affine::IDENTITY,
    })
}

// ---------------------------------------------------------------- drawing

/// A line drawn on any mat: a wide underlay in the panel colour, the
/// line in the text colour on top.
fn mark_line(painter: &egui::Painter, pts: [Pos2; 2], t: &Tokens) {
    painter.line_segment(pts, Stroke::new(metrics::HAIRLINE * 3.0, t.panel));
    painter.line_segment(pts, Stroke::new(metrics::HAIRLINE, t.text));
}

/// A text on a small panel-coloured plate, readable on any mat. Returns
/// where it stands, with the text.
fn plate(
    painter: &egui::Painter,
    at: Pos2,
    align: Align2,
    text: String,
    t: &Tokens,
) -> (Rect, String) {
    let galley = painter.layout_no_wrap(text.clone(), fonts::medium(metrics::TEXT_SMALL), t.text);
    let r = align.anchor_size(at, galley.size());
    painter.rect_filled(r.expand(metrics::SPACE_2), t.radius, t.panel);
    painter.galley(r.min, galley, t.text);
    (r, text)
}

/// Makes the painted `texts` readable to a screen reader: a node with
/// each text over where it stands, that only takes the hover, so a drag
/// on it still pans the view and nothing in the layout moves.
fn readable(ui: &Ui, texts: impl IntoIterator<Item = (Rect, String)>) {
    for (i, (r, text)) in texts.into_iter().enumerate() {
        ui.interact(
            r,
            ui.scope_id().with(("flatcraft-jobs-preview-text", i)),
            Sense::hover(),
        )
        .widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, &text));
    }
}

/// The arrows with the width and height of `bounds` (mat mm): the width
/// above the box, or under it where it would cover `title`, the machine
/// and mat over the media; the height right of it (left of it where only there is
/// room for its text), each with its whole
/// millimetres, "<w> mm" and "<h> mm" (as the rows say the size).
/// Returns where the two texts stand, with the texts.
pub fn dimension_arrows(
    painter: &egui::Painter,
    view: &CanvasView,
    bounds: kurbo::Rect,
    title: Rect,
    t: &Tokens,
) -> [(Rect, String); 2] {
    let r = view.rect_to_screen(bounds);
    let gap = metrics::SPACE_12;
    let head = metrics::SPACE_4;
    let arrow = |a: Pos2, b: Pos2| {
        mark_line(painter, [a, b], t);
        let dir = (b - a).normalized();
        let side = vec2(-dir.y, dir.x);
        for (tip, back) in [(a, dir), (b, -dir)] {
            for s in [side, -side] {
                mark_line(painter, [tip, tip + (back + s * 0.6) * head], t);
            }
        }
    };
    let size = |text: &str| {
        let font = fonts::medium(metrics::TEXT_SMALL);
        let galley = painter.layout_no_wrap(text.to_string(), font, t.text);
        galley.size()
    };
    // The width, with ticks to the corners of the box.
    let text = format!("{} mm", bounds.width().round() as i64);
    let mid = r.center().x;
    let over = Align2::CENTER_BOTTOM.anchor_size(pos2(mid, r.top() - gap - head), size(&text));
    let over = over.union(Rect::from_x_y_ranges(r.x_range(), r.top() - gap..=r.top()));
    let (edge, out, align) = if over.expand(metrics::SPACE_2).intersects(title) {
        (r.bottom(), 1.0, Align2::CENTER_TOP)
    } else {
        (r.top(), -1.0, Align2::CENTER_BOTTOM)
    };
    let y = edge + out * gap;
    for x in [r.left(), r.right()] {
        mark_line(painter, [pos2(x, edge), pos2(x, y + out * head)], t);
    }
    arrow(pos2(r.left(), y), pos2(r.right(), y));
    let width = plate(painter, pos2(mid, y + out * head), align, text, t);
    // The height, beside the box.
    let text = format!("{} mm", bounds.height().round() as i64);
    let text_w = size(&text).x;
    let room = gap + head + metrics::SPACE_4 + text_w + metrics::SPACE_2;
    let clip = painter.clip_rect();
    let left = r.right() + room > clip.right() && r.left() - room > clip.left() + canvas::RULER;
    let (edge, out, align) = if left {
        (r.left(), -1.0, Align2::RIGHT_CENTER)
    } else {
        (r.right(), 1.0, Align2::LEFT_CENTER)
    };
    let x = edge + out * gap;
    for y in [r.top(), r.bottom()] {
        mark_line(painter, [pos2(edge, y), pos2(x + out * head, y)], t);
    }
    arrow(pos2(x, r.top()), pos2(x, r.bottom()));
    let at = pos2(x + out * (head + metrics::SPACE_4), r.center().y);
    let height = plate(painter, at, align, text, t);
    [width, height]
}

/// What the picked row gives the view.
enum Shown<'a> {
    /// Nothing is picked.
    Nothing,
    /// A frozen job with a plan for what is picked.
    Plan {
        frozen: Arc<FrozenJob>,
        only: Option<usize>,
        label: String,
    },
    /// A job without a plan to draw: its picture and why.
    Picture {
        key: RowKey,
        picture: JobPicture,
        why: &'static str,
        label: Option<String>,
    },
    /// The packed sheet whose cut is not planned, or is written by another
    /// app.
    Draft {
        draft: &'a Draft,
        fills: &'a [MaterialFill],
        label: String,
    },
    /// The mat with the earlier cuts that leave no room.
    Taken {
        media: Box<MediaDraw>,
        mat: &'a flatcraft_device::Media,
        label: String,
    },
    /// The packed sheet cannot be drawn, and why.
    Note(String),
}

/// The picture of a job without a plan, when there is one.
type JobPicture = Option<PictureSource>;

/// What the row `row` shows for step `only`. `mat` is the cut log's mat
/// name of a logged row, and `read` what the disk has of its entry, once
/// it is read.
fn shown_of(
    row: &JobRow,
    only: Option<usize>,
    mat: Option<String>,
    read: Option<&Picked>,
) -> Shown<'static> {
    let read_picture = || {
        let picture = read.and_then(|r| r.picture.as_ref())?;
        Some(PictureSource::Decoded(Arc::clone(picture)))
    };
    // A job still being prepared has none yet.
    let png = |png: &Arc<Vec<u8>>| (!png.is_empty()).then(|| PictureSource::Png(Arc::clone(png)));
    match &row.source {
        Source::Live(frozen) | Source::Stored(frozen) => match no_plan_reason(frozen, only) {
            None => Shown::Plan {
                frozen: Arc::clone(frozen),
                only,
                label: label(frozen, &row.machine),
            },
            Some(why) => Shown::Picture {
                key: row.key.clone(),
                picture: match &row.source {
                    Source::Live(_) => png(&frozen.thumbnail),
                    _ => read_picture(),
                },
                why,
                label: Some(label(frozen, &row.machine)),
            },
        },
        Source::Logged => {
            // A job of this run without a frozen job is still prepared.
            let why = match &row.key {
                RowKey::Job(_) => NO_PLAN_YET,
                RowKey::Entry(_) => match read.map(|r| r.unusable) {
                    None => LOOKING,
                    Some(None | Some(Unusable::Missing)) => NO_PLAN_LOGGED,
                    Some(Some(Unusable::Damaged | Unusable::Newer | Unusable::TooBig)) => {
                        NO_PLAN_USABLE
                    }
                },
            };
            Shown::Picture {
                key: row.key.clone(),
                picture: match &row.thumb {
                    Thumb::Png(bytes) => png(bytes),
                    Thumb::File(_) | Thumb::None => read_picture(),
                },
                why,
                label: mat.map(|m| format!("{} · {m}", row.machine)),
            }
        }
    }
}

/// What the packed sheet `v` shows: its planned cut, else its pieces where
/// that cut will have them.
fn shown_of_sheet<'a>(v: &SheetView<'a>) -> Shown<'a> {
    let made = match v.shown {
        Ok(made) => made,
        Err(why) => return Shown::Note(why.to_string()),
    };
    if let Some((place, mat)) = v.mat {
        return Shown::Taken {
            media: Box::new(place.media),
            mat,
            label: format!("{} · {}", place.machine, place.mat),
        };
    }
    let draft = match &made.draft {
        Ok(draft) => draft,
        Err(why) => return Shown::Note(why.clone()),
    };
    let planned = v.look.and_then(|look| look.job.as_ref().ok());
    if let Some(frozen) = planned.filter(|job| no_plan_reason(job, None).is_none()) {
        return Shown::Plan {
            frozen: Arc::clone(frozen),
            only: None,
            label: label(frozen, &made.machine_name),
        };
    }
    Shown::Draft {
        draft,
        fills: &made.fills,
        label: label_of(&Lying::of_draft(draft), &draft.mat, &made.machine_name),
    }
}

/// Draws the view in the central panel and keeps its rect
/// (`PreviewState::rect`), where the notices stand.
pub fn show(ui: &mut Ui, cx: &mut FrameCx<'_>) {
    let app = &mut *cx.app;
    let t = app.tokens;
    let picked = app.ui.jobs.picked.clone();
    let row = picked
        .as_ref()
        .and_then(|p| app.ui.jobs.rows.iter().find(|r| r.key == p.key));
    // The cut log's mat of a logged row, and what was read of its job.
    let entry = match row.map(|r| &r.key) {
        Some(RowKey::Entry(e)) => Some(e.as_str()),
        _ => None,
    };
    let mat = app.ui.jobs.built.as_ref().zip(entry);
    let mat = mat.and_then(|(b, e)| Some(b.log.get(e)?.mat.clone()));
    let read = entry.and_then(|e| app.ui.jobs.kept.read_of(e));
    let sheet = app.ui.jobs.together.preview();
    let shown = match (&sheet, row, &picked) {
        (Some(v), ..) => shown_of_sheet(v),
        (None, Some(row), Some(p)) => shown_of(row, p.step, mat, read),
        _ => Shown::Nothing,
    };
    let viewed = match &sheet {
        Some(_) => Some(Viewed::Sheet),
        None => picked.clone().map(Viewed::Pick),
    };
    let old = sheet.as_ref().is_some_and(|v| v.old);
    let dark = ui.visuals().dark_mode;
    let mat = match &shown {
        Shown::Plan { frozen, .. } => Lying::of(frozen).mat(),
        Shown::Draft { draft, .. } => Lying::of_draft(draft).mat(),
        Shown::Taken { mat, .. } => Some(*mat),
        _ => None,
    };
    let mat_rgb = mat.map(|m| {
        let s = lock(&app.session);
        flatcraft_engine::prefs::resolved_mat_colour(m, &s.prefs, dark)
    });
    // The run of a Simulator job's step, when it is the pick's (the pick
    // may have changed in this frame's panel: then it shows next frame).
    let run = match (&shown, &picked, app.ui.jobs.sim.job_step()) {
        (Shown::Plan { .. }, Some(p), Some((id, i)))
            if sheet.is_none() && p.key == RowKey::Job(id) && p.step.is_none_or(|s| s == i) =>
        {
            match app.ui.jobs.sim.job_current() {
                Some(Ok(c)) => Some(Arc::clone(&c.run)),
                _ => None,
            }
        }
        _ => None,
    };
    if let Some(run) = &run {
        let clock = &mut app.ui.jobs.sim.clock;
        // The same playback bar as Prepare's simulation view.
        egui::Panel::bottom("flatcraft-timeline")
            .frame(
                egui::Frame::new()
                    .fill(t.panel)
                    .inner_margin(metrics::SPACE_8),
            )
            .show(ui, |ui| {
                let has = clock.total_mm > 0.0;
                crate::ui::timeline::show_sim(ui, clock, has, run.result.is_none(), &t);
            });
    }
    let t_mm = app.ui.jobs.sim.clock.t_mm;
    let earlier = sheet.as_ref().and_then(|v| v.earlier);
    let made = match (&sheet, &shown) {
        (Some(v), _) => v.look.map(|look| &look.fills[..]),
        (None, Shown::Plan { frozen, .. }) => app.ui.jobs.kept.fills_of(frozen),
        _ => None,
    };
    let st = &mut app.ui.jobs.preview;
    let out = egui::CentralPanel::default()
        .frame(egui::Frame::new().fill(t.bg))
        .show(ui, |ui| match shown {
            Shown::Note(why) => {
                st.fit = None;
                note_view(ui, &why, &t);
            }
            // Only without jobs: the panel says how to get one.
            Shown::Nothing => st.fit = None,
            Shown::Plan {
                frozen,
                only,
                label,
            } => {
                if old {
                    ui.multiply_opacity(ui.visuals().disabled_alpha());
                }
                let rect = ui.max_rect();
                plan_view(
                    ui,
                    st,
                    viewed.as_ref(),
                    rect,
                    (&frozen, made),
                    earlier,
                    only,
                    &label,
                    mat_rgb.unwrap_or([0xFF; 3]),
                    run.as_ref().map(|r| (r, t_mm)),
                    &t,
                );
            }
            Shown::Draft {
                draft,
                fills,
                label,
            } => {
                if old {
                    ui.multiply_opacity(ui.visuals().disabled_alpha());
                }
                let mat_rgb = mat_rgb.unwrap_or([0xFF; 3]);
                let drawn = (draft, fills, earlier);
                draft_view(ui, st, viewed.as_ref(), drawn, &label, mat_rgb, &t);
            }
            Shown::Taken { media, label, .. } => {
                if old {
                    ui.multiply_opacity(ui.visuals().disabled_alpha());
                }
                let mat_rgb = mat_rgb.unwrap_or([0xFF; 3]);
                let place = (ui.max_rect(), (*media, media.mat_rect), None);
                let stage = Stage::set(ui, st, viewed.as_ref(), place, mat_rgb, &t);
                stage.earlier(st, earlier);
                stage.finish(ui, st, viewed.as_ref(), &label, &t);
            }
            Shown::Picture {
                key,
                picture,
                why,
                label,
            } => {
                picture_view(ui, st, viewed.as_ref(), &key, picture, why, label, &t);
            }
        });
    app.ui.jobs.preview.rect = Some(out.response.rect);
}

/// The frozen job's media, fills, toolpaths, label and arrows, panned and
/// zoomed like the Prepare canvas ([`navigate`]). The fills of a job from
/// a file ([`from_file`]) are made on a thread and come with it, by step;
/// until then its lines show without them.
/// With `sim` (a Simulator step's run and the playback's head travel in
/// mm) the simulation stands in for the toolpaths.
#[allow(
    clippy::too_many_arguments,
    reason = "each is one input of the drawing"
)]
fn plan_view(
    ui: &mut Ui,
    st: &mut PreviewState,
    picked: Option<&Viewed>,
    rect: Rect,
    (frozen, made): (&Arc<FrozenJob>, Option<&[Vec<MaterialFill>]>),
    earlier: Option<&Drawn>,
    only: Option<usize>,
    label: &str,
    mat_rgb: [u8; 3],
    sim: Option<(&Arc<flatcraft_engine::simulate::SimRun>, f64)>,
    t: &Tokens,
) {
    let Some(media) = media(&Lying::of(frozen)) else {
        return;
    };
    let bounds = picked_bounds(frozen, only);
    let stage = Stage::set(ui, st, picked, (rect, media, bounds), mat_rgb, t);
    stage.earlier(st, earlier);
    let Stage {
        view,
        mat_rgb,
        contrast,
        ..
    } = stage;
    let painter = stage.painter.clone();
    // The fills, kept while the same job and step show.
    let fresh = !st
        .fills
        .as_ref()
        .is_some_and(|(f, o, _)| Arc::ptr_eq(f, frozen) && *o == only);
    if fresh {
        let fills = match made {
            Some(made) => {
                let steps = made.iter().enumerate();
                let fills = steps
                    .filter(|(i, _)| only.is_none_or(|o| o == *i))
                    .flat_map(|(_, fills)| fills.iter().cloned());
                Some(fills.collect())
            }
            None if from_file(frozen) => None,
            None => Some(material_fills(frozen, only)),
        };
        st.fills = fills.map(|fills| (Arc::clone(frozen), only, fills));
    }
    if let Some((_, _, fills)) = &st.fills {
        canvas::draw_material_fills(&painter, &view, fills, &mut st.painted);
    }
    let weed = canvas::weed_rgb(mat_rgb, t);
    let mut labels = LabelCache::default();
    let none = std::collections::HashMap::new();
    if let Some((run, t_mm)) = sim {
        let input = crate::ui::simulate::DrawInput {
            travel: true,
            view: &view,
            mat: mat_rgb,
            contrast,
            t,
            t_mm,
            faded: false,
        };
        crate::ui::simulate::draw(&painter, run, &input);
        if run.result.is_none() {
            crate::ui::simulate::canvas_note(
                &painter,
                rect,
                crate::ui::simulate::FIRMWARE_CANVAS,
                t,
            );
        }
    }
    // The toolpaths, unless the simulation stands in for them.
    let steps = if sim.is_some() {
        &[][..]
    } else {
        &frozen.steps[..]
    };
    let drawn = || {
        steps
            .iter()
            .enumerate()
            .filter(|(i, _)| only.is_none_or(|o| o == *i))
            .filter_map(|(_, fs)| Some((fs, fs.toolpaths()?)))
    };
    // One answer for all steps: each dash is a shape.
    let weed = (
        weed,
        cut::weed_look(drawn().map(|(_, (paths, _))| paths), &view),
    );
    for (fs, (toolpaths, home)) in drawn() {
        let ink = canvas::step_rgb(t, fs.step.colour.0, mat_rgb);
        cut::draw_toolpaths(
            &painter,
            &view,
            rect,
            (toolpaths, home),
            toolpaths.len(),
            (contrast, ink, weed),
            &none,
            &mut labels,
            LINES,
            None,
        );
    }
    stage.finish(ui, st, picked, label, t);
}

/// The lines of a job as the preview draws them.
const LINES: CutShow = CutShow {
    order: false,
    travel: false,
    weed: true,
    kept: false,
};

/// The packed sheet before its cut is planned: like [`plan_view`], with the
/// lines of its pieces for the toolpaths. They lie where the job will cut
/// them, so nothing moves when its plan is there.
fn draft_view(
    ui: &mut Ui,
    st: &mut PreviewState,
    picked: Option<&Viewed>,
    (draft, fills, earlier): (&Draft, &[MaterialFill], Option<&Drawn>),
    label: &str,
    mat_rgb: [u8; 3],
    t: &Tokens,
) {
    let lying = Lying::of_draft(draft);
    let Some(media) = media(&lying) else {
        return;
    };
    let rect = ui.max_rect();
    let stage = Stage::set(ui, st, picked, (rect, media, lying.bounds), mat_rgb, t);
    stage.earlier(st, earlier);
    let (painter, view) = (&stage.painter, &stage.view);
    canvas::draw_material_fills(painter, view, fills, &mut st.painted);
    let weed = (
        canvas::weed_rgb(stage.mat_rgb, t),
        cut::weed_look(std::iter::empty(), view),
    );
    for step in &draft.steps {
        let ink = canvas::step_rgb(t, step.step.colour.0, stage.mat_rgb);
        cut::draw_toolpaths(
            painter,
            view,
            rect,
            (&step.toolpaths, kurbo::Point::ZERO),
            step.toolpaths.len(),
            (stage.contrast, ink, weed),
            &std::collections::HashMap::new(),
            &mut LabelCache::default(),
            LINES,
            None,
        );
    }
    stage.finish(ui, st, picked, label, t);
}

/// The media a job is drawn on, and what stands over it.
struct Stage {
    painter: egui::Painter,
    view: CanvasView,
    rect: Rect,
    media: MediaDraw,
    /// The media, in mat mm.
    fit: kurbo::Rect,
    /// What the job cuts there.
    bounds: Option<kurbo::Rect>,
    fits: Fits,
    /// The colour of the mat as it is drawn, and one that stands out from it.
    mat_rgb: [u8; 3],
    contrast: egui::Color32,
}

impl Stage {
    /// Pans and zooms the view, and draws the media.
    fn set(
        ui: &Ui,
        st: &mut PreviewState,
        picked: Option<&Viewed>,
        (rect, (mut media, fit), bounds): (Rect, (MediaDraw, kurbo::Rect), Option<kurbo::Rect>),
        mat_rgb: [u8; 3],
        t: &Tokens,
    ) -> Self {
        media.mat_rgb = mat_rgb;
        let fits = [
            Some((FitTo::Mat, fit, canvas::fit_rect(rect))),
            bounds.map(|b| (FitTo::Job, b, job_room(rect))),
        ];
        let resp = navigate(ui, st, picked, rect, fits);
        let view = st.view;
        canvas::strip_card(&resp, rect, &view, &media, true);
        let painter = ui.painter_at(rect);
        let (mat_rgb, contrast) = canvas::draw_media(&painter, rect, &view, media, true, t);
        Self {
            painter,
            view,
            rect,
            media,
            fit,
            bounds,
            fits,
            mat_rgb,
            contrast,
        }
    }

    /// Draws the earlier cuts the sheet was packed around.
    fn earlier(&self, st: &mut PreviewState, drawn: Option<&Drawn>) {
        if let Some(drawn) = drawn {
            let fills = Some(&mut st.painted_earlier);
            crate::ui::earlier::paint(&self.painter, &self.view, self.mat_rgb, drawn, fills);
        }
    }

    /// Draws the arrows, the machine and mat, the rulers and the buttons.
    fn finish(
        self,
        ui: &mut Ui,
        st: &mut PreviewState,
        picked: Option<&Viewed>,
        label: &str,
        t: &Tokens,
    ) {
        let Self {
            painter,
            view,
            rect,
            media: m,
            fit,
            bounds,
            fits,
            ..
        } = self;
        // The machine and mat above the media, inside the canvas.
        let top = view.rect_to_screen(fit);
        let galley = painter.layout_no_wrap(
            label.to_string(),
            fonts::medium(metrics::TEXT_SECONDARY),
            t.text_dim,
        );
        let lowest = rect.top() + canvas::RULER + metrics::SPACE_4 + galley.size().y;
        let at = pos2(
            top.left()
                .max(rect.left() + canvas::RULER + metrics::SPACE_4),
            (top.top() - metrics::SPACE_4).max(lowest),
        );
        let at = at - vec2(0.0, galley.size().y);
        let title = Rect::from_min_size(at, galley.size());
        let mut texts = vec![(title, label.to_string())];
        if let Some(b) = bounds {
            texts.extend(dimension_arrows(&painter, &view, b, title, t));
        }
        // Over the mat (the view is closer than the whole mat, or a roll goes on
        // above) it stands on a plate, readable on any mat.
        let on = title.expand(metrics::SPACE_2);
        let goes_on_above = m.roll.is_some_and(|r| r.edge == Edge::Bottom);
        if goes_on_above || on.intersects(top) {
            painter.rect_filled(on, t.radius, t.panel);
        }
        painter.galley(at, galley, t.text_dim);
        canvas::draw_rulers(&painter, rect, &view, m.unreached.as_ref(), t);
        readable(ui, texts);
        let why = bounds.is_none().then_some(CUTS_NOTHING);
        zoom_buttons(ui, st, picked, rect, fits, (ZOOM_TO_FIT_CARD, why));
    }
}

/// The part of the preview `rect` a job is fitted into: with room for the
/// arrows around it and the machine and mat above them.
fn job_room(rect: Rect) -> Rect {
    let r = canvas::fit_rect(rect);
    Rect::from_min_max(r.min + vec2(0.0, ARROWS.y), r.max - vec2(ARROWS.x, 0.0))
}

/// What the preview can be fitted to: the whole mat or picture, and what
/// the pick cuts. Each with its box in the mm of the view and its room on
/// the screen.
type Fits = [Option<(FitTo, kurbo::Rect, Rect)>; 2];

/// Pans and zooms the view in `rect` like the Prepare canvas. A new pick
/// shows the whole mat or picture; the view follows its room as long as
/// the person has not moved it.
fn navigate(
    ui: &Ui,
    st: &mut PreviewState,
    picked: Option<&Viewed>,
    rect: Rect,
    fits: Fits,
) -> egui::Response {
    let was = st.fitted_to(picked);
    // What it shows, else the whole (a new pick, or its plan just came).
    let now = was.and_then(|(to, moved)| {
        let (_, what, room) = fits.into_iter().flatten().find(|f| f.0 == to)?;
        Some((to, what, room, moved))
    });
    match now {
        Some((_, _, _, true)) => {}
        Some((to, what, room, false)) => {
            let same = |f: &Fit| f.what == what && f.room == room;
            if !st.fit.as_ref().is_some_and(same) {
                st.fit_to(picked, to, what, room);
            }
        }
        None => {
            if let Some((to, what, room)) = fits[0] {
                st.fit_to(picked, to, what, room);
            }
        }
    }
    let resp = ui.interact(
        rect,
        ui.scope_id().with("flatcraft-jobs-preview"),
        // For the double-click; Tab goes past it to the buttons.
        Sense::CLICK | Sense::DRAG,
    );
    canvas::navigate(ui, &resp, &mut st.view);
    if resp.double_clicked() {
        let at_job = matches!(
            st.fitted_to(picked),
            Some((FitTo::Job | FitTo::Design, false))
        );
        let next = if at_job { fits[0] } else { fits[1].or(fits[0]) };
        if let Some((to, what, room)) = next {
            st.fit_to(picked, to, what, room);
            ui.ctx().request_repaint();
        }
    }
    resp
}

/// The two buttons in the top right corner of the preview `rect`: Zoom to
/// fit, with its card, and Zoom to the job, dimmed with the reason.
fn zoom_buttons(
    ui: &mut Ui,
    st: &mut PreviewState,
    picked: Option<&Viewed>,
    rect: Rect,
    fits: Fits,
    (card, why): (&str, Option<&str>),
) {
    let inside = rect.shrink(metrics::SPACE_8);
    let mut go = None;
    ui.scope_builder(
        egui::UiBuilder::new()
            .max_rect(inside)
            .layout(egui::Layout::right_to_left(egui::Align::Min)),
        |ui| {
            ui.spacing_mut().item_spacing.x = metrics::SPACE_4;
            for (i, icon, name, card, why) in [
                (1, Icon::ZoomIn, ZOOM_TO_JOB, ZOOM_TO_JOB_CARD, why),
                (0, Icon::ZoomFit, ZOOM_TO_FIT, card, None),
            ] {
                if icon_button(ui, icon, IconLook::Boxed, name, card, why).clicked() {
                    go = fits[i];
                }
            }
        },
    );
    if let Some((to, what, room)) = go {
        st.fit_to(picked, to, what, room);
        ui.ctx().request_repaint();
    }
}

/// `why` alone in the middle: there is no sheet to draw.
fn note_view(ui: &mut Ui, why: &str, t: &Tokens) {
    let rect = ui.max_rect();
    let note = centred(ui.painter(), rect, why, t);
    let at = pos2(rect.center().x, rect.center().y - note.size().y / 2.0);
    let on = note.rect.translate(at.to_vec2());
    ui.painter_at(rect).galley(at, note, t.text_dim);
    readable(ui, [(on, why.to_string())]);
}

/// `text` in lines that are centred each, for the view `rect`.
fn centred(painter: &egui::Painter, rect: Rect, text: &str, t: &Tokens) -> Arc<egui::Galley> {
    let wrap = (rect.width() - 2.0 * metrics::SPACE_24).max(metrics::LABEL_MAX);
    let mut job = egui::text::LayoutJob::simple(
        text.to_string(),
        metrics::secondary(),
        t.text_dim,
        wrap.min(metrics::SMALL_DIALOG_W * 1.5),
    );
    job.halign = egui::Align::Center;
    painter.layout_job(job)
}

/// The picture of a job without a plan: as large as fits between the
/// machine and mat (when known) at the top and `why` at the bottom, panned
/// and zoomed there like a plan. Without a picture `why` stands alone in
/// the middle.
#[allow(
    clippy::too_many_arguments,
    reason = "each is one input of the drawing"
)]
fn picture_view(
    ui: &mut Ui,
    st: &mut PreviewState,
    picked: Option<&Viewed>,
    key: &RowKey,
    source: JobPicture,
    why: &'static str,
    label: Option<String>,
    t: &Tokens,
) {
    let rect = ui.max_rect();
    let key = match key {
        RowKey::Job(id) => format!("job-{}", id.0),
        RowKey::Entry(e) => format!("entry-{e}"),
    };
    let (picture, coming) = match source {
        Some(source) => {
            let picture = st.picture.get(ui.ctx(), &key, || source);
            (picture, st.picture.waits_for(&key))
        }
        None => (None, false),
    };
    let painter = ui.painter_at(rect);
    let note = centred(&painter, rect, why, t);
    // The label keeps clear of the buttons in the corner.
    let buttons = 2.0 * icon_button_width(ui, IconLook::Boxed) + 3.0 * metrics::SPACE_8;
    let label = label.map(|label| {
        let mut job = egui::text::LayoutJob::simple_singleline(
            label.clone(),
            fonts::medium(metrics::TEXT_SECONDARY),
            t.text_dim,
        );
        job.wrap = egui::text::TextWrapping::truncate_at_width(
            (rect.width() - 2.0 * buttons).max(metrics::LABEL_MIN),
        );
        (painter.layout_job(job), label)
    });
    let label_h = label.as_ref().map_or(0.0, |(g, _)| g.size().y);
    let shows = picture.is_some() || coming;
    let (label_y, note_y) = if shows {
        (
            rect.top() + metrics::SPACE_12,
            rect.bottom() - metrics::SPACE_12 - note.size().y,
        )
    } else {
        let y = rect.center().y - (metrics::SPACE_12 + note.size().y) / 2.0;
        (y - metrics::SPACE_8 - label_h, y + metrics::SPACE_12)
    };
    // The picture's part of the view: it is never drawn outside.
    let top = rect.top() + (2.0 * metrics::SPACE_12 + label_h).max(ARROWS.y);
    let room = Rect::from_min_max(
        pos2(rect.left(), top),
        pos2(rect.right(), (note_y - metrics::SPACE_12).max(top)),
    );
    if let Some(picture) = &picture {
        let mm = picture.fitted(Vec2::splat(PICTURE_MM as f32));
        let whole = kurbo::Rect::new(0.0, 0.0, f64::from(mm.x), f64::from(mm.y));
        let inside = room.shrink2(vec2(metrics::SPACE_24, 0.0));
        let all = Rect::from_min_size(Pos2::ZERO, mm);
        let design = picture.design_in(all).map(|r| {
            let [x0, y0, x1, y1] = [r.min.x, r.min.y, r.max.x, r.max.y].map(f64::from);
            kurbo::Rect::new(x0, y0, x1, y1)
        });
        let fits = [
            Some((FitTo::Picture, whole, inside)),
            design.map(|part| (FitTo::Design, part, inside)),
        ];
        navigate(ui, st, picked, rect, fits);
        let at = st.view.rect_to_screen(whole);
        painter.with_clip_rect(room).image(
            picture.tex.id(),
            at,
            Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)),
            egui::Color32::WHITE,
        );
        let shows = at.intersect(room);
        // Nothing to name while it is moved out of the room.
        if shows.is_positive() {
            let id = ui.scope_id().with("flatcraft-jobs-preview-picture");
            ui.interact(shows, id, Sense::hover())
                .widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, PICTURE_NAME));
        }
        let texts = (
            ZOOM_TO_FIT_PICTURE_CARD,
            design.is_none().then_some(NO_PART),
        );
        zoom_buttons(ui, st, picked, rect, fits, texts);
    }
    let mut texts = Vec::new();
    if let Some((galley, label)) = label {
        let at = pos2(rect.center().x - galley.size().x / 2.0, label_y);
        texts.push((Rect::from_min_size(at, galley.size()), label));
        painter.galley(at, galley, t.text_dim);
    }
    // Centred: the galley's rect is around the x it is drawn at.
    let at = pos2(rect.center().x, note_y);
    texts.push((note.rect.translate(at.to_vec2()), why.to_string()));
    painter.galley(at, note, t.text_dim);
    readable(ui, texts);
}

#[cfg(test)]
mod tests {
    use super::*;
    use flatcraft_core::geometry::Paint;
    use kurbo::{Affine, BezPath, Point};

    /// The estimate that keeps a fill from being flattened is never below
    /// what the flattening makes, however large or odd the curve.
    #[test]
    fn no_shape_has_more_points_than_estimated() {
        let mut wrong = Vec::new();
        for size in [0.01, 1.0, 50.0, 5_000.0, 100_000.0] {
            for (name, place) in [
                ("as it is", Affine::IDENTITY),
                ("ten times", Affine::scale(10.0)),
                ("skewed", Affine::new([0.1, 3.0, -2.0, 0.5, 7.0, 9.0])),
            ] {
                let at = |x: f64, y: f64| Point::new(x * size, y * size);
                let mut path = BezPath::new();
                path.move_to(at(0.0, 0.0));
                path.quad_to(at(1.0, 0.0), at(1.0, 1.0));
                // A cusp, a loop and one that goes there and back.
                path.curve_to(at(0.0, 0.0), at(1.0, 0.0), at(0.0, 1.0));
                path.curve_to(at(3.0, -3.0), at(-3.0, -3.0), at(0.1, 1.0));
                path.curve_to(at(1.0, 1.0), at(-1.0, 1.0), at(0.0, 1.0));
                path.close_path();
                let path = CutPath {
                    path,
                    color: None,
                    label: None,
                    paint: Paint::default(),
                };
                let paths = [path];
                let lines = crate::ui::prepare::placed_lines(&paths, place);
                let made: usize = lines.iter().map(|l| l.points.len()).sum();
                let most = points_at_most(&paths, place);
                if made > most {
                    wrong.push(format!("{size} {name}: {made} > {most}"));
                }
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    }
}
