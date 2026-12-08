//! Checks of the material tree: ids, limits, text and axis anchors.

use std::fmt;

use flatcraft_core::limits::{MAX_CORNER_OVERSHOOT_MM, MAX_MIN_RADIUS_MM, MAX_OVERCUT_MM};
use serde::Serialize;

use crate::facts::{Band, CornerModeSpec};
use crate::model::AxisFile;

/// A problem in the tree: the file and what is wrong with it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DataError {
    pub path: String,
    pub message: String,
}

impl DataError {
    pub fn new(path: impl Into<String>, message: impl Into<String>) -> Self {
        DataError {
            path: path.into(),
            message: message.into(),
        }
    }
}

impl fmt::Display for DataError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.path, self.message)
    }
}

impl std::error::Error for DataError {}

/// An id matches `^[a-z0-9][a-z0-9-]{0,79}$`.
pub fn is_valid_id(id: &str) -> bool {
    let mut chars = id.chars();
    let first_ok = chars
        .next()
        .is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit());
    first_ok
        && id.len() <= 80
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

pub(crate) fn check_id(path: &str, what: &str, id: &str) -> Result<(), DataError> {
    if is_valid_id(id) {
        Ok(())
    } else {
        Err(DataError::new(
            path,
            format!(
                "the {what} id \"{id}\" is not allowed (lower-case letters, digits and \"-\", 1 to 80 characters, not starting with \"-\")"
            ),
        ))
    }
}

/// Refuses an em-dash in any string of a parsed file, naming the field.
pub(crate) fn check_text(path: &str, value: &toml::Value) -> Result<(), DataError> {
    fn walk(path: &str, field: &str, v: &toml::Value) -> Result<(), DataError> {
        match v {
            toml::Value::String(s) if s.contains('\u{2014}') => Err(DataError::new(
                path,
                format!("{field}: an em-dash is not allowed, use \"-\""),
            )),
            toml::Value::Array(a) => a
                .iter()
                .enumerate()
                .try_for_each(|(i, x)| walk(path, &format!("{field}[{i}]"), x)),
            toml::Value::Table(t) => t.iter().try_for_each(|(k, x)| {
                let f = if field.is_empty() {
                    k.clone()
                } else {
                    format!("{field}.{k}")
                };
                walk(path, &f, x)
            }),
            _ => Ok(()),
        }
    }
    walk(path, "", value)
}

fn band(path: &str, field: &str, b: &Band) -> Result<(), DataError> {
    let (lo, hi) = b.bounds();
    if lo.is_finite() && hi.is_finite() && lo > 0.0 && lo <= hi {
        Ok(())
    } else {
        Err(DataError::new(
            path,
            format!("{field} must be one positive number or a band [low, high] (got {b:?})"),
        ))
    }
}

/// The physical facts, checked with the limits the presets have today.
pub(crate) fn check_facts(
    path: &str,
    overcut_mm: Option<f64>,
    corner_mode: Option<CornerModeSpec>,
    min_radius_mm: Option<f64>,
    thickness_um: Option<&Band>,
    grammage_gsm: Option<&Band>,
) -> Result<(), DataError> {
    if let Some(v) = overcut_mm
        && !(0.0..=MAX_OVERCUT_MM).contains(&v)
    {
        return Err(DataError::new(
            path,
            format!("the overcut must be 0 to {MAX_OVERCUT_MM} mm (got {v})"),
        ));
    }
    if let Some(CornerModeSpec::LiftOvershoot { overshoot_mm: v }) = corner_mode
        && !(0.0..=MAX_CORNER_OVERSHOOT_MM).contains(&v)
    {
        return Err(DataError::new(
            path,
            format!("the corner overshoot must be 0 to {MAX_CORNER_OVERSHOOT_MM} mm (got {v})"),
        ));
    }
    if let Some(v) = min_radius_mm
        && !(0.0..=MAX_MIN_RADIUS_MM).contains(&v)
    {
        return Err(DataError::new(
            path,
            format!("the minimum radius must be 0 to {MAX_MIN_RADIUS_MM} mm (got {v})"),
        ));
    }
    if let Some(b) = thickness_um {
        band(path, "thickness_um", b)?;
    }
    if let Some(b) = grammage_gsm {
        band(path, "grammage_gsm", b)?;
    }
    Ok(())
}

/// A machine axis: a sane range and anchors that rise with their value.
pub(crate) fn check_axis(path: &str, name: &str, axis: &AxisFile) -> Result<(), DataError> {
    let [lo, hi] = axis.range;
    if lo > hi {
        return Err(DataError::new(
            path,
            format!("[{name}] range [{lo}, {hi}] runs backwards"),
        ));
    }
    if axis.anchors.len() < 2 {
        return Err(DataError::new(
            path,
            format!("[{name}] needs at least two anchors"),
        ));
    }
    let mut last: Option<(u8, f64)> = None;
    for a in &axis.anchors {
        let physical = if name == "force" { a.grams } else { a.mm_s };
        let unit = if name == "force" { "grams" } else { "mm_s" };
        let Some(p) = physical.filter(|p| p.is_finite() && *p > 0.0) else {
            return Err(DataError::new(
                path,
                format!("[{name}] anchor {} needs a positive {unit} value", a.value),
            ));
        };
        if a.value < lo || a.value > hi {
            return Err(DataError::new(
                path,
                format!(
                    "[{name}] anchor {} is outside the range [{lo}, {hi}]",
                    a.value
                ),
            ));
        }
        if let Some((v, q)) = last
            && (a.value <= v || p <= q)
        {
            return Err(DataError::new(
                path,
                format!(
                    "[{name}] anchors must rise with their value (at {})",
                    a.value
                ),
            ));
        }
        last = Some((a.value, p));
    }
    Ok(())
}
