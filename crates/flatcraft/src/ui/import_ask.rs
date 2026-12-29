//! What has to be asked before files are imported: "Which pages do you
//! want?" for PDF and Illustrator files with several pages. One window asks
//! for all files of one import, and the answer is one import and one undo
//! step, whatever else came with them.
//!
//! The files are looked at on a thread of its own ([`worker`]). Small files
//! are done within the frame that asked, so an import without a question
//! goes on as if nobody had looked.

pub mod list;
pub mod pages;
pub mod said;
mod window;
pub mod worker;

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{RecvTimeoutError, TryRecvError};
use std::time::Instant;

use flatcraft_engine::import_look::{Entry, Look, Looked, Sheet, Usable};
use flatcraft_engine::placement;
use serde_json::{Value, json};

use self::pages::{Page, Pic, Why, parse_pages, write_pages};
use self::worker::{Drawn, Hook, Paper, Said, Want, Worker};
use super::theme::Tokens;
use super::{Action, FlatCraftApp, Toast, display_name, lock, long};

/// How long the files are looked at before a dialog says so, seconds.
const QUIET_S: f64 = 0.4;
/// Pictures further away than this many times the list's height are dropped.
const KEEP_VIEWS: f32 = 2.0;
/// The room between two objects side by side, mm.
const SPACING_MM: f64 = flatcraft_core::auto_arrange::DEFAULT_SPACING_MM;

/// Where the files of an import go.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    /// Into this document (the Import dialog of its tab).
    Doc(u64),
    /// Into this document, the active one as the files were dropped or
    /// pasted, and then Layout.
    Dropped(u64),
    /// Into the project that opens before them.
    Opening,
    /// Into a new project, which begins with the import: Cancel leaves none
    /// behind (Home).
    NewProject,
}

/// The files of one import.
#[derive(Debug)]
pub struct Request {
    pub files: Vec<PathBuf>,
    pub target: Target,
    /// What else was dropped with them and comes after them: a project and
    /// the files behind it.
    pub rest: Vec<PathBuf>,
}

/// The import that is looked at or asked about, and those that wait for it.
#[derive(Default)]
pub struct ImportAsks {
    pub current: Option<ImportAsk>,
    next: VecDeque<Request>,
    /// Called on the thread before each look and picture (tests).
    pub hook: Option<Hook>,
}

impl std::fmt::Debug for ImportAsks {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ImportAsks")
            .field("current", &self.current)
            .field("next", &self.next)
            .finish_non_exhaustive()
    }
}

impl ImportAsks {
    /// True while files are looked at and no window asks yet.
    pub fn looking(&self) -> bool {
        self.current.as_ref().is_some_and(|a| !a.open) || !self.next.is_empty()
    }

    /// True while a dialog is up: the window, or the one that says the files
    /// are looked at.
    pub fn shows(&self) -> bool {
        self.current.as_ref().is_some_and(|a| a.open || a.slow)
    }
}

/// What a file turned out to be.
pub enum State {
    Looking,
    /// Nothing to ask.
    Plain,
    Pages(Vec<Page>),
    /// It cannot be imported: why.
    Failed(String),
}

pub struct AskFile {
    pub path: PathBuf,
    pub name: String,
    pub state: State,
    /// `None` while it is looked at.
    looked: Option<Looked>,
    /// It changed, so it is looked at again. The window shows it as it was.
    again: bool,
    /// Counts up when older pictures no longer count.
    round: u32,
    /// The text of its "Pages" field.
    pub field: String,
    /// What is wrong with it.
    pub error: Option<String>,
}

impl AskFile {
    fn new(path: PathBuf) -> Self {
        Self {
            name: display_name(&path),
            path,
            state: State::Looking,
            looked: None,
            again: false,
            round: 0,
            field: String::new(),
            error: None,
        }
    }

    pub fn pages(&self) -> &[Page] {
        match &self.state {
            State::Pages(pages) => pages,
            _ => &[],
        }
    }

    fn pages_mut(&mut self) -> &mut [Page] {
        match &mut self.state {
            State::Pages(pages) => pages,
            _ => &mut [],
        }
    }

    /// The numbers of the picked pages.
    pub fn picked(&self) -> Vec<usize> {
        let ticked = self.pages().iter().filter(|p| p.ticked);
        ticked.map(|p| p.number as usize).collect()
    }

    /// Writes the field from the ticks.
    fn write(&mut self) {
        self.field = write_pages(&self.picked());
        self.error = None;
    }

    /// Ticks what the field says; a wrong field leaves the ticks alone.
    fn read(&mut self) {
        match parse_pages(&self.field, self.pages().len()) {
            Ok(named) => {
                self.error = None;
                for page in self.pages_mut() {
                    let named = named.binary_search(&(page.number as usize)).is_ok();
                    page.ticked = named && page.why.is_none();
                }
            }
            Err(why) => self.error = Some(why),
        }
    }

    /// Something went wrong while it was looked at.
    fn broke(&mut self) {
        self.round += 1;
        self.again = false;
        self.state = State::Failed(BROKE_OFF.into());
        self.write();
    }

    /// Takes a look. After a second one the picks stay when the file has as
    /// many pages as before.
    fn take(&mut self, looked: Looked) {
        self.round += 1;
        let before: Option<Vec<bool>> =
            (self.again).then(|| self.pages().iter().map(|p| p.ticked).collect());
        self.again = false;
        self.state = match &looked.look {
            // A drawing without its unit: the import says what is missing.
            Look::Plain | Look::Size(_) => State::Plain,
            Look::Failed(why) => State::Failed(why.clone()),
            Look::Pages(looks) => {
                let mut pages: Vec<Page> = looks.iter().map(Page::new).collect();
                if let Some(before) = before.filter(|b| b.len() == pages.len()) {
                    for (page, ticked) in pages.iter_mut().zip(before) {
                        page.ticked = ticked && page.why.is_none();
                    }
                }
                State::Pages(pages)
            }
        };
        self.looked = Some(looked);
        self.write();
    }
}

/// Why a file cannot be picked when looking into it broke off.
const BROKE_OFF: &str = "Something went wrong while I looked into this file.";

/// Whether the file at `path` may have several pages.
fn needs_look(path: &Path) -> bool {
    use flatcraft_engine::commands::sources::{FileKind, file_kind};
    matches!(file_kind(path), Ok(FileKind::Pdf))
}

/// A page: the file it is in and its place there, from 0.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct At {
    pub file: usize,
    pub page: usize,
}

/// Where a range of pages begins.
struct Anchor {
    at: At,
    /// What the range does to its pages.
    on: bool,
    /// The ticks of all files as the range began: a range that gets shorter
    /// gives them back.
    before: Vec<Vec<bool>>,
}

/// An import whose files are looked at, or asked about.
pub struct ImportAsk {
    pub files: Vec<AskFile>,
    target: Target,
    rest: Vec<PathBuf>,
    usable: Option<Usable>,
    worker: Worker,
    /// The window asks; it stays until the person answers.
    pub open: bool,
    /// The files take long: a dialog says so.
    slow: bool,
    /// When it began, in egui's time.
    since: Option<f64>,
    /// What became of a file since the window opened.
    pub message: Option<String>,
    cursor: At,
    anchor: Option<Anchor>,
    view: window::View,
    /// What the pictures are drawn for.
    drawn_for: Option<(Paper, f32)>,
    /// Whether the picked pages fit side by side; `None` to find out again.
    fits: Option<bool>,
}

impl std::fmt::Debug for ImportAsk {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let paths: Vec<&Path> = self.files.iter().map(|f| f.path.as_path()).collect();
        f.debug_struct("ImportAsk")
            .field("files", &paths)
            .field("target", &self.target)
            .field("open", &self.open)
            .finish_non_exhaustive()
    }
}

impl ImportAsk {
    fn start(
        ctx: &egui::Context,
        request: Request,
        usable: Option<Usable>,
        hook: Option<Hook>,
    ) -> std::io::Result<Self> {
        let worker = Worker::start(ctx, usable, hook)?;
        let files: Vec<AskFile> = request.files.into_iter().map(AskFile::new).collect();
        // Those without pages too: the window has to notice when one goes.
        for (i, f) in files.iter().enumerate() {
            worker.look(i, f.path.clone());
        }
        Ok(Self {
            files,
            target: request.target,
            rest: request.rest,
            usable,
            worker,
            open: false,
            slow: false,
            since: None,
            message: None,
            cursor: At { file: 0, page: 0 },
            anchor: None,
            view: window::View::default(),
            drawn_for: None,
            fits: None,
        })
    }

    /// Whether a file is still looked at for the first time.
    fn waits(&self) -> bool {
        (self.files.iter()).any(|f| matches!(f.state, State::Looking))
    }

    /// Whether a project dropped with the files waits behind them.
    fn opens_project(&self) -> bool {
        self.rest.iter().any(|p| is_project(p))
    }

    fn asks(&self) -> bool {
        self.files.iter().any(|f| !f.pages().is_empty())
    }

    /// Takes what the thread has to say, and until `deadline` waits for the
    /// first look at every file.
    fn hear(&mut self, ctx: &egui::Context, deadline: Option<Instant>) {
        loop {
            let said = match deadline.filter(|_| self.waits()) {
                Some(deadline) => {
                    let left = deadline.saturating_duration_since(Instant::now());
                    self.worker.said.recv_timeout(left)
                }
                None => self.worker.said.try_recv().map_err(|e| match e {
                    TryRecvError::Empty => RecvTimeoutError::Timeout,
                    TryRecvError::Disconnected => RecvTimeoutError::Disconnected,
                }),
            };
            match said {
                Ok(said) => self.take(ctx, said),
                Err(RecvTimeoutError::Timeout) => return,
                Err(RecvTimeoutError::Disconnected) => {
                    self.lost();
                    return;
                }
            }
        }
    }

    /// The thread is gone, so nothing it was asked for comes any more.
    fn lost(&mut self) {
        for f in &mut self.files {
            if f.again || matches!(f.state, State::Looking) {
                f.broke();
            }
            for page in f.pages_mut() {
                if matches!(page.pic, Pic::Asked) {
                    page.pic = Pic::Broken;
                }
            }
        }
    }

    fn take(&mut self, ctx: &egui::Context, said: Said) {
        self.fits = None;
        match said {
            Said::Looked { file, looked } => {
                self.files[file].take(looked);
                self.anchor = None;
                self.cursor = self.near(self.cursor);
            }
            Said::Drawn {
                file,
                round,
                entry: Entry::Page(number),
                drawn,
            } => {
                let f = &mut self.files[file];
                if f.round != round {
                    return;
                }
                let name = format!("import-page-{file}-{number}");
                let Some(page) = f.pages_mut().iter_mut().find(|p| p.number == number) else {
                    return;
                };
                match drawn {
                    Drawn::Image { image, drawn } => {
                        let options = egui::TextureOptions::LINEAR;
                        page.pic = Pic::Ready(ctx.load_texture(name, image, options));
                        let width = page.size_mm.map_or(0.0, |s| s[0]);
                        page.drawn_mm = Some(drawn.map(|part| f64::from(part) * width));
                        return;
                    }
                    Drawn::Empty { only_pictures } => page.why = Some(Why::empty(only_pictures)),
                    Drawn::Failed(why) => page.why = Some(Why::failed(why)),
                }
                page.ticked = false;
                page.pic = Pic::None;
                // What the person is typing, or typed wrong, stays.
                if f.error.is_none() && self.view.typing != Some(file) {
                    f.write();
                }
            }
            Said::Broke { file, page: None } => {
                self.files[file].broke();
                self.anchor = None;
                self.cursor = self.near(self.cursor);
            }
            Said::Broke {
                file,
                page: Some((round, Entry::Page(number))),
            } => {
                let f = &mut self.files[file];
                let same = f.round == round;
                let mut pages = f.pages_mut().iter_mut();
                if let Some(page) = pages.find(|p| same && p.number == number) {
                    page.pic = Pic::Broken;
                }
            }
            // Only pages are asked for.
            Said::Drawn { .. } | Said::Broke { .. } => {}
        }
    }

    /// `at`, or the first page there is when it is gone.
    fn near(&self, at: At) -> At {
        let is = |at: At| (self.files.get(at.file)).is_some_and(|f| at.page < f.pages().len());
        let first = self.files.iter().position(|f| !f.pages().is_empty());
        match is(at) {
            true => at,
            false => At {
                file: first.unwrap_or(0),
                page: 0,
            },
        }
    }

    fn page_mut(&mut self, at: At) -> Option<&mut Page> {
        self.files.get_mut(at.file)?.pages_mut().get_mut(at.page)
    }

    fn ticks(&self) -> Vec<Vec<bool>> {
        let ticks = |f: &AskFile| f.pages().iter().map(|p| p.ticked).collect();
        self.files.iter().map(ticks).collect()
    }

    /// After the ticks changed from `before`: the note follows, and the
    /// fields of the files that changed. What is typed in another one stays.
    fn ticked(&mut self, before: &[Vec<bool>]) {
        self.fits = None;
        let now = self.ticks();
        for (f, (now, before)) in self.files.iter_mut().zip(now.iter().zip(before)) {
            if now != before {
                f.write();
            }
        }
    }

    /// Picks the page `at` or leaves it out. A range can begin there.
    fn toggle(&mut self, at: At) {
        self.cursor = at;
        let before = self.ticks();
        let Some(page) = self.page_mut(at).filter(|p| p.why.is_none()) else {
            return;
        };
        page.ticked = !page.ticked;
        let on = page.ticked;
        self.anchor = Some(Anchor {
            at,
            on,
            before: self.ticks(),
        });
        self.ticked(&before);
    }

    /// Does to all pages from where the range began to `to` what was done to
    /// its first page.
    fn range(&mut self, to: At) {
        let was = self.ticks();
        let anchor = self.anchor.take().unwrap_or_else(|| Anchor {
            at: self.cursor,
            on: true,
            before: self.ticks(),
        });
        let (first, last) = (anchor.at.min(to), anchor.at.max(to));
        for (file, before) in anchor.before.iter().enumerate() {
            for (i, page) in self.files[file].pages_mut().iter_mut().enumerate() {
                let at = At { file, page: i };
                let on = match (first..=last).contains(&at) {
                    true => anchor.on,
                    false => before.get(i) == Some(&true),
                };
                page.ticked = on && page.why.is_none();
            }
        }
        self.cursor = to;
        self.anchor = Some(anchor);
        self.ticked(&was);
    }

    /// Picks all pages of `file`, or of every file, or none.
    fn all(&mut self, file: Option<usize>, on: bool) {
        for (i, f) in self.files.iter_mut().enumerate() {
            if file.is_none_or(|file| file == i) {
                for page in f.pages_mut() {
                    page.ticked = on && page.why.is_none();
                }
                // Asked for this file: a wrong text goes in any case.
                f.write();
            }
        }
        self.anchor = None;
        self.fits = None;
    }

    /// How many pages and how many whole files the import takes.
    pub fn amount(&self) -> (usize, usize) {
        let pages = self.files.iter().map(|f| f.picked().len()).sum();
        let plain = |f: &&AskFile| matches!(f.state, State::Plain);
        (pages, self.files.iter().filter(plain).count())
    }

    /// Why Import cannot run now.
    pub fn blocked(&self) -> Option<String> {
        if self.files.iter().any(|f| f.again) {
            return Some("I am looking at a file again, one moment.".into());
        }
        let several = self.files.iter().filter(|f| !f.pages().is_empty()).count() > 1;
        for f in &self.files {
            if let Some(why) = &f.error {
                return Some(match several {
                    true => format!("{}: {why}", f.name),
                    false => why.clone(),
                });
            }
        }
        if self.amount() != (0, 0) {
            return None;
        }
        let mut pages = self.files.iter().flat_map(|f| f.pages());
        Some(match pages.any(|p| p.why.is_none()) {
            true => "Pick at least one page.".into(),
            false => "There is nothing here that I can import.".into(),
        })
    }

    /// Whether the picked pages are surely more than fit side by side: only
    /// pages count whose size is known and that fit alone.
    fn too_many(&mut self) -> bool {
        let Some(usable) = self.usable else {
            return false;
        };
        let fits = *self.fits.get_or_insert_with(|| {
            let [wide, high] = usable.size_mm;
            let sizes: Vec<kurbo::Size> = (self.files.iter().flat_map(|f| f.pages()))
                .filter(|p| p.ticked)
                .filter_map(|p| p.drawn_mm)
                .filter(|[w, h]| *w <= wide && *h <= high)
                .map(|[w, h]| kurbo::Size::new(w, h))
                .collect();
            let area = kurbo::Rect::new(0.0, 0.0, wide, high);
            let places = placement::side_by_side(&sizes, &[], area, SPACING_MM);
            (places.iter().zip(&sizes)).all(|(at, size)| at.y + size.height <= high + 0.01)
        });
        !fits
    }

    /// "mat" or "roll".
    fn sheet(&self) -> &'static str {
        match self.usable.map(|u| u.sheet) {
            Some(Sheet::Roll) => "roll",
            _ => "mat",
        }
    }

    /// The files that changed or went since they were looked at. They are
    /// looked at again, and the window says so.
    fn look_again(&mut self) -> bool {
        let mut names = Vec::new();
        for (i, f) in self.files.iter_mut().enumerate() {
            // Only what the import would read.
            let whole = matches!(f.state, State::Plain);
            let Some(looked) = f
                .looked
                .as_ref()
                .filter(|_| whole || !f.picked().is_empty())
            else {
                continue;
            };
            if looked.changed(&f.path) {
                f.again = true;
                f.looked = None;
                names.push(f.name.clone());
                self.worker.look(i, f.path.clone());
            }
        }
        if names.is_empty() {
            return false;
        }
        let (verb, it) = match names.len() {
            1 => ("has", "it"),
            _ => ("have", "them"),
        };
        self.message = Some(format!(
            "{} {verb} changed or {} gone. I looked at {it} again and imported nothing yet. Check the pages, then click Import once more.",
            names.join(", "),
            if names.len() == 1 { "is" } else { "are" },
        ));
        true
    }

    /// `files` of `object.import`: the picked pages and the whole files.
    fn answer(&self) -> Value {
        let file = |f: &AskFile| match &f.state {
            State::Plain => Some(json!({ "path": f.path })),
            State::Pages(_) => match f.picked() {
                pages if pages.is_empty() => None,
                pages => Some(json!({ "path": f.path, "pages": pages })),
            },
            State::Looking | State::Failed(_) => None,
        };
        self.files.iter().filter_map(file).collect()
    }

    /// Asks the thread for the pictures of `rows` of the window and drops
    /// those far away.
    fn want_pictures(&mut self, ctx: &egui::Context, t: &Tokens) {
        let paper = Paper {
            grounds: pages::grounds(t),
            ink: t.text,
        };
        let scale = ctx.pixels_per_point();
        if self.drawn_for != Some((paper, scale)) {
            self.drawn_for = Some((paper, scale));
            for f in &mut self.files {
                f.round += 1;
                f.pages_mut().iter_mut().for_each(|p| p.pic = Pic::None);
            }
        }
        let (visible, near) = self.view.in_sight(KEEP_VIEWS);
        for (file, f) in self.files.iter_mut().enumerate() {
            for (page, p) in f.pages_mut().iter_mut().enumerate() {
                if matches!(p.pic, Pic::Ready(_)) && !near(At { file, page }) {
                    p.pic = Pic::None;
                }
            }
        }
        let files = &mut self.files;
        self.worker.want(|before| {
            // Not begun yet: wanted only if still in sight.
            for w in before {
                let Entry::Page(number) = w.entry else {
                    continue;
                };
                let f = &mut files[w.file];
                let same = f.round == w.round;
                if let Some(p) = (f.pages_mut().iter_mut()).find(|p| same && p.number == number) {
                    p.pic = Pic::None;
                }
            }
            let mut wants = Vec::new();
            for at in visible {
                let Some(f) = files.get_mut(at.file).filter(|f| !f.again) else {
                    continue;
                };
                let (round, path) = (f.round, f.path.clone());
                let Some(p) = f.pages_mut().get_mut(at.page) else {
                    continue;
                };
                let (Pic::None, None, Some(size)) = (&p.pic, &p.why, p.size_mm) else {
                    continue;
                };
                p.pic = Pic::Asked;
                wants.push(Want {
                    file: at.file,
                    round,
                    path,
                    entry: Entry::Page(p.number),
                    px: (pages::longer_side(size) * scale).ceil() as u32,
                    line: scale.max(1.0),
                    paper,
                });
            }
            wants
        });
    }
}

/// A click on the window's buttons, or their keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Answer {
    Import,
    Cancel,
}

impl FlatCraftApp {
    /// Imports the files of `request`, after its question if there is one,
    /// and goes on with what was dropped behind them.
    pub(super) fn request_import(&mut self, request: Request) {
        if !request.files.iter().any(|f| needs_look(f)) {
            self.import_unasked(request.target, request.files, Vec::new());
            self.drop_rest(request.rest);
            return;
        }
        self.ui.import_ask.next.push_back(request);
        self.pump_import_ask();
    }

    /// Takes what is known of the files so far; imports them when there is
    /// nothing to ask, else opens the window. Every frame calls it.
    pub fn pump_import_ask(&mut self) {
        let ctx = self.long.context().clone();
        if let Some(target) = self.ui.import_ask.current.as_ref().map(|a| a.target) {
            let target = self.settled(target);
            if let Some(ask) = &mut self.ui.import_ask.current {
                ask.target = target;
            }
        }
        for i in 0..self.ui.import_ask.next.len() {
            let target = self.settled(self.ui.import_ask.next[i].target);
            self.ui.import_ask.next[i].target = target;
        }
        loop {
            let mut started = false;
            if self.ui.import_ask.current.is_none() {
                let Some(request) = self.ui.import_ask.next.pop_front() else {
                    return;
                };
                let usable = {
                    let s = lock(&self.session);
                    // The mat of a project that does not exist yet is not
                    // known.
                    let known = request.target != Target::NewProject || s.may_be_replaced();
                    known.then(|| Usable::of(&s)).flatten()
                };
                let hook = self.ui.import_ask.hook.clone();
                match ImportAsk::start(&ctx, request, usable, hook) {
                    Ok(ask) => self.ui.import_ask.current = Some(ask),
                    Err(e) => {
                        self.toast(Toast::error(format!("Cannot look into the files: {e}")));
                        continue;
                    }
                }
                started = true;
            }
            let deadline = started.then(|| self.frame_deadline());
            let Some(ask) = &mut self.ui.import_ask.current else {
                return;
            };
            ask.hear(&ctx, deadline);
            if ask.open {
                return;
            }
            if ask.waits() {
                let now = ctx.input(|i| i.time);
                let left = *ask.since.get_or_insert(now) + QUIET_S - now;
                ask.slow = left <= 0.0;
                if !ask.slow {
                    ctx.request_repaint_after(std::time::Duration::from_secs_f64(left));
                }
                return;
            }
            if ask.asks() {
                ask.open = true;
                ctx.request_repaint();
                return;
            }
            // Nothing to ask.
            let Some(ask) = self.ui.import_ask.current.take() else {
                return;
            };
            let mut files = Vec::new();
            let mut failed = Vec::new();
            for f in ask.files {
                match f.state {
                    State::Failed(why) => failed.push((f.path, why)),
                    _ => files.push(f.path),
                }
            }
            self.import_unasked(ask.target, files, failed);
            self.drop_rest(ask.rest);
        }
    }

    /// Where files dropped now go.
    pub(super) fn drop_target(&self) -> Target {
        match self.long.has("project.open") {
            true => Target::Opening,
            false => Target::Dropped(lock(&self.session).doc().id()),
        }
    }

    /// `target`, and the project itself once it is open: another tab may come
    /// to the front after that.
    fn settled(&self, target: Target) -> Target {
        match target {
            Target::Opening => self.drop_target(),
            known => known,
        }
    }

    fn drop_rest(&mut self, rest: Vec<PathBuf>) {
        if !rest.is_empty() {
            let ctx = self.long.context().clone();
            self.apply_one(&ctx, Action::Dropped(rest));
        }
    }

    /// Imports whole files; `failed` cannot be read, and why.
    fn import_unasked(
        &mut self,
        target: Target,
        files: Vec<PathBuf>,
        failed: Vec<(PathBuf, String)>,
    ) {
        if files.is_empty() {
            if let Some(toast) = said::failed_notice(&with_failed(json!({}), &failed)) {
                self.toast(toast);
            }
            return;
        }
        let target = self.settled(target);
        let doc_id = match target {
            Target::Opening => None,
            Target::Doc(id) | Target::Dropped(id) => Some(id),
            Target::NewProject => match self.new_project() {
                Some(id) => Some(id),
                None => return,
            },
        };
        // One picked file stays in the workspace it was asked from.
        if let ([one], [], Some(doc_id)) = (files.as_slice(), failed.as_slice(), doc_id)
            && !matches!(target, Target::Dropped(_))
        {
            self.run_on(doc_id, "object.import", json!({ "path": one }));
            return;
        }
        self.import_files(doc_id, files, failed);
    }

    /// Draws the window, or the dialog that says the files take a while.
    pub(super) fn show_import_ask(&mut self, ctx: &egui::Context) {
        let t = self.tokens;
        let answer = match &mut self.ui.import_ask.current {
            Some(ask) if ask.open => {
                let answer = ask.show(ctx, &t);
                ask.want_pictures(ctx, &t);
                answer
            }
            Some(ask) if ask.slow => ask.show_looking(ctx, &t),
            _ => None,
        };
        match answer {
            None => {}
            Some(Answer::Cancel) => {
                // Dropping it stops the thread, nobody waits for it.
                if let Some(ask) = self.ui.import_ask.current.take() {
                    // None of the files, but a project is no import.
                    let projects = ask.rest.into_iter().filter(|p| is_project(p));
                    self.drop_rest(projects.collect());
                }
                ctx.request_repaint();
            }
            Some(Answer::Import) => self.import_answered(ctx),
        }
    }

    /// Import was clicked: one import for all files, off the UI thread.
    fn import_answered(&mut self, ctx: &egui::Context) {
        ctx.request_repaint();
        let Some(mut ask) = self.ui.import_ask.current.take() else {
            return;
        };
        if ask.blocked().is_some() || ask.look_again() {
            self.ui.import_ask.current = Some(ask);
            return;
        }
        let doc_id = match self.settled(ask.target) {
            Target::Opening => None,
            Target::Doc(id) | Target::Dropped(id) => {
                // An agent may have brought another tab to the front under
                // the window. The picks are not lost for that.
                let (gone, other) = {
                    let s = lock(&self.session);
                    (s.doc_index(id).is_err(), s.doc().id() != id)
                };
                if gone {
                    let closed = flatcraft_engine::unlocked::closed("object.import");
                    self.toast(Toast::warning(super::person_text(&closed)));
                    self.drop_rest(ask.rest);
                    return;
                }
                let params = json!({ "doc_id": id });
                if other && self.execute("document.switch", params).is_none() {
                    return;
                }
                Some(id)
            }
            Target::NewProject => match self.new_project() {
                Some(id) => Some(id),
                None => return,
            },
        };
        self.run_long(long::LongJob {
            work: long::Work::ImportPages {
                doc_id,
                files: ask.answer(),
            },
            then: long::Then::ImportToPrepare {
                failed: Vec::new(),
                from: self.ui.workspace,
            },
        });
        self.drop_rest(std::mem::take(&mut ask.rest));
    }
}

/// Whether the dropped file at `path` is a project, which opens.
fn is_project(path: &Path) -> bool {
    use super::import_dialog::{DropKind, drop_kind};
    matches!(drop_kind(path), DropKind::Project)
}

/// The reply `v` of an import with the files that `failed` before it.
pub(super) fn with_failed(mut v: Value, failed: &[(PathBuf, String)]) -> Value {
    let mut all: Vec<Value> = v["failed"].as_array().cloned().unwrap_or_default();
    for (path, why) in failed {
        // As the engine writes it.
        let reason = format!("{}: {why}", path.display());
        all.push(json!({ "path": path, "reason": reason }));
    }
    v["failed"] = all.into();
    v
}
