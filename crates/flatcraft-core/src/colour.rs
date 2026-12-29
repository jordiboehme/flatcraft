//! Colours that read on a mat, after the WCAG 2 contrast rule. The canvas
//! and the engine's preview image use the same rule.

use crate::document::{STEP_COLOURS, StepColour};

fn linear(c: u8) -> f64 {
    let c = f64::from(c) / 255.0;
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

/// Relative luminance after WCAG 2.
pub fn luminance(c: [u8; 3]) -> f64 {
    0.2126 * linear(c[0]) + 0.7152 * linear(c[1]) + 0.0722 * linear(c[2])
}

/// WCAG contrast ratio, 1 to 21.
pub fn contrast_ratio(a: [u8; 3], b: [u8; 3]) -> f64 {
    let (la, lb) = (luminance(a), luminance(b));
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}

/// Near-black on light mats, near-white on dark ones.
pub fn contrast_colour(mat: [u8; 3]) -> [u8; 3] {
    const DARK: [u8; 3] = [0x1B, 0x1E, 0x22];
    const LIGHT: [u8; 3] = [0xF4, 0xF5, 0xF7];
    if contrast_ratio(mat, DARK) >= contrast_ratio(mat, LIGHT) {
        DARK
    } else {
        LIGHT
    }
}

/// The mat margin (the part outside the cutting area): the mat colour a
/// little darker on a light mat and a little lighter on a dark one, so the
/// cutting area reads as the part that counts on either.
pub fn margin_colour(mat: [u8; 3]) -> [u8; 3] {
    if luminance(mat) >= 0.18 {
        mat.map(|c| (f64::from(c) * 0.88).round() as u8)
    } else {
        mat.map(|c| (f64::from(c) + (255.0 - f64::from(c)) * 0.14).round() as u8)
    }
}

/// The cut magenta on light mats: `cut-ink` in DESIGN.md.
pub const CUT_DEEP: [u8; 3] = [0xB0, 0x14, 0x5A];
/// The cut magenta on dark mats: `cut-on-mat` in DESIGN.md.
pub const CUT_BRIGHT: [u8; 3] = [0xFF, 0x7A, 0xB0];

/// The colour of cut moves (blade down) on `mat`: the magenta of the cut
/// line in the icon style, a deeper one on light mats and a brighter one on
/// dark ones, whichever reads better. Travel moves use [`contrast_colour`].
pub fn cut_colour(mat: [u8; 3]) -> [u8; 3] {
    if contrast_ratio(mat, CUT_DEEP) >= contrast_ratio(mat, CUT_BRIGHT) {
        CUT_DEEP
    } else {
        CUT_BRIGHT
    }
}

/// The colours of the steps, by [`StepColour`] index: magenta (the cut),
/// blue, green, orange, violet, olive, sky blue, plum and brown. The window
/// draws them on the mat, a File > Export with a layer per step on paper.
pub const STEP_PALETTE: [[u8; 3]; STEP_COLOURS] = [
    CUT_DEEP,
    [0x1E, 0x40, 0xAF],
    [0x2E, 0x7D, 0x32],
    [0xB4, 0x53, 0x09],
    [0x7C, 0x3A, 0xED],
    [0x6B, 0x6B, 0x00],
    [0x03, 0x69, 0xA1],
    [0xA2, 0x1C, 0xAF],
    [0x6B, 0x3A, 0x12],
];

/// The colour of a step's lines on white paper: colour 0, and one there is
/// none of, is the cut colour ([`cut_colour`]), the others are those of
/// [`STEP_PALETTE`].
pub fn step_on_paper(colour: StepColour) -> [u8; 3] {
    match STEP_PALETTE.get(usize::from(colour.0)) {
        Some(c) if colour.0 != 0 => *c,
        _ => cut_colour([0xFF; 3]),
    }
}

/// The candidate sets of the simulated blade tip's colours, as [within
/// the limit, within twice the limit, beyond], in the order they are
/// preferred: deep and bright ones tell their hues apart best, the very
/// dark and very pale ones read on mid-tone mats.
const DEVIATION_SETS: [[[u8; 3]; 3]; 4] = [
    [[0x1A, 0x7F, 0x45], [0xA8, 0x6A, 0x00], [0xD6, 0x28, 0x28]],
    [[0x4A, 0xDE, 0x80], [0xFB, 0xBF, 0x24], [0xFF, 0x6B, 0x6B]],
    [[0x05, 0x3B, 0x1B], [0x4A, 0x2E, 0x00], [0x5E, 0x0A, 0x0A]],
    [[0xC8, 0xF7, 0xD6], [0xFF, 0xE9, 0xA8], [0xFF, 0xD9, 0xD9]],
];

/// The weakest contrast of the three colours of `set` on `mat`.
fn weakest(set: &[[u8; 3]; 3], mat: [u8; 3]) -> f64 {
    set.iter()
        .map(|&c| contrast_ratio(c, mat))
        .fold(f64::INFINITY, f64::min)
}

/// The simulated blade tip's colours on `mat`, as [within the limit,
/// within twice the limit, beyond]: green, amber and red. Measured
/// against the mat itself: of the deep and the bright set the one that
/// reads better, if it reaches 3:1 for all three; else of the very dark
/// and the very pale set; else the set whose weakest colour reads best
/// (see [`deviation_colours_read`]).
pub fn deviation_colours(mat: [u8; 3]) -> [[u8; 3]; 3] {
    let best = |sets: &[[[u8; 3]; 3]]| {
        sets.iter()
            .copied()
            .max_by(|a, b| weakest(a, mat).total_cmp(&weakest(b, mat)))
            .unwrap_or(DEVIATION_SETS[0])
    };
    [&DEVIATION_SETS[..2], &DEVIATION_SETS[2..]]
        .into_iter()
        .map(best)
        .find(|set| weakest(set, mat) >= 3.0)
        .unwrap_or_else(|| best(&DEVIATION_SETS))
}

/// True when all three [`deviation_colours`] reach 3:1 on `mat`.
pub fn deviation_colours_read(mat: [u8; 3]) -> bool {
    weakest(&deviation_colours(mat), mat) >= 3.0
}

/// The opacity of the 10 mm grid lines over the mat, of 255.
pub const GRID_ALPHA: u8 = 60;

/// The colour a grid line shows on `mat`: the contrast colour at
/// [`GRID_ALPHA`] over the mat.
pub fn grid_line_colour(mat: [u8; 3]) -> [u8; 3] {
    let line = contrast_colour(mat);
    let a = f64::from(GRID_ALPHA) / 255.0;
    std::array::from_fn(|i| (f64::from(mat[i]) * (1.0 - a) + f64::from(line[i]) * a).round() as u8)
}

/// The colour of a commanded path that is not graded (firmware mode in
/// the simulation picture): an indigo, deep on light mats and pale on
/// dark ones, whichever stands out better from both the mat and its grid
/// lines. Never a grade colour, the cut magenta or the grid's own colour.
pub fn commanded_colour(mat: [u8; 3]) -> [u8; 3] {
    const DEEP: [u8; 3] = [0x3B, 0x3F, 0xB6];
    const PALE: [u8; 3] = [0xC7, 0xD2, 0xFE];
    let grid = grid_line_colour(mat);
    let reads = |c: [u8; 3]| contrast_ratio(c, mat).min(contrast_ratio(c, grid));
    if reads(DEEP) >= reads(PALE) {
        DEEP
    } else {
        PALE
    }
}

/// The colour of the selection box, its handles, the selection frame and
/// the Arrange ghosts on `mat`: a teal that reads on light mats (the
/// lighter teal on dark ones), and never the colour of the object outlines.
pub fn selection_colour(mat: [u8; 3]) -> [u8; 3] {
    const DEEP: [u8; 3] = [0x0A, 0x7A, 0x8F];
    const BRIGHT: [u8; 3] = [0x35, 0xD6, 0xE6];
    if contrast_ratio(mat, DEEP) >= contrast_ratio(mat, BRIGHT) {
        DEEP
    } else {
        BRIGHT
    }
}

/// The weed path blue of the light theme: deep enough for the paper mat
/// and a light canvas.
pub const WEED_LIGHT: [u8; 3] = [0x25, 0x63, 0xEB];
/// The weed path blue of the dark theme: bright enough for the dark
/// canvas and a dark mat, and still at least 3:1 on the paper mat.
pub const WEED_DARK: [u8; 3] = [0x4A, 0x86, 0xE8];

/// The colour of weed paths on `mat`: the theme's blue (`preferred`, one
/// of [`WEED_LIGHT`] and [`WEED_DARK`]) when it reads on the mat (ratio at
/// least 3), else whichever of the two reads better. A blue, so it is
/// never the cut magenta nor the Layout and selection teal; the dashes
/// tell weed paths apart without colour too.
pub fn weed_colour(mat: [u8; 3], preferred: [u8; 3]) -> [u8; 3] {
    if contrast_ratio(mat, preferred) >= 3.0 {
        return preferred;
    }
    if contrast_ratio(mat, WEED_LIGHT) >= contrast_ratio(mat, WEED_DARK) {
        WEED_LIGHT
    } else {
        WEED_DARK
    }
}

/// An object's own colour if it reads on the mat (ratio at least 3), else
/// the contrast colour.
pub fn object_colour(own: Option<[u8; 3]>, mat: [u8; 3]) -> [u8; 3] {
    match own {
        Some(c) if contrast_ratio(c, mat) >= 3.0 => c,
        _ => contrast_colour(mat),
    }
}

/// A colour in CIELAB as [L*, a*, b*], white point D65.
fn lab(c: [u8; 3]) -> [f64; 3] {
    let [r, g, b] = c.map(linear);
    // X and Z relative to the white of the same matrix, so every grey has
    // a* and b* of 0, but for rounding. Y is the luminance, 1 for white.
    let x = (0.4124 * r + 0.3576 * g + 0.1805 * b) / 0.9505;
    let z = (0.0193 * r + 0.1192 * g + 0.9505 * b) / 1.0890;
    let f = |t: f64| {
        const D: f64 = 6.0 / 29.0;
        if t > D * D * D {
            t.cbrt()
        } else {
            t / (3.0 * D * D) + 4.0 / 29.0
        }
    };
    let (fx, fy, fz) = (f(x), f(luminance(c)), f(z));
    [116.0 * fy - 16.0, 500.0 * (fx - fy), 200.0 * (fy - fz)]
}

/// The CIEDE2000 difference of two CIELAB colours with kL = kC = kH = 1,
/// from the definition in Sharma, Wu and Dalal, "The CIEDE2000
/// Color-Difference Formula" (2005). Angles are in degrees.
fn ciede2000(a: [f64; 3], b: [f64; 3]) -> f64 {
    // sqrt(C^7 / (C^7 + 25^7)): how strongly a chroma counts as vivid.
    let vivid = |c: f64| {
        let c7 = c.powi(7);
        (c7 / (c7 + 25f64.powi(7))).sqrt()
    };
    let cos = |degrees: f64| degrees.to_radians().cos();

    // Chroma and hue, with a* stretched for colours close to grey.
    let g = 0.5 * (1.0 - vivid((a[1].hypot(a[2]) + b[1].hypot(b[2])) / 2.0));
    let polar = |lab: [f64; 3]| {
        let a = lab[1] * (1.0 + g);
        // atan2(0, 0) is 0, the hue the definition gives a grey.
        let hue = lab[2].atan2(a).to_degrees().rem_euclid(360.0);
        (a.hypot(lab[2]), hue)
    };
    let ((c1, h1), (c2, h2)) = (polar(a), polar(b));

    // The hue step goes the short way round, and the mean hue lies on that
    // way. A grey has no hue: no step, and the mean is the other's hue.
    let (hue_step, hue) = if c1 * c2 == 0.0 {
        (0.0, h1 + h2)
    } else if (h1 - h2).abs() <= 180.0 {
        (h2 - h1, (h1 + h2) / 2.0)
    } else {
        let step = if h2 > h1 { -360.0 } else { 360.0 };
        let turn = if h1 + h2 < 360.0 { 360.0 } else { -360.0 };
        (h2 - h1 + step, (h1 + h2 + turn) / 2.0)
    };
    let dl = b[0] - a[0];
    let dc = c2 - c1;
    let dh = 2.0 * (c1 * c2).sqrt() * (hue_step / 2.0).to_radians().sin();
    let l = (a[0] + b[0]) / 2.0;
    let c = (c1 + c2) / 2.0;

    // The weights of lightness, chroma and hue, and the turn for blues.
    let t = 1.0 - 0.17 * cos(hue - 30.0) + 0.24 * cos(2.0 * hue) + 0.32 * cos(3.0 * hue + 6.0)
        - 0.20 * cos(4.0 * hue - 63.0);
    let off = (l - 50.0).powi(2);
    let dl = dl / (1.0 + 0.015 * off / (20.0 + off).sqrt());
    let dc = dc / (1.0 + 0.045 * c);
    let dh = dh / (1.0 + 0.015 * c * t);
    let turn = 60.0 * (-((hue - 275.0) / 25.0).powi(2)).exp();
    let rt = -turn.to_radians().sin() * 2.0 * vivid(c);
    (dl * dl + dc * dc + dh * dh + rt * dc * dh).sqrt()
}

/// `c` when it reads at 3:1 on every one of `grounds`, else the tint or shade
/// of it that reads best on all of them.
pub fn reads_on_all(c: [u8; 3], grounds: &[[u8; 3]]) -> [u8; 3] {
    const STEPS: u32 = 20;
    let weakest = |c: [u8; 3]| {
        let ratios = grounds.iter().map(|g| contrast_ratio(c, *g));
        ratios.fold(f64::INFINITY, f64::min)
    };
    let mut best = (weakest(c), c);
    if best.0 >= 3.0 {
        return c;
    }
    for i in 1..=STEPS {
        let part = f64::from(i) / f64::from(STEPS);
        for end in [255.0, 0.0] {
            let mixed = c.map(|v| (f64::from(v) * (1.0 - part) + end * part).round() as u8);
            let ratio = weakest(mixed);
            if ratio > best.0 {
                best = (ratio, mixed);
            }
        }
    }
    best.1
}

/// How different two colours look: CIEDE2000 (kL = kC = kH = 1) of the sRGB
/// colours in CIELAB, white point D65.
pub fn difference(a: [u8; 3], b: [u8; 3]) -> f64 {
    ciede2000(lab(a), lab(b))
}

/// Two colours nobody would load two sheets for: [`difference`] <= 6.0, or
/// both nearly black (L* <= 16 and chroma <= 8).
pub fn same(a: [u8; 3], b: [u8; 3]) -> bool {
    let (a, b) = (lab(a), lab(b));
    let nearly_black = |c: [f64; 3]| c[0] <= 16.0 && c[1].hypot(c[2]) <= 8.0;
    (nearly_black(a) && nearly_black(b)) || ciede2000(a, b) <= 6.0
}

/// FlatCraft's own Gold and Silver swatches. Only these exact colours have
/// the names of metals.
const GOLD: [u8; 3] = [0xC9, 0xA4, 0x3A];
const SILVER: [u8; 3] = [0xA8, 0xAD, 0xB4];

/// The everyday names and the colours that stand for each (see [`name`]).
#[rustfmt::skip]
const NAMES: [(&str, &[[u8; 3]]); 26] = [
    ("Black", &[[0x00, 0x00, 0x00], [0x1C, 0x1C, 0x1C]]),
    ("Dark grey", &[[0x4D, 0x4D, 0x4D]]),
    ("Grey", &[[0x80, 0x80, 0x80], [0x99, 0x99, 0x99]]),
    ("Light grey", &[[0xCC, 0xCC, 0xCC]]),
    ("White", &[[0xFF, 0xFF, 0xFF], [0xF5, 0xF5, 0xF2]]),
    ("Red", &[[0xFF, 0x00, 0x00], [0xD6, 0x28, 0x28], [0xFF, 0x66, 0x66], [0xCD, 0x5C, 0x5C]]),
    ("Dark red", &[[0x8B, 0x00, 0x00]]),
    ("Orange", &[[0xFF, 0x80, 0x00], [0xFF, 0xA5, 0x00], [0xFF, 0x7F, 0x50], [0xCC, 0x55, 0x00], [0xE2, 0x72, 0x5B]]),
    ("Yellow", &[[0xFF, 0xFF, 0x00], [0xF4, 0xC4, 0x30]]),
    ("Light yellow", &[[0xFF, 0xF9, 0xB0]]),
    ("Beige", &[[0xE8, 0xD5, 0xB0], [0xF5, 0xF5, 0xDC]]),
    ("Brown", &[[0x8B, 0x45, 0x13], [0x6B, 0x44, 0x23]]),
    ("Light brown", &[[0xC1, 0x9A, 0x6B]]),
    ("Dark green", &[[0x0B, 0x4F, 0x1E]]),
    ("Olive", &[[0x80, 0x80, 0x00], [0x55, 0x6B, 0x2F], [0xBD, 0xB7, 0x6B]]),
    ("Turquoise", &[[0x40, 0xE0, 0xD0], [0x00, 0xB5, 0xB5]]),
    ("Teal", &[[0x00, 0x70, 0x70]]),
    ("Light blue", &[[0x87, 0xCE, 0xEB], [0x5A, 0xA9, 0xE6], [0xCC, 0xE5, 0xFF]]),
    ("Blue", &[[0x00, 0x00, 0xFF], [0x25, 0x63, 0xC9], [0x1E, 0x90, 0xFF]]),
    ("Dark blue", &[[0x00, 0x00, 0x80], [0x1B, 0x2A, 0x5C]]),
    ("Purple", &[[0x80, 0x00, 0x80], [0x7B, 0x2F, 0xBE], [0xBA, 0x55, 0xD3]]),
    ("Lilac", &[[0xC8, 0xA2, 0xC8], [0xB9, 0x9A, 0xE0], [0xE6, 0xE6, 0xFA], [0xEE, 0x82, 0xEE], [0xDA, 0x70, 0xD6]]),
    ("Pink", &[[0xFF, 0x69, 0xB4], [0xFF, 0xC0, 0xCB], [0xFA, 0x80, 0x72], [0xE7, 0x54, 0x80], [0xDE, 0x5D, 0x83]]),
    ("Magenta", &[[0xFF, 0x00, 0xFF], [0xE6, 0x00, 0x7E]]),
    ("Green", &[[0x00, 0xA0, 0x00], [0x2A, 0x9D, 0x4B], [0x00, 0xFF, 0x00], [0x00, 0xCC, 0x00]]),
    ("Light green", &[[0x90, 0xEE, 0x90], [0x66, 0xDD, 0x66], [0xA4, 0xD6, 0x5E], [0xCC, 0xFF, 0x00], [0xBF, 0xFF, 0x00]]),
];

/// The everyday name of a colour: "Red", "Dark blue". The name of the
/// nearest colour in the table by [`difference`], the first one on a tie.
pub fn name(c: [u8; 3]) -> &'static str {
    match c {
        GOLD => return "Gold",
        SILVER => return "Silver",
        _ => {}
    }
    let c = lab(c);
    let mut nearest = (f64::INFINITY, "");
    for (name, anchors) in NAMES {
        for &anchor in anchors {
            let d = ciede2000(c, lab(anchor));
            if d < nearest.0 {
                nearest = (d, name);
            }
        }
    }
    nearest.1
}

/// A colour from `#RRGGBB` (upper or lower case digits), or `None` for
/// anything else.
pub fn parse_hex(s: &str) -> Option<[u8; 3]> {
    let hex = s.strip_prefix('#')?;
    if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let v = u32::from_str_radix(hex, 16).ok()?;
    Some([(v >> 16) as u8, (v >> 8) as u8, v as u8])
}

/// A colour as `#RRGGBB`, in capitals.
pub fn to_hex(c: [u8; 3]) -> String {
    format!("#{:02X}{:02X}{:02X}", c[0], c[1], c[2])
}

/// Serde for an optional colour as `"#RRGGBB"`. A value that is not one
/// (a name, a number, a short code) loads as `None`, so a hand-edit never
/// stops the rest of the file from loading. Use it with `default`.
pub mod hex_opt {
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(c: &Option<[u8; 3]>, s: S) -> Result<S::Ok, S::Error> {
        match c {
            Some(c) => s.serialize_str(&super::to_hex(*c)),
            None => s.serialize_none(),
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<[u8; 3]>, D::Error> {
        let v = serde_json::Value::deserialize(d)?;
        Ok(v.as_str().and_then(super::parse_hex))
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_colour_across_two_grounds_reads_on_both() {
        // The default mats with the canvas beside them, dark and light.
        for grounds in [
            [[0xE8, 0xE9, 0xEB], [0x0A, 0x0F, 0x14]],
            [[0xFF, 0xFF, 0xFF], [0xF0, 0xF4, 0xF8]],
        ] {
            for c in [
                super::CUT_DEEP,
                [0x1B, 0x1E, 0x22],
                [0x1E, 0x40, 0xAF],
                [0xFF; 3],
            ] {
                let got = super::reads_on_all(c, &grounds);
                for g in grounds {
                    let r = super::contrast_ratio(got, g);
                    assert!(r >= 3.0, "{c:?} -> {got:?} on {g:?}: {r:.2}");
                }
                // One that reads already stays.
                assert_eq!(super::reads_on_all(got, &grounds), got);
            }
        }
        // As easy to see on one as on the other, not just enough on one.
        let ink = super::reads_on_all([0x1B, 0x1E, 0x22], &[[0xE8; 3], [0x0A, 0x0F, 0x14]]);
        for g in [[0xE8; 3], [0x0A, 0x0F, 0x14]] {
            assert!(super::contrast_ratio(ink, g) >= 3.7, "{ink:?} on {g:?}");
        }
        // It keeps its hue: still a magenta.
        let [r, g, b] = super::reads_on_all(super::CUT_DEEP, &[[0xE8; 3], [0x0A; 3]]);
        assert!(r > b && b > g, "{r} {g} {b}");
    }

    #[test]
    fn hex_reads_only_rrggbb() {
        assert_eq!(super::parse_hex("#D62828"), Some([0xD6, 0x28, 0x28]));
        assert_eq!(super::parse_hex("#a8adb4"), Some([0xA8, 0xAD, 0xB4]));
        for bad in [
            "", "#", "#12", "D62828", "#D628280", "#GG0000", "red", "#+12345",
        ] {
            assert_eq!(super::parse_hex(bad), None, "{bad}");
        }
        assert_eq!(super::to_hex([0x1C, 0x1C, 0x1C]), "#1C1C1C");
    }

    use super::*;

    #[test]
    fn margin_is_darker_and_selection_reads_on_paper_and_dark() {
        let paper = [0xFB, 0xF4, 0xE4];
        let m = margin_colour(paper);
        assert!(luminance(m) < luminance(paper));
        assert!(contrast_ratio(m, paper) > 1.1);
        for mat in [paper, [0x20, 0x22, 0x26]] {
            let c = selection_colour(mat);
            assert!(contrast_ratio(c, mat) >= 3.0, "{mat:?}");
            assert_ne!(c, contrast_colour(mat));
        }
    }

    #[test]
    fn margin_stays_visible_on_dark_mats() {
        let dark = [0x20, 0x22, 0x26];
        let m = margin_colour(dark);
        assert!(luminance(m) > luminance(dark));
        assert!(contrast_ratio(m, dark) > 1.1);
    }

    /// The default mats of Settings (white in the light theme, a dimmed grey
    /// in the dark one): cut, grade, commanded, weed and selection colours all
    /// keep 3:1 on them, and the grade colours stay apart.
    #[test]
    fn every_colour_reads_on_the_default_mats() {
        for mat in [[0xFF, 0xFF, 0xFF], [0xE8, 0xE9, 0xEB]] {
            let read = |what: &str, c: [u8; 3]| {
                assert!(contrast_ratio(c, mat) >= 3.0, "{what} {c:?} on {mat:?}");
            };
            read("cut", cut_colour(mat));
            read("selection", selection_colour(mat));
            read("commanded", commanded_colour(mat));
            read("grid line contrast colour", contrast_colour(mat));
            for preferred in [WEED_LIGHT, WEED_DARK] {
                read("weed", weed_colour(mat, preferred));
            }
            assert!(deviation_colours_read(mat), "{mat:?}");
            let set = deviation_colours(mat);
            for c in set {
                read("grade", c);
            }
            assert!(set[0] != set[1] && set[1] != set[2] && set[0] != set[2]);
        }
    }

    #[test]
    fn cut_magenta_reads_on_paper_and_dark_and_differs_from_the_selection() {
        // The presets' paper, a dark mat, the brand mat and the default mats.
        for mat in [
            [0xFB, 0xF4, 0xE4],
            [0x20, 0x22, 0x26],
            [0x0E, 0x35, 0x33],
            [0xFF, 0xFF, 0xFF],
            [0xE8, 0xE9, 0xEB],
        ] {
            let c = cut_colour(mat);
            assert!(contrast_ratio(c, mat) >= 3.0, "{mat:?}");
            assert_ne!(c, selection_colour(mat));
            assert_ne!(c, contrast_colour(mat));
        }
        assert_eq!(cut_colour([0xFB, 0xF4, 0xE4]), CUT_DEEP);
        assert_eq!(cut_colour([0x20, 0x22, 0x26]), CUT_BRIGHT);
        assert_eq!(cut_colour([0x0E, 0x35, 0x33]), CUT_BRIGHT);
    }

    #[test]
    fn deviation_colours_read_on_paper_and_dark() {
        // The presets' paper, a dark mat, mid greys and coloured mats.
        let mats = [
            [0xFB, 0xF4, 0xE4],
            [0x20, 0x22, 0x26],
            [0x80, 0x80, 0x80],
            [0x66, 0x66, 0x66],
            [0x9E, 0x9E, 0x9E],
            [0x2E, 0x7D, 0x32],
            [0x15, 0x65, 0xC0],
            [0xF8, 0xBB, 0xD0],
        ];
        for mat in mats {
            let set = deviation_colours(mat);
            assert!(deviation_colours_read(mat), "{mat:?}");
            for c in set {
                assert!(contrast_ratio(c, mat) >= 3.0, "{c:?} on {mat:?}");
                // Never the colours that mean something else on the mat.
                assert_ne!(c, cut_colour(mat));
                assert_ne!(c, contrast_colour(mat));
            }
            assert!(set[0] != set[1] && set[1] != set[2] && set[0] != set[2]);
        }
        // Deep on paper, bright on the dark mat: the preferred sets.
        assert_eq!(deviation_colours([0xFB, 0xF4, 0xE4]), DEVIATION_SETS[0]);
        assert_eq!(deviation_colours([0x20, 0x22, 0x26]), DEVIATION_SETS[1]);
        // A mid grey gets a set that reads, not the best of two that fail.
        assert!(!DEVIATION_SETS[..2].contains(&deviation_colours([0x80, 0x80, 0x80])));
        // Every mat colour of a 17-step cube gets a set that reads 3:1;
        // the fallback (the best set, and a note in the report) is a
        // safety net for colours in between.
        for r in (0..=255u8).step_by(17) {
            for g in (0..=255u8).step_by(17) {
                for b in (0..=255u8).step_by(17) {
                    assert!(deviation_colours_read([r, g, b]), "{r} {g} {b}");
                }
            }
        }
    }

    #[test]
    fn commanded_path_stands_out_from_the_mat_and_the_grid() {
        for mat in [[0xFB, 0xF4, 0xE4], [0x20, 0x22, 0x26]] {
            let c = commanded_colour(mat);
            let grid = grid_line_colour(mat);
            assert!(contrast_ratio(c, mat) >= 3.0, "{mat:?}");
            assert!(contrast_ratio(c, grid) >= 3.0, "{mat:?} grid {grid:?}");
            assert_ne!(c, contrast_colour(mat));
            assert_ne!(c, cut_colour(mat));
            assert!(!deviation_colours(mat).contains(&c));
        }
    }

    #[test]
    fn contrast_follows_the_mat() {
        assert_eq!(contrast_colour([0xF4, 0xF1, 0xEA]), [0x1B, 0x1E, 0x22]);
        assert_eq!(contrast_colour([0x20, 0x20, 0x20]), [0xF4, 0xF5, 0xF7]);
        // Dark grid lines on paper, light ones on a dark mat a person picks.
        assert_eq!(contrast_colour([0xFB, 0xF4, 0xE4]), [0x1B, 0x1E, 0x22]);
        assert_eq!(contrast_colour([0x2E, 0x3A, 0x4A]), [0xF4, 0xF5, 0xF7]);
        // Black on white is 21:1.
        assert!((contrast_ratio([0, 0, 0], [255, 255, 255]) - 21.0).abs() < 1e-9);
        // A light grey shape on a light mat falls back to the contrast colour.
        let mat = [0xF4, 0xF1, 0xEA];
        assert_eq!(
            object_colour(Some([0xDD, 0xDD, 0xDD]), mat),
            contrast_colour(mat)
        );
        assert_eq!(
            object_colour(Some([0xC0, 0x10, 0x10]), mat),
            [0xC0, 0x10, 0x10]
        );
        assert_eq!(object_colour(None, mat), contrast_colour(mat));
    }

    /// A colour from its six hex digits.
    fn rgb(hex: &str) -> [u8; 3] {
        parse_hex(&format!("#{hex}")).expect("six hex digits")
    }

    /// Test pairs published with the formula (Sharma, Wu and Dalal 2005).
    #[test]
    fn ciede2000_matches_the_published_pairs() {
        for (a, b, want) in [
            ([50.0, 2.6772, -79.7751], [50.0, 0.0, -82.7485], 2.0425),
            // One of the two is a grey, which has no hue.
            ([50.0, 0.0, 0.0], [50.0, -1.0, 2.0], 2.3669),
            ([50.0, 2.5, 0.0], [73.0, 25.0, -18.0], 27.1492),
            ([50.0, 2.49, -0.001], [50.0, -2.49, 0.0009], 7.1792),
            (
                [2.0776, 0.0795, -1.1350],
                [0.9033, -0.0636, -0.5514],
                0.9082,
            ),
            (
                [60.2574, -34.0099, 36.2677],
                [60.4626, -34.1751, 39.4387],
                1.2644,
            ),
        ] {
            let got = ciede2000(a, b);
            assert!((got - want).abs() < 1e-4, "{a:?} {b:?}: {got} not {want}");
        }
    }

    #[test]
    fn the_difference_of_known_colours() {
        for (a, b, want) in [
            ("FF0000", "ED1C24", 5.49),
            ("000000", "0A0A0A", 1.59),
            ("000000", "231F20", 7.98),
            ("ADD8E6", "87CEEB", 6.40),
            ("EEEEEE", "FFFFFF", 3.47),
            ("FF0000", "D62828", 9.19),
            ("2563C9", "0000FF", 19.80),
        ] {
            for (a, b) in [(a, b), (b, a)] {
                let got = difference(rgb(a), rgb(b));
                assert!((got - want).abs() < 0.01, "{a} {b}: {got} not {want}");
            }
        }
    }

    #[test]
    fn colours_that_look_the_same() {
        for (a, b, want) in [
            ("FF0000", "ED1C24", true),
            ("000000", "231F20", true),
            ("000000", "1C1C1C", true),
            ("FFFFFF", "F5F5F2", true),
            ("FFFFFF", "EEEEEE", true),
            ("ADD8E6", "87CEEB", false),
            ("000000", "333333", false),
            ("000000", "330000", false),
            // Just under and just over the threshold.
            ("FF0000", "FF072B", true),
            ("FF0000", "FF0F2C", false),
            ("000000", "000040", false),
            ("FF0000", "D40000", false),
            ("FF0000", "D62828", false),
            ("0000FF", "000080", false),
        ] {
            assert_eq!(same(rgb(a), rgb(b)), want, "{a} {b}");
            assert_eq!(same(rgb(b), rgb(a)), want, "{b} {a}");
        }
    }

    #[test]
    fn colours_have_everyday_names() {
        for (c, want) in [
            ("ED1C24", "Red"),
            ("800000", "Dark red"),
            ("F7931E", "Orange"),
            ("FFCC00", "Yellow"),
            ("231F20", "Black"),
            ("333333", "Black"),
            ("666666", "Dark grey"),
            ("C0C0C0", "Light grey"),
            ("EEEEEE", "White"),
            ("39B54A", "Green"),
            ("006400", "Dark green"),
            ("00AEEF", "Light blue"),
            ("0071BC", "Blue"),
            ("003366", "Dark blue"),
            ("662D91", "Purple"),
            ("EC008C", "Magenta"),
            ("C9A43A", "Gold"),
            ("A8ADB4", "Silver"),
        ] {
            assert_eq!(name(rgb(c)), want, "{c}");
        }
    }

    /// Every colour of the table has its own name, and none is missing.
    #[test]
    fn every_colour_of_the_table_has_its_name() {
        let table = [
            ("Black", "000000 1C1C1C"),
            ("Dark grey", "4D4D4D"),
            ("Grey", "808080 999999"),
            ("Light grey", "CCCCCC"),
            ("White", "FFFFFF F5F5F2"),
            ("Red", "FF0000 D62828 FF6666 CD5C5C"),
            ("Dark red", "8B0000"),
            ("Orange", "FF8000 FFA500 FF7F50 CC5500 E2725B"),
            ("Yellow", "FFFF00 F4C430"),
            ("Light yellow", "FFF9B0"),
            ("Beige", "E8D5B0 F5F5DC"),
            ("Brown", "8B4513 6B4423"),
            ("Light brown", "C19A6B"),
            ("Dark green", "0B4F1E"),
            ("Olive", "808000 556B2F BDB76B"),
            ("Turquoise", "40E0D0 00B5B5"),
            ("Teal", "007070"),
            ("Light blue", "87CEEB 5AA9E6 CCE5FF"),
            ("Blue", "0000FF 2563C9 1E90FF"),
            ("Dark blue", "000080 1B2A5C"),
            ("Purple", "800080 7B2FBE BA55D3"),
            ("Lilac", "C8A2C8 B99AE0 E6E6FA EE82EE DA70D6"),
            ("Pink", "FF69B4 FFC0CB FA8072 E75480 DE5D83"),
            ("Magenta", "FF00FF E6007E"),
            ("Green", "00A000 2A9D4B 00FF00 00CC00"),
            ("Light green", "90EE90 66DD66 A4D65E CCFF00 BFFF00"),
        ];
        for (want, colours) in table {
            for c in colours.split(' ') {
                assert_eq!(name(rgb(c)), want, "{c}");
            }
        }
        let listed = table.map(|(n, colours)| (n, colours.split(' ').map(rgb).collect()));
        let anchors = NAMES.map(|(n, colours)| (n, colours.to_vec()));
        assert_eq!(anchors, listed);
    }
}
