//! The person's own materials, in the window: a new material, an own copy
//! of a built-in one, editing and deleting it, notes, and links to the
//! built-in product it turned out to be (spec Parts 4 and 5). Every write
//! goes to the own layer (`<config>/materials/own/`), never to the shipped
//! data, and the session reads the own layer again after it, so
//! everything that keys on the materials revision follows. None of these
//! is a registry command: agents read the data, they never write it.

use std::io;

use flatcraft_materials::Materials;
use flatcraft_materials::facts::Band;
use flatcraft_materials::layers::{Kind, MaterialRef};
use flatcraft_materials::model::{FactsOverride, Panel, ProductFile, TypeFile};
use flatcraft_materials::own::{self, OwnLayer};

use crate::session::Session;

/// The card and the refusal for a change of a built-in material.
pub const BUILT_IN: &str = "Built-in materials stay as they ship. Make your own copy to change facts, or save your own setting.";

/// "Make my own copy" of a material that is the person's already.
pub const ALREADY_YOURS: &str = "This one is already yours: Edit it.";

/// The type a new material needs.
pub const PICK_A_TYPE: &str =
    "Pick the closest type. Your material borrows its starting values from it.";

/// A material without a name.
pub const NEEDS_A_NAME: &str = "Give your material a name.";

/// A new kind of material is no brand product.
pub const NEW_KIND_NO_BRAND: &str = "A new kind of material has no brand. Leave the brand empty, or make it a brand product of the closest type.";

/// Edit cannot turn a product into a new kind, or back.
pub const KIND_STAYS: &str = "A brand product stays a brand product and a new kind stays a new kind. Make a new material for the other one.";

/// The default material (Settings) is what every unknown material falls
/// back to, so it is not deleted.
pub const IS_DEFAULT: &str =
    "This is your default material. Pick another default in Settings first.";

/// What the "New material..." and "Edit..." forms give.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct NewMaterial {
    pub name: String,
    /// The brand of a product; empty or `None` for none. A new kind has none.
    pub brand: Option<String>,
    /// The closest type (required): a product is of this type and borrows
    /// its starting values and cuts from it; a new kind copies its facts
    /// and its starting values.
    pub type_id: String,
    /// The facts the person set (thickness and grammage among them). A
    /// product keeps exactly these over its type; a new kind gets the
    /// closest type's facts with these over them.
    pub facts: FactsOverride,
    /// "This is a new kind of material, not a brand product": an own type.
    pub new_kind: bool,
    /// Measures the person emptied. A new kind drops its value; a product
    /// goes back to its type's by leaving the fact out of `facts`.
    pub cleared: Cleared,
}

/// The measures the person emptied in the form.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Cleared {
    pub thickness: bool,
    pub grammage: bool,
}

/// Checks the facts the person set, in people's words: the field and
/// what it takes. The data check behind it speaks in file terms.
fn check_person_facts(f: &FactsOverride) -> Result<(), String> {
    use flatcraft_core::limits::MAX_OVERCUT_MM;
    if let Some(v) = f.overcut_mm
        && !(v.is_finite() && (0.0..=MAX_OVERCUT_MM).contains(&v))
    {
        return Err(format!(
            "The overcut must be from 0 to {MAX_OVERCUT_MM} mm. Your material was not saved."
        ));
    }
    let band_ok = |b: &Band| {
        let (lo, hi) = b.bounds();
        lo.is_finite() && hi.is_finite() && lo > 0.0 && lo <= hi
    };
    for (what, b, example) in [
        ("thickness", f.thickness_um.as_ref(), "80, or 70-90"),
        ("grammage", f.grammage_gsm.as_ref(), "250, or 220-270"),
    ] {
        if let Some(b) = b
            && !band_ok(b)
        {
            return Err(format!(
                "The {what} must be a number above 0, or a range from low to high, like {example}. Your material was not saved."
            ));
        }
    }
    Ok(())
}

/// Who uses an own material, for the question before it is deleted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MaterialUsers {
    /// Open documents with a step on it.
    pub projects_open: usize,
    /// The person's result records that name it. They stay in the cut log.
    pub records: usize,
    /// The name of what projects that name it use once it is gone.
    pub fallback: String,
}

/// The person's text as an own file keeps it: the long dash the data
/// check refuses becomes "-", so the file always loads back.
fn plain(text: &str) -> String {
    text.replace('\u{2014}', "-")
}

fn plain_facts(f: &FactsOverride) -> FactsOverride {
    FactsOverride {
        tips: f.tips.as_deref().map(plain),
        ..f.clone()
    }
}

/// The brand as a file keeps it: "" for none.
fn brand_of(f: &NewMaterial) -> String {
    plain(f.brand.as_deref().unwrap_or_default().trim())
}

/// The own type `id` with `t`'s group and facts, `facts` over them, and a
/// copy of `t`'s starting values and of what to set on a panel (`panel`).
fn own_type(
    id: String,
    name: String,
    t: &MaterialRef,
    panel: Vec<Panel>,
    facts: &FactsOverride,
) -> TypeFile {
    let mut f = t.facts.clone();
    f.overlay(facts);
    TypeFile {
        id,
        name,
        group: t.group,
        aliases: Vec::new(),
        cut_intent: f.cut_intent,
        thickness_um: f.thickness_um,
        grammage_gsm: f.grammage_gsm,
        backing: f.backing,
        cut_from_back: f.cut_from_back,
        mat_tack: f.mat_tack,
        overcut_mm: f.overcut_mm,
        corner_mode: f.corner_mode,
        min_radius_mm: None,
        track_enhancing: f.track_enhancing,
        reverse_alternate_passes: f.reverse_alternate_passes,
        tips: f.tips,
        start: t.start.clone(),
        panel,
    }
}

/// Drops the measures the person emptied from an own type.
fn clear(file: &mut TypeFile, c: Cleared) {
    if c.thickness {
        file.thickness_um = None;
    }
    if c.grammage {
        file.grammage_gsm = None;
    }
}

/// Every type and product id of every layer.
fn known_ids(data: &Materials) -> Vec<String> {
    let mut ids: Vec<String> = data
        .read_only
        .iter()
        .flat_map(|d| d.types.keys().chain(d.products.keys()))
        .chain(data.own.types.keys())
        .chain(data.own.products.keys())
        .cloned()
        .collect();
    ids.sort();
    ids.dedup();
    ids
}

/// True when the own product `id` is linked to a built-in one.
fn layer_linked(data: &Materials, id: &str) -> bool {
    data.own.links.contains_key(id)
}

fn saved(r: io::Result<()>) -> Result<(), String> {
    r.map_err(|e| format!("Your material could not be saved: {e}"))
}

impl Session {
    /// An own material by id: refused for a built-in one ([`BUILT_IN`])
    /// and an unknown one.
    fn own_material(&self, id: &str) -> Result<MaterialRef, String> {
        let m = self
            .materials
            .data
            .material_ref(id)
            .ok_or_else(|| format!("There is no material \"{id}\" on this computer."))?;
        if m.own { Ok(m) } else { Err(BUILT_IN.into()) }
    }

    fn closest_type(&self, id: &str) -> Result<MaterialRef, String> {
        self.materials
            .data
            .material_ref(id)
            .filter(|t| t.kind == Kind::Type)
            .ok_or_else(|| PICK_A_TYPE.to_string())
    }

    fn fresh_own_id(&self, name: &str) -> Result<String, String> {
        let ids = known_ids(&self.materials.data);
        let taken: Vec<&str> = ids.iter().map(String::as_str).collect();
        own::new_own_id(&self.config_dir, name, &taken)
            .map_err(|e| format!("Your material could not be saved: {e}"))
    }

    /// The own layer as it is on disk now, for a change of `file`
    /// (`notes.toml`, `links.toml`, `hidden.toml`, a material's own file):
    /// refused while that file does not read, so a change never writes over
    /// what it could not see.
    pub(super) fn own_on_disk(&self, file: &str, what: &str) -> Result<OwnLayer, String> {
        let fresh = OwnLayer::load(&self.config_dir);
        let path = format!("{}/{file}", own::OWN_DIR);
        if let Some(d) = fresh.diagnostics.iter().find(|d| d.starts_with(&path)) {
            return Err(format!(
                "Your {what} file could not be read, so FlatCraft leaves it alone. Repair it or put back a copy, then try again. {d}"
            ));
        }
        Ok(fresh)
    }

    /// "New material...": an own product of the closest type `f.type_id`
    /// that borrows its starting values and cuts from it, or with
    /// `f.new_kind` an own type with that type's facts (and `f.facts` over
    /// them) and a copy of its starting values, so it cuts at once
    /// ("Starting guess"). Returns the new id.
    pub fn new_material(&mut self, f: NewMaterial) -> Result<String, String> {
        let name = plain(f.name.trim());
        if name.is_empty() {
            return Err(NEEDS_A_NAME.into());
        }
        let t = self.closest_type(&f.type_id)?;
        let brand = brand_of(&f);
        if f.new_kind && !brand.is_empty() {
            return Err(NEW_KIND_NO_BRAND.into());
        }
        check_person_facts(&f.facts)?;
        let id = self.fresh_own_id(&name)?;
        let facts = plain_facts(&f.facts);
        if f.new_kind {
            let panel = self.materials.data.panels_of(&t.type_id).to_vec();
            let mut file = own_type(id.clone(), name, &t, panel, &facts);
            clear(&mut file, f.cleared);
            saved(own::save_type(&self.config_dir, &file))?;
        } else {
            let p = ProductFile {
                id: id.clone(),
                type_id: t.id,
                brand,
                product: name,
                region: None,
                datasheet: None,
                source_url: None,
                aliases: Vec::new(),
                based_on: None,
                start: Vec::new(),
                facts,
            };
            saved(own::save_product(&self.config_dir, &p))?;
        }
        self.reload_materials();
        Ok(id)
    }

    /// "Make my own copy" of the built-in material `shipped_id`: an own
    /// product "<name> (my copy)" that borrows from it (`based_on`) until
    /// the person changes its facts. A built-in type gives an own product
    /// of that type. Returns the new id.
    pub fn copy_material(&mut self, shipped_id: &str) -> Result<String, String> {
        let m = self
            .materials
            .data
            .material_ref(shipped_id)
            .ok_or_else(|| format!("There is no material \"{shipped_id}\" on this computer."))?;
        if m.own {
            return Err(ALREADY_YOURS.into());
        }
        let name = format!("{} (my copy)", m.name);
        let id = self.fresh_own_id(&name)?;
        let product = m.kind == Kind::Product;
        let p = ProductFile {
            id: id.clone(),
            type_id: m.type_id,
            brand: m.brand.unwrap_or_default(),
            product: name,
            region: m.region,
            datasheet: None,
            source_url: None,
            // No aliases: the copy must not be offered as a link to
            // its own original.
            aliases: Vec::new(),
            based_on: product.then_some(m.id),
            // No start of its own: it borrows the original's once.
            start: Vec::new(),
            facts: FactsOverride::default(),
        };
        saved(own::save_product(&self.config_dir, &p))?;
        self.reload_materials();
        Ok(id)
    }

    /// "Edit..." of the own material `own_id`. A product takes the name,
    /// brand, type and facts of `f` and keeps the rest of its file (its
    /// region, aliases and starting values). A product that gets another
    /// type also stops being based on the product it was copied from: it
    /// is a plain own product of its new type from then on, with only the
    /// person's own facts, and its link to a built-in product ends (a link
    /// joins products of one type). An own type takes the name, and `f.facts` over
    /// its own facts (whatever `f.type_id` says: it is never reset to
    /// another type), and keeps its group and starting values. A product
    /// stays a product and a new kind stays a new kind ([`KIND_STAYS`]).
    pub fn edit_material(&mut self, own_id: &str, f: NewMaterial) -> Result<(), String> {
        let m = self.own_material(own_id)?;
        let name = plain(f.name.trim());
        if name.is_empty() {
            return Err(NEEDS_A_NAME.into());
        }
        if f.new_kind != (m.kind == Kind::Type) {
            return Err(KIND_STAYS.into());
        }
        let brand = brand_of(&f);
        check_person_facts(&f.facts)?;
        let facts = plain_facts(&f.facts);
        // The file is written from memory: not over one that does not read
        // any more, and before anything else changes.
        let folder = match m.kind {
            Kind::Product => "products",
            Kind::Type => "types",
        };
        self.own_on_disk(&format!("{folder}/{own_id}.toml"), "material")?;
        match m.kind {
            Kind::Product => {
                let t = self.closest_type(&f.type_id)?;
                let mut p = (self.materials.data.own.products.get(own_id))
                    .cloned()
                    .ok_or(BUILT_IN)?;
                let new_type = p.type_id != t.id;
                if new_type && layer_linked(&self.materials.data, own_id) {
                    // A link joins products of one type: it ends first, so
                    // a link that cannot end keeps the product's type. A
                    // save that fails after it leaves a product without
                    // its link, never a link across two types.
                    self.unlink(own_id)?;
                }
                if new_type {
                    // Another type: the original's facts, starting values
                    // and cuts belong to the old one.
                    p.based_on = None;
                }
                p.product = name;
                p.brand = brand;
                p.type_id = t.id;
                p.facts = facts;
                saved(own::save_product(&self.config_dir, &p))?;
            }
            Kind::Type => {
                if !brand.is_empty() {
                    return Err(NEW_KIND_NO_BRAND.into());
                }
                // `m` is the own type itself: its facts, group and starts, and
                // what it has for a panel.
                let panel = self.materials.data.panels_of(own_id).to_vec();
                let mut file = own_type(own_id.to_string(), name, &m, panel, &facts);
                clear(&mut file, f.cleared);
                // Unused, but an older FlatCraft reads it.
                file.min_radius_mm =
                    (self.materials.data.own.types.get(own_id)).and_then(|t| t.min_radius_mm);
                saved(own::save_type(&self.config_dir, &file))?;
            }
        }
        self.reload_materials();
        Ok(())
    }

    /// Who uses the own material `own_id`, for the question before
    /// [`Session::delete_material`]: open documents with a step on it, the
    /// person's result records that name it (they stay), and the name of
    /// what a project that names it falls back to (its type for a
    /// product, the default material for a new kind).
    pub fn material_users(&self, own_id: &str) -> MaterialUsers {
        let projects_open = self
            .docs
            .iter()
            .filter(|d| d.document.job.steps.iter().any(|s| s.material_id == own_id))
            .count();
        let records = self
            .cut_log()
            .records()
            .iter()
            .filter(|r| {
                r.local.material == own_id
                    || r.record.product == own_id
                    || r.record.type_id == own_id
            })
            .count();
        // What `resolve_id` gives once it is gone, with the type a step
        // keeps for it.
        let data = &self.materials.data;
        let type_hint = data
            .material_ref(own_id)
            .map_or_else(|| own_id.to_string(), |m| m.type_id);
        let mut gone = data.clone();
        gone.own.types.remove(own_id);
        gone.own.products.remove(own_id);
        gone.own.links.remove(own_id);
        let found = gone.resolve_id(own_id, Some(&type_hint), "", &self.prefs.default_material);
        let fallback = gone
            .material_ref(&found.id)
            .map_or(found.id, |m| m.display_name());
        MaterialUsers {
            projects_open,
            records,
            fallback,
        }
    }

    /// Deletes the own material `own_id` with its link and its notes. Its
    /// records stay in the cut log and keep the type they were cut with;
    /// projects that name it fall back as [`Session::material_users`]
    /// says. Refused while own products use an own type as their type,
    /// and for the default material ([`IS_DEFAULT`]).
    pub fn delete_material(&mut self, own_id: &str) -> Result<(), String> {
        let m = self.own_material(own_id)?;
        if self.prefs.default_material == own_id {
            return Err(IS_DEFAULT.into());
        }
        if m.kind == Kind::Type {
            let users: Vec<String> = self
                .materials
                .data
                .own
                .products
                .values()
                .filter(|p| p.type_id == own_id)
                .map(|p| p.product.clone())
                .collect();
            if !users.is_empty() {
                return Err(format!(
                    "{} still use{} it as their type. Give them another type or delete them first.",
                    users.join(", "),
                    if users.len() == 1 { "s" } else { "" }
                ));
            }
        }
        own::delete_material(&self.config_dir, own_id)
            .map_err(|e| format!("Your material could not be deleted: {e}"))?;
        self.reload_materials();
        Ok(())
    }

    /// The person's notes on the material `id` (built-in or own), in
    /// `own/notes.toml`. Empty text removes them.
    pub fn set_notes(&mut self, id: &str, text: &str) -> Result<(), String> {
        if self.materials.data.material_ref(id).is_none() {
            return Err(format!("There is no material \"{id}\" on this computer."));
        }
        let mut notes = self.own_on_disk("notes.toml", "notes")?.notes;
        if text.trim().is_empty() {
            notes.remove(id);
        } else {
            notes.insert(id.to_string(), plain(text));
        }
        own::save_notes(&self.config_dir, &notes)
            .map_err(|e| format!("Your notes could not be saved: {e}"))?;
        self.reload_materials();
        Ok(())
    }

    /// Links the own product `own_id` to the built-in product
    /// `shipped_id`: its cuts count for that one from now on, and records
    /// and projects that name it are read as it. Its notes stay.
    pub fn link(&mut self, own_id: &str, shipped_id: &str) -> Result<(), String> {
        let m = self.own_material(own_id)?;
        if m.kind != Kind::Product {
            return Err("Only your own brand products link to a built-in product.".into());
        }
        let target = self
            .materials
            .data
            .material_ref(shipped_id)
            .filter(|t| !t.own && t.kind == Kind::Product)
            .ok_or("Pick a built-in brand product to link to.")?;
        if target.type_id != m.type_id {
            return Err(format!(
                "{} is another type of material than yours. Link only to a product of the same type.",
                target.display_name()
            ));
        }
        let mut links = self.own_on_disk("links.toml", "links")?.links;
        links.insert(own_id.to_string(), shipped_id.to_string());
        own::save_links(&self.config_dir, &links)
            .map_err(|e| format!("Your link could not be saved: {e}"))?;
        self.reload_materials();
        Ok(())
    }

    /// Ends the link of the own product `own_id`: its cuts count for it
    /// alone again. Nothing happens when it is not linked.
    pub fn unlink(&mut self, own_id: &str) -> Result<(), String> {
        self.own_material(own_id)?;
        let mut links = self.own_on_disk("links.toml", "links")?.links;
        if links.remove(own_id).is_none() {
            return Ok(());
        }
        own::save_links(&self.config_dir, &links)
            .map_err(|e| format!("Your link could not be removed: {e}"))?;
        self.reload_materials();
        Ok(())
    }
}
