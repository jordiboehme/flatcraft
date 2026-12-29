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
    /// The offsets a manual names for this blade. Never a guess.
    #[serde(default)]
    pub offsets: Vec<BladeOffset>,
}

/// The offset of a blade on some plotters, from a manual.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BladeOffset {
    /// The plotter profiles it is for.
    pub profiles: Vec<String>,
    pub offset_mm: f64,
    /// Where it is from, as the person reads it under the field.
    pub source: String,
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
    /// The machine whose start values this one takes, raw, for every
    /// material without one of its own for it ([`MachineFile::starts_in`]).
    /// One level only: that machine has no `starts_like` itself.
    #[serde(default)]
    pub starts_like: Option<String>,
    #[serde(default)]
    pub force: Option<AxisFile>,
    #[serde(default)]
    pub speed: Option<AxisFile>,
}

impl MachineFile {
    /// The start values among `starts` that count on this machine: those
    /// made for it, else those of the machine it starts like, as if they
    /// were its own. Never the one of any other machine: its force means
    /// another pressure here.
    pub fn starts_in(&self, starts: &[Start]) -> Vec<Start> {
        let of = |id: &str| -> Vec<Start> {
            let there = starts.iter().filter(|s| s.machine == id);
            there
                .map(|s| Start {
                    machine: self.id.clone(),
                    ..s.clone()
                })
                .collect()
        };
        let own = of(&self.id);
        match &self.starts_like {
            Some(like) if own.is_empty() => of(like),
            _ => own,
        }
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
    /// What `start` was up to FlatCraft 0.5.0, for the machines where it
    /// changed since. It still counts for a person who rated a cut of the
    /// type with that version ([`crate::layers::Materials::keep_starts_of`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub start_before: Vec<Start>,
}

impl TypeFile {
    /// The start values: with `before` those up to FlatCraft 0.5.0.
    pub(crate) fn starts(&self, before: bool) -> Vec<Start> {
        let mut starts = self.start.clone();
        if before {
            for was in &self.start_before {
                match starts.iter_mut().find(|s| s.machine == was.machine) {
                    Some(s) => *s = was.clone(),
                    None => starts.push(was.clone()),
                }
            }
        }
        starts
    }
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
