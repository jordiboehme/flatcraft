//! The files of the cut list: `cut-list/<entry id>.fccut` in the config
//! dir, a zip.
//!
//! - `head.json`: what the file is, its version and the [`Entry`].
//! - `design.flatcraft`: the design, a project file
//!   ([`flatcraft_core::project`]), so every older version still loads.
//! - `thumbnail.png`: empty for an entry without a picture.
//!
//! A file is written whole or not at all. One that cannot be read is left
//! out and never deleted. The `_at` functions work on any path: the same
//! format keeps a design elsewhere.

use std::fs::File;
use std::io::{self, BufReader, Cursor, Read, Seek, Write};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use flatcraft_core::document::{Document, MAX_STEPS};
use flatcraft_core::{limits, project};
use flatcraft_device::fsio;
use serde::{Deserialize, Serialize};
use zip::ZipArchive;
use zip::write::SimpleFileOptions;

use super::{Entry, EntryId};
use crate::jobs::stored::{self, Budget, MAX_ID, Unusable};
use crate::session::CommandError;

/// The folder in the config dir.
pub const DIR: &str = "cut-list";
pub const EXTENSION: &str = "fccut";
/// Goes up with every change an older FlatCraft cannot read.
pub const FORMAT_VERSION: u32 = 1;

const KIND: &str = "flatcraft-cut-list-entry";
const HEAD: &str = "head.json";
const DESIGN: &str = "design.flatcraft";
const THUMBNAIL: &str = "thumbnail.png";

/// The limits of the inflated entries, on write and on read.
const MAX_HEAD: u64 = 1024 * 1024;
const MAX_DESIGN: u64 = limits::MAX_PROJECT_TOTAL_BYTES;
const MAX_PICTURE: u64 = limits::MAX_THUMBNAIL_BYTES;
/// The three entries and the zip's own headers.
pub(crate) const MAX_FILE: u64 = MAX_HEAD + MAX_DESIGN + MAX_PICTURE + 64 * 1024;

/// What [`list`] found.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Listed {
    /// Newest first.
    pub entries: Vec<Entry>,
    /// The names of the files that could not be read, sorted; [`DIR`]
    /// itself when the folder could not.
    pub not_read: Vec<String>,
}

fn plain(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= MAX_ID
        && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

/// The id of the entry file `name`.
fn id_of(name: &str) -> Option<&str> {
    name.strip_suffix(EXTENSION)?
        .strip_suffix('.')
        .filter(|id| plain(id))
}

/// The file of the entry `id`.
pub fn path(config_dir: &Path, id: &EntryId) -> Option<PathBuf> {
    plain(&id.0).then(|| config_dir.join(DIR).join(format!("{}.{EXTENSION}", id.0)))
}

fn invalid(why: impl Into<Box<dyn std::error::Error + Send + Sync>>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, why)
}

fn path_to_write(config_dir: &Path, id: &EntryId) -> io::Result<PathBuf> {
    path(config_dir, id).ok_or_else(|| invalid("the id is no plain name"))
}

// -------------------------------------------------------------------- writing

pub fn write(
    config_dir: &Path,
    entry: &Entry,
    design: &Document,
    picture: &[u8],
) -> io::Result<()> {
    write_at(
        &path_to_write(config_dir, &entry.id)?,
        entry,
        design,
        picture,
    )
}

/// Changes what the head says; design and picture stay. Refused unless
/// the file on disk is an entry of this id that this FlatCraft reads: a
/// newer or damaged one is never written over.
pub fn write_head(config_dir: &Path, entry: &Entry) -> io::Result<()> {
    let path = path_to_write(config_dir, &entry.id)?;
    // Asked first, for the system's own reason: [`open`] has none. A
    // folder or a pipe is not opened.
    if std::fs::metadata(&path)?.is_file() {
        File::open(&path)?;
    }
    let refused = |why| {
        let why = match why {
            Unusable::Newer => "a newer FlatCraft saved this entry",
            _ => "the saved entry is damaged",
        };
        io::Error::new(io::ErrorKind::InvalidData, why)
    };
    let mut z = open(&path).map_err(refused)?;
    let head = part(&mut z, HEAD, MAX_HEAD).and_then(|head| parse_head(&head));
    if head.map_err(refused)?.id != entry.id {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "the file holds another design",
        ));
    }
    let design = part(&mut z, DESIGN, MAX_DESIGN).map_err(refused)?;
    let picture = part(&mut z, THUMBNAIL, MAX_PICTURE).map_err(refused)?;
    put(&path, entry, &design, &picture)
}

/// Writes at `path` the entry file that is open as `file`, `len` bytes
/// long, under the head `change` makes of its own. Design and picture stay
/// byte for byte. The outer error says that `file` is no whole entry of the
/// id `of` with a design that reads; nothing is written then.
pub(crate) fn copy_at(
    file: &File,
    len: u64,
    of: &str,
    path: &Path,
    change: impl FnOnce(Entry) -> Entry,
) -> Result<io::Result<()>, Unusable> {
    let mut file = file;
    file.rewind().map_err(|_| Unusable::Damaged)?;
    let mut z = stored::open_zip(BufReader::new(file), len)?;
    let head = parse_head(&part(&mut z, HEAD, MAX_HEAD)?)?;
    if head.id.0 != of {
        return Err(Unusable::Damaged);
    }
    let design = part(&mut z, DESIGN, MAX_DESIGN)?;
    project::load_report_bytes(&design).map_err(|_| Unusable::Damaged)?;
    let picture = part(&mut z, THUMBNAIL, MAX_PICTURE)?;
    Ok(put(path, &change(head), &design, &picture))
}

/// Writes an entry file at `path`, making its folder if there is none.
/// Refused when the folder is a link.
pub fn write_at(path: &Path, entry: &Entry, design: &Document, picture: &[u8]) -> io::Result<()> {
    let design = project::to_archive(design, None)
        .and_then(|a| a.to_bytes())
        .map_err(io::Error::other)?;
    put(path, entry, &design, picture)
}

fn put(path: &Path, entry: &Entry, design: &[u8], picture: &[u8]) -> io::Result<()> {
    #[derive(Serialize)]
    struct Head<'a> {
        kind: &'a str,
        format_version: u32,
        #[serde(flatten)]
        entry: &'a Entry,
    }
    let mut entry = entry.clone();
    entry.tidy();
    let head = serde_json::to_vec(&Head {
        kind: KIND,
        format_version: FORMAT_VERSION,
        entry: &entry,
    })?;
    // What is written can be read.
    parse_head(&head).map_err(|_| invalid("the entry holds something its file cannot"))?;
    if head.len() as u64 > MAX_HEAD
        || design.len() as u64 > MAX_DESIGN
        || picture.len() as u64 > MAX_PICTURE
    {
        return Err(invalid("the design is too big"));
    }

    let mut bytes = Cursor::new(Vec::new());
    let mut z = zip::ZipWriter::new(&mut bytes);
    let deflated = SimpleFileOptions::default();
    // A project is compressed already, and so is a picture.
    let stored = deflated.compression_method(zip::CompressionMethod::Stored);
    for (name, data, options) in [
        (HEAD, head.as_slice(), deflated),
        (DESIGN, design, stored),
        (THUMBNAIL, picture, stored),
    ] {
        z.start_file(name, options)?;
        z.write_all(data)?;
    }
    z.finish()?;
    write_whole(path, &bytes.into_inner())
}

/// Writes the file `path`, making its folder if there is none. Refused when
/// the folder is a link.
fn write_whole(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        if std::fs::symlink_metadata(dir).is_ok_and(|m| m.is_symlink()) {
            return Err(invalid(format!(
                "the folder {} is a link to another place",
                dir.display()
            )));
        }
        if std::fs::metadata(dir).is_ok_and(|m| !m.is_dir()) {
            return Err(io::Error::new(
                io::ErrorKind::NotADirectory,
                format!("{} is not a folder", dir.display()),
            ));
        }
        std::fs::create_dir_all(dir)?;
    }
    fsio::write_atomic(path, bytes)
}

/// Writes the file of the entry `id` as [`read_file`] gave it.
pub(super) fn write_file(config_dir: &Path, id: &EntryId, bytes: &[u8]) -> io::Result<()> {
    write_whole(&path_to_write(config_dir, id)?, bytes)
}

/// Whether the failed look at `path` means that the person removed it: `Ok`
/// then, the error otherwise. Windows says "not found" also when something
/// else stands in the place of the folder, which removes nothing.
fn removed(path: &Path, e: io::Error) -> io::Result<()> {
    if e.kind() != io::ErrorKind::NotFound {
        return Err(e);
    }
    let Some(dir) = path.parent() else {
        return Ok(());
    };
    match std::fs::metadata(dir) {
        Ok(m) if !m.is_dir() => Err(io::Error::new(
            io::ErrorKind::NotADirectory,
            format!("{} is not a folder", dir.display()),
        )),
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// Deletes the file of the entry `id`; one without a file is no error.
pub fn remove(config_dir: &Path, id: &EntryId) -> io::Result<()> {
    let path = path_to_write(config_dir, id)?;
    std::fs::remove_file(&path).or_else(|e| removed(&path, e))
}

// -------------------------------------------------------------------- reading

/// The entries of the list, from their heads alone. Deletes nothing but
/// the old temp files of its own crashed writes. Links and folders are
/// not entries.
pub fn list(config_dir: &Path) -> Listed {
    let dir = config_dir.join(DIR);
    let mut listed = Listed::default();
    let files = match std::fs::read_dir(&dir) {
        Ok(files) => files,
        Err(e) => {
            // Asked for a file in it: the folder itself may be in the way.
            if let Err(e) = removed(&dir.join(HEAD), e) {
                eprintln!("warning: cannot list {}: {e}", dir.display());
                listed.not_read.push(DIR.into());
            }
            return listed;
        }
    };
    // A linked folder is read, but nothing is deleted through it.
    let own_folder = std::fs::symlink_metadata(&dir).is_ok_and(|m| m.is_dir());
    let now = SystemTime::now();
    for file in files.filter_map(Result::ok) {
        let name = file.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        // Not true for a link.
        if !file.file_type().is_ok_and(|t| t.is_file()) {
            continue;
        }
        if let Some(id) = id_of(name) {
            match read_head_at(&file.path()) {
                // A copy under another name is not a second entry.
                Ok(entry) if entry.id.0 == id => listed.entries.push(entry),
                _ => listed.not_read.push(name.into()),
            }
        } else if own_folder
            && stored::temp_target(name).and_then(id_of).is_some()
            && stored::is_old(&file, now)
            && let Err(e) = std::fs::remove_file(file.path())
        {
            eprintln!("warning: cannot delete {}: {e}", file.path().display());
        }
    }
    super::sort(&mut listed.entries);
    listed.not_read.sort_unstable();
    listed
}

pub fn design(config_dir: &Path, id: &EntryId) -> Result<Document, CommandError> {
    read_design_at(&path(config_dir, id).ok_or_else(gone)?)
}

/// The entry `id` as its file has it now.
pub(super) fn head(config_dir: &Path, id: &EntryId) -> Result<Entry, Unusable> {
    let path = path(config_dir, id).ok_or(Unusable::Damaged)?;
    read_head_at(&path).and_then(|entry| match entry.id == *id {
        true => Ok(entry),
        false => Err(Unusable::Damaged),
    })
}

/// Whether the file of the entry `id` is gone. One that cannot be read is
/// not.
pub(crate) fn is_gone(config_dir: &Path, id: &EntryId) -> bool {
    path(config_dir, id)
        .is_none_or(|path| std::fs::metadata(&path).is_err_and(|e| removed(&path, e).is_ok()))
}

/// All of the file of the entry `id`; `None` when it has none.
pub(super) fn read_file(config_dir: &Path, id: &EntryId) -> io::Result<Option<Vec<u8>>> {
    let path = path_to_write(config_dir, id)?;
    let meta = match std::fs::metadata(&path) {
        Err(e) => return removed(&path, e).map(|()| None),
        Ok(meta) => meta,
    };
    // Something else took its place: not opened, as in [`open`].
    if !meta.is_file() || meta.len() > MAX_FILE {
        return Err(invalid("the saved entry is damaged"));
    }
    let mut bytes = Vec::new();
    File::open(&path)?.take(MAX_FILE).read_to_end(&mut bytes)?;
    Ok(Some(bytes))
}

/// The picture of the entry; `None` when it has none or cannot be read.
pub fn picture(config_dir: &Path, id: &EntryId) -> Option<Vec<u8>> {
    read_picture_at(&path(config_dir, id)?)
}

pub fn read_head_at(path: &Path) -> Result<Entry, Unusable> {
    let mut z = open(path)?;
    parse_head(&part(&mut z, HEAD, MAX_HEAD)?)
}

pub fn read_design_at(path: &Path) -> Result<Document, CommandError> {
    let bytes = open(path)
        .and_then(|mut z| part(&mut z, DESIGN, MAX_DESIGN))
        .map_err(|why| match why {
            Unusable::Missing => gone(),
            _ => CommandError::Failed("The saved design cannot be read.".into()),
        })?;
    project::load_report_bytes(&bytes)
        .map(|(design, _)| design)
        .map_err(|e| CommandError::Failed(format!("The saved design cannot be read. {e}")))
}

pub fn read_picture_at(path: &Path) -> Option<Vec<u8>> {
    let mut z = open(path).ok()?;
    let picture = part(&mut z, THUMBNAIL, MAX_PICTURE).ok()?;
    (!picture.is_empty()).then_some(picture)
}

fn gone() -> CommandError {
    CommandError::NotFound("This design is not saved on this computer any more.".into())
}

fn open(path: &Path) -> Result<ZipArchive<BufReader<File>>, Unusable> {
    let (file, len) = stored::open_file(path, MAX_FILE).map_err(|why| match why {
        // [`head`] must not say that an entry is gone when it is not.
        Unusable::Missing if removed(path, io::ErrorKind::NotFound.into()).is_err() => {
            Unusable::Damaged
        }
        why => why,
    })?;
    stored::open_zip(BufReader::new(file), len)
}

/// One part of the file, at most `limit` bytes of what really inflates.
fn part<R: Read + Seek>(
    z: &mut ZipArchive<R>,
    name: &str,
    limit: u64,
) -> Result<Vec<u8>, Unusable> {
    stored::entry(z, &mut Budget::of(limit), name, limit)
}

fn parse_head(json: &[u8]) -> Result<Entry, Unusable> {
    #[derive(Deserialize)]
    struct Tag {
        kind: String,
        format_version: u64,
    }
    let tag: Tag = serde_json::from_slice(json).map_err(|_| Unusable::Damaged)?;
    if tag.kind != KIND {
        return Err(Unusable::Damaged);
    }
    if tag.format_version != u64::from(FORMAT_VERSION) {
        return Err(Unusable::Newer);
    }
    let mut entry: Entry = serde_json::from_slice(json).map_err(|_| Unusable::Damaged)?;
    let size = [entry.size_mm.0, entry.size_mm.1];
    // A job has a first step ([`flatcraft_core::document::JobSettings::primary`]).
    let good = plain(&entry.id.0)
        && (1..=MAX_STEPS).contains(&entry.job.steps.len())
        && project::check_step_ids(&entry.job.steps).is_ok()
        && size.iter().all(|mm| mm.is_finite() && *mm >= 0.0);
    if !good {
        return Err(Unusable::Damaged);
    }
    entry.tidy();
    Ok(entry)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Windows says "not found" for a path under a file, so the helper is
    /// fed that error on every system.
    #[test]
    fn not_found_under_a_file_is_not_removed() {
        let dir = tempfile::tempdir().unwrap();
        let not_found = || io::Error::from(io::ErrorKind::NotFound);
        let folder = dir.path().join(DIR);
        let file = folder.join("a.fccut");
        // No folder, then a folder without the file.
        assert!(removed(&file, not_found()).is_ok());
        std::fs::create_dir(&folder).unwrap();
        assert!(removed(&file, not_found()).is_ok());
        // Something else in the place of the folder.
        std::fs::remove_dir(&folder).unwrap();
        std::fs::write(&folder, b"in the way").unwrap();
        let e = removed(&file, not_found()).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::NotADirectory);
        assert!(e.to_string().ends_with("is not a folder"), "{e}");
        // Any other error stays.
        let denied = io::Error::from(io::ErrorKind::PermissionDenied);
        let e = removed(&file, denied).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::PermissionDenied);
    }
}
