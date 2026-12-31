//! The mats of the brands, and what was measured of mats and plotters: where
//! the zero of a mat is printed, how large its parts are, and where the zero
//! of a plotter lands on a mat.
//!
//! Two sources: `lining-up/shipped.toml`, compiled into the app, and the
//! person's own mats and values in [`MATS_FILE`]. The person's go first.
//! [`ProfileStore`](crate::ProfileStore) holds both and is the way in.

use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::profile::{MAX_SIZE_MM, Media, MediaKind};

mod apply;
pub use apply::{Check, PlotterZero};

/// The file in the user preset folder with the person's own mats and values.
pub const MATS_FILE: &str = "mats.toml";

/// The id prefix of a mat of the catalogue in a plotter's list of mats:
/// `mat:<mat type id>`. No preset ever gets such a mat from the catalogue; one
/// that a person wrote into a preset file by hand is a mat of that preset.
pub const CATALOGUE_PREFIX: &str = "mat:";

/// Ids of the person's own mats start with this, those of shipped mats
/// never do, so an update cannot take the id of an own mat.
const OWN_PREFIX: &str = "own-";

/// The shipped mats and values, as text.
#[doc(hidden)]
pub const SHIPPED: &str = include_str!("../lining-up/shipped.toml");

const MM_PER_IN: f64 = 25.4;
/// How much of its nominal size a grid must have to count as that size: a
/// plotter may cut a little less than the whole mat.
const MIN_GRID_SHARE: f64 = 0.95;
const SIZE_SLACK_MM: f64 = 1.0;
/// Mats come in whole and half inches.
const SIZE_STEP_IN: f64 = 0.5;
/// Sizes of one maker whose zeros lie this close together share one.
const MAKER_SPREAD_MM: f64 = 0.5;
/// For sums of typed numbers.
const EPS_MM: f64 = 1e-6;

/// The type id the mat id `media_id` of a plotter's list names; `None` for
/// the plain id of a mat of a preset. Whether there is such a type is in
/// [`mat_types`](crate::ProfileStore::mat_types).
pub fn catalogue_id(media_id: &str) -> Option<&str> {
    media_id.strip_prefix(CATALOGUE_PREFIX)
}

/// One of the four things that are measured of a mat.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MatField {
    /// The printed zero, from the left and the top edge of the mat.
    Zero,
    /// The printed grid, width and height from the printed zero.
    Grid,
    /// The glue, width and height from the printed zero.
    Glue,
    /// The whole mat from edge to edge.
    Outline,
}

impl MatField {
    pub const ALL: [MatField; 4] = [Self::Zero, Self::Grid, Self::Glue, Self::Outline];

    fn words(self) -> &'static str {
        match self {
            Self::Zero => "printed zero",
            Self::Grid => "printed grid",
            Self::Glue => "glue",
            Self::Outline => "whole mat",
        }
    }
}

/// A mat as its maker sells it, shipped or the person's own. The measured
/// fields are those of FlatCraft for a shipped mat (what the person changed
/// is in [`mat_value`](crate::ProfileStore::mat_value)) and those of the
/// person for an own mat.
#[derive(Debug, Clone, PartialEq)]
pub struct MatType {
    pub id: String,
    /// A plain name.
    pub maker: String,
    /// The whole name, as lists show it.
    pub name: String,
    /// Width and height in inches, as sold, such as 4.5 x 12.
    pub size_in: [f64; 2],
    pub zero_mm: Option<[f64; 2]>,
    pub grid_mm: Option<[f64; 2]>,
    pub glue_mm: Option<[f64; 2]>,
    pub outline_mm: Option<[f64; 2]>,
}

impl MatType {
    /// The id of this mat in a plotter's list of mats.
    pub fn media_id(&self) -> String {
        format!("{CATALOGUE_PREFIX}{}", self.id)
    }

    /// True for a mat the person made.
    pub fn is_own(&self) -> bool {
        self.id.starts_with(OWN_PREFIX)
    }

    /// The size as people read it: "4.5 x 12".
    pub fn size_text(&self) -> String {
        let [w, h] = self.size_in;
        format!("{w} x {h}")
    }

    pub fn measured(&self, field: MatField) -> Option<[f64; 2]> {
        match field {
            MatField::Zero => self.zero_mm,
            MatField::Grid => self.grid_mm,
            MatField::Glue => self.glue_mm,
            MatField::Outline => self.outline_mm,
        }
    }

    fn nominal_mm(&self) -> [f64; 2] {
        self.size_in.map(|n| n * MM_PER_IN)
    }

    /// True when `m` is a mat of this size: its grid is 95 to 100 percent
    /// of the nominal width and height, and the mat at least as large. A
    /// grid of just another whole or half inch is a mat of that size.
    fn fits(&self, m: &Media) -> bool {
        let slack = SIZE_SLACK_MM + EPS_MM;
        let side = |n: f64, grid: f64, mat: f64| {
            let step = SIZE_STEP_IN * MM_PER_IN;
            let named = (grid / step).round() * step;
            let other_size = (grid - named).abs() <= slack && (n - named).abs() > slack;
            grid >= n * MIN_GRID_SHARE - slack
                && grid <= n + slack
                && mat >= n - slack
                && !other_size
        };
        let [w, h] = self.nominal_mm();
        m.kind == MediaKind::Mat
            && side(w, m.grid.width_mm, m.width_mm)
            && side(h, m.grid.height_mm, m.height_mm)
    }
}

/// Where a value comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ValueFrom {
    /// Measured by FlatCraft, on this mat or plotter model.
    Shipped,
    /// Measured by FlatCraft on other sizes of the same maker.
    ShippedForMaker,
    /// Typed in by the person.
    Typed,
    /// Measured by the person with the assistant.
    Measured,
}

/// A value that counts now, in mm, sideways and down.
#[derive(Debug, Clone, PartialEq)]
pub struct Value {
    pub at: [f64; 2],
    pub from: ValueFrom,
    /// The day it was measured or typed in, when that is known.
    pub on: Option<String>,
    /// The id of the [`MatType`] the value is from when it stands in for the
    /// plain mat of a preset: that of the maker of the plotter
    /// ([`mat_value_on`](crate::ProfileStore::mat_value_on)).
    pub of_mat: Option<String>,
}

/// A value of the person. It goes before the shipped one.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OwnValue {
    /// `None`: removed, so there is no value, not even the shipped one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<[f64; 2]>,
    /// [`ValueFrom::Typed`] or [`ValueFrom::Measured`].
    pub from: ValueFrom,
    /// The day, `YYYY-MM-DD`; empty when it is not known.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub on: String,
}

impl OwnValue {
    /// The value that counts; `None` when it was removed.
    fn value(&self) -> Option<Value> {
        Some(Value {
            at: self.at?,
            from: self.from,
            on: (!self.on.is_empty()).then(|| self.on.clone()),
            of_mat: None,
        })
    }
}

// ------------------------------------------------------------- shipped

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct Shipped {
    #[serde(default)]
    mat: Vec<ShippedMat>,
    #[serde(default)]
    plotter: BTreeMap<String, ShippedPlotter>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct ShippedMat {
    id: String,
    maker: String,
    name: String,
    size_in: [f64; 2],
    zero: Option<ShippedValue>,
    grid: Option<ShippedValue>,
    glue: Option<ShippedValue>,
    outline: Option<ShippedValue>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct ShippedPlotter {
    /// The maker whose mats are sold with it: a plain mat of its presets
    /// takes the values of the mat of that maker and size.
    mats: Option<String>,
    zero: Option<ShippedValue>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct ShippedValue {
    at: [f64; 2],
    /// Optional here so that [`shipped_problems`] can name a value without.
    measured: Option<MeasuredLine>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct MeasuredLine {
    by: String,
    on: String,
    times: u32,
}

impl ShippedValue {
    fn value(&self, from: ValueFrom) -> Value {
        Value {
            at: self.at,
            from,
            on: self.measured.as_ref().map(|m| m.on.clone()),
            of_mat: None,
        }
    }

    /// What is wrong with the `measured` line.
    fn problem(&self) -> Option<&'static str> {
        let Some(m) = &self.measured else {
            return Some("does not say when it was measured");
        };
        if m.by.trim().is_empty() {
            return Some("does not say who measured it");
        }
        if !is_day(&m.on) {
            return Some("needs the day it was measured as YYYY-MM-DD");
        }
        (m.times == 0).then_some("was measured 0 times")
    }
}

/// True for `YYYY-MM-DD` with a month and a day that can be.
fn is_day(s: &str) -> bool {
    let form = s.len() == 10
        && s.bytes().enumerate().all(|(i, b)| match i {
            4 | 7 => b == b'-',
            _ => b.is_ascii_digit(),
        });
    let within = |part: &str, max: u32| part.parse().is_ok_and(|n: u32| (1..=max).contains(&n));
    form && within(&s[5..7], 12) && within(&s[8..], 31)
}

impl ShippedMat {
    fn get(&self, field: MatField) -> Option<&ShippedValue> {
        match field {
            MatField::Zero => self.zero.as_ref(),
            MatField::Grid => self.grid.as_ref(),
            MatField::Glue => self.glue.as_ref(),
            MatField::Outline => self.outline.as_ref(),
        }
    }

    fn mat_type(&self) -> MatType {
        let at = |f| self.get(f).map(|v| v.at);
        MatType {
            id: self.id.clone(),
            maker: self.maker.clone(),
            name: self.name.clone(),
            size_in: self.size_in,
            zero_mm: at(MatField::Zero),
            grid_mm: at(MatField::Grid),
            glue_mm: at(MatField::Glue),
            outline_mm: at(MatField::Outline),
        }
    }
}

/// Everything that is wrong with the shipped text `text`: values that do
/// not say who measured them, when and how often, impossible values, bad or
/// repeated ids and names, and unknown plotters. For the tests.
#[doc(hidden)]
pub fn shipped_problems(text: &str) -> Vec<String> {
    let shipped = match toml::from_str::<Shipped>(text) {
        Ok(s) => s,
        Err(e) => return vec![e.to_string()],
    };
    let mut out = Vec::new();
    let all = LiningUp {
        shipped: shipped.clone(),
        ..LiningUp::default()
    };
    for (i, m) in shipped.mat.iter().enumerate() {
        let mut say = |what: String| out.push(format!("mat '{}': {what}", m.id));
        if m.id != slug(&m.id) || m.id.is_empty() || m.id.starts_with(OWN_PREFIX) {
            say(format!(
                "the id needs small letters, digits and single hyphens (a dot only in a number), and no '{OWN_PREFIX}'"
            ));
        }
        for other in &shipped.mat[..i] {
            if other.id == m.id || same_name(&other.name, &m.name) {
                say(format!("has the id or the name of '{}'", other.id));
            }
            if other.maker != m.maker && squeezed(&other.maker) == squeezed(&m.maker) {
                say(format!(
                    "'{}' and '{}' look like one maker: write them the same",
                    m.maker, other.maker
                ));
            }
        }
        if m.maker.trim().is_empty() || m.name.trim().is_empty() {
            say("needs a maker and a name".into());
        }
        let t = m.mat_type();
        if let Err(why) = check_size(t.size_in).and_then(|()| {
            check_values(t.nominal_mm(), |f| {
                match f {
                    // Also that of the maker.
                    MatField::Zero => all.shipped_zero(m).map(|v| v.at),
                    _ => t.measured(f),
                }
            })
        }) {
            say(why);
        }
        for field in MatField::ALL {
            if let Some(why) = m.get(field).and_then(ShippedValue::problem) {
                say(format!("the {} {why}", field.words()));
            }
        }
    }
    let presets = crate::ProfileStore::system();
    for (id, p) in &shipped.plotter {
        if !crate::presets::is_system(id) {
            out.push(format!("plotter '{id}': there is no such built-in preset"));
        } else if !presets.is_model(id) {
            out.push(format!("plotter '{id}': this preset is no plotter model"));
        }
        if let Some(maker) = &p.mats
            && !(shipped.mat.iter()).any(|m| squeezed(&m.maker) == squeezed(maker))
        {
            out.push(format!("plotter '{id}': no mat here is made by '{maker}'"));
        }
        if let Some(v) = &p.zero {
            if let Ok(preset) = presets.plotter(id)
                && let Err(why) = apply::check_plotter(v.at, &preset)
            {
                out.push(format!("plotter '{id}': {why}"));
            }
            if let Some(why) = v.problem() {
                out.push(format!("plotter '{id}': the zero {why}"));
            }
        }
    }
    out
}

// ----------------------------------------------------------------- own

/// [`MATS_FILE`]. Unknown keys make it unreadable, so an older FlatCraft
/// never drops what a newer one wrote.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Own {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    mat: Vec<OwnType>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    value: Vec<OwnMat>,
}

/// A mat the person made. Its values are in [`Own::value`], as those of
/// every other mat.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct OwnType {
    id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    maker: String,
    name: String,
    #[serde(serialize_with = "whole_numbers")]
    size_in: [f64; 2],
}

/// Writes `12` and not `12.0`; both load.
fn whole_numbers<S: serde::Serializer>(size: &[f64; 2], s: S) -> Result<S::Ok, S::Error> {
    #[derive(Serialize)]
    #[serde(untagged)]
    enum Inches {
        Whole(u32),
        Part(f64),
    }
    size.map(|n| {
        if n.fract() == 0.0 && (0.0..=MAX_SIZE_MM).contains(&n) {
            Inches::Whole(n as u32)
        } else {
            Inches::Part(n)
        }
    })
    .serialize(s)
}

/// The person's values of one mat.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct OwnMat {
    /// The mat id, as in a plotter's list of mats.
    mat: String,
    /// The physical size for a mat of a preset: presets may use one id for
    /// different mats. A mat of the catalogue is the same mat everywhere,
    /// whatever size the preset gives its host.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    size_mm: Option<[f64; 2]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    zero: Option<OwnValue>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    grid: Option<OwnValue>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    glue: Option<OwnValue>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    outline: Option<OwnValue>,
}

/// What own values belong to: [`OwnMat::mat`] and [`OwnMat::size_mm`].
type Key = (String, Option<[f64; 2]>);

impl OwnMat {
    fn new((mat, size_mm): Key) -> Self {
        Self {
            mat,
            size_mm,
            zero: None,
            grid: None,
            glue: None,
            outline: None,
        }
    }

    fn is(&self, (mat, size): &Key) -> bool {
        let same = match (self.size_mm, size) {
            (Some(a), Some(b)) => (0..2).all(|i| (a[i] - b[i]).abs() < EPS_MM),
            (None, None) => true,
            _ => false,
        };
        self.mat == *mat && same
    }

    fn get(&self, field: MatField) -> Option<&OwnValue> {
        match field {
            MatField::Zero => self.zero.as_ref(),
            MatField::Grid => self.grid.as_ref(),
            MatField::Glue => self.glue.as_ref(),
            MatField::Outline => self.outline.as_ref(),
        }
    }

    fn slot(&mut self, field: MatField) -> &mut Option<OwnValue> {
        match field {
            MatField::Zero => &mut self.zero,
            MatField::Grid => &mut self.grid,
            MatField::Glue => &mut self.glue,
            MatField::Outline => &mut self.outline,
        }
    }
}

impl Own {
    fn get(&self, key: &Key, field: MatField) -> Option<&OwnValue> {
        self.value.iter().find(|v| v.is(key))?.get(field)
    }

    fn set(&mut self, key: &Key, field: MatField, value: Option<OwnValue>) {
        let at = match self.value.iter().position(|v| v.is(key)) {
            Some(i) => i,
            None => {
                self.value.push(OwnMat::new(key.clone()));
                self.value.len() - 1
            }
        };
        *self.value[at].slot(field) = value;
        if MatField::ALL
            .iter()
            .all(|f| self.value[at].get(*f).is_none())
        {
            self.value.remove(at);
        }
    }

    /// Checks a file that may have been edited by hand.
    fn check(&self) -> Result<(), String> {
        for (i, m) in self.mat.iter().enumerate() {
            if !m.id.starts_with(OWN_PREFIX) || m.id != slug(&m.id) {
                return Err(format!("'{}' is not the id of an own mat", m.id));
            }
            if self.mat[..i].iter().any(|o| o.id == m.id) {
                return Err(format!("the mat id '{}' is used twice", m.id));
            }
            if m.name.trim().is_empty() {
                return Err(format!("the mat '{}' has no name", m.id));
            }
            check_size(m.size_in).map_err(|e| format!("mat '{}': {e}", m.id))?;
        }
        for (i, v) in self.value.iter().enumerate() {
            let say = |why: String| format!("the values of mat '{}': {why}", v.mat);
            let key = (v.mat.clone(), v.size_mm);
            if v.size_mm.is_none() && catalogue_id(&v.mat).is_none() {
                return Err(say("size_mm is missing".into()));
            }
            if self.value[..i].iter().any(|o| o.is(&key)) {
                return Err(say("they are there twice".into()));
            }
            for field in MatField::ALL {
                if let Some(own) = v.get(field) {
                    check_own(field, own).map_err(say)?;
                }
            }
        }
        Ok(())
    }
}

// -------------------------------------------------------------- checks

fn check_size(size_in: [f64; 2]) -> Result<(), String> {
    if size_in.iter().any(|n| !n.is_finite()) {
        return Err("the size needs two numbers in inches".into());
    }
    if size_in.iter().any(|n| *n <= 0.0) {
        return Err("the width and the height must be above 0".into());
    }
    if size_in.iter().any(|n| *n * MM_PER_IN > MAX_SIZE_MM) {
        return Err(format!("sizes above {MAX_SIZE_MM} mm are not supported"));
    }
    Ok(())
}

fn check_value(field: MatField, at: [f64; 2]) -> Result<(), String> {
    let what = field.words();
    if at.iter().any(|v| !v.is_finite()) {
        return Err(format!("the {what} needs two numbers in mm"));
    }
    if field == MatField::Zero && at.iter().any(|v| *v < 0.0) {
        return Err(format!("the {what} must not be negative"));
    }
    if field != MatField::Zero && at.iter().any(|v| *v <= 0.0) {
        return Err(format!("the {what} needs a width and a height above 0"));
    }
    if at.iter().any(|v| *v > MAX_SIZE_MM) {
        return Err(format!("values above {MAX_SIZE_MM} mm are not supported"));
    }
    Ok(())
}

/// Checks where an own value says it comes from, and its day.
fn check_source(v: &OwnValue) -> Result<(), String> {
    if !matches!(v.from, ValueFrom::Typed | ValueFrom::Measured) {
        return Err("a value of your own is typed in or measured".into());
    }
    check_day(&v.on)
}

fn check_day(on: &str) -> Result<(), String> {
    if !on.is_empty() && !is_day(on) {
        return Err("the day of a value must be written as YYYY-MM-DD, or left out".into());
    }
    Ok(())
}

fn check_own(field: MatField, v: &OwnValue) -> Result<(), String> {
    check_source(v)?;
    v.at.map_or(Ok(()), |at| check_value(field, at))
}

/// Checks what is known of one mat of the nominal size `nominal`: each value
/// for itself, that the printed zero lies on the mat, and that the grid ends
/// on it. A mat nobody measured counts as large as its nominal size, but
/// only for the zero: its real edge lies further out than the grid.
fn check_values(
    nominal: [f64; 2],
    known: impl Fn(MatField) -> Option<[f64; 2]>,
) -> Result<(), String> {
    for field in MatField::ALL {
        if let Some(at) = known(field) {
            check_value(field, at)?;
        }
    }
    let outline = known(MatField::Outline);
    let [w, h] = outline.unwrap_or(nominal);
    let zero = known(MatField::Zero);
    if let Some([x, y]) = zero
        && (x >= w || y >= h)
    {
        return Err(format!(
            "the printed zero must lie on the mat, which is {w:.1} x {h:.1} mm"
        ));
    }
    if let (Some([gw, gh]), Some(_)) = (known(MatField::Grid), outline) {
        let [x, y] = zero.unwrap_or([0.0, 0.0]);
        if x + gw > w + EPS_MM || y + gh > h + EPS_MM {
            return Err(format!(
                "the printed grid must end on the mat, which is {w:.1} x {h:.1} mm: it ends at {:.1} x {:.1} mm",
                x + gw,
                y + gh
            ));
        }
    }
    Ok(())
}

fn same_name(a: &str, b: &str) -> bool {
    a.trim().to_lowercase() == b.trim().to_lowercase()
}

/// `maker` without what is easy to mistype: upper case and spaces.
fn squeezed(maker: &str) -> String {
    let small = maker.to_lowercase();
    small.split_whitespace().collect()
}

/// `name` as an id: small letters and digits, single hyphens between, and
/// the dot of a number as in "4.5".
fn slug(name: &str) -> String {
    let small: Vec<char> = name.to_lowercase().chars().collect();
    let digit = |i: Option<usize>| {
        i.and_then(|i| small.get(i))
            .is_some_and(char::is_ascii_digit)
    };
    let mut out = String::new();
    for (i, c) in small.iter().enumerate() {
        let dot = *c == '.' && digit(i.checked_sub(1)) && digit(Some(i + 1));
        if c.is_ascii_lowercase() || c.is_ascii_digit() || dot {
            out.push(*c);
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
    }
    out.trim_end_matches('-').to_string()
}

// ----------------------------------------------------------- both of it

/// The shipped and the person's mats and values. Changes give a new state,
/// which the store writes before it takes it.
#[derive(Debug, Clone, Default)]
pub(crate) struct LiningUp {
    shipped: Shipped,
    own: Own,
    /// The file could not be read: it is never written over.
    pub(crate) broken: bool,
}

impl LiningUp {
    pub(crate) fn parse_shipped(text: &str) -> Result<Self, String> {
        Ok(Self {
            shipped: toml::from_str(text).map_err(|e| e.to_string())?,
            ..Self::default()
        })
    }

    /// The same shipped part, without anything of the person.
    pub(crate) fn shipped_only(&self) -> Self {
        Self {
            shipped: self.shipped.clone(),
            ..Self::default()
        }
    }

    /// Reads the person's part from `path`; a missing file is none.
    pub(crate) fn read_own(&mut self, path: &Path) -> Result<(), String> {
        let read = match std::fs::read_to_string(path) {
            Ok(text) => toml::from_str::<Own>(&text)
                .map_err(|e| e.to_string())
                .and_then(|own| own.check().map(|()| own)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Own::default()),
            Err(e) => Err(e.to_string()),
        };
        self.broken = read.is_err();
        self.own = read?;
        Ok(())
    }

    pub(crate) fn own_toml(&self) -> Result<String, toml::ser::Error> {
        toml::to_string_pretty(&self.own)
    }

    fn own_type(&self, m: &OwnType) -> MatType {
        let key = (format!("{CATALOGUE_PREFIX}{}", m.id), None);
        let at = |f| self.own.get(&key, f).and_then(|v| v.at);
        MatType {
            id: m.id.clone(),
            maker: m.maker.clone(),
            name: m.name.clone(),
            size_in: m.size_in,
            zero_mm: at(MatField::Zero),
            grid_mm: at(MatField::Grid),
            glue_mm: at(MatField::Glue),
            outline_mm: at(MatField::Outline),
        }
    }

    pub(crate) fn mat_types(&self) -> Vec<MatType> {
        let shipped = self.shipped.mat.iter().map(ShippedMat::mat_type);
        let own = self.own.mat.iter().map(|m| self.own_type(m));
        shipped.chain(own).collect()
    }

    /// True when the mat id `media_id` names a mat type there is.
    pub(crate) fn has(&self, media_id: &str) -> bool {
        catalogue_id(media_id).is_some_and(|id| {
            self.shipped.mat.iter().any(|m| m.id == id) || self.own.mat.iter().any(|m| m.id == id)
        })
    }

    fn key_of(&self, m: &Media) -> Key {
        let size = (!self.has(&m.id)).then_some([m.width_mm, m.height_mm]);
        (m.id.clone(), size)
    }

    /// Adds every mat type to `media` that has the size of one of its mats:
    /// a copy of the first mat of that size.
    pub(crate) fn add_to(&self, media: &mut Vec<Media>) {
        let of_preset = media.len();
        for t in self.mat_types() {
            let id = t.media_id();
            if media.iter().any(|m| m.id == id) {
                continue;
            }
            if let Some(host) = media[..of_preset].iter().find(|m| t.fits(m)) {
                let mat = Media {
                    id,
                    name: t.name,
                    color: None,
                    ..host.clone()
                };
                media.push(mat);
            }
        }
    }

    pub(crate) fn own_value(&self, m: &Media, field: MatField) -> Option<&OwnValue> {
        (!m.is_roll())
            .then(|| self.own.get(&self.key_of(m), field))
            .flatten()
    }

    pub(crate) fn value(&self, m: &Media, field: MatField) -> Option<Value> {
        match self.own_value(m, field) {
            Some(own) => own.value(),
            None => self.shipped_value(m, field),
        }
    }

    pub(crate) fn shipped_value(&self, m: &Media, field: MatField) -> Option<Value> {
        if m.is_roll() {
            return None;
        }
        let id = catalogue_id(&m.id)?;
        let mat = self.shipped.mat.iter().find(|s| s.id == id)?;
        match field {
            MatField::Zero => self.shipped_zero(mat),
            // The sizes of a maker differ in everything but the zero.
            _ => mat.get(field).map(|v| v.value(ValueFrom::Shipped)),
        }
    }

    fn shipped_zero(&self, mat: &ShippedMat) -> Option<Value> {
        match &mat.zero {
            Some(v) => Some(v.value(ValueFrom::Shipped)),
            None => self.zero_of_maker(&mat.maker),
        }
    }

    /// The zero for a size of `maker` nobody measured: the first measured
    /// one, when all of them agree.
    fn zero_of_maker(&self, maker: &str) -> Option<Value> {
        let mats = self.shipped.mat.iter().filter(|m| m.maker == maker);
        let zeros: Vec<&ShippedValue> = mats.filter_map(|m| m.zero.as_ref()).collect();
        let agree = (0..2).all(|i| {
            let of =
                |pick: fn(f64, f64) -> f64, from| zeros.iter().map(|z| z.at[i]).fold(from, pick);
            of(f64::max, f64::MIN) - of(f64::min, f64::MAX) <= MAKER_SPREAD_MM + EPS_MM
        });
        let first = zeros.first().filter(|_| agree)?;
        Some(first.value(ValueFrom::ShippedForMaker))
    }

    /// The shipped value of `field` for a plain mat of the plotter model
    /// `model`: that of the mat of this size its maker sells
    /// (`mats = "<maker>"`).
    pub(crate) fn value_of_maker(&self, model: &str, m: &Media, field: MatField) -> Option<Value> {
        let maker = self.shipped.plotter.get(model)?.mats.as_deref()?;
        let mats = self.shipped.mat.iter();
        let mat = mats
            .filter(|s| squeezed(&s.maker) == squeezed(maker))
            .find(|s| s.mat_type().fits(m))?;
        let value = match field {
            MatField::Zero => self.shipped_zero(mat),
            _ => mat.get(field).map(|v| v.value(ValueFrom::Shipped)),
        };
        Some(Value {
            of_mat: Some(mat.id.clone()),
            ..value?
        })
    }

    pub(crate) fn plotter_value(&self, preset_id: &str) -> Option<Value> {
        let zero = self.shipped.plotter.get(preset_id)?.zero.as_ref()?;
        Some(zero.value(ValueFrom::Shipped))
    }

    /// With the person's value `value` for `field` of `m`; `None` goes back
    /// to the shipped one. `held` says whether a preset has the mat itself.
    pub(crate) fn with_value(
        &self,
        m: &Media,
        field: MatField,
        value: Option<OwnValue>,
        held: impl Fn(&str) -> bool,
    ) -> Result<Self, String> {
        if m.is_roll() {
            return Err("a roll has nothing printed on it to measure".into());
        }
        let types = self.mat_types();
        let nominal = match types.iter().find(|t| t.media_id() == m.id) {
            Some(t) => t.nominal_mm(),
            None if catalogue_id(&m.id).is_some() && !held(&m.id) => {
                return Err("this mat is not in the list of mats any more".into());
            }
            None => [m.width_mm, m.height_mm],
        };
        if let Some(v) = &value {
            check_own(field, v)?;
        }
        // Without a value fewer things can contradict each other: removing
        // one is always allowed, so nobody gets stuck.
        let removed = value.as_ref().is_some_and(|v| v.at.is_none());
        let mut next = self.clone();
        next.own.set(&self.key_of(m), field, value);
        if !removed {
            check_values(nominal, |f| next.value(m, f).map(|v| v.at))?;
        }
        Ok(next)
    }

    /// With the person's own mat `mat`, and its id. An empty id makes a new
    /// mat, that of an own mat changes it. `preset_mats` are the names of
    /// the mats in the presets.
    pub(crate) fn with_own_mat(
        &self,
        mat: MatType,
        preset_mats: &[String],
    ) -> Result<(Self, String), String> {
        let name = mat.name.trim();
        if name.is_empty() {
            return Err("the mat needs a name".into());
        }
        let there = self.own.mat.iter().position(|m| m.id == mat.id);
        if !mat.id.is_empty() && there.is_none() {
            return Err("only a mat of your own can be changed like this".into());
        }
        // A name that did not change stays, also when an update brought a
        // mat with the same one.
        let kept = there.is_some_and(|i| self.own.mat[i].name == name);
        let types = self.mat_types();
        let others = types.iter().filter(|t| t.id != mat.id).map(|t| &t.name);
        if !kept && others.chain(preset_mats).any(|n| same_name(n, name)) {
            return Err("there is a mat with this name already".into());
        }
        check_size(mat.size_in)?;
        check_values(mat.nominal_mm(), |f| mat.measured(f))?;

        let mut next = self.clone();
        let id = match there {
            Some(_) => mat.id.clone(),
            None => self.new_id(name),
        };
        let own = OwnType {
            id: id.clone(),
            maker: mat.maker.trim().to_string(),
            name: name.to_string(),
            size_in: mat.size_in,
        };
        match there {
            Some(i) => next.own.mat[i] = own,
            None => next.own.mat.push(own),
        }
        // A value that stayed keeps its source and its day.
        let key = (format!("{CATALOGUE_PREFIX}{id}"), None);
        for field in MatField::ALL {
            let at = mat.measured(field);
            if self.own.get(&key, field).and_then(|v| v.at) != at {
                let typed = at.map(|at| OwnValue {
                    at: Some(at),
                    from: ValueFrom::Typed,
                    on: String::new(),
                });
                next.own.set(&key, field, typed);
            }
        }
        Ok((next, id))
    }

    fn new_id(&self, name: &str) -> String {
        let slug = slug(name);
        let base = format!(
            "{OWN_PREFIX}{}",
            if slug.is_empty() { "mat" } else { &slug }
        );
        let free = |id: &String| !self.own.mat.iter().any(|m| m.id == *id);
        std::iter::once(base.clone())
            .chain((2..).map(|n| format!("{base}-{n}")))
            .find(free)
            .unwrap_or(base)
    }

    /// Without the person's own mat `id` and its values.
    pub(crate) fn without_own_mat(&self, id: &str) -> Result<Self, String> {
        let mut next = self.clone();
        next.own.mat.retain(|m| m.id != id);
        if next.own.mat.len() == self.own.mat.len() {
            return Err("only a mat of your own can be deleted".into());
        }
        let media_id = format!("{CATALOGUE_PREFIX}{id}");
        next.own.value.retain(|v| v.mat != media_id);
        Ok(next)
    }
}

/// How far from the printed zero material is held on `m`, width and height:
/// the smaller of printed grid and glue per side. The grid of the preset
/// stands in for a printed grid nobody measured; `None` when neither of the
/// two was measured.
pub(crate) fn hold_mm(
    m: &Media,
    grid: Option<[f64; 2]>,
    glue: Option<[f64; 2]>,
) -> Option<[f64; 2]> {
    let printed = grid.unwrap_or([m.grid.width_mm, m.grid.height_mm]);
    match glue {
        Some(glue) => Some([printed[0].min(glue[0]), printed[1].min(glue[1])]),
        None => grid,
    }
}
