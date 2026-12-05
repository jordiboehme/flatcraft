//! Reads the print resolution a raster file declares.

pub(crate) const PNG_SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];

/// Dots per inch from the PNG `pHYs` chunk (unit metre), the JPEG JFIF APP0
/// density (unit 1 = dpi, 2 = dpcm) or the TIFF XResolution (ResolutionUnit
/// 2 = inch, the default, or 3 = cm). Everything else gives `None`, as do
/// zero densities and unit-less (aspect ratio only) values.
pub fn read_dpi(bytes: &[u8]) -> Option<f64> {
    let dpi = if bytes.starts_with(&PNG_SIGNATURE) {
        png_dpi(bytes)?
    } else if bytes.starts_with(&[0xff, 0xd8]) {
        jpeg_dpi(bytes)?
    } else if bytes.starts_with(b"II*\0") || bytes.starts_with(b"MM\0*") {
        tiff_dpi(bytes)?
    } else {
        return None;
    };
    (dpi.is_finite() && dpi > 0.0).then_some(dpi)
}

fn be32(b: &[u8]) -> u32 {
    u32::from_be_bytes([b[0], b[1], b[2], b[3]])
}

fn png_dpi(bytes: &[u8]) -> Option<f64> {
    let mut pos = 8;
    while pos + 8 <= bytes.len() {
        let len = be32(&bytes[pos..]) as usize;
        let kind = &bytes[pos + 4..pos + 8];
        let data = bytes.get(pos + 8..pos.checked_add(8)?.checked_add(len)?)?;
        match kind {
            b"pHYs" if len == 9 => {
                // Pixels per unit along x; the unit is the metre when 1.
                return (data[8] == 1).then(|| f64::from(be32(data)) * 0.0254);
            }
            // The chunk must come before the pixel data.
            b"IDAT" | b"IEND" => return None,
            _ => {}
        }
        pos += 12 + len;
    }
    None
}

/// XResolution (tag 282, RATIONAL) of the first directory, in the unit of
/// ResolutionUnit (tag 296): 2 = inch (also when missing), 3 = cm, 1 = none.
fn tiff_dpi(bytes: &[u8]) -> Option<f64> {
    let little = bytes[0] == b'I';
    let u16_at = |pos: usize| -> Option<u16> {
        let b: [u8; 2] = bytes.get(pos..pos.checked_add(2)?)?.try_into().ok()?;
        Some(if little {
            u16::from_le_bytes(b)
        } else {
            u16::from_be_bytes(b)
        })
    };
    let u32_at = |pos: usize| -> Option<u32> {
        let b: [u8; 4] = bytes.get(pos..pos.checked_add(4)?)?.try_into().ok()?;
        Some(if little {
            u32::from_le_bytes(b)
        } else {
            u32::from_be_bytes(b)
        })
    };
    let ifd = u32_at(4)? as usize;
    let count = usize::from(u16_at(ifd)?);
    let mut resolution = None;
    let mut unit = 2;
    for i in 0..count {
        let entry = ifd.checked_add(2 + 12 * i)?;
        match u16_at(entry)? {
            // RATIONAL (type 5): two LONGs at the offset in the entry.
            282 if u16_at(entry + 2)? == 5 => {
                let at = u32_at(entry + 8)? as usize;
                let (n, d) = (u32_at(at)?, u32_at(at.checked_add(4)?)?);
                if d == 0 {
                    return None;
                }
                resolution = Some(f64::from(n) / f64::from(d));
            }
            // SHORT (type 3): the value is held in the entry.
            296 if u16_at(entry + 2)? == 3 => unit = u16_at(entry + 8)?,
            _ => {}
        }
    }
    match unit {
        2 => resolution,
        3 => resolution.map(|r| r * 2.54),
        _ => None,
    }
}

/// The PNG with its resolution set to `dpi`: one `pHYs` chunk with
/// `round(dpi / 0.0254)` pixels per metre in x and y. An existing `pHYs` is
/// replaced where it is; otherwise the chunk goes right before the first
/// `IDAT`. All other chunks are copied as they are; bytes after `IEND` are
/// left out. `None` for bytes that
/// are not a well-formed PNG, or a `dpi` that is not a positive number.
pub fn with_png_dpi(png: &[u8], dpi: f64) -> Option<Vec<u8>> {
    if !png.starts_with(&PNG_SIGNATURE) || !(dpi.is_finite() && dpi > 0.0) {
        return None;
    }
    let ppm = u32::try_from((dpi / 0.0254).round() as u64).ok()?;
    let mut data = [0u8; 9];
    data[..4].copy_from_slice(&ppm.to_be_bytes());
    data[4..8].copy_from_slice(&ppm.to_be_bytes());
    data[8] = 1; // the unit is the metre
    let mut crc = flate2::Crc::new();
    crc.update(b"pHYs");
    crc.update(&data);
    let mut phys = Vec::with_capacity(21);
    phys.extend(9u32.to_be_bytes());
    phys.extend(b"pHYs");
    phys.extend(data);
    phys.extend(crc.sum().to_be_bytes());

    let mut out = Vec::with_capacity(png.len() + phys.len());
    out.extend(PNG_SIGNATURE);
    let mut written = false;
    let mut pos = 8;
    while pos < png.len() {
        let len = be32(png.get(pos..pos.checked_add(4)?)?) as usize;
        let end = pos.checked_add(12)?.checked_add(len)?;
        let chunk = png.get(pos..end)?;
        match &chunk[4..8] {
            b"pHYs" => {
                if !written {
                    out.extend(&phys);
                    written = true;
                }
            }
            kind => {
                if kind == b"IDAT" && !written {
                    out.extend(&phys);
                    written = true;
                }
                out.extend(chunk);
                // Bytes after the end chunk are not part of the PNG.
                if kind == b"IEND" {
                    break;
                }
            }
        }
        pos = end;
    }
    written.then_some(out)
}

fn jpeg_dpi(bytes: &[u8]) -> Option<f64> {
    let mut pos = 2;
    while pos + 4 <= bytes.len() {
        if bytes[pos] != 0xff {
            return None;
        }
        let marker = bytes[pos + 1];
        if marker == 0xff {
            pos += 1; // fill byte
            continue;
        }
        // No length: standalone markers.
        if marker == 0x01 || (0xd0..=0xd8).contains(&marker) {
            pos += 2;
            continue;
        }
        // Start of scan or end of image: no APP0 can follow.
        if marker == 0xda || marker == 0xd9 {
            return None;
        }
        let len = usize::from(u16::from_be_bytes([bytes[pos + 2], bytes[pos + 3]]));
        if len < 2 {
            return None;
        }
        let data = bytes.get(pos + 4..pos + 2 + len)?;
        if marker == 0xe0 && data.len() >= 12 && data.starts_with(b"JFIF\0") {
            // version (2), units (1), Xdensity (2), Ydensity (2)
            let x = f64::from(u16::from_be_bytes([data[8], data[9]]));
            return match data[7] {
                1 => Some(x),
                2 => Some(x * 2.54),
                _ => None,
            };
        }
        pos += 2 + len;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    const TIF_200: &[u8] = include_bytes!("../tests/fixtures/dot_200dpi.tif");
    const PNG_NONE: &[u8] = include_bytes!("../tests/fixtures/dot_no_dpi.png");
    const PNG_144: &[u8] = include_bytes!("../tests/fixtures/dot_144dpi.png");

    /// A little-endian TIFF header and one directory: XResolution `n/d`
    /// and ResolutionUnit `unit`. No pixels; `read_dpi` needs none.
    fn tiff_with(n: u32, d: u32, unit: u16) -> Vec<u8> {
        let mut b = Vec::new();
        b.extend(b"II*\0");
        b.extend(8u32.to_le_bytes());
        b.extend(2u16.to_le_bytes());
        // 282 XResolution, RATIONAL, 1 value at offset 38.
        b.extend(282u16.to_le_bytes());
        b.extend(5u16.to_le_bytes());
        b.extend(1u32.to_le_bytes());
        b.extend(38u32.to_le_bytes());
        // 296 ResolutionUnit, SHORT, 1 value held in the entry.
        b.extend(296u16.to_le_bytes());
        b.extend(3u16.to_le_bytes());
        b.extend(1u32.to_le_bytes());
        b.extend(unit.to_le_bytes());
        b.extend([0, 0]);
        b.extend(0u32.to_le_bytes());
        assert_eq!(b.len(), 38);
        b.extend(n.to_le_bytes());
        b.extend(d.to_le_bytes());
        b
    }

    fn phys_count(png: &[u8]) -> usize {
        let mut pos = 8;
        let mut n = 0;
        while pos + 8 <= png.len() {
            let len = be32(&png[pos..]) as usize;
            if &png[pos + 4..pos + 8] == b"pHYs" {
                n += 1;
            }
            pos += 12 + len;
        }
        n
    }

    #[test]
    fn tiff_resolution_is_read() {
        let dpi = read_dpi(TIF_200).unwrap();
        assert!((dpi - 200.0).abs() < 1e-9, "{dpi}");
        let cm = read_dpi(&tiff_with(80, 1, 3)).unwrap();
        assert!((cm - 203.2).abs() < 1e-9, "{cm}");
        assert_eq!(read_dpi(&tiff_with(80, 1, 1)), None);
        assert_eq!(read_dpi(&tiff_with(80, 0, 2)), None);
    }

    #[test]
    fn with_png_dpi_adds_or_replaces_phys() {
        let added = with_png_dpi(PNG_NONE, 96.0).unwrap();
        assert!((read_dpi(&added).unwrap() - 96.0).abs() < 0.05);
        assert_eq!(phys_count(&added), 1);
        let a = image::load_from_memory(&added).unwrap().into_luma8();
        let b = image::load_from_memory(PNG_NONE).unwrap().into_luma8();
        assert_eq!(a, b);

        let replaced = with_png_dpi(PNG_144, 300.0).unwrap();
        assert!((read_dpi(&replaced).unwrap() - 300.0).abs() < 0.05);
        assert_eq!(phys_count(&replaced), 1);
        let c = image::load_from_memory(&replaced).unwrap().into_luma8();
        assert_eq!(c, b);

        assert_eq!(with_png_dpi(b"not a png", 96.0), None);
    }

    /// Bytes after IEND (some apps append data) are left out, not refused.
    #[test]
    fn with_png_dpi_stops_at_iend() {
        let mut trailing = PNG_NONE.to_vec();
        trailing.extend(b"trailing junk");
        let png = with_png_dpi(&trailing, 96.0).unwrap();
        assert!((read_dpi(&png).unwrap() - 96.0).abs() < 0.05);
        assert!(png.ends_with(b"IEND\xae\x42\x60\x82"));
        let a = image::load_from_memory(&png).unwrap().into_luma8();
        let b = image::load_from_memory(PNG_NONE).unwrap().into_luma8();
        assert_eq!(a, b);
    }
}
