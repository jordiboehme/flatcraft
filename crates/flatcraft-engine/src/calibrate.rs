//! The host blade offset calibration series (`tools.offset_series`): one
//! small test tile per offset, cut in a row, each tile host compensated
//! with its own offset. The person cuts the row and picks the tile that
//! came out best; the simulator ranks the tiles for a blade of the
//! profile's real offset (Plan decision R4: by `max_hausdorff_mm`, not by
//! the score, so there are no ties).
//!
//! Like `job.simulate`, a series takes three steps, so the session lock is
//! never held while the tiles are planned and simulated:
//!
//! 1. [`prepare`], under the lock: the parameters, the send gate, the host
//!    profile check and a snapshot of the document (its objects only say
//!    where the row may go) with the resolved profiles.
//! 2. [`compute`], without the lock: the tiles are planned, the series is
//!    emitted through [`job::emit_plan`] and every tile is simulated.
//! 3. [`finish`], under the lock again: the reply, and with `send` the job
//!    passes the refusals of every send at the click and is frozen
//!    ([`crate::jobs::send`]); the caller queues it off the lock.

use std::fmt::Write;
use std::sync::Arc;

use flatcraft_core::document::{CutOptions, KeepMode, ObjectId, WeedSettings};
use flatcraft_core::transform::Transform;
use flatcraft_device::{JobEnd, KnifeCompensation, TransportSpec};
use flatcraft_path::feed::BAND_MM;
use flatcraft_path::{
    Alignment, AppliedCompensation, Compensation, CutPlan, HostSettings, KeptMaterial, OtherStep,
    PipelineSettings, PlacedPath, Toolpath, plan,
};
use flatcraft_sim::{Grade, JobMetrics, SimSettings, measure_kept, simulate};
use kurbo::{Point, Rect, Vec2};
use serde_json::{Value, json};

use crate::cutgeom;
use crate::gate::{self, GateDecision};
use crate::job::{self, JobInput, JobObject, JobResult};
use crate::session::{CommandError, Origin, Session};
use crate::start::{Edge, Start};

/// Side of one test tile, mm.
pub const TILE_MM: f64 = 25.0;

/// Distance from one tile's left edge to the next one's, mm: 5 mm of
/// waste between neighbours.
pub const TILE_PITCH_MM: f64 = 30.0;

/// Fewest and most offsets of one series.
pub const MIN_TILES: usize = 2;
pub const MAX_TILES: usize = 7;

/// Smallest and largest offset a tile may test, mm.
pub const MIN_OFFSET_MM: f64 = 0.05;
pub const MAX_OFFSET_MM: f64 = 1.0;

/// How far the row keeps from every object of the document, mm: the
/// free-spot gap.
pub const GAP_MM: f64 = crate::troubleshoot::FREE_SPOT_GAP_MM;

/// The job name of a series sent to the plotter.
pub const SERIES_NAME: &str = "offset-series";

/// The refusal of a series sent to a simulator: the reply simulates every
/// tile already, and the simulator only plays the document's own job.
pub const SERIES_TO_SIMULATOR: &str = "The offset series cannot go to a simulator: its reply already simulates every tile and ranks them. Run it without send, or pick a real plotter to cut it.";

/// The refusal for a plotter profile without host compensation.
pub const NEEDS_HOST: &str =
    "The offset series needs host knife compensation in the plotter preset.";

/// The tile's star tips: apex angle (degrees), apex and leg length, mm in
/// the tile, y down. The apex points up.
const TIPS: [(u32, Point, f64); 2] = [
    (90, Point::new(18.5, 2.5), 6.5),
    (30, Point::new(7.0, 14.0), 9.0),
];

/// The tile's circles: centre and radius, mm in the tile.
const CIRCLES: [(Point, f64); 2] = [(Point::new(16.0, 18.0), 0.5), (Point::new(20.5, 18.0), 1.0)];

/// The tile's square: top-left corner and side, mm in the tile.
const SQUARE: (Point, f64) = (Point::new(2.0, 2.0), 10.0);

/// One test tile as SVG text, 25 x 25 mm: a 10 mm square, a 90 and a 30
/// degree star tip and circles of radius 0.5 and 1 mm. Everything stays at
/// least 1.5 mm inside the tile, so a lead-in of the largest offset never
/// reaches the next tile.
pub fn offset_tile_svg() -> String {
    let mut s = String::new();
    let _ = writeln!(
        s,
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="{TILE_MM}mm" height="{TILE_MM}mm" viewBox="0 0 {TILE_MM} {TILE_MM}" fill="none" stroke="#000000" stroke-width="0.1">"##
    );
    let (corner, side) = SQUARE;
    let _ = writeln!(
        s,
        r#"<g id="square-10"><rect x="{}" y="{}" width="{side}" height="{side}"/></g>"#,
        corner.x, corner.y
    );
    for (angle, apex, leg) in TIPS {
        let half = f64::from(angle).to_radians() / 2.0;
        let (dx, dy) = (leg * half.sin(), leg * half.cos());
        let _ = writeln!(
            s,
            r#"<g id="star-{angle}"><path d="M{:.6} {:.6} L{:.6} {:.6} L{:.6} {:.6} Z"/></g>"#,
            apex.x,
            apex.y,
            apex.x + dx,
            apex.y + dy,
            apex.x - dx,
            apex.y + dy
        );
    }
    let mut circles = String::new();
    for (c, r) in CIRCLES {
        let _ = write!(circles, r#"<circle cx="{}" cy="{}" r="{r}"/>"#, c.x, c.y);
    }
    let _ = writeln!(s, r#"<g id="circles">{circles}</g>"#);
    s.push_str("</svg>\n");
    s
}

/// The name of the tile for `offset_mm`, as the listing notes show it:
/// the offset rounded to a micrometre, without trailing zeros ("Offset
/// 0.3 mm", also for 0.1 + 0.2).
pub fn tile_name(offset_mm: f64) -> String {
    format!("Offset {} mm", offset_text(offset_mm))
}

/// `mm` rounded to three decimals, without trailing zeros.
fn offset_text(mm: f64) -> String {
    let text = format!("{mm:.3}");
    text.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// Checks the offsets of a series: 2 to 7 of them, each from 0.05 to
/// 1.0 mm.
pub fn check_offsets(offsets_mm: &[f64]) -> Result<(), CommandError> {
    if !(MIN_TILES..=MAX_TILES).contains(&offsets_mm.len()) {
        return Err(CommandError::InvalidParams(format!(
            "offsets_mm needs {MIN_TILES} to {MAX_TILES} offsets, not {}",
            offsets_mm.len()
        )));
    }
    if let Some(bad) = offsets_mm
        .iter()
        .find(|o| !(MIN_OFFSET_MM..=MAX_OFFSET_MM).contains(*o))
    {
        return Err(CommandError::InvalidParams(format!(
            "each offset must be from {MIN_OFFSET_MM} to {MAX_OFFSET_MM} mm, not {bad}"
        )));
    }
    Ok(())
}

/// Everything a series reads, taken under the session lock.
#[derive(Debug, Clone)]
pub struct SeriesInput {
    /// The document's objects (where the row may go), its job settings
    /// and the resolved profiles, with the cached cut geometry as a seed.
    pub input: JobInput,
    pub offsets_mm: Vec<f64>,
    /// What earlier cuts take on the sheet, for a search that keeps
    /// [`GAP_MM`].
    pub earlier: Vec<Rect>,
    /// Each ticked job whose place is not known
    /// ([`crate::earlier::around::Around::missing`]).
    pub missing: Vec<String>,
    /// Others do not count any more
    /// ([`crate::earlier::around::Around::moved`]).
    pub moved: bool,
}

/// Step 1, under the lock: checks the offsets, the send gate (with
/// `send`, before anything is built, as `job.send` does) and the host
/// profile, and takes the snapshot of the active document.
pub fn prepare(
    s: &Session,
    offsets_mm: &[f64],
    send: bool,
    origin: Origin,
) -> Result<SeriesInput, CommandError> {
    check_offsets(offsets_mm)?;
    let st = s.doc();
    let doc = &st.document;
    let to = s.destination(st.id())?;
    let machine = to.machine_id().cloned();
    let plotter = to.plotter;
    if send && plotter.transport == TransportSpec::Simulator {
        return Err(CommandError::Refused(SERIES_TO_SIMULATOR.into()));
    }
    if send
        && let GateDecision::Refuse(reason) =
            gate::check_send_now(origin, &plotter.transport, &s.config_dir, s.has_ui)
    {
        return Err(CommandError::Refused(reason));
    }
    if !matches!(plotter.knife_compensation, KnifeCompensation::Host { .. }) {
        return Err(CommandError::Refused(NEEDS_HOST.into()));
    }
    let material = s.resolve_material(doc.job.primary(), &plotter, machine.as_ref())?;
    // The tiles are simulated for the blade of the step.
    let blade = s.plotter_of_step(doc.job.primary(), &plotter, machine.as_ref());
    let input = JobInput::from_parts(doc, blade, &material)
        .with_seed(st.cached_cut_geometry())
        .with_offsets_of(&s.offsets_of_steps(doc, &plotter, machine.as_ref()));
    // The row lies beside the design where a cut puts it on the roll. It
    // is never mirrored, and neither is the design for it.
    let facts = crate::mirror::MirrorFacts::from_session(doc, s);
    let gap = s.prefs.roll_start_gap();
    let earlier = crate::earlier::around::Around::of(s, st).ready()?;
    let input = input.keeping_off(&earlier.no_go());
    let placing = s.plotter_of_job(doc, &plotter, machine.as_ref());
    let start = crate::start::cut_place(doc, &facts, &placing, input.knife(), gap).start;
    Ok(SeriesInput {
        input: match start {
            Some(start) => input.moved(&start),
            None => input,
        },
        offsets_mm: offsets_mm.to_vec(),
        earlier: earlier.of_step(doc.job.primary().id, GAP_MM),
        moved: earlier.moved,
        missing: earlier.missing,
    })
}

/// One planned tile.
#[derive(Debug, Clone)]
pub struct Tile {
    pub offset_mm: f64,
    /// The tile's object id in the series' listing notes.
    pub object: ObjectId,
    /// Where the tile lies on the mat (the whole 25 mm tile), mm.
    pub bounds_mm: Rect,
    /// The blade heading the tile's plan starts with: the previous tile's
    /// last heading.
    pub start_heading: Vec2,
    /// The tile's own plan, from the previous tile's end.
    pub plan: CutPlan,
}

/// A planned and emitted series.
#[derive(Debug, Clone)]
pub struct Series {
    /// The whole row as one job: its plan's compensation is
    /// [`AppliedCompensation::HostCalibration`].
    pub job: JobResult,
    pub tiles: Vec<Tile>,
}

/// The refusal when the row does not fit.
fn no_room(size: Vec2, at_origin: bool) -> CommandError {
    if at_origin {
        return CommandError::Refused(format!(
            "There is no free spot for the offset series: it needs a row of {} x {} with {} around it on the roll, beside your design. Use fewer offsets, or cut the series from a project of its own.",
            crate::report::mm(size.x),
            crate::report::mm(size.y),
            crate::report::mm(GAP_MM)
        ));
    }
    CommandError::Refused(format!(
        "There is no free spot for the offset series: it needs a row of {} x {} with {} around it inside the cutting area. Use fewer offsets, move your design aside or pick a larger mat.",
        crate::report::mm(size.x),
        crate::report::mm(size.y),
        crate::report::mm(GAP_MM)
    ))
}

/// Where the row of `size` goes: the first free spot of `area`, keeping
/// [`GAP_MM`] from every box of `taken`. With feed bands (no mat) the row
/// lies inside one band ([`flatcraft_path::feed::BAND_MM`]), so cutting
/// tile after tile never feeds the sheet back.
fn row_spot(area: Rect, taken: &[Rect], size: Vec2, banded: bool) -> Option<Point> {
    if !banded {
        return crate::placement::free_spot(area, taken, size, GAP_MM);
    }
    let first = (area.y0 / BAND_MM).floor().max(0.0) as usize;
    (first..)
        .map(|k| k as f64 * BAND_MM)
        .take_while(|y| *y < area.y1)
        .find_map(|y| {
            let band = Rect::new(area.x0, area.y0.max(y), area.x1, area.y1.min(y + BAND_MM));
            crate::placement::free_spot(band, taken, size, GAP_MM)
        })
}

/// Where the row of `size` goes on a roll whose job starts at the origin as
/// `start` says, and that start for the row and the design together. The
/// row takes the free spot nearest to the origin, so the design still fits
/// beside it afterwards.
fn spot_on_moved_roll(
    plotter: &flatcraft_device::PlotterProfile,
    start: &Start,
    limit: Rect,
    taken: &[Rect],
    size: Vec2,
) -> Option<(Point, Start)> {
    let on_roll = |length_mm: f64, by_y: f64| Start {
        by: Vec2::new(0.0, by_y),
        area: Rect::new(limit.x0, limit.y0, limit.x1, length_mm - limit.y0),
        length_mm,
        ..*start
    };
    match crate::start::edge(plotter) {
        Edge::Top => {
            let spot = row_spot(limit, taken, size, true)?;
            let used = crate::roll::used_area(limit, Some(spot.y + size.y));
            let length = start.length_mm.max(used.y1 + limit.y0);
            Some((spot, on_roll(length, 0.0)))
        }
        // The feed is counted from the end of the used roll, so that is
        // where the search begins. A row past the design's first end makes
        // the roll longer: then the design lies further from its canvas
        // top, at the same place on the roll.
        Edge::Bottom => {
            let from_origin =
                |r: &Rect| Rect::new(r.x0, start.length_mm - r.y1, r.x1, start.length_mm - r.y0);
            let taken: Vec<Rect> = taken.iter().map(from_origin).collect();
            let spot = row_spot(limit, &taken, size, true)?;
            let end = spot.y + size.y;
            let room = (end + MAX_OFFSET_MM) * plotter.scale_y.max(1.0) + limit.y0;
            let length = start.length_mm.max(room.min(limit.y1 + limit.y0));
            let at = Point::new(spot.x, length - end);
            Some((at, on_roll(length, length - start.length_mm)))
        }
    }
}

/// The top of the feed band the row at `y` lies in, on a roll as long as
/// `length_mm` whose feed counts from its end, else from its top.
fn band_top(y: f64, from_end_of: Option<f64>) -> f64 {
    match from_end_of {
        None => (y / BAND_MM).floor() * BAND_MM,
        Some(length_mm) => {
            let end = length_mm - y - TILE_MM;
            length_mm - ((end / BAND_MM).floor() + 1.0) * BAND_MM
        }
    }
}

/// The tile objects of a series whose row starts at `origin`.
fn tile_objects(offsets_mm: &[f64], origin: Point) -> Result<Vec<JobObject>, CommandError> {
    let svg = offset_tile_svg();
    let (import, paths) = crate::memo::svg(svg.as_bytes(), crate::memo::Fonts::ForDocument)
        .map_err(|e| CommandError::Failed(format!("internal: the offset tile is broken: {e}")))?;
    let frame = import.page_frame_mm;
    Ok(offsets_mm
        .iter()
        .enumerate()
        .map(|(i, &offset)| {
            let id = ObjectId(i as u64 + 1);
            let left = origin + Vec2::new(TILE_PITCH_MM * i as f64, 0.0);
            JobObject {
                id,
                name: tile_name(offset),
                step: flatcraft_core::document::StepId(1),
                visible: true,
                cut_enabled: true,
                greyed_by: None,
                overflow_of: None,
                overflow_kind: None,
                cut_alone: false,
                transform: Transform {
                    center_mm: left + frame.center().to_vec2(),
                    ..Transform::default()
                },
                local_bounds: frame,
                cut: CutOptions::default(),
                keep: KeepMode::Pieces,
                geometry: paths.clone(),
                link_group: None,
                unit: id,
                test_pattern: None,
                outline: None,
                shapes: None,
                hidden_shapes: None,
                text: false,
                handwriting: false,
                basic_shape: false,
                linked: false,
                bridge: None,
                line_styles: None,
                original: id,
            }
        })
        .collect())
}

/// The cut lines of the tiles `objects`.
fn placed(objects: &[JobObject], cut: &cutgeom::CutGeometry) -> Vec<PlacedPath> {
    let mut out = Vec::new();
    for o in objects {
        job::place_pieces(o.id, cut.pieces(o.id), &mut out);
    }
    out
}

/// The plan of the whole row: the tiles' toolpaths in order, with the
/// compensation of a calibration series.
fn merge(tiles: &[Tile], area: Rect) -> CutPlan {
    let toolpaths: Vec<Toolpath> = tiles
        .iter()
        .flat_map(|t| t.plan.toolpaths.iter().cloned())
        .collect();
    // The tiles lie apart, so the kept material of the row is that of
    // each tile.
    let kept = KeptMaterial::from_toolpaths(&toolpaths, |_| KeepMode::Pieces, area);
    let (first, last) = (&tiles[0].plan, &tiles[tiles.len() - 1].plan);
    CutPlan {
        toolpaths,
        // Each tile's travel starts where the one before ended.
        travel_mm: tiles.iter().map(|t| t.plan.travel_mm).sum(),
        cut_mm: tiles.iter().map(|t| t.plan.cut_mm).sum(),
        home: first.home,
        end: last.end,
        end_heading: last.end_heading,
        compensation: AppliedCompensation::HostCalibration,
        alignment: first.alignment,
        dropped_short: tiles.iter().map(|t| t.plan.dropped_short).sum(),
        dropped_weed_boxes: 0,
        blocked_weed_boxes: 0,
        freed_early: 0,
        kept: Arc::new(kept),
        rounding: tiles
            .iter()
            .fold(Default::default(), |r, t| r.merge(t.plan.rounding)),
        order_work: tiles
            .iter()
            .fold(Default::default(), |w, t| w.merge(t.plan.order_work)),
        speed_work: tiles.iter().map(|t| t.plan.speed_work).sum(),
    }
}

/// Plans and emits the series of `input`: the tiles in a row from the
/// first free spot of the cutting area (its top-left when nothing is
/// there), each planned with host compensation at its own offset, from
/// where the tile before ended and with its last heading.
pub fn build(input: &SeriesInput) -> Result<Series, CommandError> {
    check_offsets(&input.offsets_mm)?;
    let job_input = &input.input;
    let plotter = &job_input.plotter;
    if !matches!(plotter.knife_compensation, KnifeCompensation::Host { .. }) {
        return Err(CommandError::Refused(NEEDS_HOST.into()));
    }
    let (media, mat_warning) = crate::commands::effective_media(plotter, &job_input.job)?;
    let area = crate::commands::area_of(plotter, media, job_input.job.roll_width_mm)?;
    let mut base = job::pipeline_settings(job_input, media, area)?;

    let n = input.offsets_mm.len();
    let size = Vec2::new(TILE_PITCH_MM * (n - 1) as f64 + TILE_MM, TILE_MM);
    // Every object counts, hidden and skipped ones too: they may be cut
    // later.
    let taken: Vec<Rect> = job_input
        .objects
        .iter()
        .filter_map(|o| crate::report::object_bounds(job_input, o))
        .chain(input.earlier.iter().copied())
        .collect();
    let on_moved_roll;
    let (origin, job_input, used) = match &job_input.start {
        Some(start) => {
            let (origin, start) = spot_on_moved_roll(plotter, start, area, &taken, size)
                .ok_or_else(|| no_room(size, true))?;
            on_moved_roll = job_input.clone().moved(&start);
            (origin, &on_moved_roll, start.area)
        }
        None => {
            let origin = row_spot(area, &taken, size, base.monotonic_feed)
                .ok_or_else(|| no_room(size, false))?;
            // On a mirroring roll the row is cut on the job's roll, as long
            // as the design or the row, whichever reaches further
            // (`job::cut_media`).
            let used = crate::roll::used_area(area, Some(origin.y + size.y));
            (origin, job_input, used)
        }
    };
    let media = &job::cut_media(job_input, media, used);
    if crate::roll::mirrors_on_roll(plotter, media) {
        base = job::pipeline_settings(job_input, media, area)?;
    }
    let Compensation::Host(host) = base.compensation else {
        return Err(CommandError::Failed(job::PLAN_MISMATCH.into()));
    };

    let objects = tile_objects(&input.offsets_mm, origin)?;
    let cut = cutgeom::objects_cut_geometry(
        &objects,
        job_input.tolerance_mm(),
        job_input.min_width_mm(),
        None,
    );
    // A calibration row is cut on its own: no weeding, every shape a piece.
    let row = PipelineSettings {
        weed: WeedSettings::default(),
        weed_units: Default::default(),
        keep_modes: Default::default(),
        ..base.clone()
    };
    // One alignment cut for the whole row, before its first tile: every
    // later one begins with the heading the tile before left. The cut keeps
    // clear of the document and of the other tiles, on the used part of a
    // roll and in the feed band of the row.
    let others = |job_input: &JobInput| {
        let mut others = crate::sheet::others(job_input, used, false);
        others.push(OtherStep::of(
            &placed(&objects[1..], &cut),
            &row,
            &Default::default(),
            used,
        ));
        others
    };
    let near = if base.monotonic_feed {
        let from_end = job_input
            .start
            .filter(|_| crate::start::edge(plotter) == Edge::Bottom)
            .map(|m| m.length_mm);
        let top = band_top(origin.y, from_end);
        used.intersect(Rect::new(used.x0, top, used.x1, top + BAND_MM))
    } else {
        used
    };
    let first = PipelineSettings {
        other_steps: others(job_input).into(),
        cutting_area: near,
        ..row.clone()
    };
    let later = PipelineSettings {
        align: false,
        ..row.clone()
    };
    let step = job_input.job.primary().id;
    let mut earlier_in_the_way = false;
    let mut tiles = Vec::with_capacity(n);
    let (mut home, mut heading) = (base.home, base.start_heading);
    for (o, &offset_mm) in objects.iter().zip(&input.offsets_mm) {
        let placed = placed(std::slice::from_ref(o), &cut);
        let settings = PipelineSettings {
            compensation: Compensation::Host(HostSettings { offset_mm, ..host }),
            home,
            start_heading: heading,
            ..if tiles.is_empty() { &first } else { &later }.clone()
        };
        let p = plan(&placed, &settings).map_err(|e| CommandError::Refused(e.to_string()))?;
        // Rare, so it may take a second plan to say why, as for a job.
        if p.alignment == Alignment::NoRoom && job_input.no_go.takes_room(step) {
            let mut without = job_input.clone();
            without.no_go = Default::default();
            let settings = PipelineSettings {
                other_steps: others(&without).into(),
                ..settings
            };
            earlier_in_the_way =
                plan(&placed, &settings).is_ok_and(|p| p.alignment == Alignment::Cut);
        }
        let left = origin + Vec2::new(TILE_PITCH_MM * tiles.len() as f64, 0.0);
        tiles.push(Tile {
            offset_mm,
            object: o.id,
            bounds_mm: Rect::from_origin_size(left, (TILE_MM, TILE_MM)),
            start_heading: heading,
            plan: p,
        });
        let last = &tiles[tiles.len() - 1].plan;
        (home, heading) = (last.end, last.end_heading);
    }

    let merged = merge(&tiles, area);
    let settings = job::cut_settings(job_input);
    let emit_for = job::on_media(plotter, media);
    // The design is cut beside the row afterwards, from the same origin.
    // Without a design nothing has to fit the row.
    let design_follows = job_input
        .objects
        .iter()
        .any(|o| o.cut_enabled && !o.cut_alone);
    let end = if design_follows {
        JobEnd::Origin
    } else {
        crate::roll::end_of_job(plotter, media, &job_input.job)
    };
    let emitted = job::emit_plan(
        &merged, &objects, &cut, &emit_for, &media.id, &settings, end,
    )?;
    let mut warnings: Vec<String> = mat_warning.into_iter().collect();
    warnings.extend(job::plan_warnings(
        &merged,
        false,
        false,
        earlier_in_the_way,
    ));
    let not_cut = job::paths_not_cut(&merged, &emitted.collapsed);
    if not_cut > 0 {
        warnings.push(job::collapsed_warning(not_cut));
    }
    if input.moved {
        warnings.push(crate::earlier::MOVED.into());
    }
    warnings.extend((input.missing.iter()).map(|why| crate::earlier::around::not_known(why)));
    Ok(Series {
        job: JobResult {
            plan: merged,
            job: emitted,
            settings,
            warnings,
            choice_warnings: 0,
            left_out: Vec::new(),
            issues: Vec::new(),
            covered_warnings: Vec::new(),
            sent: None,
            built_for: plotter.clone(),
            calibration: Some(crate::cutlog::Calibration::OffsetSeries {
                offsets_mm: input.offsets_mm.clone(),
            }),
            strategy: job_input.job.primary().strategy,
            simulation_only: false,
            cut_mirror: None,
            media: media.clone(),
            start: job_input.start,
        },
        tiles,
    })
}

/// The simulation of one tile.
#[derive(Debug, Clone)]
pub struct TileSim {
    pub offset_mm: f64,
    pub bounds_mm: Rect,
    /// The device-mode metrics for a blade of the profile's real offset.
    pub metrics: JobMetrics,
}

/// Simulates every tile of `series` on the device grid with the
/// profile's real blade offset, each from where the tile before ended and
/// with the heading its plan started with. Only the toolpaths that are
/// really cut are simulated. The tiles run side by side.
pub fn simulate_tiles(input: &SeriesInput, series: &Series) -> Result<Vec<TileSim>, CommandError> {
    let plotter = &input.input.plotter;
    let grid = crate::simulate::device_grid(plotter, &series.job.media);
    let d = plotter.blade_offset_mm;
    let mask = job::cut_mask(&series.job);
    let mut first = 0;
    let jobs: Vec<(&Tile, Vec<Toolpath>)> = series
        .tiles
        .iter()
        .map(|t| {
            let n = t.plan.toolpaths.len();
            let cut = t
                .plan
                .toolpaths
                .iter()
                .zip(&mask[first..first + n])
                .filter(|(_, cut)| **cut)
                .map(|(tp, _)| tp.clone())
                .collect();
            first += n;
            (t, cut)
        })
        .collect();
    std::thread::scope(|scope| {
        let handles: Vec<_> = jobs
            .iter()
            .map(|(t, cut)| {
                scope.spawn(move || {
                    let settings = SimSettings {
                        start_heading: t.start_heading,
                        ..SimSettings::device(d, grid)
                    };
                    let trace = simulate(cut, t.plan.home, &settings)
                        .map_err(crate::simulate::sim_error)?;
                    let (metrics, _) = measure_kept(cut, &trace, &settings, &t.plan.kept);
                    Ok(TileSim {
                        offset_mm: t.offset_mm,
                        bounds_mm: t.bounds_mm,
                        metrics,
                    })
                })
            })
            .collect();
        handles
            .into_iter()
            .map(|h| {
                h.join()
                    .unwrap_or_else(|_| Err(crate::session::internal_error("tools.offset_series")))
            })
            .collect()
    })
}

/// A planned and simulated series.
#[derive(Debug, Clone)]
pub struct SeriesRun {
    pub series: Series,
    pub sims: Vec<TileSim>,
    /// The profile's real blade offset the tiles were simulated with.
    pub blade_offset_mm: f64,
}

/// Step 2, without the lock: plans, emits and simulates the series.
pub fn compute(input: SeriesInput) -> Result<SeriesRun, CommandError> {
    let series = build(&input)?;
    let sims = simulate_tiles(&input, &series)?;
    Ok(SeriesRun {
        series,
        sims,
        blade_offset_mm: input.input.plotter.blade_offset_mm,
    })
}

/// The series of the active document's plotter with `offsets_mm`, built
/// like [`compute`] builds it (without the simulation): what
/// `tools.offset_series` would cut.
pub fn offset_series(s: &Session, offsets_mm: &[f64]) -> Result<JobResult, CommandError> {
    Ok(build(&prepare(s, offsets_mm, false, Origin::User)?)?.job)
}

/// The tiles of `sims` from best to worst: by `max_hausdorff_mm`, the
/// first of equals first; a tile with nothing measured comes last.
pub fn ranking(sims: &[TileSim]) -> Vec<usize> {
    let key = |i: usize| {
        let h = sims[i].metrics.max_hausdorff_mm;
        if h.is_finite() { h } else { f64::INFINITY }
    };
    let mut order: Vec<usize> = (0..sims.len()).collect();
    order.sort_by(|&a, &b| key(a).total_cmp(&key(b)));
    order
}

/// The name of a grade.
fn grade(g: Grade) -> &'static str {
    crate::simulate::grade_name(g)
}

/// The reply of `tools.offset_series` without the send.
pub fn report_json(run: &SeriesRun) -> Value {
    let order = ranking(&run.sims);
    let mut rank = vec![0; run.sims.len()];
    for (r, &i) in order.iter().enumerate() {
        rank[i] = r + 1;
    }
    let tiles: Vec<Value> = run
        .sims
        .iter()
        .zip(&rank)
        .map(|(t, rank)| {
            json!({
                "offset_mm": t.offset_mm,
                "bounds_mm": crate::commands::rect_json(t.bounds_mm),
                "max_hausdorff_mm": t.metrics.max_hausdorff_mm,
                "grade": grade(t.metrics.grade),
                "score": t.metrics.score,
                "rank": rank,
            })
        })
        .collect();
    let sum = job::summary(&run.series.job);
    json!({
        "blade_offset_mm": run.blade_offset_mm,
        "best_offset_mm": order.first().map(|&i| run.sims[i].offset_mm),
        "tiles": tiles,
        "toolpaths": sum.toolpaths,
        "cut_mm": sum.cut_mm,
        "travel_mm": sum.travel_mm,
        "speed": sum.speed,
        "force": sum.force,
        "passes": sum.passes,
        "warnings": sum.warnings,
        "sent": null,
    })
}

/// Step 3, under the lock: the reply for the active document, and with
/// `send` the series frozen as a job for the document's machine as it is
/// now (a series built for other settings is never sent), ready to be
/// queued off the lock ([`crate::jobs::send::Ready::send`]); its reply
/// goes into `sent`.
pub fn finish(
    s: &mut Session,
    run: SeriesRun,
    send: bool,
    origin: Origin,
) -> Result<(Value, Option<crate::jobs::send::Ready>), CommandError> {
    let out = report_json(&run);
    let ready = if send {
        let click = crate::jobs::send::click(
            s,
            s.doc().id(),
            None,
            Some(SERIES_NAME.into()),
            None,
            origin,
        )?;
        Some(click.freeze_built(Arc::new(run.series.job))?)
    } else {
        None
    };
    Ok((crate::commands::landed(s, out), ready))
}
