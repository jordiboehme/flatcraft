//! Looking into a file before it is imported: which pages it has, which
//! unit of a drawing fits the mat, and a small picture of each. Nothing here
//! needs the session or changes anything. It takes long, so it runs on a
//! worker: everything it takes and returns can go to another thread.
//!
//! It promises nothing about the import: that reads the file again.
//! [`Looked::changed`] says whether it still is the file that was looked at.

use std::collections::{HashMap, HashSet};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use flatcraft_core::geometry::{self, CutPath};
use flatcraft_core::units::LengthUnit;
use flatcraft_import::{ImportError, dxf, pdf};
use kurbo::{Affine, PathEl, Point, Rect};

use crate::commands::AREA_SLACK_MM;
use crate::commands::import::has_pictures;
use crate::commands::object::{NO_PDF_INSIDE, Room};
use crate::commands::sources::{FileKind, ReadError, clip, file_kind, pdf_error};
use crate::session::Session;

/// A longer side shorter than this is unlikely for a whole drawing, mm.
pub const VERY_SMALL_MM: f64 = 5.0;

/// What a design is cut on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sheet {
    Mat,
    Roll,
}

/// The room a design has on the mat or roll, the same the import report
/// calls "larger than the cutting area" by. Take it from the session before
/// the worker starts.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Usable {
    /// Width and height.
    pub size_mm: [f64; 2],
    pub sheet: Sheet,
}

impl Usable {
    /// The room of a new object of the active document; `None` without a
    /// mat, then nothing is too large.
    pub fn of(s: &Session) -> Option<Self> {
        let doc = &s.doc().document;
        let size_mm = match crate::commands::object::room(s, doc.active_step())? {
            Room::Area(area) => [area.width(), area.height()],
            Room::Roll(largest) => [largest.width_mm, largest.height_mm],
        };
        let plotter = s.plan_plotter().ok()?;
        let (media, _) = crate::commands::effective_media(&plotter, &doc.job).ok()?;
        let sheet = match media.is_roll() {
            true => Sheet::Roll,
            false => Sheet::Mat,
        };
        Some(Self { size_mm, sheet })
    }

    /// Whether a design of `size` (mm) fits, as drawn or turned by a
    /// quarter.
    fn fits(&self, [w, h]: [f64; 2]) -> bool {
        let [wide, high] = self.size_mm.map(|v| v + AREA_SLACK_MM);
        (w <= wide && h <= high) || (h <= wide && w <= high)
    }
}

/// What a file needs to be asked before its import.
#[derive(Debug, Clone, PartialEq)]
pub enum Look {
    /// Nothing. What is wrong with it, the import says.
    Plain,
    /// Which of its pages, at least two.
    Pages(Vec<PageLook>),
    /// How big it is.
    Size(SizeLook),
    /// It cannot be imported: why, as a sentence without the path.
    Failed(String),
}

/// A page of a PDF, or an artboard of an Illustrator file.
#[derive(Debug, Clone, PartialEq)]
pub struct PageLook {
    /// Its number from 1, as `object.import` takes it.
    pub page: u32,
    /// Width and height as it lands on the mat, or why the page cannot be
    /// read. Such a page cannot be imported.
    pub size_mm: Result<[f64; 2], String>,
    /// Whether nothing on it can be cut. Only converting the page tells, so
    /// it is `None` until its [`picture`] is there.
    pub empty: Option<bool>,
}

/// A drawing whose file does not name its unit.
#[derive(Debug, Clone, PartialEq)]
pub struct SizeLook {
    /// Width and height in its unit, whichever that is.
    pub size: [f64; 2],
    /// The unit that is likely.
    pub picked: LengthUnit,
    /// What speaks against millimetres and against inches, also against the
    /// picked one.
    pub why_not: [Option<Unlikely>; 2],
}

/// Why a size is unlikely.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unlikely {
    LargerThanYour(Sheet),
    /// Under [`VERY_SMALL_MM`] on its longer side.
    VerySmall,
}

/// A file that was looked at.
#[derive(Debug, Clone, PartialEq)]
pub struct Looked {
    pub look: Look,
    /// Size and time of the file just before it was read, `None` when it was
    /// not there.
    version: Option<String>,
    /// Whether it failed because the file could not be read, which may pass:
    /// it was not there, or another app held it.
    unread: bool,
}

impl Looked {
    /// Whether the file at `path` is another one by now, or gone. It reads
    /// only the size and the time of the file. So it misses a change that
    /// keeps the size and gets the same time, which can happen on a drive
    /// with coarse times (2 seconds on FAT) right after the look.
    pub fn changed(&self, path: &Path) -> bool {
        self.version.is_none() || crate::thumbnails::project_version(path) != self.version
    }

    /// Whether a second look at the file at `path`, which failed, can say
    /// something else: it is there and is another one, or could not be read.
    pub fn worth_another(&self, path: &Path) -> bool {
        let now = crate::thumbnails::project_version(path);
        now.is_some() && (self.unread || now != self.version)
    }

    /// Size and time of the file that was looked at.
    pub fn version(&self) -> Option<&str> {
        self.version.as_deref()
    }
}

/// What [`picture`] draws.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Entry {
    /// A page of a PDF or an Illustrator file, from 1.
    Page(u32),
    /// A DXF drawing in the picked unit. Its picture is the same for the
    /// other one, so it needs no second one.
    Drawing(LengthUnit),
}

/// The picture of an entry, or why there is none.
#[derive(Debug, Clone, PartialEq)]
pub enum Picture {
    Lines(ColouredLines),
    /// Nothing on it can be cut, so the import leaves it out.
    Empty {
        only_pictures: bool,
    },
    /// It has more lines than the import takes: the sentence that says so.
    TooDetailed(String),
    /// It cannot be imported: why, as a sentence without the path.
    Failed(String),
    /// The file cannot be read now, which says nothing about the entry: why.
    Unread(String),
}

/// The lines of an entry in pixels, 0,0 being the upper left corner.
#[derive(Debug, Clone, PartialEq)]
pub struct ColouredLines {
    /// Width and height of the picture: the page and all lines, also those
    /// outside the page.
    pub size: [f32; 2],
    /// Where the page is in it: left, top, right and bottom.
    pub page: [f32; 4],
    /// The one on top comes last.
    pub lines: Vec<ColouredLine>,
}

/// Points joined by straight lines, at least two. A closed line ends where
/// it began.
#[derive(Debug, Clone, PartialEq)]
pub struct ColouredLine {
    /// `None` when the file gives no colour.
    pub colour: Option<[u8; 3]>,
    pub points: Vec<[f32; 2]>,
}

/// Looks into the file at `path`. No page and no line is converted. `None`
/// when `stop` was set: it is asked at the start, after the file was read,
/// and at the end. Reading the file and opening it are one step each that
/// goes on to its end.
pub fn look(path: &Path, usable: Option<Usable>, stop: &AtomicBool) -> Option<Looked> {
    let stopped = || stop.load(Ordering::Relaxed);
    if stopped() {
        return None;
    }
    // Before the file is read: a change after it is always noticed.
    let version = crate::thumbnails::project_version(path);
    let there = version.is_some();
    let unread = AtomicBool::new(!there);
    let look = guarded(|| look_into(path, there, usable, &stopped, &unread))
        .unwrap_or_else(|| Some(Look::Failed(broke_off())))?;
    let unread = unread.into_inner();
    (!stopped()).then_some(Looked {
        look,
        version,
        unread,
    })
}

fn look_into(
    path: &Path,
    there: bool,
    usable: Option<Usable>,
    stopped: &dyn Fn() -> bool,
    unread: &AtomicBool,
) -> Option<Look> {
    let failed = |why: String| Some(Look::Failed(clip(why)));
    let kind = match file_kind(path) {
        // These are not read here, but one that is not there is no import.
        Ok(FileKind::Svg | FileKind::Raster) => {
            return match there {
                true => Some(Look::Plain),
                false => failed(sentence(ReadError::NotFound.text())),
            };
        }
        Ok(kind) => kind,
        Err(e) => return failed(sentence(e.to_string())),
    };
    let bytes = match crate::memo::read(path) {
        Ok(file) => file.bytes,
        Err(e) => {
            unread.store(may_pass(&e), Ordering::Relaxed);
            return failed(sentence(e.text()));
        }
    };
    reached(Step::Read);
    if stopped() {
        return None;
    }
    reached(Step::Work);
    if kind == FileKind::Pdf {
        return match pdf::sheets(&bytes) {
            Ok(sheets) if sheets.len() == 1 => Some(Look::Plain),
            Ok(sheets) => Some(Look::Pages((1..).zip(sheets).map(page_look).collect())),
            // The import's text says to pick fewer pages, which nobody can
            // without their list.
            Err(ImportError::TooManyPages { .. }) => failed(too_many_pages()),
            Err(e) => failed(pdf_error(path, e)),
        };
    }
    match dxf::read(&bytes) {
        // Without a line no unit matters, as for the import.
        Ok(d) if d.unit.is_some() || d.size == [0.0; 2] => Some(Look::Plain),
        Ok(d) => Some(Look::Size(size_look(d.size, usable))),
        Err(e) => failed(e.to_string()),
    }
}

/// Whether a file that cannot be read now may be read in a moment.
fn may_pass(e: &ReadError) -> bool {
    matches!(e, ReadError::NotFound | ReadError::Io(_))
}

fn too_many_pages() -> String {
    format!(
        "It has more than {} pages, that is more than I can read. Split it into smaller files.",
        pdf::MAX_LISTED_PAGES
    )
}

fn page_look((page, sheet): (u32, Option<pdf::Sheet>)) -> PageLook {
    let why = || ImportError::Parse(pdf::NO_PAGE_SIZE.into()).to_string();
    PageLook {
        page,
        size_mm: sheet.map(|s| [s.width_mm, s.height_mm]).ok_or_else(why),
        empty: None,
    }
}

/// Which unit a drawing of `size` was likely made in. Inches are the larger
/// one, so they are picked only when millimetres would be very small. When
/// both fit or none does it is millimetres.
fn size_look(size: [f64; 2], usable: Option<Usable>) -> SizeLook {
    // Lengths of a file have float noise.
    const NOISE_MM: f64 = 1e-6;
    let why_not = [LengthUnit::Mm, LengthUnit::In].map(|unit| {
        let mm = size.map(|v| v * unit.mm());
        match usable {
            Some(u) if !u.fits(mm) => Some(Unlikely::LargerThanYour(u.sheet)),
            _ if mm[0].max(mm[1]) < VERY_SMALL_MM - NOISE_MM => Some(Unlikely::VerySmall),
            _ => None,
        }
    });
    let picked = match why_not {
        [Some(Unlikely::VerySmall), None | Some(Unlikely::VerySmall)] => LengthUnit::In,
        _ => LengthUnit::Mm,
    };
    SizeLook {
        size,
        picked,
        why_not,
    }
}

/// The picture of one entry of the file at `path`; for several see
/// [`reading`], which opens a file once. The other limits are those of
/// [`Reader::picture`].
pub fn picture(path: &Path, entry: Entry, px: u32, stop: &AtomicBool) -> Option<Picture> {
    reading(|reader| reader.picture(path, entry, px, stop))
}

/// Runs `f` with a [`Reader`]: the loop of a worker that draws pictures. The
/// file read last stays open, and in memory, until `f` ends.
pub fn reading<T>(f: impl FnOnce(&mut Reader) -> T) -> T {
    crate::memo::keep_pdf_open(|| f(&mut Reader { file: None }))
}

/// Draws the pictures of entries one after the other, see [`reading`].
pub struct Reader {
    /// The file read last: its path, its version and its bytes.
    file: Option<(PathBuf, String, Arc<[u8]>)>,
}

/// The longest side a picture can have, in pixels.
pub const MAX_PICTURE_PX: u32 = 2048;

/// The most points a picture has for each pixel of its longest side.
pub const POINTS_PER_PIXEL: usize = 180;

impl Reader {
    /// The picture of `entry` of the file at `path`, `px` pixels on its
    /// longer side (16 to [`MAX_PICTURE_PX`]), from the lines and colours
    /// the import gives. Dashed lines are drawn whole.
    ///
    /// It has at most [`POINTS_PER_PIXEL`] points for each of the `px`, so
    /// 28800 in one of 160 pixels, however many lines the file has. When
    /// there are more, first only shapes of up to 4 pixels get coarser, down
    /// to a line or a box of their size, and then those side by side become
    /// one. Larger shapes keep a point every half pixel unless they alone
    /// are too many.
    ///
    /// `None` when `stop` was set: it is asked before the file is read,
    /// before the entry is converted, and while its lines are drawn.
    /// Converting an entry goes on to its end. Whatever goes wrong with one
    /// entry, the next one can be asked for.
    pub fn picture(
        &mut self,
        path: &Path,
        entry: Entry,
        px: u32,
        stop: &AtomicBool,
    ) -> Option<Picture> {
        let stopped = || stop.load(Ordering::Relaxed);
        if stopped() {
            return None;
        }
        guarded(|| self.draw(path, entry, px, &stopped))
            .unwrap_or_else(|| Some(Picture::Failed(broke_off())))
    }

    fn draw(
        &mut self,
        path: &Path,
        entry: Entry,
        px: u32,
        stopped: &dyn Fn() -> bool,
    ) -> Option<Picture> {
        let bytes = match self.bytes(path) {
            Ok(bytes) => bytes,
            Err(e) => {
                let why = sentence(e.text());
                return Some(match may_pass(&e) {
                    true => Picture::Unread(why),
                    false => Picture::Failed(why),
                });
            }
        };
        reached(Step::Read);
        if stopped() {
            return None;
        }
        reached(Step::Work);
        let read = match entry {
            Entry::Page(0) => Err(ImportError::Parse("its pages count from 1".into())),
            Entry::Page(page) => match crate::memo::pdf(&bytes, page - 1, true) {
                Ok(read) if read.without_drawing => {
                    return Some(Picture::Failed(NO_PDF_INSIDE.into()));
                }
                read => read.map(|r| r.import.clone()),
            },
            Entry::Drawing(unit) => crate::memo::dxf(&bytes, Some(unit)).map(|r| r.import.clone()),
        };
        let (import, paths) = match read {
            Ok(import) => import,
            Err(e) => return Some(no_picture(path, e)),
        };
        if paths.is_empty() {
            return Some(Picture::Empty {
                only_pictures: has_pictures(&import),
            });
        }
        coloured_lines(&paths, import.page_frame_mm, px, stopped).map(Picture::Lines)
    }

    /// The bytes of the file, read again only when it changed.
    fn bytes(&mut self, path: &Path) -> Result<Arc<[u8]>, ReadError> {
        let version = crate::thumbnails::project_version(path);
        if let Some((p, v, bytes)) = &self.file
            && p == path
            && version.as_ref() == Some(v)
        {
            return Ok(Arc::clone(bytes));
        }
        // The old one goes before the new one comes.
        self.file = None;
        crate::memo::close_pdf();
        let bytes = crate::memo::read(path)?.bytes;
        self.file = version.map(|v| (path.to_path_buf(), v, Arc::clone(&bytes)));
        Ok(bytes)
    }
}

fn no_picture(path: &Path, e: ImportError) -> Picture {
    let too_detailed = matches!(
        e,
        ImportError::TooManySegments
            | ImportError::DxfTooDetailed
            | ImportError::PdfUnpacksTooLarge { .. }
            | ImportError::PdfDrawsTooMuch { .. }
            | ImportError::PdfTooManyLetters { .. }
    );
    let why = clip(pdf_error(path, e));
    match too_detailed {
        true => Picture::TooDetailed(why),
        false => Picture::Failed(why),
    }
}

/// The text of an error as a sentence of its own.
fn sentence(text: String) -> String {
    let mut letters = text.chars();
    let first = letters.next().map(|c| c.to_uppercase().to_string());
    let text = first.unwrap_or_default() + letters.as_str();
    match text.ends_with('.') {
        true => text,
        false => text + ".",
    }
}

fn broke_off() -> String {
    ImportError::Parse(flatcraft_import::BROKE_OFF.into()).to_string()
}

/// `f`, or `None` when it panicked: a mistake with one file or page never
/// ends the worker.
fn guarded<T>(f: impl FnOnce() -> T) -> Option<T> {
    catch_unwind(AssertUnwindSafe(f)).ok()
}

/// Where a look or a picture is, for the tests.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    /// The file was read.
    Read,
    /// The long step begins: opening the file, or converting an entry.
    Work,
}

/// Does nothing outside the tests.
fn reached(step: Step) {
    #[cfg(test)]
    tests::reached(step);
    #[cfg(not(test))]
    let _ = step;
}

// ---------------------------------------------------------------- lines

/// The lines of `paths` on the page `page` (both in mm), `None` when
/// stopped.
fn coloured_lines(
    paths: &[CutPath],
    page: Rect,
    px: u32,
    stopped: &dyn Fn() -> bool,
) -> Option<ColouredLines> {
    let px = px.clamp(16, MAX_PICTURE_PX);
    let all = geometry::bounds(paths).map_or(page, |b| b.union(page));
    let longer = all.width().max(all.height());
    let scale = if longer > 0.0 {
        f64::from(px) / longer
    } else {
        1.0
    };
    let to = Affine::scale(scale) * Affine::translate(-all.origin().to_vec2());
    let max = px as usize * POINTS_PER_PIXEL;
    let mut detail = Detail::FINEST;
    let lines = loop {
        match thinned(paths, to, detail, max, stopped)? {
            Ok(lines) => break lines,
            // It ends: once the spots, or the squares of the marks, are as
            // large as the picture there are only a few of them.
            Err(most) => detail = detail.coarser(most),
        }
    };
    let on = to.transform_rect_bbox(page);
    Some(ColouredLines {
        size: [all.width(), all.height()].map(|v| (v * scale) as f32),
        page: [on.x0, on.y0, on.x1, on.y1].map(|v| v as f32),
        lines,
    })
}

/// How exactly a picture is drawn. All in pixels.
#[derive(Debug, Clone, Copy)]
struct Detail {
    /// The distance of the points of a small shape. One that is not twice as
    /// long becomes a mark: a line or a box of its size.
    small: f64,
    /// Marks whose middles are in the same square of this side become one.
    marks: f64,
    /// The side of the spots of the other shapes: they have a point in each
    /// spot, and a line between two spots is drawn once.
    large: f64,
}

/// The longer side of a small shape at most.
const SMALL: f64 = 4.0;

/// The most points of a small shape that are looked at.
const SMALL_POINTS: usize = 256;

impl Detail {
    const FINEST: Self = Self {
        small: 0.5,
        marks: 0.25,
        large: 0.5,
    };

    /// The next step: small shapes first, then their marks. When those are
    /// as large as a small shape and it still was not enough, the shapes
    /// that had the `most` points, so small text does not become boxes
    /// because of many long lines.
    fn coarser(self, most: Shapes) -> Self {
        const STEP: f64 = 1.25;
        let mut next = self;
        if self.small * 2.0 <= SMALL {
            next.small *= STEP;
        } else if self.marks <= SMALL || most == Shapes::Small {
            next.marks *= STEP;
        } else {
            next.large *= STEP;
        }
        next
    }
}

/// The two kinds of shapes ([`SMALL`]); of a picture with too many points
/// the one that had at least half of them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Shapes {
    Small,
    Large,
}

/// `paths` moved by `to`, drawn as exactly as `detail` says. An error when
/// they have more than `max` points: it ends there, so it never keeps many
/// more. `None` when stopped.
fn thinned(
    paths: &[CutPath],
    to: Affine,
    detail: Detail,
    max: usize,
    stopped: &dyn Fn() -> bool,
) -> Option<Result<Vec<ColouredLine>, Shapes>> {
    // As the preview colours a piece without a colour of its own.
    let first = paths.iter().find_map(|p| p.color);
    let mut pen = Pen {
        detail,
        max,
        joined: HashSet::new(),
        marked: HashMap::new(),
        boxes: Vec::new(),
        lines: Vec::new(),
        points: 0,
        large_points: 0,
        colour: None,
    };
    // From the top, so the one that is seen stays.
    for path in paths.iter().rev() {
        if stopped() {
            return None;
        }
        pen.colour = path.color.or(first);
        pen.draw(path.path.iter().map(|el| to * el));
        if pen.points > max {
            return Some(Err(pen.most()));
        }
    }
    Some(pen.finish())
}

struct Pen {
    detail: Detail,
    max: usize,
    /// The pairs of spots that have a line of a large shape between them.
    joined: HashSet<[[u32; 2]; 2]>,
    /// The number in `boxes` of the mark in a square. Those of large shapes
    /// have squares of their own: they are not to blow up a letter.
    marked: HashMap<(Shapes, [u32; 2]), usize>,
    /// The marks that are drawn at the end, when they have grown together:
    /// the number of their line, and their box.
    boxes: Vec<(usize, Rect)>,
    lines: Vec<ColouredLine>,
    points: usize,
    /// Those of the large shapes among them.
    large_points: usize,
    colour: Option<[u8; 3]>,
}

/// A part of a path that is drawn in one go.
struct Part {
    start: Point,
    at: Point,
    /// Its box so far.
    all: Rect,
    /// Its points so far, while it is small.
    points: Vec<Point>,
    /// Whether it draws anything.
    drawn: bool,
    /// Whether a large one left its first spot.
    left_spot: bool,
    /// It turned out to be large.
    large: bool,
    /// Whether the last line ends at `at`, for a large one.
    goes_on: bool,
}

impl Part {
    fn new(start: Point) -> Self {
        Self {
            start,
            at: start,
            all: Rect::from_points(start, start),
            points: vec![start],
            drawn: false,
            left_spot: false,
            large: false,
            goes_on: false,
        }
    }
}

impl Pen {
    fn draw(&mut self, path: impl IntoIterator<Item = PathEl>) {
        let mut part = Part::new(Point::ZERO);
        flatcraft_path::flatten::lines(path, self.detail.large / 4.0, |el| {
            if self.points > self.max {
                return;
            }
            match el {
                PathEl::MoveTo(p) => {
                    let done = std::mem::replace(&mut part, Part::new(p));
                    self.end(done);
                }
                PathEl::LineTo(p) => self.go_to(&mut part, p),
                _ => {
                    let start = part.start;
                    self.go_to(&mut part, start);
                }
            }
        });
        self.end(part);
    }

    fn go_to(&mut self, part: &mut Part, p: Point) {
        part.drawn = true;
        part.all = part.all.union_pt(p);
        if part.large {
            return self.line_to(part, p);
        }
        if part.all.width().max(part.all.height()) > SMALL {
            part.large = true;
            let points = std::mem::take(&mut part.points);
            part.at = points[0];
            for p in points.into_iter().skip(1).chain([p]) {
                self.line_to(part, p);
            }
            return;
        }
        if part.points.len() == SMALL_POINTS {
            // A scribble that fills its box either way.
            let mut n = 0;
            part.points.retain(|_| {
                n += 1;
                n % 2 == 1
            });
        }
        part.points.push(p);
    }

    fn spot_of(&self, p: Point) -> [u32; 2] {
        [p.x, p.y].map(|v| (v / self.detail.large) as u32)
    }

    fn line_to(&mut self, part: &mut Part, p: Point) {
        let mut pair = [self.spot_of(part.at), self.spot_of(p)];
        if pair[0] == pair[1] {
            return;
        }
        part.left_spot = true;
        let before = self.points;
        pair.sort_unstable();
        if !self.joined.insert(pair) {
            part.goes_on = false;
        } else if part.goes_on
            && let Some(line) = self.lines.last_mut()
        {
            line.points.push(pixel(p));
            self.points += 1;
        } else {
            self.line(vec![pixel(part.at), pixel(p)]);
            part.goes_on = true;
        }
        self.large_points += self.points - before;
        part.at = p;
    }

    fn line(&mut self, points: Vec<[f32; 2]>) {
        self.points += points.len();
        self.lines.push(ColouredLine {
            colour: self.colour,
            points,
        });
    }

    /// Draws a small part, which is all there now.
    fn end(&mut self, part: Part) {
        if !part.drawn {
            return;
        }
        if part.large {
            // Spots can be larger than it in the end.
            if !part.left_spot {
                let before = self.points;
                self.mark(part.all, Shapes::Large);
                self.large_points += self.points - before;
            }
            return;
        }
        let distance = self.detail.small;
        if part.all.width().max(part.all.height()) < 2.0 * distance {
            return self.mark(part.all, Shapes::Small);
        }
        let mut points = vec![part.start];
        let mut last = part.start;
        for &p in &part.points[1..] {
            if p.distance(last) >= distance {
                points.push(p);
                last = p;
            }
        }
        let end = part.points[part.points.len() - 1];
        if last != end {
            // Not two points side by side at its end.
            if points.len() > 2 && end.distance(last) < distance / 2.0 {
                points.pop();
            }
            points.push(end);
        }
        self.line(points.into_iter().map(pixel).collect());
    }

    /// A mark of the size of `b`, together with the one that is there.
    fn mark(&mut self, b: Rect, shapes: Shapes) {
        let middle = b.center();
        let side = match shapes {
            Shapes::Small => self.detail.marks,
            Shapes::Large => self.detail.large,
        };
        let square = (shapes, [middle.x, middle.y].map(|v| (v / side) as u32));
        if let Some(&there) = self.marked.get(&square) {
            let there = &mut self.boxes[there].1;
            *there = there.union(b);
            return;
        }
        self.marked.insert(square, self.boxes.len());
        self.boxes.push((self.lines.len(), b));
        self.line(mark(b));
    }

    fn most(&self) -> Shapes {
        match self.large_points * 2 >= self.points {
            true => Shapes::Large,
            false => Shapes::Small,
        }
    }

    /// The lines, the topmost last; an error when they are too many.
    fn finish(mut self) -> Result<Vec<ColouredLine>, Shapes> {
        for (line, b) in std::mem::take(&mut self.boxes) {
            let points = &mut self.lines[line].points;
            self.points -= points.len();
            *points = mark(b);
            self.points += points.len();
        }
        self.lines.reverse();
        match self.points <= self.max {
            true => Ok(self.lines),
            false => Err(self.most()),
        }
    }
}

fn pixel(p: Point) -> [f32; 2] {
    [p.x as f32, p.y as f32]
}

/// `b` as a line through its middle, at least half a pixel long so it is
/// seen, or as a box when it is large enough to have an inside.
fn mark(b: Rect) -> Vec<[f32; 2]> {
    /// The least width of an inside beside lines of about a pixel.
    const INSIDE: f64 = 1.5;
    let (w, h, middle) = (b.width(), b.height(), b.center());
    if w.min(h) >= INSIDE {
        let corners = [
            (b.x0, b.y0),
            (b.x1, b.y0),
            (b.x1, b.y1),
            (b.x0, b.y1),
            (b.x0, b.y0),
        ];
        return corners.map(|c| pixel(c.into())).into();
    }
    let half = (w.max(h) / 2.0).max(0.25);
    // What is as high as it is wide lies, whatever its last digits say.
    let half = match h <= w * 1.1 {
        true => kurbo::Vec2::new(half, 0.0),
        false => kurbo::Vec2::new(0.0, half),
    };
    vec![pixel(middle - half), pixel(middle + half)]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::memo::tests::{CONVERTED, OPENED};
    use flatcraft_core::geometry::Paint;
    use flatcraft_import::pdf::testing::pages_pdf;
    use kurbo::BezPath;
    use std::cell::RefCell;

    static GO: AtomicBool = AtomicBool::new(false);
    const PAGE: (&str, &[u8]) = ("/MediaBox [0 0 90 90]", b"20 20 50 30 re S");

    type Hook = Box<dyn FnMut(Step)>;

    thread_local! {
        /// Called at every [`Step`] on this thread.
        static HOOK: RefCell<Option<Hook>> = const { RefCell::new(None) };
    }

    pub(super) fn reached(step: Step) {
        // Taken out, so a panic in it does not leave it borrowed.
        if let Some(mut hook) = HOOK.with(|h| h.borrow_mut().take()) {
            hook(step);
            HOOK.with(|h| *h.borrow_mut() = Some(hook));
        }
    }

    fn on_step(hook: impl FnMut(Step) + 'static) {
        HOOK.with(|h| *h.borrow_mut() = Some(Box::new(hook)));
    }

    fn pdf_file(dir: &Path, pages: &[(&str, &[u8])]) -> PathBuf {
        let file = dir.join("p.pdf");
        std::fs::write(&file, pages_pdf(pages, &[])).unwrap();
        file
    }

    fn path(svg: &str, color: Option<[u8; 3]>) -> CutPath {
        CutPath {
            path: BezPath::from_svg(svg).unwrap(),
            color,
            label: None,
            paint: Paint::default(),
        }
    }

    fn drawn(paths: &[CutPath], side: f64, px: u32) -> ColouredLines {
        let page = Rect::new(0.0, 0.0, side, side);
        coloured_lines(paths, page, px, &|| false).unwrap()
    }

    fn points(p: &ColouredLines) -> usize {
        p.lines.iter().map(|l| l.points.len()).sum()
    }

    #[test]
    fn three_hundred_pages_are_listed_without_converting_them() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("p.pdf");
        std::fs::write(&file, pages_pdf(&[PAGE; 300], &[])).unwrap();
        CONVERTED.with(|n| n.set(0));
        let looked = look(&file, None, &GO).unwrap();
        let Look::Pages(pages) = looked.look else {
            panic!("{looked:?}");
        };
        assert_eq!(pages.len(), 300);
        assert!(pages.iter().all(|p| p.size_mm.is_ok()));
        assert_eq!(CONVERTED.with(std::cell::Cell::get), 0);
        // A picture converts its page only, and the file is opened once.
        OPENED.with(|n| n.set(0));
        reading(|r| {
            for page in [7, 300, 1] {
                let p = r.picture(&file, Entry::Page(page), 100, &GO);
                assert!(matches!(p, Some(Picture::Lines(_))), "{p:?}");
            }
        });
        assert_eq!(CONVERTED.with(std::cell::Cell::get), 3);
        assert_eq!(OPENED.with(std::cell::Cell::get), 1);
    }

    /// A panic is the answer for its file or page, and the next one is read.
    /// The hook is gone after its panic.
    #[test]
    fn a_panic_is_kept_from_the_worker() {
        let dir = tempfile::tempdir().unwrap();
        let file = pdf_file(dir.path(), &[PAGE; 2]);
        let panics = || on_step(|step| assert_ne!(step, Step::Work, "on purpose"));
        let why =
            "The file could not be parsed: reading it broke off, which is a mistake in FlatCraft.";
        panics();
        let looked = look(&file, None, &GO).unwrap();
        assert_eq!(looked.look, Look::Failed(why.into()));
        let looked = look(&file, None, &GO).unwrap();
        assert!(matches!(looked.look, Look::Pages(_)), "{looked:?}");
        reading(|r| {
            let good = |p: Option<Picture>| assert!(matches!(p, Some(Picture::Lines(_))), "{p:?}");
            good(r.picture(&file, Entry::Page(1), 100, &GO));
            panics();
            let p = r.picture(&file, Entry::Page(1), 100, &GO);
            assert_eq!(p, Some(Picture::Failed(why.into())));
            good(r.picture(&file, Entry::Page(2), 100, &GO));
        });
    }

    /// Stopped while the file is read, the long step does not begin.
    #[test]
    fn a_stop_is_seen_before_the_long_step() {
        let dir = tempfile::tempdir().unwrap();
        let file = pdf_file(dir.path(), &[PAGE; 2]);
        let stop = Arc::new(AtomicBool::new(false));
        let steps = std::rc::Rc::new(RefCell::new(Vec::new()));
        let (set, seen) = (Arc::clone(&stop), std::rc::Rc::clone(&steps));
        on_step(move |step| {
            seen.borrow_mut().push(step);
            set.store(true, Ordering::Relaxed);
        });
        assert_eq!(look(&file, None, &stop), None);
        assert_eq!(steps.take(), [Step::Read]);
        stop.store(false, Ordering::Relaxed);
        CONVERTED.with(|n| n.set(0));
        assert_eq!(picture(&file, Entry::Page(1), 100, &stop), None);
        assert_eq!(steps.take(), [Step::Read]);
        assert_eq!(CONVERTED.with(std::cell::Cell::get), 0);
        // Without a stop both go on to it.
        let seen = std::rc::Rc::clone(&steps);
        on_step(move |step| seen.borrow_mut().push(step));
        assert!(look(&file, None, &GO).is_some());
        assert!(picture(&file, Entry::Page(1), 100, &GO).is_some());
        assert_eq!(steps.take(), [Step::Read, Step::Work].repeat(2));
    }

    const FONT: &str = "/MediaBox [0 0 595 842] /Resources << /Font << /F << /Type /Font /Subtype /Type1 /BaseFont /Helvetica >> >> >>";

    /// The baseline of a line of [`text_page`], in points from the top.
    fn baseline(line: usize, size: f64) -> f64 {
        40.0 + size + line as f64 * size * 1.3
    }

    /// An A4 page of text, with a red circle of 400 pt in its middle.
    fn text_page(lines: usize, size: f64) -> String {
        const WORDS: &str = "Cut the small parts first and leave the mat loaded until every step of the job is done, then peel ";
        let letters = (515.0 / size / 0.5) as usize;
        let mut out = String::from("1 0 0 RG 1 w ");
        let (r, k) = (200.0, 200.0 * 0.552_284_75);
        out += &format!(
            "q 1 0 0 1 297.5 421 cm {r} 0 m {r} {k} {k} {r} 0 {r} c -{k} {r} -{r} {k} -{r} 0 c -{r} -{k} -{k} -{r} 0 -{r} c {k} -{r} {r} -{k} {r} 0 c s Q "
        );
        for line in 0..lines {
            let text: String = WORDS
                .chars()
                .cycle()
                .skip(line * 17)
                .take(letters)
                .collect();
            let y = 842.0 - baseline(line, size);
            out += &format!("BT /F {size} Tf 40 {y} Td ({text}) Tj ET ");
        }
        out
    }

    /// `n` circles of 3 pt, evenly spread over an A4 page.
    fn circles_page(n: usize) -> String {
        let columns = (n as f64 * 515.0 / 762.0).sqrt().ceil() as usize;
        let step = 515.0 / columns as f64;
        let mut out = String::new();
        for i in 0..n {
            let (x, y) = (
                (i % columns) as f64 * step + 40.0,
                (i / columns) as f64 * step + 40.0,
            );
            out += &format!(
                "q 1 0 0 1 {x} {y} cm 1.5 0 m 1.5 .83 .83 1.5 0 1.5 c -.83 1.5 -1.5 .83 -1.5 0 c -1.5 -.83 -.83 -1.5 0 -1.5 c .83 -1.5 1.5 -.83 1.5 0 c s Q "
            );
        }
        out
    }

    fn page_picture(content: &str, px: u32) -> ColouredLines {
        let dir = tempfile::tempdir().unwrap();
        let file = pdf_file(dir.path(), &[(FONT, content.as_bytes())]);
        match picture(&file, Entry::Page(1), px, &GO) {
            Some(Picture::Lines(lines)) => lines,
            other => panic!("{other:?}"),
        }
    }

    /// A page of small text does not make the large circle on it less round,
    /// its rows stay rows, and the points have their limit.
    #[test]
    fn a_page_of_text_looks_like_one() {
        for (lines, size, px) in [
            (20, 12.0, 160),
            (45, 11.0, 160),
            (60, 10.0, 160),
            (60, 10.0, 320),
        ] {
            let p = page_picture(&text_page(lines, size), px);
            let what = format!("{lines} lines at {px} px, {} points", points(&p));
            assert!(points(&p) <= px as usize * POINTS_PER_PIXEL, "{what}");
            let pt = f64::from(px) / 842.0;
            let (red, text): (Vec<_>, Vec<_>) =
                p.lines.iter().partition(|l| l.colour == Some([255, 0, 0]));

            // The circle: every point and the middle of every side.
            let mut length = 0.0;
            for side in red.iter().flat_map(|l| l.points.windows(2)) {
                let [a, b] = [side[0], side[1]].map(|[x, y]| Point::new(x.into(), y.into()));
                length += a.distance(b);
                for at in [a, a.midpoint(b)] {
                    let r = at.distance(Point::new(297.5 * pt, 421.0 * pt));
                    assert!((r - 200.0 * pt).abs() < 0.2, "{what}: {at:?} is {r} away");
                }
            }
            let round = 400.0 * pt * std::f64::consts::PI;
            assert!(length > 0.95 * round, "{what}: {length} of {round}");

            // The text: no line leaves its row, and every row is filled.
            let mut filled = vec![HashSet::new(); lines];
            for l in &text {
                let on = |f: fn(f32, f32) -> f32, i: usize| {
                    l.points.iter().map(|p| p[i]).reduce(f).unwrap_or_default()
                };
                let (top, bottom) = (f64::from(on(f32::min, 1)), f64::from(on(f32::max, 1)));
                let row = (0..lines).find(|&row| {
                    let base = baseline(row, size);
                    top > (base - 0.8 * size) * pt - 0.3 && bottom < (base + 0.25 * size) * pt + 0.3
                });
                let row = row.unwrap_or_else(|| panic!("{what}: ink from {top} to {bottom}"));
                filled[row].extend(on(f32::min, 0) as u32..=on(f32::max, 0) as u32);
            }
            for (row, columns) in filled.iter().enumerate() {
                let share = columns.len() as f64 / (450.0 * pt);
                assert!(share > 0.7, "{what}: row {row} is filled to {share}");
            }
        }
    }

    /// Very many long lines get coarser, not the small text among them: it
    /// never becomes boxes that are larger than its letters.
    #[test]
    fn many_long_lines_leave_small_text_as_it_is() {
        let blue = Some([0, 0, 255]);
        let mut paths = Vec::new();
        let mut random = 1u64;
        let mut at = || {
            random = random
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1);
            (random >> 40) as f64 % 1000.0
        };
        for _ in 0..60_000 {
            let line = format!("M{} {}L{} {}", at(), at(), at(), at());
            paths.push(path(&line, Some([255, 0, 0])));
        }
        for i in 0..4000 {
            let (x, y) = (f64::from(i % 80) * 12.0, f64::from(i / 80) * 18.0);
            paths.push(path(&format!("M{x} {y}h9v12h-9z"), blue));
        }
        let p = drawn(&paths, 1000.0, 160);
        assert!((100..=160 * POINTS_PER_PIXEL).contains(&points(&p)));
        let mut marks = 0;
        for l in p.lines.iter().filter(|l| l.colour == blue) {
            marks += 1;
            for i in 0..2 {
                let all = l.points.iter().map(|p| p[i]);
                let long = all.clone().fold(0.0, f32::max) - all.fold(999.0, f32::min);
                assert!(long < 9.0, "{:?}", l.points);
            }
        }
        assert!(marks > 500, "{marks}");
    }

    /// Many small circles are all there, each drawn in the same way.
    #[test]
    fn small_circles_all_look_the_same() {
        let p = page_picture(&circles_page(7000), 160);
        assert!(points(&p) <= 160 * POINTS_PER_PIXEL);
        assert_eq!(p.lines.len(), 7000);
        let kinds: HashSet<usize> = p.lines.iter().map(|l| l.points.len()).collect();
        assert_eq!(kinds.len(), 1, "{kinds:?}");
    }

    #[test]
    fn too_many_lines_are_too_detailed() {
        for e in [
            ImportError::TooManySegments,
            ImportError::DxfTooDetailed,
            ImportError::PdfUnpacksTooLarge { page: 0 },
        ] {
            let p = no_picture(Path::new("a.pdf"), e);
            assert!(matches!(p, Picture::TooDetailed(_)), "{p:?}");
        }
    }

    /// Very many lines all over the page: few points are left, and they
    /// still cover it.
    #[test]
    fn a_picture_has_a_limit_of_points() {
        let n = 400;
        let mut many = Vec::new();
        for i in 0..n * n {
            let (x, y) = (i % n, i / n);
            many.push(path(
                &format!("M{x} {y}l.9 .1l-.3 .8l-.4 -.6z"),
                Some([(i % 251) as u8, 0, 0]),
            ));
        }
        for px in [16, 160, 1000, 2048] {
            let p = drawn(&many, f64::from(n), px);
            let max = px as usize * POINTS_PER_PIXEL;
            assert!((100..=max).contains(&points(&p)), "{px}: {}", points(&p));
            let far = p.lines.iter().flat_map(|l| &l.points);
            let far = far.fold([0f32; 2], |m, p| [m[0].max(p[0]), m[1].max(p[1])]);
            assert!(far.iter().all(|v| *v > px as f32 * 0.7), "{px}: {far:?}");
        }
        // One long path is thinned out as well.
        let zigzag: String = (0..200_000)
            .map(|i| format!("L{} {}", i % 397, i * 7 % 389))
            .collect();
        let p = drawn(&[path(&format!("M0 0{zigzag}"), None)], 400.0, 160);
        assert!(
            (100..=160 * POINTS_PER_PIXEL).contains(&points(&p)),
            "{}",
            points(&p)
        );
    }

    #[test]
    fn a_plain_drawing_keeps_its_points_and_colours() {
        let red = Some([255, 0, 0]);
        let paths = [
            path("M10 10H50V60H10Z", red),
            path("M70 70H90", None),
            // Under the next one, so not seen.
            path("M70 20H90", None),
            path("M90 20H70", Some([0, 0, 255])),
            // Smaller than a pixel.
            path("M30 80h.1v.1z", red),
        ];
        let p = drawn(&paths, 100.0, 100);
        let square = [
            [10.0, 10.0],
            [50.0, 10.0],
            [50.0, 60.0],
            [10.0, 60.0],
            [10.0, 10.0],
        ];
        let want = [
            (red, square.to_vec()),
            (red, vec![[70.0, 70.0], [90.0, 70.0]]),
            (Some([0, 0, 255]), vec![[90.0, 20.0], [70.0, 20.0]]),
            (red, vec![[29.8, 80.05], [30.3, 80.05]]),
        ];
        let got: Vec<_> = p
            .lines
            .iter()
            .map(|l| (l.colour, l.points.clone()))
            .collect();
        assert_eq!(got, want);
        // A circle stays round.
        let round = path("M50 10A40 40 0 1 1 49.99 10Z", None);
        let p = drawn(&[round], 100.0, 100);
        assert_eq!(p.lines.len(), 1);
        for [x, y] in &p.lines[0].points {
            let r = (x - 50.0).hypot(y - 50.0);
            assert!((r - 40.0).abs() < 0.2, "{x} {y}");
        }
        assert!(points(&p) > 20);
        // A line without a height has a picture.
        let flat = Rect::new(0.0, 0.0, 80.0, 0.0);
        let p = coloured_lines(&[path("M0 0H80", None)], flat, 100, &|| false).unwrap();
        assert_eq!((p.size, points(&p)), ([100.0, 0.0], 2));
    }

    #[test]
    fn drawing_stops() {
        let page = Rect::new(0.0, 0.0, 9.0, 9.0);
        assert!(coloured_lines(&[path("M0 0H8", None)], page, 100, &|| true).is_none());
    }
}
