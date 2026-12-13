//! PDF import: page 1 as SVG, sized in points.

use hayro_svg::hayro_interpret::InterpreterSettings;
use hayro_svg::hayro_syntax::content::TypedIter;
use hayro_svg::hayro_syntax::content::ops::TypedInstruction;
use hayro_svg::hayro_syntax::object::dict::keys::{
    FORM, H, HEIGHT, IMAGE, PATTERN_TYPE, SUBTYPE, W, WIDTH,
};
use hayro_svg::hayro_syntax::object::{Dict, Name, Object};
use hayro_svg::hayro_syntax::{LoadPdfError, Pdf};
use hayro_svg::{RenderCache, SvgRenderSettings, convert};

use crate::ImportError;
use crate::svg::MAX_INPUT_BYTES;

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

/// Page 1 of a PDF as SVG.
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

/// Converts page 1 of a PDF to SVG. Files over 50 MB give
/// `ImportError::TooLarge`; a locked, broken or empty PDF gives
/// `ImportError::Parse` with `LOCKED`, `NOT_A_PDF` or `NO_PAGES`; a
/// picture that unpacks to more than [`MAX_IMAGE_BYTES`] gives
/// `ImportError::PdfImageTooLarge`, before any picture is unpacked.
pub fn first_page_svg(bytes: &[u8]) -> Result<PdfPage, ImportError> {
    first_page_svg_within(bytes, MAX_IMAGE_BYTES)
}

/// [`first_page_svg`] with `max_image` as the limit of one picture.
fn first_page_svg_within(bytes: &[u8], max_image: u64) -> Result<PdfPage, ImportError> {
    if bytes.len() > MAX_INPUT_BYTES {
        return Err(ImportError::TooLarge);
    }
    let pdf = Pdf::new(bytes.to_vec()).map_err(|e| ImportError::Parse(load_error(&e).into()))?;
    let pages = pdf.pages();
    let page = pages
        .first()
        .ok_or_else(|| ImportError::Parse(NO_PAGES.into()))?;
    // hayro has no setting to leave pictures out (0.9: InterpreterSettings
    // and SvgRenderSettings), so their size is checked first.
    let mut largest = largest_image(&pdf);
    let mut ops = page.typed_operations();
    largest = largest.max(largest_inline_image(&mut ops));
    if largest > max_image {
        return Err(ImportError::PdfImageTooLarge);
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
        svg: without_pictures(&in_points(svg, w, h)?),
        pages: pages.len(),
    })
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

/// The largest picture in the whole PDF, in bytes: every picture
/// object, also those in forms, patterns, masks and on other pages, and
/// the pictures inside forms and tiling patterns.
fn largest_image(pdf: &Pdf) -> u64 {
    let mut largest = 0;
    for o in pdf.objects() {
        let Object::Stream(s) = o else { continue };
        let dict = s.dict();
        let subtype = dict.get::<Name<'_>>(SUBTYPE);
        if subtype.as_deref() == Some(IMAGE) {
            largest = largest.max(image_bytes(dict));
        } else if (subtype.as_deref() == Some(FORM) || dict.get::<u8>(PATTERN_TYPE) == Some(1))
            && let Ok(data) = s.decoded()
        {
            largest = largest.max(largest_inline_image(&mut TypedIter::new(&data)));
        }
    }
    largest
}

/// The largest picture written inside the content `ops`, in bytes.
fn largest_inline_image(ops: &mut TypedIter<'_>) -> u64 {
    let mut largest = 0;
    while let Some(op) = ops.next() {
        if let TypedInstruction::InlineImage(i) = op {
            largest = largest.max(image_bytes(i.0.dict()));
        }
    }
    largest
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

    /// A picture too big to unpack is refused before hayro unpacks it:
    /// a picture object, one written in the page, and one in a form.
    #[test]
    fn a_picture_too_large_to_unpack_is_refused_first() {
        // 100 x 100 RGBA is 40000 bytes: a limit just below refuses it,
        // so the check is tested without a huge allocation.
        let small = testing::picture_pdf(100, 100);
        assert!(first_page_svg_within(&small, 40_000).is_ok());
        assert!(matches!(
            first_page_svg_within(&small, 39_999),
            Err(ImportError::PdfImageTooLarge)
        ));
        let inline = testing::pdf(
            "<< >>",
            b"q 80 0 0 80 10 10 cm BI /W 100 /H 100 /CS /RGB /BPC 8 ID \x80\x80\x80 EI Q",
            &[],
        );
        assert!(matches!(
            first_page_svg_within(&inline, 39_999),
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
            first_page_svg_within(&form, 39_999),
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
