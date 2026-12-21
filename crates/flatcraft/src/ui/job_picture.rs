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
use std::thread::JoinHandle;

use egui::{RectAlign, Response, RichText, TextureHandle, Vec2, vec2};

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
    Image(Arc<egui::ColorImage>),
}

/// A picture to draw.
#[derive(Clone)]
pub(crate) struct Picture {
    pub tex: TextureHandle,
    /// Its size in the file, in pixels: the texture may be smaller.
    px: Vec2,
}

impl Picture {
    /// Its size as large as fits into `room`, in points; larger than its
    /// pixels when there is room.
    pub fn fitted(&self, room: Vec2) -> Vec2 {
        fitted(self.px, room)
    }
}

/// `px` as large as fits into `room`, in its proportions.
pub(crate) fn fitted(px: Vec2, room: Vec2) -> Vec2 {
    if px.x <= 0.0 || px.y <= 0.0 {
        return Vec2::ZERO;
    }
    (px * (room.x / px.x).min(room.y / px.y)).max(Vec2::ZERO)
}

/// A decoded picture and its size in the file.
type Decoded = (Arc<egui::ColorImage>, Vec2);

/// Reads (with `reader`) and decodes `source`, its larger side at most
/// `max` pixels. `None` when that is not possible: no file, no PNG, too large, or a
/// crash over it.
fn decode(source: Source, max: u32, reader: &Reader) -> Option<Decoded> {
    catch_unwind(AssertUnwindSafe(|| {
        let png = match source {
            Source::Image(image) => {
                let px = [image.width(), image.height()];
                return Some((image, vec2(px[0] as f32, px[1] as f32)));
            }
            Source::File(file) => Arc::new(reader(&file)?),
            Source::Png(png) => png,
        };
        let (w, h) = jobs::png_size(&png)?;
        let image = jobs::picture_image(&png, max)?;
        Some((Arc::new(image), vec2(w as f32, h as f32)))
    }))
    .ok()
    .flatten()
}

fn upload(ctx: &egui::Context, name: String, picture: Option<Decoded>) -> Option<Picture> {
    let (image, px) = picture?;
    let tex = ctx.load_texture(name, image, egui::TextureOptions::LINEAR);
    Some(Picture { tex, px })
}

/// Work on a thread of its own, with a repaint once it is done.
struct Work<T> {
    answer: Receiver<T>,
    thread: JoinHandle<()>,
}

impl<T: Send + 'static> Work<T> {
    /// `None` when no thread starts.
    fn start(ctx: &egui::Context, work: impl FnOnce() -> T + Send + 'static) -> Option<Self> {
        let (tx, answer) = mpsc::channel();
        let ctx = ctx.clone();
        let thread = std::thread::Builder::new()
            .name("flatcraft-job-picture".into())
            .spawn(move || {
                // Nobody waits for it once its window closed.
                if tx.send(work()).is_ok() {
                    ctx.request_repaint();
                }
            })
            .ok()?;
        Some(Self { answer, thread })
    }

    fn busy(&self) -> bool {
        !self.thread.is_finished()
    }
}

// ---------------------------------------------------------------- one

/// One large picture, the one asked for last.
pub(crate) struct OnePicture {
    /// The largest side of its texture, in pixels.
    max: u32,
    pub reader: Reader,
    /// What it is a picture of, and `None` when there is none to show.
    held: Option<(String, Option<Picture>)>,
    running: Option<(String, Work<Option<Decoded>>)>,
}

impl OnePicture {
    pub fn new(max: u32) -> Self {
        Self {
            max,
            reader: from_disk(),
            held: None,
            running: None,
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
        if let Some((of, work)) = &self.running {
            let answer = match work.answer.try_recv() {
                Ok(answer) => Some(answer),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => Some(None),
            };
            if let Some(answer) = answer {
                // One nobody waits for any more is let go unseen.
                if of == key {
                    self.held = Some((key.to_string(), upload(ctx, texture_name(key), answer)));
                }
                self.running = None;
            }
        }
        if !self.held.as_ref().is_some_and(|(of, _)| of == key) && self.running.is_none() {
            let (max, reader) = (self.max, Arc::clone(&self.reader));
            match source() {
                source @ Source::Image(_) => {
                    let picture = upload(ctx, texture_name(key), decode(source, max, &reader));
                    self.held = Some((key.to_string(), picture));
                }
                source => match Work::start(ctx, move || decode(source, max, &reader)) {
                    Some(work) => self.running = Some((key.to_string(), work)),
                    None => self.held = Some((key.to_string(), None)),
                },
            }
        }
        let (of, picture) = self.held.as_ref()?;
        picture.clone().filter(|_| of == key)
    }

    /// The picture of `key` is still on its way.
    pub fn waits_for(&self, key: &str) -> bool {
        !self.held.as_ref().is_some_and(|(of, _)| of == key)
    }

    /// A picture is being read.
    pub fn busy(&self) -> bool {
        self.running.as_ref().is_some_and(|(_, work)| work.busy())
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
type Rows = Vec<(String, Option<Decoded>)>;

/// The small pictures of the rows of a list, by the id of the row.
pub(crate) struct RowPictures {
    pub reader: Reader,
    held: HashMap<String, Option<Picture>>,
    running: Option<Work<Rows>>,
    /// The rows drawn without their picture since the last read started.
    wanted: Vec<(String, PathBuf)>,
}

impl Default for RowPictures {
    fn default() -> Self {
        Self {
            reader: from_disk(),
            held: HashMap::new(),
            running: None,
            wanted: Vec::new(),
        }
    }
}

impl RowPictures {
    /// The picture of the row `id`, once it is there; `file` says where it
    /// is. Call [`RowPictures::pump`] once the rows are drawn.
    pub fn get(&mut self, id: &str, file: impl FnOnce() -> Option<PathBuf>) -> Option<Picture> {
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

    /// Takes the pictures that came in and asks for those of the rows just
    /// drawn, at most [`ROWS_AT_ONCE`] in one go.
    pub fn pump(&mut self, ctx: &egui::Context) {
        if let Some(work) = &self.running {
            match work.answer.try_recv() {
                Ok(rows) => {
                    for (id, picture) in rows {
                        let picture = upload(ctx, texture_name(&id), picture);
                        self.held.insert(id, picture);
                    }
                    self.running = None;
                    // The rows just drawn did not have them yet.
                    ctx.request_repaint();
                }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => self.running = None,
            }
        }
        let held = &self.held;
        self.wanted.retain(|(id, _)| !held.contains_key(id));
        if self.running.is_none() && !self.wanted.is_empty() {
            self.wanted.truncate(ROWS_AT_ONCE);
            let rows = std::mem::take(&mut self.wanted);
            let ids: Vec<String> = rows.iter().map(|(id, _)| id.clone()).collect();
            let reader = Arc::clone(&self.reader);
            self.running = Work::start(ctx, move || {
                let max = jobs::THUMB_TEXTURE_PX as u32;
                rows.into_iter()
                    .map(|(id, file)| (id, decode(Source::File(file), max, &reader)))
                    .collect()
            });
            if self.running.is_none() {
                self.held.extend(ids.into_iter().map(|id| (id, None)));
            }
        }
        self.wanted.clear();
    }

    /// Lets go of the pictures of the rows that are not to `keep`.
    pub fn retain(&mut self, keep: impl Fn(&String) -> bool) {
        self.held.retain(|id, _| keep(id));
    }

    /// Pictures are being read.
    pub fn busy(&self) -> bool {
        self.running.as_ref().is_some_and(Work::busy)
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
