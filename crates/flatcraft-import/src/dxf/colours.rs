//! The colours of a DXF: a number from 1 to 255, or red, green and blue.

pub(super) type Rgb = [u8; 3];

pub(super) const BLACK: Rgb = [0; 3];

/// The colour of a line, a block or a layer as the file gives it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Colour {
    /// That of its layer.
    Layer,
    /// That of the block it is in.
    Block,
    Own(Rgb),
}

impl Colour {
    /// From group 62 (a number) and group 420 (red, green and blue in one
    /// number, which wins).
    pub fn new(number: Option<i64>, rgb: Option<i64>) -> Self {
        match (rgb, number) {
            (Some(rgb), _) => {
                let [.., r, g, b] = rgb.to_be_bytes();
                Colour::Own(on_paper([r, g, b]))
            }
            (None, Some(0)) => Colour::Block,
            (None, Some(n)) => match u8::try_from(n.unsigned_abs()) {
                Ok(n) => Colour::Own(numbered(n)),
                Err(_) => Colour::Layer,
            },
            (None, None) => Colour::Layer,
        }
    }
}

/// White lines are drawn for a dark screen; on paper they are black.
fn on_paper(rgb: Rgb) -> Rgb {
    if rgb == [255; 3] { BLACK } else { rgb }
}

/// The colour with a number. 1 to 9 have names (7 is black or white,
/// whichever can be seen). 10 to 249 are 24 hues, 15 degrees apart, each in
/// five steps of brightness, full and pale in turn. The rest are greys.
fn numbered(n: u8) -> Rgb {
    match n {
        1 => [255, 0, 0],
        2 => [255, 255, 0],
        3 => [0, 255, 0],
        4 => [0, 255, 255],
        5 => [0, 0, 255],
        6 => [255, 0, 255],
        0 | 7 => BLACK,
        8 => [128; 3],
        9 => [192; 3],
        10..=249 => {
            let hue = f64::from(n / 10 - 1) / 4.0;
            let light = [255.0, 165.0, 127.0, 76.0, 38.0][usize::from(n % 10 / 2)];
            let least = if n % 2 == 1 { 0.5 } else { 0.0 };
            // How much of red, green and blue a hue has: full for a sixth
            // of the circle to each side, then falling to none.
            [0.0, 2.0, 4.0].map(|full: f64| {
                let away = (hue - full).abs().min(6.0 - (hue - full).abs());
                let part = (2.0 - away).clamp(0.0, 1.0);
                (light * (least + (1.0 - least) * part)) as u8
            })
        }
        250..=254 => [[51; 3], [91; 3], [132; 3], [173; 3], [214; 3]][usize::from(n - 250)],
        255 => on_paper([255; 3]),
    }
}

/// The number of the colour that looks most like `rgb`, for a file that
/// can only name colours by number. Never 7 or 255: they are white on a dark
/// screen and black on paper, so they are no colour to tell things apart by.
pub fn closest_number(rgb: [u8; 3]) -> u8 {
    let far = |n: u8| flatcraft_core::colour::difference(numbered(n), rgb);
    (1..=254)
        .filter(|n| *n != 7)
        .min_by(|a, b| far(*a).total_cmp(&far(*b)))
        .unwrap_or(7)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_closest_number_looks_like_the_colour() {
        for n in (1..=254).filter(|n| *n != 7) {
            assert_eq!(numbered(closest_number(numbered(n))), numbered(n), "{n}");
        }
        assert_eq!(closest_number([250, 5, 3]), 1);
    }

    /// Two steps never share a number, and each stays easy to see on white.
    #[test]
    fn every_step_colour_has_a_number_of_its_own() {
        use flatcraft_core::colour::{STEP_PALETTE, contrast_ratio};
        let mut numbers = STEP_PALETTE.map(closest_number).to_vec();
        for (n, rgb) in numbers.iter().zip(STEP_PALETTE) {
            let ratio = contrast_ratio(numbered(*n), [255; 3]);
            assert!(ratio >= 3.0, "{n} for {rgb:?}: {ratio:.2}");
        }
        numbers.sort_unstable();
        numbers.dedup();
        assert_eq!(numbers.len(), STEP_PALETTE.len(), "{numbers:?}");
    }

    #[test]
    fn numbered_colours() {
        for (n, rgb) in [
            (1, [255, 0, 0]),
            (7, BLACK),
            (10, [255, 0, 0]),
            (11, [255, 127, 127]),
            (12, [165, 0, 0]),
            (30, [255, 127, 0]),
            (50, [255, 255, 0]),
            (90, [0, 255, 0]),
            (94, [0, 127, 0]),
            (130, [0, 255, 255]),
            (170, [0, 0, 255]),
            (210, [255, 0, 255]),
            (240, [255, 0, 63]),
            (252, [132, 132, 132]),
            (255, BLACK),
        ] {
            assert_eq!(numbered(n), rgb, "{n}");
        }
    }

    #[test]
    fn colours_by_group() {
        assert_eq!(Colour::new(None, None), Colour::Layer);
        assert_eq!(Colour::new(Some(256), None), Colour::Layer);
        assert_eq!(Colour::new(Some(0), None), Colour::Block);
        // A layer that is off has a negative number.
        assert_eq!(Colour::new(Some(-3), None), Colour::Own([0, 255, 0]));
        assert_eq!(
            Colour::new(Some(3), Some(0x0a_0b_0c)),
            Colour::Own([10, 11, 12])
        );
        assert_eq!(Colour::new(None, Some(0xff_ff_ff)), Colour::Own(BLACK));
        assert_eq!(Colour::new(Some(i64::MIN), None), Colour::Layer);
    }
}
