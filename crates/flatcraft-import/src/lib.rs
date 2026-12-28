//! FlatCraft import crate.

pub mod dpi;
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
    /// The content of a page of a PDF unpacks to more than
    /// [`pdf::MAX_CONTENT_BYTES`].
    #[error(
        "This page of the PDF is too detailed to read (its drawing unpacks to more than 50 MB). Simplify it in your drawing app, or save only the part you want to cut, then try again."
    )]
    PdfUnpacksTooLarge,
    /// The pictures drawn on a page of a PDF unpack to more than
    /// [`pdf::MAX_PICTURE_BYTES`], each counted as often as it is drawn.
    #[error(
        "The pictures on this page of the PDF are too large all together. FlatCraft cuts only the lines of a PDF, so save it without the pictures and try again."
    )]
    PdfPicturesTooLarge,
    /// A page of a PDF draws its parts (forms, patterns) more often than
    /// [`pdf::MAX_DRAWS`], or its content too often.
    #[error(
        "This page of the PDF repeats its parts far too often to read. Save only the part you want to cut in your drawing app, or save it as SVG, then try again."
    )]
    PdfDrawsTooMuch,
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
            ImportError::TooManySegments => "The pasted data draws more than 5 million lines and curves, far too many to cut. Simplify its paths in the app it comes from, or paste it in parts.".into(),
            ImportError::ImageTooLarge { .. }
            | ImportError::NoSuchPage { .. }
            | ImportError::PdfImageTooLarge
            | ImportError::PdfUnpacksTooLarge
            | ImportError::PdfPicturesTooLarge
            | ImportError::PdfDrawsTooMuch => self.to_string(),
        }
    }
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
}

/// Every error text is a sentence, so it can be shown as it is.
fn parse_text(detail: &str) -> String {
    format!(
        "The file could not be parsed: {}.",
        detail.trim_end().trim_end_matches('.')
    )
}

fn no_such_page_text(page: usize, pages: usize) -> String {
    let s = if pages == 1 { "" } else { "s" };
    let page = page.saturating_add(1);
    format!("The PDF has no page {page}, it has only {pages} page{s}.")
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
            ImportError::PdfUnpacksTooLarge,
            ImportError::PdfPicturesTooLarge,
            ImportError::PdfDrawsTooMuch,
            ImportError::CurveTooLarge,
            ImportError::SvgPictureTooLarge,
            ImportError::TooManySegments,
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
}
