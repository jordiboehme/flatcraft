//! The stencil hint's check (`FlatCraftApp::stencil_hint`) on a worker:
//! it runs the whole document's report, which builds the cut geometry, so
//! it never runs in a frame. One check at a time; a newer ask replaces one
//! that waits. The window takes the result on every frame, whatever shows.

use std::sync::{Arc, mpsc};

use flatcraft_engine::job::JobInput;
use flatcraft_engine::report::Report;

/// Runs the check on the worker; tests replace it.
pub type StencilChecker = Arc<dyn Fn(&JobInput) -> Report + Send + Sync>;

/// What a check is for: the document, its revision when asked, and its
/// material.
#[derive(Debug, Clone)]
pub struct StencilAsk {
    pub doc_id: u64,
    pub revision: u64,
    pub material: String,
    pub input: JobInput,
    /// Asked only for the fixes of a card that shows already
    /// (`ImportCard::take_fixes`): it opens no card.
    pub fixes_only: bool,
}

/// The worker of the stencil hint.
pub struct StencilCheck {
    running: Option<mpsc::Receiver<(StencilAsk, Report)>>,
    queued: Option<StencilAsk>,
    checker: StencilChecker,
    /// The window's context, from the last poll: a check asked between
    /// frames starts at once and asks for a frame when it ends.
    ctx: Option<egui::Context>,
    /// How many checks were started (tests).
    pub started: u64,
}

impl Default for StencilCheck {
    fn default() -> Self {
        Self {
            running: None,
            queued: None,
            checker: Arc::new(|input| flatcraft_engine::report::check(input, None)),
            ctx: None,
            started: 0,
        }
    }
}

/// A copy starts idle.
impl Clone for StencilCheck {
    fn clone(&self) -> Self {
        Self {
            checker: self.checker.clone(),
            ..Self::default()
        }
    }
}

impl std::fmt::Debug for StencilCheck {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StencilCheck")
            .field("running", &self.running.is_some())
            .field("queued", &self.queued.is_some())
            .finish_non_exhaustive()
    }
}

impl StencilCheck {
    /// Checks with `f` instead of `report::check` (tests).
    pub fn set_checker(&mut self, f: impl Fn(&JobInput) -> Report + Send + Sync + 'static) {
        self.checker = Arc::new(f);
    }

    /// A check runs or waits.
    pub fn busy(&self) -> bool {
        self.running.is_some() || self.queued.is_some()
    }

    /// Asks for a check; it starts when the worker is free.
    pub fn ask(&mut self, ask: StencilAsk) {
        self.queued = Some(ask);
        if let Some(ctx) = self.ctx.clone() {
            self.pump(&ctx);
        }
    }

    /// Takes a finished check and starts the waiting one. Never waits.
    pub fn poll(&mut self, ctx: &egui::Context) -> Option<(StencilAsk, Report)> {
        self.ctx = Some(ctx.clone());
        let mut done = None;
        if let Some(rx) = &self.running {
            match rx.try_recv() {
                Ok(d) => {
                    self.running = None;
                    done = Some(d);
                }
                Err(mpsc::TryRecvError::Empty) => {}
                // The worker died: the hint is not shown this time.
                Err(mpsc::TryRecvError::Disconnected) => self.running = None,
            }
        }
        self.pump(ctx);
        done
    }

    fn pump(&mut self, ctx: &egui::Context) {
        if self.running.is_some() {
            return;
        }
        let Some(ask) = self.queued.take() else {
            return;
        };
        let (tx, rx) = mpsc::channel();
        let checker = self.checker.clone();
        let repaint = ctx.clone();
        let spawned = std::thread::Builder::new()
            .name("flatcraft-stencil-check".into())
            .spawn(move || {
                let found = checker(&ask.input);
                let _ = tx.send((ask, found));
                repaint.request_repaint();
            });
        match spawned {
            Ok(_) => {
                self.started += 1;
                self.running = Some(rx);
            }
            // No thread: the hint is not shown this time.
            Err(_) => eprintln!("flatcraft: cannot start the stencil check"),
        }
    }
}
