//! "Make it again": the recipes (jobs kept in the journal to cut again)
//! on Home, between New and Recovered, and the button of a recipe in the
//! Journal's detail area.
//!
//! The recipes are read with [`cutlog::read_all`] on a thread of its own,
//! never on the UI thread: when Home first shows and again whenever the
//! session's cut log changes ([`Recipes::poll`]). The same thread looks
//! once per read whether each recipe's file is still there and loads the
//! pictures of the rows Home shows.
//!
//! "Make it again" opens the recipe's file (or goes to its tab when it is
//! open), then puts the job's settings on it as one `steps.apply` (one
//! undo step), as "Use these settings" does
//! ([`flatcraft_engine::journal::use_plan`]); [`PutBack`] says where the
//! two differ. A recipe whose file is gone shows "Use these settings" on
//! Home, dimmed: there is no file to open.

use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};

use egui::{Rect, RichText, Sense, Ui, Vec2};
use egui::{Role, WidgetInfo};
use flatcraft_engine::cutlog::{self, CutEntry, CutLog, Target};
use flatcraft_engine::journal;
use flatcraft_engine::session::{DocState, Session};
use flatcraft_engine::unlocked::Landed;

use super::groups;
use super::home::{self, Thumb};
use super::journal as jn;
use super::metrics;
use super::theme::Tokens;
use super::toasts::{Toast, ToastAction, UNDO_SETTINGS_CARD};
use super::{Action, FlatCraftApp, Workspace, lock};

// ---------------------------------------------------------------- texts

/// The heading of the section on Home, and its card.
pub const HEADING: &str = "Make it again";
pub const HEADING_CARD: &str = "Your recipes: jobs you kept in the journal to cut again. One click opens the file and puts the job's settings back.";
/// The button of a recipe, on Home and in the Journal, and its card.
pub const MAKE_AGAIN: &str = "Make it again";
pub const MAKE_AGAIN_CARD: &str = "Opens the file of this job and puts its settings back on it, as one change you can undo. Check the mat, then send.\nThese are its material and passes, and speed and force where FlatCraft sent them.";
/// The card of the link to the Journal with only the recipes.
pub const ALL_RECIPES_CARD: &str = "Goes to the Journal and shows only your recipes.";

/// How many recipes Home shows.
pub const SHOWN_RECIPES: usize = 4;

/// Why "Use these settings" of a recipe without its file is dimmed on
/// Home.
pub const NO_FILE_WHY: &str = "There is no file to open. Open a design first, then pick this recipe in the Journal and press Use on the open design.";

/// The notice after "Make it again".
pub fn made_again(name: &str) -> String {
    format!("Ready to make {name} again. Check the mat, then send.")
}

/// The link to the Journal with only the recipes: "All recipes (7)".
pub fn all_recipes(n: usize) -> String {
    format!("All recipes ({n})")
}

/// The name of the recipe `e` (its document's when it has none).
pub fn name(e: &CutEntry) -> &str {
    e.recipe.as_deref().unwrap_or(&e.document)
}

/// The second line of a recipe row: "Fox - 10 Dec 2026", the day the job
/// was sent in the local time zone; the day alone when the recipe is named
/// like its design.
pub fn row_line(e: &CutEntry) -> String {
    row_line_in(e, &jiff::tz::TimeZone::system())
}

/// [`row_line`] in the time zone `tz`; a date that is not a time shows as
/// it is.
pub fn row_line_in(e: &CutEntry, tz: &jiff::tz::TimeZone) -> String {
    let day = e.date.parse::<jiff::Timestamp>().map_or_else(
        |_| e.date.clone(),
        |ts| tz.to_datetime(ts).strftime("%-d %b %Y").to_string(),
    );
    if e.recipe.as_deref() == Some(e.document.as_str()) {
        return day;
    }
    format!("{} - {day}", e.document)
}

// ---------------------------------------------------------------- what follows

/// What follows once a job's settings are back on a design.
#[derive(Debug, Clone, PartialEq)]
pub struct PutBack {
    /// The workspace that shows the design then.
    pub to: Workspace,
    /// The notice.
    pub said: String,
    /// The notice when the design had these settings already; `None`: the
    /// same as `said`. [`jn::NOTHING_CHANGED`] stands in for it when
    /// something was left out.
    pub same: Option<String>,
    /// The notice has an Undo, when something changed.
    pub undo: bool,
}

impl PutBack {
    /// "Make it again" of the recipe `name`: to Layout, to check the mat.
    pub fn recipe(name: &str) -> Self {
        Self {
            to: Workspace::Layout,
            said: made_again(name),
            same: None,
            undo: false,
        }
    }

    /// "Use these settings" of the job `job`: to Prepare, where they show
    /// and are sent.
    pub fn settings(job: &str) -> Self {
        Self {
            to: Workspace::Prepare,
            said: jn::used(job),
            same: Some(jn::same(job)),
            undo: true,
        }
    }
}

// ---------------------------------------------------------------- reading

/// What reads the journal: [`cutlog::read_all`], or a test's stand-in.
pub type Reader = Arc<dyn Fn(&Path) -> CutLog + Send + Sync>;

/// One read: the recipes, newest job first, and for each whether its file
/// is there and its picture (only for the rows Home can show).
struct Read {
    list: Vec<CutEntry>,
    there: Vec<bool>,
    thumbs: Vec<Option<egui::TextureHandle>>,
}

/// The recipes, newest job first, read with [`cutlog::read_all`] on a
/// thread of its own, again when `Session::cut_log()` gives a new `Arc`.
/// The UI thread never reads.
pub struct Recipes {
    reader: Reader,
    /// The session's cut log the last read was started for.
    read_for: Option<Arc<CutLog>>,
    /// The read under way, the latest one.
    pending: Option<mpsc::Receiver<Read>>,
    /// The last read that came in.
    read: Option<Read>,
    /// The last read failed (the reader panicked or no thread started):
    /// no read is tried again until the cut log changes.
    failed: bool,
}

impl Default for Recipes {
    fn default() -> Self {
        Recipes {
            reader: Arc::new(cutlog::read_all),
            read_for: None,
            pending: None,
            read: None,
            failed: false,
        }
    }
}

impl std::fmt::Debug for Recipes {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Recipes")
            .field("recipes", &self.list().len())
            .field("loading", &self.loading())
            .field("failed", &self.failed)
            .finish_non_exhaustive()
    }
}

/// Whether the entry `e` shows in a list with the Developer switch
/// `developer`: test machine jobs only with it on, as in the Journal.
fn listed(e: &CutEntry, developer: bool) -> bool {
    developer || e.target != Target::Test
}

impl Recipes {
    /// Starts a read when the session's cut log is a new one, and takes a
    /// read that came in. `config_dir` is where the journal is.
    pub fn poll(&mut self, ctx: &egui::Context, config_dir: &Path, log: &Arc<CutLog>) {
        if !self.read_for.as_ref().is_some_and(|l| Arc::ptr_eq(l, log)) {
            self.read_for = Some(Arc::clone(log));
            self.start_read(ctx, config_dir.to_path_buf());
        }
        self.take_read();
    }

    /// The recipes as last read, newest job first.
    pub fn list(&self) -> &[CutEntry] {
        self.read.as_ref().map_or(&[], |r| &r.list)
    }

    /// A read is under way.
    pub fn loading(&self) -> bool {
        self.pending.is_some()
    }

    /// Reads with `f` in place of [`cutlog::read_all`] (tests).
    #[doc(hidden)]
    pub fn with_reader(mut self, f: Arc<dyn Fn(&Path) -> CutLog + Send + Sync>) -> Self {
        self.reader = f;
        self.read_for = None;
        self
    }

    /// Whether the file of the recipe at `i` was there at the last read.
    fn there(&self, i: usize) -> bool {
        self.read
            .as_ref()
            .and_then(|r| r.there.get(i).copied())
            .unwrap_or(false)
    }

    /// The picture of the recipe at `i`, if it has one.
    fn thumb(&self, i: usize) -> Option<egui::TextureHandle> {
        self.read.as_ref()?.thumbs.get(i).cloned().flatten()
    }

    /// Starts a read in `config_dir` on a thread of its own. It replaces
    /// the read under way.
    fn start_read(&mut self, ctx: &egui::Context, config_dir: PathBuf) {
        let (tx, rx) = mpsc::channel();
        let reader = Arc::clone(&self.reader);
        let ctx = ctx.clone();
        let started = std::thread::Builder::new()
            .name("flatcraft-recipes-read".into())
            .spawn(move || {
                let read = read_recipes(&ctx, &config_dir, &reader);
                // Gone when a newer read started.
                if tx.send(read).is_ok() {
                    ctx.request_repaint();
                }
            });
        self.failed = started.is_err();
        self.pending = started.is_ok().then_some(rx);
    }

    /// Takes the result of the read under way, when it is in.
    fn take_read(&mut self) {
        let Some(rx) = &self.pending else { return };
        match rx.try_recv() {
            Ok(read) => {
                self.read = Some(read);
                self.pending = None;
            }
            Err(mpsc::TryRecvError::Empty) => {}
            // The reader panicked: keep what was read before, and do not
            // try again until the cut log changes.
            Err(mpsc::TryRecvError::Disconnected) => {
                self.pending = None;
                self.failed = true;
            }
        }
    }
}

/// On the reader's thread: the recipes of the journal in `config_dir`,
/// newest job first, whether each file is there, and the pictures of the
/// rows Home can show (the first [`SHOWN_RECIPES`] with the Developer
/// switch on and with it off).
fn read_recipes(ctx: &egui::Context, config_dir: &Path, reader: &Reader) -> Read {
    let log = reader(config_dir);
    let filter = journal::Filter {
        developer: true,
        recipes_only: true,
        ..journal::Filter::default()
    };
    let list: Vec<CutEntry> = journal::select(
        &log.entries,
        &filter,
        journal::Sort::default(),
        jiff::Timestamp::now(),
        &jiff::tz::TimeZone::UTC,
    )
    .into_iter()
    .map(|i| log.entries[i].clone())
    .collect();
    let there = list
        .iter()
        .map(|e| e.path.as_ref().is_some_and(|p| p.exists()))
        .collect();
    let mut plain = 0;
    let thumbs = list
        .iter()
        .enumerate()
        .map(|(i, e)| {
            let shows = i < SHOWN_RECIPES || (listed(e, false) && plain < SHOWN_RECIPES);
            if listed(e, false) {
                plain += 1;
            }
            if !shows {
                return None;
            }
            let bytes = super::jobs::read_picture(&cutlog::thumbnail_path(config_dir, e)?)?;
            super::jobs::decode_thumbnail(ctx, &bytes, format!("flatcraft-recipe-{}", e.id))
        })
        .collect();
    Read {
        list,
        there,
        thumbs,
    }
}

// ---------------------------------------------------------------- Home

/// The "Make it again" section of Home: only when there are recipes, so
/// Home with none looks as before. Up to [`SHOWN_RECIPES`] rows, newest
/// first, then a link to the Journal with only the recipes when there are
/// more.
pub fn section(ui: &mut Ui, app: &mut FlatCraftApp, t: &Tokens, actions: &mut Vec<Action>) {
    let (log, config_dir, developer) = {
        let s = lock(&app.session);
        (s.cut_log(), s.config_dir.clone(), s.prefs.developer)
    };
    app.ui.recipes.poll(ui.ctx(), &config_dir, &log);
    let shown: Vec<usize> = (0..app.ui.recipes.list().len())
        .filter(|&i| listed(&app.ui.recipes.list()[i], developer))
        .collect();
    if shown.is_empty() {
        return;
    }
    let resp = home::heading(ui, t, HEADING);
    groups::card(&resp, HEADING, HEADING_CARD, None, false);
    let width = ui.available_width();
    egui::Frame::new()
        .fill(t.panel)
        .stroke(egui::Stroke::new(metrics::HAIRLINE, t.border))
        .corner_radius(t.ribbon_radius)
        .show(ui, |ui| {
            ui.set_width(width - 2.0 * metrics::HAIRLINE);
            ui.spacing_mut().item_spacing.y = 0.0;
            for (row, &i) in shown.iter().take(SHOWN_RECIPES).enumerate() {
                if row > 0 {
                    let y = ui.cursor().top();
                    let x = ui.max_rect().x_range();
                    ui.painter()
                        .hline(x, y, egui::Stroke::new(metrics::HAIRLINE, t.border));
                }
                let recipes = &app.ui.recipes;
                let e = &recipes.list()[i];
                // An open tab needs no file.
                let open = |p: &PathBuf| app.open_doc_of(p).is_some();
                let there = recipes.there(i) || e.path.as_ref().is_some_and(open);
                let thumb = recipes.thumb(i);
                let held = if there { app.make_again_held(e) } else { None };
                ui.push_id(("flatcraft-recipe", &e.id), |ui| {
                    recipe_row(ui, t, e, (there, held), thumb, actions);
                });
            }
        });
    if shown.len() > SHOWN_RECIPES {
        ui.add_space(metrics::SPACE_8);
        let label = all_recipes(shown.len());
        let r = ui.add(egui::Button::new(RichText::new(&label).color(t.layout_ink)).frame(false));
        groups::card(&r, &label, ALL_RECIPES_CARD, None, false);
        if r.clicked() {
            actions.push(Action::ShowRecipes);
        }
    }
    ui.add_space(metrics::SPACE_24);
}

/// The line of a recipe that was never saved.
pub const NEVER_SAVED: &str = "This cut was never saved, so FlatCraft has no file of it.";

/// One recipe row: the picture, the recipe name, "{document} - {day}"
/// under it, and Make it again. A recipe whose file is gone (or that had
/// none) says so in place of the second line and shows Use these settings,
/// dimmed: there is no file to open.
fn recipe_row(
    ui: &mut Ui,
    t: &Tokens,
    e: &CutEntry,
    (there, held): (bool, Option<&str>),
    thumb: Option<egui::TextureHandle>,
    actions: &mut Vec<Action>,
) {
    let name = name(e);
    let (rect, resp) = ui.allocate_exact_size(
        Vec2::new(ui.available_width(), home::ROW_HEIGHT),
        Sense::hover(),
    );
    resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, name));
    let painter = ui.painter().clone();
    let tile = Rect::from_min_size(
        egui::pos2(
            rect.left() + metrics::SPACE_12,
            rect.center().y - home::THUMB_BOX / 2.0,
        ),
        Vec2::splat(home::THUMB_BOX),
    );
    home::picture(ui, &painter, t, tile, thumb.map(Thumb::Ready), !there);

    let label = if there { MAKE_AGAIN } else { jn::USE };
    let padding = ui.spacing().button_padding.x;
    let text_w = painter
        .layout_no_wrap(
            label.to_string(),
            egui::TextStyle::Button.resolve(ui.style()),
            t.text,
        )
        .size()
        .x;
    let button = Vec2::new(
        (text_w + 2.0 * padding).max(metrics::BUTTON_MIN_W),
        metrics::CONTROL,
    );
    let at = Rect::from_min_size(
        egui::pos2(
            rect.right() - metrics::SPACE_12 - button.x,
            rect.center().y - button.y / 2.0,
        ),
        button,
    );

    let x = tile.right() + metrics::SPACE_12;
    let room = (at.left() - metrics::SPACE_12 - x).max(metrics::BUTTON_MIN_W);
    let name_g = painter.layout_job(home::trunc(name, metrics::heading(), t.text, room));
    let (line, ink) = match (&e.path, there) {
        (_, true) => (row_line(e), t.text_dim),
        (Some(_), false) => (jn::GONE.to_string(), t.warn_text),
        (None, false) => (NEVER_SAVED.to_string(), t.warn_text),
    };
    let line_g = painter.layout_job(home::trunc(&line, metrics::secondary(), ink, room));
    let gap = metrics::SPACE_2;
    let top = rect.center().y - (name_g.size().y + gap + line_g.size().y) / 2.0;
    painter.galley(egui::pos2(x, top), name_g.clone(), t.text);
    painter.galley(egui::pos2(x, top + name_g.size().y + gap), line_g, ink);

    if there {
        // Dimmed while a job of the file's open document waits or runs.
        let b = ui
            .add_enabled_ui(held.is_none(), |ui| {
                ui.place(at, egui::Button::new(MAKE_AGAIN))
            })
            .inner;
        groups::card(&b, MAKE_AGAIN, MAKE_AGAIN_CARD, held, false);
        if b.clicked() {
            actions.push(Action::MakeAgain(Box::new(e.clone())));
        }
    } else {
        let b = ui
            .add_enabled_ui(false, |ui| ui.place(at, egui::Button::new(jn::USE)))
            .inner;
        groups::card(&b, jn::USE, jn::USE_CARD, Some(NO_FILE_WHY), false);
    }

    let mut card = jn::recipe_line(name, &jn::detail::design_name(e));
    match (&e.path, there) {
        (Some(p), true) => card = format!("{card}\n{}", p.display()),
        (Some(p), false) => card = format!("{card}\n{} {}", jn::GONE, p.display()),
        (None, _) => card = format!("{card}\n{NEVER_SAVED}"),
    }
    groups::card(&resp, name, &groups::kept(&card), None, false);
}

// ---------------------------------------------------------------- app

/// The open document of the file `path`; of several tabs of it the active
/// one, else the first. It asks no disk.
pub(super) fn doc_of_file<'a>(s: &'a Session, path: &Path) -> Option<&'a DocState> {
    let absolute = |p: &Path| std::path::absolute(p).unwrap_or_else(|_| p.into());
    let wanted = absolute(path);
    std::iter::once(s.doc())
        .chain(&s.docs)
        .find(|d| d.path.as_deref().is_some_and(|p| absolute(p) == wanted))
}

impl FlatCraftApp {
    /// "All recipes (n)": the Journal, with only the recipes listed.
    pub(crate) fn open_recipes(&mut self) {
        self.ui.journal.only_recipes();
        self.show_journal();
    }

    /// The open document of the file `path`, if any, and whether it is
    /// the active one. Of several tabs of the file the active one counts,
    /// else the first. It asks no disk: a tab that has the file under
    /// another name is found when the work runs
    /// ([`super::long::Work::Design`]).
    pub(crate) fn open_doc_of(&self, path: &std::path::Path) -> Option<(u64, bool)> {
        let s = lock(&self.session);
        let active = s.doc().id();
        doc_of_file(&s, path).map(|d| (d.id(), d.id() == active))
    }

    /// Why Make it again of `e` is dimmed now: its file is open and a job
    /// of that document waits or runs, with the Plan panel's reason
    /// ([`FlatCraftApp::doc_job_holds_now`]). Never call it while holding
    /// the session lock.
    pub(crate) fn make_again_held(&self, e: &CutEntry) -> Option<&'static str> {
        let (doc_id, _) = self.open_doc_of(e.path.as_deref()?)?;
        self.doc_job_holds_now(doc_id)
    }

    /// Puts the settings of the job `e` on its own design ("Make it again",
    /// "Use these settings"): its file's tab becomes the active one, in
    /// Layout as after an open, and the settings go on it at once; a file
    /// that is not open opens first (off the session lock), and the
    /// settings follow ([`super::long::Then::MakeAgain`],
    /// [`Self::design_landed`]). The same click again while it opens changes
    /// nothing; of several jobs, of one design or of two, the last click
    /// counts. `after` says what the
    /// person sees then.
    pub(crate) fn make_again(&mut self, e: CutEntry, after: PutBack) {
        let Some(path) = e.path.clone() else {
            self.toast(Toast::warning(NEVER_SAVED));
            return;
        };
        if self.long.ends_with(&e.id, &after) {
            return;
        }
        // Behind the ones that still wait, for whatever design: the last
        // click decides what is on it, and which one is in front.
        if !self.long.puts_back()
            && let Some((doc_id, _)) = self.open_doc_of(&path)
        {
            self.put_back_on_tab(doc_id, &e, after);
            return;
        }
        self.run_long(super::long::LongJob {
            work: super::long::Work::Design {
                path: path.clone(),
                landed: super::long::Landing::default(),
            },
            then: super::long::Then::MakeAgain {
                path,
                entry: Box::new(e),
                after,
            },
        });
    }

    /// Brings the open document `doc_id` to the front, in Layout as after
    /// an open, and puts the settings of the job `e` on it.
    fn put_back_on_tab(&mut self, doc_id: u64, e: &CutEntry, after: PutBack) {
        // The click may come from a frame drawn before a job of the file's
        // document waited.
        if let Some(why) = self.doc_job_holds_now(doc_id) {
            self.toast(Toast::warning(why));
            return;
        }
        if lock(&self.session).doc().id() != doc_id {
            super::inside::leave(&mut self.ui.prepare);
            let switch = serde_json::json!({ "doc_id": doc_id });
            if self.execute("document.switch", switch).is_none() {
                return;
            }
        }
        self.ui.workspace = Workspace::Layout;
        self.put_back_here(doc_id, e, after);
    }

    /// The design of the job `e` is there: `landed` in a tab that was open
    /// by then, or just opened (`v`, the reply of `project.open`) with the
    /// usual follow-up of an open. Then the settings go on that document
    /// and no other, while it is the active one.
    pub(crate) fn design_landed(
        &mut self,
        path: &Path,
        e: &CutEntry,
        after: PutBack,
        landed: Option<Landed>,
        v: &serde_json::Value,
    ) {
        match landed {
            Some(Landed::Tab(doc_id)) => self.put_back_on_tab(doc_id, e, after),
            Some(Landed::Opened(doc_id)) => {
                self.opened(path, v);
                self.put_back_here(doc_id, e, after);
            }
            // The work did not say which document it is.
            None => self.toast(Toast::warning(flatcraft_engine::unlocked::NOT_ACTIVE)),
        }
    }

    /// Puts the settings of the job `e` on the document `doc_id`, only
    /// while it is the active one: the settings never go on a design the
    /// person did not mean. Then goes where `after` says, with its notice,
    /// what was left out, and that the file may differ when the job was
    /// sent with unsaved changes. The notice's Undo takes back this change
    /// and shows only when there was one. False when nothing was put back:
    /// a warning says why, and the workspace stays. For a job that was run
    /// again it adds where the settings of all steps are
    /// ([`jn::MAYBE_ONE_STEP`]).
    pub(crate) fn put_back_here(&mut self, doc_id: u64, e: &CutEntry, after: PutBack) -> bool {
        // The click may come from a frame drawn before a job of the design
        // waited, and a file may take long to open.
        if let Some(why) = self.doc_job_holds_now(doc_id) {
            self.toast(Toast::warning(why));
            return false;
        }
        let (detail, undo) = match self.apply_entry(doc_id, e) {
            jn::Applied::Done { detail, undo } => (detail, undo),
            jn::Applied::Refused(why) => {
                // Another document in front has nothing to do with the
                // steps of this job.
                let steps = e.again_of.is_some() && why != flatcraft_engine::unlocked::NOT_ACTIVE;
                let mut toast = Toast::warning(why);
                if steps {
                    toast = toast.with_detail(jn::MAYBE_ONE_STEP);
                }
                self.toast(toast);
                return false;
            }
            jn::Applied::Failed => return false,
        };
        self.ui.workspace = after.to;
        let said = match after.same {
            // Not all of them are there: the detail names the others.
            Some(_) if undo.is_none() && detail.is_some() => jn::NOTHING_CHANGED.into(),
            Some(same) if undo.is_none() => same,
            _ => after.said,
        };
        let mut lines: Vec<String> = detail.into_iter().collect();
        if e.unsaved_changes {
            lines.push(jn::UNSAVED_CHANGES.to_string());
        }
        let mut toast = Toast::info(said);
        if !lines.is_empty() {
            toast = toast.with_detail(lines.join("\n"));
        }
        if let (true, Some((doc_id, revision))) = (after.undo, undo) {
            toast = toast.with_action(ToastAction::Undo {
                doc_id,
                revision,
                card: UNDO_SETTINGS_CARD,
            });
        }
        self.toast(toast);
        true
    }
}
