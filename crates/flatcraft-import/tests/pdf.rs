//! Any page of a PDF: its drawing and its size.

use flatcraft_core::geometry::bounds;
use flatcraft_import::ImportError;
use flatcraft_import::pdf::testing::pages_pdf;
use flatcraft_import::pdf::{
    MAX_CONTENT_BYTES, MAX_LISTED_PAGES, NO_PAGE_SIZE, NO_PAGES, NOT_A_PDF, PdfPage,
    first_page_svg, page_svg, page_svg_without_unit, sheets,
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
    svg_size(&page_svg(pdf, page).unwrap())
}

fn svg_size(page: &PdfPage) -> [f64; 2] {
    let options = usvg::Options::default();
    let tree = usvg::Tree::from_str(&page.svg, &options, &usvg::Resolvers::default()).unwrap();
    [tree.size().width(), tree.size().height()].map(|v| f64::from(v) * 25.4 / 96.0)
}

/// The size of every page that has one, in mm.
fn sizes(pdf: &[u8]) -> Vec<Option<[f64; 2]>> {
    let sheets = sheets(pdf).unwrap();
    let size = |s: flatcraft_import::pdf::Sheet| [s.width_mm, s.height_mm];
    sheets.into_iter().map(|s| s.map(size)).collect()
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
    let sizes = sizes(&pages_pdf(&pages, &[]));
    let (upright, flat) = ([210.0, 297.0], [297.0, 210.0]);
    assert_eq!(sizes.len(), 5);
    for (got, want) in sizes.into_iter().zip([upright, flat, upright, flat, flat]) {
        near(got.unwrap(), want, 0.01);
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
    let sheets = sizes(&pdf);
    assert_eq!(sheets.len(), want.len());
    for (page, (size, at)) in want.into_iter().enumerate() {
        let sheet = sheets[page].unwrap();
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
        matches!(saves, Err(ImportError::PdfDrawsTooMuch { page: 2 })),
        "{saves:?}"
    );
    assert_eq!(sheets(&pdf).unwrap().len(), 3);
}

/// Written down from the code that could read only page 1: saved projects
/// make their drawing from the PDF again and must get the same one.
#[test]
fn one_page_is_as_before() {
    let root = r#"<svg viewBox="0 0 595.276 841.89" width="595.276pt" height="841.89pt" "#;
    let square = r##"<rect x="85.039375" y="700.1577" width="56.692916999999994" height="56.692916999999966" stroke-width="0.5" stroke-miterlimit="10" fill="none" stroke="#000000" transform="matrix(1 0 0 -1 0 841.89)"/>"##;
    for (pdf, pages) in [(SQUARE, 1), (TWO, 2)] {
        for page in [
            first_page_svg(pdf).unwrap(),
            page_svg(pdf, 0).unwrap(),
            page_svg_without_unit(pdf, 0).unwrap(),
        ] {
            assert!(page.svg.starts_with(root), "{}", page.svg);
            assert_eq!(page.svg.matches(square).count(), 1, "{}", page.svg);
            assert_eq!(page.svg.matches("<rect").count(), 1);
            assert_eq!(page.svg.matches("<path").count(), 0);
            assert_eq!((page.pages, page.user_unit), (pages, 1.0));
        }
    }
}

/// `UserUnit` says how many points a unit of the page is.
#[test]
fn the_unit_of_a_page_counts() {
    let square: &[u8] = b"10 10 20 20 re S";
    let pdf = pages_pdf(
        &[
            ("/MediaBox [0 0 100 50] /UserUnit 2", square),
            ("/MediaBox [0 0 100 50] /UserUnit 2.5 /Rotate 90", square),
            ("/MediaBox [0 0 100 50]", square),
        ],
        &[],
    );
    let want = [
        (2.0, [200.0, 100.0], [20.0, 40.0, 60.0, 80.0]),
        (2.5, [125.0, 250.0], [25.0, 25.0, 75.0, 75.0]),
        (1.0, [100.0, 50.0], [10.0, 20.0, 30.0, 40.0]),
    ];
    let sheets = sizes(&pdf);
    for (page, (unit, size, at)) in want.into_iter().enumerate() {
        let size = size.map(|v| v * MM_PER_POINT);
        near(sheets[page].unwrap(), size, 0.01);
        near(drawn_size(&pdf, page), size, 0.01);
        near(drawn_at(&pdf, page), at, 0.01);
        assert_eq!(page_svg(&pdf, page).unwrap().user_unit, unit);
        // The size before the unit counted.
        let old = page_svg_without_unit(&pdf, page).unwrap();
        near(svg_size(&old), size.map(|v| v / unit), 0.01);
        assert_eq!((old.user_unit, old.pages), (1.0, 3));
    }
    // Saved projects read page 1 with this.
    near(
        svg_size(&first_page_svg(&pdf).unwrap()),
        [100.0, 50.0].map(|v| v * MM_PER_POINT),
        0.01,
    );
}

/// A unit that makes no sense, or that stands in the page tree, is 1.
#[test]
fn a_unit_that_makes_no_sense_is_one() {
    let huge = "9".repeat(400);
    let units = ["0", "-2", "/Two", "(2)", "null", "75000.5", &huge];
    let entries = units.map(|u| format!("/MediaBox [0 0 1 1] /UserUnit {u}"));
    let mut pages: Vec<(&str, &[u8])> = entries.iter().map(|e| (&e[..], &b""[..])).collect();
    pages.push(("/MediaBox [0 0 1 1] /UserUnit 75000", b""));
    let pdf = pages_pdf(&pages, &[]);
    let sheets = sizes(&pdf);
    for (page, unit) in units.iter().enumerate() {
        assert_eq!(page_svg(&pdf, page).unwrap().user_unit, 1.0, "{unit}");
        near(sheets[page].unwrap(), [MM_PER_POINT; 2], 0.001);
    }
    let largest = 75_000.0 * MM_PER_POINT;
    near(sheets[units.len()].unwrap(), [largest; 2], 0.01);
    let inherited = String::from_utf8(pages_pdf(&[("/MediaBox [0 0 9 9]", b"")], &[]))
        .unwrap()
        .replace("/Type /Pages", "/UserUnit 3 /Type /Pages");
    let page = page_svg(inherited.as_bytes(), 0).unwrap();
    assert_eq!(page.user_unit, 1.0);
}

/// A page without a size that makes sense is refused; the others stay in
/// the list.
#[test]
fn a_page_of_an_absurd_size_is_refused() {
    let nines = "9".repeat(60);
    // 100 m are 283464.57 points.
    let absurd = [
        format!("/MediaBox [0 0 {nines} 100]"),
        format!("/MediaBox [0 -{nines} 100 {nines}]"),
        "/MediaBox [0 0 283465 100]".into(),
        "/MediaBox [0 0 100 283465]".into(),
        "/MediaBox [0 0 100 28347] /UserUnit 10".into(),
    ];
    let mut pages: Vec<(&str, &[u8])> = absurd.iter().map(|e| (&e[..], &b""[..])).collect();
    pages.push(("/MediaBox [0 0 283464 100]", b"10 10 20 20 re S"));
    let pdf = pages_pdf(&pages, &[]);
    let sheets = sizes(&pdf);
    assert_eq!(sheets.len(), 6);
    for page in 0..absurd.len() {
        assert_eq!(sheets[page], None, "{}", absurd[page]);
        let err = page_svg(&pdf, page).unwrap_err();
        assert!(
            matches!(&err, ImportError::Parse(t) if t == NO_PAGE_SIZE),
            "{err:?}"
        );
    }
    near(sheets[5].unwrap(), [99_999.8, 35.28], 0.01);
    // The import counts in f32: 100 m are exact to about 0.01 mm.
    near(drawn_at(&pdf, 5), [10.0, 70.0, 30.0, 90.0], 0.05);
}

/// A unit so small that nothing is left of the page: it has no usable
/// size. Saved objects do not count the unit and still read it.
#[test]
fn a_page_that_shrinks_to_nothing_is_refused() {
    let square: &[u8] = b"10 10 20 20 re S";
    let units = [
        format!("0.{}1", "0".repeat(50)),
        format!("0.{}1", "0".repeat(20)),
        "0.0001".into(),
    ];
    let entries = units.map(|u| format!("/MediaBox [0 0 100 100] /UserUnit {u}"));
    let mut pages: Vec<(&str, &[u8])> = entries.iter().map(|e| (&e[..], square)).collect();
    pages.push(("/MediaBox [0 0 100 100] /UserUnit 0.01", square));
    let pdf = pages_pdf(&pages, &[]);
    let sheets = sizes(&pdf);
    for (page, entry) in entries.iter().enumerate() {
        assert_eq!(sheets[page], None, "{entry}");
        let err = page_svg(&pdf, page).unwrap_err();
        assert!(
            matches!(&err, ImportError::Parse(t) if t == NO_PAGE_SIZE),
            "{entry}: {err:?}"
        );
        let old = page_svg_without_unit(&pdf, page).unwrap();
        near(svg_size(&old), [100.0 * MM_PER_POINT; 2], 0.01);
    }
    near(sheets[3].unwrap(), [MM_PER_POINT; 2], 0.001);
}

#[test]
fn a_list_of_very_many_pages_is_refused() {
    let page: (&str, &[u8]) = ("/MediaBox [0 0 9 9]", b"1 1 2 2 re S");
    let most = pages_pdf(&vec![page; MAX_LISTED_PAGES], &[]);
    assert_eq!(sheets(&most).unwrap().len(), 2000);
    let more = pages_pdf(&vec![page; 2345], &[]);
    let err = sheets(&more).unwrap_err();
    assert!(
        matches!(err, ImportError::TooManyPages { pages: 2345 }),
        "{err:?}"
    );
    assert_eq!(
        err.to_string(),
        "FlatCraft imports up to 2000 pages of a file at once. Pick fewer pages."
    );
    assert_eq!(page_svg(&more, 2344).unwrap().pages, 2345);
}
