//! The pictures of jobs as the window shows them: small in the rows of a
//! list ([`RowPictures`]), and one large one at a time ([`OnePicture`])
//! for the card that shows while the mouse rests on a row's picture
//! ([`hover_card`]), for the details of a job and for the preview in Jobs.
//!
//! Every picture is read and decoded on a thread of its own, so a folder
//! on a drive that hangs holds that thread and never the window. Each list
//! and each large picture has at most one such thread, however many rows
//! the mouse passes: only the last one asked for comes next.

use std::collections::HashMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, TryRecvError};

use egui::{RectAlign, Response, RichText, TextureHandle, Vec2, vec2};

use flatcraft_engine::job_picture::design_part;

use super::FlatCraftApp;
use super::jobs;
use super::metrics;
use super::theme::Tokens;

/// How many row pictures are read in one go at most; the rest come after.
pub const ROWS_AT_ONCE: usize = 8;

/// Reads the PNG of a picture; `None` when it cannot be read.
pub type Reader = Arc<dyn Fn(&Path) -> Option<Vec<u8>> + Send + Sync>;

/// [`jobs::read_picture`].
fn from_disk() -> Reader {
    Arc::new(jobs::read_picture)
}

/// Where a picture comes from.
pub(crate) enum Source {
    /// A PNG on disk.
    File(PathBuf),
    /// A PNG in memory.
    Png(Arc<Vec<u8>>),
    /// Decoded already, on another thread.
    Decoded(Arc<Decoded>),
}

/// A picture to draw.
#[derive(Clone)]
pub(crate) struct Picture {
    pub tex: TextureHandle,
    /// The size in the file of what shows, in pixels: the texture may be
    /// smaller.
    px: Vec2,
    /// The part of `px` with the design, where it was asked for and found.
    design: Option<egui::Rect>,
}

impl Picture {
    /// Its size as large as fits into `room`, in points; larger than its
    /// pixels when there is room.
    pub fn fitted(&self, room: Vec2) -> Vec2 {
        fitted(self.px, room)
    }

    /// The part with the design on the picture drawn at `at`.
    pub fn design_in(&self, at: egui::Rect) -> Option<egui::Rect> {
        let to = egui::emath::RectTransform::from_to(
            egui::Rect::from_min_size(egui::Pos2::ZERO, self.px),
            at,
        );
        Some(to.transform_rect(self.design?))
    }
}

/// `px` as large as fits into `room`, in its proportions.
pub(crate) fn fitted(px: Vec2, room: Vec2) -> Vec2 {
    if px.x <= 0.0 || px.y <= 0.0 {
        return Vec2::ZERO;
    }
    (px * (room.x / px.x).min(room.y / px.y)).max(Vec2::ZERO)
}

/// What shows of a job picture.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Shows {
    /// All of it: the mat with the design.
    Whole,
    /// All of it, and where the design is.
    WholeAndDesign,
    /// Only the part with the design, so a small one can be known by it;
    /// all of it when that part is not known or about as large.
    Design,
}

/// A decoded picture.
pub(crate) struct Decoded {
    image: Arc<egui::ColorImage>,
    /// The size in the file of what shows, in pixels.
    px: Vec2,
    /// The part of `px` with the design ([`Shows::WholeAndDesign`]).
    design: Option<egui::Rect>,
}

/// Decodes the job picture `png` for a texture with a larger side of at
/// most `max` pixels. `None` for one [`jobs::picture_pixels`] leaves out.
/// It may search the whole picture for its design, so do it on a thread.
pub(crate) fn decode(png: &[u8], shows: Shows, max: u32) -> Option<Decoded> {
    let mut pixels = jobs::picture_pixels(png)?;
    let part = match shows {
        Shows::Whole => None,
        Shows::WholeAndDesign | Shows::Design => design_part(png, &pixels),
    };
    let mut design = None;
    if let Some([x0, y0, x1, y1]) = part {
        if shows == Shows::Design {
            let part = tiny_skia::IntRect::from_ltrb(x0 as i32, y0 as i32, x1 as i32, y1 as i32);
            pixels = pixels.clone_rect(part?)?;
        } else {
            let at = |x: u32, y: u32| egui::pos2(x as f32, y as f32);
            design = Some(egui::Rect::from_min_max(at(x0, y0), at(x1, y1)));
        }
    }
    Some(Decoded {
        px: vec2(pixels.width() as f32, pixels.height() as f32),
        design,
        image: Arc::new(jobs::shrunk(pixels, max)),
    })
}

/// Reads (with `reader`) and decodes `source`. `None` when that is not
/// possible: no file, no PNG, too large, or a crash over it.
fn read(source: Source, shows: Shows, max: u32, reader: &Reader) -> Option<Arc<Decoded>> {
    catch_unwind(AssertUnwindSafe(|| {
        let png = match source {
            Source::Decoded(picture) => return Some(picture),
            Source::File(file) => Arc::new(reader(&file)?),
            Source::Png(png) => png,
        };
        decode(&png, shows, max).map(Arc::new)
    }))
    .ok()
    .flatten()
}

/// The pixels the card shows of the job picture `png` (tests).
#[doc(hidden)]
pub fn for_card(png: &[u8]) -> Option<Arc<egui::ColorImage>> {
    Some(decode(png, Shows::Design, HOVER_PX)?.image)
}

fn upload(ctx: &egui::Context, name: String, picture: Option<Arc<Decoded>>) -> Option<Picture> {
    let picture = picture?;
    let image = Arc::clone(&picture.image);
    Some(Picture {
        tex: ctx.load_texture(name, image, egui::TextureOptions::LINEAR),
        px: picture.px,
        design: picture.design,
    })
}

/// Work on a thread of its own, with a repaint once it is done.
struct Work<T> {
    answer: Receiver<T>,
}

impl<T: Send + 'static> Work<T> {
    /// `None` when no thread starts.
    fn start(ctx: &egui::Context, work: impl FnOnce() -> T + Send + 'static) -> Option<Self> {
        let (tx, answer) = mpsc::channel();
        let ctx = ctx.clone();
        std::thread::Builder::new()
            .name("flatcraft-job-picture".into())
            .spawn(move || {
                // Nobody waits for it once its list is dropped.
                if tx.send(work()).is_ok() {
                    ctx.request_repaint();
                }
            })
            .ok()?;
        Some(Self { answer })
    }

    /// What came of it: `None` while it runs, and nothing inside when it
    /// ended without an answer.
    fn answer(&self) -> Option<Option<T>> {
        match self.answer.try_recv() {
            Ok(answer) => Some(Some(answer)),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(None),
        }
    }
}

// ---------------------------------------------------------------- one

/// One large picture, the one asked for last.
pub(crate) struct OnePicture {
    shows: Shows,
    /// The largest side of its texture, in pixels.
    max: u32,
    pub reader: Reader,
    /// What it is a picture of, and `None` when there is none to show.
    held: Option<(String, Option<Picture>)>,
    running: Option<(String, Work<Option<Arc<Decoded>>>)>,
    /// What was asked for last.
    wanted: String,
}

impl OnePicture {
    pub fn new(shows: Shows, max: u32) -> Self {
        Self {
            shows,
            max,
            reader: from_disk(),
            held: None,
            running: None,
            wanted: String::new(),
        }
    }

    /// Takes the picture that came in, in every frame: also when nobody
    /// asks for one any more.
    pub fn take(&mut self, ctx: &egui::Context) {
        let Some((of, answer)) = self
            .running
            .as_ref()
            .and_then(|(of, work)| Some((of.clone(), work.answer()?)))
        else {
            return;
        };
        self.running = None;
        // One nobody waits for any more is let go unseen.
        if of == self.wanted {
            let picture = upload(ctx, texture_name(&of), answer.flatten());
            self.held = Some((of, picture));
        }
    }

    /// The picture of `key`, once it is there. Asks for it when it is not
    /// the one held; `source` says where it is.
    pub fn get(
        &mut self,
        ctx: &egui::Context,
        key: &str,
        source: impl FnOnce() -> Source,
    ) -> Option<Picture> {
        if self.wanted != key {
            self.wanted = key.to_string();
        }
        self.take(ctx);
        if !self.held.as_ref().is_some_and(|(of, _)| of == key) && self.running.is_none() {
            let (shows, max) = (self.shows, self.max);
            let reader = Arc::clone(&self.reader);
            match source() {
                source @ Source::Decoded(_) => {
                    let picture = upload(ctx, texture_name(key), read(source, shows, max, &reader));
                    self.held = Some((key.to_string(), picture));
                }
                source => match Work::start(ctx, move || read(source, shows, max, &reader)) {
                    Some(work) => self.running = Some((key.to_string(), work)),
                    None => self.held = Some((key.to_string(), None)),
                },
            }
        }
        let (of, picture) = self.held.as_ref()?;
        picture.clone().filter(|_| of == key)
    }

    /// Lets go of the picture held; one still being read is let go unseen.
    pub fn let_go(&mut self) {
        self.held = None;
        self.wanted.clear();
    }

    /// The picture of `key` is still on its way.
    pub fn waits_for(&self, key: &str) -> bool {
        !self.held.as_ref().is_some_and(|(of, _)| of == key)
    }

    /// A picture is being read, or was read and not taken yet.
    pub fn busy(&self) -> bool {
        self.running.is_some()
    }

    /// The size in pixels of the texture held, and what it shows.
    pub fn held(&self) -> Option<(&str, [usize; 2])> {
        let (of, picture) = self.held.as_ref()?;
        Some((of, picture.as_ref()?.tex.resolution()))
    }
}

fn texture_name(key: &str) -> String {
    format!("flatcraft-job-picture-{key}")
}

// ---------------------------------------------------------------- rows

/// What came of the row pictures read in one go, by row.
type Rows = Vec<(String, Option<Arc<Decoded>>)>;

/// The small pictures of the rows of a list, by the id of the row: each
/// shows the design ([`Shows::Design`]).
pub(crate) struct RowPictures {
    pub reader: Reader,
    held: HashMap<String, Option<Picture>>,
    running: Option<Work<Rows>>,
    /// The rows drawn without their picture since the last read started.
    wanted: Vec<(String, PathBuf)>,
    /// The list went away: what is still being read is let go unseen.
    gone: bool,
    /// The larger side of a texture, in pixels.
    max: u32,
}

impl Default for RowPictures {
    fn default() -> Self {
        Self {
            reader: from_disk(),
            held: HashMap::new(),
            running: None,
            wanted: Vec::new(),
            gone: false,
            max: jobs::THUMB_TEXTURE_PX as u32,
        }
    }
}

impl RowPictures {
    /// For rows with larger pictures: textures of at most `max` pixels.
    pub fn with_max(max: u32) -> Self {
        Self {
            max,
            ..Self::default()
        }
    }

    /// The picture of the row `id`, once it is there; `file` says where it
    /// is. Call [`RowPictures::ask`] once the rows are drawn.
    pub fn get(&mut self, id: &str, file: impl FnOnce() -> Option<PathBuf>) -> Option<Picture> {
        self.gone = false;
        if let Some(held) = self.held.get(id) {
            return held.clone();
        }
        match file() {
            Some(file) => self.wanted.push((id.to_string(), file)),
            None => {
                self.held.insert(id.to_string(), None);
            }
        }
        None
    }

    /// Takes the pictures that came in, in every frame.
    pub fn take(&mut self, ctx: &egui::Context) {
        let Some(answer) = self.running.as_ref().and_then(Work::answer) else {
            return;
        };
        self.running = None;
        if self.gone {
            return;
        }
        for (id, picture) in answer.into_iter().flatten() {
            let picture = upload(ctx, texture_name(&id), picture);
            self.held.insert(id, picture);
        }
    }

    /// Asks for the pictures of the rows just drawn, at most
    /// [`ROWS_AT_ONCE`] in one go.
    pub fn ask(&mut self, ctx: &egui::Context) {
        let held = &self.held;
        self.wanted.retain(|(id, _)| !held.contains_key(id));
        if self.running.is_none() && !self.wanted.is_empty() {
            self.wanted.truncate(ROWS_AT_ONCE);
            let rows = std::mem::take(&mut self.wanted);
            let ids: Vec<String> = rows.iter().map(|(id, _)| id.clone()).collect();
            let reader = Arc::clone(&self.reader);
            let max = self.max;
            self.running = Work::start(ctx, move || {
                rows.into_iter()
                    .map(|(id, file)| (id, read(Source::File(file), Shows::Design, max, &reader)))
                    .collect()
            });
            if self.running.is_none() {
                self.held.extend(ids.into_iter().map(|id| (id, None)));
            }
        }
        self.wanted.clear();
    }

    /// Lets go of every picture, also of those still being read: the read
    /// itself goes on, so a drive that hangs never holds a second one.
    pub fn let_go(&mut self) {
        self.held.clear();
        self.wanted.clear();
        self.gone = true;
    }

    /// Lets go of the pictures of the rows that are not to `keep`.
    pub fn retain(&mut self, keep: impl Fn(&String) -> bool) {
        self.held.retain(|id, _| keep(id));
    }

    /// Pictures are being read, or were read and not taken yet.
    pub fn busy(&self) -> bool {
        self.running.is_some()
    }

    /// How many pictures are held.
    pub fn count(&self) -> usize {
        self.held.values().flatten().count()
    }

    /// The size in pixels of the texture of the row `id`.
    pub fn size(&self, id: &str) -> Option<[usize; 2]> {
        Some(self.held.get(id)?.as_ref()?.tex.resolution())
    }
}

// ---------------------------------------------------------------- the card

/// The larger side of the picture in the card, in points.
pub const HOVER: f32 = 320.0;
/// The largest side of its texture: sharp on a Retina screen.
pub(crate) const HOVER_PX: u32 = 2 * HOVER as u32;

/// The accessible name of the picture of the design `name`.
pub fn picture_name(name: &str) -> String {
    format!("Picture of {name}")
}

/// While the mouse rests on `resp`, the small picture of a row, shows the
/// job's picture large with its design's `name` under it, on the surface
/// of the hover cards. It stands under the whole `row` or above it, where
/// there is more room, and gets smaller where neither side has enough. The
/// `small` picture stands in until the large one, `key`, is read into
/// `large`.
pub(crate) fn hover_card(
    resp: &Response,
    row: egui::Rect,
    (large, key): (&mut OnePicture, &str),
    small: &Picture,
    source: impl FnOnce() -> Source,
    name: &str,
    t: &Tokens,
) {
    if !resp.hovered() {
        return;
    }
    let ctx = &resp.ctx;
    // Asked for at once, so it is there when the card comes.
    let picture = large.get(ctx, key, source).unwrap_or_else(|| small.clone());
    let style = ctx.global_style();
    let gap = metrics::SPACE_4;
    // What the card has around the picture: its frame, the name and the
    // window's edge.
    let font = metrics::body();
    let line = ctx.fonts_mut(|f| f.row_height(&font));
    let frame = egui::Frame::popup(&style).total_margin().sum();
    let around = frame + vec2(2.0 * gap, line + metrics::SPACE_4 + 2.0 * gap);
    let window = ctx.content_rect();
    let below = window.bottom() - row.bottom();
    let above = row.top() - window.top();
    let (align, height) = if below >= HOVER + around.y || below >= above {
        (RectAlign::BOTTOM_START, below)
    } else {
        (RectAlign::TOP_START, above)
    };
    let room = vec2(window.width(), height) - around;
    let size = picture.fitted(room.min(Vec2::splat(HOVER)).max(Vec2::ZERO));
    // A long, thin picture leaves room for a few words.
    let width = size.x.max(metrics::LABEL_MAX);
    let mut tip = egui::Tooltip::for_enabled(resp).gap(gap).width(width);
    tip.popup = tip.popup.anchor(row).align(align).align_alternatives(&[]);
    tip.show(|ui| {
        ui.set_max_width(width);
        ui.spacing_mut().item_spacing.y = metrics::SPACE_4;
        ui.add(
            egui::Image::from_texture(egui::load::SizedTexture::new(picture.tex.id(), size))
                .fit_to_exact_size(size)
                .corner_radius(t.radius),
        )
        .widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, picture_name(name)));
        ui.add(egui::Label::new(RichText::new(name).font(font).color(t.text)).truncate());
    });
}

// ---------------------------------------------------------------- app

impl FlatCraftApp {
    /// Takes the job pictures that were read, wherever they show. Call it
    /// in every frame, before the window is drawn.
    pub(crate) fn take_job_pictures(&mut self, ctx: &egui::Context) {
        self.ui.journal.take_pictures(ctx);
        self.ui.jobs.preview.take_picture(ctx);
        self.ui.start_check.take_drawings(ctx);
    }
}
