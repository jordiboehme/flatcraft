//! The list of Materials: its columns (which ones fit, from
//! the left), the sort, and the text of each cell in the machine's
//! numbers or in grams and mm/s. The rows come from
//! [`flatcraft_engine::materials::rows`]; search and the filters are the
//! engine's ([`flatcraft_engine::materials::RowQuery`]).

use flatcraft_engine::materials::Row;
use flatcraft_materials::facts::{Band, MatTack};
use flatcraft_materials::mapping::{self, Mapping};
use flatcraft_materials::suggest::Confidence;

use super::text;
use crate::ui::metrics;

/// A column of the list, left to right.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Column {
    Brand,
    Product,
    Type,
    YourSetting,
    Suggests,
    Blade,
    Confidence,
    Thickness,
    Backing,
    MatTack,
}

// The columns' widths (fixed sizes, see docs/design/ui-rules.md).
const BRAND_W: f32 = 72.0;
const PRODUCT_W: f32 = 120.0;
const TYPE_W: f32 = 136.0;
/// Type takes the room the other columns leave, up to the longest built-in
/// name.
const TYPE_MAX_W: f32 = 216.0;
const SETTING_W: f32 = 88.0;
/// Room for "50 mm/s · 70 g · 1" with its warning mark.
const SUGGESTS_W: f32 = 104.0;
const BLADE_W: f32 = 40.0;
const CONFIDENCE_W: f32 = 96.0;
const THICKNESS_W: f32 = 72.0;
const BACKING_W: f32 = 56.0;
const MAT_TACK_W: f32 = 64.0;

impl Column {
    /// Every column, left to right: a narrow list drops them from the
    /// right.
    pub const ALL: [Column; 10] = [
        Column::Brand,
        Column::Product,
        Column::Type,
        Column::YourSetting,
        Column::Suggests,
        Column::Blade,
        Column::Confidence,
        Column::Thickness,
        Column::Backing,
        Column::MatTack,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Column::Brand => text::COL_BRAND,
            Column::Product => text::COL_PRODUCT,
            Column::Type => text::COL_TYPE,
            Column::YourSetting => text::COL_YOUR_SETTING,
            Column::Suggests => text::COL_SUGGESTS,
            Column::Blade => text::COL_BLADE,
            Column::Confidence => text::COL_CONFIDENCE,
            Column::Thickness => text::COL_THICKNESS,
            Column::Backing => text::COL_BACKING,
            Column::MatTack => text::COL_MAT_TACK,
        }
    }

    /// What the column shows, for its head's card.
    pub fn hint(self) -> &'static str {
        match self {
            Column::Brand => text::BRAND_COL_HINT,
            Column::Product => text::PRODUCT_COL_HINT,
            Column::Type => text::TYPE_COL_HINT,
            Column::YourSetting => text::YOUR_SETTING_COL_HINT,
            Column::Suggests => text::SUGGESTS_COL_HINT,
            Column::Blade => text::BLADE_COL_HINT,
            Column::Confidence => text::CONFIDENCE_COL_HINT,
            Column::Thickness => text::THICKNESS_COL_HINT,
            Column::Backing => text::BACKING_COL_HINT,
            Column::MatTack => text::MAT_TACK_COL_HINT,
        }
    }

    pub fn width(self) -> f32 {
        match self {
            Column::Brand => BRAND_W,
            Column::Product => PRODUCT_W,
            Column::Type => TYPE_W,
            Column::YourSetting => SETTING_W,
            Column::Suggests => SUGGESTS_W,
            Column::Blade => BLADE_W,
            Column::Confidence => CONFIDENCE_W,
            Column::Thickness => THICKNESS_W,
            Column::Backing => BACKING_W,
            Column::MatTack => MAT_TACK_W,
        }
    }
}

/// The columns that fit a list `width` wide, from the left (at least
/// the first). The detail panel shows every value of the dropped ones.
pub fn visible_columns(width: f32) -> &'static [Column] {
    let gap = metrics::ITEM_SPACING.x;
    let mut used = 0.0;
    let mut n = 0;
    for c in Column::ALL {
        let w = c.width() + if n > 0 { gap } else { 0.0 };
        if used + w > width {
            break;
        }
        used += w;
        n += 1;
    }
    &Column::ALL[..n.max(1)]
}

/// The width of `c` in a list `width` wide that shows `cols`: Type takes
/// the room that is left.
pub fn column_width(c: Column, cols: &[Column], width: f32) -> f32 {
    if c != Column::Type {
        return c.width();
    }
    let gaps = metrics::ITEM_SPACING.x * cols.len().saturating_sub(1) as f32;
    let used: f32 = cols.iter().map(|c| c.width()).sum();
    (TYPE_W + width - used - gaps).clamp(TYPE_W, TYPE_MAX_W)
}

/// The units the values show in.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Units {
    /// The machine's own speed and force numbers.
    #[default]
    Machine,
    /// Grams of force and mm/s of speed, to compare across machines.
    GramsMmS,
}

/// What turns the machine's numbers into grams and mm/s, and words the
/// warning of a clipped suggestion.
#[derive(Debug, Clone, PartialEq)]
pub struct Conv {
    /// The machine model's id ("silhouette-cameo-2"): its start values.
    pub model: String,
    /// The machine model's short name ("Cameo 2").
    pub short: String,
    pub force: Option<Mapping>,
    pub speed: Option<Mapping>,
    /// The machine's word for force ("force", "pressure").
    pub word: String,
    /// The machine's force range.
    pub range: [u8; 2],
}

/// A sort key: `None` sorts last both ways.
#[derive(Debug, Clone, PartialEq, PartialOrd)]
enum Key {
    Text(Option<String>),
    Num(Option<f64>),
}

fn rank<T: PartialEq>(all: &[T], v: &T) -> Option<f64> {
    all.iter().position(|x| x == v).map(|i| i as f64)
}

fn key(row: &Row, by: Column) -> Key {
    let text = |s: Option<&str>| Key::Text(s.map(str::to_lowercase));
    match by {
        Column::Brand => text(row.brand.as_deref()),
        Column::Product => text(row.product.as_deref()),
        Column::Type => text(Some(&row.type_name)),
        Column::YourSetting => Key::Num(row.setting.as_ref().map(|s| f64::from(s.force))),
        Column::Suggests => Key::Num(row.suggestion.as_ref().map(|s| f64::from(s.force))),
        Column::Blade => Key::Num(blade(row).map(f64::from)),
        Column::Confidence => Key::Num(row.suggestion.as_ref().and_then(|s| {
            rank(
                &[
                    Confidence::StartingGuess,
                    Confidence::AFewCuts,
                    Confidence::WellTested,
                    Confidence::DialledIn,
                ],
                &s.confidence,
            )
        })),
        Column::Thickness => Key::Num(row.thickness.as_ref().map(Band::middle)),
        Column::Backing => Key::Num(Some(if row.backing { 1.0 } else { 0.0 })),
        Column::MatTack => Key::Num(rank(&MatTack::ALL, &row.mat_tack)),
    }
}

/// Sorts `rows` by the column `by`, `reverse` for the other way round.
/// Rows without a value go last both ways; equal rows keep their order
/// (the order of [`flatcraft_engine::materials::rows`]: type group,
/// type, brand).
pub fn sort_rows(rows: &mut [Row], by: Column, reverse: bool) {
    rows.sort_by(|a, b| {
        let (ka, kb) = (key(a, by), key(b, by));
        let missing = |k: &Key| matches!(k, Key::Text(None) | Key::Num(None));
        match (missing(&ka), missing(&kb)) {
            (true, true) => std::cmp::Ordering::Equal,
            (true, false) => std::cmp::Ordering::Greater,
            (false, true) => std::cmp::Ordering::Less,
            (false, false) => {
                let o = ka.partial_cmp(&kb).unwrap_or(std::cmp::Ordering::Equal);
                if reverse { o.reverse() } else { o }
            }
        }
    });
}

/// The blade setting a row names: its setting's, else its suggestion's.
fn blade(row: &Row) -> Option<u8> {
    row.setting
        .as_ref()
        .map(|s| s.blade_depth)
        .or_else(|| row.suggestion.as_ref().map(|s| s.blade_depth))
        .flatten()
}

/// "5 · 10 · 1" in the machine's numbers, "50 mm/s · 70 g · 1" in
/// grams and mm/s. `grams` and `mm_s` are used when `conv` cannot
/// translate.
fn values(
    speed: u8,
    force: u8,
    passes: u32,
    units: Units,
    conv: Option<&Conv>,
    fallback: (Option<f64>, Option<f64>),
) -> String {
    match units {
        Units::Machine => format!("{speed} · {force} · {passes}"),
        Units::GramsMmS => {
            let mm_s = conv
                .and_then(|c| c.speed.as_ref())
                .map(|m| m.forward(f64::from(speed)).value)
                .or(fallback.1);
            let grams = conv
                .and_then(|c| c.force.as_ref())
                .map(|m| m.forward(f64::from(force)).value)
                .or(fallback.0);
            let speed = mm_s.map_or_else(|| speed.to_string(), |v| format!("{v:.0} mm/s"));
            let force = grams.map_or_else(|| force.to_string(), |v| format!("{v:.0} g"));
            format!("{speed} · {force} · {passes}")
        }
    }
}

fn band(b: &Band) -> String {
    match *b {
        Band::One(v) => format!("{v:.0} µm"),
        Band::Range([lo, hi]) => format!("{lo:.0}-{hi:.0} µm"),
    }
}

/// The text of a cell.
pub fn cell(row: &Row, col: Column, units: Units, conv: Option<&Conv>) -> String {
    match col {
        Column::Brand => row.brand.clone().unwrap_or_else(|| text::ANY.into()),
        Column::Product => row.product.clone().unwrap_or_else(|| text::NONE.into()),
        Column::Type => row.type_name.clone(),
        Column::YourSetting => row.setting.as_ref().map_or_else(
            || text::NONE.into(),
            |s| values(s.speed, s.force, s.passes, units, conv, (None, None)),
        ),
        Column::Suggests => row.suggestion.as_ref().map_or_else(
            || text::NONE.into(),
            |s| {
                values(
                    s.speed,
                    s.force,
                    s.passes,
                    units,
                    conv,
                    (Some(s.grams), s.speed_mm_s),
                )
            },
        ),
        Column::Blade => blade(row).map_or_else(|| text::NONE.into(), |d| d.to_string()),
        Column::Confidence => row
            .suggestion
            .as_ref()
            .map_or(text::NONE, |s| s.confidence.word())
            .into(),
        Column::Thickness => row
            .thickness
            .as_ref()
            .map_or_else(|| text::NONE.into(), band),
        Column::Backing => if row.backing { text::YES } else { text::NO }.into(),
        Column::MatTack => row.mat_tack.label().into(),
    }
}

/// Why a row's suggestion is out of the machine's reach, for the card
/// of its warning mark; `None` when it is not.
pub fn clip_text(row: &Row, conv: Option<&Conv>) -> Option<String> {
    let clip = row.suggestion.as_ref()?.clip.as_ref()?;
    let c = conv?;
    Some(mapping::clip_text(clip, &c.short, &c.word, c.range))
}
