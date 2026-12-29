//! The samples: one line in each hand, for whoever shows a list of hands.
//! Strokes are read from the disk or written with the model on threads of
//! their own, only for hands that show, and kept while FlatCraft runs. One
//! is written at a time, and it gives way to everybody who writes.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::Duration;

use egui::{Rect, Ui, pos2};
use flatcraft_engine::handwriting::hands::{self, HandId, SAMPLE_WORDS};
use flatcraft_engine::handwriting::{Handwriter, Pace, Strokes, own, sample};
use flatcraft_engine::prefs::HandwritingPrefs;

use crate::ui::theme::Tokens;
use crate::ui::{lines, metrics};

/// The thread that reads or writes a sample.
const SAMPLER: &str = "flatcraft-handwriting-sample";
/// How often a list looks how far they are.
pub(super) const LOOK: Duration = Duration::from_millis(100);

const INTERNAL: &str = "FlatCraft hit an internal error.";

/// Whose sample: `None` is the built-in hand.
type Of = Option<HandId>;

/// How far a sample is.
enum Line {
    /// Its file is not read yet.
    New,
    Reads(Receiver<Option<Strokes>>),
    /// There is no file: it waits for its turn to be written.
    Waits,
    Writes(Arc<Pace>, Receiver<Result<Strokes, String>>),
    Done(Result<Strokes, String>),
}

/// What there is to show of a sample.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Shown<'a> {
    Strokes(&'a Strokes),
    /// It is written right now.
    Writes,
    /// It comes later.
    Waits,
    /// There is none, for this reason.
    None(&'a str),
}

/// The samples of all hands.
#[derive(Default)]
pub struct Samples {
    lines: BTreeMap<Of, Line>,
    /// The ones somebody looked at in this frame.
    seen: BTreeSet<Of>,
}

impl std::fmt::Debug for Samples {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Samples")
            .field("busy", &self.busy())
            .finish_non_exhaustive()
    }
}

impl Drop for Line {
    fn drop(&mut self) {
        if let Self::Writes(pace, _) = self {
            pace.stop();
        }
    }
}

impl Samples {
    /// A thread reads or writes one.
    pub fn busy(&self) -> bool {
        let works = |l: &Line| matches!(l, Line::Reads(_) | Line::Writes(..));
        self.lines.values().any(works)
    }

    /// The strokes of the sample of `of`, once they are there.
    pub fn strokes(&self, of: Option<&HandId>) -> Option<&Strokes> {
        match self.lines.get(&of.cloned())? {
            Line::Done(Ok(strokes)) => Some(strokes),
            _ => None,
        }
    }

    /// Keeps the sample that came with a hand that was just added.
    pub(crate) fn put(&mut self, id: &HandId, strokes: Strokes) {
        self.lines.insert(Some(id.clone()), Line::Done(Ok(strokes)));
    }

    /// Forgets the samples of hands that are not in `list` any more, and
    /// tries those again that could not be written.
    pub(crate) fn follow(&mut self, list: &HandwritingPrefs) {
        self.lines.retain(|of, line| {
            let there = of.as_ref().is_none_or(|id| list.find(id).is_some());
            there && !matches!(line, Line::Done(Err(_)))
        });
    }

    /// Forgets why the hand `id` had no sample: its model is another one now.
    pub(crate) fn again(&mut self, id: &HandId) {
        self.lines.remove(&Some(id.clone()));
    }

    /// Tries those again that could not be written: somebody opens a list.
    pub(crate) fn try_again(&mut self) {
        (self.lines).retain(|_, line| !matches!(line, Line::Done(Err(_))));
    }

    /// The sample of the hand `of` (`None` for the built-in one), for a list
    /// that shows it in this frame. The first look starts the work.
    pub(crate) fn look(
        &mut self,
        ctx: &egui::Context,
        config_dir: &Path,
        handwriter: &Arc<Handwriter>,
        of: Option<&HandId>,
    ) -> Shown<'_> {
        let key = of.cloned();
        self.seen.insert(key.clone());
        let writes = |l: &Line| matches!(l, Line::Writes(..));
        let pen_free = !self.lines.values().any(writes);
        let line = self.lines.entry(key).or_insert(Line::New);
        if let Some(next) = step(line, ctx, config_dir, handwriter, of, pen_free) {
            *line = next;
        }
        if !matches!(line, Line::Done(_)) {
            ctx.request_repaint_after(LOOK);
        }
        match line {
            Line::Done(Ok(strokes)) => Shown::Strokes(strokes),
            Line::Done(Err(why)) => Shown::None(why),
            Line::Writes(..) => Shown::Writes,
            _ => Shown::Waits,
        }
    }

    /// The frame is drawn. A sample nobody looks at any more stops. One that
    /// is done stays.
    pub(crate) fn drawn(&mut self) {
        let seen = std::mem::take(&mut self.seen);
        self.lines
            .retain(|of, line| matches!(line, Line::Done(_)) || seen.contains(of));
    }
}

/// What `line` is next, `None` when it stays.
fn step(
    line: &Line,
    ctx: &egui::Context,
    config_dir: &Path,
    handwriter: &Arc<Handwriter>,
    of: Option<&HandId>,
    pen_free: bool,
) -> Option<Line> {
    match line {
        Line::New => Some(match of {
            None => Line::Waits,
            Some(id) => reads(ctx, config_dir, id),
        }),
        Line::Reads(rx) => match rx.try_recv() {
            Ok(Some(strokes)) => Some(Line::Done(Ok(strokes))),
            Ok(None) | Err(TryRecvError::Disconnected) => Some(Line::Waits),
            Err(TryRecvError::Empty) => None,
        },
        Line::Waits if pen_free => writes(ctx, config_dir, handwriter, of),
        Line::Writes(pace, rx) => match rx.try_recv() {
            // Somebody else took the turn: it comes later.
            Ok(_) if pace.is_stopped() => Some(Line::Waits),
            Ok(end) => Some(Line::Done(end)),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(Line::Done(Err(INTERNAL.into()))),
        },
        Line::Waits | Line::Done(_) => None,
    }
}

fn reads(ctx: &egui::Context, config_dir: &Path, id: &HandId) -> Line {
    let (tx, rx) = mpsc::channel();
    let (frame, folder, id) = (ctx.clone(), config_dir.to_path_buf(), id.clone());
    match thread(move || {
        let _ = tx.send(hands::load_sample(&folder, &id));
        frame.request_repaint();
    }) {
        Ok(()) => Line::Reads(rx),
        Err(why) => Line::Done(Err(why)),
    }
}

/// `None` while somebody else writes.
fn writes(
    ctx: &egui::Context,
    config_dir: &Path,
    handwriter: &Arc<Handwriter>,
    of: Option<&HandId>,
) -> Option<Line> {
    let turn = handwriter.take_for_sample().ok()?;
    let pace = turn.pace();
    let (tx, rx) = mpsc::channel();
    let (frame, folder, id) = (ctx.clone(), config_dir.to_path_buf(), of.cloned());
    let started = thread(move || {
        let file = id.as_ref().map(|id| own::path(&folder, id));
        let line = sample(&turn, file.as_deref(), SAMPLE_WORDS);
        // The turn is free before the window hears of it.
        drop(turn);
        if let (Some(id), Ok(strokes)) = (&id, &line) {
            // Without the file it is written again another time.
            let _ = hands::keep_sample(&folder, id, strokes);
            // The hand was removed meanwhile, and its sample goes with it.
            if !own::path(&folder, id).exists() {
                own::sweep(&folder);
            }
        }
        let _ = tx.send(line.map_err(|e| crate::ui::handwriting::reason(&e)));
        frame.request_repaint();
    });
    Some(match started {
        Ok(()) => Line::Writes(pace, rx),
        Err(why) => Line::Done(Err(why)),
    })
}

fn thread(work: impl FnOnce() + Send + 'static) -> Result<(), String> {
    let spawned = std::thread::Builder::new().name(SAMPLER.into()).spawn(work);
    match spawned {
        Ok(_) => Ok(()),
        Err(e) => Err(format!("FlatCraft could not start: {e}")),
    }
}

/// The strokes as large as fits into `rect`, at its left and in the middle
/// of its height. A capital letter gets no higher than `SPACE_24`.
pub(crate) fn paint(ui: &Ui, rect: Rect, strokes: &Strokes, t: &Tokens) {
    let points = || strokes.paths.iter().flatten();
    let finite = |p: &&[f64; 2]| p[0].is_finite() && p[1].is_finite();
    let mut ink = Rect::NOTHING;
    for p in points().filter(finite) {
        ink.extend_with(pos2(p[0] as f32, p[1] as f32));
    }
    if !ink.is_finite() {
        return;
    }
    let fit = |room: f32, needs: f32| room / needs.max(f32::EPSILON);
    let scale = fit(rect.width(), ink.width())
        .min(fit(rect.height(), ink.height()))
        .min(metrics::SPACE_24);
    let top = rect.center().y - ink.height() * scale / 2.0;
    let pen = egui::Stroke::new(1.5, t.text);
    for stroke in strokes.paths.iter() {
        let mut line: Vec<egui::Pos2> = (stroke.iter().filter(finite))
            .map(|p| {
                pos2(
                    rect.left() + (p[0] as f32 - ink.left()) * scale,
                    top + (p[1] as f32 - ink.top()) * scale,
                )
            })
            .collect();
        line.dedup();
        match line[..] {
            [] => {}
            [dot] => {
                ui.painter().circle_filled(dot, pen.width / 2.0, pen.color);
            }
            _ => {
                ui.painter().add(lines::line(line, false, pen));
            }
        }
    }
}
