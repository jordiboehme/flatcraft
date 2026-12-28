//! Who writes: the model, loaded at its first use, and whose turn it is.
//! One handwriting is written at a time, by the window or by an agent.
//!
//! The locks in here are held for a moment only, never while the model
//! loads or writes, and nothing else is locked under them. So they may be
//! taken with or without the session lock.

use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::SystemTime;

use gargot::{Control, Model, Options, WriteError};

use super::hands::Hand;
use super::own::{self, Hold};
use super::{BROKEN, BUSY_AGENT, BUSY_WINDOW, MISSING, OWN_BROKEN, Pace, Strokes};
use crate::session::{CommandError, Origin};

/// Writes one line: its words, the neatness from 0 (wild) to 1 (neat), a
/// seed, and the control that tells how far it is and stops it.
pub type LineWriter =
    Arc<dyn Fn(&str, f64, u64, &Control) -> Result<Strokes, WriteError> + Send + Sync>;

/// Whether FlatCraft can write by hand now.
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

/// The model, as far as it is known.
enum Pen {
    Loaded(String, LineWriter),
    /// Not loaded, or not usable when it was tried last.
    Not(Ready),
}

/// The model that ships with the program.
enum BuiltIn {
    /// Its file, `None` when there is none to look for.
    File(Option<PathBuf>),
    /// Made up, for tests.
    MadeUp(String, LineWriter),
}

impl BuiltIn {
    /// The pen before anything is loaded. It only looks whether the file is
    /// there.
    fn pen(&self) -> Pen {
        match self {
            Self::File(Some(file)) if file.is_file() => Pen::Not(Ready::NotLoaded),
            Self::File(_) => Pen::Not(Ready::Missing),
            Self::MadeUp(model, writer) => Pen::Loaded(model.clone(), Arc::clone(writer)),
        }
    }
}

/// The person's own model, kept in its folder while this lives.
struct Own {
    file: PathBuf,
    hold: Option<Hold>,
}

/// The model that counts.
struct InUse {
    /// `None` for the built-in one.
    own: Option<Arc<Own>>,
    pen: Pen,
    /// What the file of the own model looked like when `pen` was set.
    looked: Stamp,
}

/// Modification time and size of a file, `None` when it is not there.
type Stamp = Option<(Option<SystemTime>, u64)>;

fn stamp(file: &Path) -> Stamp {
    let m = std::fs::metadata(file).ok()?;
    Some((m.modified().ok(), m.len()))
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
    /// The file of the built-in model was read and is no model.
    built_in_broken: AtomicBool,
    in_use: Mutex<InUse>,
    turn: Mutex<Option<AtWork>>,
}

impl fmt::Debug for Handwriter {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Handwriter")
            .field("ready", &self.ready())
            .field("busy", &self.busy())
            .finish()
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Handwriter {
    fn new(built_in: BuiltIn) -> Self {
        let in_use = InUse {
            own: None,
            pen: built_in.pen(),
            looked: None,
        };
        Self {
            built_in,
            built_in_broken: AtomicBool::new(false),
            in_use: Mutex::new(in_use),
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

    /// The next [`Turn`] writes with the model `own` in the config dir,
    /// `None` for the built-in one. Who writes now goes on with the hand it
    /// began with. Nothing happens when that model is loaded already; one
    /// that could not be used is looked at again.
    pub fn use_own(&self, config_dir: &Path, own: Option<&Hand>) {
        let file = own.map(|h| own::path(config_dir, &h.id));
        let held = {
            let now = lock(&self.in_use);
            let same = now.own.as_ref().map(|o| &o.file) == file.as_ref();
            if same && matches!(now.pen, Pen::Loaded(..)) {
                return;
            }
            // It has its hold already: getting one may have to wait.
            now.own.clone().filter(|o| same && o.hold.is_some())
        };
        let next = match (own, file) {
            (Some(own), Some(file)) => InUse {
                looked: stamp(&file),
                pen: Pen::Not(match file.is_file() {
                    true => Ready::NotLoaded,
                    false => Ready::OwnBroken(NOT_THERE.into()),
                }),
                own: Some(held.unwrap_or_else(|| {
                    Arc::new(Own {
                        file,
                        hold: own::hold(config_dir, &own.id),
                    })
                })),
            },
            _ => InUse {
                own: None,
                pen: self.built_in.pen(),
                looked: None,
            },
        };
        let old = std::mem::replace(&mut *lock(&self.in_use), next);
        // A model is large: it goes when nobody waits for the lock.
        drop(old);
    }

    /// The own model could not be used, and its file is another one now: the
    /// person picked it again, maybe in another window. Then
    /// [`use_own`](Self::use_own) looks at it again.
    pub(crate) fn may_be_back(&self) -> bool {
        let (file, looked) = {
            let now = lock(&self.in_use);
            match (&now.own, &now.pen) {
                (Some(own), Pen::Not(Ready::OwnBroken(_))) => (own.file.clone(), now.looked),
                _ => return false,
            }
        };
        stamp(&file) != looked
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
    fn read(&self, own: Option<&Path>) -> Result<(String, LineWriter), (Ready, &'static str)> {
        let file = match (own, &self.built_in) {
            (Some(own), _) => Some(own),
            (None, BuiltIn::MadeUp(model, writer)) => {
                return Ok((model.clone(), Arc::clone(writer)));
            }
            (None, BuiltIn::File(file)) => file.as_deref(),
        };
        let found = file.map_or(Err(None), read);
        if own.is_none() {
            let broken = matches!(found, Err(Some(_)));
            self.built_in_broken.store(broken, Ordering::Relaxed);
        }
        let model = found.map_err(|why| match (own, why) {
            (Some(_), why) => (
                Ready::OwnBroken(why.unwrap_or_else(|| NOT_THERE.into())),
                OWN_BROKEN,
            ),
            (None, Some(why)) => (Ready::Broken(why), BROKEN),
            (None, None) => (Ready::Missing, MISSING),
        })?;
        Ok((model.name().to_owned(), writer_of(model)))
    }

    /// Whether it can write. Reads no file, so a window may ask in every
    /// frame.
    pub fn ready(&self) -> Ready {
        match &lock(&self.in_use).pen {
            Pen::Loaded(model, _) => Ready::Yes {
                model: model.clone(),
            },
            Pen::Not(ready) => ready.clone(),
        }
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
        })
    }
}

/// The turn to write by hand ([`Handwriter::take`]).
#[derive(Debug)]
pub struct Turn {
    of: Arc<Handwriter>,
    pace: Arc<Pace>,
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

    /// The model's name and its writer. The first call reads the file,
    /// which takes a moment: call it without the session lock. A file that
    /// could not be used is read again on the next call.
    ///
    /// # Errors
    ///
    /// There is no model file, or it cannot be used.
    pub fn load(&self) -> Result<(String, LineWriter), CommandError> {
        let own = {
            let now = lock(&self.of.in_use);
            if let Pen::Loaded(model, writer) = &now.pen {
                return Ok((model.clone(), Arc::clone(writer)));
            }
            now.own.clone()
        };
        // Only the holder of the turn loads. A sample that lost its turn may
        // still be at it: then two load the same.
        let looked = own.as_ref().and_then(|o| stamp(&o.file));
        let found = self.of.read(own.as_ref().map(|o| &*o.file));
        let mut now = lock(&self.of.in_use);
        // The person may have switched to another one meanwhile.
        let same = now.own.as_ref().map(Arc::as_ptr) == own.as_ref().map(Arc::as_ptr);
        match found {
            Ok((model, writer)) => {
                if same {
                    now.pen = Pen::Loaded(model.clone(), Arc::clone(&writer));
                }
                Ok((model, writer))
            }
            Err((ready, why)) => {
                if same {
                    now.pen = Pen::Not(ready);
                    now.looked = looked;
                }
                Err(CommandError::Refused(why.into()))
            }
        }
    }

    /// The writer of the model file `own`, `None` for the built-in one, also
    /// when another one is in use. That stays as it is.
    pub(super) fn load_this(&self, own: Option<&Path>) -> Result<LineWriter, CommandError> {
        let in_use = {
            let now = lock(&self.of.in_use);
            now.own.as_ref().map(|o| &*o.file) == own
        };
        if in_use {
            return Ok(self.load()?.1);
        }
        let found = self.of.read(own);
        found
            .map(|(_, writer)| writer)
            .map_err(|(_, why)| CommandError::Refused(why.into()))
    }
}

/// Why the person's own model cannot be used.
const NOT_THERE: &str = "the file is not there";

/// The model in the file `path`; else why it cannot be used, `None` when
/// there is no such file.
fn read(path: &Path) -> Result<Model, Option<String>> {
    let bytes = std::fs::read(path)
        .map_err(|e| (e.kind() != std::io::ErrorKind::NotFound).then(|| e.to_string()))?;
    Model::from_bytes(&bytes).map_err(|e| Some(e.to_string()))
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
