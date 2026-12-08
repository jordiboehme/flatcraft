//! The own layer: what the person made, kept in `<config>/materials/own/`.
//! Nothing here is ever touched by an update of the shipped data.

use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::path::{Path, PathBuf};

use flatcraft_core::fsio::write_atomic;
use serde::{Deserialize, Serialize};

use crate::database::{parse, parse_product, stem};
use crate::model::{ProductFile, TypeFile};
use crate::validate::{DataError, check_facts, check_id, is_valid_id};

/// The own folder, below the config folder.
pub const OWN_DIR: &str = "materials/own";

/// Own ids start with this, so they never clash with shipped ids.
pub const OWN_PREFIX: &str = "own-";

/// Points left out of the fit: (report file id or own record id, cut index).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Hidden {
    pub reports: BTreeSet<(String, usize)>,
    pub own: BTreeSet<(String, usize)>,
}

#[derive(Serialize, Deserialize)]
struct Point {
    id: String,
    cut: usize,
}

#[derive(Default, Serialize, Deserialize)]
struct HiddenFile {
    #[serde(default)]
    reports: Vec<Point>,
    #[serde(default)]
    own: Vec<Point>,
}

/// Everything in the own folder. Loading never fails: a file that does not
/// read becomes one line in `diagnostics` and is skipped.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct OwnLayer {
    pub types: BTreeMap<String, TypeFile>,
    pub products: BTreeMap<String, ProductFile>,
    /// Own id -> shipped id.
    pub links: BTreeMap<String, String>,
    /// Notes by material id.
    pub notes: BTreeMap<String, String>,
    pub hidden: Hidden,
    pub diagnostics: Vec<String>,
}

fn own_root(config_dir: &Path) -> PathBuf {
    config_dir.join(OWN_DIR)
}

fn rel(name: &str) -> String {
    format!("{OWN_DIR}/{name}")
}

/// The toml files of one folder, sorted; a missing folder is empty.
fn toml_files(dir: &Path) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.is_file() && p.extension().is_some_and(|e| e == "toml"))
        .collect();
    files.sort();
    files
}

fn id_rules(path: &str, what: &str, id: &str) -> Result<(), DataError> {
    check_id(path, what, id)?;
    if !id.starts_with(OWN_PREFIX) {
        return Err(DataError::new(
            path,
            format!(
                "the id \"{id}\" must start with \"{OWN_PREFIX}\" (shipped ids are not for own {what}s)"
            ),
        ));
    }
    if stem(path) != id {
        return Err(DataError::new(
            path,
            format!("the id \"{id}\" must be the file name \"{}\"", stem(path)),
        ));
    }
    Ok(())
}

fn read_type(path: &str, text: &str) -> Result<TypeFile, DataError> {
    let t: TypeFile = parse(path, text)?;
    id_rules(path, "type", &t.id)?;
    check_facts(
        path,
        Some(t.overcut_mm),
        Some(t.corner_mode),
        t.min_radius_mm,
        t.thickness_um.as_ref(),
        t.grammage_gsm.as_ref(),
    )?;
    Ok(t)
}

fn read_product(path: &str, text: &str) -> Result<ProductFile, DataError> {
    let p = parse_product(path, text)?;
    id_rules(path, "product", &p.id)?;
    check_facts(
        path,
        p.facts.overcut_mm,
        p.facts.corner_mode,
        p.facts.min_radius_mm,
        p.facts.thickness_um.as_ref(),
        p.facts.grammage_gsm.as_ref(),
    )?;
    Ok(p)
}

impl OwnLayer {
    /// Reads the own folder. Never fails.
    pub fn load(config_dir: &Path) -> OwnLayer {
        let root = own_root(config_dir);
        let mut own = OwnLayer::default();

        for (sub, is_type) in [("types", true), ("products", false)] {
            for file in toml_files(&root.join(sub)) {
                let name = file.file_name().unwrap_or_default().to_string_lossy();
                let path = rel(&format!("{sub}/{name}"));
                let text = match std::fs::read_to_string(&file) {
                    Ok(t) => t,
                    Err(e) => {
                        own.diagnostics
                            .push(DataError::new(path, e.to_string()).to_string());
                        continue;
                    }
                };
                if is_type {
                    match read_type(&path, &text) {
                        Ok(t) => {
                            own.types.insert(t.id.clone(), t);
                        }
                        Err(e) => own.diagnostics.push(e.to_string()),
                    }
                } else {
                    match read_product(&path, &text) {
                        Ok(p) => {
                            own.products.insert(p.id.clone(), p);
                        }
                        Err(e) => own.diagnostics.push(e.to_string()),
                    }
                }
            }
        }

        own.links = read_map(&root, "links.toml", &mut own.diagnostics);
        own.notes = read_map(&root, "notes.toml", &mut own.diagnostics);
        if let Some(text) = read_text(&root, "hidden.toml", &mut own.diagnostics) {
            match toml::from_str::<HiddenFile>(&text) {
                Ok(h) => {
                    let set = |v: Vec<Point>| v.into_iter().map(|p| (p.id, p.cut)).collect();
                    own.hidden = Hidden {
                        reports: set(h.reports),
                        own: set(h.own),
                    };
                }
                Err(e) => own
                    .diagnostics
                    .push(DataError::new(rel("hidden.toml"), e.message().to_string()).to_string()),
            }
        }
        own
    }
}

/// The text of one own file; `None` when it is not there or does not read.
fn read_text(root: &Path, name: &str, diagnostics: &mut Vec<String>) -> Option<String> {
    match std::fs::read_to_string(root.join(name)) {
        Ok(t) => Some(t),
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(e) => {
            diagnostics.push(DataError::new(rel(name), e.to_string()).to_string());
            None
        }
    }
}

/// A file of `key = "value"` lines.
fn read_map(root: &Path, name: &str, diagnostics: &mut Vec<String>) -> BTreeMap<String, String> {
    let Some(text) = read_text(root, name, diagnostics) else {
        return BTreeMap::new();
    };
    match parse::<BTreeMap<String, String>>(&rel(name), &text) {
        Ok(m) => m,
        Err(e) => {
            diagnostics.push(e.to_string());
            BTreeMap::new()
        }
    }
}

fn invalid(message: String) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message)
}

fn write_file(config_dir: &Path, name: &str, text: &str) -> io::Result<()> {
    let path = own_root(config_dir).join(name);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    write_atomic(&path, text.as_bytes())
}

fn to_toml<T: Serialize>(value: &T) -> io::Result<String> {
    toml::to_string_pretty(value).map_err(|e| invalid(e.to_string()))
}

fn own_id(id: &str) -> io::Result<()> {
    if is_valid_id(id) && id.starts_with(OWN_PREFIX) {
        Ok(())
    } else {
        Err(invalid(format!("\"{id}\" is not an own material id")))
    }
}

pub fn save_notes(config_dir: &Path, notes: &BTreeMap<String, String>) -> io::Result<()> {
    write_file(config_dir, "notes.toml", &to_toml(notes)?)
}

pub fn save_links(config_dir: &Path, links: &BTreeMap<String, String>) -> io::Result<()> {
    write_file(config_dir, "links.toml", &to_toml(links)?)
}

pub fn save_hidden(config_dir: &Path, hidden: &Hidden) -> io::Result<()> {
    let points = |s: &BTreeSet<(String, usize)>| {
        s.iter()
            .map(|(id, cut)| Point {
                id: id.clone(),
                cut: *cut,
            })
            .collect()
    };
    let file = HiddenFile {
        reports: points(&hidden.reports),
        own: points(&hidden.own),
    };
    write_file(config_dir, "hidden.toml", &to_toml(&file)?)
}

pub fn save_type(config_dir: &Path, t: &TypeFile) -> io::Result<()> {
    own_id(&t.id)?;
    write_file(config_dir, &format!("types/{}.toml", t.id), &to_toml(t)?)
}

pub fn save_product(config_dir: &Path, p: &ProductFile) -> io::Result<()> {
    own_id(&p.id)?;
    write_file(config_dir, &format!("products/{}.toml", p.id), &to_toml(p)?)
}

/// Deletes an own type or product with its link and note. Its cut records
/// stay in the cut log. A material that is not there is not an error.
pub fn delete_material(config_dir: &Path, id: &str) -> io::Result<()> {
    own_id(id)?;
    let root = own_root(config_dir);
    for sub in ["types", "products"] {
        match std::fs::remove_file(root.join(sub).join(format!("{id}.toml"))) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
    }
    let mut diagnostics = Vec::new();
    for (name, is_links) in [("links.toml", true), ("notes.toml", false)] {
        let mut map = read_map(&root, name, &mut diagnostics);
        if map.remove(id).is_some() {
            if is_links {
                save_links(config_dir, &map)?;
            } else {
                save_notes(config_dir, &map)?;
            }
        }
    }
    Ok(())
}

/// The letters a name folds to: lower case, accents dropped, `ß` as "ss".
fn fold(c: char) -> Option<&'static str> {
    Some(match c {
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'À' | 'Á' | 'Â' | 'Ã' | 'Ä' | 'Å' => "a",
        'æ' | 'Æ' => "ae",
        'ç' | 'Ç' => "c",
        'è' | 'é' | 'ê' | 'ë' | 'È' | 'É' | 'Ê' | 'Ë' => "e",
        'ì' | 'í' | 'î' | 'ï' | 'Ì' | 'Í' | 'Î' | 'Ï' => "i",
        'ð' | 'Ð' => "d",
        'ñ' | 'Ñ' => "n",
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'Ò' | 'Ó' | 'Ô' | 'Õ' | 'Ö' | 'Ø' => "o",
        'ù' | 'ú' | 'û' | 'ü' | 'Ù' | 'Ú' | 'Û' | 'Ü' => "u",
        'ý' | 'ÿ' | 'Ý' => "y",
        'ß' => "ss",
        'þ' | 'Þ' => "th",
        _ => return None,
    })
}

/// Lower case, accents folded, every run of spaces and punctuation one
/// `sep`, no `sep` at either end.
pub(crate) fn slug(text: &str, sep: char) -> String {
    let mut out = String::new();
    let mut pending = false;
    let push = |s: &str, out: &mut String, pending: &mut bool| {
        if *pending && !out.is_empty() {
            out.push(sep);
        }
        *pending = false;
        out.push_str(s);
    };
    for c in text.chars() {
        if c.is_ascii_alphanumeric() {
            push(&c.to_ascii_lowercase().to_string(), &mut out, &mut pending);
        } else if let Some(f) = fold(c) {
            push(f, &mut out, &mut pending);
        } else {
            pending = true;
        }
    }
    out
}

/// A new own id: `own-<slug>-<4 hex>`, not in `taken`.
pub fn new_own_id(name: &str, taken: &[&str]) -> String {
    let mut slug = slug(name, '-');
    slug.truncate(60);
    let slug = slug.trim_end_matches('-');
    let slug = if slug.is_empty() { "material" } else { slug };
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos() as u64);
    let mut mixed = nanos.wrapping_mul(0x9E37_79B9_7F4A_7C15);
    loop {
        let id = format!("{OWN_PREFIX}{slug}-{:04x}", (mixed >> 48) & 0xffff);
        if !taken.contains(&id.as_str()) {
            return id;
        }
        mixed = mixed.wrapping_add(0x9E37_79B9_7F4A_7C15);
    }
}
