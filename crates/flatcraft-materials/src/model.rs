//! The files of the material tree, as they are read from TOML.

use serde::{Deserialize, Serialize};

use crate::facts::{Band, CornerModeSpec, CutIntent, MatTack, MaterialGroup};

fn yes() -> bool {
    true
}

/// `manifest.toml`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub schema: u32,
}

/// A blade: `blades/<id>.toml`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Blade {
    pub id: String,
    pub name: String,
    /// Hand-set depth numbers; omitted for auto blades.
    #[serde(default)]
    pub depth_range: Option<[u8; 2]>,
    /// The angle of the blade; omitted when it is not known.
    #[serde(default)]
    pub angle_deg: Option<f64>,
    /// Its offsets. Where each is from stands in a comment of the file.
    #[serde(default)]
    pub offsets: Vec<BladeOffset>,
    /// Who makes it. A blade with a maker is one to pick by name, on every
    /// plotter: it has the one offset [`Self::offset_mm`] and says what it
    /// [`Self::suits`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub maker: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset_mm: Option<f64>,
    /// What it is for, in a few words: "thick material".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suits: Option<String>,
    /// How thick its shank is, for the holder.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shank_mm: Option<f64>,
    /// One more sentence for the person.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// The offset of a blade on some plotters.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BladeOffset {
    /// The plotter profiles it is for.
    pub profiles: Vec<String>,
    pub offset_mm: f64,
    /// 0.5.0 wanted a line that says where it is from. Files with one still
    /// load; it is not shown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
}

/// One anchor of a force or speed mapping: a device value and what it means
/// physically. Force anchors carry `grams`, speed anchors `mm_s`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Anchor {
    pub value: u8,
    #[serde(default)]
    pub grams: Option<f64>,
    #[serde(default)]
    pub mm_s: Option<f64>,
}

/// The force or speed axis of a machine.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AxisFile {
    /// What the machine calls it ("force", "pressure").
    pub word: String,
    pub range: [u8; 2],
    pub anchors: Vec<Anchor>,
    pub source: String,
}

/// A machine model: `machines/<id>.toml`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MachineFile {
    pub id: String,
    pub name: String,
    pub brand: String,
    /// The plotter profiles that are this machine.
    pub profiles: Vec<String>,
    /// Blade ids; the first one is the default.
    pub blades: Vec<String>,
    /// Mapping id, changed by hand whenever the anchors change.
    pub mapping: String,
    /// The machine whose start values this one takes with the same numbers,
    /// for every material without one of its own for it
    /// ([`crate::starts::starts_on`]). That machine may take them from
    /// another one itself.
    #[serde(default)]
    pub starts_like: Option<String>,
    /// The same, but worked out: the force through grams, the speed through
    /// mm/s. Never together with `starts_like`.
    #[serde(default)]
    pub starts_from: Option<String>,
    #[serde(default)]
    pub force: Option<AxisFile>,
    #[serde(default)]
    pub speed: Option<AxisFile>,
}

impl MachineFile {
    /// The machine whose start values this one takes, if any.
    pub fn starts_of(&self) -> Option<&str> {
        self.starts_like.as_deref().or(self.starts_from.as_deref())
    }

    /// The name without the brand in front: "Silhouette Cameo 2" -> "Cameo 2".
    /// A name that does not start with the brand, or is only the brand, stays.
    pub fn short_name(&self) -> &str {
        let name = self.name.trim();
        let brand = self.brand.trim();
        if brand.is_empty() || name.len() <= brand.len() || !name.is_char_boundary(brand.len()) {
            return name;
        }
        let (head, rest) = name.split_at(brand.len());
        if head.eq_ignore_ascii_case(brand) && rest.starts_with(char::is_whitespace) {
            rest.trim_start()
        } else {
            name
        }
    }
}

/// What to set on the panel of a cutter that takes no force from FlatCraft:
/// a reminder for the person, never a value of a job.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Panel {
    /// The plotter profiles it is for.
    pub profiles: Vec<String>,
    /// The force in grams.
    pub force_g: f64,
    pub speed_mm_s: f64,
    /// How far the tip of the blade looks out of its holder.
    pub blade_out_mm: f64,
}

/// A shipped starting value of a type or product: raw, per machine.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Start {
    pub machine: String,
    pub blade: String,
    #[serde(default)]
    pub blade_depth: Option<u8>,
    pub speed: u8,
    pub force: u8,
    pub passes: u32,
    pub source: String,
    /// The short name of the machine this one was worked out from
    /// ([`crate::starts::starts_on`]). Never in a file.
    #[serde(skip_deserializing, skip_serializing_if = "Option::is_none")]
    pub worked_out_from: Option<String>,
}

/// A material type: `types/<id>.toml`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TypeFile {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub group: MaterialGroup,
    #[serde(default)]
    pub aliases: Vec<String>,
    pub cut_intent: CutIntent,
    #[serde(default)]
    pub thickness_um: Option<Band>,
    #[serde(default)]
    pub grammage_gsm: Option<Band>,
    #[serde(default = "yes")]
    pub backing: bool,
    #[serde(default)]
    pub cut_from_back: bool,
    #[serde(default)]
    pub mat_tack: MatTack,
    #[serde(default)]
    pub overcut_mm: f64,
    #[serde(default)]
    pub corner_mode: CornerModeSpec,
    /// Does nothing: FlatCraft up to 0.3.1 warned about curves tighter than
    /// this. Kept so files with it load, and keep it when they are saved.
    #[serde(default)]
    pub min_radius_mm: Option<f64>,
    #[serde(default)]
    pub track_enhancing: bool,
    #[serde(default)]
    pub reverse_alternate_passes: bool,
    #[serde(default)]
    pub tips: String,
    #[serde(default, rename = "start")]
    pub start: Vec<Start>,
    /// For cutters with a panel. Not written while empty: an older FlatCraft
    /// does not know it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub panel: Vec<Panel>,
}

/// Every physical fact of a type, each one optional: what a product sets
/// again. What it leaves out is the type's.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct FactsOverride {
    #[serde(default)]
    pub cut_intent: Option<CutIntent>,
    #[serde(default)]
    pub thickness_um: Option<Band>,
    #[serde(default)]
    pub grammage_gsm: Option<Band>,
    #[serde(default)]
    pub backing: Option<bool>,
    #[serde(default)]
    pub cut_from_back: Option<bool>,
    #[serde(default)]
    pub mat_tack: Option<MatTack>,
    #[serde(default)]
    pub overcut_mm: Option<f64>,
    #[serde(default)]
    pub corner_mode: Option<CornerModeSpec>,
    /// Does nothing, see [`TypeFile::min_radius_mm`].
    #[serde(default)]
    pub min_radius_mm: Option<f64>,
    #[serde(default)]
    pub track_enhancing: Option<bool>,
    #[serde(default)]
    pub reverse_alternate_passes: Option<bool>,
    #[serde(default)]
    pub tips: Option<String>,
}

/// A product: `products/<brand>/<name>.toml`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProductFile {
    pub id: String,
    #[serde(rename = "type")]
    pub type_id: String,
    pub brand: String,
    pub product: String,
    /// Eu, us, uk, global ... (a free slug).
    #[serde(default)]
    pub region: Option<String>,
    #[serde(default)]
    pub datasheet: Option<String>,
    #[serde(default)]
    pub source_url: Option<String>,
    #[serde(default)]
    pub aliases: Vec<String>,
    /// The product whose values this one starts from.
    #[serde(default)]
    pub based_on: Option<String>,
    #[serde(default, rename = "start")]
    pub start: Vec<Start>,
    #[serde(flatten)]
    pub facts: FactsOverride,
}
