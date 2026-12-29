//! Project file: a zip archive, written atomically.
//!
//! A `.flatcraft` file holds, in this order:
//! - `mimetype`: [`MIMETYPE`], first and stored uncompressed, so a tool
//!   can tell the file type from a fixed offset (as ODF does);
//! - `project.json`: the project as pretty JSON (deflated). Each source
//!   names its file in the archive (`"file": "sources/<sha256>.<ext>"`)
//!   instead of holding the bytes;
//! - `sources/<sha256>.<ext>`: each source file as raw bytes, once per
//!   content, so linked copies, duplicates and the pages of one PDF share
//!   one entry. SVG and DXF are deflated; PDF and pictures (PNG, JPEG,
//!   WebP, GIF) are stored as they are;
//! - `thumbnail.png` (optional): a picture of the mat with its objects,
//!   [`THUMBNAIL_PX`] on the larger side, for the Start page.
//!
//! Two format versions are read. A project is written as version 1
//! ([`BASE_FORMAT_VERSION`], what every FlatCraft since 0.1.0 reads) as
//! long as version 1 can say all of it, and as version 2
//! ([`FORMAT_VERSION`], new in 0.6.0) when it holds what an older
//! FlatCraft would show wrongly: a PDF page after the first, a PDF page in
//! the size of its unit, a DXF drawing, or a group that arranges by shape
//! ([`format_version_of`]). A newer version is refused, and plain-JSON
//! projects of development builds are refused with a message of their own.
//!
//! New fields that an older FlatCraft can do without keep version 1: it
//! reads the file and drops what it does not know on save. A step's
//! `material_colour` (new in 0.4.0) is one of them, an object's
//! `handwriting` another: its strokes are its source, so an older
//! FlatCraft still draws them, and only the words are lost if it saves.
//! The `hand` of a handwriting is one too: without it the hand is found by
//! what the lines say wrote them, or it is not known.

use std::collections::{BTreeMap, HashMap};
use std::io::{Read, Seek, Write};
use std::path::Path;
use std::sync::Arc;

use sha2::{Digest, Sha256};
use thiserror::Error;

use crate::auto_arrange::Fit;
use crate::document::{Document, ObjectId, Source, Step};
use crate::limits;

/// The newest format version, and the newest one that is read.
pub const FORMAT_VERSION: u32 = 2;

/// The version of a project that needs nothing newer.
pub const BASE_FORMAT_VERSION: u32 = 1;

/// The content of the `mimetype` entry.
pub const MIMETYPE: &str = "application/vnd.flatcraft+zip";

/// The larger side of `thumbnail.png`, in pixels.
pub const THUMBNAIL_PX: u32 = 512;

const MIMETYPE_ENTRY: &str = "mimetype";
const PROJECT_ENTRY: &str = "project.json";
const THUMBNAIL_ENTRY: &str = "thumbnail.png";
const SOURCES_DIR: &str = "sources/";

/// Keys of an object that linked copies share; the project file keeps them
/// once per group, in `link_groups`.
const SHARED_KEYS: [&str; 10] = [
    "source",
    "cut",
    "link",
    "local_bounds_mm",
    "frame_mm",
    "text",
    "handwriting",
    "basic_shape",
    "line_style",
    "line_styles",
];

/// Keys of an object's transform that linked copies share.
const SHARED_TRANSFORM_KEYS: [&str; 2] = ["scale_x", "scale_y"];

#[derive(Debug, Error)]
pub enum ProjectError {
    #[error("Could not read or write the project file: {0}")]
    Io(#[from] std::io::Error),
    #[error("The project file is not valid: {0}")]
    Json(#[from] serde_json::Error),
    #[error(
        "This project was saved by a newer FlatCraft (format {found}, this version reads up to {supported}). Please update FlatCraft."
    )]
    NewerFormat { found: u32, supported: u32 },
    #[error(
        "The project file is not valid: its format version is {found}, and this FlatCraft reads versions 1 to {supported}."
    )]
    UnknownFormat { found: String, supported: u32 },
    #[error(
        "This project was saved by a development build of FlatCraft as plain JSON. This version cannot open it. Please import its designs again."
    )]
    PlainJson,
    #[error("This file is not a FlatCraft project.")]
    NotAProject,
    #[error("The project file is damaged: {0}")]
    Damaged(String),
    #[error("The project file is not valid: it holds an entry with an unsafe name ({0}).")]
    UnsafeEntry(String),
    #[error("The project file is too large to open safely: {what} is over {limit_mb} MB unpacked.")]
    TooLarge { what: String, limit_mb: u64 },
    #[error("The project file is not valid: the source file of '{name}' ({file}) is missing.")]
    MissingSource { name: String, file: String },
    #[error(
        "The project file is damaged: the source file of '{name}' ({file}) does not match its checksum."
    )]
    DamagedSource { name: String, file: String },
    #[error(
        "The project file is not valid: '{name}' is a linked copy of group {group}, but that group is missing."
    )]
    MissingGroup { name: String, group: u64 },
    #[error("The project file is not valid: its job has no steps.")]
    NoSteps,
    #[error("The project file is not valid: '{name}' is in step {step}, which does not exist.")]
    MissingStep { name: String, step: u32 },
    #[error(
        "The project file is not valid: '{name}' is a projection of an object that is missing."
    )]
    MissingProjectionSource { name: String },
    #[error(
        "The project file is not valid: '{name}' is a projection in the same step as its original."
    )]
    ProjectionInSourceStep { name: String },
    #[error("The project file is not valid: step {id} is listed twice.")]
    DuplicateStep { id: u32 },
    #[error("The project file is not valid: it has {n} steps, and a project has at most 9.")]
    TooManySteps { n: usize },
    #[error("The project file is not valid: the test pattern '{name}' {why}")]
    BadPattern { name: String, why: String },
    #[error("The project file is not valid: the text '{name}' {why}")]
    BadText { name: String, why: String },
    #[error("The project file is not valid: the handwriting '{name}' {why}")]
    BadHandwriting { name: String, why: String },
    #[error("The project file is not valid: '{name}' has a line style that is out of range.")]
    BadLineStyle { name: String },
}

/// A zip error while reading an archive is a damaged file, never a disk
/// problem: the archive is read from memory (or a file that opened fine),
/// so an I/O error inside it means a header that lies or a broken
/// compressed stream.
impl From<zip::result::ZipError> for ProjectError {
    fn from(e: zip::result::ZipError) -> Self {
        ProjectError::Damaged(e.to_string())
    }
}

/// An error while reading the bytes of entry `name`: the file is damaged.
fn damaged_entry(name: &str, e: &std::io::Error) -> ProjectError {
    ProjectError::Damaged(format!("{name} cannot be unpacked ({e})"))
}

// ---------------------------------------------------------------- archive

/// Size limits for reading a project file (see [`crate::limits`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ArchiveLimits {
    /// Largest entry under `sources/`, bytes.
    pub max_source_bytes: u64,
    /// Largest `project.json`, bytes.
    pub max_project_json_bytes: u64,
    /// Largest `thumbnail.png`, bytes.
    pub max_thumbnail_bytes: u64,
    /// Most bytes all entries together may unpack to.
    pub max_total_bytes: u64,
    /// Most entries.
    pub max_entries: usize,
}

impl Default for ArchiveLimits {
    fn default() -> Self {
        Self {
            max_source_bytes: limits::MAX_SOURCE_BYTES,
            max_project_json_bytes: limits::MAX_PROJECT_JSON_BYTES,
            max_thumbnail_bytes: limits::MAX_THUMBNAIL_BYTES,
            max_total_bytes: limits::MAX_PROJECT_TOTAL_BYTES,
            max_entries: limits::MAX_PROJECT_ENTRIES,
        }
    }
}

/// The parts of a project file. [`to_archive`] makes one from a document
/// and [`load_archive`] makes a document from one; tests and tools use it
/// to look into or change a saved project.
#[derive(Debug, Clone, PartialEq)]
pub struct Archive {
    /// `project.json`.
    pub project: serde_json::Value,
    /// The entries under `sources/`, by full entry name.
    pub sources: BTreeMap<String, Arc<[u8]>>,
    /// `thumbnail.png`, if there is one.
    pub thumbnail: Option<Vec<u8>>,
}

impl Archive {
    /// The zip file: `mimetype` first and stored, then `project.json`,
    /// the sources by name and the thumbnail. The same archive always
    /// gives the same bytes (no time stamps).
    pub fn to_bytes(&self) -> Result<Vec<u8>, ProjectError> {
        use zip::CompressionMethod::{Deflated, Stored};
        use zip::write::SimpleFileOptions;
        let opts = |m| SimpleFileOptions::default().compression_method(m);
        let mut out = std::io::Cursor::new(Vec::new());
        let mut z = zip::ZipWriter::new(&mut out);
        z.start_file(MIMETYPE_ENTRY, opts(Stored))?;
        z.write_all(MIMETYPE.as_bytes())?;
        z.start_file(PROJECT_ENTRY, opts(Deflated))?;
        let mut json = serde_json::to_vec_pretty(&self.project)?;
        json.push(b'\n');
        z.write_all(&json)?;
        for (name, bytes) in &self.sources {
            let method = if name.ends_with(".svg") || name.ends_with(".dxf") {
                Deflated
            } else {
                Stored
            };
            z.start_file(name.as_str(), opts(method))?;
            z.write_all(bytes)?;
        }
        if let Some(png) = &self.thumbnail {
            z.start_file(THUMBNAIL_ENTRY, opts(Stored))?;
            z.write_all(png)?;
        }
        z.finish()?;
        Ok(out.into_inner())
    }

    /// Writes the archive crash-safely ([`crate::fsio::write_atomic`]).
    pub fn write(&self, path: &Path) -> Result<(), ProjectError> {
        crate::fsio::write_atomic(path, &self.to_bytes()?)?;
        Ok(())
    }

    /// Reads the project file at `path`, lets `change` change it and
    /// writes it back (for tools and tests that change a saved project).
    pub fn edit(path: &Path, change: impl FnOnce(&mut Archive)) -> Result<(), ProjectError> {
        let mut archive = Self::read(path)?;
        change(&mut archive);
        archive.write(path)
    }

    /// Puts the bytes of `source` into the archive (once per content) and
    /// returns its entry name, the `file` that project.json refers to.
    pub fn add_source(&mut self, source: &Source) -> String {
        let file = source_file(source);
        self.sources
            .entry(file.clone())
            .or_insert_with(|| source_bytes(source).clone());
        file
    }

    /// Reads a project file with the default limits.
    pub fn read(path: &Path) -> Result<Self, ProjectError> {
        Self::from_bytes(&read_file(path)?)
    }

    /// Reads a project file's bytes with the default limits.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, ProjectError> {
        Self::from_bytes_with(bytes, &ArchiveLimits::default())
    }

    /// Reads a project file's bytes. Refused: plain JSON (a development
    /// build's project), anything that is not a zip with the FlatCraft
    /// `mimetype` and a `project.json`, entry names that could point out
    /// of a folder, and entries or a total over `limits`. Entries it does
    /// not know are skipped.
    pub fn from_bytes_with(bytes: &[u8], limits: &ArchiveLimits) -> Result<Self, ProjectError> {
        let mut z = open_zip(bytes, limits)?;
        let mut total = 0u64;
        let mut project = None;
        let mut sources = BTreeMap::new();
        let mut thumbnail = None;
        for i in 0..z.len() {
            let mut f = z.by_index(i)?;
            let name = f.name()?.into_owned();
            check_name(&name)?;
            let limit = if name == PROJECT_ENTRY {
                limits.max_project_json_bytes
            } else if name == THUMBNAIL_ENTRY {
                limits.max_thumbnail_bytes
            } else if name.starts_with(SOURCES_DIR) && !f.is_dir() {
                limits.max_source_bytes
            } else {
                continue;
            };
            let data = read_bounded(&mut f, &name, limit, limits, &mut total)?;
            if name == PROJECT_ENTRY {
                project = Some(data);
            } else if name == THUMBNAIL_ENTRY {
                thumbnail = Some(data);
            } else {
                sources.insert(name, Arc::from(data));
            }
        }
        let project =
            project.ok_or_else(|| ProjectError::Damaged("it has no project.json".into()))?;
        Ok(Self {
            project: serde_json::from_slice(&project)?,
            sources,
            thumbnail,
        })
    }
}

/// Reads a whole project file, refusing one larger than any project can be.
fn read_file(path: &Path) -> Result<Vec<u8>, ProjectError> {
    let f = std::fs::File::open(path)?;
    let cap = limits::MAX_PROJECT_TOTAL_BYTES;
    let mut bytes = Vec::new();
    f.take(cap + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > cap {
        return Err(too_large("the file", cap));
    }
    Ok(bytes)
}

fn too_large(what: &str, limit: u64) -> ProjectError {
    ProjectError::TooLarge {
        what: what.to_string(),
        limit_mb: limit.div_ceil(1024 * 1024),
    }
}

/// Opens the zip and checks the type: plain JSON, a file that is no zip
/// and a zip without the FlatCraft `mimetype` are refused.
fn open_zip<'a>(
    bytes: &'a [u8],
    limits: &ArchiveLimits,
) -> Result<zip::ZipArchive<std::io::Cursor<&'a [u8]>>, ProjectError> {
    if bytes.iter().find(|b| !b.is_ascii_whitespace()) == Some(&b'{') {
        return Err(ProjectError::PlainJson);
    }
    let mut z =
        zip::ZipArchive::new(std::io::Cursor::new(bytes)).map_err(|_| ProjectError::NotAProject)?;
    if z.len() > limits.max_entries {
        return Err(ProjectError::Damaged(format!(
            "it has more than {} entries",
            limits.max_entries
        )));
    }
    if z.has_duplicate_names() {
        return Err(ProjectError::Damaged(
            "it holds two entries with the same name".into(),
        ));
    }
    let mime = match z.by_name(MIMETYPE_ENTRY) {
        Ok(mut f) => {
            let mut text = Vec::new();
            (&mut f)
                .take(256)
                .read_to_end(&mut text)
                .map_err(|e| damaged_entry(MIMETYPE_ENTRY, &e))?;
            text
        }
        Err(_) => return Err(ProjectError::NotAProject),
    };
    if mime != MIMETYPE.as_bytes() {
        return Err(ProjectError::NotAProject);
    }
    Ok(z)
}

/// Refuses an entry name that could point out of a folder when unpacked:
/// absolute, with a drive, with `..`, or with a backslash.
fn check_name(name: &str) -> Result<(), ProjectError> {
    let unsafe_name = name.is_empty()
        || name.starts_with('/')
        || name.contains('\\')
        || name.contains(':')
        || name.contains('\0')
        || name.split('/').any(|part| part == "..");
    if unsafe_name {
        return Err(ProjectError::UnsafeEntry(name.to_string()));
    }
    Ok(())
}

/// Reads one entry, at most `limit` bytes and no more than the total
/// allows. The sizes in the zip headers are not trusted: the read itself
/// is bounded.
fn read_bounded(
    f: &mut impl Read,
    name: &str,
    limit: u64,
    limits: &ArchiveLimits,
    total: &mut u64,
) -> Result<Vec<u8>, ProjectError> {
    let room = limits.max_total_bytes.saturating_sub(*total);
    let cap = limit.min(room);
    let mut data = Vec::new();
    f.take(cap + 1)
        .read_to_end(&mut data)
        .map_err(|e| damaged_entry(name, &e))?;
    let n = data.len() as u64;
    if n > cap {
        return Err(if n > limit {
            too_large(name, limit)
        } else {
            too_large("the whole project", limits.max_total_bytes)
        });
    }
    *total += n;
    Ok(data)
}

/// The thumbnail of a project file, without reading its sources. `None`
/// when the file has none. The bytes are not decoded here (core has no
/// image decoder): a caller that shows them checks that they decode and
/// draws the project when they do not.
pub fn read_thumbnail(path: &Path) -> Result<Option<Vec<u8>>, ProjectError> {
    let file = std::fs::File::open(path)?;
    thumbnail_from(file)
}

/// [`read_thumbnail`] for a project file's bytes.
pub fn thumbnail_from_bytes(bytes: &[u8]) -> Result<Option<Vec<u8>>, ProjectError> {
    thumbnail_from(std::io::Cursor::new(bytes))
}

fn thumbnail_from(reader: impl Read + Seek) -> Result<Option<Vec<u8>>, ProjectError> {
    let limits = ArchiveLimits::default();
    entry_from(reader, THUMBNAIL_ENTRY, limits.max_thumbnail_bytes)
}

/// One entry of a project file, at most `limit` bytes, without reading the
/// others. `None` when the file has no such entry.
fn entry_from(
    reader: impl Read + Seek,
    name: &str,
    limit: u64,
) -> Result<Option<Vec<u8>>, ProjectError> {
    let mut z = zip::ZipArchive::new(reader).map_err(|_| ProjectError::NotAProject)?;
    let limits = ArchiveLimits::default();
    match z.by_name(MIMETYPE_ENTRY) {
        Ok(mut f) => {
            let mut text = Vec::new();
            (&mut f)
                .take(256)
                .read_to_end(&mut text)
                .map_err(|e| damaged_entry(MIMETYPE_ENTRY, &e))?;
            if text != MIMETYPE.as_bytes() {
                return Err(ProjectError::NotAProject);
            }
        }
        Err(_) => return Err(ProjectError::NotAProject),
    }
    let mut f = match z.by_name(name) {
        Ok(f) => f,
        Err(zip::result::ZipError::FileNotFound) => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    let mut total = 0;
    read_bounded(&mut f, name, limit, &limits, &mut total).map(Some)
}

/// The one-line description of a project file (empty when it has none),
/// without reading its sources or its thumbnail. For the Start page.
pub fn read_description(path: &Path) -> Result<String, ProjectError> {
    #[derive(serde::Deserialize)]
    struct Head {
        #[serde(default)]
        description: String,
    }
    let file = std::fs::File::open(path)?;
    let json = entry_from(file, PROJECT_ENTRY, limits::MAX_PROJECT_JSON_BYTES)?
        .ok_or_else(|| ProjectError::Damaged("it has no project.json".into()))?;
    let head: Head = serde_json::from_slice(&json)?;
    Ok(head.description)
}

// ---------------------------------------------------------------- sources

/// sha256 of `bytes`, lower-case hex.
fn sha256_hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    Sha256::digest(bytes)
        .iter()
        .fold(String::with_capacity(64), |mut s, b| {
            let _ = write!(s, "{b:02x}");
            s
        })
}

fn source_bytes(source: &Source) -> &Arc<[u8]> {
    match source {
        Source::Svg { bytes, .. }
        | Source::Raster { bytes, .. }
        | Source::Pdf { bytes, .. }
        | Source::Dxf { bytes, .. } => bytes,
    }
}

/// The file name extension of a source, from its kind and, for a picture,
/// the first bytes.
fn source_ext(source: &Source) -> &'static str {
    match source {
        Source::Svg { .. } => "svg",
        Source::Pdf { .. } => "pdf",
        Source::Dxf { .. } => "dxf",
        Source::Raster { bytes, .. } => {
            let b: &[u8] = bytes;
            if b.starts_with(b"\x89PNG") {
                "png"
            } else if b.starts_with(b"\xff\xd8\xff") {
                "jpg"
            } else if b.starts_with(b"GIF8") {
                "gif"
            } else if b.len() >= 12 && &b[0..4] == b"RIFF" && &b[8..12] == b"WEBP" {
                "webp"
            } else {
                "bin"
            }
        }
    }
}

/// The entry of a source in the archive: `sources/<sha256>.<ext>`.
pub fn source_file(source: &Source) -> String {
    format!(
        "{SOURCES_DIR}{}.{}",
        sha256_hex(source_bytes(source)),
        source_ext(source)
    )
}

/// The sha256 a source entry name claims, if the name has the right form.
fn claimed_sha(file: &str) -> Option<&str> {
    let rest = file.strip_prefix(SOURCES_DIR)?;
    let (sha, _ext) = rest.split_once('.')?;
    (sha.len() == 64 && sha.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))).then_some(sha)
}

// ---------------------------------------------------------------- save

/// The format version `doc` is written as: the oldest one that says all of
/// it.
pub fn format_version_of(doc: &Document) -> u32 {
    let newer = doc.objects.iter().any(|o| match &o.source {
        Source::Pdf {
            page, real_size, ..
        } => *page > 0 || *real_size,
        Source::Dxf { .. } => true,
        Source::Svg { .. } | Source::Raster { .. } => false,
    });
    let by_shape = doc.groups.iter().any(|g| {
        g.auto_arrange.as_ref().is_some_and(|a| {
            a.fit == Fit::Shapes || !a.turned_180.is_empty() || !a.turned_270.is_empty()
        })
    });
    if newer || by_shape {
        FORMAT_VERSION
    } else {
        BASE_FORMAT_VERSION
    }
}

/// Writes the project crash-safely ([`crate::fsio::write_atomic`]: a new
/// temp file in the same folder, synced, then renamed over `path`),
/// without a thumbnail.
pub fn save(doc: &Document, path: &Path) -> Result<(), ProjectError> {
    save_at(doc, &crate::fsio::resolve_links(path)?, None)
}

/// Like [`save`], for a `target` the caller has already resolved and
/// checked; links at it are not followed again
/// ([`crate::fsio::write_atomic_at`]). `thumbnail` is a PNG of the mat
/// (the engine draws it; core has no renderer).
pub fn save_at(
    doc: &Document,
    target: &Path,
    thumbnail: Option<&[u8]>,
) -> Result<(), ProjectError> {
    let bytes = to_archive(doc, thumbnail)?.to_bytes()?;
    crate::fsio::write_atomic_at(target, &bytes)?;
    Ok(())
}

/// The project file of `doc` as its parts.
pub fn to_archive(doc: &Document, thumbnail: Option<&[u8]>) -> Result<Archive, ProjectError> {
    let mut archive = Archive {
        project: to_value(doc)?,
        sources: BTreeMap::new(),
        thumbnail: thumbnail.map(<[u8]>::to_vec),
    };
    for o in &doc.objects {
        archive.add_source(&o.source);
    }
    Ok(archive)
}

/// The project as JSON (`project.json`). Each source names its file in
/// the archive ([`source_file`]). The shared fields of linked copies are
/// written once per group, in `link_groups`, and left out of the members.
pub fn to_value(doc: &Document) -> Result<serde_json::Value, ProjectError> {
    use serde_json::{Map, Value};
    let mut value = serde_json::to_value(doc)?;
    value["format_version"] = format_version_of(doc).into();
    let first = doc.first_step();
    if doc.step_view.active == first
        && doc.step_view.hidden.is_empty()
        && let Some(v) = value.as_object_mut()
    {
        v.remove("step_view");
    }
    let mut groups: Vec<(u64, Map<String, Value>)> = Vec::new();
    if let Some(objects) = value.get_mut("objects").and_then(Value::as_array_mut) {
        for (o, object) in objects.iter_mut().zip(&doc.objects) {
            let Some(o) = o.as_object_mut() else {
                continue;
            };
            if object.step == first {
                o.remove("step");
            }
            if let Some(inner) = o
                .get_mut("source")
                .and_then(Value::as_object_mut)
                .and_then(|s| s.values_mut().next())
                .and_then(Value::as_object_mut)
            {
                inner.insert("file".into(), source_file(&object.source).into());
            }
            let Some(g) = o.get("link_group").and_then(Value::as_u64) else {
                continue;
            };
            let shared = take_shared(o);
            if !groups.iter().any(|(id, _)| *id == g) {
                groups.push((g, shared));
            }
        }
    }
    if !groups.is_empty() {
        let records = groups
            .into_iter()
            .map(|(id, mut shared)| {
                shared.insert("id".into(), id.into());
                Value::Object(shared)
            })
            .collect();
        value["link_groups"] = Value::Array(records);
    }
    Ok(value)
}

/// Removes the shared keys from one object's JSON and returns them.
fn take_shared(
    o: &mut serde_json::Map<String, serde_json::Value>,
) -> serde_json::Map<String, serde_json::Value> {
    let mut shared = serde_json::Map::new();
    for key in SHARED_KEYS {
        if let Some(v) = o.remove(key) {
            shared.insert(key.into(), v);
        }
    }
    if let Some(t) = o
        .get_mut("transform")
        .and_then(serde_json::Value::as_object_mut)
    {
        for key in SHARED_TRANSFORM_KEYS {
            if let Some(v) = t.remove(key) {
                shared.insert(key.into(), v);
            }
        }
    }
    shared
}

/// Puts the shared fields of each linked copy's group back into its JSON.
/// A field the member carries itself is kept, never overwritten: when it
/// differs from the group's, the member leaves the group on load
/// ([`Document::share_link_groups`]).
fn unpack_link_groups(value: &mut serde_json::Value) -> Result<(), ProjectError> {
    use serde_json::Value;
    let Some(groups) = value.get_mut("link_groups").map(Value::take) else {
        return check_no_members(value);
    };
    let groups: Vec<Value> = match groups {
        Value::Array(a) => a,
        _ => Vec::new(),
    };
    let find = |g: u64| {
        groups
            .iter()
            .find(|r| r.get("id").and_then(Value::as_u64) == Some(g))
    };
    let Some(objects) = value.get_mut("objects").and_then(Value::as_array_mut) else {
        return Ok(());
    };
    for o in objects.iter_mut().filter_map(Value::as_object_mut) {
        let Some(g) = o.get("link_group").and_then(Value::as_u64) else {
            continue;
        };
        let record = find(g).ok_or_else(|| missing_group(o, g))?;
        for key in SHARED_KEYS {
            if let Some(v) = record.get(key) {
                o.entry(key).or_insert_with(|| v.clone());
            }
        }
        if let Some(t) = o.get_mut("transform").and_then(Value::as_object_mut) {
            for key in SHARED_TRANSFORM_KEYS {
                if let Some(v) = record.get(key) {
                    t.entry(key).or_insert_with(|| v.clone());
                }
            }
        }
    }
    Ok(())
}

/// A file without `link_groups` whose objects name a group: refused, so
/// the member is named instead of a "missing field source".
fn check_no_members(value: &serde_json::Value) -> Result<(), ProjectError> {
    let objects = value.get("objects").and_then(serde_json::Value::as_array);
    for o in objects
        .into_iter()
        .flatten()
        .filter_map(serde_json::Value::as_object)
    {
        if let Some(g) = o.get("link_group").and_then(serde_json::Value::as_u64)
            && !o.contains_key("source")
        {
            return Err(missing_group(o, g));
        }
    }
    Ok(())
}

fn missing_group(o: &serde_json::Map<String, serde_json::Value>, group: u64) -> ProjectError {
    let name = o
        .get("name")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("an object")
        .to_string();
    ProjectError::MissingGroup { name, group }
}

/// Loads a project. Objects come back with empty geometry; the engine
/// rebuilds it from the sources. Linked copies come back sharing one
/// source `Arc`. See [`load_report`] for the warnings.
pub fn load(path: &Path) -> Result<Document, ProjectError> {
    load_report(path).map(|(doc, _)| doc)
}

/// [`load`], plus the ids of the linked copies whose own fields no longer
/// matched their group (a hand-edited file): they were unlinked and kept
/// their own design (see [`unlinked_warning`]).
pub fn load_report(path: &Path) -> Result<(Document, Vec<ObjectId>), ProjectError> {
    load_report_bytes(&read_file(path)?)
}

/// [`load_report`] for a project file's bytes that are not a file on disk
/// (a sample built into the app).
pub fn load_report_bytes(bytes: &[u8]) -> Result<(Document, Vec<ObjectId>), ProjectError> {
    load_archive(Archive::from_bytes(bytes)?)
}

/// Makes the document of an archive. Every source project.json names must
/// be in the archive with the sha256 its name claims; else the error
/// names the object. Content that is the same comes back as one `Arc`.
pub fn load_archive(archive: Archive) -> Result<(Document, Vec<ObjectId>), ProjectError> {
    use serde_json::Value;
    let Archive {
        project: mut value,
        sources,
        ..
    } = archive;
    match value.get("format_version") {
        Some(v)
            if v.as_u64().is_some_and(|n| {
                (u64::from(BASE_FORMAT_VERSION)..=u64::from(FORMAT_VERSION)).contains(&n)
            }) => {}
        Some(v) if v.as_u64().is_some_and(|n| n > u64::from(FORMAT_VERSION)) => {
            let n = v.as_u64().unwrap_or(u64::MAX);
            return Err(ProjectError::NewerFormat {
                found: u32::try_from(n).unwrap_or(u32::MAX),
                supported: FORMAT_VERSION,
            });
        }
        other => {
            return Err(ProjectError::UnknownFormat {
                found: other.map_or_else(|| "missing".to_string(), Value::to_string),
                supported: FORMAT_VERSION,
            });
        }
    }
    let steps = value
        .get("job")
        .and_then(|j| j.get("steps"))
        .and_then(Value::as_array)
        .filter(|steps| !steps.is_empty())
        .ok_or(ProjectError::NoSteps)?;
    if steps.len() > crate::document::MAX_STEPS {
        return Err(ProjectError::TooManySteps { n: steps.len() });
    }
    let first_step = steps[0].get("id").cloned().unwrap_or(Value::from(1));
    if value.get("step_view").is_none() {
        value["step_view"] = serde_json::json!({ "active": first_step });
    }
    unpack_link_groups(&mut value)?;
    // An object without a step is in the first step.
    if let Some(objects) = value.get_mut("objects").and_then(Value::as_array_mut) {
        for o in objects.iter_mut().filter_map(Value::as_object_mut) {
            o.entry("step").or_insert_with(|| first_step.clone());
        }
    }
    // Each member carries its own source reference now, so a missing or
    // damaged file names the object. The bytes go in before linked copies
    // are compared (`share_link_groups`).
    let mut checked: HashMap<String, Arc<[u8]>> = HashMap::new();
    let mut bytes_of: Vec<Arc<[u8]>> = Vec::new();
    for o in value
        .get("objects")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let name = o
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("an object")
            .to_string();
        let file = o
            .get("source")
            .and_then(Value::as_object)
            .and_then(|s| s.values().next())
            .and_then(|inner| inner.get("file"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        if let Some(bytes) = checked.get(&file) {
            bytes_of.push(bytes.clone());
            continue;
        }
        let missing = || ProjectError::MissingSource {
            name: name.clone(),
            file: if file.is_empty() {
                "no file named".into()
            } else {
                file.clone()
            },
        };
        let sha = claimed_sha(&file).ok_or_else(missing)?;
        let bytes = sources.get(&file).ok_or_else(missing)?;
        if sha256_hex(bytes) != sha {
            return Err(ProjectError::DamagedSource {
                name,
                file: file.clone(),
            });
        }
        checked.insert(file, bytes.clone());
        bytes_of.push(bytes.clone());
    }
    let mut doc: Document = serde_json::from_value(value)?;
    for o in &doc.objects {
        if let Some(p) = &o.test_pattern {
            check_pattern(p).map_err(|why| ProjectError::BadPattern {
                name: o.name.clone(),
                why,
            })?;
        }
        if let Some(t) = &o.text {
            t.check().map_err(|why| ProjectError::BadText {
                name: o.name.clone(),
                why,
            })?;
        }
        if let Some(h) = &o.handwriting {
            h.check().map_err(|why| ProjectError::BadHandwriting {
                name: o.name.clone(),
                why,
            })?;
        }
    }
    for o in &doc.objects {
        let ok = o.line_style.check().is_ok()
            && o.line_styles.list.iter().all(|e| e.style.check().is_ok());
        if !ok {
            return Err(ProjectError::BadLineStyle {
                name: o.name.clone(),
            });
        }
    }
    check_steps(&doc)?;
    for (o, bytes) in doc.objects.iter_mut().zip(bytes_of) {
        match &mut o.source {
            Source::Svg { bytes: b, .. }
            | Source::Raster { bytes: b, .. }
            | Source::Pdf { bytes: b, .. }
            | Source::Dxf { bytes: b, .. } => *b = bytes,
        }
    }
    let unlinked = doc.share_link_groups();
    let min_next = doc.objects.iter().map(|o| o.id.0 + 1).max().unwrap_or(1);
    doc.next_id = doc.next_id.max(min_next);
    // A hand-edited file may hold a broken group tree: mend it.
    doc.normalize_groups();
    // Nor may a hint stay hidden for an object that comes later.
    doc.prune_hidden_issues();
    doc.format_version = format_version_of(&doc);
    Ok((doc, unlinked))
}

/// Refuses a step listed twice.
pub fn check_step_ids(steps: &[Step]) -> Result<(), ProjectError> {
    let mut seen = std::collections::BTreeSet::new();
    for s in steps {
        if !seen.insert(s.id) {
            return Err(ProjectError::DuplicateStep { id: s.id.0 });
        }
    }
    Ok(())
}

/// Every step is listed once, every object is in a step of the job, and
/// every projection follows an object that exists in another step.
fn check_steps(doc: &Document) -> Result<(), ProjectError> {
    check_step_ids(&doc.job.steps)?;
    for o in &doc.objects {
        if doc.job.step(o.step).is_none() {
            return Err(ProjectError::MissingStep {
                name: o.name.clone(),
                step: o.step.0,
            });
        }
        if let Some(p) = &o.projection {
            let Some(source) = doc.get(p.source) else {
                return Err(ProjectError::MissingProjectionSource {
                    name: o.name.clone(),
                });
            };
            if source.step == o.step {
                return Err(ProjectError::ProjectionInSourceStep {
                    name: o.name.clone(),
                });
            }
        }
    }
    // The step of a group is the step of its first object.
    let tree = doc.tree();
    let step_of = |group| {
        tree.leaves_of(group)
            .first()
            .and_then(|id| doc.get(*id))
            .map(|o| o.step)
    };
    for g in &doc.groups {
        let Some(p) = &g.projection else {
            continue;
        };
        if !doc.groups.iter().any(|other| other.id == p.source) {
            return Err(ProjectError::MissingProjectionSource {
                name: g.name.clone(),
            });
        }
        if let (Some(step), Some(source)) = (step_of(g.id), step_of(p.source))
            && step == source
        {
            return Err(ProjectError::ProjectionInSourceStep {
                name: g.name.clone(),
            });
        }
    }
    Ok(())
}

/// Why a test pattern read from a file cannot be opened: no tests, or
/// ladder values outside their ranges. The plotter's force range is checked when the
/// pattern is changed or cut, not here.
fn check_pattern(p: &crate::test_pattern::TestPattern) -> Result<(), String> {
    use crate::test_pattern::Ladder;
    if p.tests.is_empty() {
        return Err("holds no tests. A test pattern needs at least one.".into());
    }
    if !Ladder::COUNT.contains(&p.ladder.count) {
        return Err(format!(
            "has a force ladder of {} squares. It must have {} to {}.",
            p.ladder.count,
            Ladder::COUNT.start(),
            Ladder::COUNT.end()
        ));
    }
    if !Ladder::STEP.contains(&p.ladder.step) {
        return Err(format!(
            "has a force ladder step of {}. It must be {} to {}.",
            p.ladder.step,
            Ladder::STEP.start(),
            Ladder::STEP.end()
        ));
    }
    Ok(())
}

/// The warning for a linked copy that was unlinked on open.
pub fn unlinked_warning(name: &str) -> String {
    format!("{name}: it no longer matched its linked copies, so it was unlinked")
}
