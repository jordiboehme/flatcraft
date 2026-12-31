//! Helpers shared by the window tests.

pub mod cards;
pub mod earlier_jobs;
pub mod held;
pub mod jobs;
pub mod last_good;
pub mod materials;
pub mod prepare;
pub mod preset_page;
pub mod reach;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use egui_kittest::Harness;
use flatcraft::ui::files::{FilePicker, FileRequest};
use flatcraft::ui::sysclip::{self, SystemClipboard};
use flatcraft::ui::{self, FlatCraftApp, fonts};
use flatcraft_device::ProfileStore;
use flatcraft_engine::paste::offer::{Found, MARKER};
use flatcraft_engine::prefs::{Preferences, SnapPrefs};
use flatcraft_engine::session::{Origin, Session};
use flatcraft_mcp::SharedSession;
use serde_json::json;

pub type AppHarness = Harness<'static, Option<FlatCraftApp>>;

/// A session on a tempdir config dir. Output never goes to the real
/// Documents folder, and the plotters on USB are an empty fake bus: no
/// window test lists or opens the real USB ports (a send to a USB machine
/// lists them for its start check).
pub fn session(dir: &tempfile::TempDir) -> SharedSession {
    session_on(
        dir,
        Arc::new(flatcraft_device::link::fake::FakeFinder::new(Vec::new())),
    )
}

/// [`session`] on the fake bus `bus`.
pub fn session_on(
    dir: &tempfile::TempDir,
    bus: Arc<dyn flatcraft_device::link::Finder>,
) -> SharedSession {
    let profiles = ProfileStore::load(&dir.path().join("profiles")).unwrap();
    // A send never makes the folder: it is there.
    std::fs::create_dir_all(dir.path().join("output")).unwrap();
    flatcraft_engine::machines::Machines::seeded(Some(dir.path().join("output")))
        .save(dir.path())
        .unwrap();
    // Window tests drag to exact numbers, so snapping starts off; the
    // snapping tests switch it on.
    // The Job card's Cut values and Order start folded; the window tests
    // type into their fields, so they start open here, as they stay once
    // a person opened them. `the_job_card_opens_machine_and_material_only`
    // checks the folded start.
    let panel_sections = [
        (flatcraft::ui::inspector::job::VALUES.to_string(), true),
        (flatcraft::ui::inspector::job::ORDER.to_string(), true),
    ]
    .into_iter()
    .collect();
    let prefs = Preferences {
        // Window tests send unsaved designs; `tests/all/save_offer.rs` switches the offer on.
        offer_save: false,
        snap: SnapPrefs {
            on: false,
            ..SnapPrefs::default()
        },
        panel_sections,
        ..Preferences::default()
    };
    Arc::new(Mutex::new(Session::with_finder(
        profiles,
        prefs,
        true,
        dir.path().to_path_buf(),
        bus,
    )))
}

/// A harness around `ui::shell`. The app is built with the harness context
/// after the fonts are in, as `main` does with eframe's context.
pub fn harness(dir: &tempfile::TempDir, s: SharedSession, agent: bool) -> AppHarness {
    harness_with(dir, s, |app| if agent { app.with_agent() } else { app })
}

/// Like [`harness`], with a hook to adjust the app before the first frame.
pub fn harness_with(
    dir: &tempfile::TempDir,
    s: SharedSession,
    setup: impl FnOnce(FlatCraftApp) -> FlatCraftApp,
) -> AppHarness {
    harness_steps(dir, s, 4, setup)
}

/// Like [`harness_with`], allowing `max_steps` frames to settle. Windows
/// with nested grids need a few frames to measure their columns.
pub fn harness_steps(
    dir: &tempfile::TempDir,
    s: SharedSession,
    max_steps: u64,
    setup: impl FnOnce(FlatCraftApp) -> FlatCraftApp,
) -> AppHarness {
    harness_sized(dir, s, [1400.0, 900.0], max_steps, setup)
}

/// Like [`harness_steps`], with a window of `size` points.
pub fn harness_sized(
    dir: &tempfile::TempDir,
    s: SharedSession,
    size: [f32; 2],
    max_steps: u64,
    setup: impl FnOnce(FlatCraftApp) -> FlatCraftApp,
) -> AppHarness {
    let watch = cards::Watch::default();
    let cards = watch.started();
    let mut h = Harness::builder()
        .with_size(size)
        .with_max_steps(max_steps)
        .with_context_setup(fonts::install)
        .build_ui_state(
            move |ui, app: &mut Option<FlatCraftApp>| {
                // Checks the hover cards when the window is dropped.
                let _ = &watch;
                if let Some(app) = app {
                    ui::shell(ui, app);
                }
            },
            None,
        );
    let ctx = h.ctx.clone();
    cards.on(&ctx);
    fonts::install(&ctx);
    OutputLog::of(&ctx);
    // Home's pictures are drawn within the frame: a worker that finishes
    // at a random frame would make every test that starts on Home racy.
    // The Home tests that check the worker turn this off.
    // No test ever opens a real dialog: one that is not answered by the
    // test's own picker is cancelled.
    // The clipboard fails as with no clipboard at all, but countably; the
    // paste tests install a working fake in `setup`.
    let mut app = FlatCraftApp::new(&ctx, s, dir.path().to_path_buf())
        .with_inline_pictures(true)
        .with_file_picker(FakePicker::default())
        .with_revealer(NoRevealer)
        .with_system_clipboard(FakeClipboard::unavailable());
    if !worker_delay().is_zero() {
        let repaint = ctx.clone();
        app = app.with_source_check(move |session| {
            slow_worker(&repaint);
            flatcraft_engine::commands::sources::check_unlocked(session)
        });
        app.ui.prepare.cache.set_builder(|input| {
            std::thread::sleep(worker_delay());
            ui::prepare::build_shape(input)
        });
        let repaint = ctx.clone();
        app.ui.prepare.cut_view.set_builder(move |input, stop| {
            slow_worker(&repaint);
            input.cut_geometry_until(stop)
        });
        let repaint = ctx.clone();
        app.ui.prepare.stencil_check.set_checker(move |input| {
            slow_worker(&repaint);
            flatcraft_engine::report::check(input, None)
        });
        let repaint = ctx.clone();
        app.ui.cut.set_builder(move |input| {
            slow_worker(&repaint);
            flatcraft_engine::job::build_classified(input)
        });
        let repaint = ctx.clone();
        app.ui.cut.sim.set_computer(move |input| {
            slow_worker(&repaint);
            flatcraft_engine::simulate::compute(input)
        });
        let repaint = ctx.clone();
        app.ui
            .prepare
            .object_hints
            .set_checker(std::sync::Arc::new(move |input, ids, stop| {
                slow_worker(&repaint);
                flatcraft_engine::report::check_selection_until(input, ids, stop)
            }));
        let repaint = ctx.clone();
        app.long.set_runner(move |session, work| {
            slow_worker(&repaint);
            ui::long::run(session, work)
        });
    }
    *h.state_mut() = Some(setup(app));
    settle(&mut h);
    h
}

/// Lets the window settle like `Harness::run`, but a worker that started
/// in the first frames (Home's picture worker, a source check) may keep
/// asking for repaints for a while: then it steps one frame at a time
/// until the window settles. Fails after [`WORKER_TIMEOUT`], never after a
/// count of frames, so a busy machine only makes it slower.
pub fn settle(h: &mut AppHarness) {
    let start = std::time::Instant::now();
    // run: the event wait itself; a failed try only steps on
    while h.run_ok().is_none() || landing(app(h)) {
        assert!(
            start.elapsed() < WORKER_TIMEOUT,
            "the window did not settle within {WORKER_TIMEOUT:?} ({})",
            report(h)
        );
        h.step();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

/// The workers that still run, by name: the source check, the shape
/// worker, the Cut plan, the simulation, the kept mask, a long command,
/// the object inspector's hints, the canvas's cut geometry, the stencil
/// check, the Offset card's preview, the bridge preview, the handwriting,
/// the check and the sample of a handwriting model, Home's pictures,
/// the clipboard worker, the look for the last save folder, the reads of
/// the stored jobs in Recent, the writes and checks of the cut list, the look for the project file of a job in
/// the Journal, the pictures of jobs and the reads of the earlier cuts. Each one asks for a frame when it ends (the
/// clipboard worker not for a look that found the same), and the window
/// takes its result on every frame, whatever workspace shows.
pub fn workers(app: &FlatCraftApp) -> Vec<&'static str> {
    [
        ("source check", app.source_check_job.is_some()),
        ("shapes", app.ui.prepare.cache.building() > 0),
        ("plan", app.ui.cut.planning()),
        ("step estimates", app.ui.cut.estimating()),
        ("simulation", app.ui.cut.sim.busy()),
        ("kept", app.ui.cut.kept.pending()),
        ("long command", app.long.busy()),
        ("look into files", app.ui.import_ask.looking()),
        ("send", app.sends.busy()),
        ("save file", app.file_save.busy()),
        ("hints", app.ui.prepare.object_hints.busy()),
        ("cut geometry", app.ui.prepare.cut_view.busy()),
        ("stencil check", app.ui.prepare.stencil_check.busy()),
        ("offset preview", app.ui.prepare.offset_preview.busy()),
        ("bridge preview", app.ui.prepare.bridge_preview.busy()),
        ("shape preview", app.ui.prepare.shape_preview.busy()),
        ("group saving", app.ui.prepare.group_saving.busy()),
        ("handwriting", app.ui.prepare.handwriting.worker.busy()),
        (
            "own handwriting",
            app.ui.settings.handwriting.checking() || app.ui.hand_samples.busy(),
        ),
        ("home pictures", app.ui.home.busy()),
        ("clipboard", app.sysclip.busy()),
        ("save folder", app.ui.start_check.looking()),
        ("stored jobs", app.ui.jobs.kept.looking()),
        ("cut list", app.ui.jobs.cut.busy()),
        ("cut together", app.ui.jobs.together.busy()),
        ("run again", app.ui.jobs.running_again.is_some()),
        ("journal files", app.ui.journal.looks_for_files()),
        ("job pictures", reads_job_pictures(app)),
        ("earlier cuts", app.ui.earlier.busy()),
    ]
    .into_iter()
    .filter_map(|(name, busy)| busy.then_some(name))
    .collect()
}

/// The workers whose results land in the window (the plan, the step
/// estimates, the simulation, the kept mask, a long command, the hints, the canvas's cut
/// geometry, the stencil check, the Offset card's preview, the bridge
/// preview, the clipboard worker, the cut list, the packed sheet, the
/// earlier cuts): a test waits for them before it reads
/// what they change.
pub fn landing(app: &FlatCraftApp) -> bool {
    app.ui.cut.planning()
        || app.ui.cut.estimating()
        || app.ui.cut.sim.busy()
        || app.ui.cut.kept.pending()
        || app.long.busy()
        || app.ui.import_ask.looking()
        || app.sends.busy()
        || app.file_save.busy()
        || app.ui.prepare.object_hints.busy()
        || app.ui.prepare.cut_view.busy()
        || app.ui.prepare.stencil_check.busy()
        || app.ui.prepare.offset_preview.busy()
        || app.ui.prepare.bridge_preview.busy()
        || app.ui.prepare.shape_preview.busy()
        || app.ui.prepare.group_saving.busy()
        || app.sysclip.busy()
        || app.ui.start_check.looking()
        || app.ui.jobs.kept.looking()
        || app.ui.jobs.cut.busy()
        || app.ui.jobs.together.busy()
        || app.ui.journal.looks_for_files()
        || app.ui.earlier.busy()
        || reads_job_pictures(app)
}

/// A picture of a job is on its way: in the journal, the preview in Jobs
/// or a start check.
fn reads_job_pictures(app: &FlatCraftApp) -> bool {
    app.ui.journal.reads_pictures() || app.ui.jobs.preview.busy() || app.ui.start_check.draws()
}

/// Which workers run and why the last frame was painted, for a timeout.
fn report(h: &AppHarness) -> String {
    format!(
        "busy {:?}, workspace {:?}, repaint causes {:?}",
        workers(app(h)),
        app(h).ui.workspace,
        h.ctx.repaint_causes()
    )
}

/// Selects nothing, so the inspector shows the Job panel (with a
/// selection it shows the object inspector).
/// Writes an own type into the own layer of the config dir `config`: a
/// copy of the shipped type `from` with the id `id` (it starts with
/// "own-") and the name `name`, with `edit` applied to its text. Call
/// `Session::reload_materials` after, when the session runs already.
pub fn own_type(
    config: &std::path::Path,
    from: &str,
    id: &str,
    name: &str,
    edit: impl FnOnce(String) -> String,
) {
    let shipped = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../materials/types")
        .join(format!("{from}.toml"));
    let text: String = std::fs::read_to_string(shipped)
        .unwrap()
        .lines()
        .map(|l| {
            if l.starts_with("id = ") {
                format!("id = \"{id}\"")
            } else if l.starts_with("name = ") {
                format!("name = \"{name}\"")
            } else {
                l.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join("\n");
    let dir = config.join(flatcraft_materials::own::OWN_DIR).join("types");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join(format!("{id}.toml")), edit(text)).unwrap();
}

/// The material `id` of the material database (its facts and name).
pub fn material_ref(s: &SharedSession, id: &str) -> flatcraft_materials::layers::MaterialRef {
    s.lock().unwrap().materials.data.material_ref(id).unwrap()
}

pub fn select_none(s: &SharedSession) {
    s.lock()
        .unwrap()
        .execute("object.select", json!({ "ids": [] }), Origin::User)
        .unwrap();
}

/// Shows the Job panel over the selection: a click on the job line.
pub fn show_job(h: &mut AppHarness) {
    use egui_kittest::kittest::Queryable as _;
    h.get_by_label_contains("Job: ").click();
    h.run_plan();
}

/// Shows Prepare and waits for the source check it starts.
pub fn to_layout(h: &mut AppHarness) {
    app_mut(h).ui.workspace = ui::Workspace::Layout;
    wait_for_source_check(h);
}

/// Steps the active document can undo.
pub fn undo_len(s: &SharedSession) -> usize {
    s.lock().unwrap().doc().undo.undo_len()
}

/// Every shape painted last frame, with nested lists flattened.
pub fn painted(h: &AppHarness) -> Vec<egui::Shape> {
    let mut out = Vec::new();
    // output: what the last frame painted is the state to read
    for c in &h.output().shapes {
        flatten(&c.shape, &mut out);
    }
    out
}

/// [`painted`], only the shapes clipped to `area` (a window's own
/// shapes, not what lies behind it).
pub fn painted_in(h: &AppHarness, area: egui::Rect) -> Vec<egui::Shape> {
    let mut out = Vec::new();
    // output: what the last frame painted is the state to read
    for c in &h.output().shapes {
        if area.contains_rect(c.clip_rect) {
            flatten(&c.shape, &mut out);
        }
    }
    out
}

/// Pushes `shape` onto `out`, the shapes of a `Shape::Vec` one by one.
fn flatten(shape: &egui::Shape, out: &mut Vec<egui::Shape>) {
    match shape {
        egui::Shape::Vec(v) => v.iter().for_each(|s| flatten(s, out)),
        other => out.push(other.clone()),
    }
}

/// Whether a painted path is a closed line: `ui::lines` draws a ring as an
/// open line whose two ends meet in the middle of an edge.
pub fn is_ring(p: &egui::epaint::PathShape) -> bool {
    p.points.len() > 2 && p.points.first() == p.points.last()
}

/// Every text painted last frame.
pub fn painted_texts(h: &AppHarness) -> Vec<String> {
    painted(h)
        .into_iter()
        .filter_map(|s| match s {
            egui::Shape::Text(t) => Some(t.galley.text().to_string()),
            _ => None,
        })
        .collect()
}

pub fn app(h: &AppHarness) -> &FlatCraftApp {
    h.state().as_ref().unwrap()
}

pub fn app_mut(h: &mut AppHarness) -> &mut FlatCraftApp {
    h.state_mut().as_mut().unwrap()
}

/// A 50 mm square at 20,20 on a 200 mm page.
pub const SQUARE_SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="200mm" height="200mm" viewBox="0 0 200 200"><rect x="20" y="20" width="50" height="50"/></svg>"#;

/// Sets the Format of the seeded File Output machine to the File preset
/// `preset`, as Manage machines stores it. Its Format decides what a
/// document on a shipped File Output preset writes.
pub fn file_output_format(s: &SharedSession, preset: &str) {
    let mut g = s.lock().unwrap();
    let dir = g.config_dir.clone();
    let (fresh, written) = flatcraft_engine::machines::Machines::update(&dir, &g.machines, |m| {
        m.list[0].profile_id = preset.into();
    });
    written.unwrap();
    g.machines = fresh;
}

/// Imports [`SQUARE_SVG`] as "square" and returns its id.
pub fn import_square(s: &SharedSession) -> u64 {
    let r = s
        .lock()
        .unwrap()
        .execute(
            "object.import_svg",
            json!({ "svg": SQUARE_SVG, "name": "square" }),
            Origin::User,
        )
        .unwrap();
    r["id"].as_u64().unwrap()
}

/// Gives step `step` of the active document of `s` a square of its own:
/// a step without objects has nothing to cut and is left out of a job.
pub fn square_in_step(s: &mut Session, step: u32) {
    let square = s
        .execute(
            "object.import_svg",
            json!({ "svg": SQUARE_SVG, "name": "dot" }),
            Origin::User,
        )
        .unwrap()["id"]
        .as_u64()
        .unwrap();
    s.execute(
        "object.set_step",
        json!({ "ids": [square], "step": step }),
        Origin::User,
    )
    .unwrap();
}

/// A file picker that answers with queued paths and records the requests.
#[derive(Clone, Default)]
pub struct FakePicker {
    pub answers: Arc<Mutex<Vec<PathBuf>>>,
    /// Choices of several files, one per dialog. A dialog for one file
    /// takes only the first, as a person could choose no more there.
    pub several: Arc<Mutex<Vec<Vec<PathBuf>>>>,
    pub requests: Arc<Mutex<Vec<FileRequest>>>,
    /// Which dialog each request opened: "pick_file", "save_file" or
    /// "pick_folder".
    pub kinds: Arc<Mutex<Vec<&'static str>>>,
}

impl FakePicker {
    pub fn answering(paths: impl IntoIterator<Item = PathBuf>) -> Self {
        let p = Self::default();
        p.answers.lock().unwrap().extend(paths);
        p
    }

    pub fn choosing(files: impl IntoIterator<Item = PathBuf>) -> Self {
        let p = Self::default();
        p.several.lock().unwrap().push(files.into_iter().collect());
        p
    }

    fn choice(&self) -> Option<Vec<PathBuf>> {
        let mut s = self.several.lock().unwrap();
        (!s.is_empty()).then(|| s.remove(0))
    }

    fn next(&self, kind: &'static str, req: &FileRequest) -> Option<PathBuf> {
        self.kinds.lock().unwrap().push(kind);
        self.requests.lock().unwrap().push(req.clone());
        let mut a = self.answers.lock().unwrap();
        (!a.is_empty()).then(|| a.remove(0))
    }
}

impl FilePicker for FakePicker {
    fn pick_file(&mut self, req: &FileRequest) -> Option<PathBuf> {
        let one = self.next("pick_file", req);
        one.or_else(|| self.choice()?.into_iter().next())
    }

    fn pick_files(&mut self, req: &FileRequest) -> Vec<PathBuf> {
        let one = self.next("pick_files", req);
        match one {
            Some(one) => vec![one],
            None => self.choice().unwrap_or_default(),
        }
    }

    fn save_file(&mut self, req: &FileRequest) -> Option<PathBuf> {
        self.next("save_file", req)
    }

    fn pick_folder(&mut self, req: &FileRequest) -> Option<PathBuf> {
        self.next("pick_folder", req)
    }
}

/// A delay every source check and shape build waits first, from
/// `FLATCRAFT_TEST_WORKER_DELAY_MS` (read only, never set by a test). It
/// makes the workers as slow as a busy CI runner, so tests that do not
/// wait for them properly fail locally too. Zero when unset.
pub fn worker_delay() -> std::time::Duration {
    let ms = std::env::var("FLATCRAFT_TEST_WORKER_DELAY_MS")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(0);
    std::time::Duration::from_millis(ms)
}

/// Waits [`worker_delay`] and keeps asking for repaints meanwhile, like a busy worker on a slow runner whose frames keep
/// coming. A helper that settles with `Harness::run` while a worker is
/// busy fails under this.
pub fn slow_worker(ctx: &egui::Context) {
    let end = std::time::Instant::now() + worker_delay();
    while std::time::Instant::now() < end {
        ctx.request_repaint();
        std::thread::yield_now();
    }
}

/// Longest wait for the source check and the shape worker.
pub const WORKER_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(60);

/// Runs frames until no worker runs (see [`workers`]), the shape worker
/// included, then lets the window settle. See [`wait_until`].
pub fn wait_for_workers(h: &mut AppHarness) {
    wait_until(h, |app| !workers(app).is_empty());
}

/// Runs frames until no source check and no long command is in flight and
/// the workers that land in the window ended (see [`landing`]), then lets
/// the window settle. For frames that may start a check (entering
/// Prepare, a new or switched document). Opening a project or a sample is
/// a long command on a worker that switches the document only when it
/// lands, so it is waited for too. The shape worker may stay busy.
pub fn wait_for_source_check(h: &mut AppHarness) {
    wait_until(h, |app| app.source_check_job.is_some() || landing(app));
}

/// Runs frames until the long commands (import, trace, reload, open,
/// export) the window queued have landed, then lets the window settle.
/// `FlatCraftApp::apply` waits only [`flatcraft::ui::long::LONG_WAIT`] for
/// one, so a test reads their result only after this.
pub fn wait_for_long(h: &mut AppHarness) {
    wait_until(h, |app| app.long.busy() || app.ui.import_ask.looking());
}

/// Runs frames until `busy` is false and the window settled. Every worker
/// asks for a frame when it ends, so this waits for that event, frame by
/// frame (`Harness::step`), because `Harness::run` fails while a worker
/// keeps asking for repaints. [`WORKER_TIMEOUT`] only ends a wait that
/// would never end; it then names the workers that still run.
pub fn wait_until(h: &mut AppHarness, busy: impl Fn(&FlatCraftApp) -> bool) {
    let start = std::time::Instant::now();
    loop {
        h.step();
        // Settled, and settling started no new work.
        // run: the event wait itself; a failed try only steps on
        if !busy(app(h)) && h.run_ok().is_some() && !busy(app(h)) {
            return;
        }
        assert!(
            start.elapsed() < WORKER_TIMEOUT,
            "the workers did not finish within {WORKER_TIMEOUT:?} ({})",
            report(h)
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

/// Runs frames until the clipboard worker answered every write, look and
/// read, then lets the window settle.
pub fn wait_for_clipboard(h: &mut AppHarness) {
    wait_until(h, |app| app.sysclip.busy());
}

/// What the fake system clipboard holds and what was asked of it.
#[derive(Debug, Default)]
pub struct FakeState {
    /// False: every call fails, as with no clipboard.
    pub available: bool,
    /// The formats there, by name.
    pub formats: BTreeMap<String, Vec<u8>>,
    pub text: Option<String>,
    pub image_png: Option<Vec<u8>>,
    /// A copied file is there.
    pub files: bool,
    /// The paths the file links point to.
    pub paths: Vec<String>,
    /// Formats that are listed but whose bytes cannot be read.
    pub unreadable: Vec<String>,
    /// Every write fails and changes nothing.
    pub fail_writes: bool,
    /// A write says it worked but leaves FlatCraft's marker out, as a
    /// Windows clipboard may when one format cannot be set.
    pub drop_marker: bool,
    /// The format names of each write, in order.
    pub writes: Vec<Vec<String>>,
    /// The thread each write ran on.
    pub write_threads: Vec<Option<String>>,
}

/// A system clipboard in memory; clones share it.
#[derive(Clone)]
pub struct FakeClipboard(pub Arc<Mutex<FakeState>>);

const NO_CLIPBOARD: &str = "no clipboard";

impl FakeClipboard {
    /// A clipboard where every call fails.
    pub fn unavailable() -> Self {
        Self(Arc::default())
    }

    /// An empty clipboard that works.
    pub fn working() -> Self {
        let f = Self::unavailable();
        f.0.lock().unwrap().available = true;
        f
    }

    /// Another app copied `formats` and `text`: everything before goes,
    /// FlatCraft's marker too.
    pub fn copy_in_other_app(&self, formats: &[(&str, &[u8])], text: Option<&str>) {
        let mut g = self.0.lock().unwrap();
        g.formats = formats
            .iter()
            .map(|(n, b)| ((*n).to_string(), b.to_vec()))
            .collect();
        g.text = text.map(str::to_string);
        g.image_png = None;
        g.files = false;
        g.paths.clear();
    }

    /// Adds file links to `paths` to what is there, with the formats
    /// macOS lists for them.
    pub fn link_files(&self, paths: &[&std::path::Path]) {
        let mut g = self.0.lock().unwrap();
        for name in ["public.file-url", "NSFilenamesPboardType"] {
            g.formats.insert(name.into(), b"link".to_vec());
        }
        g.files = true;
        g.paths = paths.iter().map(|p| p.display().to_string()).collect();
    }

    pub fn state(&self) -> std::sync::MutexGuard<'_, FakeState> {
        self.0.lock().unwrap()
    }

    fn open(&self) -> Result<std::sync::MutexGuard<'_, FakeState>, String> {
        let g = self.0.lock().unwrap();
        if g.available {
            Ok(g)
        } else {
            Err(NO_CLIPBOARD.into())
        }
    }
}

impl SystemClipboard for FakeClipboard {
    fn found(&mut self) -> Result<Found, String> {
        let g = self.open()?;
        Ok(Found {
            formats: g.formats.keys().cloned().collect(),
            text: g.text.is_some(),
            image: g.image_png.is_some(),
            files: g.files,
            paths: g.paths.clone(),
            marker: g.formats.get(MARKER).cloned(),
        })
    }

    fn buffer(&mut self, format: &str) -> Result<Vec<u8>, String> {
        let g = self.open()?;
        if g.unreadable.iter().any(|f| f == format) {
            return Err(format!("{format} cannot be read"));
        }
        g.formats
            .get(format)
            .cloned()
            .ok_or_else(|| format!("no {format}"))
    }

    fn text(&mut self) -> Result<String, String> {
        self.open()?.text.clone().ok_or_else(|| "no text".into())
    }

    fn image_png(&mut self) -> Result<Vec<u8>, String> {
        self.open()?
            .image_png
            .clone()
            .ok_or_else(|| "no picture".into())
    }

    fn write(&mut self, items: Vec<(String, Vec<u8>)>, text: Option<String>) -> Result<(), String> {
        let mut g = self.open()?;
        if g.fail_writes {
            return Err("the clipboard is busy".into());
        }
        let items: Vec<_> = if g.drop_marker {
            items.into_iter().filter(|(n, _)| n != MARKER).collect()
        } else {
            items
        };
        g.writes
            .push(items.iter().map(|(n, _)| n.clone()).collect());
        g.write_threads
            .push(std::thread::current().name().map(str::to_string));
        g.image_png = items
            .iter()
            .find(|(n, _)| n == sysclip::WRITE_NAMES.png)
            .map(|(_, b)| b.clone());
        g.formats = items.into_iter().collect();
        g.text = text;
        g.files = false;
        g.paths.clear();
        Ok(())
    }
}

/// Records the files it is asked to show instead of starting the file
/// manager.
#[derive(Clone, Default)]
pub struct FakeRevealer(pub Arc<Mutex<Vec<PathBuf>>>);

impl flatcraft::ui::files::Revealer for FakeRevealer {
    fn reveal(&mut self, file: &std::path::Path) -> Result<(), String> {
        self.0.lock().unwrap().push(file.to_path_buf());
        Ok(())
    }
}

/// What a test gets that brings no [`FakeRevealer`]: showing a file fails
/// the test, instead of opening a window of the file manager on the
/// computer of whoever runs the tests.
struct NoRevealer;

impl flatcraft::ui::files::Revealer for NoRevealer {
    fn reveal(&mut self, file: &std::path::Path) -> Result<(), String> {
        panic!(
            "this test shows {} in the file manager, give it a FakeRevealer",
            file.display()
        );
    }
}

/// What the window asked of the platform over all frames: the output
/// commands (open a URL, copy text) and the viewport commands (close). A
/// harness keeps only the last frame's output, and a frame that a worker
/// asks for in between would wipe a command the click sent. Every harness
/// of [`harness_sized`] records from its first frame. A test never reads the
/// log as a whole (an earlier command would let a check pass that the action
/// under test did not earn); it reads what one action produced, with
/// [`capture`].
#[derive(Clone, Default)]
struct OutputLog(Arc<Mutex<Captured>>);

impl OutputLog {
    /// The log of `ctx`; the first call starts recording.
    fn of(ctx: &egui::Context) -> Self {
        let id = egui::Id::NULL;
        if let Some(log) = ctx.data(|d| d.get_temp::<Self>(id)) {
            return log;
        }
        let log = Self::default();
        ctx.add_plugin(OutputPlugin(log.clone()));
        ctx.data_mut(|d| d.insert_temp(id, log.clone()));
        log
    }

    fn mark(&self) -> (usize, usize) {
        let g = self.0.lock().unwrap();
        (g.commands.len(), g.viewport.len())
    }

    fn since(&self, (c, v): (usize, usize)) -> Captured {
        let g = self.0.lock().unwrap();
        Captured {
            commands: g.commands[c..].to_vec(),
            viewport: g.viewport[v..].to_vec(),
        }
    }
}

/// The output commands and viewport commands that one [`capture`] saw.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Captured {
    pub commands: Vec<egui::OutputCommand>,
    pub viewport: Vec<egui::ViewportCommand>,
}

impl Captured {
    /// The URLs the window asked to open.
    pub fn urls(&self) -> Vec<String> {
        self.commands
            .iter()
            .filter_map(|c| match c {
                egui::OutputCommand::OpenUrl(u) => Some(u.url.clone()),
                _ => None,
            })
            .collect()
    }

    /// The text the window last put on the clipboard.
    pub fn copied(&self) -> Option<String> {
        self.commands.iter().rev().find_map(|c| match c {
            egui::OutputCommand::CopyText(t) => Some(t.clone()),
            _ => None,
        })
    }

    /// Whether the window asked its viewport to close.
    pub fn closes(&self) -> bool {
        self.viewport.contains(&egui::ViewportCommand::Close)
    }

    /// Whether nothing at all was asked.
    pub fn is_empty(&self) -> bool {
        self.commands.is_empty() && self.viewport.is_empty()
    }
}

/// Runs `action` and returns only the commands the window sent while it
/// ran, over every frame the action ran (and no earlier one). The action
/// includes the waits that follow the click, so an extra frame under load
/// cannot wipe the command.
pub fn capture(h: &mut AppHarness, action: impl FnOnce(&mut AppHarness)) -> Captured {
    let log = OutputLog::of(&h.ctx);
    let mark = log.mark();
    action(h);
    log.since(mark)
}

struct OutputPlugin(OutputLog);

impl egui::plugin::Plugin for OutputPlugin {
    fn debug_name(&self) -> &'static str {
        "OutputLog"
    }

    fn output_hook(&mut self, _ctx: &egui::Context, output: &mut egui::FullOutput) {
        let mut g = (self.0).0.lock().unwrap();
        g.commands
            .extend(output.platform_output.commands.iter().cloned());
        for v in output.viewport_output.values() {
            g.viewport.extend(v.commands.iter().cloned());
        }
    }
}

/// The text a field shows (its accessible value).
pub fn field_text(h: &AppHarness, label: &str) -> String {
    use egui_kittest::kittest::{NodeT as _, Queryable as _};
    h.get_by_label(label)
        .accesskit_node()
        .value()
        .unwrap_or_default()
}

/// Two clicks at `at` in a fixed number of frames: each press and
/// release takes one frame (`Harness::step`), never a wait for workers in
/// between. A test frame lasts a quarter second of egui time, and a wait
/// steps as many frames as a busy worker needs, so the second click would
/// come late on a slow machine. Set `max_double_click_delay` (about 2 s)
/// and let the last click age out first.
pub fn double_click_at(h: &mut AppHarness, at: egui::Pos2) {
    for _ in 0..2 {
        h.drag_at(at);
        h.step();
        h.drop_at(at);
        h.step();
    }
}

/// A click at `at`: the press and the release take one frame each, then
/// the window settles and the workers that land in it end. egui counts a
/// press longer than `max_click_duration` (0.8 s, about three test frames)
/// as no click, so no wait for workers may come between the two.
pub fn click_at(h: &mut AppHarness, at: egui::Pos2) {
    h.drag_at(at);
    h.step();
    h.drop_at(at);
    h.step();
    wait_until(h, landing);
}

/// Checks the click rules of the number field `label` (see
/// `ui::calc`): a single click places the cursor, a double-click and Tab
/// (here Tab out and Shift-Tab back) select the whole value, so typing
/// replaces it. Each step ends with Esc, so nothing changes.
pub fn check_click_rules(h: &mut AppHarness, label: &str) {
    use egui_kittest::kittest::Queryable as _;
    let shown = field_text(h, label);
    let esc = |h: &mut AppHarness| {
        h.key_press(egui::Key::Escape);
        wait_until(h, landing);
        wait_until(h, landing);
    };
    // A single click past the end: the digit is added.
    let r = h.get_by_label(label).rect();
    let end = egui::pos2(r.right() - 2.0, r.center().y);
    h.hover_at(end);
    wait_until(h, landing);
    click_at(h, end);
    h.event(egui::Event::Text("5".into()));
    wait_until(h, landing);
    assert_eq!(
        field_text(h, label),
        format!("{shown}5"),
        "{label}: single click"
    );
    esc(h);
    assert_eq!(field_text(h, label), shown, "{label}: Esc");
    // A double-click on the first digit: all of it is replaced.
    let r = h.get_by_label(label).rect();
    let start = egui::pos2(r.left() + 6.0, r.center().y);
    h.hover_at(start);
    h.ctx
        .options_mut(|o| o.input_options.max_double_click_delay = 2.0);
    for _ in 0..8 {
        h.step();
    }
    double_click_at(h, start);
    wait_until(h, landing);
    h.event(egui::Event::Text("7".into()));
    wait_until(h, landing);
    assert_eq!(field_text(h, label), "7", "{label}: double-click");
    esc(h);
    h.ctx
        .options_mut(|o| o.input_options.max_double_click_delay = 0.3);
    for _ in 0..8 {
        h.step();
    }
    // Tab out and Shift-Tab back in: all of it is replaced.
    h.get_by_label(label).click();
    wait_until(h, landing);
    h.key_press(egui::Key::Tab);
    wait_until(h, landing);
    h.key_press_modifiers(egui::Modifiers::SHIFT, egui::Key::Tab);
    wait_until(h, landing);
    h.event(egui::Event::Text("7".into()));
    wait_until(h, landing);
    assert_eq!(field_text(h, label), "7", "{label}: Tab");
    esc(h);
    assert_eq!(field_text(h, label), shown, "{label}: Esc");
}

/// Settling that also waits for the Cut plan worker.
pub trait RunPlan {
    /// Runs frames until the Cut plan of the current input landed and the
    /// window settled, by the clock (see [`wait_until`]).
    fn run_plan(&mut self);
}

impl RunPlan for AppHarness {
    fn run_plan(&mut self) {
        wait_until(self, landing);
    }
}

/// Switches snapping on in the window (the test session starts with it
/// off).
pub fn snapping_on(h: &mut AppHarness) {
    app_mut(h).ui.prepare.snapping.on = true;
    h.run_plan();
}

/// The dialog with the title `title`.
pub fn dialog<'a>(h: &'a AppHarness, title: &'a str) -> egui_kittest::Node<'a> {
    use egui_kittest::kittest::Queryable as _;
    h.query_all_by_role(egui::accesskit::Role::Dialog)
        .find(|d| d.query_all_by_label(title).next().is_some())
        .unwrap_or_else(|| panic!("no dialog {title}"))
}

/// The button `name` of the dialog with the title `title`: the screen
/// behind it may have a button of that name too.
pub fn dialog_button<'a>(
    h: &'a AppHarness,
    title: &'a str,
    name: &'a str,
) -> egui_kittest::Node<'a> {
    use egui_kittest::kittest::{NodeT as _, Queryable as _};
    dialog(h, title)
        .query_all_by_role(egui::accesskit::Role::Button)
        .find(|n| n.accesskit_node().label().as_deref() == Some(name))
        .unwrap_or_else(|| panic!("no button {name} in {title}"))
}

/// Puts the blade `id` into `m`, as the only tool of its list.
pub fn blade_in(m: &mut flatcraft_engine::machines::Machine, id: &str) {
    m.tools = vec![flatcraft_engine::machine_tools::MachineTool {
        id: id.into(),
        kind: "blade".into(),
        name: id.into(),
        new_blade_at: m.new_blade_mark().map(str::to_string),
        ..Default::default()
    }];
    m.blade = Some(id.into());
}

/// Two squares, one in the other, and one beside them.
pub const SQUARES: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="200mm" height="200mm" viewBox="0 0 200 200"><rect x="10" y="10" width="40" height="40"/><rect x="20" y="20" width="10" height="10"/><rect x="80" y="10" width="20" height="20"/></svg>"#;

/// A Jinka the active design goes to, with a second blade of `offset_mm` in
/// it: the machine and that blade.
pub fn jinka_with_blade(
    s: &SharedSession,
    offset_mm: f64,
) -> (flatcraft_engine::machines::MachineId, String) {
    const JINKA: &str = "jinka-xl-pro-1351";
    let machine = held::add_machine(s, JINKA, "Jinka", None);
    held::run(s, "job.set_plotter", json!({ "id": JINKA }));
    let mut s = s.lock().unwrap();
    let new = flatcraft_engine::machine_tools::NewTool::Blade {
        numbered_cap: false,
        angle_deg: 45.0,
        offset_mm,
        name: "Wide".into(),
    };
    let blade = s.add_tool(&machine, new, None).unwrap();
    s.put_tool_in(&machine, &blade).unwrap();
    (machine, blade)
}

/// How many texts on the screen hold the short part of `text` and, after it,
/// its rest. A state may stand between the two.
pub fn cards_saying(h: &AppHarness, text: &str) -> usize {
    use egui_kittest::kittest::{NodeT as _, Queryable as _};
    let (short, rest) = flatcraft::ui::groups::parts(text);
    let short = flatcraft::ui::groups::full(short);
    let short = short.as_str();
    // As the card draws it.
    let rest = rest.map(|r| r.replace('\u{2028}', "\n"));
    let says = |t: &str| {
        t.split_once(short)
            .is_some_and(|(_, after)| rest.as_ref().is_none_or(|r| after.contains(r)))
    };
    h.query_all_by_label_contains(short)
        .filter(|n| {
            let n = n.accesskit_node();
            n.label().or(n.value()).is_some_and(|t| says(&t))
        })
        .count()
}
