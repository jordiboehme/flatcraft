//! Preset store: system presets plus user presets with inheritance.

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use serde::Serialize;
use serde::de::DeserializeOwned;
use toml::{Table, Value};

use crate::lining_up::{self, LiningUp, MATS_FILE, MatField, MatType, OwnValue};
use crate::presets;
use crate::profile::{
    Media, PlotterProfile, Protocol, TransportSpec, imitated, imitated_or_self, simulator_id,
};

const PLOTTER_REPLACE_KEYS: &[&str] = &[
    "protocol",
    "transport",
    "knife_compensation",
    "speed_range",
    "force_range",
    "passes_range",
];
/// Keys of older versions that no longer exist; dropped when a user preset is loaded.
const LEGACY_PLOTTER_KEYS: &[&str] = &["margins"];
/// Keys of a mat that are worked out from the measured values
/// ([`ProfileStore::lined_up`]); dropped when a user preset is loaded.
const WORKED_OUT_MAT_KEYS: &[&str] = &["free_edge_mm", "lies"];
/// Keys a preset sets for itself, never inherited or compared with its
/// parent. Notes belong to one preset: a child starts without them.
const META_KEYS: &[&str] = &["id", "name", "inherits", "tested", NOTES_KEY];

const NOTES_KEY: &str = "notes";

/// The file in the user preset folder that holds the person's notes on
/// system presets, so the system presets stay as they ship:
/// `[plotters]` table of id = "notes".
pub const PRESET_NOTES_FILE: &str = "preset-notes.toml";

#[derive(Debug, thiserror::Error)]
pub enum ProfileError {
    #[error("cannot read or write {path}: {source}")]
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("cannot parse {path}: {source}")]
    Toml {
        path: PathBuf,
        source: toml::de::Error,
    },
    #[error("cannot serialise preset: {0}")]
    Serialize(#[from] toml::ser::Error),
    #[error("unknown preset '{id}'")]
    UnknownPreset { id: String },
    #[error("preset '{id}' has a bad parent: {reason}")]
    Inheritance { id: String, reason: String },
    #[error("preset '{id}' is invalid: {reason}")]
    Invalid { id: String, reason: String },
    #[error("your preset '{id}' has the id of a built-in preset")]
    ShadowsSystem { id: String },
    #[error("mat '{name}': {reason}")]
    Mat { name: String, reason: String },
    #[error("preset file {path} has no id")]
    MissingId { path: PathBuf },
}

/// A user preset file that was skipped at load, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PresetDiagnostic {
    pub path: PathBuf,
    pub reason: String,
    /// The preset id the file is for: its own `id` when that could be
    /// read, else its file name (a preset file is named after its id).
    /// `None` for files that are not presets (the notes, the mats).
    pub id: Option<String>,
    /// The file was skipped because a built-in preset has its id.
    pub shadows_system: bool,
}

/// Longest reason a diagnostic keeps, in chars.
const MAX_REASON_CHARS: usize = 300;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PresetInfo {
    pub id: String,
    pub name: String,
    pub system: bool,
    pub inherits: Option<String>,
    /// A synthetic simulator entry (`simulator:<plotter id>`, see
    /// [`crate::profile::simulator_id`]): not a preset, never saved,
    /// edited or deleted. Lists of presets to edit leave it out.
    pub simulator: bool,
    /// A developer-only preset (the test machine): lists leave it out
    /// unless the developer switch is on.
    pub developer: bool,
    /// How to bring an exported file into the other program (export
    /// presets).
    pub import_hint: Option<String>,
}

/// The dotted key of `k` below `prefix` (the top level: an empty prefix).
fn dotted(prefix: &str, k: &str) -> String {
    if prefix.is_empty() {
        k.to_string()
    } else {
        format!("{prefix}.{k}")
    }
}

/// True if the table at the dotted key `key` is replaced whole: `key`
/// matches one of `replace_keys`, dotted paths in which `*` stands for any
/// one name (`overrides.*.corner_mode`).
fn replaced(key: &str, replace_keys: &[&str]) -> bool {
    replace_keys.iter().any(|pattern| {
        let mut want = pattern.split('.');
        let mut have = key.split('.');
        loop {
            match (want.next(), have.next()) {
                (None, None) => return true,
                (Some(w), Some(h)) if w == "*" || w == h => {}
                _ => return false,
            }
        }
    })
}

/// Merge `over` onto `base`. Plain sub-tables merge key by key. Tables at
/// the dotted keys in `replace_keys` (`*` stands for any one name, see
/// [`replaced`]) and any array value are replaced whole; a key with such a
/// name somewhere else merges like any other table.
pub fn merge_tables(base: &Table, over: &Table, replace_keys: &[&str]) -> Table {
    merge_at("", base, over, replace_keys)
}

fn merge_at(prefix: &str, base: &Table, over: &Table, replace_keys: &[&str]) -> Table {
    let mut out = base.clone();
    for (k, v) in over {
        let key = dotted(prefix, k);
        let merged = match (out.get(k), v) {
            (Some(Value::Table(b)), Value::Table(o)) if !replaced(&key, replace_keys) => {
                Value::Table(merge_at(&key, b, o, replace_keys))
            }
            _ => v.clone(),
        };
        out.insert(k.clone(), merged);
    }
    out
}

/// Fields of `profile` that differ from `parent`, same nesting rules as merge.
fn diff_tables(parent: &Table, profile: &Table, replace_keys: &[&str]) -> Table {
    diff_at("", parent, profile, replace_keys)
}

fn diff_at(prefix: &str, parent: &Table, profile: &Table, replace_keys: &[&str]) -> Table {
    let mut out = Table::new();
    for (k, v) in profile {
        if prefix.is_empty() && META_KEYS.contains(&k.as_str()) {
            continue;
        }
        let key = dotted(prefix, k);
        match (parent.get(k), v) {
            (Some(Value::Table(p)), Value::Table(c)) if !replaced(&key, replace_keys) => {
                let d = diff_at(&key, p, c, replace_keys);
                if !d.is_empty() {
                    out.insert(k.clone(), Value::Table(d));
                }
            }
            (Some(p), c) if p == c => {}
            _ => {
                out.insert(k.clone(), v.clone());
            }
        }
    }
    out
}

/// First dotted key the parent has that the child lacks (a removal).
fn find_removed(
    prefix: &str,
    parent: &Table,
    child: &Table,
    replace_keys: &[&str],
) -> Option<String> {
    for (k, pv) in parent {
        if prefix.is_empty() && META_KEYS.contains(&k.as_str()) {
            continue;
        }
        let key = if prefix.is_empty() {
            k.clone()
        } else {
            format!("{prefix}.{k}")
        };
        match (child.get(k), pv) {
            (None, _) => return Some(key),
            (Some(Value::Table(c)), Value::Table(p)) if !replaced(&key, replace_keys) => {
                if let Some(r) = find_removed(&key, p, c, replace_keys) {
                    return Some(r);
                }
            }
            _ => {}
        }
    }
    None
}

fn media_id(v: &Value) -> Option<&str> {
    v.as_table()?.get("id")?.as_str()
}

/// Merges two `media` lists by mat id: an entry of `own` replaces the parent mat with the same
/// id (in place), a new id is appended, and `hidden = true` removes the parent mat from the list.
fn merge_media(preset: &str, parent: &[Value], own: &[Value]) -> Result<Vec<Value>, ProfileError> {
    let mut seen: Vec<&str> = Vec::new();
    for mat in own.iter().filter_map(media_id) {
        if seen.contains(&mat) {
            return Err(ProfileError::Invalid {
                id: preset.to_string(),
                reason: format!("mat id '{mat}' is used twice"),
            });
        }
        seen.push(mat);
    }
    let mut out: Vec<Value> = parent.to_vec();
    for e in own {
        let Some(mat) = media_id(e) else {
            out.push(e.clone());
            continue;
        };
        let hidden = e.get("hidden").and_then(Value::as_bool).unwrap_or(false);
        let at = out.iter().position(|m| media_id(m) == Some(mat));
        match (at, hidden) {
            (Some(i), true) => {
                out.remove(i);
            }
            (None, true) => {
                return Err(ProfileError::Invalid {
                    id: preset.to_string(),
                    reason: format!(
                        "Mat '{mat}' is hidden, but there is no built-in mat with that id to hide."
                    ),
                });
            }
            (Some(i), false) => out[i] = e.clone(),
            (None, false) => out.push(e.clone()),
        }
    }
    Ok(out)
}

/// The `media` entries a user preset must store: mats that differ from the parent or are new,
/// and `{ id, hidden = true }` for parent mats the profile no longer lists.
fn diff_media(parent: &[Value], own: &[Value]) -> Vec<Value> {
    let mut out: Vec<Value> = own
        .iter()
        .filter(|m| !parent.contains(m))
        .cloned()
        .collect();
    for p in parent {
        let Some(id) = media_id(p) else { continue };
        if !own.iter().any(|m| media_id(m) == Some(id)) {
            let mut t = Table::new();
            t.insert("id".into(), Value::String(id.to_string()));
            t.insert("hidden".into(), Value::Boolean(true));
            out.push(Value::Table(t));
        }
    }
    out
}

/// Checks every mat of `p` ([`crate::Media::validate`]) and that no mat id is used twice.
pub fn validate_media(id: &str, p: &PlotterProfile) -> Result<(), ProfileError> {
    for (i, m) in p.media.iter().enumerate() {
        if p.media[..i].iter().any(|o| o.id == m.id) {
            return Err(ProfileError::Invalid {
                id: id.to_string(),
                reason: format!("mat id '{}' is used twice", m.id),
            });
        }
        m.validate().map_err(|e| ProfileError::Invalid {
            id: id.to_string(),
            reason: e.to_string(),
        })?;
    }
    Ok(())
}

/// Refuses the simulator transport on a preset: only the synthetic
/// simulator profiles have it, and they are never saved.
fn no_simulator_transport(p: &PlotterProfile) -> Result<(), ProfileError> {
    if p.transport == TransportSpec::Simulator {
        return Err(invalid(
            &p.id,
            "the Simulator transport is only for the built-in simulator entries. Use USB or File."
                .into(),
        ));
    }
    Ok(())
}

/// Why an HPGL preset over USB is refused: its ids are not one of
/// [`HPGL_PRINTER_IDS`](crate::link::HPGL_PRINTER_IDS).
pub const HPGL_USB_IDS_ONLY: &str = "HPGL goes over USB only to the printer-class cutters FlatCraft knows (0483:5750 and 7447:5419). Set the transport to File, or start from one of those presets.";

/// Refuses an HPGL preset over USB unless its ids are those of a
/// printer-class cutter FlatCraft knows (hpgl.md section 10). This is the
/// only preset-level USB refusal of HPGL.
fn hpgl_usb_ids_only(p: &PlotterProfile) -> Result<(), ProfileError> {
    if let (Protocol::Hpgl { .. }, TransportSpec::Usb { vid, pid }) = (&p.protocol, &p.transport)
        && !crate::link::HPGL_PRINTER_IDS.contains(&(*vid, *pid))
    {
        return Err(invalid(&p.id, HPGL_USB_IDS_ONLY.into()));
    }
    Ok(())
}

/// Plotter-language values a GPGL or HPGL machine must have (own or inherited).
/// Export machines may leave them out.
const PLOTTER_LANGUAGE_KEYS: &[&str] = &[
    "units_per_mm",
    "axis",
    "scale_x",
    "scale_y",
    "knife_compensation",
    "blade_offset_mm",
    "speed_range",
    "force_range",
    "passes_range",
    "capabilities",
    "flatten_tolerance_mm",
];

fn require_plotter_language_keys(id: &str, t: &Table) -> Result<(), ProfileError> {
    let is_plotter = t
        .get("protocol")
        .and_then(Value::as_table)
        .is_some_and(|p| p.contains_key("Gpgl") || p.contains_key("Hpgl"));
    if is_plotter && let Some(k) = PLOTTER_LANGUAGE_KEYS.iter().find(|k| !t.contains_key(**k)) {
        return Err(invalid(
            id,
            format!(
                "a GPGL or HPGL machine needs '{k}' (set it here or inherit it from a preset that has it)"
            ),
        ));
    }
    Ok(())
}

/// Ids are kebab-case: `^[a-z0-9]+(-[a-z0-9]+)*$`.
fn validate_id(id: &str) -> Result<(), ProfileError> {
    let ok = !id.is_empty()
        && id.split('-').all(|seg| {
            !seg.is_empty()
                && seg
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        });
    if ok {
        Ok(())
    } else {
        Err(ProfileError::Invalid {
            id: id.to_string(),
            reason: "ids use lowercase letters, digits and single hyphens, like 'my-cutter-2'"
                .into(),
        })
    }
}

fn own_keys(t: &Table, kind: Kind, out: &mut Vec<String>) {
    flatten_keys("", t, kind.replace_keys(), out);
}

fn flatten_keys(prefix: &str, t: &Table, replace_keys: &[&str], out: &mut Vec<String>) {
    for (k, v) in t {
        if prefix.is_empty() && META_KEYS.contains(&k.as_str()) {
            continue;
        }
        let key = if prefix.is_empty() {
            k.clone()
        } else {
            format!("{prefix}.{k}")
        };
        match v {
            Value::Table(sub) if !replaced(&key, replace_keys) => {
                flatten_keys(&key, sub, replace_keys, out)
            }
            Value::Array(mats) if prefix.is_empty() && k == "media" => {
                out.extend(
                    mats.iter()
                        .filter_map(media_id)
                        .map(|id| format!("media.{id}")),
                );
            }
            _ => out.push(key),
        }
    }
}

const KNIFE_KEY: &str = "knife_compensation";
const BLADE_KEY: &str = "blade_offset_mm";
const DETAIL_KEY: &str = "detail_offset_mm";

/// A number of a preset table: `1` counts as `1.0`, as serde reads it.
fn number(v: &Value) -> Option<f64> {
    v.as_float().or_else(|| v.as_integer().map(|i| i as f64))
}

fn mm(t: &Table, key: &str) -> Option<f64> {
    t.get(key).and_then(number)
}

/// The host offset `t` itself says, mm.
fn host_offset(t: &Table) -> Option<f64> {
    number(t.get(KNIFE_KEY)?.get("Host")?.get("offset_mm")?)
}

/// The offsets of a shipped preset whose size limits count from another
/// offset than its blade (the Silhouette plotters).
#[derive(Debug, Clone, Copy)]
struct ShippedOffsets {
    blade_mm: f64,
    /// Also the blade offset these presets had up to 0.3.
    detail_mm: f64,
}

/// Reads the offsets of the user preset `own` against its resolved
/// `parent`, as the build that saved them meant them. Up to 0.3 there was
/// one offset, 0.25 mm on the Silhouette presets, and a file has only what
/// differed from its parent then. A build with both offsets writes them
/// both ([`ProfileStore::save`]), so a file that lacks one is an old one:
///
/// - A blade offset without a detail offset is the person's: the size
///   limits count from it, as they did.
/// - A host offset without a blade offset, of the old default: never the
///   person's choice, so both take the blade of the parent. When that one
///   only stands in for the old default (`filled_in`, see
///   [`ProfileStore::blade_filled_in`]), they take the shipped one.
/// - Any other host offset stays. The blade beside it is that of the
///   parent, or the old default where the parent's moved with the preset.
///
/// A parent whose own limits do not count from the shipped detail offset
/// had its blade set in an old build: 0.25 was no default below it.
fn read_old_offsets(
    parent: &mut Table,
    own: &mut Table,
    shipped: Option<ShippedOffsets>,
    filled_in: bool,
) {
    if own.contains_key(BLADE_KEY) {
        if !own.contains_key(DETAIL_KEY) {
            parent.remove(DETAIL_KEY);
        }
        return;
    }
    let (Some(shipped), Some(host), Some(blade), Some(detail)) = (
        shipped,
        host_offset(own),
        mm(parent, BLADE_KEY),
        mm(parent, DETAIL_KEY),
    ) else {
        return;
    };
    // A tool without an offset has nothing to follow, and the blade of any
    // other old parent is inherited as it is.
    if blade == 0.0 || detail != shipped.detail_mm {
        return;
    }
    let new_blade = if host == shipped.detail_mm {
        let new = if filled_in { shipped.blade_mm } else { blade };
        if let Some(Value::Table(knife)) = own.get_mut(KNIFE_KEY)
            && let Some(Value::Table(h)) = knife.get_mut("Host")
        {
            h.insert("offset_mm".into(), Value::Float(new));
        }
        new
    } else if host == shipped.blade_mm {
        host
    } else if blade == shipped.blade_mm {
        shipped.detail_mm
    } else {
        blade
    };
    own.insert(BLADE_KEY.into(), Value::Float(new_blade));
}

/// What the size limits of the preset table `t` count from, as
/// [`PlotterProfile::limit_offset_mm`]; `None` when it has no limits.
fn limit_of(t: &Table) -> Option<f64> {
    let blade = mm(t, BLADE_KEY).filter(|b| *b > 0.0)?;
    Some(mm(t, DETAIL_KEY).unwrap_or(blade))
}

#[derive(Debug, Clone)]
struct Entry {
    table: Table,
    system: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Plotter,
}

impl Kind {
    fn replace_keys(self) -> &'static [&'static str] {
        match self {
            Kind::Plotter => PLOTTER_REPLACE_KEYS,
        }
    }
    fn dir(self) -> &'static str {
        match self {
            Kind::Plotter => "plotters",
        }
    }
}

#[derive(Debug)]
pub struct ProfileStore {
    user_dir: PathBuf,
    plotters: BTreeMap<String, Entry>,
    /// User preset files that could not be loaded.
    diagnostics: Vec<PresetDiagnostic>,
    /// The person's notes on system presets ([`PRESET_NOTES_FILE`]).
    system_notes: SystemNotes,
    /// The mats of the brands and the person, and the measured values.
    lining_up: LiningUp,
    /// Counts saves and deletes.
    revision: u64,
    /// Resolved profiles of this revision, so a GUI can ask every frame.
    cache: Mutex<Resolved>,
}

/// Profiles resolved since the last save or delete. Only good ones: an
/// error is resolved again (it is rare and its type is not `Clone`). The
/// plotter list ([`ProfileStore::plotters`]) is kept whole, so a broken
/// preset is not resolved again on every call for its simulator entry.
#[derive(Debug, Clone, Default)]
struct Resolved {
    plotters: HashMap<String, PlotterProfile>,
    plotter_list: Option<Vec<PresetInfo>>,
    developer_list: Option<Vec<PresetInfo>>,
    /// The plotter model of each preset asked for
    /// ([`ProfileStore::model_of`]): every reader of a job asks for it.
    models: HashMap<String, Option<String>>,
}

impl Clone for ProfileStore {
    fn clone(&self) -> Self {
        Self {
            user_dir: self.user_dir.clone(),
            plotters: self.plotters.clone(),
            diagnostics: self.diagnostics.clone(),
            system_notes: self.system_notes.clone(),
            lining_up: self.lining_up.clone(),
            revision: self.revision,
            cache: Mutex::new(self.resolved().clone()),
        }
    }
}

/// The person's notes on system presets, by kind and id.
#[derive(Debug, Clone, Default)]
struct SystemNotes {
    plotters: BTreeMap<String, String>,
    /// The file could not be read: it is never written over.
    broken: bool,
}

impl SystemNotes {
    fn map(&self, kind: Kind) -> &BTreeMap<String, String> {
        match kind {
            Kind::Plotter => &self.plotters,
        }
    }

    fn map_mut(&mut self, kind: Kind) -> &mut BTreeMap<String, String> {
        match kind {
            Kind::Plotter => &mut self.plotters,
        }
    }

    /// Reads [`PRESET_NOTES_FILE`]; a missing file is no notes.
    fn read(path: &Path) -> Result<Self, String> {
        let text = match fs::read_to_string(path) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(e) => return Err(e.to_string()),
        };
        let table = text.parse::<Table>().map_err(|e| e.to_string())?;
        let mut out = Self::default();
        let kind = Kind::Plotter;
        if let Some(t) = table.get(kind.dir()) {
            let t = t
                .as_table()
                .ok_or_else(|| format!("[{}] must be a table", kind.dir()))?;
            for (id, v) in t {
                let v = v
                    .as_str()
                    .ok_or_else(|| format!("the notes of '{id}' must be text"))?;
                out.map_mut(kind).insert(id.clone(), v.to_string());
            }
        }
        Ok(out)
    }

    fn to_toml(&self) -> Result<String, toml::ser::Error> {
        let mut table = Table::new();
        let kind = Kind::Plotter;
        let t: Table = self
            .map(kind)
            .iter()
            .map(|(k, v)| (k.clone(), Value::String(v.clone())))
            .collect();
        if !t.is_empty() {
            table.insert(kind.dir().into(), Value::Table(t));
        }
        toml::to_string_pretty(&table)
    }
}

/// Notes as stored: trimmed at the end, `None` when nothing is left.
fn clean_notes(text: &str) -> Option<String> {
    let t = text.trim_end();
    (!t.trim().is_empty()).then(|| t.to_string())
}

/// A preset compiled into the app. A broken one is an error, never a panic.
fn parse_system(src: &str, id: &str) -> Result<Table, ProfileError> {
    src.parse::<Table>().map_err(|e| ProfileError::Invalid {
        id: id.to_string(),
        reason: format!("the built-in preset is broken: {e}"),
    })
}

fn invalid(id: &str, reason: String) -> ProfileError {
    ProfileError::Invalid {
        id: id.to_string(),
        reason,
    }
}

fn mat_error(name: &str, reason: String) -> ProfileError {
    ProfileError::Mat {
        name: name.to_string(),
        reason,
    }
}

/// The shipped mats and values `text`. Broken ones are an error, never a
/// panic, as for a preset.
fn parse_shipped(text: &str) -> Result<LiningUp, ProfileError> {
    LiningUp::parse_shipped(text).map_err(|e| invalid("shipped mats", e))
}

fn id_of(t: &Table) -> Option<&str> {
    t.get("id").and_then(Value::as_str)
}

impl ProfileStore {
    /// The folder the user presets are loaded from ([`ProfileStore::load`]).
    pub fn user_dir(&self) -> &Path {
        &self.user_dir
    }

    /// Load the system presets and the user presets under `user_dir`
    /// (`plotters/*.toml`), with the notes and the mats beside them. A
    /// missing dir is fine.
    pub fn load(user_dir: &Path) -> Result<Self, ProfileError> {
        Self::load_with(user_dir, lining_up::SHIPPED)
    }

    /// [`ProfileStore::load`] with other shipped mats and values, for the
    /// tests.
    #[doc(hidden)]
    pub fn load_with(user_dir: &Path, shipped: &str) -> Result<Self, ProfileError> {
        Self::load_from(user_dir, parse_shipped(shipped)?)
    }

    fn load_from(user_dir: &Path, lining_up: LiningUp) -> Result<Self, ProfileError> {
        let mut store = ProfileStore {
            user_dir: user_dir.to_path_buf(),
            plotters: BTreeMap::new(),
            diagnostics: Vec::new(),
            system_notes: SystemNotes::default(),
            lining_up,
            revision: 0,
            cache: Mutex::default(),
        };
        let notes_path = user_dir.join(PRESET_NOTES_FILE);
        match SystemNotes::read(&notes_path) {
            Ok(n) => store.system_notes = n,
            Err(reason) => {
                store.system_notes.broken = true;
                store.diagnostics.push(PresetDiagnostic {
                    path: notes_path,
                    reason,
                    id: None,
                    shadows_system: false,
                });
            }
        }
        let mats_path = user_dir.join(MATS_FILE);
        if let Err(reason) = store.lining_up.read_own(&mats_path) {
            store.diagnostics.push(PresetDiagnostic {
                path: mats_path,
                reason,
                id: None,
                shadows_system: false,
            });
        }
        store.insert_system()?;
        store.load_user_dir(Kind::Plotter)?;
        Ok(store)
    }

    /// The built-in presets only: no user folder is read, and nothing is
    /// ever saved from this store. For the xtask and the tests.
    pub fn system() -> Self {
        let mut store = ProfileStore {
            user_dir: PathBuf::new(),
            plotters: BTreeMap::new(),
            diagnostics: Vec::new(),
            system_notes: SystemNotes::default(),
            lining_up: parse_shipped(lining_up::SHIPPED)
                .expect("the shipped mats parse (a test guards it)"),
            revision: 0,
            cache: Mutex::default(),
        };
        store
            .insert_system()
            .expect("the built-in presets parse (a test guards it)");
        store
    }

    fn insert_system(&mut self) -> Result<(), ProfileError> {
        let store = self;
        for (id, src) in presets::PLOTTERS {
            store.plotters.insert(
                id.to_string(),
                Entry {
                    table: parse_system(src, id)?,
                    system: true,
                },
            );
        }
        Ok(())
    }

    fn resolved(&self) -> std::sync::MutexGuard<'_, Resolved> {
        self.cache.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Reads the user presets again (after the person fixed or removed a
    /// file), keeping the system presets. Cached profiles are dropped and
    /// the revision moves on.
    pub fn reload(&mut self) -> Result<(), ProfileError> {
        let revision = self.revision;
        *self = Self::load_from(&self.user_dir, self.lining_up.shipped_only())?;
        self.revision = revision + 1;
        Ok(())
    }

    /// Counts the saves and deletes of this store. Resolved profiles are
    /// cached per revision.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Notes a change of the presets: every cached profile may be stale
    /// (a parent changes its children).
    fn changed(&mut self) {
        self.revision += 1;
        *self.resolved() = Resolved::default();
    }

    fn map(&self, kind: Kind) -> &BTreeMap<String, Entry> {
        match kind {
            Kind::Plotter => &self.plotters,
        }
    }

    fn map_mut(&mut self, kind: Kind) -> &mut BTreeMap<String, Entry> {
        match kind {
            Kind::Plotter => &mut self.plotters,
        }
    }

    fn load_user_dir(&mut self, kind: Kind) -> Result<(), ProfileError> {
        let dir = self.user_dir.join(kind.dir());
        if !dir.is_dir() {
            return Ok(());
        }
        let io = |path: &Path, source| ProfileError::Io {
            path: path.to_path_buf(),
            source,
        };
        let mut files: Vec<PathBuf> = Vec::new();
        for e in fs::read_dir(&dir).map_err(|e| io(&dir, e))? {
            let p = e.map_err(|e| io(&dir, e))?.path();
            if p.extension().is_some_and(|x| x == "toml") {
                files.push(p);
            }
        }
        files.sort();
        let mut seen: BTreeMap<String, PathBuf> = BTreeMap::new();
        for path in files {
            match self.load_user_file(kind, &path, &seen) {
                Ok((id, table)) => {
                    seen.insert(id.clone(), path.clone());
                    self.map_mut(kind).insert(
                        id,
                        Entry {
                            table,
                            system: false,
                        },
                    );
                }
                Err(e) => {
                    let mut reason = e.to_string();
                    if matches!(e, ProfileError::ShadowsSystem { .. }) {
                        reason.push_str(". The file is not loaded and is left as it is: give it a new id and file name to use it again");
                    }
                    if let Some((cut, _)) = reason.char_indices().nth(MAX_REASON_CHARS) {
                        reason.truncate(cut);
                        reason.push_str("...");
                    }
                    let shadows_system = matches!(e, ProfileError::ShadowsSystem { .. });
                    let id = match &e {
                        ProfileError::ShadowsSystem { id }
                        | ProfileError::Invalid { id, .. }
                        | ProfileError::Inheritance { id, .. } => Some(id.clone()),
                        _ => path
                            .file_stem()
                            .and_then(|s| s.to_str())
                            .map(str::to_string),
                    };
                    self.diagnostics.push(PresetDiagnostic {
                        path,
                        reason,
                        id,
                        shadows_system,
                    });
                }
            }
        }
        Ok(())
    }

    /// Reads one user preset file. The first file of an id wins.
    fn load_user_file(
        &self,
        kind: Kind,
        path: &Path,
        seen: &BTreeMap<String, PathBuf>,
    ) -> Result<(String, Table), ProfileError> {
        let text = fs::read_to_string(path).map_err(|source| ProfileError::Io {
            path: path.to_path_buf(),
            source,
        })?;
        let mut table = text.parse::<Table>().map_err(|source| ProfileError::Toml {
            path: path.to_path_buf(),
            source,
        })?;
        if kind == Kind::Plotter {
            for k in LEGACY_PLOTTER_KEYS {
                table.remove(*k);
            }
            let mats = table.get_mut("media").and_then(Value::as_array_mut);
            for mat in mats.into_iter().flatten().filter_map(Value::as_table_mut) {
                mat.retain(|k, _| !WORKED_OUT_MAT_KEYS.contains(&k));
            }
        }
        let id = id_of(&table)
            .ok_or_else(|| ProfileError::MissingId {
                path: path.to_path_buf(),
            })?
            .to_string();
        validate_id(&id)?;
        if path.file_stem().and_then(|s| s.to_str()) != Some(id.as_str()) {
            return Err(ProfileError::Invalid {
                id,
                reason: format!("the file name of {} must match the id", path.display()),
            });
        }
        if self.map(kind).get(&id).is_some_and(|e| e.system) {
            return Err(ProfileError::ShadowsSystem { id });
        }
        // `protocol` is replaced whole on inheritance, so a file's own value is complete:
        // one this version cannot read (an unknown protocol) skips the file here, with a
        // diagnostic, instead of failing later on every use.
        if kind == Kind::Plotter
            && let Some(p) = table.get("protocol")
            && let Err(e) = p.clone().try_into::<Protocol>()
        {
            return Err(invalid(
                &id,
                format!("this version cannot read its protocol: {e}"),
            ));
        }
        if let Some(first) = seen.get(&id) {
            return Err(ProfileError::Invalid {
                id,
                reason: format!(
                    "defined twice, in {} and {}",
                    first.display(),
                    path.display()
                ),
            });
        }
        Ok((id, table))
    }

    /// User preset files that were skipped at load because they cannot be
    /// read, and why. Such a file is never overwritten: a save with its id
    /// is refused until the file is fixed or removed (and the store loaded
    /// again).
    pub fn diagnostics(&self) -> &[PresetDiagnostic] {
        &self.diagnostics
    }

    /// Refuses a save that would replace a file which is not this loaded
    /// user preset: on a case-insensitive file system `Mine.toml` and
    /// `mine.toml` are one file. The folder is listed, so the check works
    /// the same on every file system.
    fn check_no_clash(&self, kind: Kind, id: &str, dir: &Path) -> Result<(), ProfileError> {
        let want = format!("{id}.toml");
        let ours = self.map(kind).get(id).is_some_and(|e| !e.system);
        let Ok(entries) = fs::read_dir(dir) else {
            return Ok(());
        };
        for entry in entries.flatten() {
            let file = entry.file_name();
            let Some(file) = file.to_str() else { continue };
            if file.eq_ignore_ascii_case(&want) && !(ours && file == want) {
                return Err(ProfileError::Invalid {
                    id: id.to_string(),
                    reason: format!(
                        "A file named {file} already exists in your presets folder. Rename or remove it first."
                    ),
                });
            }
        }
        Ok(())
    }

    fn broken_file(&self, kind: Kind, id: &str) -> Option<&PresetDiagnostic> {
        let path = self.user_dir.join(kind.dir()).join(format!("{id}.toml"));
        self.diagnostics.iter().find(|d| d.path == path)
    }

    /// The diagnostic of an unreadable plotter preset file named `<id>.toml`.
    /// Its id counts as taken.
    pub fn broken_plotter_file(&self, id: &str) -> Option<&PresetDiagnostic> {
        self.broken_file(Kind::Plotter, id)
    }

    fn infos(&self, kind: Kind) -> Vec<PresetInfo> {
        let mut v: Vec<PresetInfo> = self
            .map(kind)
            .iter()
            .map(|(id, e)| {
                // Inherited values count: a copy of the test machine is
                // still a developer preset.
                let resolved = (kind == Kind::Plotter)
                    .then(|| self.resolve_table(kind, id, &mut Vec::new()).ok())
                    .flatten();
                let from_resolved = |key: &str| resolved.as_ref().and_then(|t| t.get(key));
                PresetInfo {
                    id: id.clone(),
                    name: e
                        .table
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or(id)
                        .to_string(),
                    system: e.system,
                    inherits: e
                        .table
                        .get("inherits")
                        .and_then(Value::as_str)
                        .map(str::to_string),
                    simulator: false,
                    developer: from_resolved("transport").and_then(Value::as_str) == Some("Test"),
                    import_hint: from_resolved("import_hint")
                        .and_then(Value::as_str)
                        .map(str::to_string),
                }
            })
            .collect();
        // System presets first, each part by name as the lists show them.
        v.sort_by(|a, b| {
            b.system
                .cmp(&a.system)
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
                .then_with(|| a.id.cmp(&b.id))
        });
        v
    }

    /// The developer presets (the test machine and its copies), which
    /// [`ProfileStore::plotters`] leaves out: the window offers them only
    /// while the developer switch is on. Cached like that list.
    pub fn developer_plotters(&self) -> Vec<PresetInfo> {
        if let Some(list) = &self.resolved().developer_list {
            return list.clone();
        }
        let out: Vec<PresetInfo> = self
            .infos(Kind::Plotter)
            .into_iter()
            .filter(|i| i.developer)
            .collect();
        self.resolved().developer_list = Some(out.clone());
        out
    }

    /// The plotter presets, system ones first, each followed by its
    /// simulator entry when it is a real plotter (not File Output) that
    /// resolves: id `simulator:<id>`, named "Simulator (<name>)",
    /// `simulator` true and `system` as its plotter's. Cached until the
    /// next save or delete.
    pub fn plotters(&self) -> Vec<PresetInfo> {
        if let Some(list) = &self.resolved().plotter_list {
            return list.clone();
        }
        let mut out = Vec::new();
        // Developer presets (the test machine) are hidden: the developer
        // switch does not exist yet, so it counts as off.
        for info in self
            .infos(Kind::Plotter)
            .into_iter()
            .filter(|i| !i.developer)
        {
            let sim = self
                .simulator(&simulator_id(&info.id))
                .ok()
                .map(|p| PresetInfo {
                    id: p.id,
                    name: p.name,
                    system: info.system,
                    inherits: None,
                    simulator: true,
                    developer: false,
                    import_hint: None,
                });
            out.push(info);
            out.extend(sim);
        }
        self.resolved().plotter_list = Some(out.clone());
        out
    }

    fn resolve_table(
        &self,
        kind: Kind,
        id: &str,
        stack: &mut Vec<String>,
    ) -> Result<Table, ProfileError> {
        let entry = self
            .map(kind)
            .get(id)
            .ok_or_else(|| ProfileError::UnknownPreset { id: id.to_string() })?;
        let own = &entry.table;
        let Some(parent_id) = own.get("inherits").and_then(Value::as_str) else {
            let mut t = own.clone();
            if let Some(Value::Array(o)) = own.get("media") {
                t.insert("media".into(), Value::Array(merge_media(id, &[], o)?));
            }
            return Ok(t);
        };
        if stack.iter().any(|s| s == id) {
            return Err(ProfileError::Inheritance {
                id: id.to_string(),
                reason: format!("cycle through '{id}'"),
            });
        }
        stack.push(id.to_string());
        if !self.map(kind).contains_key(parent_id) {
            return Err(ProfileError::Inheritance {
                id: id.to_string(),
                reason: format!("unknown parent '{parent_id}'"),
            });
        }
        let mut parent = self.resolve_table(kind, parent_id, stack)?;
        stack.pop();
        let mut own = own.clone();
        if !entry.system {
            let shipped = self.shipped_offsets(kind, parent_id);
            let filled_in = shipped.is_some_and(|s| {
                mm(&parent, BLADE_KEY) == Some(s.detail_mm)
                    && self.blade_filled_in(kind, parent_id, s.detail_mm)
            });
            read_old_offsets(&mut parent, &mut own, shipped, filled_in);
        }
        let mut merged = merge_tables(&parent, &own, kind.replace_keys());
        if let Some(Value::Array(o)) = own.get("media") {
            let no_mats = Vec::new();
            let p = match parent.get("media") {
                Some(Value::Array(p)) => p,
                _ => &no_mats,
            };
            merged.insert("media".into(), Value::Array(merge_media(id, p, o)?));
        }
        merged.insert("id".into(), Value::String(id.to_string()));
        let name = own
            .get("name")
            .cloned()
            .unwrap_or_else(|| Value::String(id.to_string()));
        merged.insert("name".into(), name);
        merged.insert("inherits".into(), Value::String(parent_id.to_string()));
        match own.get(NOTES_KEY) {
            Some(n) => merged.insert(NOTES_KEY.into(), n.clone()),
            None => merged.remove(NOTES_KEY),
        };
        Ok(merged)
    }

    /// The offsets of the system preset that `id` is or inherits from, when
    /// it has a detail offset. `None` for every other plotter.
    fn shipped_offsets(&self, kind: Kind, id: &str) -> Option<ShippedOffsets> {
        let mut at = id;
        for _ in 0..=self.map(kind).len() {
            let e = self.map(kind).get(at)?;
            if e.system {
                let t = self.resolve_table(kind, at, &mut Vec::new()).ok()?;
                return Some(ShippedOffsets {
                    blade_mm: mm(&t, BLADE_KEY)?,
                    detail_mm: mm(&t, DETAIL_KEY)?,
                });
            }
            at = e.table.get("inherits").and_then(Value::as_str)?;
        }
        None
    }

    /// True when the blade offset `id` has, the old default `old_mm`, is
    /// nobody's choice: it came from a file with another host offset, where
    /// it stands in for what the preset had then ([`read_old_offsets`]). A
    /// file of this build that says both on purpose looks the same.
    fn blade_filled_in(&self, kind: Kind, id: &str, old_mm: f64) -> bool {
        let mut at = id;
        for _ in 0..=self.map(kind).len() {
            let Some(e) = self.map(kind).get(at).filter(|e| !e.system) else {
                return false;
            };
            if let Some(host) = host_offset(&e.table) {
                return host != old_mm;
            }
            if e.table.contains_key(BLADE_KEY) {
                return false;
            }
            match e.table.get("inherits").and_then(Value::as_str) {
                Some(parent) => at = parent,
                None => return false,
            }
        }
        false
    }

    /// The `tested` mark of the system preset that `id` is or inherits from, only while the
    /// resolved protocol and transport are still those of that preset: a copy aimed at another
    /// plotter is not the model that was tested. A user preset without a shipped ancestor is
    /// untested. (A chain that loops never gets here: resolving it failed first.)
    fn shipped_tested(&self, id: &str, resolved: &Table) -> bool {
        let mut at = id;
        for _ in 0..=self.map(Kind::Plotter).len() {
            let Some(e) = self.map(Kind::Plotter).get(at) else {
                return false;
            };
            if e.system {
                if e.table.get("tested").and_then(Value::as_bool) != Some(true) {
                    return false;
                }
                let Ok(root) = self.resolve_table(Kind::Plotter, at, &mut Vec::new()) else {
                    return false;
                };
                return ["protocol", "transport"]
                    .iter()
                    .all(|k| root.get(*k) == resolved.get(*k));
            }
            match e.table.get("inherits").and_then(Value::as_str) {
                Some(parent) => at = parent,
                None => return false,
            }
        }
        false
    }

    fn resolve<T: DeserializeOwned>(&self, kind: Kind, id: &str) -> Result<T, ProfileError> {
        #[cfg(test)]
        tests::RESOLVES.with(|n| n.set(n.get() + 1));
        let mut table = self.resolve_table(kind, id, &mut Vec::new())?;
        if self.map(kind).get(id).is_some_and(|e| e.system) {
            match self.system_notes.map(kind).get(id) {
                Some(n) => table.insert(NOTES_KEY.into(), Value::String(n.clone())),
                None => table.remove(NOTES_KEY),
            };
        }
        if kind == Kind::Plotter {
            require_plotter_language_keys(id, &table)?;
            // `tested` is never read from a user file: it is the value of the shipped preset
            // at the root of the inheritance chain, false when there is none.
            let tested = self.shipped_tested(id, &table);
            table.insert("tested".into(), Value::Boolean(tested));
        }
        table
            .try_into()
            .map_err(|e: toml::de::Error| ProfileError::Invalid {
                id: id.to_string(),
                reason: e.to_string(),
            })
    }

    /// The plotter preset `id` with inheritance resolved. Cached until the
    /// next save or delete.
    ///
    /// A simulator id (`simulator:<plotter id>`) gives the imitated plotter
    /// with that id, the name "Simulator (<name>)" and
    /// [`TransportSpec::Simulator`]; every other value is the plotter's. Only
    /// a real plotter has one: File Output and a simulator do not.
    ///
    /// Behind the mats of the preset stand the mats of the catalogue
    /// ([`ProfileStore::mat_types`]) in a size the preset has: a copy of the
    /// first mat of that size, with the id `mat:<mat type id>`, its own name
    /// and no colour.
    pub fn plotter(&self, id: &str) -> Result<PlotterProfile, ProfileError> {
        if imitated(id).is_some() {
            return self.simulator(id);
        }
        self.checked_plotter(id)
    }

    fn checked_plotter(&self, id: &str) -> Result<PlotterProfile, ProfileError> {
        if let Some(p) = self.resolved().plotters.get(id) {
            return Ok(p.clone());
        }
        let mut p: PlotterProfile = self.resolve(Kind::Plotter, id)?;
        validate_media(id, &p)?;
        // The ids first: a cutter FlatCraft cannot drive is the more basic
        // refusal than a value of its preset.
        hpgl_usb_ids_only(&p)?;
        p.validate_values().map_err(|reason| invalid(id, reason))?;
        no_simulator_transport(&p)?;
        self.lining_up.add_to(&mut p.media);
        self.resolved().plotters.insert(id.to_string(), p.clone());
        Ok(p)
    }

    /// The synthetic simulator profile `id` (see [`ProfileStore::plotter`]).
    fn simulator(&self, id: &str) -> Result<PlotterProfile, ProfileError> {
        self.simulator_of(id, |inner| self.checked_plotter(inner))
    }

    /// The simulator profile `id` built on the plotter `plotter` gives for
    /// the imitated id: checked or unchecked.
    fn simulator_of(
        &self,
        id: &str,
        plotter: impl Fn(&str) -> Result<PlotterProfile, ProfileError>,
    ) -> Result<PlotterProfile, ProfileError> {
        let unknown = || ProfileError::UnknownPreset { id: id.to_string() };
        let inner = imitated(id).ok_or_else(unknown)?;
        if imitated(inner).is_some() {
            return Err(unknown());
        }
        let mut p = plotter(inner)?;
        if !matches!(p.transport, TransportSpec::Usb { .. }) {
            return Err(unknown());
        }
        p.id = id.to_string();
        p.name = format!("Simulator ({})", p.name);
        p.transport = TransportSpec::Simulator;
        Ok(p)
    }

    /// The plotter preset `id` with inheritance resolved but without the
    /// value checks (mats, tolerances) and the mats of the catalogue, which
    /// are not part of the preset, so Machines can load a
    /// preset with a bad value and let the person fix it. Jobs use
    /// [`ProfileStore::plotter`].
    pub fn plotter_unchecked(&self, id: &str) -> Result<PlotterProfile, ProfileError> {
        if imitated(id).is_some() {
            return self.simulator_of(id, |inner| self.resolve(Kind::Plotter, inner));
        }
        self.resolve(Kind::Plotter, id)
    }

    /// [`Self::plotter_unchecked`] with the mats of the catalogue, to show the
    /// mat of a project on a preset with a bad value. Never for a job.
    pub fn plotter_to_show(&self, id: &str) -> Result<PlotterProfile, ProfileError> {
        let mut p = self.plotter_unchecked(id)?;
        self.lining_up.add_to(&mut p.media);
        Ok(p)
    }

    /// The ids of the mats the preset `id` holds itself or inherits, without
    /// those of the catalogue.
    fn held_mats(&self, id: &str) -> Vec<String> {
        let table = self.resolve_table(Kind::Plotter, id, &mut Vec::new()).ok();
        let mats = table.as_ref().and_then(|t| t.get("media")?.as_array());
        (mats.into_iter().flatten().filter_map(media_id))
            .map(str::to_string)
            .collect()
    }

    /// True when a preset holds a mat with the id of the catalogue mat `m`,
    /// and `m` is that one: it is the same, or has not the name every copy of
    /// the catalogue has.
    fn wrote_by_hand(&self, m: &Media) -> bool {
        let types = self.mat_types();
        let renamed = !types
            .iter()
            .any(|t| t.media_id() == m.id && t.name == m.name);
        (self.plotters.keys())
            .filter(|p| self.held_mats(p).contains(&m.id))
            .filter_map(|p| self.plotter_unchecked(p).ok())
            .any(|p| renamed || p.media.contains(m))
    }

    /// The mats of the catalogue: the shipped ones, then the person's own.
    pub fn mat_types(&self) -> Vec<MatType> {
        self.lining_up.mat_types()
    }

    /// The value of `field` of `mat` that counts: the person's own, else the
    /// shipped one. `None` when there is none, when the person removed it,
    /// and for a roll. This is for a mat by itself; in a plotter a plain mat
    /// can have more ([`Self::mat_value_on`]).
    pub fn mat_value(&self, mat: &Media, field: MatField) -> Option<lining_up::Value> {
        self.lining_up.value(mat, field)
    }

    /// The person's own value of `field` of `mat`. With `at: None` it says
    /// that the person removed the value.
    pub fn own_mat_value(&self, mat: &Media, field: MatField) -> Option<&OwnValue> {
        self.lining_up.own_value(mat, field)
    }

    /// The shipped value of `field` of `mat`, whatever the person set. A
    /// size without a measured zero takes that of its maker when all
    /// measured sizes agree.
    pub fn shipped_mat_value(&self, mat: &Media, field: MatField) -> Option<lining_up::Value> {
        self.lining_up.shipped_value(mat, field)
    }

    /// [`Self::mat_value`] on the plotter preset `preset_id`. There a plain
    /// mat of the plotter ("Mat 12x12") stands for the mat of that size the
    /// maker of the plotter sells, so without a value of the person it has the
    /// one FlatCraft ships for that mat; [`Value::of_mat`] names it. A mat the
    /// person added to a preset is nobody's.
    ///
    /// This alone does not say that the mat moves: see
    /// [`Self::plotter_value`].
    ///
    /// [`Value::of_mat`]: lining_up::Value::of_mat
    pub fn mat_value_on(
        &self,
        preset_id: &str,
        mat: &Media,
        field: MatField,
    ) -> Option<lining_up::Value> {
        match self.own_mat_value(mat, field) {
            Some(_) => self.mat_value(mat, field),
            None => self.shipped_mat_value_on(preset_id, mat, field),
        }
    }

    /// [`Self::shipped_mat_value`] on the plotter preset `preset_id`, as
    /// [`Self::mat_value_on`] has it.
    pub fn shipped_mat_value_on(
        &self,
        preset_id: &str,
        mat: &Media,
        field: MatField,
    ) -> Option<lining_up::Value> {
        let own_kind = self.shipped_mat_value(mat, field);
        own_kind.or_else(|| self.value_of_maker(preset_id, mat, field))
    }

    fn value_of_maker(
        &self,
        preset_id: &str,
        mat: &Media,
        field: MatField,
    ) -> Option<lining_up::Value> {
        if mat.is_roll() || self.lining_up.has(&mat.id) {
            return None;
        }
        let value = (self.lining_up).value_of_maker(&self.model_of(preset_id)?, mat, field)?;
        let built_in = self.plotter(self.built_in_root(preset_id)?).ok()?;
        built_in
            .media
            .iter()
            .any(|m| m.id == mat.id)
            .then_some(value)
    }

    /// How far from the printed zero `mat` holds material, width and height
    /// in mm: the smaller of printed grid and glue per side. The grid of the
    /// preset stands in for one nobody measured; `None` when neither grid
    /// nor glue was measured.
    pub fn mat_hold_mm(&self, mat: &Media) -> Option<[f64; 2]> {
        let at = |f| self.mat_value(mat, f).map(|v| v.at);
        lining_up::hold_mm(mat, at(MatField::Grid), at(MatField::Glue))
    }

    /// The protocol and the transport of the preset `id`.
    fn spoken(&self, id: &str) -> Option<(Protocol, TransportSpec)> {
        let t = self
            .resolve_table(Kind::Plotter, id, &mut Vec::new())
            .ok()?;
        let protocol = t.get("protocol")?.clone().try_into().ok()?;
        let transport = t.get("transport")?.clone().try_into().ok()?;
        Some((protocol, transport))
    }

    /// True when `id` is the built-in preset of a plotter model: one that is
    /// driven over USB. A file machine or the test machine only plays one.
    pub(crate) fn is_model(&self, id: &str) -> bool {
        self.plotters.get(id).is_some_and(|e| e.system)
            && matches!(self.spoken(id), Some((_, TransportSpec::Usb { .. })))
    }

    /// The id of the built-in preset that `id` is or inherits from; that of
    /// a simulator is the one of the plotter it imitates.
    pub(crate) fn built_in_root<'a>(&'a self, id: &'a str) -> Option<&'a str> {
        let mut at = imitated_or_self(id);
        // As many steps as there are presets: a loop ends without one.
        for _ in 0..self.plotters.len() {
            let entry = self.plotters.get(at)?;
            if entry.system {
                return Some(at);
            }
            at = entry.table.get("inherits")?.as_str()?;
        }
        None
    }

    /// The shipped value of the plotter `preset_id`: where its zero lands on
    /// a mat. A preset has that of the first built-in plotter model it is or
    /// inherits from, and none when nobody measured that model. It has to
    /// write the same plotter language, over USB also to the same USB ids. A
    /// simulator has that of the plotter it imitates.
    pub fn shipped_plotter_value(&self, preset_id: &str) -> Option<lining_up::Value> {
        self.lining_up.plotter_value(&self.model_of(preset_id)?)
    }

    /// The built-in plotter model `preset_id` is, as
    /// [`Self::shipped_plotter_value`] says.
    fn model_of(&self, preset_id: &str) -> Option<String> {
        if let Some(known) = self.resolved().models.get(preset_id) {
            return known.clone();
        }
        let model = self.find_model(preset_id).map(str::to_string);
        let mut resolved = self.resolved();
        resolved.models.insert(preset_id.into(), model.clone());
        model
    }

    fn find_model<'a>(&'a self, preset_id: &'a str) -> Option<&'a str> {
        let id = imitated_or_self(preset_id);
        let (protocol, transport) = self.spoken(id)?;
        let mut at = id;
        // Resolving it above found no cycle.
        while !self.is_model(at) {
            let parent = self.plotters.get(at)?.table.get("inherits");
            at = parent.and_then(Value::as_str)?;
        }
        let (of, reached) = self.spoken(at)?;
        let same = protocol.language() == of.language()
            && (!matches!(transport, TransportSpec::Usb { .. }) || transport == reached);
        same.then_some(at)
    }

    /// Sets the person's value of `field` of `mat`, or goes back to the
    /// shipped one (`None`). An [`OwnValue`] with `at: None` removes the
    /// value. It belongs to the mat in every plotter: to its type for a mat
    /// of the catalogue, else to its id and physical size. A mat of a preset
    /// that somebody gave the id of a catalogue mat shares its values.
    pub fn set_mat_value(
        &mut self,
        mat: &Media,
        field: MatField,
        value: Option<OwnValue>,
    ) -> Result<(), ProfileError> {
        let next = self.next_mat_value(mat, field, value)?;
        self.write_lining_up(&mat.name, next)
    }

    /// A copy of these presets where `mat` has the value
    /// ([`Self::set_mat_value`]), to try it out: nothing is written, and these
    /// ones stay as they are.
    pub fn with_mat_value(
        &self,
        mat: &Media,
        field: MatField,
        value: Option<OwnValue>,
    ) -> Result<Self, ProfileError> {
        let mut copy = self.clone();
        copy.lining_up = self.next_mat_value(mat, field, value)?;
        copy.changed();
        Ok(copy)
    }

    fn next_mat_value(
        &self,
        mat: &Media,
        field: MatField,
        value: Option<OwnValue>,
    ) -> Result<LiningUp, ProfileError> {
        self.lining_up
            .with_value(mat, field, value, |mat| {
                (self.plotters.keys()).any(|p| self.held_mats(p).iter().any(|m| m == mat))
            })
            .map_err(|e| mat_error(&mat.name, e))
    }

    /// Saves a mat of the person and gives its id. An empty `id` makes a new
    /// mat, the id of an own mat changes that one. A measured field that
    /// differs from the saved one counts as typed in, one that is `None` is
    /// taken away, and one that is the same keeps its source and its day.
    pub fn save_own_mat(&mut self, mat: MatType) -> Result<String, ProfileError> {
        let in_presets: Vec<String> = self
            .plotters
            .keys()
            .filter_map(|id| self.plotter_unchecked(id).ok())
            .flat_map(|p| p.media)
            .map(|m| m.name)
            .collect();
        let name = mat.name.clone();
        let (next, id) = self
            .lining_up
            .with_own_mat(mat, &in_presets)
            .map_err(|e| mat_error(&name, e))?;
        self.write_lining_up(&name, next)?;
        Ok(id)
    }

    /// Deletes the person's mat `id` (of [`MatType`]) and its values.
    pub fn delete_own_mat(&mut self, id: &str) -> Result<(), ProfileError> {
        let next = self
            .lining_up
            .without_own_mat(id)
            .map_err(|e| mat_error(id, e))?;
        self.write_lining_up(id, next)
    }

    /// Writes the person's part of `next` to [`MATS_FILE`] and takes it.
    fn write_lining_up(&mut self, name: &str, next: LiningUp) -> Result<(), ProfileError> {
        let path = self.user_dir.join(MATS_FILE);
        if self.lining_up.broken {
            return Err(mat_error(
                name,
                format!(
                    "{} can't be read, so it is not written over. Fix or remove it first, then press Reload presets in Machines, under Presets.",
                    path.display()
                ),
            ));
        }
        let io = |path: &Path, source| ProfileError::Io {
            path: path.to_path_buf(),
            source,
        };
        let text = next.own_toml()?;
        fs::create_dir_all(&self.user_dir).map_err(|e| io(&self.user_dir, e))?;
        crate::fsio::write_atomic(&path, text.as_bytes()).map_err(|e| io(&path, e))?;
        self.lining_up = next;
        self.changed();
        Ok(())
    }

    fn modified(&self, kind: Kind, id: &str) -> Vec<String> {
        let mut out = Vec::new();
        if let Some(e) = self.map(kind).get(id).filter(|e| !e.system) {
            own_keys(&e.table, kind, &mut out);
            out.sort();
            let blade_only_said = self.blade_only_said(kind, &e.table);
            out.retain(|k| k != DETAIL_KEY && !(blade_only_said && k == BLADE_KEY));
        }
        out
    }

    /// True when `own` has the blade offset of its parent beside a host
    /// offset: `save` wrote it only so that nothing is left to guess.
    fn blade_only_said(&self, kind: Kind, own: &Table) -> bool {
        let (Some(_), Some(blade)) = (host_offset(own), mm(own, BLADE_KEY)) else {
            return false;
        };
        own.get("inherits")
            .and_then(Value::as_str)
            .and_then(|p| self.resolve_table(kind, p, &mut Vec::new()).ok())
            .is_some_and(|parent| mm(&parent, BLADE_KEY) == Some(blade))
    }

    /// Sorted dotted keys the user plotter preset `id` sets itself. Left
    /// out: a blade offset the file only repeats, and the detail offset,
    /// which the app has no field for (`save` fills it in).
    pub fn modified_plotter_fields(&self, id: &str) -> Vec<String> {
        self.modified(Kind::Plotter, id)
    }

    fn save<T: Serialize + DeserializeOwned>(
        &mut self,
        kind: Kind,
        profile: &T,
        id: &str,
        name: &str,
        parent: Option<&str>,
    ) -> Result<(), ProfileError> {
        validate_id(id)?;
        if self.map(kind).get(id).is_some_and(|e| e.system) {
            return Err(ProfileError::ShadowsSystem { id: id.to_string() });
        }
        if let Some(d) = self.broken_file(kind, id) {
            // Never overwrite a file the user may still want to repair.
            return Err(ProfileError::Invalid {
                id: id.to_string(),
                reason: format!(
                    "A preset file with this name exists but can't be read: {}. Fix or remove it first, then press Reload presets in Machines, under Presets.",
                    d.reason
                ),
            });
        }
        let Some(parent) = parent else {
            let mut table = Table::try_from(profile)?;
            // A file of an older build has one offset for both: a new blade
            // offset leaves the size limits where they were, as below. For
            // HPGL they count from the blade offset, in every preset.
            let gpgl = table
                .get("protocol")
                .and_then(Value::as_table)
                .is_some_and(|p| p.contains_key("Gpgl"));
            let stored = self.resolve_table(kind, id, &mut Vec::new()).ok();
            if gpgl
                && !table.contains_key(DETAIL_KEY)
                && let Some(limit) = stored.as_ref().and_then(limit_of)
                && limit_of(&table) != Some(limit)
            {
                let limit = limit.min(flatcraft_core::limits::MAX_HOST_OFFSET_MM);
                table.insert(DETAIL_KEY.into(), Value::Float(limit));
            }
            table.remove("inherits");
            table.insert("id".into(), Value::String(id.to_string()));
            table.insert("name".into(), Value::String(name.to_string()));
            return self.write_user(kind, id, table);
        };
        // Walk the parent chain: it must not lead back to this id.
        let mut cur = Some(parent.to_string());
        let mut hops = 0;
        while let Some(c) = cur {
            if c == id || hops > 1000 {
                return Err(ProfileError::Inheritance {
                    id: id.to_string(),
                    reason: format!("parent '{parent}' would create a cycle"),
                });
            }
            hops += 1;
            cur = self
                .map(kind)
                .get(&c)
                .and_then(|e| e.table.get("inherits"))
                .and_then(Value::as_str)
                .map(str::to_string);
        }
        if id == parent {
            return Err(ProfileError::Inheritance {
                id: id.to_string(),
                reason: "a preset cannot inherit from itself".into(),
            });
        }
        let parent_table =
            self.resolve_table(kind, parent, &mut Vec::new())
                .map_err(|e| match e {
                    ProfileError::UnknownPreset { .. } => ProfileError::Inheritance {
                        id: id.to_string(),
                        reason: format!("unknown parent '{parent}'"),
                    },
                    other => other,
                })?;
        // Normalise the parent through the profile type so both sides are
        // compared in serialised form.
        let parent_profile: T =
            parent_table
                .try_into()
                .map_err(|e: toml::de::Error| ProfileError::Invalid {
                    id: parent.to_string(),
                    reason: e.to_string(),
                })?;
        let parent_ser = Table::try_from(&parent_profile)?;
        let mut own_ser = Table::try_from(profile)?;
        // A profile of an older build has one offset for both. Its size
        // limits stay where they were before this edit, so a new blade
        // offset moves nothing in a project. A new preset takes those of
        // its parent, as does a pen (no limits) that may become a blade.
        let shipped = self.shipped_offsets(kind, parent);
        let fills = !own_ser.contains_key(DETAIL_KEY)
            && (shipped.is_some() || parent_ser.contains_key(DETAIL_KEY));
        if fills {
            let stored = self.resolve_table(kind, id, &mut Vec::new()).ok();
            let limit = stored
                .as_ref()
                .and_then(limit_of)
                .or_else(|| mm(&parent_ser, DETAIL_KEY))
                .or_else(|| limit_of(&parent_ser))
                .or(shipped.map(|s| s.detail_mm));
            if let Some(limit) = limit {
                let limit = limit.min(flatcraft_core::limits::MAX_HOST_OFFSET_MM);
                own_ser.insert(DETAIL_KEY.into(), Value::Float(limit));
            }
        }
        if let Some(key) = find_removed("", &parent_ser, &own_ser, kind.replace_keys()) {
            return Err(ProfileError::Invalid {
                id: id.to_string(),
                reason: format!(
                    "Clearing the inherited value '{key}' is not supported yet. Set a value instead."
                ),
            });
        }
        let mut diff = diff_tables(&parent_ser, &own_ser, kind.replace_keys());
        if let (Some(Value::Array(p)), Some(Value::Array(o))) =
            (parent_ser.get("media"), own_ser.get("media"))
        {
            diff.remove("media");
            let changed = diff_media(p, o);
            if !changed.is_empty() {
                diff.insert("media".into(), Value::Array(changed));
            }
        }
        // Both offsets stand beside what they belong to, also when the
        // parent has the same: a file without them is read as an old one
        // (`read_old_offsets`).
        if host_offset(&diff).is_some()
            && shipped.is_some()
            && let Some(v) = own_ser.get(BLADE_KEY)
        {
            diff.insert(BLADE_KEY.into(), v.clone());
        }
        if !diff.contains_key(BLADE_KEY) {
            // Without a detail offset above, the limits follow the blade
            // offset of the parent: a filled-in one is only needed when it
            // says something else.
            if fills
                && !parent_ser.contains_key(DETAIL_KEY)
                && mm(&own_ser, DETAIL_KEY) == limit_of(&parent_ser)
            {
                diff.remove(DETAIL_KEY);
            }
        } else if let Some(v) = own_ser.get(DETAIL_KEY) {
            diff.insert(DETAIL_KEY.into(), v.clone());
        }
        let mut table = Table::new();
        table.insert("id".into(), Value::String(id.to_string()));
        table.insert("name".into(), Value::String(name.to_string()));
        table.insert("inherits".into(), Value::String(parent.to_string()));
        for (k, v) in diff {
            table.insert(k, v);
        }
        if let Some(n) = own_ser
            .get(NOTES_KEY)
            .and_then(Value::as_str)
            .and_then(clean_notes)
        {
            table.insert(NOTES_KEY.into(), Value::String(n));
        }
        self.write_user(kind, id, table)
    }

    /// Writes the user preset `id` with the keys `table` to its file.
    fn write_user(&mut self, kind: Kind, id: &str, table: Table) -> Result<(), ProfileError> {
        let text = toml::to_string_pretty(&table)?;
        let dir = self.user_dir.join(kind.dir());
        let io = |path: &Path, source| ProfileError::Io {
            path: path.to_path_buf(),
            source,
        };
        fs::create_dir_all(&dir).map_err(|e| io(&dir, e))?;
        let path = dir.join(format!("{id}.toml"));
        self.check_no_clash(kind, id, &dir)?;
        // A crash mid-write must never leave a broken preset: that would
        // stop the next start.
        crate::fsio::write_atomic(&path, text.as_bytes()).map_err(|e| io(&path, e))?;
        self.changed();
        self.map_mut(kind).insert(
            id.to_string(),
            Entry {
                table,
                system: false,
            },
        );
        Ok(())
    }

    pub fn save_user_plotter(
        &mut self,
        profile: &PlotterProfile,
        parent: &str,
    ) -> Result<(), ProfileError> {
        self.save_plotter(profile, Some(parent))
    }

    /// Saves a user plotter preset that inherits from nothing: every value
    /// stands in its file.
    pub fn save_whole_plotter(&mut self, profile: &PlotterProfile) -> Result<(), ProfileError> {
        self.save_plotter(profile, None)
    }

    fn save_plotter(
        &mut self,
        profile: &PlotterProfile,
        parent: Option<&str>,
    ) -> Result<(), ProfileError> {
        // The mats of the catalogue are not part of any preset. One with
        // such an id that the stored preset holds itself is, and so is one
        // of another preset, saved under a new id.
        let mut held = self.held_mats(&profile.id);
        held.extend(parent.map(|p| self.held_mats(p)).unwrap_or_default());
        let mut profile = profile.clone();
        profile.media.retain(|m| {
            !self.lining_up.has(&m.id) || held.contains(&m.id) || self.wrote_by_hand(m)
        });
        // Where a mat lies is worked out anew each time.
        for m in &mut profile.media {
            m.free_edge_mm = None;
            m.lies = None;
        }
        let profile = &profile;
        validate_media(&profile.id, profile)?;
        profile
            .validate_values()
            .map_err(|reason| invalid(&profile.id, reason))?;
        no_simulator_transport(profile)?;
        self.save(Kind::Plotter, profile, &profile.id, &profile.name, parent)
    }

    /// Sets the notes of preset `id` (empty text removes them). A system
    /// preset keeps them in [`PRESET_NOTES_FILE`], so its own values stay
    /// as they ship; a user preset keeps them in its own file. Refused for
    /// an unknown id, and while the file to write cannot be read.
    fn set_notes(&mut self, kind: Kind, id: &str, text: &str) -> Result<(), ProfileError> {
        let notes = clean_notes(text);
        let entry = self
            .map(kind)
            .get(id)
            .ok_or_else(|| ProfileError::UnknownPreset { id: id.to_string() })?;
        let io = |path: &Path, source| ProfileError::Io {
            path: path.to_path_buf(),
            source,
        };
        if entry.system {
            let path = self.user_dir.join(PRESET_NOTES_FILE);
            if self.system_notes.broken {
                return Err(invalid(
                    id,
                    format!(
                        "{} can't be read, so it is not written over. Fix or remove it first, then press Reload presets in Machines, under Presets.",
                        path.display()
                    ),
                ));
            }
            let mut next = self.system_notes.clone();
            match &notes {
                Some(n) => next.map_mut(kind).insert(id.to_string(), n.clone()),
                None => next.map_mut(kind).remove(id),
            };
            let text = next.to_toml()?;
            fs::create_dir_all(&self.user_dir).map_err(|e| io(&self.user_dir, e))?;
            crate::fsio::write_atomic(&path, text.as_bytes()).map_err(|e| io(&path, e))?;
            self.system_notes = next;
        } else {
            let mut table = entry.table.clone();
            match &notes {
                Some(n) => table.insert(NOTES_KEY.into(), Value::String(n.clone())),
                None => table.remove(NOTES_KEY),
            };
            let text = toml::to_string_pretty(&table)?;
            let dir = self.user_dir.join(kind.dir());
            fs::create_dir_all(&dir).map_err(|e| io(&dir, e))?;
            let path = dir.join(format!("{id}.toml"));
            crate::fsio::write_atomic(&path, text.as_bytes()).map_err(|e| io(&path, e))?;
            self.map_mut(kind).insert(
                id.to_string(),
                Entry {
                    table,
                    system: false,
                },
            );
        }
        self.changed();
        Ok(())
    }

    /// Sets the notes of plotter preset `id` (see `set_notes`).
    pub fn set_plotter_notes(&mut self, id: &str, text: &str) -> Result<(), ProfileError> {
        self.set_notes(Kind::Plotter, id, text)
    }

    fn delete(&mut self, kind: Kind, id: &str) -> Result<(), ProfileError> {
        let entry = self
            .map(kind)
            .get(id)
            .ok_or_else(|| ProfileError::UnknownPreset { id: id.to_string() })?;
        if entry.system {
            return Err(ProfileError::Invalid {
                id: id.to_string(),
                reason: "built-in presets cannot be deleted".into(),
            });
        }
        let children: Vec<&str> = self
            .map(kind)
            .iter()
            .filter(|(_, e)| e.table.get("inherits").and_then(Value::as_str) == Some(id))
            .map(|(c, _)| c.as_str())
            .collect();
        if !children.is_empty() {
            return Err(ProfileError::Invalid {
                id: id.to_string(),
                reason: format!(
                    "other presets inherit from it ({}). Delete those first",
                    children.join(", ")
                ),
            });
        }
        let path = self.user_dir.join(kind.dir()).join(format!("{id}.toml"));
        match fs::remove_file(&path) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(source) => return Err(ProfileError::Io { path, source }),
        }
        self.map_mut(kind).remove(id);
        self.changed();
        Ok(())
    }

    /// Deletes a user plotter preset and its file. System presets and presets other
    /// presets inherit from are refused.
    pub fn delete_user_plotter(&mut self, id: &str) -> Result<(), ProfileError> {
        self.delete(Kind::Plotter, id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    thread_local! {
        /// How often a profile was resolved from TOML on this thread.
        pub(super) static RESOLVES: Cell<usize> = const { Cell::new(0) };
    }

    fn resolves() -> usize {
        RESOLVES.with(Cell::get)
    }

    /// A nested replace key (`overrides.*.corner_mode`) replaces the
    /// table whole in a merge, and a diff against the parent gives it back
    /// whole, so merging the diff again gives the same result.
    #[test]
    fn a_nested_replace_key_replaces_whole_and_survives_a_diff() {
        let t = |s: &str| s.parse::<Table>().unwrap();
        let parent = t(
            "[overrides.cameo.corner_mode.LiftOvershoot]\novershoot_mm = 0.1\n[overrides.cameo]\nspeed = 3\n",
        );
        let own = t("[overrides.cameo.corner_mode.Other]\nlimit = 2\n");
        let keys: &[&str] = &["corner_mode", "overrides.*.corner_mode"];
        let merged = merge_tables(&parent, &own, keys);
        let cameo = &merged["overrides"]["cameo"];
        assert_eq!(
            cameo["corner_mode"],
            t("[Other]\nlimit = 2").into(),
            "the nested variant is replaced whole, never merged with the parent's"
        );
        assert_eq!(cameo["speed"], Value::Integer(3), "the rest still merges");
        let diff = diff_tables(&parent, &merged, keys);
        assert_eq!(diff, own);
        assert_eq!(merge_tables(&parent, &diff, keys), merged);
        assert!(find_removed("", &parent, &merged, keys).is_none());
        let mut flat = Vec::new();
        flatten_keys("", &own, keys, &mut flat);
        assert_eq!(flat, vec!["overrides.cameo.corner_mode".to_string()]);
        // Same variant, other value: the result is as before.
        let tweak = t("[overrides.cameo.corner_mode.LiftOvershoot]\novershoot_mm = 0.2\n");
        assert_eq!(
            merge_tables(&parent, &tweak, keys)["overrides"]["cameo"]["corner_mode"],
            t("[LiftOvershoot]\novershoot_mm = 0.2").into()
        );
        assert!(replaced("overrides.x.corner_mode", keys));
        assert!(!replaced("overrides.corner_mode", keys));
        assert!(!replaced("a.corner_mode", keys));
    }

    #[test]
    fn a_broken_embedded_preset_is_an_error() {
        assert!(matches!(
            parse_system("id = [", "broken"),
            Err(ProfileError::Invalid { .. })
        ));
        assert!(parse_system("id = \"fine\"", "fine").is_ok());
    }

    /// A user plotter with a value the checks refuse, written by hand.
    fn wild_store() -> (tempfile::TempDir, ProfileStore) {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("plotters")).unwrap();
        std::fs::write(
            dir.path().join("plotters/wild.toml"),
            "id = \"wild\"\nname = \"Wild\"\ninherits = \"silhouette-cameo-2\"\nflatten_tolerance_mm = 50.0\n",
        )
        .unwrap();
        let store = ProfileStore::load(dir.path()).unwrap();
        (dir, store)
    }

    #[test]
    fn an_unchecked_simulator_does_not_go_through_the_checks() {
        let (_d, store) = wild_store();
        assert!(store.plotter("wild").is_err());
        assert!(store.plotter("simulator:wild").is_err());
        assert!(store.plotter_unchecked("wild").is_ok());
        let sim = store.plotter_unchecked("simulator:wild").unwrap();
        assert_eq!(sim.transport, TransportSpec::Simulator);
        assert_eq!(sim.flatten_tolerance_mm, 50.0);
    }

    #[test]
    fn the_plotter_list_is_cached_with_its_broken_presets() {
        let (_d, mut store) = wild_store();
        let first = store.plotters();
        let before = resolves();
        assert_eq!(store.plotters(), first);
        assert_eq!(resolves(), before, "a broken preset is not resolved again");
        // A save drops the list.
        let mut mine = store.plotter("silhouette-cameo-2").unwrap();
        mine.id = "mine".into();
        mine.name = "Mine".into();
        store
            .save_user_plotter(&mine, "silhouette-cameo-2")
            .unwrap();
        assert!(store.plotters().iter().any(|p| p.id == "simulator:mine"));
    }

    #[test]
    fn a_user_plotters_simulator_entry_is_not_a_system_preset() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = ProfileStore::load(dir.path()).unwrap();
        let mut mine = store.plotter("silhouette-cameo-2").unwrap();
        mine.id = "mine".into();
        mine.name = "Mine".into();
        store
            .save_user_plotter(&mine, "silhouette-cameo-2")
            .unwrap();
        let list = store.plotters();
        let sim = |id: &str| list.iter().find(|p| p.id == simulator_id(id)).unwrap();
        assert!(!sim("mine").system);
        assert!(sim("mine").simulator);
        assert!(sim("silhouette-cameo-2").system);
    }

    #[test]
    fn resolved_profiles_are_cached_until_a_save_or_delete() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = ProfileStore::load(dir.path()).unwrap();
        let id = "file-output-gpgl-cameo2";
        let first = store.plotter(id).unwrap();
        let before = resolves();
        for _ in 0..3 {
            assert_eq!(store.plotter(id).unwrap(), first);
        }
        assert_eq!(resolves(), before, "a cached profile needs no TOML work");

        let mut mine = first.clone();
        mine.id = "mine".into();
        mine.name = "Mine".into();
        mine.scale_x = 1.01;
        store.save_user_plotter(&mine, id).unwrap();
        assert_eq!(store.plotter("mine").unwrap().scale_x, 1.01);
        mine.scale_x = 1.02;
        store.save_user_plotter(&mine, id).unwrap();
        assert_eq!(
            store.plotter("mine").unwrap().scale_x,
            1.02,
            "a save drops the cache"
        );
        let clone = store.clone();
        store.delete_user_plotter("mine").unwrap();
        assert!(store.plotter("mine").is_err(), "a delete drops the cache");
        assert_eq!(clone.plotter("mine").unwrap().scale_x, 1.02);
    }

    /// Two built-in plotter models may share values in their files, never
    /// the place of their zero: a model nobody measured has none.
    #[test]
    fn the_value_of_a_plotter_never_comes_from_another_model() {
        let shipped = "[plotter.silhouette-cameo-2]\nzero = { at = [11.4, 14.8] }\n";
        let mut store = ProfileStore::load_with(Path::new(""), shipped).unwrap();
        let mut add = |id: &str, parent: &str, system: bool| {
            let text = format!("id = \"{id}\"\nname = \"{id}\"\ninherits = \"{parent}\"\n");
            let table = text.parse::<Table>().unwrap();
            store.plotters.insert(id.into(), Entry { table, system });
        };
        add("new-model", "silhouette-cameo-2", true);
        add("copy-of-new", "new-model", false);
        let value = |id: &str| store.shipped_plotter_value(id).map(|v| v.at);
        assert_eq!(value("new-model"), None);
        assert_eq!(value("copy-of-new"), None);
        // A file machine is no model: it stands for the plotter it plays.
        assert_eq!(value("file-output-gpgl-cameo2"), Some([11.4, 14.8]));
    }
}
