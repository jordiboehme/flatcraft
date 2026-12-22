use kurbo::Shape;
use std::path::PathBuf;
use std::sync::Arc;

use flatcraft_core::geometry::{CutPath, bounds};
use flatcraft_import::svg::{FileDash, SvgImport, import_svg};
use flatcraft_import::{ImportError, ImportWarning};

fn fixture(name: &str) -> Vec<u8> {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/svg")
        .join(name);
    std::fs::read(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))
}

/// IBM Plex Sans from the repository (OFL), so text renders the same on
/// every machine, whatever fonts it has installed.
fn plex() -> Arc<usvg::fontdb::Database> {
    let mut db = usvg::fontdb::Database::new();
    let font = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../assets/fonts/IBMPlexSans-Regular.ttf");
    db.load_font_file(&font)
        .unwrap_or_else(|e| panic!("{}: {e}", font.display()));
    assert_eq!(db.len(), 1);
    Arc::new(db)
}

fn load(name: &str) -> SvgImport {
    import_svg(&fixture(name), Arc::new(usvg::fontdb::Database::new())).unwrap()
}

fn assert_bounds(paths: &[CutPath], exp: (f64, f64, f64, f64)) {
    let r = bounds(paths).expect("bounds");
    let got = (r.x0, r.y0, r.x1, r.y1);
    for (g, e) in [
        (got.0, exp.0),
        (got.1, exp.1),
        (got.2, exp.2),
        (got.3, exp.3),
    ] {
        assert!((g - e).abs() < 1e-4, "got {got:?}, want {exp:?}");
    }
}

#[test]
fn px_units() {
    assert_bounds(&load("px.svg").paths, (2.6458, 2.6458, 28.0458, 15.3458));
}

#[test]
fn mm_units() {
    assert_bounds(&load("mm.svg").paths, (0.0, 0.0, 50.0, 20.0));
}

#[test]
fn inch_units() {
    assert_bounds(&load("in.svg").paths, (0.0, 0.0, 25.4, 12.7));
}

#[test]
fn viewbox_scales() {
    assert_bounds(&load("viewbox-scale.svg").paths, (0.0, 0.0, 20.0, 20.0));
}

#[test]
fn hidden_elements_are_skipped() {
    let r = load("hidden.svg");
    assert_eq!(r.paths.len(), 1);
    assert_bounds(&r.paths, (0.0, 0.0, 10.0 * 25.4 / 96.0, 10.0 * 25.4 / 96.0));
}

#[test]
fn clip_path_warns() {
    let r = load("clip.svg");
    assert_eq!(r.paths.len(), 1);
    assert!(
        r.warnings
            .contains(&ImportWarning::ClipOrMaskIgnored { count: 1 })
    );
}

/// A clip that holds its whole group (like a PDF page clip) cuts nothing,
/// so it is not counted; a clip that cuts half a square is.
#[test]
fn a_clip_that_cuts_nothing_is_not_counted() {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/clipped_page.svg");
    let bytes = std::fs::read(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()));
    let r = import_svg(&bytes, Arc::new(usvg::fontdb::Database::new())).unwrap();
    assert_eq!(r.paths.len(), 2);
    assert_eq!(r.warnings, [ImportWarning::ClipOrMaskIgnored { count: 1 }]);
}

/// A circle whose box holds the square still cuts its corners: counted.
#[test]
fn a_round_clip_around_a_square_is_counted() {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/circle_clip.svg");
    let bytes = std::fs::read(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()));
    let r = import_svg(&bytes, Arc::new(usvg::fontdb::Database::new())).unwrap();
    assert_eq!(r.warnings, [ImportWarning::ClipOrMaskIgnored { count: 1 }]);
}

#[test]
fn text_becomes_paths() {
    let r = import_svg(&fixture("text.svg"), plex()).unwrap();
    assert!(!r.paths.is_empty());
    assert!(
        !r.warnings.contains(&ImportWarning::TextSkipped),
        "{:?}",
        r.warnings
    );
}

#[test]
fn text_without_its_font_is_skipped_with_a_warning() {
    let r = import_svg(
        &fixture("text.svg"),
        Arc::new(usvg::fontdb::Database::new()),
    )
    .unwrap();
    assert!(r.paths.is_empty());
    assert!(
        r.warnings.contains(&ImportWarning::TextSkipped),
        "{:?}",
        r.warnings
    );
}

#[test]
fn colors_are_kept() {
    let r = load("colors.svg");
    assert_eq!(r.paths.len(), 3);
    assert_eq!(r.paths[0].color, Some([255, 0, 0]));
    assert_eq!(r.paths[1].color, Some([0, 0, 255]));
    assert_eq!(r.paths[2].color, Some([0, 0, 0]));
}

#[test]
fn labels_come_from_groups() {
    let r = load("colors.svg");
    assert_eq!(r.paths[0].label, None);
    assert_eq!(r.paths[1].label.as_deref(), Some("blue"));
}

#[test]
fn broken_svg_is_an_error() {
    let r = import_svg(
        &fixture("broken.svg"),
        Arc::new(usvg::fontdb::Database::new()),
    );
    assert!(matches!(r, Err(ImportError::Parse(_))));
}

#[test]
fn source_order_is_kept() {
    let r = load("colors.svg");
    let xs: Vec<f64> = r.paths.iter().map(|p| p.path.bounding_box().x0).collect();
    assert!(xs.windows(2).all(|w| w[0] < w[1]), "{xs:?}");
}

#[test]
fn empty_svg_warns_no_paths() {
    let r = import_svg(
        br#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"/>"#,
        Arc::new(usvg::fontdb::Database::new()),
    )
    .unwrap();
    assert!(r.paths.is_empty());
    assert_eq!(r.warnings, vec![ImportWarning::NoPaths]);
}

#[test]
fn too_large_is_rejected() {
    let big = vec![b' '; 50 * 1024 * 1024 + 1];
    let r = import_svg(&big, Arc::new(usvg::fontdb::Database::new()));
    assert!(matches!(r, Err(ImportError::TooLarge)));
}

fn gzip(data: &[u8]) -> Vec<u8> {
    use std::io::Write;
    let mut e = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    e.write_all(data).unwrap();
    e.finish().unwrap()
}

#[test]
fn svgz_is_decompressed() {
    let r = import_svg(
        &gzip(&fixture("mm.svg")),
        Arc::new(usvg::fontdb::Database::new()),
    )
    .unwrap();
    assert_bounds(&r.paths, (0.0, 0.0, 50.0, 20.0));
}

/// `gzip -c a b > c` and `cat a.gz b.gz` give one file of several gzip
/// members; all of them are part of the SVG.
#[test]
fn svgz_with_several_gzip_members_is_read_whole() {
    let svg = fixture("mm.svg");
    let (a, b) = svg.split_at(svg.len() / 2);
    let mut bytes = gzip(a);
    bytes.extend(gzip(b));
    let r = import_svg(&bytes, Arc::new(usvg::fontdb::Database::new())).unwrap();
    assert_bounds(&r.paths, (0.0, 0.0, 50.0, 20.0));
}

#[test]
fn entity_expansion_is_refused_or_bounded() {
    let r = import_svg(
        &fixture("entities.svg"),
        Arc::new(usvg::fontdb::Database::new()),
    );
    assert!(matches!(r, Err(ImportError::Parse(_))), "{r:?}");
}

#[test]
fn nested_group_transform_in_scaled_viewbox() {
    let r = load("nested.svg");
    assert_bounds(&r.paths[..1], (30.0, 0.0, 50.0, 20.0));
}

#[test]
fn inner_group_id_wins() {
    let r = load("nested.svg");
    assert_eq!(r.paths[0].label.as_deref(), Some("inner"));
    assert_eq!(r.paths[1].label.as_deref(), Some("outer"));
}

#[test]
fn stroke_only_path_bounds_are_the_centerline() {
    let r = load("stroke.svg");
    assert_bounds(&r.paths, (10.0, 10.0, 40.0, 30.0));
}

#[test]
fn text_bounds_follow_group_transform() {
    let fonts = plex();
    let a = bounds(
        &import_svg(&fixture("text.svg"), fonts.clone())
            .unwrap()
            .paths,
    )
    .unwrap();
    let b = bounds(
        &import_svg(&fixture("text-shifted.svg"), fonts)
            .unwrap()
            .paths,
    )
    .unwrap();
    let dx = 48.0 * 25.4 / 96.0;
    assert!((b.x0 - a.x0 - dx).abs() < 1e-4 && (b.x1 - a.x1 - dx).abs() < 1e-4);
    assert!((b.y0 - a.y0).abs() < 1e-4 && (b.y1 - a.y1).abs() < 1e-4);
}

fn tiny_png() -> Vec<u8> {
    let img = image::GrayImage::from_pixel(4, 4, image::Luma([0]));
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

/// usvg makes an image node only for an href it could load, and every
/// image node gives an `ImagesSkipped` warning. So a real PNG behind the
/// href shows whether the file was read.
#[test]
fn external_image_file_is_not_read() {
    use base64::Engine as _;
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("pixel.png");
    std::fs::write(&file, tiny_png()).unwrap();
    let svg = |href: &str| {
        format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="10" height="10"><image width="5" height="5" xlink:href="{href}"/><rect width="1" height="1"/></svg>"#
        )
    };
    let skipped = |svg: String| {
        import_text(&svg)
            .warnings
            .iter()
            .any(|w| matches!(w, ImportWarning::ImagesSkipped { .. }))
    };
    // The check can see an image: an embedded one is decoded and skipped.
    let data = base64::engine::general_purpose::STANDARD.encode(tiny_png());
    assert!(skipped(svg(&format!("data:image/png;base64,{data}"))));
    // A file on disk is never opened, by absolute path or file URL.
    let path = file.display().to_string();
    assert!(!skipped(svg(&path)), "the file {path} was read");
    assert!(
        !skipped(svg(&format!("file://{path}"))),
        "the file URL was read"
    );
}

// ---------------------------------------------------------------- paint

fn import_text(svg: &str) -> SvgImport {
    import_svg(svg.as_bytes(), Arc::new(usvg::fontdb::Database::new())).unwrap()
}

#[test]
fn stroke_info_is_read() {
    use flatcraft_core::geometry::{Cap, Join};
    let r = import_text(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100"><path d="M10 10 H90" fill="none" stroke="black" stroke-width="2" stroke-linecap="round"/></svg>"#,
    );
    assert_eq!(r.paths.len(), 1);
    let paint = r.paths[0].paint;
    assert_eq!(paint.fill, None);
    let s = paint.stroke.expect("stroke");
    assert!((s.width_mm - 0.5292).abs() < 1e-4, "{}", s.width_mm);
    assert_eq!(s.join, Join::Miter { limit: 4.0 });
    assert_eq!(s.cap, Cap::Round);
}

#[test]
fn fill_rule_is_read() {
    use flatcraft_core::geometry::FillRule;
    let r = import_text(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100"><path d="M0 0 H30 V30 H0 Z M10 10 H20 V20 H10 Z" fill-rule="evenodd"/></svg>"#,
    );
    assert_eq!(r.paths.len(), 1);
    assert_eq!(r.paths[0].paint.fill, Some(FillRule::EvenOdd));
    assert_eq!(r.paths[0].paint.stroke, None);
    let plain = import_text(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100"><rect width="10" height="10"/></svg>"#,
    );
    assert_eq!(plain.paths[0].paint.fill, Some(FillRule::NonZero));
}

#[test]
fn scaled_group_scales_stroke_width() {
    let r = import_text(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="200mm" height="200mm" viewBox="0 0 200 200"><g transform="scale(2)"><path d="M10 10 H50" fill="none" stroke="black" stroke-width="1.5" stroke-linejoin="bevel"/></g></svg>"#,
    );
    let s = r.paths[0].paint.stroke.expect("stroke");
    assert!((s.width_mm - 3.0).abs() < 1e-4, "{}", s.width_mm);
    assert_eq!(s.join, flatcraft_core::geometry::Join::Bevel);
}

#[test]
fn path_without_fill_and_stroke_is_skipped() {
    let r = import_text(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100"><path d="M0 0 H30" fill="none" stroke="none"/><rect width="10" height="10"/></svg>"#,
    );
    assert_eq!(r.paths.len(), 1);
}

/// A page where one unit is one mm.
fn mm_page(body: &str) -> SvgImport {
    import_text(&format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="100mm" viewBox="0 0 100 100">{body}</svg>"#
    ))
}

#[test]
fn an_invisible_fill_leaves_the_stroke_colour() {
    use flatcraft_core::geometry::FillRule;
    let square = |fill: &str| {
        mm_page(&format!(
            r##"<rect x="10" y="10" width="20" height="20" {fill} stroke="#ff0000" stroke-width="0.5"/>"##
        ))
    };
    // What is cut and how it is painted do not depend on the opacity.
    let hidden = square(r##"fill="#00ff00" fill-opacity="0""##);
    let seen = square(r##"fill="#00ff00""##);
    assert_eq!(hidden.paths.len(), 1);
    assert_eq!(hidden.paths[0].paint, seen.paths[0].paint);
    assert_eq!(hidden.paths[0].paint.fill, Some(FillRule::NonZero));
    assert!(hidden.paths[0].paint.stroke.is_some());
    assert_eq!(hidden.paths[0].path, seen.paths[0].path);

    assert_eq!(seen.paths[0].color, Some([0, 255, 0]));
    assert_eq!(hidden.paths[0].color, Some([255, 0, 0]));
    // The opacity in the colour itself counts the same.
    let clear = square(r#"fill="rgba(0, 255, 0, 0)""#);
    assert_eq!(clear.paths[0].color, Some([255, 0, 0]));
    // Nothing else shows: no colour, and the path is still there.
    let bare = mm_page(r##"<rect width="20" height="20" fill="#00ff00" fill-opacity="0"/>"##);
    assert_eq!(bare.paths.len(), 1);
    assert_eq!(bare.paths[0].color, None);
}

/// A gradient nobody sees is an invisible fill, too: all its stops are
/// clear. One stop that shows is enough for it to count.
#[test]
fn an_invisible_gradient_leaves_the_stroke_colour() {
    let square = |kind: &str, first: &str, last: &str| {
        mm_page(&format!(
            r##"<{kind} id="g"><stop offset="0" stop-color="#0000ff" stop-opacity="{first}"/><stop offset="1" stop-color="#00ff00" stop-opacity="{last}"/></{kind}><rect width="20" height="20" fill="url(#g)" stroke="#ff0000"/>"##
        ))
    };
    for kind in ["linearGradient", "radialGradient"] {
        let clear = square(kind, "0", "0");
        assert_eq!(clear.paths.len(), 1, "{kind}");
        assert!(clear.paths[0].paint.fill.is_some(), "{kind}");
        assert_eq!(clear.paths[0].color, Some([255, 0, 0]), "{kind}");
        assert_eq!(square(kind, "0", "1").paths[0].color, None, "{kind}");
    }
}

#[test]
fn a_colour_is_inherited_and_read_from_css() {
    let r = mm_page(
        r##"<style>.b { fill: #0000ff }</style><g fill="#ff0000"><rect width="20" height="20"/></g><rect class="b" x="30" width="20" height="20"/><rect x="60" width="20" height="20" fill="#00ff00" opacity="0.5"/>"##,
    );
    let colours: Vec<_> = r.paths.iter().map(|p| p.color).collect();
    assert_eq!(
        colours,
        [Some([255, 0, 0]), Some([0, 0, 255]), Some([0, 255, 0])]
    );
}

#[test]
fn a_gradient_has_no_single_colour() {
    let r = mm_page(
        r##"<linearGradient id="g"><stop offset="0" stop-color="#0000ff"/><stop offset="1" stop-color="#00ff00"/></linearGradient><rect width="20" height="20" fill="url(#g)" stroke="#ff0000"/>"##,
    );
    assert_eq!(r.paths.len(), 1);
    assert_eq!(r.paths[0].color, None);
}

/// `got` is `want` within 1e-6 mm.
fn assert_dash(got: &Option<FileDash>, pattern: &[f64], offset: f64) {
    let d = got.as_ref().expect("a dash");
    assert_eq!(d.pattern_mm.len(), pattern.len(), "{d:?}");
    for (g, w) in d.pattern_mm.iter().zip(pattern) {
        assert!((g - w).abs() < 1e-6, "{d:?}");
    }
    assert!((d.offset_mm - offset).abs() < 1e-6, "{d:?}");
}

#[test]
fn dashed_strokes_keep_their_pattern() {
    let r = mm_page(
        r#"<path d="M10 10 H90" fill="none" stroke="black" stroke-dasharray="3 2" stroke-dashoffset="1"/><path d="M10 20 H90" fill="none" stroke="black"/>"#,
    );
    assert_eq!(r.paths.len(), 2);
    assert_eq!(r.dashes.len(), 2);
    assert_dash(&r.dashes[0], &[3.0, 2.0], 1.0);
    assert_eq!(r.dashes[1], None);
    assert!(r.warnings.is_empty(), "{:?}", r.warnings);
}

#[test]
fn an_odd_dash_list_is_doubled() {
    let r =
        mm_page(r#"<path d="M10 10 H90" fill="none" stroke="black" stroke-dasharray="3 2 1"/>"#);
    assert_dash(&r.dashes[0], &[3.0, 2.0, 1.0, 3.0, 2.0, 1.0], 0.0);
}

#[test]
fn a_scaled_group_scales_the_pattern() {
    let r = mm_page(
        r#"<g transform="scale(2)"><path d="M10 10 H40" fill="none" stroke="black" stroke-dasharray="3 2" stroke-dashoffset="1"/></g>"#,
    );
    assert_dash(&r.dashes[0], &[6.0, 4.0], 2.0);
}

#[test]
fn an_unusable_pattern_stays_cut_with_a_warning() {
    let r = mm_page(
        r#"<path d="M10 10 H90" fill="none" stroke="black" stroke-dasharray="0 2"/><path d="M10 20 H90" fill="none" stroke="black" stroke-dasharray="1 1 1 1 1 1 1 1 1"/><path d="M10 30 H90" fill="none" stroke="black" stroke-dasharray="3 2"/>"#,
    );
    assert_eq!(r.dashes[0], None);
    assert_eq!(r.dashes[1], None);
    assert_dash(&r.dashes[2], &[3.0, 2.0], 0.0);
    assert_eq!(r.warnings, [ImportWarning::DashesUnusable { count: 2 }]);
}

// ---------------------------------------------------------------- page frame

#[test]
fn page_frame_is_the_svg_page_in_mm() {
    let r = import_text(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="200mm" height="100mm" viewBox="10 10 100 50"><rect x="10" y="10" width="20" height="10"/></svg>"#,
    );
    let f = r.page_frame_mm;
    assert!(f.x0.abs() < 1e-4 && f.y0.abs() < 1e-4, "{f:?}");
    assert!(
        (f.width() - 200.0).abs() < 1e-3 && (f.height() - 100.0).abs() < 1e-3,
        "{f:?}"
    );
    // The viewBox is already applied: the rect sits at the page's top-left.
    assert_bounds(&r.paths, (0.0, 0.0, 40.0, 20.0));
}

#[test]
fn page_frame_of_a_pixel_svg() {
    let r = import_text(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="96" height="48"><rect x="0" y="0" width="10" height="10"/></svg>"#,
    );
    let f = r.page_frame_mm;
    assert!(
        (f.width() - 25.4).abs() < 1e-4 && (f.height() - 12.7).abs() < 1e-4,
        "{f:?}"
    );
}

/// Plex Sans at weight 600 draws the shipped SemiBold, not Regular: its H
/// is 555 units wide in ink (82..637), so 7.951 mm at a size of 14.327 mm.
/// Regular's H is narrower.
#[test]
fn svg_text_in_plex_semibold_draws_semibold() {
    let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="40mm" viewBox="0 0 100 40"><text x="10" y="30" font-family="IBM Plex Sans" font-weight="600" font-size="14.327">H</text></svg>"#;
    let r = import_svg(svg, flatcraft_import::fonts::plex_fonts()).unwrap();
    let b = bounds(&r.paths).expect("the H is drawn");
    assert!(
        (b.width() - 7.951).abs() < 0.01,
        "H ink width {}",
        b.width()
    );
}
