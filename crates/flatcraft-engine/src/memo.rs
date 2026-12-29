//! The slow steps of a command that only depend on their inputs (reading
//! a file, hashing bytes, a PDF or DXF read, a pasted picture, an SVG import, a
//! trace), recorded while the command runs on a snapshot off the session
//! lock and replayed when it runs again on the current document under the
//! lock (`crate::unlocked`). So the apply step under the lock is cheap,
//! and it sees the document as it is now: a change of another object
//! never loses an import.
//!
//! Every step is looked up by its whole input (a file by its path, bytes
//! by their content). A replay that needs a step the record did not make
//! (the target object's bytes or settings changed, or the blade offset)
//! never computes it under the lock: it gives a plain error instead and
//! notes the miss, so the caller drops that result and tries again. Without a memo (the normal case) each step simply
//! runs.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use flatcraft_core::document::TraceSettings;
use flatcraft_core::geometry::CutPath;
use flatcraft_core::units::LengthUnit;
use flatcraft_import::pdf::OpenPdf;
use flatcraft_import::svg::{PATH_SEGMENTS, SvgImport};
use flatcraft_import::trace::TraceResult;
use flatcraft_import::{ImportError, ImportWarning, fonts};

use crate::commands::sources::{ReadError, SourceFile};

/// Which fonts an SVG import sets text with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Fonts {
    /// The fonts of this computer (`fonts::system_fonts`).
    System,
    /// The fonts the document names (`fonts::fonts_for`).
    ForDocument,
}

/// An SVG import whose paths are shared: the same `Arc` on every replay.
/// They are only in the second part, `SvgImport::paths` is empty.
pub(crate) type Svg = (Arc<SvgImport>, Arc<Vec<CutPath>>);

/// A trace whose paths are shared. They are only in the second part,
/// `TraceResult::paths` is empty.
pub(crate) type Traced = (Arc<TraceResult>, Arc<Vec<CutPath>>);

/// A recorded SVG import: its bytes, fonts and result.
type SvgStep = (Arc<[u8]>, Fonts, Result<Svg, ImportError>);

/// A page of a PDF, read and imported. The SVG in between is not kept: a
/// file can have very many pages.
pub(crate) struct PdfRead {
    /// [`flatcraft_import::pdf::PdfPage::user_unit`].
    pub user_unit: f64,
    /// [`flatcraft_import::pdf::PdfPage::without_drawing`].
    pub without_drawing: bool,
    pub import: Svg,
}

/// A recorded PDF read: its bytes, the page, whether its unit counts, and
/// that page.
type PdfStep = (Arc<[u8]>, u32, bool, Result<Arc<PdfRead>, ImportError>);

/// A DXF drawing, read and imported. The drawing and the SVG in between are
/// not kept, as for a PDF.
pub(crate) struct DxfRead {
    /// Millimetres in the unit the file names, if it names one.
    pub unit: Option<f64>,
    pub import: Svg,
}

/// A recorded DXF read: its bytes, the unit given for it, and the drawing.
type DxfStep = (
    Arc<[u8]>,
    Option<LengthUnit>,
    Result<Arc<DxfRead>, ImportError>,
);

/// The recorded unit a DXF names: its bytes and millimetres in the unit.
type DxfUnitStep = (Arc<[u8]>, Result<Option<f64>, ImportError>);

/// The recorded units of the pages of a PDF: its bytes and the units.
type UnitsStep = (Arc<[u8]>, Result<Arc<[f64]>, ImportError>);

/// A pasted picture as the PNG FlatCraft stores, and its dpi, shared.
pub(crate) type Png = Arc<(Arc<[u8]>, f64)>;

/// A recorded picture paste: its bytes and the PNG.
type PngStep = (Arc<[u8]>, Result<Png, ImportError>);

/// A recorded trace: its bytes, settings, blade offset (bits) and result.
type TraceStep = (Arc<[u8]>, TraceSettings, u64, Result<Traced, ImportError>);

/// The recorded steps of one command.
#[derive(Default)]
pub(crate) struct Memo {
    reads: Vec<(PathBuf, Result<SourceFile, ReadError>)>,
    hashes: Vec<(Arc<[u8]>, String)>,
    svgs: Vec<SvgStep>,
    pdfs: Vec<PdfStep>,
    units: Vec<UnitsStep>,
    dxfs: Vec<DxfStep>,
    dxf_units: Vec<DxfUnitStep>,
    pngs: Vec<PngStep>,
    traces: Vec<TraceStep>,
    /// A replay needed a step that was not recorded.
    missed: bool,
}

#[cfg(test)]
impl Memo {
    /// The lines and curves of all the paths it keeps.
    pub(crate) fn segments(&self) -> usize {
        let svg = |(a, b): &Svg| segments(&a.paths) + segments(b);
        let svgs = self.svgs.iter().filter_map(|s| s.2.as_ref().ok()).map(svg);
        let pdfs = self.pdfs.iter().filter_map(|p| p.3.as_ref().ok());
        let dxfs = self.dxfs.iter().filter_map(|d| d.2.as_ref().ok());
        let traces = self.traces.iter().filter_map(|t| t.3.as_ref().ok());
        svgs.chain(pdfs.map(|p| svg(&p.import)))
            .chain(dxfs.map(|d| svg(&d.import)))
            .chain(traces.map(|(a, b)| segments(&a.paths) + segments(b)))
            .sum()
    }
}

/// The lines and curves of `paths` as they are kept in memory, with those
/// every path counts for itself.
pub(crate) fn segments(paths: &[CutPath]) -> usize {
    let of = |p: &CutPath| p.path.elements().len() + PATH_SEGMENTS;
    paths.iter().map(of).sum()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Record,
    Replay,
}

thread_local! {
    static ACTIVE: RefCell<Option<(Mode, Memo)>> = const { RefCell::new(None) };
}

thread_local! {
    /// Inside [`keep_pdf_open`]: the PDF that was read last.
    static OPEN_PDF: RefCell<Option<Option<OpenPdf>>> = const { RefCell::new(None) };
}

/// Runs `f`, and in it a PDF stays open until another one is read or `f`
/// ends: for commands that read many pages of one file.
/// Inside another one it is that one that keeps it open.
pub(crate) fn keep_pdf_open<T>(f: impl FnOnce() -> T) -> T {
    if OPEN_PDF.with(|o| o.borrow().is_some()) {
        return f();
    }
    struct Close;
    impl Drop for Close {
        fn drop(&mut self) {
            OPEN_PDF.with(|o| *o.borrow_mut() = None);
        }
    }
    OPEN_PDF.with(|o| *o.borrow_mut() = Some(None));
    let _close = Close;
    f()
}

/// Inside [`keep_pdf_open`]: closes the PDF that was read last, when no more
/// of it is wanted.
pub(crate) fn close_pdf() {
    OPEN_PDF.with(|o| {
        if let Some(open) = o.borrow_mut().as_mut() {
            *open = None;
        }
    });
}

thread_local! {
    /// Inside [`within_segments`]: how many lines and curves are left.
    static LEFT: Cell<Option<usize>> = const { Cell::new(None) };
}

/// Runs `f`, and in it the paths of all files, pages and pictures read may
/// have `max` lines and curves together. The one that goes over it is
/// dropped, and it and all after it give `ImportError::ImportDrawsTooMuch`
/// without being read.
///
/// Only for an import. Opening a project and reading its files again have
/// no such limit: what a person has saved must open.
pub(crate) fn within_segments<T>(max: usize, f: impl FnOnce() -> T) -> T {
    struct Reset(Option<usize>);
    impl Drop for Reset {
        fn drop(&mut self) {
            LEFT.set(self.0);
        }
    }
    let _reset = Reset(LEFT.replace(Some(max)));
    f()
}

/// `read`, whose result has the paths `paths`, inside what is left of
/// [`within_segments`].
fn counted<T>(
    read: impl FnOnce() -> Result<T, ImportError>,
    paths: impl FnOnce(&T) -> &[CutPath],
) -> Result<T, ImportError> {
    let Some(left) = LEFT.get() else {
        return read();
    };
    if left == 0 {
        return Err(ImportError::ImportDrawsTooMuch);
    }
    let result = read()?;
    let after = left.checked_sub(segments(paths(&result)));
    LEFT.set(Some(after.unwrap_or(0)));
    match after {
        Some(_) => Ok(result),
        None => Err(ImportError::ImportDrawsTooMuch),
    }
}

/// `read` of the PDF `bytes`, the one that is open if it is the same.
fn with_pdf<T>(
    bytes: &Arc<[u8]>,
    read: impl FnOnce(&mut OpenPdf) -> Result<T, ImportError>,
) -> Result<T, ImportError> {
    let open = OPEN_PDF.with(|o| o.borrow_mut().as_mut().and_then(Option::take));
    // Another one is closed before the next is opened.
    let mut pdf = match open.filter(|p| same(p.bytes(), bytes)) {
        Some(pdf) => pdf,
        None => {
            #[cfg(test)]
            tests::OPENED.with(|n| n.set(n.get() + 1));
            OpenPdf::new(Arc::clone(bytes))?
        }
    };
    let result = read(&mut pdf);
    OPEN_PDF.with(|o| {
        if let Some(open) = o.borrow_mut().as_mut() {
            *open = Some(pdf);
        }
    });
    result
}

/// Runs `f` with every slow step recorded; returns its result and the
/// memo.
pub(crate) fn record<T>(f: impl FnOnce() -> T) -> (T, Memo) {
    run(Mode::Record, Memo::default(), f)
}

/// Runs `f` with the slow steps taken from `memo`; returns its result
/// and whether a step was missing (the result must then be dropped).
pub(crate) fn replay<T>(memo: Memo, f: impl FnOnce() -> T) -> (T, bool) {
    let (out, memo) = run(Mode::Replay, memo, f);
    (out, memo.missed)
}

fn run<T>(mode: Mode, memo: Memo, f: impl FnOnce() -> T) -> (T, Memo) {
    struct Reset(Option<(Mode, Memo)>);
    impl Drop for Reset {
        fn drop(&mut self) {
            let previous = self.0.take();
            ACTIVE.with(|a| *a.borrow_mut() = previous);
        }
    }
    let previous = ACTIVE.with(|a| a.borrow_mut().replace((mode, memo)));
    let reset = Reset(previous);
    let out = f();
    let memo = ACTIVE
        .with(|a| a.borrow_mut().take())
        .map(|(_, m)| m)
        .unwrap_or_default();
    drop(reset);
    (out, memo)
}

/// Looks `find` up in the active memo; on a record, computes and stores
/// it; on a miss in a replay, computes it and notes the miss; without a
/// memo, computes it.
fn step<T: Clone>(
    find: impl Fn(&Memo) -> Option<T>,
    compute: impl FnOnce() -> T,
    missing: impl FnOnce() -> T,
    store: impl FnOnce(&mut Memo, T),
) -> T {
    let mode = ACTIVE.with(|a| a.borrow().as_ref().map(|(m, _)| *m));
    if let Some(found) = ACTIVE.with(|a| a.borrow().as_ref().and_then(|(_, m)| find(m))) {
        return found;
    }
    if mode == Some(Mode::Replay) {
        // The replay runs under the session lock: a missing step is never
        // computed there. The caller drops this result and tries again.
        ACTIVE.with(|a| {
            if let Some((_, m)) = a.borrow_mut().as_mut() {
                m.missed = true;
            }
        });
        return missing();
    }
    // The step runs without the memo borrowed.
    let value = compute();
    if mode == Some(Mode::Record) {
        ACTIVE.with(|a| {
            if let Some((_, m)) = a.borrow_mut().as_mut() {
                store(m, value.clone());
            }
        });
    }
    value
}

/// What a missing step gives in a replay: an error, whose result is
/// dropped anyway.
fn missing_import() -> ImportError {
    ImportError::Parse("not recorded".into())
}

fn same(a: &Arc<[u8]>, b: &[u8]) -> bool {
    std::ptr::eq(a.as_ptr(), b.as_ptr()) && a.len() == b.len() || **a == *b
}

/// [`crate::commands::sources::read_capped`].
pub(crate) fn read(path: &Path) -> Result<SourceFile, ReadError> {
    step(
        |m| {
            m.reads
                .iter()
                .find(|(p, _)| p == path)
                .map(|(_, r)| r.clone())
        },
        || crate::commands::sources::read_capped(path),
        || Err(ReadError::NotFound),
        |m, r| m.reads.push((path.to_path_buf(), r)),
    )
}

/// [`crate::commands::sources::sha256_hex`].
pub(crate) fn sha(bytes: &Arc<[u8]>) -> String {
    step(
        |m| {
            m.hashes
                .iter()
                .find(|(b, _)| same(b, bytes))
                .map(|(_, h)| h.clone())
        },
        || crate::commands::sources::sha256_hex(bytes),
        String::new,
        |m, h| m.hashes.push((Arc::clone(bytes), h)),
    )
}

/// An SVG import of `bytes` with `fonts`.
pub(crate) fn svg(bytes: &[u8], which: Fonts) -> Result<Svg, ImportError> {
    step(
        |m| {
            m.svgs
                .iter()
                .find(|(b, f, _)| *f == which && same(b, bytes))
                .map(|(_, _, r)| r.clone())
        },
        || {
            let read = || {
                let fonts = match which {
                    Fonts::System => fonts::system_fonts(),
                    Fonts::ForDocument => fonts::fonts_for(bytes),
                };
                flatcraft_import::svg::import_svg(bytes, fonts)
            };
            counted(read, |i| &i.paths).map(|mut i| {
                let paths = Arc::new(std::mem::take(&mut i.paths));
                (Arc::new(i), paths)
            })
        },
        || Err(missing_import()),
        |m, r| m.svgs.push((Arc::from(bytes), which, r)),
    )
}

/// The page `page` (from 0) of the PDF `bytes`, in the size of its unit if
/// `real_size` ([`flatcraft_import::pdf::page_svg`]), else as objects saved
/// before the unit counted have it
/// ([`flatcraft_import::pdf::page_svg_without_unit`]). Its text arrives as
/// outlines, so it needs no fonts.
pub(crate) fn pdf(
    bytes: &Arc<[u8]>,
    page: u32,
    real_size: bool,
) -> Result<Arc<PdfRead>, ImportError> {
    step(
        |m| {
            m.pdfs
                .iter()
                .find(|(b, p, r, _)| *p == page && *r == real_size && same(b, bytes))
                .map(|(_, _, _, r)| r.clone())
        },
        || {
            let read = || {
                #[cfg(test)]
                tests::CONVERTED.with(|n| n.set(n.get() + 1));
                let number = page as usize;
                let page = with_pdf(bytes, |pdf| match real_size {
                    true => pdf.page_svg(number),
                    false => pdf.page_svg_without_unit(number),
                })?;
                let svg = page.svg.as_bytes();
                let import = flatcraft_import::svg::import_svg(svg, fonts::fonts_for(svg))?;
                Ok((page.user_unit, page.without_drawing, import))
            };
            let (user_unit, without_drawing, mut import) = counted(read, |(.., i)| &i.paths)?;
            let paths = Arc::new(std::mem::take(&mut import.paths));
            Ok(Arc::new(PdfRead {
                user_unit,
                without_drawing,
                import: (Arc::new(import), paths),
            }))
        },
        || Err(missing_import()),
        |m, r| m.pdfs.push((Arc::clone(bytes), page, real_size, r)),
    )
}

/// How many points a unit of each page of the PDF `bytes` is
/// ([`OpenPdf::units`]), so also how many pages it has.
pub(crate) fn pdf_units(bytes: &Arc<[u8]>) -> Result<Arc<[f64]>, ImportError> {
    step(
        |m| {
            m.units
                .iter()
                .find(|(b, _)| same(b, bytes))
                .map(|(_, r)| r.clone())
        },
        || with_pdf(bytes, |pdf| Ok(Arc::from(pdf.units()))),
        || Err(missing_import()),
        |m, r| m.units.push((Arc::clone(bytes), r)),
    )
}

/// The DXF drawing `bytes` in its true size: in the unit it names, else in
/// `unit`. Without either it is `ImportError::DxfWithoutUnit`, unless
/// nothing is drawn, so that no unit matters. What is left out of it is in
/// the warnings of the import.
pub(crate) fn dxf(
    bytes: &Arc<[u8]>,
    unit: Option<LengthUnit>,
) -> Result<Arc<DxfRead>, ImportError> {
    step(
        |m| {
            m.dxfs
                .iter()
                .find(|(b, u, _)| *u == unit && same(b, bytes))
                .map(|(_, _, r)| r.clone())
        },
        || {
            let read = || {
                let drawing = flatcraft_import::dxf::read(bytes)?;
                let nothing = (drawing.size == [0.0; 2]).then_some(1.0);
                let mm = drawing.unit.or(unit.map(LengthUnit::mm)).or(nothing);
                let mm = mm.ok_or(ImportError::DxfWithoutUnit { size: drawing.size })?;
                let svg = drawing.svg(mm)?;
                let svg = svg.as_bytes();
                let import = flatcraft_import::svg::import_svg(svg, fonts::fonts_for(svg))?;
                let mut import = flatcraft_import::dxf::join_ends(import);
                let left_out = drawing.left_out.iter();
                import
                    .warnings
                    .extend(left_out.map(|&(what, count)| ImportWarning::LeftOut { what, count }));
                Ok((drawing.unit, import))
            };
            let (unit, mut import) = counted(read, |(_, i)| &i.paths)?;
            let paths = Arc::new(std::mem::take(&mut import.paths));
            Ok(Arc::new(DxfRead {
                unit,
                import: (Arc::new(import), paths),
            }))
        },
        || Err(missing_import()),
        |m, r| m.dxfs.push((Arc::clone(bytes), unit, r)),
    )
}

/// Millimetres in the unit the DXF drawing `bytes` names, if it names one.
pub(crate) fn dxf_unit(bytes: &Arc<[u8]>) -> Result<Option<f64>, ImportError> {
    step(
        |m| {
            m.dxf_units
                .iter()
                .find(|(b, _)| same(b, bytes))
                .map(|(_, r)| r.clone())
        },
        || flatcraft_import::dxf::read(bytes).map(|d| d.unit),
        || Err(missing_import()),
        |m, r| m.dxf_units.push((Arc::clone(bytes), r)),
    )
}

/// A pasted picture `bytes` as the PNG FlatCraft stores, and its dpi
/// ([`flatcraft_import::raster::pasted_png`]). The PNG is the same `Arc`
/// on every replay, so the trace of it is found again.
pub(crate) fn pasted_png(bytes: &[u8]) -> Result<Png, ImportError> {
    step(
        |m| {
            m.pngs
                .iter()
                .find(|(b, _)| same(b, bytes))
                .map(|(_, r)| r.clone())
        },
        || {
            flatcraft_import::raster::pasted_png(bytes)
                .map(|(png, dpi)| Arc::new((Arc::from(png), dpi)))
        },
        || Err(missing_import()),
        |m, r| m.pngs.push((Arc::from(bytes), r)),
    )
}

/// A trace of `bytes` with `settings` for the blade offset `blade_mm`.
pub(crate) fn trace(
    bytes: &[u8],
    settings: &TraceSettings,
    blade_mm: f64,
) -> Result<Traced, ImportError> {
    let blade = blade_mm.to_bits();
    step(
        |m| {
            m.traces
                .iter()
                .find(|(b, s, d, _)| *d == blade && s == settings && same(b, bytes))
                .map(|(_, _, _, r)| r.clone())
        },
        || {
            let read = || flatcraft_import::trace::trace(bytes, settings, blade_mm);
            counted(read, |t| &t.paths).map(|mut t| {
                let paths = Arc::new(std::mem::take(&mut t.paths));
                (Arc::new(t), paths)
            })
        },
        || Err(missing_import()),
        |m, r| {
            m.traces
                .push((Arc::from(bytes), settings.clone(), blade, r))
        },
    )
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    thread_local! {
        /// How many PDFs were opened on this thread.
        pub(crate) static OPENED: Cell<usize> = const { Cell::new(0) };
        /// How many pages were converted on this thread.
        pub(crate) static CONVERTED: Cell<usize> = const { Cell::new(0) };
    }

    /// Two pages of one file, and two size rules of one page, are recorded
    /// and replayed apart.
    #[test]
    fn a_pdf_is_found_by_its_page_and_its_size_rule() {
        let bytes = flatcraft_import::pdf::testing::pages_pdf(
            &[
                ("/MediaBox [0 0 200 200] /UserUnit 2", b"20 20 50 30 re S"),
                ("/MediaBox [0 0 200 200]", b"20 20 80 30 re S"),
            ],
            &[],
        );
        let bytes: Arc<[u8]> = bytes.into();
        let asked = [(0, false), (1, false), (0, true)];
        let read = || {
            asked.map(|(page, real)| {
                let read = pdf(&bytes, page, real).expect("reads");
                let size = read.import.0.page_frame_mm.size();
                (read.import.1.clone(), size.width)
            })
        };
        let (recorded, memo) = record(read);
        let (replayed, missed) = replay(memo, read);
        assert!(!missed);
        assert_eq!(recorded, replayed);
        let [a, b, c] = recorded;
        assert!(a != b && a != c && b != c);
        assert!(Arc::ptr_eq(&a.0, &replayed[0].0));
        // A page that was not recorded is missed, not taken from another.
        let ((), memo) = record(|| drop(pdf(&bytes, 0, false)));
        assert!(replay(memo, || pdf(&bytes, 1, false).is_err()).1);
    }

    /// The pages of one file are read from one open file, and it is closed
    /// at the end. A replay opens nothing.
    #[test]
    fn many_pages_open_the_file_once() {
        let page: (&str, &[u8]) = ("/MediaBox [0 0 90 90]", b"20 20 50 30 re S");
        let bytes: Arc<[u8]> = flatcraft_import::pdf::testing::pages_pdf(&[page; 5], &[]).into();
        let opened = || OPENED.with(|n| n.replace(0));
        let read = || {
            let pages = pdf_units(&bytes).expect("opens").len();
            for page in 0..pages as u32 {
                pdf(&bytes, page, true).expect("reads");
            }
        };
        opened();
        let ((), memo) = record(|| keep_pdf_open(read));
        assert_eq!(opened(), 1);
        assert!(OPEN_PDF.with(|o| o.borrow().is_none()));
        // It can be closed before the end.
        keep_pdf_open(|| {
            pdf(&bytes, 0, true).expect("reads");
            assert!(OPEN_PDF.with(|o| matches!(*o.borrow(), Some(Some(_)))));
            close_pdf();
            assert!(OPEN_PDF.with(|o| matches!(*o.borrow(), Some(None))));
        });
        assert_eq!(opened(), 1);
        assert!(!replay(memo, || keep_pdf_open(read)).1);
        assert_eq!(opened(), 0);
    }

    /// The paths of a drawing and of a picture are kept once.
    #[test]
    fn a_memo_keeps_the_paths_once() {
        let drawing = br#"<svg xmlns="http://www.w3.org/2000/svg" width="20mm" height="20mm"><path d="M 1 1H9V9" stroke="black"/></svg>"#;
        let ((_, paths), memo) = record(|| svg(drawing, Fonts::System).unwrap());
        assert_eq!(memo.segments(), segments(&paths));
        assert!(!paths.is_empty());
        let mut picture = std::io::Cursor::new(Vec::new());
        image::RgbImage::from_fn(200, 200, |x, y| {
            image::Rgb(
                [if (50..150).contains(&x.max(y)) {
                    0
                } else {
                    255
                }; 3],
            )
        })
        .write_to(&mut picture, image::ImageFormat::Png)
        .unwrap();
        let settings = TraceSettings::default();
        let ((_, paths), memo) = record(|| trace(picture.get_ref(), &settings, 0.25).unwrap());
        assert_eq!(memo.segments(), segments(&paths));
        assert!(!paths.is_empty());
    }

    /// Every path takes memory of its own beside its lines, so many short
    /// ones count more than one long one.
    #[test]
    fn every_path_counts_beside_its_lines() {
        let of = |n: usize| {
            let paths = r#"<path d="M 1 1H9"/>"#.repeat(n);
            let svg = format!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" width="20mm" height="20mm" stroke="black" fill="none">{paths}</svg>"#
            );
            segments(&super::svg(svg.as_bytes(), Fonts::System).unwrap().1)
        };
        assert_eq!(of(1), 2 + 7);
        assert_eq!(of(3), 3 * of(1));
    }

    /// A DXF is recorded for its bytes and the unit given for it, its paths
    /// are kept once, and they count against the limit of an import.
    #[test]
    fn a_dxf_is_found_by_its_unit_and_counted() {
        let drawing =
            "0\nSECTION\n2\nENTITIES\n0\nLINE\n10\n0\n20\n0\n11\n4\n21\n3\n0\nENDSEC\n0\nEOF\n";
        let bytes: Arc<[u8]> = drawing.as_bytes().into();
        let units = [Some(LengthUnit::Mm), Some(LengthUnit::In), None];
        let read = || {
            let read = units.map(|unit| dxf(&bytes, unit).map(|r| r.import.1.clone()));
            (read, dxf_unit(&bytes).unwrap())
        };
        let ((recorded, unit), memo) = record(read);
        assert_eq!(unit, None);
        let [Ok(mm), Ok(inch), Err(ImportError::DxfWithoutUnit { size })] = recorded else {
            panic!("{recorded:?}");
        };
        assert_eq!(size, [4.0, 3.0]);
        assert_ne!(mm, inch);
        let one = segments(&mm);
        assert!(one > 0);
        assert_eq!(memo.segments(), 2 * one);
        let ((replayed, _), missed) = replay(memo, read);
        assert!(!missed);
        assert!(Arc::ptr_eq(&mm, replayed[0].as_ref().unwrap()));
        // What was not recorded is missed, not read.
        let ((), memo) = record(|| drop(dxf(&bytes, units[0])));
        assert!(replay(memo, || dxf(&bytes, units[1]).is_err()).1);

        within_segments(one + one / 2, || {
            assert!(dxf(&bytes, units[0]).is_ok());
            let second = dxf(&bytes, units[0]);
            assert!(matches!(second, Err(ImportError::ImportDrawsTooMuch)));
        });
    }
}
