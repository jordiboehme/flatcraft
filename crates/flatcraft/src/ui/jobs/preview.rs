//! The main view of Jobs: the picked job or step, drawn from what the
//! job froze when it was sent (D18). Until something is picked it says
//! how to pick. Jobs has no document, so this never reads a snapshot.
//!
//! A job the runner still holds is drawn like the Prepare canvas: its mat
//! or roll, the toolpaths of the picked step (or of every step) in their
//! step colours, each step with a material colour filling its closed
//! shapes under its lines (D24), the machine and mat above the media and
//! arrows with the width and height of what is cut. A job from the cut
//! log, an export and a job still being prepared have no plan to draw:
//! their picture shows, with a line that says why.
//!
//! A step of a Simulator job with a run (`app.ui.jobs.sim`) shows the
//! simulation instead of its toolpaths, up to the time of the playback
//! bar under the view: a send plays it from 0, Play plays it again.

use std::collections::BTreeMap;
use std::sync::Arc;

use egui::{Align2, Pos2, Rect, Sense, Stroke, Ui, Vec2, pos2, vec2};
use flatcraft_core::geometry::FillRule;
use flatcraft_engine::jobs::{Bounds, FrozenJob};
use flatcraft_engine::roll::{self, RollExtent};
use flatcraft_path::ToolpathKind;

use super::Pick;
use super::tree::{JobRow, RowKey, Source, Thumb};
use crate::ui::canvas::{self, CanvasView, MaterialFill, MediaDraw};
use crate::ui::cut::{self, CutShow, LabelCache};
use crate::ui::frame::FrameCx;
use crate::ui::theme::Tokens;
use crate::ui::{fonts, lock, metrics};

/// What the view says while nothing is picked.
pub const EMPTY: &str = "Pick a job or a step on the right to see it here.";
/// The accessible name of the picture of a job without a plan.
pub const PICTURE_NAME: &str = "Picture of the job";
/// Why a job from the cut log shows its picture.
pub const NO_PLAN_LOGGED: &str = "This job is from the cut log. FlatCraft keeps its picture, not its plan, so here is how it looked when it was sent.";
/// Why an export shows its picture.
pub const NO_PLAN_EXPORT: &str =
    "An export has no cut plan: the other app plans the cut. Here is the picture of what was sent.";
/// Why a job being prepared shows nothing yet.
pub const NO_PLAN_YET: &str =
    "FlatCraft is still preparing this job. Its plan shows here as soon as it is ready.";

/// Why a plotter job whose machine no longer knows its mat shows its
/// picture.
pub const NO_PLAN_MAT: &str = "The machine no longer has the mat this job was cut on, so FlatCraft cannot draw its plan. Here is the picture of what was sent.";

/// The largest side of the preview picture's texture, in pixels.
const PICTURE_PX: u32 = 1024;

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

/// The media of `frozen` as the preview draws it, without its colour, and
/// the rect a fit shows: the mat, or the part of the roll the job uses
/// with the roll's band around it. `None` when the profile no longer
/// knows the mat.
fn media(frozen: &FrozenJob) -> Option<(MediaDraw, kurbo::Rect)> {
    let p = &frozen.profile;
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
    let has_plan = frozen
        .steps
        .iter()
        .enumerate()
        .filter(|(i, _)| only.is_none_or(|o| o == *i))
        .any(|(_, s)| s.result.is_some());
    let export = frozen
        .steps
        .iter()
        .any(|s| matches!(s.payload, flatcraft_engine::jobs::Payload::Export(_)));
    if export {
        Some(NO_PLAN_EXPORT)
    } else if !has_plan || media(frozen).is_none() {
        Some(NO_PLAN_MAT)
    } else {
        None
    }
}

/// The roll the job `frozen` cuts: as wide as the job's roll, as long as
/// all its steps plus the feed out.
fn roll_extent(frozen: &FrozenJob, m: &flatcraft_device::Media) -> Option<RollExtent> {
    let width = frozen.roll_width_mm;
    let limit = frozen.profile.cutting_area_for(&m.id, width)?;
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
    let roll = frozen
        .profile
        .media
        .iter()
        .find(|m| m.id == frozen.mat_id)
        .filter(|m| m.is_roll())
        .and_then(|m| roll_extent(frozen, m));
    match roll {
        Some(r) => format!("{machine} · Roll {} mm wide", r.width_mm.round() as i64),
        None => format!("{machine} · {}", frozen.mat),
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
/// none.
pub fn material_fills(frozen: &FrozenJob, only: Option<usize>) -> Vec<MaterialFill> {
    let mut out = Vec::new();
    for (i, fs) in frozen.steps.iter().enumerate() {
        if only.is_some_and(|o| o != i) {
            continue;
        }
        let (Some(rgb), Some(result)) = (fs.step.material_colour, fs.result.as_ref()) else {
            continue;
        };
        if result.calibration.is_none() {
            out.extend(fs.shapes.iter().map(|sh| {
                let lines = crate::ui::prepare::placed_lines(&sh.paths, sh.place);
                fill(rgb, &canvas::closed_paths(&lines))
            }));
            continue;
        }
        let mut by_object: BTreeMap<u64, Vec<Vec<kurbo::Point>>> = BTreeMap::new();
        for tp in &result.plan.toolpaths {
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
                .map(|rings| fill(rgb, &[(FillRule::EvenOdd, rings)])),
        );
    }
    // An object of open lines only has nothing to fill.
    out.retain(|f| !f.mesh.vertices.is_empty());
    out
}

/// The fill of `paths`, in mat mm, in the colour `rgb`.
fn fill(rgb: [u8; 3], paths: &[(FillRule, Vec<Vec<kurbo::Point>>)]) -> MaterialFill {
    let mesh = canvas::mm_fill_mesh(paths);
    MaterialFill {
        rgb,
        alpha: 1.0,
        bounds: canvas::mesh_bounds(&mesh),
        mesh: Arc::new(mesh),
        place: kurbo::Affine::IDENTITY,
    }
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
        thumb: Thumb,
        why: &'static str,
        label: Option<String>,
    },
}

/// What the row `row` shows for step `only`. `mat` is the cut log's mat
/// name of a logged row.
fn shown_of(row: &JobRow, only: Option<usize>, mat: Option<String>) -> Shown {
    match &row.source {
        Source::Live(frozen) => match no_plan_reason(frozen, only) {
            None => Shown::Plan {
                frozen: Arc::clone(frozen),
                only,
                label: label(frozen, &row.machine),
            },
            Some(why) => Shown::Picture {
                key: row.key.clone(),
                thumb: Thumb::Png(Arc::clone(&frozen.thumbnail)),
                why,
                label: Some(label(frozen, &row.machine)),
            },
        },
        Source::Logged => {
            // A job of this run without a frozen job is still prepared.
            let why = match &row.key {
                RowKey::Job(_) => NO_PLAN_YET,
                RowKey::Entry(_) => NO_PLAN_LOGGED,
            };
            Shown::Picture {
                key: row.key.clone(),
                thumb: row.thumb.clone(),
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
    // The cut log's mat of a logged row, read in a short lock.
    let mat = match row.map(|r| (&r.source, &r.key)) {
        Some((Source::Logged, RowKey::Entry(e))) => {
            let log = lock(&app.session).cut_log();
            log.get(e).map(|e| e.mat.clone())
        }
        _ => None,
    };
    let shown = match (row, &picked) {
        (Some(row), Some(p)) => shown_of(row, p.step, mat),
        _ => Shown::Nothing,
    };
    let dark = ui.visuals().dark_mode;
    let mat_rgb = match &shown {
        Shown::Plan { frozen, .. } => frozen
            .profile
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
                    &frozen,
                    only,
                    &label,
                    mat_rgb.unwrap_or([0xFF; 3]),
                    run.as_ref().map(|r| (r, t_mm)),
                    &t,
                );
            }
            Shown::Picture {
                key,
                thumb,
                why,
                label,
            } => {
                st.fit_for = picked.clone();
                picture_view(ui, st, key, &thumb, why, label, &t);
            }
        });
    app.ui.jobs.preview.rect = Some(out.response.rect);
}

/// The frozen job's media, fills, toolpaths, label and arrows, panned and
/// zoomed like the Prepare canvas; fitted again when the pick changes.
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
    frozen: &Arc<FrozenJob>,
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
        st.fills = Some((Arc::clone(frozen), only, material_fills(frozen, only)));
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
    for (i, fs) in steps.iter().enumerate() {
        if only.is_some_and(|o| o != i) {
            continue;
        }
        let Some(result) = &fs.result else {
            continue;
        };
        let ink = canvas::step_rgb(t, fs.step.colour.0, mat_rgb);
        cut::draw_toolpaths(
            &painter,
            &view,
            rect,
            result,
            result.plan.toolpaths.len(),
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
    thumb: &Thumb,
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
        // Read and decoded once per row, never per frame.
        let bytes = match thumb {
            Thumb::None => None,
            Thumb::Png(b) => Some(b.as_ref().clone()),
            Thumb::File(p) => std::fs::read(p).ok(),
        };
        let tex = bytes
            .filter(|b| !b.is_empty())
            .and_then(|b| super::decode_picture(ui.ctx(), &b, name, PICTURE_PX));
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
