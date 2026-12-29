//! Looking into files before they are imported: the pages, which unit of a
//! drawing fits, and the small pictures.

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use flatcraft_core::units::LengthUnit::{self, In, Mm};
use flatcraft_engine::commands::object::NO_PDF_INSIDE;
use flatcraft_engine::import_look::{
    ColouredLines, Entry, Look, Looked, PageLook, Picture, Sheet, SizeLook, Unlikely, Usable, look,
    picture, reading,
};
use flatcraft_engine::session::Session;
use flatcraft_import::pdf::testing::pages_pdf;
use serde_json::json;

use crate::common::{Dirs, dirs, run, session};

const POINT: f64 = 25.4 / 72.0;
const PAGE: &str = "/MediaBox [0 0 200 100]";
static GO: AtomicBool = AtomicBool::new(false);
static STOP: AtomicBool = AtomicBool::new(true);

const MAT: Usable = Usable {
    size_mm: [300.0, 200.0],
    sheet: Sheet::Mat,
};

fn write(d: &Dirs, name: &str, bytes: impl AsRef<[u8]>) -> PathBuf {
    let path = d.out.path().join(name);
    std::fs::write(&path, bytes).unwrap();
    path
}

/// A DXF of one closed rectangle; `unit` is its `$INSUNITS`.
fn dxf(unit: Option<u8>, w: f64, h: f64) -> String {
    let unit = unit.map_or(String::new(), |u| format!("9\n$INSUNITS\n70\n{u}\n"));
    format!(
        "0\nSECTION\n2\nHEADER\n{unit}0\nENDSEC\n0\nSECTION\n2\nENTITIES\n\
         0\nLWPOLYLINE\n8\n0\n62\n1\n90\n4\n70\n1\n10\n0\n20\n0\n10\n{w}\n20\n0\n10\n{w}\n20\n{h}\n10\n0\n20\n{h}\n\
         0\nENDSEC\n0\nEOF\n"
    )
}

fn seen(path: &Path) -> Looked {
    look(path, Some(MAT), &GO).expect("not stopped")
}

fn pages(path: &Path) -> Vec<PageLook> {
    match seen(path).look {
        Look::Pages(pages) => pages,
        other => panic!("{other:?}"),
    }
}

fn failed(path: &Path) -> String {
    match seen(path).look {
        Look::Failed(why) => why,
        other => panic!("{other:?}"),
    }
}

fn drawn(path: &Path, entry: Entry, px: u32) -> Picture {
    picture(path, entry, px, &GO).expect("not stopped")
}

fn lines(p: Picture) -> ColouredLines {
    match p {
        Picture::Lines(lines) => lines,
        other => panic!("{other:?}"),
    }
}

/// The box of all points.
fn extent(p: &ColouredLines) -> [f32; 4] {
    let points = p.lines.iter().flat_map(|l| &l.points);
    points.fold([f32::MAX, f32::MAX, f32::MIN, f32::MIN], |b, p| {
        [
            b[0].min(p[0]),
            b[1].min(p[1]),
            b[2].max(p[0]),
            b[3].max(p[1]),
        ]
    })
}

#[track_caller]
fn near<const N: usize>(got: [f32; N], want: [f32; N]) {
    let ok = got.iter().zip(want).all(|(a, b)| (a - b).abs() < 0.6);
    assert!(ok, "{got:?} instead of {want:?}");
}

#[test]
fn plain_files_need_no_question() {
    let d = dirs();
    let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="9mm" height="9mm"/>"#;
    let empty =
        "0\nSECTION\n2\nENTITIES\n0\nTEXT\n8\n0\n10\n0\n20\n0\n40\n5\n1\nHi\n0\nENDSEC\n0\nEOF\n";
    for path in [
        write(&d, "a.svg", svg),
        write(&d, "a.PNG", "not looked at"),
        write(&d, "a.pdf", pages_pdf(&[(PAGE, b"")], &[])),
        write(&d, "a.ai", pages_pdf(&[(PAGE, b"")], &[])),
        write(&d, "inch.dxf", dxf(Some(1), 5.0, 5.0)),
        write(&d, "empty.dxf", empty),
    ] {
        assert_eq!(seen(&path).look, Look::Plain, "{}", path.display());
    }
}

#[test]
fn pages_with_sizes_and_empty_ones() {
    let d = dirs();
    let path = write(
        &d,
        "p.pdf",
        pages_pdf(
            &[
                (PAGE, b"1 0 0 RG 20 20 50 30 re S"),
                (PAGE, b""),
                ("/MediaBox [0 0 283465 100]", b"0 0 1 1 re S"),
                (
                    "/MediaBox [0 0 200 100] /Rotate 90 /UserUnit 2",
                    b"20 20 50 30 re S",
                ),
            ],
            &[],
        ),
    );
    let pages = pages(&path);
    // They count from 1, as `object.import` takes them.
    assert_eq!(
        pages.iter().map(|p| p.page).collect::<Vec<_>>(),
        [1, 2, 3, 4]
    );
    let size = |i: usize| *pages[i].size_mm.as_ref().unwrap();
    let is = |got: [f64; 2], want: [f64; 2]| {
        assert!(
            (0..2).all(|i| (got[i] - want[i] * POINT).abs() < 0.01),
            "{got:?}"
        );
    };
    is(size(0), [200.0, 100.0]);
    is(size(3), [200.0, 400.0]);
    let why = pages[2].size_mm.as_ref().unwrap_err();
    assert!(why.contains("the size of its page cannot be read"), "{why}");
    // Only the picture knows whether a page is empty.
    assert!(pages.iter().all(|p| p.empty.is_none()));

    let first = lines(drawn(&path, Entry::Page(1), 100));
    near(first.size, [100.0, 50.0]);
    near(first.page, [0.0, 0.0, 100.0, 50.0]);
    near(extent(&first), [10.0, 25.0, 35.0, 40.0]);
    assert!(first.lines.iter().all(|l| l.colour == Some([255, 0, 0])));
    let blank = Picture::Empty {
        only_pictures: false,
    };
    assert_eq!(drawn(&path, Entry::Page(2), 100), blank);
    assert_eq!(
        drawn(&path, Entry::Page(3), 100),
        Picture::Failed(why.clone())
    );
    near(lines(drawn(&path, Entry::Page(4), 100)).size, [50.0, 100.0]);
    for none in [0, 5] {
        let p = drawn(&path, Entry::Page(none), 100);
        assert!(matches!(p, Picture::Failed(_)), "{p:?}");
    }
}

#[test]
fn a_page_with_only_pictures_says_so() {
    let d = dirs();
    let bytes = flatcraft_import::pdf::testing::picture_pdf(8, 8);
    let path = write(&d, "scan.pdf", bytes);
    let only = Picture::Empty {
        only_pictures: true,
    };
    assert_eq!(drawn(&path, Entry::Page(1), 100), only);
}

/// The look of a drawing without a unit.
fn size_look(d: &Dirs, size: [f64; 2], usable: Option<Usable>) -> SizeLook {
    let path = write(d, "s.dxf", dxf(None, size[0], size[1]));
    match look(&path, usable, &GO).unwrap().look {
        Look::Size(size) => size,
        other => panic!("{other:?}"),
    }
}

#[test]
fn the_unit_that_fits_is_picked() {
    let d = dirs();
    let roll = Usable {
        size_mm: [100.0, 3000.0],
        sheet: Sheet::Roll,
    };
    const FITS: Option<Unlikely> = None;
    const SMALL: Option<Unlikely> = Some(Unlikely::VerySmall);
    const MAT_: Option<Unlikely> = Some(Unlikely::LargerThanYour(Sheet::Mat));
    const ROLL: Option<Unlikely> = Some(Unlikely::LargerThanYour(Sheet::Roll));
    let inch = 25.4;
    type Case = (Usable, [f64; 2], LengthUnit, [Option<Unlikely>; 2]);
    let cases: [Case; 18] = [
        // Both fit, also exactly at 5 mm.
        (MAT, [6.0, 4.0], Mm, [FITS, FITS]),
        (MAT, [5.0, 5.0], Mm, [FITS, FITS]),
        // Under 5 mm on the longer side.
        (MAT, [4.99, 1.0], In, [SMALL, FITS]),
        (MAT, [1.0, 4.99], In, [SMALL, FITS]),
        // Both are very small.
        (MAT, [0.1, 0.1], In, [SMALL, SMALL]),
        // Only millimetres fit.
        (MAT, [120.0, 80.0], Mm, [FITS, MAT_]),
        // The larger one exactly on the mat, and just over it.
        (MAT, [300.0 / inch, 200.0 / inch], Mm, [FITS, FITS]),
        (MAT, [300.01 / inch, 200.0 / inch], Mm, [FITS, MAT_]),
        // Millimetres exactly on the mat, turned by a quarter, and over it.
        (MAT, [300.0, 200.0], Mm, [FITS, MAT_]),
        (MAT, [200.0, 300.0], Mm, [FITS, MAT_]),
        (MAT, [200.0 / inch, 300.0 / inch], Mm, [FITS, FITS]),
        (MAT, [300.01, 200.0], Mm, [MAT_, MAT_]),
        (MAT, [250.0, 250.0], Mm, [MAT_, MAT_]),
        // On a roll one side has to fit across, the other has much room.
        (roll, [2900.0, 100.0], Mm, [FITS, ROLL]),
        (roll, [100.0 / inch, 3000.0 / inch], Mm, [FITS, FITS]),
        (roll, [100.01, 100.01], Mm, [ROLL, ROLL]),
        (roll, [100.0, 3000.01], Mm, [ROLL, ROLL]),
        // Small, and the other one does not fit.
        (
            Usable {
                size_mm: [50.0, 50.0],
                sheet: Sheet::Mat,
            },
            [4.0, 4.0],
            Mm,
            [SMALL, MAT_],
        ),
    ];
    for (usable, size, picked, why_not) in cases {
        let got = size_look(&d, size, Some(usable));
        assert_eq!((got.picked, got.why_not), (picked, why_not), "{size:?}");
        assert!((0..2).all(|i| (got.size[i] - size[i]).abs() < 1e-9));
    }
    // Without a mat nothing is too large, as in the report.
    let got = size_look(&d, [9000.0, 9000.0], None);
    assert_eq!((got.picked, got.why_not), (Mm, [FITS, FITS]));
}

/// What fits here is what the import does not call larger than the cutting
/// area, on the mat and on a roll of the job's width.
#[test]
fn the_room_is_the_one_of_the_report() {
    let d = dirs();
    let mut s = session(&d);
    let check = |s: &mut Session, sheet: Sheet| {
        let usable = Usable::of(s).unwrap();
        assert_eq!(usable.sheet, sheet);
        let [w, h] = usable.size_mm;
        for (size, fits) in [
            ([w, h], true),
            ([w + 0.01, 50.0], false),
            ([50.0, h + 0.01], false),
        ] {
            let path = write(&d, "fit.dxf", dxf(Some(4), size[0], size[1]));
            let r = run(s, "object.import", json!({ "path": path }));
            let issues = r["report"]["issues"].as_array().unwrap();
            let larger = issues.iter().any(|i| i["code"] == "larger_than_area");
            assert_eq!(larger, !fits, "{sheet:?} {size:?}: {r}");
            run(s, "edit.undo", json!({}));
        }
        usable.size_mm
    };
    run(&mut s, "job.set_media", json!({ "id": "mat-12x12" }));
    check(&mut s, Sheet::Mat);
    run(&mut s, "job.set_media", json!({ "id": "no-mat" }));
    for on in [false, true] {
        run(&mut s, "job.set_start_at_origin", json!({ "on": on }));
        run(&mut s, "job.set_roll_width", json!({ "width_mm": 200 }));
        let wide = check(&mut s, Sheet::Roll)[0];
        run(&mut s, "job.set_roll_width", json!({ "width_mm": 100 }));
        let narrow = check(&mut s, Sheet::Roll)[0];
        assert!((wide - narrow - 100.0).abs() < 1e-6, "{wide} {narrow}");
    }
}

#[test]
fn a_stopped_look_ends() {
    let d = dirs();
    let path = write(&d, "p.pdf", pages_pdf(&[(PAGE, b""), (PAGE, b"")], &[]));
    assert!(look(&path, Some(MAT), &STOP).is_none());
    assert!(picture(&path, Entry::Page(1), 100, &STOP).is_none());
}

#[test]
fn a_locked_pdf_fails_with_todays_text() {
    let d = dirs();
    let plain = pages_pdf(&[(PAGE, b""), (PAGE, b"")], &[]);
    let at = plain.windows(9).rposition(|w| w == b"/Root 1 0").unwrap();
    let lock = format!(
        "/Encrypt << /Filter /Standard /V 1 /R 2 /Length 40 /P -4 /O <{0}> /U <{0}> >> /ID [<{1}> <{1}>] ",
        "5a".repeat(32),
        "17".repeat(16)
    );
    let mut locked = plain;
    locked.splice(at..at, lock.bytes());
    let path = write(&d, "locked.pdf", locked);
    let why = failed(&path);
    assert_eq!(
        why,
        "The file could not be parsed: it is locked with a password."
    );
    let mut s = session(&d);
    let r = run(&mut s, "object.import", json!({ "paths": [path] }));
    assert!(
        r["failed"][0]["reason"].as_str().unwrap().ends_with(&why),
        "{r}"
    );
}

#[test]
fn a_file_that_cannot_be_read_says_why() {
    let d = dirs();
    assert_eq!(
        failed(&d.out.path().join("no.pdf")),
        "The file was not found."
    );
    assert_eq!(failed(&write(&d, "a.ai", "%!PS-Adobe-3.0")), NO_PDF_INSIDE);
    assert!(failed(&write(&d, "a.dxf", "0\nSECT")).starts_with("The file"));
    assert!(failed(&write(&d, "a.txt", "")).contains("unsupported file type ('.txt')"));
    let gone = drawn(&d.out.path().join("no.pdf"), Entry::Page(1), 100);
    assert_eq!(gone, Picture::Unread("The file was not found.".into()));
}

#[test]
fn a_file_that_changes_or_vanishes_is_noticed() {
    let d = dirs();
    let path = write(&d, "p.pdf", pages_pdf(&[(PAGE, b""), (PAGE, b"")], &[]));
    let looked = seen(&path);
    assert!(!looked.changed(&path));
    write(&d, "p.pdf", pages_pdf(&[(PAGE, b"")], &[]));
    assert!(looked.changed(&path));
    let looked = seen(&path);
    std::fs::remove_file(&path).unwrap();
    assert!(looked.changed(&path));
    // Never seen is never the same.
    assert!(seen(&path).changed(&path));
}

/// A page past a limit has its own answer, and the next one is drawn.
#[test]
fn a_page_that_is_too_detailed_stops_only_itself() {
    let d = dirs();
    let saves = b"q ".repeat(flatcraft_import::pdf::MAX_OPEN_SAVES + 1);
    let square = b"20 20 50 30 re S";
    let file = pages_pdf(&[(PAGE, &saves), (PAGE, square)], &[]);
    let path = write(&d, "p.pdf", file);
    assert_eq!(pages(&path).len(), 2);
    reading(|reader| {
        let first = reader.picture(&path, Entry::Page(1), 100, &GO).unwrap();
        assert!(
            matches!(&first, Picture::TooDetailed(t) if t.contains("repeats its parts far too often")),
            "{first:?}"
        );
        lines(reader.picture(&path, Entry::Page(2), 100, &GO).unwrap());
        // It sees a file that is saved again.
        write(&d, "p.pdf", pages_pdf(&[(PAGE, square), (PAGE, b"")], &[]));
        lines(reader.picture(&path, Entry::Page(1), 100, &GO).unwrap());
    });
}

/// What lies outside the page lands on the mat too, so it is in the picture.
#[test]
fn a_picture_shows_all_that_lands() {
    let d = dirs();
    let page: (&str, &[u8]) = (PAGE, b"0 0 1 RG -100 0 50 50 re S 20 20 50 30 re S");
    let path = write(&d, "p.pdf", pages_pdf(&[page], &[]));
    let p = lines(drawn(&path, Entry::Page(1), 300));
    let mut s = session(&d);
    let r = run(&mut s, "object.import", json!({ "path": path }));
    let o = &s.doc().document.objects[0];
    assert!(r["id"].is_number());
    let all = o.frame.union(o.local_bounds);
    let scale = 300.0 / all.width().max(all.height());
    near(
        p.size,
        [all.width(), all.height()].map(|v| (v * scale) as f32),
    );
    let b = o.local_bounds;
    let at = [b.x0 - all.x0, b.y0 - all.y0, b.x1 - all.x0, b.y1 - all.y0];
    near(extent(&p), at.map(|v| (v * scale) as f32));
}

#[test]
fn a_drawing_has_one_picture_for_both_units() {
    let d = dirs();
    let path = write(&d, "s.dxf", dxf(None, 3.0, 2.0));
    let [mm, inch] = [Mm, In].map(|u| lines(drawn(&path, Entry::Drawing(u), 120)));
    near(mm.size, [120.0, 80.0]);
    near(extent(&mm), [0.0, 0.0, 120.0, 80.0]);
    near(extent(&inch), extent(&mm));
    assert_eq!(mm.lines.len(), inch.lines.len());
    assert_eq!(mm.lines[0].colour, Some([255, 0, 0]));
}

#[test]
fn everything_can_go_to_another_thread() {
    fn send<T: Send + 'static>() {}
    send::<Looked>();
    send::<Picture>();
    send::<Entry>();
    send::<Usable>();
}

#[test]
fn a_file_of_too_many_pages_says_to_split_it() {
    let d = dirs();
    let pages = vec![(PAGE, b"" as &[u8]); 2001];
    let path = write(&d, "long.pdf", pages_pdf(&pages, &[]));
    assert_eq!(
        failed(&path),
        "It has more than 2000 pages, that is more than I can read. Split it into smaller files."
    );
}
