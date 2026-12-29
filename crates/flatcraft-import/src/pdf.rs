//! PDF import: any page as SVG, sized in points, and the size of every page.

use std::sync::Arc;

use hayro_svg::hayro_interpret::InterpreterSettings;
use hayro_svg::hayro_syntax::object::dict::keys::{H, HEIGHT, USER_UNIT, W, WIDTH};
use hayro_svg::hayro_syntax::object::{Dict, Number, Object};
use hayro_svg::hayro_syntax::page::Page;
use hayro_svg::hayro_syntax::{LoadPdfError, Pdf, PdfData};
use hayro_svg::{RenderCache, SvgRenderSettings, convert};

use crate::ImportError;
use crate::svg::MAX_INPUT_BYTES;

mod drawn;
mod gradients;
mod unpack;

/// Error details. `ImportError::Parse` puts "The file could not be
/// parsed: " in front, so they are written to read well after it.
pub const LOCKED: &str = "it is locked with a password";
pub const NOT_A_PDF: &str = "it is not a PDF FlatCraft can read";
pub const NO_PAGES: &str = "it has no pages";
pub const NO_PAGE_SIZE: &str = "the size of its page cannot be read";

/// The most memory one picture in a PDF may unpack to: hayro unpacks
/// every picture on the page (as RGBA, 4 bytes a pixel) before FlatCraft
/// can drop it, and an allocation that fails ends the app.
pub const MAX_IMAGE_BYTES: u64 = crate::raster::MAX_ALLOC_BYTES;

/// The most the content of a page may unpack to (its lines and curves, and
/// those of the parts it draws, each counted once), and the most of it
/// that may be followed, each part as often as it is drawn. The SVG of a
/// page is usually as large as its content or larger, and an SVG over
/// 50 MB is refused as well. So a normal page over this limit would most
/// likely not import without it either.
pub const MAX_CONTENT_BYTES: usize = MAX_INPUT_BYTES;

/// The most parts (forms, patterns, masks, pictures and letters, also those
/// that draw nothing) a page may draw.
pub const MAX_DRAWS: u64 = 1_000_000;

/// The most all pictures drawn on a page may unpack to, one after the
/// other: 16 of the largest one allowed. A gradient that SVG does not know
/// becomes a picture too.
pub const MAX_PICTURE_BYTES: u64 = 16 * MAX_IMAGE_BYTES;

/// The most saves of the graphics state (`q`) that may be open at once,
/// in the page and the parts it draws. hayro keeps no more either.
pub const MAX_OPEN_SAVES: usize = 65_536;

/// The longest side a page can have: 100 m.
pub const MAX_PAGE_MM: f64 = 100_000.0;

/// The shortest side a page can have. FlatCraft is exact to this, so there
/// is nothing to cut on a smaller one.
pub const MIN_PAGE_MM: f64 = 0.01;

/// The largest `UserUnit`: "Acrobat 7.0 supports a maximum UserUnit value
/// of 75,000" (PDF Reference 1.6 and 1.7, appendix C).
const MAX_USER_UNIT: f64 = 75_000.0;

/// The most pages [`sheets`] lists.
pub const MAX_LISTED_PAGES: usize = 2000;

/// What a page may take, see the constants.
#[derive(Debug, Clone, Copy)]
struct Limits {
    image: u64,
    unpacked: usize,
    drawn: u64,
    draws: u64,
    pictures: u64,
    saves: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            image: MAX_IMAGE_BYTES,
            unpacked: MAX_CONTENT_BYTES,
            drawn: MAX_CONTENT_BYTES as u64,
            draws: MAX_DRAWS,
            pictures: MAX_PICTURE_BYTES,
            saves: MAX_OPEN_SAVES,
        }
    }
}

/// A page of a PDF as SVG.
#[derive(Debug, Clone)]
pub struct PdfPage {
    /// The page as an SVG document. Its width and height are in points
    /// (`pt`), so it imports at the page's real size. Its pictures are
    /// kept as 1 x 1 placeholders: FlatCraft cuts only lines, and a scan
    /// would make the SVG huge.
    pub svg: String,
    /// How many pages the PDF has.
    pub pages: usize,
    /// How many points a unit of the page is (its `/UserUnit`), as far as
    /// the size of `svg` counts it: 1 when the page names none that makes
    /// sense, and from [`page_svg_without_unit`].
    pub user_unit: f64,
    /// The page is the one Illustrator writes in place of a drawing it
    /// saves without "Create PDF Compatible File": a text that says so.
    pub without_drawing: bool,
}

/// The size of a page as it is shown: its crop box where that lies on the
/// media box, turned by its `/Rotate`, times its `/UserUnit`. The SVG of
/// [`page_svg`] has the same size.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sheet {
    pub width_mm: f64,
    pub height_mm: f64,
}

const MM_PER_POINT: f64 = 25.4 / 72.0;

/// The size of every page, in order; `None` for a page without a size that
/// makes sense (see [`MIN_PAGE_MM`] and [`MAX_PAGE_MM`]), which [`page_svg`] refuses. No page is
/// converted, so a page it refuses for another reason is in the list. The
/// errors for the whole file are those of [`page_svg`], and more than
/// [`MAX_LISTED_PAGES`] give `ImportError::TooManyPages`.
pub fn sheets(bytes: &[u8]) -> Result<Vec<Option<Sheet>>, ImportError> {
    crate::on_a_large_stack("pdf-sheets", || {
        let pdf = open(bytes)?;
        let pages = pages(&pdf)?;
        if pages.len() > MAX_LISTED_PAGES {
            return Err(ImportError::TooManyPages { pages: pages.len() });
        }
        Ok(pages.iter().map(|p| sheet(p, user_unit(p))).collect())
    })
}

/// The size of `page` when its unit is `unit` points.
fn sheet(page: &Page<'_>, unit: f64) -> Option<Sheet> {
    let (w, h) = page.render_dimensions();
    let [width_mm, height_mm] = [w, h].map(|v| f64::from(v) * unit * MM_PER_POINT);
    let makes_sense = |mm: f64| (MIN_PAGE_MM..=MAX_PAGE_MM).contains(&mm);
    (makes_sense(width_mm) && makes_sense(height_mm)).then_some(Sheet {
        width_mm,
        height_mm,
    })
}

/// How many points a unit of `page` is. It stands on the page itself, a
/// page does not take it from the page tree. A value that makes no sense
/// counts as 1.
fn user_unit(page: &Page<'_>) -> f64 {
    let unit = page.raw().get::<Number>(USER_UNIT);
    unit.map(|n| n.as_f64())
        .filter(|u| *u > 0.0 && *u <= MAX_USER_UNIT)
        .unwrap_or(1.0)
}

/// Page 1 of a PDF as SVG in the size saved projects have it, see
/// [`page_svg_without_unit`].
pub fn first_page_svg(bytes: &[u8]) -> Result<PdfPage, ImportError> {
    page_svg_without_unit(bytes, 0)
}

/// [`page_svg`] in the size it had before FlatCraft knew `/UserUnit`, and
/// without a check of that size: for objects saved before that, which must
/// not change when their drawing is made again.
pub fn page_svg_without_unit(bytes: &[u8], page: usize) -> Result<PdfPage, ImportError> {
    page_svg_within(bytes, page, &Limits::default(), Size::WithoutUnit)
}

/// Which size a page gets.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Size {
    /// The real one, as in [`sheets`].
    Real,
    /// See [`page_svg_without_unit`].
    WithoutUnit,
}

/// Converts a page of a PDF to SVG; `page` 0 is the first one. Files over
/// 50 MB give `ImportError::TooLarge`; a locked, broken or empty PDF gives
/// `ImportError::Parse` with `LOCKED`, `NOT_A_PDF` or `NO_PAGES`; a page
/// past the last one gives `ImportError::NoSuchPage`, and one without a size
/// that makes sense `ImportError::Parse` with `NO_PAGE_SIZE`.
///
/// The limits count for this page only, and before it is converted: a
/// picture that unpacks to more than [`MAX_IMAGE_BYTES`] gives
/// `ImportError::PdfImageTooLarge`; content past [`MAX_CONTENT_BYTES`]
/// gives `ImportError::PdfUnpacksTooLarge`; and a page that draws its parts
/// too often `ImportError::PdfDrawsTooMuch`.
pub fn page_svg(bytes: &[u8], page: usize) -> Result<PdfPage, ImportError> {
    page_svg_within(bytes, page, &Limits::default(), Size::Real)
}

/// [`page_svg`] with other limits, or in another size.
///
/// hayro follows a pattern, a mask or a letter at most 50 deep from where
/// it was set. So a pattern painted in the deepest form can show another
/// one in its deepest form, and so on: 50 + 49 + 48 ... parts inside each
/// other. That needs the large stack.
fn page_svg_within(
    bytes: &[u8],
    page: usize,
    limits: &Limits,
    size: Size,
) -> Result<PdfPage, ImportError> {
    crate::on_a_large_stack("pdf-import", || {
        read_page(&open(bytes)?, page, limits, size)
    })
}

/// A PDF that stays open, so its pages are read one after the other without
/// opening the file for each. Every page has the limits and the stack of
/// [`page_svg`].
pub struct OpenPdf {
    bytes: Arc<[u8]>,
    /// `None` after a page broke off with a panic: that can leave hayro's
    /// locks and caches in any state, so the next page opens the file again.
    pdf: Option<Pdf>,
    units: Vec<f64>,
}

impl OpenPdf {
    /// Opens the file; its errors are those of [`page_svg`] for the whole
    /// file.
    pub fn new(bytes: Arc<[u8]>) -> Result<Self, ImportError> {
        let (pdf, units) = crate::on_a_large_stack("pdf-open", || {
            let pdf = open_shared(&bytes)?;
            let units = pages(&pdf)?.iter().map(user_unit).collect();
            Ok((pdf, units))
        })?;
        Ok(Self {
            bytes,
            pdf: Some(pdf),
            units,
        })
    }

    pub fn bytes(&self) -> &Arc<[u8]> {
        &self.bytes
    }

    /// How many points a unit of each page is, see [`PdfPage::user_unit`]:
    /// one for every page of the file, at least one.
    pub fn units(&self) -> &[f64] {
        &self.units
    }

    /// [`page_svg`] of this file.
    pub fn page_svg(&mut self, page: usize) -> Result<PdfPage, ImportError> {
        self.read(|pdf| read_page(pdf, page, &Limits::default(), Size::Real))
    }

    /// [`page_svg_without_unit`] of this file.
    pub fn page_svg_without_unit(&mut self, page: usize) -> Result<PdfPage, ImportError> {
        self.read(|pdf| read_page(pdf, page, &Limits::default(), Size::WithoutUnit))
    }

    fn read<T: Send>(
        &mut self,
        read: impl FnOnce(&Pdf) -> Result<T, ImportError> + Send,
    ) -> Result<T, ImportError> {
        let (bytes, kept) = (&self.bytes, self.pdf.take());
        // The thread owns the open file, so a panic takes it along.
        let (pdf, result) = crate::on_a_large_stack("pdf-import", move || {
            let pdf = match kept {
                Some(pdf) => pdf,
                None => open_shared(bytes)?,
            };
            let result = read(&pdf);
            Ok((pdf, result))
        })?;
        self.pdf = Some(pdf);
        result
    }
}

fn read_page(
    pdf: &Pdf,
    number: usize,
    limits: &Limits,
    size: Size,
) -> Result<PdfPage, ImportError> {
    let all = pages(pdf)?;
    let pages = all.len();
    let page = all.get(number).ok_or(ImportError::NoSuchPage {
        page: number,
        pages,
    })?;
    let user_unit = match size {
        Size::Real => user_unit(page),
        Size::WithoutUnit => 1.0,
    };
    if size == Size::Real && sheet(page, user_unit).is_none() {
        return Err(ImportError::Parse(NO_PAGE_SIZE.into()));
    }
    // hayro has no setting to leave pictures out and no limit for the
    // content (0.10: InterpreterSettings and SvgRenderSettings), so both
    // are checked first.
    if drawn::check(page, number, limits)? {
        gradients::check(page, number, limits)?;
    }
    let (w, h) = page.render_dimensions();
    let cache = RenderCache::new();
    let svg = convert(
        page,
        &cache,
        &InterpreterSettings::default(),
        &SvgRenderSettings::default(),
    );
    Ok(PdfPage {
        svg: without_pictures(&in_points(svg, [w, h], user_unit)?),
        pages,
        user_unit,
        without_drawing: pages == 1 && says_no_drawing(page),
    })
}

/// How the text starts that Illustrator writes on the page of a file it
/// saves without a PDF: "This is an Adobe Illustrator File that was saved
/// without PDF Content." Only its letters: spaces can be steps between them.
const NO_DRAWING: &[u8] = b"ThisisanAdobeIllustratorFilethatwassavedwithoutPDFContent";

/// Whether `page` is only a text that starts with [`NO_DRAWING`]. A page
/// that quotes it further on, or that draws a path or a part (a form, a
/// picture) as well, has something of its own. Its content must have passed
/// [`drawn::check`]. Only text in a font whose codes are letters is
/// understood.
fn says_no_drawing(page: &Page<'_>) -> bool {
    use hayro_svg::hayro_syntax::content::ops::TypedInstruction as Op;
    let mut letters: Vec<u8> = Vec::new();
    let mut take = |text: &[u8]| {
        let more = NO_DRAWING.len() - letters.len();
        letters.extend(text.iter().filter(|c| c.is_ascii_alphabetic()).take(more));
        NO_DRAWING.starts_with(&letters)
    };
    let mut ops = page.typed_operations();
    while let Some(op) = ops.next() {
        let goes_on = match op {
            Op::StrokePath(_)
            | Op::CloseAndStrokePath(_)
            | Op::FillPathNonZero(_)
            | Op::FillPathNonZeroCompatibility(_)
            | Op::FillPathEvenOdd(_)
            | Op::FillAndStrokeNonZero(_)
            | Op::FillAndStrokeEvenOdd(_)
            | Op::CloseFillAndStrokeNonZero(_)
            | Op::CloseFillAndStrokeEvenOdd(_)
            | Op::Shading(_)
            | Op::XObject(_)
            | Op::InlineImage(_) => false,
            Op::ShowText(t) => take(t.0.as_bytes()),
            Op::NextLineAndShowText(t) => take(t.0.as_bytes()),
            Op::ShowTextWithParameters(t) => take(t.2.as_bytes()),
            Op::ShowTexts(t) => t.0.iter::<Object<'_>>().all(|o| match o {
                Object::String(s) => take(s.as_bytes()),
                _ => true,
            }),
            _ => true,
        };
        if !goes_on {
            return false;
        }
    }
    letters == NO_DRAWING
}

fn open(bytes: &[u8]) -> Result<Pdf, ImportError> {
    // hayro keeps the bytes, so it needs a copy of its own.
    within_size(bytes)?;
    open_data(bytes.to_vec())
}

/// [`open`] without a copy of the bytes.
fn open_shared(bytes: &Arc<[u8]>) -> Result<Pdf, ImportError> {
    within_size(bytes)?;
    open_data(Arc::new(Arc::clone(bytes)))
}

fn within_size(bytes: &[u8]) -> Result<(), ImportError> {
    match bytes.len() > MAX_INPUT_BYTES {
        true => Err(ImportError::TooLarge),
        false => Ok(()),
    }
}

fn open_data(data: impl Into<PdfData>) -> Result<Pdf, ImportError> {
    Pdf::new(data).map_err(|e| ImportError::Parse(load_error(&e).into()))
}

/// The pages of `pdf`, at least one.
fn pages(pdf: &Pdf) -> Result<&[Page<'_>], ImportError> {
    let pages: &[Page<'_>] = pdf.pages();
    if pages.is_empty() {
        return Err(ImportError::Parse(NO_PAGES.into()));
    }
    Ok(pages)
}

fn load_error(e: &LoadPdfError) -> &'static str {
    match e {
        LoadPdfError::Decryption(_) => LOCKED,
        LoadPdfError::Invalid => NOT_A_PDF,
    }
}

/// What a picture of `dict` with `colours` for each pixel unpacks to in
/// hayro, in bytes (as RGBA, or more when it has more colours). Its
/// size is `Width` and `Height`, or `W` and `H` for one in a content
/// stream; hayro sizes the pixels by these.
fn image_bytes(dict: &Dict<'_>, colours: u64) -> u64 {
    let side = |short: &[u8], long: &[u8]| {
        dict.get::<u32>(short)
            .or_else(|| dict.get::<u32>(long))
            .unwrap_or(0)
    };
    let pixels = u64::from(side(W, WIDTH)) * u64::from(side(H, HEIGHT));
    pixels.saturating_mul(colours.max(4))
}

/// hayro writes the root's size as plain numbers (user units, which usvg
/// reads as px). The page is in points, so the first `width` and `height`
/// get the `pt` unit, times `unit`; the `viewBox` stays and maps the units
/// of the page to them. A root without them is refused: imported as it is,
/// the page would come in at 75 % of its size.
fn in_points(svg: String, size: [f32; 2], unit: f64) -> Result<String, ImportError> {
    let [(width, wide), (height, high)] =
        [("width", size[0]), ("height", size[1])].map(|(n, v)| {
            // As f32 again: a unit of 1 gives the number as hayro wrote it.
            let points = (f64::from(v) * unit) as f32;
            (format!("{n}=\"{v}\""), format!("{n}=\"{points}pt\""))
        });
    let root_end = svg.find('>').unwrap_or(svg.len());
    let root = &svg[..root_end];
    if !(root.contains(&width) && root.contains(&height)) {
        return Err(ImportError::Parse(NO_PAGE_SIZE.into()));
    }
    Ok(svg.replacen(&width, &wide, 1).replacen(&height, &high, 1))
}

/// The SVG hayro writes for a picture starts its pixels with this.
const PICTURE_DATA: &str = "xlink:href=\"data:";

/// A transparent PNG of 1 x 1 pixel, as a data URL.
const PLACEHOLDER: &str = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==";

/// `svg` with the pixels of every picture replaced by [`PLACEHOLDER`]: its
/// place and size stay, so the SVG import still counts it as skipped.
fn without_pictures(svg: &str) -> String {
    let mut out = String::with_capacity(svg.len().min(1 << 20));
    let mut rest = svg;
    while let Some(at) = rest.find(PICTURE_DATA) {
        let start = at + PICTURE_DATA.len() - "data:".len();
        out.push_str(&rest[..start]);
        out.push_str(PLACEHOLDER);
        // Base64 holds no quote: the value ends at the next one.
        rest = match rest[start..].find('"') {
            Some(end) => &rest[start + end..],
            None => "",
        };
    }
    out.push_str(rest);
    out
}

/// PDFs made in the tests.
#[cfg(any(test, feature = "testing"))]
pub mod testing {
    /// A PDF of one 100 x 100 pt page. `resources` and `content` go in as
    /// they are; `objects` are the objects 5, 6, ... as `(dictionary,
    /// stream bytes)`.
    pub fn pdf(resources: &str, content: &[u8], objects: &[(&str, &[u8])]) -> Vec<u8> {
        let mut bodies: Vec<Vec<u8>> = vec![
            b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
            b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
            format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Resources {resources} /Contents 4 0 R >>"
            )
            .into_bytes(),
            stream("<<", content),
        ];
        for (dict, data) in objects {
            bodies.push(stream(dict, data));
        }
        file(&bodies)
    }

    /// A PDF of several pages. Each page is `(entries, content)`: the
    /// entries of its dictionary, `/MediaBox` too, go in as they are.
    /// `objects` follow the pages, the first one has the number
    /// `3 + 2 * pages.len()`.
    pub fn pages_pdf(pages: &[(&str, &[u8])], objects: &[(&str, &[u8])]) -> Vec<u8> {
        let kids: String = (0..pages.len())
            .map(|i| format!("{} 0 R ", 3 + 2 * i))
            .collect();
        let mut bodies: Vec<Vec<u8>> = vec![
            b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
            format!("<< /Type /Pages /Kids [{kids}] /Count {} >>", pages.len()).into_bytes(),
        ];
        for (i, (entries, content)) in pages.iter().enumerate() {
            bodies.push(
                format!(
                    "<< /Type /Page /Parent 2 0 R {entries} /Contents {} 0 R >>",
                    4 + 2 * i
                )
                .into_bytes(),
            );
            bodies.push(stream("<<", content));
        }
        bodies.extend(objects.iter().map(|(dict, data)| stream(dict, data)));
        file(&bodies)
    }

    /// The file with `bodies` as its objects 1, 2, ...
    fn file(bodies: &[Vec<u8>]) -> Vec<u8> {
        let mut out = b"%PDF-1.4\n".to_vec();
        let mut offsets = Vec::new();
        for (i, body) in bodies.iter().enumerate() {
            offsets.push(out.len());
            out.extend(format!("{} 0 obj\n", i + 1).bytes());
            out.extend(body);
            out.extend(b"\nendobj\n");
        }
        let xref = out.len();
        out.extend(format!("xref\n0 {}\n0000000000 65535 f \n", bodies.len() + 1).bytes());
        for o in offsets {
            out.extend(format!("{o:010} 00000 n \n").bytes());
        }
        out.extend(
            format!(
                "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
                bodies.len() + 1
            )
            .bytes(),
        );
        out
    }

    /// A stream object: `dict` is a dictionary without its closing `>>`.
    fn stream(dict: &str, data: &[u8]) -> Vec<u8> {
        let mut out = format!("{dict} /Length {} >>\nstream\n", data.len()).into_bytes();
        out.extend(data);
        out.extend(b"\nendstream");
        out
    }

    /// A PDF whose page shows only a picture of `w` x `h` RGB pixels (the
    /// pixels given are grey; a huge size is only declared).
    pub fn picture_pdf(w: u32, h: u32) -> Vec<u8> {
        let pixels = vec![128u8; (w.min(64) * h.min(64) * 3) as usize];
        let image = format!(
            "<< /Type /XObject /Subtype /Image /Width {w} /Height {h} /ColorSpace /DeviceRGB /BitsPerComponent 8"
        );
        pdf(
            "<< /XObject << /Im0 5 0 R >> >>",
            b"q 80 0 0 80 10 10 cm /Im0 Do Q",
            &[(&image, &pixels)],
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ImportError;
    use flatcraft_core::units::px_to_mm;

    const SQUARE: &[u8] = include_bytes!("../tests/fixtures/square_20mm.pdf");
    const TWO: &[u8] = include_bytes!("../tests/fixtures/two_pages.pdf");
    const NOT_PDF: &[u8] = include_bytes!("../tests/fixtures/not_a_pdf.pdf");

    fn first_page_svg_within(bytes: &[u8], limits: &Limits) -> Result<PdfPage, ImportError> {
        page_svg_within(bytes, 0, limits, Size::Real)
    }

    /// The value of the root's `name="..."` attribute.
    fn attr<'a>(svg: &'a str, name: &str) -> &'a str {
        let start = svg.find(&format!(" {name}=\"")).unwrap() + name.len() + 3;
        let len = svg[start..].find('"').unwrap();
        &svg[start..start + len]
    }

    fn tree(svg: &str) -> usvg::Tree {
        usvg::Tree::from_str(svg, &usvg::Options::default(), &usvg::Resolvers::default()).unwrap()
    }

    #[test]
    fn the_first_page_is_svg_sized_in_points() {
        let page = first_page_svg(SQUARE).unwrap();
        assert_eq!(page.pages, 1);
        for (name, want) in [("width", 595.276), ("height", 841.89)] {
            let v = attr(&page.svg, name);
            let pt: f64 = v
                .strip_suffix("pt")
                .unwrap_or_else(|| panic!("{v}"))
                .parse()
                .unwrap();
            assert!((pt - want).abs() < 0.01, "{name} {v}");
        }
        assert!(attr(&page.svg, "viewBox").starts_with("0 0 595.27"));
        let size = tree(&page.svg).size();
        assert!((px_to_mm(f64::from(size.width())) - 210.0).abs() < 0.01);
        assert!((px_to_mm(f64::from(size.height())) - 297.0).abs() < 0.01);
    }

    #[test]
    fn two_pages_are_counted() {
        let page = first_page_svg(TWO).unwrap();
        assert_eq!(page.pages, 2);
        let svg = crate::svg::import_svg(page.svg.as_bytes(), Default::default()).unwrap();
        assert_eq!(svg.paths.len(), 1);
        // hayro's page clip holds the square, so it is not "clip ignored".
        assert!(svg.warnings.is_empty(), "{:?}", svg.warnings);
        let b = flatcraft_core::geometry::bounds(&svg.paths).unwrap();
        for (got, want) in [(b.x0, 30.0), (b.y0, 30.0), (b.x1, 50.0), (b.y1, 50.0)] {
            assert!((got - want).abs() < 0.01, "{b:?}");
        }
    }

    /// Three pages with a line of their own.
    fn three_pages() -> Arc<[u8]> {
        let page = "/MediaBox [0 0 100 100]";
        let pages: [(&str, &[u8]); 3] = [
            (page, b"0 0 m 10 9 l S"),
            ("/MediaBox [0 0 100 100] /UserUnit 2", b"0 0 m 20 9 l S"),
            (page, b"0 0 m 30 9 l S"),
        ];
        testing::pages_pdf(&pages, &[]).into()
    }

    /// An open file gives what [`page_svg`] gives, in any order.
    #[test]
    fn an_open_pdf_reads_every_page() {
        let bytes = three_pages();
        let mut pdf = OpenPdf::new(bytes.clone()).unwrap();
        assert_eq!(pdf.units(), [1.0, 2.0, 1.0]);
        for page in [2, 0, 1, 1] {
            let (a, b) = (pdf.page_svg(page), page_svg(&bytes, page));
            assert_eq!(a.unwrap().svg, b.unwrap().svg);
            let (a, b) = (
                pdf.page_svg_without_unit(page),
                page_svg_without_unit(&bytes, page),
            );
            assert_eq!(a.unwrap().svg, b.unwrap().svg);
        }
        assert!(matches!(
            pdf.page_svg(3),
            Err(ImportError::NoSuchPage { page: 3, pages: 3 })
        ));
        // The limits of a page hold here too, and only for that page.
        let sheet = "/MediaBox [0 0 90 90]";
        let huge = format!("{sheet} /Resources << /XObject << /I 9 0 R >> >>");
        let saves = b"q ".repeat(MAX_OPEN_SAVES + 1);
        let bytes = testing::pages_pdf(
            &[
                (sheet, b"10 10 20 20 re S"),
                (&huge, b"/I Do"),
                (sheet, &saves),
            ],
            &[(
                "<< /Type /XObject /Subtype /Image /Width 40000 /Height 40000 /ColorSpace /DeviceRGB /BitsPerComponent 8",
                &[128; 3],
            )],
        );
        let mut pdf = OpenPdf::new(bytes.into()).unwrap();
        for _ in 0..2 {
            for real in [true, false] {
                let mut read = |page| match real {
                    true => pdf.page_svg(page).map(|p| p.svg.len()),
                    false => pdf.page_svg_without_unit(page).map(|p| p.svg.len()),
                };
                let r = read(1);
                assert!(matches!(r, Err(ImportError::PdfImageTooLarge)), "{r:?}");
                let r = read(2);
                assert!(
                    matches!(r, Err(ImportError::PdfDrawsTooMuch { page: 2 })),
                    "{r:?}"
                );
                assert!(read(0).is_ok());
            }
        }
        assert!(matches!(
            OpenPdf::new(NOT_PDF.into()).map(|_| ()),
            Err(ImportError::Parse(t)) if t == NOT_A_PDF
        ));
    }

    /// The bytes of a PDF that cannot be read while `broken` is set.
    struct Breaks {
        bytes: Arc<[u8]>,
        broken: Arc<std::sync::atomic::AtomicBool>,
    }

    impl AsRef<[u8]> for Breaks {
        fn as_ref(&self) -> &[u8] {
            assert!(
                !self.broken.load(std::sync::atomic::Ordering::Relaxed),
                "test: the reader breaks off"
            );
            &self.bytes
        }
    }

    /// A panic inside hayro while a page is read is the error of that page.
    /// The next one is read from a file opened again: this one stays broken,
    /// so a page read from it would fail as well.
    #[test]
    fn a_page_that_panics_stops_only_itself() {
        let mut pdf = OpenPdf::new(three_pages()).unwrap();
        let broken = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let data = Breaks {
            bytes: three_pages(),
            broken: broken.clone(),
        };
        pdf.pdf = Some(open_data(Arc::new(data)).unwrap());
        assert!(pdf.page_svg(0).is_ok());
        broken.store(true, std::sync::atomic::Ordering::Relaxed);
        let r = pdf.page_svg(1).map(|p| p.svg.len());
        assert!(
            matches!(&r, Err(ImportError::Parse(t)) if t == crate::BROKE_OFF),
            "{r:?}"
        );
        for page in 0..3 {
            assert!(pdf.page_svg(page).is_ok(), "{page}");
        }
    }

    /// The page Illustrator writes when it saves no PDF is known by its
    /// words; a drawing with other words is one.
    #[test]
    fn a_page_that_says_there_is_no_drawing_is_known() {
        let page = "/MediaBox [0 0 200 200] /Resources << /Font << /H << /Type /Font /Subtype /Type1 /BaseFont /Helvetica >> >> >>";
        let says: &[u8] =
            b"0 0 200 200 re W n BT /H 9 Tf 9 TL (This is an Adobe\\256 Illustrator\\256 ) Tj T* (File that was ) Tj [(sa) 20 (ved without )] TJ (PDF Content.) ' (To Place or open this file) ' ET";
        let other: &[u8] = b"BT /H 9 Tf (This is an Adobe Illustrator File that was saved) Tj ET";
        // A help sheet that quotes it, and a drawing with these words.
        let quote: &[u8] = b"BT /H 9 Tf 9 TL (If you read) Tj (This is an Adobe Illustrator File that was saved without PDF Content) ' (save it again.) ' ET";
        let drawn = [&b"20 20 50 30 re S "[..], says].concat();
        let drawn_after = [says, b" 20 20 m 50 30 l 9 9 l b*"].concat();
        let form = [says, b" /F Do"].concat();
        let read = |pages: &[(&str, &[u8])]| {
            let pdf = testing::pages_pdf(pages, &[]);
            page_svg(&pdf, 0).unwrap().without_drawing
        };
        assert!(read(&[(page, says)]));
        for not in [other, quote, &drawn, &drawn_after, &form] {
            assert!(!read(&[(page, not)]), "{}", String::from_utf8_lossy(not));
        }
        assert!(!read(&[(page, says), (page, other)]));
    }

    fn image_limit(image: u64) -> Limits {
        Limits {
            image,
            ..Limits::default()
        }
    }

    /// Objects 5, 6, ...: forms that each draw the next one `times`
    /// times, `deep` of them, and a last one that draws a line.
    fn nested_forms(deep: usize, times: usize) -> Vec<u8> {
        let form = "<< /Type /XObject /Subtype /Form /BBox [0 0 100 100]";
        let mut objects: Vec<(String, Vec<u8>)> = (0..deep)
            .map(|i| {
                let next = format!("{form} /Resources << /XObject << /F {} 0 R >> >>", 6 + i);
                (next, b"/F Do ".repeat(times))
            })
            .collect();
        objects.push((form.into(), b"0 0 m 9 9 l S".to_vec()));
        let objects: Vec<_> = objects.iter().map(|(d, c)| (&d[..], &c[..])).collect();
        testing::pdf("<< /XObject << /F 5 0 R >> >>", b"/F Do", &objects)
    }

    /// How hayro writes the line of [`nested_forms`].
    const LINE: &str = "M0,0 L9,9";

    fn is_too_much(r: Result<PdfPage, ImportError>) {
        let r = r.map(|p| p.svg.len());
        assert!(
            matches!(r, Err(ImportError::PdfDrawsTooMuch { page: 0 })),
            "{r:?}"
        );
    }

    /// Forms that draw each other: every draw counts as often as it
    /// happens, and the page is refused before hayro follows them.
    #[test]
    fn nested_forms_are_counted_as_often_as_they_draw() {
        // The page, the first form, then 3, 9 and 27 draws.
        let small = nested_forms(3, 3);
        let page = first_page_svg_within(&small, &few_draws(41)).unwrap();
        assert_eq!(page.svg.matches(LINE).count(), 27);
        is_too_much(first_page_svg_within(&small, &few_draws(40)));
        // Ten thousand million draws, refused at the low limit.
        is_too_much(first_page_svg_within(
            &nested_forms(10, 10),
            &few_draws(1000),
        ));
    }

    /// The same content drawn again and again counts each time.
    #[test]
    fn content_drawn_again_counts_again() {
        let small = nested_forms(1, 100);
        let drawn = |drawn| Limits {
            drawn,
            ..Limits::default()
        };
        // "/F Do", 100 times "/F Do " and 100 times the line.
        assert!(first_page_svg_within(&small, &drawn(5 + 600 + 1300)).is_ok());
        is_too_much(first_page_svg_within(&small, &drawn(5 + 600 + 1299)));
    }

    /// Forms that draw themselves, or each other in a circle, end: hayro
    /// finds no form inside itself, and the count follows it.
    #[test]
    fn forms_in_a_circle_end() {
        let form = "<< /Type /XObject /Subtype /Form /BBox [0 0 100 100] /Resources << /XObject << /A 5 0 R /B 6 0 R >> >>";
        let circle = testing::pdf(
            "<< /XObject << /A 5 0 R >> >>",
            b"/A Do",
            &[
                (form, b"0 0 m 9 9 l S /A Do /A Do /B Do /B Do"),
                (form, b"0 0 m 9 9 l S /A Do /A Do /B Do /B Do"),
            ],
        );
        let page = first_page_svg_within(&circle, &few_draws(20)).unwrap();
        assert!((1..20).contains(&page.svg.matches(LINE).count()));
    }

    fn few_draws(draws: u64) -> Limits {
        Limits {
            draws,
            ..Limits::default()
        }
    }

    /// Eight objects of `head` (given the number of the next one), each
    /// with `content`, on a page with the same content.
    fn nested(head: impl Fn(usize) -> String, resources: &str, content: &[u8]) -> Vec<u8> {
        let heads: Vec<String> = (6..14).map(head).collect();
        let mut objects: Vec<_> = heads.iter().map(|h| (&h[..], content)).collect();
        objects.push(("<< /Subtype /Form /BBox [0 0 9 9]", b"0 0 m"));
        testing::pdf(resources, content, &objects)
    }

    /// Patterns in patterns do not multiply: hayro draws each once for
    /// each place, here three.
    #[test]
    fn nested_patterns_count_once_for_each_place() {
        let head = |n: usize| {
            format!(
                "<< /PatternType 1 /PaintType 1 /TilingType 1 /BBox [0 0 9 9] /XStep 9 /YStep 9 /Resources << /Pattern << /P {n} 0 R >> >>"
            )
        };
        let content = b"/Pattern cs /P scn 0 0 5 5 re f 1 0 0 1 1 1 cm 0 0 5 5 re f 1 0 0 1 1 1 cm 0 0 5 5 re f";
        let pdf = nested(head, "<< /Pattern << /P 5 0 R >> >>", content);
        let page = first_page_svg_within(&pdf, &few_draws(30)).unwrap();
        assert_eq!(page.svg.matches("<pattern ").count(), 8 * 3);
        is_too_much(first_page_svg_within(&pdf, &few_draws(20)));
    }

    /// A pattern is drawn once for each place, however much is filled
    /// with it there.
    #[test]
    fn a_pattern_at_one_place_counts_once() {
        let head = "<< /PatternType 1 /PaintType 1 /TilingType 1 /BBox [0 0 9 9] /XStep 9 /YStep 9 /Resources << >>";
        let content = [
            b"/Pattern cs ".to_vec(),
            b"/P scn 0 0 5 5 re f ".repeat(500),
        ]
        .concat();
        let pdf = testing::pdf(
            "<< /Pattern << /P 5 0 R >> >>",
            &content,
            &[(head, b"0 0 m 9 9 l S")],
        );
        assert!(first_page_svg_within(&pdf, &few_draws(2)).is_ok());
        is_too_much(first_page_svg_within(&pdf, &few_draws(1)));
    }

    #[test]
    fn nested_masks_are_counted() {
        let state =
            |n: usize| format!("<< /ExtGState << /M << /SMask << /S /Alpha /G {n} 0 R >> >> >> >>");
        let head = |n: usize| {
            format!(
                "<< /Subtype /Form /BBox [0 0 9 9] /Group << /S /Transparency >> /Resources {}",
                state(n)
            )
        };
        let content = b"/M gs 0 0 5 5 re f 1 0 0 1 1 1 cm /M gs 0 0 5 5 re f 1 0 0 1 1 1 cm /M gs 0 0 5 5 re f";
        let pdf = nested(head, &state(5), content);
        is_too_much(first_page_svg_within(&pdf, &few_draws(1000)));
    }

    #[test]
    fn nested_letters_that_are_drawings_are_counted() {
        let font = |n: usize| {
            format!(
                "<< /Font << /T << /Type /Font /Subtype /Type3 /FontBBox [0 0 9 9] /FontMatrix [1 0 0 1 0 0] /FirstChar 97 /LastChar 97 /Widths [1] /Encoding << /Differences [97 /a] >> /CharProcs << /a {n} 0 R >> >> >> >>"
            )
        };
        let head = |n: usize| format!("<< /Resources {}", font(n));
        let pdf = nested(head, &font(5), b"9 0 d0 BT /T 1 Tf (aaa) Tj ET");
        is_too_much(first_page_svg_within(&pdf, &few_draws(1000)));
    }

    /// An annotation draws forms too.
    #[test]
    fn annotations_are_counted() {
        let mut noted = nested_forms(5, 5);
        let at = noted.windows(9).position(|w| w == b"/Contents").unwrap();
        noted.splice(
            at..at,
            *b"/Annots [<< /Rect [0 0 9 9] /AP << /N 5 0 R >> >>] ",
        );
        let page = first_page_svg(&noted).unwrap();
        assert_eq!(page.svg.matches(LINE).count(), 2 * 3125);
        let once = few_draws(1 + 1 + 5 + 25 + 125 + 625 + 3125);
        assert!(first_page_svg_within(&nested_forms(5, 5), &once).is_ok());
        is_too_much(first_page_svg_within(&noted, &once));
    }

    /// `data` packed as `/FlateDecode` holds it.
    fn flate(data: &[u8]) -> Vec<u8> {
        use std::io::Write as _;
        let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::best());
        z.write_all(data).unwrap();
        z.finish().unwrap()
    }

    /// Content that unpacks to more than the limit is refused with that
    /// reason, on the page, in a form, and as a sum of parts.
    #[test]
    fn content_that_unpacks_to_too_much_is_refused_first() {
        let form = "<< /Type /XObject /Subtype /Form /BBox [0 0 100 100] /Filter /FlateDecode";
        let line = b"0 0 m 9 9 l S ".repeat(100);
        let packed = flate(&line);
        assert!(packed.len() < 100);
        let one = testing::pdf(
            "<< /XObject << /F 5 0 R >> >>",
            b"/F Do",
            &[(form, &packed)],
        );
        let two = testing::pdf(
            "<< /XObject << /F 5 0 R /G 6 0 R >> >>",
            b"/F Do /G Do",
            &[(form, &packed), (form, &packed)],
        );
        let unpacked = |unpacked| Limits {
            unpacked,
            ..Limits::default()
        };
        for (pdf, size) in [(one, 5 + 1400), (two, 11 + 2800)] {
            assert!(first_page_svg_within(&pdf, &unpacked(size)).is_ok());
            let r = first_page_svg_within(&pdf, &unpacked(size - 1)).map(|p| p.svg.len());
            assert!(
                matches!(r, Err(ImportError::PdfUnpacksTooLarge { page: 0 })),
                "{r:?}"
            );
        }
        let page = testing::pdf("<< >>", &line, &[]);
        let r = first_page_svg_within(&page, &unpacked(1399)).map(|p| p.svg.len());
        assert!(
            matches!(r, Err(ImportError::PdfUnpacksTooLarge { page: 0 })),
            "{r:?}"
        );
    }

    /// A normal drawing with very many curves stays far below the limits.
    #[test]
    fn a_large_normal_drawing_is_read() {
        let content: String = (0..30_000)
            .map(|i| {
                let (x, y) = (i % 200, i / 200);
                format!("q 0 0 0 RG 0.5 w {x}.25 {y}.5 m {x}.75 {y}.25 {x}.5 {y}.75 {x}.1 {y}.9 c h S Q\n")
            })
            .collect();
        let tenth = Limits {
            unpacked: MAX_CONTENT_BYTES / 10,
            drawn: MAX_CONTENT_BYTES as u64 / 10,
            draws: MAX_DRAWS / 10,
            ..Limits::default()
        };
        let pdf = testing::pdf("<< >>", content.as_bytes(), &[]);
        let page = first_page_svg_within(&pdf, &tenth).unwrap();
        assert_eq!(page.svg.matches("stroke=\"#000000\"").count(), 30_000);
    }

    /// Saves of the graphics state that stay open are counted together, in
    /// the page and in its forms; closed ones do not count.
    #[test]
    fn too_many_open_saves_are_refused() {
        let saves = |saves| Limits {
            saves,
            ..Limits::default()
        };
        let open = testing::pdf("<< >>", &b"q ".repeat(10), &[]);
        assert!(first_page_svg_within(&open, &saves(10)).is_ok());
        is_too_much(first_page_svg_within(&open, &saves(9)));
        let closed = testing::pdf("<< >>", &b"q Q ".repeat(100), &[]);
        assert!(first_page_svg_within(&closed, &saves(1)).is_ok());
        let form = "<< /Type /XObject /Subtype /Form /BBox [0 0 100 100]";
        let nested = testing::pdf(
            "<< /XObject << /F 5 0 R >> >>",
            b"q q /F Do Q Q q q /F Do",
            &[(form, b"q q q")],
        );
        assert!(first_page_svg_within(&nested, &saves(5)).is_ok());
        is_too_much(first_page_svg_within(&nested, &saves(4)));
        let many = testing::pdf("<< >>", &b"q ".repeat(MAX_OPEN_SAVES + 1), &[]);
        is_too_much(first_page_svg(&many));
    }

    /// A picture that says it is small can still unpack to very much: what
    /// it really unpacks to counts, also for its mask and one written in
    /// the content.
    #[test]
    fn a_picture_counts_what_it_unpacks_to() {
        let packed = flate(&[0; 100_000]);
        let image = "<< /Type /XObject /Subtype /Image /Width 10 /Height 10 /ColorSpace /DeviceGray /BitsPerComponent 8";
        let large = format!("{image} /Filter /FlateDecode");
        let masked = format!("{image} /SMask 6 0 R");
        let resources = "<< /XObject << /I 5 0 R >> >>";
        let object = testing::pdf(resources, b"/I Do", &[(&large, &packed)]);
        let mask = testing::pdf(
            resources,
            b"/I Do",
            &[(&masked, &[0; 100]), (&large, &packed)],
        );
        let inline = [
            b"BI /W 10 /H 10 /CS /G /BPC 8 /F /Fl ID ",
            &packed[..],
            b" EI",
        ]
        .concat();
        let inline = testing::pdf("<< >>", &inline, &[]);
        for (pdf, what) in [(&object, "object"), (&mask, "mask"), (&inline, "inline")] {
            assert!(first_page_svg_within(pdf, &image_limit(100_000)).is_ok());
            let r = first_page_svg_within(pdf, &image_limit(99_999)).map(|p| p.svg.len());
            assert!(
                matches!(r, Err(ImportError::PdfImageTooLarge)),
                "{what}: {r:?}"
            );
        }
        // All together they have a reason of their own.
        let twice = testing::pdf(resources, b"/I Do /I Do", &[(&large, &packed)]);
        let pictures = |pictures| Limits {
            pictures,
            ..Limits::default()
        };
        assert!(first_page_svg_within(&twice, &pictures(200_000)).is_ok());
        let r = first_page_svg_within(&twice, &pictures(199_999)).map(|p| p.svg.len());
        assert!(
            matches!(r, Err(ImportError::PdfPicturesTooLarge { page: 0 })),
            "{r:?}"
        );
    }

    /// A Type 3 font (its letters are drawings) with `encoding`; its
    /// letters are the objects 5 and 6.
    fn drawn_font(encoding: &str) -> String {
        format!(
            "<< /Type /Font /Subtype /Type3 /FontBBox [0 0 9 9] /FontMatrix [1 0 0 1 0 0] /FirstChar 97 /LastChar 98 /Widths [1 1] /Encoding {encoding} /CharProcs << /a 5 0 R /b 6 0 R >> /Resources << /XObject << /F 7 0 R >> >> >>"
        )
    }

    /// A page that shows letters: `a` is long and draws one line, `b` is
    /// short and draws a form ten times.
    fn letters(resources: &str, content: &[u8]) -> Vec<u8> {
        let long = b"9 0 d0 0 0 m 9 9 l S ".repeat(10);
        testing::pdf(
            resources,
            content,
            &[
                ("<<", &long),
                ("<<", &[&b"9 0 d0 "[..], &b"/F Do ".repeat(10)].concat()),
                ("<< /Subtype /Form /BBox [0 0 9 9]", b"0 0 m 9 9 l S"),
            ],
        )
    }

    /// Two fonts written in the same resources are two fonts.
    #[test]
    fn a_second_font_in_the_resources_is_counted() {
        let resources = format!(
            "<< /Font << /A << /Type /Font /Subtype /Type1 /BaseFont /Helvetica >> /T {} >> >>",
            drawn_font("<< /Differences [97 /a /b] >>")
        );
        let pdf = letters(&resources, b"BT /A 1 Tf (a) Tj /T 1 Tf (bb) Tj ET");
        // The page, a letter that is an outline, and two that are drawings.
        assert!(first_page_svg_within(&pdf, &few_draws(2 + 2 * 11)).is_ok());
        is_too_much(first_page_svg_within(&pdf, &few_draws(1 + 2 * 11)));
    }

    /// The graphics state can set the font too.
    #[test]
    fn a_font_of_the_graphics_state_is_counted() {
        let resources = format!(
            "<< /ExtGState << /G << /Font [{} 1] >> >> >>",
            drawn_font("<< /Differences [97 /a /b] >>")
        );
        let pdf = letters(&resources, b"BT /G gs (bb) Tj ET");
        assert!(first_page_svg_within(&pdf, &few_draws(1 + 2 * 11)).is_ok());
        is_too_much(first_page_svg_within(&pdf, &few_draws(2 * 11)));
    }

    /// Without `Differences` FlatCraft does not know which drawing a letter
    /// is: each counts as the one that draws the most.
    #[test]
    fn letters_without_a_name_count_as_the_heaviest() {
        for encoding in ["/WinAnsiEncoding", "<< /Differences [97 /a] >>"] {
            let resources = format!("<< /Font << /T {} >> >>", drawn_font(encoding));
            let pdf = letters(&resources, b"BT /T 1 Tf (bb) Tj ET");
            assert!(first_page_svg_within(&pdf, &few_draws(1 + 2 * 11)).is_ok());
            is_too_much(first_page_svg_within(&pdf, &few_draws(2 * 11)));
        }
    }

    /// hayro goes on to `/Filter` when it does not know the name in `/F`.
    #[test]
    fn an_unknown_short_filter_hides_nothing() {
        let form = "<< /Type /XObject /Subtype /Form /BBox [0 0 100 100] /F /Nothing /Filter [/FlateDecode]";
        let packed = flate(&b"0 0 m 9 9 l S ".repeat(100));
        let pdf = testing::pdf(
            "<< /XObject << /F 5 0 R >> >>",
            b"/F Do",
            &[(form, &packed)],
        );
        let unpacked = |unpacked| Limits {
            unpacked,
            ..Limits::default()
        };
        let page = first_page_svg_within(&pdf, &unpacked(5 + 1400)).unwrap();
        assert_eq!(page.svg.matches(LINE).count(), 100);
        let r = first_page_svg_within(&pdf, &unpacked(1400)).map(|p| p.svg.len());
        assert!(
            matches!(r, Err(ImportError::PdfUnpacksTooLarge { page: 0 })),
            "{r:?}"
        );
    }

    /// A mask counts once for each place, also when it is set again there.
    #[test]
    fn a_mask_at_one_place_counts_once() {
        let pdf = testing::pdf(
            "<< /ExtGState << /M << /SMask << /S /Alpha /G 5 0 R >> >> >> >>",
            b"/M gs 0 0 5 5 re f /M gs 0 0 5 5 re f",
            &[(
                "<< /Subtype /Form /BBox [0 0 9 9] /Group << /S /Transparency >>",
                b"0 0 m 9 9 l S",
            )],
        );
        assert!(first_page_svg_within(&pdf, &few_draws(2)).is_ok());
        is_too_much(first_page_svg_within(&pdf, &few_draws(1)));
    }

    /// A picture of 100 x 100 pixels, 40000 bytes. The tests set the limit
    /// just below it: a picture that is not measured would be read.
    const PICTURE: &str = "<< /Type /XObject /Subtype /Image /Width 100 /Height 100 /ColorSpace /DeviceRGB /BitsPerComponent 8";
    const TILE: &str =
        "<< /PatternType 1 /PaintType 1 /TilingType 1 /BBox [0 0 100 100] /XStep 100 /YStep 100";
    const FORM: &str = "<< /Type /XObject /Subtype /Form /BBox [0 0 100 100]";

    /// The picture on the page is counted: it goes through at its size,
    /// and not at one byte less.
    #[track_caller]
    fn picture_is_measured(pdf: &[u8]) {
        first_page_svg_within(pdf, &image_limit(40_000)).unwrap();
        let r = first_page_svg_within(pdf, &image_limit(39_999)).map(|p| p.svg.len());
        assert!(matches!(r, Err(ImportError::PdfImageTooLarge)), "{r:?}");
    }

    /// The font [`drawn_font`] without resources: `a` is object 5, `b`
    /// object 6.
    fn bare_font(encoding: &str) -> String {
        format!(
            "<< /Type /Font /Subtype /Type3 /FontBBox [0 0 9 9] /FontMatrix [1 0 0 1 0 0] /FirstChar 97 /LastChar 98 /Widths [1 1] /Encoding {encoding} /CharProcs << /a 5 0 R /b 6 0 R >> >>"
        )
    }

    /// hayro counts how deep a pattern is from where its colour was set,
    /// not from where it paints.
    #[test]
    fn a_pattern_set_outside_is_followed_in_the_deepest_form() {
        let tile = format!("{TILE} /Resources << /XObject << /I 5 0 R >> >>");
        let forms: Vec<String> = (8..57)
            .map(|n| format!("{FORM} /Resources << /XObject << /F {n} 0 R >> >>"))
            .collect();
        let mut objects: Vec<(&str, &[u8])> = vec![(PICTURE, &[128; 3]), (&tile, b"/I Do")];
        objects.extend(forms.iter().map(|f| (&f[..], &b"/F Do"[..])));
        objects.push((FORM, b"0 0 50 50 re f"));
        picture_is_measured(&testing::pdf(
            "<< /Pattern << /P 6 0 R >> /XObject << /F 7 0 R >> >>",
            b"/Pattern cs /P scn /F Do",
            &objects,
        ));
    }

    /// hayro keeps the font when the one in the graphics state is broken.
    #[test]
    fn a_broken_font_in_the_graphics_state_changes_nothing() {
        let font = bare_font("<< /Differences [97 /a /b] >>");
        let helvetica = "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>";
        for broken in [
            format!("[{helvetica}]"),
            "[7 1]".into(),
            format!("[{helvetica} /X]"),
        ] {
            let resources = format!(
                "<< /Font << /T {font} >> /ExtGState << /G << /Font {broken} >> >> /XObject << /I 7 0 R >> >>"
            );
            picture_is_measured(&testing::pdf(
                &resources,
                b"BT /T 1 Tf /G gs (a) Tj ET",
                &[
                    ("<<", b"9 0 d0 /I Do"),
                    ("<<", b"9 0 d0"),
                    (PICTURE, &[128; 3]),
                ],
            ));
        }
    }

    /// What the heaviest letter takes depends on the colour, the
    /// resources and the depth it is shown with.
    #[test]
    fn the_heaviest_letter_is_found_again_when_it_can_differ() {
        let font = bare_font("/StandardEncoding");
        let tile = format!("{TILE} /Resources << /XObject << /I 7 0 R >> >>");
        // Black first, then with a pattern that shows the picture.
        picture_is_measured(&testing::pdf(
            &format!("<< /Font << /T {font} >> /Pattern << /P 8 0 R >> >>"),
            b"BT /T 1 Tf (a) Tj /Pattern cs /P scn (a) Tj ET",
            &[
                ("<<", b"9 0 0 0 9 9 d1 0 0 9 9 re f"),
                ("<<", b"9 0 0 0 9 9 d1 0 0 9 9 re f"),
                (PICTURE, &[128; 3]),
                (&tile, b"/I Do"),
            ],
        ));
        // The letters have no resources: only in the form is there an `/I`.
        let form = format!("{FORM} /Resources << /XObject << /I 7 0 R >> >>");
        picture_is_measured(&testing::pdf(
            &format!("<< /Font << /T {font} >> /XObject << /F 8 0 R >> >>"),
            b"BT /T 1 Tf (a) Tj ET /F Do",
            &[
                ("<<", b"9 0 d0 /I Do"),
                ("<<", b"9 0 d0 /I Do"),
                (PICTURE, &[128; 3]),
                (&form, b"BT (a) Tj ET"),
            ],
        ));
        // At the last depth a letter draws no form, higher up it does. The
        // font has resources of its own, so only the depth differs.
        let own = font.replace(
            "/CharProcs",
            "/Resources << /XObject << /F 7 0 R >> >> /CharProcs",
        );
        let deep: Vec<String> = (10..58)
            .map(|n| format!("{FORM} /Resources << /XObject << /N {n} 0 R >> >>"))
            .collect();
        let shown = format!("{FORM} /Resources << /XObject << /I 8 0 R >> >>");
        let mut objects: Vec<(&str, &[u8])> = vec![
            ("<<", b"9 0 d0 /F Do"),
            ("<<", b"9 0 d0 /F Do"),
            (&shown, b"/I Do"),
            (PICTURE, &[128; 3]),
        ];
        objects.extend(deep.iter().map(|f| (&f[..], &b"/N Do"[..])));
        objects.push((FORM, b"BT (a) Tj ET"));
        picture_is_measured(&testing::pdf(
            &format!("<< /Font << /T {own} >> /XObject << /N 9 0 R >> >>"),
            b"/T 1 Tf /N Do BT (a) Tj ET",
            &objects,
        ));
    }

    /// Finding the heaviest letter again and again is work too.
    #[test]
    fn finding_the_heaviest_letter_is_bounded() {
        let font = bare_font("/StandardEncoding");
        let patterns: String = (0..50).map(|i| format!("/P{i} {} 0 R ", 7 + i)).collect();
        let show: String = (0..50).map(|i| format!("/P{i} scn (a) Tj ")).collect();
        let mut objects: Vec<(&str, &[u8])> = vec![("<<", b"9 0 d0 0 0 m 9 9 l S"); 2];
        objects.extend([(TILE, &b"0 0 m"[..]); 50]);
        let pdf = testing::pdf(
            &format!("<< /Font << /T {font} >> /Pattern << {patterns} >> >>"),
            format!("BT /T 1 Tf /Pattern cs {show} ET").as_bytes(),
            &objects,
        );
        // The page and 50 letters are drawn, 100 are tried.
        assert!(first_page_svg_within(&pdf, &few_draws(100)).is_ok());
        is_too_much(first_page_svg_within(&pdf, &few_draws(99)));
    }

    /// A letter that is only a shape (`d1`) is painted in the colour of
    /// the text, whatever colour it sets itself, also by a form in it, a
    /// shading, or another such letter. One without `d0` is a shape too.
    #[test]
    fn a_letter_that_is_a_shape_keeps_the_colour_of_the_text() {
        let font = bare_font("<< /Differences [97 /a /b] >>");
        let tile = format!("{TILE} /Resources << /XObject << /I 7 0 R >> >>");
        let resources = format!(
            "<< /Font << /T {font} >> /Pattern << /P 8 0 R >> /XObject << /F 9 0 R >> /Shading << /S << /ShadingType 2 /ColorSpace /DeviceGray /Coords [0 0 9 9] /Function << /FunctionType 2 /Domain [0 1] /N 1 >> >> >> >>"
        );
        for letter in [
            "9 0 0 0 9 9 d1 0 g 0 0 9 9 re f",
            "9 0 0 0 9 9 d1 0 G 0 0 9 9 re S",
            "0 g 0 0 9 9 re f",
            "9 0 0 0 9 9 d1 0 g /F Do",
            "9 0 0 0 9 9 d1 /S sh",
            "9 0 0 0 9 9 d1 0 g BT /T 1 Tf (b) Tj ET",
        ] {
            picture_is_measured(&testing::pdf(
                &resources,
                b"BT /T 1 Tf /Pattern cs /P scn /Pattern CS /P SCN (a) Tj ET",
                &[
                    ("<<", letter.as_bytes()),
                    ("<<", b"9 0 0 0 9 9 d1 0 g 0 0 9 9 re f"),
                    (PICTURE, &[128; 3]),
                    (&tile, b"/I Do"),
                    (FORM, b"0 g 0 0 9 9 re f"),
                ],
            ));
        }
    }

    /// hayro takes all names that are no text for the same one.
    #[test]
    fn a_letter_with_an_unreadable_name_is_followed() {
        let font = "<< /Type /Font /Subtype /Type3 /FontBBox [0 0 9 9] /FontMatrix [1 0 0 1 0 0] /FirstChar 97 /LastChar 97 /Widths [1] /Encoding << /Differences [97 /#fe] >> /CharProcs << /#ff 5 0 R >> >>";
        picture_is_measured(&testing::pdf(
            &format!("<< /Font << /T {font} >> /XObject << /I 6 0 R >> >>"),
            b"BT /T 1 Tf (a) Tj ET",
            &[("<<", b"9 0 d0 /I Do"), (PICTURE, &[128; 3])],
        ));
    }

    /// Where hayro draws a pattern or a mask twice, it counts twice. In
    /// parts that nest, a single one too few would double at each level.
    #[test]
    fn what_hayro_draws_twice_counts_twice() {
        let stencil = "<< /Subtype /Image /ImageMask true /Height 8 /Width";
        let (narrow, wide) = (format!("{stencil} 8"), format!("{stencil} 16"));
        let group = format!("{FORM} /Group << /S /Transparency >>");
        let colours = TILE.replace("/PaintType 1", "/PaintType 2");
        let square: &[u8] = b"0 0 9 9 re f";
        let resources = "<< /Pattern << /P 5 0 R >> /XObject << /A 6 0 R /B 7 0 R >> /ExtGState << /H << /ca 0.5 >> /M << /SMask << /S /Alpha /G 5 0 R >> >> >> /Font << /H << /Type /Font /Subtype /Type1 /BaseFont /Helvetica >> >> /ColorSpace << /G [/Pattern /DeviceGray] /C [/Pattern [/CalGray << /WhitePoint [0.95 1 1.09] /Gamma 3 >>]] >> >>";
        type Case<'a> = (&'a str, &'a [u8], &'a [(&'a str, &'a [u8])], &'a str, u64);
        let cases: [Case<'_>; 6] = [
            (
                "a group starts with full opacity",
                b"/Pattern cs /P scn /H gs 0 0 9 9 re f /A Do",
                &[(TILE, square), (&group, square)],
                "<pattern ",
                1,
            ),
            (
                "stencils of two sizes",
                b"/Pattern cs /P scn /A Do /B Do",
                &[(TILE, square), (&narrow, &[0; 8]), (&wide, &[0; 16])],
                "<pattern ",
                2,
            ),
            (
                "letters filled and stroked",
                b"/Pattern cs /P scn /Pattern CS /P SCN BT 2 Tr /H 9 Tf 5 5 Td (a) Tj ET",
                &[(TILE, square)],
                "<pattern ",
                // The letter.
                1,
            ),
            (
                "the same number in two colour spaces",
                b"/G cs 0.5 /P scn 0 0 9 9 re f /C cs 0.5 /P scn 0 0 9 9 re f",
                &[(&colours, square)],
                "<pattern ",
                0,
            ),
            (
                "a mask before and after a clip takes effect",
                b"0 0 5 5 re W /M gs n 0 0 9 9 re f /M gs 0 0 9 9 re f",
                &[(&group, square)],
                "<mask ",
                0,
            ),
            (
                "a mask before and after text that clips",
                b"/M gs 0 0 9 9 re f BT 7 Tr /H 9 Tf (a) Tj ET /M gs 0 0 9 9 re f",
                &[(&group, square)],
                "<mask ",
                // The letter.
                1,
            ),
        ];
        for (what, content, objects, drawn, others) in cases {
            let pdf = testing::pdf(resources, content, objects);
            let page = first_page_svg_within(&pdf, &few_draws(1 + others + 2)).unwrap();
            assert_eq!(page.svg.matches(drawn).count(), 2, "{what}: {}", page.svg);
            let r = first_page_svg_within(&pdf, &few_draws(others + 2)).map(|p| p.svg.len());
            assert!(
                matches!(r, Err(ImportError::PdfDrawsTooMuch { page: 0 })),
                "{what}: {r:?}"
            );
        }
    }

    /// A pattern with colours of its own is the same one whatever colour
    /// space is set: hayro draws it once, so it counts once.
    #[test]
    fn a_pattern_with_its_own_colours_counts_once_in_every_colour_space() {
        let pdf = testing::pdf(
            "<< /Pattern << /P 5 0 R >> /ColorSpace << /G [/Pattern /DeviceGray] /C [/Pattern /DeviceRGB] >> >>",
            b"/G cs 0.5 /P scn 0 0 9 9 re f /C cs 1 0 0 /P scn 0 0 9 9 re f /Pattern cs /P scn 0 0 9 9 re f",
            &[(TILE, b"0 0 9 9 re f")],
        );
        let page = first_page_svg_within(&pdf, &few_draws(2)).unwrap();
        assert_eq!(page.svg.matches("<pattern ").count(), 1, "{}", page.svg);
        is_too_much(first_page_svg_within(&pdf, &few_draws(1)));
    }

    /// Text clips once, at its `ET`. A later `BT ET` without such text
    /// changes no clip, so a mask set again there is the same one. The mode
    /// itself stays set: text shown later clips again.
    #[test]
    fn text_clips_only_where_it_is_shown() {
        let resources = "<< /ExtGState << /M << /SMask << /S /Alpha /G 5 0 R >> >> >> /Font << /H << /Type /Font /Subtype /Type1 /BaseFont /Helvetica >> >> >>";
        let group = format!("{FORM} /Group << /S /Transparency >>");
        // How many masks are drawn, and how many letters.
        let cases: [(&[u8], u64, u64); 3] = [
            (
                b"BT 7 Tr /H 9 Tf (a) Tj ET /M gs 0 0 9 9 re f BT ET /M gs 0 0 9 9 re f",
                1,
                1,
            ),
            (b"/M gs 0 0 9 9 re f BT 7 Tr ET /M gs 0 0 9 9 re f", 1, 0),
            (
                b"BT 7 Tr /H 9 Tf (a) Tj ET /M gs 0 0 9 9 re f BT 3 3 Td (a) Tj ET /M gs 0 0 9 9 re f",
                2,
                2,
            ),
        ];
        for (content, masks, letters) in cases {
            let what = String::from_utf8_lossy(content);
            let pdf = testing::pdf(resources, content, &[(&group, b"0 0 9 9 re f")]);
            let page = first_page_svg_within(&pdf, &few_draws(1 + masks + letters));
            let page = page.unwrap_or_else(|e| panic!("{what}: {e}"));
            assert_eq!(page.svg.matches("<mask ").count() as u64, masks, "{what}");
            let less = few_draws(masks + letters);
            is_too_much(first_page_svg_within(&pdf, &less));
        }
    }

    /// A pattern in the deepest form shows a pattern in its deepest form,
    /// and so on: 50 + 49 + 48 ... parts inside each other.
    #[test]
    fn parts_far_inside_each_other_do_not_overflow_the_stack() {
        // Object 5 + d is the form that lies d deep, 55 + d the pattern.
        let resources = |d: usize| {
            format!(
                "<< /XObject << /F {} 0 R >> /Pattern << /P {} 0 R >> >>",
                5 + d,
                55 + d
            )
        };
        let forms: Vec<String> = (0..50)
            .map(|d| format!("{FORM} /Resources << /XObject << /F {} 0 R >> >>", 6 + d))
            .collect();
        let tiles: Vec<String> = (0..50)
            .map(|d| format!("{TILE} /Resources {}", resources(d + 1)))
            .collect();
        let content: &[u8] = b"/Pattern cs /P scn /F Do";
        let mut objects: Vec<(&str, &[u8])> = Vec::new();
        objects.extend(forms[..49].iter().map(|f| (&f[..], &b"/F Do"[..])));
        objects.push((FORM, b"0 0 9 9 re f"));
        objects.extend(tiles.iter().map(|t| (&t[..], content)));
        let pdf = testing::pdf(&resources(0), content, &objects);
        let page = first_page_svg(&pdf).unwrap();
        assert!(page.svg.matches("<pattern ").count() > 40);
        // The import of the SVG goes through it too.
        crate::svg::import_svg(page.svg.as_bytes(), Default::default()).unwrap();
    }

    /// Letters of any font cost memory, also those that draw nothing: a
    /// space, invisible text, a letter its font has no drawing for.
    #[test]
    fn letters_that_draw_nothing_are_counted() {
        let plain = "<< /Font << /T << /Type /Font /Subtype /Type1 /BaseFont /Helvetica >> >> >>";
        let drawn = format!(
            "<< /Font << /T {} >> >>",
            drawn_font("<< /Differences [97 /c] >>")
        );
        for (resources, text) in [
            (plain, "3 Tr (aaaa) Tj (aaaaaa) Tj"),
            (plain, "(          ) Tj"),
            (plain, "[(     ) 9 (     )] TJ"),
            (&drawn, "(aaaaaaaaaa) Tj"),
        ] {
            let pdf = letters(resources, format!("BT /T 1 Tf {text} ET").as_bytes());
            assert!(
                first_page_svg_within(&pdf, &few_draws(11)).is_ok(),
                "{text}"
            );
            let r = first_page_svg_within(&pdf, &few_draws(10)).map(|p| p.svg.len());
            assert!(
                matches!(r, Err(ImportError::PdfTooManyLetters { page: 0 })),
                "{text}: {r:?}"
            );
        }
    }

    /// Letters are named only where they are what takes the most: here the
    /// page draws a part again and again, and each has one letter.
    #[test]
    fn parts_with_a_letter_each_are_no_text_that_is_too_long() {
        let pdf = testing::pdf(
            "<< /XObject << /F 5 0 R >> >>",
            &b"/F Do ".repeat(20),
            &[(
                "<< /Type /XObject /Subtype /Form /BBox [0 0 9 9] /Resources << /Font << /T << /Type /Font /Subtype /Type1 /BaseFont /Helvetica >> >> >>",
                b"BT /T 1 Tf (a) Tj ET",
            )],
        );
        assert!(first_page_svg_within(&pdf, &few_draws(41)).is_ok());
        is_too_much(first_page_svg_within(&pdf, &few_draws(40)));
    }

    /// hayro keeps a byte for every colour of a pixel, whatever its stream
    /// has, so a picture with many colours takes more than its size says.
    #[test]
    fn a_picture_with_many_colours_counts_them() {
        const CMYK: &str = "/DeviceCMYK << /FunctionType 2 /Domain [0 1 0 1 0 1 0 1 0 1 0 1] /C0 [0 0 0 0] /C1 [1 1 1 1] /N 1 >>";
        let six = format!("[/DeviceN [/A /B /C /D /E /F] {CMYK}]");
        let image = "<< /Type /XObject /Subtype /Image /Width 100 /Height 10 /BitsPerComponent 1";
        let own = format!("{image} /ColorSpace {six}");
        let named = format!("{image} /ColorSpace /Six");
        let resources = format!("<< /ColorSpace << /Six {six} >> /XObject << /I 5 0 R >> >>");
        let inline = b"BI /W 100 /H 10 /CS /Six /BPC 1 ID \x80 EI";
        for (pdf, what) in [
            (
                testing::pdf(&resources, b"/I Do", &[(&own, &[0; 9])]),
                "own",
            ),
            (
                testing::pdf(&resources, b"/I Do", &[(&named, &[0; 9])]),
                "named",
            ),
            (testing::pdf(&resources, inline, &[]), "inline"),
        ] {
            assert!(
                first_page_svg_within(&pdf, &image_limit(6000)).is_ok(),
                "{what}"
            );
            let r = first_page_svg_within(&pdf, &image_limit(5999)).map(|p| p.svg.len());
            assert!(
                matches!(r, Err(ImportError::PdfImageTooLarge)),
                "{what}: {r:?}"
            );
        }
    }

    /// A gradient that SVG does not know (here one by a function of x and
    /// y) becomes a picture as large as the shape it fills, also where the
    /// shape leaves the page.
    #[test]
    fn a_gradient_that_becomes_a_picture_has_a_limit() {
        let shading =
            "<< /ShadingType 1 /ColorSpace /DeviceRGB /Matrix [100 0 0 100 0 0] /Function 5 0 R >>";
        let pattern = format!("/P << /PatternType 2 /Shading {shading} >>");
        let own = format!("/Resources << /Pattern << {pattern} >> >>");
        let resources = format!(
            "<< /Shading << /S {shading} >> /Pattern << {pattern} /T 6 0 R >> /XObject << /F 7 0 R >> /Font << /H << /Type /Font /Subtype /Type1 /BaseFont /Helvetica >> >> >>"
        );
        let function = "<< /FunctionType 4 /Domain [0 1 0 1] /Range [0 1 0 1 0 1]";
        let tile = format!(
            "<< /PatternType 1 /PaintType 1 /TilingType 1 /BBox [0 0 200 200] /XStep 200 /YStep 200 {own}"
        );
        let form = format!("<< /Type /XObject /Subtype /Form /BBox [0 0 100 100] {own}");
        let page = |content: &str| {
            let fill = b"/Pattern cs /P scn 0 0 200 100 re f";
            testing::pdf(
                &resources,
                content.as_bytes(),
                &[(function, b"{ 0.5 }"), (&tile, fill), (&form, fill)],
            )
        };
        let too_large = |r: Result<PdfPage, ImportError>, content: &str| {
            let r = r.map(|p| p.svg.len());
            assert!(
                matches!(r, Err(ImportError::PdfGradientsTooLarge { page: 0 })),
                "{content}: {r:?}"
            );
        };
        // 200 x 100 pixels each, 20 bytes a pixel.
        for content in [
            "/Pattern cs /P scn 0 0 200 100 re f",
            "/Pattern cs /P scn 2 0 0 1 0 0 cm 0 0 100 100 re f",
            "/Pattern cs /P scn 0 0 m 200 0 l 100 100 l f",
            "/Pattern CS /P SCN 10 w 20 20 180 80 re S",
            "/Pattern cs /T scn 0 0 5 5 re f",
            "/F Do",
        ] {
            let pdf = page(content);
            let r = first_page_svg_within(&pdf, &image_limit(410_000)).map(|p| p.svg.len());
            assert!(r.is_ok(), "{content}: {r:?}");
            too_large(first_page_svg_within(&pdf, &image_limit(390_000)), content);
        }
        // Letters, and a gradient that fills the whole page.
        for content in ["BT /H 900 Tf /Pattern cs /P scn (H) Tj ET", "/S sh"] {
            let pdf = page(content);
            assert!(first_page_svg(&pdf).is_ok(), "{content}");
            too_large(first_page_svg_within(&pdf, &image_limit(150_000)), content);
        }
        // Many of them count together, one drawn again only once.
        let many = page("/Pattern cs /P scn 0 0 200 100 re f 0 0 200 100 re f 1 0 200 100 re f");
        let pictures = |pictures| Limits {
            pictures,
            ..Limits::default()
        };
        assert!(first_page_svg_within(&many, &pictures(820_000)).is_ok());
        let r = first_page_svg_within(&many, &pictures(780_000)).map(|p| p.svg.len());
        assert!(
            matches!(r, Err(ImportError::PdfGradientsTooLarge { page: 0 })),
            "{r:?}"
        );
        // The real limit, on a small page: 2 million x 2 million points.
        let huge = "/Pattern cs /P scn 0 0 2000000 2000000 re f";
        too_large(first_page_svg(&page(huge)), huge);
        // One that stays a gradient has none.
        let plain = testing::pdf(
            "<< /Pattern << /P << /PatternType 2 /Shading << /ShadingType 2 /ColorSpace /DeviceRGB /Coords [0 0 100 0] /Function << /FunctionType 2 /Domain [0 1] /C0 [0 0 0] /C1 [1 0 0] /N 1 >> >> >> >> >>",
            huge.as_bytes(),
            &[],
        );
        assert!(first_page_svg_within(&plain, &image_limit(1000)).is_ok());
    }

    /// The PDFs of the project stay far below the limits.
    #[test]
    fn the_pdfs_of_the_project_are_far_from_the_limits() {
        let tight = Limits {
            image: 1000,
            unpacked: MAX_CONTENT_BYTES / 10_000,
            drawn: MAX_CONTENT_BYTES as u64 / 10_000,
            draws: MAX_DRAWS / 10_000,
            pictures: 1000,
            saves: 6,
        };
        for pdf in [SQUARE, TWO] {
            first_page_svg_within(pdf, &tight).unwrap();
        }
    }

    /// A picture too big to unpack is refused before hayro unpacks it:
    /// a picture object, one written in the page, and one in a form.
    #[test]
    fn a_picture_too_large_to_unpack_is_refused_first() {
        // 100 x 100 RGBA is 40000 bytes: a limit just below refuses it,
        // so the check is tested without a huge allocation.
        let small = testing::picture_pdf(100, 100);
        assert!(first_page_svg_within(&small, &image_limit(40_000)).is_ok());
        assert!(matches!(
            first_page_svg_within(&small, &image_limit(39_999)),
            Err(ImportError::PdfImageTooLarge)
        ));
        let inline = testing::pdf(
            "<< >>",
            b"q 80 0 0 80 10 10 cm BI /W 100 /H 100 /CS /RGB /BPC 8 ID \x80\x80\x80 EI Q",
            &[],
        );
        assert!(matches!(
            first_page_svg_within(&inline, &image_limit(39_999)),
            Err(ImportError::PdfImageTooLarge)
        ));
        let form = testing::pdf(
            "<< /XObject << /Fm0 5 0 R >> >>",
            b"/Fm0 Do",
            &[(
                "<< /Type /XObject /Subtype /Form /BBox [0 0 100 100]",
                b"BI /W 100 /H 100 /CS /RGB /BPC 8 ID \x80\x80\x80 EI",
            )],
        );
        assert!(matches!(
            first_page_svg_within(&form, &image_limit(39_999)),
            Err(ImportError::PdfImageTooLarge)
        ));
        // The real limit: 40000 x 40000 pixels would be 6.4 GB.
        let huge = testing::picture_pdf(40_000, 40_000);
        let err = first_page_svg(&huge).unwrap_err();
        assert!(matches!(err, ImportError::PdfImageTooLarge), "{err:?}");
        assert!(err.to_string().contains("too large"), "{err}");
    }

    /// The pictures of a page are kept as tiny placeholders: the SVG
    /// stays small, and the import still says they were skipped.
    #[test]
    fn pictures_are_kept_as_placeholders() {
        let page = first_page_svg(&testing::picture_pdf(64, 64)).unwrap();
        assert!(page.svg.contains(PLACEHOLDER), "{}", page.svg);
        assert_eq!(page.svg.matches("data:").count(), 1, "{}", page.svg);
        let svg = crate::svg::import_svg(page.svg.as_bytes(), Default::default()).unwrap();
        assert!(svg.paths.is_empty(), "{:?}", svg.paths.len());
        assert!(
            svg.warnings
                .contains(&crate::ImportWarning::ImagesSkipped { count: 1 }),
            "{:?}",
            svg.warnings
        );
        assert!(svg.warnings.contains(&crate::ImportWarning::NoPaths));
    }

    const NO_SIZE: &str = include_str!("../tests/fixtures/root_without_size.svg");
    const SIZED: &str = include_str!("../tests/fixtures/root_10_by_10.svg");

    #[test]
    fn a_page_whose_size_cannot_be_found_is_refused() {
        // Only the root's size counts, not that of a shape in it.
        let err = in_points(NO_SIZE.to_string(), [10.0; 2], 1.0).unwrap_err();
        assert!(
            matches!(&err, ImportError::Parse(t) if t == NO_PAGE_SIZE),
            "{err:?}"
        );
        assert!(err.to_string().contains(NO_PAGE_SIZE));
        let svg = in_points(SIZED.to_string(), [10.0; 2], 1.0).unwrap();
        let root = &svg[..svg.find('>').unwrap()];
        assert!(root.ends_with("width=\"10pt\" height=\"10pt\""), "{svg}");
        assert!(svg.contains("<rect width=\"10\" height=\"10\"/>"), "{svg}");
    }

    /// There is no locked fixture (no tool here to encrypt one), so the
    /// locked text is checked through the mapping, and a broken file
    /// through the whole path.
    #[test]
    fn locked_and_broken_pdfs_say_why() {
        let err = first_page_svg(NOT_PDF).unwrap_err();
        assert!(
            matches!(&err, ImportError::Parse(t) if t == NOT_A_PDF),
            "{err:?}"
        );
        assert!(err.to_string().contains(NOT_A_PDF));
        assert_eq!(load_error(&LoadPdfError::Invalid), NOT_A_PDF);
        assert!(matches!(
            first_page_svg(&vec![b'%'; crate::svg::MAX_INPUT_BYTES + 1]),
            Err(ImportError::TooLarge)
        ));
    }
}
