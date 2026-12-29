//! The thread behind the questions of an import: it looks into the files, one
//! after the other, then draws the small pictures that are in sight. Each
//! picture is drawn once, into an image.

use std::collections::VecDeque;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, mpsc};

use egui::{Color32, ColorImage};
use flatcraft_core::colour;
use flatcraft_engine::import_look::{self, ColouredLines, Entry, Looked, Picture, Usable};

/// What the thread is about to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step<'a> {
    /// Look into this file.
    Look(&'a Path),
    /// Draw this entry of the file.
    Picture(&'a Path, Entry),
}

/// Called before each step on the thread (tests).
pub type Hook = Arc<dyn Fn(Step<'_>) + Send + Sync>;

/// The colours a picture is drawn for.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Paper {
    /// What it may lie on.
    pub grounds: [Color32; 2],
    /// For lines without a colour of their own.
    pub ink: Color32,
}

/// A picture that is wanted.
#[derive(Debug, Clone, PartialEq)]
pub struct Want {
    pub file: usize,
    /// How often the file was looked at.
    pub round: u32,
    pub path: PathBuf,
    pub entry: Entry,
    /// Its longer side.
    pub px: u32,
    /// How wide a line is, in pixels.
    pub line: f32,
    pub paper: Paper,
}

/// What came of an entry.
#[derive(Debug, Clone)]
pub enum Drawn {
    Image {
        image: ColorImage,
        /// How large the lines are, as a part of the page's width.
        drawn: [f32; 2],
    },
    Empty {
        only_pictures: bool,
    },
    /// Too detailed, or it cannot be read: the reason.
    Failed(String),
    /// The file cannot be read now: the reason.
    Unread(String),
}

#[derive(Debug)]
pub enum Said {
    Looked {
        file: usize,
        looked: Looked,
    },
    Drawn {
        file: usize,
        round: u32,
        entry: Entry,
        drawn: Drawn,
    },
    /// Something went wrong with a look, or with the picture of an entry of
    /// this round. The thread goes on.
    Broke {
        file: usize,
        page: Option<(u32, Entry)>,
    },
}

#[derive(Debug, Default)]
struct Queue {
    looks: VecDeque<(usize, PathBuf)>,
    wants: Vec<Want>,
}

#[derive(Default)]
struct Shared {
    stop: AtomicBool,
    queue: Mutex<Queue>,
    wake: Condvar,
}

impl Shared {
    fn queue(&self) -> MutexGuard<'_, Queue> {
        self.queue.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn stopped(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }
}

/// The thread. Dropping it stops the thread after the step it is in and
/// throws away what that gives; nobody waits for it.
pub struct Worker {
    shared: Arc<Shared>,
    pub said: mpsc::Receiver<Said>,
}

impl std::fmt::Debug for Worker {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Worker")
            .field("queue", &self.shared.queue())
            .finish_non_exhaustive()
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        // Under the lock, so the thread is not just about to wait.
        let _queue = self.shared.queue();
        self.shared.stop.store(true, Ordering::Relaxed);
        self.shared.wake.notify_all();
    }
}

impl Worker {
    /// Starts the thread; `usable` is the room on the mat or roll.
    pub fn start(
        ctx: &egui::Context,
        usable: Option<Usable>,
        hook: Option<Hook>,
    ) -> std::io::Result<Self> {
        let shared = Arc::new(Shared::default());
        let (tx, said) = mpsc::channel();
        let (its, ctx) = (Arc::clone(&shared), ctx.clone());
        std::thread::Builder::new()
            .name("flatcraft-import-look".into())
            .spawn(move || run(&its, &tx, &ctx, usable, hook))?;
        Ok(Self { shared, said })
    }

    /// Looks into the file `file` at `path`, before any picture.
    pub fn look(&self, file: usize, path: PathBuf) {
        self.shared.queue().looks.push_back((file, path));
        self.shared.wake.notify_all();
    }

    /// Draws `wants`, the first one first. Gives back what was wanted before
    /// and was not begun: it is not drawn unless it is wanted again.
    pub fn want(&self, wants: impl FnOnce(&[Want]) -> Vec<Want>) {
        let mut queue = self.shared.queue();
        let before = std::mem::take(&mut queue.wants);
        queue.wants = wants(&before);
        if !queue.wants.is_empty() {
            self.shared.wake.notify_all();
        }
    }
}

enum Next {
    Look(usize, PathBuf),
    Draw(Want),
}

/// The next step; waits for one. `None` when the window is gone.
fn next(shared: &Shared) -> Option<Next> {
    let mut queue = shared.queue();
    loop {
        if shared.stopped() {
            return None;
        }
        if let Some((file, path)) = queue.looks.pop_front() {
            return Some(Next::Look(file, path));
        }
        if !queue.wants.is_empty() {
            return Some(Next::Draw(queue.wants.remove(0)));
        }
        queue = shared
            .wake
            .wait(queue)
            .unwrap_or_else(PoisonError::into_inner);
    }
}

fn run(
    shared: &Shared,
    said: &mpsc::Sender<Said>,
    ctx: &egui::Context,
    usable: Option<Usable>,
    hook: Option<Hook>,
) {
    let begin = |step: Step<'_>| {
        if let Some(hook) = &hook {
            hook(step);
        }
    };
    // One loop for all pictures: a file is opened once for all its pages.
    import_look::reading(|reader| {
        while let Some(next) = next(shared) {
            let broke = match &next {
                Next::Look(file, _) => Said::Broke {
                    file: *file,
                    page: None,
                },
                Next::Draw(want) => Said::Broke {
                    file: want.file,
                    page: Some((want.round, want.entry)),
                },
            };
            let step = || match next {
                Next::Look(file, path) => {
                    begin(Step::Look(&path));
                    import_look::look(&path, usable, &shared.stop)
                        .map(|looked| Said::Looked { file, looked })
                }
                Next::Draw(want) => {
                    begin(Step::Picture(&want.path, want.entry));
                    reader
                        .picture(&want.path, want.entry, want.px, &shared.stop)
                        .map(|picture| Said::Drawn {
                            file: want.file,
                            round: want.round,
                            entry: want.entry,
                            drawn: drawn(picture, &want),
                        })
                }
            };
            let answer = catch_unwind(AssertUnwindSafe(step)).unwrap_or(Some(broke));
            // `None` only when it was stopped.
            let Some(answer) = answer else { return };
            if said.send(answer).is_err() {
                return;
            }
            ctx.request_repaint();
        }
    });
}

fn drawn(picture: Picture, want: &Want) -> Drawn {
    match picture {
        Picture::Lines(lines) => match image(&lines, want.line, &want.paper) {
            Some(image) => Drawn::Image {
                image,
                drawn: size_on_page(&lines),
            },
            None => Drawn::Failed("There is no picture of this page.".into()),
        },
        Picture::Empty { only_pictures } => Drawn::Empty { only_pictures },
        Picture::TooDetailed(why) | Picture::Failed(why) => Drawn::Failed(why),
        Picture::Unread(why) => Drawn::Unread(why),
    }
}

/// Width and height of all lines together, as parts of the page's width.
fn size_on_page(lines: &ColouredLines) -> [f32; 2] {
    let [left, _, right, _] = lines.page;
    let width = (right - left).max(f32::EPSILON);
    let points = || lines.lines.iter().flat_map(|l| &l.points);
    [0, 1].map(|axis| {
        let along = || points().map(|p| p[axis]);
        let extent = along().fold(f32::MIN, f32::max) - along().fold(f32::MAX, f32::min);
        extent.max(0.0) / width
    })
}

/// `c`, or the tint of it nearest to it that reads at 3:1 on the paper: a
/// dark blue on a dark page stays blue. Black and greys that do not read
/// become the ink.
fn readable(c: [u8; 3], paper: &Paper) -> [u8; 3] {
    const STEPS: u32 = 20;
    let ink = [paper.ink.r(), paper.ink.g(), paper.ink.b()];
    let reads = |c: &[u8; 3]| {
        (paper.grounds.iter()).all(|g| colour::contrast_ratio(*c, [g.r(), g.g(), g.b()]) >= 3.0)
    };
    let tint = |i: u32| {
        let part = f64::from(i) / f64::from(STEPS);
        [0, 1, 2].map(|k| (f64::from(c[k]) * (1.0 - part) + f64::from(ink[k]) * part).round() as u8)
    };
    let grey = c.iter().max().unwrap_or(&0) - c.iter().min().unwrap_or(&0) < 30;
    match reads(&c) {
        true => c,
        false if grey => ink,
        false => (1..STEPS).map(tint).find(reads).unwrap_or(ink),
    }
}

/// How wide the lines are drawn, at most `width`: thinner the more of them
/// there are, else a page of small text is one black block.
fn fine(lines: &ColouredLines, width: f32) -> f32 {
    /// The part of the drawing its lines may cover.
    const INK: f32 = 0.3;
    /// Thinner ones are hard to see.
    const THINNEST: f32 = 0.3;
    let mut length = 0.0;
    for line in &lines.lines {
        for p in line.points.windows(2) {
            length += (p[1][0] - p[0][0]).hypot(p[1][1] - p[0][1]);
        }
    }
    let points = || lines.lines.iter().flat_map(|l| &l.points);
    let extent = [0, 1].map(|axis| {
        let along = || points().map(|p| p[axis]);
        (along().fold(f32::MIN, f32::max) - along().fold(f32::MAX, f32::min)).max(width)
    });
    let room = INK * extent[0] * extent[1] / length.max(f32::EPSILON);
    room.min(width).max(THINNEST.min(width))
}

/// The lines drawn on nothing, at most `width` pixels wide, each in its
/// colour or in one like it that reads on the paper.
fn image(lines: &ColouredLines, width: f32, paper: &Paper) -> Option<ColorImage> {
    // Half a line's width of room on each side.
    let room = width.max(1.0);
    let [w, h] = lines.size.map(|v| (v + 2.0 * room).ceil().max(1.0) as u32);
    let mut pixmap = tiny_skia::Pixmap::new(w, h)?;
    let mut paint = tiny_skia::Paint {
        anti_alias: true,
        ..Default::default()
    };
    let stroke = tiny_skia::Stroke {
        width: fine(lines, width),
        line_cap: tiny_skia::LineCap::Round,
        line_join: tiny_skia::LineJoin::Round,
        ..Default::default()
    };
    let ink = |colour: Option<[u8; 3]>| match colour {
        Some(c) => readable(c, paper),
        None => [paper.ink.r(), paper.ink.g(), paper.ink.b()],
    };
    // Lines of one colour that follow each other are one path.
    for same in lines.lines.chunk_by(|a, b| a.colour == b.colour) {
        let mut path = tiny_skia::PathBuilder::new();
        for line in same {
            let mut points = line.points.iter();
            if let Some([x, y]) = points.next() {
                path.move_to(*x, *y);
            }
            for [x, y] in points {
                path.line_to(*x, *y);
            }
            if line.points.len() > 2 && line.points.first() == line.points.last() {
                path.close();
            }
        }
        let [r, g, b] = ink(same[0].colour);
        paint.set_color_rgba8(r, g, b, 255);
        if let Some(path) = path.finish() {
            let shift = tiny_skia::Transform::from_translate(room, room);
            pixmap.stroke_path(&path, &paint, &stroke, shift, None);
        }
    }
    Some(ColorImage::from_rgba_premultiplied(
        [w as usize, h as usize],
        pixmap.data(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use flatcraft_engine::import_look::ColouredLine;

    #[test]
    fn a_line_reads_on_its_paper() {
        let line = |y: f32, colour| ColouredLine {
            colour,
            points: vec![[0.0, y], [40.0, y]],
        };
        let lines = ColouredLines {
            size: [40.0, 40.0],
            page: [0.0, 0.0, 40.0, 40.0],
            lines: vec![
                line(5.0, Some([0, 0, 0])),
                line(20.0, Some([255, 0, 0])),
                line(35.0, None),
            ],
        };
        let paper = Paper {
            grounds: [Color32::from_gray(20), Color32::from_gray(30)],
            ink: Color32::from_gray(230),
        };
        let image = image(&lines, 3.0, &paper).unwrap();
        let at = |y: usize| {
            let c = image[(20, y + 3)];
            [c.r(), c.g(), c.b()]
        };
        for y in [5, 20, 35] {
            let ratio = colour::contrast_ratio(at(y), [30, 30, 30]);
            assert!(ratio >= 2.9, "{:?} at {y}: {ratio}", at(y));
        }
        assert_eq!(at(35), [230, 230, 230]);
        let [r, g, b] = readable([20, 40, 160], &paper);
        assert_eq!(readable([10, 10, 10], &paper), [230, 230, 230]);
        assert!(b > r + 60 && b > g + 40, "still blue: {r} {g} {b}");
        assert_eq!(size_on_page(&lines), [1.0, 0.75]);
    }

    #[test]
    fn many_lines_are_drawn_thinner() {
        let lines = |n: usize| ColouredLines {
            size: [100.0, 100.0],
            page: [0.0, 0.0, 100.0, 100.0],
            lines: (0..n)
                .map(|i| ColouredLine {
                    colour: None,
                    points: vec![[0.0, i as f32 * 100.0 / n as f32], [100.0, 0.0]],
                })
                .collect(),
        };
        assert_eq!(fine(&lines(5), 2.0), 2.0);
        assert!(fine(&lines(50), 2.0) < 1.0);
        assert_eq!(fine(&lines(5000), 2.0), 0.3);
    }
}
