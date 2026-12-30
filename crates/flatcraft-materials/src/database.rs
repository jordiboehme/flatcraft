//! One read-only material tree: the shipped one, a fixture or a directory.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::{Arc, OnceLock};

use flatcraft_core::limits::MAX_HOST_OFFSET_MM;

use crate::SCHEMA;
use crate::model::{Blade, MachineFile, Manifest, Panel, ProductFile, Start, TypeFile};
use crate::record::ResultRecord;
use crate::validate::{DataError, check_axis, check_facts, check_id, check_text};

/// The keys a product file may have: its own and the facts it can set again.
const PRODUCT_KEYS: &[&str] = &[
    "id",
    "type",
    "brand",
    "product",
    "region",
    "datasheet",
    "source_url",
    "aliases",
    "based_on",
    "start",
    "cut_intent",
    "thickness_um",
    "grammage_gsm",
    "backing",
    "cut_from_back",
    "mat_tack",
    "overcut_mm",
    "corner_mode",
    "min_radius_mm",
    "track_enhancing",
    "reverse_alternate_passes",
    "tips",
];

/// A report: the cuts somebody rated, from `reports/<product>/<name>.toml`
/// or `reports/_type/<type>/<name>.toml`.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct ReportFile {
    /// The path below `reports/` without `.toml`: what hidden points name.
    pub file_id: String,
    pub product: Option<String>,
    /// Counted for the type only (no product known).
    pub type_only: bool,
    pub record: ResultRecord,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Database {
    pub manifest: Manifest,
    pub blades: BTreeMap<String, Blade>,
    pub machines: BTreeMap<String, MachineFile>,
    pub types: BTreeMap<String, TypeFile>,
    pub products: BTreeMap<String, ProductFile>,
    pub reports: Vec<ReportFile>,
}

fn collect(dir: &Path, base: &Path, out: &mut Vec<(String, String)>) -> Result<(), DataError> {
    let here = |e: std::io::Error| DataError::new(dir.display().to_string(), e.to_string());
    let mut entries: Vec<_> = std::fs::read_dir(dir)
        .map_err(here)?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .collect();
    entries.sort();
    for p in entries {
        if p.is_dir() {
            collect(&p, base, out)?;
        } else if p.extension().is_some_and(|e| e == "toml") {
            let rel = p
                .strip_prefix(base)
                .unwrap_or(&p)
                .components()
                .map(|c| c.as_os_str().to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join("/");
            let text = std::fs::read_to_string(&p)
                .map_err(|e| DataError::new(rel.clone(), e.to_string()))?;
            out.push((rel, text));
        }
    }
    Ok(())
}

pub(crate) fn parse<T: serde::de::DeserializeOwned>(
    path: &str,
    text: &str,
) -> Result<T, DataError> {
    let value: toml::Value =
        toml::from_str(text).map_err(|e| DataError::new(path, e.message().to_string()))?;
    check_text(path, &value)?;
    toml::from_str(text).map_err(|e| DataError::new(path, e.message().to_string()))
}

pub(crate) fn stem(path: &str) -> &str {
    let file = path.rsplit('/').next().unwrap_or(path);
    file.strip_suffix(".toml").unwrap_or(file)
}

/// Parses a product file, refusing a key a product does not have.
pub(crate) fn parse_product(path: &str, text: &str) -> Result<ProductFile, DataError> {
    let value: toml::Value =
        toml::from_str(text).map_err(|e| DataError::new(path, e.message().to_string()))?;
    if let Some(table) = value.as_table()
        && let Some(key) = table.keys().find(|k| !PRODUCT_KEYS.contains(&k.as_str()))
    {
        return Err(DataError::new(path, format!("unknown field `{key}`")));
    }
    parse(path, text)
}

fn same_as_file(path: &str, id: &str) -> Result<(), DataError> {
    if stem(path) == id {
        Ok(())
    } else {
        Err(DataError::new(
            path,
            format!("the id \"{id}\" must be the file name \"{}\"", stem(path)),
        ))
    }
}

impl Database {
    /// Reads every `*.toml` below `root` (the `materials/` layout).
    pub fn from_dir(root: &Path) -> Result<Database, DataError> {
        let mut files = Vec::new();
        collect(root, root, &mut files)?;
        let refs: Vec<(&str, &str)> = files
            .iter()
            .map(|(p, t)| (p.as_str(), t.as_str()))
            .collect();
        Database::from_files(&refs)
    }

    /// Builds a tree from (relative path, text) pairs, parses and checks it.
    pub fn from_files(files: &[(&str, &str)]) -> Result<Database, DataError> {
        let mut files = files.to_vec();
        files.sort_by_key(|(p, _)| *p);

        let manifest_text = files
            .iter()
            .find(|(p, _)| *p == "manifest.toml")
            .map(|(_, t)| *t)
            .ok_or_else(|| DataError::new("manifest.toml", "the file is missing"))?;
        let manifest: Manifest = parse("manifest.toml", manifest_text)?;
        if manifest.schema > SCHEMA {
            return Err(DataError::new(
                "manifest.toml",
                format!(
                    "the data is schema {}, but this FlatCraft reads {SCHEMA} - update FlatCraft to use it",
                    manifest.schema
                ),
            ));
        }

        let mut db = Database {
            manifest,
            blades: BTreeMap::new(),
            machines: BTreeMap::new(),
            types: BTreeMap::new(),
            products: BTreeMap::new(),
            reports: Vec::new(),
        };
        let mut report_files: Vec<(&str, &str)> = Vec::new();
        for (path, text) in files {
            let parts: Vec<&str> = path.split('/').collect();
            match parts.as_slice() {
                ["manifest.toml"] => {}
                // Reports refer to products, types and machines: read last.
                ["reports", rest @ ..] if matches!(rest.len(), 2 | 3) => {
                    report_files.push((path, text));
                }
                ["blades", _] => {
                    let b: Blade = parse(path, text)?;
                    check_id(path, "blade", &b.id)?;
                    same_as_file(path, &b.id)?;
                    if let Some([lo, hi]) = b.depth_range
                        && lo > hi
                    {
                        return Err(DataError::new(path, "depth_range runs backwards"));
                    }
                    if b.angle_deg.is_some_and(|a| !(a > 0.0 && a <= 90.0)) {
                        return Err(DataError::new(path, "angle_deg goes above 0 and up to 90"));
                    }
                    for o in &b.offsets {
                        if !(o.offset_mm > 0.0 && o.offset_mm <= MAX_HOST_OFFSET_MM) {
                            return Err(DataError::new(
                                path,
                                format!("offset_mm goes above 0 and up to {MAX_HOST_OFFSET_MM}"),
                            ));
                        }
                        if o.profiles.is_empty() {
                            return Err(DataError::new(
                                path,
                                "an offset needs its plotter profiles",
                            ));
                        }
                    }
                    check_named(path, &b)?;
                    db.blades.insert(b.id.clone(), b);
                }
                ["machines", _] => {
                    let m: MachineFile = parse(path, text)?;
                    check_id(path, "machine", &m.id)?;
                    same_as_file(path, &m.id)?;
                    if m.profiles.is_empty() || m.blades.is_empty() {
                        return Err(DataError::new(
                            path,
                            "a machine needs at least one profile and one blade",
                        ));
                    }
                    if let Some(a) = &m.force {
                        check_axis(path, "force", a)?;
                    }
                    if let Some(a) = &m.speed {
                        check_axis(path, "speed", a)?;
                    }
                    db.machines.insert(m.id.clone(), m);
                }
                ["types", _] => {
                    let t: TypeFile = parse(path, text)?;
                    check_id(path, "type", &t.id)?;
                    same_as_file(path, &t.id)?;
                    check_facts(
                        path,
                        Some(t.overcut_mm),
                        Some(t.corner_mode),
                        t.thickness_um.as_ref(),
                        t.grammage_gsm.as_ref(),
                    )?;
                    db.types.insert(t.id.clone(), t);
                }
                ["products", rest @ ..] if matches!(rest.len(), 1 | 2) => {
                    let p = parse_product(path, text)?;
                    check_id(path, "product", &p.id)?;
                    let expected = if rest.len() == 2 {
                        format!("{}-{}", rest[0], stem(path))
                    } else {
                        stem(path).to_string()
                    };
                    if p.id != expected {
                        return Err(DataError::new(
                            path,
                            format!(
                                "the id \"{}\" must be \"{expected}\" (the file name, with the brand folder in front for a nested file)",
                                p.id
                            ),
                        ));
                    }
                    check_facts(
                        path,
                        p.facts.overcut_mm,
                        p.facts.corner_mode,
                        p.facts.thickness_um.as_ref(),
                        p.facts.grammage_gsm.as_ref(),
                    )?;
                    if db.products.contains_key(&p.id) {
                        return Err(DataError::new(
                            path,
                            format!("the id \"{}\" is used twice", p.id),
                        ));
                    }
                    db.products.insert(p.id.clone(), p);
                }
                _ => {
                    return Err(DataError::new(
                        path,
                        "this file does not belong in the material tree",
                    ));
                }
            }
        }
        db.check_references()?;
        for (path, text) in report_files {
            db.add_report(path, text)?;
        }
        Ok(db)
    }

    fn add_report(&mut self, path: &str, text: &str) -> Result<(), DataError> {
        let parts: Vec<&str> = path.split('/').collect();
        let (product, type_dir) = match parts.as_slice() {
            ["reports", "_type", t, _] => (None, Some(*t)),
            ["reports", p, _] if *p != "_type" => (Some(*p), None),
            _ => {
                return Err(DataError::new(
                    path,
                    "this file does not belong in the material tree",
                ));
            }
        };
        let record: ResultRecord = parse(path, text)?;
        if record.schema > SCHEMA {
            return Err(DataError::new(
                path,
                format!(
                    "the report is schema {}, but this FlatCraft reads {SCHEMA}",
                    record.schema
                ),
            ));
        }
        let ymd = record.date.split_once('-');
        if !ymd.is_some_and(|(y, m)| {
            y.len() == 4
                && m.len() == 2
                && y.bytes().all(|b| b.is_ascii_digit())
                && m.bytes().all(|b| b.is_ascii_digit())
        }) {
            return Err(DataError::new(path, "date must be a month, \"YYYY-MM\""));
        }
        match (product, type_dir) {
            (Some(p), _) => {
                let known = self.products.get(p).ok_or_else(|| {
                    DataError::new(path, format!("the product \"{p}\" does not exist"))
                })?;
                if record.product != p {
                    return Err(DataError::new(
                        path,
                        format!("product must be \"{p}\", the folder of the report"),
                    ));
                }
                if record.type_id != known.type_id {
                    return Err(DataError::new(
                        path,
                        format!(
                            "type must be \"{}\", the type of the product",
                            known.type_id
                        ),
                    ));
                }
            }
            (None, Some(t)) => {
                if !self.types.contains_key(t) {
                    return Err(DataError::new(
                        path,
                        format!("the type \"{t}\" does not exist"),
                    ));
                }
                if record.type_id != t || !record.product.is_empty() {
                    return Err(DataError::new(
                        path,
                        format!("a type report has type \"{t}\" and no product"),
                    ));
                }
            }
            (None, None) => unreachable!(),
        }
        let m = self.machines.get(&record.machine).ok_or_else(|| {
            DataError::new(
                path,
                format!("the machine \"{}\" does not exist", record.machine),
            )
        })?;
        if !m.blades.contains(&record.blade) {
            return Err(DataError::new(
                path,
                format!(
                    "the blade \"{}\" is not a blade of the machine \"{}\"",
                    record.blade, record.machine
                ),
            ));
        }
        if record.cut.is_empty() {
            return Err(DataError::new(path, "a report needs at least one cut"));
        }
        for (i, c) in record.cut.iter().enumerate() {
            for (name, axis, v) in [("speed", &m.speed, c.speed), ("force", &m.force, c.force)] {
                if let Some(a) = axis
                    && !(a.range[0]..=a.range[1]).contains(&v)
                {
                    return Err(DataError::new(
                        path,
                        format!(
                            "cut {}: {name} {v} is outside the range {:?} of \"{}\"",
                            i + 1,
                            a.range,
                            record.machine
                        ),
                    ));
                }
            }
            if c.passes == 0 {
                return Err(DataError::new(
                    path,
                    format!("cut {}: passes must be at least 1", i + 1),
                ));
            }
        }
        let name = record.reported_as.trim();
        if let Some(p) = product
            && !name.is_empty()
            && let Some(prod) = self.products.get_mut(p)
            && !prod.aliases.iter().any(|a| a.eq_ignore_ascii_case(name))
        {
            prod.aliases.push(name.to_string());
        }
        let file_id = path
            .strip_prefix("reports/")
            .unwrap_or(path)
            .trim_end_matches(".toml")
            .to_string();
        self.reports.push(ReportFile {
            file_id,
            product: product.map(str::to_string),
            type_only: product.is_none(),
            record,
        });
        Ok(())
    }

    fn check_start(&self, path: &str, s: &Start) -> Result<(), DataError> {
        let m = self.machines.get(&s.machine).ok_or_else(|| {
            DataError::new(
                path,
                format!("start: the machine \"{}\" does not exist", s.machine),
            )
        })?;
        if !m.blades.contains(&s.blade) {
            return Err(DataError::new(
                path,
                format!(
                    "start: the blade \"{}\" is not a blade of the machine \"{}\"",
                    s.blade, s.machine
                ),
            ));
        }
        for (name, axis, v) in [("speed", &m.speed, s.speed), ("force", &m.force, s.force)] {
            if let Some(a) = axis
                && !(a.range[0]..=a.range[1]).contains(&v)
            {
                return Err(DataError::new(
                    path,
                    format!(
                        "start: {name} {v} is outside the range {:?} of \"{}\"",
                        a.range, s.machine
                    ),
                ));
            }
        }
        if let (Some(d), Some([lo, hi])) = (
            s.blade_depth,
            self.blades.get(&s.blade).and_then(|b| b.depth_range),
        ) && !(lo..=hi).contains(&d)
        {
            return Err(DataError::new(
                path,
                format!("start: blade_depth {d} is outside the range [{lo}, {hi}] of the blade"),
            ));
        }
        if s.passes == 0 {
            return Err(DataError::new(path, "start: passes must be at least 1"));
        }
        Ok(())
    }

    /// Checks start values: each for its machine, and for every machine that
    /// takes it over or works its own out from it.
    fn check_starts(&self, path: &str, starts: &[Start]) -> Result<(), DataError> {
        for s in starts {
            self.check_start(path, s)?;
        }
        for m in self.machines.values().filter(|m| m.starts_of().is_some()) {
            for s in crate::starts::starts_on(m, |id| self.machines.get(id), starts) {
                self.check_start(path, &s)?;
            }
        }
        Ok(())
    }

    /// Checks what to set on a panel: real numbers, each for some plotter
    /// profile, and no profile twice.
    fn check_panel(path: &str, panel: &[Panel]) -> Result<(), DataError> {
        let wrong = |text: String| Err(DataError::new(path, format!("panel: {text}")));
        let mut seen = BTreeSet::new();
        for p in panel {
            if p.profiles.is_empty() {
                return wrong("profiles is empty".into());
            }
            if let Some(twice) = p.profiles.iter().find(|id| !seen.insert(id.as_str())) {
                return wrong(format!("the plotter profile \"{twice}\" is there twice"));
            }
            for (name, v) in [
                ("force_g", p.force_g),
                ("speed_mm_s", p.speed_mm_s),
                ("blade_out_mm", p.blade_out_mm),
            ] {
                if !(v.is_finite() && v > 0.0) {
                    return wrong(format!("{name} must be above 0"));
                }
            }
        }
        Ok(())
    }

    /// Checks where the machine `m` takes its start values from: one machine
    /// that is there, in a row that ends.
    fn check_starts_of(&self, m: &MachineFile) -> Result<(), DataError> {
        let wrong = |text: String| Err(DataError::new(format!("machines/{}.toml", m.id), text));
        if m.starts_like.is_some() && m.starts_from.is_some() {
            return wrong("starts_like and starts_from: only one of them".into());
        }
        let word = match m.starts_from {
            Some(_) => "starts_from",
            None => "starts_like",
        };
        let Some(from) = m.starts_of() else {
            return Ok(());
        };
        let Some(first) = self.machines.get(from) else {
            return wrong(format!("{word}: the machine \"{from}\" does not exist"));
        };
        if m.force.is_none() || first.force.is_none() {
            return wrong(format!("{word}: both machines need a [force]"));
        }
        let mut seen = vec![m.id.as_str()];
        let mut at = Some(from);
        while let Some(id) = at {
            if seen.contains(&id) {
                seen.push(id);
                return wrong(format!("{word}: a circle: {}", seen.join(", ")));
            }
            seen.push(id);
            at = self.machines.get(id).and_then(MachineFile::starts_of);
        }
        Ok(())
    }

    fn check_references(&self) -> Result<(), DataError> {
        for (id, m) in &self.machines {
            let path = format!("machines/{id}.toml");
            for b in &m.blades {
                if !self.blades.contains_key(b) {
                    return Err(DataError::new(
                        path,
                        format!("the blade \"{b}\" does not exist"),
                    ));
                }
            }
        }
        for m in self.machines.values() {
            self.check_starts_of(m)?;
        }
        for (id, t) in &self.types {
            let path = format!("types/{id}.toml");
            self.check_starts(&path, &t.start)?;
            Self::check_panel(&path, &t.panel)?;
        }
        for (id, p) in &self.products {
            let path = format!("products/{id}.toml");
            if !self.types.contains_key(&p.type_id) {
                return Err(DataError::new(
                    path,
                    format!("the type \"{}\" does not exist", p.type_id),
                ));
            }
            if let Some(b) = &p.based_on
                && (b == id || !self.products.contains_key(b))
            {
                return Err(DataError::new(
                    path,
                    format!("based_on: the product \"{b}\" does not exist"),
                ));
            }
            self.check_starts(&path, &p.start)?;
        }
        Ok(())
    }

    /// The tree embedded in this build, built once. Panics with the error
    /// text if it does not load; the data check guarantees it does.
    pub fn shipped() -> Arc<Database> {
        static SHIPPED: OnceLock<Arc<Database>> = OnceLock::new();
        SHIPPED
            .get_or_init(|| {
                Arc::new(
                    Database::from_files(crate::shipped::FILES)
                        .unwrap_or_else(|e| panic!("the shipped material data is broken: {e}")),
                )
            })
            .clone()
    }
}

/// A blade to pick by name has its offset and says what it is for; any other
/// has none of the values of one.
fn check_named(path: &str, b: &Blade) -> Result<(), DataError> {
    let wrong = |why: String| Err(DataError::new(path, why));
    let Some(maker) = &b.maker else {
        if b.offset_mm.is_some() || b.suits.is_some() || b.shank_mm.is_some() || b.note.is_some() {
            return wrong("offset_mm, suits, shank_mm and note need a maker".into());
        }
        return Ok(());
    };
    if !b.name.starts_with(maker.as_str()) || maker.trim().is_empty() {
        return wrong("the name of a blade starts with its maker".into());
    }
    if !b.offsets.is_empty() {
        return wrong("a blade with a maker has one offset_mm and no offsets".into());
    }
    if !(b.offset_mm).is_some_and(|mm| mm > 0.0 && mm <= MAX_HOST_OFFSET_MM) {
        return wrong(format!(
            "a blade with a maker needs an offset_mm above 0 and up to {MAX_HOST_OFFSET_MM}"
        ));
    }
    if b.shank_mm.is_some_and(|mm| !(mm > 0.0 && mm.is_finite())) {
        return wrong("shank_mm goes above 0".into());
    }
    if b.suits.as_deref().is_none_or(|s| s.trim().is_empty()) {
        return wrong("a blade with a maker says what it suits".into());
    }
    Ok(())
}
