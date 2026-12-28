//! The slow steps of a command that only depend on their inputs (reading
//! a file, hashing bytes, a PDF read, a pasted picture, an SVG import, a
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

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use flatcraft_core::document::TraceSettings;
use flatcraft_core::geometry::CutPath;
use flatcraft_import::pdf::PdfPage;
use flatcraft_import::svg::SvgImport;
use flatcraft_import::trace::TraceResult;
use flatcraft_import::{ImportError, fonts};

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
pub(crate) type Svg = (Arc<SvgImport>, Arc<Vec<CutPath>>);

/// A trace whose paths are shared.
pub(crate) type Traced = (Arc<TraceResult>, Arc<Vec<CutPath>>);

/// A recorded SVG import: its bytes, fonts and result.
type SvgStep = (Arc<[u8]>, Fonts, Result<Svg, ImportError>);

/// A recorded PDF read: its bytes, the page, whether its unit counts, and
/// that page as SVG.
type PdfStep = (Arc<[u8]>, u32, bool, Result<Arc<PdfPage>, ImportError>);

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
    pngs: Vec<PngStep>,
    traces: Vec<TraceStep>,
    /// A replay needed a step that was not recorded.
    missed: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Record,
    Replay,
}

thread_local! {
    static ACTIVE: RefCell<Option<(Mode, Memo)>> = const { RefCell::new(None) };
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
pub(crate) fn sha(bytes: &[u8]) -> String {
    step(
        |m| {
            m.hashes
                .iter()
                .find(|(b, _)| same(b, bytes))
                .map(|(_, h)| h.clone())
        },
        || crate::commands::sources::sha256_hex(bytes),
        String::new,
        |m, h| m.hashes.push((Arc::from(bytes), h)),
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
            let fonts = match which {
                Fonts::System => fonts::system_fonts(),
                Fonts::ForDocument => fonts::fonts_for(bytes),
            };
            flatcraft_import::svg::import_svg(bytes, fonts).map(|i| {
                let paths = Arc::new(i.paths.clone());
                (Arc::new(i), paths)
            })
        },
        || Err(missing_import()),
        |m, r| m.svgs.push((Arc::from(bytes), which, r)),
    )
}

/// The page `page` (from 0) of the PDF `bytes` as SVG, in the size of its
/// unit if `real_size` ([`flatcraft_import::pdf::page_svg`]), else as
/// objects saved before the unit counted have it
/// ([`flatcraft_import::pdf::page_svg_without_unit`]).
pub(crate) fn pdf(bytes: &[u8], page: u32, real_size: bool) -> Result<Arc<PdfPage>, ImportError> {
    step(
        |m| {
            m.pdfs
                .iter()
                .find(|(b, p, r, _)| *p == page && *r == real_size && same(b, bytes))
                .map(|(_, _, _, r)| r.clone())
        },
        || {
            let convert = if real_size {
                flatcraft_import::pdf::page_svg
            } else {
                flatcraft_import::pdf::page_svg_without_unit
            };
            convert(bytes, page as usize).map(Arc::new)
        },
        || Err(missing_import()),
        |m, r| {
            // The pages of one file share the record's copy of it.
            let known = m.pdfs.iter().find(|(b, ..)| same(b, bytes));
            let bytes = known.map_or_else(|| Arc::from(bytes), |(b, ..)| b.clone());
            m.pdfs.push((bytes, page, real_size, r))
        },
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
            flatcraft_import::trace::trace(bytes, settings, blade_mm).map(|t| {
                let paths = Arc::new(t.paths.clone());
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
mod tests {
    use super::*;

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
        let asked = [(0, false), (1, false), (0, true)];
        let read = || asked.map(|(page, real)| pdf(&bytes, page, real).expect("reads").svg.clone());
        let (recorded, memo) = record(read);
        let (replayed, missed) = replay(memo, read);
        assert!(!missed);
        assert_eq!(recorded, replayed);
        let [a, b, c] = recorded;
        assert!(a != b && a != c && b != c);
        // A page that was not recorded is missed, not taken from another.
        let ((), memo) = record(|| drop(pdf(&bytes, 0, false)));
        assert!(replay(memo, || pdf(&bytes, 1, false).is_err()).1);
    }
}
