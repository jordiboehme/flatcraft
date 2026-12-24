//! Who writes: the model, loaded at its first use, and whose turn it is.
//! One handwriting is written at a time, by the window or by an agent.
//!
//! The locks in here are held for a moment only, never while the model
//! loads or writes, and nothing else is locked under them. So they may be
//! taken with or without the session lock.

use std::fmt;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use gargot::{Control, Model, Options, WriteError};

use super::{BROKEN, BUSY_AGENT, BUSY_WINDOW, MISSING, Pace, Strokes};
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

/// Writes lines by hand for everybody who shares the session.
pub struct Handwriter {
    /// The model file, `None` when there is none to look for.
    file: Option<PathBuf>,
    pen: Mutex<Pen>,
    /// Who writes, with its stop and progress.
    turn: Mutex<Option<(Origin, Arc<Pace>)>>,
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
    fn new(file: Option<PathBuf>, pen: Pen) -> Self {
        Self {
            file,
            pen: Mutex::new(pen),
            turn: Mutex::default(),
        }
    }

    /// No model: nothing can be written.
    pub fn none() -> Self {
        Self::new(None, Pen::Not(Ready::Missing))
    }

    /// The model in the file `path`. It only looks whether the file is
    /// there; the first line loads it.
    pub fn from_file(path: PathBuf) -> Self {
        let ready = if path.is_file() {
            Ready::NotLoaded
        } else {
            Ready::Missing
        };
        Self::new(Some(path), Pen::Not(ready))
    }

    /// A made-up model called `model`, for tests.
    pub fn made_up(model: &str, writer: LineWriter) -> Self {
        Self::new(None, Pen::Loaded(model.into(), writer))
    }

    /// Whether it can write. Reads no file, so a window may ask in every
    /// frame.
    pub fn ready(&self) -> Ready {
        match &*lock(&self.pen) {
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
    /// stopped writing changes nothing.
    pub fn at_work(&self) -> Option<(Origin, Arc<Pace>)> {
        lock(&self.turn).clone()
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
        let mut turn = lock(&self.turn);
        if let Some((other, _)) = *turn {
            let why = match other {
                Origin::User => BUSY_WINDOW,
                Origin::Agent => BUSY_AGENT,
            };
            return Err(CommandError::Refused(why.into()));
        }
        *turn = Some((who, Arc::clone(&pace)));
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
        *lock(&self.of.turn) = None;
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
        if let Pen::Loaded(model, writer) = &*lock(&self.of.pen) {
            return Ok((model.clone(), Arc::clone(writer)));
        }
        // Only the holder of the turn loads, so nobody loads it twice.
        let (ready, why) = match self.of.file.as_ref().map(read) {
            Some(Ok(model)) => {
                let name = model.name().to_owned();
                let writer = writer_of(model);
                *lock(&self.of.pen) = Pen::Loaded(name.clone(), Arc::clone(&writer));
                return Ok((name, writer));
            }
            Some(Err(Some(why))) => (Ready::Broken(why), BROKEN),
            Some(Err(None)) | None => (Ready::Missing, MISSING),
        };
        *lock(&self.of.pen) = Pen::Not(ready);
        Err(CommandError::Refused(why.into()))
    }
}

/// The model in the file `path`; else why it cannot be used, `None` when
/// there is no such file.
fn read(path: &PathBuf) -> Result<Model, Option<String>> {
    let bytes = std::fs::read(path)
        .map_err(|e| (e.kind() != std::io::ErrorKind::NotFound).then(|| e.to_string()))?;
    Model::from_bytes(&bytes).map_err(|e| Some(e.to_string()))
}

fn writer_of(model: Model) -> LineWriter {
    Arc::new(move |words, neatness, seed, control| {
        let options = Options::default().neatness(neatness).seed(seed);
        let line = model.write(words, &options, control)?;
        let xs = line.strokes.iter().flatten().map(|p| p[0]);
        Ok(Strokes {
            width: xs.fold(0.0, f64::max),
            hard_to_read: line.hard_to_read,
            paths: Arc::new(line.strokes),
        })
    })
}
