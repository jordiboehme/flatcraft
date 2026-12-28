//! Any page of a PDF: its drawing and its size.

use flatcraft_core::geometry::bounds;
use flatcraft_import::ImportError;
use flatcraft_import::pdf::testing::{pages_pdf, picture_pdf};
use flatcraft_import::pdf::{
    MAX_CONTENT_BYTES, NO_PAGES, NOT_A_PDF, first_page_svg, page_svg, sheets,
};
use flatcraft_import::svg::import_svg;

const SQUARE: &[u8] = include_bytes!("fixtures/square_20mm.pdf");
const TWO: &[u8] = include_bytes!("fixtures/two_pages.pdf");
const NOT_PDF: &[u8] = include_bytes!("fixtures/not_a_pdf.pdf");

const MM_PER_POINT: f64 = 25.4 / 72.0;

/// Three pages of their own size, a square of its own size and place on
/// each.
fn three_pages() -> Vec<u8> {
    pages_pdf(
        &[
            ("/MediaBox [0 0 100 100]", b"10 10 20 20 re S"),
            ("/MediaBox [0 0 200 100]", b"40 30 30 30 re S"),
            ("/MediaBox [0 0 300 200]", b"50 60 40 40 re S"),
        ],
        &[],
    )
}

/// Where the lines of page `page` lie, in points from the top left corner.
fn drawn_at(pdf: &[u8], page: usize) -> [f64; 4] {
    let svg = page_svg(pdf, page).unwrap().svg;
    let svg = import_svg(svg.as_bytes(), Default::default()).unwrap();
    let b = bounds(&svg.paths).unwrap();
    [b.x0, b.y0, b.x1, b.y1].map(|v| v / MM_PER_POINT)
}

/// The size of the SVG of page `page` in mm.
fn drawn_size(pdf: &[u8], page: usize) -> [f64; 2] {
    let svg = page_svg(pdf, page).unwrap().svg;
    let options = usvg::Options::default();
    let tree = usvg::Tree::from_str(&svg, &options, &usvg::Resolvers::default()).unwrap();
    [tree.size().width(), tree.size().height()].map(|v| f64::from(v) * 25.4 / 96.0)
}

#[track_caller]
fn near<const N: usize>(got: [f64; N], want: [f64; N], by: f64) {
    let near = got.iter().zip(&want).all(|(g, w)| (g - w).abs() < by);
    assert!(near, "{got:?}, not {want:?}");
}

#[test]
fn every_page_can_be_read() {
    let pdf = three_pages();
    let want = [
        [10.0, 70.0, 30.0, 90.0],
        [40.0, 40.0, 70.0, 70.0],
        [50.0, 100.0, 90.0, 140.0],
    ];
    for (page, want) in want.into_iter().enumerate() {
        assert_eq!(page_svg(&pdf, page).unwrap().pages, 3);
        near(drawn_at(&pdf, page), want, 0.01);
    }
}

#[test]
fn a_page_past_the_end_is_refused() {
    for page in [3, 4, usize::MAX] {
        let err = page_svg(&three_pages(), page).unwrap_err();
        assert!(
            matches!(err, ImportError::NoSuchPage { page: p, pages: 3 } if p == page),
            "{err:?}"
        );
    }
    // People count from 1.
    let text = |pdf: &[u8], page| page_svg(pdf, page).unwrap_err().to_string();
    assert_eq!(
        text(&three_pages(), 3),
        "The PDF has no page 4, it has only 3 pages."
    );
    assert_eq!(
        text(SQUARE, 1),
        "The PDF has no page 2, it has only 1 page."
    );
}

#[test]
fn a_pdf_without_pages_is_refused() {
    let none = pages_pdf(&[], &[]);
    let errors = [
        page_svg(&none, 0).unwrap_err(),
        page_svg(&none, 5).unwrap_err(),
        sheets(&none).unwrap_err(),
    ];
    for err in errors {
        assert!(
            matches!(&err, ImportError::Parse(t) if t == NO_PAGES),
            "{err:?}"
        );
    }
}

#[test]
fn sheets_give_the_size_in_mm() {
    let a4 = "/MediaBox [0 0 595.276 841.89]";
    let turned = |by: i32| format!("{a4} /Rotate {by}");
    let turned = [turned(90), turned(180), turned(270), turned(-90)];
    let mut pages: Vec<(&str, &[u8])> = vec![(a4, b"")];
    pages.extend(turned.iter().map(|t| (&t[..], &b""[..])));
    let sheets = sheets(&pages_pdf(&pages, &[])).unwrap();
    let sizes: Vec<_> = sheets.iter().map(|s| [s.width_mm, s.height_mm]).collect();
    let (upright, flat) = ([210.0, 297.0], [297.0, 210.0]);
    assert_eq!(sizes.len(), 5);
    for (got, want) in sizes.into_iter().zip([upright, flat, upright, flat, flat]) {
        near(got, want, 0.01);
    }
}

/// A page is as large as its crop box, or the part of it on the media box,
/// and turned after that. The size of the sheet is that of its drawing.
#[test]
fn a_sheet_is_as_large_as_what_is_drawn() {
    let crop = "/MediaBox [0 0 200 100] /CropBox [20 10 120 70]";
    let turned = |by: i32| format!("{crop} /Rotate {by}");
    let turned = [turned(90), turned(180), turned(270)];
    let square: &[u8] = b"30 20 20 10 re S";
    let pdf = pages_pdf(
        &[
            (crop, square),
            (&turned[0], square),
            (&turned[1], square),
            (&turned[2], square),
            // Larger than the media box, which does not start at 0,0.
            ("/MediaBox [10 10 110 60] /CropBox [0 0 500 500]", square),
            // Beside the media box: no size, so A4 as hayro does it.
            ("/MediaBox [0 0 50 50] /CropBox [60 60 90 90]", square),
        ],
        &[],
    );
    let want = [
        ([100.0, 60.0], Some([10.0, 40.0, 30.0, 50.0])),
        ([60.0, 100.0], Some([10.0, 10.0, 20.0, 30.0])),
        ([100.0, 60.0], Some([70.0, 10.0, 90.0, 20.0])),
        ([60.0, 100.0], Some([40.0, 70.0, 50.0, 90.0])),
        ([100.0, 50.0], Some([20.0, 30.0, 40.0, 40.0])),
        ([595.276, 841.89], None),
    ];
    let sheets = sheets(&pdf).unwrap();
    assert_eq!(sheets.len(), want.len());
    for (page, (size, at)) in want.into_iter().enumerate() {
        let sheet = [sheets[page].width_mm, sheets[page].height_mm];
        near(sheet, size.map(|v| v * MM_PER_POINT), 0.01);
        near(drawn_size(&pdf, page), sheet, 0.01);
        if let Some(at) = at {
            near(drawn_at(&pdf, page), at, 0.01);
        }
    }
}

#[test]
fn sheets_refuse_what_is_no_pdf() {
    let err = sheets(NOT_PDF).unwrap_err();
    assert!(
        matches!(&err, ImportError::Parse(t) if t == NOT_A_PDF),
        "{err:?}"
    );
    let large = vec![b'%'; MAX_CONTENT_BYTES + 1];
    assert!(matches!(sheets(&large), Err(ImportError::TooLarge)));
}

/// The limits count for the page that is asked for: a page that cannot be
/// read does not take the others with it.
#[test]
fn a_page_over_a_limit_stops_only_itself() {
    let sheet = "/MediaBox [0 0 100 100]";
    let huge = "/MediaBox [0 0 100 100] /Resources << /XObject << /I 9 0 R >> >>";
    let saves = b"q ".repeat(flatcraft_import::pdf::MAX_OPEN_SAVES + 1);
    let pdf = pages_pdf(
        &[
            (sheet, b"10 10 20 20 re S"),
            (huge, b"/I Do"),
            (sheet, &saves),
        ],
        &[(
            "<< /Type /XObject /Subtype /Image /Width 40000 /Height 40000 /ColorSpace /DeviceRGB /BitsPerComponent 8",
            &[128; 3],
        )],
    );
    near(drawn_at(&pdf, 0), [10.0, 70.0, 30.0, 90.0], 0.01);
    let picture = page_svg(&pdf, 1).map(|p| p.svg.len());
    assert!(
        matches!(picture, Err(ImportError::PdfImageTooLarge)),
        "{picture:?}"
    );
    let saves = page_svg(&pdf, 2).map(|p| p.svg.len());
    assert!(
        matches!(saves, Err(ImportError::PdfDrawsTooMuch)),
        "{saves:?}"
    );
    assert_eq!(sheets(&pdf).unwrap().len(), 3);
}

#[test]
fn one_page_is_as_before() {
    for pdf in [SQUARE.to_vec(), TWO.to_vec(), picture_pdf(20, 20)] {
        let (before, now) = (first_page_svg(&pdf).unwrap(), page_svg(&pdf, 0).unwrap());
        assert_eq!(before.svg, now.svg);
        assert_eq!(before.pages, now.pages);
    }
}
