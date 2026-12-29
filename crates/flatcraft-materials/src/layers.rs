//! The layers put together: read-only trees (the shipped one first), then
//! the own layer on top. Later layers win over earlier ones, own wins over all.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use serde::Serialize;

use crate::database::Database;
use crate::facts::{Band, CornerModeSpec, CutIntent, MatTack, MaterialGroup};
use crate::model::{Blade, FactsOverride, MachineFile, ProductFile, Start, TypeFile};
use crate::own::{OwnLayer, slug};
use crate::record::{CutResult, OwnRecord};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Type,
    Product,
}

/// The physical facts of a material: a product's own values over its type's.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct MaterialFacts {
    pub cut_intent: CutIntent,
    pub thickness_um: Option<Band>,
    pub grammage_gsm: Option<Band>,
    pub backing: bool,
    pub cut_from_back: bool,
    pub mat_tack: MatTack,
    pub overcut_mm: f64,
    pub corner_mode: CornerModeSpec,
    pub track_enhancing: bool,
    pub reverse_alternate_passes: bool,
    pub tips: String,
}

impl MaterialFacts {
    fn of_type(t: &TypeFile) -> MaterialFacts {
        MaterialFacts {
            cut_intent: t.cut_intent,
            thickness_um: t.thickness_um,
            grammage_gsm: t.grammage_gsm,
            backing: t.backing,
            cut_from_back: t.cut_from_back,
            mat_tack: t.mat_tack,
            overcut_mm: t.overcut_mm,
            corner_mode: t.corner_mode,
            track_enhancing: t.track_enhancing,
            reverse_alternate_passes: t.reverse_alternate_passes,
            tips: t.tips.clone(),
        }
    }

    /// Sets what `o` sets again; what it leaves out stays.
    pub fn overlay(&mut self, o: &FactsOverride) {
        self.cut_intent = o.cut_intent.unwrap_or(self.cut_intent);
        self.thickness_um = o.thickness_um.or(self.thickness_um);
        self.grammage_gsm = o.grammage_gsm.or(self.grammage_gsm);
        self.backing = o.backing.unwrap_or(self.backing);
        self.cut_from_back = o.cut_from_back.unwrap_or(self.cut_from_back);
        self.mat_tack = o.mat_tack.unwrap_or(self.mat_tack);
        self.overcut_mm = o.overcut_mm.unwrap_or(self.overcut_mm);
        self.corner_mode = o.corner_mode.unwrap_or(self.corner_mode);
        self.track_enhancing = o.track_enhancing.unwrap_or(self.track_enhancing);
        self.reverse_alternate_passes = o
            .reverse_alternate_passes
            .unwrap_or(self.reverse_alternate_passes);
        if let Some(t) = &o.tips {
            self.tips = t.clone();
        }
    }
}

/// A type or a product as the rest of the app sees it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct MaterialRef {
    pub id: String,
    pub kind: Kind,
    /// Made by the person (own layer), not shipped.
    pub own: bool,
    pub name: String,
    pub brand: Option<String>,
    /// The type id; for a type, its own id.
    pub type_id: String,
    /// Where the picker lists it: the type's group.
    pub group: MaterialGroup,
    /// A product's region ("eu"), as written.
    pub region: Option<String>,
    pub facts: MaterialFacts,
    pub start: Vec<Start>,
    /// The material's own file sets the start values (a type always counts
    /// as setting its own). When it does not, `start` holds those of the
    /// product it is based on, else its type's: the fit then gets them
    /// through the parent's fit, not a second time.
    pub start_own: bool,
    /// A product's type, or the product it is based on. A type has none.
    pub parent: Option<String>,
}

impl MaterialRef {
    /// The name for people: "ORACAL 651 (EU)" for a product with a region,
    /// else the name.
    pub fn display_name(&self) -> String {
        match self.region.as_deref().map(str::trim) {
            Some(r) if !r.is_empty() => format!("{} ({})", self.name, r.to_uppercase()),
            _ => self.name.clone(),
        }
    }
}

/// What an id of a project or a record resolves to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IdResolution {
    pub id: String,
    /// The line for the Job card when the id was not found.
    pub missing: Option<String>,
}

/// All layers. `read_only[0]` is the shipped tree.
#[derive(Debug, Clone)]
pub struct Materials {
    pub read_only: Vec<Arc<Database>>,
    pub own: OwnLayer,
    /// The types that keep the start values of FlatCraft 0.5.0
    /// ([`Materials::keep_starts_of`]).
    kept: BTreeSet<String>,
}

/// The first version with the start values of now.
const NEW_STARTS: [u32; 3] = [0, 6, 0];

/// Whether the version `app` of a result is older than [`NEW_STARTS`].
/// A text that is no version is not.
fn before_new_starts(app: &str) -> bool {
    let numbers = app.split(['-', '+']).next().unwrap_or(app).split('.');
    let numbers: Option<Vec<u32>> = numbers.map(|n| n.parse().ok()).collect();
    numbers.is_some_and(|n| n.len() == 3 && n[..] < NEW_STARTS[..])
}

/// The longest `based_on` chain that is followed.
const MAX_BASED_ON: usize = 8;

/// True when every word of `query` is in `text`, a
/// [`Materials::search_text`] worked out before, ignoring case and
/// accents. An empty query matches everything.
pub fn text_matches(text: &str, query: &str) -> bool {
    let words = normalise(query);
    words.is_empty() || words.split(' ').all(|w| text.contains(w))
}

fn normalise(text: &str) -> String {
    slug(text, ' ')
}

/// `text` as search compares it: lower case, accents folded, punctuation
/// as single spaces ("Orácal-651" -> "oracal 651").
pub fn fold(text: &str) -> String {
    normalise(text)
}

impl Materials {
    pub fn new(read_only: Vec<Arc<Database>>, own: OwnLayer) -> Materials {
        Materials {
            read_only,
            own,
            kept: BTreeSet::new(),
        }
    }

    /// Only the suggestion of a type nobody rated follows new start values:
    /// a type with a rated cut in `records` that a FlatCraft before 0.6.0
    /// wrote keeps the ones it had then, so what the person knows does not
    /// move. `this_app` is the version of this build: what it wrote itself
    /// was rated with the values of now.
    pub fn keep_starts_of(&mut self, records: &[OwnRecord], this_app: &str) {
        let rated = records.iter().filter(|r| {
            r.record.app != this_app
                && before_new_starts(&r.record.app)
                && r.record.cut.iter().any(|c| c.result != CutResult::Other)
        });
        let types = rated.flat_map(|r| {
            let picked = self.material_ref(self.canonical(&r.local.material));
            [Some(r.record.type_id.clone()), picked.map(|m| m.type_id)]
        });
        self.kept = types.flatten().collect();
    }

    /// The start values of `t` for this person.
    fn starts_of(&self, t: &TypeFile) -> Vec<Start> {
        t.starts(self.kept.contains(&t.id))
    }

    fn find_type(&self, id: &str) -> Option<(&TypeFile, bool)> {
        self.own.types.get(id).map(|t| (t, true)).or_else(|| {
            self.read_only
                .iter()
                .rev()
                .find_map(|d| d.types.get(id))
                .map(|t| (t, false))
        })
    }

    fn find_product(&self, id: &str) -> Option<(&ProductFile, bool)> {
        self.own.products.get(id).map(|p| (p, true)).or_else(|| {
            self.read_only
                .iter()
                .rev()
                .find_map(|d| d.products.get(id))
                .map(|p| (p, false))
        })
    }

    /// A type or a product by id. A product whose type is gone is not found.
    pub fn material_ref(&self, id: &str) -> Option<MaterialRef> {
        if let Some((p, own)) = self.find_product(id) {
            return self.product_ref(p, own);
        }
        let (t, own) = self.find_type(id)?;
        Some(MaterialRef {
            id: t.id.clone(),
            kind: Kind::Type,
            own,
            name: t.name.clone(),
            brand: None,
            type_id: t.id.clone(),
            group: t.group,
            region: None,
            facts: MaterialFacts::of_type(t),
            start: self.starts_of(t),
            start_own: true,
            parent: None,
        })
    }

    fn product_ref(&self, p: &ProductFile, own: bool) -> Option<MaterialRef> {
        let (t, _) = self.find_type(&p.type_id)?;
        // The chain of products this one starts from, farthest first.
        let mut chain = vec![p];
        while let Some(next) = chain
            .last()
            .and_then(|c| c.based_on.as_deref())
            .and_then(|b| self.find_product(b))
            .map(|(b, _)| b)
        {
            if chain.len() >= MAX_BASED_ON || chain.iter().any(|c| c.id == next.id) {
                break;
            }
            chain.push(next);
        }
        let mut facts = MaterialFacts::of_type(t);
        for c in chain.iter().rev() {
            facts.overlay(&c.facts);
        }
        let own_start = chain.iter().find(|c| !c.start.is_empty());
        let start = own_start.map_or_else(|| self.starts_of(t), |c| c.start.clone());
        Some(MaterialRef {
            id: p.id.clone(),
            kind: Kind::Product,
            own,
            name: p.product.clone(),
            brand: Some(p.brand.clone()),
            type_id: p.type_id.clone(),
            group: t.group,
            region: p.region.clone(),
            facts,
            start,
            start_own: !p.start.is_empty(),
            parent: Some(p.based_on.clone().unwrap_or_else(|| p.type_id.clone())),
        })
    }

    /// Every type, ordered by id; an own type of the same id wins.
    pub fn types(&self) -> Vec<MaterialRef> {
        let mut ids: BTreeMap<&str, ()> = BTreeMap::new();
        for d in &self.read_only {
            ids.extend(d.types.keys().map(|k| (k.as_str(), ())));
        }
        ids.extend(self.own.types.keys().map(|k| (k.as_str(), ())));
        ids.keys().filter_map(|id| self.material_ref(id)).collect()
    }

    /// Every product whose type is known, ordered by id.
    pub fn products(&self) -> Vec<MaterialRef> {
        let mut ids: BTreeMap<&str, ()> = BTreeMap::new();
        for d in &self.read_only {
            ids.extend(d.products.keys().map(|k| (k.as_str(), ())));
        }
        ids.extend(self.own.products.keys().map(|k| (k.as_str(), ())));
        ids.keys()
            .filter_map(|id| self.find_product(id))
            .filter_map(|(p, own)| self.product_ref(p, own))
            .collect()
    }

    pub fn machine(&self, id: &str) -> Option<&MachineFile> {
        self.read_only.iter().rev().find_map(|d| d.machines.get(id))
    }

    pub fn blade(&self, id: &str) -> Option<&Blade> {
        self.read_only.iter().rev().find_map(|d| d.blades.get(id))
    }

    /// Every blade, ordered by id; a later layer wins.
    pub fn blades(&self) -> impl Iterator<Item = &Blade> {
        let mut all: BTreeMap<&str, &Blade> = BTreeMap::new();
        for d in &self.read_only {
            all.extend(d.blades.iter().map(|(id, b)| (id.as_str(), b)));
        }
        all.into_values()
    }

    /// The id cuts and projects count for: the shipped id of a linked own
    /// product, else the id itself.
    pub fn canonical<'a>(&'a self, id: &'a str) -> &'a str {
        self.own.links.get(id).map_or(id, String::as_str)
    }

    /// What an id from a project or a record means on this computer: the
    /// material itself, else its type (`type_hint`), else `default`.
    pub fn resolve_id(
        &self,
        id: &str,
        type_hint: Option<&str>,
        name: &str,
        default: &str,
    ) -> IdResolution {
        // A link to a shipped id that is gone leaves the own material alone.
        for candidate in [self.canonical(id), id] {
            if self.material_ref(candidate).is_some() {
                return IdResolution {
                    id: candidate.to_string(),
                    missing: None,
                };
            }
        }
        let fallback = type_hint
            .filter(|t| self.material_ref(t).is_some_and(|m| m.kind == Kind::Type))
            .unwrap_or(default);
        let fallback_name = self
            .material_ref(fallback)
            .map_or_else(|| fallback.to_string(), |m| m.name);
        let who = if name.trim().is_empty() { id } else { name };
        IdResolution {
            id: fallback.to_string(),
            missing: Some(format!(
                "{who} is not on this computer. Using {fallback_name} instead."
            )),
        }
    }

    /// What a search looks in for the material `id`, folded ([`fold`]):
    /// a product's brand, name, region, datasheet id and aliases, then the
    /// name and aliases of its type; a type's name and aliases. Empty for
    /// an unknown id.
    pub fn search_text(&self, id: &str) -> String {
        let mut parts: Vec<&str> = Vec::new();
        let type_id = match self.find_product(id) {
            Some((p, _)) => {
                parts.extend([p.brand.as_str(), p.product.as_str()]);
                parts.extend(p.region.as_deref());
                parts.extend(p.datasheet.as_deref());
                parts.extend(p.aliases.iter().map(String::as_str));
                p.type_id.as_str()
            }
            None => id,
        };
        if let Some((t, _)) = self.find_type(type_id) {
            parts.push(&t.name);
            parts.extend(t.aliases.iter().map(String::as_str));
        }
        parts
            .iter()
            .map(|p| normalise(p))
            .collect::<Vec<_>>()
            .join(" | ")
    }

    /// True when every word of `query` is in [`Materials::search_text`] of
    /// `id`, ignoring case and accents. An empty query matches everything.
    pub fn matches(&self, id: &str, query: &str) -> bool {
        normalise(query).is_empty() || text_matches(&self.search_text(id), query)
    }

    /// The shipped product an own product could be linked to: same brand,
    /// product name (or an alias) and region, after folding case, accents
    /// and punctuation. Nothing when it is already linked.
    pub fn link_offer(&self, own_id: &str) -> Option<String> {
        if self.own.links.contains_key(own_id) {
            return None;
        }
        let mine = self.own.products.get(own_id)?;
        let names = |p: &ProductFile| -> Vec<String> {
            let mut v = vec![normalise(&format!("{} {}", p.brand, p.product))];
            v.extend(p.aliases.iter().map(|a| normalise(a)));
            v
        };
        let region = |p: &ProductFile| p.region.as_deref().map(normalise).unwrap_or_default();
        let my_names = names(mine);
        for d in &self.read_only {
            for p in d.products.values() {
                if region(p) != region(mine) {
                    continue;
                }
                if names(p).iter().any(|n| my_names.contains(n)) {
                    return Some(p.id.clone());
                }
            }
        }
        None
    }
}
