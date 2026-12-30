//! Autosave: every [`recovery::AUTOSAVE_INTERVAL`] the window writes a
//! copy of each document with unsaved changes into its own recovery
//! folder (`<config_dir>/recovery/<started>-<pid>/`, see
//! [`flatcraft_engine::recovery`]), never over or next to the person's
//! file. The copies are taken under the session lock and written off it,
//! on a worker thread, one pass at a time.
//!
//! The copy of a document that was saved, closed, thrown away or undone
//! back to clean goes at once: every frame compares the documents with
//! unsaved changes with the copies written. A pass still writing keeps
//! its documents' copies until it lands; then they are checked again.

use std::collections::{BTreeSet, HashMap};
use std::path::Path;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant, UNIX_EPOCH};

use flatcraft_engine::handwriting::hands::Hand;
use flatcraft_engine::recovery::{self, AUTOSAVE_INTERVAL, Instance, Pending};

use super::{FlatCraftApp, lock};

/// How long a normal exit waits for a pass that still writes.
const EXIT_WAIT: Duration = Duration::from_secs(5);

/// The autosave state of a window.
#[derive(Default)]
pub struct Autosave {
    /// This process's recovery folder; `None`: no autosave (tests, or the
    /// folder could not be made).
    pub instance: Option<Arc<Instance>>,
    /// Doc id to the revision of its last copy.
    written: HashMap<u64, u64>,
    /// The hands as they were at the last pass: a new name of one goes into
    /// the copies too, and changes no document.
    hands: Vec<Hand>,
    /// When the next pass is due, by the window's clock.
    next: Option<Instant>,
    /// The pass that writes, with the copies it wrote.
    worker: Option<Receiver<HashMap<u64, u64>>>,
    /// The documents the running pass writes.
    in_flight: BTreeSet<u64>,
    /// The panic hook's flush count last seen
    /// ([`crate::recovery_hook::flushes`]).
    flushes_seen: u64,
    /// Passes are written within the frame (tests).
    pub inline: bool,
}

impl std::fmt::Debug for Autosave {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Autosave")
            .field(
                "dir",
                &self.instance.as_ref().map(|i| i.dir().to_path_buf()),
            )
            .field("written", &self.written)
            .field("writing", &self.worker.is_some())
            .finish()
    }
}

/// When a pass is tried again that came in the middle of a run of moves.
const AFTER_MOVES: Duration = Duration::from_secs(1);

impl Autosave {
    /// The document `doc_id` has a copy already (a recovered copy that was
    /// opened): it is replaced at the next pass, and removed once the
    /// document is saved or closed.
    pub fn adopted(&mut self, doc_id: u64) {
        self.written.insert(doc_id, u64::MAX);
    }

    /// True while a pass writes.
    pub fn writing(&self) -> bool {
        self.worker.is_some()
    }

    /// A normal exit: waits for a pass that writes, then removes the
    /// whole folder ([`Instance::remove`]). Errors go to stderr.
    pub fn exit(&mut self) {
        if let Some(rx) = self.worker.take() {
            let _ = rx.recv_timeout(EXIT_WAIT);
        }
        let Some(instance) = self.instance.take() else {
            return;
        };
        match Arc::try_unwrap(instance) {
            Ok(instance) => {
                if let Err(e) = instance.remove() {
                    eprintln!("warning: cannot remove the recovery copies: {e}");
                }
            }
            Err(_) => eprintln!("warning: the recovery folder is still in use, so it stays"),
        }
    }
}

/// Runs every frame (see the module docs).
pub fn pump(app: &mut FlatCraftApp, ctx: &egui::Context) {
    let Some(dir) = app
        .autosave
        .instance
        .as_ref()
        .map(|i| i.dir().to_path_buf())
    else {
        return;
    };
    let a = &mut app.autosave;
    if let Some(rx) = &a.worker {
        match rx.try_recv() {
            Ok(done) => {
                a.written.extend(done);
                a.worker = None;
                a.in_flight.clear();
            }
            Err(TryRecvError::Empty) => {}
            Err(TryRecvError::Disconnected) => {
                a.worker = None;
                a.in_flight.clear();
            }
        }
    }
    let dirty: BTreeSet<u64> = app.dirty_docs().into_iter().collect();
    prune(app, &dir, &dirty);

    let now = (app.clock)();
    let a = &mut app.autosave;
    let due = *a.next.get_or_insert(now + AUTOSAVE_INTERVAL);
    if now >= due {
        // The design of a run of keys comes right after them, with its groups
        // at their new places. The others do not wait for it.
        let moving = lock(&app.session).is_moving();
        let wait = if moving {
            AFTER_MOVES
        } else {
            AUTOSAVE_INTERVAL
        };
        a.next = Some(now + wait);
        // One pass at a time: a pass still running skips this one.
        if a.worker.is_none() {
            write_pass(app, ctx, &dir);
        }
    }
    if let Some(next) = app.autosave.next {
        ctx.request_repaint_after(next.saturating_duration_since(now));
    }
}

/// Removes the copies of documents that are clean or closed, except the
/// ones a running pass writes. Also after the panic hook wrote copies
/// (of documents that may have been saved since).
fn prune(app: &mut FlatCraftApp, dir: &Path, dirty: &BTreeSet<u64>) {
    let a = &mut app.autosave;
    let flushes = crate::recovery_hook::flushes();
    let flushed = flushes != a.flushes_seen;
    a.flushes_seen = flushes;
    if flushed {
        // The hook wrote a copy of every dirty document, also of ones no
        // pass wrote yet: they are tracked now, so their copy goes when
        // they are saved or closed, and the next pass writes it again
        // (with the name the window knows).
        for id in dirty {
            a.written.entry(*id).or_insert(u64::MAX);
        }
    }
    let stale = a
        .written
        .keys()
        .any(|id| !dirty.contains(id) && !a.in_flight.contains(id));
    if !stale && !flushed {
        return;
    }
    let keep: BTreeSet<u64> = dirty.union(&a.in_flight).copied().collect();
    if let Err(e) = recovery::prune(dir, &keep) {
        eprintln!("warning: cannot remove old recovery copies: {e}");
    }
    a.written.retain(|id, _| keep.contains(id));
}

/// Takes a copy of every changed document under the lock and writes them
/// on a worker (within the frame when [`Autosave::inline`]).
fn write_pass(app: &mut FlatCraftApp, ctx: &egui::Context, dir: &Path) {
    let now_s = (app.wall_clock)()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let mut pending = {
        let s = lock(&app.session);
        let hands = &s.prefs.handwriting.hands;
        if app.autosave.hands != *hands {
            app.autosave.hands.clone_from(hands);
            app.autosave
                .written
                .values_mut()
                .for_each(|r| *r = u64::MAX);
        }
        recovery::copies(&s, &app.autosave.written, now_s)
    };
    // A recovered copy that opened without a path keeps its name, so a
    // second crash still shows it by name.
    for p in &mut pending {
        if p.entry.original.is_none()
            && let Some(name) = app.ui.recovered_names.get(&p.doc_id)
        {
            p.entry.name.clone_from(name);
        }
    }
    if pending.is_empty() {
        return;
    }
    let a = &mut app.autosave;
    if a.inline {
        a.written.extend(write_all(&pending, dir));
        return;
    }
    let (tx, rx) = mpsc::channel();
    let ids: BTreeSet<u64> = pending.iter().map(|p| p.doc_id).collect();
    let dir = dir.to_path_buf();
    let repaint = ctx.clone();
    let spawned = std::thread::Builder::new()
        .name("flatcraft-autosave".into())
        .spawn(move || {
            let _ = tx.send(write_all(&pending, &dir));
            repaint.request_repaint();
        });
    match spawned {
        Ok(_) => {
            a.worker = Some(rx);
            a.in_flight = ids;
        }
        Err(e) => eprintln!("warning: cannot start the autosave: {e}"),
    }
}

/// Writes the copies and returns the doc id and revision of each one
/// that was written.
fn write_all(pending: &[Pending], dir: &Path) -> HashMap<u64, u64> {
    let mut done = HashMap::new();
    for p in pending {
        match p.write(dir) {
            Ok(()) => {
                done.insert(p.doc_id, p.revision);
            }
            Err(e) => eprintln!(
                "warning: cannot write the recovery copy of '{}': {e}",
                p.entry.name
            ),
        }
    }
    done
}
