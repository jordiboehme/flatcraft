//! Where the design is on a job's picture: written into a new one, found
//! on one of an earlier version, and not guessed on any other.

use flatcraft_core::document::Document;
use flatcraft_device::{PlotterProfile, ProfileStore};
use flatcraft_engine::job_picture::{MIN_PART, PixelBox, design_part};
use flatcraft_engine::preview::{document_cut_geometry, render_document_png_cut, render_job_png};
use flatcraft_engine::session::{Origin, Session};
use serde_json::json;
use tiny_skia::{Color, Pixmap};

/// The document with `body` on a mat of 12 x 12 in, its plotter, and pixels
/// per mm and the grid's origin on a picture of one pixel.
fn design(body: &str) -> (Document, PlotterProfile, [f64; 3]) {
    let (doc, plotter) = design_on("silhouette-cameo-2", "mat-12x12", 300, body);
    let place = place(&doc, &plotter, None);
    (doc, plotter, place)
}

/// Pixels per mm and the grid's origin on a picture of one pixel, of a mat
/// or of a roll used up to `used` mm.
fn place(doc: &Document, plotter: &PlotterProfile, used: Option<f64>) -> [f64; 3] {
    let media = plotter.media_or_first(&doc.job.media_id).unwrap().0;
    let long = used.unwrap_or(media.height_mm);
    let scale = 1.0 / media.width_mm.max(long);
    [scale, media.grid.origin_x_mm, media.grid.origin_y_mm]
}

/// The document with `body`, drawn on a page of `page` mm, on the media
/// `media` of `plotter`.
fn design_on(plotter: &str, media: &str, page: u32, body: &str) -> (Document, PlotterProfile) {
    let dir = tempfile::tempdir().unwrap();
    let profiles = ProfileStore::load(dir.path()).unwrap();
    let mut s = Session::new(
        profiles,
        Default::default(),
        false,
        dir.path().to_path_buf(),
    );
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{page}mm" height="{page}mm" viewBox="0 0 {page} {page}"><g fill="none">{body}</g></svg>"#
    );
    // Before the import: it moves what lies off the mat.
    let job = &mut s.doc_mut().document.job;
    job.plotter_id = plotter.into();
    job.media_id = media.into();
    let import = json!({ "svg": svg, "name": "x" });
    s.execute("object.import_svg", import, Origin::User)
        .unwrap();
    let doc = s.doc().document.clone();
    let plotter = s.profiles.plotter(plotter).unwrap();
    assert!(plotter.media.iter().any(|m| m.id == media), "{media}");
    (doc, plotter)
}

/// A picture as FlatCraft up to 0.3.1 drew it.
fn old(doc: &Document, plotter: &PlotterProfile, mat: [u8; 3]) -> Vec<u8> {
    let cut = document_cut_geometry(plotter, doc, None);
    render_document_png_cut(plotter, doc, &cut, 320, mat).unwrap()
}

fn new(doc: &Document, plotter: &PlotterProfile, mat: [u8; 3]) -> Vec<u8> {
    let cut = document_cut_geometry(plotter, doc, None);
    render_job_png(plotter, doc, &cut, 1024, mat, None).unwrap()
}

fn part(png: &[u8]) -> Option<PixelBox> {
    design_part(png, &Pixmap::decode_png(png).unwrap())
}

/// The mm box `mm` on a picture of `px` pixels.
fn on(mm: [f64; 4], [scale, ox, oy]: [f64; 3], px: f64) -> [f64; 4] {
    let s = scale * px;
    [
        (mm[0] + ox) * s,
        (mm[1] + oy) * s,
        (mm[2] + ox) * s,
        (mm[3] + oy) * s,
    ]
}

/// Whether `part` holds the design at `at` with room around it that is
/// not much: at most a sixth of its larger side, or what [`MIN_PART`] asks.
fn holds(part: PixelBox, at: [f64; 4]) -> bool {
    let p = part.map(f64::from);
    let larger = (at[2] - at[0]).max(at[3] - at[1]);
    let most = (larger * 1.35 + 8.0).max(f64::from(MIN_PART) + 2.0);
    let inside = p[0] <= at[0] && p[1] <= at[1] && p[2] >= at[2] && p[3] >= at[3];
    inside && p[2] - p[0] <= most && p[3] - p[1] <= most
}

const MATS: [[u8; 3]; 12] = [
    [0xFF, 0xFF, 0xFF],
    [0xE8, 0xE9, 0xEB],
    [0xF0, 0xE6, 0xD2],
    [0x2B, 0x2B, 0x2B],
    [0x00, 0x00, 0x00],
    [0x3E, 0x8F, 0x5A],
    [0x1D, 0x5F, 0x8A],
    [0xC8, 0x30, 0x30],
    [0x80, 0x80, 0x80],
    [0x76, 0x7A, 0x6F],
    [0xF7, 0xE0, 0x30],
    [0x30, 0x10, 0x50],
];

/// Designs and their box in mm.
const DESIGNS: [(&str, &str, [f64; 4]); 6] = [
    (
        "a bee in the corner",
        r##"<ellipse cx="30" cy="30" rx="20" ry="12" stroke="#222"/><path d="M24 20 V40 M36 20 V40" stroke="#222"/>"##,
        [10.0, 18.0, 50.0, 42.0],
    ),
    (
        "two colours",
        r##"<circle cx="200" cy="220" r="20" stroke="#e02020"/><circle cx="245" cy="220" r="15" stroke="#2060ff"/>"##,
        [180.0, 200.0, 260.0, 240.0],
    ),
    (
        "a tiny one",
        r##"<circle cx="150" cy="150" r="3" stroke="#222"/>"##,
        [147.0, 147.0, 153.0, 153.0],
    ),
    (
        "a long line and a small thing",
        r##"<path d="M20 101 H260" stroke="#222"/><circle cx="40" cy="80" r="8" stroke="#222"/>"##,
        [20.0, 72.0, 260.0, 101.0],
    ),
    (
        "a box longer than half the mat",
        r##"<rect x="41" y="33" width="180" height="60" stroke="#222"/>"##,
        [41.0, 33.0, 221.0, 93.0],
    ),
    (
        "on the lines of the grid",
        r##"<rect x="50" y="60" width="40" height="30" stroke="#222"/>"##,
        [50.0, 60.0, 90.0, 90.0],
    ),
];

#[test]
fn a_new_picture_says_where_its_design_is() {
    let mut wrong = Vec::new();
    for (name, body, mm) in DESIGNS {
        let (doc, plotter, place) = design(body);
        for mat in MATS {
            let part = part(&new(&doc, &plotter, mat));
            if !part.is_some_and(|p| holds(p, on(mm, place, 1024.0))) {
                wrong.push(format!("{name} on {mat:02x?}: {part:?}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn the_design_is_found_on_an_old_picture_of_any_mat() {
    let mut wrong = Vec::new();
    for (name, body, mm) in DESIGNS {
        let (doc, plotter, place) = design(body);
        for mat in MATS {
            // Drawn in about the mat's own colour nobody sees it either.
            let ink = [0x22u8; 3];
            let hidden = body.contains("#222") && (0..3).all(|i| mat[i].abs_diff(ink[i]) < 0x10);
            let png = old(&doc, &plotter, mat);
            assert!(!png.windows(4).any(|w| w == b"tEXt"), "an old one");
            let part = part(&png);
            let at = on(mm, place, 320.0);
            if !(part.is_some_and(|p| holds(p, at)) || hidden && part.is_none()) {
                wrong.push(format!("{name} on {mat:02x?}: {part:?}, it is at {at:.0?}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// On a longer mat or roll the lines of the grid are closer: 5 pixels on
/// one of 24 inches, 5.9 on a roll that shows 545 mm, 5.5 on one that
/// shows 580.
#[test]
fn the_design_is_found_on_an_old_picture_of_a_long_mat() {
    let bee = |y: f64| {
        let (top, low) = (y - 17.0, y + 17.0);
        let svg = format!(
            r##"<ellipse cx="250" cy="{y}" rx="30" ry="18" stroke="#222"/><path d="M240 {top} V{low} M260 {top} V{low}" stroke="#222"/>"##
        );
        (svg, [220.0, y - 18.0, 280.0, y + 18.0])
    };
    let mut wrong = Vec::new();
    for (plotter, media, y) in [
        ("silhouette-cameo-2", "mat-12x24", 530.0),
        ("silhouette-cameo-pro-mk2", "mat-24x24", 530.0),
        ("silhouette-cameo-2", "no-mat", 530.0),
        ("silhouette-cameo-2", "no-mat", 512.0),
        ("silhouette-cameo-2", "no-mat", 546.0),
    ] {
        let (svg, mm) = bee(y);
        let (doc, plotter) = design_on(plotter, media, 600, &svg);
        for mat in MATS {
            let png = old(&doc, &plotter, mat);
            let pixels = Pixmap::decode_png(&png).unwrap();
            // A roll shows as far as it is used.
            let used = 304.8 * f64::from(pixels.height()) / f64::from(pixels.width());
            let used = (media == "no-mat").then_some(used);
            let at = on(mm, place(&doc, &plotter, used), 320.0);
            let part = design_part(&png, &pixels);
            let hidden = mat == [0x2B; 3] && part.is_none();
            if !(hidden || part.is_some_and(|p| holds(p, at))) {
                wrong.push(format!(
                    "{media} {y} {mat:02x?}: {part:?}, it is at {at:.0?}"
                ));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// A find of a pixel or two is no design: the lines of one in nearly the
/// mat's own colour are found in pieces.
#[test]
fn a_speck_is_no_design() {
    let (mut doc, plotter, _) = design(DESIGNS[0].1);
    doc.objects.clear();
    let empty = Pixmap::decode_png(&old(&doc, &plotter, MATS[0])).unwrap();
    for (w, h, found) in [
        (1, 1, false),
        (2, 40, false),
        (40, 2, false),
        (12, 12, true),
    ] {
        let mut p = empty.clone();
        let speck = tiny_skia::Rect::from_xywh(100.0, 120.0, w as f32, h as f32).unwrap();
        let ink = tiny_skia::Paint::default();
        p.fill_rect(speck, &ink, tiny_skia::Transform::identity(), None);
        let part = part(&p.encode_png().unwrap());
        assert_eq!(part.is_some(), found, "{w} x {h}: {part:?}");
    }
}

#[test]
fn a_design_that_fills_the_mat_has_no_part() {
    let (doc, plotter, _) = design(
        r##"<rect x="12" y="12" width="276" height="276" stroke="#222"/><circle cx="150" cy="150" r="20" stroke="#222"/>"##,
    );
    for mat in MATS {
        assert_eq!(part(&new(&doc, &plotter, mat)), None, "{mat:02x?}");
        if mat != [0x2B; 3] {
            assert_eq!(part(&old(&doc, &plotter, mat)), None, "{mat:02x?}");
        }
    }
    // An empty mat has none either.
    let (doc, plotter, _) = design(r##"<circle cx="150" cy="150" r="3" stroke="#222"/>"##);
    let mut empty = doc;
    empty.objects.clear();
    assert_eq!(part(&new(&empty, &plotter, MATS[0])), None);
    assert_eq!(part(&old(&empty, &plotter, MATS[0])), None);
}

#[test]
fn another_picture_is_not_guessed_at() {
    let mut p = Pixmap::new(320, 320).unwrap();
    assert_eq!(part(&p.encode_png().unwrap()), None, "see-through");
    p.fill(Color::WHITE);
    assert_eq!(part(&p.encode_png().unwrap()), None, "one colour");
    // Noise of many colours, and a photo's soft sky.
    let mut seed = 7u32;
    for noise in [true, false] {
        for (i, c) in p.pixels_mut().iter_mut().enumerate() {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let [r, g, b, _] = if noise {
                seed.to_le_bytes()
            } else {
                [(i / 1280) as u8, 90, 200, 0]
            };
            *c = tiny_skia::ColorU8::from_rgba(r, g, b, 255).premultiply();
        }
        assert_eq!(part(&p.encode_png().unwrap()), None, "noise {noise}");
    }
}

/// Anybody can edit the file: a box that is none, or lies outside, gives
/// no part and no crash, and the pixels are the same for every reader.
#[test]
fn a_box_that_is_wrong_is_no_part() {
    let (doc, plotter, _) = design(DESIGNS[0].1);
    let png = new(&doc, &plotter, MATS[0]);
    let key = b"FlatCraft-Design\0";
    let at = png.windows(key.len()).position(|w| w == key).unwrap() + key.len();
    let pixels = Pixmap::decode_png(&png).unwrap();
    let len = png[at..].iter().position(|b| !b" 0123456789".contains(b));
    for text in [
        "9",
        "0 0 0 0",
        "9 9 1 1",
        "1 1 9999 9",
        "-1 0 9 9",
        "4294967296 1 2 3",
        "x",
    ] {
        let mut bad = png.clone();
        let n = u32::from_be_bytes(png[33..37].try_into().unwrap()) as usize - key.len();
        assert!(len.is_some() && text.len() <= n + 8);
        let mut field = text.as_bytes().to_vec();
        field.resize(n.max(field.len()), b' ');
        field.truncate(n);
        bad[at..at + n].copy_from_slice(&field);
        assert_eq!(design_part(&bad, &pixels), None, "{text:?}");
    }
    for cut in 0..200 {
        let _ = design_part(&png[..cut], &pixels);
    }
}
