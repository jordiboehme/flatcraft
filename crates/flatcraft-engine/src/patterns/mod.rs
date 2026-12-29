//! The test pattern: what to cut on a real machine to check force,
//! blade offset, overcut, small details, scale and mirroring, and the
//! guide that says how to read it.
//!
//! A pattern holds tests, not fixed paths. Each test is packed as one or
//! more items ([`items`]): a box with the test and the room for its
//! number. The pattern packs them with the Arrange once packer to fit the
//! width or the height the person set ([`layout`]); the tests keep their
//! size.
//!
//! With two or more tests, every test is numbered, and [`GUIDE`] says
//! what to look at for each number. The numbers are never cut: 4 mm
//! digits cut badly, and each test is told by its own shape. They are
//! shown on screen only, about [`NUMBER_MM`] high left of each test; the
//! layout keeps their room, and [`number_labels`] says where they go. The
//! numbers never change, whichever tests are on. A pattern with a single
//! test has no number and no room for one ([`labelled`]): there is
//! nothing to tell apart.
//!
//! Every part is one `<g id>` group, which the importer keeps as
//! `CutPath.label`: `flatcraft-sheet-<number>-<part>`. The letters and the
//! force ladder's values are outlines of IBM Plex Sans, made when the
//! pattern is made, so the SVG holds paths only and needs no font.

use std::collections::BTreeSet;

use flatcraft_core::document::Tool;
use flatcraft_core::geometry::CutPath;
use flatcraft_core::test_pattern::PatternTest;
use flatcraft_device::{KnifeCompensation, PlotterProfile, Protocol};

mod items;
mod layout;
pub mod object;

pub use items::{Item, item_paths, items};
pub use layout::{
    Frontier, ItemPlace, Layout, build_frontier, clear_cache, frontier, layout, number_labels,
    pattern_svg,
};

/// Name of the object a test pattern is added as.
pub const PATTERN_NAME: &str = "Test pattern";

/// The room between two items of the pattern, mm.
pub const GAP_MM: f64 = 5.0;
/// The room between the items and the page's border, mm.
pub const MARGIN_MM: f64 = 4.0;
/// The step between the widths of the width table, mm.
pub const TABLE_STEP_MM: f64 = 0.5;
/// The height the packer may fill, mm: it stands for "open height".
pub const OPEN_HEIGHT_MM: f64 = 10_000.0;

/// The start of every label of the pattern's paths.
pub const SHEET_LABEL_PREFIX: &str = "flatcraft-sheet-";
/// The label part of the square of the overcut pair cut without overcut.
pub const NO_OVERCUT_PART: &str = "overcut-0";
/// The full label of that square's path.
pub const NO_OVERCUT_LABEL: &str = "flatcraft-sheet-7-overcut-0";

/// Height of the digits next to each test (shown on screen, never cut),
/// and of the force ladder's values (cut), mm.
pub const NUMBER_MM: f64 = 4.0;
/// Room between a test's on-screen number and the test, mm.
pub const NUMBER_GAP_MM: f64 = 2.0;

/// Apex angles of the V tips, degrees: the first half is one item, the
/// second half another.
pub const TIP_ANGLES: [u32; 8] = [15, 30, 45, 60, 90, 120, 150, 170];
/// Leg length of a V tip, mm.
const TIP_LEG_MM: f64 = 20.0;
/// Room between the bases of two neighbouring V tips, mm.
const TIP_GAP_MM: f64 = 5.0;
/// Circle radii, mm.
const CIRCLE_RADII: [f64; 6] = [0.5, 1.0, 2.0, 5.0, 10.0, 25.0];

/// Side of each square of the peel test, mm.
pub const PEEL_SQUARE_MM: f64 = 20.0;
/// Size of the triangle in the first peel square (its base and height), mm.
pub const PEEL_TRIANGLE_MM: f64 = 10.0;
/// Diameter of the circle in the second peel square, mm.
pub const PEEL_CIRCLE_MM: f64 = 12.0;
/// Room between the two peel squares, mm.
const PEEL_GAP_MM: f64 = 5.0;
/// Width of the peel test, mm.
pub const PEEL_WIDTH_MM: f64 = 2.0 * PEEL_SQUARE_MM + PEEL_GAP_MM;

/// Side of the offset test's square, mm.
pub const OFFSET_SQUARE_MM: f64 = 30.0;
/// Diameter of the offset test's circle, mm.
pub const OFFSET_CIRCLE_MM: f64 = 25.0;
/// Width of the closing star (tip to tip), mm.
pub const STAR_MM: f64 = 40.0;
/// Radius of the star's inner corners, mm.
const STAR_INNER_MM: f64 = 8.0;

/// Widths of the slits and bars, mm.
pub const DETAIL_WIDTHS: [f64; 5] = [0.3, 0.5, 0.75, 1.0, 1.5];
/// Sizes of the islands, mm.
pub const ISLAND_SIZES: [f64; 4] = [5.0, 3.0, 2.0, 1.0];
/// The frame around the islands, mm.
pub const ISLAND_FRAME_MM: f64 = 15.0;
/// Letter heights, mm.
pub const LETTER_HEIGHTS: [f64; 4] = [4.0, 6.0, 8.0, 10.0];
/// The letters cut at each height: a counter, a round and a descender.
const LETTERS: &str = "Ag";

/// Side of the overcut pair's squares, mm.
pub const OVERCUT_SQUARE_MM: f64 = 25.0;

/// Side of each square of the force ladder, mm.
pub const LADDER_SQUARE_MM: f64 = 10.0;
/// Room between two squares of the force ladder, mm.
pub const LADDER_GAP_MM: f64 = 5.0;
/// Room between a ladder square and the force cut under it, mm.
pub const LADDER_VALUE_GAP_MM: f64 = 2.0;

/// Whether the tests of a pattern holding `tests` get their on-screen
/// numbers and the room for them: only when there is more than one. Both
/// rulers are two switches, so two.
pub fn labelled(tests: &BTreeSet<PatternTest>) -> bool {
    tests.len() > 1
}

/// The test number of a sheet label (`flatcraft-sheet-3-slits` is 3).
pub fn test_number(label: &str) -> Option<u8> {
    let rest = label.strip_prefix(SHEET_LABEL_PREFIX)?;
    rest.split('-').next()?.parse().ok()
}

/// The start of the labels of the force ladder's squares and values.
pub const LADDER_LABEL_PREFIX: &str = "flatcraft-sheet-10-ladder-";

/// The force of a path of the force ladder, by its label: the square
/// `flatcraft-sheet-10-ladder-14` and its digits
/// `flatcraft-sheet-10-ladder-14-value` are 14. `None` for any other path.
pub fn ladder_force(label: &str) -> Option<u8> {
    let rest = label.strip_prefix(LADDER_LABEL_PREFIX)?;
    let force = rest.strip_suffix("-value").unwrap_or(rest);
    force.parse().ok()
}

/// The paths of `geometry` split by the force ladder: the paths that are
/// not part of it, and the square and digits of each force, lowest
/// force first.
pub fn split_ladder(
    geometry: &[CutPath],
) -> (Vec<CutPath>, std::collections::BTreeMap<u8, Vec<CutPath>>) {
    let mut rest = Vec::new();
    let mut forces = std::collections::BTreeMap::<u8, Vec<CutPath>>::new();
    for p in geometry {
        match p.label.as_deref().and_then(ladder_force) {
            Some(f) => forces.entry(f).or_default().push(p.clone()),
            None => rest.push(p.clone()),
        }
    }
    (rest, forces)
}

/// The numbers of the tests found in `geometry`, by the labels of its
/// paths.
pub fn sheet_tests<'a>(geometry: impl IntoIterator<Item = &'a CutPath>) -> BTreeSet<u8> {
    geometry
        .into_iter()
        .filter_map(|p| test_number(p.label.as_deref()?))
        .filter(|n| GUIDE.iter().any(|t| t.number == *n))
        .collect()
}

// ---------------------------------------------------------------- peel test

/// The Peel test's lowest page, mm: the peel test alone in one row with
/// the page margin, 53 x 28 mm, landscape. A pattern added with the Peel
/// test preset starts on it, and the window measures its room with it.
/// Never the narrowest page, which would stand the test up (28 x 53 mm).
pub fn peel_page() -> kurbo::Vec2 {
    let tests = BTreeSet::from([PatternTest::Peel]);
    // The ladder counts only when the force ladder is on.
    let ladder = flatcraft_core::test_pattern::Ladder::default_for(16, [1, 33]);
    let f = frontier(&tests, &ladder);
    f.for_height(f.min_height()).page
}

/// Whether `pattern` is nothing but a test cut: the peel test or the force
/// ladder alone.
pub fn is_test_cut(pattern: &flatcraft_core::test_pattern::TestPattern) -> bool {
    use flatcraft_core::test_pattern::PatternTest;
    pattern.tests.len() == 1
        && (pattern.tests.contains(&PatternTest::Peel)
            || pattern.tests.contains(&PatternTest::ForceLadder))
}

/// Whether an object (shown, cut, holding `pattern`) already brings the
/// peel test: a test pattern with Peel on. Then the document has its test
/// cut already, so nothing offers another one. `cut` is whether the object
/// is cut ([`crate::offset::object_is_cut`]).
pub fn brings_peel(
    visible: bool,
    cut: bool,
    pattern: Option<&flatcraft_core::test_pattern::TestPattern>,
) -> bool {
    visible
        && cut
        && pattern.is_some_and(|p| {
            p.tests
                .contains(&flatcraft_core::test_pattern::PatternTest::Peel)
        })
}

// ---------------------------------------------------------------- guide

/// The setting a line of the guide changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuideSetting {
    /// The material's force.
    Force,
    /// The material's speed.
    Speed,
    /// The material's overcut.
    Overcut,
    /// The plotter's blade offset.
    BladeOffset,
    /// The FC value of a plotter that corrects the corners itself.
    FcValue,
    /// How the plotter preset corrects the corners.
    KnifeCompensation,
    /// The plotter's scale x and scale y.
    Scale,
    /// The plotter's mirror x and mirror y.
    Mirror,
}

impl GuideSetting {
    /// Its name, as the guide's lines say it.
    pub fn name(self) -> &'static str {
        match self {
            GuideSetting::Force => "force",
            GuideSetting::Speed => "speed",
            GuideSetting::Overcut => "overcut",
            GuideSetting::BladeOffset => "blade offset",
            GuideSetting::FcValue => "FC value",
            GuideSetting::KnifeCompensation => "knife compensation",
            GuideSetting::Scale => "scale",
            GuideSetting::Mirror => "mirror",
        }
    }

    /// True for a value of the material preset, false for one of the
    /// plotter preset.
    pub fn in_material(self) -> bool {
        matches!(
            self,
            GuideSetting::Force | GuideSetting::Speed | GuideSetting::Overcut
        )
    }
}

/// One line of the guide: what you see, and what to change.
#[derive(Debug, Clone, Copy)]
pub struct GuideLine {
    pub seen: &'static str,
    /// The change, naming the setting and the direction.
    pub fix: &'static str,
    pub setting: GuideSetting,
}

/// One numbered test of the guide.
#[derive(Debug, Clone, Copy)]
pub struct GuideTest {
    pub number: u8,
    pub name: &'static str,
    /// What the test is and what to look at.
    pub look: &'static str,
    pub lines: &'static [GuideLine],
}

impl GuideTest {
    /// Its lines for a step with `tool` in a job on `plotter`. The blade
    /// offset helps where FlatCraft steers the blade. A plotter that corrects
    /// the corners itself ignores it in the cut, so the advice there is the
    /// FC value, without a direction: nobody has tested which way it goes.
    /// A test about the offset says nothing for a pen ([`Self::note_on`]).
    pub fn lines_on(&self, plotter: Option<&PlotterProfile>, tool: Tool) -> Vec<GuideLine> {
        if tool == Tool::Pen && self.is_about_the_offset() {
            return Vec::new();
        }
        let instead = match plotter.map(corners) {
            None | Some(Corners::FlatCraft) => return self.lines.to_vec(),
            Some(Corners::Plotter) => Some((FC_FIX, GuideSetting::FcValue)),
            Some(Corners::Nobody) => Some((NOBODY_FIX, GuideSetting::KnifeCompensation)),
            Some(Corners::OtherApp) => None,
        };
        let mut lines: Vec<GuideLine> = Vec::new();
        for l in self.lines {
            if l.setting != GuideSetting::BladeOffset {
                lines.push(*l);
            } else if let Some((fix, setting)) = instead
                // One line for all of them: the advice is the same.
                && !lines.iter().any(|l| l.setting == setting)
            {
                let all = self.number == CLOSURE;
                lines.push(gl(if all { CORNERS_SEEN } else { l.seen }, fix, setting));
            }
        }
        lines
    }

    /// What to say instead of the lines about the blade offset, where no
    /// setting of FlatCraft helps.
    pub fn note_on(&self, plotter: Option<&PlotterProfile>, tool: Tool) -> Option<&'static str> {
        if !self.is_about_the_offset() {
            None
        } else if tool == Tool::Pen {
            Some(FOR_A_BLADE)
        } else {
            (plotter.map(corners) == Some(Corners::OtherApp)).then_some(OTHER_APP)
        }
    }

    fn is_about_the_offset(&self) -> bool {
        (self.lines.iter()).any(|l| l.setting == GuideSetting::BladeOffset)
    }
}

/// Who makes up for the tip that trails behind the blade.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Corners {
    /// FlatCraft steers with the blade offset.
    FlatCraft,
    /// The plotter does it with its FC value; the blade offset changes
    /// nothing in its cuts.
    Plotter,
    /// Knife compensation is off.
    Nobody,
    /// An export: the app that opens the file cuts it.
    OtherApp,
}

/// Who corrects the corners in a job on `plotter`.
pub fn corners(plotter: &PlotterProfile) -> Corners {
    if matches!(plotter.protocol, Protocol::Export { .. }) {
        return Corners::OtherApp;
    }
    match plotter.knife_compensation {
        KnifeCompensation::Host { .. } => Corners::FlatCraft,
        KnifeCompensation::Firmware { .. } => Corners::Plotter,
        KnifeCompensation::None => Corners::Nobody,
    }
}

/// The number of "Offset and closure".
const CLOSURE: u8 = 2;
const CORNERS_SEEN: &str = "The corners are rounded or have little horns, or the start and the end of a small circle do not meet";
const FC_FIX: &str = "your plotter corrects the corners itself, so the blade offset changes nothing here: change the FC value in its preset a little and cut the test again";
const NOBODY_FIX: &str = "FlatCraft does not steer the blade on this plotter, so the blade offset changes nothing here: pick another Knife compensation in its preset (who corrects the corners, FlatCraft or the plotter) and cut the test again";
const FOR_A_BLADE: &str = "This test is for a blade. A pen has no offset to set.";
const OTHER_APP: &str = "Here the app of your cutter steers the blade, so the blade offset in FlatCraft changes nothing.";

/// The guide's title.
pub const GUIDE_TITLE: &str = "How to read this test";
/// The guide's first lines.
pub const GUIDE_INTRO: &str = "Cut the pattern, then play detective: you know each test on the sheet by its shape. The numbers are on the screen only, next to each test when the pattern holds several, and are never cut. Change one setting at a time and cut again on a fresh spot.";

const fn gl(seen: &'static str, fix: &'static str, setting: GuideSetting) -> GuideLine {
    GuideLine { seen, fix, setting }
}

/// How to read each numbered test: the one source of the Plan panel's
/// guide.
pub const GUIDE: [GuideTest; 10] = [
    GuideTest {
        number: 1,
        name: "Peel test",
        look: "Two 20 mm squares, one with a triangle inside and one with a circle. Peel the squares off the backing: the triangle and the circle should stay behind.",
        lines: &[
            gl(
                "A square will not come off, or the triangle comes along with it",
                "the blade does not cut through, so raise the force a little",
                GuideSetting::Force,
            ),
            gl(
                "The backing is cut through too",
                "lower the force",
                GuideSetting::Force,
            ),
            gl(
                "Some spots stay uncut, or the edges are ragged",
                "lower the speed",
                GuideSetting::Speed,
            ),
        ],
    },
    GuideTest {
        number: 2,
        name: "Offset and closure",
        look: "A 30 mm square, a 25 mm circle and an 8-point star. Look at the corners, and at the spot where each cut ends.",
        lines: &[
            gl(
                "The corners are rounded",
                "raise the blade offset (how far the blade tip trails behind the holder)",
                GuideSetting::BladeOffset,
            ),
            gl(
                "The corners have little horns that stick out",
                "lower the blade offset",
                GuideSetting::BladeOffset,
            ),
            gl(
                "The start and the end of a circle do not meet but lie side by side, most of all on a small one",
                "the blade offset does not fit your blade: change it a little and cut the test again",
                GuideSetting::BladeOffset,
            ),
            gl(
                "There is a gap where a cut ends, and the piece hangs on there",
                "raise the overcut (how far the blade cuts past the start, so the cut closes)",
                GuideSetting::Overcut,
            ),
        ],
    },
    GuideTest {
        number: 3,
        name: "Small details",
        look: "Slits and bars from 0.3 to 1.5 mm, tiny islands in a frame and letters from 4 mm up. Weed them (peel away the waste). The smallest one that survives is the limit of your blade and material.",
        lines: &[gl(
            "Tiny details tear or lift off with the waste",
            "lower the speed, or make the details of your design bigger",
            GuideSetting::Speed,
        )],
    },
    GuideTest {
        number: 4,
        name: "Mirror check",
        look: "An F that reads normally: stem on the left, arms pointing right.",
        lines: &[gl(
            "The F reads backwards or upside down, and you did not mirror the design",
            "the plotter's axes are swapped: check mirror x and mirror y of the plotter",
            GuideSetting::Mirror,
        )],
    },
    GuideTest {
        number: 5,
        name: "Ruler",
        look: "100 mm long, with a tick every 10 mm. Measure it with a real ruler.",
        lines: &[gl(
            "The ruler is shorter or longer than 100 mm",
            "change the scale of the plotter: raise it when the cut is too short, lower it when it is too long",
            GuideSetting::Scale,
        )],
    },
    GuideTest {
        number: 6,
        name: "Sharp tips",
        look: "V tips from narrow to wide. Peel them off and look at the points.",
        lines: &[
            gl(
                "The points tear or get dragged along",
                "lower the speed",
                GuideSetting::Speed,
            ),
            gl(
                "The points come out blunt",
                "raise the blade offset",
                GuideSetting::BladeOffset,
            ),
        ],
    },
    GuideTest {
        number: 7,
        name: "Overcut pair",
        look: "Two 25 mm squares: the left one (the right one when your material is cut mirrored) is cut without overcut, the other one with your material's overcut. Overcut means the blade cuts a little past the start, so the cut closes for sure.",
        lines: &[
            gl(
                "Both squares hang on at one corner",
                "raise the overcut",
                GuideSetting::Overcut,
            ),
            gl(
                "The square with overcut has a small tail past a corner",
                "lower the overcut",
                GuideSetting::Overcut,
            ),
        ],
    },
    GuideTest {
        number: 8,
        name: "Circles",
        look: "Circles from 1 to 50 mm across. The smallest round one is the smallest hole you can cut.",
        lines: &[gl(
            "Small circles come out flat or torn",
            "lower the speed",
            GuideSetting::Speed,
        )],
    },
    GuideTest {
        number: 9,
        name: "S curve",
        look: "One smooth S, to show how curves come out.",
        lines: &[gl(
            "The curve wobbles or has flat spots",
            "lower the speed",
            GuideSetting::Speed,
        )],
    },
    GuideTest {
        number: 10,
        name: "Force ladder",
        look: "Small squares, each cut at its own force, with its force cut under it. Peel them one by one, from the lowest force up.",
        lines: &[
            gl(
                "The squares at the low end do not come off",
                "use the lowest force whose square came off cleanly with the backing whole",
                GuideSetting::Force,
            ),
            gl(
                "Even the lowest square cuts into the backing",
                "start the ladder lower",
                GuideSetting::Force,
            ),
        ],
    },
];
