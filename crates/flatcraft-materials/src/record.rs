//! The result record: what one person or one report says about cuts of one
//! material on one machine model. Raw values only, no grams and no mm/s.

use serde::{Deserialize, Serialize};

use crate::facts::CutIntent;

/// How a cut turned out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CutResult {
    TooShallow,
    Worked,
    TooDeep,
    /// Something else went wrong; such a cut never enters the fit.
    Other,
}

/// Where a record came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecordOrigin {
    /// A rating after a send.
    Send,
    /// A rated ladder square.
    Ladder,
    /// "Save as my setting".
    Saved,
    /// "Add a result".
    Added,
}

/// Metres cut since the blade was new, as a band.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum BladeAge {
    #[serde(rename = "under-10")]
    Under10,
    #[serde(rename = "10-50")]
    From10To50,
    #[serde(rename = "50-200")]
    From50To200,
    #[serde(rename = "over-200")]
    Over200,
    #[default]
    #[serde(rename = "")]
    Unknown,
}

impl BladeAge {
    pub fn from_metres(m: Option<f64>) -> BladeAge {
        match m {
            None => BladeAge::Unknown,
            Some(m) if m < 10.0 => BladeAge::Under10,
            Some(m) if m < 50.0 => BladeAge::From10To50,
            Some(m) if m < 200.0 => BladeAge::From50To200,
            Some(_) => BladeAge::Over200,
        }
    }
}

/// One rated cut: the raw values set on the machine and what came of them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecordCut {
    pub speed: u8,
    pub force: u8,
    pub passes: u32,
    pub result: CutResult,
    /// Rating answer: "yes", "places", "no"; "" when not asked.
    #[serde(default)]
    pub through: String,
    /// Rating answer: "no", "yes"; "" when not asked.
    #[serde(default)]
    pub backing: String,
}

/// One machine model, one blade and depth, one material, one intent, any
/// number of cuts.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResultRecord {
    pub schema: u32,
    pub app: String,
    /// The product id; "" when not known.
    #[serde(default)]
    pub product: String,
    #[serde(rename = "type")]
    pub type_id: String,
    /// The material's name as the person saw it.
    #[serde(default)]
    pub reported_as: String,
    /// The machine model id, never the person's machine id.
    pub machine: String,
    /// The machine file's mapping id at the time.
    #[serde(default)]
    pub mapping: String,
    pub blade: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blade_depth: Option<u8>,
    #[serde(default)]
    pub blade_age: BladeAge,
    pub cut_intent: CutIntent,
    /// The month, "YYYY-MM".
    pub date: String,
    pub origin: RecordOrigin,
    pub cut: Vec<RecordCut>,
}

/// What never leaves the computer: who, where and exactly when.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Local {
    pub id: String,
    pub machine_id: String,
    /// The material id as picked, own ids included.
    pub material: String,
    /// The cut log entry and step this rates; absent for saved and added.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entry: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step: Option<u32>,
    /// Exact time, RFC 3339.
    pub at: String,
    #[serde(default)]
    pub note: String,
    /// The own record that holds the same cut: "Add a result" with "Also
    /// save as my setting" writes the cut and the setting as two records.
    /// While that record is there the fit counts the cut once, from it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub same_cut_as: Option<String>,
    /// The angle of the blade, degrees, when it is known: the cuts of a
    /// blade that is gone still count for one with the same angle. New in
    /// 0.5.0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub angle_deg: Option<f64>,
}

/// An own result: the record and its local envelope.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OwnRecord {
    pub record: ResultRecord,
    pub local: Local,
}
