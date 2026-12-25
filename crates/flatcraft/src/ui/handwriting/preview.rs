//! The finished lines of a handwriting that is written now, where they will
//! be: placed as the engine places them. Lines that are still to come keep
//! the room their old strokes take, or an estimate for new words. Only drawn, in Layout; the document has the old
//! writing until the whole new one is stored.

use std::sync::Arc;

use egui::{Color32, Pos2, Stroke};
use flatcraft_core::text::Align;
use flatcraft_core::transform::Transform;
use flatcraft_engine::handwriting::{
    Fit, Placed, Seat, Strokes, estimate, kept_box, on_mat, place, strokes_of,
};
use kurbo::{Affine, Point, Rect};

use super::Running;
use crate::ui::canvas::{self, CanvasView};
use crate::ui::offset_card::object_of;
use crate::ui::prepare::{ObjView, Snapshot};
use crate::ui::theme::Tokens;

/// What the canvas draws, and what it leaves out for it.
#[derive(Debug, Clone)]
pub struct Preview {
    /// The strokes of each line on their page. A line still to come has
    /// none.
    pub placed: Arc<Placed>,
    /// Where the page lies on the mat: once for the object, for each of its
    /// linked copies and for the projections of them.
    pub spots: Vec<Spot>,
    /// The old writing at those places, and the outlines made from it.
    pub hidden: Vec<u64>,
}

/// One place of the writing.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Spot {
    /// The object there; `None` for a new one.
    pub object: Option<u64>,
    /// From the page to the mat, mm.
    pub place: Affine,
}

impl Preview {
    /// The strokes of the line at `line` at `spot`, on the mat in mm.
    pub fn strokes(&self, spot: &Spot, line: usize) -> Vec<Vec<Point>> {
        let at = |p: &[f64; 2]| spot.place * Point::new(p[0], p[1]);
        let strokes = self.placed.lines.get(line).into_iter().flatten();
        strokes.map(|s| s.iter().map(at).collect()).collect()
    }
}

/// What the places of the strokes on their page depend on.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Key {
    writing: u64,
    done: usize,
    fit: Fit,
    line_spacing: f64,
    align: Align,
}

/// The strokes as placed last: placed again only when a line is finished
/// or the box or a setting changed.
#[derive(Debug, Default)]
pub struct Cache {
    placed: Option<(Key, Arc<Placed>)>,
    /// How many times they were placed.
    pub(super) made: usize,
}

impl Cache {
    /// `old` gives the lines the object has, their words and strokes: the
    /// same words take about the same room again.
    fn placed(
        &mut self,
        key: Key,
        run: &Running<'_>,
        old: impl FnOnce() -> Vec<(String, Strokes)>,
    ) -> Arc<Placed> {
        if let Some((k, placed)) = &self.placed
            && *k == key
        {
            return Arc::clone(placed);
        }
        let old = old();
        let room = |words: &String| {
            let same = old.iter().find(|(w, _)| w == words);
            same.map_or_else(|| estimate(words), |(_, strokes)| strokes.clone())
        };
        let lines = run.done.iter().zip(run.words);
        let lines: Vec<Strokes> = lines
            .map(|(done, words)| done.clone().unwrap_or_else(|| room(words)))
            .collect();
        let mut placed = place(&lines, key.line_spacing, key.align, key.fit);
        // Those still to come only keep their room.
        for (strokes, done) in placed.lines.iter_mut().zip(run.done) {
            if done.is_none() {
                strokes.clear();
            }
        }
        let placed = Arc::new(placed);
        self.made += 1;
        self.placed = Some((key, Arc::clone(&placed)));
        placed
    }
}

/// The objects of `snap` that change with the handwriting `id`: itself, its
/// linked copies and the projections of them; and those made from it: their
/// outlines, with the projections of those.
fn family(snap: &Snapshot, id: u64) -> (Vec<&ObjView>, Vec<u64>) {
    let group = snap.object(id).and_then(|o| o.link_group);
    let with_projections = |mut ids: Vec<u64>| {
        for o in &snap.objects {
            if o.projection.is_some_and(|p| ids.contains(&p)) && !ids.contains(&o.id) {
                ids.push(o.id);
            }
        }
        ids
    };
    let copies = snap.objects.iter().map(|o| (o.id, o.link_group));
    let same = copies
        .filter(|(o, g)| *o == id || (group.is_some() && *g == group))
        .map(|(o, _)| o);
    let same = with_projections(same.collect());
    let outlines = same.iter().filter_map(|id| snap.links.by_source.get(id));
    let outlines = with_projections(outlines.flatten().copied().collect());
    let views = same.iter().filter_map(|id| snap.object(*id)).collect();
    (views, outlines)
}

/// What the canvas draws of `run` now. `None` until its first line is
/// finished or kept, in another document, and once `snap` has the stored
/// writing with its shape. Until then it follows what else happens to the
/// object; something else in its place, after an undo for example, ends it.
pub fn preview(run: &Running<'_>, snap: &Snapshot, cache: &mut Cache) -> Option<Preview> {
    if run.doc_id != snap.doc_id || run.done.iter().all(Option::is_none) {
        return None;
    }
    let landed = run.landed.as_ref().map(|l| l.object);
    let (views, outlines) = match run.object.or(landed) {
        Some(id) => family(snap, id),
        None => Default::default(),
    };
    let ids = views.iter().map(|o| o.id).chain(outlines);
    let mut hidden: Vec<u64> = ids.collect();
    hidden.sort_unstable();
    hidden.dedup();
    // The object has it already, only its shape is still built.
    let stored = run.landed.as_ref().filter(|l| snap.doc_rev >= l.doc_rev);
    if let Some(l) = stored {
        let builds = |id: &u64| snap.object(*id).is_some_and(|o| o.shapes_pending);
        let same = |o: &ObjView| Arc::ptr_eq(&o.geometry, &l.geometry);
        if !snap.object(l.object).is_some_and(same) || !hidden.iter().any(builds) {
            return None;
        }
    }

    let object = run.object.or(stored.map(|l| l.object));
    let (seats, fit, line_spacing, align) = match (object, run.at) {
        (Some(id), _) => {
            let o = object_of(snap.object(id)?);
            let h = o.handwriting.as_ref()?;
            let fit = match run.size_mm {
                Some(size) if stored.is_none() => Fit::Size(size),
                // Once it is stored, its box says how large it is.
                _ => {
                    let (width, height) = kept_box(&o);
                    Fit::Box { width, height }
                }
            };
            let shown = views.iter().filter(|o| o.shown());
            let seats = shown.map(|o| (Some(o.id), Seat::of(&object_of(o))));
            (seats.collect(), fit, h.line_spacing, h.align)
        }
        (None, Some(at)) => {
            let seat = Seat {
                transform: Transform::default(),
                local_bounds: Rect::ZERO,
                frame: Rect::ZERO,
                baseline: None,
                at: Some(at),
            };
            let d = snap.handwriting_defaults;
            let fit = Fit::Size(run.size_mm.unwrap_or(d.size_mm));
            (vec![(None, seat)], fit, d.line_spacing, d.align)
        }
        (None, None) => return None,
    };
    let key = Key {
        writing: run.number,
        done: run.done.iter().flatten().count(),
        fit,
        line_spacing: run.line_spacing.unwrap_or(line_spacing),
        align: run.align.unwrap_or(align),
    };
    let old = || {
        let o = object.and_then(|id| snap.object(id)).map(object_of);
        let lines = o.and_then(|o| {
            let words = o
                .handwriting
                .as_ref()?
                .lines
                .iter()
                .map(|l| l.words.clone());
            Some(words.zip(strokes_of(&o)?).collect())
        });
        lines.unwrap_or_default()
    };
    let placed = cache.placed(key, run, old);
    let ink = placed.ink();
    let spots = seats
        .into_iter()
        .map(|(object, seat)| Spot {
            object,
            place: on_mat(seat, &placed, &fit).affine(ink),
        })
        .collect();
    Some(Preview {
        placed,
        spots,
        hidden,
    })
}

/// How the lines at the place of `o` are drawn.
struct Look {
    /// In the colour of its step and whole; else in its own and dashed.
    cut: bool,
    strength: f32,
}

/// As `o` itself is drawn, but in full when an outline greys it, as that
/// one is hidden for them.
fn look(snap: &Snapshot, t: &Tokens, o: &ObjView) -> Look {
    let waits = snap.inside.as_ref().is_some_and(|v| v.id != o.id);
    let cut = o.is_cut() || (o.is_greyed() && !o.overflow);
    let own = match (waits, cut) {
        (true, _) => 0.35,
        (false, true) => 1.0,
        (false, false) => 0.6,
    };
    Look {
        cut: cut && !waits,
        strength: own * canvas::step_alpha(snap, t, o),
    }
}

/// Draws `p` as each object is drawn, moved by the drag of the
/// object that `extra` gives.
pub(crate) fn draw(
    painter: &egui::Painter,
    snap: &Snapshot,
    view: &CanvasView,
    t: &Tokens,
    mat_rgb: [u8; 3],
    p: &Preview,
    extra: impl Fn(u64) -> Option<Affine>,
) {
    let tints = canvas::Tints::default();
    for spot in &p.spots {
        let drag = spot.object.and_then(&extra);
        let (colour, whole): (Color32, bool) = match spot.object.and_then(|id| snap.object(id)) {
            Some(o) => {
                let look = look(snap, t, o);
                let own = o.shape.lines.first().and_then(|l| l.colour);
                let ground = canvas::Ground::of(snap, o, drag, t, mat_rgb);
                let colour = ground.line_colour(snap, o, t, &tints, look.cut, own);
                (colour.gamma_multiply(look.strength), look.cut)
            }
            // A new one goes into the active step.
            None => {
                let step = snap.step_colour(snap.active_step.0);
                (canvas::step_rgb(t, step, mat_rgb), true)
            }
        };
        let line = Stroke::new(1.25, colour);
        let place = drag.unwrap_or(Affine::IDENTITY) * spot.place;
        for stroke in p.placed.lines.iter().flatten() {
            let pts: Vec<Pos2> = stroke
                .iter()
                .map(|p| view.mm_to_screen(place * Point::new(p[0], p[1])))
                .collect();
            if whole {
                painter.add(crate::ui::lines::line(pts, false, line));
            } else {
                painter.extend(canvas::uncut_line(&pts, line));
            }
        }
    }
}

/// The kept box is shown when it is larger than the ink by more than this,
/// in mm and as a share of the ink. With less its dashes would lie right
/// beside the selection.
const ROOM_MM: f64 = 1.0;
const ROOM_SHARE: f64 = 1.1;

/// Draws the box the selected handwriting is fitted into, dashed, where its
/// ink does not fill it: the next words get that room. Nothing to grab.
/// `drag` is where a running drag has an object.
pub fn draw_kept_box(
    painter: &egui::Painter,
    snap: &Snapshot,
    view: &CanvasView,
    t: &Tokens,
    mat_rgb: [u8; 3],
    drag: impl Fn(u64) -> Option<Affine>,
) {
    let tints = canvas::Tints::default();
    let [red, green, blue, _] = t.text_dim.to_array();
    for o in snap
        .selected()
        .filter(|o| o.shown() && o.handwriting.is_some())
    {
        let object = object_of(o);
        let (width, height) = kept_box(&object);
        let ink = o.local_bounds;
        let more = |kept: f64, ink: f64| kept > ink + ROOM_MM && kept > ink * ROOM_SHARE;
        if !more(width, ink.width() * o.transform.scale_x.abs())
            && !more(height, ink.height() * o.transform.scale_y.abs())
        {
            continue;
        }
        // The mat stays light in the dark theme.
        let ground = canvas::Ground::of(snap, o, drag(o.id), t, mat_rgb);
        let dim = Some([red, green, blue]);
        let stroke = Stroke::new(1.0, ground.line_colour(snap, o, t, &tints, false, dim));
        let place = drag(o.id).unwrap_or_default() * o.transform.affine(o.local_bounds);
        let b = object.anchor_frame();
        let corners = [(b.x0, b.y0), (b.x1, b.y0), (b.x1, b.y1), (b.x0, b.y1)]
            .map(|p| view.mm_to_screen(place * Point::from(p)));
        for i in 0..4 {
            let side = [corners[i], corners[(i + 1) % 4]];
            painter.extend(canvas::uncut_line(&side, stroke));
        }
    }
}
