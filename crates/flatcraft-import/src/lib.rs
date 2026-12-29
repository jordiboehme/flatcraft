//! FlatCraft import crate.

pub mod dpi;
pub mod dxf;
pub mod fonts;
pub mod pdf;
pub mod raster;
pub mod svg;
pub mod text;
pub mod trace;

/// Errors from importing a file.
#[derive(Debug, Clone, thiserror::Error)]
pub enum ImportError {
    #[error("{}", parse_text(.0))]
    Parse(String),
    /// A DXF drawing that does not name its unit, and nobody said which it
    /// is. `size` is its width and height in that unit.
    #[error("{}", no_unit_text(*size))]
    DxfWithoutUnit { size: [f64; 2] },
    /// A DXF drawing wider or higher than [`dxf::MAX_SIZE_MM`], with its
    /// size in mm.
    #[error("{}", drawing_too_large_text(*size_mm))]
    DxfTooLarge { size_mm: [f64; 2] },
    #[error("The file is larger than 50 MB.")]
    TooLarge,
    /// A compressed file (.svgz) that is small itself but unpacks to more.
    #[error("The file unpacks to more than 50 MB.")]
    UnpacksTooLarge,
    #[error("{}", image_too_large_text(*width, *height))]
    ImageTooLarge { width: u32, height: u32 },
    /// A page past the last one of a PDF. `page` counts from 0, the text
    /// from 1.
    #[error("{}", no_such_page_text(*page, *pages))]
    NoSuchPage { page: usize, pages: usize },
    /// A picture in a PDF that unpacks to more than
    /// [`pdf::MAX_IMAGE_BYTES`].
    #[error(
        "A picture in this PDF is too large to read (more than 512 MB unpacked). FlatCraft cuts only the lines of a PDF, so save it without the pictures and try again."
    )]
    PdfImageTooLarge,
    /// More pages than [`pdf::sheets`] lists and one import takes.
    #[error(
        "FlatCraft imports up to {} pages of a file at once. Pick fewer pages.",
        pdf::MAX_LISTED_PAGES
    )]
    TooManyPages { pages: usize },
    /// The content of a page of a PDF unpacks to more than
    /// [`pdf::MAX_CONTENT_BYTES`]. `page` counts from 0 here and in the
    /// next two, the texts from 1.
    #[error(
        "{} is too detailed to read (its drawing unpacks to more than 50 MB). Simplify it in your drawing app, or save only the part you want to cut, then try again.",
        page_text(*page, "The", "Page")
    )]
    PdfUnpacksTooLarge { page: usize },
    /// The pictures drawn on a page of a PDF unpack to more than
    /// [`pdf::MAX_PICTURE_BYTES`], each counted as often as it is drawn.
    #[error(
        "The pictures on {} are too large all together. FlatCraft cuts only the lines of a PDF, so save it without the pictures and try again.",
        page_text(*page, "the", "page")
    )]
    PdfPicturesTooLarge { page: usize },
    /// A page of a PDF draws its parts (forms, patterns) more often than
    /// [`pdf::MAX_DRAWS`], or its content too often.
    #[error(
        "{} repeats its parts far too often to read. Save only the part you want to cut in your drawing app, or save it as SVG, then try again.",
        page_text(*page, "The", "Page")
    )]
    PdfDrawsTooMuch { page: usize },
    /// The gradients on a page of a PDF that SVG does not know become
    /// pictures: one takes more than [`pdf::MAX_IMAGE_BYTES`], or all of
    /// them more than [`pdf::MAX_PICTURE_BYTES`].
    #[error(
        "The gradients on {} are too large to read. Fill those shapes with one plain colour in your drawing app, then save the PDF and try again.",
        page_text(*page, "the", "page")
    )]
    PdfGradientsTooLarge { page: usize },
    /// A page of a PDF passes [`pdf::MAX_DRAWS`], and most of that are
    /// letters.
    #[error(
        "{} has far too many letters to read. Delete the text you do not want to cut in your drawing app, or save only the part you want to cut, then try again.",
        page_text(*page, "The", "Page")
    )]
    PdfTooManyLetters { page: usize },
    /// An arc, circle or rounded corner that would become more than
    /// [`svg::MAX_ARC_CURVES`] curves.
    #[error(
        "The file has a curve with a radius far too large to draw. Fix or delete that shape in your drawing app, then import the file again."
    )]
    CurveTooLarge,
    /// An SVG picture inside an SVG that breaks one of these limits. The
    /// person sees no such shape in the drawing, only the picture.
    #[error(
        "A picture in the file is too large or too detailed to read. FlatCraft cuts only lines, so delete the picture in your drawing app, then import the file again."
    )]
    SvgPictureTooLarge,
    /// More than [`svg::MAX_SEGMENTS`] lines and curves.
    #[error(
        "The file draws more than 5 million lines and curves, far too many to cut. Simplify its paths in your drawing app, or import it in parts."
    )]
    TooManySegments,
    /// A DXF drawing whose SVG would be larger than an SVG may be, though it
    /// has fewer lines than [`svg::MAX_SEGMENTS`].
    #[error(
        "The file draws too many lines to read (more than 50 MB of them, with every placed block). Simplify it in your drawing app, or import it in parts."
    )]
    DxfTooDetailed,
    /// More than [`svg::MAX_IMPORT_SEGMENTS`] lines and curves in all files
    /// and pages of one import.
    #[error(
        "This import draws far too many lines and curves at once. Import fewer pages or fewer files at a time."
    )]
    ImportDrawsTooMuch,
}

impl ImportError {
    /// The error as a sentence about pasted data: the texts that name a
    /// file say "The pasted data" instead.
    pub fn pasted_text(&self) -> String {
        match self {
            ImportError::Parse(detail) => format!(
                "The pasted data could not be read: {}.",
                detail.trim_end().trim_end_matches('.')
            ),
            ImportError::TooLarge => "The pasted data is larger than 50 MB.".into(),
            ImportError::UnpacksTooLarge => "The pasted data unpacks to more than 50 MB.".into(),
            ImportError::CurveTooLarge => "The pasted data has a curve with a radius far too large to draw. Fix or delete that shape in the app it comes from, then copy it again.".into(),
            ImportError::SvgPictureTooLarge => "A picture in the pasted data is too large or too detailed to read. FlatCraft cuts only lines, so copy the drawing without the picture.".into(),
            ImportError::TooManySegments | ImportError::ImportDrawsTooMuch => "The pasted data draws more than 5 million lines and curves, far too many to cut. Simplify its paths in the app it comes from, or paste it in parts.".into(),
            ImportError::DxfTooDetailed => "The pasted data draws too many lines to read (more than 50 MB of them, with every placed block). Simplify it in the app it comes from, or paste it in parts.".into(),
            ImportError::TooManyPages { .. } => "The pasted data has too many pages.".into(),
            ImportError::ImageTooLarge { .. }
            | ImportError::NoSuchPage { .. }
            | ImportError::DxfWithoutUnit { .. }
            | ImportError::DxfTooLarge { .. }
            | ImportError::PdfImageTooLarge
            | ImportError::PdfUnpacksTooLarge { .. }
            | ImportError::PdfPicturesTooLarge { .. }
            | ImportError::PdfDrawsTooMuch { .. }
            | ImportError::PdfGradientsTooLarge { .. }
            | ImportError::PdfTooManyLetters { .. } => self.to_string(),
        }
    }
}

/// The stack of an import, in bytes. The readers follow the parts of a file
/// by recursion, and the depth they allow needs more than the 2 MB a thread
/// has. A stack that overflows ends the app. Only what is used takes memory.
const STACK_BYTES: usize = 256 * 1024 * 1024;

/// What an import says when its reader panicked, a bug in it or in a
/// library. It never ends the caller: other files and pages go on.
pub const BROKE_OFF: &str = "reading it broke off, which is a mistake in FlatCraft";

/// Runs `read` in a thread of its own with [`STACK_BYTES`]. A panic in it is
/// an error with [`BROKE_OFF`].
pub(crate) fn on_a_large_stack<T: Send>(
    name: &str,
    read: impl FnOnce() -> Result<T, ImportError> + Send,
) -> Result<T, ImportError> {
    std::thread::scope(|s| {
        std::thread::Builder::new()
            .name(name.into())
            .stack_size(STACK_BYTES)
            .spawn_scoped(s, read)
            .map_err(|e| ImportError::Parse(format!("there is no room to read it ({e})")))?
            .join()
            .unwrap_or_else(|_| Err(ImportError::Parse(BROKE_OFF.into())))
    })
}

/// Something the importer could not honour. The import still succeeds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImportWarning {
    ClipOrMaskIgnored {
        count: usize,
    },
    ImagesSkipped {
        count: usize,
    },
    NoPaths,
    /// Dashed strokes whose pattern cannot be cut (a zero or a length
    /// below 0.1 mm, or too many lengths); they are cut as whole lines.
    DashesUnusable {
        count: usize,
    },
    /// Text whose font is not installed: it is not drawn, so not cut.
    TextSkipped,
    /// Parts of a DXF drawing that are not cut
    /// ([`dxf::Drawing::left_out`]).
    LeftOut {
        what: dxf::LeftOut,
        count: usize,
    },
}

/// Every error text is a sentence, so it can be shown as it is.
fn parse_text(detail: &str) -> String {
    format!(
        "The file could not be parsed: {}.",
        detail.trim_end().trim_end_matches('.')
    )
}

fn no_unit_text(size: [f64; 2]) -> String {
    use flatcraft_core::units::{LengthUnit, both};
    format!(
        "The file does not say whether it is drawn in mm or inches: it is {} or {}.",
        both(size, LengthUnit::Mm),
        both(size, LengthUnit::In)
    )
}

fn drawing_too_large_text(size_mm: [f64; 2]) -> String {
    // In metres, rounded up: "100 m" would not be over the limit.
    let [wide, high] = size_mm.map(|mm| (mm / 100.0).ceil() / 10.0);
    let max = dxf::MAX_SIZE_MM / 1000.0;
    format!(
        "The drawing is too large to import ({wide} x {high} m, at most {max} m per side). Check its size in the app you made it with, then try again."
    )
}

fn no_such_page_text(page: usize, pages: usize) -> String {
    let s = if pages == 1 { "" } else { "s" };
    let page = page.saturating_add(1);
    format!("The PDF has no page {page}, it has only {pages} page{s}.")
}

/// "The first page of this PDF" or "Page 3 of this PDF", with the first
/// words given as they are written there.
fn page_text(page: usize, the: &str, page_word: &str) -> String {
    match page {
        0 => format!("{the} first page of this PDF"),
        _ => format!("{page_word} {} of this PDF", page.saturating_add(1)),
    }
}

fn image_too_large_text(width: u32, height: u32) -> String {
    let max = raster::MAX_DIMENSION;
    if width == 0 && height == 0 {
        format!("The image is too large to import (at most {max} pixels per side).")
    } else {
        format!(
            "The image is too large to import ({width} x {height} pixels, at most {max} per side)."
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every import error is a sentence that starts with a capital, so
    /// the engine and the GUI can show any of them as they are.
    #[test]
    fn error_texts_are_sentences() {
        let texts = [
            ImportError::Parse("bad tag".into()).to_string(),
            ImportError::TooLarge.to_string(),
            ImportError::UnpacksTooLarge.to_string(),
            ImportError::ImageTooLarge {
                width: 0,
                height: 0,
            }
            .to_string(),
            ImportError::ImageTooLarge {
                width: 20000,
                height: 10,
            }
            .to_string(),
            ImportError::CurveTooLarge.to_string(),
            ImportError::SvgPictureTooLarge.to_string(),
            ImportError::TooManySegments.to_string(),
        ];
        assert_eq!(texts[0], "The file could not be parsed: bad tag.");
        assert_eq!(texts[1], "The file is larger than 50 MB.");
        assert_eq!(texts[2], "The file unpacks to more than 50 MB.");
        for t in &texts {
            assert!(t.starts_with(char::is_uppercase) && t.ends_with('.'), "{t}");
        }
    }

    #[test]
    fn a_drawing_without_a_unit_says_both_sizes() {
        let e = ImportError::DxfWithoutUnit {
            size: [120.0, 80.0],
        };
        assert_eq!(
            e.to_string(),
            "The file does not say whether it is drawn in mm or inches: it is 120 x 80 mm (4.72 x 3.15 in) or 120 x 80 in (3048 x 2032 mm)."
        );
    }

    /// Pasted data was never a file, so its texts never say "file".
    #[test]
    fn pasted_texts_name_no_file() {
        let errors = [
            ImportError::Parse("bad tag".into()),
            ImportError::TooLarge,
            ImportError::UnpacksTooLarge,
            ImportError::ImageTooLarge {
                width: 20000,
                height: 10,
            },
            ImportError::NoSuchPage { page: 1, pages: 1 },
            ImportError::PdfImageTooLarge,
            ImportError::TooManyPages { pages: 2001 },
            ImportError::PdfUnpacksTooLarge { page: 0 },
            ImportError::PdfPicturesTooLarge { page: 0 },
            ImportError::PdfDrawsTooMuch { page: 1 },
            ImportError::PdfGradientsTooLarge { page: 0 },
            ImportError::PdfTooManyLetters { page: 1 },
            ImportError::CurveTooLarge,
            ImportError::SvgPictureTooLarge,
            ImportError::TooManySegments,
            ImportError::DxfTooDetailed,
            ImportError::ImportDrawsTooMuch,
        ];
        assert_eq!(
            errors[0].pasted_text(),
            "The pasted data could not be read: bad tag."
        );
        assert_eq!(
            errors[1].pasted_text(),
            "The pasted data is larger than 50 MB."
        );
        for e in &errors {
            let t = e.pasted_text();
            assert!(!t.to_lowercase().contains("file"), "{t}");
            assert!(t.starts_with(char::is_uppercase) && t.ends_with('.'), "{t}");
            assert!(!t.contains('\u{2014}'), "{t}");
        }
    }

    /// The limits of a PDF count for one page, so the texts name it.
    #[test]
    fn the_limit_texts_name_the_page() {
        type Limit = fn(usize) -> ImportError;
        let limits: [(Limit, &str, &str); 5] = [
            (
                |page| ImportError::PdfGradientsTooLarge { page },
                "The gradients on the first page of this PDF are too large to read. Fill those shapes with one plain colour in your drawing app, then save the PDF and try again.",
                "The gradients on page 3 of this PDF are too large to read.",
            ),
            (
                |page| ImportError::PdfTooManyLetters { page },
                "The first page of this PDF has far too many letters to read. Delete the text you do not want to cut in your drawing app, or save only the part you want to cut, then try again.",
                "Page 3 of this PDF has far too many letters to read.",
            ),
            (
                |page| ImportError::PdfUnpacksTooLarge { page },
                "The first page of this PDF is too detailed to read (its drawing unpacks to more than 50 MB). Simplify it in your drawing app, or save only the part you want to cut, then try again.",
                "Page 3 of this PDF is too detailed to read (its drawing",
            ),
            (
                |page| ImportError::PdfPicturesTooLarge { page },
                "The pictures on the first page of this PDF are too large all together. FlatCraft cuts only the lines of a PDF, so save it without the pictures and try again.",
                "The pictures on page 3 of this PDF are too large all together.",
            ),
            (
                |page| ImportError::PdfDrawsTooMuch { page },
                "The first page of this PDF repeats its parts far too often to read. Save only the part you want to cut in your drawing app, or save it as SVG, then try again.",
                "Page 3 of this PDF repeats its parts far too often to read.",
            ),
        ];
        for (limit, first, third) in limits {
            assert_eq!(limit(0).to_string(), first);
            assert!(limit(2).to_string().starts_with(third), "{}", limit(2));
        }
    }
}
