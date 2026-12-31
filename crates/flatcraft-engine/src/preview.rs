//! Preview images of the active document, drawn with tiny-skia.
//!
//! Canvas view: the media, the cutting area and what is cut of the objects
//! (their cut geometry, so a stroke shows the outline the knife cuts) in
//! their colours.
//! Path view: the media and cutting area, then the toolpaths in cut order
//! (each with its number), travel moves dotted and a dot on every start point;
//! the 0,0 where the first travel move starts is marked and labelled H (home).
//! Order numbers come from a tiny built-in 3x5 digit font, because the engine
//! has no text rendering library. Direction arrows are not drawn.
//! Simulation view: the head's path in grey, the blade tip coloured by its
//! deviation (green within `END_TO_END_LIMIT_MM`, amber within twice that,
//! red beyond), blade-down waste moves dashed in slate blue and the worst spots that miss
//! the limit ringed.
//! In firmware mode nothing is simulated, so it shows the commanded path.

use kurbo::{BezPath, PathEl, Point, Rect};
use serde::Deserialize;
use tiny_skia::{
    Color, FillRule, LineCap, LineJoin, Paint, PathBuilder, Pixmap, Stroke, StrokeDash, Transform,
};

use crate::reach::{self, Unreached};
use crate::session::{CommandError, Session};
use crate::start::Start;

/// Smallest and largest image side, px.
pub const MIN_PX: u32 = 64;
pub const MAX_PX: u32 = 4096;

/// What a preview shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum PreviewKind {
    /// The physical mat, cutting area and the objects in their colours.
    Canvas,
    /// The toolpaths in cut order with travel moves and start points.
    Path,
    /// The simulated blade tip coloured by deviation (`job.simulate`).
    Simulation,
}

/// What [`draw`] puts on the mat.
enum View<'a> {
    /// The objects, by their cut geometry.
    Canvas(&'a crate::cutgeom::CutGeometry),
    Path(&'a crate::job::JobResult),
    Simulation(&'a crate::simulate::SimRun),
}

fn color(r: u8, g: u8, b: u8) -> Color {
    Color::from_rgba8(r, g, b, 255)
}

fn paint(c: Color) -> Paint<'static> {
    let mut p = Paint::default();
    p.set_color(c);
    p.anti_alias = true;
    p
}

/// A kurbo path as a tiny-skia path. `None` if it has no usable geometry.
fn to_skia(path: &BezPath) -> Option<tiny_skia::Path> {
    let mut pb = PathBuilder::new();
    let f = |p: Point| (p.x as f32, p.y as f32);
    for el in path.elements() {
        match *el {
            PathEl::MoveTo(p) => {
                let (x, y) = f(p);
                pb.move_to(x, y);
            }
            PathEl::LineTo(p) => {
                let (x, y) = f(p);
                pb.line_to(x, y);
            }
            PathEl::QuadTo(a, b) => {
                let (ax, ay) = f(a);
                let (bx, by) = f(b);
                pb.quad_to(ax, ay, bx, by);
            }
            PathEl::CurveTo(a, b, c) => {
                let (ax, ay) = f(a);
                let (bx, by) = f(b);
                let (cx, cy) = f(c);
                pb.cubic_to(ax, ay, bx, by, cx, cy);
            }
            PathEl::ClosePath => pb.close(),
        }
    }
    pb.finish()
}

fn polyline(points: &[Point], closed: bool) -> Option<tiny_skia::Path> {
    let mut pb = PathBuilder::new();
    let (first, rest) = points.split_first()?;
    pb.move_to(first.x as f32, first.y as f32);
    for p in rest {
        pb.line_to(p.x as f32, p.y as f32);
    }
    if closed {
        pb.close();
    }
    pb.finish()
}

fn rect_path(r: Rect) -> Option<tiny_skia::Path> {
    tiny_skia::Rect::from_ltrb(r.x0 as f32, r.y0 as f32, r.x1 as f32, r.y1 as f32)
        .map(PathBuilder::from_rect)
}

/// 3x5 digit shapes, one row per `u8` (bit 2 is the left column).
const DIGITS: [[u8; 5]; 10] = [
    [0b111, 0b101, 0b101, 0b101, 0b111],
    [0b010, 0b110, 0b010, 0b010, 0b111],
    [0b111, 0b001, 0b111, 0b100, 0b111],
    [0b111, 0b001, 0b111, 0b001, 0b111],
    [0b101, 0b101, 0b111, 0b001, 0b001],
    [0b111, 0b100, 0b111, 0b001, 0b111],
    [0b111, 0b100, 0b111, 0b101, 0b111],
    [0b111, 0b001, 0b001, 0b001, 0b001],
    [0b111, 0b101, 0b111, 0b101, 0b111],
    [0b111, 0b101, 0b111, 0b001, 0b111],
];

/// The letter H (home), in the same 3x5 grid as the digits.
const HOME: [u8; 5] = [0b101, 0b101, 0b111, 0b101, 0b101];

/// Draws `n` with its top-left corner at pixel (x, y); `cell` px per dot.
fn draw_number(pm: &mut Pixmap, n: usize, x: f32, y: f32, cell: f32, p: &Paint) {
    draw_text(pm, &n.to_string(), x, y, cell, p);
}

/// Draws digits and `H` with the top-left corner at pixel (x, y).
fn draw_text(pm: &mut Pixmap, text: &str, x: f32, y: f32, cell: f32, p: &Paint) {
    for (k, ch) in text.chars().enumerate() {
        let glyph = match ch {
            'H' => &HOME,
            _ => &DIGITS[ch.to_digit(10).unwrap_or(0) as usize],
        };
        let ox = x + k as f32 * 4.0 * cell;
        for (row, bits) in glyph.iter().enumerate() {
            for col in 0..3 {
                if bits & (0b100 >> col) != 0
                    && let Some(r) = tiny_skia::Rect::from_xywh(
                        ox + col as f32 * cell,
                        y + row as f32 * cell,
                        cell,
                        cell,
                    )
                {
                    pm.fill_rect(r, p, Transform::identity(), None);
                }
            }
        }
    }
}

fn dot(pm: &mut Pixmap, x: f32, y: f32, r: f32, p: &Paint) {
    if let Some(path) = PathBuilder::from_circle(x, y, r) {
        pm.fill_path(&path, p, FillRule::Winding, Transform::identity(), None);
    }
}

/// The colour of the grid and the cutting area edge on a mat of colour
/// `mat`: the canvas's contrast colour.
fn line_colour(mat: [u8; 3]) -> [u8; 3] {
    flatcraft_core::colour::contrast_colour(mat)
}

/// The colour of the order numbers and the H at the origin: the mat's
/// contrast colour, so they read on dark mats too.
fn label_colour(mat: [u8; 3]) -> [u8; 3] {
    flatcraft_core::colour::contrast_colour(mat)
}

fn failed(what: &str) -> CommandError {
    CommandError::Failed(format!("cannot draw the preview: {what}"))
}

/// Renders the active document as a PNG whose larger side is `max_px`.
pub fn render_png(s: &Session, kind: PreviewKind, max_px: u32) -> Result<Vec<u8>, CommandError> {
    if !(MIN_PX..=MAX_PX).contains(&max_px) {
        return Err(CommandError::InvalidParams(format!(
            "max_px must be between {MIN_PX} and {MAX_PX}, not {max_px}"
        )));
    }
    let doc = &s.doc().document;
    let plotter = s.plan_plotter()?;
    match kind {
        PreviewKind::Canvas => {
            let cut = s.cut_geometry()?;
            draw(
                &plotter,
                doc,
                View::Canvas(&cut),
                max_px,
                s.prefs.mat_color_light,
            )
        }
        PreviewKind::Path => {
            // The plan of the whole document is drawn as Layout has it, never
            // mirrored.
            let facts = crate::mirror::MirrorFacts::default();
            let input = crate::job::JobInput::of(s)?;
            let place = crate::start::cut_place(
                doc,
                &facts,
                &s.placing_plotter()?,
                input.knife(),
                s.prefs.roll_start_gap(),
            );
            let job = crate::job::build_input(&input.placed(&place))?;
            draw(
                &plotter,
                doc,
                View::Path(&job),
                max_px,
                s.prefs.mat_color_light,
            )
        }
        PreviewKind::Simulation => {
            let run = crate::simulate::current_unstored(s)?;
            draw(
                &plotter,
                doc,
                View::Simulation(&run),
                max_px,
                s.prefs.mat_color_light,
            )
        }
    }
}

/// Renders `doc` on its mat, the canvas view (objects in their colours),
/// as a PNG whose larger side is `max_px`. It needs no session, so a
/// window can draw a document it copied out of the session, or one it
/// loaded from a file, without holding the session lock.
pub fn render_document_png(
    plotter: &flatcraft_device::PlotterProfile,
    doc: &flatcraft_core::document::Document,
    max_px: u32,
    mat_light: [u8; 3],
) -> Result<Vec<u8>, CommandError> {
    render_document_png_seeded(plotter, doc, None, max_px, mat_light)
}

/// [`render_document_png`] with cut geometry to start from (the
/// document's cached one, see `DocState::cached_cut_geometry`): only the
/// objects it does not fit are cut again. The objects are drawn as the
/// canvas preview draws them, by what is cut of them.
pub fn render_document_png_seeded(
    plotter: &flatcraft_device::PlotterProfile,
    doc: &flatcraft_core::document::Document,
    seed: Option<&std::sync::Arc<crate::cutgeom::CutGeometry>>,
    max_px: u32,
    mat_light: [u8; 3],
) -> Result<Vec<u8>, CommandError> {
    check_px(max_px)?;
    let cut = document_cut_geometry(plotter, doc, seed);
    draw(plotter, doc, View::Canvas(&cut), max_px, mat_light)
}

/// [`render_document_png`] with the cut geometry `cut` of `doc` (see
/// [`document_cut_geometry`]).
pub fn render_document_png_cut(
    plotter: &flatcraft_device::PlotterProfile,
    doc: &flatcraft_core::document::Document,
    cut: &crate::cutgeom::CutGeometry,
    max_px: u32,
    mat_light: [u8; 3],
) -> Result<Vec<u8>, CommandError> {
    check_px(max_px)?;
    draw(plotter, doc, View::Canvas(cut), max_px, mat_light)
}

/// The larger side of the picture whose lines [`render_job_png`] draws as
/// wide as [`render_document_png_cut`]: a larger one has wider lines.
const JOB_LINES_PX: u32 = 320;

/// The picture of a job: [`render_document_png_cut`] with lines that keep
/// their share of the picture. It is made large to be seen in a large
/// window, and drawn small in a list: lines of a fixed width would be
/// hair-thin in one and gone in the other. The grid stays thin, so the
/// design stands out. With `start` the job is drawn where it starts at the
/// origin, on the roll it uses.
pub fn render_job_png(
    plotter: &flatcraft_device::PlotterProfile,
    doc: &flatcraft_core::document::Document,
    cut: &crate::cutgeom::CutGeometry,
    max_px: u32,
    mat_light: [u8; 3],
    start: Option<&Start>,
) -> Result<Vec<u8>, CommandError> {
    check_px(max_px)?;
    let thicker = f64::from(max_px) / f64::from(JOB_LINES_PX);
    let mut lines = None;
    let png = draw_lines(
        plotter,
        doc,
        View::Canvas(cut),
        max_px,
        mat_light,
        start,
        (thicker as f32, &mut lines),
    )?;
    // Where they are on it, for who shows only that part.
    Ok(match lines {
        Some(lines) => crate::job_picture::with_lines(png, lines),
        None => png,
    })
}

/// The cut geometry of `doc`'s objects for `plotter`, with the same
/// tolerance and narrowest feature as a job input
/// (`JobInput::tolerance_mm`, `JobInput::min_width_mm`), from `seed`
/// where it still fits.
pub fn document_cut_geometry(
    plotter: &flatcraft_device::PlotterProfile,
    doc: &flatcraft_core::document::Document,
    seed: Option<&std::sync::Arc<crate::cutgeom::CutGeometry>>,
) -> std::sync::Arc<crate::cutgeom::CutGeometry> {
    crate::cutgeom::objects_cut_geometry(
        &crate::job::JobInput::objects_of(doc),
        plotter.flatten_tolerance_mm,
        crate::report::min_width_mm(plotter.limit_offset_mm()),
        seed,
    )
}

fn check_px(max_px: u32) -> Result<(), CommandError> {
    if !(MIN_PX..=MAX_PX).contains(&max_px) {
        return Err(CommandError::InvalidParams(format!(
            "max_px must be between {MIN_PX} and {MAX_PX}, not {max_px}"
        )));
    }
    Ok(())
}

/// What a picture shows beside a roll, where a design may lie too.
const BESIDE_THE_ROLL: [u8; 3] = [0xd8, 0xdc, 0xe2];

/// The media as the image shows it: a roll cut to the used length of the
/// design (see [`crate::roll`]) and to the job's width, a mat as it is.
fn shown_media(
    plotter: &flatcraft_device::PlotterProfile,
    doc: &flatcraft_core::document::Document,
    media: &flatcraft_device::Media,
) -> flatcraft_device::Media {
    if !media.is_roll() {
        return media.clone();
    }
    let Some(limit) = plotter.cutting_area_for(&media.id, doc.job.roll_width_mm) else {
        return media.clone();
    };
    let bottom = crate::roll::document_bottom(doc, crate::commands::knife_of_plotter(plotter));
    let reach = crate::roll::weed_reach(&doc.job);
    // The same roll a mirroring plotter mirrors across (`roll::cut_media`).
    crate::roll::job_media(
        media,
        crate::roll::used_area(limit, bottom.map(|b| b + reach)),
    )
}

/// The cutting area as the image shows it: on a roll the used part.
fn shown_area(media: &flatcraft_device::Media, area: kurbo::Rect) -> kurbo::Rect {
    if media.is_roll() {
        kurbo::Rect::new(
            area.x0,
            area.y0,
            area.x1.min(media.grid.width_mm),
            area.y1.min(media.grid.height_mm - area.y0),
        )
    } else {
        area
    }
}

/// The canvas, path or simulation view of `doc`. The canvas view shows
/// what Layout does, the others the cut where it lies on the roll.
fn draw(
    plotter: &flatcraft_device::PlotterProfile,
    doc: &flatcraft_core::document::Document,
    view: View<'_>,
    max_px: u32,
    mat_light: [u8; 3],
) -> Result<Vec<u8>, CommandError> {
    let start = match &view {
        View::Canvas(_) => None,
        View::Path(job) => job.start,
        View::Simulation(run) => run.job.start,
    };
    let lines = (1.0, &mut None);
    draw_lines(plotter, doc, view, max_px, mat_light, start.as_ref(), lines)
}

/// From where to where the cuts of `view` go across the roll.
fn across(
    view: &View<'_>,
    doc: &flatcraft_core::document::Document,
    start: Option<&Start>,
) -> Option<(f64, f64)> {
    let plan = match view {
        View::Canvas(cut) => {
            let by = start.map_or(0.0, |s| s.by.x);
            let shown = doc.objects.iter().filter(|o| o.visible);
            return shown
                .flat_map(|o| cut.pieces(o.id))
                .map(|p| kurbo::Shape::bounding_box(&p.path))
                .reduce(|a, b| a.union(b))
                .map(|b| (b.x0 + by, b.x1 + by));
        }
        View::Path(job) => &job.plan,
        View::Simulation(run) => &run.job.plan,
    };
    crate::jobs::state::Bounds::of_plan(plan).map(|b| (b.x0, b.x1))
}

/// [`draw`] with the lines of the objects `thicker` times as wide. Says in
/// `lines` where the lines of the objects that are cut lie on the picture;
/// `None` when nothing is cut. With `start` the media is the roll a job
/// uses that starts at the origin, and the objects are moved onto it.
fn draw_lines(
    plotter: &flatcraft_device::PlotterProfile,
    doc: &flatcraft_core::document::Document,
    view: View<'_>,
    max_px: u32,
    mat_light: [u8; 3],
    start: Option<&Start>,
    (thicker, lines): (f32, &mut Option<crate::job_picture::PixelBox>),
) -> Result<Vec<u8>, CommandError> {
    let (media, _) = crate::commands::effective_media(plotter, &doc.job)?;
    let limit = plotter.cutting_area_for(&media.id, doc.job.roll_width_mm);
    let start = start.filter(|_| media.is_roll());
    let on_plotter = media;
    let media = &match (start, limit) {
        (Some(start), Some(l)) => crate::roll::moved_media(media, l.x0 + l.x1, start),
        _ => shown_media(plotter, doc, media),
    };
    // An image has no theme: a mat without a colour of its own takes the
    // light theme's default from the preferences.
    let mat_colour = media.color_or(mat_light);
    let area = limit
        .map(|a| start.map_or_else(|| shown_area(media, a), |m| m.area))
        .ok_or_else(|| failed("no cutting area"))?;

    // App coordinates start at the grid's 0,0, which lies at the grid origin on the mat.
    let sheet = kurbo::Rect::from_origin_size(
        (-media.grid.origin_x_mm, -media.grid.origin_y_mm),
        (media.width_mm, media.height_mm),
    );
    // Where it was measured the media lies as in the app.
    let unreached = match limit.filter(|_| media.is_roll()) {
        Some(l) => {
            let (width, length) = (l.x0 + l.x1, media.grid.height_mm);
            let long = |r: Rect| Rect::new(r.x0, sheet.y0, r.x1, sheet.y1);
            reach::on_roll(plotter, on_plotter, width, length).map(|u| Unreached {
                body: long(u.body),
                reached: long(u.reached),
            })
        }
        None => reach::on_mat(on_plotter),
    };
    let sheet = unreached.map_or(sheet, |u| u.body);
    // Where only the size counts, a design may lie beside the roll.
    let frame = match &view {
        View::Canvas(cut)
            if start.is_none() && crate::start::only_size_counts(plotter, &doc.job) =>
        {
            let shown = doc.objects.iter().filter(|o| o.visible);
            let pieces = shown.flat_map(|o| cut.pieces(o.id));
            pieces
                .map(|p| kurbo::Shape::bounding_box(&p.path))
                .fold(sheet, |all, b| all.union(b))
        }
        _ => sheet,
    };
    // A cut may go past the edge of a roll.
    let frame = match across(&view, doc, start) {
        Some((x0, x1)) if unreached.is_some() && media.is_roll() => {
            frame.union(Rect::new(x0, sheet.y0, x1, sheet.y1))
        }
        _ => frame,
    };

    // The larger side is exactly max_px.
    let scale = f64::from(max_px) / frame.width().max(frame.height());
    let side = |mm: f64| ((mm * scale).round() as u32).clamp(1, max_px);
    let (w, h) = if frame.width() >= frame.height() {
        (max_px, side(frame.height()))
    } else {
        (side(frame.width()), max_px)
    };
    let mut pm = Pixmap::new(w, h).ok_or_else(|| failed("the image is too large"))?;
    let sc = scale as f32;
    let (ox, oy) = (-frame.x0 as f32, -frame.y0 as f32);
    let mat = Transform::from_scale(sc, sc).pre_translate(ox, oy);
    let px = |n: f32| f64::from(n / sc); // pixel length in mm

    // The mat margin in a darker shade of the mat colour, the cutting area in
    // the mat colour itself, the printed grid in a contrast colour on top.
    let [mr, mg, mb] = flatcraft_core::colour::margin_colour(mat_colour);
    if frame == sheet {
        pm.fill(color(mr, mg, mb));
    } else {
        let [r, g, b] = BESIDE_THE_ROLL;
        pm.fill(color(r, g, b));
        if let Some(p) = rect_path(sheet) {
            pm.fill_path(&p, &paint(color(mr, mg, mb)), FillRule::Winding, mat, None);
        }
    }
    let [r, g, b] = mat_colour;
    // The material ends at its edge, also where the area goes on.
    let on_sheet = unreached.map_or(area, |_| area.intersect(sheet));
    match rect_path(on_sheet) {
        Some(p) => pm.fill_path(&p, &paint(color(r, g, b)), FillRule::Winding, mat, None),
        None => pm.fill(color(r, g, b)),
    }
    let [lr, lg, lb] = line_colour(mat_colour);
    let mut grid_lines = PathBuilder::new();
    // Only on the material: a mirrored roll begins further right.
    let (gx, gw) = unreached.map_or((0.0, media.grid.width_mm), |_| {
        (sheet.x0.max(0.0), media.grid.width_mm.min(sheet.x1))
    });
    let (gx, gw) = (gx as f32, gw as f32);
    let gh = media.grid.height_mm as f32;
    let mut at = 0.0f32;
    while at <= gw {
        if at >= gx {
            grid_lines.move_to(at, 0.0);
            grid_lines.line_to(at, gh);
        }
        at += 10.0;
    }
    at = 0.0;
    while at <= gh {
        grid_lines.move_to(gx, at);
        grid_lines.line_to(gw, at);
        at += 10.0;
    }
    if let Some(p) = grid_lines.finish() {
        let stroke = Stroke {
            width: px(1.0) as f32,
            ..Stroke::default()
        };
        let faint = paint(Color::from_rgba8(
            lr,
            lg,
            lb,
            flatcraft_core::colour::GRID_ALPHA,
        ));
        pm.stroke_path(&p, &faint, &stroke, mat, None);
    }
    if let Some(u) = &unreached {
        let mut lines = PathBuilder::new();
        let gap = px(reach::HATCH_PX as f32 * thicker);
        for strip in u.strips() {
            for [a, b] in reach::hatch(strip, Point::ZERO, gap) {
                lines.move_to(a.x as f32, a.y as f32);
                lines.line_to(b.x as f32, b.y as f32);
            }
        }
        if let Some(p) = lines.finish() {
            let stroke = Stroke {
                width: px(thicker) as f32,
                ..Stroke::default()
            };
            let ink = paint(Color::from_rgba8(lr, lg, lb, reach::HATCH_ALPHA));
            pm.stroke_path(&p, &ink, &stroke, mat, None);
        }
    }
    if let Some(p) = rect_path(on_sheet) {
        let stroke = Stroke {
            width: px(1.0) as f32,
            ..Stroke::default()
        };
        let edge = paint(Color::from_rgba8(lr, lg, lb, 160));
        pm.stroke_path(&p, &edge, &stroke, mat, None);
    }

    match view {
        View::Canvas(cut) => {
            let by = start.map_or(kurbo::Vec2::ZERO, |m| m.by);
            let placed = mat.pre_translate(by.x as f32, by.y as f32);
            let left = crate::offset::links::left_out(doc);
            for o in doc.objects.iter().filter(|o| o.visible) {
                // What is cut of the object, in the colour of the source
                // path each piece came from.
                let shapes = cut.pieces(o.id).iter().map(|piece| {
                    let colour = piece
                        .source
                        .and_then(|i| o.geometry.get(i))
                        .and_then(|p| p.color)
                        .or_else(|| o.geometry.iter().find_map(|p| p.color));
                    (&piece.path, colour)
                });
                for (path, colour) in shapes {
                    let c = colour.unwrap_or([0x22, 0x26, 0x2e]);
                    if let Some(p) = to_skia(path) {
                        // An object that is not cut (skipped, greyed by
                        // its outline, or not fitting its Auto-arrange
                        // group) is dimmed and dashed, as in the app.
                        let (alpha, dash) = if crate::offset::links::is_cut(o, &left) {
                            (255, None)
                        } else {
                            (
                                155,
                                StrokeDash::new(
                                    vec![px(5.0 * thicker) as f32, px(4.0 * thicker) as f32],
                                    0.0,
                                ),
                            )
                        };
                        let stroke = Stroke {
                            width: px(1.5 * thicker) as f32,
                            line_join: LineJoin::Round,
                            line_cap: LineCap::Round,
                            dash,
                            ..Stroke::default()
                        };
                        if alpha == 255 {
                            let half = px(0.75 * thicker);
                            let on = |mm: f64, at: f32, side: u32| {
                                let on = (mm + f64::from(at)) * f64::from(sc);
                                on.clamp(0.0, f64::from(side))
                            };
                            let r = (kurbo::Shape::bounding_box(path) + by).inflate(half, half);
                            let now = [
                                on(r.x0, ox, w).floor() as u32,
                                on(r.y0, oy, h).floor() as u32,
                                on(r.x1, ox, w).ceil() as u32,
                                on(r.y1, oy, h).ceil() as u32,
                            ];
                            // One outside the picture has no line on it.
                            if now[0] < now[2] && now[1] < now[3] {
                                let b = lines.get_or_insert(now);
                                *b = [
                                    b[0].min(now[0]),
                                    b[1].min(now[1]),
                                    b[2].max(now[2]),
                                    b[3].max(now[3]),
                                ];
                            }
                        }
                        let ink = paint(Color::from_rgba8(c[0], c[1], c[2], alpha));
                        pm.stroke_path(&p, &ink, &stroke, placed, None);
                    }
                }
            }
        }
        View::Simulation(run) => {
            let canvas = Canvas {
                pm: &mut pm,
                mat,
                px_mm: px(1.0) as f32,
                line: [lr, lg, lb],
                mat_colour,
            };
            draw_simulation(canvas, run);
        }
        View::Path(result) => {
            // The lines as the window draws them (`plan_look`).
            let look = |l| picture_stroke(plan_look(l), mat_colour, px);
            let (cut, cut_stroke) = look(PlanLine::Cut);
            let (weed, weed_stroke) = look(PlanLine::Weed);
            let (travel, travel_stroke) = look(PlanLine::Travel);
            let start = paint(color(0xd6, 0x28, 0x28));
            let [tr, tg, tb] = label_colour(mat_colour);
            let label = paint(color(tr, tg, tb));
            let cell = (max_px as f32 / 512.0).round().max(1.0);
            // The plan's travel starts at the device home (the media corner).
            let home = result.plan.home;
            let mut at = home;
            // Mark the home and label it H: the first dotted travel line
            // leaves from here. Below and right of the point, moved inside
            // the image when the home lies on its right or bottom edge.
            let mark = 6.0 * cell;
            let hx = ((home.x as f32 + ox) * sc).clamp(0.0, (w as f32 - mark).max(0.0));
            let hy = ((home.y as f32 + oy) * sc).clamp(0.0, (h as f32 - mark).max(0.0));
            if let Some(r) = tiny_skia::Rect::from_xywh(hx, hy, 2.0 * cell, 2.0 * cell) {
                pm.fill_rect(r, &travel, Transform::identity(), None);
            }
            draw_text(&mut pm, "H", hx + 3.0 * cell, hy + 3.0 * cell, cell, &label);
            for (i, t) in result.plan.toolpaths.iter().enumerate() {
                let Some(first) = t.points.first() else {
                    continue;
                };
                if let Some(p) = polyline(&[at, *first], false) {
                    pm.stroke_path(&p, &travel, &travel_stroke, mat, None);
                }
                if let Some(p) = polyline(&t.points, t.closed) {
                    // Weed paths are dashed: they read apart from the
                    // design (solid) and the travel (dotted, faint).
                    let (ink, stroke) = match plan_line(t.kind) {
                        PlanLine::Weed => (&weed, &weed_stroke),
                        _ => (&cut, &cut_stroke),
                    };
                    pm.stroke_path(&p, ink, stroke, mat, None);
                }
                at = *t.points.last().unwrap_or(first);
                let (sx, sy) = ((first.x as f32 + ox) * sc, (first.y as f32 + oy) * sc);
                dot(&mut pm, sx, sy, 2.5 * cell, &start);
                draw_number(
                    &mut pm,
                    i + 1,
                    sx + 3.5 * cell,
                    sy - 2.5 * cell,
                    cell,
                    &label,
                );
            }
        }
    }
    pm.encode_png().map_err(|e| failed(&e.to_string()))
}

/// A line of a cut plan: a cut, a weed cut or the travel between them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlanLine {
    Cut,
    Weed,
    Travel,
}

/// The colour a plan line takes. Each renderer turns it into a colour of
/// its own: the window from its theme, a picture from the light theme.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlanInk {
    /// The cut magenta of the mat (`colour::cut_colour`).
    Cut,
    /// The weed blue of the mat (`colour::weed_colour`).
    Weed,
    /// The mat's contrast colour (`colour::contrast_colour`).
    Contrast,
}

/// How a line is drawn along its length.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum LinePattern {
    Solid,
    /// Dashes and gaps of these lengths.
    Dashed {
        dash: f32,
        gap: f32,
    },
    /// Dots of this radius, this far apart.
    Dotted {
        spacing: f32,
        radius: f32,
    },
}

/// How a plan line is drawn: the same in the window (points) and in a
/// picture (pixels), so the cut plan reads alike in both.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlanLook {
    pub ink: PlanInk,
    /// Its opacity, 0 to 1.
    pub alpha: f32,
    pub width: f32,
    pub pattern: LinePattern,
}

/// The one style table of plan lines: cuts solid, weed cuts dashed, so
/// they read apart from the design, and travel dotted and faint.
pub const fn plan_look(line: PlanLine) -> PlanLook {
    match line {
        // Cuts are heavier than the travel, so the two differ by weight
        // as well as by colour and pattern.
        PlanLine::Cut => PlanLook {
            ink: PlanInk::Cut,
            alpha: 1.0,
            width: 2.0,
            pattern: LinePattern::Solid,
        },
        PlanLine::Weed => PlanLook {
            ink: PlanInk::Weed,
            alpha: 1.0,
            width: 1.5,
            pattern: LinePattern::Dashed {
                dash: 6.0,
                gap: 4.0,
            },
        },
        PlanLine::Travel => PlanLook {
            ink: PlanInk::Contrast,
            alpha: 0.45,
            width: 1.4,
            pattern: LinePattern::Dotted {
                spacing: 5.0,
                radius: 0.7,
            },
        },
    }
}

/// The plan line of a toolpath.
pub fn plan_line(kind: flatcraft_path::ToolpathKind) -> PlanLine {
    match kind {
        flatcraft_path::ToolpathKind::Weed => PlanLine::Weed,
        _ => PlanLine::Cut,
    }
}

/// The colour of `ink` in a picture of a plan on a mat of `mat`: the
/// light theme's weed blue (a picture has no theme), or the dark one
/// when only that reads on the mat.
pub fn picture_ink(ink: PlanInk, mat: [u8; 3]) -> [u8; 3] {
    match ink {
        PlanInk::Cut => flatcraft_core::colour::cut_colour(mat),
        PlanInk::Weed => {
            flatcraft_core::colour::weed_colour(mat, flatcraft_core::colour::WEED_LIGHT)
        }
        PlanInk::Contrast => line_colour(mat),
    }
}

/// The paint and stroke of `look` in a picture, `px` mm per pixel.
fn picture_stroke(
    look: PlanLook,
    mat: [u8; 3],
    px: impl Fn(f32) -> f64,
) -> (Paint<'static>, Stroke) {
    let [r, g, b] = picture_ink(look.ink, mat);
    let a = (look.alpha * 255.0).round() as u8;
    let ink = paint(Color::from_rgba8(r, g, b, a));
    let mut stroke = Stroke {
        width: px(look.width) as f32,
        line_join: LineJoin::Round,
        ..Stroke::default()
    };
    match look.pattern {
        LinePattern::Solid => {}
        LinePattern::Dashed { dash, gap } => {
            stroke.dash = StrokeDash::new(vec![px(dash) as f32, px(gap) as f32], 0.0);
        }
        LinePattern::Dotted { spacing, radius } => {
            // A round cap on a dash of almost no length is a dot.
            let dot = px(0.01) as f32;
            stroke.width = px(2.0 * radius) as f32;
            stroke.line_cap = LineCap::Round;
            stroke.dash = StrokeDash::new(vec![dot, px(spacing) as f32 - dot], 0.0);
        }
    }
    (ink, stroke)
}

/// The pixmap and the scale a view draws with.
struct Canvas<'a> {
    pm: &'a mut Pixmap,
    /// Mat millimetres to pixels.
    mat: Transform,
    /// One pixel in mm.
    px_mm: f32,
    /// The mat's contrast colour.
    line: [u8; 3],
    /// The mat colour.
    mat_colour: [u8; 3],
}

/// The tip colour on `mat` of a sample with `deviation_mm`: green within
/// the end-to-end limit, amber within twice that, red beyond
/// ([`flatcraft_core::colour::deviation_colours`], 3:1 on the mat).
pub fn deviation_colour(mat: [u8; 3], deviation_mm: f32) -> [u8; 3] {
    let [green, amber, red] = flatcraft_core::colour::deviation_colours(mat);
    let d = f64::from(deviation_mm);
    let limit = flatcraft_sim::END_TO_END_LIMIT_MM;
    if d.is_nan() || d <= limit {
        green
    } else if d <= 2.0 * limit {
        amber
    } else {
        red
    }
}

/// The colour of the rings around the worst spots.
pub const RING: [u8; 3] = [0xc0, 0x1c, 0x8c];
/// The radius of a worst spot's ring, px, at every image size.
pub const RING_RADIUS_PX: f32 = 9.0;
/// The line width of a worst spot's ring, px.
pub const RING_WIDTH_PX: f32 = 2.5;

/// The line width of the commanded path in firmware mode, px: thicker
/// than the grid lines (1 px).
pub const COMMANDED_WIDTH_PX: f32 = 2.5;

/// The colour of blade-down waste moves (swivels, lead-ins, overshoots).
pub const WASTE_INK: [u8; 3] = [0x5a, 0x6b, 0x8c];

/// The colour of the head's path (the blade holder, which runs ahead of
/// the tip with host compensation) in the simulation preview and the
/// window's simulation view, and its opacity there.
pub const HEAD_INK: [u8; 3] = [0x8a, 0x8f, 0x98];
/// See [`HEAD_INK`].
pub const HEAD_ALPHA: u8 = 200;

/// How a stretch of tip moves is drawn.
#[derive(Clone, Copy, PartialEq)]
enum Ink {
    Tip([u8; 3]),
    Waste([u8; 3]),
}

/// The simulation view: the head (axis) path in grey, the tip coloured by
/// deviation, waste moves dashed, travel thin and dashed, and the worst
/// spots ringed. Firmware mode draws the commanded path only.
fn draw_simulation(c: Canvas<'_>, run: &crate::simulate::SimRun) {
    let Canvas {
        pm,
        mat,
        px_mm,
        line,
        mat_colour,
    } = c;
    let [lr, lg, lb] = line;
    let travel = paint(Color::from_rgba8(lr, lg, lb, 120));
    let travel_stroke = Stroke {
        width: px_mm,
        dash: StrokeDash::new(vec![5.0 * px_mm, 4.0 * px_mm], 0.0),
        ..Stroke::default()
    };
    let Some(result) = &run.result else {
        // Firmware mode: the commanded path, as the plotter gets it, in
        // an indigo that stands out from the mat and its grid, thicker
        // than the grid: nothing here is graded, so nothing may look like
        // the green, amber or red of a grade.
        let [ir, ig, ib] = flatcraft_core::colour::commanded_colour(mat_colour);
        let ink = paint(color(ir, ig, ib));
        let stroke = Stroke {
            width: COMMANDED_WIDTH_PX * px_mm,
            line_join: LineJoin::Round,
            ..Stroke::default()
        };
        let mut at = run.job.plan.home;
        for &i in &run.plan_index {
            for r in run.job.plan.toolpaths[i].runs() {
                let Some(&first) = r.points.first() else {
                    continue;
                };
                if let Some(p) = polyline(&[at, first], false) {
                    pm.stroke_path(&p, &travel, &travel_stroke, mat, None);
                }
                if let Some(p) = polyline(&r.points, false) {
                    pm.stroke_path(&p, &ink, &stroke, mat, None);
                }
                at = *r.points.last().unwrap_or(&first);
            }
        }
        return;
    };
    let samples = &run.display;
    // The head: every blade-down axis move, thin grey.
    let axis_paint = paint(Color::from_rgba8(
        HEAD_INK[0],
        HEAD_INK[1],
        HEAD_INK[2],
        HEAD_ALPHA,
    ));
    let axis_stroke = Stroke {
        width: px_mm,
        line_join: LineJoin::Round,
        ..Stroke::default()
    };
    let mut axis = PathBuilder::new();
    let mut up = PathBuilder::new();
    for w in samples.windows(2) {
        let (a, b) = (w[0], w[1]);
        let pb = if flatcraft_sim::is_cut_move(&a, &b) {
            &mut axis
        } else {
            &mut up
        };
        pb.move_to(a.axis.x as f32, a.axis.y as f32);
        pb.line_to(b.axis.x as f32, b.axis.y as f32);
    }
    if let Some(p) = up.finish() {
        pm.stroke_path(&p, &travel, &travel_stroke, mat, None);
    }
    if let Some(p) = axis.finish() {
        pm.stroke_path(&p, &axis_paint, &axis_stroke, mat, None);
    }
    // The tip: consecutive moves of one ink as one path.
    let tip_stroke = Stroke {
        width: 1.5 * px_mm,
        line_join: LineJoin::Round,
        line_cap: LineCap::Round,
        ..Stroke::default()
    };
    let waste_stroke = Stroke {
        dash: StrokeDash::new(vec![3.0 * px_mm, 3.0 * px_mm], 0.0),
        ..tip_stroke.clone()
    };
    let flush = |pm: &mut Pixmap, ink: Option<Ink>, pb: PathBuilder| {
        let (Some(ink), Some(p)) = (ink, pb.finish()) else {
            return;
        };
        match ink {
            Ink::Tip([r, g, b]) => {
                pm.stroke_path(&p, &paint(color(r, g, b)), &tip_stroke, mat, None)
            }
            Ink::Waste([r, g, b]) => {
                pm.stroke_path(&p, &paint(color(r, g, b)), &waste_stroke, mat, None)
            }
        }
    };
    let mut current: Option<Ink> = None;
    let mut pb = PathBuilder::new();
    for w in samples.windows(2) {
        let (a, b) = (w[0], w[1]);
        if !flatcraft_sim::is_cut_move(&a, &b) {
            continue;
        }
        // A waste move lies in waste on purpose, away from the line, so
        // its distance to the line says nothing: one plain colour. A waste
        // move into kept material is a worst spot and gets its ring.
        let ink = if b.waste {
            Ink::Waste(WASTE_INK)
        } else {
            Ink::Tip(deviation_colour(mat_colour, b.deviation_mm))
        };
        if current != Some(ink) {
            flush(pm, current, std::mem::take(&mut pb));
            current = Some(ink);
        }
        pb.move_to(a.tip.x as f32, a.tip.y as f32);
        pb.line_to(b.tip.x as f32, b.tip.y as f32);
    }
    flush(pm, current, pb);
    // The worst spots that are a problem: a ring each, the same number of
    // pixels at every image size, so it marks the place without hiding
    // it. A spot within the limit is only the least good of a good cut,
    // so it is not ringed.
    let ring = paint(color(RING[0], RING[1], RING[2]));
    let ring_stroke = Stroke {
        width: RING_WIDTH_PX * px_mm,
        ..Stroke::default()
    };
    let radius = RING_RADIUS_PX * px_mm;
    let limit = flatcraft_sim::END_TO_END_LIMIT_MM;
    for spot in result
        .metrics
        .worst_spots
        .iter()
        .filter(|x| x.kind != flatcraft_sim::SpotKind::Deviation || x.deviation_mm > limit)
    {
        if let Some(p) = PathBuilder::from_circle(spot.at.x as f32, spot.at.y as f32, radius) {
            pm.stroke_path(&p, &ring, &ring_stroke, mat, None);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The same WCAG rule as the canvas: a mid grey mat (#808080) reads
    /// better with dark lines, which a plain luminance > 128 got wrong.
    #[test]
    fn grid_lines_use_the_wcag_contrast_colour() {
        assert_eq!(line_colour([0x80, 0x80, 0x80]), [0x1B, 0x1E, 0x22]);
        assert_eq!(line_colour([0x20, 0x20, 0x20]), [0xF4, 0xF5, 0xF7]);
        assert_eq!(line_colour([0xF4, 0xF1, 0xEA]), [0x1B, 0x1E, 0x22]);
    }

    /// Cuts and travel differ by weight, not only by colour and pattern:
    /// a cut line is clearly heavier than the travel's dots.
    #[test]
    fn cut_lines_outweigh_the_travel() {
        let cut = plan_look(PlanLine::Cut);
        let travel = plan_look(PlanLine::Travel);
        let LinePattern::Dotted { radius, .. } = travel.pattern else {
            panic!("travel is dotted");
        };
        assert!(
            cut.width >= 1.4 * travel.width,
            "{} vs {}",
            cut.width,
            travel.width
        );
        assert!(cut.width >= 1.4 * 2.0 * radius);
        assert!(travel.alpha < cut.alpha);
    }

    /// The picture draws plan lines from the table the window draws them
    /// from (`plan_look`): weed cuts dashed by the table's dash and gap,
    /// travel dotted at its opacity, cuts solid.
    #[test]
    fn the_picture_draws_plan_lines_from_the_table() {
        let mat = [0xF4, 0xF1, 0xEA];
        let px = |n: f32| f64::from(n);
        let (_, cut) = picture_stroke(plan_look(PlanLine::Cut), mat, px);
        assert!(cut.dash.is_none());
        assert_eq!(cut.width, 2.0);
        let LinePattern::Dashed { dash, gap } = plan_look(PlanLine::Weed).pattern else {
            panic!("weed cuts are dashed");
        };
        let (weed_ink, weed) = picture_stroke(plan_look(PlanLine::Weed), mat, px);
        let want = StrokeDash::new(vec![dash, gap], 0.0).unwrap();
        assert_eq!(format!("{:?}", weed.dash), format!("{:?}", Some(want)));
        let [r, g, b] =
            flatcraft_core::colour::weed_colour(mat, flatcraft_core::colour::WEED_LIGHT);
        assert_eq!(weed_ink.shader, paint(color(r, g, b)).shader);
        let (travel_ink, travel) = picture_stroke(plan_look(PlanLine::Travel), mat, px);
        assert_eq!(travel.line_cap, LineCap::Round);
        assert!(travel.dash.is_some());
        let [r, g, b] = line_colour(mat);
        let a = (plan_look(PlanLine::Travel).alpha * 255.0).round() as u8;
        assert_eq!(
            travel_ink.shader,
            paint(Color::from_rgba8(r, g, b, a)).shader
        );
        assert_eq!(
            plan_line(flatcraft_path::ToolpathKind::Weed),
            PlanLine::Weed
        );
    }

    /// Numbers and the H must read on a dark mat too.
    #[test]
    fn path_labels_read_on_a_dark_mat() {
        let dark = [0x20, 0x22, 0x26];
        assert_eq!(label_colour(dark), [0xF4, 0xF5, 0xF7]);
        assert_eq!(label_colour([0xF4, 0xF1, 0xEA]), [0x1B, 0x1E, 0x22]);
    }
}
