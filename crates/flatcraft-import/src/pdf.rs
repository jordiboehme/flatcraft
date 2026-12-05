//! PDF import: page 1 as SVG, sized in points.

use hayro_svg::hayro_interpret::InterpreterSettings;
use hayro_svg::hayro_syntax::{LoadPdfError, Pdf};
use hayro_svg::{RenderCache, SvgRenderSettings, convert};

use crate::ImportError;
use crate::svg::MAX_INPUT_BYTES;

/// Error details. `ImportError::Parse` puts "The file could not be
/// parsed: " in front, so they are written to read well after it.
pub const LOCKED: &str = "it is locked with a password";
pub const NOT_A_PDF: &str = "it is not a PDF FlatCraft can read";
pub const NO_PAGES: &str = "it has no pages";

/// Page 1 of a PDF as SVG.
#[derive(Debug, Clone)]
pub struct PdfPage {
    /// The page as an SVG document. Its width and height are in points
    /// (`pt`), so it imports at the page's real size.
    pub svg: String,
    /// How many pages the PDF has.
    pub pages: usize,
}

/// Converts page 1 of a PDF to SVG. Files over 50 MB give
/// `ImportError::TooLarge`; a locked, broken or empty PDF gives
/// `ImportError::Parse` with `LOCKED`, `NOT_A_PDF` or `NO_PAGES`.
pub fn first_page_svg(bytes: &[u8]) -> Result<PdfPage, ImportError> {
    if bytes.len() > MAX_INPUT_BYTES {
        return Err(ImportError::TooLarge);
    }
    let pdf = Pdf::new(bytes.to_vec()).map_err(|e| ImportError::Parse(load_error(&e).into()))?;
    let pages = pdf.pages();
    let page = pages
        .first()
        .ok_or_else(|| ImportError::Parse(NO_PAGES.into()))?;
    let (w, h) = page.render_dimensions();
    let cache = RenderCache::new();
    let svg = convert(
        page,
        &cache,
        &InterpreterSettings::default(),
        &SvgRenderSettings::default(),
    );
    Ok(PdfPage {
        svg: in_points(svg, w, h),
        pages: pages.len(),
    })
}

fn load_error(e: &LoadPdfError) -> &'static str {
    match e {
        LoadPdfError::Decryption(_) => LOCKED,
        LoadPdfError::Invalid => NOT_A_PDF,
    }
}

/// hayro writes the root's size as plain numbers (user units, which usvg
/// reads as px). The page is in points, so the first `width` and `height`
/// get the `pt` unit; the `viewBox` stays and maps points to points.
fn in_points(svg: String, w: f32, h: f32) -> String {
    let (width, height) = (format!("width=\"{w}\""), format!("height=\"{h}\""));
    debug_assert!(
        svg.contains(&width) && svg.contains(&height),
        "hayro's root size is not {width} {height}"
    );
    svg.replacen(&width, &format!("width=\"{w}pt\""), 1)
        .replacen(&height, &format!("height=\"{h}pt\""), 1)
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
        usvg::Tree::from_str(svg, &usvg::Options::default()).unwrap()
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
