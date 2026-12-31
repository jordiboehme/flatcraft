//! What has to be asked before files are imported: "Which pages do you
//! want?" for PDF and Illustrator files with several pages, then "How big is
//! this drawing?" for DXF files that do not name their unit. Each is one
//! window for all files of one import, and the answer to both is one import
//! and one undo step, whatever else came with them.
//!
//! The files are looked at on a thread of its own ([`worker`]). Small files
//! are done within the frame that asked, so an import without a question
//! goes on as if nobody had looked.

pub mod list;
pub mod pages;
pub mod said;
pub mod size;
mod window;
pub mod worker;

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{RecvTimeoutError, TryRecvError};
use std::time::Instant;

use flatcraft_core::units::LengthUnit;
use flatcraft_engine::commands::import::SeenFile;
use flatcraft_engine::commands::sources::{FileKind, file_kind};
use flatcraft_engine::import_look::{Entry, Look, Looked, Sheet, Usable};
use flatcraft_engine::placement;
use serde_json::{Value, json};

use self::pages::{Page, Pic, Why, parse_pages, write_pages};
use self::size::Drawing;
use self::worker::{Drawn, Hook, Paper, Said, Want, Worker};
use super::theme::Tokens;
use super::{Action, FlatCraftApp, Toast, Workspace, display_name, lock, long};

/// How long the files are looked at before a dialog says so, seconds.
const QUIET_S: f64 = 0.4;
/// How often a file that is gone is looked for, seconds.
const LOOK_S: f64 = 1.0;
/// Pictures further away than this many times the list's height are dropped.
const KEEP_VIEWS: f32 = 2.0;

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
    /// Into the project an import from Home has made, when its window asks
    /// again. `before` is the tab that was in front until then; `None` when
    /// the import took an untouched one.
    FromHome { doc: u64, before: Option<u64> },
}

/// The files of one import.
#[derive(Debug, Clone, PartialEq)]
pub struct Request {
    pub files: Vec<PathBuf>,
    pub target: Target,
    /// What else was dropped with them and comes after them: a project and
    /// the files behind it.
    pub rest: Vec<PathBuf>,
    /// What was picked in `files` before one of them changed, in their order:
    /// the window comes back with it. Empty for a new import.
    pub picks: Vec<Option<Picks>>,
}

/// What a person picked in a file, for a second look at it.
#[derive(Debug, Clone, PartialEq)]
pub struct Picks {
    ticks: Vec<bool>,
    /// Whether every page that could be picked was.
    all: bool,
    /// The size of the drawing and its unit.
    unit: Option<([f64; 2], LengthUnit)>,
    /// The version of the file they were picked in.
    version: Option<String>,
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

    /// What is looked at, for the question before quitting; `None` when no
    /// file is.
    pub fn looks_into(&self) -> Option<String> {
        if !self.looking() {
            return None;
        }
        let (asks, waiting) = (self.current.iter(), self.next.iter());
        let files: Vec<&Path> = asks
            .flat_map(|a| a.files.iter().map(|f| f.path.as_path()))
            .chain(waiting.flat_map(|r| r.files.iter().map(PathBuf::as_path)))
            .collect();
        Some(match files.as_slice() {
            [one] => format!("Looking into {}", display_name(one)),
            files => format!("Looking into {} files", files.len()),
        })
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
    /// A drawing whose file does not name its unit.
    Size(Drawing),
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
    /// The picks of a file that is not there now or not looked at yet.
    picks: Option<Picks>,
    /// Its picks came with the window, from before an import, and it has not
    /// been read since.
    carried: bool,
    /// It could not be read, and is looked at once more.
    retried: bool,
    /// Counts up when older pictures no longer count.
    round: u32,
    /// The text of its "Pages" field.
    pub field: String,
    /// What is wrong with it.
    pub error: Option<String>,
}

impl AskFile {
    fn new(path: PathBuf, picks: Option<Picks>) -> Self {
        Self {
            carried: picks.is_some(),
            picks,
            retried: false,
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

    /// The drawing whose unit is asked for.
    pub fn drawing(&self) -> Option<&Drawing> {
        match &self.state {
            State::Size(drawing) => Some(drawing),
            _ => None,
        }
    }

    fn drawing_mut(&mut self) -> Option<&mut Drawing> {
        match &mut self.state {
            State::Size(drawing) => Some(drawing),
            _ => None,
        }
    }

    /// The pictures of its pages, or the one of its drawing.
    pub fn pics(&self) -> impl Iterator<Item = &Pic> {
        let pages = self.pages().iter().map(|p| &p.pic);
        pages.chain(self.drawing().map(|d| &d.pic))
    }

    /// Calls `f` with each of [`AskFile::pics`] and its place, from 0.
    fn each_pic(&mut self, mut f: impl FnMut(usize, &mut Pic)) {
        match &mut self.state {
            State::Pages(pages) => {
                for (i, page) in pages.iter_mut().enumerate() {
                    f(i, &mut page.pic);
                }
            }
            State::Size(drawing) => f(0, &mut drawing.pic),
            State::Looking | State::Plain | State::Failed(_) => {}
        }
    }

    fn pic_mut(&mut self, entry: Entry) -> Option<&mut Pic> {
        match (&mut self.state, entry) {
            (State::Pages(pages), Entry::Page(number)) => {
                let mut pages = pages.iter_mut();
                pages.find(|p| p.number == number).map(|p| &mut p.pic)
            }
            (State::Size(drawing), Entry::Drawing(_)) => Some(&mut drawing.pic),
            _ => None,
        }
    }

    /// What has to be drawn for its picture `i`, and the longer side it is
    /// shown with, when nobody asked for it yet.
    fn undrawn(&self, i: usize, kind: size::Kind) -> Option<(Entry, f32)> {
        match &self.state {
            State::Pages(pages) => {
                let p = pages.get(i)?;
                let (Pic::None, None, Some(size)) = (&p.pic, &p.why, p.size_mm) else {
                    return None;
                };
                Some((Entry::Page(p.number), pages::longer_side(size)))
            }
            State::Size(d) if i == 0 && matches!(d.pic, Pic::None) && d.why.is_none() => {
                Some((Entry::Drawing(d.unit), kind.longer_side(d.look.size)))
            }
            _ => None,
        }
    }

    /// Whether the import takes the whole file.
    fn whole(&self) -> bool {
        match &self.state {
            State::Plain => true,
            State::Size(drawing) => drawing.why.is_none(),
            State::Looking | State::Pages(_) | State::Failed(_) => false,
        }
    }

    /// The numbers of the picked pages.
    pub fn picked(&self) -> Vec<usize> {
        let ticked = self.pages().iter().filter(|p| p.ticked);
        ticked.map(|p| p.number as usize).collect()
    }

    fn failed(&self) -> bool {
        matches!(self.state, State::Failed(_))
    }

    /// Whether the keyboard has a place in it in the window for the pages: a
    /// page, or why it cannot be read.
    fn has_place(&self) -> bool {
        !self.pages().is_empty() || self.failed()
    }

    /// Why the whole file does not come in, when that is known.
    fn stays_out(&self) -> Option<&str> {
        match &self.state {
            State::Failed(why) => Some(why),
            State::Size(drawing) => drawing.why.as_ref().map(|w| w.reason.as_str()),
            State::Looking | State::Plain | State::Pages(_) => None,
        }
    }

    /// Its name for a screen reader, with the reason when it stays out.
    fn spoken(&self) -> String {
        let what = if self.failed() { "read" } else { "imported" };
        match self.stays_out() {
            Some(why) => format!("{}, cannot be {what}: {why}", self.name),
            None => self.name.clone(),
        }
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
                    // The field never shows the tick a picture took.
                    page.tick(named || page.lost);
                }
            }
            Err(why) => self.error = Some(why),
        }
    }

    /// Something went wrong while it was looked at.
    fn broke(&mut self) {
        self.round += 1;
        self.again = false;
        self.retried = false;
        self.state = State::Failed(BROKE_OFF.into());
        self.write();
    }

    /// What is picked in it now. A tick its picture took counts as picked.
    fn picks(&self) -> Option<Picks> {
        if matches!(self.state, State::Looking | State::Failed(_)) {
            return self.picks.clone();
        }
        let ticks = self.pages().iter().map(|p| p.ticked || p.lost);
        let mut pages = self.pages().iter();
        Some(Picks {
            ticks: ticks.collect(),
            all: pages.all(|p| p.ticked || p.lost || p.why.is_some()),
            unit: self.drawing().map(|d| (d.look.size, d.unit)),
            version: (self.looked.as_ref()?.version()).map(String::from),
        })
    }

    /// Whether `drawn` says something about the file and not about its page:
    /// it cannot be read now, or it is another one by now.
    fn unsteady(&self, drawn: &Drawn) -> bool {
        let changed = || self.looked.as_ref().is_some_and(|l| l.changed(&self.path));
        match drawn {
            Drawn::Image { .. } => false,
            Drawn::Unread(_) => true,
            Drawn::Empty { .. } | Drawn::Failed(_) => changed(),
        }
    }

    /// Takes a look. After a second one the picks stay when the file has as
    /// many pages as before, and the unit when the drawing is as big. A
    /// window that comes back after the import keeps them for every page the
    /// file still has, and picks its new pages only when all old ones were
    /// picked. A file that is not there keeps them for when it is back. True
    /// when it is another file than the one they were picked in.
    fn take(&mut self, looked: Looked) -> bool {
        self.round += 1;
        let carried = self.carried;
        let picks = self.picks();
        let changed = (picks.as_ref()).is_some_and(|p| p.version.as_deref() != looked.version());
        let sized = picks.as_ref().and_then(|p| p.unit);
        self.again = false;
        self.retried = false;
        self.state = match &looked.look {
            Look::Plain => State::Plain,
            Look::Size(look) => {
                let mut drawing = Drawing::new(look.clone());
                if let Some((_, unit)) = sized.filter(|(size, _)| *size == look.size) {
                    drawing.unit = unit;
                }
                State::Size(drawing)
            }
            Look::Failed(why) => State::Failed(why.clone()),
            Look::Pages(looks) => {
                let mut pages: Vec<Page> = looks.iter().map(Page::new).collect();
                let fits = |p: &&Picks| carried || p.ticks.len() == pages.len();
                if let Some(before) = picks.as_ref().filter(fits) {
                    for (i, page) in pages.iter_mut().enumerate() {
                        page.tick(before.ticks.get(i).copied().unwrap_or(before.all));
                    }
                }
                State::Pages(pages)
            }
        };
        self.picks = picks.filter(|_| self.failed());
        self.carried = carried && self.failed();
        self.looked = Some(looked);
        self.write();
        changed
    }
}

/// Why a file cannot be picked when looking into it broke off.
const BROKE_OFF: &str = "Something went wrong while I looked into this file.";

/// Whether something may have to be asked about the file at `path`: its pages,
/// or the unit of a drawing.
fn needs_look(path: &Path) -> bool {
    is_a(path, FileKind::Pdf) || is_a(path, FileKind::Dxf)
}

fn is_a(path: &Path, kind: FileKind) -> bool {
    file_kind(path).is_ok_and(|k| k == kind)
}

/// Which window asks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stage {
    /// "Which pages do you want?"
    Pages,
    /// "How big is this drawing?", after the pages when there are both.
    Sizes,
}

/// A page: the file it is in and its place there, from 0. Of a drawing the
/// place is always 0.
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
    /// The distance between objects of the settings.
    spacing_mm: f64,
    worker: Worker,
    /// The window asks; it stays until the person answers.
    pub open: bool,
    /// It asked before, and a file changed at the import: it opens in any
    /// case, to say so.
    back: bool,
    /// When a file that is gone was looked for, in egui's time.
    looked_for: Option<f64>,
    stage: Stage,
    /// The files take long: a dialog says so.
    slow: bool,
    /// When it began, in egui's time.
    since: Option<f64>,
    /// The names of the files that changed or went since the window opened.
    changed: Vec<String>,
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
        spacing_mm: f64,
        hook: Option<Hook>,
    ) -> std::io::Result<Self> {
        let worker = Worker::start(ctx, usable, hook)?;
        let back = !request.picks.is_empty();
        let picks = request.picks.into_iter().chain(std::iter::repeat(None));
        let files = request.files.into_iter().zip(picks);
        let files: Vec<AskFile> = files.map(|(f, p)| AskFile::new(f, p)).collect();
        // Those without pages too: the window has to notice when one goes.
        for (i, f) in files.iter().enumerate() {
            worker.look(i, f.path.clone());
        }
        Ok(Self {
            files,
            target: request.target,
            rest: request.rest,
            usable,
            spacing_mm,
            worker,
            open: false,
            back,
            looked_for: None,
            stage: Stage::Pages,
            slow: false,
            since: None,
            changed: Vec::new(),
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

    fn has_pages(&self) -> bool {
        self.files.iter().any(|f| !f.pages().is_empty())
    }

    fn has_drawings(&self) -> bool {
        self.files.iter().any(|f| f.drawing().is_some())
    }

    fn asks(&self) -> bool {
        self.has_pages() || self.has_drawings()
    }

    /// Whether the window for the drawings comes after this one.
    fn goes_on(&self) -> bool {
        self.stage == Stage::Pages && self.has_drawings()
    }

    /// Shows the window of `stage`, from its top.
    fn go_to(&mut self, stage: Stage) {
        self.stage = stage;
        self.view = window::View::default();
        self.anchor = None;
        self.fits = None;
        self.cursor = self.first();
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
            f.each_pic(|_, pic| {
                if matches!(pic, Pic::Asked) {
                    *pic = Pic::Broken;
                }
            });
        }
    }

    fn take(&mut self, ctx: &egui::Context, said: Said) {
        self.fits = None;
        match said {
            Said::Looked { file, looked } => {
                let f = &mut self.files[file];
                let failed = f.failed();
                let same = matches!((&f.state, &looked.look),
                    (State::Failed(was), Look::Failed(is)) if was == is);
                if f.retried && same {
                    // Nothing new, so nothing in the window moves.
                    f.retried = false;
                    f.looked = Some(looked);
                    return;
                }
                let changed = f.take(looked);
                let name = f.name.clone();
                if changed && !self.changed.contains(&name) {
                    self.changed.push(name);
                } else if failed && !changed {
                    // It is back as it was.
                    self.changed.retain(|n| *n != name);
                }
                self.anchor = None;
                self.cursor = self.near(self.cursor);
                // It changed, and its pages were not picked like this.
                let pages = !self.files[file].pages().is_empty();
                if self.open && pages && self.stage == Stage::Sizes {
                    self.go_to(Stage::Pages);
                }
            }
            Said::Drawn {
                file, round, drawn, ..
            } if self.files[file].unsteady(&drawn) => {
                if self.files[file].round == round {
                    self.look_once_more(file);
                }
            }
            Said::Drawn {
                file,
                round,
                entry: Entry::Drawing(_),
                drawn,
            } => {
                let f = &mut self.files[file];
                let same = f.round == round;
                if let Some(drawing) = f.drawing_mut().filter(|_| same) {
                    drawing.take(ctx, file, drawn);
                }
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
                    Drawn::Failed(why) | Drawn::Unread(why) => page.why = Some(Why::failed(why)),
                }
                page.tick(page.ticked);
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
                page: Some((round, entry)),
            } => {
                let f = &mut self.files[file];
                let same = f.round == round;
                if let Some(pic) = f.pic_mut(entry).filter(|_| same) {
                    *pic = Pic::Broken;
                }
            }
        }
    }

    /// How many places `f` has for the keyboard where something is asked.
    fn count(&self, f: &AskFile) -> usize {
        match self.stage {
            Stage::Pages => f.pages().len(),
            Stage::Sizes => usize::from(f.drawing().is_some()),
        }
    }

    /// The first page or drawing the window has.
    fn first(&self) -> At {
        let file = self.files.iter().position(|f| self.count(f) > 0);
        At {
            file: file.unwrap_or(0),
            page: 0,
        }
    }

    /// `at`, or the first page or drawing when it is gone.
    fn near(&self, at: At) -> At {
        let is = |at: At| {
            let file = self.files.get(at.file);
            file.is_some_and(|f| at.page < self.count(f).max(usize::from(f.failed())))
        };
        match is(at) {
            true => at,
            false => self.first(),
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
                page.tick(on || page.lost);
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
                    page.tick(on);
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
        (pages, self.files.iter().filter(|f| f.whole()).count())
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
        // The window for the sizes has no pages to pick.
        let pick = self.stage == Stage::Pages && pages.any(|p| p.why.is_none());
        Some(match pick {
            true => "Pick at least one page.".into(),
            false => "There is nothing here that I can import.".into(),
        })
    }

    /// Whether the picked pages, and the drawings once their window asks, are
    /// surely more than fit side by side: only those count whose size is
    /// known and that fit alone.
    fn too_many(&mut self) -> bool {
        let Some(usable) = self.usable else {
            return false;
        };
        let drawings = self.stage == Stage::Sizes;
        let fits = *self.fits.get_or_insert_with(|| {
            let [wide, high] = usable.size_mm;
            let pages = (self.files.iter().flat_map(|f| f.pages()))
                .filter(|p| p.ticked)
                .filter_map(|p| p.drawn_mm);
            let drawn = (self.files.iter().filter_map(AskFile::drawing))
                .filter(|d| drawings && d.why.is_none())
                .map(Drawing::size_mm);
            let sizes: Vec<kurbo::Size> = (pages.chain(drawn))
                .filter(|[w, h]| *w <= wide && *h <= high)
                .map(|[w, h]| kurbo::Size::new(w, h))
                .collect();
            let area = kurbo::Rect::new(0.0, 0.0, wide, high);
            let places = placement::side_by_side(&sizes, &[], area, self.spacing_mm);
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

    /// Looks at `file` again. The window shows it as it was until then.
    fn look_once_more(&mut self, file: usize) {
        let f = &mut self.files[file];
        if !f.again {
            f.again = true;
            self.worker.look(file, f.path.clone());
        }
    }

    /// Looks now and then for the files that had something to pick and
    /// cannot be read any more: some apps save by deleting the file first.
    fn look_for_gone(&mut self, ctx: &egui::Context) {
        let gone = |f: &AskFile| f.failed() && f.picks.is_some();
        if !self.files.iter().any(gone) {
            self.looked_for = None;
            return;
        }
        let now = ctx.input(|i| i.time);
        let left = self.looked_for.map_or(0.0, |at| at + LOOK_S - now);
        if left > 0.0 {
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(left));
            return;
        }
        self.looked_for = Some(now);
        ctx.request_repaint_after(std::time::Duration::from_secs_f64(LOOK_S));
        for (i, f) in self.files.iter_mut().enumerate() {
            let worth = |l: &Looked| l.worth_another(&f.path);
            if gone(f) && !f.retried && f.looked.as_ref().is_some_and(worth) {
                f.retried = true;
                self.worker.look(i, f.path.clone());
            }
        }
    }

    /// The files that changed or went since they were looked at. They are
    /// looked at again, and the window says so.
    fn look_again(&mut self) -> bool {
        let mut names = Vec::new();
        for i in 0..self.files.len() {
            let f = &self.files[i];
            // Only what the import would read, or would if the picture of a
            // page had not failed.
            let read = f.whole() || f.pages().iter().any(|p| p.ticked || p.lost);
            let looked = f.looked.as_ref().filter(|_| read);
            if looked.is_some_and(|l| l.changed(&f.path)) {
                names.push(f.name.clone());
                self.look_once_more(i);
            }
        }
        if names.is_empty() {
            return false;
        }
        self.changed = names;
        true
    }

    /// " 2 files cannot be read and stay out.", or nothing: the row of such a
    /// file may be out of sight.
    fn stays_out(&self) -> String {
        match self.files.iter().filter(|f| f.failed()).count() {
            0 => String::new(),
            1 => " 1 file cannot be read and stays out.".into(),
            n => format!(" {n} files cannot be read and stay out."),
        }
    }

    /// What became of files since the window opened, and what to do.
    fn message(&self) -> Option<String> {
        let (has, is, it) = match self.changed.len() {
            0 => return None,
            1 => ("has", "is", "it"),
            _ => ("have", "are", "them"),
        };
        let names = self.changed.join(", ");
        let button = if self.goes_on() { "Next" } else { "Import" };
        let then = match self.stage {
            Stage::Pages if self.has_pages() => {
                format!(" Check the pages, then click {button} once more.")
            }
            Stage::Sizes if self.has_drawings() => {
                format!(" Check the sizes, then click {button} once more.")
            }
            // Nothing to import: the foot says so.
            _ if self.amount() == (0, 0) => String::new(),
            _ => format!(" Click {button} once more."),
        };
        Some(format!(
            "{names} {has} changed or {is} gone. I looked at {it} again and imported nothing yet.{then}"
        ))
    }

    /// `files` of `object.import`: the picked pages, the whole files and the
    /// drawings with their unit.
    fn answer(&self) -> Value {
        let file = |f: &AskFile| match &f.state {
            State::Plain => Some(json!({ "path": f.path })),
            State::Pages(_) => match f.picked() {
                pages if pages.is_empty() => None,
                pages => Some(json!({ "path": f.path, "pages": pages })),
            },
            State::Size(d) if d.why.is_none() => Some(json!({ "path": f.path, "unit": d.unit })),
            State::Looking | State::Size(_) | State::Failed(_) => None,
        };
        self.files.iter().filter_map(file).collect()
    }

    /// The files of [`ImportAsk::answer`] as they were looked at.
    fn seen(&self) -> Vec<SeenFile> {
        let read = self.files.iter();
        let read = read.filter(|f| f.whole() || !f.picked().is_empty());
        let version = |f: &AskFile| f.looked.as_ref()?.version().map(String::from);
        read.map(|f| (f.path.clone(), version(f))).collect()
    }

    /// The same question once more, into `target`.
    fn request(&self, target: Target) -> Request {
        Request {
            files: self.files.iter().map(|f| f.path.clone()).collect(),
            target,
            rest: Vec::new(),
            picks: self.files.iter().map(AskFile::picks).collect(),
        }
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
                f.each_pic(|_, pic| *pic = Pic::None);
            }
        }
        let (visible, near) = self.view.in_sight(KEEP_VIEWS);
        for (file, f) in self.files.iter_mut().enumerate() {
            f.each_pic(|page, pic| {
                if matches!(pic, Pic::Ready(_)) && !near(At { file, page }) {
                    *pic = Pic::None;
                }
            });
        }
        let kind = self.kind();
        let files = &mut self.files;
        self.worker.want(|before| {
            // Not begun yet: wanted only if still in sight.
            for w in before {
                let f = &mut files[w.file];
                let same = f.round == w.round;
                if let Some(pic) = f.pic_mut(w.entry).filter(|_| same) {
                    *pic = Pic::None;
                }
            }
            let mut wants = Vec::new();
            for at in visible {
                let Some(f) = files.get_mut(at.file).filter(|f| !f.again) else {
                    continue;
                };
                let Some((entry, side)) = f.undrawn(at.page, kind) else {
                    continue;
                };
                let (round, path) = (f.round, f.path.clone());
                if let Some(pic) = f.pic_mut(entry) {
                    *pic = Pic::Asked;
                }
                wants.push(Want {
                    file: at.file,
                    round,
                    path,
                    entry,
                    px: (side * scale).ceil() as u32,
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

    /// Opens the window of `request` again: a file changed before the import
    /// read it.
    pub(super) fn ask_again(&mut self, request: Request) {
        self.ui.import_ask.next.push_front(request);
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
                let (usable, spacing_mm) = {
                    let s = lock(&self.session);
                    // The mat of a project that does not exist yet is not
                    // known.
                    let known = request.target != Target::NewProject || s.may_be_replaced();
                    let usable = known.then(|| Usable::of(&s)).flatten();
                    (usable, s.prefs.object_distance())
                };
                let hook = self.ui.import_ask.hook.clone();
                match ImportAsk::start(&ctx, request, usable, spacing_mm, hook) {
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
            if ask.asks() || ask.back {
                ask.go_to(match ask.has_pages() {
                    true => Stage::Pages,
                    false => Stage::Sizes,
                });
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

    /// Cancel at a later question of an import from Home does what it does
    /// at the first: no empty project stays that the import made.
    fn back_home(&mut self, doc: u64, before: Option<u64>) {
        let (empty, front, known) = {
            let s = lock(&self.session);
            let empty = s.doc_index(doc).is_ok_and(|i| s.docs[i].is_pristine());
            let known = before.filter(|id| s.doc_index(*id).is_ok());
            (empty, s.doc().id() == doc, known)
        };
        if !empty {
            return;
        }
        if before.is_some() {
            self.close_document(doc, false);
        }
        // Whoever is on another tab by now stays there.
        if !front {
            return;
        }
        if let Some(before) = known {
            self.execute("document.switch", json!({ "doc_id": before }));
        }
        self.ui.workspace = Workspace::Home;
    }

    pub(super) fn drop_rest(&mut self, rest: Vec<PathBuf>) {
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
            Target::Doc(id) | Target::Dropped(id) | Target::FromHome { doc: id, .. } => Some(id),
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
                ask.look_for_gone(ctx);
                let answer = ask.show(ctx, &t);
                ask.want_pictures(ctx, &t);
                answer
            }
            // The question before closing stands alone: this window would come
            // over it and take its keys.
            Some(ask) if ask.slow && self.ui.unsaved.is_none() => ask.show_looking(ctx, &t),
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
                    if let Target::FromHome { doc, before } = ask.target {
                        self.back_home(doc, before);
                    }
                }
                ctx.request_repaint();
            }
            Some(Answer::Import) => self.import_answered(ctx),
        }
    }

    /// Import was clicked: one import for all files, off the UI thread. When
    /// it was Next, the window for the drawings follows.
    fn import_answered(&mut self, ctx: &egui::Context) {
        ctx.request_repaint();
        let Some(mut ask) = self.ui.import_ask.current.take() else {
            return;
        };
        // What changed since the look is found out before the import.
        let next = ask.blocked().is_none() && ask.goes_on();
        if next {
            ask.changed.clear();
            ask.go_to(Stage::Sizes);
        }
        if next || ask.blocked().is_some() || ask.look_again() {
            self.ui.import_ask.current = Some(ask);
            return;
        }
        let mut rest = std::mem::take(&mut ask.rest);
        self.import_picked(&ask, &mut rest);
        // Whatever became of the import: a project opens, and the files
        // behind it come in. An import that began takes them along and hands
        // them on once it is answered.
        self.drop_rest(rest);
    }

    fn import_picked(&mut self, ask: &ImportAsk, rest: &mut Vec<PathBuf>) {
        let target = self.settled(ask.target);
        let front = lock(&self.session).doc().id();
        let doc_id = match target {
            Target::Opening => None,
            Target::Doc(id) | Target::Dropped(id) | Target::FromHome { doc: id, .. } => {
                // An agent may have brought another tab to the front under
                // the window. The picks are not lost for that.
                let (gone, other) = {
                    let s = lock(&self.session);
                    (s.doc_index(id).is_err(), s.doc().id() != id)
                };
                if gone {
                    let closed = flatcraft_engine::unlocked::closed("object.import");
                    self.toast(Toast::warning(super::person_text(&closed)));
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
        let out = |f: &AskFile| Some((f.path.clone(), f.stays_out()?.to_string()));
        // A new project is there by then.
        let mut again = ask.request(match (target, doc_id) {
            (Target::NewProject, Some(doc)) => Target::FromHome {
                doc,
                before: (doc != front).then_some(front),
            },
            (target, _) => target,
        });
        again.rest = std::mem::take(rest);
        self.run_long(long::LongJob {
            work: long::Work::ImportPages {
                doc_id,
                files: ask.answer(),
                seen: ask.seen(),
            },
            then: long::Then::ImportToPrepare {
                failed: ask.files.iter().filter_map(out).collect(),
                from: self.ui.workspace,
                again: Some(again),
            },
        });
    }
}

/// Whether the dropped file at `path` is a project, which opens.
pub(super) fn is_project(path: &Path) -> bool {
    use super::import_dialog::{DropKind, drop_kind};
    matches!(drop_kind(path), DropKind::Project)
}

/// Takes the drawings out of `failed` of the reply `v` that the import refused
/// because they do not name their unit: it was there as they were looked at.
/// They have to be asked about.
pub(super) fn take_unasked(v: &mut Value) -> Vec<PathBuf> {
    let mut unasked = Vec::new();
    if let Some(failed) = v["failed"].as_array_mut() {
        failed.retain(|f| match (f.get("size_in_units"), f["path"].as_str()) {
            (Some(_), Some(path)) => {
                unasked.push(path.into());
                false
            }
            _ => true,
        });
    }
    unasked
}

/// Whether the reply `v` of an import has nothing to tell.
pub(super) fn says_nothing(v: &Value) -> bool {
    let empty = |list: &Value| list.as_array().is_none_or(Vec::is_empty);
    v["imported"].is_array()
        && ["imported", "failed", "left_out"]
            .iter()
            .all(|k| empty(&v[*k]))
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
