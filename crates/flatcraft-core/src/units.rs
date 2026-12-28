//! Unit constants and conversions. The internal unit is millimetres (`f64`).

use serde::{Deserialize, Serialize};

/// The unit a drawing was made in, for a file that does not name one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LengthUnit {
    Mm,
    In,
}

impl LengthUnit {
    /// Millimetres in one of it.
    pub fn mm(self) -> f64 {
        match self {
            LengthUnit::Mm => 1.0,
            LengthUnit::In => MM_PER_INCH,
        }
    }

    /// The one of `mm` millimetres, if there is one.
    pub fn of_mm(mm: f64) -> Option<Self> {
        [LengthUnit::Mm, LengthUnit::In]
            .into_iter()
            .find(|u| u.mm() == mm)
    }
}

/// The size of a drawing made in `unit`, `size` of them wide and high, in
/// both units: "120 x 80 mm (4.72 x 3.15 in)". The one in brackets is
/// rounded for reading, to whole millimetres from 10 on.
pub fn both(size: [f64; 2], unit: LengthUnit) -> String {
    let [w, h] = size.map(|v| rounded(v, 2));
    let other = size.map(|v| v * unit.mm());
    match unit {
        LengthUnit::Mm => {
            let [a, b] = other.map(|mm| rounded(mm / MM_PER_INCH, 2));
            format!("{w} x {h} mm ({a} x {b} in)")
        }
        LengthUnit::In => {
            let [a, b] = other.map(|mm| rounded(mm, if mm < 10.0 { 1 } else { 0 }));
            format!("{w} x {h} in ({a} x {b} mm)")
        }
    }
}

/// `v` with up to `places` decimals, without zeros at its end.
fn rounded(v: f64, places: i32) -> f64 {
    let steps = 10f64.powi(places);
    (v * steps).round() / steps
}

/// Millimetres per inch.
pub const MM_PER_INCH: f64 = 25.4;

/// CSS pixels per inch (SVG user units).
const PX_PER_INCH: f64 = 96.0;

/// Converts SVG pixels (96 per inch) to millimetres.
pub fn px_to_mm(px: f64) -> f64 {
    px * MM_PER_INCH / PX_PER_INCH
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_size_is_shown_in_both_units() {
        use LengthUnit::{In, Mm};
        for (size, unit, text) in [
            ([120.0, 80.0], Mm, "120 x 80 mm (4.72 x 3.15 in)"),
            ([120.0, 80.0], In, "120 x 80 in (3048 x 2032 mm)"),
            ([40.0, 38.0], Mm, "40 x 38 mm (1.57 x 1.5 in)"),
            ([2.5, 2.5], Mm, "2.5 x 2.5 mm (0.1 x 0.1 in)"),
            ([3.2, 2.4], In, "3.2 x 2.4 in (81 x 61 mm)"),
            ([0.1, 9.0], In, "0.1 x 9 in (2.5 x 229 mm)"),
            ([442.67391, 0.0], Mm, "442.67 x 0 mm (17.43 x 0 in)"),
        ] {
            assert_eq!(both(size, unit), text);
        }
    }

    #[test]
    fn a_unit_is_found_by_its_length() {
        assert_eq!(LengthUnit::of_mm(1.0), Some(LengthUnit::Mm));
        assert_eq!(LengthUnit::of_mm(25.4), Some(LengthUnit::In));
        assert_eq!(LengthUnit::of_mm(10.0), None);
    }

    #[test]
    fn px_to_mm_uses_96_dpi() {
        assert!((px_to_mm(96.0) - 25.4).abs() < 1e-12);
    }
}
