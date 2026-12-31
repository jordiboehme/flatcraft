//! The About dialog: banner, version, release motto, tagline, support
//! links, credits, a maker quote and the third-party licences. It also
//! holds two easter eggs: the maker quote changes on every opening, and
//! five clicks on the banner send a simulated knife from home along its
//! dotted travel path, cutting the four pieces (the last one is the
//! wordmark) in order before it drives home.

use crate::ui::metrics;
use std::time::{Duration, Instant};

use egui::{Color32, CornerRadius, Pos2, RichText, Sense, TextureHandle, Ui, Vec2};
use flatcraft_core::document::ObjectId;
use flatcraft_path::{PathRef, Toolpath};
use flatcraft_sim::{SimSettings, simulate};
use kurbo::Point;

use super::Action;
use super::groups;
use super::icons::{self, Icon};
use super::rng::XorShift;
use super::theme;
use super::theme::Tokens;

/// The page of the model behind the built-in hand.
pub const DUCTUS_URL: &str = "https://github.com/milar111/Ductus";

/// The release motto under the version. It is set per release.
pub const MOTTO: &str = "I love it when a plan comes together.";

pub const TAGLINE: &str = "Your plotter, leveled up.";

/// The same words as the README under its title.
pub const PITCH: &str = "You bought it, so you're in control: every setting, every cut, on your own computer. Pro results for every plotter. Agents welcome.";

/// [`PITCH`] as the two lines the dialog draws.
pub const PITCH_LINES: [&str; 2] = [
    "You bought it, so you're in control: every setting, every cut, on your own computer.",
    "Pro results for every plotter. Agents welcome.",
];

pub const KOFI_URL: &str = "https://ko-fi.com/V7V31T6CL9";
pub const PAYPAL_URL: &str = "https://paypal.me/jordiboehmelopez";
pub const GITHUB_URL: &str = "https://github.com/jordiboehme/flatcraft";

/// The hover cards of the buttons and links.
pub const KOFI_CARD: &str =
    "Opens Ko-fi in your browser. You can buy me a coffee there, if FlatCraft helps you.";
pub const PAYPAL_CARD: &str =
    "Opens PayPal in your browser. You can support FlatCraft there with any amount.";
pub const GITHUB_CARD: &str =
    "Opens FlatCraft on GitHub in your browser, with the source code and all versions.";
pub const DUCTUS_CARD: &str = "Opens Ductus on GitHub in your browser. FlatCraft writes by hand with it, and you can train it on your own writing.";
pub const IAM_CARD: &str = "Opens the page of the database in your browser: the handwriting of many people. Ductus learned to write from it.";
pub const LICENSES_CARD: &str =
    "Shows the licenses of the fonts, the icons, the handwriting model and the code in FlatCraft.";
pub const BACK_CARD: &str = "Goes back to the credits.";

pub const BUILT_WITH: &str =
    "Built with egui, kurbo, usvg, visioncortex and i_overlay. Set in IBM Plex, icons by Lucide.";
pub const INSPIRED_BY: &str = "Inspired by PrusaSlicer, SolidCraft and ZigZag.";
/// The thanks for the handwriting, as the README says them too.
pub const HANDWRITING_THANKS: &str = "Handwriting stands on the amazing work of Daniel Yordanov (Ductus) and the researchers of the IAM On-Line Handwriting Database. Thank you!";
pub const IAM_URL: &str = "https://fki.tic.heia-fr.ch/databases/iam-on-line-handwriting-database";
/// [`HANDWRITING_THANKS`] as the two lines the dialog draws: the words
/// before the link, the link and its address, the words after it. The space
/// between the two lines is at the start of the second one.
pub const HANDWRITING_LINES: [(&str, &str, &str, &str); 2] = [
    (
        "Handwriting stands on the amazing work of Daniel Yordanov (",
        "Ductus",
        DUCTUS_URL,
        ")",
    ),
    (
        " and the researchers of the ",
        "IAM On-Line Handwriting Database",
        IAM_URL,
        ". Thank you!",
    ),
];
/// The credit line after the heart: "Made with ❤️ for fellow makers by ...".
pub const MADE_WITH: &str = "Made with";
pub const MADE_FOR: &str = "for fellow makers by Jordi Böhme · MPL-2.0 ·";
pub const LICENSES: &str = "Licenses";

/// The maker quotes, word for word, with their authors. One shows per
/// opening, never the same one twice in a row.
pub const QUOTES: [(&str, &str); 9] = [
    ("Every defect gets respect.", "Laura Kampf"),
    ("Failure is always an option.", "Adam Savage"),
    ("Super massive stability stuff.", "Felix Schelhasse"),
    (
        "Maybe a toothbrush helmet isn't the answer, but at least you're asking the question.",
        "Simone Giertz",
    ),
    (
        "You want to make something that the very next morning the minute you wake up you want to run to your shop and look at it.",
        "Jimmy DiResta",
    ),
    ("Words are hard.", "Evan & Katelyn"),
    ("Don't glue yourself to the table.", "Joel Telling"),
    ("Always Be Knolling.", "Tom Sachs"),
    ("Go and make something.", "Ivan Miranda"),
];

/// The quotes a successful Send shows: short enough for a toast, and
/// none that reads wrong after a success.
pub fn send_quotes() -> impl Iterator<Item = &'static (&'static str, &'static str)> {
    QUOTES
        .iter()
        .filter(|(q, _)| q.len() <= SEND_QUOTE_MAX && !NOT_AFTER_A_SEND.contains(q))
}

/// Quotes that read wrong right after a successful Send.
pub const NOT_AFTER_A_SEND: [&str; 1] = ["Failure is always an option."];

/// The longest quote a Send toast shows, in bytes.
pub const SEND_QUOTE_MAX: usize = 40;

/// A quote with its author, for a toast: `"Every defect gets respect."
/// - Laura Kampf`.
pub fn credited((quote, author): &(&str, &str)) -> String {
    format!("\u{201c}{quote}\u{201d} - {author}")
}

/// The third-party crates in the app and their licences, kept in step with
/// `cargo metadata` by the `licenses` test.
pub const THIRD_PARTY: &str = include_str!("../../../../assets/licenses/THIRD-PARTY.txt");

/// The build id: `FLATCRAFT_BUILD` at compile time (a release build sets
/// it), else "dev".
pub const BUILD: &str = flatcraft_engine::debug_report::BUILD;

/// The number of changes after the last release when `build` is a main
/// build id (`main.<N>.<commit>`, set by the main build in release.yml),
/// else `None`.
pub fn main_build_count(build: &str) -> Option<u32> {
    let mut parts = build.split('.');
    let (Some("main"), Some(n), Some(commit), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return None;
    };
    if commit.is_empty() || !commit.chars().all(|c| c.is_ascii_alphanumeric()) {
        return None;
    }
    if n.is_empty() || !n.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    n.parse().ok()
}

/// The app bar's version: "v0.2.0", or "v0.2.0 · main 14" for a main build.
pub fn version_label(version: &str, build: &str) -> String {
    match main_build_count(build) {
        Some(n) => format!("v{version} \u{b7} main {n}"),
        None => format!("v{version}"),
    }
}

/// The hover text of the app bar's version.
pub fn version_hint(version: &str, build: &str) -> String {
    match main_build_count(build) {
        Some(n) => format!(
            "A main build: {n} changes after {version}, not a release. Name the build from Help when you report a bug."
        ),
        None => "About FlatCraft".to_owned(),
    }
}

/// "Version x.y.z (build)".
pub fn version_line() -> String {
    format!("Version {} ({BUILD})", env!("CARGO_PKG_VERSION"))
}

/// Shown on the banner once the knife is home.
pub const END_OF_LINE: &str = "End of line.";
/// The accessible name of the banner.
pub const BANNER_NAME: &str = "FlatCraft banner";
/// Clicks on the banner that start the knife.
pub const BANNER_CLICKS: u32 = 5;
/// How long "End of line." takes to fade in, stays and takes to fade out.
pub const TEXT_FADE_IN: Duration = Duration::from_millis(400);
pub const TEXT_HOLD: Duration = Duration::from_secs(3);
pub const TEXT_FADE_OUT: Duration = Duration::from_millis(600);

/// The banner image (2560 x 800 pixels, drawn on a 1280 x 400 grid).
const BANNER_PNG: &[u8] = include_bytes!("../../../../assets/branding/banner.png");
/// The banner's own coordinate grid (its HTML source).
const BANNER_GRID: Vec2 = Vec2::new(1280.0, 400.0);

// The geometry below is copied from assets/branding/banner.html, in its
// 1280 x 400 space: the cut lines left in the sheet (`class="k-paper"`),
// the dotted travel path, the start dots and the cut order badges. The
// test `knife_geometry_is_the_banner_html` keeps them in step.

/// The knife's home: the home mark at the grid origin, where the dotted
/// travel path starts.
pub const HOME: (f64, f64) = (40.5, 68.0);
/// Where the dotted travel path starts (its first point): home.
pub const TRAVEL_START: (f64, f64) = HOME;
/// The circle (piece 1): centre and radius. Its cut starts and ends at
/// the top, where the travel path meets it.
pub const CIRCLE: (f64, f64, f64) = (160.0, 250.0, 40.0);
/// The square (piece 2): x, y, width, height. The cut starts at x, y.
pub const SQUARE: (f64, f64, f64, f64) = (260.0, 120.0, 80.0, 80.0);
/// The star (piece 3), from its top point.
pub const STAR: [(f64, f64); 10] = [
    (460.0, 210.0),
    (470.8, 238.8),
    (501.6, 240.2),
    (477.5, 259.3),
    (485.7, 289.0),
    (460.0, 272.1),
    (434.3, 289.0),
    (442.5, 259.3),
    (418.4, 240.2),
    (449.2, 238.8),
];
/// The wordmark (piece 4) is the text "FlatCraft" at this x and baseline,
/// in IBM Plex Sans Bold, this size and this letter spacing.
pub const WORDMARK_TEXT: &str = "FlatCraft";
pub const WORDMARK_AT: (f64, f64) = (630.0, 218.0);
pub const WORDMARK_SIZE: f64 = 140.0;
pub const WORDMARK_SPACING: f64 = -2.8;
/// The wordmark's start point as the banner marks it (start dot, badge
/// and end of the travel path): the top left corner of the F.
pub const WORDMARK_START: (f64, f64) = (639.0, 120.0);
/// The outlines of [`WORDMARK_TEXT`], one closed contour per string, in
/// banner units relative to [`WORDMARK_AT`] (y down, baseline at 0). The
/// F comes first and starts at its top left corner; the last t starts at
/// its top, so the way home leaves upwards.
///
/// Made once from `site/assets/fonts/IBMPlexSans-Bold-Latin1.woff2` (the
/// font the banner renders with): fontTools turns it into a TTF, `hb-shape
/// --features=-liga,-clig,-dlig` gives the advances with kerning, every
/// glyph moves on by its advance times 140/1000 plus the -2.8 letter
/// spacing, and the TrueType quadratics are written out as `Q` segments,
/// rounded to 0.01.
pub const WORDMARK: [&str; 11] = [
    "M10.78 -97.72 L75.6 -97.72 L75.6 -78.82 L32.06 -78.82 L32.06 -58.8 L69.16 -58.8 L69.16 -40.04 L32.06 -40.04 L32.06 0 L10.78 0 L10.78 -97.72 Z",
    "M109.34 0 Q98.7 0 93.73 -5.18 Q88.76 -10.36 88.76 -20.16 L88.76 -103.6 L109.48 -103.6 L109.48 -16.1 L118.72 -16.1 L118.72 0 L109.34 0 Z",
    "M182.7 0 Q177.1 0 173.39 -3.5 Q169.68 -7 168.7 -12.88 L167.86 -12.88 Q166.18 -5.74 160.44 -2.03 Q154.7 1.68 146.3 1.68 Q135.24 1.68 129.36 -4.2 Q123.48 -10.08 123.48 -19.74 Q123.48 -31.36 131.95 -37.03 Q140.42 -42.7 154.98 -42.7 L166.6 -42.7 L166.6 -47.32 Q166.6 -52.64 163.8 -55.79 Q161 -58.94 154.42 -58.94 Q148.26 -58.94 144.62 -56.28 Q140.98 -53.62 138.6 -50.26 L126.28 -61.18 Q130.76 -67.76 137.55 -71.47 Q144.34 -75.18 155.96 -75.18 Q171.64 -75.18 179.48 -68.32 Q187.32 -61.46 187.32 -48.3 L187.32 -16.1 L194.18 -16.1 L194.18 0 L182.7 0 Z",
    "M154 -12.74 Q159.18 -12.74 162.89 -14.98 Q166.6 -17.22 166.6 -22.26 L166.6 -30.94 L156.52 -30.94 Q144.34 -30.94 144.34 -22.68 L144.34 -20.58 Q144.34 -16.52 146.86 -14.63 Q149.38 -12.74 154 -12.74 Z",
    "M230.16 0 Q219.38 0 213.85 -5.46 Q208.32 -10.92 208.32 -21.42 L208.32 -57.4 L197.96 -57.4 L197.96 -73.5 L203.14 -73.5 Q207.34 -73.5 208.88 -75.53 Q210.42 -77.56 210.42 -81.34 L210.42 -93.38 L229.04 -93.38 L229.04 -73.5 L243.6 -73.5 L243.6 -57.4 L229.04 -57.4 L229.04 -16.1 L242.48 -16.1 L242.48 0 L230.16 0 Z",
    "M295.82 1.68 Q285.88 1.68 277.9 -1.47 Q269.92 -4.62 264.32 -10.85 Q258.72 -17.08 255.64 -26.39 Q252.56 -35.7 252.56 -48.16 Q252.56 -60.48 255.64 -70.07 Q258.72 -79.66 264.32 -86.17 Q269.92 -92.68 277.9 -96.04 Q285.88 -99.4 295.82 -99.4 Q309.4 -99.4 318.22 -93.87 Q327.04 -88.34 332.36 -76.44 L314.02 -66.92 Q312.06 -73.08 307.93 -76.79 Q303.8 -80.5 295.82 -80.5 Q286.44 -80.5 280.77 -74.41 Q275.1 -68.32 275.1 -56.7 L275.1 -41.02 Q275.1 -29.4 280.77 -23.31 Q286.44 -17.22 295.82 -17.22 Q303.66 -17.22 308.35 -21.49 Q313.04 -25.76 315.28 -31.78 L332.64 -21.7 Q327.18 -10.5 318.29 -4.41 Q309.4 1.68 295.82 1.68 Z",
    "M343.56 0 L343.56 -73.5 L364.28 -73.5 L364.28 -57.54 L364.98 -57.54 Q365.54 -60.62 366.94 -63.49 Q368.34 -66.36 370.65 -68.6 Q372.96 -70.84 376.18 -72.17 Q379.4 -73.5 383.74 -73.5 L387.38 -73.5 L387.38 -54.18 L382.2 -54.18 Q373.1 -54.18 368.69 -51.8 Q364.28 -49.42 364.28 -42.98 L364.28 0 L343.56 0 Z",
    "M449.68 0 Q444.08 0 440.37 -3.5 Q436.66 -7 435.68 -12.88 L434.84 -12.88 Q433.16 -5.74 427.42 -2.03 Q421.68 1.68 413.28 1.68 Q402.22 1.68 396.34 -4.2 Q390.46 -10.08 390.46 -19.74 Q390.46 -31.36 398.93 -37.03 Q407.4 -42.7 421.96 -42.7 L433.58 -42.7 L433.58 -47.32 Q433.58 -52.64 430.78 -55.79 Q427.98 -58.94 421.4 -58.94 Q415.24 -58.94 411.6 -56.28 Q407.96 -53.62 405.58 -50.26 L393.26 -61.18 Q397.74 -67.76 404.53 -71.47 Q411.32 -75.18 422.94 -75.18 Q438.62 -75.18 446.46 -68.32 Q454.3 -61.46 454.3 -48.3 L454.3 -16.1 L461.16 -16.1 L461.16 0 L449.68 0 Z",
    "M420.98 -12.74 Q426.16 -12.74 429.87 -14.98 Q433.58 -17.22 433.58 -22.26 L433.58 -30.94 L423.5 -30.94 Q411.32 -30.94 411.32 -22.68 L411.32 -20.58 Q411.32 -16.52 413.84 -14.63 Q416.36 -12.74 420.98 -12.74 Z",
    "M475.86 -57.4 L465.5 -57.4 L465.5 -73.5 L475.86 -73.5 L475.86 -82.18 Q475.86 -92.82 481.46 -98.21 Q487.06 -103.6 497.84 -103.6 L511.28 -103.6 L511.28 -87.5 L496.58 -87.5 L496.58 -73.5 L511.28 -73.5 L511.28 -57.4 L496.58 -57.4 L496.58 0 L475.86 0 L475.86 -57.4 Z",
    "M525.98 -93.38 L544.6 -93.38 L544.6 -73.5 L559.16 -73.5 L559.16 -57.4 L544.6 -57.4 L544.6 -16.1 L558.04 -16.1 L558.04 0 L545.72 0 Q534.94 0 529.41 -5.46 Q523.88 -10.92 523.88 -21.42 L523.88 -57.4 L513.52 -57.4 L513.52 -73.5 L518.7 -73.5 Q522.9 -73.5 524.44 -75.53 Q525.98 -77.56 525.98 -81.34 L525.98 -93.38 Z",
];
/// The numbered badges 1 to 4 (centres, radius 14). Badge k lights up
/// when the outline of piece k is cut.
pub const BADGES: [(f32, f32); 4] = [(160.0, 186.0), (260.0, 96.0), (460.0, 186.0), (639.0, 96.0)];
const BADGE_RADIUS: f32 = 14.0;
/// "End of line.": its left edge (the grid origin) and vertical centre,
/// in the free mat under the circle and the star, left of the tagline
/// (which starts at x 642).
const TEXT_AT: (f32, f32) = (40.0, 350.0);
const TEXT_RIGHT: f32 = 630.0;

/// Banner units per simulated millimetre.
const UNITS_PER_MM: f64 = 10.0;
/// Every this many millimetres of the simulated axis, one trail point.
const TRAIL_STEP_MM: f64 = 0.4;
/// Animation speeds, blade down and up, in mm (of the banner) per second.
const CUT_SPEED: f64 = 70.0;
const TRAVEL_SPEED: f64 = 220.0;
/// The banner's cut colour (the brand's neon magenta): the knife and its
/// cuts. The banner looks the same in both themes.
const CUT: Color32 = theme::brand::CUT;
/// The banner's paper colour: the ring around the knife tip.
const PAPER: Color32 = theme::brand::PAPER;
const WIDTH: f32 = 560.0;

/// What the dialog shows.
#[derive(Debug, Default)]
pub struct AboutState {
    pub open: bool,
    /// The quote of this opening (index into [`QUOTES`]).
    pub quote: Option<usize>,
    /// The licence list is shown instead of the credits.
    pub licenses: bool,
    /// Banner clicks since the dialog opened or the knife last started.
    pub banner_clicks: u32,
    pub knife: Option<Knife>,
    /// The system asks for reduced motion: the banner's knife does not
    /// run. The window sets it while the dialog shows.
    pub reduce_motion: bool,
}

/// One point of the knife's way, in banner units.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TrailPoint {
    pub at: Pos2,
    /// Seconds from the start of the animation.
    pub secs: f32,
    /// The blade is down on the move into this point.
    pub down: bool,
    /// The piece (0 to 3) being cut or travelled to; `None` on the way
    /// home.
    pub shape: Option<usize>,
}

/// The banner knife: the simulated blade tip and its timing.
#[derive(Debug, Clone)]
pub struct Knife {
    pub started: Instant,
    pub trail: Vec<TrailPoint>,
    /// When the cut of each piece starts and ends, in seconds.
    pub cut_start: [f32; 4],
    pub cut_end: [f32; 4],
    /// When the knife is home.
    pub run_secs: f32,
}

impl Knife {
    fn secs(&self, now: Instant) -> f32 {
        now.saturating_duration_since(self.started).as_secs_f32()
    }

    /// The knife is home.
    pub fn home(&self, now: Instant) -> bool {
        self.secs(now) >= self.run_secs
    }

    /// When everything has faded out.
    pub fn end_secs(&self) -> f32 {
        self.run_secs + (TEXT_FADE_IN + TEXT_HOLD + TEXT_FADE_OUT).as_secs_f32()
    }

    /// Everything has faded out: the banner is back to normal.
    pub fn finished(&self, now: Instant) -> bool {
        self.secs(now) >= self.end_secs()
    }

    /// The opacity of "End of line.": 0 until the knife is home, then it
    /// fades in, stays and fades out.
    pub fn text_alpha(&self, now: Instant) -> f32 {
        let t = self.secs(now) - self.run_secs;
        let fade_in = TEXT_FADE_IN.as_secs_f32();
        let hold = TEXT_HOLD.as_secs_f32();
        let out = TEXT_FADE_OUT.as_secs_f32();
        if t < 0.0 {
            0.0
        } else if t < fade_in {
            t / fade_in
        } else if t < fade_in + hold {
            1.0
        } else {
            (1.0 - (t - fade_in - hold) / out).clamp(0.0, 1.0)
        }
    }

    /// The opacity of the cut lines and the lit badges: full until the
    /// text fades out, then they fade out with it.
    pub fn trail_alpha(&self, now: Instant) -> f32 {
        let t = self.secs(now) - self.run_secs;
        if t < (TEXT_FADE_IN + TEXT_HOLD).as_secs_f32() {
            1.0
        } else {
            self.text_alpha(now)
        }
    }

    /// The trail up to `secs`, ending at the knife's position then.
    pub fn trail_at(&self, secs: f32) -> Vec<TrailPoint> {
        let mut out = Vec::new();
        for (i, p) in self.trail.iter().enumerate() {
            if p.secs <= secs {
                out.push(*p);
                continue;
            }
            if let Some(prev) = i.checked_sub(1).map(|j| self.trail[j]) {
                let f = (secs - prev.secs) / (p.secs - prev.secs).max(1e-6);
                out.push(TrailPoint {
                    at: prev.at.lerp(p.at, f.clamp(0.0, 1.0)),
                    secs,
                    ..*p
                });
            }
            break;
        }
        out
    }
}

impl AboutState {
    /// Opens the dialog with a quote other than the last one.
    pub fn open(&mut self, rng: &mut XorShift) {
        let quote = match self.quote {
            Some(last) => (last + 1 + rng.below(QUOTES.len() - 1)) % QUOTES.len(),
            None => rng.below(QUOTES.len()),
        };
        *self = Self {
            open: true,
            quote: Some(quote),
            ..Self::default()
        };
    }

    pub fn close(&mut self) {
        self.open = false;
        self.licenses = false;
        self.banner_clicks = 0;
        self.knife = None;
    }

    /// One click on the banner; the fifth starts the knife.
    pub fn click_banner(&mut self, now: Instant) {
        if self.reduce_motion {
            return;
        }
        self.banner_clicks += 1;
        if self.banner_clicks >= BANNER_CLICKS {
            self.banner_clicks = 0;
            self.knife = Some(knife(now));
        }
    }
}

fn mm((x, y): (f64, f64)) -> Point {
    Point::new(x / UNITS_PER_MM, y / UNITS_PER_MM)
}

/// The outlines as closed rings in mm with the piece (0 to 3) each one
/// belongs to, in cut order. Each ring starts (and ends) where the travel
/// path meets it; the wordmark (piece 4, index 3) is several rings.
pub fn outlines() -> Vec<(usize, Vec<Point>)> {
    let (cx, cy, r) = CIRCLE;
    let circle = (0..=96)
        .map(|i| {
            // From the top, clockwise on the screen.
            let a = std::f64::consts::TAU * f64::from(i) / 96.0 - std::f64::consts::FRAC_PI_2;
            mm((cx + r * a.cos(), cy + r * a.sin()))
        })
        .collect();
    let (x, y, w, h) = SQUARE;
    let square = [(x, y), (x + w, y), (x + w, y + h), (x, y + h), (x, y)]
        .into_iter()
        .map(mm)
        .collect();
    let star = STAR.iter().chain(STAR.first()).copied().map(mm).collect();
    let mut out = vec![(0, circle), (1, square), (2, star)];
    out.extend(wordmark().into_iter().map(|ring| (3, ring)));
    out
}

/// The wordmark's contours, flattened, in mm.
fn wordmark() -> Vec<Vec<Point>> {
    WORDMARK
        .iter()
        .map(|d| {
            let mut path = kurbo::BezPath::from_svg(d).unwrap_or_default();
            path.apply_affine(kurbo::Affine::translate(WORDMARK_AT));
            let mut ring = Vec::new();
            // 0.05 banner units: well under a pixel of the dialog.
            flatcraft_path::flatten::lines(path, 0.05, |el| match el {
                kurbo::PathEl::MoveTo(p) | kurbo::PathEl::LineTo(p) => ring.push(mm((p.x, p.y))),
                kurbo::PathEl::ClosePath => {
                    if let Some(&first) = ring.first()
                        && ring.last() != Some(&first)
                    {
                        ring.push(first);
                    }
                }
                _ => {}
            });
            ring
        })
        .collect()
}

/// Simulates a 0.25 mm drag knife: from home along the dotted travel path
/// to each piece in turn (flatcraft_sim does the cuts and the travel
/// between them), then up from the end of the wordmark and home along
/// the top of the mat.
pub fn knife(now: Instant) -> Knife {
    let rings = outlines();
    let paths: Vec<Toolpath> = rings
        .iter()
        .enumerate()
        .map(|(i, (_, points))| {
            Toolpath::new(
                points.clone(),
                true,
                PathRef {
                    object: ObjectId(i as u64),
                    path_index: 0,
                },
            )
        })
        .collect();
    let piece = |toolpath: usize| rings.get(toolpath).map(|r| r.0);
    let start = mm(TRAVEL_START);
    let trace = simulate(&paths, start, &SimSettings::float(0.25));
    let samples: Vec<_> = trace.iter().flat_map(|t| &t.samples).collect();

    let to_banner = |p: Point| Pos2::new((p.x * UNITS_PER_MM) as f32, (p.y * UNITS_PER_MM) as f32);
    let mut trail = vec![TrailPoint {
        at: to_banner(mm(HOME)),
        secs: 0.0,
        down: false,
        shape: None,
    }];
    let mut secs = 0.0f64;
    let mut last = mm(HOME);
    let travel_to = |trail: &mut Vec<TrailPoint>, secs: &mut f64, last: &mut Point, p: Point| {
        *secs += last.distance(p) / TRAVEL_SPEED;
        *last = p;
        trail.push(TrailPoint {
            at: to_banner(p),
            secs: *secs as f32,
            down: false,
            shape: None,
        });
    };
    if start != last {
        travel_to(&mut trail, &mut secs, &mut last, start);
    }
    // Along the simulation: time by the axis travel, blade down slower.
    let mut prev_t = samples.first().map_or(0.0, |s| s.t_mm);
    let mut kept_t = f64::NEG_INFINITY;
    for (i, s) in samples.iter().enumerate() {
        let speed = if s.down { CUT_SPEED } else { TRAVEL_SPEED };
        secs += (s.t_mm - prev_t) / speed;
        prev_t = s.t_mm;
        let run = |n: &&flatcraft_sim::Sample| n.down != s.down || n.toolpath != s.toolpath;
        // The first and the last sample of a run (blade down or up, one
        // contour) stay, so a cut starts and ends where it really does.
        let changed = i
            .checked_sub(1)
            .and_then(|j| samples.get(j))
            .is_some_and(run);
        let end = samples.get(i + 1).is_none_or(run);
        if s.t_mm - kept_t < TRAIL_STEP_MM && !changed && !end {
            continue;
        }
        kept_t = s.t_mm;
        trail.push(TrailPoint {
            at: to_banner(s.tip),
            secs: secs as f32,
            down: s.down,
            shape: piece(s.toolpath),
        });
    }
    last = samples.last().map_or(start, |s| s.axis);
    let turn = Point::new(last.x, mm(HOME).y);
    travel_to(&mut trail, &mut secs, &mut last, turn);
    travel_to(&mut trail, &mut secs, &mut last, mm(HOME));

    let mut cut_start = [f32::INFINITY; 4];
    let mut cut_end = [0.0f32; 4];
    for p in trail.iter().filter(|p| p.down) {
        if let Some(k) = p.shape.filter(|k| *k < 4) {
            cut_start[k] = cut_start[k].min(p.secs);
            cut_end[k] = cut_end[k].max(p.secs);
        }
    }
    Knife {
        started: now,
        trail,
        cut_start,
        cut_end,
        run_secs: secs as f32,
    }
}

/// The banner as a texture, decoded and halved once per context.
fn banner_texture(ctx: &egui::Context) -> TextureHandle {
    let id = egui::Id::unique("flatcraft-about-banner");
    if let Some(tex) = ctx.data(|d| d.get_temp::<TextureHandle>(id)) {
        return tex;
    }
    let image = match tiny_skia::Pixmap::decode_png(BANNER_PNG) {
        Ok(p) => halve(p.width() as usize, p.height() as usize, p.data()),
        // The PNG is built in, so this does not happen; a flat teal keeps
        // the layout.
        Err(_) => egui::ColorImage::filled([2, 1], super::theme::brand::MAT),
    };
    let tex = ctx.load_texture("flatcraft-banner", image, egui::TextureOptions::LINEAR);
    ctx.data_mut(|d| d.insert_temp(id, tex.clone()));
    tex
}

/// Halves premultiplied RGBA with a 2x2 box filter, so the 2.3x shrink in
/// the dialog does not alias.
fn halve(w: usize, h: usize, rgba: &[u8]) -> egui::ColorImage {
    let (hw, hh) = ((w / 2).max(1), (h / 2).max(1));
    let mut out = vec![0u8; hw * hh * 4];
    for y in 0..hh {
        for x in 0..hw {
            for c in 0..4 {
                let px = |dx: usize, dy: usize| {
                    let (sx, sy) = ((2 * x + dx).min(w - 1), (2 * y + dy).min(h - 1));
                    u32::from(rgba[(sy * w + sx) * 4 + c])
                };
                let sum = px(0, 0) + px(1, 0) + px(0, 1) + px(1, 1);
                out[(y * hw + x) * 4 + c] = ((sum + 2) / 4) as u8;
            }
        }
    }
    egui::ColorImage::from_rgba_premultiplied([hw, hh], &out)
}

/// Lays a row out centred: a row whose width changed is measured and the
/// frame is laid out again (`request_discard`), so it never shows off-centre.
fn centered_row(ui: &mut Ui, id: &str, add: impl FnOnce(&mut Ui)) {
    let key = ui.scope_id().with(id);
    let width: f32 = ui.data(|d| d.get_temp(key)).unwrap_or(0.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = metrics::SPACE_4;
        ui.add_space(((ui.available_width() - width) / 2.0).max(0.0));
        let start = ui.cursor().min.x;
        add(ui);
        let used = ui.min_rect().right() - start;
        if (used - width).abs() > 0.5 {
            ui.data_mut(|d| d.insert_temp(key, used));
            // Lay the frame out again with the measured width.
            ui.ctx().request_discard("centred row measured");
        }
    });
}

/// Draws the dialog while it is open. `now` drives the knife.
pub fn show(
    ctx: &egui::Context,
    st: &mut AboutState,
    t: &Tokens,
    now: Instant,
    actions: &mut Vec<Action>,
) {
    if !st.open {
        return;
    }
    let frame = egui::Frame::popup(&ctx.global_style())
        .inner_margin(0)
        .fill(t.panel);
    let radius = frame.corner_radius;
    let modal = egui::Modal::new(egui::Id::unique("flatcraft-about"))
        .frame(frame)
        .show(ctx, |ui| {
            ui.set_width(WIDTH);
            if st.licenses {
                licenses(ui, st);
            } else {
                banner(ui, st, radius, now);
                egui::Frame::new()
                    .inner_margin(egui::Margin::symmetric(
                        metrics::SPACE_24 as i8,
                        metrics::WINDOW_PAD as i8,
                    ))
                    .show(ui, |ui| credits(ui, st, t, actions));
            }
        });
    if modal.should_close() {
        st.close();
    }
}

fn banner(ui: &mut Ui, st: &mut AboutState, radius: CornerRadius, now: Instant) {
    let tex = banner_texture(ui.ctx());
    let size = Vec2::new(WIDTH, WIDTH * BANNER_GRID.y / BANNER_GRID.x);
    let top = CornerRadius {
        nw: radius.nw,
        ne: radius.ne,
        sw: 0,
        se: 0,
    };
    let resp = ui.add(
        egui::Image::from_texture(egui::load::SizedTexture::new(tex.id(), size))
            .corner_radius(top)
            .sense(Sense::click())
            .alt_text(BANNER_NAME),
    );
    if resp.clicked() {
        st.click_banner(now);
    }
    if st.knife.as_ref().is_some_and(|k| k.finished(now)) {
        // Faded out: the banner is back to normal and asks for no frames.
        st.knife = None;
    }
    let Some(knife) = &st.knife else {
        return;
    };
    // Frames only while something moves or fades.
    ui.ctx().request_repaint();
    let rect = resp.rect;
    let scale = rect.width() / BANNER_GRID.x;
    let to_screen =
        |p: Pos2| rect.min + Vec2::new(p.x / BANNER_GRID.x, p.y / BANNER_GRID.y) * rect.size();
    let secs = now.saturating_duration_since(knife.started).as_secs_f32();
    let fade = knife.trail_alpha(now);
    let painter = ui.painter_at(rect);
    let cut = egui::Stroke::new(2.0, CUT.gamma_multiply(fade));
    let travel = egui::Stroke::new(1.0, CUT.gamma_multiply(0.35 * fade));
    let trail = knife.trail_at(secs);
    // Runs of the same kind (cut or travel) become one line each.
    let mut i = 1;
    while i < trail.len() {
        let down = trail[i].down;
        let mut line = vec![to_screen(trail[i - 1].at)];
        while i < trail.len() && trail[i].down == down {
            line.push(to_screen(trail[i].at));
            i += 1;
        }
        painter.add(super::lines::line(
            line,
            false,
            if down { cut } else { travel },
        ));
    }
    for (k, &(x, y)) in BADGES.iter().enumerate() {
        if knife.cut_end[k] <= secs {
            let c = to_screen(Pos2::new(x, y));
            painter.circle_filled(c, BADGE_RADIUS * scale, CUT.gamma_multiply(0.45 * fade));
            painter.circle_stroke(
                c,
                BADGE_RADIUS * scale + 1.0,
                egui::Stroke::new(2.0, CUT.gamma_multiply(fade)),
            );
        }
    }
    if !knife.home(now)
        && let Some(tip) = trail.last()
    {
        let p = to_screen(tip.at);
        painter.circle_filled(p, 4.0, CUT);
        painter.circle_stroke(p, 6.0, egui::Stroke::new(1.0, PAPER));
    }
    let alpha = knife.text_alpha(now);
    if alpha > 0.0 {
        // Left-aligned and vertically centred on TEXT_AT, in a band that
        // ends before the tagline starts.
        let left_mid = to_screen(Pos2::new(TEXT_AT.0, TEXT_AT.1));
        let right = to_screen(Pos2::new(TEXT_RIGHT, TEXT_AT.1)).x;
        let band = egui::Rect::from_min_max(
            left_mid - Vec2::new(0.0, 20.0),
            Pos2::new(right, left_mid.y + 20.0),
        );
        let builder = egui::UiBuilder::new()
            .max_rect(band)
            .layout(egui::Layout::left_to_right(egui::Align::Center));
        ui.scope_builder(builder, |ui| {
            ui.add(
                egui::Label::new(
                    RichText::new(END_OF_LINE)
                        .font(metrics::display())
                        .color(CUT.gamma_multiply(alpha)),
                )
                .selectable(false),
            );
        });
    }
}

fn credits(ui: &mut Ui, st: &mut AboutState, t: &Tokens, actions: &mut Vec<Action>) {
    ui.vertical_centered(|ui| {
        ui.label(RichText::new("FlatCraft").font(metrics::display()));
        ui.label(RichText::new(version_line()).color(t.text_dim));
        ui.label(RichText::new(MOTTO).italics().color(t.cut_ink));
        ui.add_space(metrics::SPACE_8);
        ui.label(RichText::new(TAGLINE).font(metrics::title()));
        for line in PITCH_LINES {
            ui.label(line);
        }
        ui.add_space(metrics::SPACE_8);
    });
    centered_row(ui, "buttons", |ui| {
        let (fill, ink) = t.cut_button();
        for (name, url, card) in [
            ("Ko-fi", KOFI_URL, KOFI_CARD),
            ("PayPal", PAYPAL_URL, PAYPAL_CARD),
        ] {
            let support = egui::Button::new(RichText::new(name).color(ink)).fill(fill);
            let r = ui.add(support);
            groups::card(&r, name, card, None, false);
            if r.clicked() {
                actions.push(Action::OpenUrl(url.to_string()));
            }
        }
        let r = ui.button("GitHub");
        groups::card(&r, "GitHub", GITHUB_CARD, None, false);
        if r.clicked() {
            actions.push(Action::OpenUrl(GITHUB_URL.to_string()));
        }
    });
    ui.add_space(metrics::SPACE_8);
    let small = |s: &str| {
        RichText::new(s)
            .font(metrics::secondary())
            .color(t.text_dim)
    };
    ui.vertical_centered(|ui| {
        ui.label(small(BUILT_WITH));
        ui.label(small(INSPIRED_BY));
    });
    ui.scope(|ui| {
        // The two lines of one sentence sit as close as the lines above.
        ui.spacing_mut().item_spacing.y = 0.0;
        for (row, (before, link, url, after)) in HANDWRITING_LINES.into_iter().enumerate() {
            centered_row(ui, ["thanks-1", "thanks-2"][row], |ui| {
                // The words bring their own spaces.
                ui.spacing_mut().item_spacing.x = 0.0;
                ui.label(small(before));
                let r = ui.link(RichText::new(link).font(metrics::secondary()));
                groups::card(&r, link, [DUCTUS_CARD, IAM_CARD][row], None, false);
                if r.clicked() {
                    actions.push(Action::OpenUrl(url.to_string()));
                }
                ui.label(small(after));
            });
        }
    });
    centered_row(ui, "made-with", |ui| {
        ui.label(small(MADE_WITH));
        let heart = icons::texture_colored(ui.ctx(), Icon::Heart, metrics::ICON_SMALL, t.cut_ink);
        ui.add(
            egui::Image::from_texture(egui::load::SizedTexture::new(
                heart.id(),
                Vec2::splat(metrics::ICON_SMALL),
            ))
            .alt_text("❤️"),
        );
        ui.label(small(MADE_FOR));
        let r = ui.link(RichText::new(LICENSES).font(metrics::secondary()));
        groups::card(&r, LICENSES, LICENSES_CARD, None, false);
        if r.clicked() {
            st.licenses = true;
        }
    });
    if let Some((quote, author)) = st.quote.and_then(|i| QUOTES.get(i)) {
        ui.add_space(metrics::SPACE_12);
        ui.vertical_centered(|ui| {
            ui.label(RichText::new(format!("\u{201c}{quote}\u{201d}")).italics());
            ui.label(RichText::new(format!("- {author}")).color(t.text_dim));
        });
    }
}

fn licenses(ui: &mut Ui, st: &mut AboutState) {
    egui::Frame::new()
        .inner_margin(egui::Margin::same(metrics::WINDOW_PAD as i8))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                let r = ui.button("Back");
                groups::card(&r, "Back", BACK_CARD, None, false);
                if r.clicked() {
                    st.licenses = false;
                }
                ui.label(RichText::new("Third-party licenses").font(metrics::title()));
            });
            ui.add_space(metrics::SPACE_8);
            egui::ScrollArea::vertical()
                .max_height(420.0)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    ui.label(
                        RichText::new(THIRD_PARTY)
                            .monospace()
                            .size(metrics::TEXT_SMALL),
                    );
                });
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn main_build_count_reads_the_main_build_id() {
        assert_eq!(main_build_count("main.14.6a7ac1f"), Some(14));
        assert_eq!(main_build_count("main.0.6a7ac1f"), Some(0));
        for not_main in [
            "dev",
            "6a7ac1f",
            "main.x.abc",
            "main.",
            "main..abc",
            "main.14.",
            "main.14",
        ] {
            assert_eq!(main_build_count(not_main), None, "{not_main}");
        }
    }

    #[test]
    fn version_label_marks_a_main_build() {
        assert_eq!(
            version_label("0.2.0", "main.14.6a7ac1f"),
            "v0.2.0 \u{b7} main 14"
        );
        assert_eq!(version_label("0.2.0", "dev"), "v0.2.0");
        assert_eq!(version_label("0.2.0", "6a7ac1f"), "v0.2.0");
    }

    #[test]
    fn version_hint_explains_a_main_build() {
        assert_eq!(
            version_hint("0.2.0", "main.14.6a7ac1f"),
            "A main build: 14 changes after 0.2.0, not a release. Name the build from Help when you report a bug."
        );
        assert_eq!(version_hint("0.2.0", "dev"), "About FlatCraft");
    }

    /// A successful Send always has a quote to show, never one that reads
    /// wrong after a success.
    #[test]
    fn send_quotes_are_never_empty_and_fit_a_success() {
        let quotes: Vec<_> = send_quotes().collect();
        assert!(quotes.len() >= 3, "{quotes:?}");
        for (q, _) in &quotes {
            assert!(!NOT_AFTER_A_SEND.contains(q), "{q}");
            assert!(q.len() <= SEND_QUOTE_MAX);
        }
        assert!(!quotes.iter().any(|(q, _)| q.contains("Failure")));
    }

    /// The wordmark contours belong to [`WORDMARK_SIZE`] and
    /// [`WORDMARK_SPACING`]: a size or spacing change without new contours
    /// fails here. IBM Plex Sans Bold, in font units (1000 per em): the
    /// advances of "FlatCraft" as `hb-shape --features=-liga,-clig,-dlig`
    /// gives them, the cap height (the F's top), the F's left side bearing
    /// and the t's right side bearing (fontTools, `hmtx` and `glyf`).
    #[test]
    fn the_wordmark_outline_fits_its_size_and_spacing() {
        const ADVANCES: [f64; 9] = [
            585.0, 303.0, 563.0, 383.0, 651.0, 390.0, 569.0, 361.0, 383.0,
        ];
        const CAP_HEIGHT: f64 = 698.0;
        const F_LEFT_BEARING: f64 = 77.0;
        const T_RIGHT_BEARING: f64 = 34.0;
        assert_eq!(ADVANCES.len(), WORDMARK_TEXT.chars().count());
        let unit = WORDMARK_SIZE / 1000.0;
        let boxes: Vec<kurbo::Rect> = WORDMARK
            .iter()
            .map(|d| kurbo::Shape::bounding_box(&kurbo::BezPath::from_svg(d).unwrap()))
            .collect();
        let all = boxes.iter().copied().reduce(|a, b| a.union(b)).unwrap();
        // The contours are rounded to 0.01.
        let near = |got: f64, want: f64, what: &str| {
            assert!((got - want).abs() <= 0.011, "{what}: {got} vs {want}");
        };
        near(boxes[0].y0, -CAP_HEIGHT * unit, "the F's top");
        near(all.x0, F_LEFT_BEARING * unit, "the left edge");
        // Every glyph moves on by its advance and the letter spacing; the
        // last t ends its right side bearing before its advance does.
        let gaps = (ADVANCES.len() - 1) as f64;
        let end = ADVANCES.iter().sum::<f64>() * unit + gaps * WORDMARK_SPACING;
        near(all.x1, end - T_RIGHT_BEARING * unit, "the right edge");
    }

    #[test]
    fn quotes_change_on_every_opening() {
        let mut rng = XorShift::new(3);
        let mut st = AboutState::default();
        let mut last = None;
        for _ in 0..200 {
            st.open(&mut rng);
            let q = st.quote.unwrap();
            assert!(q < QUOTES.len());
            assert_ne!(Some(q), last);
            last = Some(q);
        }
    }

    #[test]
    fn knife_cuts_the_shapes_in_order_and_ends_home() {
        let k = knife(Instant::now());
        // Piece k is cut completely before piece k + 1 starts.
        for w in 0..3 {
            assert!(k.cut_start[w] < k.cut_end[w], "{k:?}");
            assert!(k.cut_end[w] < k.cut_start[w + 1], "piece {w}");
        }
        assert!(k.cut_start[3] < k.cut_end[3]);
        // The wordmark is cut: blade-down points run along every contour.
        let cut: Vec<Pos2> = k
            .trail
            .iter()
            .filter(|p| p.down && p.shape == Some(3))
            .map(|p| p.at)
            .collect();
        let rings = wordmark();
        assert_eq!(rings.len(), WORDMARK.len());
        for ring in &rings {
            for p in ring.iter().step_by(4) {
                let at = Pos2::new((p.x * UNITS_PER_MM) as f32, (p.y * UNITS_PER_MM) as f32);
                let near = cut.iter().map(|c| c.distance(at)).fold(f32::MAX, f32::min);
                // The tip trails the axis by 0.25 mm (2.5 banner units).
                assert!(near < 6.0, "wordmark point {at:?} not cut ({near})");
            }
        }
        // The knife starts at home, on the dotted path, the blade up.
        let first = k.trail[0];
        assert_eq!(first.at, Pos2::new(HOME.0 as f32, HOME.1 as f32));
        let start = TRAVEL_START;
        assert_eq!(first.at, Pos2::new(start.0 as f32, start.1 as f32));
        assert!(!k.trail[1].down);
        // Home at the end, the blade up.
        let end = k.trail.last().unwrap();
        assert_eq!(end.at, Pos2::new(HOME.0 as f32, HOME.1 as f32));
        assert!(!end.down);
        assert!((end.secs - k.run_secs).abs() < 1e-3);
        assert!(k.trail.windows(2).all(|w| w[0].secs <= w[1].secs));
    }

    #[test]
    fn every_cut_ends_as_a_cut() {
        let k = knife(Instant::now());
        // The simulation's last blade-down point of each piece, unthinned.
        let rings = outlines();
        let paths: Vec<Toolpath> = rings
            .iter()
            .map(|(_, p)| {
                Toolpath::new(
                    p.clone(),
                    true,
                    PathRef {
                        object: ObjectId(0),
                        path_index: 0,
                    },
                )
            })
            .collect();
        let trace = simulate(&paths, mm(TRAVEL_START), &SimSettings::float(0.25)).unwrap();
        for piece in 0..4 {
            let last = trace
                .samples
                .iter()
                .rfind(|s| s.down && rings[s.toolpath].0 == piece)
                .unwrap();
            let want = Pos2::new(
                (last.tip.x * UNITS_PER_MM) as f32,
                (last.tip.y * UNITS_PER_MM) as f32,
            );
            let drawn = k
                .trail
                .iter()
                .rfind(|p| p.down && p.shape == Some(piece))
                .unwrap();
            assert_eq!(drawn.at, want, "piece {piece}");
            // The next point is travel: the cut is not drawn on into it.
            let i = k.trail.iter().position(|p| p == drawn).unwrap();
            assert!(!k.trail[i + 1].down, "piece {piece}");
        }
    }

    #[test]
    fn end_of_line_fades_in_and_out() {
        let t0 = Instant::now();
        let k = knife(t0);
        let at = |s: f32| t0 + Duration::from_secs_f32(s);
        assert_eq!(k.text_alpha(at(k.run_secs - 0.1)), 0.0);
        assert!(k.text_alpha(at(k.run_secs + 0.2)) > 0.0);
        assert!(k.text_alpha(at(k.run_secs + 0.2)) < 1.0);
        assert_eq!(k.text_alpha(at(k.run_secs + 2.0)), 1.0);
        assert_eq!(k.trail_alpha(at(k.run_secs + 2.0)), 1.0);
        assert!(k.text_alpha(at(k.end_secs() - 0.1)) < 0.5);
        assert!(!k.finished(at(k.end_secs() - 0.1)));
        assert_eq!(k.text_alpha(at(k.end_secs() + 0.01)), 0.0);
        assert!(k.finished(at(k.end_secs() + 0.01)));
        // About 3 s of text, after a run of a few seconds.
        assert!((2.0..8.0).contains(&k.run_secs), "{}", k.run_secs);
    }

    /// The constants are the banner's own geometry. The markup is read
    /// through its stable hooks (classes, `d` values, transforms and
    /// shape attributes), never through colours.
    #[test]
    fn knife_geometry_is_the_banner_html() {
        let html = include_str!("../../../../assets/branding/banner.html");
        let n = |v: f64| format!("{v}");
        // The element that starts with `open`, up to its first `</g>`.
        let group = |open: &str| {
            let i = html.find(open).unwrap_or_else(|| panic!("no {open}"));
            let j = html[i..].find("</g>").unwrap() + i;
            &html[i..j]
        };
        assert!(html.contains(&format!(
            r#"viewBox="0 0 {} {}""#,
            BANNER_GRID.x, BANNER_GRID.y
        )));

        // Home: the home mark at the grid origin, where the travel starts.
        let home = format!(r#"<circle cx="{}" cy="{}" r="7"/>"#, n(HOME.0), n(HOME.1));
        assert!(html.contains(&home), "{home}");

        // The dotted travel path: home, then the start of each piece.
        let starts = [
            (CIRCLE.0, CIRCLE.1 - CIRCLE.2),
            (SQUARE.0, SQUARE.1),
            STAR[0],
            WORDMARK_START,
        ];
        let mut d = format!("M{} {}", n(TRAVEL_START.0), n(TRAVEL_START.1));
        for (x, y) in starts {
            d += &format!(" L{} {}", n(x), n(y));
        }
        let travel = format!(r#"<path d="{d}" fill="none" class="k-mat-line""#);
        assert!(html.contains(&travel), "{travel}");

        // The start dots.
        let dots = group(r#"<g class="f-paper">"#);
        for (x, y) in starts {
            let want = format!(r#"<circle cx="{}" cy="{}" r="4.5"/>"#, n(x), n(y));
            assert!(dots.contains(&want), "{want}");
        }

        // The cut lines left in the sheet: the outlines the knife cuts.
        let sheet = group(r#"<g fill="none" class="k-paper""#);
        let (cx, cy, r) = CIRCLE;
        let (x, y, w, h) = SQUARE;
        let star: Vec<String> = STAR
            .iter()
            .map(|p| format!("{},{}", n(p.0), n(p.1)))
            .collect();
        for want in [
            format!(r#"<circle cx="{}" cy="{}" r="{}"/>"#, n(cx), n(cy), n(r)),
            format!(
                r#"<rect x="{}" y="{}" width="{}" height="{}"/>"#,
                n(x),
                n(y),
                n(w),
                n(h)
            ),
            format!(r#"<polygon points="{}"/>"#, star.join(" ")),
            format!(
                r#"<text x="{}" y="{}" font-family="IBM Plex Sans" font-weight="700" font-size="{}" letter-spacing="{}">{WORDMARK_TEXT}</text>"#,
                n(WORDMARK_AT.0),
                n(WORDMARK_AT.1),
                n(WORDMARK_SIZE),
                n(WORDMARK_SPACING)
            ),
        ] {
            assert!(sheet.contains(&want), "{want}");
        }

        // The wordmark outline starts at the F's top left corner, which
        // the banner marks with the start dot (radius 4.5) and the fresh
        // cut along its top edge.
        let rings = wordmark();
        let f = rings[0][0];
        let (fx, fy) = (f.x * UNITS_PER_MM, f.y * UNITS_PER_MM);
        let off = (fx - WORDMARK_START.0).hypot(fy - WORDMARK_START.1);
        assert!(off < 4.5, "wordmark starts at {fx}, {fy}");
        let fresh = format!(r#"<path d="M{} {:.1} H"#, n(WORDMARK_START.0), fy);
        assert!(html.contains(&fresh), "{fresh}");
        // Its contours stay inside the wordmark's line box.
        let em = WORDMARK_SIZE;
        for ring in &rings {
            for p in ring {
                let (px, py) = (p.x * UNITS_PER_MM, p.y * UNITS_PER_MM);
                assert!(
                    (WORDMARK_AT.0..WORDMARK_AT.0 + 5.0 * em).contains(&px),
                    "{px}"
                );
                assert!(
                    (WORDMARK_AT.1 - em..WORDMARK_AT.1 + 0.3 * em).contains(&py),
                    "{py}"
                );
            }
        }

        // The cut order badges, centred above each start point.
        for (x, y) in BADGES {
            let want = format!(r#"<g transform="translate({x} {y})"><circle r="{BADGE_RADIUS}""#);
            assert!(html.contains(&want), "{want}");
        }
    }

    #[test]
    fn the_pitch_lines_make_the_pitch() {
        assert_eq!(PITCH_LINES.join(" "), PITCH);
    }

    #[test]
    fn no_em_dash_in_the_dialog() {
        let mut all = vec![
            MOTTO,
            TAGLINE,
            PITCH,
            PITCH_LINES[0],
            PITCH_LINES[1],
            BUILT_WITH,
            INSPIRED_BY,
            HANDWRITING_THANKS,
            HANDWRITING_LINES[0].0,
            HANDWRITING_LINES[1].0,
            MADE_WITH,
            MADE_FOR,
            LICENSES,
            END_OF_LINE,
            THIRD_PARTY,
        ];
        for (q, a) in QUOTES {
            all.push(q);
            all.push(a);
        }
        for s in all {
            assert!(!s.contains('\u{2014}'), "{s}");
        }
    }
}
