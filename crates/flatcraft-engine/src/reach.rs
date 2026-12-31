//! What the blade cannot reach: the strips of a mat or a roll that lie
//! outside the way of the plotter. They are only shown and named. No byte
//! of a job and no cutting area is worked out from them.

use flatcraft_device::{Media, PlotterProfile};
use kurbo::{Point, Rect};

use crate::jobs::state::Bounds;
use crate::jobs::{FrozenJob, FrozenStep};
use crate::roll::RollExtent;
use crate::start::tenths;

/// A strip or a cut past an edge smaller than this is noise, mm.
const NOISE_MM: f64 = 0.05;

/// The hatch over a strip: the room between two lines, in points or pixels,
/// and how strong the contrast colour of the mat is in it.
pub const HATCH_PX: f64 = 10.0;
pub const HATCH_ALPHA: u8 = 110;

/// A mat or a roll as it lies in the plotter, in app mm: 0,0 is the printed
/// zero of a mat, on a roll the corner Layout starts at.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Unreached {
    /// The mat from edge to edge, or the used part of the roll with its
    /// whole width.
    pub body: Rect,
    /// The part of `body` the blade gets to: all of it while nobody knows
    /// where the plotter starts.
    pub reached: Rect,
}

impl Unreached {
    /// What is left of `body` around `reached`: above, below, left, right.
    /// They do not overlap, and one that is only noise is left out.
    pub fn strips(&self) -> Vec<Rect> {
        let (b, r) = (self.body, self.reached);
        [
            Rect::new(b.x0, b.y0, b.x1, r.y0),
            Rect::new(b.x0, r.y1, b.x1, b.y1),
            Rect::new(b.x0, r.y0, r.x0, r.y1),
            Rect::new(r.x1, r.y0, b.x1, r.y1),
        ]
        .into_iter()
        .filter(|s| s.x1 - s.x0 > NOISE_MM && s.y1 - s.y0 > NOISE_MM)
        .collect()
    }

    /// "11 mm in from the left, so 289 mm of the 300 mm can be used": where
    /// the plotter starts on a roll, and what that leaves. `None` without a
    /// strip. Its numbers add up as they are said.
    pub fn across(&self) -> Option<String> {
        // Counted from where the plotter starts, or on a mirrored roll from
        // where the strip would end.
        let strip = self.body.x0.abs();
        let side = if self.body.x0 < 0.0 { "left" } else { "right" };
        let round = |mm: f64| (mm * 10.0).round() / 10.0;
        let (said, width) = (round(strip), self.body.width());
        let rest = round(width) - said;
        let rest = if self.reached.width() > NOISE_MM && rest > NOISE_MM {
            format!("{} of the {}", tenths(rest), tenths(width))
        } else {
            "nothing of the roll".to_string()
        };
        (strip > NOISE_MM)
            .then(|| format!("{} in from the {side}, so {rest} can be used", tenths(said)))
    }
}

/// Where `media` lies in `plotter`, a preset that is lined up; `None` when
/// nothing is known, and then it is drawn as it always was. `roll` is the
/// roll of the job ([`crate::roll::extent`]), `None` on a mat.
pub fn of(plotter: &PlotterProfile, media: &Media, roll: Option<&RollExtent>) -> Option<Unreached> {
    match roll {
        Some(r) => on_roll(plotter, media, r.width_mm, r.length_mm),
        None => on_mat(media),
    }
}

/// [`of`] for the mat `m`, `None` for a roll. It goes from its corner to its
/// outline. Without a measured one it ends where the grid or the reach does:
/// a preset knows no other size.
pub fn on_mat(m: &Media) -> Option<Unreached> {
    let lies = m.lies.filter(|_| !m.is_roll())?;
    let [left, top] = lies.mat_mm?;
    let (x, y) = (m.grid.origin_x_mm, m.grid.origin_y_mm);
    let way = Rect::new(-x, -y, lies.reach_mm[0] - x, lies.reach_mm[1] - y);
    let [right, bottom] = lies.outline_mm.map_or(
        [m.grid.width_mm.max(way.x1), m.grid.height_mm.max(way.y1)],
        |[w, h]| [w - left, h - top],
    );
    let body = Rect::new(-left, -top, right, bottom);
    let reached = if lies.is_lined_up() {
        way.intersect(body)
    } else {
        body
    };
    Some(Unreached { body, reached })
}

/// A roll `width_mm` wide, which is the whole material. It lies at the same
/// mark as a mat, so the plotter starts as far in as on a mat, and the start
/// of the grid of its preset comes on top. Where the plotter mirrors, it
/// starts at the other edge, at the last mm of the width.
pub(crate) fn on_roll(
    plotter: &PlotterProfile,
    media: &Media,
    width_mm: f64,
    length_mm: f64,
) -> Option<Unreached> {
    let lies = media.lies.filter(|_| media.is_roll())?;
    let [zero, _] = lies.plotter_mm?;
    let mirrored = plotter.axis.mirror_x;
    let strip = if mirrored {
        zero
    } else {
        zero + media.grid.origin_x_mm
    };
    if strip <= NOISE_MM {
        return None;
    }
    // A strip wider than the roll leaves nothing to cut.
    let lost = strip.min(width_mm);
    Some(if mirrored {
        let end = width_mm + strip;
        Unreached {
            body: Rect::new(strip, 0.0, end, length_mm),
            reached: Rect::new(strip, 0.0, end - lost, length_mm),
        }
    } else {
        let end = width_mm - strip;
        Unreached {
            body: Rect::new(-strip, 0.0, end, length_mm),
            reached: Rect::new(lost - strip, 0.0, end, length_mm),
        }
    })
}

/// The lines that fall to the right, `gap` apart across, in `r`: the hatch
/// of what cannot be reached, for the canvas and the pictures. They are
/// counted from `from`, so the strips of one mat fit together.
pub fn hatch(r: Rect, from: Point, gap: f64) -> Vec<[Point; 2]> {
    if r.width() <= 0.0 || r.height() <= 0.0 || gap <= 0.0 {
        return Vec::new();
    }
    // Each line has one x - y.
    let zero = from.x - from.y;
    let first = ((r.x0 - r.y1 - zero) / gap).ceil() as i64;
    let last = ((r.x1 - r.y0 - zero) / gap).floor() as i64;
    (first..=last)
        .map(|i| zero + i as f64 * gap)
        .map(|k| {
            let (a, b) = (r.x0.max(r.y0 + k), r.x1.min(r.y1 + k));
            [Point::new(a, a - k), Point::new(b, b - k)]
        })
        .filter(|[a, b]| b.x > a.x)
        .collect()
}

/// What there is to say of `cuts`, the box of what is cut of a job, on the
/// roll `lies`: that it goes past the edge of the material. `cuts` is taken
/// where the job really lies, after it moved to the origin. Not for a mat:
/// there the cutting area ends before the reach does.
pub fn beside(cuts: Rect, lies: &Unreached) -> Option<String> {
    let start = lies.across()?;
    let over = (lies.body.x0 - cuts.x0).max(cuts.x1 - lies.body.x1);
    // Never less than it is, but a size read from a file is a few 0.00001 mm
    // off, and that is no further tenth.
    let up = (((over - 0.001) * 10.0).ceil() / 10.0).max(0.0);
    (over > NOISE_MM).then(|| {
        format!(
            "This goes {} past the edge of the roll. The plotter starts {start}.",
            tenths(up)
        )
    })
}

/// [`beside`] for a job that cuts `cuts` on the medium `media_id` of
/// `plotter`, with the roll width of the job; `None` on a mat.
pub(crate) fn note(
    plotter: &PlotterProfile,
    media_id: &str,
    roll_width_mm: Option<f64>,
    cuts: Option<Bounds>,
) -> Option<String> {
    let cuts = cuts?;
    let media = plotter.media.iter().find(|m| m.id == media_id)?;
    let area = plotter.cutting_area_for(media_id, roll_width_mm)?;
    let lies = on_roll(plotter, media, area.x0 + area.x1, cuts.y1)?;
    beside(Rect::new(cuts.x0, cuts.y0, cuts.x1, cuts.y1), &lies)
}

/// [`note`] for the cuts of `step` in `job`, on the preset its bytes were made
/// for.
fn note_of_step(job: &FrozenJob, step: &FrozenStep) -> Option<String> {
    let width = job.roll_width_mm;
    note(job.made_for(), &job.mat_id, width, step.bounds)
}

/// The notes of the steps of `job`. In a job of several steps each names its
/// step, and steps that would say the same share one.
pub(crate) fn notes_of(job: &FrozenJob) -> Vec<String> {
    let mut said: Vec<(String, Vec<&str>)> = Vec::new();
    for step in &job.steps {
        let Some(note) = note_of_step(job, step) else {
            continue;
        };
        let name = step.step.name.as_str();
        match said.iter_mut().find(|(n, _)| *n == note) {
            // The runs of a force ladder may have the name of their step.
            Some((_, names)) if names.contains(&name) => {}
            Some((_, names)) => names.push(name),
            None => said.push((note, vec![name])),
        }
    }
    let one = job.steps.len() == 1;
    said.into_iter()
        .map(|(note, names)| match one {
            true => note,
            false => format!("{}: {note}", names.join(", ")),
        })
        .collect()
}

/// What the plans of the steps of `job` say, with its notes as [`notes_of`]
/// has them.
pub(crate) fn warnings_of(job: &FrozenJob) -> Vec<String> {
    let mut all = Vec::new();
    for step in &job.steps {
        let own = note_of_step(job, step);
        let others = step.summary.warnings.iter();
        all.extend(others.filter(|w| Some(*w) != own.as_ref()).cloned());
    }
    all.extend(notes_of(job));
    all
}
