//! The model files of the hands a person added ([`super::hands`]), in
//! `<config dir>/handwriting`: a model from Notedown (.fchw), or a network
//! trained with Ductus (.pth), which becomes a model file. The files come
//! from strangers, so whatever is in them, they are refused with a plain
//! reason or become a model that writes. [`import`] changes nothing in use:
//! the preferences have the list.
//!
//! Several FlatCrafts share that folder. Who writes with a model, or has one
//! that is in no stored list yet, has a [`Hold`] on it, a lock other
//! processes see, and [`sweep`] leaves it alone then. A model of the list
//! needs none, so a program that only runs keeps nothing.
//!
//! A model may be the person's only copy. So the sweep never deletes one
//! just because the list does not name it: the list may be lost or broken.
//! It deletes what has a mark beside it (`<id>.gone`). A file gets the mark
//! before it is written the first time and loses it when a list with it is
//! stored ([`wanted`]), and gets it again before a list without it is ([`give_up`]).

use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::{self, ErrorKind, Read as _};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use flatcraft_core::fsio::{self, STALE_TEMP};
use gargot::ModelError;

pub use gargot::{Control, MeasureError, Model, Readable};

use super::hands::{self, Hand, HandId, HandwritingPrefs, MAX_HANDS, SAMPLE_WORDS};
use super::write::{SAMPLE_NEATNESS, SAMPLE_SEED};
use super::{Strokes, writer};
use crate::prefs::Preferences;

/// The folder of the models in the config dir.
const FOLDER: &str = "handwriting";
pub(super) const ENDING: &str = "fchw";
/// The ending of the sample of a hand, beside its model.
pub(super) const SAMPLE: &str = "sample";
/// The ending of the mark beside a model nobody wants ([`sweep`]).
const GONE: &str = "gone";
/// The ending of the file a [`Hold`] locks, beside the model.
const LOCK: &str = "lock";
/// Locked for a moment by who takes a hold or sweeps.
const GATE: &str = "folder.lock";
/// Larger files are not read. A real one has about 15 MB.
const MAX_BYTES: u64 = 512 << 20;
/// The name of a model whose file has none.
pub(crate) const NO_NAME: &str = "My own model";
/// No model has a longer name in its file. Every line it writes keeps it.
const MAX_MODEL_NAME_CHARS: usize = 200;
/// What a model file starts with.
const MAGIC: &[u8] = b"FCHW";

/// What the person picked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pick {
    /// A whole model (.fchw), or the network that writes (.pth). The one
    /// that reads is that of the built-in model then.
    Writer(PathBuf),
    /// Both, when there is no built-in model. When one of them is a whole
    /// model, that one counts alone.
    Pair { writer: PathBuf, reader: PathBuf },
}

/// A hand whose model is in the folder now, and stays there while `hold`
/// lives. Only a list that is stored with it keeps it for longer: who gives
/// it up drops this and calls [`sweep`].
pub struct Imported {
    pub hand: Hand,
    /// The name of the picked file ([`name_of`]), before it got a number.
    /// Who puts the hand into another list takes the name from here: the one
    /// inside the file may be the same for all.
    pub name: String,
    pub hold: Option<Hold>,
}

/// Without the name, as with [`Hand`].
impl std::fmt::Debug for Imported {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Imported")
            .field("hand", &self.hand)
            .field("hold", &self.hold)
            .finish_non_exhaustive()
    }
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
    NotImported::Refused(format!("{why} The list stays as it is."))
}

/// Makes a hand of the files in `pick` for the list `known`, and keeps its
/// model in the config dir. A file of the list gives the hand it is there.
/// It takes about a minute: call it on a thread of its own, without the
/// session lock. `control` tells how far it is and stops it.
///
/// # Errors
///
/// See [`NotImported`].
pub fn import(
    config_dir: &Path,
    built_in: Option<&Path>,
    pick: &Pick,
    known: &HandwritingPrefs,
    control: &Control,
) -> Result<Imported, NotImported> {
    import_measured(config_dir, built_in, pick, known, control, &Model::measured)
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
    known: &HandwritingPrefs,
    control: &Control,
    measure: &Measure,
) -> Result<Imported, NotImported> {
    let made = catch_unwind(AssertUnwindSafe(|| {
        let (name, files) = files_of(pick, control)?;
        let made = make(config_dir, built_in, &name, files, known, control, measure);
        made.map(|made| (made, name))
    }));
    // The engine met numbers it does not know how to handle.
    let made = made.unwrap_or_else(|_| Err(refused(why(&ModelError::Damaged))));
    let (made, name) = made?;
    let (hand, hold) = match made {
        Made::Known(hand) => {
            goes_on(control)?;
            let hold = hold_known(config_dir, &hand.id)?;
            (hand, hold)
        }
        Made::New(hand, bytes) => keep(config_dir, &bytes, hand, control, &fsio::write_atomic)?,
    };
    Ok(Imported { hand, name, hold })
}

/// A [`hold`] on a model that was there when `make` looked. Another window
/// may have removed it since.
fn hold_known(config_dir: &Path, id: &HandId) -> Result<Option<Hold>, NotImported> {
    let hold = hold(config_dir, id);
    match is_gone(&path(config_dir, id)) {
        true => Err(refused(
            "Another FlatCraft removed this handwriting just now. Add the file once more.",
        )),
        false => Ok(hold),
    }
}

/// What is in the picked files, and the name for the hand.
fn files_of(pick: &Pick, control: &Control) -> Result<(String, Vec<Vec<u8>>), NotImported> {
    let paths = match pick {
        Pick::Writer(writer) => vec![writer],
        Pick::Pair { writer, reader } => vec![writer, reader],
    };
    let mut files = Vec::new();
    for path in &paths {
        let file = read(path, control)?;
        // A file of Notedown is whole as it is: the other one is not needed.
        if file.starts_with(MAGIC) {
            return Ok((name_of(path), vec![file]));
        }
        files.push(file);
    }
    Ok((name_of(paths[0]), files))
}

enum Made {
    /// It is in the list, and its model is fine.
    Known(Hand),
    /// A hand, and the bytes of its model file.
    New(Hand, Vec<u8>),
}

fn make(
    config_dir: &Path,
    built_in: Option<&Path>,
    name: &str,
    mut files: Vec<Vec<u8>>,
    known: &HandwritingPrefs,
    control: &Control,
    measure: &Measure,
) -> Result<Made, NotImported> {
    let all: Vec<&[u8]> = files.iter().map(Vec::as_slice).collect();
    let mut id = HandId::of(&all);
    let mut old = known.find(&id);
    if let Some(hand) = old.filter(|h| is_fine(config_dir, &h.id)) {
        return Ok(Made::Known(with_sample(config_dir, hand)));
    }
    let full = || {
        refused(&format!(
            "The list is full: FlatCraft keeps at most {MAX_HANDS} handwritings. Remove one first."
        ))
    };
    let no_room = known.hands.len() >= MAX_HANDS;
    let whole = files.len() == 1 && files[0].starts_with(MAGIC);
    if old.is_none() && no_room && whole {
        return Err(full());
    }
    // Only the name: one model is large enough while the new one is measured.
    let there = model_of(config_dir, &id).map(|m| m.name().to_owned());
    if old.is_none()
        && !no_room
        && there.is_some()
        && let Ok(stored) = Preferences::read(config_dir)
        && let Some(hand) = stored.handwriting.find(&id)
    {
        // Taken out of the list here and not stored yet. The lines it wrote
        // are found by the name in its model.
        let mut hand = with_sample(config_dir, hand);
        hand.name = known.unique_name(name);
        return Ok(Made::Known(hand));
    }
    // Made anew, a copy is what it was.
    let letters = match (&there, old) {
        (Some(letters), _) => letters,
        (None, Some(hand)) => &hand.letters_from,
        (None, None) => name,
    };
    let model = network(built_in, letters, &files)?;
    if model.name().chars().count() > MAX_MODEL_NAME_CHARS {
        return Err(refused(why(&ModelError::Damaged)));
    }
    if !model.alphabet().iter().any(char::is_ascii_alphabetic) {
        return Err(refused(
            "This model knows no letters, so FlatCraft cannot write with it.",
        ));
    }
    let says = model.heights();
    goes_on(control)?;
    let (model, readable) = measure(model, control).map_err(|e| match e {
        MeasureError::Cancelled => NotImported::Stopped,
        _ => refused("What this model writes cannot be read, so it is not used."),
    })?;
    let bytes = match whole && are_near(says, model.heights()) {
        true => files.swap_remove(0),
        false => model.to_bytes(),
    };
    // 0.5.0 named its copy after the finished model.
    let earlier = HandId::of(&[&bytes]);
    if old.is_none() && !whole {
        old = known.find(&earlier);
        if let Some(hand) = old {
            if is_fine(config_dir, &earlier) {
                return Ok(Made::Known(with_sample(config_dir, hand)));
            }
            id = earlier.clone();
        } else if no_room {
            return Err(full());
        }
    }
    let hand = Hand {
        model: Some(earlier).filter(|m| *m != id),
        id,
        name: old.map_or_else(|| known.unique_name(name), |h| h.name.clone()),
        passed: u32::try_from(readable.passed).unwrap_or(u32::MAX),
        tries: u32::try_from(readable.tries).unwrap_or(u32::MAX),
        letters_from: model.name().to_owned(),
        sample: sample_of(model, control)?,
    };
    Ok(Made::New(hand, bytes))
}

/// Two heights this many times apart are not the same. The measuring takes
/// the middle of many letters, so a right one is off by a few percent. A
/// capital is about twice as high as an x, so mixed up ones are found.
const FAR: f64 = 1.5;

/// Whether the heights a file says fit the `measured` ones. 0 is for not
/// measured and fits nothing.
fn are_near(says: (f64, f64), measured: (f64, f64)) -> bool {
    let near = |a: f64, b: f64| a > 0.0 && b > 0.0 && a.max(b) <= FAR * a.min(b);
    near(says.0, measured.0) && near(says.1, measured.1)
}

/// The model of the hand `id`, when it is there and whole.
fn model_of(config_dir: &Path, id: &HandId) -> Option<Model> {
    Model::from_bytes(&fs::read(path(config_dir, id)).ok()?).ok()
}

fn is_fine(config_dir: &Path, id: &HandId) -> bool {
    model_of(config_dir, id).is_some()
}

fn with_sample(config_dir: &Path, hand: &Hand) -> Hand {
    Hand {
        sample: hands::load_sample(config_dir, &hand.id),
        ..hand.clone()
    }
}

/// The sample `model` writes, `None` when it cannot write these words.
fn sample_of(model: Model, control: &Control) -> Result<Option<Strokes>, NotImported> {
    let write = writer::writer_of(model);
    // A control counts one work only, and `control` has counted the check.
    let own = Control::new();
    let line = std::thread::scope(|s| {
        let work = s.spawn(|| write(SAMPLE_WORDS, SAMPLE_NEATNESS, SAMPLE_SEED, &own));
        while !work.is_finished() {
            if control.is_cancelled() {
                own.cancel();
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        work.join()
    });
    goes_on(control)?;
    let line = line.map_err(|_| refused(why(&ModelError::Damaged)))?;
    let finite = |s: &Strokes| s.paths.iter().flatten().flatten().all(|v| v.is_finite());
    Ok(line.ok().filter(finite))
}

/// Writes a file ([`fsio::write_atomic`]).
pub(super) type Write<'a> = dyn Fn(&Path, &[u8]) -> io::Result<()> + 'a;

/// Keeps the finished model file `bytes` of `hand` and its sample in the
/// folder, once the model can be read back. All of it or nothing.
fn keep(
    config_dir: &Path,
    bytes: &[u8],
    hand: Hand,
    control: &Control,
    write: &Write<'_>,
) -> Result<(Hand, Option<Hold>), NotImported> {
    // What was measured may be no size at all.
    catch_unwind(|| Model::from_bytes(bytes).map(drop))
        .unwrap_or(Err(ModelError::Damaged))
        .map_err(|e| refused(why(&e)))?;
    goes_on(control)?;
    let path = path(config_dir, &hand.id);
    let kept = fs::create_dir_all(config_dir.join(FOLDER)).and_then(|()| {
        // The hold comes first, so no sweep sees the file without it. Then
        // the mark: until a list has the hand, nobody wants the file. One
        // that was there before may be the only copy, and gets none. Nor does
        // one of the stored list whose file was lost: the list stays the
        // same then, so nobody would take the mark away.
        let hold = hold(config_dir, &hand.id);
        let listed =
            Preferences::read(config_dir).map_or(true, |p| p.handwriting.find(&hand.id).is_some());
        if !listed && !path.exists() {
            mark(config_dir, &hand.id)?;
        }
        // One that is whole stays as it is: old lines are found by its name.
        if !is_fine(config_dir, &hand.id) {
            write(&path, bytes)?;
        }
        if let Some(sample) = &hand.sample {
            hands::write_sample(config_dir, &hand.id, sample, write)?;
        }
        Ok(hold)
    });
    let result = match kept {
        Err(e) => Err(refused(&format!(
            "FlatCraft cannot keep a copy of the file: {}.",
            reason(&e, "FlatCraft may not write there")
        ))),
        Ok(hold) => match control.is_cancelled() {
            true => Err(NotImported::Stopped),
            false => return Ok((hand, hold)),
        },
    };
    // The hold is gone by now.
    sweep(config_dir);
    result
}

fn goes_on(control: &Control) -> Result<(), NotImported> {
    match control.is_cancelled() {
        true => Err(NotImported::Stopped),
        false => Ok(()),
    }
}

/// The networks in `files`, checked but not measured. One made here gets
/// the name `name`.
fn network(built_in: Option<&Path>, name: &str, files: &[Vec<u8>]) -> Result<Model, NotImported> {
    match files {
        [file] if file.starts_with(MAGIC) => Model::from_bytes(file),
        [writer] => {
            let built_in = built_in.ok_or(NotImported::BuiltIn)?;
            let built_in = fs::read(built_in).map_err(|_| NotImported::BuiltIn)?;
            let built_in = Model::from_bytes(&built_in).map_err(|_| NotImported::BuiltIn)?;
            built_in.with_writer(name, writer)
        }
        [writer, reader] if writer == reader => {
            return Err(refused(
                "This is the same file twice. Pick the one that writes first, then the one that reads.",
            ));
        }
        [writer, reader, ..] => Model::from_checkpoints(name, writer, reader),
        [] => Err(ModelError::NotAModel),
    }
    .map_err(|e| refused(why(&e)))
}

/// What is wrong with a file, for a person.
fn why(e: &ModelError) -> &'static str {
    match e {
        ModelError::NotAModel | ModelError::NotACheckpoint => {
            "This is not a model file from Notedown, Gargot or Ductus."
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
    let stem = path.file_stem().map(OsStr::to_string_lossy);
    hands::clean_name(&stem.unwrap_or_default())
}

/// The id in `name` when it is a file of this folder with `ending`. Nothing
/// else is ever read or deleted for the preferences.
pub(super) fn stem<'a>(name: &'a str, ending: &str) -> Option<&'a str> {
    let stem = name.strip_suffix(ending)?.strip_suffix('.')?;
    HandId::parse(stem).map(|_| stem)
}

/// Where the model of the hand `id` is.
pub fn path(config_dir: &Path, id: &HandId) -> PathBuf {
    beside(config_dir, id, ENDING)
}

/// The file of the hand `id` with this ending.
pub(super) fn beside(config_dir: &Path, id: &HandId, ending: &str) -> PathBuf {
    config_dir.join(FOLDER).join(format!("{id}.{ending}"))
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
/// waits no longer than `wait`, and gives `None` when it cannot be had.
fn gate(folder: &Path, wait: Duration) -> Option<File> {
    let gate = lock_file(folder, GATE).ok()?;
    let start = Instant::now();
    loop {
        match gate.try_lock() {
            Ok(()) => return Some(gate),
            Err(fs::TryLockError::WouldBlock) if start.elapsed() < wait => {
                std::thread::sleep(Duration::from_millis(2));
            }
            Err(_) => return None,
        }
    }
}

const SHORT: Duration = Duration::from_millis(200);

/// Keeps other FlatCrafts from storing their preferences while this one
/// does, and from sweeping. `None` when there are no models, or it cannot be
/// had: then it goes on without.
pub(crate) fn gate_to_store(config_dir: &Path, wait: Duration) -> Option<File> {
    let folder = config_dir.join(FOLDER);
    folder.is_dir().then(|| gate(&folder, wait)).flatten()
}

/// Marks the hands of `before` that `now` has no more, for [`sweep`], and
/// gives those that had no mark. It comes before the list is stored, so a
/// crash in between forgets nobody: while the stored list has a hand, its
/// mark does not count. The caller has the gate.
pub(crate) fn give_up(
    config_dir: &Path,
    before: &HandwritingPrefs,
    now: &HandwritingPrefs,
) -> Vec<HandId> {
    let mut new = Vec::new();
    for hand in &before.hands {
        if now.find(&hand.id).is_some() || !path(config_dir, &hand.id).exists() {
            continue;
        }
        let marked = beside(config_dir, &hand.id, GONE).exists();
        match mark(config_dir, &hand.id) {
            Ok(()) if !marked => new.push(hand.id.clone()),
            Ok(()) => {}
            Err(e) => eprintln!("warning: cannot give up a handwriting model: {e}"),
        }
    }
    new
}

/// Takes the marks of these hands away: a stored list has them.
pub(crate) fn wanted<'a>(config_dir: &Path, hands: impl IntoIterator<Item = &'a HandId>) {
    for id in hands {
        delete(&beside(config_dir, id, GONE));
    }
}

fn mark(config_dir: &Path, id: &HandId) -> io::Result<()> {
    let mark = beside(config_dir, id, GONE);
    File::options()
        .write(true)
        .create(true)
        .truncate(false)
        .open(mark)
        .map(drop)
}

/// A hold on the model of the hand `id`. `None` when the folder is not
/// there, or where files cannot be locked: [`sweep`] deletes nothing then.
pub fn hold(config_dir: &Path, id: &HandId) -> Option<Hold> {
    let folder = config_dir.join(FOLDER);
    if !folder.is_dir() {
        return None;
    }
    let _gate = gate(&folder, SHORT);
    hold_in(&folder, id)
}

/// A [`hold`] on each of these hands of a list that could not be stored:
/// they still have the mark, and the stored list does not name them.
pub(super) fn hold_not_stored(config_dir: &Path, hands: &[&HandId]) -> Vec<(HandId, Hold)> {
    let marked = |id: &HandId| beside(config_dir, id, GONE).exists();
    if !hands.iter().any(|id| marked(id)) {
        return Vec::new();
    }
    let folder = config_dir.join(FOLDER);
    let _gate = gate(&folder, SHORT);
    // Who stores a list has the gate until the marks are right.
    let stored = Preferences::read(config_dir);
    let stored = |id: &HandId| {
        let list = stored.as_ref().map(|p| &p.handwriting);
        list.is_ok_and(|list| list.find(id).is_some())
    };
    hands
        .iter()
        .filter(|id| marked(id) && !stored(id))
        .filter_map(|id| Some(((*id).clone(), hold_in(&folder, id)?)))
        .collect()
}

/// Whether [`sweep`] may have something to do for the hand `id`: it was
/// given up, or its model is gone.
pub(super) fn is_unwanted(config_dir: &Path, id: &HandId) -> bool {
    beside(config_dir, id, GONE).exists() || is_gone(&path(config_dir, id))
}

fn hold_in(folder: &Path, id: &HandId) -> Option<Hold> {
    let lock = lock_file(folder, &format!("{id}.{LOCK}")).ok()?;
    lock.try_lock_shared().ok()?;
    Some(Hold { _lock: lock })
}

/// Deletes the models nobody wants any more, with all that is beside them:
/// they have the mark, the list does not name them and nobody has a
/// [`Hold`] on them. Whatever else is in the folder stays, also a model the
/// list does not name: the list may be lost. What cannot be deleted now
/// goes another time.
pub fn sweep(config_dir: &Path) {
    sweep_with(config_dir, &|path| fs::remove_file(path));
}

/// Deletes a file.
type Remove<'a> = dyn Fn(&Path) -> io::Result<()> + 'a;

fn sweep_with(config_dir: &Path, remove: &Remove<'_>) {
    let folder = config_dir.join(FOLDER);
    let Ok(all) = fs::read_dir(&folder) else {
        return;
    };
    let names: Vec<String> = all
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .collect();
    let ids: BTreeSet<HandId> = names
        .iter()
        .filter_map(|n| BESIDE.iter().find_map(|end| stem(n, end)))
        .filter_map(HandId::parse)
        .collect();
    let temps: Vec<&String> = names.iter().filter(|n| is_temp(n)).collect();
    if ids.is_empty() && temps.is_empty() {
        return;
    }
    let Some(_gate) = gate(&folder, SHORT) else {
        return;
    };
    let mut free = Vec::new();
    for id in ids {
        if let Ok(lock) = lock_file(&folder, &format!("{id}.{LOCK}"))
            && lock.try_lock().is_ok()
        {
            free.push((id, lock));
        }
    }
    // Read only now: who gave up a hold has stored its choice before.
    let Ok(prefs) = Preferences::read(config_dir) else {
        return;
    };
    // Also of those somebody uses. A mark that stayed would cost the person
    // the model once the list is lost.
    wanted(config_dir, prefs.handwriting.hands.iter().map(|h| &h.id));
    for (id, lock) in free {
        let file = |ending| beside(config_dir, &id, ending);
        if prefs.handwriting.find(&id).is_some() {
            continue;
        }
        if !is_gone(&file(ENDING)) && !file(GONE).exists() {
            continue;
        }
        // Windows keeps a file that is open.
        drop(lock);
        for ending in [ENDING, SAMPLE] {
            delete_with(&file(ending), remove);
        }
        // Another program may have one of them open. Then the mark stays, so
        // the next sweep tries again.
        if is_gone(&file(ENDING)) && is_gone(&file(SAMPLE)) {
            delete_with(&file(LOCK), remove);
            delete_with(&file(GONE), remove);
        }
    }
    for temp in temps {
        let path = folder.join(temp);
        let age = fs::symlink_metadata(&path).and_then(|m| m.modified());
        if age.is_ok_and(|at| at.elapsed().is_ok_and(|age| age > STALE_TEMP)) {
            delete(&path);
        }
    }
}

/// The endings of all files of a hand.
const BESIDE: [&str; 4] = [ENDING, SAMPLE, LOCK, GONE];

/// Whether `name` is a temp file of [`fsio::write_atomic`] for a model
/// or a sample:
/// `.<name>.<process>.<n>.tmp`.
fn is_temp(name: &str) -> bool {
    let parts = || {
        let rest = name.strip_prefix('.')?.strip_suffix(".tmp")?;
        let (rest, n) = rest.rsplit_once('.')?;
        let (file, process) = rest.rsplit_once('.')?;
        Some((file, process, n))
    };
    let digits = |t: &str| !t.is_empty() && t.bytes().all(|b| b.is_ascii_digit());
    parts().is_some_and(|(file, process, n)| {
        [ENDING, SAMPLE].iter().any(|end| stem(file, end).is_some()) && digits(process) && digits(n)
    })
}

/// Whether nothing is at `path`. What cannot be looked at may be there.
fn is_gone(path: &Path) -> bool {
    fs::symlink_metadata(path).is_err_and(|e| e.kind() == ErrorKind::NotFound)
}

fn delete(path: &Path) {
    delete_with(path, &|path| fs::remove_file(path));
}

fn delete_with(path: &Path, remove: &Remove<'_>) {
    let plain = fs::symlink_metadata(path).is_ok_and(|m| m.is_file());
    if plain && let Err(e) = remove(path) {
        eprintln!("warning: cannot delete {}: {e}", path.display());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A model file, whole.
    const TINY: &[u8] = include_bytes!("../../tests/fixtures/tiny.fchw");
    fn hand() -> Hand {
        Hand {
            id: HandId::of(&[TINY]),
            name: "x".into(),
            passed: 37,
            tries: 40,
            sample: Some(Strokes::default()),
            letters_from: "tiny".into(),
            model: None,
        }
    }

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
        let r = keep(dir.path(), TINY, hand(), &control, &written);
        assert_eq!(r.err(), Some(NotImported::Stopped));
        assert_eq!(files(dir.path()), 0);
    }

    /// The list was lost, and the person picks the same file again.
    #[test]
    fn a_stop_keeps_a_copy_that_was_there_before() {
        let dir = tempfile::tempdir().unwrap();
        let first = keep(
            dir.path(),
            TINY,
            hand(),
            &Control::new(),
            &fsio::write_atomic,
        );
        let (there, hold) = first.unwrap();
        drop(hold);
        let add = |p: &mut Preferences| p.handwriting.add(there);
        let (_, stored) = Preferences::update(dir.path(), &Preferences::default(), add);
        stored.unwrap();
        fs::remove_file(dir.path().join(crate::prefs::FILE_NAME)).unwrap();
        let control = Control::new();
        let stopped = |path: &Path, bytes: &[u8]| {
            control.cancel();
            fsio::write_atomic(path, bytes)
        };
        let r = keep(dir.path(), TINY, hand(), &control, &stopped);
        assert_eq!(r.err(), Some(NotImported::Stopped));
        assert_eq!(files(dir.path()), 1);
    }

    /// The check of the file takes a minute, and another window has time.
    #[test]
    fn a_hand_that_went_meanwhile_is_refused() {
        let dir = given_up();
        let id = hand().id;
        assert!(hold_known(dir.path(), &id).unwrap().is_some());
        sweep(dir.path());
        let why = "Another FlatCraft removed this handwriting just now. Add the file once more.";
        assert_eq!(hold_known(dir.path(), &id).err(), Some(refused(why)));
    }

    /// Whichever of the files does not fit.
    #[test]
    fn a_full_disk_leaves_no_half_hand() {
        for fits in 0..2 {
            let dir = tempfile::tempdir().unwrap();
            let written = std::cell::Cell::new(0);
            let full = |path: &Path, bytes: &[u8]| {
                if written.replace(written.get() + 1) == fits {
                    return Err(ErrorKind::StorageFull.into());
                }
                fsio::write_atomic(path, bytes)
            };
            let r = keep(dir.path(), TINY, hand(), &Control::new(), &full);
            let why = "FlatCraft cannot keep a copy of the file: the disk is full.";
            assert_eq!(r.err(), Some(refused(why)));
            assert_eq!(written.get(), fits + 1);
            let left = fs::read_dir(dir.path().join(FOLDER)).unwrap();
            let left: Vec<_> = left.map(|e| e.unwrap().file_name()).collect();
            assert_eq!(left, [GATE]);
        }
    }

    #[test]
    fn a_model_that_cannot_be_read_back_is_not_kept() {
        let dir = tempfile::tempdir().unwrap();
        let bytes = &TINY[..TINY.len() - 1];
        let write = &fsio::write_atomic;
        let r = keep(dir.path(), bytes, hand(), &Control::new(), write);
        assert_eq!(r.err(), Some(refused(why(&ModelError::Damaged))));
        assert_eq!(files(dir.path()), 0);
    }

    /// Nobody knows then whether the list has it.
    #[test]
    fn a_list_that_cannot_be_read_gives_no_new_model_up() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join(crate::prefs::FILE_NAME), b"= broken").unwrap();
        let write = &fsio::write_atomic;
        let (hand, hold) = keep(dir.path(), TINY, hand(), &Control::new(), write).unwrap();
        assert!(!beside(dir.path(), &hand.id, GONE).exists());
        drop(hold);
        sweep(dir.path());
        assert!(path(dir.path(), &hand.id).exists());
    }

    /// The model `TINY` was in a list, and somebody took it out.
    fn given_up() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let write = &fsio::write_atomic;
        let (hand, hold) = keep(dir.path(), TINY, hand(), &Control::new(), write).unwrap();
        drop(hold);
        let mut p = Preferences::default();
        p.handwriting.add(hand);
        p.save(dir.path()).unwrap();
        let (_, stored) = Preferences::update(dir.path(), &p, |p| {
            p.handwriting = HandwritingPrefs::default()
        });
        stored.unwrap();
        dir
    }

    /// A virus scanner may have it open, for example.
    #[test]
    fn what_cannot_be_deleted_goes_with_the_next_sweep() {
        for stuck in [ENDING, SAMPLE] {
            let dir = given_up();
            let file = |ending| beside(dir.path(), &hand().id, ending);
            let fails = |path: &Path| match path.extension() == Some(OsStr::new(stuck)) {
                true => Err(ErrorKind::PermissionDenied.into()),
                false => fs::remove_file(path),
            };
            for _ in 0..2 {
                sweep_with(dir.path(), &fails);
                assert!(file(stuck).exists() && file(GONE).exists(), "{stuck}");
            }
            sweep(dir.path());
            let left = fs::read_dir(dir.path().join(FOLDER)).unwrap();
            let left: Vec<_> = left.map(|e| e.unwrap().file_name()).collect();
            assert_eq!(left, [GATE], "{stuck}");
        }
    }

    /// Another FlatCraft sweeps the moment the file is there.
    #[test]
    fn the_hold_is_there_before_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let swept = |path: &Path, bytes: &[u8]| {
            fsio::write_atomic(path, bytes)?;
            sweep(dir.path());
            Ok(())
        };
        let kept = keep(dir.path(), TINY, hand(), &Control::new(), &swept).unwrap();
        assert!(path(dir.path(), &kept.0.id).exists());
    }
}
