//! Who writes: the models, each loaded when its hand is needed, and whose
//! turn it is. One handwriting is written at a time, by the window or by an
//! agent, and one model is in memory at a time.
//!
//! The locks in here are held for a moment only, never while a model loads
//! or writes, so they may be taken with or without the session lock. Only
//! `room` is held while a model loads, and only [`Turn::load`] takes it,
//! before all others. Who needs two of the others takes `loaded` first and
//! `known` under it, never the other way round.

use std::fmt;
use std::fs::File;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::{Duration, Instant, SystemTime};

use gargot::{Control, Model, Options, WriteError};

use super::hands::{HandId, HandNow, Hands, HandwritingPrefs};
use super::own::{self, Hold};
use super::{BROKEN, BUSY_AGENT, BUSY_WINDOW, MISSING, OWN_BROKEN, Pace, STOPPED, Strokes};
use crate::session::{CommandError, Origin};

/// Writes one line: its words, the neatness from 0 (wild) to 1 (neat), a
/// seed, and the control that tells how far it is and stops it.
pub type LineWriter = Arc<WriteLine>;
/// What a [`LineWriter`] does.
pub type WriteLine = dyn Fn(&str, f64, u64, &Control) -> Result<Strokes, WriteError> + Send + Sync;

/// Reads a model file: the name of the model and its writer, else why it
/// cannot be used, `None` when there is no such file.
pub type ReadModel = dyn Fn(&Path) -> Result<(String, LineWriter), Option<String>> + Send + Sync;

/// Whether FlatCraft can write with a hand now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ready {
    /// The model with this name is loaded.
    Yes { model: String },
    /// There is a model file. The first line loads it.
    NotLoaded,
    /// There is no model file ([`MISSING`]).
    Missing,
    /// The model file cannot be used ([`BROKEN`]), for this reason.
    Broken(String),
    /// The person's own model cannot be used ([`super::OWN_BROKEN`]), for
    /// this reason.
    OwnBroken(String),
}

/// The model that ships with the program.
enum BuiltIn {
    /// Its file, `None` when there is none to look for.
    File(Option<PathBuf>),
    /// Made up, for tests.
    MadeUp(String, LineWriter),
}

impl BuiltIn {
    /// Before anything is loaded. It only looks whether the file is there.
    fn ready(&self) -> Ready {
        match self {
            Self::File(Some(file)) if file.is_file() => Ready::NotLoaded,
            Self::File(_) => Ready::Missing,
            Self::MadeUp(model, _) => Ready::Yes {
                model: model.clone(),
            },
        }
    }

    /// The name its lines have.
    fn name(&self) -> String {
        let name = match self {
            Self::File(file) => file.as_deref().and_then(name_in),
            Self::MadeUp(model, _) => Some(model.clone()),
        };
        name.unwrap_or_else(|| BUILT_IN_MODEL.into())
    }
}

/// The name in `ductus-base-1.fchw`, for a computer where that file is
/// missing. The lines of the bundled samples and of 0.5.0 have it.
const BUILT_IN_MODEL: &str = "ductus-base";

/// The name in the model file `path`, without reading the whole of it.
fn name_in(path: &Path) -> Option<String> {
    #[derive(serde::Deserialize)]
    struct Header {
        name: String,
    }
    let mut file = path.is_file().then(|| File::open(path).ok())??;
    // Its first sign, the version, and how long the header is.
    let mut start = [0; 12];
    file.read_exact(&mut start).ok()?;
    let long = u32::from_le_bytes(start[8..].try_into().ok()?);
    let mut header = Vec::new();
    file.take(long.min(1 << 20).into())
        .read_to_end(&mut header)
        .ok()?;
    let header: Header = serde_json::from_slice(&header).ok()?;
    start.starts_with(b"FCHW").then_some(header.name)
}

/// Keeps the model of a hand in its folder while this lives. When the person
/// removed the hand meanwhile, the model goes with this.
#[derive(Debug)]
struct Held {
    hold: Option<Hold>,
    config_dir: PathBuf,
    id: HandId,
}

impl Drop for Held {
    fn drop(&mut self) {
        // Everybody has a hold of their own and looks after giving it back,
        // so whoever is last sweeps. Who removes a hand marks it first and
        // sweeps then.
        drop(self.hold.take());
        if !own::is_unwanted(&self.config_dir, &self.id) {
            return;
        }
        let config_dir = std::mem::take(&mut self.config_dir);
        // This may be the thread of the window, or one with the session.
        let spawned = std::thread::Builder::new()
            .name("handwriting models".into())
            .spawn(move || own::sweep(&config_dir));
        if let Err(e) = spawned {
            eprintln!("warning: cannot clean up the handwriting models: {e}");
        }
    }
}

/// A hand of the list. Its model needs no hold: a sweep deletes only what
/// the person gave up and the stored list does not have. An idle program
/// must not keep what another one removes.
struct Listed {
    id: HandId,
    file: PathBuf,
    /// Only for one that could not be stored yet: nobody else knows that it
    /// is wanted.
    _held: Option<Held>,
    /// Why its model could not be used, when it was looked at last.
    broken: Option<String>,
    /// What the file looked like then.
    looked: Stamp,
}

impl Listed {
    fn new(config_dir: &Path, id: HandId, held: Option<Held>) -> Self {
        let file = own::path(config_dir, &id);
        Self {
            id,
            _held: held,
            broken: (!file.is_file()).then(|| NOT_THERE.into()),
            looked: stamp(&file),
            file,
        }
    }
}

/// What is known of the models without loading one.
struct Known {
    built_in: Ready,
    hands: Vec<Listed>,
    /// The hand used last, `None` for the built-in one.
    last: Option<HandId>,
}

/// The model in memory.
struct Loaded {
    /// Its file, `None` for the built-in one.
    file: Option<PathBuf>,
    model: String,
    writer: LineWriter,
}

/// Modification time and size of a file, `None` when it is not there.
type Stamp = Option<(Option<SystemTime>, u64)>;

fn stamp(file: &Path) -> Stamp {
    let m = std::fs::metadata(file).ok()?;
    Some((m.modified().ok(), m.len()))
}

/// The own model a job needs. Its file stays until the job ends, also when
/// the person removes the hand meanwhile: then it goes with the job.
#[derive(Debug, Clone)]
pub(super) struct Needs {
    file: PathBuf,
    _held: Arc<Held>,
}

impl Needs {
    pub(super) fn new(config_dir: &Path, id: &HandId) -> Self {
        Self {
            file: own::path(config_dir, id),
            _held: Arc::new(Held {
                hold: own::hold(config_dir, id),
                config_dir: config_dir.to_path_buf(),
                id: id.clone(),
            }),
        }
    }

    pub(super) fn file(&self) -> &Path {
        &self.file
    }
}

/// Who writes, with its stop and progress.
struct AtWork {
    who: Origin,
    pace: Arc<Pace>,
    /// It is only a sample, which gives way to everybody.
    sample: bool,
}

/// Writes lines by hand for everybody who shares the session.
pub struct Handwriter {
    built_in: BuiltIn,
    built_in_name: String,
    /// The file of the built-in model was read and is no model.
    built_in_broken: AtomicBool,
    reads: Box<ReadModel>,
    known: Mutex<Known>,
    loaded: Mutex<Option<Loaded>>,
    /// Held while a model loads, with the writer that was loaded last:
    /// somebody may still write with it.
    room: Mutex<Option<Weak<WriteLine>>>,
    turn: Mutex<Option<AtWork>>,
}

impl fmt::Debug for Handwriter {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Not the name of the model: it may be a private one.
        let ready = matches!(self.ready(), Ready::Yes { .. } | Ready::NotLoaded);
        f.debug_struct("Handwriter")
            .field("ready", &ready)
            .field("busy", &self.busy())
            .finish()
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Handwriter {
    fn new(built_in: BuiltIn) -> Self {
        let known = Known {
            built_in: built_in.ready(),
            hands: Vec::new(),
            last: None,
        };
        Self {
            built_in_name: built_in.name(),
            built_in,
            built_in_broken: AtomicBool::new(false),
            reads: Box::new(read),
            known: Mutex::new(known),
            loaded: Mutex::default(),
            room: Mutex::default(),
            turn: Mutex::default(),
        }
    }

    /// No model: nothing can be written.
    pub fn none() -> Self {
        Self::new(BuiltIn::File(None))
    }

    /// The model in the file `path`. It only looks whether the file is
    /// there; the first line loads it.
    pub fn from_file(path: PathBuf) -> Self {
        Self::new(BuiltIn::File(Some(path)))
    }

    /// A made-up model called `model`, for tests.
    pub fn made_up(model: &str, writer: LineWriter) -> Self {
        Self::new(BuiltIn::MadeUp(model.into(), writer))
    }

    /// Another way to read model files, for tests.
    #[doc(hidden)]
    pub fn reading_with(mut self, reads: Box<ReadModel>) -> Self {
        self.reads = reads;
        self
    }

    /// The hands there are, as the preferences have them now. A job that runs
    /// goes on with its hand. A model that could not be used is looked at
    /// again.
    pub fn follow(&self, config_dir: &Path, list: &HandwritingPrefs) {
        self.follow_with(config_dir, list, Vec::new());
    }

    /// [`follow`](Self::follow) for a `list` this session could not store: it
    /// keeps the models of the hands the stored list does not have.
    pub(crate) fn follow_not_stored(&self, config_dir: &Path, list: &HandwritingPrefs) {
        let ids: Vec<&HandId> = list.hands.iter().map(|h| &h.id).collect();
        let held = own::hold_not_stored(config_dir, &ids)
            .into_iter()
            .map(|(id, hold)| Held {
                hold: Some(hold),
                config_dir: config_dir.to_path_buf(),
                id,
            });
        self.follow_with(config_dir, list, held.collect());
    }

    fn follow_with(&self, config_dir: &Path, list: &HandwritingPrefs, mut held: Vec<Held>) {
        let hands = list.hands.iter().map(|hand| {
            let at = held.iter().position(|h| h.id == hand.id);
            let held = at.map(|i| held.swap_remove(i));
            Listed::new(config_dir, hand.id.clone(), held)
        });
        let next = Known {
            built_in: self.built_in.ready(),
            hands: hands.collect(),
            last: list.last.clone(),
        };
        // First the list, then the model in memory: a turn that loads one
        // does it the other way round, so one of the two sees a removed one.
        let old = std::mem::replace(&mut *lock(&self.known), next);
        let unused = lock(&self.loaded).take_if(|l| {
            let file = l.file.as_deref();
            file.is_some_and(|file| !self.lists(file))
        });
        // A model is large: it goes when nobody waits for the lock.
        drop((unused, old));
    }

    /// Whether the model `file` is one of the list.
    fn lists(&self, file: &Path) -> bool {
        lock(&self.known).hands.iter().any(|h| h.file == file)
    }

    /// A model of the list could not be used, and its file is another one
    /// now: the person picked it again, maybe in another window. Then
    /// [`follow`](Self::follow) looks at it again.
    pub(crate) fn may_be_back(&self) -> bool {
        let broken: Vec<(PathBuf, Stamp)> = (lock(&self.known).hands.iter())
            .filter(|h| h.broken.is_some())
            .map(|h| (h.file.clone(), h.looked))
            .collect();
        broken.iter().any(|(file, looked)| stamp(file) != *looked)
    }

    /// The name of the built-in model, which its lines have.
    pub fn built_in_name(&self) -> &str {
        &self.built_in_name
    }

    /// Keeps what came out when the model `own` was read, whose file looked
    /// like `looked` then.
    fn note(&self, own: Option<&Path>, looked: Stamp, ready: Ready) {
        let mut known = lock(&self.known);
        let Some(file) = own else {
            known.built_in = ready;
            return;
        };
        if let Some(hand) = known.hands.iter_mut().find(|h| h.file == file) {
            hand.looked = looked;
            hand.broken = match ready {
                Ready::OwnBroken(why) => Some(why),
                _ => None,
            };
        }
    }

    /// The writer of the model `own` when it is in memory.
    fn in_memory(&self, own: Option<&Path>) -> Option<(String, LineWriter)> {
        if let (None, BuiltIn::MadeUp(model, writer)) = (own, &self.built_in) {
            return Some((model.clone(), Arc::clone(writer)));
        }
        let loaded = lock(&self.loaded);
        let l = loaded.as_ref().filter(|l| l.file.as_deref() == own)?;
        Some((l.model.clone(), Arc::clone(&l.writer)))
    }

    /// The file of the built-in model. `None` when it is not there, or was
    /// read and is damaged.
    pub fn built_in(&self) -> Option<&Path> {
        match &self.built_in {
            BuiltIn::File(Some(file)) => Some(&**file)
                .filter(|f| f.is_file() && !self.built_in_broken.load(Ordering::Relaxed)),
            _ => None,
        }
    }

    /// Reads the model file `own`, or the built-in one. Else what to say
    /// about it, short and as a refusal.
    fn read_model(
        &self,
        own: Option<&Path>,
    ) -> Result<(String, LineWriter), (Ready, &'static str)> {
        let file = match (own, &self.built_in) {
            (Some(own), _) => Some(own),
            (None, BuiltIn::MadeUp(model, writer)) => {
                return Ok((model.clone(), Arc::clone(writer)));
            }
            (None, BuiltIn::File(file)) => file.as_deref(),
        };
        let found = file.map_or(Err(None), |file| (self.reads)(file));
        if own.is_none() {
            let broken = matches!(found, Err(Some(_)));
            self.built_in_broken.store(broken, Ordering::Relaxed);
        }
        found.map_err(|why| match (own, why) {
            (Some(_), why) => (
                Ready::OwnBroken(why.unwrap_or_else(|| NOT_THERE.into())),
                OWN_BROKEN,
            ),
            (None, Some(why)) => (Ready::Broken(why), BROKEN),
            (None, None) => (Ready::Missing, MISSING),
        })
    }

    /// Whether it can write with the hand used last. Reads no file, so a
    /// window may ask in every frame.
    pub fn ready(&self) -> Ready {
        let last = lock(&self.known).last.clone();
        self.ready_with(last.as_ref())
    }

    /// Whether it can write with the hand `id`, `None` for the built-in
    /// one. Reads no file.
    pub fn ready_with(&self, id: Option<&HandId>) -> Ready {
        let (file, ready) = {
            let known = lock(&self.known);
            match id {
                None => (None, known.built_in.clone()),
                Some(id) => match known.hands.iter().find(|h| h.id == *id) {
                    // Whoever writes with it looks.
                    None => return Ready::NotLoaded,
                    Some(h) => (
                        Some(h.file.clone()),
                        (h.broken.clone()).map_or(Ready::NotLoaded, Ready::OwnBroken),
                    ),
                },
            }
        };
        match &*lock(&self.loaded) {
            Some(l) if l.file == file => Ready::Yes {
                model: l.model.clone(),
            },
            _ => ready,
        }
    }

    /// The hands to write with: the built-in one and those of `list`.
    pub(crate) fn hands(&self, list: &HandwritingPrefs) -> Hands {
        let built_in = HandNow::built_in(&self.built_in_name, self.ready_with(None));
        let own = |h| HandNow::of(h, self.ready_with(Some(&h.id)));
        Hands::new(built_in, list.hands.iter().map(own), list.last.as_ref())
    }

    /// Who writes right now.
    pub fn busy(&self) -> Option<Origin> {
        self.at_work().map(|(who, _)| who)
    }

    /// Who writes right now, with how far it is and the way to stop it. A
    /// stopped writing changes nothing. A sample is nobody: it gives way.
    pub fn at_work(&self) -> Option<(Origin, Arc<Pace>)> {
        let turn = lock(&self.turn);
        let work = turn.as_ref().filter(|w| !w.sample)?;
        Some((work.who, Arc::clone(&work.pace)))
    }

    /// The turn to write, for `who`. Dropping it lets the next one write.
    ///
    /// # Errors
    ///
    /// Somebody else writes.
    pub fn take(self: &Arc<Self>, who: Origin) -> Result<Turn, CommandError> {
        self.take_with(who, Arc::default())
    }

    /// [`take`](Self::take) with a `pace` the caller has already, so it can
    /// stop the work before it starts.
    ///
    /// # Errors
    ///
    /// Somebody else writes.
    pub fn take_with(self: &Arc<Self>, who: Origin, pace: Arc<Pace>) -> Result<Turn, CommandError> {
        self.take_as(who, pace, false)
    }

    /// The turn to write a [`sample`](super::sample). Whoever wants to write
    /// takes it away, which stops the [`Pace`] of the sample.
    ///
    /// # Errors
    ///
    /// Somebody else writes.
    pub fn take_for_sample(self: &Arc<Self>) -> Result<Turn, CommandError> {
        self.take_as(Origin::User, Arc::default(), true)
    }

    fn take_as(
        self: &Arc<Self>,
        who: Origin,
        pace: Arc<Pace>,
        sample: bool,
    ) -> Result<Turn, CommandError> {
        let mut turn = lock(&self.turn);
        match &*turn {
            Some(other) if other.sample => other.pace.stop(),
            Some(other) => {
                let why = match other.who {
                    Origin::User => BUSY_WINDOW,
                    Origin::Agent => BUSY_AGENT,
                };
                return Err(CommandError::Refused(why.into()));
            }
            None => {}
        }
        *turn = Some(AtWork {
            who,
            pace: Arc::clone(&pace),
            sample,
        });
        Ok(Turn {
            of: Arc::clone(self),
            pace,
            sample,
        })
    }
}

/// The turn to write by hand ([`Handwriter::take`]).
#[derive(Debug)]
pub struct Turn {
    of: Arc<Handwriter>,
    pace: Arc<Pace>,
    sample: bool,
}

impl Drop for Turn {
    fn drop(&mut self) {
        let mut turn = lock(&self.of.turn);
        // A sample may have lost it to somebody else.
        if turn
            .as_ref()
            .is_some_and(|w| Arc::ptr_eq(&w.pace, &self.pace))
        {
            *turn = None;
        }
    }
}

impl Turn {
    /// Stop and progress of this turn, the same as
    /// [`Handwriter::at_work`] gives.
    pub fn pace(&self) -> Arc<Pace> {
        Arc::clone(&self.pace)
    }

    /// The name and the writer of the model file `own`, `None` for the
    /// built-in one. When another one is in memory, that goes first, and
    /// this one is read, which takes a moment: call it without the session
    /// lock. A file that could not be used is read again on the next call.
    /// The model stays in memory for the next one, unless its hand was
    /// removed while it loaded. A sample may show a hand of no list.
    ///
    /// # Errors
    ///
    /// There is no such file, it cannot be used, or this turn was stopped.
    pub fn load(&self, own: Option<&Path>) -> Result<(String, LineWriter), CommandError> {
        if let Some(found) = self.of.in_memory(own) {
            return Ok(found);
        }
        let mut room = lock(&self.of.room);
        let stopped = || CommandError::Refused(STOPPED.into());
        // A sample that lost its turn takes the model from nobody.
        if self.pace.is_stopped() {
            return Err(stopped());
        }
        if let Some(found) = self.of.in_memory(own) {
            return Ok(found);
        }
        let old = lock(&self.of.loaded).take();
        drop(old);
        self.wait_for(room.as_ref());
        if self.pace.is_stopped() {
            return Err(stopped());
        }
        let looked = own.and_then(stamp);
        let found = self.of.read_model(own);
        match found {
            Ok((model, writer)) => {
                *room = Some(Arc::downgrade(&writer));
                *lock(&self.of.loaded) = Some(Loaded {
                    file: own.map(Path::to_path_buf),
                    model: model.clone(),
                    writer: Arc::clone(&writer),
                });
                self.of.note(own, looked, Ready::NotLoaded);
                // Asked last, see `follow`.
                if !self.sample && own.is_some_and(|own| !self.of.lists(own)) {
                    let mut loaded = lock(&self.of.loaded);
                    drop(loaded.take_if(|l| l.file.as_deref() == own));
                }
                Ok((model, writer))
            }
            Err((ready, why)) => {
                self.of.note(own, looked, ready);
                Err(CommandError::Refused(why.into()))
            }
        }
    }

    /// Waits until nobody writes with `old` any more: a sample that was
    /// stopped still has to give up its line. Two models at once are better
    /// than no writing, so it does not wait for ever.
    fn wait_for(&self, old: Option<&Weak<WriteLine>>) {
        let start = Instant::now();
        while old.is_some_and(|old| old.strong_count() > 0)
            && !self.pace.is_stopped()
            && start.elapsed() < GIVES_UP
        {
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

/// So long a stopped sample may need for the line at work, and more.
const GIVES_UP: Duration = Duration::from_secs(3);

/// Why the person's own model cannot be used.
const NOT_THERE: &str = "the file is not there";

/// [`ReadModel`] as it is.
fn read(path: &Path) -> Result<(String, LineWriter), Option<String>> {
    let bytes = std::fs::read(path)
        .map_err(|e| (e.kind() != std::io::ErrorKind::NotFound).then(|| e.to_string()))?;
    let model = Model::from_bytes(&bytes).map_err(|e| Some(e.to_string()))?;
    Ok((model.name().to_owned(), writer_of(model)))
}

pub(super) fn writer_of(model: Model) -> LineWriter {
    Arc::new(move |words, neatness, seed, control| {
        let options = Options::default().neatness(neatness).seed(seed);
        let line = model.write(words, &options, control)?;
        Ok(Strokes {
            hard_to_read: line.hard_to_read,
            paths: Arc::new(line.strokes),
        })
    })
}
