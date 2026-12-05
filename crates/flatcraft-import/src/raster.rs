//! Decoding raster images with hard limits.

use std::io::Cursor;

use image::{DynamicImage, GrayImage, ImageDecoder, ImageError, ImageFormat, ImageReader, Limits};

use crate::ImportError;
use crate::dpi::{PNG_SIGNATURE, read_dpi, with_png_dpi};
use crate::svg::MAX_INPUT_BYTES;
use crate::trace::{MIN_PLAUSIBLE_DPI, PASTE_DPI};

/// Largest accepted width or height in pixels.
pub const MAX_DIMENSION: u32 = 16384;
/// Largest memory the decoder may allocate.
pub const MAX_ALLOC_BYTES: u64 = 512 * 1024 * 1024;

/// Decodes PNG, JPEG, WebP, GIF (first frame) or TIFF to grey. Transparent
/// pixels count as white paper. The format is guessed from the content.
/// Images over 16384 px per side, or needing more than 512 MB, give
/// `ImportError::ImageTooLarge`; the size is checked from the header before
/// any pixel data is allocated.
pub fn decode(bytes: &[u8]) -> Result<GrayImage, ImportError> {
    let (decoder, w, h) = open(bytes)?;
    let image = DynamicImage::from_decoder(decoder).map_err(|e| map_error(e, w, h))?;
    Ok(to_grey(image))
}

/// A pasted picture as the PNG FlatCraft stores, and its dpi. A PNG with a
/// plausible dpi (at least `trace::MIN_PLAUSIBLE_DPI`) is kept byte for
/// byte. Any other picture is stored as PNG with its dpi written in (a
/// `pHYs` chunk): its own plausible dpi, else `trace::PASTE_DPI`. The size
/// limits of `decode` apply, with the same errors.
pub fn pasted_png(bytes: &[u8]) -> Result<(Vec<u8>, f64), ImportError> {
    let (decoder, w, h) = open(bytes)?;
    let declared = read_dpi(bytes).filter(|&d| d >= MIN_PLAUSIBLE_DPI);
    let dpi = declared.unwrap_or(PASTE_DPI);
    let png = if bytes.starts_with(&PNG_SIGNATURE) {
        if declared.is_some() {
            return Ok((bytes.to_vec(), dpi));
        }
        bytes.to_vec()
    } else {
        let image = DynamicImage::from_decoder(decoder).map_err(|e| map_error(e, w, h))?;
        // PNG has no float samples.
        let image = match image {
            DynamicImage::ImageRgb32F(_) | DynamicImage::ImageRgba32F(_) => {
                DynamicImage::ImageRgba16(image.to_rgba16())
            }
            other => other,
        };
        let mut out = Vec::new();
        image
            .write_to(&mut Cursor::new(&mut out), ImageFormat::Png)
            .map_err(|e| map_error(e, w, h))?;
        out
    };
    let png = with_png_dpi(&png, dpi)
        .ok_or_else(|| ImportError::Parse("the PNG data is broken".into()))?;
    Ok((png, dpi))
}

/// Checks the input size and the header (dimensions and the memory the
/// pixels need) before any pixel is decoded, and returns the decoder with
/// the limits set, and the width and height.
fn open(bytes: &[u8]) -> Result<(Box<dyn ImageDecoder + '_>, u32, u32), ImportError> {
    if bytes.len() > MAX_INPUT_BYTES {
        return Err(ImportError::TooLarge);
    }
    let mut limits = Limits::default();
    limits.max_alloc = Some(MAX_ALLOC_BYTES);

    // Read the header unlimited so a refusal can name the size; the limits are
    // applied before any pixel is decoded.
    let mut reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|e| ImportError::Parse(e.to_string()))?;
    reader.limits(Limits::no_limits());
    let mut decoder = reader.into_decoder().map_err(|e| map_error(e, 0, 0))?;
    let (w, h) = decoder.dimensions();
    if w > MAX_DIMENSION || h > MAX_DIMENSION {
        return Err(ImportError::ImageTooLarge {
            width: w,
            height: h,
        });
    }
    // The decoders do not all check `max_alloc` against the pixel buffer
    // before they allocate it (PNG does not), so check it here.
    if decoder.total_bytes() > MAX_ALLOC_BYTES {
        return Err(ImportError::ImageTooLarge {
            width: w,
            height: h,
        });
    }
    decoder.set_limits(limits).map_err(|e| map_error(e, w, h))?;
    Ok((Box::new(decoder), w, h))
}

fn map_error(e: ImageError, width: u32, height: u32) -> ImportError {
    match e {
        ImageError::Limits(_) => ImportError::ImageTooLarge { width, height },
        other => ImportError::Parse(other.to_string()),
    }
}

/// Grey without an RGBA round trip. Only an image with an alpha channel is
/// composited over white.
fn to_grey(image: DynamicImage) -> GrayImage {
    if !image.has_alpha() {
        return image.into_luma8();
    }
    let la = image.to_luma_alpha8();
    drop(image);
    let (w, h) = la.dimensions();
    let mut grey = GrayImage::new(w, h);
    for (src, dst) in la.pixels().zip(grey.pixels_mut()) {
        let [l, a] = src.0.map(u32::from);
        dst.0[0] = ((l * a + 255 * (255 - a)) / 255) as u8;
    }
    grey
}

#[cfg(test)]
mod tests {
    use super::*;

    const PNG_144: &[u8] = include_bytes!("../tests/fixtures/dot_144dpi.png");
    const PNG_NONE: &[u8] = include_bytes!("../tests/fixtures/dot_no_dpi.png");
    const PNG_5: &[u8] = include_bytes!("../tests/fixtures/dot_5dpi.png");
    const TIF_200: &[u8] = include_bytes!("../tests/fixtures/dot_200dpi.tif");

    #[test]
    fn pasted_png_keeps_a_plausible_png_byte_for_byte() {
        let (png, dpi) = pasted_png(PNG_144).unwrap();
        assert_eq!(png, PNG_144);
        assert!((dpi - 144.0).abs() < 0.05, "{dpi}");
    }

    #[test]
    fn pasted_png_gives_96_without_or_with_a_wrong_dpi() {
        for bytes in [PNG_NONE, PNG_5] {
            let (png, dpi) = pasted_png(bytes).unwrap();
            assert_eq!(dpi, crate::trace::PASTE_DPI);
            assert!((read_dpi(&png).unwrap() - 96.0).abs() < 0.05);
            assert_eq!(decode(&png).unwrap(), decode(bytes).unwrap());
        }
    }

    #[test]
    fn a_tiff_becomes_png_with_its_dpi() {
        let (png, dpi) = pasted_png(TIF_200).unwrap();
        assert!(png.starts_with(b"\x89PNG"));
        assert!((dpi - 200.0).abs() < 1e-9, "{dpi}");
        assert!((read_dpi(&png).unwrap() - 200.0).abs() < 0.05);
        let grey = decode(&png).unwrap();
        assert_eq!(grey.dimensions(), (144, 72));
        assert_eq!(grey, decode(TIF_200).unwrap());
    }

    #[test]
    fn pasted_png_keeps_the_size_limits() {
        assert!(matches!(
            pasted_png(&vec![0; MAX_INPUT_BYTES + 1]),
            Err(ImportError::TooLarge)
        ));
        assert!(matches!(
            pasted_png(b"not a picture"),
            Err(ImportError::Parse(_))
        ));
    }
}
