//! The main view of Jobs: the picked job or step, drawn from what the
//! job froze when it was sent (D18). Until something is picked it says
//! how to pick. Jobs has no document, so this never reads a snapshot.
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
use flatcraft_engine::jobs::stored::Unusable;
use flatcraft_engine::jobs::{Bounds, FrozenJob, FrozenStep};
use flatcraft_engine::lasso::OUTLINE_TOLERANCE_MM;
use flatcraft_engine::roll::{self, RollExtent};
use flatcraft_path::ToolpathKind;
use kurbo::PathEl;

use super::Pick;
use super::kept::Picked;
use super::tree::{JobRow, LOOKING, RowKey, Source, Thumb};
use crate::ui::canvas::{self, CanvasView, FillBudget, MaterialFill, MediaDraw};
use crate::ui::cut::{self, CutShow, LabelCache};
use crate::ui::frame::FrameCx;
use crate::ui::theme::Tokens;
use crate::ui::{fonts, lock, metrics};

/// What the view says while nothing is picked.
pub const EMPTY: &str = "Pick a job or a step on the right to see it here.";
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
/// The longest mat name drawn, in characters.
const MAX_MAT_NAME: usize = 100;

/// The view of the preview and what it keeps between frames.
#[derive(Default)]
pub struct PreviewState {
    /// Pan and zoom; fitted again when the pick changes.
    pub view: CanvasView,
    /// The pick the view was last fitted for.
    pub fit_for: Option<Pick>,
    /// Where the view was drawn in the last frame it showed; the notices
    /// stand over it.
    pub rect: Option<Rect>,
    /// The fills of the frozen job drawn last, for the step drawn (held,
    /// so the address is never another job's).
    fills: Option<(Arc<FrozenJob>, Option<usize>, Vec<MaterialFill>)>,
    /// Those fills as they were painted last.
    painted: canvas::PaintedFills,
    /// The picture of the row drawn last, decoded for this view.
    /// Kept by row and by why it shows, so a job whose picture comes
    /// once it is planned decodes it then.
    picture: Option<((RowKey, &'static str), Option<egui::TextureHandle>)>,
}

impl std::fmt::Debug for PreviewState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PreviewState")
            .field("view", &self.view)
            .field("fit_for", &self.fit_for)
            .field("rect", &self.rect)
            .finish_non_exhaustive()
    }
}

// ---------------------------------------------------------------- pure

/// The preset the lines of `frozen` were made for: the one of then for a
/// job run again.
fn made_for(frozen: &FrozenJob) -> &PlotterProfile {
    frozen
        .again
        .as_ref()
        .map_or(&frozen.profile, |a| &a.then.profile)
}

/// Whether `frozen` came from a file, itself or the job it was run again
/// from: then what it holds is measured before it is drawn.
fn from_file(frozen: &FrozenJob) -> bool {
    frozen.again.is_some() || frozen.steps.iter().any(|s| s.stored.is_some())
}

/// The media of `frozen` as the preview draws it, without its colour, and
/// the rect a fit shows: the mat, or the part of the roll the job uses
/// with the roll's band around it. `None` when the profile no longer
/// knows the mat.
fn media(frozen: &FrozenJob) -> Option<(MediaDraw, kurbo::Rect)> {
    let p = made_for(frozen);
    let m = p.media.iter().find(|m| m.id == frozen.mat_id)?;
    if m.is_roll() {
        let r = roll_extent(frozen, m)?;
        let fit = kurbo::Rect::new(0.0, 0.0, r.width_mm, r.used.y1 + r.used.y0);
        let draw = MediaDraw {
            mat_rect: fit,
            area: Some(r.used),
            grid: None,
            roll: Some(r),
            mat_rgb: [0; 3],
        };
        return Some((draw, fit));
    }
    let mat_rect = crate::ui::prepare::media_rect(m);
    let draw = MediaDraw {
        mat_rect,
        area: Some(p.cutting_area(&m.id).unwrap_or(mat_rect)),
        grid: Some((m.grid.width_mm, m.grid.height_mm)),
        roll: None,
        mat_rgb: [0; 3],
    };
    Some((draw, mat_rect))
}

/// The media the preview draws for `frozen`, in mat mm: the mat, or the
/// part of the roll the job uses with the roll's band around it. `None`
/// when the profile no longer knows the mat.
pub fn media_rect(frozen: &FrozenJob) -> Option<kurbo::Rect> {
    media(frozen).map(|(_, r)| r)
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
    } else if !has_plan || media(frozen).is_none() {
        Some(NO_PLAN_MAT)
    } else if from_file(frozen) && too_big() {
        Some(NO_PLAN_BIG)
    } else {
        None
    }
}

/// The roll the job `frozen` cuts: as wide as the job's roll, as long as
/// all its steps plus the feed out.
fn roll_extent(frozen: &FrozenJob, m: &flatcraft_device::Media) -> Option<RollExtent> {
    let width = frozen.roll_width_mm;
    let limit = made_for(frozen).cutting_area_for(&m.id, width)?;
    let bottom = picked_bounds(frozen, None).map(|b| b.y1);
    Some(RollExtent {
        width_mm: limit.x1 + limit.x0,
        max_width_mm: m.grid.width_mm,
        used: roll::used_area(limit, bottom),
        limit,
    })
}

/// "<machine> · <mat name>", or on a roll "<machine> · Roll <w> mm wide":
/// what stands above the media. `machine` is the machine's name as the
/// person sees it (the row's).
pub fn label(frozen: &FrozenJob, machine: &str) -> String {
    let roll = made_for(frozen)
        .media
        .iter()
        .find(|m| m.id == frozen.mat_id)
        .filter(|m| m.is_roll())
        .and_then(|m| roll_extent(frozen, m));
    match roll {
        Some(r) => format!("{machine} · Roll {} mm wide", r.width_mm.round() as i64),
        // A file can hold any name.
        None => match frozen.mat.char_indices().nth(MAX_MAT_NAME) {
            Some((end, _)) => format!("{machine} · {}...", &frozen.mat[..end]),
            None => format!("{machine} · {}", frozen.mat),
        },
    }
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
/// as Layout and Prepare (`canvas::closed_paths`). The tiles of a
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
        out.extend(fs.shapes.iter().map_while(|sh| {
            FillBudget::take(&mut budget.points, points_at_most(&sh.paths, sh.place))?;
            let lines = crate::ui::prepare::placed_lines(&sh.paths, sh.place);
            fill(rgb, &canvas::closed_paths(&lines), budget)
        }));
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
        out.extend(
            by_object
                .into_values()
                .map_while(|rings| fill(rgb, &[(FillRule::EvenOdd, rings)], budget)),
        );
    }
    // An object of open lines only has nothing to fill.
    out.retain(|f| !f.mesh.vertices.is_empty());
    out
}

/// The fill of `paths`, in mat mm, in the colour `rgb`; `None` when
/// `budget` is used up.
fn fill(
    rgb: [u8; 3],
    paths: &[(FillRule, Vec<Vec<kurbo::Point>>)],
    budget: &mut FillBudget,
) -> Option<MaterialFill> {
    let mesh = canvas::mm_fill_mesh_within(paths, budget)?;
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
/// above the box, the height right of it, each with its whole
/// millimetres, "<w> mm" and "<h> mm" (as the rows say the size).
/// Returns where the two texts stand, with the texts.
pub fn dimension_arrows(
    painter: &egui::Painter,
    view: &CanvasView,
    bounds: kurbo::Rect,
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
    // The width, above the box, with ticks down to its corners.
    let y = r.top() - gap;
    for x in [r.left(), r.right()] {
        mark_line(painter, [pos2(x, r.top()), pos2(x, y - head)], t);
    }
    arrow(pos2(r.left(), y), pos2(r.right(), y));
    let width = plate(
        painter,
        pos2(r.center().x, y - head),
        Align2::CENTER_BOTTOM,
        format!("{} mm", bounds.width().round() as i64),
        t,
    );
    // The height, right of the box.
    let x = r.right() + gap;
    for y in [r.top(), r.bottom()] {
        mark_line(painter, [pos2(r.right(), y), pos2(x + head, y)], t);
    }
    arrow(pos2(x, r.top()), pos2(x, r.bottom()));
    let height = plate(
        painter,
        pos2(x + head + metrics::SPACE_4, r.center().y),
        Align2::LEFT_CENTER,
        format!("{} mm", bounds.height().round() as i64),
        t,
    );
    [width, height]
}

/// What the picked row gives the view.
enum Shown {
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
}

/// The picture of a job without a plan.
enum JobPicture {
    None,
    /// Still to decode.
    Png(Arc<Vec<u8>>),
    /// Decoded where its file was read.
    Read(Arc<egui::ColorImage>),
}

/// What the row `row` shows for step `only`. `mat` is the cut log's mat
/// name of a logged row, and `read` what the disk has of its entry, once
/// it is read.
fn shown_of(
    row: &JobRow,
    only: Option<usize>,
    mat: Option<String>,
    read: Option<&Picked>,
) -> Shown {
    let read_picture = || match read.and_then(|r| r.picture.as_ref()) {
        Some(image) => JobPicture::Read(Arc::clone(image)),
        None => JobPicture::None,
    };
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
                    Source::Live(_) => JobPicture::Png(Arc::clone(&frozen.thumbnail)),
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
                    Thumb::Png(png) => JobPicture::Png(Arc::clone(png)),
                    Thumb::File(_) | Thumb::None => read_picture(),
                },
                why,
                label: mat.map(|m| format!("{} · {m}", row.machine)),
            }
        }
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
    let shown = match (row, &picked) {
        (Some(row), Some(p)) => shown_of(row, p.step, mat, read),
        _ => Shown::Nothing,
    };
    let dark = ui.visuals().dark_mode;
    let mat_rgb = match &shown {
        Shown::Plan { frozen, .. } => made_for(frozen)
            .media
            .iter()
            .find(|m| m.id == frozen.mat_id)
            .map(|m| {
                let s = lock(&app.session);
                flatcraft_engine::prefs::resolved_mat_colour(m, &s.prefs, dark)
            }),
        _ => None,
    };
    // The run of a Simulator job's step, when it is the pick's (the pick
    // may have changed in this frame's panel: then it shows next frame).
    let run = match (&shown, &picked, app.ui.jobs.sim.job_step()) {
        (Shown::Plan { .. }, Some(p), Some((id, i)))
            if p.key == RowKey::Job(id) && p.step.is_none_or(|s| s == i) =>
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
    let made = match &shown {
        Shown::Plan { frozen, .. } => app.ui.jobs.kept.fills_of(frozen),
        _ => None,
    };
    let st = &mut app.ui.jobs.preview;
    let out = egui::CentralPanel::default()
        .frame(egui::Frame::new().fill(t.bg))
        .show(ui, |ui| match shown {
            Shown::Nothing => {
                st.fit_for = None;
                ui.centered_and_justified(|ui| {
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(EMPTY)
                                .font(metrics::secondary())
                                .color(t.text_dim),
                        )
                        .wrap(),
                    );
                });
            }
            Shown::Plan {
                frozen,
                only,
                label,
            } => {
                let rect = ui.max_rect();
                plan_view(
                    ui,
                    st,
                    picked.as_ref(),
                    rect,
                    (&frozen, made),
                    only,
                    &label,
                    mat_rgb.unwrap_or([0xFF; 3]),
                    run.as_ref().map(|r| (r, t_mm)),
                    &t,
                );
            }
            Shown::Picture {
                key,
                picture,
                why,
                label,
            } => {
                // The plan may come for the same pick: it is fitted then.
                st.fit_for = None;
                picture_view(ui, st, key, &picture, why, label, &t);
            }
        });
    app.ui.jobs.preview.rect = Some(out.response.rect);
}

/// The frozen job's media, fills, toolpaths, label and arrows, panned and
/// zoomed like the Prepare canvas; fitted again when the pick changes.
/// The fills of a job from a file ([`from_file`]) are made on a thread and
/// come with it, by step; until then its lines show without them.
/// With `sim` (a Simulator step's run and the playback's head travel in
/// mm) the simulation stands in for the toolpaths.
#[allow(
    clippy::too_many_arguments,
    reason = "each is one input of the drawing"
)]
fn plan_view(
    ui: &mut Ui,
    st: &mut PreviewState,
    picked: Option<&Pick>,
    rect: Rect,
    (frozen, made): (&Arc<FrozenJob>, Option<&[Vec<MaterialFill>]>),
    only: Option<usize>,
    label: &str,
    mat_rgb: [u8; 3],
    sim: Option<(&Arc<flatcraft_engine::simulate::SimRun>, f64)>,
    t: &Tokens,
) {
    let Some((mut m, fit)) = media(frozen) else {
        return;
    };
    m.mat_rgb = mat_rgb;
    if st.fit_for.as_ref() != picked {
        st.view = CanvasView::fit(fit, canvas::fit_rect(rect));
        st.fit_for = picked.cloned();
    }
    let resp = ui.interact(
        rect,
        ui.scope_id().with("flatcraft-jobs-preview"),
        Sense::drag(),
    );
    canvas::navigate(ui, &resp, &mut st.view);
    let view = st.view;
    let painter = ui.painter_at(rect);
    let (mat_rgb, contrast) = canvas::draw_media(&painter, rect, &view, m, true, t);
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
    let show = CutShow {
        order: false,
        travel: false,
        weed: true,
        kept: false,
    };
    let mut labels = LabelCache::default();
    let none = std::collections::HashMap::new();
    if let Some((run, t_mm)) = sim {
        let input = crate::ui::simulate::DrawInput {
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
            show,
        );
    }
    let mut texts: Vec<(Rect, String)> = picked_bounds(frozen, only)
        .map(|b| dimension_arrows(&painter, &view, b, t).to_vec())
        .unwrap_or_default();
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
    texts.insert(
        0,
        (Rect::from_min_size(at, galley.size()), label.to_string()),
    );
    painter.galley(at, galley, t.text_dim);
    canvas::draw_rulers(&painter, rect, &view, t);
    readable(ui, texts);
}

/// The picture of a job without a plan, centred, with `why` under it and
/// the machine and mat above it when known.
fn picture_view(
    ui: &mut Ui,
    st: &mut PreviewState,
    key: RowKey,
    picture: &JobPicture,
    why: &'static str,
    label: Option<String>,
    t: &Tokens,
) {
    let rect = ui.max_rect();
    let kept = (key, why);
    if st.picture.as_ref().is_none_or(|(k, _)| *k != kept) {
        let name = match &kept.0 {
            RowKey::Job(id) => format!("flatcraft-jobs-preview-job-{}", id.0),
            RowKey::Entry(e) => format!("flatcraft-jobs-preview-entry-{e}"),
        };
        // Decoded once per row, never per frame.
        let tex = match picture {
            JobPicture::None => None,
            JobPicture::Png(png) => super::decode_picture(ui.ctx(), png, name, PICTURE_PX),
            JobPicture::Read(image) => {
                let image = Arc::clone(image);
                let look = egui::TextureOptions::LINEAR;
                Some(ui.ctx().load_texture(name, image, look))
            }
        };
        st.picture = Some((kept, tex));
    }
    let tex = st.picture.as_ref().and_then(|(_, t)| t.clone());
    let painter = ui.painter_at(rect);
    let wrap = (rect.width() - 2.0 * metrics::SPACE_24).max(metrics::LABEL_MAX);
    // Centred line by line under the picture.
    let mut job = egui::text::LayoutJob::simple(
        why.to_string(),
        metrics::secondary(),
        t.text_dim,
        wrap.min(metrics::SMALL_DIALOG_W * 1.5),
    );
    job.halign = egui::Align::Center;
    let note = painter.layout_job(job);
    let room = rect.shrink(metrics::SPACE_24);
    let image_room = vec2(
        room.width(),
        (room.height() - note.size().y - 3.0 * metrics::SPACE_12).max(0.0),
    );
    let size = tex.as_ref().map_or(Vec2::ZERO, |tex| {
        let s = tex.resolution_vec2();
        s * (image_room.x / s.x).min(image_room.y / s.y).min(1.0)
    });
    let block_h = size.y + metrics::SPACE_12 + note.size().y;
    let mut y = rect.center().y - block_h / 2.0;
    let mut texts = Vec::new();
    if let Some(label) = label {
        let g = painter.layout_no_wrap(
            label.clone(),
            fonts::medium(metrics::TEXT_SECONDARY),
            t.text_dim,
        );
        let at = pos2(
            rect.center().x - g.size().x / 2.0,
            y - metrics::SPACE_8 - g.size().y,
        );
        texts.push((Rect::from_min_size(at, g.size()), label));
        painter.galley(at, g, t.text_dim);
    }
    if let Some(tex) = tex {
        let r = Rect::from_min_size(pos2(rect.center().x - size.x / 2.0, y), size);
        ui.put(
            r,
            egui::Image::from_texture(egui::load::SizedTexture::new(tex.id(), size))
                .fit_to_exact_size(size)
                .corner_radius(t.radius),
        )
        .widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, PICTURE_NAME));
        y += size.y + metrics::SPACE_12;
    }
    // Centred: the galley's rect is around the x it is drawn at.
    texts.push((
        note.rect.translate(vec2(rect.center().x, y)),
        why.to_string(),
    ));
    painter.galley(pos2(rect.center().x, y), note, t.text_dim);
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
