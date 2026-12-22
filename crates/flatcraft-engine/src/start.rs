//! Start at the origin: on a roll the knife waits at the origin, so the
//! whole job moves there and no material is wasted.
//!
//! One move is worked out for the whole document ([`place`]) and used for
//! every part of it, so the steps of a design keep their places to each
//! other. The document never changes: only the cut moves.

use std::collections::BTreeMap;

use flatcraft_core::document::{CutMode, CutOptions, Document, KeepMode, Object, StepId, Tool};
use flatcraft_device::{KnifeCompensation, PlotterProfile, Protocol};
use flatcraft_path::plan::AREA_SLACK_MM;
use flatcraft_path::weed::{HOST_EDGE_ROUNDING_MM, WEED_CLEARANCE_MM};
use kurbo::{Point, Rect, Vec2};
use serde_json::{Value, json};

use crate::cutgeom::Knife;
use crate::mirror::{CutFlip, MirrorFacts, cut_flip};
use crate::offset::links::{LeftOut, is_cut_or_was, left_out};
use crate::roll;

/// The largest distance from the edge a project can have, mm.
pub const MAX_START_GAP_MM: f64 = 1000.0;

/// Float noise in a comparison of lengths, mm.
const NOISE_MM: f64 = 1e-9;

/// The end of the roll where the cut begins, on the canvas.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Edge {
    Top,
    /// The feed axis is mirrored.
    Bottom,
}

/// Where the cut begins on a roll of `plotter`.
pub fn edge(plotter: &PlotterProfile) -> Edge {
    if plotter.axis.mirror_y {
        Edge::Bottom
    } else {
        Edge::Top
    }
}

/// How a job starts at the origin.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Start {
    /// Add it to a place in Layout to get the place on the roll, mm.
    pub by: Vec2,
    /// What the job may use: up to the roll's own edge at the two start
    /// edges, the cutting area (with its inset) at the other two.
    pub area: Rect,
    /// The length of the roll the job uses, mm: the mirror rect's.
    pub length_mm: f64,
    /// True distance of the first cut to the start edge, mm.
    pub along_mm: f64,
    /// True distance of the first cut to the side edge, mm.
    pub across_mm: f64,
}

/// Why nothing moves.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Stay {
    /// The media is no roll.
    Mat,
    /// The project has it off.
    Off,
    /// The machine writes a file for another app.
    Export,
    /// Nothing is cut.
    Nothing,
    /// The job does not fit on the roll, wherever it lies.
    TooLarge(TooLarge),
}

/// How much larger a job is than the roll allows, in mm. At least one of
/// the two directions is too large.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TooLarge {
    /// The size of all that is cut.
    pub width_mm: f64,
    pub height_mm: f64,
    /// The largest that fits across the roll and along the feed.
    pub max_width_mm: f64,
    pub max_height_mm: f64,
    /// It fits on a wider roll the machine takes.
    pub wider_roll: bool,
}

impl TooLarge {
    pub fn too_wide(&self) -> bool {
        self.width_mm > self.max_width_mm + AREA_SLACK_MM
    }

    pub fn too_long(&self) -> bool {
        self.height_mm > self.max_height_mm + AREA_SLACK_MM
    }

    /// The refusal: what is too large, by how much and what to do.
    pub fn text(&self) -> String {
        let (wide, long) = (self.too_wide(), self.too_long());
        // Never less than it is, and never "0 mm too wide".
        let over = |size: f64, max: f64| tenths(((size - max) * 10.0 - 1e-6).ceil() / 10.0);
        let mut too = Vec::new();
        let mut is = Vec::new();
        if wide {
            too.push(format!(
                "{} too wide for the roll",
                over(self.width_mm, self.max_width_mm)
            ));
            is.push(format!("up to {} across", down(self.max_width_mm)));
        }
        if long {
            too.push(format!(
                "{} too long for the feed",
                over(self.height_mm, self.max_height_mm)
            ));
            is.push(format!("up to {} along", down(self.max_height_mm)));
        }
        let turned = Self {
            width_mm: self.height_mm,
            height_mm: self.width_mm,
            ..*self
        };
        let mut fixes = vec!["Make it smaller"];
        if !turned.too_wide() && !turned.too_long() {
            fixes.push("turn it by 90 degrees");
        }
        if wide && self.wider_roll {
            fixes.push("use a wider roll");
        }
        let fixes = match fixes.as_slice() {
            [rest @ .., last] if !rest.is_empty() => format!("{} or {last}", rest.join(", ")),
            other => other.concat(),
        };
        format!(
            "The job is {}. It is {} x {}, and there is room for {}. {fixes}.",
            too.join(" and "),
            tenths(self.width_mm),
            tenths(self.height_mm),
            is.join(" and "),
        )
    }
}

/// `mm` with one decimal, without a trailing zero.
fn tenths(mm: f64) -> String {
    let text = format!("{mm:.1}");
    format!("{} mm", text.strip_suffix(".0").unwrap_or(&text))
}

/// [`tenths`], rounded down: a size that is said to fit does.
fn down(mm: f64) -> String {
    tenths((mm * 10.0 + 1e-6).floor() / 10.0)
}

impl Stay {
    /// The reason in plain words, `None` when there is nothing to say.
    pub fn why(self) -> Option<String> {
        match self {
            Self::Mat | Self::Off => None,
            Self::Export => {
                Some("This machine writes a file for another app. Place the design there.".into())
            }
            Self::Nothing => Some("There is nothing to send yet.".into()),
            Self::TooLarge(t) => Some(t.text()),
        }
    }
}

/// Whether `o` counts for the move: it is cut, or it would be had it not
/// been cut on its own already. The finished test lies on the roll, so the
/// job must not move onto it.
fn counts(o: &Object, left: &LeftOut) -> bool {
    o.bridge.is_none() && is_cut_or_was(o, left)
}

/// Whether a pen draws `o`.
fn is_drawn(doc: &Document, o: &Object) -> bool {
    doc.job
        .step(o.step)
        .is_some_and(|step| step.tool == Tool::Pen)
}

/// The box of what is cut or drawn of `o`. A pen draws every line as it is
/// ([`crate::job::JobInput::for_step`]).
fn drawn_bounds(doc: &Document, o: &Object, knife: Knife) -> Option<Rect> {
    if !is_drawn(doc, o) {
        return crate::cutgeom::cut_bounds(o, knife);
    }
    let cut = CutOptions {
        mode: CutMode::AllLines,
        ..o.cut
    };
    let lines = Object::shape_only(o.geometry.clone(), o.local_bounds, o.transform, cut);
    crate::cutgeom::cut_bounds(&lines, knife)
}

/// How far the holder of a steered blade runs outside the cut, `None`
/// when no such step is cut.
fn holder_mm(doc: &Document, plotter: &PlotterProfile) -> Option<f64> {
    let KnifeCompensation::Host { offset_mm, .. } = plotter.knife_compensation else {
        return None;
    };
    let left = left_out(doc);
    doc.objects
        .iter()
        .any(|o| {
            counts(o, &left)
                && doc
                    .job
                    .step(o.step)
                    .is_some_and(|step| step.tool == Tool::Blade)
        })
        .then_some(offset_mm)
}

/// How far the machine's path runs ahead of the cut: the host blade offset
/// plus [`HOST_EDGE_ROUNDING_MM`] if a blade step is cut, else 0.
pub fn ahead_mm(doc: &Document, plotter: &PlotterProfile) -> f64 {
    holder_mm(doc, plotter).map_or(0.0, |d| d + HOST_EDGE_ROUNDING_MM)
}

/// One direction, across the roll or along the feed. All in mm, counted
/// from the start edge of the roll.
struct Line {
    /// Where the cutting area ends at the far side.
    end: f64,
    /// How far the plotter gets: less than the medium with a scale above 1.
    reachable: f64,
    /// How far before the edge the plotter still gets: the medium is wider
    /// than its grid there.
    before: f64,
    /// The size of what is cut.
    size: f64,
    /// How far a weed box goes past it, to the start edge and away from it.
    near: f64,
    far: f64,
    /// See [`holder_mm`].
    holder: f64,
    /// The room both ends of the job need: [`ahead_mm`], and what bridges
    /// may stick out ([`bridges_out`]).
    ahead: f64,
}

/// Where a job begins in one direction.
#[derive(Clone, Copy)]
struct Begin {
    /// From the edge to the first cut, a weed box included.
    at: f64,
    /// How far the weed box goes past the design here, as in [`Line`].
    near: f64,
    far: f64,
}

impl Line {
    /// The least distance of the design itself to the edge.
    fn least(&self) -> f64 {
        (self.holder - self.before).max(0.0)
    }

    /// The largest design that fits.
    fn max_size(&self) -> f64 {
        (self.end.min(self.reachable - self.holder) - self.least()).max(0.0)
    }

    /// Where the job begins: `wanted` from the edge, less where that does
    /// not fit. Then the weed box gets smaller, and at last the rounding
    /// room. `None`: the design alone is too large.
    fn begin(&self, wanted: f64) -> Option<Begin> {
        let area = self.end.min(self.reachable);
        let space = area - self.ahead - self.size - self.near - self.far;
        if space >= self.ahead - NOISE_MM {
            return Some(Begin {
                at: wanted.max(self.ahead).min(space.max(0.0)),
                near: self.near,
                far: self.far,
            });
        }
        let space = area - self.ahead - self.size;
        // The planner cuts a box off at the edge of the area as long as it
        // keeps its least distance to the design. Both sides share the
        // room, and what one does not need goes to the other.
        let room = space - self.ahead;
        let near = self.near.min((room / 2.0).max(room - self.far));
        let far = self.far.min(room - near);
        let kept = |cut_off: f64, whole: f64| cut_off >= whole.min(WEED_CLEARANCE_MM);
        if kept(near, self.near) && kept(far, self.far) {
            let at = self.ahead;
            return Some(Begin { at, near, far });
        }
        // It leaves the box out, with its usual warning.
        let alone = |at: f64| Begin {
            at,
            near: 0.0,
            far: 0.0,
        };
        if space >= self.ahead {
            return Some(alone(wanted.max(self.ahead).min(space)));
        }
        let space = self.end.min(self.reachable - self.holder) - self.size;
        (space >= self.least() - AREA_SLACK_MM)
            .then(|| alone(space.min(self.ahead).max(self.least())))
    }
}

/// How far the weed box of `step` goes past what it cuts, 0 without one: a
/// pen cuts none, and none is cut where the sheet round the design stays.
fn weed_margin(doc: &Document, left: &LeftOut, step: StepId) -> f64 {
    let Some(own) = doc.job.step(step) else {
        return 0.0;
    };
    let sheet_stays = || {
        doc.objects
            .iter()
            .any(|o| o.step == step && counts(o, left) && o.keep != KeepMode::Pieces)
    };
    if own.tool == Tool::Blade && own.weed.weed_box && !sheet_stays() {
        own.weed.margin_mm
    } else {
        0.0
    }
}

/// How far the bridges of `doc` can carry a cut out of the box `b` around
/// what is cut, across and along: a bridge over a notch in the edge fills
/// it, as wide as it is. The box does not know that, and the exact cut takes
/// too long to work out for a frame. It matters only for a distance smaller
/// than this, about half the width of the bridge.
fn bridges_out(doc: &Document, left: &LeftOut, b: Rect) -> Vec2 {
    let mut out = Vec2::ZERO;
    // A pen draws without them.
    let bridges = |o: &&Object| is_cut_or_was(o, left) && !is_drawn(doc, o);
    for o in doc.objects.iter().filter(bridges) {
        let Some(bridge) = &o.bridge else { continue };
        let half = bridge.width_mm / 2.0;
        let line = crate::bridge::object::placed_points(o);
        for w in line.windows(2) {
            let (p, q) = (Point::new(w[0][0], w[0][1]), Point::new(w[1][0], w[1][1]));
            // A bridge holds nothing further from the design than that.
            let Some((p, q)) = clipped(p, q, b.inflate(half, half)) else {
                continue;
            };
            let along = q - p;
            if along.hypot() <= NOISE_MM {
                continue;
            }
            let side = Vec2::new(-along.y, along.x) * (half / along.hypot());
            for c in [p + side, p - side, q + side, q - side] {
                out.x = out.x.max(b.x0 - c.x).max(c.x - b.x1);
                out.y = out.y.max(b.y0 - c.y).max(c.y - b.y1);
            }
        }
    }
    out
}

/// The part of the line from `p` to `q` inside `r`.
fn clipped(p: Point, q: Point, r: Rect) -> Option<(Point, Point)> {
    let d = q - p;
    let (mut from, mut to) = (0.0_f64, 1.0_f64);
    for (at, step, lo, hi) in [(p.x, d.x, r.x0, r.x1), (p.y, d.y, r.y0, r.y1)] {
        if step == 0.0 {
            if at < lo || at > hi {
                return None;
            }
            continue;
        }
        let (a, b) = ((lo - at) / step, (hi - at) / step);
        from = from.max(a.min(b));
        to = to.min(a.max(b));
    }
    (from <= to).then(|| (p.lerp(q, from), p.lerp(q, to)))
}

/// The distance from the edge the job asks for, along the feed and across.
/// More than the default goes only along the feed: across it would just
/// make the roll narrower.
fn wanted(doc: &Document, default_mm: f64) -> (f64, f64) {
    let default_mm = if default_mm.is_finite() {
        default_mm.clamp(0.0, MAX_START_GAP_MM)
    } else {
        0.0
    };
    let along = doc
        .job
        .start_gap_mm
        .filter(|g| g.is_finite())
        .map_or(default_mm, |g| g.clamp(0.0, MAX_START_GAP_MM));
    (along, along.min(default_mm))
}

/// How the job of `doc` starts at the origin of `plotter`, or why it stays
/// where Layout has it. `doc` is the whole document, before a one-off send
/// narrows it: every part of a job gets the same move. `default_mm` is
/// `Preferences::roll_start_gap()`.
///
/// The place in Layout does not matter, also beside or above the roll:
/// only the size of all that is cut must fit. Where the wished distance
/// does not, it gets smaller, down to what the machine's path needs.
///
/// Lead-ins, overshoot and the warm-up cut are not counted: they stay
/// inside [`Start::area`] and are left out where they do not fit. The arcs
/// the holder makes round corners are not checked there, so they are:
/// [`ahead_mm`].
///
/// `flip` is the mirror for iron-on the cut gets first ([`cut_flip`]). The
/// box round the design stays, since each flip is across the middle of what
/// it flips. The one round the weed boxes does not: not every step has one.
pub fn place(
    doc: &Document,
    plotter: &PlotterProfile,
    knife: Knife,
    default_mm: f64,
    flip: Option<&CutFlip>,
) -> Result<Start, Stay> {
    let job = &doc.job;
    let (media, _) = crate::commands::effective_media(plotter, job).map_err(|_| Stay::Mat)?;
    if !media.is_roll() {
        return Err(Stay::Mat);
    }
    if !job.start_at_origin {
        return Err(Stay::Off);
    }
    if matches!(plotter.protocol, Protocol::Export { .. }) {
        return Err(Stay::Export);
    }
    let limit = plotter
        .cutting_area_for(&media.id, job.roll_width_mm)
        .ok_or(Stay::Mat)?;
    let left = left_out(doc);
    let margins: BTreeMap<StepId, f64> = job
        .steps
        .iter()
        .map(|s| (s.id, weed_margin(doc, &left, s.id)))
        .collect();
    // The box round the design, and the one round its weed boxes too.
    let (b, outer) = doc
        .objects
        .iter()
        .filter(|o| counts(o, &left))
        .filter_map(|o| Some((o, drawn_bounds(doc, o, knife)?)))
        .filter(|(_, b)| b.is_finite())
        .map(|(o, b)| {
            let b = match flip.and_then(|f| f.axes.get(&o.id)) {
                Some(x) => Rect::new(2.0 * x - b.x1, b.y0, 2.0 * x - b.x0, b.y1),
                None => b,
            };
            let mm = margins.get(&o.step).copied().unwrap_or(0.0);
            (b, b.inflate(mm, mm))
        })
        .reduce(|a, b| (a.0.union(b.0), a.1.union(b.1)))
        .ok_or(Stay::Nothing)?;

    let ahead = ahead_mm(doc, plotter);
    let out = bridges_out(doc, &left, b);
    let holder = holder_mm(doc, plotter).unwrap_or(0.0);
    // The whole roll, its inset on both sides.
    let (width, length) = (limit.x0 + limit.x1, limit.y0 + limit.y1);
    let origin = Vec2::new(media.grid.origin_x_mm, media.grid.origin_y_mm);
    let (mirror_x, start_edge) = (plotter.axis.mirror_x, edge(plotter));
    // The medium of the transform, see `roll::cut_media`. Its grid origin
    // lies before the start edge, or past the far one on a mirrored axis.
    let mirrors = roll::mirrors_on_roll(plotter, media);
    let line = |end, medium: f64, scale: f64, mirrored: bool, origin: f64| Line {
        end,
        reachable: medium / scale - if mirrored { 0.0 } else { origin },
        before: if mirrored { 0.0 } else { origin },
        size: 0.0,
        near: 0.0,
        far: 0.0,
        holder,
        ahead,
    };
    // The lengths of a direction: what is cut from `from` to `to`, and with
    // its weed boxes from `first` to `last`.
    let filled = |line: Line, mirrored: bool, [first, from, to, last]: [f64; 4], out: f64| {
        let (before, after) = (from - first, last - to);
        let (near, far) = if mirrored {
            (after, before)
        } else {
            (before, after)
        };
        Line {
            size: to - from,
            near,
            far,
            ahead: ahead + (out - near.min(far)).max(0.0),
            ..line
        }
    };
    let across = line(
        width - limit.x0,
        if mirrors {
            width + origin.x
        } else {
            media.width_mm
        },
        plotter.scale_x,
        mirror_x,
        origin.x,
    );
    let across = filled(across, mirror_x, [outer.x0, b.x0, b.x1, outer.x1], out.x);
    let along = line(
        length - limit.y0,
        if mirrors {
            length + origin.y
        } else {
            media.height_mm
        },
        plotter.scale_y,
        start_edge == Edge::Bottom,
        origin.y,
    );
    let along = filled(
        along,
        start_edge == Edge::Bottom,
        [outer.y0, b.y0, b.y1, outer.y1],
        out.y,
    );
    let (gap, side) = wanted(doc, default_mm);
    let (Some(x), Some(y)) = (across.begin(side), along.begin(gap)) else {
        let more = media.grid.width_mm - width;
        let widest = across.max_size() + more + AREA_SLACK_MM;
        return Err(Stay::TooLarge(TooLarge {
            width_mm: b.width(),
            height_mm: b.height(),
            max_width_mm: across.max_size(),
            max_height_mm: along.max_size(),
            wider_roll: more > AREA_SLACK_MM
                && b.width() <= widest
                && b.height() <= along.max_size() + AREA_SLACK_MM,
        }));
    };

    let (by_x, x0, x1) = if mirror_x {
        // A scale above 1 keeps the plotter from the far edge.
        let far = limit.x0.max(width - across.reachable);
        (width - x.near - x.at - b.x1, far, width)
    } else {
        (x.near + x.at - b.x0, 0.0, across.end.min(across.reachable))
    };

    // On a medium as long as the used roll, `origin` before it, that is how
    // long it must be for the plotter to get `far` from the start edge.
    let scale = plotter.scale_y;
    let far = y.at + y.near + b.height() + y.far + along.ahead;
    let (by_y, y0, y1, length_mm) = match start_edge {
        Edge::Top => {
            let end = y.at + y.near + b.height() + y.far;
            let used = roll::used_area(limit, Some(end)).y1;
            if mirrors {
                let used_mm = (used + limit.y0)
                    .max((far + origin.y) * scale - origin.y)
                    .min(length);
                let last = used.min((used_mm + origin.y) / scale - origin.y);
                (y.near + y.at - b.y0, 0.0, last, used_mm)
            } else {
                let last = used.min(along.reachable);
                (y.near + y.at - b.y0, 0.0, last, used + limit.y0)
            }
        }
        // The end of the design is the first cut, and the mirror counts
        // from the end of the medium.
        Edge::Bottom => {
            let used_mm = (limit.y0 + far).max(far * scale - origin.y).min(length);
            let first = limit.y0.max(used_mm - (used_mm + origin.y) / scale);
            (used_mm - y.at - y.near - b.y1, first, used_mm, used_mm)
        }
    };

    Ok(Start {
        by: Vec2::new(by_x, by_y),
        area: Rect::new(x0, y0, x1, y1),
        length_mm,
        along_mm: y.at,
        across_mm: x.at,
    })
}

/// How a cut lies on the material: the one place that says it, for the plan,
/// the pictures, the simulator and the send.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct CutPlace {
    /// Mirrored for iron-on, first.
    pub flip: Option<CutFlip>,
    /// Then moved to the origin.
    pub start: Option<Start>,
    /// The job is larger than the roll: it is refused
    /// ([`crate::job::build_classified`]).
    pub too_large: Option<TooLarge>,
}

impl CutPlace {
    /// Whether the cut lies as Layout has it and nothing is refused.
    pub fn is_layout(&self) -> bool {
        *self == Self::default()
    }
}

/// How the cut of `doc` lies on `plotter`. `doc` is the whole document,
/// before a one-off send narrows it. An export machine writes its file as
/// Layout has it.
pub fn cut_place(
    doc: &Document,
    facts: &MirrorFacts,
    plotter: &PlotterProfile,
    knife: Knife,
    default_mm: f64,
) -> CutPlace {
    if matches!(plotter.protocol, Protocol::Export { .. }) {
        return CutPlace::default();
    }
    let flip = cut_flip(doc, facts, knife);
    let (start, too_large) = match place(doc, plotter, knife, default_mm, flip.as_ref()) {
        Ok(start) => (Some(start), None),
        Err(Stay::TooLarge(t)) => (None, Some(t)),
        Err(_) => (None, None),
    };
    CutPlace {
        flip,
        start,
        too_large,
    }
}

/// How the job of `doc` starts at the origin, as agents read it; null when
/// the media is not a roll.
pub fn start_json(
    doc: &Document,
    plotter: &PlotterProfile,
    knife: Knife,
    default_mm: f64,
    flip: Option<&CutFlip>,
) -> Value {
    let placed = place(doc, plotter, knife, default_mm, flip);
    if matches!(placed, Err(Stay::Mat)) {
        return Value::Null;
    }
    let corner = match (edge(plotter), plotter.axis.mirror_x) {
        (Edge::Bottom, true) => "bottom_right",
        (Edge::Bottom, false) => "bottom_left",
        (Edge::Top, true) => "top_right",
        (Edge::Top, false) => "top_left",
    };
    let start = placed.ok();
    json!({
        "on": doc.job.start_at_origin,
        "distance_mm": doc.job.start_gap_mm,
        "default_mm": default_mm,
        "corner": corner,
        "moved_by_mm": start.map(|m| json!({ "x": m.by.x, "y": m.by.y })),
        "true_distance_mm": start.map(|m| json!({ "along": m.along_mm, "across": m.across_mm })),
        "why": placed.err().and_then(Stay::why),
    })
}

/// [`start_json`] of the active document of `s`.
pub fn state_json(s: &crate::session::Session) -> Value {
    let doc = &s.doc().document;
    s.profiles
        .plotter(&doc.job.plotter_id)
        .map_or(Value::Null, |p| {
            let knife = crate::commands::knife_of_plotter(&p);
            let flip = cut_flip(doc, &MirrorFacts::from_session(doc, s), knife);
            start_json(doc, &p, knife, s.prefs.roll_start_gap(), flip.as_ref())
        })
}
