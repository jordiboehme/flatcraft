//! PDF import: any page as SVG, sized in points, and the size of every page.

use hayro_svg::hayro_interpret::InterpreterSettings;
use hayro_svg::hayro_syntax::object::Dict;
use hayro_svg::hayro_syntax::object::dict::keys::{H, HEIGHT, W, WIDTH};
use hayro_svg::hayro_syntax::page::Page;
use hayro_svg::hayro_syntax::{LoadPdfError, Pdf};
use hayro_svg::{RenderCache, SvgRenderSettings, convert};

use crate::ImportError;
use crate::svg::MAX_INPUT_BYTES;

mod drawn;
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

/// The most parts (forms, patterns, masks, letters that are drawings, and
/// pictures) a page may draw.
pub const MAX_DRAWS: u64 = 1_000_000;

/// The most all pictures drawn on a page may unpack to, one after the
/// other: 16 of the largest one allowed.
pub const MAX_PICTURE_BYTES: u64 = 16 * MAX_IMAGE_BYTES;

/// The most saves of the graphics state (`q`) that may be open at once,
/// in the page and the parts it draws. hayro keeps no more either.
pub const MAX_OPEN_SAVES: usize = 65_536;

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
}

/// The size of a page as it is shown: its crop box where that lies on the
/// media box, turned by its `/Rotate`. The SVG of [`page_svg`] has the same
/// size.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sheet {
    pub width_mm: f64,
    pub height_mm: f64,
}

const MM_PER_POINT: f64 = 25.4 / 72.0;

/// The size of every page, in order. No page is converted, so a page that
/// [`page_svg`] refuses is in the list too. The errors for the whole file
/// are those of [`page_svg`].
pub fn sheets(bytes: &[u8]) -> Result<Vec<Sheet>, ImportError> {
    let pdf = open(bytes)?;
    let sheet = |page: &Page<'_>| {
        let (w, h) = page.render_dimensions();
        Sheet {
            width_mm: f64::from(w) * MM_PER_POINT,
            height_mm: f64::from(h) * MM_PER_POINT,
        }
    };
    Ok(pages(&pdf)?.iter().map(sheet).collect())
}

/// Page 1 of a PDF as SVG, see [`page_svg`].
pub fn first_page_svg(bytes: &[u8]) -> Result<PdfPage, ImportError> {
    page_svg(bytes, 0)
}

/// Converts a page of a PDF to SVG; `page` 0 is the first one. Files over
/// 50 MB give `ImportError::TooLarge`; a locked, broken or empty PDF gives
/// `ImportError::Parse` with `LOCKED`, `NOT_A_PDF` or `NO_PAGES`; a page
/// past the last one gives `ImportError::NoSuchPage`.
///
/// The limits count for this page only, and before it is converted: a
/// picture that unpacks to more than [`MAX_IMAGE_BYTES`] gives
/// `ImportError::PdfImageTooLarge`; content past [`MAX_CONTENT_BYTES`]
/// gives `ImportError::PdfUnpacksTooLarge`; and a page that draws its parts
/// too often `ImportError::PdfDrawsTooMuch`.
pub fn page_svg(bytes: &[u8], page: usize) -> Result<PdfPage, ImportError> {
    page_svg_within(bytes, page, &Limits::default())
}

/// [`page_svg`] with other limits.
fn page_svg_within(bytes: &[u8], page: usize, limits: &Limits) -> Result<PdfPage, ImportError> {
    let pdf = open(bytes)?;
    let all = pages(&pdf)?;
    let pages = all.len();
    let page = all
        .get(page)
        .ok_or(ImportError::NoSuchPage { page, pages })?;
    // hayro has no setting to leave pictures out and no limit for the
    // content (0.10: InterpreterSettings and SvgRenderSettings), so both
    // are checked first.
    drawn::check(page, limits)?;
    let (w, h) = page.render_dimensions();
    let cache = RenderCache::new();
    let svg = convert(
        page,
        &cache,
        &InterpreterSettings::default(),
        &SvgRenderSettings::default(),
    );
    Ok(PdfPage {
        svg: without_pictures(&in_points(svg, w, h)?),
        pages,
    })
}

fn open(bytes: &[u8]) -> Result<Pdf, ImportError> {
    if bytes.len() > MAX_INPUT_BYTES {
        return Err(ImportError::TooLarge);
    }
    Pdf::new(bytes.to_vec()).map_err(|e| ImportError::Parse(load_error(&e).into()))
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

/// What a picture of `dict` unpacks to in hayro, in bytes (RGBA). Its
/// size is `Width` and `Height`, or `W` and `H` for one in a content
/// stream; hayro sizes the pixels by these.
fn image_bytes(dict: &Dict<'_>) -> u64 {
    let side = |short: &[u8], long: &[u8]| {
        dict.get::<u32>(short)
            .or_else(|| dict.get::<u32>(long))
            .unwrap_or(0)
    };
    u64::from(side(W, WIDTH)) * u64::from(side(H, HEIGHT)) * 4
}

/// hayro writes the root's size as plain numbers (user units, which usvg
/// reads as px). The page is in points, so the first `width` and `height`
/// get the `pt` unit; the `viewBox` stays and maps points to points. A
/// root without them is refused: imported as it is, the page would come
/// in at 75 % of its size.
fn in_points(svg: String, w: f32, h: f32) -> Result<String, ImportError> {
    let (width, height) = (format!("width=\"{w}\""), format!("height=\"{h}\""));
    let root_end = svg.find('>').unwrap_or(svg.len());
    let root = &svg[..root_end];
    if !(root.contains(&width) && root.contains(&height)) {
        return Err(ImportError::Parse(NO_PAGE_SIZE.into()));
    }
    Ok(svg
        .replacen(&width, &format!("width=\"{w}pt\""), 1)
        .replacen(&height, &format!("height=\"{h}pt\""), 1))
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
        page_svg_within(bytes, 0, limits)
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
        assert!(matches!(r, Err(ImportError::PdfDrawsTooMuch)), "{r:?}");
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
            assert!(matches!(r, Err(ImportError::PdfUnpacksTooLarge)), "{r:?}");
        }
        let page = testing::pdf("<< >>", &line, &[]);
        let r = first_page_svg_within(&page, &unpacked(1399)).map(|p| p.svg.len());
        assert!(matches!(r, Err(ImportError::PdfUnpacksTooLarge)), "{r:?}");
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
        assert!(matches!(r, Err(ImportError::PdfPicturesTooLarge)), "{r:?}");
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
        assert!(first_page_svg_within(&pdf, &few_draws(1 + 2 * 11)).is_ok());
        is_too_much(first_page_svg_within(&pdf, &few_draws(2 * 11)));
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
        assert!(matches!(r, Err(ImportError::PdfUnpacksTooLarge)), "{r:?}");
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
        let err = in_points(NO_SIZE.to_string(), 10.0, 10.0).unwrap_err();
        assert!(
            matches!(&err, ImportError::Parse(t) if t == NO_PAGE_SIZE),
            "{err:?}"
        );
        assert!(err.to_string().contains(NO_PAGE_SIZE));
        let svg = in_points(SIZED.to_string(), 10.0, 10.0).unwrap();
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
