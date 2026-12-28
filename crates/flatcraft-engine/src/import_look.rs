//! Looking into a file before it is imported: which pages it has, which
//! unit of a drawing fits the mat, and a small picture of each. Nothing here
//! needs the session or changes anything. It takes long, so it runs on a
//! worker: everything it takes and returns can go to another thread.
//!
//! It promises nothing about the import: that reads the file again.
//! [`Looked::changed`] says whether it still is the file that was looked at.

use std::collections::HashSet;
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
}

impl Looked {
    /// Whether the file at `path` is another one by now, or gone. It reads
    /// only the size and the time of the file.
    pub fn changed(&self, path: &Path) -> bool {
        self.version.is_none() || crate::thumbnails::project_version(path) != self.version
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
    let look = guarded(|| look_into(path, usable, &stopped))
        .unwrap_or_else(|| Some(Look::Failed(broke_off())))?;
    (!stopped()).then_some(Looked { look, version })
}

fn look_into(path: &Path, usable: Option<Usable>, stopped: &dyn Fn() -> bool) -> Option<Look> {
    let failed = |why: String| Some(Look::Failed(clip(why)));
    let kind = match file_kind(path) {
        Ok(FileKind::Svg | FileKind::Raster) => return Some(Look::Plain),
        Ok(kind) => kind,
        Err(e) => return failed(sentence(e.to_string())),
    };
    let bytes = match crate::memo::read(path) {
        Ok(file) => file.bytes,
        Err(e) => return failed(sentence(e.text())),
    };
    if stopped() {
        return None;
    }
    if kind == FileKind::Pdf {
        return match pdf::sheets(&bytes) {
            Ok(sheets) if sheets.len() == 1 => Some(Look::Plain),
            Ok(sheets) => Some(Look::Pages((1..).zip(sheets).map(page_look).collect())),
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
pub const POINTS_PER_PIXEL: usize = 50;

impl Reader {
    /// The picture of `entry` of the file at `path`, `px` pixels on its
    /// longer side (16 to [`MAX_PICTURE_PX`]), from the lines and colours
    /// the import gives. Dashed lines are drawn whole.
    ///
    /// It has at most [`POINTS_PER_PIXEL`] points for each of the `px`, so
    /// 8000 in one of 160 pixels, however many lines the file has. What
    /// falls on the same half pixel is drawn once, and only as far as that
    /// is not enough, on larger spots.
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
            Err(e) => return Some(Picture::Failed(sentence(e.text()))),
        };
        if stopped() {
            return None;
        }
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
    let mut spot = 0.5;
    let lines = loop {
        let max = px as usize * POINTS_PER_PIXEL;
        match thinned(paths, to, spot, max, stopped)? {
            Some(lines) => break lines,
            // It ends: once a spot is as large as the picture there are
            // only a few of them.
            None => spot *= 2.0,
        }
    };
    let on = to.transform_rect_bbox(page);
    Some(ColouredLines {
        size: [all.width(), all.height()].map(|v| (v * scale) as f32),
        page: [on.x0, on.y0, on.x1, on.y1].map(|v| v as f32),
        lines,
    })
}

/// `paths` moved by `to`, without what falls on the same spots of `spot`
/// pixels as something that is there. `Some(None)` as soon as they have more
/// than `max` points, so it never keeps more; `None` when stopped.
fn thinned(
    paths: &[CutPath],
    to: Affine,
    spot: f64,
    max: usize,
    stopped: &dyn Fn() -> bool,
) -> Option<Option<Vec<ColouredLine>>> {
    // As the preview colours a piece without a colour of its own.
    let first = paths.iter().find_map(|p| p.color);
    let mut pen = Pen {
        spot,
        joined: HashSet::new(),
        lines: Vec::new(),
        points: 0,
        colour: None,
        at: Point::ZERO,
        goes_on: false,
    };
    // From the top, so the one that is seen stays.
    for path in paths.iter().rev() {
        if stopped() {
            return None;
        }
        pen.colour = path.color.or(first);
        pen.draw(path.path.iter().map(|el| to * el), max);
        if pen.points > max {
            return Some(None);
        }
    }
    pen.lines.reverse();
    Some(Some(pen.lines))
}

struct Pen {
    spot: f64,
    /// The pairs of spots that have a line between them.
    joined: HashSet<[[u32; 2]; 2]>,
    lines: Vec<ColouredLine>,
    points: usize,
    colour: Option<[u8; 3]>,
    /// The last point drawn or moved to.
    at: Point,
    /// Whether the last line ends at `at`.
    goes_on: bool,
}

impl Pen {
    fn draw(&mut self, path: impl IntoIterator<Item = PathEl>, max: usize) {
        let mut start = Point::ZERO;
        // A part of the path that is not longer than a spot so far.
        let mut dot = false;
        kurbo::flatten(path, self.spot / 4.0, |el| {
            if self.points > max {
                return;
            }
            let p = match el {
                PathEl::MoveTo(p) => {
                    if std::mem::take(&mut dot) {
                        self.dot();
                    }
                    (start, self.at, self.goes_on) = (p, p, false);
                    dot = false;
                    return;
                }
                PathEl::LineTo(p) => p,
                _ => start,
            };
            if self.spot_of(p) == self.spot_of(self.at) {
                dot |= !self.goes_on;
            } else {
                dot = false;
                self.line_to(p);
            }
        });
        if dot {
            self.dot();
        }
    }

    fn spot_of(&self, p: Point) -> [u32; 2] {
        [p.x, p.y].map(|v| (v / self.spot) as u32)
    }

    fn line_to(&mut self, p: Point) {
        let mut pair = [self.spot_of(self.at), self.spot_of(p)];
        pair.sort_unstable();
        let point = |p: Point| [p.x as f32, p.y as f32];
        if !self.joined.insert(pair) {
            self.goes_on = false;
        } else if self.goes_on
            && let Some(line) = self.lines.last_mut()
        {
            line.points.push(point(p));
            self.points += 1;
        } else {
            self.lines.push(ColouredLine {
                colour: self.colour,
                points: vec![point(self.at), point(p)],
            });
            self.points += 2;
            self.goes_on = true;
        }
        self.at = p;
    }

    /// Something smaller than a spot: a line of half a pixel, so it is seen.
    fn dot(&mut self) {
        let spot = self.spot_of(self.at);
        if self.joined.insert([spot, spot]) {
            let [x, y] = [self.at.x as f32, self.at.y as f32];
            self.lines.push(ColouredLine {
                colour: self.colour,
                points: vec![[x, y], [x + 0.5, y]],
            });
            self.points += 2;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::memo::tests::{CONVERTED, OPENED};
    use flatcraft_core::geometry::Paint;
    use flatcraft_import::pdf::testing::pages_pdf;
    use kurbo::BezPath;

    static GO: AtomicBool = AtomicBool::new(false);
    const PAGE: (&str, &[u8]) = ("/MediaBox [0 0 90 90]", b"20 20 50 30 re S");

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

    #[test]
    fn a_panic_is_kept_from_the_worker() {
        assert_eq!(guarded(|| 1), Some(1));
        assert_eq!(guarded(|| -> u8 { panic!("on purpose") }), None);
        assert!(broke_off().ends_with("which is a mistake in FlatCraft."));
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
        for px in [16, 160, 1000] {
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
        assert!((100..=8000).contains(&points(&p)), "{}", points(&p));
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
            (red, vec![[30.0, 80.0], [30.5, 80.0]]),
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
