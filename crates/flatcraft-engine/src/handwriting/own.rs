//! A model of one's own: the file of a network a person trained on their
//! writing with Ductus becomes a model file in `<config dir>/handwriting`.
//! The files come from strangers, so whatever is in them, they are refused
//! with a plain reason or become a model that writes. [`import`] changes
//! nothing in use: the preferences decide which model counts.
//!
//! Several FlatCrafts share that folder. Who needs a model has a [`Hold`]
//! on it, a lock other processes see, and [`sweep`] leaves it alone then.

use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::{self, ErrorKind, Read as _};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::time::Duration;

use flatcraft_core::fsio::{self, STALE_TEMP};
use gargot::ModelError;
use sha2::{Digest as _, Sha256};

pub use gargot::{Control, MeasureError, Model, Readable};

use crate::prefs::{OwnModel, Preferences};

/// The folder of the models in the config dir.
const FOLDER: &str = "handwriting";
const ENDING: &str = "fchw";
/// The ending of the file a [`Hold`] locks, beside the model.
const LOCK: &str = "lock";
/// Locked for a moment by who takes a hold or sweeps.
const GATE: &str = "folder.lock";
/// Larger files are not read. A real one has about 15 MB.
const MAX_BYTES: u64 = 512 << 20;
/// The first letters of the sha256 that name a file.
const NAME_LETTERS: usize = 12;
/// The name of a model whose file has none.
pub(crate) const NO_NAME: &str = "My own model";
const MAX_NAME_CHARS: usize = 60;

/// What the person picked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pick {
    /// The network that writes. The one that reads is that of the built-in
    /// model.
    Writer(PathBuf),
    /// Both, when there is no built-in model.
    Pair { writer: PathBuf, reader: PathBuf },
}

/// A model that is in the folder now, and stays there while `hold` lives.
#[derive(Debug)]
pub struct Imported {
    pub model: OwnModel,
    /// Its file was not there before. Who gives the model up names the file
    /// to [`sweep`] then.
    pub new: bool,
    pub hold: Option<Hold>,
}

/// Why there is no new model. Nothing changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotImported {
    /// Somebody stopped it.
    Stopped,
    /// A file that only writes needs the built-in model, which is not there
    /// or is damaged. A pair works.
    BuiltIn,
    /// For this reason, whole sentences for a person.
    Refused(String),
}

/// Measures the letters of a model ([`Model::measured`]).
pub type Measure = dyn Fn(Model, &Control) -> Result<(Model, Readable), MeasureError> + Send + Sync;

fn refused(why: &str) -> NotImported {
    NotImported::Refused(format!("{why} The model in use stays."))
}

/// Makes a model of the files in `pick` and keeps it in the config dir. It
/// takes about a minute: call it on a thread of its own, without the
/// session lock. `control` tells how far it is and stops it.
///
/// # Errors
///
/// See [`NotImported`].
pub fn import(
    config_dir: &Path,
    built_in: Option<&Path>,
    pick: &Pick,
    control: &Control,
) -> Result<Imported, NotImported> {
    import_measured(config_dir, built_in, pick, control, &Model::measured)
}

/// [`import`] with another way to measure: nobody can read what the tiny
/// networks of the tests write.
///
/// # Errors
///
/// See [`NotImported`].
#[doc(hidden)]
pub fn import_measured(
    config_dir: &Path,
    built_in: Option<&Path>,
    pick: &Pick,
    control: &Control,
    measure: &Measure,
) -> Result<Imported, NotImported> {
    let made = catch_unwind(AssertUnwindSafe(|| {
        let model = network(built_in, pick, control)?;
        goes_on(control)?;
        let (model, readable) = measure(model, control).map_err(|e| match e {
            MeasureError::Cancelled => NotImported::Stopped,
            _ => refused("What this model writes cannot be read, so it is not used."),
        })?;
        Ok((model.to_bytes(), model.name().to_owned(), readable))
    }));
    // The engine met numbers it does not know how to handle.
    let made = made.unwrap_or_else(|_| Err(refused(why(&ModelError::Damaged))));
    let (bytes, name, readable) = made?;
    goes_on(control)?;
    keep(
        config_dir,
        &bytes,
        name,
        readable,
        control,
        &fsio::write_atomic,
    )
}

/// Writes a file ([`fsio::write_atomic`]).
type Write<'a> = dyn Fn(&Path, &[u8]) -> io::Result<()> + 'a;

/// Keeps the finished model file `bytes` in the folder, once they can be
/// read back.
fn keep(
    config_dir: &Path,
    bytes: &[u8],
    name: String,
    readable: Readable,
    control: &Control,
    write: &Write<'_>,
) -> Result<Imported, NotImported> {
    // What was measured may be no size at all.
    catch_unwind(|| Model::from_bytes(bytes).map(drop))
        .unwrap_or(Err(ModelError::Damaged))
        .map_err(|e| refused(why(&e)))?;
    let sum = Sha256::digest(bytes);
    let mut stem: String = sum.iter().map(|b| format!("{b:02x}")).collect();
    stem.truncate(NAME_LETTERS);
    let model = OwnModel {
        file: format!("{stem}.{ENDING}"),
        name,
        passed: u32::try_from(readable.passed).unwrap_or(u32::MAX),
        tries: u32::try_from(readable.tries).unwrap_or(u32::MAX),
    };
    let folder = config_dir.join(FOLDER);
    let path = folder.join(&model.file);
    let new = !path.exists();
    // The hold comes first, so no sweep sees the file without it.
    let kept = fs::create_dir_all(&folder).and_then(|()| {
        let hold = hold(config_dir, &model.file);
        write(&path, bytes).map(|()| hold)
    });
    let result = match kept {
        Err(e) => Err(refused(&format!(
            "FlatCraft cannot keep a copy of the file: {}.",
            reason(&e, "FlatCraft may not write there")
        ))),
        Ok(hold) => match control.is_cancelled() {
            true => Err(NotImported::Stopped),
            false => return Ok(Imported { model, new, hold }),
        },
    };
    // The hold is gone by now.
    if new {
        sweep(config_dir, &[model.file]);
    }
    result
}

fn goes_on(control: &Control) -> Result<(), NotImported> {
    match control.is_cancelled() {
        true => Err(NotImported::Stopped),
        false => Ok(()),
    }
}

/// The networks in the files of `pick`, checked but not measured.
fn network(built_in: Option<&Path>, pick: &Pick, control: &Control) -> Result<Model, NotImported> {
    match pick {
        Pick::Writer(writer) => {
            let built_in = built_in.ok_or(NotImported::BuiltIn)?;
            let bytes = read(writer, control)?;
            let built_in = fs::read(built_in).map_err(|_| NotImported::BuiltIn)?;
            let built_in = Model::from_bytes(&built_in).map_err(|_| NotImported::BuiltIn)?;
            built_in.with_writer(&name_of(writer), &bytes)
        }
        Pick::Pair { writer, reader } => {
            let name = name_of(writer);
            let (writer, reader) = (read(writer, control)?, read(reader, control)?);
            if writer == reader {
                return Err(refused(
                    "This is the same file twice. Pick the one that writes first, then the one that reads.",
                ));
            }
            Model::from_checkpoints(&name, &writer, &reader)
        }
    }
    .map_err(|e| refused(why(&e)))
}

/// What is wrong with a file, for a person.
fn why(e: &ModelError) -> &'static str {
    match e {
        ModelError::NotAModel | ModelError::NotACheckpoint => {
            "This is not a model file from Ductus."
        }
        ModelError::ReadsOnly => "This file reads writing, it does not write. Pick the other one.",
        ModelError::WritesOnly => {
            "The second file writes, it does not read writing. Pick both again, the one that reads (recognizer.pth) second."
        }
        ModelError::OtherCharacters => {
            "This model knows other characters than the built-in one, so FlatCraft cannot check what it writes."
        }
        ModelError::Newer(_) => "This model needs a newer FlatCraft.",
        _ => "This file is damaged or not complete.",
    }
}

fn read(path: &Path, control: &Control) -> Result<Vec<u8>, NotImported> {
    let cannot = |why: &str| refused(&format!("The file cannot be read: {why}."));
    let failed = |e: io::Error| cannot(&reason(&e, "FlatCraft may not open it"));
    let too_large = || cannot("it is larger than 512 MB");
    // Asked before it is opened: a pipe would wait for ever.
    let about = fs::metadata(path).map_err(failed)?;
    if !about.is_file() {
        return Err(cannot("it is not a file"));
    }
    if about.len() > MAX_BYTES {
        return Err(too_large());
    }
    let file = File::open(path).map_err(failed)?;
    let bytes = read_parts(file, MAX_BYTES, control)?;
    bytes.map_err(failed)?.ok_or_else(too_large)
}

/// All of `file`, `None` when that is more than `max` bytes: a file may
/// grow while it is read. Stop counts between two parts.
fn read_parts(
    mut file: impl io::Read,
    max: u64,
    control: &Control,
) -> Result<io::Result<Option<Vec<u8>>>, NotImported> {
    let mut bytes = Vec::new();
    loop {
        goes_on(control)?;
        match file.by_ref().take(1 << 20).read_to_end(&mut bytes) {
            Err(e) => return Ok(Err(e)),
            Ok(0) => return Ok(Ok(Some(bytes))),
            Ok(_) if bytes.len() as u64 > max => return Ok(Ok(None)),
            Ok(_) => {}
        }
    }
}

/// Why the system refused, as a clause. `denied` says what is not allowed.
fn reason(e: &io::Error, denied: &str) -> String {
    match e.kind() {
        ErrorKind::NotFound => "it is not there any more".into(),
        ErrorKind::PermissionDenied | ErrorKind::ReadOnlyFilesystem => denied.into(),
        ErrorKind::StorageFull | ErrorKind::QuotaExceeded => "the disk is full".into(),
        _ => {
            let text = e.to_string();
            let text = text.split(" (os error").next().unwrap_or_default();
            text.trim_end_matches('.').to_owned()
        }
    }
}

/// The name of the model in the file `path`: the file's name without its
/// ending, on one line and without signs nobody can see.
pub fn name_of(path: &Path) -> String {
    let unseen = |c: char| {
        matches!(c, '\u{ad}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}'
            | '\u{2060}'..='\u{206f}' | '\u{feff}')
    };
    let stem = path.file_stem().map(OsStr::to_string_lossy);
    let seen: String = stem
        .unwrap_or_default()
        .chars()
        .filter(|c| !unseen(*c))
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let words: Vec<&str> = seen.split_whitespace().collect();
    let name: String = words.join(" ").chars().take(MAX_NAME_CHARS).collect();
    match name.trim_end() {
        "" => NO_NAME.into(),
        name => name.into(),
    }
}

/// The first part of `name` when it is a file of this folder with `ending`.
fn stem<'a>(name: &'a str, ending: &str) -> Option<&'a str> {
    let stem = name.strip_suffix(ending)?.strip_suffix('.')?;
    let hex = |b: u8| matches!(b, b'0'..=b'9' | b'a'..=b'f');
    (stem.len() == NAME_LETTERS && stem.bytes().all(hex)).then_some(stem)
}

/// Whether `name` is the name of a model file FlatCraft made. Nothing else
/// is ever read or deleted for the preferences.
pub fn is_model_file(name: &str) -> bool {
    stem(name, ENDING).is_some()
}

/// Where `model` is.
pub fn path(config_dir: &Path, model: &OwnModel) -> PathBuf {
    config_dir.join(FOLDER).join(&model.file)
}

/// Keeps a model file in the folder while it lives, whatever the
/// preferences say, also from other processes.
#[derive(Debug)]
pub struct Hold {
    _lock: File,
}

fn lock_file(folder: &Path, name: &str) -> io::Result<File> {
    File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(folder.join(name))
}

/// The gate of the folder. The others need it for a moment only, so this
/// does not wait long, and gives `None` when it cannot be had.
fn gate(folder: &Path) -> Option<File> {
    let gate = lock_file(folder, GATE).ok()?;
    for _ in 0..100 {
        match gate.try_lock() {
            Ok(()) => return Some(gate),
            Err(fs::TryLockError::WouldBlock) => std::thread::sleep(Duration::from_millis(2)),
            Err(fs::TryLockError::Error(_)) => return None,
        }
    }
    None
}

/// A hold on the model file `file`. `None` when the folder is not there, or
/// where files cannot be locked: [`sweep`] deletes nothing then.
pub fn hold(config_dir: &Path, file: &str) -> Option<Hold> {
    let folder = config_dir.join(FOLDER);
    let stem = stem(file, ENDING).filter(|_| folder.is_dir())?;
    let _gate = gate(&folder);
    let lock = lock_file(&folder, &format!("{stem}.{LOCK}")).ok()?;
    lock.try_lock_shared().ok()?;
    Some(Hold { _lock: lock })
}

/// Deletes the models nobody needs any more: neither the preferences name
/// them nor has anybody a [`Hold`] on them. Whatever is not from FlatCraft
/// stays. What cannot be deleted now goes another time.
///
/// When the preferences name no model, the choice may only be lost, and
/// one of the files is the person's only copy. Then only the files in
/// `given_up` go: new ones that nobody wanted in the end.
pub fn sweep(config_dir: &Path, given_up: &[String]) {
    let folder = config_dir.join(FOLDER);
    let Ok(all) = fs::read_dir(&folder) else {
        return;
    };
    let names: Vec<String> = all
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .collect();
    let models = names.iter().filter_map(|n| stem(n, ENDING));
    let locks = names.iter().filter_map(|n| stem(n, LOCK));
    let models: BTreeSet<&str> = models.chain(locks).collect();
    let temps: Vec<&String> = names.iter().filter(|n| is_temp(n)).collect();
    if models.is_empty() && temps.is_empty() {
        return;
    }
    let Some(_gate) = gate(&folder) else {
        return;
    };
    let mut free = Vec::new();
    for stem in models {
        if let Ok(lock) = lock_file(&folder, &format!("{stem}.{LOCK}"))
            && lock.try_lock().is_ok()
        {
            free.push((stem, lock));
        }
    }
    // Read only now: who gave up a hold has stored its choice before.
    let Ok(prefs) = Preferences::read(config_dir) else {
        return;
    };
    let named = prefs.handwriting.model.map(|m| m.file);
    for (stem, lock) in free {
        let file = format!("{stem}.{ENDING}");
        let goes = match &named {
            Some(named) => *named != file,
            None => given_up.contains(&file),
        };
        if !goes {
            continue;
        }
        // Windows keeps a file that is open.
        drop(lock);
        delete(&folder.join(file));
        delete(&folder.join(format!("{stem}.{LOCK}")));
    }
    for temp in temps {
        let path = folder.join(temp);
        let age = fs::symlink_metadata(&path).and_then(|m| m.modified());
        if age.is_ok_and(|at| at.elapsed().is_ok_and(|age| age > STALE_TEMP)) {
            delete(&path);
        }
    }
}

/// Whether `name` is a temp file of [`fsio::write_atomic`] for a model:
/// `.<name>.<process>.<n>.tmp`.
fn is_temp(name: &str) -> bool {
    let parts = || {
        let rest = name.strip_prefix('.')?.strip_suffix(".tmp")?;
        let (rest, n) = rest.rsplit_once('.')?;
        let (file, process) = rest.rsplit_once('.')?;
        Some((file, process, n))
    };
    let digits = |t: &str| !t.is_empty() && t.bytes().all(|b| b.is_ascii_digit());
    parts().is_some_and(|(file, process, n)| is_model_file(file) && digits(process) && digits(n))
}

fn delete(path: &Path) {
    let plain = fs::symlink_metadata(path).is_ok_and(|m| m.is_file());
    if plain && let Err(e) = fs::remove_file(path) {
        eprintln!("warning: cannot delete {}: {e}", path.display());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A model file, whole.
    const TINY: &[u8] = include_bytes!("../../tests/fixtures/tiny.fchw");
    const READABLE: Readable = Readable {
        passed: 37,
        tries: 40,
    };

    fn files(config: &Path) -> usize {
        let Ok(all) = fs::read_dir(config.join(FOLDER)) else {
            return 0;
        };
        all.filter(|e| e.as_ref().unwrap().path().extension() == Some(OsStr::new(ENDING)))
            .count()
    }

    #[test]
    fn a_file_that_grows_while_it_is_read_is_too_large() {
        let grows = || io::repeat(0).take(5 << 20);
        let read = |max| read_parts(grows(), max, &Control::new()).unwrap().unwrap();
        assert!(read(3 << 20).is_none());
        assert_eq!(read(5 << 20).unwrap().len(), 5 << 20);
    }

    #[test]
    fn stop_counts_while_a_file_is_read() {
        let control = Control::new();
        control.cancel();
        let r = read_parts(io::repeat(0).take(5 << 20), 9 << 20, &control);
        assert_eq!(r.err(), Some(NotImported::Stopped));
    }

    #[test]
    fn a_stop_after_the_file_was_written_leaves_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let control = Control::new();
        let written = |path: &Path, bytes: &[u8]| {
            fsio::write_atomic(path, bytes)?;
            assert!(path.exists());
            control.cancel();
            Ok(())
        };
        let r = keep(dir.path(), TINY, "x".into(), READABLE, &control, &written);
        assert_eq!(r.err(), Some(NotImported::Stopped));
        assert_eq!(files(dir.path()), 0);
    }

    /// The choice was lost, and the person picks the same file again.
    #[test]
    fn a_stop_keeps_a_copy_that_was_there_before() {
        let dir = tempfile::tempdir().unwrap();
        let go = Control::new();
        let write = &fsio::write_atomic;
        let first = keep(dir.path(), TINY, "x".into(), READABLE, &go, write).unwrap();
        assert!(first.new);
        drop(first);
        let again = keep(dir.path(), TINY, "x".into(), READABLE, &go, write).unwrap();
        assert!(!again.new);
        drop(again);
        let stopped = Control::new();
        stopped.cancel();
        let r = keep(dir.path(), TINY, "x".into(), READABLE, &stopped, write);
        assert_eq!(r.err(), Some(NotImported::Stopped));
        assert_eq!(files(dir.path()), 1);
    }

    #[test]
    fn a_model_that_cannot_be_read_back_is_not_kept() {
        let dir = tempfile::tempdir().unwrap();
        let bytes = &TINY[..TINY.len() - 1];
        let write = &fsio::write_atomic;
        let r = keep(
            dir.path(),
            bytes,
            "x".into(),
            READABLE,
            &Control::new(),
            write,
        );
        assert_eq!(r.err(), Some(refused(why(&ModelError::Damaged))));
        assert_eq!(files(dir.path()), 0);
    }

    /// Another FlatCraft sweeps the moment the file is there.
    #[test]
    fn the_hold_is_there_before_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let swept = |path: &Path, bytes: &[u8]| {
            fsio::write_atomic(path, bytes)?;
            let name = path.file_name().unwrap().to_str().unwrap().to_owned();
            sweep(dir.path(), &[name]);
            Ok(())
        };
        let kept = keep(
            dir.path(),
            TINY,
            "x".into(),
            READABLE,
            &Control::new(),
            &swept,
        )
        .unwrap();
        assert!(path(dir.path(), &kept.model).exists());
    }
}
